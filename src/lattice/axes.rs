//! The readings of the axes and of detection on the lattice's chunk grid.
//!
//! A reading folds when the reading of a run of chunks is the join of the
//! chunks' readings, the same for any grouping of them. A pyramid then keeps it
//! and answers any run in a few joins.
//!
//! Three kinds of reading fold here. The first reads a span's bytes alone:
//! [`ByteCounts`], how many of each byte value a span holds, which gives the
//! entropy and the control bytes detection weighs, and [`LineEnds`], how its
//! lines end. Each is a [`Cut`], so its pyramid is read across the cores and a
//! span of any bytes is read from it.
//!
//! The second reads each token against the whole input: an axis's profile of
//! a token is made from the field that axis builds over all of it. A chunk's
//! reading is the fold of the profiles of the significant tokens that start in
//! it. Tokens with no reading of their own, whitespace among them, are left
//! out. Every member of the magnitude, stress, spectral, echo, observation,
//! seam, flow and lean profiles joins exactly: the counts, the maxima with
//! what they carry, the directions and leans carried at a span's two ends, and
//! the sums, which are held in integers ([`crate::exact`]), so the same tokens
//! give the same profile in any grouping. The shape profile is the silhouettes
//! of a span in order: it folds, but its reading is as large as the span, so no
//! pyramid keeps it.
//!
//! The third reads each byte against the whole input: the lean at the byte
//! rung, each byte's from the seam field over all of it, a chunk's reading the
//! fold of its bytes'.
//!
//! The memory axis's fluctuation folds at both rungs: a chunk's reading is the
//! fluctuation of its bytes, or of the values of the significant tokens that
//! start in it, each at its place in the input, so the windows a run of chunks
//! holds are the ones the input has there. Its pairs are counted again each time
//! a span's reading is asked for, and no table of them is kept.

// Each read of a kept cell is unsafe: `Kept::get` is sound only with a guard of
// the readers the cell's dropped readings go into. Every cell here belongs to a
// `Lattice`, and every guard it is read with is that lattice's own.
#![allow(unsafe_code)]

use std::sync::{Arc, OnceLock};

use crate::ast::Grain;
use crate::dependence::{Fluctuation, TokenUnits};
use crate::echo::EchoField;
use crate::gravity::Readings;
use crate::lattice::input::{KeptReadings, Read};
use crate::lattice::kept::{Kept, Readers, Reading};
use crate::flow::FlowField;
use crate::relation::{RelationField, RelationReport};
use crate::selfref::{SelfRefField, SelfRefProfile};
use crate::lattice::{CHUNK, Cut, Monoid, Pyramid};
use crate::magnitude::MagnitudeField;
use crate::numbers::NumberProfile;
use crate::nesting::{BracketProfile, IndentProfile};
use crate::observation::ObservationField;
use crate::redundancy::{CopyField, CopyProfile};
use crate::surprisal::{SurprisalField, SurprisalProfile};
use crate::seam::SeamField;
use crate::shape::ShapeField;
use crate::spectral::SpectralField;
use crate::stress::StressField;
use crate::profile::{
    AxisCtx, AxisProfile, EchoProfile, FlowProfile, LeanProfile, MagnitudeProfile, ObservationProfile, SeamProfile,
    SpectralProfile, StressProfile,
};
use crate::set_once::SetOnce;
use crate::supertoken::{ClauseEnd, LineEnd, SentenceEnd, SentenceRule, TextLayer, tile_spans};
use crate::token::Token;

/// How many of each byte value a span holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ByteCounts(pub [u64; 256]);

impl ByteCounts {
    /// How many bytes the span holds.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.0.iter().sum()
    }

    /// Whether the span holds no bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The span's Shannon entropy in bits a byte, the same number
    /// [`crate::decoded::entropy`] reads from its bytes: `0` for one repeated
    /// byte or no bytes, `8` where every byte value is equally likely.
    #[must_use]
    pub fn entropy(&self) -> f64 {
        let total = self.len();
        if total == 0 {
            return 0.0;
        }
        let total = total as f64;
        let mut h = 0.0f64;
        for &c in &self.0 {
            if c > 0 {
                let p = c as f64 / total;
                h -= p * p.log2();
            }
        }
        h
    }

    /// How many of the span's bytes are control bytes text does not hold, as
    /// [`crate::measured::foreign_control`] names them.
    #[must_use]
    pub fn foreign_controls(&self) -> u64 {
        (0..=255u8).filter(|&b| crate::measured::foreign_control(b)).map(|b| self.0[usize::from(b)]).sum()
    }

    /// Whether a span of well-formed UTF-8 with these counts reads as text by
    /// the control bytes it holds, as [`crate::measured::text_by_controls`]
    /// reads its bytes.
    #[must_use]
    pub fn text_by_controls(&self) -> bool {
        let controls = self.foreign_controls();
        let ceiling = crate::measured::TEXT_CONTROL_CEILING * self.len() as f64;
        controls == 0 || ((controls as f64) < ceiling && self.entropy() >= crate::measured::TEXT_ENTROPY_FLOOR)
    }
}

impl Monoid for ByteCounts {
    fn identity() -> Self {
        ByteCounts([0; 256])
    }

    fn join(&self, later: &Self) -> Self {
        ByteCounts(std::array::from_fn(|b| self.0[b] + later.0[b]))
    }
}

impl Cut for ByteCounts {
    fn of(bytes: &[u8]) -> Self {
        let mut counts = [0u64; 256];
        for &b in bytes {
            counts[usize::from(b)] += 1;
        }
        ByteCounts(counts)
    }
}

impl crate::lattice::Commutative for ByteCounts {}

/// How a span's lines end: its line feeds alone, its carriage returns before
/// a line feed, and its carriage returns alone. It also keeps what its two ends
/// need to join: whether it opens with a line feed, whether it closes with a
/// carriage return, and whether its last byte ends a line. A carriage return
/// closing one span and a line feed opening the next are one break.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineEnds {
    /// Line feeds with no carriage return before them.
    pub lf: u64,
    /// Carriage returns with a line feed after them.
    pub crlf: u64,
    /// Carriage returns with no line feed after them.
    pub cr: u64,
    len: u64,
    opens_with_lf: bool,
    closes_with_cr: bool,
    ends_in_break: bool,
}

impl LineEnds {
    /// How many lines the span holds: one for each break, and one more for
    /// text after the last break.
    #[must_use]
    pub fn lines(&self) -> u64 {
        self.lf + self.crlf + self.cr + u64::from(!self.ends_in_break)
    }

    /// How the span's lines end: `lf`, `crlf`, `cr`, `mixed`, or `none` for one
    /// line with no break.
    #[must_use]
    pub fn ending(&self) -> &'static str {
        match (self.lf > 0, self.crlf > 0, self.cr > 0) {
            (false, false, false) => "none",
            (true, false, false) => "lf",
            (false, true, false) => "crlf",
            (false, false, true) => "cr",
            _ => "mixed",
        }
    }
}

impl Monoid for LineEnds {
    fn identity() -> Self {
        LineEnds { lf: 0, crlf: 0, cr: 0, len: 0, opens_with_lf: false, closes_with_cr: false, ends_in_break: false }
    }

    fn join(&self, later: &Self) -> Self {
        // A carriage return closing the first span and a line feed opening
        // the second are one break across the cut, read alone as two.
        let across = u64::from(self.closes_with_cr && later.opens_with_lf);
        match (self.len, later.len) {
            (0, _) => *later,
            (_, 0) => *self,
            _ => LineEnds {
                lf: self.lf + later.lf - across,
                crlf: self.crlf + later.crlf + across,
                cr: self.cr + later.cr - across,
                len: self.len + later.len,
                opens_with_lf: self.opens_with_lf,
                closes_with_cr: later.closes_with_cr,
                ends_in_break: later.ends_in_break,
            },
        }
    }
}

impl Cut for LineEnds {
    fn of(bytes: &[u8]) -> Self {
        // A line feed right after a carriage return is one break with it, so
        // each such pair is taken from the line feeds and from the carriage
        // returns that end a line alone.
        let (feeds, returns, pairs) = crate::cut_simd::line_marks(bytes);
        LineEnds {
            lf: feeds - pairs,
            crlf: pairs,
            cr: returns - pairs,
            len: bytes.len() as u64,
            opens_with_lf: bytes.first() == Some(&b'\n'),
            closes_with_cr: bytes.last() == Some(&b'\r'),
            ends_in_break: matches!(bytes.last(), Some(b'\n' | b'\r')),
        }
    }
}

/// The line ends a byte at a step, which the reading from
/// [`crate::cut_simd::line_marks`] is held to.
#[cfg(test)]
pub(crate) fn line_ends_a_byte_a_step(bytes: &[u8]) -> LineEnds {
    let (mut lf, mut crlf, mut cr) = (0u64, 0u64, 0u64);
    for (i, &c) in bytes.iter().enumerate() {
        match c {
            b'\n' if i > 0 && bytes[i - 1] == b'\r' => crlf += 1,
            b'\n' => lf += 1,
            b'\r' if bytes.get(i + 1) != Some(&b'\n') => cr += 1,
            _ => {}
        }
    }
    LineEnds {
        lf,
        crlf,
        cr,
        len: bytes.len() as u64,
        opens_with_lf: bytes.first() == Some(&b'\n'),
        closes_with_cr: bytes.last() == Some(&b'\r'),
        ends_in_break: matches!(bytes.last(), Some(b'\n' | b'\r')),
    }
}

/// Each listed profile, a monoid over tokens, as a monoid over chunks: the
/// same identity and the same join.
macro_rules! profile_monoid {
    ($($profile:ty),* $(,)?) => {
        $(
            impl Monoid for $profile {
                fn identity() -> Self {
                    AxisProfile::identity()
                }

                fn join(&self, later: &Self) -> Self {
                    self.combine(later)
                }
            }
        )*
    };
}

profile_monoid!(MagnitudeProfile, StressProfile, SpectralProfile, EchoProfile, ObservationProfile, SeamProfile, FlowProfile, SelfRefProfile, NumberProfile, IndentProfile, BracketProfile, CopyProfile, SurprisalProfile, crate::event_time::EventTime, crate::siblings::Agreement, crate::record_orbit::RecordOrbits, LeanProfile, Fluctuation);

/// The pyramid over the whole chunks of `bytes`, whose lex is `toks`: each
/// chunk's reading is the fold of `of` over the significant tokens that start
/// in it, the chunks read across the cores. `of` reads a token by its index in
/// `toks`. The tokens past the last whole chunk have no reading kept.
pub(crate) fn token_pyramid<C: Monoid + AxisProfile>(bytes: &[u8], toks: &[Token], of: impl Fn(usize, &Token) -> C + Sync) -> Pyramid<C> {
    token_pyramid_adding(bytes, toks, |reading: &mut C, i, t| reading.absorb(&of(i, t)))
}

/// [`token_pyramid`] with each token joined by `add` onto the reading of the
/// chunk it starts in, given that reading, the token's index in `toks` and the
/// token.
fn token_pyramid_adding<C: Monoid + AxisProfile>(bytes: &[u8], toks: &[Token], add: impl Fn(&mut C, usize, &Token) + Sync) -> Pyramid<C> {
    let mut first = vec![<C as AxisProfile>::identity(); bytes.len() / CHUNK];
    // A plan counts its items in a u32, and past that the count only sizes how
    // the work is shared, so it stops there.
    let batch = first.len().min(u32::MAX as usize) as u32;
    let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut first, 1, |base, readings| {
        let mut i = toks.partition_point(|t| t.start() < base * CHUNK);
        for (k, reading) in readings.iter_mut().enumerate() {
            let end = (base + k + 1) * CHUNK;
            while i < toks.len() && toks[i].start() < end {
                if toks[i].is_significant() {
                    add(reading, i, &toks[i]);
                }
                i += 1;
            }
        }
    });
    Pyramid::over(first)
}

/// Where a pyramid's leaves are: the whole chunks of the input, or its
/// supertokens, each read over its tile.
#[derive(Clone, Copy)]
pub(crate) enum Leaves<'u> {
    /// Each whole [`CHUNK`] of the input, as [`token_pyramid`] reads them.
    Chunks,
    /// Each supertoken, in stream order, read over its tile as [`tile_spans`]
    /// gives it.
    Units(&'u [crate::supertoken::SuperToken]),
}

/// The pyramid at `leaves` of the significant tokens of `toks`, the lex of
/// `bytes`, each read by `of`: [`token_pyramid`] over the chunks, and over the
/// units' tiles [`crate::profile::fold_tiles_across_cores_with`], each unit's
/// reading the fold of `of` over the significant tokens that start in its tile,
/// so any run of consecutive units reads as a run of the pyramid.
pub(crate) fn leaves_pyramid<C: Monoid + AxisProfile>(bytes: &[u8], toks: &[Token], leaves: Leaves<'_>, of: impl Fn(usize, &Token) -> C + Sync) -> Pyramid<C> {
    match leaves {
        Leaves::Chunks => token_pyramid(bytes, toks, of),
        Leaves::Units(units) => Pyramid::over(crate::profile::fold_tiles_across_cores_with(units, toks, bytes.len(), of)),
    }
}

/// The reading of the significant tokens of `toks` that start in
/// `start..end`, from `pyramid`, made by [`token_pyramid`] over the same lex
/// with the same `of`: the kept readings of the whole chunks inside the span,
/// between the tokens at its two ends, which are the only ones read.
#[cfg(test)]
pub(crate) fn token_span<C: Monoid>(pyramid: &Pyramid<C>, toks: &[Token], start: usize, end: usize, of: impl Fn(usize, &Token) -> C) -> C {
    let fold = |from: usize, to: usize| {
        let lo = toks.partition_point(|t| t.start() < from);
        let hi = toks.partition_point(|t| t.start() < to);
        (lo..hi).filter(|&i| toks[i].is_significant()).fold(C::identity(), |joined, i| joined.join(&of(i, &toks[i])))
    };
    let lo = start.div_ceil(CHUNK);
    let hi = (end / CHUNK).min(pyramid.chunks());
    if lo >= hi {
        return fold(start, end);
    }
    fold(start, lo * CHUNK).join(&pyramid.run(lo, hi)).join(&fold(hi * CHUNK, end))
}

/// The magnitude profile of each chunk or unit: magnitudes read from each
/// token's own bytes, as the profile reads them.
pub(crate) fn magnitude_pyramid(bytes: &[u8], toks: &[Token], leaves: Leaves<'_>) -> Pyramid<MagnitudeProfile> {
    let ctx = AxisCtx::new(bytes);
    leaves_pyramid(bytes, toks, leaves, |i, t| MagnitudeProfile::of_token(i, t, &ctx))
}

/// The number profile of each chunk or unit: the numbers read from each
/// token's own bytes, joined onto the reading of the chunk or the tile it is
/// in with no reading made of the token alone.
pub(crate) fn number_pyramid(bytes: &[u8], toks: &[Token], leaves: Leaves<'_>) -> Pyramid<NumberProfile> {
    let add = |reading: &mut NumberProfile, _i: usize, t: &Token| reading.add_unit(t.kind, &bytes[t.span()]);
    match leaves {
        Leaves::Chunks => token_pyramid_adding(bytes, toks, add),
        Leaves::Units(units) => Pyramid::over(crate::profile::fold_tiles_across_cores_adding(units, toks, bytes.len(), add)),
    }
}

/// How many bytes a pyramid of number profiles takes: its readings, and the
/// digits each step past two to the 64th holds.
pub(crate) fn numbers_bytes(pyramid: &Pyramid<NumberProfile>) -> usize {
    pyramid.size() + pyramid.levels.iter().flatten().map(NumberProfile::held).sum::<usize>()
}

/// The stress profile of each chunk or unit, over `field`, the bracket depths
/// of `significant`, the significant tokens of the lex `toks`, the depths a
/// token reads in the whole lex too.
pub(crate) fn stress_pyramid(bytes: &[u8], toks: &[Token], field: &StressField, significant: &[Token], leaves: Leaves<'_>) -> Pyramid<StressProfile> {
    let ctx = AxisCtx { stress: Some((field, significant)), ..AxisCtx::new(bytes) };
    leaves_pyramid(bytes, toks, leaves, |i, t| StressProfile::of_token(i, t, &ctx))
}

/// The spectral profile of each chunk or unit, over `field`, the spectral
/// field of the bytes.
pub(crate) fn spectral_pyramid(bytes: &[u8], toks: &[Token], field: &SpectralField, leaves: Leaves<'_>) -> Pyramid<SpectralProfile> {
    let ctx = AxisCtx { spectral: Some(field), ..AxisCtx::new(bytes) };
    leaves_pyramid(bytes, toks, leaves, |i, t| SpectralProfile::of_token(i, t, &ctx))
}

/// The echo reading of each chunk or unit, over the recurrence of every
/// token's text in the whole input.
pub(crate) fn echo_pyramid(bytes: &[u8], toks: &[Token], leaves: Leaves<'_>) -> Pyramid<EchoProfile> {
    let field = crate::echo::analyze_across_cores(toks, bytes);
    let ctx = AxisCtx { echo: Some(&field), ..AxisCtx::new(bytes) };
    leaves_pyramid(bytes, toks, leaves, |i, t| EchoProfile::of_token(i, t, &ctx))
}

/// The observation profile of each chunk or unit, over `field`, the vantages
/// of the bytes.
pub(crate) fn observation_pyramid(bytes: &[u8], toks: &[Token], field: &ObservationField, leaves: Leaves<'_>) -> Pyramid<ObservationProfile> {
    let ctx = AxisCtx { observation: Some(field), ..AxisCtx::new(bytes) };
    leaves_pyramid(bytes, toks, leaves, |i, t| ObservationProfile::of_token(i, t, &ctx))
}

/// How many bytes an observation field holds.
fn observation_bytes(field: &ObservationField) -> usize {
    field.frames.len() * std::mem::size_of::<crate::observation::ObservationFrame>() + field.contested.len() * std::mem::size_of::<usize>()
}

/// How many bytes a shape field holds.
fn shape_bytes(field: &ShapeField) -> usize {
    field.frames.len() * std::mem::size_of::<crate::shape::ShapeFrame>() + field.boundaries.len() * std::mem::size_of::<usize>()
}

/// How many bytes a magnitude field holds.
fn magnitude_bytes(field: &MagnitudeField) -> usize {
    field.frames.len() * std::mem::size_of::<crate::magnitude::MagnitudeFrame>() + field.jumps.len() * std::mem::size_of::<usize>()
}

/// How many bytes a stress field holds.
fn stress_bytes(field: &StressField) -> usize {
    field.frames.len() * std::mem::size_of::<crate::stress::StressFrame>()
        + (field.peaks.len() + field.fractures.len()) * std::mem::size_of::<usize>()
}

/// How many bytes a flow field holds.
fn flow_bytes(field: &FlowField) -> usize {
    field.frames.len() * std::mem::size_of::<crate::flow::FlowFrame>() + field.reversals.len() * std::mem::size_of::<usize>()
}

/// How many bytes a vector of tokens holds: the vector at its capacity.
fn tokens_bytes(tokens: &Vec<Token>) -> usize {
    tokens.capacity() * std::mem::size_of::<Token>()
}

/// How many bytes a spectral field holds.
fn spectral_bytes(field: &SpectralField) -> usize {
    field.frames.len() * std::mem::size_of::<crate::spectral::SpectralFrame>() + field.boundaries.len() * std::mem::size_of::<usize>()
}

/// How many bytes a seam field holds.
fn seam_bytes(field: &SeamField) -> usize {
    (field.fwd_entropy.len() + field.bwd_entropy.len() + field.boundary.len()) * std::mem::size_of::<f32>()
        + field.cuts.len() * std::mem::size_of::<usize>()
}

