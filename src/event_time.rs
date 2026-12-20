//! Flow over an event's time: the stamped lines of a log read in the order the
//! file writes them, each stamp the instant [`crate::timeline::stamps`] reads,
//! in nanoseconds since the epoch.
//!
//! [`EventTime`] reads a run of stamps: how many, the first and the last, the
//! earliest and the latest, and each step from one stamp to the next: the
//! steps to the same time, the steps forward with the exact sum and sum of
//! squares of their gaps and the longest of them, and the steps back with the
//! largest. Two runs combine by counting the step from the first run's last
//! stamp to the second's first, so a run cut anywhere and combined again gives
//! the same reading as the whole run. It is an [`AxisProfile`]: a token reads
//! the stamps of the lines that start in its bytes, so a run of tokens,
//! supertokens or bytes reads the stamps of the lines that start in it.
//! From a reading come the stamps a second over the time from the earliest
//! stamp to the latest, the forward gaps' mean and their coefficient of
//! variation (a beat near 0, random near 1, bursts above 1), and the stamps
//! that step back, where writers interleave or a clock was set back.
//!
//! [`EventTimes`] keeps where each stamped line starts and its instant, and a
//! pyramid of each 2 KB chunk's [`EventTime`] over the stamps of the lines
//! that start in it, so a span of bytes reads in a few joins.

use std::cmp::Ordering;

use crate::lattice::{CHUNK, Pyramid};
use crate::profile::{AxisCtx, AxisProfile};
use crate::token::Token;
use crate::typed::Clock;

/// A run of stamps read in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventTime {
    /// The stamps in the run.
    pub stamps: u64,
    /// The run's first stamp, in nanoseconds since the epoch.
    pub first: i64,
    /// The run's last stamp.
    pub last: i64,
    /// The run's earliest stamp.
    pub earliest: i64,
    /// The run's latest stamp.
    pub latest: i64,
    /// The steps from one stamp to the next that go to the same time.
    pub same_time: u64,
    /// The steps forward.
    pub forward: u64,
    /// The steps back: a stamp earlier than the one before it.
    pub back: u64,
    /// The forward steps' gaps summed, in nanoseconds.
    pub forward_sum: u128,
    /// The forward steps' gaps squared and summed.
    pub forward_squares: u128,
    /// The longest forward gap in nanoseconds, and the number of the stamp it
    /// ends at, counting the run's first stamp as 0; the first such stamp
    /// where two gaps are as long, and (0, 0) where no step goes forward.
    pub longest_gap: (u64, u64),
    /// The largest step back in nanoseconds, and the number of the stamp the
    /// step goes back to; the first such stamp where two steps are as large,
    /// and (0, 0) where no step goes back.
    pub largest_back: (u64, u64),
}

impl EventTime {
    /// No stamps: the identity of [`AxisProfile::combine`].
    pub const EMPTY: EventTime = EventTime {
        stamps: 0,
        first: 0,
        last: 0,
        earliest: i64::MAX,
        latest: i64::MIN,
        same_time: 0,
        forward: 0,
        back: 0,
        forward_sum: 0,
        forward_squares: 0,
        longest_gap: (0, 0),
        largest_back: (0, 0),
    };

    /// One stamp at `at`.
    #[must_use]
    pub fn of(at: i64) -> EventTime {
        EventTime { stamps: 1, first: at, last: at, earliest: at, latest: at, ..EventTime::EMPTY }
    }

    /// The reading of `instants` in order.
    #[must_use]
    pub fn of_instants(instants: &[i64]) -> EventTime {
        instants.iter().fold(EventTime::EMPTY, |run, &at| run.combine(&EventTime::of(at)))
    }

    /// The forward gaps' mean in nanoseconds; none where no step goes
    /// forward.
    #[must_use]
    pub fn mean_gap(&self) -> Option<f64> {
        (self.forward > 0).then(|| self.forward_sum as f64 / self.forward as f64)
    }

