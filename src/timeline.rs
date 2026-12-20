//! Time for every timed stream, on one line.
//!
//! A timed stream counts its time in ticks of its own: a sample frame of
//! audio, a track's timescale in an MP4 file, a Matroska Segment's
//! timestamp scale, a cue's millisecond, a log stamp's nanosecond. A
//! [`Tick`] is such a tick as an exact fraction of a second, and a [`Timed`]
//! stream holds each of its units as a [`Span`] of its own ticks, so no time
//! is rounded where it is read.
//!
//! A [`Grid`] is the finest step every tick of a set of streams lands on:
//! `1 / steps` of a second, `steps` the least common multiple of the ticks'
//! denominators. Placed on it, the spans of several streams are integers,
//! and two times compare, add and subtract exactly. [`Exact`] compares a
//! time against one of any other tick by cross multiplication instead, with
//! no grid. A time can also be rounded to a fixed tick, a nanosecond or a
//! flick, or read as seconds in a float; those forms round some ticks, and
//! the joins here take each form, so their answers can be checked against
//! the exact ones.
//!
//! [`during`] pairs the units of one stream with the units of another whose
//! spans hold them, and [`within`] counts the points of two streams at most
//! a reach apart; each is one sweep over the two streams sorted by start.
//! [`best_shift`] finds the shift at which one stream's spans share the
//! most time with another's, such as cues against the times audio is not
//! silent ([`complement`]): the offset that lines two files up.
//!
//! [`TimeRange`] is a reading on the lattice's chunk grid: the earliest and
//! the latest time of the units that start in a span. Two of them join by
//! taking the earlier and the later, so the join of a run of chunks holds
//! every chunk's range, and a [`Pyramid`] of them passes over every run of
//! chunks whose range misses a window of time.

use std::cmp::Ordering;

use crate::lattice::{CHUNK, Monoid, Pyramid};
use crate::supertoken::Role;
use crate::token::{Token, TokenKind};
use crate::typed::Clock;

/// The ticks a second of a nanosecond clock.
pub const NANOS_A_SECOND: u64 = 1_000_000_000;

/// The ticks a second of a flick clock: 705,600,000, which the common video
/// frame rates and audio sample rates divide.
pub const FLICKS_A_SECOND: u64 = 705_600_000;

/// The greatest common divisor of `a` and `b`.
fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// A tick as an exact fraction of a second, `num / den` seconds, in lowest
/// terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tick {
    num: u32,
    den: u32,
}

impl Tick {
    /// A millisecond: the tick of a WebVTT or SubRip cue.
    pub const MILLISECOND: Tick = Tick { num: 1, den: 1000 };
    /// A nanosecond: the tick of a log stamp.
    pub const NANOSECOND: Tick = Tick { num: 1, den: 1_000_000_000 };

    /// The tick of `num / den` seconds, in lowest terms.
    ///
    /// # Errors
    ///
    /// Either part is zero, or a part of the fraction in lowest terms passes
    /// 32 bits.
    pub fn new(num: u64, den: u64) -> Result<Tick, String> {
        if num == 0 || den == 0 {
            return Err(format!("a tick of {num}/{den} seconds, which is no time"));
        }
        let common = gcd(u128::from(num), u128::from(den));
        let low_num = u32::try_from(u128::from(num) / common).map_err(|e| format!("a tick of {num}/{den} seconds, whose numerator in lowest terms passes 32 bits ({e})"))?;
        let low_den = u32::try_from(u128::from(den) / common).map_err(|e| format!("a tick of {num}/{den} seconds, whose denominator in lowest terms passes 32 bits ({e})"))?;
        Ok(Tick { num: low_num, den: low_den })
    }

    /// The tick's numerator: a tick is `num / den` seconds.
    #[must_use]
    pub fn num(self) -> u32 {
        self.num
    }

    /// The tick's denominator.
    #[must_use]
    pub fn den(self) -> u32 {
        self.den
    }

    /// The order of `ticks` of this tick against `other_ticks` of `other`,
    /// exactly: each side multiplied out over the other's denominator, which
    /// fits 128 bits for any two ticks.
    #[must_use]
    pub fn compare(self, ticks: i64, other: Tick, other_ticks: i64) -> Ordering {
        let left = i128::from(ticks) * i128::from(self.num) * i128::from(other.den);
        let right = i128::from(other_ticks) * i128::from(other.num) * i128::from(self.den);
        left.cmp(&right)
    }

    /// `ticks` of this tick as whole ticks of a clock of `per_second` ticks
    /// a second, the nearest, a half rounded away from zero.
    ///
    /// # Errors
    ///
    /// The ticks of that clock pass 64 bits.
    pub fn rounded(self, ticks: i64, per_second: u64) -> Result<i64, String> {
        let past = || format!("{ticks} ticks of {}/{} seconds pass 64 bits at {per_second} ticks a second", self.num, self.den);
        let den = i128::from(self.den);
        let top = i128::from(ticks).checked_mul(i128::from(self.num)).and_then(|top| top.checked_mul(i128::from(per_second))).ok_or_else(past)?;
        let twice = top.checked_mul(2).and_then(|twice| twice.checked_add(if top < 0 { -den } else { den })).ok_or_else(past)?;
        i64::try_from(twice / (2 * den)).map_err(|e| format!("{} ({e})", past()))
    }

    /// `ticks` of this tick in seconds, as the nearest float to the product
    /// of floats.
    #[must_use]
    pub fn seconds(self, ticks: i64) -> f64 {
        ticks as f64 * f64::from(self.num) / f64::from(self.den)
    }
}

/// The finest step every tick of a set lands on: `1 / steps` of a second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    steps: u128,
}

impl Grid {
    /// The grid every tick of `ticks` lands on, its steps a second the least
    /// common multiple of their denominators.
    ///
    /// # Errors
    ///
    /// No ticks, or a least common multiple past 128 bits.
    pub fn of(ticks: &[Tick]) -> Result<Grid, String> {
        let mut steps: Option<u128> = None;
        for tick in ticks {
            let den = u128::from(tick.den);
            steps = Some(match steps {
                None => den,
                Some(steps) => (steps / gcd(steps, den)).checked_mul(den).ok_or_else(|| "the steps a second a grid of these ticks needs pass 128 bits".to_string())?,
            });
        }
        steps.map(|steps| Grid { steps }).ok_or_else(|| "a grid of no ticks".to_string())
    }

    /// The grid's steps a second.
    #[must_use]
    pub fn steps(self) -> u128 {
        self.steps
    }

    /// The whole steps one `tick` spans.
    ///
    /// # Errors
    ///
    /// The tick's denominator does not divide the grid's steps, or the steps
    /// one tick spans pass 128 bits.
    pub fn factor(self, tick: Tick) -> Result<u128, String> {
        let den = u128::from(tick.den);
        if !self.steps.is_multiple_of(den) {
            return Err(format!("a tick of {}/{} seconds, which does not land on a grid of {} steps a second", tick.num, tick.den, self.steps));
        }
        u128::from(tick.num).checked_mul(self.steps / den).ok_or_else(|| format!("a tick of {}/{} seconds spans more steps of a grid of {} a second than fit in 128 bits", tick.num, tick.den, self.steps))
    }

    /// `ticks` of `tick` on the grid, exactly.
    ///
    /// # Errors
    ///
    /// The tick does not land on the grid, or the steps pass 128 bits.
    pub fn place(self, tick: Tick, ticks: i64) -> Result<i128, String> {
        let factor = i128::try_from(self.factor(tick)?).map_err(|e| format!("a tick of {}/{} seconds spans more grid steps than fit in 128 bits ({e})", tick.num, tick.den))?;
        i128::from(ticks).checked_mul(factor).ok_or_else(|| format!("{ticks} ticks of {}/{} seconds pass 128 bits on the grid", tick.num, tick.den))
    }
}

/// A time with its tick, ordered against a time of any other tick exactly,
/// by [`Tick::compare`].
#[derive(Clone, Copy, Debug)]
pub struct Exact {
    pub ticks: i64,
    pub tick: Tick,
}

impl PartialEq for Exact {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Exact {}

impl PartialOrd for Exact {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Exact {
    fn cmp(&self, other: &Self) -> Ordering {
        self.tick.compare(self.ticks, other.tick, other.ticks)
    }
}

impl Exact {
    /// No time: the offset that moves nothing.
    pub const ZERO: Exact = Exact { ticks: 0, tick: Tick::NANOSECOND };

    /// The time `ticks` of `tick`.
    #[must_use]
    pub fn of(ticks: i64, tick: Tick) -> Exact {
        Exact { ticks, tick }
    }

    /// The time moved the other way.
    ///
    /// # Errors
    ///
    /// `i64::MIN` ticks, which have no opposite in 64 bits.
    pub fn negated(self) -> Result<Exact, String> {
        Ok(Exact { ticks: self.ticks.checked_neg().ok_or_else(|| format!("{} ticks have no opposite in 64 bits", self.ticks))?, tick: self.tick })
    }
}

/// How an input's times are dated: an undated input's (media, subtitles)
/// count from its own start; a dated input's (log stamps) are instants,
/// each read in the input's zone where it writes none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dating {
    Undated,
    Dated,
}

/// One input on the shared time line: how it is dated, where an undated
/// one's zero is on its own clock, and the offset given for it, which
/// overrides any rule.
///
/// A container's zero is its tracks' [`earliest`] start, so the tracks of
/// one file keep their positions relative to each other. A file of one track
/// that counts from the media's start, a WAV or a cue file, has its zero at
/// the clock's zero, so subtitles meet their media as they are written.
#[derive(Clone, Copy, Debug)]
pub struct Input {
    pub dating: Dating,
    pub zero: Exact,
    pub offset: Option<Exact>,
}

/// Where a file of several tracks starts: the earliest start of `tracks`,
/// compared exactly across their ticks; `None` for tracks with no units.
#[must_use]
pub fn earliest(tracks: &[Timed]) -> Option<Exact> {
    tracks.iter().filter(|timed| !timed.spans.is_empty()).map(|timed| Exact { ticks: timed.range().earliest, tick: timed.tick }).min()
}

/// The shifts two inputs take onto the shared time line, by the layered
/// rule: an offset given for an input is its shift; an undated input with
/// none is moved back by its zero, so it starts at the line's zero; a dated
/// input with none stays at its instants. A dated input and an undated
/// one, neither given an offset, meet on no common clock, and are refused.
///
/// # Errors
///
/// A dated input and an undated one with no offset for either, or a zero
/// with no opposite in 64 bits.
pub fn line_up(a: Input, b: Input) -> Result<(Exact, Exact), String> {
    let shift = |input: Input| -> Result<Exact, String> {
        match (input.offset, input.dating) {
            (Some(offset), _) => Ok(offset),
            (None, Dating::Dated) => Ok(Exact::ZERO),
            (None, Dating::Undated) => input.zero.negated(),
        }
    };
    if a.dating != b.dating && a.offset.is_none() && b.offset.is_none() {
        return Err("a dated input and an undated one meet on no common clock: give one of them an offset, such as the dated input's first stamp, or a measured offset".to_string());
    }
    Ok((shift(a)?, shift(b)?))
}

/// A relation between the times of two units `a` and `b`: Allen's thirteen,
/// each strict as Allen defines it, and `Within`, the two at most a reach
/// apart (zero where they overlap).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimeRelation {
    Before,
    After,
    Meets,
    MetBy,
    Overlaps,
    OverlappedBy,
    Starts,
    StartedBy,
    During,
    Contains,
    Finishes,
    FinishedBy,
    Equals,
    Within,
}

/// Each relation and the name a pattern uses for it.
pub const TIME_RELATIONS: [(TimeRelation, &str); 14] = [
    (TimeRelation::Before, "before"),
    (TimeRelation::After, "after"),
    (TimeRelation::Meets, "meets"),
    (TimeRelation::MetBy, "metby"),
    (TimeRelation::Overlaps, "overlaps"),
    (TimeRelation::OverlappedBy, "overlappedby"),
    (TimeRelation::Starts, "starts"),
    (TimeRelation::StartedBy, "startedby"),
    (TimeRelation::During, "during"),
    (TimeRelation::Contains, "contains"),
    (TimeRelation::Finishes, "finishes"),
    (TimeRelation::FinishedBy, "finishedby"),
    (TimeRelation::Equals, "equals"),
    (TimeRelation::Within, "within"),
];

impl TimeRelation {
    /// The relation a pattern names `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<TimeRelation> {
        TIME_RELATIONS.iter().find(|(_relation, written)| *written == name).map(|(relation, _written)| *relation)
    }

    /// Whether `a` has this relation to `b`, each a start and an end in one
    /// form of key, with `reach` the most a gap may be (for `Before`, `After`
    /// and `Within`) and `strict` saying the gap must be under it.
    #[must_use]
    pub fn holds<K: Ord + Copy + std::ops::Sub<Output = K>>(self, a: (K, K), b: (K, K), reach: Option<K>, strict: bool) -> bool {
        let gap_fits = |gap: K| match reach {
            None => true,
            Some(most) => {
                if strict {
                    gap < most
                } else {
                    gap <= most
                }
            }
        };
        let ((a_start, a_end), (b_start, b_end)) = (a, b);
        match self {
            TimeRelation::Before => a_end < b_start && gap_fits(b_start - a_end),
            TimeRelation::After => b_end < a_start && gap_fits(a_start - b_end),
            TimeRelation::Meets => a_end == b_start,
            TimeRelation::MetBy => b_end == a_start,
            TimeRelation::Overlaps => a_start < b_start && b_start < a_end && a_end < b_end,
            TimeRelation::OverlappedBy => b_start < a_start && a_start < b_end && b_end < a_end,
            TimeRelation::Starts => a_start == b_start && a_end < b_end,
            TimeRelation::StartedBy => a_start == b_start && b_end < a_end,
            TimeRelation::During => b_start < a_start && a_end < b_end,
            TimeRelation::Contains => a_start < b_start && b_end < a_end,
            TimeRelation::Finishes => a_end == b_end && b_start < a_start,
            TimeRelation::FinishedBy => a_end == b_end && a_start < b_start,
            TimeRelation::Equals => a_start == b_start && a_end == b_end,
            TimeRelation::Within => {
                if a_end < b_start {
                    gap_fits(b_start - a_end)
                } else if b_end < a_start {
                    gap_fits(a_start - b_end)
                } else {
                    true
                }
            }
        }
    }
}

/// The stream a time assertion names, `@talk.wav` or `@"my talk.wav"`, read
/// once when its pattern is parsed, as a join's second input is: its name as
/// written, its bytes, and the offset and the zone written beside the name,
/// `@captions.vtt{offset=-1300ms}`, `@job.log{zone=+02:00}`.
#[derive(Clone, PartialEq, Eq)]
pub struct TimeStream {
    pub name: String,
    pub bytes: Vec<u8>,
    pub offset: Option<Offset>,
    pub tz_offset: Option<i32>,
}

impl std::fmt::Debug for TimeStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimeStream").field("name", &self.name).field("bytes", &self.bytes.len()).field("offset", &self.offset).field("tz_offset", &self.tz_offset).finish()
    }
}

/// What an assertion read of its stream on the first scan that asked, with
/// the zone and the date order in which the stream's stamps were read.
type KeptFound = ((i32, bool), Result<std::sync::Arc<Partner>, String>);

/// A time assertion as a pattern writes it, `~during(@talk.wav: P)`: the
/// relation, the stream it joins against, the reach a gap may take, under
/// it where `strict`, and what it reads of the stream, kept for as long as
/// the pattern is: the units where its sub-pattern matches, kept from the
/// first reading made, which each thread asking at the same time makes,
/// and those units placed for the first scanned input that asked. Both are
/// kept too in a lattice of the stream's bytes, which the plain-slice cache
/// finds by their key, so a later pattern naming the same bytes reads them
/// again; they count against the process's memory limit as every kept
/// reading does.
#[derive(Clone)]
pub struct TimeLook {
    pub relation: TimeRelation,
    pub stream: std::sync::Arc<TimeStream>,
    pub reach: Option<Exact>,
    pub strict: bool,
    found: std::sync::Arc<crate::set_once::SetOnce<KeptFound>>,
    placed: std::sync::Arc<crate::set_once::SetOnce<(PlaceKey, std::sync::Arc<TimeIndex>)>>,
    kept: std::sync::Arc<crate::set_once::SetOnce<Option<std::sync::Arc<crate::lattice::Lattice>>>>,
}

impl TimeLook {
    /// An assertion of `relation` to `stream`, with nothing read of it yet.
    #[must_use]
    pub fn new(relation: TimeRelation, stream: std::sync::Arc<TimeStream>, reach: Option<Exact>, strict: bool) -> TimeLook {
        TimeLook { relation, stream, reach, strict, found: std::sync::Arc::default(), placed: std::sync::Arc::default(), kept: std::sync::Arc::default() }
    }
}

impl PartialEq for TimeLook {
    fn eq(&self, other: &Self) -> bool {
        self.relation == other.relation && self.reach == other.reach && self.strict == other.strict && (std::sync::Arc::ptr_eq(&self.stream, &other.stream) || self.stream == other.stream)
    }
}

impl Eq for TimeLook {}

impl std::fmt::Debug for TimeLook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimeLook").field("relation", &self.relation).field("stream", &self.stream).field("reach", &self.reach).field("strict", &self.strict).finish()
    }
}

impl std::hash::Hash for Exact {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // Equal times hash the same: the time in lowest terms.
        let top = i128::from(self.ticks) * i128::from(self.tick.num);
        let bottom = i128::from(self.tick.den);
        let common = gcd(top.unsigned_abs(), bottom.unsigned_abs()).max(1);
        (top / common as i128, bottom / common as i128).hash(state);
    }
}

/// A duration as a pattern writes one: a whole number and a unit, `ns`,
/// `us`, `ms`, `s`, `min` or `h`.
///
/// # Errors
///
/// No number, a number past 64 bits, or another unit.
pub fn duration(written: &str) -> Result<Exact, String> {
    let digits = written.bytes().take_while(u8::is_ascii_digit).count();
    let (number, unit) = written.split_at(digits);
    let count: i64 = number.parse().map_err(|e| format!("a duration {written:?} that starts with no whole number ({e})"))?;
    let (scale, tick) = match unit {
        "ns" => (1, Tick::NANOSECOND),
        "us" => (1, Tick { num: 1, den: 1_000_000 }),
        "ms" => (1, Tick::MILLISECOND),
        "s" => (1, Tick { num: 1, den: 1 }),
        "min" => (60, Tick { num: 1, den: 1 }),
        "h" => (3600, Tick { num: 1, den: 1 }),
        other => return Err(format!("a duration in {other:?}, which is not one of ns, us, ms, s, min or h")),
    };
    Ok(Exact { ticks: count.checked_mul(scale).ok_or_else(|| format!("a duration {written:?} past 64 bits"))?, tick })
}

/// How an offset given for a stream places it on the shared time line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offset {
    /// `1300ms`, `-2s`: the stream moved later, or earlier, by this much.
    By(Exact),
    /// `2026-09-15T08:00:00Z`: an undated stream's zero put at this
    /// instant, in nanoseconds from the epoch.
    At(Exact),
}

/// An offset that places a stream on the shared time line: a [`duration`],
/// with `-` before it where it moves the stream earlier and `+` allowed, or
/// an instant, read at the process's zone where it writes none.
///
/// # Errors
///
/// Text that is neither a duration nor an instant, or an instant past the
/// range of nanoseconds in 64 bits.
pub fn offset(written: &str) -> Result<Offset, String> {
    let moved = match written.strip_prefix('-') {
        Some(magnitude) => duration(magnitude).and_then(Exact::negated),
        None => match written.strip_prefix('+') {
            Some(magnitude) => duration(magnitude),
            None => duration(written),
        },
    };
    let why = match moved {
        Ok(by) => return Ok(Offset::By(by)),
        Err(why) => why,
    };
    let Some(civil) = crate::typed::parse_civil(written.trim()) else {
        return Err(format!("an offset {written:?} that is neither a duration ({why}) nor an instant"));
    };
    let Some((seconds, nanos)) = civil.epoch(Clock::current()) else {
        return Err(format!("an instant {written:?} with no date to place it"));
    };
    let at = seconds
        .checked_mul(NANOS_A_SECOND as i64)
        .and_then(|whole| whole.checked_add(i64::from(nanos)))
        .ok_or_else(|| format!("an instant {written:?} past the range of nanoseconds in 64 bits"))?;
    Ok(Offset::At(Exact::of(at, Tick::NANOSECOND)))
}

/// The units of an input on its own clock: a WAV's frames, found from a
/// byte's position in its data chunk; or a list of units (cues, log entries),
/// each its bytes and its span.
#[derive(Clone, Debug)]
enum Units {
    Frames { data: usize, frame_bytes: usize, frames: i64, tick: Tick },
    Listed { timed: Timed, bytes: Vec<(usize, usize)>, dating: Dating },
}

impl Units {
    /// The units of `input`: a WAV's frames, a WebVTT or SubRip file's cues,
    /// or a log's entries, each from a stamped line to the next.
    ///
    /// # Errors
    ///
    /// A WAV, cue file or log that does not read, or an input with none of
    /// the three.
    fn of(input: &[u8], clock: Clock) -> Result<Units, String> {
        if input.starts_with(b"RIFF") {
            let data = crate::detect::wav_data(input)?;
            let layout = crate::samples::SampleLayout::from_fields(&data.fields)?.ok_or("a WAV whose fmt chunk names no PCM layout")?;
            let tick = Tick::new(1, u64::from(layout.rate.ok_or("a WAV with no sample rate")?))?;
            let frame_bytes = layout.frame_bytes();
            return Ok(Units::Frames { data: data.start, frame_bytes, frames: (data.len / frame_bytes) as i64, tick });
        }
        if is_cue_file(input) {
            let (timed, bytes) = cues(input)?;
            if !timed.spans.is_empty() {
                return Ok(Units::Listed { timed, bytes, dating: Dating::Undated });
            }
        }
        let read = stamps(input, clock)?;
        if read.timed.spans.is_empty() {
            return Err("an input with no times: no WAV frames, cues or stamped lines".to_string());
        }
        let mut bytes: Vec<(usize, usize)> = read.lines.iter().map(|&(from, _to)| (from, from)).collect();
        for k in 0..bytes.len() {
            bytes[k].1 = bytes.get(k + 1).map_or(input.len(), |next| next.0);
        }
        Ok(Units::Listed { timed: read.timed, bytes, dating: Dating::Dated })
    }

    /// The span of the unit or units containing the bytes `from..to`.
    fn span_of(&self, from: usize, to: usize) -> Option<Span> {
        match self {
            Units::Frames { data, frame_bytes, frames, .. } => {
                let first = (from.checked_sub(*data)? / frame_bytes) as i64;
                let last = (to.max(from + 1).checked_sub(*data)?.div_ceil(*frame_bytes)) as i64;
                (first < *frames).then_some(Span { start: first, end: last.min(*frames) })
            }
            Units::Listed { timed, bytes, .. } => {
                let k = bytes.partition_point(|&(start, _end)| start <= from).checked_sub(1)?;
                (from < bytes[k].1).then(|| timed.spans[k])
            }
        }
    }
}

/// A stream's units where a sub-pattern matches, how it is dated, and the
/// offset given for it.
type Partner = (Timed, Dating, Option<Offset>);

/// The conditions under which a kept reading's units were placed in a
/// [`TimeIndex`]: the scanned input's tick, the two inputs' shifts and the
/// reach's tick, each on the grid on which the units are placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlaceKey {
    ours: Tick,
    ours_shift: Exact,
    theirs_shift: Exact,
    reach: Option<Tick>,
}

/// What a time assertion read of its stream, kept in a lattice of the
/// stream's bytes so a later pattern naming the same bytes reads it again:
/// the sub-pattern, the offset and the zone with which the stream was named,
/// the zone and the date order in which its stamps were read, and the units
/// where the sub-pattern matches. A pattern reads them only where all of
/// these are its own.
pub(crate) struct KeptUnits {
    inner: crate::ast::Pattern,
    offset: Option<Offset>,
    tz_offset: Option<i32>,
    read_with: (i32, bool),
    found: std::sync::Arc<Partner>,
}

impl KeptUnits {
    /// Whether these are the units `stream`'s bytes give where `inner`
    /// matches, read with the zone and the date order `read_with` names.
    fn read_as(&self, stream: &TimeStream, inner: &crate::ast::Pattern, read_with: (i32, bool)) -> bool {
        self.read_with == read_with && self.offset == stream.offset && self.tz_offset == stream.tz_offset && self.inner == *inner
    }

    /// How many bytes the units take in memory, as a lattice counts a reading
    /// against the memory limit.
    pub(crate) fn size(&self) -> usize {
        std::mem::size_of::<Self>() + std::mem::size_of::<Partner>() + self.found.0.spans.capacity() * std::mem::size_of::<Span>()
    }
}

/// Kept units placed for one scanned input, kept beside them: the units from
/// which they were placed, the conditions under which they were placed, and
/// the placing.
pub(crate) struct KeptPlacing {
    from: std::sync::Arc<Partner>,
    place: PlaceKey,
    index: std::sync::Arc<TimeIndex>,
}

impl KeptPlacing {
    /// How many bytes the placing takes in memory, as a lattice counts a
    /// reading against the memory limit.
    pub(crate) fn size(&self) -> usize {
        std::mem::size_of::<Self>() + self.index.size()
    }
}

/// How many reasons a process says once each; past them, a reason is said
/// every time it is met.
const SAID_ONCE: usize = 64;

/// The reasons said already in this process, each by a hash of its text in
/// a slot that is zero until a reason claims it, so a reason met on several
/// threads at once reaches standard error once.
static SAID: [std::sync::atomic::AtomicU64; SAID_ONCE] = [const { std::sync::atomic::AtomicU64::new(0) }; SAID_ONCE];