/// How many bytes an echo field holds.
fn echo_bytes(field: &EchoField) -> usize {
    field.frames.capacity() * std::mem::size_of::<crate::echo::EchoFrame>()
}

/// How many bytes a relation field holds: its spans, its frames with each
/// frame's enclosure, its edges and its chords.
fn relation_bytes(field: &RelationField) -> usize {
    field.spans.capacity() * std::mem::size_of::<(usize, usize)>()
        + field.frames.capacity() * std::mem::size_of::<crate::relation::RelationFrame>()
        + field.frames.iter().map(|frame| frame.enclosure.capacity() * std::mem::size_of::<usize>()).sum::<usize>()
        + field.edges.capacity() * std::mem::size_of::<crate::relation::Edge>()
        + field.chords.capacity() * std::mem::size_of::<crate::relation::Chord>()
}

/// The reference profile of each chunk or unit: the claims of the runs of
/// digits that start in its significant tokens, read from `field`, the claims
/// of the whole input.
pub(crate) fn reference_pyramid(bytes: &[u8], toks: &[Token], field: &SelfRefField, leaves: Leaves<'_>) -> Pyramid<SelfRefProfile> {
    let ctx = AxisCtx { selfref: Some(field), ..AxisCtx::new(bytes) };
    leaves_pyramid(bytes, toks, leaves, |i, t| SelfRefProfile::of_token(i, t, &ctx))
}

/// How many bytes a field of references holds: its claims.
fn references_bytes(field: &SelfRefField) -> usize {
    field.claims.capacity() * std::mem::size_of::<crate::selfref::Claim>()
}

/// The indentation of each whole chunk of `bytes`, or of each unit's tile:
/// the lines that start in its bytes, each read against the bytes after it.
/// A line is read by the first unit on it.
pub(crate) fn indent_pyramid(bytes: &[u8], leaves: Leaves<'_>) -> Pyramid<IndentProfile> {
    match leaves {
        Leaves::Chunks => Pyramid::over((0..bytes.len() / CHUNK).map(|k| IndentProfile::of_lines(bytes, k * CHUNK, (k + 1) * CHUNK)).collect()),
        Leaves::Units(units) => Pyramid::over(tile_spans(units, bytes.len()).map(|(start, end)| IndentProfile::of_lines(bytes, start, end)).collect()),
    }
}

/// The bracket profile of each chunk or unit, read from the brackets of
/// `toks`, a lex that pairs them, and whether the lexer paired each.
pub(crate) fn bracket_pyramid(bytes: &[u8], toks: &[Token], leaves: Leaves<'_>) -> Pyramid<BracketProfile> {
    let ctx = AxisCtx::new(bytes);
    leaves_pyramid(bytes, toks, leaves, |i, t| BracketProfile::of_token(i, t, &ctx))
}

/// How many bytes a memory reading holds: its two readings and each one's
/// information at every distance.
fn memory_bytes(memory: &crate::dependence::MemoryReading) -> usize {
    std::mem::size_of::<crate::dependence::MemoryReading>()
        + (memory.bytes.information.capacity() + memory.tokens.information.capacity()) * std::mem::size_of::<(u64, f64)>()
}

/// About how many nanoseconds a unit of a fluctuation takes to read: one pass
/// over a megabyte took 16 to 31 ms.
const FLUCTUATION_UNIT_NS: usize = 31;

/// The fluctuation at the token rung of each whole chunk, or of each unit's
/// tile: the values of the significant tokens that start in it, as `units`, the
/// input's token reading, holds them, at their places among the input's
/// significant tokens, the chunks read across the cores. A chunk or tile with no
/// significant token reads as none. The tokens past the last whole chunk have no
/// chunk's reading kept.
pub(crate) fn fluctuation_pyramid(bytes: &[u8], units: &TokenUnits, leaves: Leaves<'_>) -> Pyramid<Fluctuation> {
    let read = |start: usize, end: usize| {
        let places = units.places(start, end);
        if places.is_empty() { <Fluctuation as AxisProfile>::identity() } else { units.fluctuation(places) }
    };
    match leaves {
        Leaves::Chunks => Pyramid::over(crate::filled::made_taking(bytes.len() / CHUNK, CHUNK * FLUCTUATION_UNIT_NS, |k| read(k * CHUNK, (k + 1) * CHUNK))),
        Leaves::Units(tiles) => Pyramid::over(tile_spans(tiles, bytes.len()).map(|(start, end)| read(start, end)).collect()),
    }
}

/// The reading of the bytes `start..end` from `pyramid`, kept over the input's
/// whole chunks: the kept readings of the whole chunks inside the span, between
/// `read`'s readings of the parts at its two ends, which are the only parts
/// read.
fn span_of_chunks<C: Monoid>(pyramid: &Pyramid<C>, start: usize, end: usize, read: impl Fn(usize, usize) -> C) -> C {
    let lo = start.div_ceil(CHUNK);
    let hi = (end / CHUNK).min(pyramid.chunks());
    if lo >= hi {
        return read(start, end);
    }
    Monoid::join(&Monoid::join(&read(start, lo * CHUNK), &pyramid.run(lo, hi)), &read(hi * CHUNK, end))
}

/// The fluctuation at the byte rung of each whole chunk, or of each unit's
/// tile: its bytes, each less 128, at their places in the input, the chunks read
/// across the cores. The bytes past the last whole chunk have no chunk's reading
/// kept.
pub(crate) fn byte_fluctuation_pyramid(bytes: &[u8], leaves: Leaves<'_>) -> Pyramid<Fluctuation> {
    match leaves {
        Leaves::Chunks => Pyramid::over(crate::filled::made_taking(bytes.len() / CHUNK, CHUNK * FLUCTUATION_UNIT_NS, |k| Fluctuation::of_byte_span(bytes, k * CHUNK, (k + 1) * CHUNK))),
        Leaves::Units(tiles) => Pyramid::over(tile_spans(tiles, bytes.len()).map(|(start, end)| Fluctuation::of_byte_span(bytes, start, end)).collect()),
    }
}

/// The copy profile of each whole chunk of the input `field` was read from, or
/// of each unit's tile, read from its bytes alone: whitespace repeats as
/// content does.
pub(crate) fn copy_pyramid(field: &CopyField, leaves: Leaves<'_>) -> Pyramid<CopyProfile> {
    match leaves {
        Leaves::Chunks => Pyramid::over((0..field.lengths.len() / CHUNK).map(|k| field.profile(k * CHUNK, (k + 1) * CHUNK)).collect()),
        Leaves::Units(units) => Pyramid::over(tile_spans(units, field.lengths.len()).map(|(start, end)| field.profile(start, end)).collect()),
    }
}

/// How many bytes a copy field holds: each byte's copy length and source, and
/// the parse's phrases.
fn copy_bytes(field: &CopyField) -> usize {
    (field.lengths.capacity() + field.sources.capacity() + field.phrases.capacity()) * std::mem::size_of::<u32>()
}

/// The surprisal profile of each whole chunk of the input `field` was read
/// from, or of each unit's tile.
pub(crate) fn surprisal_pyramid(field: &SurprisalField, leaves: Leaves<'_>) -> Pyramid<SurprisalProfile> {
    match leaves {
        Leaves::Chunks => Pyramid::over((0..field.costs.len() / CHUNK).map(|k| field.profile(k * CHUNK, (k + 1) * CHUNK)).collect()),
        Leaves::Units(units) => Pyramid::over(tile_spans(units, field.costs.len()).map(|(start, end)| field.profile(start, end)).collect()),
    }
}

/// The significant tokens of `toks`, the stream the token axes read, in a
/// vector of their count exactly: a lattice keeps it, and counts what it keeps
/// at the vector's capacity.
fn significant(toks: &[Token]) -> Vec<Token> {
    let mut out = Vec::with_capacity(toks.iter().filter(|t| t.is_significant()).count());
    out.extend(toks.iter().copied().filter(Token::is_significant));
    out
}

/// The seam profile of each chunk or unit, over `field`, the seam field of
/// the bytes.
pub(crate) fn seam_pyramid(bytes: &[u8], toks: &[Token], field: &SeamField, leaves: Leaves<'_>) -> Pyramid<SeamProfile> {
    let ctx = AxisCtx { seam: Some(field), ..AxisCtx::new(bytes) };
    leaves_pyramid(bytes, toks, leaves, |i, t| SeamProfile::of_token(i, t, &ctx))
}

/// The lean of each chunk or unit at the token rung, over `field`, the seam
/// field of the bytes: each significant token's lean at its first byte.
pub(crate) fn lean_pyramid(bytes: &[u8], toks: &[Token], field: &SeamField, leaves: Leaves<'_>) -> Pyramid<LeanProfile> {
    let ctx = AxisCtx { seam: Some(field), ..AxisCtx::new(bytes) };
    leaves_pyramid(bytes, toks, leaves, |i, t| LeanProfile::of_token(i, t, &ctx))
}

/// The lean at the byte rung of each whole chunk, or of each unit over its
/// tile, over `field`, the seam field of the bytes: each byte's own lean, the
/// chunks read across the cores. The bytes past the last whole chunk have no
/// chunk's reading kept.
pub(crate) fn byte_lean_pyramid(field: &SeamField, leaves: Leaves<'_>) -> Pyramid<LeanProfile> {
    match leaves {
        Leaves::Chunks => {
            let mut first = vec![LeanProfile::default(); field.len / CHUNK];
            // A plan counts its items in a u32, and past that the count only
            // sizes how the work is shared, so it stops there.
            let batch = first.len().min(u32::MAX as usize) as u32;
            let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
            flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut first, 1, |base, readings| {
                for (k, reading) in readings.iter_mut().enumerate() {
                    let at = (base + k) * CHUNK;
                    *reading = LeanProfile::of_field(field, at, at + CHUNK);
                }
            });
            Pyramid::over(first)
        }
        Leaves::Units(units) => Pyramid::over(tile_spans(units, field.len).map(|(start, end)| LeanProfile::of_field(field, start, end)).collect()),
    }
}

/// The flow profile of each chunk or unit, over the flow of magnitude along
/// the whole lex, as the rolling context reads it, the flow read across the
/// cores.
pub(crate) fn flow_pyramid(bytes: &[u8], toks: &[Token], leaves: Leaves<'_>) -> Pyramid<FlowProfile> {
    let field = crate::flow::analyze_across_cores(toks, bytes);
    let ctx = AxisCtx { flow: Some((&field, toks)), ..AxisCtx::new(bytes) };
    leaves_pyramid(bytes, toks, leaves, |i, t| FlowProfile::of_token(i, t, &ctx))
}

/// The cells of a lattice that keep the readings here, each in a cell of its
/// own made on its first need. [`crate::lattice::Lattice::keeps`] reads each
/// cell's flag from them.
pub(crate) struct Cells {
    pub(super) byte_counts: Kept<Pyramid<ByteCounts>>,
    pub(super) line_ends: Kept<Pyramid<LineEnds>>,
    /// Each axis's profiles over the whole chunks in the first place, and
    /// over the role cut's units' tiles in the second; a text layer's are in
    /// [`Cells::layers`].
    pub(super) magnitude: [Kept<Pyramid<MagnitudeProfile>>; 2],
    pub(super) stress: [Kept<Pyramid<StressProfile>>; 2],
    pub(super) spectral: [Kept<Pyramid<SpectralProfile>>; 2],
    pub(super) echo: [Kept<Pyramid<EchoProfile>>; 2],
    pub(super) observation: [Kept<Pyramid<ObservationProfile>>; 2],
    pub(super) seam: [Kept<Pyramid<SeamProfile>>; 2],
    pub(super) flow: [Kept<Pyramid<FlowProfile>>; 2],
    pub(super) numbers: [Kept<Pyramid<NumberProfile>>; 2],
    /// The lean read over the significant tokens.
    pub(super) lean: [Kept<Pyramid<LeanProfile>>; 2],
    /// The lean read over the bytes.
    pub(super) byte_lean: [Kept<Pyramid<LeanProfile>>; 2],
    pub(super) observation_field: Kept<Arc<ObservationField>>,
    pub(super) shape_field: Kept<Arc<ShapeField>>,
    pub(super) magnitude_field: Kept<Arc<MagnitudeField>>,
    pub(super) stress_field: Kept<Arc<StressField>>,
    pub(super) flow_field: Kept<Arc<FlowField>>,
    pub(super) spectral_field: Kept<Arc<SpectralField>>,
    pub(super) seam_field: Kept<Arc<SeamField>>,
    pub(super) echo_field: Kept<Arc<EchoField>>,
    pub(super) relation_field: Kept<Arc<RelationField>>,
    /// The relation axis's numbers, which no field is made for.
    pub(super) relation_report: Kept<RelationReport>,
    pub(super) references: [Kept<Pyramid<SelfRefProfile>>; 2],
    pub(super) references_field: Kept<Arc<SelfRefField>>,
    pub(super) indentation: [Kept<Pyramid<IndentProfile>>; 2],
    pub(super) brackets: [Kept<Pyramid<BracketProfile>>; 2],
    /// What the input remembers over its bytes and its tokens.
    pub(super) memory: Kept<Arc<crate::dependence::MemoryReading>>,
    /// The memory reading's units and values of the significant tokens, which
    /// its readings of tokens are read from.
    pub(super) token_units: Kept<Arc<TokenUnits>>,
    /// The memory axis's fluctuation read over the significant tokens' values.
    pub(super) fluctuation: [Kept<Pyramid<Fluctuation>>; 2],
    /// The memory axis's fluctuation read over the bytes.
    pub(super) byte_fluctuation: [Kept<Pyramid<Fluctuation>>; 2],
    /// The copy profiles at each rung and the copy field, none for an input a
    /// suffix array of 32-bit entries cannot index.
    pub(super) copies: [Kept<Option<Pyramid<CopyProfile>>>; 2],
    pub(super) copy_field: Kept<Option<Arc<CopyField>>>,
    /// The surprisal profiles at each rung and the surprisal field, none for
    /// an input too large for 32-bit counts.
    pub(super) surprisals: [Kept<Option<Pyramid<SurprisalProfile>>>; 2],
    pub(super) surprisal_field: Kept<Option<Arc<SurprisalField>>>,
    /// The gravity readings at each grain, in the places [`grain_place`] gives.
    pub(super) gravity: [Kept<Arc<Readings>>; 3],
    /// The significant tokens of the input's lex, which every field of tokens
    /// here is read from and answers for a byte with.
    pub(super) significant: Kept<Arc<Vec<Token>>>,
    /// The supertokens of the input's lex, which the profiles at the
    /// supertoken grain are read over.
    pub(super) units: Kept<Arc<Vec<crate::supertoken::SuperToken>>>,
    /// Each text layer's readings, in the places [`layer_place`] gives. The
    /// cells of every text layer are made together, the first time a reading
    /// at any text layer is asked for.
    pub(super) layers: OnceLock<Box<[LayerCells; TEXT_LAYERS]>>,
}

/// Where a grain's gravity readings are kept among the three.
fn grain_place(grain: Grain) -> usize {
    match grain {
        Grain::Byte => 0,
        Grain::Token => 1,
        Grain::Super => 2,
    }
}

/// Where an axis's profiles are read: over the whole chunks, or over units,
/// each read over its tile, the role cut's or a text layer's. The byte and
/// token grains read the chunks and the supertoken grain the role cut, so a
/// [`Grain`] names a rung, and a [`TextLayer`] names its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rung {
    /// Each whole chunk of the input.
    Chunks,
    /// The role cut's units, as [`crate::supertoken::supertokens_from`] reads
    /// them.
    Role,
    /// A text layer's units, as [`crate::supertoken::text_units`] reads them.
    Text(TextLayer),
}

impl From<Grain> for Rung {
    fn from(grain: Grain) -> Rung {
        match grain {
            Grain::Byte | Grain::Token => Rung::Chunks,
            Grain::Super => Rung::Role,
        }
    }
}

impl From<TextLayer> for Rung {
    fn from(layer: TextLayer) -> Rung {
        Rung::Text(layer)
    }
}

impl Rung {
    /// The rung of `layer`'s units, where a lattice keeps that layer's
    /// readings: the role cut's and each text layer's. A partition and a
    /// lens's records have none, their units the caller's own.
    #[must_use]
    pub fn of_layer(layer: &crate::supertoken::UnitLayer) -> Option<Rung> {
        use crate::supertoken::UnitLayer;
        match layer {
            UnitLayer::Role => Some(Rung::Role),
            UnitLayer::Text(text) => Some(Rung::Text(*text)),
            UnitLayer::Partition(_) | UnitLayer::Records(_) => None,
        }
    }
}

/// How many text layers a lattice keeps readings for, each in the place
/// [`layer_place`] gives.
const TEXT_LAYERS: usize = 21;

/// Where a text layer's readings are kept among the [`TEXT_LAYERS`]: the
/// lines, the paragraphs and the document first, then the sentences under
/// each of their six rules, then the clauses under each of their twelve.
const fn layer_place(layer: TextLayer) -> usize {
    match layer {
        TextLayer::Lines => 0,
        TextLayer::Paragraphs => 1,
        TextLayer::Document => 2,
        TextLayer::Sentences(rule) => 3 + rule_place(rule),
        TextLayer::Clauses(rule, ClauseEnd::EveryMark) => 9 + 2 * rule_place(rule),
        TextLayer::Clauses(rule, ClauseEnd::StrongMarks) => 10 + 2 * rule_place(rule),
    }
}

/// Where a sentence rule is among the six: its marks' rule, then its line
/// ends' rule.
const fn rule_place(rule: SentenceRule) -> usize {
    let marks = match rule.marks {
        SentenceEnd::Marks => 0,
        SentenceEnd::MarksThenNoLowercase => 1,
        SentenceEnd::MarksNotAbbreviated => 2,
    };
    let line_ends = match rule.line_ends {
        LineEnd::Never => 0,
        LineEnd::BeforeNoLowercase => 1,
    };
    2 * marks + line_ends
}

/// The cell `$read`'s lattice keeps the readings `$field` at the rung `$at`
/// in, and the one `$read` keeps them in for itself where the lattice keeps
/// none.
macro_rules! rung_cells {
    ($read:expr, $at:expr, $field:ident) => {
        match $at {
            Rung::Chunks => (&$read.cells().$field[0], &$read.owned().$field[0]),
            Rung::Role => (&$read.cells().$field[1], &$read.owned().$field[1]),
            Rung::Text(layer) => (&$read.layer_cells(layer).$field, &$read.layer_owned(layer).$field),
        }
    };
}

/// The cell `$cells` keeps the readings `$field` at the rung `$at` in, where
/// it has one: a text layer has its cells once any reading of a text layer
/// was asked for.
macro_rules! kept_cell {
    ($cells:expr, $at:expr, $field:ident) => {
        match $at {
            Rung::Chunks => Some(&$cells.$field[0]),
            Rung::Role => Some(&$cells.$field[1]),
            Rung::Text(layer) => $cells.layers.get().map(|layers| &layers[layer_place(layer)].$field),
        }
    };
}

/// The cells a lattice keeps one text layer's readings in: its units, each
/// axis's profiles over their tiles, and the gravity readings over them.
#[derive(Default)]
pub(crate) struct LayerCells {
    pub(super) units: Kept<Arc<Vec<crate::supertoken::SuperToken>>>,
    pub(super) magnitude: Kept<Pyramid<MagnitudeProfile>>,
    pub(super) stress: Kept<Pyramid<StressProfile>>,
    pub(super) spectral: Kept<Pyramid<SpectralProfile>>,
    pub(super) echo: Kept<Pyramid<EchoProfile>>,
    pub(super) observation: Kept<Pyramid<ObservationProfile>>,
    pub(super) seam: Kept<Pyramid<SeamProfile>>,
    pub(super) flow: Kept<Pyramid<FlowProfile>>,
    pub(super) numbers: Kept<Pyramid<NumberProfile>>,
    pub(super) lean: Kept<Pyramid<LeanProfile>>,
    pub(super) byte_lean: Kept<Pyramid<LeanProfile>>,
    pub(super) references: Kept<Pyramid<SelfRefProfile>>,
    pub(super) indentation: Kept<Pyramid<IndentProfile>>,
    pub(super) brackets: Kept<Pyramid<BracketProfile>>,
    pub(super) fluctuation: Kept<Pyramid<Fluctuation>>,
    pub(super) byte_fluctuation: Kept<Pyramid<Fluctuation>>,
    pub(super) copies: Kept<Option<Pyramid<CopyProfile>>>,
    pub(super) surprisals: Kept<Option<Pyramid<SurprisalProfile>>>,
    pub(super) gravity: Kept<Arc<Readings>>,
}