    /// The forward gaps' coefficient of variation, their standard deviation
    /// over their mean, from the exact sums: near 0 for a beat, near 1 for
    /// gaps at random, above 1 for bursts; none where no step goes forward or
    /// every forward gap is zero long.
    #[must_use]
    pub fn gap_variation(&self) -> Option<f64> {
        if self.forward == 0 || self.forward_sum == 0 {
            return None;
        }
        let (n, sum, squares) = (self.forward as f64, self.forward_sum as f64, self.forward_squares as f64);
        Some((n * squares / (sum * sum) - 1.0).max(0.0).sqrt())
    }

    /// The time from the earliest stamp to the latest, in seconds; none for a
    /// run of no stamps.
    #[must_use]
    pub fn span_seconds(&self) -> Option<f64> {
        (self.stamps > 0).then(|| (i128::from(self.latest) - i128::from(self.earliest)) as f64 / 1e9)
    }

    /// The stamps a second over the time from the earliest to the latest;
    /// none where that time is zero.
    #[must_use]
    pub fn per_second(&self) -> Option<f64> {
        self.span_seconds().filter(|&s| s > 0.0).map(|s| self.stamps as f64 / s)
    }
}

impl AxisProfile for EventTime {
    fn identity() -> Self {
        EventTime::EMPTY
    }

    /// `self` then `later`: the step from `self`'s last stamp to `later`'s
    /// first is counted with the steps inside each, and `later`'s stamps are
    /// numbered after `self`'s.
    fn combine(&self, later: &Self) -> Self {
        if self.stamps == 0 {
            return *later;
        }
        if later.stamps == 0 {
            return *self;
        }
        let mut out = EventTime {
            stamps: self.stamps + later.stamps,
            first: self.first,
            last: later.last,
            earliest: self.earliest.min(later.earliest),
            latest: self.latest.max(later.latest),
            same_time: self.same_time + later.same_time,
            forward: self.forward + later.forward,
            back: self.back + later.back,
            forward_sum: self.forward_sum + later.forward_sum,
            forward_squares: self.forward_squares + later.forward_squares,
            longest_gap: self.longest_gap,
            largest_back: self.largest_back,
        };
        // The steps in the order of the stamps they reach: `self`'s own, the
        // join, then `later`'s own, each taking the place only where it is
        // larger, so the first of equal steps is the one kept.
        let join = i128::from(later.first) - i128::from(self.last);
        let at = self.stamps;
        match join.cmp(&0) {
            Ordering::Equal => out.same_time += 1,
            Ordering::Greater => {
                let gap = u64::try_from(join).expect("a step between two 64-bit instants fits 64 bits");
                out.forward += 1;
                out.forward_sum += u128::from(gap);
                out.forward_squares += u128::from(gap) * u128::from(gap);
                if gap > out.longest_gap.0 {
                    out.longest_gap = (gap, at);
                }
            }
            Ordering::Less => {
                let gap = u64::try_from(-join).expect("a step between two 64-bit instants fits 64 bits");
                out.back += 1;
                if gap > out.largest_back.0 {
                    out.largest_back = (gap, at);
                }
            }
        }
        if later.longest_gap.0 > out.longest_gap.0 {
            out.longest_gap = (later.longest_gap.0, later.longest_gap.1 + at);
        }
        if later.largest_back.0 > out.largest_back.0 {
            out.largest_back = (later.largest_back.0, later.largest_back.1 + at);
        }
        out
    }

    /// The stamps of the lines that start in the token's bytes, from the event
    /// times in `ctx`; a token read with none holds no stamps.
    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        ctx.clock.map_or(EventTime::EMPTY, |times| times.span(tok.start(), tok.end()))
    }
}