/// The bytes of the line of `input` containing byte `at`, its newline left
/// out.
fn line_at(input: &[u8], at: usize) -> (usize, usize) {
    let from = input[..at.min(input.len())].iter().rposition(|&byte| byte == b'\n').map_or(0, |newline| newline + 1);
    let to = crate::byte_simd::find(&input[from..], b"\n").map_or(input.len(), |newline| from + newline);
    (from, to)
}

/// The unit of the scanned input `input` containing byte `at`, read where it
/// is with no pass over the whole input: its span, its tick, and how the
/// input is dated. A WAV's frame, the cue whose text contains the byte, or
/// the log entry from the stamped line at or before it; `None` for a byte in
/// no unit. A WAV or a cue file is undated with its zero at the clock's zero.
///
/// # Errors
///
/// An input with no times, or a WAV, cue or stamp that does not read.
fn unit_at(input: &[u8], at: usize, clock: Clock) -> Result<Option<(Span, Tick, Dating)>, String> {
    if input.starts_with(b"RIFF") {
        let data = crate::detect::wav_data(input)?;
        let layout = crate::samples::SampleLayout::from_fields(&data.fields)?.ok_or("a WAV whose fmt chunk names no PCM layout")?;
        let tick = Tick::new(1, u64::from(layout.rate.ok_or("a WAV with no sample rate")?))?;
        let Some(inside) = at.checked_sub(data.start).filter(|&inside| inside < data.len) else { return Ok(None) };
        let frame = (inside / layout.frame_bytes()) as i64;
        return Ok(Some((Span { start: frame, end: frame + 1 }, tick, Dating::Undated)));
    }
    if is_cue_file(input) {
        // The timing line the byte's cue opens with: the nearest line above
        // it containing an arrow, with no blank line between.
        let (mut from, _to) = line_at(input, at);
        let timing = loop {
            let (start, end) = line_at(input, from);
            let line = &input[start..end];
            if crate::byte_simd::find(line, b"-->").is_some() {
                break Some((start, end));
            }
            if trim(line).is_empty() || start == 0 {
                break None;
            }
            from = start - 1;
        };
        let Some((start, end)) = timing else { return Ok(None) };
        if at < end {
            return Ok(None);
        }
        return Ok(Some((cue_span(&input[start..end])?, Tick::MILLISECOND, Dating::Undated)));
    }
    // A log entry: the stamped line at or above the byte.
    let (mut from, _to) = line_at(input, at);
    loop {
        let (start, end) = line_at(input, from);
        if let LineStamp::At { at: instant, .. } = line_stamp(&input[start..end], clock)? {
            return Ok(Some((Span { start: instant, end: instant }, Tick::NANOSECOND, Dating::Dated)));
        }
        if start == 0 {
            return Ok(None);
        }
        from = start - 1;
    }
}

/// Whether `input` is a cue file, read from its first lines alone: a WebVTT
/// file's header, or a SubRip file's first cue, its number on one line and
/// its timing line on the next.
fn is_cue_file(input: &[u8]) -> bool {
    let text = match input.strip_prefix(b"\xEF\xBB\xBF") {
        Some(after_the_mark) => after_the_mark,
        None => input,
    };
    if text.starts_with(b"WEBVTT") {
        return true;
    }
    let mut lines = text.split(|&byte| byte == b'\n').map(trim).filter(|line| !line.is_empty());
    match (lines.next(), lines.next()) {
        (Some(number), Some(timing)) => number.iter().all(u8::is_ascii_digit) && crate::byte_simd::find(timing, b"-->").is_some(),
        _ => false,
    }
}

/// The span of a cue's timing line, `start --> end`, in milliseconds.
///
/// # Errors
///
/// A start or an end that does not read.
fn cue_span(line: &[u8]) -> Result<Span, String> {
    let arrow = crate::byte_simd::find(line, b"-->").ok_or("a timing line with no arrow")?;
    let start = cue_time(trim(&line[..arrow])).ok_or("a cue's start that does not read")?;
    let after = trim(&line[arrow + 3..]);
    let end_field = match after.iter().position(|&byte| byte == b' ' || byte == b'\t') {
        Some(at) => &after[..at],
        None => after,
    };
    Ok(Span { start, end: cue_time(end_field).ok_or("a cue's end that does not read")? })
}

/// The clock by which an input's stamps are read: `clock` in the zone given
/// for the input, where one is.
fn in_zone(clock: Clock, zone: Option<i32>) -> Clock {
    match zone {
        Some(tz_offset) => Clock { tz_offset, ..clock },
        None => clock,
    }
}

/// Says `why` once per process, as [`crate::message::say`] says the
/// library's messages.
fn say_once(why: String) {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    why.hash(&mut hasher);
    // Zero marks a free slot, so no reason is keyed by it.
    let key = hasher.finish().max(1);
    for slot in &SAID {
        let claimed = slot.compare_exchange(0, key, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst);
        if claimed == Ok(0) {
            break;
        }
        if claimed == Err(key) {
            return;
        }
    }
    crate::message::say(format_args!("trex: {why}"));
}

/// The units of `stream` where `inner` matches, its stamps read by `clock`
/// in the zone given for the stream.
///
/// # Errors
///
/// A stream whose units do not read.
fn partner(stream: &TimeStream, inner: &crate::ast::Pattern, clock: Clock) -> Result<Partner, String> {
    let name = &stream.name;
    let stream_clock = in_zone(clock, stream.tz_offset);
    let units = Units::of(&stream.bytes, stream_clock).map_err(|why| format!("the stream {name:?}: {why}"))?;
    // A WAV is read through the samples lens, whose positions count samples:
    // the reading's source span gives the bytes of the WAV that contain a
    // match's samples, which place it among the frames from the file's start.
    // Other streams are scanned as their own bytes.
    let (mut spans, units): (Vec<Span>, Units) = match units {
        frames @ Units::Frames { .. } => {
            let lens = crate::lens::parse("wav samples")?;
            let reading = crate::lens::read(&stream.bytes, &lens).map_err(|why| format!("the stream {name:?} through the samples lens: {why}"))?;
            let spans = crate::engine::scan_reading(inner, &reading)?
                .iter()
                .filter_map(|found| {
                    let (from, to) = reading.source_span(found.range().start, found.range().end);
                    frames.span_of(from, to)
                })
                .collect();
            (spans, frames)
        }
        listed @ Units::Listed { .. } => {
            let spans = crate::engine::scan(inner, &stream.bytes).iter().filter_map(|found| listed.span_of(found.range().start, found.range().end)).collect();
            (spans, listed)
        }
    };
    spans.sort_by_key(|span| (span.start, span.end));
    spans.dedup();
    let (tick, dating) = match &units {
        // A WAV's units are the stretches of frames its matches cover, the
        // matches that meet or overlap joined, so a sub-pattern of one
        // sample per match reads the same stretches as one matching each run
        // whole.
        Units::Frames { tick, .. } => {
            spans = joined(spans);
            (*tick, Dating::Undated)
        }
        Units::Listed { timed, dating, .. } => (timed.tick, *dating),
    };
    Ok((Timed { tick, spans }, dating, stream.offset))
}

/// `spans`, in order of start, with each run of spans that meet or overlap
/// joined into one.
fn joined(spans: Vec<Span>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        match out.last_mut() {
            Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
            _ => out.push(span),
        }
    }
    out
}

/// A stream's units placed on one grid, sorted by start and by end, so the
/// units to which one unit has a relation are found by binary search.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Placed<K> {
    /// Each unit as its start and end, by start and then end.
    by_start: Vec<(K, K)>,
    /// The latest end among `by_start[..=k]`.
    latest_end: Vec<K>,
    /// Each unit as its end and start, by end and then start.
    by_end: Vec<(K, K)>,
}

impl<K> Placed<K> {
    /// How many bytes the placed units take in memory.
    fn size(&self) -> usize {
        (self.by_start.capacity() + self.by_end.capacity()) * std::mem::size_of::<(K, K)>() + self.latest_end.capacity() * std::mem::size_of::<K>()
    }
}

impl<K: Copy + Ord + Into<i128>> Placed<K> {
    /// The units `spans`, each a start and an end.
    fn of(mut spans: Vec<(K, K)>) -> Placed<K> {
        spans.sort_unstable();
        let mut latest_end = Vec::with_capacity(spans.len());
        for &(_start, end) in &spans {
            latest_end.push(latest_end.last().map_or(end, |&before: &K| before.max(end)));
        }
        let mut by_end: Vec<(K, K)> = spans.iter().map(|&(start, end)| (end, start)).collect();
        by_end.sort_unstable();
        Placed { by_start: spans, latest_end, by_end }
    }

    /// Whether the unit `a` has `relation` to some unit here, as
    /// [`TimeRelation::holds`] decides it for each, with `reach` the most a
    /// gap may be and `strict` saying it must be less.
    fn any(&self, relation: TimeRelation, a: (i128, i128), reach: Option<i128>, strict: bool) -> bool {
        let (a_start, a_end) = a;
        let wide = |k: K| -> i128 { k.into() };
        let fits = |gap: i128| match reach {
            None => true,
            Some(most) => {
                if strict {
                    gap < most
                } else {
                    gap <= most
                }
            }
        };
        let starts_before = |x: i128| self.by_start.partition_point(|&(start, _end)| wide(start) < x);
        let starts_by = |x: i128| self.by_start.partition_point(|&(start, _end)| wide(start) <= x);
        let ends_before = |x: i128| self.by_end.partition_point(|&(end, _start)| wide(end) < x);
        let ends_by = |x: i128| self.by_end.partition_point(|&(end, _start)| wide(end) <= x);
        let units = self.by_start.len();
        match relation {
            // The nearest start after `a` ends, and the nearest end before
            // it starts, are the smallest gaps.
            TimeRelation::Before => {
                let k = starts_by(a_end);
                k < units && fits(wide(self.by_start[k].0) - a_end)
            }
            TimeRelation::After => {
                let k = ends_before(a_start);
                k > 0 && fits(a_start - wide(self.by_end[k - 1].0))
            }
            TimeRelation::Meets => {
                let k = starts_before(a_end);
                k < units && wide(self.by_start[k].0) == a_end
            }
            TimeRelation::MetBy => {
                let k = ends_before(a_start);
                k < units && wide(self.by_end[k].0) == a_start
            }
            // The units starting inside `a`, or ending inside it, read one
            // by one: few, where units do not pile up inside one another.
            TimeRelation::Overlaps => {
                let (from, to) = (starts_by(a_start), starts_before(a_end));
                from < to && self.by_start[from..to].iter().any(|&(_start, end)| wide(end) > a_end)
            }
            TimeRelation::Contains => {
                let (from, to) = (starts_by(a_start), starts_before(a_end));
                from < to && self.by_start[from..to].iter().any(|&(_start, end)| wide(end) < a_end)
            }
            TimeRelation::OverlappedBy => {
                let (from, to) = (ends_by(a_start), ends_before(a_end));
                from < to && self.by_end[from..to].iter().any(|&(_end, start)| wide(start) < a_start)
            }
            // The units starting with `a` have their ends in order, and the
            // units ending with it their starts.
            TimeRelation::Starts => {
                let (from, to) = (starts_before(a_start), starts_by(a_start));
                from < to && wide(self.by_start[to - 1].1) > a_end
            }
            TimeRelation::StartedBy => {
                let (from, to) = (starts_before(a_start), starts_by(a_start));
                from < to && wide(self.by_start[from].1) < a_end
            }
            TimeRelation::Equals => {
                let (from, to) = (starts_before(a_start), starts_by(a_start));
                self.by_start[from..to].binary_search_by(|&(_start, end)| wide(end).cmp(&a_end)).is_ok()
            }
            TimeRelation::Finishes => {
                let (from, to) = (ends_before(a_end), ends_by(a_end));
                from < to && wide(self.by_end[from].1) < a_start
            }
            TimeRelation::FinishedBy => {
                let (from, to) = (ends_before(a_end), ends_by(a_end));
                from < to && wide(self.by_end[to - 1].1) > a_start
            }
            // Of the units starting before `a` starts, the latest end.
            TimeRelation::During => {
                let k = starts_before(a_start);
                k > 0 && wide(self.latest_end[k - 1]) > a_end
            }
            // A unit at most the reach from `a` starts by `a`'s end and the
            // reach, and ends at `a`'s start less the reach or later; under
            // a reach of more than nothing, less than it on both sides.
            TimeRelation::Within => match reach {
                None => units > 0,
                Some(most) if strict && most > 0 => {
                    let k = starts_before(a_end.saturating_add(most));
                    k > 0 && wide(self.latest_end[k - 1]) > a_start.saturating_sub(most)
                }
                Some(most) => {
                    let k = starts_by(a_end.saturating_add(most));
                    k > 0 && wide(self.latest_end[k - 1]) >= a_start.saturating_sub(most)
                }
            },
        }
    }
}

/// A kept stream's units placed for one scanned input: on a grid of the
/// two inputs' ticks, their shifts' and the reach's, in 64-bit integers
/// where every time fits them and in 128-bit ones where not; or not placed,
/// with the reason, where no 128-bit grid holds them, and then compared
/// unit by unit through [`join_keys`].
#[derive(Clone, Debug)]
enum TimeIndex {
    Grid64 { grid: Grid, units: Placed<i64> },
    Grid128 { grid: Grid, units: Placed<i128> },
    Unplaced(String),
}

impl TimeIndex {
    /// The units of `theirs` moved by their shift, placed for the scanned
    /// input and the reach `key` names.
    fn of(theirs: &Timed, key: PlaceKey) -> TimeIndex {
        let mut ticks = vec![key.ours, theirs.tick, key.ours_shift.tick, key.theirs_shift.tick];
        ticks.extend(key.reach);
        let grid = match Grid::of(&ticks) {
            Ok(grid) => grid,
            Err(why) => return TimeIndex::Unplaced(why),
        };
        match theirs.placed64(grid, key.theirs_shift) {
            Ok(units) => TimeIndex::Grid64 { grid, units: Placed::of(units) },
            Err(past_64) => match theirs.placed(grid, key.theirs_shift) {
                Ok(units) => TimeIndex::Grid128 { grid, units: Placed::of(units) },
                Err(past_128) => TimeIndex::Unplaced(format!("{past_64}, and {past_128}")),
            },
        }
    }

    /// How many bytes the placing takes in memory.
    fn size(&self) -> usize {
        std::mem::size_of::<TimeIndex>()
            + match self {
                TimeIndex::Grid64 { units, .. } => units.size(),
                TimeIndex::Grid128 { units, .. } => units.size(),
                TimeIndex::Unplaced(why) => why.capacity(),
            }
    }
}

/// Whether the one unit of `ours` has `look`'s relation to some unit of
/// `theirs`, each moved by its shift, in the narrowest form the two allow.
///
/// # Errors
///
/// No form that holds the two streams' times, or a reach the form chosen
/// cannot take.
fn related(look: &TimeLook, ours: (&Timed, Exact), theirs: (&Timed, Exact)) -> Result<bool, String> {
    let reach_steps = || -> Result<Option<i128>, String> {
        match look.reach {
            None => Ok(None),
            Some(reach) => {
                let grid = grid_of(ours, theirs)?;
                Ok(Some(grid.place(reach.tick, reach.ticks)?))
            }
        }
    };
    Ok(match join_keys(ours, theirs)? {
        JoinKeys::Grid64(x, y) => {
            let reach = match reach_steps()? {
                None => None,
                Some(steps) => Some(i64::try_from(steps).map_err(|e| format!("a reach past 64 bits of the grid's steps ({e})"))?),
            };
            y.iter().any(|&b| look.relation.holds(x[0], b, reach, look.strict))
        }
        JoinKeys::Grid128(x, y) => {
            let reach = reach_steps()?;
            y.iter().any(|&b| look.relation.holds(x[0], b, reach, look.strict))
        }
        JoinKeys::Binary128(x, y) => {
            if look.reach.is_some() {
                return Err("a reach on times past a 128-bit grid, where binary128 keys take no reach".to_string());
            }
            y.iter().any(|&b| look.relation.holds(x[0], b, None, look.strict))
        }
    })
}

/// The key of what a time assertion reads of `stream` where `inner` matches:
/// a hash of the sub-pattern, the offset and the zone, as each prints. The
/// units a lattice keeps under it carry all three, so a pattern whose key
/// equals another's by chance reads units of its own.
fn reading_key(stream: &TimeStream, inner: &crate::ast::Pattern) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    format!("{inner:?}").hash(&mut hasher);
    format!("{:?}", stream.offset).hash(&mut hasher);
    stream.tz_offset.hash(&mut hasher);
    hasher.finish()
}

/// The units where `inner` matches in `stream`, read with the zone and the
/// date order `read_with` names: those `lattice` keeps where a pattern before
/// this one read them the same way, else read now and kept there where they
/// fit the memory limit.
///
/// # Errors
///
/// What [`partner`] gives.
fn units_of(lattice: Option<&std::sync::Arc<crate::lattice::Lattice>>, stream: &TimeStream, inner: &crate::ast::Pattern, read_with: (i32, bool), clock: Clock) -> Result<std::sync::Arc<Partner>, String> {
    let Some(lattice) = lattice else {
        return partner(stream, inner, clock).map(std::sync::Arc::new);
    };
    // The lattice was found by the key of these very bytes.
    let input = crate::lattice::Input::with(&stream.bytes, std::sync::Arc::clone(lattice));
    if let Some(kept) = input.read().time_units()
        && kept.read_as(stream, inner, read_with)
    {
        return Ok(std::sync::Arc::clone(&kept.found));
    }
    let found = std::sync::Arc::new(partner(stream, inner, clock)?);
    input.read().keep_time_units(std::sync::Arc::new(KeptUnits { inner: inner.clone(), offset: stream.offset, tz_offset: stream.tz_offset, read_with, found: std::sync::Arc::clone(&found) }));
    Ok(found)
}

/// `found` placed for the scanned input and the reach `place` names: the
/// placing `lattice` keeps where it was placed from these very units for the
/// same, else placed now and kept there where it fits the memory limit.
fn placing_of(lattice: Option<&std::sync::Arc<crate::lattice::Lattice>>, stream: &TimeStream, found: &std::sync::Arc<Partner>, place: PlaceKey) -> std::sync::Arc<TimeIndex> {
    let Some(lattice) = lattice else {
        return std::sync::Arc::new(TimeIndex::of(&found.0, place));
    };
    let input = crate::lattice::Input::with(&stream.bytes, std::sync::Arc::clone(lattice));
    if let Some(kept) = input.read().time_placing()
        && std::sync::Arc::ptr_eq(&kept.from, found)
        && kept.place == place
    {
        return std::sync::Arc::clone(&kept.index);
    }
    let index = std::sync::Arc::new(TimeIndex::of(&found.0, place));
    input.read().keep_time_placing(std::sync::Arc::new(KeptPlacing { from: std::sync::Arc::clone(found), place, index: std::sync::Arc::clone(&index) }));
    index
}

/// Whether the time assertion `look` is true at token `p` of `input`: the
/// unit of `input` that contains the token has the assertion's relation to
/// a unit of its stream where `inner` matches, both on the shared time line
/// by [`line_up`], their keys the narrowest form the two allow. A token in
/// no unit, or two inputs on no common clock (said once on standard error),
/// have no time, and the assertion fails there.
pub(crate) fn time_matches(look: &TimeLook, inner: &crate::ast::Pattern, input: &[u8], toks: &[crate::token::Token], p: usize) -> bool {
    let Some(token) = toks.get(p) else { return false };
    let clock = Clock::current();
    let (a, our_tick, our_dating) = match unit_at(input, token.start(), clock) {
        Ok(Some(unit)) => unit,
        Ok(None) => return false,
        Err(why) => {
            say_once(format!("a time assertion reads no time of its input: {why}"));
            return false;
        }
    };
    let stream = &look.stream;
    // Read once for the pattern: threads that ask before a reading is kept
    // each read, and the first one kept serves every later ask, so no thread
    // waits on another. The stream's stamps are read by the zone and
    // the date order in force, so a reading kept under others is made again.
    // What a pattern before this one read the same way from the same bytes
    // comes from the lattice that keeps it, which the first scan that asks
    // finds.
    let read_with = (in_zone(clock, stream.tz_offset).tz_offset, crate::typed::date_order_day_first());
    let lattice = look.kept.get_or_build(|| crate::lattice::plain::stream_lattice(&stream.bytes, reading_key(stream, inner)));
    let read = || units_of(lattice.as_ref(), stream, inner, read_with, clock);
    let (kept_with, kept) = look.found.get_or_build(|| (read_with, read()));
    let found = if *kept_with == read_with { kept.clone() } else { read() };
    let found = match found {
        Ok(found) => found,
        Err(why) => {
            say_once(why);
            return false;
        }
    };
    let (theirs, their_dating, their_offset) = (&found.0, found.1, found.2);
    // An instant puts an undated stream's zero there; a log's stamps are
    // instants already, so a log moves only by a duration.
    let their_offset = match (their_offset, their_dating) {
        (None, _) => None,
        (Some(Offset::By(by)), _) => Some(by),
        (Some(Offset::At(at)), Dating::Undated) => Some(at),
        (Some(Offset::At(..)), Dating::Dated) => {
            say_once(format!("the stream {:?} is a log, which its stamps place: give it an offset as a duration, not an instant", stream.name));
            return false;
        }
    };
    // Each input is a WAV, a cue file or a log, each a file of one track,
    // so an undated one's zero is the clock's.
    let ours = Input { dating: our_dating, zero: Exact::ZERO, offset: None };
    let shifts = line_up(ours, Input { dating: their_dating, zero: Exact::ZERO, offset: their_offset });
    let (ours_shift, theirs_shift) = match shifts {
        Ok(shifts) => shifts,
        Err(why) => {
            say_once(format!("the stream {:?}: {why}", stream.name));
            return false;
        }
    };
    // The stream's units placed once for this scanned input's tick and the
    // reach, or read from the lattice where a pattern before this one placed
    // the same units the same way, then each unit asked about in a binary
    // search.
    let place = PlaceKey { ours: our_tick, ours_shift, theirs_shift, reach: look.reach.map(|reach| reach.tick) };
    let (placed_for, placed) = look.placed.get_or_build(|| (place, placing_of(lattice.as_ref(), stream, &found, place)));
    let index = if *placed_for == place { std::sync::Arc::clone(placed) } else { std::sync::Arc::new(TimeIndex::of(theirs, place)) };
    let holds = match &*index {
        TimeIndex::Grid64 { grid, units } => placed_unit(*grid, our_tick, a, ours_shift, look.reach).map(|(unit, reach)| units.any(look.relation, unit, reach, look.strict)),
        TimeIndex::Grid128 { grid, units } => placed_unit(*grid, our_tick, a, ours_shift, look.reach).map(|(unit, reach)| units.any(look.relation, unit, reach, look.strict)),
        TimeIndex::Unplaced(unplaced) => {
            let unit = Timed { tick: our_tick, spans: vec![a] };
            related(look, (&unit, ours_shift), (theirs, theirs_shift)).map_err(|why| format!("{why}, and no grid places its units: {unplaced}"))
        }
    };
    match holds {
        Ok(holds) => holds,
        Err(why) => {
            say_once(format!("the stream {:?}: {why}", stream.name));
            false
        }
    }
}

/// The unit `span`, in ticks of `tick` moved by `shift`, and the reach, each
/// in steps of `grid`.
///
/// # Errors
///
/// A tick not on the grid, or a time past 128 bits of its steps.
fn placed_unit(grid: Grid, tick: Tick, span: Span, shift: Exact, reach: Option<Exact>) -> Result<((i128, i128), Option<i128>), String> {
    let moved = grid.place(shift.tick, shift.ticks)?;
    let at = |ticks: i64| -> Result<i128, String> { grid.place(tick, ticks)?.checked_add(moved).ok_or_else(|| format!("{ticks} ticks of {}/{} seconds moved past 128 bits of the grid's steps", tick.num, tick.den)) };
    let reach = match reach {
        None => None,
        Some(reach) => Some(grid.place(reach.tick, reach.ticks)?),
    };
    Ok(((at(span.start)?, at(span.end)?), reach))
}

/// The offset that lines the cues `cues` up with the times the audio whose
/// silences are `silences` is active: [`best_shift`] of the cues against
/// the complement of the silences, from `from` to `to` in `step`s, all in
/// the grid of the two streams' ticks; a named reading, which moves nothing
/// until it is applied.
///
/// # Errors
///
/// No grid of the two ticks, or a time past 128 bits of its steps.
pub fn measured_offset(cues: &Timed, silences: &Timed, from: Exact, to: Exact, step: Exact) -> Result<Exact, String> {
    let grid = Grid::of(&[cues.tick, silences.tick, from.tick, to.tick, step.tick])?;
    let place = |time: Exact| grid.place(time.tick, time.ticks);
    let spans = cues.placed(grid, Exact::ZERO)?;
    let quiet = silences.placed(grid, Exact::ZERO)?;
    let Some(last) = spans.iter().chain(&quiet).map(|&(_start, end)| end).max() else {
        return Ok(Exact::ZERO);
    };
    let end = last + place(to)?.abs();
    let active = complement(&quiet, 0, end);
    let (shift, _shared) = best_shift(&spans, &active, place(from)?, place(to)?, place(step)?);
    let steps = i64::try_from(shift).map_err(|e| format!("a shift past 64 bits of grid steps ({e})"))?;
    let tick = Tick::new(1, u64::try_from(grid.steps()).map_err(|e| format!("a grid past 64 bits of steps a second ({e})"))?)?;
    Ok(Exact { ticks: steps, tick })
}

/// A time in seconds as a float, ordered by [`f64::total_cmp`].
#[derive(Clone, Copy, Debug)]
pub struct Seconds(pub f64);