impl LayerCells {
    /// Drop every reading kept into `readers`, the lattice's: whether any was
    /// kept.
    fn drop_into(&self, readers: &Readers) -> bool {
        [
            self.units.drop_into(readers).is_some(),
            self.magnitude.drop_into(readers).is_some(),
            self.stress.drop_into(readers).is_some(),
            self.spectral.drop_into(readers).is_some(),
            self.echo.drop_into(readers).is_some(),
            self.observation.drop_into(readers).is_some(),
            self.seam.drop_into(readers).is_some(),
            self.flow.drop_into(readers).is_some(),
            self.numbers.drop_into(readers).is_some(),
            self.lean.drop_into(readers).is_some(),
            self.byte_lean.drop_into(readers).is_some(),
            self.references.drop_into(readers).is_some(),
            self.indentation.drop_into(readers).is_some(),
            self.brackets.drop_into(readers).is_some(),
            self.fluctuation.drop_into(readers).is_some(),
            self.byte_fluctuation.drop_into(readers).is_some(),
            self.copies.drop_into(readers).is_some(),
            self.surprisals.drop_into(readers).is_some(),
            self.gravity.drop_into(readers).is_some(),
        ]
        .contains(&true)
    }

    /// How many bytes the kept readings take, read through `reading`, a guard
    /// of the lattice's readers.
    fn size(&self, reading: &Reading<'_>) -> usize {
        // SAFETY: `reading` is a guard of the readers every drop of these cells
        // goes into, by this function's contract with its one caller.
        unsafe {
            self.units.get(reading).map_or(0, |units| units_bytes(units))
                + self.magnitude.get(reading).map_or(0, Pyramid::size)
                + self.stress.get(reading).map_or(0, Pyramid::size)
                + self.spectral.get(reading).map_or(0, Pyramid::size)
                + self.echo.get(reading).map_or(0, Pyramid::size)
                + self.observation.get(reading).map_or(0, Pyramid::size)
                + self.seam.get(reading).map_or(0, Pyramid::size)
                + self.flow.get(reading).map_or(0, Pyramid::size)
                + self.numbers.get(reading).map_or(0, numbers_bytes)
                + self.lean.get(reading).map_or(0, Pyramid::size)
                + self.byte_lean.get(reading).map_or(0, Pyramid::size)
                + self.references.get(reading).map_or(0, Pyramid::size)
                + self.indentation.get(reading).map_or(0, Pyramid::size)
                + self.brackets.get(reading).map_or(0, Pyramid::size)
                + self.fluctuation.get(reading).map_or(0, Pyramid::size)
                + self.byte_fluctuation.get(reading).map_or(0, Pyramid::size)
                + self.copies.get(reading).and_then(Option::as_ref).map_or(0, Pyramid::size)
                + self.surprisals.get(reading).and_then(Option::as_ref).map_or(0, Pyramid::size)
                + self.gravity.get(reading).map_or(0, |readings| readings.size())
        }
    }
}

/// What one read has of a text layer's readings where the memory limit keeps
/// none of them.
#[derive(Default)]
pub(crate) struct LayerOwned {
    units: SetOnce<Arc<Vec<crate::supertoken::SuperToken>>>,
    magnitude: SetOnce<Pyramid<MagnitudeProfile>>,
    stress: SetOnce<Pyramid<StressProfile>>,
    spectral: SetOnce<Pyramid<SpectralProfile>>,
    echo: SetOnce<Pyramid<EchoProfile>>,
    observation: SetOnce<Pyramid<ObservationProfile>>,
    seam: SetOnce<Pyramid<SeamProfile>>,
    flow: SetOnce<Pyramid<FlowProfile>>,
    numbers: SetOnce<Pyramid<NumberProfile>>,
    lean: SetOnce<Pyramid<LeanProfile>>,
    byte_lean: SetOnce<Pyramid<LeanProfile>>,
    references: SetOnce<Pyramid<SelfRefProfile>>,
    indentation: SetOnce<Pyramid<IndentProfile>>,
    brackets: SetOnce<Pyramid<BracketProfile>>,
    fluctuation: SetOnce<Pyramid<Fluctuation>>,
    byte_fluctuation: SetOnce<Pyramid<Fluctuation>>,
    copies: SetOnce<Option<Pyramid<CopyProfile>>>,
    surprisals: SetOnce<Option<Pyramid<SurprisalProfile>>>,
    gravity: SetOnce<Arc<Readings>>,
}

impl Cells {
    /// No reading kept.
    pub(crate) const fn new() -> Cells {
        Cells {
            echo_field: Kept::new(),
            relation_field: Kept::new(),
            relation_report: Kept::new(),
            references: [const { Kept::new() }; 2],
            references_field: Kept::new(),
            indentation: [const { Kept::new() }; 2],
            brackets: [const { Kept::new() }; 2],
            memory: Kept::new(),
            token_units: Kept::new(),
            fluctuation: [const { Kept::new() }; 2],
            byte_fluctuation: [const { Kept::new() }; 2],
            copies: [const { Kept::new() }; 2],
            copy_field: Kept::new(),
            surprisals: [const { Kept::new() }; 2],
            surprisal_field: Kept::new(),
            gravity: [const { Kept::new() }; 3],
            byte_counts: Kept::new(),
            line_ends: Kept::new(),
            magnitude: [const { Kept::new() }; 2],
            stress: [const { Kept::new() }; 2],
            spectral: [const { Kept::new() }; 2],
            echo: [const { Kept::new() }; 2],
            observation: [const { Kept::new() }; 2],
            seam: [const { Kept::new() }; 2],
            flow: [const { Kept::new() }; 2],
            numbers: [const { Kept::new() }; 2],
            lean: [const { Kept::new() }; 2],
            byte_lean: [const { Kept::new() }; 2],
            observation_field: Kept::new(),
            shape_field: Kept::new(),
            magnitude_field: Kept::new(),
            stress_field: Kept::new(),
            flow_field: Kept::new(),
            spectral_field: Kept::new(),
            seam_field: Kept::new(),
            significant: Kept::new(),
            units: Kept::new(),
            layers: OnceLock::new(),
        }
    }

    /// The text layers' cells, where any reading of a text layer was asked
    /// for.
    pub(super) fn text_layers(&self) -> impl Iterator<Item = &LayerCells> {
        self.layers.get().into_iter().flat_map(|layers| layers.iter())
    }

    /// Drop every reading kept into `readers`, the lattice's: whether any was
    /// kept.
    pub(crate) fn drop_into(&self, readers: &Readers) -> bool {
        let mut any = [
            self.byte_counts.drop_into(readers).is_some(),
            self.line_ends.drop_into(readers).is_some(),
            self.observation_field.drop_into(readers).is_some(),
            self.shape_field.drop_into(readers).is_some(),
            self.magnitude_field.drop_into(readers).is_some(),
            self.stress_field.drop_into(readers).is_some(),
            self.flow_field.drop_into(readers).is_some(),
            self.spectral_field.drop_into(readers).is_some(),
            self.seam_field.drop_into(readers).is_some(),
            self.echo_field.drop_into(readers).is_some(),
            self.relation_field.drop_into(readers).is_some(),
            self.relation_report.drop_into(readers).is_some(),
            self.references_field.drop_into(readers).is_some(),
            self.memory.drop_into(readers).is_some(),
            self.token_units.drop_into(readers).is_some(),
            self.copy_field.drop_into(readers).is_some(),
            self.surprisal_field.drop_into(readers).is_some(),
        ]
        .contains(&true);
        for at in 0..2 {
            any |= [
                self.magnitude[at].drop_into(readers).is_some(),
                self.stress[at].drop_into(readers).is_some(),
                self.spectral[at].drop_into(readers).is_some(),
                self.echo[at].drop_into(readers).is_some(),
                self.observation[at].drop_into(readers).is_some(),
                self.seam[at].drop_into(readers).is_some(),
                self.flow[at].drop_into(readers).is_some(),
                self.numbers[at].drop_into(readers).is_some(),
                self.lean[at].drop_into(readers).is_some(),
                self.byte_lean[at].drop_into(readers).is_some(),
                self.references[at].drop_into(readers).is_some(),
                self.indentation[at].drop_into(readers).is_some(),
                self.brackets[at].drop_into(readers).is_some(),
                self.fluctuation[at].drop_into(readers).is_some(),
                self.byte_fluctuation[at].drop_into(readers).is_some(),
                self.copies[at].drop_into(readers).is_some(),
                self.surprisals[at].drop_into(readers).is_some(),
            ]
            .contains(&true);
        }
        for cell in &self.gravity {
            any |= cell.drop_into(readers).is_some();
        }
        any |= self.units.drop_into(readers).is_some();
        any |= self.significant.drop_into(readers).is_some();
        for layer in self.text_layers() {
            any |= layer.drop_into(readers);
        }
        any
    }

    /// How many bytes the kept readings take, read through `reading`, a guard
    /// of the lattice's readers.
    pub(crate) fn size(&self, reading: &Reading<'_>) -> usize {
        // SAFETY: `reading` is a guard of the readers every drop of these cells
        // goes into, by this function's contract with its one caller.
        unsafe {
            let rungs = (0..2)
                .map(|at| {
                    self.magnitude[at].get(reading).map_or(0, Pyramid::size)
                        + self.stress[at].get(reading).map_or(0, Pyramid::size)
                        + self.spectral[at].get(reading).map_or(0, Pyramid::size)
                        + self.echo[at].get(reading).map_or(0, Pyramid::size)
                        + self.observation[at].get(reading).map_or(0, Pyramid::size)
                        + self.seam[at].get(reading).map_or(0, Pyramid::size)
                        + self.flow[at].get(reading).map_or(0, Pyramid::size)
                        + self.numbers[at].get(reading).map_or(0, numbers_bytes)
                        + self.lean[at].get(reading).map_or(0, Pyramid::size)
                        + self.byte_lean[at].get(reading).map_or(0, Pyramid::size)
                        + self.references[at].get(reading).map_or(0, Pyramid::size)
                        + self.indentation[at].get(reading).map_or(0, Pyramid::size)
                        + self.brackets[at].get(reading).map_or(0, Pyramid::size)
                        + self.fluctuation[at].get(reading).map_or(0, Pyramid::size)
                        + self.byte_fluctuation[at].get(reading).map_or(0, Pyramid::size)
                        + self.copies[at].get(reading).and_then(Option::as_ref).map_or(0, Pyramid::size)
                        + self.surprisals[at].get(reading).and_then(Option::as_ref).map_or(0, Pyramid::size)
                })
                .sum::<usize>();
            rungs
                + self.byte_counts.get(reading).map_or(0, Pyramid::size)
                + self.line_ends.get(reading).map_or(0, Pyramid::size)
                + self.observation_field.get(reading).map_or(0, |field| observation_bytes(field))
                + self.shape_field.get(reading).map_or(0, |field| shape_bytes(field))
                + self.magnitude_field.get(reading).map_or(0, |field| magnitude_bytes(field))
                + self.stress_field.get(reading).map_or(0, |field| stress_bytes(field))
                + self.flow_field.get(reading).map_or(0, |field| flow_bytes(field))
                + self.spectral_field.get(reading).map_or(0, |field| spectral_bytes(field))
                + self.seam_field.get(reading).map_or(0, |field| seam_bytes(field))
                + self.echo_field.get(reading).map_or(0, |field| echo_bytes(field))
                + self.relation_field.get(reading).map_or(0, |field| relation_bytes(field))
                + self.relation_report.get(reading).map_or(0, std::mem::size_of_val)
                + self.references_field.get(reading).map_or(0, |field| references_bytes(field))
                + self.memory.get(reading).map_or(0, |memory| memory_bytes(memory))
                + self.token_units.get(reading).map_or(0, |units| units.size())
                + self.copy_field.get(reading).and_then(Option::as_ref).map_or(0, |field| copy_bytes(field))
                + self.surprisal_field.get(reading).and_then(Option::as_ref).map_or(0, |field| field.size())
                + self.gravity.iter().map(|cell| cell.get(reading).map_or(0, |readings| readings.size())).sum::<usize>()
                + self.significant.get(reading).map_or(0, |toks| tokens_bytes(toks))
                + self.units.get(reading).map_or(0, |units| units_bytes(units))
                + self.text_layers().map(|layer| layer.size(reading)).sum::<usize>()
        }
    }
}

/// How many bytes a vector of supertokens holds: the vector at its capacity.
fn units_bytes(units: &Vec<crate::supertoken::SuperToken>) -> usize {
    units.capacity() * std::mem::size_of::<crate::supertoken::SuperToken>()
}

/// What one read holds of the readings here: each one the memory limit keeps
/// none of, the significant tokens the fields of tokens read among them.
#[derive(Default)]
pub(crate) struct Owned {
    byte_counts: SetOnce<Pyramid<ByteCounts>>,
    line_ends: SetOnce<Pyramid<LineEnds>>,
    magnitude: [SetOnce<Pyramid<MagnitudeProfile>>; 2],
    stress: [SetOnce<Pyramid<StressProfile>>; 2],
    spectral: [SetOnce<Pyramid<SpectralProfile>>; 2],
    echo: [SetOnce<Pyramid<EchoProfile>>; 2],
    observation: [SetOnce<Pyramid<ObservationProfile>>; 2],
    seam: [SetOnce<Pyramid<SeamProfile>>; 2],
    flow: [SetOnce<Pyramid<FlowProfile>>; 2],
    numbers: [SetOnce<Pyramid<NumberProfile>>; 2],
    lean: [SetOnce<Pyramid<LeanProfile>>; 2],
    byte_lean: [SetOnce<Pyramid<LeanProfile>>; 2],
    observation_field: SetOnce<Arc<ObservationField>>,
    shape_field: SetOnce<Arc<ShapeField>>,
    magnitude_field: SetOnce<Arc<MagnitudeField>>,
    stress_field: SetOnce<Arc<StressField>>,
    flow_field: SetOnce<Arc<FlowField>>,
    spectral_field: SetOnce<Arc<SpectralField>>,
    seam_field: SetOnce<Arc<SeamField>>,
    echo_field: SetOnce<Arc<EchoField>>,
    relation_field: SetOnce<Arc<RelationField>>,
    relation_report: SetOnce<RelationReport>,
    references: [SetOnce<Pyramid<SelfRefProfile>>; 2],
    references_field: SetOnce<Arc<SelfRefField>>,
    indentation: [SetOnce<Pyramid<IndentProfile>>; 2],
    brackets: [SetOnce<Pyramid<BracketProfile>>; 2],
    memory: SetOnce<Arc<crate::dependence::MemoryReading>>,
    token_units: SetOnce<Arc<TokenUnits>>,
    fluctuation: [SetOnce<Pyramid<Fluctuation>>; 2],
    byte_fluctuation: [SetOnce<Pyramid<Fluctuation>>; 2],
    copies: [SetOnce<Option<Pyramid<CopyProfile>>>; 2],
    copy_field: SetOnce<Option<Arc<CopyField>>>,
    surprisals: [SetOnce<Option<Pyramid<SurprisalProfile>>>; 2],
    surprisal_field: SetOnce<Option<Arc<SurprisalField>>>,
    gravity: [SetOnce<Arc<Readings>>; 3],
    significant: SetOnce<Arc<Vec<Token>>>,
    units: SetOnce<Arc<Vec<crate::supertoken::SuperToken>>>,
    layers: OnceLock<Box<[LayerOwned; TEXT_LAYERS]>>,
}

impl Read<'_, '_> {
    /// How many of each byte value each chunk holds, made across the cores on
    /// the first ask.
    #[must_use]
    pub fn byte_counts(&self) -> &Pyramid<ByteCounts> {
        self.kept_or_made(&self.cells().byte_counts, &self.owned().byte_counts, || Pyramid::of(self.bytes()), Pyramid::size)
    }

    /// How each chunk's lines end, made across the cores on the first ask.
    #[must_use]
    pub fn line_ends(&self) -> &Pyramid<LineEnds> {
        self.kept_or_made(&self.cells().line_ends, &self.owned().line_ends, || Pyramid::of(self.bytes()), Pyramid::size)
    }

    /// The supertokens of the input's lex, as
    /// [`crate::supertoken::supertokens_from`] reads them, each at its own
    /// span: made on the first ask and kept where they fit the memory limit.
    /// The profiles at the supertoken grain read each over its tile, the unit
    /// and the bytes back to the unit before it. A caller can keep the [`Arc`]
    /// past this read and past the input.
    #[must_use]
    pub fn supertokens(&self) -> &Arc<Vec<crate::supertoken::SuperToken>> {
        self.kept_or_made(
            &self.cells().units,
            &self.owned().units,
            || Arc::new(crate::supertoken::supertokens_from(self.tokens(), self.bytes())),
            |units| units_bytes(units),
        )
    }

    /// The cells the lattice keeps `layer`'s readings in. The cells of every
    /// text layer are made together, the first time a reading at any text
    /// layer is asked for.
    fn layer_cells(&self, layer: TextLayer) -> &LayerCells {
        &self.cells().layers.get_or_init(|| Box::new(std::array::from_fn(|_| LayerCells::default())))[layer_place(layer)]
    }

    /// What this read has of `layer`'s readings where the lattice keeps none
    /// of them.
    fn layer_owned(&self, layer: TextLayer) -> &LayerOwned {
        &self.owned().layers.get_or_init(|| Box::new(std::array::from_fn(|_| LayerOwned::default())))[layer_place(layer)]
    }

    /// The units of the text layer `layer` over the input's lex, as
    /// [`crate::supertoken::text_units`] reads them: made on the first ask and
    /// kept where they fit the memory limit. The profiles over the layer read
    /// each unit over its tile. A caller can keep the [`Arc`] past this read
    /// and past the input.
    #[must_use]
    pub fn text_units(&self, layer: TextLayer) -> &Arc<Vec<crate::supertoken::SuperToken>> {
        self.kept_or_made(
            &self.layer_cells(layer).units,
            &self.layer_owned(layer).units,
            || Arc::new(crate::supertoken::text_units(self.tokens(), self.bytes(), layer)),
            |units| units_bytes(units),
        )
    }

    /// The units the profiles at `at` are read over: the role cut's at
    /// [`Rung::Role`] and a text layer's at [`Rung::Text`], each made on the
    /// first ask; `None` at [`Rung::Chunks`].
    #[must_use]
    pub fn units_at(&self, at: impl Into<Rung>) -> Option<&Arc<Vec<crate::supertoken::SuperToken>>> {
        match at.into() {
            Rung::Chunks => None,
            Rung::Role => Some(self.supertokens()),
            Rung::Text(layer) => Some(self.text_units(layer)),
        }
    }