/// A log's stamps: where each stamped line starts and its instant, read with
/// one clock, and the pyramid of each whole chunk's reading.
#[derive(Clone, Debug)]
pub struct EventTimes {
    /// The clock the stamps were read with: a stamp with no zone is read in
    /// its zone offset, and one with no year in the year of its instant.
    pub clock: Clock,
    /// The byte each stamped line starts at, in order.
    pub starts: Vec<usize>,
    /// Each stamped line's instant in nanoseconds since the epoch.
    pub instants: Vec<i64>,
    /// How many lines have a timestamp with no full date, such as a time of
    /// day alone, and so no instant.
    pub undated: usize,
    pyramid: Pyramid<EventTime>,
}

impl EventTimes {
    /// The stamps of the log `text`, read with `clock`.
    ///
    /// # Errors
    ///
    /// What [`crate::timeline::stamps`] refuses: a timestamp so far from the
    /// epoch that its nanoseconds do not fit in 64 bits.
    pub fn read(text: &[u8], clock: Clock) -> Result<EventTimes, String> {
        let read = crate::timeline::stamps(text, clock)?;
        let starts: Vec<usize> = read.lines.iter().map(|&(from, _to)| from).collect();
        let instants: Vec<i64> = read.timed.spans.iter().map(|span| span.start).collect();
        let mut per_chunk = vec![EventTime::EMPTY; text.len() / CHUNK];
        for (&from, &at) in starts.iter().zip(&instants) {
            if let Some(chunk) = per_chunk.get_mut(from / CHUNK) {
                *chunk = chunk.combine(&EventTime::of(at));
            }
        }
        Ok(EventTimes { clock, starts, instants, undated: read.unread, pyramid: Pyramid::over(per_chunk) })
    }

    /// The reading of the stamps of the lines that start in the bytes
    /// `start..end`: the whole chunks inside the span from the pyramid, and
    /// the stamps at its two ends one by one.
    #[must_use]
    pub fn span(&self, start: usize, end: usize) -> EventTime {
        let direct = |from: usize, to: usize| -> EventTime {
            let first = self.starts.partition_point(|&s| s < from);
            let last = self.starts.partition_point(|&s| s < to).max(first);
            EventTime::of_instants(&self.instants[first..last])
        };
        let (lo, hi) = (start.div_ceil(CHUNK), (end / CHUNK).min(self.pyramid.chunks()));
        if lo >= hi {
            return direct(start, end);
        }
        direct(start, lo * CHUNK).combine(&self.pyramid.run(lo, hi)).combine(&direct(hi * CHUNK, end))
    }

    /// The reading of every stamp of the log.
    #[must_use]
    pub fn whole(&self) -> EventTime {
        EventTime::of_instants(&self.instants)
    }

    /// How many bytes the reading takes: two words for each timestamp, and
    /// the pyramid.
    #[must_use]
    pub fn size(&self) -> usize {
        self.starts.capacity() * std::mem::size_of::<usize>() + self.instants.capacity() * std::mem::size_of::<i64>() + self.pyramid.size()
    }
}