impl PartialEq for Seconds {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Seconds {}

impl PartialOrd for Seconds {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Seconds {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// A time from which a reach can be subtracted and to which it can be added,
/// for [`within`].
pub trait Reach: Ord + Copy {
    /// `self` less `by`, at least the type's least value.
    #[must_use]
    fn less(self, by: Self) -> Self;
    /// `self` plus `by`, at most the type's greatest value.
    #[must_use]
    fn more(self, by: Self) -> Self;
}

impl Reach for i64 {
    fn less(self, by: Self) -> Self {
        self.saturating_sub(by)
    }

    fn more(self, by: Self) -> Self {
        self.saturating_add(by)
    }
}

impl Reach for i128 {
    fn less(self, by: Self) -> Self {
        self.saturating_sub(by)
    }

    fn more(self, by: Self) -> Self {
        self.saturating_add(by)
    }
}

impl Reach for Seconds {
    fn less(self, by: Self) -> Self {
        Seconds(self.0 - by.0)
    }

    fn more(self, by: Self) -> Self {
        Seconds(self.0 + by.0)
    }
}

/// One unit's time on its stream's clock: from `start` up to `end`, in the
/// stream's ticks; a point where the two are equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: i64,
    pub end: i64,
}

/// A timed stream: its tick, and each unit's span in it, in the stream's
/// order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timed {
    pub tick: Tick,
    pub spans: Vec<Span>,
}

impl Timed {
    /// Each span placed on `grid`, exactly.
    ///
    /// # Errors
    ///
    /// What [`Grid::place`] reports for the stream's tick or a time.
    pub fn on(&self, grid: Grid) -> Result<Vec<(i128, i128)>, String> {
        self.spans.iter().map(|span| Ok((grid.place(self.tick, span.start)?, grid.place(self.tick, span.end)?))).collect()
    }

    /// Each span as whole ticks of a clock of `per_second` ticks a second,
    /// each end the nearest.
    ///
    /// # Errors
    ///
    /// What [`Tick::rounded`] reports for a time.
    pub fn rounded(&self, per_second: u64) -> Result<Vec<(i64, i64)>, String> {
        self.spans.iter().map(|span| Ok((self.tick.rounded(span.start, per_second)?, self.tick.rounded(span.end, per_second)?))).collect()
    }

    /// Each span in seconds, as floats.
    #[must_use]
    pub fn seconds(&self) -> Vec<(Seconds, Seconds)> {
        self.spans.iter().map(|span| (Seconds(self.tick.seconds(span.start)), Seconds(self.tick.seconds(span.end)))).collect()
    }

    /// Each span with its tick, for exact comparison against any tick.
    #[must_use]
    pub fn exact(&self) -> Vec<(Exact, Exact)> {
        self.spans.iter().map(|span| (Exact { ticks: span.start, tick: self.tick }, Exact { ticks: span.end, tick: self.tick })).collect()
    }

    /// The earliest start and the latest end of the stream's spans, in its
    /// ticks: the join of the spans' ranges, empty for a stream of none.
    #[must_use]
    pub fn range(&self) -> TimeRange {
        self.spans.iter().fold(TimeRange::identity(), |range, span| range.join(&TimeRange::of(span.start, span.end)))
    }

    /// Each span moved later by the exact time `offset` and placed on
    /// `grid`, exactly; the offset's tick lands on the grid when the offset
    /// is not zero.
    ///
    /// # Errors
    ///
    /// The stream's tick or the offset's not on the grid, or a time past
    /// 128 bits of its steps.
    pub fn placed(&self, grid: Grid, offset: Exact) -> Result<Vec<(i128, i128)>, String> {
        let shift = if offset.ticks == 0 { 0 } else { grid.place(offset.tick, offset.ticks)? };
        let factor = i128::try_from(grid.factor(self.tick)?).map_err(|e| format!("a tick of {}/{} seconds spans more grid steps than fit in 128 bits ({e})", self.tick.num, self.tick.den))?;
        let place = |ticks: i64| {
            i128::from(ticks).checked_mul(factor).and_then(|steps| steps.checked_add(shift)).ok_or_else(|| format!("{ticks} ticks of {}/{} seconds moved {offset:?} pass 128 bits on the grid", self.tick.num, self.tick.den))
        };
        self.spans.iter().map(|span| Ok((place(span.start)?, place(span.end)?))).collect()
    }

    /// What [`Self::placed`] gives, each time in 64 bits.
    ///
    /// # Errors
    ///
    /// What [`Self::placed`] reports, or a time past 64 bits of the grid's
    /// steps.
    pub fn placed64(&self, grid: Grid, offset: Exact) -> Result<Vec<(i64, i64)>, String> {
        let shift = if offset.ticks == 0 { 0 } else { i64::try_from(grid.place(offset.tick, offset.ticks)?).map_err(|e| format!("an offset of {offset:?} past 64 bits of the grid's steps ({e})"))? };
        let factor = i64::try_from(grid.factor(self.tick)?).map_err(|e| format!("a tick of {}/{} seconds spans more grid steps than fit in 64 bits ({e})", self.tick.num, self.tick.den))?;
        let place = |ticks: i64| {
            ticks.checked_mul(factor).and_then(|steps| steps.checked_add(shift)).ok_or_else(|| format!("{ticks} ticks of {}/{} seconds moved {offset:?} pass 64 bits of the grid's steps", self.tick.num, self.tick.den))
        };
        self.spans.iter().map(|span| Ok((place(span.start)?, place(span.end)?))).collect()
    }

    /// Each span moved later by the exact time `offset` as two
    /// [`fp128_key`]s, each made once from the time's exact fraction of a
    /// second, with no grid.
    ///
    /// # Errors
    ///
    /// What [`fp128_key`] reports, or a fraction past 128 bits.
    pub fn fp128_keys(&self, offset: Exact) -> Result<Vec<(u128, u128)>, String> {
        let (num, den) = (i128::from(self.tick.num), i128::from(self.tick.den));
        let (o_num, o_den) = (i128::from(offset.tick.num), i128::from(offset.tick.den));
        let key = |ticks: i64| -> Result<u128, String> {
            let past = || format!("{ticks} ticks of {num}/{den} seconds moved {offset:?}, a fraction past 128 bits");
            if offset.ticks == 0 {
                return fp128_key(i128::from(ticks) * num, den.unsigned_abs());
            }
            let top = (i128::from(ticks) * num).checked_mul(o_den).and_then(|top| top.checked_add(i128::from(offset.ticks) * o_num * den)).ok_or_else(past)?;
            fp128_key(top, (den * o_den).unsigned_abs())
        };
        self.spans.iter().map(|span| Ok((key(span.start)?, key(span.end)?))).collect()
    }
}

/// The binary128 nearest `num / den` seconds, as the unsigned integer that
/// orders as the times do ([`crate::fp128::cmp::sort_key`]): the numerator
/// and the denominator, exact integers, each made a binary128 exactly
/// through the port's integer conversion, and one correctly rounded
/// division. Correct rounding gives equal times equal keys and never
/// reverses two times; two times less than one unit of the 113th bit apart
/// would share a key.
///
/// # Errors
///
/// A zero denominator, or a numerator or denominator past 113 bits, which
/// would round before the division.
pub fn fp128_key(num: i128, den: u128) -> Result<u128, String> {
    if den == 0 {
        return Err("a time over a zero denominator".to_string());
    }
    if num.unsigned_abs() >> 113 != 0 || den >> 113 != 0 {
        return Err(format!("the fraction {num}/{den}, wider than binary128's 113 bits"));
    }
    let top = match i64::try_from(num) {
        Ok(small) => crate::fp128::convert::i64_to_fp128(small),
        Err(_wide) => crate::fp128::convert::i128_to_fp128(num),
    };
    let bottom = match u64::try_from(den) {
        Ok(small) => crate::fp128::convert::u64_mag_to_fp128(small, 0),
        Err(_wide) => crate::fp128::convert::u128_mag_to_fp128(den, 0),
    };
    Ok(crate::fp128::cmp::sort_key(&crate::fp128::scalar::div_scalar(&top, &bottom)))
}

/// How many pairs of a window of `a` and a point of `b` have the point in
/// the window, both ends included, and the sum [`within`] gives for the same
/// pairs. The windows are each `a` point's reach before and after it, made
/// in whatever form the keys take, so their order is the points' order.
#[must_use]
pub fn within_windows<K: Ord + Copy>(a: &[(K, K)], b: &[K]) -> (u64, u64) {
    let mut a_order: Vec<usize> = (0..a.len()).collect();
    a_order.sort_by(|&x, &y| a[x].0.cmp(&a[y].0));
    let mut b_order: Vec<usize> = (0..b.len()).collect();
    b_order.sort_by(|&x, &y| b[x].cmp(&b[y]));
    let (mut lo, mut hi) = (0usize, 0usize);
    let (mut count, mut sum) = (0u64, 0u64);
    let width = b.len() as u64;
    for &i in &a_order {
        let (from, to) = a[i];
        while lo < b_order.len() && b[b_order[lo]] < from {
            lo += 1;
        }
        hi = hi.max(lo);
        while hi < b_order.len() && b[b_order[hi]] <= to {
            hi += 1;
        }
        count += (hi - lo) as u64;
        for &j in &b_order[lo..hi] {
            sum = sum.wrapping_add((i as u64).wrapping_mul(width).wrapping_add(j as u64));
        }
    }
    (count, sum)
}

/// The pairs of a unit of `a` and a unit of `b` whose span contains a's: b
/// starts at or before a starts, a ends at or before b ends, and a starts
/// before b ends, so a point of `a` at b's end is not contained. Each pair is
/// two indices, the pairs sorted. One sweep: the units of each stream are
/// read in order of start, and a unit of `b` is kept while it may contain a
/// later unit of `a`.
#[must_use]
pub fn during<K: Ord + Copy>(a: &[(K, K)], b: &[(K, K)]) -> Vec<(usize, usize)> {
    let mut a_order: Vec<usize> = (0..a.len()).collect();
    a_order.sort_by(|&x, &y| a[x].0.cmp(&a[y].0));
    let mut b_order: Vec<usize> = (0..b.len()).collect();
    b_order.sort_by(|&x, &y| b[x].0.cmp(&b[y].0));
    let mut open: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut pairs = Vec::new();
    for &i in &a_order {
        let (start, end) = a[i];
        while next < b_order.len() && b[b_order[next]].0 <= start {
            open.push(b_order[next]);
            next += 1;
        }
        // A unit of `b` that ends at or before this start contains no unit
        // of `a` from here on, since the rest start no earlier.
        open.retain(|&j| b[j].1 > start);
        for &j in &open {
            if end <= b[j].1 {
                pairs.push((i, j));
            }
        }
    }
    pairs.sort_unstable();
    pairs
}

/// How many pairs of a point of `a` and a point of `b` are at most `reach`
/// apart, and a sum two readings of the same pairs share: each pair's first
/// index times the length of `b`, plus its second, added with wrapping. One
/// sweep over both, sorted.
#[must_use]
pub fn within<K: Reach>(a: &[K], b: &[K], reach: K) -> (u64, u64) {
    let mut a_order: Vec<usize> = (0..a.len()).collect();
    a_order.sort_by(|&x, &y| a[x].cmp(&a[y]));
    let mut b_order: Vec<usize> = (0..b.len()).collect();
    b_order.sort_by(|&x, &y| b[x].cmp(&b[y]));
    let (mut lo, mut hi) = (0usize, 0usize);
    let (mut count, mut sum) = (0u64, 0u64);
    let width = b.len() as u64;
    for &i in &a_order {
        let (from, to) = (a[i].less(reach), a[i].more(reach));
        while lo < b_order.len() && b[b_order[lo]] < from {
            lo += 1;
        }
        hi = hi.max(lo);
        while hi < b_order.len() && b[b_order[hi]] <= to {
            hi += 1;
        }
        count += (hi - lo) as u64;
        for &j in &b_order[lo..hi] {
            sum = sum.wrapping_add((i as u64).wrapping_mul(width).wrapping_add(j as u64));
        }
    }
    (count, sum)
}

/// The spans of `spans` sorted by start, those that overlap or touch
/// merged into one.
fn merged(spans: &[(i128, i128)]) -> Vec<(i128, i128)> {
    let mut sorted = spans.to_vec();
    sorted.sort_unstable();
    let mut out: Vec<(i128, i128)> = Vec::with_capacity(sorted.len());
    for (start, end) in sorted {
        match out.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => out.push((start, end)),
        }
    }
    out
}

/// The time the merged spans `a`, moved `shift` later, share with the
/// merged spans `b`. One sweep over both.
fn shared(a: &[(i128, i128)], b: &[(i128, i128)], shift: i128) -> i128 {
    let (mut i, mut j, mut total) = (0usize, 0usize, 0i128);
    while i < a.len() && j < b.len() {
        let (a_start, a_end) = (a[i].0 + shift, a[i].1 + shift);
        let (b_start, b_end) = b[j];
        let (lo, hi) = (a_start.max(b_start), a_end.min(b_end));
        if hi > lo {
            total += hi - lo;
        }
        if a_end < b_end {
            i += 1;
        } else {
            j += 1;
        }
    }
    total
}

/// The shift of `a` against `b`, from `from` to `to` in steps of `step`
/// (one at least), at which the spans of `a` share the most time with the
/// spans of `b`, the earliest such shift on a tie, and that time; time two
/// spans of one stream share counts once. With `a` one stream's units and
/// `b` the times another stream is active, the shift is the offset that
/// lines the two up best. Both on one grid.
#[must_use]
pub fn best_shift(a: &[(i128, i128)], b: &[(i128, i128)], from: i128, to: i128, step: i128) -> (i128, i128) {
    let (a, b) = (merged(a), merged(b));
    let step = step.max(1);
    let mut best = (from, shared(&a, &b, from));
    let mut shift = from + step;
    while shift <= to {
        let here = shared(&a, &b, shift);
        if here > best.1 {
            best = (shift, here);
        }
        shift += step;
    }
    best
}

/// The parts of the time from `from` to `to` that no span of `spans`
/// covers, on one grid: where `spans` are a stream's silences, the times it
/// is active.
#[must_use]
pub fn complement(spans: &[(i128, i128)], from: i128, to: i128) -> Vec<(i128, i128)> {
    let mut out = Vec::new();
    let mut at = from;
    for (start, end) in merged(spans) {
        if at >= to {
            break;
        }
        if start > at {
            out.push((at, start.min(to)));
        }
        at = at.max(end);
    }
    if at < to {
        out.push((at, to));
    }
    out
}

/// The silent runs of a WAV file's samples: each run the samples cut marks
/// silent ([`crate::samples::runs`]), as a span of frames, at the file's
/// sample rate.
///
/// # Errors
///
/// What `crate::detect::wav_data` refuses, a fmt chunk that names no PCM
/// layout, or one with no sample rate.
pub fn silences(wav: &[u8]) -> Result<Timed, String> {
    let data = crate::detect::wav_data(wav)?;
    let Some(layout) = crate::samples::SampleLayout::from_fields(&data.fields)? else {
        return Err("the fmt chunk names no PCM layout".to_string());
    };
    let rate = layout.rate.ok_or("the fmt chunk gives no sample rate")?;
    let tick = Tick::new(1, u64::from(rate))?;
    let frame = layout.frame_bytes();
    let samples = wav.get(data.start..data.start + data.len).ok_or("a data chunk that starts past the end of the file")?;
    let mut spans = Vec::new();
    crate::samples::runs(samples, layout, |unit| {
        if unit.role == Role::Silence {
            spans.push(Span { start: (unit.start / frame) as i64, end: (unit.end / frame) as i64 });
        }
    });
    Ok(Timed { tick, spans })
}

/// The samples of track `track` of the MP4 file `b`, as
/// [`crate::mp4::movie`] lists the tracks: each sample's span from its
/// presentation time, moved as the track's edit list moves it
/// ([`crate::mp4::Track::edit_shift`]), for its duration, in the track's
/// timescale and decode order.
///
/// # Errors
///
/// No movie box, no such track, a track whose timescale gives no tick, an
/// edit list that gives no shift, or a sample time past 64 bits of ticks.
pub fn mp4_samples(b: &[u8], track: usize) -> Result<Timed, String> {
    let movie = crate::mp4::movie(b).ok_or("no movie box")?;
    let found = movie.tracks.get(track).ok_or_else(|| format!("no track {track} among the movie's {}", movie.tracks.len()))?;
    let tick = Tick::new(1, u64::from(found.timescale)).map_err(|e| format!("track {track}'s timescale: {e}"))?;
    let shift = found.edit_shift(movie.timescale).map_err(|e| format!("track {track}'s edit list: {e}"))?;
    let spans = found
        .sample_times()
        .iter()
        .map(|t| {
            let start = t.presented.checked_add(shift).ok_or_else(|| format!("track {track}'s sample at {} moved by {shift}, past 64 bits of ticks", t.presented))?;
            let lasts = i64::try_from(t.duration).map_err(|e| format!("track {track}'s sample of {} ticks, past 63 bits ({e})", t.duration))?;
            let end = start.checked_add(lasts).ok_or_else(|| format!("track {track}'s sample at {start} for {lasts} ticks, past 64 bits"))?;
            Ok(Span { start, end })
        })
        .collect::<Result<Vec<Span>, String>>()?;
    Ok(Timed { tick, spans })
}

/// The frames of the track numbered `track` of the Matroska or WebM file
/// `b` that open their blocks, in the order the file writes them: each
/// one's span from its time for its block's duration where the block gives
/// one, a point where it does not, in nanoseconds, every time read earlier
/// by the delay the track's codec builds in; and the blocks that did not
/// read, as [`crate::ebml::frame_times`] names them.
///
/// # Errors
///
/// What [`crate::ebml::frame_times`] reports, no track of that number, or a
/// time past the range of nanoseconds in 64 bits.
pub fn matroska_frames(b: &[u8], track: u64) -> Result<(Timed, Vec<String>), String> {
    let (scale, frames, errors) = crate::ebml::frame_times(b)?;
    let head = crate::ebml::header(b).ok_or("no EBML header with a DocType")?;
    let segment = crate::ebml::segment(b, head.end).ok_or("no Segment after the EBML header")?;
    let entry = segment.tracks.iter().find(|entry| entry.number == track).ok_or_else(|| format!("no track numbered {track}"))?;
    let delay = entry.codec_delay.map_or(0, i128::from);
    let nanos = |ticks: i128| -> Result<i64, String> {
        let past = || format!("a frame time of {ticks} ticks of {scale} ns, past 64 bits of nanoseconds");
        let time = ticks.checked_mul(i128::from(scale)).and_then(|time| time.checked_sub(delay)).ok_or_else(past)?;
        i64::try_from(time).map_err(|e| format!("{} ({e})", past()))
    };
    let spans = frames
        .iter()
        .filter(|frame| frame.track == track && frame.lace == 0)
        .map(|frame| {
            let end = match frame.duration {
                Some(duration) => i128::from(frame.at) + i128::from(duration),
                None => i128::from(frame.at),
            };
            Ok(Span { start: nanos(i128::from(frame.at))?, end: nanos(end)? })
        })
        .collect::<Result<Vec<Span>, String>>()?;
    Ok((Timed { tick: Tick::NANOSECOND, spans }, errors))
}

/// `bytes` with the spaces, tabs and carriage returns at either end left
/// off.
fn trim(bytes: &[u8]) -> &[u8] {
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\r');
    let (Some(first), Some(last)) = (bytes.iter().position(|byte| !blank(byte)), bytes.iter().rposition(|byte| !blank(byte))) else {
        return &[];
    };
    &bytes[first..=last]
}

/// A whole number of ASCII digits, of `width` digits where it is given.
fn digits(bytes: &[u8], width: Option<usize>) -> Option<i64> {
    if bytes.is_empty() || bytes.len() > 18 || width.is_some_and(|width| bytes.len() != width) || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(bytes.iter().fold(0i64, |n, &digit| n * 10 + i64::from(digit - b'0')))
}

/// A cue timestamp in milliseconds: hours, minutes and seconds, or minutes
/// and seconds alone, the seconds two digits with three digits of
/// milliseconds after a point or a comma; `None` for any other text.
fn cue_time(field: &[u8]) -> Option<i64> {
    let fraction = field.iter().rposition(|&byte| byte == b'.' || byte == b',')?;
    let millis = digits(&field[fraction + 1..], Some(3))?;
    let clock: Vec<&[u8]> = field[..fraction].split(|&byte| byte == b':').collect();
    let (hours, minutes, seconds) = match clock.as_slice() {
        [minutes, seconds] => (0, digits(minutes, Some(2))?, digits(seconds, Some(2))?),
        [hours, minutes, seconds] => (digits(hours, None)?, digits(minutes, Some(2))?, digits(seconds, Some(2))?),
        _ => return None,
    };
    if minutes > 59 || seconds > 59 {
        return None;
    }
    Some(((hours * 60 + minutes) * 60 + seconds) * 1000 + millis)
}

/// The cues of a WebVTT or SubRip file: each cue's span in milliseconds as
/// its timing line writes it, `start --> end`, and beside it the bytes of
/// its text, from the line after the timing line to the last line before
/// the blank line that ends the cue, empty where the cue has no text. A
/// WebVTT file's header, from its `WEBVTT` line to the first blank line, is
/// not a cue, whatever its lines contain.
///
/// # Errors
///
/// A timing line whose start or end does not read, naming the line.
pub fn cues(text: &[u8]) -> Result<(Timed, Vec<(usize, usize)>), String> {
    let lines = crate::records::lines(text);
    let (mut spans, mut texts) = (Vec::new(), Vec::new());
    let mut k = 0;
    if text.starts_with(b"WEBVTT") || text.starts_with(b"\xEF\xBB\xBFWEBVTT") {
        while k < lines.len() && !trim(&text[lines[k].0..lines[k].1]).is_empty() {
            k += 1;
        }
    }
    while k < lines.len() {
        let (from, to) = lines[k];
        let line = &text[from..to];
        let Some(arrow) = crate::byte_simd::find(line, b"-->") else {
            k += 1;
            continue;
        };
        let start = cue_time(trim(&line[..arrow])).ok_or_else(|| format!("line {}: the cue's start does not read", k + 1))?;
        let after = trim(&line[arrow + 3..]);
        let end_field = match after.iter().position(|&byte| byte == b' ' || byte == b'\t') {
            Some(at) => &after[..at],
            None => after,
        };
        let end = cue_time(end_field).ok_or_else(|| format!("line {}: the cue's end does not read", k + 1))?;
        let first = k + 1;
        let mut last = first;
        while last < lines.len() && !trim(&text[lines[last].0..lines[last].1]).is_empty() {
            last += 1;
        }
        texts.push(if last > first { (lines[first].0, lines[last - 1].1) } else { (to, to) });
        spans.push(Span { start, end });
        k = last;
    }
    Ok((Timed { tick: Tick::MILLISECOND, spans }, texts))
}

/// What one log line's stamp reads as.
enum LineStamp {
    /// No timestamp among the line's first significant tokens.
    Absent,
    /// A timestamp that does not read as an instant with a date.
    Unread,
    /// The stamp's instant, in nanoseconds since the epoch, and whether the
    /// stamp writes its zone and its year.
    At { at: i64, zone: bool, year: bool },
}

/// The stamp of one log line: the first timestamp among its first
/// [`crate::measured::LOG_STAMP_WITHIN`] significant tokens, the line lexed
/// on its own, placed with `clock`.
///
/// # Errors
///
/// The stamp's instant is past the range of nanoseconds since the epoch in
/// 64 bits.
fn line_stamp(line: &[u8], clock: Clock) -> Result<LineStamp, String> {
    line_stamp_over(line, clock, &mut Vec::new())
}

/// [`line_stamp`], the line lexed into `tokens`, which a caller of many lines
/// keeps.
fn line_stamp_over(line: &[u8], clock: Clock, tokens: &mut Vec<Token>) -> Result<LineStamp, String> {
    crate::lexer::lex_into(line, tokens);
    let Some(stamp) = tokens.iter().filter(|token| token.is_significant()).take(crate::measured::LOG_STAMP_WITHIN).find(|token| token.kind == TokenKind::Timestamp) else {
        return Ok(LineStamp::Absent);
    };
    let Some(crate::typed::TypedValue::Instant(civil)) = crate::typed::value_of_bytes(TokenKind::Timestamp, &line[stamp.start()..stamp.end()]) else {
        return Ok(LineStamp::Unread);
    };
    let Some((seconds, nanos)) = civil.epoch(clock) else {
        return Ok(LineStamp::Unread);
    };
    let at = seconds
        .checked_mul(NANOS_A_SECOND as i64)
        .and_then(|whole| whole.checked_add(i64::from(nanos)))
        .ok_or_else(|| format!("a stamp {seconds} seconds from the epoch, past the range of nanoseconds in 64 bits"))?;
    Ok(LineStamp::At { at, zone: civil.zone.is_some(), year: civil.year.is_some() })
}

/// The stamped lines of a log, as [`stamps`] reads them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamps {
    /// Each stamped line's stamp, a point in nanoseconds since the epoch.
    pub timed: Timed,
    /// Each stamped line's bytes, cut as [`crate::records`] cuts lines.
    pub lines: Vec<(usize, usize)>,
    /// How many lines have a timestamp that does not read as an instant with
    /// a date.
    pub unread: usize,
    /// How many of the stamps write no zone, and so are read in the clock's
    /// zone offset.
    pub zoneless: usize,
    /// How many of the stamps write no year, and so are placed in the year
    /// of the clock's instant.
    pub yearless: usize,
}