    /// Where the profiles at `at` have their leaves: the whole chunks, or the
    /// tiles of the role cut's units or of a text layer's.
    fn leaves(&self, at: Rung) -> Leaves<'_> {
        match at {
            Rung::Chunks => Leaves::Chunks,
            Rung::Role => Leaves::Units(self.supertokens()),
            Rung::Text(layer) => Leaves::Units(self.text_units(layer)),
        }
    }

    /// Each chunk's magnitude profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], made on the first ask.
    #[must_use]
    pub fn magnitude_profiles(&self, at: impl Into<Rung>) -> &Pyramid<MagnitudeProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, magnitude);
        self.kept_or_made(cell, own, || magnitude_pyramid(self.bytes(), self.tokens(), self.leaves(at)), Pyramid::size)
    }

    /// Each chunk's stress profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], made on the first ask.
    #[must_use]
    pub fn stress_profiles(&self, at: impl Into<Rung>) -> &Pyramid<StressProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, stress);
        self.kept_or_made(
            cell,
            own,
            || stress_pyramid(self.bytes(), self.tokens(), self.stress_field(), self.significant_tokens(), self.leaves(at)),
            Pyramid::size,
        )
    }

    /// The significant tokens of the input's lex, the ones the magnitude,
    /// stress, flow and shape fields here are read from, which their queries
    /// by byte offset take: made on the first ask, and kept once for all four
    /// where they fit the memory limit. They are made from every token where
    /// those are kept, else from the significant parts a scan kept, with no
    /// lex and no stream of every token made, else from every token, lexed. A
    /// caller can keep the [`Arc`] past this read and past the input, as it can
    /// a field.
    #[must_use]
    pub fn significant_tokens(&self) -> &Arc<Vec<Token>> {
        self.kept_or_made(
            &self.cells().significant,
            &self.owned().significant,
            || {
                Arc::new(match (self.kept_tokens(), self.kept_parts()) {
                    (Some(tokens), _) => significant(tokens),
                    (None, Some(parts)) => crate::lattice::forms::significant_of_parts(parts, self.bytes()),
                    (None, None) => significant(self.tokens()),
                })
            },
            |toks| tokens_bytes(toks),
        )
    }

    /// The magnitude field of the input's significant tokens, as
    /// [`crate::magnitude::analyze`] reads it: read in runs across the cores
    /// on the first ask. A caller can keep the [`Arc`] past this read and past
    /// the input.
    #[must_use]
    pub fn magnitude_field(&self) -> &Arc<MagnitudeField> {
        self.kept_or_made(
            &self.cells().magnitude_field,
            &self.owned().magnitude_field,
            || Arc::new(crate::magnitude::analyze_across_cores(self.significant_tokens(), self.bytes())),
            |field| magnitude_bytes(field),
        )
    }

    /// The stress field of the input's significant tokens, as
    /// [`crate::stress::analyze`] reads it: read in runs across the cores on
    /// the first ask.
    #[must_use]
    pub fn stress_field(&self) -> &Arc<StressField> {
        self.kept_or_made(
            &self.cells().stress_field,
            &self.owned().stress_field,
            || Arc::new(crate::stress::analyze_across_cores(self.significant_tokens(), self.bytes())),
            |field| stress_bytes(field),
        )
    }

    /// Each chunk's spectral profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], made on the first ask.
    #[must_use]
    pub fn spectral_profiles(&self, at: impl Into<Rung>) -> &Pyramid<SpectralProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, spectral);
        self.kept_or_made(cell, own, || spectral_pyramid(self.bytes(), self.tokens(), self.spectral_field(), self.leaves(at)), Pyramid::size)
    }

    /// The spectral field of the bytes, as [`crate::spectral::analyze`] reads
    /// it, on the first ask: each frame carries a decaying state of every byte
    /// before it, so a long input is walked in runs across the cores from guesses
    /// of that state, each run kept only where its guess was the state.
    #[must_use]
    pub fn spectral_field(&self) -> &Arc<SpectralField> {
        self.kept_or_made(
            &self.cells().spectral_field,
            &self.owned().spectral_field,
            || Arc::new(crate::spectral::analyze(self.bytes())),
            |field| spectral_bytes(field),
        )
    }

    /// The spectral field [`Self::spectral_field`] keeps, made on the first ask
    /// by [`crate::spectral::analyze_refusing`], or the system's refusal of the
    /// room its frames take, with nothing kept: detection's field, whose
    /// refusal is noted and not a process ended.
    ///
    /// # Errors
    ///
    /// The refusal of the frames' room, as [`crate::spill::grow`] gives it.
    pub(crate) fn spectral_field_refusing(&self) -> Result<&Arc<SpectralField>, crate::spill::Refused> {
        self.kept_or_tried(
            &self.cells().spectral_field,
            &self.owned().spectral_field,
            || crate::spectral::analyze_refusing(self.bytes()).map(Arc::new),
            |field| spectral_bytes(field),
        )
    }

    /// The flow of magnitude over the input's significant tokens, as
    /// [`crate::flow::analyze`] reads it with
    /// [`Signal::Magnitude`](crate::flow::Signal::Magnitude): read in runs
    /// across the cores on the first ask.
    #[must_use]
    pub fn flow_field(&self) -> &Arc<FlowField> {
        self.kept_or_made(
            &self.cells().flow_field,
            &self.owned().flow_field,
            || Arc::new(crate::flow::analyze_across_cores(self.significant_tokens(), self.bytes())),
            |field| flow_bytes(field),
        )
    }

    /// Each chunk's echo profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], made on the first ask.
    #[must_use]
    pub fn echo_profiles(&self, at: impl Into<Rung>) -> &Pyramid<EchoProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, echo);
        self.kept_or_made(cell, own, || echo_pyramid(self.bytes(), self.tokens(), self.leaves(at)), Pyramid::size)
    }

    /// Each chunk's observation profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], made on the first ask.
    #[must_use]
    pub fn observation_profiles(&self, at: impl Into<Rung>) -> &Pyramid<ObservationProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, observation);
        self.kept_or_made(cell, own, || observation_pyramid(self.bytes(), self.tokens(), self.observation_field(), self.leaves(at)), Pyramid::size)
    }

    /// The observation field of the bytes, as [`crate::observation::analyze`]
    /// reads it: its frames read in runs across the cores on the first ask.
    #[must_use]
    pub fn observation_field(&self) -> &Arc<ObservationField> {
        self.kept_or_made(
            &self.cells().observation_field,
            &self.owned().observation_field,
            || Arc::new(crate::observation::analyze_across_cores(self.bytes())),
            |field| observation_bytes(field),
        )
    }

    /// The shape field of the input's significant tokens, as
    /// [`crate::shape::analyze`] reads it: read in runs across the cores on the
    /// first ask.
    #[must_use]
    pub fn shape_field(&self) -> &Arc<ShapeField> {
        self.kept_or_made(
            &self.cells().shape_field,
            &self.owned().shape_field,
            || Arc::new(crate::shape::analyze_across_cores(self.significant_tokens(), self.bytes())),
            |field| shape_bytes(field),
        )
    }

    /// Each chunk's seam profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], made on the first ask.
    #[must_use]
    pub fn seam_profiles(&self, at: impl Into<Rung>) -> &Pyramid<SeamProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, seam);
        self.kept_or_made(cell, own, || seam_pyramid(self.bytes(), self.tokens(), self.seam_field(), self.leaves(at)), Pyramid::size)
    }

    /// The seam field of the bytes, as [`crate::seam::analyze`] reads it, its
    /// counts and its entropies read across the cores on the first ask.
    #[must_use]
    pub fn seam_field(&self) -> &Arc<SeamField> {
        self.kept_or_made(
            &self.cells().seam_field,
            &self.owned().seam_field,
            || {
                let cfg = crate::seam::SeamConfig::default();
                Arc::new(if crate::seam::reads_across_cores(self.bytes(), &cfg) {
                    crate::seam::read_across_cores(self.bytes(), self.tokens(), &cfg)
                } else {
                    crate::seam::analyze_over(self.bytes(), self.tokens(), &cfg)
                })
            },
            |field| seam_bytes(field),
        )
    }

    /// The seam field [`Self::seam_field`] makes, where it is kept or this
    /// read holds it. None is made here.
    #[must_use]
    pub fn kept_seam_field(&self) -> Option<&Arc<SeamField>> {
        self.kept_only(&self.cells().seam_field, &self.owned().seam_field)
    }

    /// Each chunk's flow profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], made on the first ask.
    #[must_use]
    pub fn flow_profiles(&self, at: impl Into<Rung>) -> &Pyramid<FlowProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, flow);
        self.kept_or_made(cell, own, || flow_pyramid(self.bytes(), self.tokens(), self.leaves(at)), Pyramid::size)
    }

    /// Each chunk's number profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], made on the first ask.
    #[must_use]
    pub fn number_profiles(&self, at: impl Into<Rung>) -> &Pyramid<NumberProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, numbers);
        self.kept_or_made(cell, own, || number_pyramid(self.bytes(), self.tokens(), self.leaves(at)), numbers_bytes)
    }

    /// The number profile of the whole input: the readings of its whole
    /// chunks, from [`Read::number_profiles`], joined to the reading of the
    /// tokens that start past the last of them.
    #[must_use]
    pub fn numbers(&self) -> NumberProfile {
        let pyramid = self.number_profiles(Grain::Byte);
        let toks = self.tokens();
        let past = toks.partition_point(|t| t.start() < pyramid.chunks() * CHUNK);
        let tail: NumberProfile = crate::profile::fold_tokens(past, &toks[past..], &AxisCtx::new(self.bytes()));
        if pyramid.chunks() == 0 { tail } else { pyramid.run(0, pyramid.chunks()).combine(&tail) }
    }

    /// Each chunk's lean over its significant tokens at [`Rung::Chunks`], or
    /// each unit's over its tile at [`Rung::Role`] or [`Rung::Text`], from the
    /// seam field of the bytes: each token's lean at its first byte, made on
    /// the first ask.
    #[must_use]
    pub fn lean_profiles(&self, at: impl Into<Rung>) -> &Pyramid<LeanProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, lean);
        self.kept_or_made(cell, own, || lean_pyramid(self.bytes(), self.tokens(), self.seam_field(), self.leaves(at)), Pyramid::size)
    }

    /// Each whole chunk's lean over its bytes at [`Rung::Chunks`], or each
    /// unit's over its tile at [`Rung::Role`] or [`Rung::Text`], from the seam
    /// field of the bytes: each byte's own lean, the chunks made across the
    /// cores, on the first ask.
    #[must_use]
    pub fn byte_lean_profiles(&self, at: impl Into<Rung>) -> &Pyramid<LeanProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, byte_lean);
        self.kept_or_made(cell, own, || byte_lean_pyramid(self.seam_field(), self.leaves(at)), Pyramid::size)
    }

    /// The echo field of the input's lex under the default settings, made on
    /// the first ask over every token and kept where it fits the memory limit.
    /// A caller can keep the [`Arc`] past this read and past the input.
    #[must_use]
    pub fn echo_field(&self) -> &Arc<EchoField> {
        self.kept_or_made(
            &self.cells().echo_field,
            &self.owned().echo_field,
            || Arc::new(crate::echo::analyze_across_cores(self.tokens(), self.bytes())),
            |field| echo_bytes(field),
        )
    }

    /// The relation field of the input's lex, made on the first ask over
    /// every token and kept where it fits the memory limit. A caller can keep
    /// the [`Arc`] past this read and past the input.
    #[must_use]
    pub fn relation_field(&self) -> &Arc<RelationField> {
        self.kept_or_made(
            &self.cells().relation_field,
            &self.owned().relation_field,
            || Arc::new(crate::relation::analyze_across_cores(self.tokens(), self.bytes())),
            |field| relation_bytes(field),
        )
    }

    /// The relation axis's numbers over the input's lex, read across the cores
    /// on the first ask with no field made, and kept where they fit the memory
    /// limit.
    #[must_use]
    pub fn relation_report(&self) -> &RelationReport {
        self.kept_or_made(
            &self.cells().relation_report,
            &self.owned().relation_report,
            || crate::relation::report(self.tokens(), self.bytes()),
            std::mem::size_of_val,
        )
    }

    /// The claims of the runs of digits in the input, each read against the
    /// whole input, made on the first ask and kept where they fit the memory
    /// limit.
    #[must_use]
    pub fn references_field(&self) -> &Arc<SelfRefField> {
        self.kept_or_made(
            &self.cells().references_field,
            &self.owned().references_field,
            || Arc::new(crate::selfref::analyze(self.tokens(), self.bytes())),
            |field| references_bytes(field),
        )
    }

    /// Each chunk's reference profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], read over [`Read::references_field`]
    /// and made on the first ask.
    #[must_use]
    pub fn reference_profiles(&self, at: impl Into<Rung>) -> &Pyramid<SelfRefProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, references);
        self.kept_or_made(cell, own, || reference_pyramid(self.bytes(), self.tokens(), self.references_field(), self.leaves(at)), Pyramid::size)
    }

    /// The reference profile of the whole input: the readings of its whole
    /// chunks, from [`Read::reference_profiles`], joined to the reading of the
    /// tokens that start past the last of them.
    #[must_use]
    pub fn references(&self) -> SelfRefProfile {
        let pyramid = self.reference_profiles(Grain::Byte);
        let toks = self.tokens();
        let past = toks.partition_point(|t| t.start() < pyramid.chunks() * CHUNK);
        let ctx = AxisCtx { selfref: Some(self.references_field()), ..AxisCtx::new(self.bytes()) };
        let tail: SelfRefProfile = crate::profile::fold_tokens(past, &toks[past..], &ctx);
        if pyramid.chunks() == 0 { tail } else { pyramid.run(0, pyramid.chunks()).combine(&tail) }
    }

    /// The indentation of the lines that start in each whole chunk at
    /// [`Rung::Chunks`], or in each unit's tile at [`Rung::Role`] or
    /// [`Rung::Text`], made on the first ask and kept where it fits the memory
    /// limit.
    #[must_use]
    pub fn indent_profiles(&self, at: impl Into<Rung>) -> &Pyramid<IndentProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, indentation);
        self.kept_or_made(cell, own, || indent_pyramid(self.bytes(), self.leaves(at)), Pyramid::size)
    }

    /// The indentation of the whole input: the readings of its whole chunks,
    /// from [`Read::indent_profiles`], joined to the lines that start past the
    /// last of them.
    #[must_use]
    pub fn indentation(&self) -> IndentProfile {
        let pyramid = self.indent_profiles(Grain::Byte);
        let tail = IndentProfile::of_lines(self.bytes(), pyramid.chunks() * CHUNK, self.bytes().len());
        if pyramid.chunks() == 0 { tail } else { pyramid.run(0, pyramid.chunks()).join(&tail) }
    }

    /// Each chunk's bracket profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], read from the input's lex and made on
    /// the first ask.
    #[must_use]
    pub fn bracket_profiles(&self, at: impl Into<Rung>) -> &Pyramid<BracketProfile> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, brackets);
        self.kept_or_made(cell, own, || bracket_pyramid(self.bytes(), self.tokens(), self.leaves(at)), Pyramid::size)
    }

    /// The bracket profile of the whole input: the readings of its whole
    /// chunks, from [`Read::bracket_profiles`], joined to the brackets that
    /// start past the last of them.
    #[must_use]
    pub fn brackets(&self) -> BracketProfile {
        let pyramid = self.bracket_profiles(Grain::Byte);
        let toks = self.tokens();
        let past = toks.partition_point(|t| t.start() < pyramid.chunks() * CHUNK);
        let tail: BracketProfile = crate::profile::fold_tokens(past, &toks[past..], &AxisCtx::new(self.bytes()));
        if pyramid.chunks() == 0 { tail } else { pyramid.run(0, pyramid.chunks()).join(&tail) }
    }

    /// What the input remembers over its bytes and over its significant
    /// tokens, made on the first ask and kept where it fits the memory limit.
    /// A caller can keep the [`Arc`] past this read and past the input.
    #[must_use]
    pub fn memory(&self) -> &Arc<crate::dependence::MemoryReading> {
        self.kept_or_made(
            &self.cells().memory,
            &self.owned().memory,
            || Arc::new(crate::dependence::read(self.bytes(), self.tokens())),
            |memory| memory_bytes(memory),
        )
    }

    /// The memory reading's units and values of the input's significant
    /// tokens, with where each starts, read from the input's lex on the first
    /// ask. A caller can keep the [`Arc`] past this read and past the input.
    #[must_use]
    pub fn token_units(&self) -> &Arc<TokenUnits> {
        self.kept_or_made(
            &self.cells().token_units,
            &self.owned().token_units,
            || Arc::new(TokenUnits::read(self.tokens(), self.bytes())),
            |units| units.size(),
        )
    }

    /// Each whole chunk's fluctuation over the values of its significant tokens
    /// at [`Rung::Chunks`], or each unit's over its tile at [`Rung::Role`] or
    /// [`Rung::Text`], at their places among the input's significant tokens,
    /// made on the first ask.
    #[must_use]
    pub fn fluctuation_profiles(&self, at: impl Into<Rung>) -> &Pyramid<Fluctuation> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, fluctuation);
        self.kept_or_made(cell, own, || fluctuation_pyramid(self.bytes(), self.token_units(), self.leaves(at)), Pyramid::size)
    }

    /// Each whole chunk's fluctuation over its bytes at [`Rung::Chunks`], or
    /// each unit's over its tile at [`Rung::Role`] or [`Rung::Text`], at their
    /// places in the input, made on the first ask.
    #[must_use]
    pub fn byte_fluctuation_profiles(&self, at: impl Into<Rung>) -> &Pyramid<Fluctuation> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, byte_fluctuation);
        self.kept_or_made(cell, own, || byte_fluctuation_pyramid(self.bytes(), self.leaves(at)), Pyramid::size)
    }

    /// What the bytes `start..end` remember, over those bytes and over the
    /// significant tokens that start in them, as
    /// [`crate::dependence::read_span`] reads them: the fluctuations from the
    /// kept readings of the whole chunks inside the span and the units at its
    /// two ends, and the pairs counted again over the span's units.
    ///
    /// # Panics
    ///
    /// Where `start..end` is not a span of the input.
    #[must_use]
    pub fn memory_of(&self, start: usize, end: usize) -> crate::dependence::MemoryReading {
        let bytes = self.bytes();
        let units = self.token_units();
        let of_tokens = |from: usize, to: usize| {
            let places = units.places(from, to);
            if places.is_empty() { <Fluctuation as AxisProfile>::identity() } else { units.fluctuation(places) }
        };
        let byte_fluctuation = span_of_chunks(self.byte_fluctuation_profiles(Grain::Byte), start, end, |from, to| Fluctuation::of_byte_span(bytes, from, to));
        let token_fluctuation = span_of_chunks(self.fluctuation_profiles(Grain::Byte), start, end, of_tokens);
        crate::dependence::span_reading(&bytes[start..end], &byte_fluctuation, &units.units[units.places(start, end)], &token_fluctuation)
    }

    /// What each supertoken's tile remembers, as
    /// [`crate::dependence::read_span`] reads it: the fluctuations from the
    /// supertokens' kept readings, made on the first ask, and the pairs counted
    /// again over each tile's units, the tiles read across the cores.
    #[must_use]
    pub fn supertoken_memory(&self) -> Vec<crate::dependence::MemoryReading> {
        let bytes = self.bytes();
        let units = self.token_units();
        let tiles: Vec<(usize, usize)> = tile_spans(self.supertokens(), bytes.len()).collect();
        let (byte_fluctuation, token_fluctuation) = (self.byte_fluctuation_profiles(Grain::Super), self.fluctuation_profiles(Grain::Super));
        crate::filled::filled(tiles.len(), 1, |first, slots| {
            for (k, &(start, end)) in tiles.iter().enumerate().skip(first).take(slots.len()) {
                let byte_fluctuation = byte_fluctuation.chunk(k).expect("a reading for each supertoken");
                let token_fluctuation = token_fluctuation.chunk(k).expect("a reading for each supertoken");
                slots.push(crate::dependence::span_reading(&bytes[start..end], byte_fluctuation, &units.units[units.places(start, end)], token_fluctuation));
            }
        })
    }

    /// Each byte's longest earlier copy and the input's greedy parse over
    /// them, made on the first ask and kept where they fit the memory limit;
    /// none for an input of 4 GiB or more, which a suffix array of 32-bit
    /// entries cannot index.
    #[must_use]
    pub fn copy_field(&self) -> Option<&Arc<CopyField>> {
        self.kept_or_made(
            &self.cells().copy_field,
            &self.owned().copy_field,
            || crate::redundancy::copies(self.bytes()).map(Arc::new),
            |field| field.as_ref().map_or(0, |field| copy_bytes(field)),
        )
        .as_ref()
    }

    /// Each whole chunk's copy profile at [`Rung::Chunks`], or each unit
    /// tile's at [`Rung::Role`] or [`Rung::Text`], read from
    /// [`Read::copy_field`] and made on the first ask; none where there is no
    /// copy field.
    #[must_use]
    pub fn copy_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<CopyProfile>> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, copies);
        self.kept_or_made(cell, own, || self.copy_field().map(|field| copy_pyramid(field, self.leaves(at))), |pyramid| pyramid.as_ref().map_or(0, Pyramid::size))
            .as_ref()
    }

    /// The copy profile of the whole input: the readings of its whole chunks,
    /// from [`Read::copy_profiles`], joined to the reading of the bytes past
    /// the last of them; none where there is no copy field.
    #[must_use]
    pub fn copies(&self) -> Option<CopyProfile> {
        let (field, pyramid) = (self.copy_field()?, self.copy_profiles(Grain::Byte)?);
        let tail = field.profile(pyramid.chunks() * CHUNK, self.bytes().len());
        Some(if pyramid.chunks() == 0 { tail } else { pyramid.run(0, pyramid.chunks()).join(&tail) })
    }

    /// Each byte's cost under the order-2 model built from the input's own
    /// counts, made the first time it is read and kept where it fits the
    /// memory limit; none for an input of 4 GiB or more, too large for 32-bit
    /// counts.
    #[must_use]
    pub fn surprisal_field(&self) -> Option<&Arc<SurprisalField>> {
        self.kept_or_made(
            &self.cells().surprisal_field,
            &self.owned().surprisal_field,
            || crate::surprisal::surprisal(self.bytes()).map(Arc::new),
            |field| field.as_ref().map_or(0, |field| field.size()),
        )
        .as_ref()
    }

    /// Each whole chunk's surprisal profile at [`Rung::Chunks`], or each unit
    /// tile's at [`Rung::Role`] or [`Rung::Text`], read from
    /// [`Read::surprisal_field`] and made on the first ask; none where there is
    /// no surprisal field.
    #[must_use]
    pub fn surprisal_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<SurprisalProfile>> {
        let at = at.into();
        let (cell, own) = rung_cells!(self, at, surprisals);
        self.kept_or_made(
            cell,
            own,
            || self.surprisal_field().map(|field| surprisal_pyramid(field, self.leaves(at))),
            |pyramid| pyramid.as_ref().map_or(0, Pyramid::size),
        )
        .as_ref()
    }

    /// The surprisal of the bytes `start..end`: the readings of the whole
    /// chunks inside the span, from [`Read::surprisal_profiles`], joined to
    /// the readings of the bytes at its two ends; none where there is no
    /// surprisal field.
    #[must_use]
    pub fn surprisal(&self, start: usize, end: usize) -> Option<SurprisalProfile> {
        let (field, pyramid) = (self.surprisal_field()?, self.surprisal_profiles(Grain::Byte)?);
        let end = end.min(self.bytes().len());
        let (lo, hi) = (start.div_ceil(CHUNK), (end / CHUNK).min(pyramid.chunks()));
        if lo >= hi {
            return Some(field.profile(start, end));
        }
        Some(field.profile(start, lo * CHUNK).join(&pyramid.run(lo, hi)).join(&field.profile(hi * CHUNK, end)))
    }

    /// The gravity readings of the input at `grain`, made on the first ask and
    /// kept where they fit the memory limit: over the bytes at the byte grain,
    /// over every token at the token grain, and over the role cut's units, the
    /// ones [`Read::supertokens`] keeps, at the supertoken grain. A caller can
    /// keep the [`Arc`] past this read and past the input.
    #[must_use]
    pub fn gravity(&self, grain: Grain) -> &Arc<Readings> {
        let at = grain_place(grain);
        self.kept_or_made(
            &self.cells().gravity[at],
            &self.owned().gravity[at],
            || match grain {
                Grain::Byte => Arc::new(Readings::read(grain, self.bytes(), &[])),
                Grain::Token => Arc::new(Readings::read(grain, self.bytes(), self.tokens())),
                Grain::Super => Arc::new(Readings::read_units(self.supertokens(), self.tokens())),
            },
            |readings| readings.size(),
        )
    }

    /// The gravity readings over the units of the text layer `layer`, as
    /// [`Readings::read_units`] reads them over [`Read::text_units`], made on
    /// the first ask and kept where they fit the memory limit. A caller can
    /// keep the [`Arc`] past this read and past the input.
    #[must_use]
    pub fn text_gravity(&self, layer: TextLayer) -> &Arc<Readings> {
        self.kept_or_made(
            &self.layer_cells(layer).gravity,
            &self.layer_owned(layer).gravity,
            || Arc::new(Readings::read_units(self.text_units(layer), self.tokens())),
            |readings| readings.size(),
        )
    }
}