/// The event times of `input`, handed back to keep as long as the caller
/// likes. Through an [`Input`](crate::lattice::Input) it is the reading the
/// input's lattice keeps, made on the first ask, where it was read with the
/// clock a call reads now; over bytes, or under another clock, it is made for
/// this call.
///
/// # Errors
///
/// What [`EventTimes::read`] refuses.
pub fn read_in(input: &(impl crate::lattice::AsInput + ?Sized)) -> Result<std::sync::Arc<EventTimes>, String> {
    use crate::lattice::input::sealed::{Given, Token as Asked};
    let clock = Clock::current();
    match crate::lattice::AsInput::given(input, Asked(())) {
        Given::Bytes(bytes) => EventTimes::read(bytes, clock).map(std::sync::Arc::new),
        Given::Input(input) => input.read().event_times(clock),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Instants with steps forward, to the same time and back.
    fn instants() -> Vec<i64> {
        let mut state = 11u64;
        let mut at = 1_700_000_000_000_000_000i64;
        (0..300)
            .map(|i| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let step = match (state >> 60) % 8 {
                    0 => 0,
                    1 => -((state >> 40) as i64 % 5_000_000),
                    _ => (state >> 33) as i64 % 900_000_000,
                };
                at += if i % 50 == 49 { 30_000_000_000 } else { step };
                at
            })
            .collect()
    }

    #[test]
    fn a_run_cut_at_every_stamp_joins_as_the_whole() {
        let at = instants();
        let whole = EventTime::of_instants(&at);
        assert!(whole.back > 0 && whole.same_time > 0 && whole.forward > 0, "{whole:?}");
        for cut in 0..=at.len() {
            assert_eq!(EventTime::of_instants(&at[..cut]).combine(&EventTime::of_instants(&at[cut..])), whole, "cut at {cut}");
        }
        assert_eq!(EventTime::identity().combine(&whole), whole);
        assert_eq!(whole.combine(&EventTime::identity()), whole);
        for (a, b) in [(3, 9), (49, 50), (100, 299)] {
            let (x, y, z) = (EventTime::of_instants(&at[..a]), EventTime::of_instants(&at[a..b]), EventTime::of_instants(&at[b..]));
            assert_eq!(x.combine(&y).combine(&z), x.combine(&y.combine(&z)), "cuts at {a} and {b}");
        }
    }

    #[test]
    fn the_readings_count_the_steps_and_the_longest() {
        let s = 1_000_000_000i64;
        let run = EventTime::of_instants(&[10 * s, 11 * s, 11 * s, 14 * s, 12 * s, 13 * s]);
        assert_eq!((run.stamps, run.same_time, run.forward, run.back), (6, 1, 3, 1));
        assert_eq!(run.longest_gap, (3 * s as u64, 3), "the 3 s gap reaches the fourth stamp");
        assert_eq!(run.largest_back, (2 * s as u64, 4), "the step back reaches the fifth");
        assert_eq!((run.earliest, run.latest), (10 * s, 14 * s));
        assert_eq!(run.mean_gap(), Some(5e9 / 3.0));
        assert_eq!(run.per_second(), Some(1.5));
        let beat = EventTime::of_instants(&[0, s, 2 * s, 3 * s]);
        assert_eq!(beat.gap_variation(), Some(0.0), "a beat varies by nothing");
        assert_eq!(EventTime::EMPTY.mean_gap(), None);
        assert_eq!(EventTime::of(5).per_second(), None);
    }

    /// A log of stamped lines, a few unstamped, its stamps out of order in
    /// places.
    fn log() -> Vec<u8> {
        let mut text = String::new();
        for (i, &at) in instants().iter().cycle().take(1500).enumerate() {
            let seconds = (at / 1_000_000_000).rem_euclid(86_400);
            let millis = (at / 1_000_000).rem_euclid(1000);
            text.push_str(&format!("2026-11-22 {:02}:{:02}:{:02},{millis:03} INFO [main] line {i}\n", seconds / 3600, seconds / 60 % 60, seconds % 60));
            if i % 97 == 0 {
                text.push_str("    at a frame with no stamp\n");
            }
        }
        text.into_bytes()
    }

    #[test]
    fn every_span_gives_the_reading_of_its_own_stamps() {
        let bytes = log();
        let times = EventTimes::read(&bytes, Clock::fixed(1_800_000_000, 0)).expect("the stamps read");
        assert_eq!(times.instants.len(), 1500, "one stamp a stamped line");
        assert!(times.whole().back > 0, "the log steps back in places");
        assert!(bytes.len() / CHUNK > 20, "the log spans many chunks");
        for start in (0..=bytes.len()).step_by(1_733) {
            for len in [0, 1, CHUNK - 1, CHUNK, 3 * CHUNK + 5, 20_000, bytes.len()] {
                let end = (start + len).min(bytes.len());
                let first = times.starts.partition_point(|&s| s < start);
                let last = times.starts.partition_point(|&s| s < end).max(first);
                assert_eq!(times.span(start, end), EventTime::of_instants(&times.instants[first..last]), "{start}..{end}");
            }
        }
        assert_eq!(times.span(0, bytes.len()), times.whole());
    }

    /// The fold of `parts` split at every point, the readings before it
    /// combined with those after, is `whole`.
    fn every_split_is(parts: &[EventTime], whole: &EventTime, rung: &str) {
        let mut before = vec![EventTime::EMPTY];
        for part in parts {
            let next = before.last().expect("the folds start with the identity").combine(part);
            before.push(next);
        }
        let mut after = vec![EventTime::EMPTY; parts.len() + 1];
        for k in (0..parts.len()).rev() {
            after[k] = parts[k].combine(&after[k + 1]);
        }
        for cut in 0..=parts.len() {
            assert_eq!(before[cut].combine(&after[cut]), *whole, "a split at {rung} {cut}");
        }
    }

    /// A token reads the stamps of the lines that start in its bytes, so the
    /// tokens split anywhere fold to the whole log's stamps; each supertoken's
    /// tile reads the stamps of the lines that start in it, and the tiles
    /// split anywhere fold to the whole too.
    #[test]
    fn the_stamps_fold_split_at_every_token_and_every_supertoken() {
        let bytes = log();
        let times = EventTimes::read(&bytes, Clock::fixed(1_800_000_000, 0)).expect("the stamps read");
        let whole = times.whole();
        let toks = crate::lexer::lex(&bytes);
        let ctx = AxisCtx { clock: Some(&times), ..AxisCtx::new(&bytes) };
        let each: Vec<EventTime> = toks.iter().enumerate().map(|(i, tok)| EventTime::of_token(i, tok, &ctx)).collect();
        assert!(each.iter().filter(|t| t.stamps > 0).count() >= 1500, "every stamped line's stamp is in a token");
        every_split_is(&each, &whole, "token");
        let units = crate::supertoken::supertokens_from(&toks, &bytes);
        let tiles: Vec<EventTime> = crate::profile::fold_tiles(&units, &toks, bytes.len(), &ctx);
        assert!(tiles.len() > 1000, "a supertoken a line or more: {}", tiles.len());
        for ((start, end), tile) in crate::supertoken::tile_spans(&units, bytes.len()).zip(&tiles) {
            assert_eq!(*tile, times.span(start, end), "the tile {start}..{end}");
        }
        every_split_is(&tiles, &whole, "supertoken");
        assert_eq!(EventTime::of_token(0, &toks[0], &AxisCtx::new(&bytes)), EventTime::EMPTY, "no event times, no stamps");
    }

    /// An input keeps the stamps it reads under one clock and hands them back
    /// again; under another clock they are read for the call.
    #[test]
    fn an_input_keeps_the_event_times_it_reads_under_one_clock() {
        use crate::lattice::Input;
        use crate::lattice::input::Lattice;
        use crate::lattice::memory::{Accountant, Memory};
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let bytes = log();
        let input = Input::with(&bytes, std::sync::Arc::new(Lattice::new_in(&HERE)));
        let clock = Clock::fixed(1_800_000_000, 0);
        let kept = input.read().event_times(clock).expect("the stamps read");
        assert!(std::sync::Arc::ptr_eq(&kept, &input.read().event_times(clock).expect("the stamps read")), "kept, so handed back again");
        assert!(input.lattice().keeps().event_times);
        assert_eq!(kept.instants, EventTimes::read(&bytes, clock).expect("the stamps read").instants);
        let east = Clock::fixed(1_800_000_000, 3600);
        let read = input.read().event_times(east).expect("the stamps read");
        assert!(!std::sync::Arc::ptr_eq(&kept, &read), "another clock reads again");
        assert_eq!(read.instants[0], kept.instants[0] - 3_600_000_000_000, "a stamp with no zone is read an hour east");
    }
}