/// Each line of the log `text` that has a stamp with a date among its
/// first [`crate::measured::LOG_STAMP_WITHIN`] significant tokens, as the
/// point of that stamp in nanoseconds since the epoch, placed with `clock`:
/// a stamp with no zone is read in the clock's zone offset, and one with no
/// year in the year of the clock's instant. A long log's lines are read across
/// the cores.
///
/// # Errors
///
/// A stamp past the range of nanoseconds since the epoch in 64 bits, naming
/// its line.
pub fn stamps(text: &[u8], clock: Clock) -> Result<Stamps, String> {
    let run = if stamps_read_in_runs(text) { crate::record_orbit::RUN_BYTES } else { text.len() };
    stamps_in_runs(text, clock, run)
}

/// What reading a log's stamps on one thread is modelled to take: this many
/// nanoseconds a line, beside [`STAMPS_TENTHS_NS_A_BYTE`], the two fitted to the
/// readings of prose and of a log measured on Zen3.
const STAMPS_NS_A_LINE: u64 = 300;

/// What the model of [`STAMPS_NS_A_LINE`] takes a byte, in tenths of a
/// nanosecond.
const STAMPS_TENTHS_NS_A_BYTE: u64 = 53;

/// From this modelled time, in nanoseconds, a log's stamps are read in runs across
/// the cores: one run of 64 KiB, the start of a process's pool, and what the pool
/// takes from the process after it, measured on Zen3.
const STAMPS_IN_RUNS_FROM_NS: u64 = 2_400_000;

/// Whether the stamps of `text` are read in runs across the cores: where reading
/// them whole is modelled to take [`STAMPS_IN_RUNS_FROM_NS`] or longer. A text of
/// one run is read whole, and its lines are counted only where its bytes alone
/// leave it open.
fn stamps_read_in_runs(text: &[u8]) -> bool {
    if text.len() <= crate::record_orbit::RUN_BYTES {
        return false;
    }
    let by_bytes = (text.len() as u64).saturating_mul(STAMPS_TENTHS_NS_A_BYTE) / 10;
    if by_bytes >= STAMPS_IN_RUNS_FROM_NS {
        return true;
    }
    let lines = crate::byte_simd::count_byte(text, b'\n') as u64;
    by_bytes.saturating_add(lines.saturating_mul(STAMPS_NS_A_LINE)) >= STAMPS_IN_RUNS_FROM_NS
}

/// The stamps of a run of whole lines.
struct RunStamps {
    read: Stamps,
    /// The run's lines, up to one whose stamp was refused.
    lines: usize,
    /// Why that one was.
    refused: Option<String>,
}

/// [`stamps`] in runs of whole lines of about `run` bytes.
fn stamps_in_runs(text: &[u8], clock: Clock, run: usize) -> Result<Stamps, String> {
    let runs = crate::record_orbit::over_line_runs(text, run, |first, text| run_stamps(first, text, clock));
    let (mut read, mut lines) = (Stamps::none(), 0);
    for run in runs {
        lines += run.lines;
        if let Some(why) = run.refused {
            return Err(format!("line {lines}: {why}"));
        }
        read = read.then(run.read);
    }
    Ok(read)
}

/// The stamps of the lines of `text`, a run of them that starts at the byte
/// `first` of a log.
fn run_stamps(first: usize, text: &[u8], clock: Clock) -> RunStamps {
    let (mut read, mut lines, mut tokens) = (Stamps::none(), 0, Vec::new());
    for (from, to) in crate::records::lines(text) {
        lines += 1;
        match line_stamp_over(&text[from..to], clock, &mut tokens) {
            Ok(LineStamp::At { at, zone, year }) => {
                read.timed.spans.push(Span { start: at, end: at });
                read.lines.push((first + from, first + to));
                read.zoneless += usize::from(!zone);
                read.yearless += usize::from(!year);
            }
            Ok(LineStamp::Unread) => read.unread += 1,
            Ok(LineStamp::Absent) => {}
            Err(why) => return RunStamps { read, lines, refused: Some(why) },
        }
    }
    RunStamps { read, lines, refused: None }
}

impl Stamps {
    /// The stamps of no line.
    fn none() -> Stamps {
        Stamps { timed: Timed { tick: Tick::NANOSECOND, spans: Vec::new() }, lines: Vec::new(), unread: 0, zoneless: 0, yearless: 0 }
    }

    /// These stamps and then `later`'s.
    fn then(mut self, mut later: Stamps) -> Stamps {
        if self.lines.is_empty() {
            std::mem::swap(&mut self.timed.spans, &mut later.timed.spans);
            std::mem::swap(&mut self.lines, &mut later.lines);
        }
        self.timed.spans.append(&mut later.timed.spans);
        self.lines.append(&mut later.lines);
        self.unread += later.unread;
        self.zoneless += later.zoneless;
        self.yearless += later.yearless;
        self
    }
}

/// A time key: an integer that orders as the times it stands for, with a
/// least and a greatest value for the empty range.
pub trait Key: Ord + Copy + std::fmt::Debug + Send + Sync + 'static {
    /// The key's least value.
    const LEAST: Self;
    /// The key's greatest value.
    const MOST: Self;
}

impl Key for i64 {
    const LEAST: Self = i64::MIN;
    const MOST: Self = i64::MAX;
}

impl Key for i128 {
    const LEAST: Self = i128::MIN;
    const MOST: Self = i128::MAX;
}

impl Key for u128 {
    const LEAST: Self = u128::MIN;
    const MOST: Self = u128::MAX;
}

/// The earliest and the latest time of some units, as keys of one form;
/// the earliest past the latest where there are none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyRange<K> {
    pub earliest: K,
    pub latest: K,
}

/// A range of times in one tick: what [`time_pyramid`] keeps for each chunk
/// of a log, the starts of the units that start in it.
pub type TimeRange = KeyRange<i64>;

impl<K: Key> KeyRange<K> {
    /// The range of one time.
    #[must_use]
    pub fn at(time: K) -> KeyRange<K> {
        KeyRange { earliest: time, latest: time }
    }

    /// The range from `start` to `end`.
    #[must_use]
    pub fn of(start: K, end: K) -> KeyRange<K> {
        KeyRange { earliest: start, latest: end }
    }

    /// Whether the range meets the window from `from` to `to`, both included:
    /// whether a unit of the span may be in it. The empty range meets no
    /// window.
    #[must_use]
    pub fn meets(&self, from: K, to: K) -> bool {
        self.earliest <= self.latest && self.earliest <= to && self.latest >= from
    }

    /// Whether a span of units with this range may contain the span from
    /// `start` to `end`: one of them starts at or before `start` and one
    /// ends at or after `end`. The join of two ranges contains whatever
    /// either contains, so a pyramid of ranges passes over every run that
    /// cannot contain the span.
    #[must_use]
    pub fn may_hold(&self, start: K, end: K) -> bool {
        self.earliest <= self.latest && self.earliest <= start && self.latest >= end
    }
}

impl<K: Key> Monoid for KeyRange<K> {
    fn identity() -> Self {
        KeyRange { earliest: K::MOST, latest: K::LEAST }
    }

    fn join(&self, later: &Self) -> Self {
        KeyRange { earliest: self.earliest.min(later.earliest), latest: self.latest.max(later.latest) }
    }
}

/// The form a join's keys take: a grid in 64 bits, one in 128, or a
/// binary128 key made once from each exact time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Grid64,
    Grid128,
    Binary128,
}

/// Two streams' keys for one join, in the form the join took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinKeys {
    Grid64(Vec<(i64, i64)>, Vec<(i64, i64)>),
    Grid128(Vec<(i128, i128)>, Vec<(i128, i128)>),
    Binary128(Vec<(u128, u128)>, Vec<(u128, u128)>),
}

impl JoinKeys {
    /// The form the keys took.
    #[must_use]
    pub fn form(&self) -> Form {
        match self {
            JoinKeys::Grid64(..) => Form::Grid64,
            JoinKeys::Grid128(..) => Form::Grid128,
            JoinKeys::Binary128(..) => Form::Binary128,
        }
    }

    /// The pairs [`during`] finds over the keys.
    #[must_use]
    pub fn during(&self) -> Vec<(usize, usize)> {
        match self {
            JoinKeys::Grid64(a, b) => during(a, b),
            JoinKeys::Grid128(a, b) => during(a, b),
            JoinKeys::Binary128(a, b) => during(a, b),
        }
    }
}

/// The grid of two streams' ticks and the ticks of the offsets that move
/// them.
///
/// # Errors
///
/// No grid of those ticks in 128 bits.
pub fn grid_of(a: (&Timed, Exact), b: (&Timed, Exact)) -> Result<Grid, String> {
    let mut ticks = vec![a.0.tick, b.0.tick];
    for (_timed, offset) in [a, b] {
        if offset.ticks != 0 {
            ticks.push(offset.tick);
        }
    }
    Grid::of(&ticks)
}

/// The narrowest rung of the ladder of key forms that can represent every
/// time of the join of `a` and `b`, each a stream and the exact time it is
/// moved later, read from the two streams' ranges alone: a grid in 64 bits,
/// else a grid in 128, else binary128 keys; with the grid, or why the two
/// streams' ticks have none in 128 bits, which sends the join to binary128
/// keys.
///
/// # Errors
///
/// A stream's tick or offset that does not land on its own grid.
pub fn narrowest(a: (&Timed, Exact), b: (&Timed, Exact)) -> Result<(Form, Result<Grid, String>), String> {
    let grid = match grid_of(a, b) {
        Ok(grid) => grid,
        Err(no_grid) => return Ok((Form::Binary128, Err(no_grid))),
    };
    let mut widest = 0u32;
    for (timed, offset) in [a, b] {
        let range = timed.range();
        if range.earliest > range.latest {
            continue;
        }
        let shift = if offset.ticks == 0 { 0 } else { grid.place(offset.tick, offset.ticks)? };
        let factor = i128::try_from(grid.factor(timed.tick)?).map_err(|e| format!("a tick past 128 bits of grid steps ({e})"))?;
        for end in [range.earliest, range.latest] {
            let bits = i128::from(end).checked_mul(factor).and_then(|steps| steps.checked_add(shift)).map_or(128, |steps| 128 - steps.unsigned_abs().leading_zeros());
            widest = widest.max(bits);
        }
    }
    let form = if widest < 64 {
        Form::Grid64
    } else if widest < 128 {
        Form::Grid128
    } else {
        Form::Binary128
    };
    Ok((form, Ok(grid)))
}

/// The keys of the join of `a` and `b` on the rung [`narrowest`] chooses.
/// Binary128 keys are taken only where no two times of the join share a
/// key: wherever two keys are equal, their times are compared exactly, by
/// 256-bit cross multiplication, and two different times that share a key
/// are refused.
///
/// # Errors
///
/// What [`narrowest`] and the placing of the times report, or two times of
/// the join closer than binary128 can distinguish.
pub fn join_keys(a: (&Timed, Exact), b: (&Timed, Exact)) -> Result<JoinKeys, String> {
    Ok(match narrowest(a, b)? {
        (Form::Grid64, Ok(grid)) => JoinKeys::Grid64(a.0.placed64(grid, a.1)?, b.0.placed64(grid, b.1)?),
        (Form::Grid128, Ok(grid)) => JoinKeys::Grid128(a.0.placed(grid, a.1)?, b.0.placed(grid, b.1)?),
        (Form::Grid64 | Form::Grid128, Err(why)) => return Err(format!("a grid rung chosen with no grid: {why}")),
        (Form::Binary128, grid_or_reason) => {
            let past = match &grid_or_reason {
                Ok(grid) => format!("its times pass 128 bits of a grid of {} steps a second", grid.steps()),
                Err(reason) => reason.clone(),
            };
            let (keys_a, keys_b) = (a.0.fp128_keys(a.1)?, b.0.fp128_keys(b.1)?);
            let mut every: Vec<(u128, (i128, u128))> = Vec::with_capacity(2 * (keys_a.len() + keys_b.len()));
            for ((timed, offset), keys) in [(a, &keys_a), (b, &keys_b)] {
                for (span, &(start, end)) in timed.spans.iter().zip(keys) {
                    every.push((start, fraction(span.start, timed.tick, offset)?));
                    every.push((end, fraction(span.end, timed.tick, offset)?));
                }
            }
            every.sort_unstable_by_key(|&(key, _fraction)| key);
            for pair in every.windows(2) {
                if pair[0].0 == pair[1].0 && !same_time(pair[0].1, pair[1].1) {
                    return Err(format!("the join takes binary128 keys, since {past}, and two of its times, {:?} and {:?} seconds as fractions, share one key", pair[0].1, pair[1].1));
                }
            }
            JoinKeys::Binary128(keys_a, keys_b)
        }
    })
}

/// `ticks` of `tick` moved later by `offset`, as an exact fraction of a
/// second: a numerator and a positive denominator.
///
/// # Errors
///
/// A fraction past 128 bits.
fn fraction(ticks: i64, tick: Tick, offset: Exact) -> Result<(i128, u128), String> {
    let (num, den) = (i128::from(tick.num), i128::from(tick.den));
    if offset.ticks == 0 {
        return Ok((i128::from(ticks) * num, den.unsigned_abs()));
    }
    let (o_num, o_den) = (i128::from(offset.tick.num), i128::from(offset.tick.den));
    let top = (i128::from(ticks) * num).checked_mul(o_den).and_then(|top| top.checked_add(i128::from(offset.ticks) * o_num * den)).ok_or_else(|| format!("{ticks} ticks of {num}/{den} seconds moved {offset:?}, a fraction past 128 bits"))?;
    Ok((top, (den * o_den).unsigned_abs()))
}

/// Whether two exact fractions of a second are the same time: their cross
/// products compared in 256 bits.
fn same_time(x: (i128, u128), y: (i128, u128)) -> bool {
    if (x.0 < 0) != (y.0 < 0) {
        return x.0 == 0 && y.0 == 0;
    }
    crate::fp128::scalar::widemul_u128(x.0.unsigned_abs(), y.1) == crate::fp128::scalar::widemul_u128(y.0.unsigned_abs(), x.1)
}

/// Which way a join runs: one plane sweep over both streams, or each unit
/// of one stream looked up in the other's [`SpanIndex`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Sweep,
    Index,
}

/// The measured costs by which a join's route is chosen, in nanoseconds: a
/// unit sorted and swept, a span put in an index, and a span looked up in
/// one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteCosts {
    pub sweep_unit: f64,
    pub index_span: f64,
    pub ask_span: f64,
}

impl RouteCosts {
    /// The costs per unit one join measured: its sweep's, its index's made
    /// and asked, in milliseconds, over `asked` spans against `indexed`.
    #[must_use]
    pub fn measured(asked: usize, indexed: usize, sweep_ms: f64, made_ms: f64, asked_ms: f64) -> RouteCosts {
        let units = (asked + indexed).max(1) as f64;
        RouteCosts { sweep_unit: sweep_ms * 1e6 / (units * units.max(2.0).log2()), index_span: made_ms * 1e6 / indexed.max(1) as f64, ask_span: asked_ms * 1e6 / asked.max(1) as f64 }
    }

    /// The route that costs less for `asked` spans against `indexed` spans,
    /// the index made already where `kept`.
    #[must_use]
    pub fn route(&self, asked: usize, indexed: usize, kept: bool) -> Route {
        let units = (asked + indexed) as f64;
        let sweep = self.sweep_unit * units * units.max(2.0).log2();
        let made = if kept { 0.0 } else { self.index_span * indexed as f64 };
        let ask = self.ask_span * (asked as f64);
        if made + ask < sweep { Route::Index } else { Route::Sweep }
    }
}

/// A time index of a stream's spans: the spans in order of start, in blocks
/// of `block`, each block's range of keys, and the pyramid over the ranges,
/// made once and kept for every join against the stream.
#[derive(Clone, Debug)]
pub struct SpanIndex<K: Key> {
    block: usize,
    order: Vec<usize>,
    pyramid: Pyramid<KeyRange<K>>,
}

impl<K: Key> SpanIndex<K> {
    /// The index of `spans` in blocks of `block` spans (one at least).
    #[must_use]
    pub fn of(spans: &[(K, K)], block: usize) -> SpanIndex<K> {
        let block = block.max(1);
        let mut order: Vec<usize> = (0..spans.len()).collect();
        order.sort_by(|&x, &y| spans[x].0.cmp(&spans[y].0));
        let first = order.chunks(block).map(|run| run.iter().fold(KeyRange::identity(), |range: KeyRange<K>, &j| range.join(&KeyRange::of(spans[j].0, spans[j].1)))).collect();
        SpanIndex { block, order, pyramid: Pyramid::over(first) }
    }

    /// The pairs [`during`] finds of `a` during `b`, the spans this index
    /// was made of: each span of `a` read against only the blocks of `b`
    /// whose range may contain it.
    #[must_use]
    pub fn during(&self, a: &[(K, K)], b: &[(K, K)]) -> Vec<(usize, usize)> {
        let mut pairs = Vec::new();
        for (i, &(start, end)) in a.iter().enumerate() {
            for block in self.pyramid.chunks_where(|range| range.may_hold(start, end)) {
                let from = block * self.block;
                for &j in &self.order[from..(from + self.block).min(self.order.len())] {
                    let (b_start, b_end) = b[j];
                    if b_start <= start && end <= b_end && start < b_end {
                        pairs.push((i, j));
                    }
                }
            }
        }
        pairs.sort_unstable();
        pairs
    }
}

/// The pyramid of the time ranges of the whole chunks of an input `len`
/// bytes long: each chunk's range is the starts of the spans in `times` of
/// the units whose bytes in `units` start in it.
#[must_use]
pub fn time_pyramid(len: usize, units: &[(usize, usize)], times: &[Span]) -> Pyramid<TimeRange> {
    let mut first = vec![TimeRange::identity(); len / CHUNK];
    for (&(start, _end), span) in units.iter().zip(times) {
        if let Some(range) = first.get_mut(start / CHUNK) {
            *range = range.join(&TimeRange::at(span.start));
        }
    }
    Pyramid::over(first)
}

/// The lines of `text` that start at a byte from `from` up to `to`, each as
/// its bytes, cut as [`crate::records`] cuts lines.
fn lines_starting_in(text: &[u8], from: usize, to: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = if from == 0 || text[from - 1] == b'\n' {
        from
    } else {
        match crate::byte_simd::find(&text[from..], b"\n") {
            Some(at) => from + at + 1,
            None => return out,
        }
    };
    while start < to && start < text.len() {
        let end = match crate::byte_simd::find(&text[start..], b"\n") {
            Some(at) => start + at,
            None => text.len(),
        };
        out.push((start, end));
        start = end + 1;
    }
    out
}

/// The lines starting in bytes `lo` up to `hi` of `text` whose stamp is in
/// `window`, both ends included, appended to `out`.
///
/// # Errors
///
/// What [`line_stamp`] reports, naming the line's first byte.
fn stamped_in(text: &[u8], lo: usize, hi: usize, window: (i64, i64), clock: Clock, out: &mut Vec<(usize, usize)>) -> Result<(), String> {
    for (start, end) in lines_starting_in(text, lo, hi) {
        if let LineStamp::At { at, .. } = line_stamp(&text[start..end], clock).map_err(|e| format!("the line at byte {start}: {e}"))?
            && (window.0..=window.1).contains(&at)
        {
            out.push((start, end));
        }
    }
    Ok(())
}