impl KeptReadings<'_> {
    /// How many of each byte value each chunk holds, where kept.
    #[must_use]
    pub fn byte_counts(&self) -> Option<&Pyramid<ByteCounts>> {
        let (cells, reading) = self.cells();
        // SAFETY: the guard is of the lattice's readers, which every drop of
        // its cells goes into.
        unsafe { cells.byte_counts.get(reading) }
    }

    /// How each chunk's lines end, where kept.
    #[must_use]
    pub fn line_ends(&self) -> Option<&Pyramid<LineEnds>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.line_ends.get(reading) }
    }

    /// Each chunk's magnitude profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn magnitude_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<MagnitudeProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), magnitude).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// Each chunk's stress profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn stress_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<StressProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), stress).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// Each chunk's spectral profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn spectral_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<SpectralProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), spectral).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// Each chunk's echo profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn echo_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<EchoProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), echo).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// Each chunk's observation profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn observation_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<ObservationProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), observation).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// Each chunk's seam profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn seam_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<SeamProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), seam).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// Each chunk's flow profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn flow_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<FlowProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), flow).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// Each chunk's number profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn number_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<NumberProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), numbers).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// The supertokens of the input's lex, where kept.
    #[must_use]
    pub fn supertokens(&self) -> Option<&Arc<Vec<crate::supertoken::SuperToken>>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.units.get(reading) }
    }

    /// The units of the text layer `layer` over the input's lex, where kept.
    #[must_use]
    pub fn text_units(&self, layer: TextLayer) -> Option<&Arc<Vec<crate::supertoken::SuperToken>>> {
        let (cells, reading) = self.cells();
        let cell = cells.layers.get().map(|layers| &layers[layer_place(layer)].units);
        // SAFETY: as above.
        cell.and_then(|cell| unsafe { cell.get(reading) })
    }

    /// Each chunk's lean over its significant tokens at [`Rung::Chunks`], or
    /// each unit's at [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn lean_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<LeanProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), lean).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// Each whole chunk's lean over its bytes at [`Rung::Chunks`], or each
    /// unit's at [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn byte_lean_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<LeanProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), byte_lean).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// The observation field of the bytes, where kept.
    #[must_use]
    pub fn observation_field(&self) -> Option<&Arc<ObservationField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.observation_field.get(reading) }
    }

    /// The shape field of the significant tokens, where kept.
    #[must_use]
    pub fn shape_field(&self) -> Option<&Arc<ShapeField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.shape_field.get(reading) }
    }

    /// The magnitude field of the significant tokens, where kept.
    #[must_use]
    pub fn magnitude_field(&self) -> Option<&Arc<MagnitudeField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.magnitude_field.get(reading) }
    }

    /// The stress field of the significant tokens, where kept.
    #[must_use]
    pub fn stress_field(&self) -> Option<&Arc<StressField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.stress_field.get(reading) }
    }

    /// The flow of magnitude over the significant tokens, where kept.
    #[must_use]
    pub fn flow_field(&self) -> Option<&Arc<FlowField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.flow_field.get(reading) }
    }

    /// The spectral field of the bytes, where kept.
    #[must_use]
    pub fn spectral_field(&self) -> Option<&Arc<SpectralField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.spectral_field.get(reading) }
    }

    /// The seam field of the bytes, where kept.
    #[must_use]
    pub fn seam_field(&self) -> Option<&Arc<SeamField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.seam_field.get(reading) }
    }

    /// The echo field under the default settings, where kept.
    #[must_use]
    pub fn echo_field(&self) -> Option<&Arc<EchoField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.echo_field.get(reading) }
    }

    /// The relation field, where kept.
    #[must_use]
    pub fn relation_field(&self) -> Option<&Arc<RelationField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.relation_field.get(reading) }
    }

    /// The relation axis's numbers, where kept.
    #[must_use]
    pub fn relation_report(&self) -> Option<&RelationReport> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.relation_report.get(reading) }
    }

    /// The claims of the input's runs of digits, where kept.
    #[must_use]
    pub fn references_field(&self) -> Option<&Arc<SelfRefField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.references_field.get(reading) }
    }

    /// Each chunk's reference profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn reference_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<SelfRefProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), references).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// The indentation of each whole chunk's lines at [`Rung::Chunks`], or of
    /// each unit tile's at [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn indent_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<IndentProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), indentation).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// Each chunk's bracket profile at [`Rung::Chunks`], or each unit's at
    /// [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn bracket_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<BracketProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), brackets).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// The memory reading, where kept.
    #[must_use]
    pub fn memory(&self) -> Option<&Arc<crate::dependence::MemoryReading>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.memory.get(reading) }
    }

    /// The memory reading's units and values of the significant tokens, where
    /// kept.
    #[must_use]
    pub fn token_units(&self) -> Option<&Arc<TokenUnits>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.token_units.get(reading) }
    }

    /// Each whole chunk's fluctuation over its significant tokens' values at
    /// [`Rung::Chunks`], or each unit's at [`Rung::Role`] or [`Rung::Text`],
    /// where kept.
    #[must_use]
    pub fn fluctuation_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<Fluctuation>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), fluctuation).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// Each whole chunk's fluctuation over its bytes at [`Rung::Chunks`], or
    /// each unit's at [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn byte_fluctuation_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<Fluctuation>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), byte_fluctuation).and_then(|cell| unsafe { cell.get(reading) })
    }

    /// The copy field, where kept.
    #[must_use]
    pub fn copy_field(&self) -> Option<&Arc<CopyField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.copy_field.get(reading) }.and_then(Option::as_ref)
    }

    /// Each whole chunk's copy profile at [`Rung::Chunks`], or each unit
    /// tile's at [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn copy_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<CopyProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), copies).and_then(|cell| unsafe { cell.get(reading) }).and_then(Option::as_ref)
    }

    /// The surprisal field, where kept.
    #[must_use]
    pub fn surprisal_field(&self) -> Option<&Arc<SurprisalField>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.surprisal_field.get(reading) }.and_then(Option::as_ref)
    }

    /// Each whole chunk's surprisal profile at [`Rung::Chunks`], or each unit
    /// tile's at [`Rung::Role`] or [`Rung::Text`], where kept.
    #[must_use]
    pub fn surprisal_profiles(&self, at: impl Into<Rung>) -> Option<&Pyramid<SurprisalProfile>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        kept_cell!(cells, at.into(), surprisals).and_then(|cell| unsafe { cell.get(reading) }).and_then(Option::as_ref)
    }

    /// The gravity readings at `grain`, where kept.
    #[must_use]
    pub fn gravity(&self, grain: Grain) -> Option<&Arc<Readings>> {
        let (cells, reading) = self.cells();
        // SAFETY: as above.
        unsafe { cells.gravity[grain_place(grain)].get(reading) }
    }

    /// The gravity readings over the units of the text layer `layer`, where
    /// kept.
    #[must_use]
    pub fn text_gravity(&self, layer: TextLayer) -> Option<&Arc<Readings>> {
        let (cells, reading) = self.cells();
        let cell = cells.layers.get().map(|layers| &layers[layer_place(layer)].gravity);
        // SAFETY: as above.
        cell.and_then(|cell| unsafe { cell.get(reading) })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::lattice::Input;
    use crate::lattice::input::Lattice;
    use crate::lattice::memory::{Accountant, Memory};
    use crate::profile::Profile;

    /// Text of every shape the axes read, `len` bytes from `seed`: code with
    /// nested brackets, prose, numbers from tiny to huge, keys that recur,
    /// characters of several bytes, carriage returns alone and before line
    /// feeds, and control bytes.
    fn corpus(len: usize, seed: u64) -> Vec<u8> {
        let mut state = seed;
        let mut out = String::with_capacity(len + 128);
        let mut i = 0u64;
        while out.len() < len {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let pick = (state >> 59) % 9;
            let n = (state >> 20) % 100_000;
            i += 1;
            match pick {
                0 => out.push_str(&format!("let value_{i} = {n} ;\n")),
                1 => out.push_str(&format!("call_{}(alpha, beta[{i}], {{ deep(({n})) }}) ;\r\n", i % 13)),
                2 => out.push_str(&format!("if (x_{} > {n}) {{ y = f(z, {{ w: [1, 2] }}) ; }}\n", i % 5)),
                3 => out.push_str("the quiet meadow held its breath for the first time in years\n"),
                4 => out.push_str(&format!("{} 0.000{n} 1e{} 5\n", n * 1_000_003, n % 300)),
                5 => out.push_str("caf\u{e9} \u{20ac}12 \u{1f600} na\u{ef}ve \u{65e5}\u{672c}\n"),
                6 => out.push_str(&format!("svc_{} latency = {} ms\rnext\r", i % 7, 90 + n % 21)),
                7 => out.push_str(&format!("key_{}: item_{}, item_{} ;\x01\x02\n", i % 11, n % 17, n % 3)),
                _ => out.push_str(&format!("[{}]\t{{\"k\": \"v{i}\"}}\n", n % 1000)),
            }
        }
        let mut bytes = out.into_bytes();
        bytes.truncate(len);
        bytes
    }

    /// The identity on either side, associativity, and the reading of the
    /// bytes split anywhere joined from its pieces.
    fn keeps_the_laws<C: Cut>(bytes: &[u8]) {
        let cuts = [0, 1, 2, 13, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK + 7, bytes.len()];
        for &a in &cuts {
            for &b in cuts.iter().filter(|&&b| b >= a) {
                assert_eq!(C::of(&bytes[..b]), C::of(&bytes[..a]).join(&C::of(&bytes[a..b])), "{a}..{b}");
            }
        }
        let (x, y, z) = (C::of(&bytes[..100]), C::of(&bytes[100..5000]), C::of(&bytes[5000..]));
        assert_eq!(C::identity().join(&x), x);
        assert_eq!(x.join(&C::identity()), x);
        assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)));
    }

    /// Every byte at which the corpus is split, around each carriage return and
    /// line feed, keeps the laws: a break across a cut is counted once.
    #[test]
    fn the_byte_counts_and_the_line_ends_split_anywhere() {
        let bytes = corpus(40_000, 3);
        keeps_the_laws::<ByteCounts>(&bytes);
        keeps_the_laws::<LineEnds>(&bytes);
        for (at, &b) in bytes.iter().enumerate().take(6_000) {
            if b == b'\r' || b == b'\n' {
                for split in [at, at + 1] {
                    assert_eq!(LineEnds::of(&bytes[..6_000]), LineEnds::of(&bytes[..split]).join(&LineEnds::of(&bytes[split..6_000])), "{split}");
                }
            }
        }
    }

    /// The line ends read from the registers' counts are the ones a byte at a
    /// step reads: at every length to 700 from every offset to 3 over the
    /// corpus, and over each run of breaks after every count of bytes to 70,
    /// so that a carriage return and its line feed are on either side of
    /// every register's edge.
    #[test]
    fn the_line_ends_read_as_a_byte_at_a_step_reads_them() {
        let bytes = corpus(6_000, 7);
        for offset in 0..4 {
            for len in 0..=700 {
                let span = &bytes[offset..offset + len];
                assert_eq!(LineEnds::of(span), line_ends_a_byte_a_step(span), "{len} bytes at {offset}");
            }
        }
        assert_eq!(LineEnds::of(&bytes), line_ends_a_byte_a_step(&bytes));
        for breaks in ["\r\n", "\n\r", "\r\r\n", "\r", "\n", "\r\n\n", "a\r\nb"] {
            for before in 0..=70 {
                let mut span = vec![b'a'; before];
                span.extend_from_slice(breaks.repeat(90).as_bytes());
                assert_eq!(LineEnds::of(&span), line_ends_a_byte_a_step(&span), "{breaks:?} after {before} bytes");
            }
        }
    }

    /// The kernel's byte counts are the ones the lattice's reading takes a
    /// byte at a step into one table: at every length to 700 from every
    /// offset to 3, at the lengths either side of where four tables start,
    /// over the whole corpus, and over a run of one value that four tables
    /// take.
    #[test]
    fn the_kernels_byte_counts_are_the_ones_the_reading_takes() {
        let bytes = corpus(70_000, 9);
        for offset in 0..4 {
            for len in (0..=700).chain([CHUNK, 4_095, 4_096, 4_097, 8_191, 8_193]) {
                let span = &bytes[offset..offset + len];
                assert_eq!(crate::cut_simd::byte_counts(span), ByteCounts::of(span).0, "{len} bytes at {offset}");
            }
        }
        assert_eq!(crate::cut_simd::byte_counts(&bytes), ByteCounts::of(&bytes).0);
        let run = vec![0xA5u8; 5_003];
        assert_eq!(crate::cut_simd::byte_counts(&run), ByteCounts::of(&run).0);
    }

    /// A span read from the pyramid of the byte counts gives the entropy and
    /// the control-byte reading detection takes of the span's bytes, and a
    /// span read from the pyramid of the line ends gives the fields detection
    /// gives its lines, at every length and place.
    #[test]
    fn a_span_read_from_the_pyramids_reads_as_detection_reads_its_bytes() {
        let bytes = corpus(70_000, 5);
        let counts = Pyramid::<ByteCounts>::of(&bytes);
        let ends = Pyramid::<LineEnds>::of(&bytes);
        for at in (0..bytes.len()).step_by(1_733) {
            for len in [0, 1, 2, 100, CHUNK - 1, CHUNK, 3 * CHUNK + 5, 20_000, bytes.len()] {
                let end = (at + len).min(bytes.len());
                let span = &bytes[at..end];
                let read = counts.span(span, at);
                assert_eq!(read.entropy().to_bits(), crate::decoded::entropy(span).to_bits(), "entropy {at}..{end}");
                assert_eq!(read.text_by_controls(), crate::measured::text_by_controls(span), "controls {at}..{end}");
                let lines = ends.span(span, at);
                let fields = [crate::detect::Field::int("lines", lines.lines()), crate::detect::Field::text("line_ending", lines.ending())];
                assert_eq!(fields, crate::detect::line_fields(span), "lines {at}..{end}");
            }
        }
    }

    /// The readings joined in a grouping a seed picks: split at a point the
    /// seed names, each side joined the same way, then the two joined.
    fn bracketed(parts: &[Profile], seed: &mut u64) -> Profile {
        match parts.len() {
            0 => Profile::identity(),
            1 => parts[0].clone(),
            n => {
                *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let at = 1 + (*seed >> 33) as usize % (n - 1);
                bracketed(&parts[..at], seed).combine(&bracketed(&parts[at..], seed))
            }
        }
    }

    /// The readings joined in pairs, level by level, as a pyramid joins them.
    fn paired(parts: &[Profile]) -> Profile {
        let mut level = parts.to_vec();
        if level.is_empty() {
            return Profile::identity();
        }
        while level.len() > 1 {
            level = level.chunks(2).map(|pair| pair[1..].iter().fold(pair[0].clone(), |joined, next| joined.combine(next))).collect();
        }
        level.swap_remove(0)
    }

    /// Each token read by every axis against the whole input, the readings of
    /// the tokens starting in each chunk folded into the chunk's reading. The
    /// profile of a run of chunks, every member of every axis, is the profile
    /// of its tokens folded one by one, whatever the grouping that joins the
    /// chunks: left to right, right to left, in pairs as a pyramid joins them,
    /// and in twenty groupings a seed picks.
    #[test]
    fn every_axis_profile_folds_in_any_grouping_of_chunks() {
        let bytes = corpus(66_000, 11);
        let toks = crate::lexer::lex(&bytes);
        let spectral = crate::spectral::analyze(&bytes);
        let stress = crate::stress::analyze(&toks, &bytes);
        let echo = crate::echo::analyze(&toks, &bytes);
        let observation = crate::observation::analyze(&bytes);
        let seam = crate::seam::analyze(&bytes);
        let flow = crate::flow::analyze(&toks, &bytes, crate::flow::Signal::Magnitude);
        let ctx = AxisCtx {
            spectral: Some(&spectral),
            stress: Some((&stress, &toks)),
            echo: Some(&echo),
            observation: Some(&observation),
            seam: Some(&seam),
            flow: Some((&flow, &toks)),
            ..AxisCtx::new(&bytes)
        };
        let readings: Vec<Profile> = toks.iter().enumerate().map(|(i, t)| Profile::of_token(i, t, &ctx)).collect();
        let chunks = bytes.len().div_ceil(CHUNK);
        let mut by_chunk = vec![Profile::identity(); chunks];
        for (t, reading) in toks.iter().zip(&readings) {
            let c = t.start() / CHUNK;
            by_chunk[c] = by_chunk[c].combine(reading);
        }
        assert!(stress.max_depth >= 3 && echo.distinct > 100 && !observation.contested.is_empty(), "the corpus exercises the axes");
        let mut seed = 7u64;
        for lo in (0..chunks).step_by(3) {
            for hi in [lo + 1, lo + 2, lo + 5, lo + 16, chunks].into_iter().filter(|&hi| hi <= chunks) {
                let want = toks
                    .iter()
                    .zip(&readings)
                    .filter(|(t, _)| (lo * CHUNK..hi * CHUNK).contains(&t.start()))
                    .fold(Profile::identity(), |joined, (_, reading)| joined.combine(reading));
                let run = &by_chunk[lo..hi];
                let left = run.iter().fold(Profile::identity(), |joined, next| joined.combine(next));
                let right = run.iter().rev().fold(Profile::identity(), |joined, earlier| earlier.combine(&joined));
                assert_eq!(left, want, "left to right, chunks {lo}..{hi}");
                assert_eq!(right, want, "right to left, chunks {lo}..{hi}");
                assert_eq!(paired(run), want, "in pairs, chunks {lo}..{hi}");
                for grouping in 0..20 {
                    assert_eq!(bracketed(run, &mut seed), want, "grouping {grouping}, chunks {lo}..{hi}");
                }
            }
        }
        let whole = by_chunk.iter().fold(Profile::identity(), |joined, next| joined.combine(next));
        assert!(whole.magnitude.energy() > 0.0 && whole.seam.mean_strength() > 0.0, "the sums hold readings");
        assert!(whole.observation.mean_centered() > 0.0 && whole.spectral.mean_entropy() > 0.0, "the sums hold readings");
    }

    /// Each chunk's reading keeps the laws over real readings: the identity on
    /// either side and associativity over three chunks' readings.
    fn keeps_the_monoid_laws<C: Monoid>(pyramid: &Pyramid<C>) {
        assert!(pyramid.chunks() >= 3, "three chunks to test associativity");
        let (a, b, c) = (pyramid.run(0, 1), pyramid.run(1, 2), pyramid.run(2, 3));
        assert_eq!(C::identity().join(&a), a);
        assert_eq!(a.join(&C::identity()), a);
        assert_eq!(a.join(&b).join(&c), a.join(&b.join(&c)));
    }

    /// The reading of every span, read from an axis's pyramid with the tokens
    /// at its ends, is the fold of the reading of each significant token
    /// starting in the span, at every length and place, inside one chunk,
    /// across many, and into the bytes past the last.
    fn spans_read_as_their_tokens<C: Monoid>(bytes: &[u8], toks: &[Token], pyramid: &Pyramid<C>, of: impl Fn(usize, &Token) -> C) {
        keeps_the_monoid_laws(pyramid);
        assert_eq!(pyramid.chunks(), bytes.len() / CHUNK);
        for at in (0..=bytes.len()).step_by(2_311) {
            for len in [0, 1, CHUNK - 1, CHUNK, 2 * CHUNK + 9, 15_000, bytes.len()] {
                let end = (at + len).min(bytes.len());
                let want = toks
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.is_significant() && (at..end).contains(&t.start()))
                    .fold(C::identity(), |joined, (i, t)| joined.join(&of(i, t)));
                assert_eq!(token_span(pyramid, toks, at, end, &of), want, "{at}..{end}");
            }
        }
    }

    /// Every axis's pyramid reads every span as its tokens read it, each token
    /// read as the axis's profile reads it against the field over the whole
    /// input.
    #[test]
    fn each_axis_pyramid_reads_every_span_as_its_tokens_read_it() {
        let bytes = corpus(50_000, 13);
        let toks = crate::lexer::lex(&bytes);
        let bare = AxisCtx::new(&bytes);
        spans_read_as_their_tokens(&bytes, &toks, &magnitude_pyramid(&bytes, &toks, Leaves::Chunks), |i, t| MagnitudeProfile::of_token(i, t, &bare));
        // The pyramid is made over the depths of the significant tokens and
        // read against the depths of the whole lex.
        let stress = crate::stress::analyze(&toks, &bytes);
        let ctx = AxisCtx { stress: Some((&stress, &toks)), ..bare };
        let sig = significant(&toks);
        let significant_depths = crate::stress::analyze(&sig, &bytes);
        spans_read_as_their_tokens(&bytes, &toks, &stress_pyramid(&bytes, &toks, &significant_depths, &sig, Leaves::Chunks), |i, t| {
            StressProfile::of_token(i, t, &ctx)
        });
        let spectral = crate::spectral::analyze(&bytes);
        let ctx = AxisCtx { spectral: Some(&spectral), ..bare };
        spans_read_as_their_tokens(&bytes, &toks, &spectral_pyramid(&bytes, &toks, &spectral, Leaves::Chunks), |i, t| SpectralProfile::of_token(i, t, &ctx));
        let echo = crate::echo::analyze(&toks, &bytes);
        let ctx = AxisCtx { echo: Some(&echo), ..bare };
        spans_read_as_their_tokens(&bytes, &toks, &echo_pyramid(&bytes, &toks, Leaves::Chunks), |i, t| EchoProfile::of_token(i, t, &ctx));
        let observation = crate::observation::analyze(&bytes);
        let ctx = AxisCtx { observation: Some(&observation), ..bare };
        spans_read_as_their_tokens(&bytes, &toks, &observation_pyramid(&bytes, &toks, &observation, Leaves::Chunks), |i, t| {
            ObservationProfile::of_token(i, t, &ctx)
        });
        let seam = crate::seam::analyze(&bytes);
        let ctx = AxisCtx { seam: Some(&seam), ..bare };
        spans_read_as_their_tokens(&bytes, &toks, &seam_pyramid(&bytes, &toks, &seam, Leaves::Chunks), |i, t| SeamProfile::of_token(i, t, &ctx));
        spans_read_as_their_tokens(&bytes, &toks, &lean_pyramid(&bytes, &toks, &seam, Leaves::Chunks), |i, t| LeanProfile::of_token(i, t, &ctx));
        let flow = crate::flow::analyze(&toks, &bytes, crate::flow::Signal::Magnitude);
        let ctx = AxisCtx { flow: Some((&flow, &toks)), ..bare };
        spans_read_as_their_tokens(&bytes, &toks, &flow_pyramid(&bytes, &toks, Leaves::Chunks), |i, t| FlowProfile::of_token(i, t, &ctx));
        let references = crate::selfref::analyze(&toks, &bytes);
        let ctx = AxisCtx { selfref: Some(&references), ..bare };
        let pyramid = reference_pyramid(&bytes, &toks, &references, Leaves::Chunks);
        assert!(pyramid.run(0, pyramid.chunks()).numbers > 0, "the corpus writes numbers");
        spans_read_as_their_tokens(&bytes, &toks, &pyramid, |i, t| SelfRefProfile::of_token(i, t, &ctx));
        let numbers = number_pyramid(&bytes, &toks, Leaves::Chunks);
        assert!(numbers.run(0, numbers.chunks()).count > 0, "the corpus writes numbers");
        spans_read_as_their_tokens(&bytes, &toks, &numbers, |i, t| NumberProfile::of_token(i, t, &bare));
        spans_read_as_their_tokens(&bytes, &toks, &bracket_pyramid(&bytes, &toks, Leaves::Chunks), |i, t| BracketProfile::of_token(i, t, &bare));
    }

    /// Each leaf of `pyramid`, made over `units`, is the fold of `of` over the
    /// significant tokens of `toks`, the lex of `bytes`, that start in its
    /// unit's tile, and the run of every leaf is the fold over every
    /// significant token of the input.
    fn units_read_as_their_tokens<C: Monoid + AxisProfile>(
        bytes: &[u8],
        units: &[crate::supertoken::SuperToken],
        toks: &[Token],
        pyramid: &Pyramid<C>,
        of: impl Fn(usize, &Token) -> C,
    ) {
        assert_eq!(pyramid.chunks(), units.len(), "a leaf a unit");
        let fold = |lo: usize, hi: usize| (lo..hi).filter(|&i| toks[i].is_significant()).fold(<C as Monoid>::identity(), |joined, i| joined.join(&of(i, &toks[i])));
        for (k, (start, end)) in tile_spans(units, bytes.len()).enumerate() {
            let (lo, hi) = (toks.partition_point(|t| t.start() < start), toks.partition_point(|t| t.start() < end));
            assert_eq!(pyramid.run(k, k + 1), fold(lo, hi), "unit {k} over {start}..{end}");
        }
        assert_eq!(pyramid.run(0, units.len()), fold(0, toks.len()), "the units split the fold of every token");
    }

    /// The tiles of the units cover the input end to end, each holding its
    /// unit.
    #[test]
    fn the_units_tiles_cover_the_input_end_to_end() {
        let bytes = corpus(50_000, 13);
        let toks = crate::lexer::lex(&bytes);
        let units = crate::supertoken::supertokens_from(&toks, &bytes);
        let spans: Vec<(usize, usize)> = tile_spans(&units, bytes.len()).collect();
        assert_eq!(spans.len(), units.len());
        assert_eq!(spans.first().map(|s| s.0), Some(0));
        assert_eq!(spans.last().map(|s| s.1), Some(bytes.len()));
        for (k, (u, &(start, end))) in units.iter().zip(&spans).enumerate() {
            assert!(start <= u.start && u.end <= end, "unit {k} at {}..{} inside its tile {start}..{end}", u.start, u.end);
            if k > 0 {
                assert_eq!(start, spans[k - 1].1, "tile {k} starts where the one before ends");
            }
        }
        assert_eq!(tile_spans(&[], bytes.len()).count(), 0, "no units, no tiles");
    }

    /// Every token axis's pyramid over the supertokens reads each unit as the
    /// significant tokens of its tile read it, through the reading its chunk
    /// pyramid gives a token, against the same fields.
    #[test]
    fn each_axis_pyramid_over_units_reads_each_unit_as_its_tokens_read_it() {
        let bytes = corpus(50_000, 13);
        let toks = crate::lexer::lex(&bytes);
        let units = crate::supertoken::supertokens_from(&toks, &bytes);
        assert!(units.len() > 1000, "the corpus has units: {}", units.len());
        let leaves = Leaves::Units(&units);
        let bare = AxisCtx::new(&bytes);
        units_read_as_their_tokens(&bytes, &units, &toks, &magnitude_pyramid(&bytes, &toks, leaves), |i, t| MagnitudeProfile::of_token(i, t, &bare));
        let stress = crate::stress::analyze(&toks, &bytes);
        let ctx = AxisCtx { stress: Some((&stress, &toks)), ..bare };
        let sig = significant(&toks);
        let significant_depths = crate::stress::analyze(&sig, &bytes);
        units_read_as_their_tokens(&bytes, &units, &toks, &stress_pyramid(&bytes, &toks, &significant_depths, &sig, leaves), |i, t| {
            StressProfile::of_token(i, t, &ctx)
        });
        let spectral = crate::spectral::analyze(&bytes);
        let ctx = AxisCtx { spectral: Some(&spectral), ..bare };
        units_read_as_their_tokens(&bytes, &units, &toks, &spectral_pyramid(&bytes, &toks, &spectral, leaves), |i, t| SpectralProfile::of_token(i, t, &ctx));
        let echo = crate::echo::analyze(&toks, &bytes);
        let ctx = AxisCtx { echo: Some(&echo), ..bare };
        units_read_as_their_tokens(&bytes, &units, &toks, &echo_pyramid(&bytes, &toks, leaves), |i, t| EchoProfile::of_token(i, t, &ctx));
        let observation = crate::observation::analyze(&bytes);
        let ctx = AxisCtx { observation: Some(&observation), ..bare };
        units_read_as_their_tokens(&bytes, &units, &toks, &observation_pyramid(&bytes, &toks, &observation, leaves), |i, t| {
            ObservationProfile::of_token(i, t, &ctx)
        });
        let seam = crate::seam::analyze(&bytes);
        let ctx = AxisCtx { seam: Some(&seam), ..bare };
        units_read_as_their_tokens(&bytes, &units, &toks, &seam_pyramid(&bytes, &toks, &seam, leaves), |i, t| SeamProfile::of_token(i, t, &ctx));
        units_read_as_their_tokens(&bytes, &units, &toks, &lean_pyramid(&bytes, &toks, &seam, leaves), |i, t| LeanProfile::of_token(i, t, &ctx));
        let flow = crate::flow::analyze(&toks, &bytes, crate::flow::Signal::Magnitude);
        let ctx = AxisCtx { flow: Some((&flow, &toks)), ..bare };
        units_read_as_their_tokens(&bytes, &units, &toks, &flow_pyramid(&bytes, &toks, leaves), |i, t| FlowProfile::of_token(i, t, &ctx));
        let references = crate::selfref::analyze(&toks, &bytes);
        let ctx = AxisCtx { selfref: Some(&references), ..bare };
        units_read_as_their_tokens(&bytes, &units, &toks, &reference_pyramid(&bytes, &toks, &references, leaves), |i, t| SelfRefProfile::of_token(i, t, &ctx));
        units_read_as_their_tokens(&bytes, &units, &toks, &number_pyramid(&bytes, &toks, leaves), |i, t| NumberProfile::of_token(i, t, &bare));
        let brackets = bracket_pyramid(&bytes, &toks, leaves);
        assert!(brackets.run(0, units.len()).opens.iter().sum::<u64>() > 0, "the tiles hold the paired brackets");
        units_read_as_their_tokens(&bytes, &units, &toks, &brackets, |i, t| BracketProfile::of_token(i, t, &bare));
    }

    /// The indentation, copy and surprisal pyramids over the supertokens read
    /// each unit as its tile's bytes read, and every unit together as the
    /// whole input: the corpus with its lines indented by spaces and tabs.
    #[test]
    fn each_byte_pyramid_over_units_reads_each_unit_as_its_tiles_bytes_read() {
        let mut bytes = Vec::new();
        for (k, line) in corpus(50_000, 13).split_inclusive(|&b| b == b'\n').enumerate() {
            bytes.extend(std::iter::repeat_n(if k % 5 == 0 { b'\t' } else { b' ' }, (k % 4) * 2));
            bytes.extend_from_slice(line);
        }
        let toks = crate::lexer::lex(&bytes);
        let units = crate::supertoken::supertokens_from(&toks, &bytes);
        let leaves = Leaves::Units(&units);
        let indentation = indent_pyramid(&bytes, leaves);
        let field = crate::redundancy::copies(&bytes).expect("a short input");
        let copies = copy_pyramid(&field, leaves);
        let costs = crate::surprisal::surprisal(&bytes).expect("a short input");
        let surprisal = surprisal_pyramid(&costs, leaves);
        let seam = crate::seam::analyze(&bytes);
        let lean = byte_lean_pyramid(&seam, leaves);
        for (k, (start, end)) in tile_spans(&units, bytes.len()).enumerate() {
            assert_eq!(indentation.run(k, k + 1), IndentProfile::of_lines(&bytes, start, end), "unit {k}");
            assert_eq!(copies.run(k, k + 1), field.profile(start, end), "unit {k}");
            assert_eq!(surprisal.run(k, k + 1), costs.profile(start, end), "unit {k}");
            assert_eq!(lean.run(k, k + 1), LeanProfile::of_field(&seam, start, end), "unit {k}");
        }
        let n = units.len();
        assert_eq!(indentation.run(0, n), IndentProfile::of_lines(&bytes, 0, bytes.len()));
        assert!(indentation.run(0, n).indented > 0, "the units read the indented lines");
        assert_eq!(copies.run(0, n), field.profile(0, bytes.len()));
        assert_eq!(surprisal.run(0, n), costs.profile(0, bytes.len()));
        assert_eq!(lean.run(0, n), LeanProfile::of_field(&seam, 0, bytes.len()));
    }

    /// The indentation pyramid reads every span as the lines that start in it
    /// read, from the whole chunks inside the span and the lines at its two
    /// ends, at every length and place.
    #[test]
    fn the_indent_pyramid_reads_every_span_as_its_lines_read_it() {
        let mut text = String::new();
        let mut state = 7u64;
        while text.len() < 50_000 {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let depth = (state >> 61) as usize;
            let pad = if (state >> 60) & 1 == 0 { " ".repeat(4 * depth) } else { "\t".repeat(depth) };
            text.push_str(&format!("{pad}line_{} = {}\n", text.len(), state % 1000));
            if state.is_multiple_of(7) {
                text.push('\n');
            }
        }
        let bytes = text.into_bytes();
        let pyramid = indent_pyramid(&bytes, Leaves::Chunks);
        keeps_the_monoid_laws(&pyramid);
        assert_eq!(pyramid.chunks(), bytes.len() / CHUNK);
        let whole = IndentProfile::of_lines(&bytes, 0, bytes.len());
        assert!(whole.indented > 0 && whole.tabbed > 0 && whole.blank > 0 && whole.rise > 0 && whole.fall > 0, "{whole:?}");
        for at in (0..=bytes.len()).step_by(2_311) {
            for len in [0, 1, CHUNK - 1, CHUNK, 2 * CHUNK + 9, 15_000, bytes.len()] {
                let end = (at + len).min(bytes.len());
                let (lo, hi) = (at.div_ceil(CHUNK), (end / CHUNK).min(pyramid.chunks()));
                let read = if lo >= hi {
                    IndentProfile::of_lines(&bytes, at, end)
                } else {
                    IndentProfile::of_lines(&bytes, at, lo * CHUNK).join(&pyramid.run(lo, hi)).join(&IndentProfile::of_lines(&bytes, hi * CHUNK, end))
                };
                assert_eq!(read, IndentProfile::of_lines(&bytes, at, end), "{at}..{end}");
            }
        }
    }

    /// The copy pyramid reads every span as the copy field reads it, from the
    /// whole chunks inside the span and the bytes at its two ends, at every
    /// length and place.
    #[test]
    fn the_copy_pyramid_reads_every_span_as_the_copy_field_reads_it() {
        let bytes = corpus(50_000, 13);
        let field = crate::redundancy::copies(&bytes).expect("a short input");
        let pyramid = copy_pyramid(&field, Leaves::Chunks);
        keeps_the_monoid_laws(&pyramid);
        assert_eq!(pyramid.chunks(), bytes.len() / CHUNK);
        assert!(pyramid.run(0, pyramid.chunks()).copied > 0, "the corpus repeats bytes");
        for at in (0..=bytes.len()).step_by(2_311) {
            for len in [0, 1, CHUNK - 1, CHUNK, 2 * CHUNK + 9, 15_000, bytes.len()] {
                let end = (at + len).min(bytes.len());
                let (lo, hi) = (at.div_ceil(CHUNK), (end / CHUNK).min(pyramid.chunks()));
                let read = if lo >= hi {
                    field.profile(at, end)
                } else {
                    field.profile(at, lo * CHUNK).join(&pyramid.run(lo, hi)).join(&field.profile(hi * CHUNK, end))
                };
                assert_eq!(read, field.profile(at, end), "{at}..{end}");
            }
        }
    }

    #[test]
    fn the_surprisal_pyramid_reads_every_span_as_the_surprisal_field_reads_it() {
        let bytes = corpus(50_000, 13);
        let field = crate::surprisal::surprisal(&bytes).expect("a short input");
        let pyramid = surprisal_pyramid(&field, Leaves::Chunks);
        keeps_the_monoid_laws(&pyramid);
        assert_eq!(pyramid.chunks(), bytes.len() / CHUNK);
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        let read = input.read();
        for at in (0..=bytes.len()).step_by(2_311) {
            for len in [0, 1, CHUNK - 1, CHUNK, 2 * CHUNK + 9, 15_000, bytes.len()] {
                let end = (at + len).min(bytes.len());
                assert_eq!(read.surprisal(at, end), Some(field.profile(at, end)), "{at}..{end}");
            }
        }
        assert!(read.surprisal(0, bytes.len()).and_then(|p| p.bits_a_byte()).is_some_and(|bits| bits > 0.0));
    }

    /// The byte rung's lean pyramid reads every span as its bytes read it: the
    /// kept leans of the whole chunks inside the span, between the leans of
    /// the bytes at its two ends, which are the only bytes read.
    #[test]
    fn the_byte_lean_pyramid_reads_every_span_as_its_bytes_read_it() {
        let bytes = corpus(20_000, 7);
        let seam = crate::seam::analyze(&bytes);
        let pyramid = byte_lean_pyramid(&seam, Leaves::Chunks);
        assert_eq!(pyramid.chunks(), bytes.len() / CHUNK);
        let read = |start: usize, end: usize| {
            let lo = start.div_ceil(CHUNK);
            let hi = (end / CHUNK).min(pyramid.chunks());
            if lo >= hi {
                return LeanProfile::of_field(&seam, start, end);
            }
            LeanProfile::of_field(&seam, start, lo * CHUNK)
                .join(&pyramid.run(lo, hi))
                .join(&LeanProfile::of_field(&seam, hi * CHUNK, end))
        };
        let n = bytes.len();
        for (start, end) in [(0, n), (1, n - 1), (CHUNK, 3 * CHUNK), (CHUNK - 5, 4 * CHUNK + 9), (100, 200), (n - 7, n)] {
            assert_eq!(read(start, end), LeanProfile::of_field(&seam, start, end), "{start}..{end}");
        }
        assert_eq!(pyramid.run(0, pyramid.chunks()), LeanProfile::of_field(&seam, 0, pyramid.chunks() * CHUNK));
    }

    /// The memory axis's fluctuation pyramids read every span as its units read
    /// it, at the token rung and at the byte rung, those over the supertokens read
    /// each tile as its units, and a span's memory reading through an input is
    /// the one its units give, the input's token reading kept.
    #[test]
    fn the_fluctuation_pyramids_read_every_span_as_its_units_read_it() {
        let bytes = corpus(20_000, 13);
        let toks = crate::lexer::lex(&bytes);
        let units = TokenUnits::read(&toks, &bytes);
        let of_tokens = |start: usize, end: usize| {
            let places = units.places(start, end);
            if places.is_empty() { <Fluctuation as AxisProfile>::identity() } else { units.fluctuation(places) }
        };
        let of_bytes = |start: usize, end: usize| Fluctuation::of_byte_span(&bytes, start, end);
        let tokens = fluctuation_pyramid(&bytes, &units, Leaves::Chunks);
        let byte_pyramid = byte_fluctuation_pyramid(&bytes, Leaves::Chunks);
        keeps_the_monoid_laws(&tokens);
        keeps_the_monoid_laws(&byte_pyramid);
        assert_eq!((tokens.chunks(), byte_pyramid.chunks()), (bytes.len() / CHUNK, bytes.len() / CHUNK));
        let n = bytes.len();
        for (start, end) in [(0, n), (1, n - 1), (CHUNK, 3 * CHUNK), (CHUNK - 5, 4 * CHUNK + 9), (100, 200), (n - 7, n), (0, 0)] {
            assert_eq!(span_of_chunks(&tokens, start, end, of_tokens), of_tokens(start, end), "tokens of {start}..{end}");
            assert_eq!(span_of_chunks(&byte_pyramid, start, end, of_bytes), of_bytes(start, end), "bytes {start}..{end}");
        }
        let tiles = crate::supertoken::supertokens_from(&toks, &bytes);
        let tile_tokens = fluctuation_pyramid(&bytes, &units, Leaves::Units(&tiles));
        let tile_bytes = byte_fluctuation_pyramid(&bytes, Leaves::Units(&tiles));
        for (k, (start, end)) in tile_spans(&tiles, n).enumerate() {
            assert_eq!(tile_tokens.chunk(k), Some(&of_tokens(start, end)), "the tokens of tile {k}");
            assert_eq!(tile_bytes.chunk(k), Some(&of_bytes(start, end)), "the bytes of tile {k}");
        }
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        let read = input.read();
        assert_eq!(**read.token_units(), units);
        for (start, end) in [(0, n), (77, 9_000), (CHUNK, 2 * CHUNK), (n - 100, n), (5, 5)] {
            assert_eq!(read.memory_of(start, end), crate::dependence::read_span(&bytes, &units, start, end), "{start}..{end}");
        }
        assert_eq!(read.memory_of(0, n), crate::dependence::read(&bytes, &toks), "the whole input");
        drop(read);
        let keeps = input.lattice().keeps();
        assert!(keeps.token_units && keeps.fluctuation_profiles && keeps.byte_fluctuation_profiles, "the readings are kept");
        let kept = input.lattice().kept();
        assert!(kept.token_units().is_some() && kept.fluctuation_profiles(Grain::Byte).is_some() && kept.byte_fluctuation_profiles(Grain::Byte).is_some());
        assert!(kept.fluctuation_profiles(Grain::Super).is_none(), "the supertokens' readings are made only when asked");
        let read = input.read();
        let spans: Vec<(usize, usize)> = tile_spans(read.supertokens(), n).collect();
        let each: Vec<_> = spans.iter().map(|&(start, end)| crate::dependence::read_span(&bytes, &units, start, end)).collect();
        assert_eq!(crate::dependence::read_spans(&bytes, &units, &spans), each, "the tiles read across the cores");
        assert_eq!(read.supertoken_memory(), each, "each supertoken's tile through the input");
        assert!(input.lattice().kept().fluctuation_profiles(Grain::Super).is_some(), "the supertokens' fluctuations are kept");
    }

    /// Each reading here is made on its first ask through an input's lattice,
    /// kept in a cell of its own, read again without being made again, counted
    /// against the memory limit, and seen with no bytes in hand. A reading no
    /// one asked for is not made.
    #[test]
    fn each_reading_is_made_on_its_first_ask_and_kept_in_a_cell_of_its_own() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = corpus(30_000, 17);
        let lattice = Arc::new(Lattice::new_in(&HERE));
        let input = Input::with(&bytes, Arc::clone(&lattice));
        let read = input.read();
        assert!(read.kept_seam_field().is_none(), "no seam field is kept before one is asked for, and asking whether makes none");
        let counts: *const Pyramid<ByteCounts> = read.byte_counts();
        assert_eq!(read.byte_counts().span(&bytes, 0), ByteCounts::of(&bytes));
        let stress: *const Pyramid<StressProfile> = read.stress_profiles(Grain::Byte);
        let units: *const Pyramid<StressProfile> = read.stress_profiles(Grain::Super);
        drop(read);
        let again = input.read();
        assert!(std::ptr::eq(counts, again.byte_counts()), "the byte counts are kept, so read again");
        assert!(std::ptr::eq(stress, again.stress_profiles(Grain::Byte)), "the stress profiles are kept, so read again");
        assert!(std::ptr::eq(stress, again.stress_profiles(Grain::Token)), "the token grain reads the chunks' profiles");
        assert!(std::ptr::eq(units, again.stress_profiles(Grain::Super)), "the supertokens' are kept apart");
        assert_eq!(again.line_ends().span(&bytes, 0), LineEnds::of(&bytes));
        let all = [
            again.magnitude_profiles(Grain::Byte).size(),
            again.spectral_profiles(Grain::Byte).size(),
            again.echo_profiles(Grain::Byte).size(),
            again.observation_profiles(Grain::Byte).size(),
            again.seam_profiles(Grain::Byte).size(),
            again.flow_profiles(Grain::Byte).size(),
            again.reference_profiles(Grain::Byte).size(),
            again.number_profiles(Grain::Byte).size(),
            again.indent_profiles(Grain::Byte).size(),
            again.bracket_profiles(Grain::Byte).size(),
            again.copy_profiles(Grain::Byte).map_or(0, Pyramid::size),
            again.lean_profiles(Grain::Byte).size(),
            again.byte_lean_profiles(Grain::Byte).size(),
            again.fluctuation_profiles(Grain::Byte).size(),
            again.byte_fluctuation_profiles(Grain::Byte).size(),
        ];
        assert!(all.iter().all(|&size| size > 0));
        let n = again.supertokens().len();
        assert!(n > 100, "the corpus has supertokens: {n}");
        let leaves = [
            again.magnitude_profiles(Grain::Super).chunks(),
            again.stress_profiles(Grain::Super).chunks(),
            again.spectral_profiles(Grain::Super).chunks(),
            again.echo_profiles(Grain::Super).chunks(),
            again.observation_profiles(Grain::Super).chunks(),
            again.seam_profiles(Grain::Super).chunks(),
            again.flow_profiles(Grain::Super).chunks(),
            again.reference_profiles(Grain::Super).chunks(),
            again.number_profiles(Grain::Super).chunks(),
            again.indent_profiles(Grain::Super).chunks(),
            again.bracket_profiles(Grain::Super).chunks(),
            again.copy_profiles(Grain::Super).map_or(0, Pyramid::chunks),
            again.surprisal_profiles(Grain::Super).map_or(0, Pyramid::chunks),
            again.lean_profiles(Grain::Super).chunks(),
            again.byte_lean_profiles(Grain::Super).chunks(),
            again.fluctuation_profiles(Grain::Super).chunks(),
            again.byte_fluctuation_profiles(Grain::Super).chunks(),
        ];
        assert!(leaves.iter().all(|&count| count == n), "a leaf a supertoken: {leaves:?} against {n}");
        assert_eq!(again.indent_profiles(Grain::Super).run(0, n), again.indentation(), "the tiles read every line");
        assert_eq!(again.bracket_profiles(Grain::Super).run(0, n), again.brackets(), "the tiles read every bracket");
        assert_eq!(again.number_profiles(Grain::Super).run(0, n), again.numbers(), "the tiles read every number");
        assert_eq!(again.copy_profiles(Grain::Super).map(|p| p.run(0, n)), again.copies(), "the tiles read every byte's copy");
        let lexed = crate::lexer::lex(&bytes);
        let claims = crate::selfref::analyze(&lexed, &bytes);
        assert_eq!(again.references(), claims.profile(), "the whole input's references are its claims'");
        assert!(again.references().numbers > 0, "with numbers past the last whole chunk read too");
        assert_eq!(again.numbers(), crate::numbers::of_tokens(&bytes, &lexed), "the whole input's numbers are its tokens'");
        assert!(!bytes.len().is_multiple_of(CHUNK) && again.numbers().count > 0, "with a tail past the last whole chunk");
        assert_eq!(again.indentation(), IndentProfile::of_lines(&bytes, 0, bytes.len()), "the whole input's indentation is its lines'");
        let brackets: BracketProfile = crate::profile::fold_tokens(0, &lexed, &AxisCtx::new(&bytes));
        assert!(brackets.opens.iter().sum::<u64>() > 0, "the corpus writes brackets");
        assert_eq!(again.brackets(), brackets, "the whole input's brackets are its lex's");
        let copies = crate::redundancy::copies(&bytes).expect("a short input");
        assert_eq!(again.copy_field().map(|field| &**field), Some(&copies), "the copy field is the one the bytes give");
        assert_eq!(again.copies(), Some(copies.profile(0, bytes.len())), "the whole input's copies are its field's");
        assert!(Arc::ptr_eq(&Arc::clone(again.observation_field()), again.observation_field()), "the observation profiles were read over the kept field");
        let sig = significant(&crate::lexer::lex(&bytes));
        let shape = crate::shape::analyze(&sig, &bytes);
        assert_eq!(again.shape_field().boundaries, shape.boundaries, "the shape field is the one the walk reads");
        let magnitude = crate::magnitude::analyze(&sig, &bytes);
        assert_eq!(again.magnitude_field().jumps, magnitude.jumps, "the magnitude field is the one the walk reads");
        assert_eq!(again.magnitude_field().total_energy.to_bits(), magnitude.total_energy.to_bits());
        let stress = crate::stress::analyze(&sig, &bytes);
        assert_eq!(again.stress_field().peaks, stress.peaks, "the stress field is the one the walk reads");
        assert_eq!(again.stress_field().fractures, stress.fractures);
        let flow = crate::flow::analyze(&sig, &bytes, crate::flow::Signal::Magnitude);
        assert_eq!(again.flow_field().reversals, flow.reversals, "the flow field is the one the walk reads");
        assert_eq!(again.significant_tokens().as_slice(), sig.as_slice(), "the fields are read from the significant tokens of the lex");
        assert_eq!(
            again.stress_field().depth_at(again.significant_tokens(), sig[sig.len() / 2].start()),
            stress.frames[sig.len() / 2].depth,
            "a kept field answers for a byte with the kept tokens"
        );
        let spectral = crate::spectral::analyze(&bytes);
        assert_eq!(again.spectral_field().boundaries, spectral.boundaries, "the spectral field is the one the walk reads");
        let seam = crate::seam::analyze(&bytes);
        assert_eq!(again.seam_field().cuts, seam.cuts, "the seam field is the one the walk reads");
        assert!(again.kept_seam_field().is_some_and(|field| Arc::ptr_eq(field, again.seam_field())), "the field kept is the one made");
        drop(again);
        let kept = lattice.kept();
        assert!(kept.observation_field().is_some() && kept.shape_field().is_some(), "the fields are kept");
        assert!(kept.magnitude_field().is_some() && kept.stress_field().is_some(), "the fields are kept");
        assert!(kept.flow_field().is_some() && kept.spectral_field().is_some() && kept.seam_field().is_some(), "the fields are kept");
        assert!(kept.byte_counts().is_some() && kept.line_ends().is_some() && kept.flow_profiles(Grain::Byte).is_some());
        assert!(kept.reference_profiles(Grain::Byte).is_some() && kept.references_field().is_some(), "the references are kept");
        assert!(lattice.keeps().reference_profiles && lattice.keeps().references_field, "and the lattice says so");
        assert!(kept.number_profiles(Grain::Byte).is_some() && lattice.keeps().number_profiles, "the number profiles are kept");
        assert!(kept.indent_profiles(Grain::Byte).is_some() && kept.bracket_profiles(Grain::Byte).is_some(), "the nesting readings are kept");
        assert!(kept.copy_profiles(Grain::Byte).is_some() && kept.copy_field().is_some(), "the copies are kept");
        assert!(kept.lean_profiles(Grain::Byte).is_some() && kept.byte_lean_profiles(Grain::Byte).is_some(), "the lean is kept at both rungs");
        assert!(kept.lean_profiles(Grain::Super).is_some() && kept.byte_lean_profiles(Grain::Super).is_some(), "and over the supertokens");
        assert!(kept.fluctuation_profiles(Grain::Byte).is_some() && kept.byte_fluctuation_profiles(Grain::Super).is_some(), "the fluctuation is kept at both rungs");
        assert!(kept.token_units().is_some() && lattice.keeps().token_units, "with the token reading it is read from");
        assert!(kept.magnitude_profiles(Grain::Super).is_some() && kept.surprisal_profiles(Grain::Super).is_some(), "the supertokens' profiles are kept");
        assert!(kept.supertokens().is_some_and(|units| units.len() == n) && lattice.keeps().supertokens, "with the supertokens");
        assert!(kept.tokens().is_some(), "the lex the axes read is kept with them");
        assert!(kept.feeds().is_none(), "no byte cut was asked for");
        drop(kept);
        assert!(lattice.keeps().indent_profiles && lattice.keeps().bracket_profiles, "and the lattice says the nesting readings are kept");
        assert!(lattice.keeps().copy_profiles && lattice.keeps().copy_field, "and the lattice says the copies are kept");
        assert!(lattice.keeps().significant_tokens, "the tokens the fields are read from are kept once for all four");
        assert_eq!(HERE.kept(), lattice.size() as u64, "the accountant counts what the lattice keeps");
    }

    /// Every text layer, each sentence and clause rule with each of the
    /// others, has a place of its own among the cells.
    #[test]
    fn every_text_layer_has_a_place_of_its_own() {
        let mut rules = Vec::new();
        for marks in [SentenceEnd::Marks, SentenceEnd::MarksThenNoLowercase, SentenceEnd::MarksNotAbbreviated] {
            for line_ends in [LineEnd::Never, LineEnd::BeforeNoLowercase] {
                rules.push(SentenceRule { marks, line_ends });
            }
        }
        let mut layers = vec![TextLayer::Lines, TextLayer::Paragraphs, TextLayer::Document];
        layers.extend(rules.iter().map(|&rule| TextLayer::Sentences(rule)));
        for clause in [ClauseEnd::EveryMark, ClauseEnd::StrongMarks] {
            layers.extend(rules.iter().map(|&rule| TextLayer::Clauses(rule, clause)));
        }
        let mut places: Vec<usize> = layers.iter().map(|&layer| layer_place(layer)).collect();
        places.sort_unstable();
        assert_eq!(places, (0..TEXT_LAYERS).collect::<Vec<_>>(), "each of the {} layers in a place of its own", layers.len());
    }

    /// A text layer's units, its profiles and its gravity are made on the
    /// first ask and kept apart from the role cut's; each profile reads each
    /// unit as the unit's tokens read it; the lattice says what it keeps,
    /// counts it, and drops it with its other readings.
    #[test]
    fn a_text_layers_readings_are_made_on_the_first_ask_and_kept_apart() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = corpus(30_000, 17);
        let lattice = Arc::new(Lattice::new_in(&HERE));
        let input = Input::with(&bytes, Arc::clone(&lattice));
        let sentences = TextLayer::Sentences(crate::supertoken::SENTENCE_RULE);
        let toks = crate::lexer::lex(&bytes);
        let cut = crate::supertoken::text_units(&toks, &bytes, sentences);
        assert!(cut.len() > 100, "the corpus has sentences: {}", cut.len());
        assert_eq!(lattice.keeps().text_layers, 0, "no layer is kept before one is asked for");
        let read = input.read();
        let units: *const Vec<crate::supertoken::SuperToken> = &**read.text_units(sentences);
        let magnitudes: *const Pyramid<MagnitudeProfile> = read.magnitude_profiles(sentences);
        let roles: *const Pyramid<MagnitudeProfile> = read.magnitude_profiles(Grain::Super);
        assert!(!std::ptr::eq(magnitudes, roles), "the layer's profiles are kept apart from the role cut's");
        assert_eq!(read.text_units(sentences).as_slice(), cut.as_slice(), "the units are the layer's cut of the lex");
        assert_eq!(read.units_at(sentences).map(|units| units.len()), Some(cut.len()));
        assert!(read.units_at(Grain::Byte).is_none(), "the chunks have no units");
        let bare = AxisCtx::new(&bytes);
        units_read_as_their_tokens(&bytes, &cut, &toks, read.magnitude_profiles(sentences), |i, t| MagnitudeProfile::of_token(i, t, &bare));
        units_read_as_their_tokens(&bytes, &cut, &toks, read.bracket_profiles(sentences), |i, t| BracketProfile::of_token(i, t, &bare));
        assert_eq!(read.indent_profiles(sentences).run(0, cut.len()), read.indentation(), "the layer's tiles read every line");
        let gravity = Readings::read_units(&cut, &toks);
        assert_eq!(read.text_gravity(sentences).len(), gravity.len(), "the layer's gravity is read over its units");
        drop(read);
        let again = input.read();
        assert!(std::ptr::eq(units, &**again.text_units(sentences)), "the units are kept, so read again");
        assert!(std::ptr::eq(magnitudes, again.magnitude_profiles(sentences)), "the profiles are kept, so read again");
        drop(again);
        let keeps = lattice.keeps();
        assert_eq!(keeps.text_layers, 1, "one layer's units are kept");
        assert!(keeps.magnitude_profiles && keeps.bracket_profiles && keeps.indent_profiles && keeps.gravity_readings, "and its readings");
        let kept = lattice.kept();
        assert!(kept.text_units(sentences).is_some_and(|units| units.len() == cut.len()) && kept.text_gravity(sentences).is_some());
        assert!(kept.magnitude_profiles(sentences).is_some() && kept.text_units(TextLayer::Lines).is_none(), "and no other layer's");
        drop(kept);
        assert_eq!(HERE.kept(), lattice.size() as u64, "the accountant counts what the lattice keeps");
        assert!(lattice.drop_all(), "the layer's readings are dropped with the rest");
        assert_eq!(lattice.keeps().text_layers, 0, "and none is kept after");
        assert!(!lattice.keeps().magnitude_profiles);
    }

    /// After a scan has kept the significant parts of the lex, the token fields
    /// are read from significant tokens made from those parts, with no second
    /// lex and no stream of every token kept, and every token, where a reading
    /// asks for them, is made from the parts too: each the lex's, from the one
    /// part of a lex below the size the parallel lexer starts at and from the
    /// parts of one across the cores.
    #[test]
    fn readings_after_a_scan_are_made_from_its_kept_parts_with_no_second_lex() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        for len in [30_000, crate::parallel_lex::active_parallel_threshold() * 3] {
            let bytes = corpus(len, 29);
            let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
            // The parts kept as a scan that lexes the whole input keeps them,
            // whichever route the scan below takes at this size.
            assert!(input.read().keep_lexer_parts(&mut crate::parallel_lex::lex_significant_parts_owned(&bytes)), "the parts are kept");
            let word = crate::parse(r"\W").expect("the pattern parses");
            assert_eq!(crate::scan_in(&word, &input), crate::engine::scan_reading_lex(&word, &bytes, None));
            let lexed = crate::lexer::lex(&bytes);
            let sig = significant(&lexed);
            let read = input.read();
            assert_eq!(read.significant_tokens().as_slice(), sig.as_slice(), "made from the parts, they are the lex's");
            assert_eq!(read.magnitude_field().jumps, crate::magnitude::analyze(&sig, &bytes).jumps);
            assert_eq!(read.stress_field().peaks, crate::stress::analyze(&sig, &bytes).peaks);
            drop(read);
            let keeps = input.lattice().keeps();
            assert!(keeps.significant_tokens && !keeps.tokens, "no stream of every token was made or kept");
            let read = input.read();
            assert_eq!(read.tokens(), lexed.as_slice(), "every token made from the parts is the lex's");
            assert!(read.flow_profiles(Grain::Byte).size() > 0, "a profile reads them");
            drop(read);
            assert!(input.lattice().keeps().tokens, "and they are kept");
        }
    }

    /// The echo and relation fields and the gravity readings at each grain
    /// through an input are those a read of the bytes makes: kept, so handed
    /// back again on a second ask, counted by the memory limit, and the echo
    /// field made for the call under other settings.
    #[test]
    fn the_echo_relation_and_gravity_readings_through_an_input_are_those_of_the_bytes_and_kept() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = corpus(30_000, 31);
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        let lexed = crate::lexer::lex(&bytes);
        let plain = crate::echo::EchoConfig::default();
        let echo = crate::echo::analyze(&lexed, &bytes);
        let kept = crate::echo::analyze_in(&input, &plain);
        assert_eq!(kept.frames, echo.frames, "the echo field is the one the bytes give");
        assert!(Arc::ptr_eq(&kept, &crate::echo::analyze_in(&input, &plain)), "kept, so handed back again");
        let shaped = crate::echo::EchoConfig { orbit: crate::orbit::OrbitGroup::Shape, ..plain };
        assert_eq!(crate::echo::analyze_in(&input, &shaped).frames, crate::echo::analyze_with(&lexed, &bytes, &shaped).frames, "other settings");
        assert_eq!(crate::echo::analyze_in(bytes.as_slice(), &plain).frames, echo.frames, "over bytes");
        let relation = crate::relation::analyze(&lexed, &bytes);
        let kept = crate::relation::analyze_in(&input);
        assert_eq!((&kept.spans, &kept.edges, &kept.chords, kept.nesting_load), (&relation.spans, &relation.edges, &relation.chords, relation.nesting_load));
        assert!(Arc::ptr_eq(&kept, &crate::relation::analyze_in(&input)), "kept, so handed back again");
        assert_eq!(crate::relation::analyze_in(bytes.as_slice()).edges, relation.edges, "over bytes");
        let report = crate::relation::report(&lexed, &bytes);
        assert_eq!(crate::relation::report_in(&input), report, "the relation numbers are the ones the bytes give");
        assert!(std::ptr::eq(input.read().relation_report(), input.read().relation_report()), "kept, so handed back again");
        assert_eq!(crate::relation::report_in(bytes.as_slice()), report, "over bytes");
        let memory = crate::dependence::read(&bytes, &lexed);
        let kept = crate::dependence::read_in(&input);
        assert_eq!(*kept, memory, "the memory reading is the one the bytes give");
        assert!(Arc::ptr_eq(&kept, &crate::dependence::read_in(&input)), "kept, so handed back again");
        assert_eq!(*crate::dependence::read_in(bytes.as_slice()), memory, "over bytes");
        for grain in [Grain::Byte, Grain::Token, Grain::Super] {
            let plain = Readings::read(grain, &bytes, &lexed);
            let kept = Readings::read_in(&input, grain);
            assert_eq!((&kept.strain, &kept.binding, &kept.class), (&plain.strain, &plain.binding, &plain.class), "{grain:?}");
            assert!(Arc::ptr_eq(&kept, &Readings::read_in(&input, grain)), "{grain:?} kept, so handed back again");
        }
        assert_eq!(Readings::read_in(bytes.as_slice(), Grain::Token).strain, Readings::read(Grain::Token, &bytes, &lexed).strain, "over bytes");
        // The contexts and the orbit tokens are read over the kept lex.
        let cfg = crate::context::ContextConfig::default();
        let (read_in, read) = (crate::context::Contexts::read_in(&input, &cfg), crate::context::Contexts::read(&lexed, &bytes, &cfg));
        assert_eq!((&read_in.field.at_token, &read_in.live_periods), (&read.field.at_token, &read.live_periods), "the contexts");
        let shape = crate::orbit::OrbitGroup::Shape;
        assert_eq!(crate::orbit::tokenize_in(&input, shape), crate::orbit::tokenize_tokens(&lexed, &bytes, shape), "the orbit tokens");
        let keeps = input.lattice().keeps();
        assert!(keeps.echo_field && keeps.relation_field && keeps.relation_report, "the fields and the relation numbers are kept");
        assert!(keeps.memory && keeps.gravity_readings, "and the readings");
        assert_eq!(HERE.kept(), input.lattice().size() as u64, "and counted by the limit");
    }

    /// A lattice keeping only a reading of the axes says so, and gives way
    /// under the memory limit as one keeping any other reading does: the
    /// lattice read least recently is dropped first.
    #[test]
    fn a_lattice_keeping_only_an_axis_reading_reads_as_keeping_and_gives_way() {
        static HERE: Accountant = Accountant::new(false);
        let bytes = corpus(30_000, 23);
        let size = observation_bytes(&crate::observation::analyze(&bytes)) as u64;
        HERE.set(Memory::Bytes(size * 2 + size / 2));
        let inputs: Vec<Input<'_>> = (0..3).map(|_| Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)))).collect();
        assert!(!inputs[0].read().observation_field().frames.is_empty());
        assert!(inputs[0].lattice().keeps().observation_field, "the field is kept");
        assert!(inputs[0].lattice().keeps_any(), "and the lattice says it keeps a reading");
        assert!(!inputs[1].read().observation_field().frames.is_empty());
        assert!(!inputs[0].read().observation_field().frames.is_empty(), "read again, so the second is the least recently read");
        assert!(!inputs[2].read().observation_field().frames.is_empty());
        assert!(inputs[0].lattice().keeps_any(), "read recently, kept");
        assert!(!inputs[1].lattice().keeps_any(), "read least recently, dropped");
        assert!(inputs[2].lattice().keeps().observation_field, "the newest reading is kept");
        assert!(HERE.kept() <= HERE.budget(), "{} bytes kept against a limit of {}", HERE.kept(), HERE.budget());
    }

    /// What a field reads, down to the bit of each number.
    fn same_magnitude(a: &MagnitudeField, b: &MagnitudeField) -> bool {
        a.n_tokens == b.n_tokens
            && a.jumps == b.jumps
            && a.total_energy.to_bits() == b.total_energy.to_bits()
            && a.outliers() == b.outliers()
            && a.frames.iter().zip(&b.frames).all(|(x, y)| {
                x.magnitude.to_bits() == y.magnitude.to_bits() && x.gradient.to_bits() == y.gradient.to_bits() && x.energy.to_bits() == y.energy.to_bits()
            })
            && a.frames.len() == b.frames.len()
    }

    /// One function per axis takes bytes or an input and hands back the field
    /// the walk reads. Through an input under the default settings it is the
    /// field the lattice keeps, the same one each ask; under other settings it
    /// is made for the ask, and the lattice keeps nothing of it. A caller can
    /// hold it past the input.
    #[test]
    fn each_axis_reads_through_an_input_what_its_walk_reads_of_the_bytes() {
        use crate::{flow, magnitude, observation, seam, shape, spectral, stress};
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = corpus(90_000, 29);
        let sig = significant(&crate::lexer::lex(&bytes));
        let lattice = Arc::new(Lattice::new_in(&HERE));
        let input = Input::with(&bytes, Arc::clone(&lattice));

        let kept = magnitude::analyze_in(&input, &magnitude::MagnitudeConfig::default());
        assert!(Arc::ptr_eq(&kept, &magnitude::analyze_in(&input, &magnitude::MagnitudeConfig::default())), "the kept field, asked again");
        let walk = magnitude::analyze(&sig, &bytes);
        assert!(same_magnitude(&kept, &walk), "through an input");
        assert!(same_magnitude(&magnitude::analyze_in(bytes.as_slice(), &magnitude::MagnitudeConfig::default()), &walk), "over bytes");
        let cfg = magnitude::MagnitudeConfig { jump_threshold: 1.0, ..magnitude::MagnitudeConfig::default() };
        let other = magnitude::analyze_in(&input, &cfg);
        assert!(!Arc::ptr_eq(&kept, &other), "other settings read a fresh field");
        assert!(same_magnitude(&other, &magnitude::analyze_with(&sig, &bytes, &cfg)), "under other settings");
        assert!(same_magnitude(&magnitude::analyze_in(&input, &magnitude::MagnitudeConfig::default()), &walk), "the kept field holds the default settings");

        let kept = stress::analyze_in(&input, &stress::StressConfig::default());
        assert!(Arc::ptr_eq(&kept, &stress::analyze_in(&input, &stress::StressConfig::default())));
        let walk = stress::analyze(&sig, &bytes);
        assert_eq!((&kept.peaks, &kept.fractures, kept.max_depth), (&walk.peaks, &walk.fractures, walk.max_depth));
        let over_bytes = stress::analyze_in(bytes.as_slice(), &stress::StressConfig::default());
        assert_eq!((&over_bytes.peaks, &over_bytes.fractures), (&walk.peaks, &walk.fractures));
        let cfg = stress::StressConfig { peak_min_depth: 1, ..stress::StressConfig::default() };
        let other = stress::analyze_in(&input, &cfg);
        assert!(!Arc::ptr_eq(&kept, &other));
        assert_eq!(other.peaks, stress::analyze_with(&sig, &bytes, &cfg).peaks);

        let kept = flow::analyze_in(&input, flow::Signal::Magnitude, &flow::FlowConfig::default());
        assert!(Arc::ptr_eq(&kept, &flow::analyze_in(&input, flow::Signal::Magnitude, &flow::FlowConfig::default())));
        let walk = flow::analyze(&sig, &bytes, flow::Signal::Magnitude);
        assert_eq!(kept.reversals, walk.reversals);
        assert_eq!(flow::analyze_in(bytes.as_slice(), flow::Signal::Magnitude, &flow::FlowConfig::default()).reversals, walk.reversals);
        let cfg = flow::FlowConfig { window: 8, ..flow::FlowConfig::default() };
        let other = flow::analyze_in(&input, flow::Signal::Magnitude, &cfg);
        assert!(!Arc::ptr_eq(&kept, &other));
        assert_eq!(other.reversals, flow::analyze_with(&sig, &bytes, flow::Signal::Magnitude, &cfg).reversals);
        let depth = flow::analyze_in(&input, flow::Signal::StressDepth, &flow::FlowConfig::default());
        assert!(!Arc::ptr_eq(&kept, &depth), "another signal reads a fresh field");
        assert_eq!(depth.reversals, flow::analyze(&sig, &bytes, flow::Signal::StressDepth).reversals);

        let kept = shape::analyze_in(&input, &shape::ShapeConfig::default());
        assert!(Arc::ptr_eq(&kept, &shape::analyze_in(&input, &shape::ShapeConfig::default())));
        let walk = shape::analyze(&sig, &bytes);
        assert_eq!(kept.boundaries, walk.boundaries);
        assert_eq!(shape::analyze_in(bytes.as_slice(), &shape::ShapeConfig::default()).boundaries, walk.boundaries);
        let cfg = shape::ShapeConfig { cp_min_gap: 2, ..shape::ShapeConfig::default() };
        let other = shape::analyze_in(&input, &cfg);
        assert!(!Arc::ptr_eq(&kept, &other));
        assert_eq!(other.boundaries, shape::analyze_with(&sig, &bytes, &cfg).boundaries);

        let kept = observation::analyze_in(&input, &observation::ObservationConfig::default());
        assert!(Arc::ptr_eq(&kept, &observation::analyze_in(&input, &observation::ObservationConfig::default())));
        let walk = observation::analyze(&bytes);
        assert_eq!(kept.contested, walk.contested);
        assert_eq!(observation::analyze_in(bytes.as_slice(), &observation::ObservationConfig::default()).contested, walk.contested);
        let cfg = observation::ObservationConfig { contested_min_gap: 16, ..observation::ObservationConfig::default() };
        let other = observation::analyze_in(&input, &cfg);
        assert!(!Arc::ptr_eq(&kept, &other));
        assert_eq!(other.contested, observation::analyze_with(&bytes, &cfg).contested);

        let kept = spectral::analyze_in(&input, &spectral::SpectralConfig::default());
        assert!(Arc::ptr_eq(&kept, &spectral::analyze_in(&input, &spectral::SpectralConfig::default())));
        let walk = spectral::analyze(&bytes);
        assert_eq!(kept.boundaries, walk.boundaries);
        assert_eq!(spectral::analyze_in(bytes.as_slice(), &spectral::SpectralConfig::default()).boundaries, walk.boundaries);
        let cfg = spectral::SpectralConfig { hop: 8, ..spectral::SpectralConfig::default() };
        let other = spectral::analyze_in(&input, &cfg);
        assert!(!Arc::ptr_eq(&kept, &other));
        assert_eq!(other.boundaries, spectral::analyze_with(&bytes, &cfg).boundaries);

        let kept = seam::analyze_in(&input, &seam::SeamConfig::default());
        assert!(Arc::ptr_eq(&kept, &seam::analyze_in(&input, &seam::SeamConfig::default())));
        let walk = seam::analyze(&bytes);
        assert_eq!(kept.cuts, walk.cuts);
        assert_eq!(seam::analyze_in(bytes.as_slice(), &seam::SeamConfig::default()).cuts, walk.cuts);
        let cfg = seam::SeamConfig { cut_threshold: 1.0, ..seam::SeamConfig::default() };
        let other = seam::analyze_in(&input, &cfg);
        assert!(!Arc::ptr_eq(&kept, &other));
        assert_eq!(other.cuts, seam::analyze_with(&bytes, &cfg).cuts);

        let held = magnitude::analyze_in(&input, &magnitude::MagnitudeConfig::default());
        drop(input);
        assert!(lattice.drop_all(), "the readings were kept");
        assert_eq!(HERE.kept(), 0, "a dropped field stops counting against the limit");
        assert!(same_magnitude(&held, &magnitude::analyze(&sig, &bytes)), "and its holder still reads it, past the input and the drop");
    }

    /// A field that does not fit the memory limit is made fresh for each ask,
    /// and reads as the kept one would.
    #[test]
    fn a_field_that_does_not_fit_is_a_fresh_one_for_each_ask() {
        use crate::magnitude;
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(0));
        let bytes = corpus(30_000, 31);
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        let cfg = magnitude::MagnitudeConfig::default();
        let (first, second) = (magnitude::analyze_in(&input, &cfg), magnitude::analyze_in(&input, &cfg));
        assert!(!Arc::ptr_eq(&first, &second), "nothing to share");
        assert!(same_magnitude(&first, &second));
        assert!(same_magnitude(&first, &magnitude::analyze(&significant(&crate::lexer::lex(&bytes)), &bytes)));
        assert!(!input.lattice().keeps_any(), "nothing is kept");
        assert_eq!(HERE.kept(), 0);
    }

    /// A reading that does not fit the memory limit is made for the read that
    /// asks for it, reads as a kept one would, and is not kept.
    #[test]
    fn a_reading_that_does_not_fit_is_made_for_its_read_alone() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(0));
        let bytes = corpus(20_000, 19);
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        let read = input.read();
        assert_eq!(read.byte_counts().span(&bytes, 0), ByteCounts::of(&bytes));
        let first: *const Pyramid<EchoProfile> = read.echo_profiles(Grain::Byte);
        assert!(std::ptr::eq(first, read.echo_profiles(Grain::Byte)), "one read makes a reading once");
        drop(read);
        assert!(!input.lattice().keeps_any(), "nothing is kept");
        assert_eq!(HERE.kept(), 0);
    }
}