/// The lines of the log `text` whose stamp is from `from` to `to`, both
/// included, in nanoseconds, each stamp read as [`stamps`] reads it: the lines
/// that start in each chunk whose range in `pyramid` meets the window, and
/// in the bytes past its last whole chunk, are lexed again, and the rest are
/// passed over unread. Each line as its bytes, in order.
///
/// # Errors
///
/// What [`stamps`] reports for a line read.
pub fn stamped_between(text: &[u8], pyramid: &Pyramid<TimeRange>, from: i64, to: i64, clock: Clock) -> Result<Vec<(usize, usize)>, String> {
    let mut out = Vec::new();
    for chunk in pyramid.chunks_where(|range| range.meets(from, to)) {
        stamped_in(text, chunk * CHUNK, (chunk + 1) * CHUNK, (from, to), clock, &mut out)?;
    }
    stamped_in(text, pyramid.covered(), text.len(), (from, to), clock, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers from `seed`, each in `0..below`.
    fn numbers(seed: u64, below: u64) -> impl FnMut() -> u64 {
        let mut state = seed;
        move || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % below
        }
    }

    /// `count` spans at `tick`, each starting in the first `horizon` ticks
    /// and lasting up to `longest`, from `seed`.
    fn spans_from(seed: u64, count: usize, tick: Tick, horizon: u64, longest: u64) -> Timed {
        let mut next = numbers(seed, horizon);
        let mut length = numbers(seed ^ 0x9E37_79B9_7F4A_7C15, longest + 1);
        let spans = (0..count)
            .map(|_unit| {
                let start = next() as i64;
                Span { start, end: start + length() as i64 }
            })
            .collect();
        Timed { tick, spans }
    }

    /// The pairs [`during`] finds, by a check of every pair.
    fn during_by_every_pair<K: Ord + Copy>(a: &[(K, K)], b: &[(K, K)]) -> Vec<(usize, usize)> {
        let mut pairs = Vec::new();
        for (i, &(start, end)) in a.iter().enumerate() {
            for (j, &(b_start, b_end)) in b.iter().enumerate() {
                if b_start <= start && end <= b_end && start < b_end {
                    pairs.push((i, j));
                }
            }
        }
        pairs
    }

    #[test]
    fn ticks_reduce_and_a_grid_lands_every_tick() {
        // Expected, from Python 3.13:
        //   from fractions import Fraction as F; import math
        //   F(2, 48000), F(253, 11025), F(1001, 30000), F(1000000, 1000000000)
        //     -> 1/24000 253/11025 1001/30000 1/1000
        //   math.lcm(23809, 15360, 44100, 1000000000) -> 20999538000000000
        //   math.lcm(1000, 44100) -> 441000; 441000 // 44100 -> 10; 441000 // 1000 -> 441
        let reduced = |num: u64, den: u64| Tick::new(num, den).map(|tick| (tick.num(), tick.den()));
        assert_eq!(reduced(2, 48_000), Ok((1, 24_000)));
        assert_eq!(reduced(253, 11_025), Ok((253, 11_025)));
        assert_eq!(reduced(1001, 30_000), Ok((1001, 30_000)));
        assert_eq!(reduced(1_000_000, 1_000_000_000), Ok((1, 1000)));
        assert!(Tick::new(0, 5).expect_err("no time").contains("no time"));
        assert!(Tick::new(1, u64::from(u32::MAX) + 2).expect_err("too wide").contains("passes 32 bits"));
        let ticks: Vec<Tick> = [23_809u64, 15_360, 44_100, 1_000_000_000].iter().map(|&den| Tick::new(1, den).expect("a tick")).collect();
        assert_eq!(Grid::of(&ticks).map(Grid::steps), Ok(20_999_538_000_000_000));
        let audio = Tick::new(1, 44_100).expect("a tick");
        let pair = Grid::of(&[Tick::MILLISECOND, audio]).expect("a grid");
        assert_eq!(pair.steps(), 441_000);
        assert_eq!(pair.factor(audio), Ok(10));
        assert_eq!(pair.factor(Tick::MILLISECOND), Ok(441));
        // A second and a half written in each tick lands on one step.
        assert_eq!(pair.place(audio, 66_150), pair.place(Tick::MILLISECOND, 1500));
        assert!(pair.factor(Tick::new(1, 48_000).expect("a tick")).is_err(), "a tick the grid was not made of");
        assert!(Grid::of(&[]).is_err());
    }

    #[test]
    fn exact_order_and_the_grid_match_and_rounding_gives_the_nearest() {
        let ticks = [Tick::new(1, 23_809), Tick::new(1, 44_100), Tick::new(253, 11_025), Tick::new(1001, 30_000), Tick::new(1, 1_000_000_000)].map(|tick| tick.expect("a tick"));
        let grid = Grid::of(&ticks).expect("a grid");
        let mut next = numbers(17, 1 << 40);
        for round in 0..20_000u64 {
            let (a, b) = (ticks[(round % 5) as usize], ticks[(round / 5 % 5) as usize]);
            let (x, y) = (next() as i64 - (1 << 39), next() as i64 - (1 << 39));
            let on_grid = grid.place(a, x).expect("placed").cmp(&grid.place(b, y).expect("placed"));
            assert_eq!(a.compare(x, b, y), on_grid, "{x} of {a:?} against {y} of {b:?}");
        }
        // From Python: round(Fraction(10**9, 44100)) -> 22676 (22675.73...),
        // round(Fraction(3 * 10**9, 44100)) -> 68027 (68027.21...).
        let audio = Tick::new(1, 44_100).expect("a tick");
        assert_eq!(audio.rounded(1, NANOS_A_SECOND), Ok(22_676));
        assert_eq!(audio.rounded(3, NANOS_A_SECOND), Ok(68_027));
        assert_eq!(audio.rounded(-3, NANOS_A_SECOND), Ok(-68_027));
        // A half rounds away from zero.
        let half = Tick::new(1, 2).expect("a tick");
        assert_eq!(half.rounded(1, 1), Ok(1));
        assert_eq!(half.rounded(-1, 1), Ok(-1));
    }

    #[test]
    fn during_finds_what_a_check_of_every_pair_finds() {
        for seed in 0..12u64 {
            let a = spans_from(seed, 300, Tick::MILLISECOND, 20_000, 400);
            let b = spans_from(seed + 100, 120, Tick::MILLISECOND, 20_000, 3000);
            let (a, b) = (a.rounded(1000).expect("rounded"), b.rounded(1000).expect("rounded"));
            let mut want = during_by_every_pair(&a, &b);
            want.sort_unstable();
            assert_eq!(during(&a, &b), want, "seed {seed}");
        }
        // A point at a span's start is inside it, and one at its end is not.
        let points = [(10i64, 10i64), (20, 20), (15, 15)];
        let span = [(10i64, 20i64)];
        assert_eq!(during(&points, &span), vec![(0, 0), (2, 0)]);
    }

    #[test]
    fn within_counts_what_a_check_of_every_pair_counts() {
        for seed in 0..8u64 {
            let mut x = numbers(seed, 50_000);
            let mut y = numbers(seed + 50, 50_000);
            let a: Vec<i64> = (0..400).map(|_point| x() as i64).collect();
            let b: Vec<i64> = (0..700).map(|_point| y() as i64).collect();
            let reach = 900i64;
            let (mut count, mut sum) = (0u64, 0u64);
            for (i, &p) in a.iter().enumerate() {
                for (j, &q) in b.iter().enumerate() {
                    if (p - q).abs() <= reach {
                        count += 1;
                        sum = sum.wrapping_add((i as u64).wrapping_mul(b.len() as u64).wrapping_add(j as u64));
                    }
                }
            }
            assert_eq!(within(&a, &b, reach), (count, sum), "seed {seed}");
        }
    }

    #[test]
    fn a_stream_moved_later_lines_up_at_the_shift_it_was_moved() {
        let units = spans_from(9, 200, Tick::MILLISECOND, 100_000, 900);
        let a: Vec<(i128, i128)> = units.spans.iter().map(|span| (i128::from(span.start), i128::from(span.end))).collect();
        let moved: Vec<(i128, i128)> = a.iter().map(|&(start, end)| (start + 37, end + 37)).collect();
        let whole = shared(&merged(&a), &merged(&a), 0);
        assert_eq!(best_shift(&a, &moved, -100, 100, 1), (37, whole), "the copy moved 37 later is lined up 37 later");
        assert_eq!(best_shift(&moved, &a, -100, 100, 1), (-37, whole));
        // The active times around two silences.
        assert_eq!(complement(&[(10, 20), (15, 30), (40, 50)], 0, 60), vec![(0, 10), (30, 40), (50, 60)]);
        assert_eq!(complement(&[(0, 60)], 0, 60), Vec::<(i128, i128)>::new());
        assert_eq!(complement(&[], 5, 9), vec![(5, 9)]);
    }

    #[test]
    fn cues_read_as_their_timing_lines_write_them() {
        let vtt = b"WEBVTT\n\n1\n00:00:01.500 --> 00:00:04.250 align:start\nOne line\nand another\n\n02:03.000 --> 02:04.000\nNo hours\n\nNOTE not a cue\n\n10:00:00.001 --> 10:00:00.002\n";
        let (timed, texts) = cues(vtt).expect("reads");
        assert_eq!(timed.tick, Tick::MILLISECOND);
        assert_eq!(timed.spans, vec![Span { start: 1500, end: 4250 }, Span { start: 123_000, end: 124_000 }, Span { start: 36_000_001, end: 36_000_002 }]);
        assert_eq!(&vtt[texts[0].0..texts[0].1], b"One line\nand another");
        assert_eq!(&vtt[texts[1].0..texts[1].1], b"No hours");
        assert_eq!(texts[2].0, texts[2].1, "a cue with no text");
        let srt = b"1\r\n00:00:00,040 --> 00:00:02,000\r\nHello\r\n\r\n2\r\n01:00:59,999 --> 01:01:00,000\r\nWorld\r\n";
        let (timed, texts) = cues(srt).expect("reads");
        assert_eq!(timed.spans, vec![Span { start: 40, end: 2000 }, Span { start: 3_659_999, end: 3_660_000 }]);
        assert_eq!(&srt[texts[1].0..texts[1].1], b"World\r");
        // Text after WEBVTT on its line is the header's own, as ffmpeg reads
        // the corpus's fixture-vtt-space.vtt: no cue.
        let header = b"WEBVTT 00:11.000 --> 00:13.000\n<v Speaker Name>Test\n";
        assert_eq!(cues(header).expect("reads").0.spans, Vec::<Span>::new(), "the header's lines are no cue");
        assert!(cues(b"00:00:01.5 --> 00:00:02.000\n").expect_err("two digits of milliseconds").contains("line 1"));
        assert!(cues(b"WEBVTT\n\n00:61:00.000 --> 00:62:00.000\n").is_err(), "sixty-one minutes");
    }

    #[test]
    fn a_time_range_keeps_the_laws_and_its_pyramid_finds_each_chunk_it_meets() {
        let mut next = numbers(3, 1_000_000);
        let ranges: Vec<TimeRange> = (0..50)
            .map(|_range| {
                let (x, y) = (next() as i64, next() as i64);
                TimeRange { earliest: x.min(y), latest: x.max(y) }
            })
            .collect();
        for window in ranges.windows(3) {
            let (x, y, z) = (window[0], window[1], window[2]);
            assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)));
            assert_eq!(TimeRange::identity().join(&x), x);
            assert_eq!(x.join(&TimeRange::identity()), x);
        }
        assert!(!TimeRange::identity().meets(i64::MIN, i64::MAX), "the empty range meets no window");
        // A unit every 100 bytes over 40 chunks and a part, its time its
        // byte: the chunks a window keeps are those with a unit in it.
        let len = 40 * CHUNK + 700;
        let units: Vec<(usize, usize)> = (0..len).step_by(100).map(|at| (at, at + 50)).collect();
        let times: Vec<Span> = units.iter().map(|&(at, _end)| Span { start: at as i64, end: at as i64 }).collect();
        let pyramid = time_pyramid(len, &units, &times);
        assert_eq!(pyramid.chunks(), 40);
        for (from, to) in [(0i64, 10i64), (5000, 9000), (2047, 2048), (81_900, 90_000), (100_000, 200_000)] {
            let want: Vec<usize> = (0..40).filter(|&k| units.iter().any(|&(at, _end)| at / CHUNK == k && (from..=to).contains(&(at as i64)))).collect();
            assert_eq!(pyramid.chunks_where(|range| range.meets(from, to)), want, "{from}..={to}");
        }
    }

    #[test]
    fn a_window_read_through_the_pyramid_is_the_window_of_every_line() {
        let mut log = Vec::new();
        for k in 0..3000u32 {
            let line = format!("2015-10-18 18:{:02}:{:02},{:03} INFO [main] line {k}\n", (k / 60) % 60, k % 60, k % 1000);
            log.extend_from_slice(line.as_bytes());
            if k % 7 == 0 {
                log.extend_from_slice(b"\tat a stack frame with no stamp\n");
            }
        }
        let clock = Clock::fixed(0, 0);
        let read = stamps(&log, clock).expect("the stamps read");
        assert_eq!((read.timed.spans.len(), read.unread), (3000, 0), "one stamp per stamped line");
        let pyramid = time_pyramid(log.len(), &read.lines, &read.timed.spans);
        for (from, to) in [(read.timed.spans[100].start, read.timed.spans[400].start), (read.timed.spans[2999].start, i64::MAX), (0, 1)] {
            let want: Vec<(usize, usize)> = read.lines.iter().zip(&read.timed.spans).filter(|(_line, span)| (from..=to).contains(&span.start)).map(|(&line, _span)| line).collect();
            assert_eq!(stamped_between(&log, &pyramid, from, to, clock).expect("the window reads"), want, "{from}..={to}");
        }
    }

    /// The path a variable names, read whole.
    fn fixture(name: &str) -> Vec<u8> {
        let Some(path) = std::env::var_os(name) else { panic!("{name} names no file") };
        match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => panic!("{}: {e}", std::path::Path::new(&path).display()),
        }
    }

    /// The latest end of a sample that any track of `movie` presents, its
    /// edit lists left out: ticks of the timescale of the track that presents
    /// it, and that timescale.
    fn latest_presented(movie: &crate::mp4::Movie) -> Option<(i128, i128)> {
        let mut latest: Option<(i128, i128)> = None;
        for track in movie.tracks.iter().filter(|track| track.timescale > 0) {
            let scale = i128::from(track.timescale);
            for time in track.sample_times() {
                let end = i128::from(time.presented) + i128::from(time.duration);
                if latest.is_none_or(|(ticks, at)| end * at > ticks * scale) {
                    latest = Some((end, scale));
                }
            }
        }
        latest
    }

    /// The milliseconds `run` takes.
    fn timed<T>(run: impl FnOnce() -> T) -> (T, f64) {
        let clock = std::time::Instant::now();
        let out = run();
        (out, clock.elapsed().as_secs_f64() * 1000.0)
    }

    /// Every time a packet dump made through PyAV gives, the file
    /// `TREX_TIMECUT_ORACLE` names, is the time these readers give: each MP4
    /// sample's decode and presentation time and duration as its tables
    /// list them, each Matroska frame that opens its block, and each cue.
    /// The dump has one row per packet: the file, the stream's index, its
    /// kind, its codec, its time base, whether the edit list is left out,
    /// the packet's index in the stream, its pts, dts and duration.
    #[test]
    #[ignore = "reads the oracle dump TREX_TIMECUT_ORACLE names and the files it lists"]
    fn the_times_match_the_oracle() {
        let dump = String::from_utf8(fixture("TREX_TIMECUT_ORACLE")).expect("the dump is text");
        let mut rows: std::collections::BTreeMap<(String, usize), Vec<Vec<String>>> = std::collections::BTreeMap::new();
        let mut refused = 0usize;
        for line in dump.lines().skip(1) {
            let cells: Vec<String> = line.split('\t').map(str::to_string).collect();
            assert_eq!(cells.len(), 10, "a row of the dump: {line}");
            if cells[2] == "error" {
                refused += 1;
                println!("refused by the oracle: {line}");
                continue;
            }
            let stream = cells[1].parse::<usize>().expect("a stream index");
            rows.entry((cells[0].clone(), stream)).or_default().push(cells);
        }
        times_match(&rows, refused);
    }

    /// Packet rows by file and stream, each row as the single dump of the
    /// ignored test writes it: file, stream, kind, codec, base, raw, the
    /// packet's index in its stream, pts, dts and duration.
    type OracleRows = std::collections::BTreeMap<(String, usize), Vec<Vec<String>>>;

    /// The packet rows of the time oracle's dumps under the corpus, and how
    /// many files the oracle refused.
    fn time_dump_rows() -> (OracleRows, usize) {
        let oracle = crate::oracle::corpus_dir().join("oracle");
        let mut places: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
        for source in ["file-type", "small"] {
            let dir = oracle.join("time").join(source);
            for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/time_oracle.py`", dir.display())) {
                let dump = entry.expect("a directory entry").path();
                if let Some(stem) = dump.file_name().and_then(|name| name.to_str()).and_then(|name| name.strip_suffix(".dump")) {
                    places.push((dump.clone(), crate::oracle::source_dir(source).join(stem.replace("__", "/"))));
                }
            }
        }
        let written = oracle.join("time-written");
        for entry in std::fs::read_dir(&written).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/time_oracle.py`", written.display())) {
            let dump = entry.expect("a directory entry").path();
            if let Some(name) = dump.file_name().and_then(|name| name.to_str()).and_then(|name| name.strip_suffix(".dump")) {
                places.push((dump.clone(), written.join(name)));
            }
        }
        let (mut rows, mut refused) = (OracleRows::new(), 0usize);
        for (dump, file) in places {
            let text = std::fs::read_to_string(&dump).unwrap_or_else(|e| panic!("{}: {e}", dump.display()));
            if text.lines().next().is_some_and(|head| head.contains("\terror=")) {
                refused += 1;
                println!("refused by the oracle: {}", dump.display());
                continue;
            }
            let name = file.display().to_string();
            let mut streams: std::collections::HashMap<usize, (String, String, String)> = std::collections::HashMap::new();
            let mut places_in: std::collections::HashMap<(usize, String), usize> = std::collections::HashMap::new();
            for line in text.lines() {
                let cells: Vec<&str> = line.split('\t').collect();
                match cells.first().copied() {
                    Some("stream") => {
                        let field = |key: &str| cells.iter().find_map(|cell| cell.strip_prefix(key)).expect("a stream field").to_string();
                        streams.insert(cells[1].parse().expect("a stream index"), (field("kind="), field("codec="), field("base=")));
                    }
                    Some("packet") => {
                        let stream: usize = cells[1].parse().expect("a stream index");
                        let (kind, codec, base) = streams.get(&stream).expect("a packet's stream is listed before it").clone();
                        let place = places_in.entry((stream, cells[2].to_string())).or_insert(0);
                        rows.entry((name.clone(), stream)).or_default().push(vec![name.clone(), cells[1].to_string(), kind, codec, base, cells[2].to_string(), place.to_string(), cells[3].to_string(), cells[4].to_string(), cells[5].to_string()]);
                        *place += 1;
                    }
                    _ => {}
                }
            }
        }
        (rows, refused)
    }

    /// Every time the time oracle's dumps under the corpus give, read
    /// against these readers as the ignored test reads its single dump; and
    /// each made WAV's silent runs as the dump lists them.
    #[test]
    fn the_times_match_the_time_oracle() {
        let (rows, refused) = time_dump_rows();
        times_match(&rows, refused);
        for name in ["timecut.wav", "timecut-stereo.wav"] {
            let (wav, dump) = made(name);
            let runs: Vec<Span> = dump.iter().filter_map(|line| line.strip_prefix("run\t")).map(|rest| {
                let (start, end) = rest.split_once('\t').expect("a run");
                Span { start: start.parse().expect("a frame"), end: end.parse().expect("a frame") }
            }).collect();
            assert_eq!(silences(&wav).expect("the made WAV reads").spans, runs, "{name}");
        }
    }

    /// Each time in `rows`, against these readers: each MP4 sample's decode
    /// and presentation time and duration as its tables list them, each
    /// Matroska frame that opens its block, and each cue; and the
    /// conventions where ffmpeg's times differ from the files' own, each
    /// checked exactly.
    fn times_match(rows: &OracleRows, refused: usize) {
        let number = |cell: &str| -> Option<i64> { if cell.is_empty() { None } else { Some(cell.parse::<i64>().expect("a number")) } };
        let (mut compared, mut differ, mut timeless, mut unaligned, mut conventions) = (0usize, 0usize, 0usize, 0usize, 0usize);
        for ((file, stream), packets) in rows {
            let bytes = match std::fs::read(file) {
                Ok(bytes) => bytes,
                Err(e) => panic!("{file}: {e}"),
            };
            let lower = file.to_ascii_lowercase();
            if [".mp4", ".m4v", ".m4a", ".mov", ".3gp"].iter().any(|ext| lower.ends_with(ext)) {
                let Some(movie) = crate::mp4::movie(&bytes) else { panic!("{file}: no movie box") };
                let raw: Vec<&Vec<String>> = packets.iter().filter(|row| row[5] == "1").collect();
                let Some(track) = movie.tracks.get(*stream) else {
                    differ += raw.len();
                    println!("{file} stream {stream}: no such track, {} packets unread", raw.len());
                    continue;
                };
                let times = track.sample_times();
                let played: Vec<&Vec<String>> = packets.iter().filter(|row| row[5] == "0").collect();
                if raw.len() == times.len() {
                    // One packet per sample: its presentation time and duration
                    // are the sample's; ffmpeg may move every decode time of
                    // a stream by one amount, its own convention, and any
                    // other gap is a mismatch. Another convention of ffmpeg's:
                    // a last sample to which the tables and the track's
                    // duration give no time lasts until the latest end of a
                    // sample any track of the movie presents, its edit lists
                    // left out, rounded up to this track's ticks.
                    let mut movie_end: Option<i64> = None;
                    if let Some((ticks, scale)) = latest_presented(&movie) {
                        let here = ticks * i128::from(track.timescale);
                        let rounded_up = here.div_euclid(scale) + i128::from(here.rem_euclid(scale) != 0);
                        movie_end = Some(i64::try_from(rounded_up).expect("the movie's latest time fits 64 bits of the track's ticks"));
                    }
                    let mut decode_moved: Option<i64> = None;
                    for (k, (row, time)) in raw.iter().zip(&times).enumerate() {
                        compared += 1;
                        let oracle = (number(&row[7]), number(&row[9]));
                        if oracle != (Some(time.presented), Some(time.duration as i64)) {
                            let to_movie_end = k + 1 == times.len() && time.duration == 0 && movie_end.is_some_and(|end| oracle == (Some(time.presented), Some(end - time.presented)));
                            if to_movie_end {
                                conventions += 1;
                                println!("{file} stream {stream}: ffmpeg extends the last sample, to which the tables give no time, to the latest end the movie presents, {movie_end:?} ticks");
                            } else {
                                differ += 1;
                                println!("{file} stream {stream} packet {}: oracle (pts, duration) ({}, {}), read ({}, {})", row[6], row[7], row[9], time.presented, time.duration);
                            }
                        }
                        let Some(dts) = number(&row[8]) else {
                            timeless += 1;
                            continue;
                        };
                        let gap = dts - time.decode;
                        if gap != 0 {
                            if decode_moved.is_some_and(|moved| moved != gap) {
                                differ += 1;
                                println!("{file} stream {stream} packet {}: decode time moved by {gap}, not by the stream's {decode_moved:?}", row[6]);
                            }
                            decode_moved = Some(gap);
                        }
                    }
                    if let Some(gap) = decode_moved {
                        conventions += 1;
                        println!("{file} stream {stream}: ffmpeg moves every decode time by {gap} ticks");
                    }
                } else {
                    // ffmpeg reads a chunk of PCM samples as one packet: the
                    // packet starts where its first sample does, and its
                    // samples, one after another, end where it does.
                    conventions += 1;
                    println!("{file} stream {stream}: ffmpeg reads {} packets of the {} samples, each a run of them", raw.len(), times.len());
                    let mut at = 0usize;
                    for row in &raw {
                        let (Some(pts), Some(duration)) = (number(&row[7]), number(&row[9])) else {
                            timeless += 1;
                            continue;
                        };
                        compared += 1;
                        let opens = times.get(at).is_some_and(|time| time.presented == pts);
                        let mut end = pts;
                        while end < pts + duration && at < times.len() {
                            end = times[at].presented + times[at].duration as i64;
                            at += 1;
                        }
                        if !opens || end != pts + duration {
                            differ += 1;
                            println!("{file} stream {stream} packet {}: oracle {pts} for {duration}, the samples read end at {end}", row[6]);
                        }
                    }
                }
                // Played as the edit list says: each sample's presentation
                // time moved by the track's shift. Where the edit starts
                // inside a frame, ffmpeg starts the track at the first
                // sample presented from the edit's media time on, which
                // moves every played time by the same gap: the media time
                // less that sample's time.
                if played.len() == raw.len() && raw.len() == times.len() {
                    match track.edit_shift(movie.timescale) {
                        Err(why) => {
                            differ += played.len();
                            println!("{file} stream {stream}: {why}");
                        }
                        Ok(shift) => {
                            let media = track.edits.iter().find_map(|edit| edit.media_time);
                            let next = media.and_then(|media| times.iter().map(|time| time.presented).filter(|&at| at >= media).min());
                            let aligned = media.zip(next).map(|(media, next)| media - next);
                            let mut moved: Option<i64> = None;
                            for (row, time) in played.iter().zip(&times) {
                                let Some(pts) = number(&row[7]) else {
                                    timeless += 1;
                                    continue;
                                };
                                compared += 1;
                                let gap = pts - (time.presented + shift);
                                if gap != 0 && (aligned != Some(gap) || moved.is_some_and(|m| m != gap)) {
                                    differ += 1;
                                    println!("{file} stream {stream} played packet {}: oracle pts {pts}, read {} moved {shift}", row[6], time.presented);
                                }
                                if gap != 0 {
                                    moved = Some(gap);
                                }
                            }
                            if let Some(gap) = moved {
                                conventions += 1;
                                println!("{file} stream {stream}: ffmpeg starts the track {gap} ticks from the edit's media time, at the first sample presented from it");
                            }
                        }
                    }
                } else {
                    unaligned += 1;
                    println!("{file} stream {stream}: ffmpeg plays {} packets of the {} samples, so its played packets are not paired", played.len(), times.len());
                }
            } else if lower.ends_with(".mkv") || lower.ends_with(".webm") {
                let Some(head) = crate::ebml::header(&bytes) else { panic!("{file}: no EBML header") };
                let Some(segment) = crate::ebml::segment(&bytes, head.end) else { panic!("{file}: no Segment") };
                let Some(track) = segment.tracks.get(*stream) else {
                    differ += packets.len();
                    println!("{file} stream {stream}: no such track, {} packets unread", packets.len());
                    continue;
                };
                let (scale, frames, errors) = crate::ebml::frame_times(&bytes).expect("the frames read");
                if !errors.is_empty() {
                    println!("{file}: the walk names {errors:?}");
                }
                // Each frame's time in nanoseconds, read earlier by the
                // track's codec delay. ffmpeg rounds that delay to the
                // stream's tick, which moves every time of the stream by one
                // gap under half a tick; any other gap is a mismatch.
                let delay = track.codec_delay.map_or(0, i128::from);
                let own: Vec<&crate::ebml::FrameTime> = frames.iter().filter(|frame| frame.track == track.number).collect();
                let mut moved: Option<i128> = None;
                for row in packets {
                    let k = row[6].parse::<usize>().expect("a packet index");
                    let (num, den) = row[4].split_once('/').expect("a time base");
                    let (num, den) = (num.parse::<i128>().expect("a numerator"), den.parse::<i128>().expect("a denominator"));
                    match (own.get(k), number(&row[7])) {
                        (None, _) => {
                            differ += 1;
                            println!("{file} stream {stream} packet {k}: no frame");
                        }
                        (Some(_frame), None) => timeless += 1,
                        (Some(frame), Some(_pts)) if frame.lace != 0 => {}
                        (Some(frame), Some(pts)) => {
                            compared += 1;
                            let read = i128::from(frame.at) * i128::from(scale) - delay;
                            let scaled = i128::from(pts) * num * i128::from(NANOS_A_SECOND);
                            let tick = num * i128::from(NANOS_A_SECOND) / den;
                            let gap = scaled / den - read;
                            let rounding = delay != 0 && scaled % den == 0 && 2 * gap.abs() <= tick && moved.is_none_or(|m| m == gap);
                            if gap != 0 && !rounding {
                                differ += 1;
                                println!("{file} stream {stream} packet {k}: oracle pts {pts} of {num}/{den} s, read {read} ns");
                            }
                            if gap != 0 && rounding {
                                moved = Some(gap);
                            }
                        }
                    }
                }
                if let Some(gap) = moved {
                    conventions += 1;
                    println!("{file} stream {stream}: ffmpeg rounds the codec delay of {delay} ns to the stream's tick, {gap} ns from it");
                }
            } else if lower.ends_with(".vtt") || lower.ends_with(".srt") {
                let (timed, _texts) = cues(&bytes).expect("the cues read");
                for row in packets {
                    let k = row[6].parse::<usize>().expect("a packet index");
                    let (Some(pts), Some(duration)) = (number(&row[7]), number(&row[9])) else {
                        timeless += 1;
                        continue;
                    };
                    compared += 1;
                    if timed.spans.get(k) != Some(&Span { start: pts, end: pts + duration }) {
                        differ += 1;
                        println!("{file} cue {k}: oracle {pts} for {duration}, read {:?}", timed.spans.get(k));
                    }
                }
            }
        }
        println!("oracle\tcompared {compared}\tdiffer {differ}\trefused {refused}\tno time {timeless}\tstreams whose played packets are not paired {unaligned}\tffmpeg conventions seen {conventions}");
        assert!(compared > 0, "the dump lists no time these readers read");
        assert_eq!(differ, 0);
    }

    /// What reading each timed stream and joining two of them costs, in each
    /// form a time can take, over the files the variables name: the WAV, the
    /// cues, the MP4 and Matroska files, and a folder of logs. Each step's
    /// milliseconds print as `arm<TAB>label<TAB>ms` for the rounds runner,
    /// and the pairs each form finds print beside them.
    #[test]
    #[ignore = "times the time readings and joins over the files TREX_TIMECUT_* name"]
    fn what_a_time_join_costs() {
        let wav = fixture("TREX_TIMECUT_WAV");
        let cue_text = fixture("TREX_TIMECUT_CUES");
        let mp4 = fixture("TREX_TIMECUT_MP4");
        let mkv = fixture("TREX_TIMECUT_MKV");
        let logs_dir = std::env::var_os("TREX_TIMECUT_LOGS").expect("TREX_TIMECUT_LOGS names a folder of logs");

        let (silence, ms) = timed(|| silences(&wav).expect("the WAV reads"));
        println!("arm\tread audio silences\t{ms:.4}");
        let ((cue_times, _texts), ms) = timed(|| cues(&cue_text).expect("the cues read"));
        println!("arm\tread subtitle cues\t{ms:.4}");
        let (frames, ms) = timed(|| mp4_samples(&mp4, 0).expect("the MP4's first track reads"));
        println!("arm\tread mp4 frames\t{ms:.4}");
        let ((mkv_frames, mkv_errors), ms) = timed(|| matroska_frames(&mkv, 1).expect("the Matroska file reads"));
        println!("arm\tread matroska frames\t{ms:.4}");
        assert!(mkv_errors.is_empty(), "{mkv_errors:?}");
        println!("units\tsilences {}\tcues {}\tmp4 frames {}\tmatroska frames {}", silence.spans.len(), cue_times.spans.len(), frames.spans.len(), mkv_frames.spans.len());

        // Cues during silences, and frames during silences, in each form.
        for (name, a) in [("cues", &cue_times), ("frames", &frames)] {
            let grid = Grid::of(&[a.tick, silence.tick]).expect("a grid");
            let (on_grid, ms) = timed(|| during(&a.on(grid).expect("placed"), &silence.on(grid).expect("placed")));
            println!("arm\t{name} during silence, grid\t{ms:.4}");
            let (exact, ms) = timed(|| during(&a.exact(), &silence.exact()));
            println!("arm\t{name} during silence, cross\t{ms:.4}");
            assert_eq!(exact, on_grid, "the two exact forms match");
            let (nanos, ms) = timed(|| during(&a.rounded(NANOS_A_SECOND).expect("rounded"), &silence.rounded(NANOS_A_SECOND).expect("rounded")));
            println!("arm\t{name} during silence, nanoseconds\t{ms:.4}");
            let (flicks, ms) = timed(|| during(&a.rounded(FLICKS_A_SECOND).expect("rounded"), &silence.rounded(FLICKS_A_SECOND).expect("rounded")));
            println!("arm\t{name} during silence, flicks\t{ms:.4}");
            let (seconds, ms) = timed(|| during(&a.seconds(), &silence.seconds()));
            println!("arm\t{name} during silence, seconds\t{ms:.4}");
            let differ = |other: &Vec<(usize, usize)>| on_grid.iter().filter(|pair| other.binary_search(pair).is_err()).count() + other.iter().filter(|pair| on_grid.binary_search(pair).is_err()).count();
            println!("pairs\t{name} during silence\tgrid {}\tnanoseconds differ {}\tflicks differ {}\tseconds differ {}", on_grid.len(), differ(&nanos), differ(&flicks), differ(&seconds));
        }

        // The cues the made fixture placed inside its silences, as its truth
        // file lists them, are the cues found during silence.
        let truth = String::from_utf8(fixture("TREX_TIMECUT_TRUTH")).expect("the truth is text");
        let placed: Vec<usize> = truth.lines().skip(1).filter(|line| line.ends_with("\tsilent")).map(|line| line.split('\t').next().expect("a cue").parse::<usize>().expect("a cue index")).collect();
        let grid = Grid::of(&[cue_times.tick, silence.tick]).expect("a grid");
        let mut found: Vec<usize> = during(&cue_times.on(grid).expect("placed"), &silence.on(grid).expect("placed")).into_iter().map(|(cue, _run)| cue).collect();
        found.dedup();
        println!("truth\tcues in silence\tplaced {}\tfound {}", placed.len(), found.len());
        assert_eq!(found, placed, "the cues found during silence are the ones the fixture placed there");

        // The cues moved 1.3 seconds later, lined up again with the times the
        // audio is active: over 20 seconds in 10 ms steps, then 1 ms steps.
        let steps = i128::try_from(grid.steps()).expect("the grid's steps fit");
        let late: Vec<(i128, i128)> = cue_times.on(grid).expect("placed").into_iter().map(|(start, end)| (start + 13 * steps / 10, end + 13 * steps / 10)).collect();
        let end = late.iter().map(|&(_start, end)| end).max().expect("cues") + 10 * steps;
        let active = complement(&silence.on(grid).expect("placed"), 0, end);
        let ((coarse, _shared), ms) = timed(|| best_shift(&late, &active, -10 * steps, 10 * steps, steps / 100));
        println!("arm\tmeasured alignment over 20 s in 10 ms steps\t{ms:.4}");
        let ((fine, _shared), ms) = timed(|| best_shift(&late, &active, coarse - steps / 100, coarse + steps / 100, steps / 1000));
        println!("arm\tmeasured alignment refined in 1 ms steps\t{ms:.4}");
        println!("align\tcues moved 1300 ms later\tcoarse shift {} ms\tfine shift {} ms", coarse * 1000 / steps, fine * 1000 / steps);

        // A made pair of streams at the scale of an hour: a million frames at
        // 1/23809 against twenty thousand runs of up to half a second at
        // 1/44100.
        let frame_tick = Tick::new(1, 23_809).expect("a tick");
        let run_tick = Tick::new(1, 44_100).expect("a tick");
        let made_frames = spans_from(5, 1_000_000, frame_tick, 3600 * 23_809, 1000);
        let made_runs = spans_from(6, 20_000, run_tick, 3600 * 44_100, 22_050);
        let grid = Grid::of(&[frame_tick, run_tick]).expect("a grid");
        let (on_grid, ms) = timed(|| during(&made_frames.on(grid).expect("placed"), &made_runs.on(grid).expect("placed")));
        println!("arm\tan hour during, grid\t{ms:.4}");
        // The same grid in 64 bits, which every time of an hour fits.
        let narrow = |timed: &Timed| -> Vec<(i64, i64)> {
            timed.on(grid).expect("placed").into_iter().map(|(start, end)| (i64::try_from(start).expect("fits 64 bits"), i64::try_from(end).expect("fits 64 bits"))).collect()
        };
        let (on_narrow, ms) = timed(|| during(&narrow(&made_frames), &narrow(&made_runs)));
        println!("arm\tan hour during, grid in 64 bits\t{ms:.4}");
        assert_eq!(on_narrow, on_grid, "the grid in 64 bits is the grid");
        let (exact, ms) = timed(|| during(&made_frames.exact(), &made_runs.exact()));
        println!("arm\tan hour during, cross\t{ms:.4}");
        assert_eq!(exact, on_grid, "the two exact forms match");
        let (nanos, ms) = timed(|| during(&made_frames.rounded(NANOS_A_SECOND).expect("rounded"), &made_runs.rounded(NANOS_A_SECOND).expect("rounded")));
        println!("arm\tan hour during, nanoseconds\t{ms:.4}");
        let (seconds, ms) = timed(|| during(&made_frames.seconds(), &made_runs.seconds()));
        println!("arm\tan hour during, seconds\t{ms:.4}");
        let differ = |other: &Vec<(usize, usize)>| on_grid.iter().filter(|pair| other.binary_search(pair).is_err()).count() + other.iter().filter(|pair| on_grid.binary_search(pair).is_err()).count();
        println!("pairs\tan hour during\tgrid {}\tnanoseconds differ {}\tseconds differ {}", on_grid.len(), differ(&nanos), differ(&seconds));

        // Ends within a nanosecond of each other: a frame at 1/23809 ending
        // 1/(23809 * 44100) s from a run at 1/44100, which these two rates
        // give twice a second of time.
        let (mut near_frames, mut near_runs) = (Vec::new(), Vec::new());
        for k in 1..(3600 * 23_809i64) {
            let j = (k * 44_100 + 23_809 / 2) / 23_809;
            if (k * 44_100 - j * 23_809).abs() == 1 {
                near_frames.push(Span { start: k - 1, end: k });
                near_runs.push(Span { start: j - 44_100, end: j });
            }
        }
        let near_frames = Timed { tick: frame_tick, spans: near_frames };
        let near_runs = Timed { tick: run_tick, spans: near_runs };
        let near_grid = during(&near_frames.on(grid).expect("placed"), &near_runs.on(grid).expect("placed"));
        let near_nanos = during(&near_frames.rounded(NANOS_A_SECOND).expect("rounded"), &near_runs.rounded(NANOS_A_SECOND).expect("rounded"));
        let near_flicks = during(&near_frames.rounded(FLICKS_A_SECOND).expect("rounded"), &near_runs.rounded(FLICKS_A_SECOND).expect("rounded"));
        let near_seconds = during(&near_frames.seconds(), &near_runs.seconds());
        let near_differ = |other: &Vec<(usize, usize)>| near_grid.iter().filter(|pair| other.binary_search(pair).is_err()).count() + other.iter().filter(|pair| near_grid.binary_search(pair).is_err()).count();
        println!(
            "pairs\tends within a nanosecond\tnear ends {}\tgrid {}\tnanoseconds differ {}\tflicks differ {}\tseconds differ {}",
            near_frames.spans.len(),
            near_grid.len(),
            near_differ(&near_nanos),
            near_differ(&near_flicks),
            near_differ(&near_seconds)
        );

        // Log lines of one file within a second of the lines of the others.
        let mut logs: Vec<(std::path::PathBuf, Vec<u8>)> = Vec::new();
        for entry in std::fs::read_dir(&logs_dir).expect("the folder of logs reads") {
            let path = entry.expect("an entry of the folder").path();
            if path.extension().is_some_and(|ext| ext == "log") {
                let bytes = match std::fs::read(&path) {
                    Ok(bytes) => bytes,
                    Err(e) => panic!("{}: {e}", path.display()),
                };
                logs.push((path, bytes));
            }
        }
        logs.sort_by_key(|(_path, bytes)| std::cmp::Reverse(bytes.len()));
        let clock = Clock::fixed(0, 0);
        let (read, ms) = timed(|| logs.iter().map(|(_path, bytes)| stamps(bytes, clock).expect("the stamps read")).collect::<Vec<_>>());
        println!("arm\tread log stamps\t{ms:.4}");
        let log_bytes: usize = logs.iter().map(|(_path, bytes)| bytes.len()).sum();
        let log_lines: usize = read.iter().map(|one| one.timed.spans.len()).sum();
        let unread: usize = read.iter().map(|one| one.unread).sum();
        let zoneless: usize = read.iter().map(|one| one.zoneless).sum();
        let yearless: usize = read.iter().map(|one| one.yearless).sum();
        println!("units\tlogs {}\tbytes {log_bytes}\tstamped lines {log_lines}\tunread stamps {unread}\tstamps with no zone {zoneless}\twith no year {yearless}", logs.len());
        let first: Vec<i64> = read[0].timed.spans.iter().map(|span| span.start).collect();
        let rest: Vec<i64> = read[1..].iter().flat_map(|one| one.timed.spans.iter().map(|span| span.start)).collect();
        let second = NANOS_A_SECOND as i64;
        let nano_grid = Grid::of(&[Tick::NANOSECOND]).expect("a grid");
        let (on_grid, ms) = timed(|| {
            let a: Vec<i128> = first.iter().map(|&t| nano_grid.place(Tick::NANOSECOND, t).expect("placed")).collect();
            let b: Vec<i128> = rest.iter().map(|&t| nano_grid.place(Tick::NANOSECOND, t).expect("placed")).collect();
            within(&a, &b, i128::from(second))
        });
        println!("arm\tlog lines within a second, grid\t{ms:.4}");
        let (nanos, ms) = timed(|| within(&first, &rest, second));
        println!("arm\tlog lines within a second, nanoseconds\t{ms:.4}");
        let (seconds, ms) = timed(|| {
            let a: Vec<Seconds> = first.iter().map(|&t| Seconds(Tick::NANOSECOND.seconds(t))).collect();
            let b: Vec<Seconds> = rest.iter().map(|&t| Seconds(Tick::NANOSECOND.seconds(t))).collect();
            within(&a, &b, Seconds(1.0))
        });
        println!("arm\tlog lines within a second, seconds\t{ms:.4}");
        println!("pairs\tlog lines within a second\tgrid {on_grid:?}\tnanoseconds {nanos:?}\tseconds {seconds:?}");
        // Pairs in one whole second of the clock, as a join by one-second
        // buckets finds them: each is within a second, and the rest of the
        // pairs within a second are in two buckets.
        let mut buckets: std::collections::HashMap<i64, (u64, u64)> = std::collections::HashMap::new();
        for &t in &first {
            buckets.entry(t.div_euclid(second)).or_insert((0, 0)).0 += 1;
        }
        for &t in &rest {
            buckets.entry(t.div_euclid(second)).or_insert((0, 0)).1 += 1;
        }
        let bucketed: u64 = buckets.values().map(|&(a, b)| a * b).sum();
        println!("pairs\tlog lines in one bucket of a second\tbucketed {bucketed}\twithin a second {}\tmissed by the buckets {}", nanos.0, nanos.0 - bucketed);

        // A minute of the largest log, read through its time pyramid against
        // the stamps of every line.
        let (text, largest) = (&logs[0].1, &read[0]);
        let (pyramid, ms) = timed(|| time_pyramid(text.len(), &largest.lines, &largest.timed.spans));
        println!("arm\tlog time pyramid from its stamps\t{ms:.4}");
        let middle = largest.timed.spans[largest.timed.spans.len() / 2].start;
        let (from, to) = (middle, middle + 60 * second);
        let (through, ms) = timed(|| stamped_between(text, &pyramid, from, to, clock).expect("the window reads"));
        println!("arm\ta minute of the log, through the pyramid\t{ms:.4}");
        let (every, ms) = timed(|| {
            let all = stamps(text, clock).expect("the stamps read");
            all.lines.into_iter().zip(all.timed.spans).filter(|(_line, span)| (from..=to).contains(&span.start)).map(|(line, _span)| line).collect::<Vec<_>>()
        });
        println!("arm\ta minute of the log, every line\t{ms:.4}");
        assert_eq!(through, every, "the pyramid keeps every line of the window");
        let kept = pyramid.chunks_where(|range| range.meets(from, to)).len();
        println!("units\ta minute of the log\tlines {}\tchunks read {kept} of {}", every.len(), pyramid.chunks());
    }

    /// The silent runs [`silences`] reads from the WAV `TREX_TIMECUT_WAV`
    /// are the runs a reading of its samples by soundfile finds by the
    /// samples cut's stated rule, the file `TREX_TIMECUT_SILENCE_ORACLE`
    /// names: one row per run, its first frame and the frame past its last.
    #[test]
    #[ignore = "reads the WAV and the silence dump the TREX_TIMECUT_* variables name"]
    fn the_silences_match_the_oracle() {
        let read = silences(&fixture("TREX_TIMECUT_WAV")).expect("the WAV reads");
        let dump = String::from_utf8(fixture("TREX_TIMECUT_SILENCE_ORACLE")).expect("the dump is text");
        let want: Vec<Span> = dump
            .lines()
            .skip(1)
            .map(|line| {
                let (start, end) = line.split_once('\t').expect("two cells");
                Span { start: start.parse().expect("a frame"), end: end.parse().expect("a frame") }
            })
            .collect();
        println!("silence oracle\truns {}\tread {}", want.len(), read.spans.len());
        assert!(!want.is_empty());
        assert_eq!(read.spans, want);
    }

    /// Every stamp a reading by Python's datetime gives, the file
    /// `TREX_TIMECUT_LOG_ORACLE` names (one row per stamped line: the file,
    /// the line counted from one, the stamp in nanoseconds since the epoch,
    /// read at UTC), is the stamp [`stamps`] reads for that line. Lines this
    /// reader stamps that the dump does not are counted separately: the dump
    /// reads only one form of stamp.
    #[test]
    #[ignore = "reads the log stamp dump TREX_TIMECUT_LOG_ORACLE names and the logs it lists"]
    fn the_log_stamps_match_the_oracle() {
        let dump = String::from_utf8(fixture("TREX_TIMECUT_LOG_ORACLE")).expect("the dump is text");
        let mut want: std::collections::BTreeMap<String, std::collections::BTreeMap<usize, i64>> = std::collections::BTreeMap::new();
        for line in dump.lines().skip(1) {
            let cells: Vec<&str> = line.split('\t').collect();
            assert_eq!(cells.len(), 3, "a row of the dump: {line}");
            want.entry(cells[0].to_string()).or_default().insert(cells[1].parse().expect("a line"), cells[2].parse().expect("nanoseconds"));
        }
        let clock = Clock::fixed(0, 0);
        let (mut compared, mut differ, mut more) = (0usize, 0usize, 0usize);
        for (file, rows) in &want {
            let bytes = match std::fs::read(file) {
                Ok(bytes) => bytes,
                Err(e) => panic!("{file}: {e}"),
            };
            let read = stamps(&bytes, clock).expect("the stamps read");
            let index: std::collections::HashMap<usize, usize> = crate::records::lines(&bytes).iter().enumerate().map(|(k, &(start, _end))| (start, k + 1)).collect();
            let mut seen = std::collections::BTreeMap::new();
            for (&(start, _end), span) in read.lines.iter().zip(&read.timed.spans) {
                seen.insert(index[&start], span.start);
            }
            for (&line, &nanos) in rows {
                compared += 1;
                if seen.get(&line) != Some(&nanos) {
                    differ += 1;
                    println!("{file} line {line}: oracle {nanos}, read {:?}", seen.get(&line));
                }
            }
            more += seen.keys().filter(|line| !rows.contains_key(line)).count();
        }
        println!("log oracle\tcompared {compared}\tdiffer {differ}\tstamped here alone {more}");
        assert!(compared > 0);
        assert_eq!(differ, 0);
    }

    /// How the logs under the folder `TREX_TIMECUT_LOG_TREE` write their
    /// stamps: for each `.log` file, its lines, the lines with a stamp, the
    /// stamps that do not read as a dated instant, and those that write no
    /// zone or no year.
    #[test]
    #[ignore = "reads every log under the folder TREX_TIMECUT_LOG_TREE names"]
    fn how_logs_write_their_stamps() {
        let root = std::env::var_os("TREX_TIMECUT_LOG_TREE").expect("TREX_TIMECUT_LOG_TREE names a folder");
        let mut folders = vec![std::path::PathBuf::from(root)];
        let mut files = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("the folder reads") {
                let path = entry.expect("an entry of the folder").path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|ext| ext == "log") {
                    files.push(path);
                }
            }
        }
        files.sort();
        let clock = Clock::fixed(0, 0);
        for path in &files {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(e) => panic!("{}: {e}", path.display()),
            };
            let read = stamps(&bytes, clock).expect("the stamps read");
            println!(
                "log\t{}\tlines {}\tstamped {}\tunread {}\tno zone {}\tno year {}",
                path.display(),
                crate::records::lines(&bytes).len(),
                read.timed.spans.len(),
                read.unread,
                read.zoneless,
                read.yearless
            );
        }
        assert!(!files.is_empty(), "no log under the folder");
    }

    /// A way to make a join's keys: one form alone; cross multiplication
    /// alone, with no grid; or the ladder, the narrowest rung that can
    /// represent the join's times, chosen per join from the two streams'
    /// ranges.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Make {
        Alone(Form),
        Cross,
        Ladder,
    }

    const MAKES: [(Make, &str); 5] = [
        (Make::Alone(Form::Grid64), "64-bit grid alone"),
        (Make::Alone(Form::Grid128), "128-bit grid alone"),
        (Make::Alone(Form::Binary128), "binary128 keys alone"),
        (Make::Cross, "cross multiplication alone"),
        (Make::Ladder, "ladder, 64-bit grid then 128 then binary128"),
    ];

    /// A join's keys as one way makes them.
    enum Made {
        Keys(JoinKeys),
        Cross(Vec<(Exact, Exact)>, Vec<(Exact, Exact)>),
    }

    /// The keys `make` gives the join of `a` and `b`, each moved by its
    /// offset, or why it cannot represent the join's times.
    fn make_keys(make: Make, a: (&Timed, Exact), b: (&Timed, Exact)) -> Result<Made, String> {
        match make {
            Make::Ladder => Ok(Made::Keys(join_keys(a, b)?)),
            Make::Alone(Form::Grid64) => {
                let grid = grid_of(a, b)?;
                Ok(Made::Keys(JoinKeys::Grid64(a.0.placed64(grid, a.1)?, b.0.placed64(grid, b.1)?)))
            }
            Make::Alone(Form::Grid128) => {
                let grid = grid_of(a, b)?;
                Ok(Made::Keys(JoinKeys::Grid128(a.0.placed(grid, a.1)?, b.0.placed(grid, b.1)?)))
            }
            Make::Alone(Form::Binary128) => Ok(Made::Keys(JoinKeys::Binary128(a.0.fp128_keys(a.1)?, b.0.fp128_keys(b.1)?))),
            Make::Cross => {
                if a.1.ticks != 0 || b.1.ticks != 0 {
                    return Err("cross multiplication takes a tick in 32 bits, and a stream moved by an offset of another tick needs a wider one".to_string());
                }
                Ok(Made::Cross(a.0.exact(), b.0.exact()))
            }
        }
    }

    /// The pairs [`during`] finds over keys one way made, and the form
    /// they took.
    fn made_during(made: &Made) -> (Vec<(usize, usize)>, &'static str) {
        match made {
            Made::Keys(keys) => (keys.during(), match keys.form() {
                Form::Grid64 => "64-bit grid",
                Form::Grid128 => "128-bit grid",
                Form::Binary128 => "binary128",
            }),
            Made::Cross(a, b) => (during(a, b), "cross multiplication"),
        }
    }

    /// The spans of each block of a span index, and the measured costs of
    /// one join's two routes: the plane sweep, and the index of `b` made and
    /// asked. Each route's milliseconds print as `arm` rows.
    fn routes_over<K: Key>(join: &str, a: &[(K, K)], b: &[(K, K)], sweep: &[(usize, usize)]) -> (f64, f64, f64) {
        let (swept, sweep_ms) = timed(|| during(a, b));
        assert_eq!(swept, sweep, "{join}: the sweep finds the same pairs again");
        let (index, build_ms) = timed(|| SpanIndex::of(b, ROUTE_BLOCK));
        let (asked, query_ms) = timed(|| index.during(a, b));
        assert_eq!(asked, sweep, "{join}: the index finds what the sweep finds");
        println!("arm\t{join}, route sweep\t{sweep_ms:.4}");
        println!("arm\t{join}, route index made\t{build_ms:.4}");
        println!("arm\t{join}, route index asked\t{query_ms:.4}");
        (sweep_ms, build_ms, query_ms)
    }

    /// The number of spans per block of a span index, in the routes measured.
    const ROUTE_BLOCK: usize = 64;

    /// One join's routes as measured: its name, its spans asked and indexed,
    /// and the milliseconds of its sweep, its index made and asked.
    type Measured = (String, usize, usize, (f64, f64, f64));

    /// How many pairs one sorted list of pairs has that the other has not,
    /// both ways.
    fn pairs_differing(exact: &[(usize, usize)], other: &[(usize, usize)]) -> usize {
        exact.iter().filter(|pair| other.binary_search(pair).is_err()).count() + other.iter().filter(|pair| exact.binary_search(pair).is_err()).count()
    }

    /// The bits of a grid's steps a second and of the largest time of two
    /// streams placed on it.
    fn grid_bits(grid: Grid, a: (&Timed, Exact), b: (&Timed, Exact)) -> (u32, u32) {
        let largest = [a, b]
            .iter()
            .flat_map(|&(timed, offset)| timed.placed(grid, offset).expect("placed in 128 bits"))
            .flat_map(|(start, end)| [start.unsigned_abs(), end.unsigned_abs()])
            .max()
            .map_or(0, |widest| 128 - widest.leading_zeros());
        (128 - grid.steps().leading_zeros(), largest)
    }

    /// Each way of making keys over one join of `a` during `b`: its costs as
    /// `arm` rows and its pairs against the exact ones, a way that cannot
    /// represent the join's times saying why; then the join's two routes, the
    /// plane sweep and the index, over the hybrid's keys.
    fn forms_over(join: &str, a: (&Timed, Exact), b: (&Timed, Exact)) -> Measured {
        let grid = grid_of(a, b).expect("a grid in 128 bits");
        let (step_bits, time_bits) = grid_bits(grid, a, b);
        let exact = during(&a.0.placed(grid, a.1).expect("placed"), &b.0.placed(grid, b.1).expect("placed"));
        println!("grid\t{join}\tsteps a second {} ({step_bits} bits)\tlargest time {time_bits} bits\tunits {} and {}\texact pairs {}", grid.steps(), a.0.spans.len(), b.0.spans.len(), exact.len());
        for (make, label) in MAKES {
            let (made, make_ms) = timed(|| make_keys(make, a, b));
            match made {
                Ok(keys) => {
                    let ((pairs, took), join_ms) = timed(|| made_during(&keys));
                    println!("arm\t{join}, {label}, keys\t{make_ms:.4}");
                    println!("arm\t{join}, {label}, join\t{join_ms:.4}");
                    println!("forms\t{join}\t{label}\ttook {took}\tpairs {}\tdiffering from exact {}", pairs.len(), pairs_differing(&exact, &pairs));
                }
                Err(why) => println!("forms\t{join}\t{label}\tcannot represent the times here: {why}"),
            }
        }
        let costs = match join_keys(a, b).expect("the ladder's keys") {
            JoinKeys::Grid64(x, y) => routes_over(join, &x, &y, &exact),
            JoinKeys::Grid128(x, y) => routes_over(join, &x, &y, &exact),
            JoinKeys::Binary128(x, y) => routes_over(join, &x, &y, &exact),
        };
        println!("routes\t{join}\tunits {} during {}\tsweep {:.4} ms\tindex made {:.4} ms\tindex asked {:.4} ms", a.0.spans.len(), b.0.spans.len(), costs.0, costs.1, costs.2);
        (join.to_string(), a.0.spans.len(), b.0.spans.len(), costs)
    }

    /// The router's route for each measured join, from the costs per unit
    /// the joins measured (the median of each), against the route that
    /// measured faster: the first time, the index made then, and again,
    /// the index kept.
    fn routes_chosen(measured: &[Measured]) {
        let per: Vec<RouteCosts> = measured.iter().map(|(_join, asked, indexed, (sweep, made, ask))| RouteCosts::measured(*asked, *indexed, *sweep, *made, *ask)).collect();
        let median = |part: fn(&RouteCosts) -> f64| {
            let mut values: Vec<f64> = per.iter().map(part).collect();
            values.sort_by(f64::total_cmp);
            values[values.len() / 2]
        };
        let costs = RouteCosts { sweep_unit: median(|c| c.sweep_unit), index_span: median(|c| c.index_span), ask_span: median(|c| c.ask_span) };
        println!("router\tcosts\tsweep {:.2} ns a unit and log\tindex {:.2} ns a span made\t{:.2} ns a span asked", costs.sweep_unit, costs.index_span, costs.ask_span);
        let (mut right, mut cases) = (0usize, 0usize);
        for (join, asked, indexed, (sweep, made, ask)) in measured {
            for (kept, index_ms) in [(false, made + ask), (true, *ask)] {
                let chosen = costs.route(*asked, *indexed, kept);
                let faster = if index_ms < *sweep { Route::Index } else { Route::Sweep };
                cases += 1;
                right += usize::from(chosen == faster);
                println!("router\t{join}\tindex kept {kept}\tchosen {chosen:?}\tfaster {faster:?}\tsweep {sweep:.4} ms\tindex {index_ms:.4} ms");
            }
        }
        println!("router\tchose the faster route in {right} of {cases}");
    }

    /// Windows of a reach around points and the points they are joined to,
    /// in one form.
    enum Windowed {
        Narrow(Vec<(i64, i64)>, Vec<i64>),
        Wide(Vec<(i128, i128)>, Vec<i128>),
        Binary128(Vec<(u128, u128)>, Vec<u128>),
        Cross(Vec<(Exact, Exact)>, Vec<Exact>),
    }

    /// The windows `reach_ns` either side of each nanosecond point of `a`
    /// and the points of `b`, as `make` makes them, every key made from the
    /// exact time.
    fn windows_in(make: Make, a: &[i64], b: &[i64], reach_ns: i64) -> Result<(Windowed, &'static str), String> {
        let narrow = || -> Result<(Windowed, &'static str), String> {
            let windows = a.iter().map(|&t| Ok((t.checked_sub(reach_ns).ok_or("a window past 64 bits")?, t.checked_add(reach_ns).ok_or("a window past 64 bits")?))).collect::<Result<Vec<(i64, i64)>, String>>()?;
            Ok((Windowed::Narrow(windows, b.to_vec()), "64-bit grid"))
        };
        let wide = || -> Result<(Windowed, &'static str), String> {
            let windows = a.iter().map(|&t| (i128::from(t) - i128::from(reach_ns), i128::from(t) + i128::from(reach_ns))).collect();
            Ok((Windowed::Wide(windows, b.iter().map(|&t| i128::from(t)).collect()), "128-bit grid"))
        };
        let float = || -> Result<(Windowed, &'static str), String> {
            let nanos = u128::from(NANOS_A_SECOND);
            let windows = a.iter().map(|&t| Ok((fp128_key(i128::from(t) - i128::from(reach_ns), nanos)?, fp128_key(i128::from(t) + i128::from(reach_ns), nanos)?))).collect::<Result<Vec<(u128, u128)>, String>>()?;
            let points = b.iter().map(|&t| fp128_key(i128::from(t), nanos)).collect::<Result<Vec<u128>, String>>()?;
            Ok((Windowed::Binary128(windows, points), "binary128"))
        };
        match make {
            Make::Alone(Form::Grid64) => narrow(),
            Make::Alone(Form::Grid128) => wide(),
            Make::Alone(Form::Binary128) => float(),
            Make::Cross => {
                let windows = a.iter().map(|&t| (Exact { ticks: t - reach_ns, tick: Tick::NANOSECOND }, Exact { ticks: t + reach_ns, tick: Tick::NANOSECOND })).collect();
                Ok((Windowed::Cross(windows, b.iter().map(|&t| Exact { ticks: t, tick: Tick::NANOSECOND }).collect()), "cross multiplication"))
            }
            Make::Ladder => {
                let widest = a.iter().map(|&t| i128::from(t).abs() + i128::from(reach_ns)).chain(b.iter().map(|&t| i128::from(t).abs())).max().expect("points to join");
                if widest < i128::from(i64::MAX) {
                    narrow()
                } else if widest < i128::MAX / 2 {
                    wide()
                } else {
                    float()
                }
            }
        }
    }

    /// [`within_windows`] over windows and points of one form.
    fn within_keys(keys: &Windowed) -> (u64, u64) {
        match keys {
            Windowed::Narrow(windows, points) => within_windows(windows, points),
            Windowed::Wide(windows, points) => within_windows(windows, points),
            Windowed::Binary128(windows, points) => within_windows(windows, points),
            Windowed::Cross(windows, points) => within_windows(windows, points),
        }
    }

    /// Every timed stream of the media file `path` that its reader reads,
    /// in the order the file lists its tracks; and how many it refused.
    fn media_streams(path: &std::path::Path, format: &str) -> (Vec<Timed>, usize) {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => panic!("{}: {e}", path.display()),
        };
        let (mut streams, mut refused) = (Vec::new(), 0usize);
        if format == "mp4" {
            let tracks = crate::mp4::movie(&bytes).map_or(0, |movie| movie.tracks.len());
            for track in 0..tracks {
                match mp4_samples(&bytes, track) {
                    Ok(timed) if !timed.spans.is_empty() => streams.push(timed),
                    Ok(_empty) => {}
                    Err(why) => {
                        refused += 1;
                        println!("refused\t{} track {track}: {why}", path.display());
                    }
                }
            }
        } else {
            let numbers: Vec<u64> = crate::ebml::header(&bytes).and_then(|head| crate::ebml::segment(&bytes, head.end)).map_or(Vec::new(), |segment| segment.tracks.iter().map(|track| track.number).collect());
            for number in numbers {
                match matroska_frames(&bytes, number) {
                    Ok((timed, _errors)) if !timed.spans.is_empty() => streams.push(timed),
                    Ok(_empty) => {}
                    Err(why) => {
                        refused += 1;
                        println!("refused\t{} track {number}: {why}", path.display());
                    }
                }
            }
        }
        (streams, refused)
    }

    /// The media files whose time dumps are in the corpus: each file's path
    /// and the format its dump names.
    fn dumped_media() -> Vec<(std::path::PathBuf, String)> {
        let mut out = Vec::new();
        for source in ["file-type", "small"] {
            let dir = crate::oracle::corpus_dir().join("oracle").join("time").join(source);
            let entries = match std::fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(e) => panic!("{}: {e}; run `python tools/time_oracle.py`", dir.display()),
            };
            for entry in entries {
                let dump = entry.expect("a directory entry").path();
                let Some(stem) = dump.file_name().and_then(|name| name.to_str()).and_then(|name| name.strip_suffix(".dump")) else { continue };
                let head = std::fs::read_to_string(&dump).expect("the dump reads").lines().next().map_or(String::new(), str::to_string);
                let Some(format) = head.split('\t').find_map(|field| field.strip_prefix("format=")) else { continue };
                if matches!(format, "mp4" | "mkv" | "webm") && !head.contains("\terror=") {
                    out.push((crate::oracle::source_dir(source).join(stem.replace("__", "/")), format.to_string()));
                }
            }
        }
        let written = crate::oracle::corpus_dir().join("oracle").join("time-written");
        for (name, format) in [("timecut.mp4", "mp4"), ("timecut.mkv", "mkv"), ("timecut-delayed.mp4", "mp4")] {
            out.push((written.join(name), format.to_string()));
        }
        out.sort();
        out
    }

    /// The four key forms over each join the timing test reads, and over a
    /// dated join whose times pass 64 bits on its grid: the log lines of a
    /// Hadoop job during the silences of the audio placed at the job's first
    /// stamp. Over every pair of streams of every media file in the corpus,
    /// each form's pairs against the exact ones. Each form's costs print as
    /// `arm` rows for the rounds runner.
    #[test]
    #[ignore = "times the key forms over the files TREX_TIMECUT_* name and the corpus's time dumps"]
    fn the_key_forms_match_and_what_each_costs() {
        let wav = fixture("TREX_TIMECUT_WAV");
        let cue_text = fixture("TREX_TIMECUT_CUES");
        let mp4 = fixture("TREX_TIMECUT_MP4");
        let logs_dir = std::env::var_os("TREX_TIMECUT_LOGS").expect("TREX_TIMECUT_LOGS names a folder of logs");
        let silence = silences(&wav).expect("the WAV reads");
        let (cue_times, _texts) = cues(&cue_text).expect("the cues read");
        let frames = mp4_samples(&mp4, 0).expect("the MP4's first track reads");
        let zero = Exact::ZERO;
        let mut measured = vec![forms_over("cues during silence", (&cue_times, zero), (&silence, zero)), forms_over("frames during silence", (&frames, zero), (&silence, zero))];
        let made_frames = spans_from(5, 1_000_000, Tick::new(1, 23_809).expect("a tick"), 3600 * 23_809, 1000);
        let made_runs = spans_from(6, 20_000, Tick::new(1, 44_100).expect("a tick"), 3600 * 44_100, 22_050);
        measured.push(forms_over("an hour during", (&made_frames, zero), (&made_runs, zero)));
        measured.push(forms_over("silences of an hour during frames", (&made_runs, zero), (&made_frames, zero)));

        // The logs: one file's lines within a second of the others', and
        // every line during the silences moved to the job's first stamp.
        let mut logs: Vec<Vec<u8>> = Vec::new();
        for entry in std::fs::read_dir(&logs_dir).expect("the folder of logs reads") {
            let path = entry.expect("an entry of the folder").path();
            if path.extension().is_some_and(|ext| ext == "log") {
                match std::fs::read(&path) {
                    Ok(bytes) => logs.push(bytes),
                    Err(e) => panic!("{}: {e}", path.display()),
                }
            }
        }
        logs.sort_by_key(|bytes| std::cmp::Reverse(bytes.len()));
        let clock = Clock::fixed(0, 0);
        let read: Vec<Stamps> = logs.iter().map(|bytes| stamps(bytes, clock).expect("the stamps read")).collect();
        let first: Vec<i64> = read[0].timed.spans.iter().map(|span| span.start).collect();
        let rest: Vec<i64> = read[1..].iter().flat_map(|one| one.timed.spans.iter().map(|span| span.start)).collect();
        let second = NANOS_A_SECOND as i64;
        let exact = within(&first.iter().map(|&t| i128::from(t)).collect::<Vec<i128>>(), &rest.iter().map(|&t| i128::from(t)).collect::<Vec<i128>>(), i128::from(second));
        let widest = first.iter().chain(&rest).map(|t| t.unsigned_abs()).max().expect("a stamp");
        println!("grid\tlog lines within a second\tsteps a second 1000000000 (30 bits)\tlargest time {} bits\tunits {} and {}\texact pairs {}", 64 - widest.leading_zeros(), first.len(), rest.len(), exact.0);
        for (make, label) in MAKES {
            let (made, make_ms) = timed(|| windows_in(make, &first, &rest, second));
            match made {
                Ok((keys, took)) => {
                    let (found, join_ms) = timed(|| within_keys(&keys));
                    println!("arm\tlog lines within a second, {label}, keys\t{make_ms:.4}");
                    println!("arm\tlog lines within a second, {label}, join\t{join_ms:.4}");
                    println!("forms\tlog lines within a second\t{label}\ttook {took}\tpairs {}\tsame pairs as exact {}", found.0, found == exact);
                }
                Err(why) => println!("forms\tlog lines within a second\t{label}\tcannot represent the times here: {why}"),
            }
        }
        let start = read.iter().flat_map(|one| one.timed.spans.iter().map(|span| span.start)).min().expect("a stamp");
        let lines = Timed { tick: Tick::NANOSECOND, spans: read.iter().flat_map(|one| one.timed.spans.iter().copied()).collect() };
        measured.push(forms_over("log lines during the audio's silences, dated", (&lines, zero), (&silence, Exact::of(start, Tick::NANOSECOND))));
        routes_chosen(&measured);

        // Every pair of streams of each media file, and the made cues and
        // the made audio across their files.
        let mut totals: Vec<(usize, usize, usize, usize)> = vec![(0, 0, 0, 0); MAKES.len()];
        let (mut files, mut streams, mut joins, mut refused, mut exact_pairs, mut widest_steps) = (0usize, 0usize, 0usize, 0usize, 0usize, 0u32);
        let mut groups: Vec<(String, Vec<Timed>)> = Vec::new();
        for (path, format) in dumped_media() {
            let (found, no) = media_streams(&path, &format);
            refused += no;
            files += 1;
            groups.push((path.display().to_string(), found));
        }
        let written = crate::oracle::corpus_dir().join("oracle").join("time-written");
        let made_audio = silences(&std::fs::read(written.join("timecut.wav")).expect("the made WAV reads")).expect("the made WAV's silences read");
        let mut made = vec![made_audio];
        for name in ["timecut.vtt", "timecut.srt", "timecut-shifted.vtt"] {
            let text = std::fs::read(written.join(name)).expect("the made cues read");
            made.push(cues(&text).expect("the made cues read").0);
        }
        groups.push(("the made audio and cues".to_string(), made));
        for (name, group) in &groups {
            streams += group.len();
            for (i, a) in group.iter().enumerate() {
                for (j, b) in group.iter().enumerate() {
                    if i == j {
                        continue;
                    }
                    joins += 1;
                    let grid = grid_of((a, zero), (b, zero)).expect("a grid in 128 bits");
                    widest_steps = widest_steps.max(grid_bits(grid, (a, zero), (b, zero)).0);
                    let exact = during(&a.placed(grid, zero).expect("placed"), &b.placed(grid, zero).expect("placed"));
                    exact_pairs += exact.len();
                    for (k, (make, label)) in MAKES.iter().enumerate() {
                        match make_keys(*make, (a, zero), (b, zero)) {
                            Ok(keys) => {
                                let (pairs, took) = made_during(&keys);
                                let differing = pairs_differing(&exact, &pairs);
                                totals[k].0 += pairs.len();
                                totals[k].1 += differing;
                                if took != "64-bit grid" {
                                    totals[k].3 += 1;
                                }
                                if differing != 0 {
                                    println!("differing\t{name} streams {i} and {j}\t{label}\t{differing} pairs");
                                }
                            }
                            Err(why) => {
                                totals[k].2 += 1;
                                println!("cannot\t{name} streams {i} and {j}\t{label}\t{why}");
                            }
                        }
                    }
                }
            }
        }
        println!("corpus\tfiles {files}\tstreams {streams}\tstreams refused {refused}\tjoins {joins}\texact pairs {exact_pairs}\twidest grid {widest_steps} bits");
        for (k, (_make, label)) in MAKES.iter().enumerate() {
            let (pairs, differing, cannot, past) = totals[k];
            println!("corpus\t{label}\tpairs {pairs}\tdiffering from exact {differing}\tjoins whose times it cannot represent {cannot}\tjoins past 64 bits {past}");
        }
        assert!(streams >= 30, "{streams} streams read");
    }

    /// The made fixture `name` of the time oracle and its dump's lines.
    fn made(name: &str) -> (Vec<u8>, Vec<String>) {
        let dir = crate::oracle::corpus_dir().join("oracle").join("time-written");
        let read = |path: std::path::PathBuf| match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => panic!("{}: {e}; run `python tools/time_oracle.py`", path.display()),
        };
        let dump = String::from_utf8(read(dir.join(format!("{name}.dump")))).expect("a dump is text");
        (read(dir.join(name)), dump.lines().map(str::to_string).collect())
    }

    #[test]
    fn inputs_line_up_by_the_layered_rule() {
        let video = Timed { tick: Tick::new(1, 24_000).expect("a tick"), spans: vec![Span { start: 2002, end: 3003 }, Span { start: 3003, end: 4004 }] };
        let audio = Timed { tick: Tick::new(1, 44_100).expect("a tick"), spans: vec![Span { start: -1024, end: 0 }, Span { start: 0, end: 1024 }] };
        let file = [video, audio];
        // The container's zero is its earliest start, the audio's -1024/44100
        // s, so its shift is the opposite of that.
        let zero = earliest(&file).expect("a start");
        assert_eq!(zero, Exact::of(-1024, Tick::new(1, 44_100).expect("a tick")));
        let media = Input { dating: Dating::Undated, zero, offset: None };
        let dated = Input { dating: Dating::Dated, zero: Exact::ZERO, offset: None };
        let refused = line_up(media, dated).expect_err("no common clock");
        assert!(refused.contains("no common clock"), "{refused}");
        let placed = Input { offset: Some(Exact::of(1_445_175_094_696_000_000, Tick::NANOSECOND)), ..media };
        assert_eq!(line_up(placed, dated), Ok((Exact::of(1_445_175_094_696_000_000, Tick::NANOSECOND), Exact::ZERO)));
        // A cue file counts from the media's start: its zero is the clock's,
        // and its cues stay where they are written.
        let captions = Input { dating: Dating::Undated, zero: Exact::ZERO, offset: None };
        let (media_shift, cue_shift) = line_up(media, captions).expect("two undated inputs line up");
        assert_eq!(media_shift, Exact::of(1024, Tick::new(1, 44_100).expect("a tick")));
        assert_eq!(cue_shift, Exact::ZERO);
        // Moved by its shift, the file's earliest start is zero on the
        // shared line, its tracks keeping their positions relative to each
        // other.
        let grid = grid_of((&file[0], media_shift), (&file[1], media_shift)).expect("a grid");
        assert_eq!(file[1].placed(grid, media_shift).expect("placed")[0].0, 0);
        assert_eq!(file[0].placed(grid, media_shift).expect("placed")[0].0, grid.place(Tick::new(1, 24_000).expect("a tick"), 2002).expect("placed") + grid.place(Tick::new(1, 44_100).expect("a tick"), 1024).expect("placed"));
    }

    /// A log's stamps read in runs of lines are the ones read a line at a time,
    /// however long the runs: dated, zoned, yearless and undated ones, lines with
    /// none and empty ones, either line end, a last line with none. A refused
    /// stamp names its line, the first where there are two.
    #[test]
    fn stamps_read_in_runs_of_lines_are_the_ones_read_a_line_at_a_time() {
        fn by_line(text: &[u8], clock: Clock) -> Result<Stamps, String> {
            let mut read = Stamps::none();
            for (n, (from, to)) in crate::records::lines(text).into_iter().enumerate() {
                match line_stamp(&text[from..to], clock).map_err(|why| format!("line {}: {why}", n + 1))? {
                    LineStamp::At { at, zone, year } => {
                        read.timed.spans.push(Span { start: at, end: at });
                        read.lines.push((from, to));
                        read.zoneless += usize::from(!zone);
                        read.yearless += usize::from(!year);
                    }
                    LineStamp::Unread => read.unread += 1,
                    LineStamp::Absent => {}
                }
            }
            Ok(read)
        }
        let clock = Clock::fixed(0, 0);
        let mut log = String::from("no stamp here\n\n");
        for i in 0..400u32 {
            let (minute, second) = (i / 60, i % 60);
            match i % 7 {
                0 => log.push_str(&format!("2015-10-18 18:{minute:02}:{second:02},{i:03} INFO task {i}\r\n")),
                1 => log.push_str(&format!("[18:{minute:02}:{second:02}] a time with no date\n")),
                2 => log.push('\n'),
                3 => log.push_str("    a line of a trace\n"),
                4 => log.push_str(&format!("2015-10-18T18:{minute:02}:{second:02}+02:00 zoned {i}\n")),
                5 => log.push_str(&format!("Oct 18 18:{minute:02}:{second:02} host yearless {i}\n")),
                _ => log.push_str(&format!("{i} counts 2015-10-18 18:00:{second:02} INFO\n")),
            }
        }
        log.push_str("2015-10-18 19:00:00 a last line with no end");
        let whole = by_line(log.as_bytes(), clock).expect("every stamp reads");
        assert!(whole.lines.len() > 200 && whole.unread > 0 && whole.zoneless > 0 && whole.yearless > 0, "{whole:?}");
        let refused = format!("{log}\n9999-12-31 23:59:59 too far\nthen more\n9999-12-31 23:59:58 too far as well\n");
        assert!(by_line(refused.as_bytes(), clock).is_err(), "a stamp past 64 bits of nanoseconds is refused");
        let long = log.replace("a last line with no end", "INFO\n").repeat(40);
        for text in ["", "\n", "x", log.as_str(), refused.as_str(), long.as_str()] {
            let text = text.as_bytes();
            let want = by_line(text, clock);
            assert_eq!(stamps(text, clock), want, "{} bytes", text.len());
            for run in [1, 7, 64, 1000, text.len().max(1)] {
                assert_eq!(stamps_in_runs(text, clock, run), want, "{} bytes in runs of {run}", text.len());
            }
        }
    }

    #[test]
    fn a_zone_given_to_an_input_places_its_zoneless_stamps_as_the_zoned_ones() {
        // The made logs write the same instants with a zone of +02:00 and
        // with none; Python's datetime read the second at +02:00.
        let (zoned, zoned_dump) = made("timecut-zoned.log");
        let (zoneless, zoneless_dump) = made("timecut-zoneless.log");
        let in_utc = stamps(&zoned, Clock::fixed(0, 0)).expect("the zoned stamps read");
        let in_its_zone = stamps(&zoneless, Clock::fixed(0, 7200)).expect("the zoneless stamps read");
        let oracle = |dump: &[String]| -> Vec<i64> { dump.iter().filter_map(|line| line.strip_prefix("stamp\t")).map(|rest| rest.split('\t').nth(1).expect("a stamp").parse::<i64>().expect("nanoseconds")).collect() };
        let starts = |read: &Stamps| -> Vec<i64> { read.timed.spans.iter().map(|span| span.start).collect() };
        assert_eq!(starts(&in_utc), oracle(&zoned_dump));
        assert_eq!(starts(&in_its_zone), oracle(&zoneless_dump));
        assert_eq!(starts(&in_utc), starts(&in_its_zone), "one instant per line, whichever way it is written");
        assert_eq!((in_utc.zoneless, in_its_zone.zoneless), (0, 400));
    }

    /// `pattern` compiled with the streams `inputs` supplies as bytes under
    /// their names, as a caller with them in memory rather than in files
    /// compiles it.
    fn with_streams(pattern: &str, inputs: &[(&str, &[u8])]) -> crate::ast::Pattern {
        match crate::parser::parse_with_inputs(pattern, &crate::custom::ShapeSet::new(), inputs) {
            Ok(compiled) => compiled,
            Err(e) => panic!("{pattern}: {e:?}"),
        }
    }

    #[test]
    fn a_time_assertion_parses_with_its_relation_stream_and_reach() {
        let pattern = with_streams(r"~during(@audio: @super:silence) \W", &[("audio", b"RIFF")]);
        let text = format!("{pattern:?}");
        assert!(text.contains("During") && text.contains("\"audio\""), "{text}");
        let log: &[(&str, &[u8])] = &[("log", b"2026-09-15T08:00:00Z x\n")];
        assert!(crate::parser::parse_with_inputs(r"~before{<2s}(@log: \W) \W", &crate::custom::ShapeSet::new(), log).is_ok());
        let both = with_streams(r"!~within{500ms}(@log{offset=-2s,zone=+02:00}: \W) \W", log);
        let text = format!("{both:?}");
        assert!(text.contains("By(") && text.contains("Some(7200)"), "{text}");
        for (bad, says) in [
            (r"~around(@log: \W) \W", "no time relation"),
            (r"~within(@log: \W) \W", "needs its reach"),
            (r"~during{1s}(@log: \W) \W", "takes no reach"),
            (r"~during(log: \W) \W", "after `@`"),
            (r"~during(@: \W) \W", "needs a name"),
            (r"~during(@log{shift=2s}: \W) \W", "offset= and zone="),
            (r"~during(@log{offset=soon}: \W) \W", "neither a duration"),
            (r"~during(@log{zone=Mars}: \W) \W", "zone offset"),
            (r"~before{2 parsecs}(@log: \W) \W", "duration"),
            (r"~during(@no-such-stream.log: \W) \W", "cannot read the stream"),
        ] {
            let refused = crate::parser::parse_with_inputs(bad, &crate::custom::ShapeSet::new(), log).expect_err(bad);
            assert!(refused.msg.contains(says), "{bad}: {}", refused.msg);
        }
    }

    #[test]
    fn a_time_assertion_finds_the_caption_word_shown_over_the_documented_silence() {
        // The WAV the documentation shows: a tone to 0.5 s, silence to 1.1 s,
        // and the tone again to 1.6 s.
        let wav = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("documented").join("talk.wav")).expect("tests/documented holds talk.wav");
        let captions = "WEBVTT\n\n00:00:00.100 --> 00:00:00.400\nhello there\n\n00:00:00.600 --> 00:00:01.000\n[pause]\n\n00:00:01.200 --> 00:00:01.500\ngoodbye now\n";
        let found = |pattern: &str| -> Vec<&str> { crate::engine::scan(&with_streams(pattern, &[("talk.wav", wav.as_slice())]), captions.as_bytes()).iter().map(|span| &captions[span.range()]).collect() };
        assert_eq!(found(r"~during(@talk.wav: (@super:silence \{sample})+) \W"), ["pause"]);
        // The header is in no cue, so it has no time, and the negation is
        // true there as it is over the words said over the tone.
        assert_eq!(found(r"!~during(@talk.wav: (@super:silence \{sample})+) \W"), ["WEBVTT", "hello", "there", "goodbye", "now"]);
        // The cues on either side end and start about 100 ms from the
        // silence, and the pause is inside it.
        assert_eq!(found(r"~within{<50ms}(@talk.wav: (@super:silence \{sample})+) \W"), ["pause"]);
        assert_eq!(found(r"~within{150ms}(@talk.wav: (@super:silence \{sample})+) \W"), ["hello", "there", "pause", "goodbye", "now"]);
        assert_eq!(found(r"~overlaps(@talk.wav: (@super:silence \{sample})+) \W"), [] as [&str; 0]);
        // A WAV's units are the stretches its matches cover, so one silent
        // sample per match reads the silent run the whole-run form reads.
        assert_eq!(found(r"~during(@talk.wav: @super:silence \{sample}) \W"), ["pause"]);
        // Where units of one frame per match would differ: the pause contains
        // a silent frame, but no cue contains the whole silent stretch.
        assert_eq!(found(r"~contains(@talk.wav: @super:silence \{sample}) \W"), [] as [&str; 0]);
    }

    #[test]
    #[ignore = "lists where a WAV's joined units answer differently from one unit per match, over the documented WAV"]
    fn where_joined_units_answer_differently() {
        let wav = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("documented").join("talk.wav")).expect("tests/documented holds talk.wav");
        let captions = "WEBVTT\n\n00:00:00.100 --> 00:00:00.400\nhello there\n\n00:00:00.600 --> 00:00:01.000\n[pause]\n\n00:00:01.200 --> 00:00:01.500\ngoodbye now\n";
        let (cue_times, texts) = cues(captions.as_bytes()).expect("the cues read");
        let Units::Frames { data, frame_bytes, frames, tick: frame_tick } = Units::of(&wav, Clock::fixed(0, 0)).expect("the WAV reads") else { panic!("a WAV reads as frames") };
        let lens = crate::lens::parse("wav samples").expect("the samples lens");
        let reading = crate::lens::read(&wav, &lens).expect("the WAV through the samples lens");
        let grid = Grid::of(&[cue_times.tick, frame_tick, Tick::MILLISECOND]).expect("a grid");
        let reach = grid.place(Tick::MILLISECOND, 150).expect("a reach");
        let mut differ = Vec::new();
        for inner in [r"@super:silence \{sample}", r"(@super:silence \{sample})+", r"\{sample}{abs>60}"] {
            // One unit per match, the frames each match covers, as the samples
            // lens reads them, and the same units joined.
            let found = crate::engine::scan_reading(&crate::parse(inner).expect("parses"), &reading).expect("scans");
            let frame_units = Units::Frames { data, frame_bytes, frames, tick: frame_tick };
            let mut each: Vec<Span> = found
                .iter()
                .filter_map(|span| {
                    let (from, to) = reading.source_span(span.range().start, span.range().end);
                    frame_units.span_of(from, to)
                })
                .collect();
            each.sort_by_key(|span| (span.start, span.end));
            each.dedup();
            let place = |spans: Vec<Span>| Placed::of(Timed { tick: frame_tick, spans }.placed(grid, Exact::ZERO).expect("placed"));
            let (one_a_match, stretches) = (place(each.clone()), place(joined(each)));
            for (relation, written) in TIME_RELATIONS {
                let reach = matches!(relation, TimeRelation::Before | TimeRelation::After | TimeRelation::Within).then_some(reach);
                let words = |units: &Placed<i128>| -> Vec<&str> {
                    cue_times
                        .spans
                        .iter()
                        .zip(&texts)
                        .filter(|(span, _text)| units.any(relation, (grid.place(cue_times.tick, span.start).expect("placed"), grid.place(cue_times.tick, span.end).expect("placed")), reach, false))
                        .map(|(_span, &(from, to))| captions[from..to].trim())
                        .collect()
                };
                let (alone, together) = (words(&one_a_match), words(&stretches));
                if alone != together {
                    println!("joined\t{inner}\t{written}\tone unit per match {alone:?}\tjoined {together:?}");
                    differ.push((inner, written, alone, together));
                }
            }
        }
        // The two the documentation names: one silent sample per match is in
        // no cue's relation of `during`, and a cue contains such a frame where
        // it contains no stretch.
        assert!(differ.iter().any(|(inner, written, alone, together)| *inner == r"@super:silence \{sample}" && *written == "during" && alone.is_empty() && together == &["[pause]"]), "{differ:?}");
        assert!(differ.iter().any(|(inner, written, alone, together)| *inner == r"@super:silence \{sample}" && *written == "contains" && alone == &["[pause]"] && together.is_empty()), "{differ:?}");
        assert!(differ.iter().all(|(inner, ..)| *inner != r"(@super:silence \{sample})+"), "a whole-run match is one stretch already: {differ:?}");
    }

    #[test]
    fn a_wavs_matched_frames_join_where_they_meet_or_overlap() {
        let span = |start: i64, end: i64| Span { start, end };
        assert_eq!(joined(vec![span(0, 1), span(1, 2), span(2, 3), span(5, 6), span(6, 9), span(7, 8), span(12, 13)]), [span(0, 3), span(5, 9), span(12, 13)]);
        assert_eq!(joined(Vec::new()), [] as [Span; 0]);
    }

    #[test]
    fn a_pattern_keeps_its_stream_and_what_it_read_of_it_while_it_lives() {
        let db: &[u8] = b"2026-09-15 10:00:05 deadlock on orders\n";
        let app = "2026-09-15T08:00:01Z order 41\n2026-09-15T08:00:05Z order 42\n";
        let near = with_streams(r#"~within{1s}(@db{zone=+02:00}: "deadlock") "order" \N"#, &[("db", db)]);
        let crate::ast::Pattern::Concat(parts) = &near else { panic!("{near:?}") };
        let Some(crate::ast::Pattern::Assert(_inner, false, crate::ast::Look::Time(look))) = parts.first() else { panic!("{near:?}") };
        assert!(look.found.get().is_none(), "nothing read before a scan");
        let found: Vec<&str> = crate::engine::scan(&near, app.as_bytes()).iter().map(|span| &app[span.range()]).collect();
        assert_eq!(found, ["order 42"]);
        // The reading is the pattern's: a clone shares it, and it goes when
        // the last of them goes.
        let reading = std::sync::Arc::downgrade(&look.found);
        assert!(look.found.get().is_some());
        let clone = near.clone();
        drop(near);
        assert!(reading.upgrade().is_some());
        drop(clone);
        assert!(reading.upgrade().is_none());
    }

    #[test]
    fn a_stream_read_by_one_pattern_is_read_again_by_the_next_naming_the_same_bytes() {
        // The plain-slice cache's keep setting is the process's, and keeps as it
        // ships until the end of this test sets it off for a while: no other test
        // sets it, and the cache's own tests each make a cache of their own.
        let (zoned, _zoned_dump) = made("timecut-zoned.log");
        let (zoneless, _zoneless_dump) = made("timecut-zoneless.log");
        let local: &[(&str, &[u8])] = &[("local.log", zoneless.as_slice())];
        let written = r#"~equals(@local.log{zone=+02:00}: "step") "step""#;
        let lattice_of = |pattern: &crate::ast::Pattern| -> std::sync::Arc<crate::lattice::Lattice> {
            let crate::ast::Pattern::Concat(parts) = pattern else { panic!("{pattern:?}") };
            let Some(crate::ast::Pattern::Assert(_inner, false, crate::ast::Look::Time(look))) = parts.first() else { panic!("{pattern:?}") };
            match look.kept.get() {
                Some(Some(lattice)) => std::sync::Arc::clone(lattice),
                Some(None) | None => panic!("a scan found the lattice of the stream's bytes: {pattern:?}"),
            }
        };
        let first = with_streams(written, local);
        assert_eq!(crate::engine::scan(&first, &zoned).len(), 400);
        let keeps = lattice_of(&first).keeps();
        assert!(keeps.time_units && keeps.time_placing, "the units and their placing are kept: {keeps:?}");
        // A second pattern naming the same bytes reads the lattice the first
        // kept them in, and meets the same instants.
        let second = with_streams(written, local);
        assert_eq!(crate::engine::scan(&second, &zoned).len(), 400);
        assert!(std::sync::Arc::ptr_eq(&lattice_of(&first), &lattice_of(&second)));
        // The same bytes at another zone are another reading, read anew: at
        // UTC no instant meets.
        let at_utc = with_streams(r#"~equals(@local.log{zone=Z}: "step") "step""#, local);
        assert_eq!(crate::engine::scan(&at_utc, &zoned).len(), 0);
        assert!(!std::sync::Arc::ptr_eq(&lattice_of(&first), &lattice_of(&at_utc)));
        // With the cache off nothing is kept, and the instants are the same.
        crate::lattice::plain::set_keep(crate::lattice::plain::Keep::Off);
        let unkept = with_streams(written, local);
        assert_eq!(crate::engine::scan(&unkept, &zoned).len(), 400);
        crate::lattice::plain::set_keep(crate::lattice::plain::Keep::Second);
    }

    #[test]
    #[ignore = "reads the time oracle's 60 s WAV through the samples lens"]
    fn a_time_assertion_finds_the_caption_words_said_over_silence() {
        let (wav, _runs) = made("timecut.wav");
        let (vtt, dump) = made("timecut.vtt");
        // The cues the time oracle's tool placed inside silences, its own
        // answer: the cue lines of the dump whose kind is silent.
        let silent: Vec<(i64, i64)> = dump
            .iter()
            .filter_map(|line| line.strip_prefix("cue\t"))
            .filter(|rest| rest.ends_with("\tsilent"))
            .map(|rest| {
                let cells: Vec<&str> = rest.split('\t').collect();
                (cells[1].parse().expect("a start"), cells[2].parse().expect("an end"))
            })
            .collect();
        let (timed, texts) = cues(&vtt).expect("the cues read");
        let cue_of = |byte: usize| texts.iter().position(|&(from, to)| from <= byte && byte < to);
        let cues_hit = |pattern: &str| -> Vec<(i64, i64)> {
            let p = with_streams(pattern, &[("timecut.wav", wav.as_slice())]);
            let found = crate::engine::scan(&p, &vtt);
            let mut hit: Vec<(i64, i64)> = found.iter().filter_map(|span| cue_of(span.range().start)).map(|k| (timed.spans[k].start, timed.spans[k].end)).collect();
            hit.dedup();
            hit
        };
        // An assertion reads at its own position, the token after it, so it is
        // written before the word it asks about.
        let over_silence = cues_hit(r"~during(@timecut.wav: (@super:silence \{sample})+) \W");
        assert_eq!(over_silence, silent);
        let elsewhere = cues_hit(r"!~during(@timecut.wav: (@super:silence \{sample})+) \W");
        assert_eq!(elsewhere.len() + silent.len(), timed.spans.len(), "every other cue");
        assert!(elsewhere.iter().all(|cue| !silent.contains(cue)));
    }

    #[test]
    fn a_time_assertion_finds_the_caption_words_said_over_silence_sample_by_sample() {
        let (wav, _runs) = made("timecut.wav");
        let (vtt, dump) = made("timecut.vtt");
        // The time oracle tool's own answer, the cues it placed inside
        // silences, against one silent sample per match: the samples' frames
        // join into the silent runs, which the samples lens reads in
        // milliseconds where the whole-run form takes seconds.
        let silent: Vec<(i64, i64)> = dump
            .iter()
            .filter_map(|line| line.strip_prefix("cue\t"))
            .filter(|rest| rest.ends_with("\tsilent"))
            .map(|rest| {
                let cells: Vec<&str> = rest.split('\t').collect();
                (cells[1].parse().expect("a start"), cells[2].parse().expect("an end"))
            })
            .collect();
        let (timed, texts) = cues(&vtt).expect("the cues read");
        let pattern = with_streams(r"~during(@timecut.wav: @super:silence \{sample}) \W", &[("timecut.wav", wav.as_slice())]);
        let mut hit: Vec<(i64, i64)> = crate::engine::scan(&pattern, &vtt)
            .iter()
            .filter_map(|span| texts.iter().position(|&(from, to)| from <= span.range().start && span.range().start < to))
            .map(|k| (timed.spans[k].start, timed.spans[k].end))
            .collect();
        hit.dedup();
        assert_eq!(hit, silent);
    }

    #[test]
    fn a_time_assertion_joins_two_logs_on_their_instants_by_each_input_zone() {
        let (zoned, _zoned_dump) = made("timecut-zoned.log");
        let (zoneless, _zoneless_dump) = made("timecut-zoneless.log");
        // Read in its own zone, +02:00, every line of the zoneless log is at
        // the instant of the zoned line written beside it.
        let local: &[(&str, &[u8])] = &[("local.log", zoneless.as_slice())];
        let in_its_zone = crate::engine::scan(&with_streams(r#"~equals(@local.log{zone=+02:00}: "step") "step""#, local), &zoned);
        assert_eq!(in_its_zone.len(), 400);
        // Read at UTC it is two hours later, and no instant meets.
        let at_utc = crate::engine::scan(&with_streams(r#"~equals(@local.log{zone=Z}: "step") "step""#, local), &zoned);
        assert_eq!(at_utc.len(), 0);
    }

    #[test]
    fn a_dated_and_an_undated_input_meet_only_with_an_offset() {
        let (vtt, _dump) = made("timecut.vtt");
        let (log, _log_dump) = made("timecut-zoned.log");
        let both: &[(&str, &[u8])] = &[("job.log", log.as_slice()), ("talk.vtt", vtt.as_slice())];
        let refused = crate::engine::scan(&with_streams(r#"~within{1h}(@job.log: "step") \W"#, both), &vtt);
        assert_eq!(refused.len(), 0, "no common clock: refused, said on standard error");
        // Moved back by its first instant, 1,789,459,202,083 ms after the
        // epoch, the log starts at the cues' zero, within an hour of them.
        let placed = crate::engine::scan(&with_streams(r#"~within{1h}(@job.log{offset=-1789459202083ms}: "step") \W"#, both), &vtt);
        assert!(!placed.is_empty());
        // The other way round: the cues as the stream, their zero put at the
        // log's first instant, and the log scanned.
        let steps = crate::engine::scan(&with_streams(r#"~within{1h}(@talk.vtt{offset=2026-09-15T08:00:02.083Z}: \W) "step""#, both), &log);
        assert!(!steps.is_empty());
        // An instant does not place a log, whose stamps place it.
        let unplaced = crate::engine::scan(&with_streams(r#"~within{1h}(@job.log{offset=2026-09-15T08:00:02.083Z}: "step") "step""#, both), &log);
        assert_eq!(unplaced.len(), 0);
    }

    #[test]
    fn placed_units_answer_each_relation_as_a_check_of_every_unit_does() {
        let mut next = numbers(471, 1000);
        let mut span = || -> (i64, i64) {
            let start = next() as i64 - 500;
            // A quarter are points, as log entries are.
            let length = if next().is_multiple_of(4) { 0 } else { (next() % 60) as i64 };
            (start, start + length)
        };
        for _stream in 0..150 {
            // A count, and below a reach, drawn from a span's start.
            let units = span().0.rem_euclid(40) as usize;
            let spans: Vec<(i64, i64)> = (0..units).map(|_unit| span()).collect();
            let placed = Placed::of(spans.clone());
            for _asked in 0..40 {
                let a = span();
                let reaches = [None, Some(0), Some(span().0.rem_euclid(50))];
                for (relation, _written) in TIME_RELATIONS {
                    for reach in reaches {
                        for strict in [false, true] {
                            let every = spans.iter().any(|&b| relation.holds(a, b, reach, strict));
                            let found = placed.any(relation, (i128::from(a.0), i128::from(a.1)), reach.map(i128::from), strict);
                            assert_eq!(found, every, "{relation:?} from {a:?}, reach {reach:?}, strict {strict}, over {spans:?}");
                        }
                    }
                }
            }
        }
    }

    /// A WAV of `seconds` seconds at 8000 Hz, 8-bit mono: a 440 Hz tone with
    /// its middle half silent.
    fn half_silent_wav(seconds: usize) -> Vec<u8> {
        let rate = 8000usize;
        let frames = seconds * rate;
        let silent = frames / 4..3 * frames / 4;
        let tone = |k: usize| (128.0 + 90.0 * (std::f64::consts::TAU * 440.0 * k as f64 / rate as f64).sin()).round() as u8;
        let mut wav = Vec::with_capacity(44 + frames);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&((36 + frames) as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        // The fmt chunk: 16 bytes, PCM, one channel, the rate, as many bytes
        // a second, one byte a frame, eight bits a sample.
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&(rate as u32).to_le_bytes());
        wav.extend_from_slice(&(rate as u32).to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&8u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames as u32).to_le_bytes());
        wav.extend((0..frames).map(|k| if silent.contains(&k) { 128 } else { tone(k) }));
        wav
    }

    /// A repeated super-atom over a long silence reads in about the time the
    /// single one does: over a 4 s WAV whose middle half is silent,
    /// `(@super:silence \{sample})+` finds one run, starting where the single
    /// form's first unit starts, within a second.
    #[test]
    fn a_repeated_super_atom_reads_a_long_silence_in_about_the_time_one_does() {
        let wav = half_silent_wav(4);
        let lens = crate::lens::parse("wav samples").expect("the lens parses");
        let reading = crate::lens::read(&wav, &lens).expect("the WAV reads");
        let repeated = crate::parse(r"(@super:silence \{sample})+").expect("the repeated form parses");
        let single = crate::parse(r"@super:silence \{sample}").expect("the single form parses");
        let clock = std::time::Instant::now();
        let runs = crate::engine::scan_reading(&repeated, &reading).expect("the repeated form scans");
        let took = clock.elapsed();
        let units = crate::engine::scan_reading(&single, &reading).expect("the single form scans");
        assert_eq!(runs.len(), 1, "one run of silence");
        assert_eq!(runs[0].range().start, units[0].range().start, "the run starts at the first unit");
        assert!(took < std::time::Duration::from_secs(1), "the repeated form read in {took:?}");
    }

    #[test]
    #[ignore = "times a time assertion over made WAVs and a made pair of logs"]
    fn what_a_time_assertion_costs() {
        let ms = |since: std::time::Instant| since.elapsed().as_secs_f64() * 1000.0;
        // How the stream's reading grows with its length: one cue inside the
        // silence of WAVs of 2, 4 and 8 s, the silence matched whole, then
        // sample by sample.
        for seconds in [2usize, 4, 8] {
            let wav = half_silent_wav(seconds);
            let quarter = seconds * 250;
            let cue = |at: usize| format!("00:00:{:02}.{:03}", at / 1000, at % 1000);
            let captions = format!("WEBVTT\n\n{} --> {}\nquiet\n", cue(quarter + 100), cue(3 * quarter - 100));
            for inner in [r"(@super:silence \{sample})+", r"@super:silence \{sample}"] {
                let pattern = with_streams(&format!("~during(@audio.wav: {inner}) \\W"), &[("audio.wav", wav.as_slice())]);
                let first = std::time::Instant::now();
                let words = crate::engine::scan(&pattern, captions.as_bytes()).len();
                let read = ms(first);
                let again = std::time::Instant::now();
                assert_eq!(crate::engine::scan(&pattern, captions.as_bytes()).len(), words);
                println!("assertion\ta cue over a {seconds} s WAV's silence\t{inner}\tthe stream read and the scan\t{read:.1} ms\tthe scan, the reading kept\t{:.3} ms\twords\t{words}", ms(again));
            }
        }
        // A day's log of a line a second, joined to an event every ten
        // seconds in another.
        let stamp = |second: usize| format!("2026-09-15T{:02}:{:02}:{:02}Z", second / 3600, second / 60 % 60, second % 60);
        let steps: String = (0..50_000).map(|second| format!("{} step {second}\n", stamp(second))).collect();
        let events: String = (0..5_000).map(|tenth| format!("{} event {tenth}\n", stamp(tenth * 10))).collect();
        let near = with_streams(r#"~within{1s}(@events.log: "event") "step""#, &[("events.log", events.as_bytes())]);
        let first = std::time::Instant::now();
        let lines = crate::engine::scan(&near, steps.as_bytes()).len();
        let read = ms(first);
        let again = std::time::Instant::now();
        assert_eq!(crate::engine::scan(&near, steps.as_bytes()).len(), lines);
        let kept = ms(again);
        // Each tenth second's line and the lines on either side of it.
        assert_eq!(lines, 15_000 - 1);
        println!("assertion\t50,000 log lines within a second of 5,000 events\tthe stream read and the scan\t{read:.1} ms\tthe scan, the reading kept\t{kept:.1} ms\t{:.3} us a line", kept * 1000.0 / 50_000.0);
        // The same question asked one unit at a time of every event, as a
        // check of every pair asks it, over the first thousand lines.
        let read_events = stamps(events.as_bytes(), Clock::fixed(0, 0)).expect("the events read");
        let read_steps = stamps(steps.as_bytes(), Clock::fixed(0, 0)).expect("the steps read");
        let stream = std::sync::Arc::new(TimeStream { name: "events.log".to_string(), bytes: events.into_bytes(), offset: None, tz_offset: None });
        let look = TimeLook::new(TimeRelation::Within, stream, Some(Exact::of(1, Tick { num: 1, den: 1 })), false);
        let every = std::time::Instant::now();
        let mut held = 0usize;
        for span in &read_steps.timed.spans[..1000] {
            let unit = Timed { tick: read_steps.timed.tick, spans: vec![*span] };
            if related(&look, (&unit, Exact::ZERO), (&read_events.timed, Exact::ZERO)).expect("related") {
                held += 1;
            }
        }
        let pairwise = ms(every);
        assert_eq!(held, 300);
        // Milliseconds for a thousand lines are microseconds a line.
        println!("assertion\tthe same, every event checked for each line\tfirst 1,000 lines\t{pairwise:.1} ms\t{pairwise:.3} us a line");
    }

    #[test]
    fn an_offset_is_a_duration_or_an_instant() {
        assert_eq!(offset("1300ms"), Ok(Offset::By(Exact::of(1300, Tick::MILLISECOND))));
        assert_eq!(offset("+2s"), Ok(Offset::By(Exact::of(2, Tick { num: 1, den: 1 }))));
        assert_eq!(offset("-2s"), Ok(Offset::By(Exact::of(-2, Tick { num: 1, den: 1 }))));
        assert_eq!(offset("2026-09-15T08:00:02.083Z"), Ok(Offset::At(Exact::of(1_789_459_202_083_000_000, Tick::NANOSECOND))));
        let refused = offset("soon").expect_err("neither");
        assert!(refused.contains("neither a duration") && refused.contains("nor an instant"), "{refused}");
    }

    #[test]
    fn a_measured_offset_finds_the_cues_moved_later_and_the_delayed_audio_starts_late() {
        let (wav, _runs) = made("timecut.wav");
        let (shifted, _shifted_dump) = made("timecut-shifted.vtt");
        let silence = silences(&wav).expect("the made WAV reads");
        let (cue_times, _texts) = cues(&shifted).expect("the moved cues read");
        let offset = measured_offset(&cue_times, &silence, Exact::of(-5000, Tick::MILLISECOND), Exact::of(5000, Tick::MILLISECOND), Exact::of(10, Tick::MILLISECOND)).expect("an offset");
        // The tool moved the cues 1,300 ms later; the offset lines them up
        // again within its 10 ms step.
        assert!(Exact::of(-1310, Tick::MILLISECOND) <= offset && offset <= Exact::of(-1290, Tick::MILLISECOND), "{offset:?}");
        // The audio of the delayed file starts where ffmpeg plays it, its
        // empty edit applied: 21,026 ticks of 1/44100 s, 0.5 s less the
        // encoder's 1,024 samples of priming.
        let (delayed, dump) = made("timecut-delayed.mp4");
        let first = dump.iter().find(|line| line.starts_with("packet\t1\t0\t")).expect("a played audio packet");
        let expected: i64 = first.split('\t').nth(3).expect("a pts").parse().expect("a number");
        let audio = mp4_samples(&delayed, 1).expect("the delayed audio reads");
        assert_eq!(audio.range().earliest, expected);
    }

    /// A log's stamps are read in runs where reading them whole is modelled to take
    /// as long as one run and the pool's start or longer: a text of one run never,
    /// 256 KiB of lines of 112 bytes not, the same in lines of 44 bytes, and every
    /// text whose bytes alone are modelled to take that long.
    #[test]
    fn stamps_are_read_in_runs_where_reading_them_whole_is_modelled_to_take_longer() {
        let lines = |width: usize, bytes: usize| -> Vec<u8> {
            let mut line = vec![b'a'; width - 1];
            line.push(b'\n');
            line.iter().copied().cycle().take(bytes).collect()
        };
        assert!(!stamps_read_in_runs(&lines(10, crate::record_orbit::RUN_BYTES)), "one run");
        assert!(!stamps_read_in_runs(&lines(112, 1 << 18)), "256 KiB of lines of 112 bytes");
        assert!(stamps_read_in_runs(&lines(44, 1 << 18)), "256 KiB of lines of 44 bytes");
        let past = (STAMPS_IN_RUNS_FROM_NS * 10 / STAMPS_TENTHS_NS_A_BYTE) as usize + 1;
        assert!(stamps_read_in_runs(&vec![b'a'; past]), "{past} bytes with no line end");
    }

    /// The stamps of the heads [`crate::record_orbit::timing_heads`] gives, read on
    /// the calling thread as one run and in runs of 64 KiB across the cores with
    /// the pool up, and the count of its lines that decides between the two, each
    /// the median of five readings, and the first head longer than two runs read
    /// once in runs as the pool starts, printed as `arm<TAB>label<TAB>ms` for the
    /// rounds runner: what the reading costs a byte, beside what starting the pool
    /// costs.
    #[test]
    #[ignore = "a timing round over the files TREX_STAMP_FILES lists"]
    fn where_the_stamps_reading_spends_its_time() {
        let heads = crate::record_orbit::timing_heads();
        let clock = Clock::fixed(0, 0);
        let read = |text: &[u8], run: usize| stamps_in_runs(text, clock, run).expect("the stamps read");
        match heads.iter().find(|(_, text)| text.len() > 2 << 16) {
            Some((name, text)) => {
                std::hint::black_box(read(text, text.len()));
                let (stamps, ms) = timed(|| read(text, 1 << 16));
                std::hint::black_box(stamps);
                println!("arm\tstamps in runs starting the pool {name} {}\t{ms:.4}", text.len());
            }
            None => {
                flynnel::sched::arena::global_local_arena();
            }
        }
        let median = |run: &dyn Fn() -> Stamps| {
            let mut times = [0.0f64; 5];
            for time in &mut times {
                let (stamps, ms) = timed(run);
                std::hint::black_box(stamps);
                *time = ms;
            }
            times.sort_by(f64::total_cmp);
            times[2]
        };
        for (name, text) in &heads {
            let whole = median(&|| read(text, text.len().max(1)));
            let runs = median(&|| read(text, 1 << 16));
            let mut counts = [0.0f64; 5];
            for time in &mut counts {
                let (lines, ms) = timed(|| crate::byte_simd::count_byte(text, b'\n'));
                std::hint::black_box(lines);
                *time = ms;
            }
            counts.sort_by(f64::total_cmp);
            println!("arm\tstamps whole {name} {}\t{whole:.4}", text.len());
            println!("arm\tstamps in runs {name} {}\t{runs:.4}", text.len());
            println!("arm\tlines counted {name} {}\t{:.4}", text.len(), counts[2]);
        }
    }
}
