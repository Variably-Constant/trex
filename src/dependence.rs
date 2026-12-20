//! The memory axis: how far an input's units depend on the units before
//! them, read two ways, over its bytes and over its significant tokens.
//!
//! [`Pairs`] counts the pairs of units one distance apart, and
//! [`Pairs::information`] reads from the count I(d): the bits a unit tells of
//! the unit d places on, the plug-in estimate with Miller and Madow's
//! correction for the bins a finite count fills. Read at d = 1, 2, 4, ...,
//! I(d) drops as an input forgets: as a power of d in text and code, and at
//! once in random bytes. Two counts join by adding their tables and the pairs
//! that cross the join, which start in the first span's last d units and end
//! in the second's first d units, so a span's count is the same however it is
//! cut.
//!
//! [`Fluctuation`] is detrended fluctuation. The units' values (a byte's
//! value, a token's magnitude) are summed as they run, the running sum in each
//! window of 2^k units is fitted by a straight line, and what the line leaves
//! is squared and summed. How the squares grow with the window is the Hurst
//! exponent, [`Fluctuation::hurst`]: 0.5 where the values have no memory, more
//! where a rise is followed by rises, less where it turns back. The windows
//! start at whole multiples of their size from the input's start, and a straight
//! line takes up any constant and any slope, so a window's squares depend only
//! on the values inside it, its running sum taken from its own first unit. A
//! span keeps the squares of its whole windows and the exact moment sums of
//! the windows it cuts at its two ends, and two spans join by joining the
//! moments of the window the join cuts.
//!
//! [`read`] reads a whole input both ways, each distance in one pass and every
//! window size in one pass together; the folds give the same counts and
//! squares.
//!
//! Both are [`AxisProfile`]s over tokens: a significant token reads its unit and
//! its value from the input's [`TokenUnits`] in the context ([`MemoryCtx`]), at
//! its place among the input's significant tokens, so a run of tokens, or of
//! supertokens over their tiles, folds as the bytes do. [`read_span`] reads a
//! part of an input, its pairs counted again over the part's units and its
//! fluctuation of the windows inside the part.

use crate::exact::ExactSum64;
use crate::profile::{AxisCtx, AxisProfile};
use crate::token::Token;

/// How many window sizes a [`Fluctuation`] has: 4, 8, ... up to 2^23 units.
pub const SCALES: usize = 22;

/// The smallest window a [`Fluctuation`] reads is 2^2 units.
const SMALLEST: u32 = 2;

/// The distance from which the decay of I(d) is fitted over bytes: the reach
/// of gravity's pair field.
pub const BYTE_DECAY_FROM: u64 = 64;

/// The distance from which the decay of I(d) is fitted over tokens: the reach
/// of gravity's pair field.
pub const TOKEN_DECAY_FROM: u64 = 32;

/// The values a unit of a pair count takes.
const VALUES: usize = 256;

/// How many binary places of a token's magnitude a fluctuation value keeps.
const MAGNITUDE_PLACES: u32 = 12;

/// The units of a chunk of a fluctuation read on one core: a whole multiple of
/// every window size up to this one, so a window of such a size never crosses a
/// chunk.
const CHUNK_UNITS: usize = 1 << 16;

/// The values of a fluctuation past which its chunks are read across the cores:
/// two chunks. Over heads of code, data, logs, prose and wiki text, reading the
/// chunks across the cores is as fast as one after another or faster, over the
/// bytes from 2^17 and over the token values at every size read; a single chunk
/// reads as fast either way.
const FLUCTUATION_ACROSS: usize = 2 * CHUNK_UNITS;

/// The size a value may be, less one, for a window of four of them to be summed
/// in 64 bits: the running sum stays under 2^26 in size and its square under
/// 2^52.
const SMALL_VALUES: u64 = 1 << 24;

/// The units of a shuffled order past which its draws are made across the cores,
/// the least draws a core makes, and the time a draw takes in nanoseconds. Over
/// heads of code, data, logs, prose and wiki text, the draws made across the
/// cores take longer than one after another, or as long, at every size from
/// 2^16 units to 2^20, and at 2^22 the two are as fast in 20 of 22 heads and
/// builds over two runs, the cores faster in one and slower in one.
const SHUFFLE_ACROSS: usize = 1 << 21;
const SHUFFLE_LEAF: usize = 1 << 14;
const DRAW_NS: u32 = 10;

/// The units of a reading past which the distances of its I(d) are counted across
/// the cores. Over heads of code, data, logs, prose and wiki text, counting them
/// across the cores is faster than one after another, or as fast, at every size
/// from 2^16 units to 2^22.
const INFORMATION_ACROSS: usize = 1 << 16;

/// The tokens past which the units of a token reading are read in runs across
/// the cores, the tokens of a run, and the time a run's counting, its values and
/// its units take in nanoseconds. Over heads of code, data, logs, prose and wiki
/// text, reading the runs across the cores is as fast as one after another or
/// faster from the 35,085 to 45,062 tokens of each head's first 128 KiB, and
/// over the 18,322 to 22,928 tokens of its first 64 KiB faster in two heads and
/// builds and slower in one, read while the box paged and as fast when read
/// again.
const TOKENS_ACROSS: usize = 1 << 14;
const TOKEN_RUN: usize = 1 << 12;
const COUNT_RUN_NS: u32 = 4_000;
const VALUE_RUN_NS: u32 = 400_000;
const UNIT_RUN_NS: u32 = 10_000;

/// The time a chunk of a fluctuation takes in nanoseconds.
const CHUNK_NS: u32 = 2_000_000;

/// The units of a pair count past which its counts are held in a table of 32-bit
/// cells, half the memory of one of 64-bit cells; none where no count is held
/// that way. A count of more units than a 32-bit cell counts is held in 64-bit
/// cells whatever its length. Over heads of code, data, logs, prose and wiki text, the 32-bit
/// cells count 2^22 units as fast as the 64-bit ones or faster in every head and
/// build of two runs, and are slower in some at every size from 2^16 to 2^20.
const NARROW_PAIRS_FROM: Option<usize> = Some(1 << 21);

/// The bits a pair count's table tells of each unit's partner: I(d) as the
/// plug-in estimate plus Miller and Madow's correction, `counts` holding the
/// pairs that start at each value and end at each value, the first value
/// times 256 plus the second; none where it has no pair.
fn information_of(counts: &[u64]) -> Option<f64> {
    let pairs: u64 = counts.iter().sum();
    if pairs == 0 {
        return None;
    }
    let mut first = [0u64; VALUES];
    let mut second = [0u64; VALUES];
    for (at, &count) in counts.iter().enumerate() {
        first[at / VALUES] += count;
        second[at % VALUES] += count;
    }
    Some(information_from(pairs, &first, &second, counts))
}

/// I(d) from a count of `pairs` pairs, one or more: `first` holds how many start
/// at each value, `second` how many end at each value and `both` how many do
/// both, each in the order of the values' bytes, the first value's before the
/// second's in `both`. Each entropy adds its terms in that order and passes over
/// a value no pair takes, so a table that leaves such values out reads the same
/// bits as one that holds every value.
fn information_from(pairs: u64, first: &[u64], second: &[u64], both: &[u64]) -> f64 {
    let n = pairs as f64;
    let entropy = |counts: &[u64]| -> (f64, f64) {
        counts.iter().filter(|&&count| count > 0).fold((0.0, 0.0), |(h, filled), &count| {
            let p = count as f64 / n;
            (h - p * p.log2(), filled + 1.0)
        })
    };
    let ((h_first, k_first), (h_second, k_second), (h_both, k_both)) = (entropy(first), entropy(second), entropy(both));
    let correction = ((k_first - 1.0) + (k_second - 1.0) - (k_both - 1.0)) / (2.0 * n * std::f64::consts::LN_2);
    h_first + h_second - h_both + correction
}

/// The pairs `distance` apart in `units`, at least one and fewer units than a
/// 32-bit cell counts, counted into 32-bit cells and read back as 64-bit counts:
/// the first value times 256 plus the second.
fn narrow_counts(units: &[u8], distance: usize) -> Vec<u64> {
    let mut cells = vec![0u32; VALUES * VALUES];
    for (&a, &b) in units.iter().zip(&units[distance..]) {
        cells[usize::from(a) * VALUES + usize::from(b)] += 1;
    }
    cells.into_iter().map(u64::from).collect()
}

/// I(d) of `units` at `distance`, counted in one pass: what [`Pairs::of`]
/// reads, without the units a join needs.
#[must_use]
pub fn information_at(units: &[u8], distance: usize) -> Option<f64> {
    if distance == 0 || units.len() <= distance {
        return None;
    }
    match pair_table(units.len()) {
        PairTable::Every => information_every(units, distance),
        PairTable::Taken => Placed::of(units).information(distance),
    }
}

/// I(d) of `units` at `distance`, at least one and fewer than the units, the
/// pairs counted into a table of every pair of values made for the count.
fn information_every(units: &[u8], distance: usize) -> Option<f64> {
    if NARROW_PAIRS_FROM.is_some_and(|from| units.len() >= from) && units.len() <= u32::MAX as usize {
        return information_of(&narrow_counts(units, distance));
    }
    let mut counts = vec![0u64; VALUES * VALUES];
    for (&a, &b) in units.iter().zip(&units[distance..]) {
        counts[usize::from(a) * VALUES + usize::from(b)] += 1;
    }
    information_of(&counts)
}

/// How the pairs of a count are held as they are counted. Each reads the same
/// bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PairTable {
    /// A table of every pair of values, made for the count.
    Every,
    /// A table of the pairs of the values the count's units take, made for the
    /// count: [`Placed`].
    Taken,
}

/// The units of a count below which its pairs are held in a table of the values
/// its units take. Over heads of code, data, logs, prose and wiki text, the
/// bytes and the token units alike, that table reads a count, every distance's
/// I(d) and the chance, faster than the full table or as fast at every size
/// measured, one supertoken's tile up to 2^18 units. From 2^20 units on, in a
/// build of one codegen unit for the x86-64 baseline, it is slower in 16 of 54
/// heads, parts and runs read, and faster in one.
const TAKEN_BELOW: usize = 1 << 19;

/// The table that holds the pairs of a count over `units` units.
fn pair_table(units: usize) -> PairTable {
    if units < TAKEN_BELOW { PairTable::Taken } else { PairTable::Every }
}

/// A count's units, each read as the place of its value among the values the
/// units take, in the order of their bytes. A table of the pairs of places has
/// the counts of a table of every pair of values, less the values no unit
/// takes, in the same order, in as many cells as the values taken squared.
struct Placed {
    /// Each unit's place.
    units: Vec<u8>,
    /// How many values the units take.
    values: usize,
}

impl Placed {
    /// The places of `units`.
    fn of(units: &[u8]) -> Placed {
        let mut taken = [false; VALUES];
        for &unit in units {
            taken[usize::from(unit)] = true;
        }
        let mut place = [0u8; VALUES];
        let mut values = 0;
        for (value, _) in taken.iter().enumerate().filter(|&(_, &taken)| taken) {
            place[value] = u8::try_from(values).expect("a place below 256");
            values += 1;
        }
        Placed { units: units.iter().map(|&unit| place[usize::from(unit)]).collect(), values }
    }

    /// I(d) of the units at `distance`, one or more.
    fn information(&self, distance: usize) -> Option<f64> {
        if self.units.len() <= distance {
            return None;
        }
        let mut counts = vec![0u64; self.values * self.values];
        for (&a, &b) in self.units.iter().zip(&self.units[distance..]) {
            counts[usize::from(a) * self.values + usize::from(b)] += 1;
        }
        let mut first = [0u64; VALUES];
        let mut second = [0u64; VALUES];
        for (starts, row) in first.iter_mut().zip(counts.chunks_exact(self.values)) {
            *starts = row.iter().sum();
            for (ends, &count) in second.iter_mut().zip(row) {
                *ends += count;
            }
        }
        Some(information_from((self.units.len() - distance) as u64, &first[..self.values], &second[..self.values], &counts))
    }
}

/// The pairs of units one distance apart in a span, with the span's first and
/// last units up to that distance, which the pairs across a join read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pairs {
    distance: usize,
    units: u64,
    /// How many pairs start at each value and end at each value, the first
    /// value times 256 plus the second; empty where the span has no pair.
    counts: Vec<u64>,
    /// The span's first units, up to `distance` of them.
    head: Vec<u8>,
    /// The span's last units, up to `distance` of them.
    tail: Vec<u8>,
}

impl Pairs {
    /// No units: the identity of [`Pairs::join`] at `distance`.
    ///
    /// # Panics
    ///
    /// Where `distance` is zero.
    #[must_use]
    pub fn empty(distance: usize) -> Pairs {
        assert!(distance > 0, "pairs one unit apart or more");
        Pairs { distance, units: 0, counts: Vec::new(), head: Vec::new(), tail: Vec::new() }
    }

    /// The pairs `distance` apart in `units`.
    ///
    /// # Panics
    ///
    /// Where `distance` is zero.
    #[must_use]
    pub fn of(distance: usize, units: &[u8]) -> Pairs {
        let mut pairs = Pairs::empty(distance);
        pairs.units = units.len() as u64;
        if units.len() > distance {
            pairs.counts = vec![0; VALUES * VALUES];
            for (&a, &b) in units.iter().zip(&units[distance..]) {
                pairs.counts[usize::from(a) * VALUES + usize::from(b)] += 1;
            }
        }
        pairs.head = units[..units.len().min(distance)].to_vec();
        pairs.tail = units[units.len().saturating_sub(distance)..].to_vec();
        pairs
    }

    /// The pairs of `self`'s units followed by `later`'s.
    ///
    /// # Panics
    ///
    /// Where the two count pairs at different distances.
    #[must_use]
    pub fn join(&self, later: &Pairs) -> Pairs {
        let mut out = self.clone();
        out.extend_with(later);
        out
    }

    /// `later`'s units added after `self`'s, in place: the pairs [`Pairs::join`]
    /// counts, `self`'s table counting `later`'s pairs and those across the join.
    /// [`AxisProfile::identity`], which has no distance yet, joins at every
    /// distance.
    ///
    /// # Panics
    ///
    /// Where the two count pairs at different distances.
    pub fn extend_with(&mut self, later: &Pairs) {
        if later.distance == 0 {
            return;
        }
        if self.distance == 0 {
            self.clone_from(later);
            return;
        }
        assert_eq!(self.distance, later.distance, "two counts at one distance");
        let distance = self.distance;
        if !later.counts.is_empty() {
            if self.counts.is_empty() {
                self.counts.clone_from(&later.counts);
            } else {
                for (count, more) in self.counts.iter_mut().zip(&later.counts) {
                    *count += more;
                }
            }
        }
        // A pair across the join starts k units before it and ends
        // distance - k units after it.
        for k in 1..=self.tail.len() {
            let Some(&second) = later.head.get(distance - k) else { continue };
            if self.counts.is_empty() {
                self.counts = vec![0; VALUES * VALUES];
            }
            self.counts[usize::from(self.tail[self.tail.len() - k]) * VALUES + usize::from(second)] += 1;
        }
        let more = distance - self.head.len();
        self.head.extend(later.head.iter().take(more));
        let kept = distance - later.tail.len();
        let dropped = self.tail.len().saturating_sub(kept);
        self.tail.drain(..dropped);
        self.tail.extend_from_slice(&later.tail);
        self.units += later.units;
    }

    /// The distance at which the pairs are counted.
    #[must_use]
    pub fn distance(&self) -> usize {
        self.distance
    }

    /// The span's units.
    #[must_use]
    pub fn units(&self) -> u64 {
        self.units
    }

    /// I(d) of the span in bits: the plug-in estimate of the information a
    /// unit tells of its partner plus Miller and Madow's correction; none
    /// where the span has no pair.
    #[must_use]
    pub fn information(&self) -> Option<f64> {
        information_of(&self.counts)
    }
}

impl AxisProfile for Pairs {
    /// No units and no distance yet: a join takes the other count's distance.
    fn identity() -> Self {
        Pairs { distance: 0, units: 0, counts: Vec::new(), head: Vec::new(), tail: Vec::new() }
    }

    fn combine(&self, later: &Self) -> Self {
        self.join(later)
    }

    /// A significant token's unit, at the distance at which the token reading
    /// in `ctx` counts pairs; a token read with none, or one that is not
    /// significant, has no unit.
    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        let Some(memory) = ctx.memory.filter(|_| tok.is_significant()) else {
            return Pairs::identity();
        };
        match memory.units.place_of(tok.start()) {
            Some(place) => Pairs::of(memory.distance, &memory.units.units[place..=place]),
            None => Pairs::identity(),
        }
    }

    fn absorb(&mut self, later: &Self) {
        self.extend_with(later);
    }

    /// The pairs of the significant tokens of `toks`, a run of the lex the token
    /// reading in `ctx` was read from, counted in one pass over their units.
    fn of_run(_base: usize, toks: &[Token], ctx: &AxisCtx<'_>) -> Self {
        let (Some(memory), Some(first), Some(last)) = (ctx.memory, toks.first(), toks.last()) else {
            return Pairs::identity();
        };
        let places = memory.units.places(first.start(), last.start() + 1);
        if places.is_empty() {
            return Pairs::identity();
        }
        Pairs::of(memory.distance, &memory.units.units[places])
    }
}

/// The moment sums of the units of one window, or of a part of one: how many,
/// and over them the sums of t, t squared, Y, t times Y and Y squared, t being
/// a unit's place in its window and Y the running sum of the values from the
/// part's first unit; with the values' sum, from which a later part's running
/// sum goes on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Moments {
    n: i128,
    t: i128,
    tt: i128,
    y: i128,
    ty: i128,
    yy: i128,
    sum: i128,
}

impl Moments {
    /// One unit of `value` at place `t` of its window.
    fn of(t: u64, value: i64) -> Moments {
        let (t, x) = (i128::from(t), i128::from(value));
        Moments { n: 1, t, tt: t * t, y: x, ty: t * x, yy: x * x, sum: x }
    }

    /// The four units of `values` at places 0 to 3 of their window, `small`
    /// where the values are under [`SMALL_VALUES`] in size and their sums fit 64
    /// bits: the same moments as the units joined one after another.
    fn of_four(values: &[i64; 4], small: bool) -> Moments {
        if !small {
            return values.iter().enumerate().fold(Moments::default(), |window, (t, &value)| window.then(&Moments::of(t as u64, value)));
        }
        let first = values[0];
        let second = first + values[1];
        let third = second + values[2];
        let fourth = third + values[3];
        let y = first + second + third + fourth;
        let ty = second + 2 * third + 3 * fourth;
        let yy = first * first + second * second + third * third + fourth * fourth;
        Moments { n: 4, t: 6, tt: 14, y: i128::from(y), ty: i128::from(ty), yy: i128::from(yy), sum: i128::from(fourth) }
    }

    /// `self`'s units followed by `later`'s in the same window, `later`'s
    /// running sum going on from `self`'s values.
    fn then(&self, later: &Moments) -> Moments {
        let c = self.sum;
        Moments {
            n: self.n + later.n,
            t: self.t + later.t,
            tt: self.tt + later.tt,
            y: self.y + later.y + c * later.n,
            ty: self.ty + later.ty + c * later.t,
            yy: self.yy + later.yy + 2 * c * later.y + c * c * later.n,
            sum: self.sum + later.sum,
        }
    }

    /// The moments with every unit's place moved on by `by`.
    fn shifted(&self, by: i128) -> Moments {
        Moments { t: self.t + by * self.n, tt: self.tt + 2 * by * self.t + by * by * self.n, ty: self.ty + by * self.y, ..*self }
    }

    /// What the least-squares line through the running sums leaves of them,
    /// squared and summed.
    fn residual(&self) -> f64 {
        let det = self.n * self.tt - self.t * self.t;
        if det == 0 {
            return 0.0;
        }
        let (n, t, tt, y, ty, yy) = (self.n as f64, self.t as f64, self.tt as f64, self.y as f64, self.ty as f64, self.yy as f64);
        (yy - (tt * y * y - 2.0 * t * y * ty + n * ty * ty) / det as f64).max(0.0)
    }
}

/// The units of a span at one window size outside its whole windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ends {
    /// The span is inside one window and does not fill it: its units.
    Inside(Moments),
    /// The span holds the end of one window or more: its units before its
    /// first window starts, and its units after its last window ends, either
    /// of them none.
    Across(Moments, Moments),
}

/// Detrended fluctuation of a span's values at every window size: the squares
/// of its whole windows, and the units of the windows it cuts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fluctuation {
    /// The place of the span's first unit in the input.
    start: u64,
    units: u64,
    /// At each window size, the squares of the span's whole windows.
    squares: [ExactSum64; SCALES],
    /// At each window size, how many whole windows the span has.
    windows: [u64; SCALES],
    ends: [Ends; SCALES],
}

/// The units of window size `k`, the smallest being 0.
const fn scale(k: usize) -> u64 {
    1 << (SMALLEST as usize + k)
}

impl Fluctuation {
    /// No units at `start`: the identity of [`Fluctuation::join`].
    #[must_use]
    pub fn empty(start: u64) -> Fluctuation {
        Fluctuation {
            start,
            units: 0,
            squares: [ExactSum64::default(); SCALES],
            windows: [0; SCALES],
            ends: [Ends::Inside(Moments::default()); SCALES],
        }
    }

    /// The unit of `value` at place `at` of the input.
    #[must_use]
    pub fn of(at: u64, value: i64) -> Fluctuation {
        let mut out = Fluctuation::empty(at);
        out.units = 1;
        for (k, ends) in out.ends.iter_mut().enumerate() {
            *ends = Ends::Inside(Moments::of(at % scale(k), value));
        }
        out
    }

    /// `self`'s units followed by `later`'s.
    ///
    /// # Panics
    ///
    /// Where `later` does not start where `self` ends.
    #[must_use]
    pub fn join(&self, later: &Fluctuation) -> Fluctuation {
        if self.units == 0 {
            return later.clone();
        }
        if later.units == 0 {
            return self.clone();
        }
        let at = self.start + self.units;
        assert_eq!(later.start, at, "the later span starts where the first ends");
        let mut out = Fluctuation { start: self.start, units: self.units + later.units, ..Fluctuation::empty(self.start) };
        for (k, ends) in out.ends.iter_mut().enumerate() {
            let size = scale(k);
            let mut squares = self.squares[k].join(&later.squares[k]);
            let mut windows = self.windows[k] + later.windows[k];
            let mut close = |m: Moments| -> Moments {
                if m.n == i128::from(size) {
                    squares.add(m.residual());
                    windows += 1;
                    Moments::default()
                } else {
                    m
                }
            };
            // The window the join cuts, where it cuts one.
            let cut = !at.is_multiple_of(size);
            *ends = match (self.ends[k], later.ends[k]) {
                (Ends::Inside(a), Ends::Inside(b)) if cut => {
                    let joined = a.then(&b);
                    if joined.n == i128::from(size) {
                        close(joined);
                        Ends::Across(Moments::default(), Moments::default())
                    } else {
                        Ends::Inside(joined)
                    }
                }
                (Ends::Inside(a), Ends::Inside(b)) => Ends::Across(a, b),
                (Ends::Inside(a), Ends::Across(head, tail)) => Ends::Across(if cut { close(a.then(&head)) } else { a }, tail),
                (Ends::Across(head, tail), Ends::Inside(b)) => Ends::Across(head, if cut { close(tail.then(&b)) } else { b }),
                (Ends::Across(head, tail), Ends::Across(later_head, later_tail)) => {
                    if cut {
                        let whole = close(tail.then(&later_head));
                        debug_assert_eq!(whole, Moments::default(), "a window both spans cut is whole in the two");
                    }
                    Ends::Across(head, later_tail)
                }
            };
            out.squares[k] = squares;
            out.windows[k] = windows;
        }
        out
    }

    /// The span's units.
    #[must_use]
    pub fn units(&self) -> u64 {
        self.units
    }

    /// At each window size of which the span has four whole windows or more:
    /// the size, how many whole windows it has, and the fluctuation, the root
    /// of the mean square a window's line leaves.
    #[must_use]
    pub fn fluctuations(&self) -> Vec<(u64, u64, f64)> {
        (0..SCALES)
            .filter(|&k| self.windows[k] >= 4)
            .map(|k| {
                let size = scale(k);
                (size, self.windows[k], (self.squares[k].value() / (self.windows[k] * size) as f64).sqrt())
            })
            .collect()
    }

    /// The Hurst exponent: the slope of the fluctuation's log against the
    /// window size's, over the sizes of which the span has four whole windows
    /// or more, with the share of the log fluctuation's spread its line
    /// explains; none where fewer than two sizes have a fluctuation above zero.
    #[must_use]
    pub fn hurst(&self) -> Option<Hurst> {
        let read = self.fluctuations();
        let points: Vec<(f64, f64)> = read.iter().filter(|&&(_size, _windows, f)| f > 0.0).map(|&(size, _windows, f)| ((size as f64).log2(), f.log2())).collect();
        if points.len() < 2 {
            return None;
        }
        let (exponent, share) = line(&points);
        let sizes: Vec<u64> = read.iter().filter(|&&(_size, _windows, f)| f > 0.0).map(|&(size, _windows, _f)| size).collect();
        Some(Hurst { exponent, share, smallest: sizes[0], largest: sizes[sizes.len() - 1], sizes: points.len() })
    }

    /// The fluctuation of the units `values` at places `start` on of the input:
    /// the same reading as the fold of each value's [`Fluctuation::of`], the
    /// values read in chunks cut at the input's whole multiples of `CHUNK_UNITS`
    /// and the chunks joined in order.
    #[must_use]
    pub fn of_values(start: u64, values: &[i64]) -> Fluctuation {
        Fluctuation::of_chunks(start, values.len(), |at, from, to| {
            let part = &values[from..to];
            let small = part.iter().all(|value| value.unsigned_abs() < SMALL_VALUES);
            Fluctuation::of_part(at, part.len(), small, |i| part[i])
        })
    }

    /// The fluctuation of the bytes `start..end` of the input `bytes`, each byte
    /// less 128 as [`byte_values`] gives it, at their places in the input: the
    /// reading at the byte rung, with no values made.
    ///
    /// # Panics
    ///
    /// Where `start..end` is not a span of `bytes`.
    #[must_use]
    pub fn of_byte_span(bytes: &[u8], start: usize, end: usize) -> Fluctuation {
        Fluctuation::of_bytes_at(start as u64, &bytes[start..end])
    }

    /// The fluctuation of `span`, the input's bytes at places `start` on, each
    /// less 128, read in chunks.
    fn of_bytes_at(start: u64, span: &[u8]) -> Fluctuation {
        Fluctuation::of_chunks(start, span.len(), |at, from, to| {
            let part = &span[from..to];
            Fluctuation::of_part(at, part.len(), true, |i| i64::from(part[i]) - 128)
        })
    }

    /// The fluctuation of `units` units at places `start` on of the input, read
    /// from `read` a chunk at a time, the chunks cut at the input's whole
    /// multiples of `CHUNK_UNITS`, across the cores where they are many, and
    /// joined in order. `read` takes a chunk's place in the input, and its first
    /// unit and the unit past its last among the units.
    fn of_chunks(start: u64, units: usize, read: impl Fn(u64, usize, usize) -> Fluctuation + Sync) -> Fluctuation {
        Fluctuation::of_chunks_by(start, units, units >= FLUCTUATION_ACROSS, read)
    }

    /// [`Fluctuation::of_chunks`] with the chunks read across the cores or one
    /// after another, as `across` says.
    fn of_chunks_by(start: u64, units: usize, across: bool, read: impl Fn(u64, usize, usize) -> Fluctuation + Sync) -> Fluctuation {
        if units == 0 {
            return Fluctuation::empty(start);
        }
        let size = CHUNK_UNITS as u64;
        let end = start + units as u64;
        let first = start / size;
        let chunks = usize::try_from(end.div_ceil(size) - first).expect("the chunks of a slice fit in a usize");
        let place = |at: u64| usize::try_from(at - start).expect("a place among the units");
        let read = |c: usize| {
            let at = ((first + c as u64) * size).max(start);
            let to = ((first + c as u64 + 1) * size).min(end);
            read(at, place(at), place(to))
        };
        let parts: Vec<Fluctuation> = if !across || chunks < 2 {
            (0..chunks).map(read).collect()
        } else {
            let plan = flynnel::JobPlan::set_profile(0, chunks.min(u32::MAX as usize) as u32, flynnel::DispatchProfile::Streaming).with_cost_ns_per_elem(CHUNK_NS);
            flynnel::sched::par_iter::collect_indexed(&plan, chunks, 1, read)
        };
        parts.iter().fold(Fluctuation::empty(start), |whole, part| whole.join(part))
    }

    /// The fluctuation of `len` units whose values `value` gives by their place in
    /// the part, the first at place `start` of the input: the same reading as the
    /// fold of each value's [`Fluctuation::of`], read in one pass that joins each
    /// pair of windows into the window of twice the size. `small` says the values
    /// are under [`SMALL_VALUES`] in size, so a window of four is summed in 64
    /// bits.
    fn of_part(start: u64, len: usize, small: bool, value: impl Fn(usize) -> i64) -> Fluctuation {
        let mut out = Fluctuation::empty(start);
        if len == 0 {
            return out;
        }
        out.units = len as u64;
        let end = start + out.units;
        let offset = |at: u64| usize::try_from(at - start).expect("a place in the part");
        // The units at places `from..to`, each unit's place counted from `from`.
        let part = |from: u64, to: u64| -> Moments {
            let (lo, hi) = (offset(from), offset(to));
            (lo..hi).fold(Moments::default(), |run, at| run.then(&Moments::of((at - lo) as u64, value(at))))
        };
        let base = scale(0);
        let (first_bound, last_bound) = (start.next_multiple_of(base), end / base * base);
        // The window of each size waiting for the window after it to join; the
        // first whole window of each size where it is the second of its pair,
        // which no window before it joins; and the whole windows of the
        // largest size together, which are joined into no larger window, their
        // places counted from the first of them.
        let mut waiting: [Option<Moments>; SCALES] = [None; SCALES];
        let mut unpaired: [Option<Moments>; SCALES] = [None; SCALES];
        let mut largest = Moments::default();
        for index in first_bound / base..last_bound / base {
            let at = offset(index * base);
            let mut window = Moments::of_four(&[value(at), value(at + 1), value(at + 2), value(at + 3)], small);
            let (mut k, mut index) = (0, index);
            loop {
                out.squares[k].add(window.residual());
                out.windows[k] += 1;
                if k + 1 == SCALES {
                    largest = largest.then(&window.shifted(largest.n));
                    break;
                }
                if index % 2 == 0 {
                    waiting[k] = Some(window);
                    break;
                }
                let Some(before) = waiting[k].take() else {
                    unpaired[k] = Some(window);
                    break;
                };
                window = before.then(&window.shifted(i128::from(scale(k))));
                k += 1;
                index /= 2;
            }
        }
        // The units from `start` to each size's first boundary, and from each
        // size's last boundary to the end, each with its places counted from
        // its own first unit: a size's are the size below's with the whole
        // window of the size below between the two sizes' boundaries.
        let mut heads = [Moments::default(); SCALES];
        let mut tails = [Moments::default(); SCALES];
        let mut head = part(start, first_bound.min(end));
        let mut tail = part(last_bound.max(start), end);
        // The largest size with a whole window in the span.
        let mut widest = None;
        for k in 0..SCALES {
            let size = scale(k);
            let (first_bound, last_bound) = (start.next_multiple_of(size), end / size * size);
            if k > 0 {
                let below = scale(k - 1);
                let (first_below, last_below) = (start.next_multiple_of(below), end / below * below);
                if first_bound > first_below && first_bound <= end {
                    let window = unpaired[k - 1].expect("the whole window before a size's first boundary is the second of its pair");
                    head = head.then(&window.shifted(i128::from(first_below - start)));
                }
                if last_bound < last_below && last_bound >= start {
                    let window = waiting[k - 1].expect("the whole window after a size's last boundary waits for the window after it");
                    tail = window.then(&tail.shifted(i128::from(below)));
                }
            }
            heads[k] = head;
            tails[k] = tail;
            if first_bound < last_bound {
                widest = Some(k);
            }
        }
        // Every unit, the places counted from the first: the units before the
        // widest size's first boundary, its whole windows, and the units after
        // its last.
        // Below the largest size, the widest size's whole windows are the two
        // at most that no window joins: one with no window before it to pair
        // with, and one with none after it.
        let all = match widest {
            None => part(start, end),
            Some(k) => {
                let size = scale(k);
                let (first_bound, last_bound) = (start.next_multiple_of(size), end / size * size);
                let middle = if k + 1 == SCALES {
                    largest
                } else {
                    [unpaired[k], waiting[k]].into_iter().flatten().fold(Moments::default(), |run, window| run.then(&window.shifted(run.n)))
                };
                heads[k].then(&middle.shifted(i128::from(first_bound - start))).then(&tails[k].shifted(i128::from(last_bound - start)))
            }
        };
        for (k, ends) in out.ends.iter_mut().enumerate() {
            let size = scale(k);
            let (first_bound, last_bound) = (start.next_multiple_of(size), end / size * size);
            // A span with no boundary of the size inside it, one starting at a
            // boundary short of the window's end, or one ending at a boundary,
            // is inside one window.
            let inside = first_bound > last_bound || (first_bound == last_bound && (first_bound == start || first_bound == end));
            *ends = if inside {
                Ends::Inside(all.shifted(i128::from(start % size)))
            } else {
                let cut_head = if start < first_bound { heads[k].shifted(i128::from(start % size)) } else { Moments::default() };
                let cut_tail = if last_bound < end { tails[k] } else { Moments::default() };
                Ends::Across(cut_head, cut_tail)
            };
        }
        out
    }
}

impl AxisProfile for Fluctuation {
    /// No units: a join takes the other span as it is, wherever it starts.
    fn identity() -> Self {
        Fluctuation::empty(0)
    }

    fn combine(&self, later: &Self) -> Self {
        self.join(later)
    }

    /// A significant token's value at its place among the input's significant
    /// tokens, from the token reading in `ctx`; a token read with none, or one
    /// that is not significant, has no unit.
    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        let Some(memory) = ctx.memory.filter(|_| tok.is_significant()) else {
            return Fluctuation::identity();
        };
        match memory.units.place_of(tok.start()) {
            Some(place) => Fluctuation::of(place as u64, memory.units.values[place]),
            None => Fluctuation::identity(),
        }
    }

    /// The significant tokens of `toks`, a run of the lex the token reading in
    /// `ctx` was read from, read in one pass over their values.
    fn of_run(_base: usize, toks: &[Token], ctx: &AxisCtx<'_>) -> Self {
        let (Some(memory), Some(first), Some(last)) = (ctx.memory, toks.first(), toks.last()) else {
            return Fluctuation::identity();
        };
        let places = memory.units.places(first.start(), last.start() + 1);
        if places.is_empty() {
            return Fluctuation::identity();
        }
        memory.units.fluctuation(places)
    }
}

/// The Hurst exponent of a span's values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hurst {
    /// The slope of the log fluctuation against the log window size.
    pub exponent: f64,
    /// The share of the log fluctuation's spread the slope's line explains.
    pub share: f64,
    /// The smallest window fitted.
    pub smallest: u64,
    /// The largest window fitted.
    pub largest: u64,
    /// How many window sizes were fitted.
    pub sizes: usize,
}

/// The least-squares line through `points`: its slope, and the share of the
/// second coordinate's spread it explains.
fn line(points: &[(f64, f64)]) -> (f64, f64) {
    let n = points.len() as f64;
    let (mx, my) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let sxx: f64 = points.iter().map(|p| (p.0 - mx) * (p.0 - mx)).sum();
    let syy: f64 = points.iter().map(|p| (p.1 - my) * (p.1 - my)).sum();
    let slope = sxy / sxx;
    (slope, if syy > 0.0 { slope * sxy / syy } else { 1.0 })
}

/// A line fitted to the decay of I(d): its slope and the share of log2 I(d)'s
/// spread it explains.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub slope: f64,
    pub share: f64,
}

/// How I(d) decays with the distance, past the distance from which it is
/// fitted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decay {
    /// The distance at which the fit starts.
    pub from: u64,
    /// log2 I(d) against log2 d: a power law, its slope the power.
    pub power: Fit,
    /// log2 I(d) against d: an exponential, its slope how far log2 I(d) moves
    /// per unit of distance.
    pub exponential: Fit,
    /// How many distances were fitted.
    pub distances: usize,
}

/// What one kind of unit of an input remembers.
#[derive(Clone, Debug, PartialEq)]
pub struct Dependence {
    /// The units read.
    pub units: u64,
    /// I(d) in bits at d = 1, 2, 4, ... up to a quarter of the units.
    pub information: Vec<(u64, f64)>,
    /// I(1) of the units in an order drawn from a fixed seed: what chance
    /// leaves of I(d) after the correction.
    pub chance: f64,
    /// The farthest distance at which I(d) is more than twice chance; none
    /// where it is at no distance.
    pub remembers: Option<u64>,
    /// The decay of I(d); none where I(d) reads above zero at fewer than two
    /// distances from the start of its fit.
    pub decay: Option<Decay>,
    /// The Hurst exponent of the units' values; none where the units fill
    /// fewer than two window sizes four times.
    pub hurst: Option<Hurst>,
}

/// What an input remembers, over its bytes and over its significant tokens.
#[derive(Clone, Debug, PartialEq)]
pub struct MemoryReading {
    pub bytes: Dependence,
    pub tokens: Dependence,
}

/// The draws of a shuffled order are splitmix64's, a counter from this seed on a
/// step of this much.
const SHUFFLE_SEED: u64 = 0x5eed;
const SHUFFLE_STEP: u64 = 0x9E37_79B9_7F4A_7C15;

/// The place the unit at `at` of `units` goes to in a shuffled order: below or at
/// `at`, drawn from the counter that counts from the last unit to the second, so
/// each unit's draw is read alone.
fn drawn(units: usize, at: usize) -> u64 {
    let state = SHUFFLE_SEED.wrapping_add(((units - at) as u64).wrapping_mul(SHUFFLE_STEP));
    let mut z = state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)) % (at as u64 + 1)
}

/// I(1) of `units` in an order drawn by splitmix64 from a fixed seed, as Fisher
/// and Yates draw one: the unit at each place, the last first, swaps with one at
/// or before it. A unit past the place a swap reaches is settled, so each pair is
/// counted as its first unit settles, and the units are walked once. None where
/// there are fewer than two. The swaps go one after another; their draws are made
/// across the cores where the units are many.
fn chance_of(units: &[u8]) -> Option<f64> {
    chance_of_by(units, units.len() >= SHUFFLE_ACROSS)
}

/// [`chance_of`] with its draws made across the cores or one after another, as
/// `across` says, where the units are few enough for a 32-bit cell to hold a
/// place among them.
fn chance_of_by(units: &[u8], across: bool) -> Option<f64> {
    chance_in(units, across, pair_table(units.len()))
}

/// [`chance_of_by`] with the pairs held in `table`: in a table of every pair of
/// values each pair is counted as its first unit settles, and in the table of
/// the values taken the units are shuffled and then their pairs counted, the
/// same pairs.
fn chance_in(units: &[u8], across: bool, table: PairTable) -> Option<f64> {
    if units.len() < 2 {
        return None;
    }
    let across = across && units.len() <= u32::MAX as usize;
    let mut draws: Vec<u32> = Vec::new();
    if across {
        draws = vec![0u32; units.len()];
        let plan = flynnel::JobPlan::set_profile(0, units.len().min(u32::MAX as usize) as u32, flynnel::DispatchProfile::Streaming).with_cost_ns_per_elem(DRAW_NS);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut draws, SHUFFLE_LEAF, |from, part| {
            for (k, draw) in part.iter_mut().enumerate() {
                let at = from + k;
                if at > 0 {
                    *draw = u32::try_from(drawn(units.len(), at)).expect("a place among units a 32-bit cell counts");
                }
            }
        });
    }
    let place = |at: usize| if across { draws[at] as usize } else { drawn(units.len(), at) as usize };
    let shuffled = |mut order: Vec<u8>| {
        for at in (1..order.len()).rev() {
            order.swap(at, place(at));
        }
        order
    };
    match table {
        PairTable::Taken => {
            let placed = Placed::of(units);
            Placed { units: shuffled(placed.units), values: placed.values }.information(1)
        }
        PairTable::Every => {
            let mut order = units.to_vec();
            let mut counts = vec![0u64; VALUES * VALUES];
            for at in (1..order.len()).rev() {
                order.swap(at, place(at));
                if at + 1 < order.len() {
                    counts[usize::from(order[at]) * VALUES + usize::from(order[at + 1])] += 1;
                }
            }
            counts[usize::from(order[0]) * VALUES + usize::from(order[1])] += 1;
            information_of(&counts)
        }
    }
}

/// I(d) of `units` at d = 1, 2, 4, ... up to a quarter of them, each distance
/// counted on a core of its own where the units are many.
fn informations(units: &[u8]) -> Vec<(u64, f64)> {
    informations_by(units, units.len() >= INFORMATION_ACROSS)
}

/// [`informations`] with the distances counted across the cores or one after
/// another, as `across` says.
fn informations_by(units: &[u8], across: bool) -> Vec<(u64, f64)> {
    informations_in(units, across, pair_table(units.len()))
}

/// [`informations_by`] with the pairs held in `table`, the units' places among
/// the values they take found once for every distance.
fn informations_in(units: &[u8], across: bool, table: PairTable) -> Vec<(u64, f64)> {
    let distances: Vec<usize> = std::iter::successors(Some(1usize), |&d| d.checked_mul(2)).take_while(|&d| d.saturating_mul(4) <= units.len()).collect();
    if distances.is_empty() {
        return Vec::new();
    }
    let placed = (table == PairTable::Taken).then(|| Placed::of(units));
    let at = |distance: usize| match (table, &placed) {
        (PairTable::Taken, Some(placed)) => placed.information(distance),
        _ => information_every(units, distance),
    };
    let mut found: Vec<Option<f64>> = vec![None; distances.len()];
    if across {
        // A distance's count takes about a nanosecond a unit.
        let cost = u32::try_from((units.len() as u64).min(u64::from(u32::MAX))).expect("clamped to u32");
        let leaves = u32::try_from(distances.len()).expect("fewer distances than bits in a usize");
        let plan = flynnel::JobPlan::set_profile(0, leaves, flynnel::DispatchProfile::Streaming).with_cost_ns_per_elem(cost);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut found, 1, |first, chunk| {
            for (k, slot) in chunk.iter_mut().enumerate() {
                *slot = at(distances[first + k]);
            }
        });
    } else {
        for (slot, &distance) in found.iter_mut().zip(&distances) {
            *slot = at(distance);
        }
    }
    distances.iter().zip(found).filter_map(|(&d, bits)| bits.map(|bits| (d as u64, bits))).collect()
}

/// Where the values of a reading's fluctuation come from: the bytes themselves,
/// as [`byte_values`] gives them, or the values a token reading made, each with
/// the place of its first unit in the input.
#[derive(Clone, Copy)]
enum Values<'v> {
    /// The bytes of a byte reading, each less 128.
    Bytes(&'v [u8], u64),
    /// The values of a token reading.
    Made(&'v [i64], u64),
}

impl Values<'_> {
    /// The fluctuation of the values.
    fn fluctuation(self) -> Fluctuation {
        match self {
            Values::Bytes(bytes, start) => Fluctuation::of_bytes_at(start, bytes),
            Values::Made(values, start) => Fluctuation::of_values(start, values),
        }
    }
}

/// What `units` remember, their values from `values` for the fluctuation, the
/// decay fitted from `decay_from`.
fn dependence(units: &[u8], values: Values<'_>, decay_from: u64) -> Dependence {
    dependence_of(units, &values.fluctuation(), decay_from)
}

/// What the bytes and the token units of a span remember, each with the
/// fluctuation of its values read already: the pairs counted over the units, the
/// Hurst exponent read from the fluctuations.
pub(crate) fn span_reading(bytes: &[u8], byte_fluctuation: &Fluctuation, units: &[u8], token_fluctuation: &Fluctuation) -> MemoryReading {
    MemoryReading { bytes: dependence_of(bytes, byte_fluctuation, BYTE_DECAY_FROM), tokens: dependence_of(units, token_fluctuation, TOKEN_DECAY_FROM) }
}

/// What `units` remember, `fluctuation` the fluctuation of their values, the
/// decay fitted from `decay_from`.
fn dependence_of(units: &[u8], fluctuation: &Fluctuation, decay_from: u64) -> Dependence {
    let information = informations(units);
    let chance = chance_of(units).map_or(0.0, |bits| bits.max(0.0));
    let remembers = information.iter().filter(|&&(_d, bits)| bits > 2.0 * chance).map(|&(d, _bits)| d).max();
    let past: Vec<(u64, f64)> = information.iter().copied().filter(|&(d, bits)| d >= decay_from && bits > 0.0).collect();
    let decay = (past.len() >= 2).then(|| {
        let power: Vec<(f64, f64)> = past.iter().map(|&(d, bits)| ((d as f64).log2(), bits.log2())).collect();
        let exponential: Vec<(f64, f64)> = past.iter().map(|&(d, bits)| (d as f64, bits.log2())).collect();
        let ((power_slope, power_share), (exp_slope, exp_share)) = (line(&power), line(&exponential));
        Decay { from: decay_from, power: Fit { slope: power_slope, share: power_share }, exponential: Fit { slope: exp_slope, share: exp_share }, distances: past.len() }
    });
    Dependence { units: units.len() as u64, information, chance, remembers, decay, hurst: fluctuation.hurst() }
}

/// The units and values a byte reading takes: each byte, and its value less
/// 128, which a window's line takes up as it takes up any constant.
#[must_use]
pub fn byte_values(bytes: &[u8]) -> Vec<i64> {
    bytes.iter().map(|&b| i64::from(b) - 128).collect()
}

/// The units and values a token reading takes from the significant tokens of
/// `toks` over `bytes`: each token's kind, the kinds numbered in the order
/// they first come and the 256th and later read as one, and its magnitude to
/// twelve binary places.
#[must_use]
pub fn token_units(toks: &[Token], bytes: &[u8]) -> (Vec<u8>, Vec<i64>) {
    if toks.len() < TOKENS_ACROSS {
        return token_units_walk(toks, bytes);
    }
    token_units_in_runs(toks, bytes, TOKEN_RUN)
}

/// The unit a kind numbered `place` in the order kinds first come reads as, the
/// 256th and later as one.
fn unit_of_place(place: usize) -> u8 {
    u8::try_from(place.min(VALUES - 1)).expect("a place below 256")
}

/// The value of `tok`, one of the tokens of `bytes`, in a token reading: its
/// magnitude to twelve binary places.
fn magnitude_value(tok: &Token, bytes: &[u8]) -> i64 {
    let magnitude = f64::from(crate::magnitude::token_magnitude(tok.kind, &bytes[tok.start()..tok.end()]));
    (magnitude * f64::from(1u32 << MAGNITUDE_PLACES)).round() as i64
}

/// [`token_units`] read one token after another.
fn token_units_walk(toks: &[Token], bytes: &[u8]) -> (Vec<u8>, Vec<i64>) {
    let mut numbered: Vec<u32> = Vec::new();
    let mut units = Vec::new();
    let mut values = Vec::new();
    for tok in toks.iter().filter(|t| t.is_significant()) {
        let code = tok.kind.code();
        let place = match numbered.iter().position(|&c| c == code) {
            Some(place) => place,
            None => {
                numbered.push(code);
                numbered.len() - 1
            }
        };
        units.push(unit_of_place(place));
        values.push(magnitude_value(tok, bytes));
    }
    (units, values)
}

/// A run of tokens as it is read: where its units and values go, the kind of each
/// significant token by its code, and the kinds of the run in the order they
/// first come.
struct TokenRun<'v> {
    units: &'v mut [u8],
    values: &'v mut [i64],
    codes: Vec<u16>,
    firsts: Vec<u16>,
}

/// [`token_units`] read in runs of `run_len` tokens across the cores: each run's
/// tokens make their values and find the kinds among them, the kinds of the
/// runs are numbered in order, and each run then reads its units from its kinds.
fn token_units_in_runs(toks: &[Token], bytes: &[u8], run_len: usize) -> (Vec<u8>, Vec<i64>) {
    use flynnel::sched::par_iter::{collect_indexed, for_each_chunk_indexed_min_leaf};

    if toks.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let runs = toks.len().div_ceil(run_len);
    let of_run = |r: usize| &toks[r * run_len..((r + 1) * run_len).min(toks.len())];
    // A run's tokens count as its items; past a u32 the count only sizes how the
    // work is shared.
    let plan = |cost: u32| flynnel::JobPlan::set_profile(0, runs.min(u32::MAX as usize) as u32, flynnel::DispatchProfile::Streaming).with_cost_ns_per_elem(cost);
    let held: Vec<usize> = collect_indexed(&plan(COUNT_RUN_NS), runs, 1, |r| of_run(r).iter().filter(|t| t.is_significant()).count());
    let mut units = vec![0u8; held.iter().sum()];
    let mut values = vec![0i64; units.len()];
    {
        let mut work: Vec<TokenRun<'_>> = Vec::with_capacity(runs);
        let (mut units_left, mut values_left) = (units.as_mut_slice(), values.as_mut_slice());
        for &count in &held {
            let (units, rest) = std::mem::take(&mut units_left).split_at_mut(count);
            units_left = rest;
            let (values, rest) = std::mem::take(&mut values_left).split_at_mut(count);
            values_left = rest;
            work.push(TokenRun { units, values, codes: Vec::with_capacity(count), firsts: Vec::new() });
        }
        for_each_chunk_indexed_min_leaf(&plan(VALUE_RUN_NS), &mut work, 1, |first, part| {
            for (k, run) in part.iter_mut().enumerate() {
                let mut seen: Vec<bool> = Vec::new();
                for (at, tok) in of_run(first + k).iter().filter(|t| t.is_significant()).enumerate() {
                    let code = u16::try_from(tok.kind.code()).expect("a kind's code fits 16 bits");
                    let place = usize::from(code);
                    if place >= seen.len() {
                        seen.resize(place + 1, false);
                    }
                    if !seen[place] {
                        seen[place] = true;
                        run.firsts.push(code);
                    }
                    run.codes.push(code);
                    run.values[at] = magnitude_value(tok, bytes);
                }
            }
        });
        // The kinds numbered in the order they first come in the runs.
        let mut unit_of: Vec<Option<u8>> = Vec::new();
        let mut numbered = 0usize;
        for run in &work {
            for &code in &run.firsts {
                let place = usize::from(code);
                if place >= unit_of.len() {
                    unit_of.resize(place + 1, None);
                }
                if unit_of[place].is_none() {
                    unit_of[place] = Some(unit_of_place(numbered));
                    numbered += 1;
                }
            }
        }
        for_each_chunk_indexed_min_leaf(&plan(UNIT_RUN_NS), &mut work, 1, |_, part| {
            for run in part.iter_mut() {
                for (unit, &code) in run.units.iter_mut().zip(&run.codes) {
                    *unit = unit_of[usize::from(code)].expect("every kind in a run is numbered");
                }
            }
        });
    }
    (units, values)
}

/// The units and values of the memory reading over an input's significant
/// tokens, as [`token_units`] reads them, with where each of the tokens starts,
/// by which a token's place among them is found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenUnits {
    /// Each significant token's unit: its kind, the kinds numbered in the order
    /// they first come and the 256th and later read as one.
    pub units: Vec<u8>,
    /// Each significant token's value: its magnitude to twelve binary places.
    pub values: Vec<i64>,
    /// Where each significant token starts among the input's bytes.
    pub starts: Vec<usize>,
}

impl TokenUnits {
    /// The token reading of the significant tokens of `toks`, a lex of `bytes`.
    #[must_use]
    pub fn read(toks: &[Token], bytes: &[u8]) -> TokenUnits {
        let (units, values) = token_units(toks, bytes);
        let starts = toks.iter().filter(|t| t.is_significant()).map(Token::start).collect();
        TokenUnits { units, values, starts }
    }

    /// The places of the significant tokens that start in the bytes
    /// `start..end`.
    #[must_use]
    pub fn places(&self, start: usize, end: usize) -> std::ops::Range<usize> {
        self.starts.partition_point(|&at| at < start)..self.starts.partition_point(|&at| at < end)
    }

    /// The place of the significant token that starts at byte `at`, where one
    /// does.
    #[must_use]
    pub fn place_of(&self, at: usize) -> Option<usize> {
        let place = self.starts.partition_point(|&first| first < at);
        (self.starts.get(place) == Some(&at)).then_some(place)
    }

    /// The fluctuation of the values at `places`, at those places.
    #[must_use]
    pub fn fluctuation(&self, places: std::ops::Range<usize>) -> Fluctuation {
        Fluctuation::of_values(places.start as u64, &self.values[places])
    }

    /// The bytes the reading takes.
    #[must_use]
    pub fn size(&self) -> usize {
        self.units.capacity() + self.values.capacity() * size_of::<i64>() + self.starts.capacity() * size_of::<usize>()
    }
}

/// What a token's memory reading takes from its input: the token reading of
/// the input's significant tokens, and the distance at which a token's pairs
/// are counted, one or more.
#[derive(Clone, Copy, Debug)]
pub struct MemoryCtx<'a> {
    /// The token reading of the input.
    pub units: &'a TokenUnits,
    /// The distance at which [`Pairs`] are counted.
    pub distance: usize,
}

/// What the input `bytes` remembers, over its bytes and over the significant
/// tokens of `toks`, its lex.
#[must_use]
pub fn read(bytes: &[u8], toks: &[Token]) -> MemoryReading {
    let (units, values) = token_units(toks, bytes);
    MemoryReading { bytes: dependence(bytes, Values::Bytes(bytes, 0), BYTE_DECAY_FROM), tokens: dependence(&units, Values::Made(&values, 0), TOKEN_DECAY_FROM) }
}

/// What the bytes `start..end` of the input `bytes` remember, over those bytes
/// and over the significant tokens of `units`, the input's token reading, that
/// start in them: the pairs counted again over the span's units, and the
/// fluctuation of the input's windows inside the span, read from the span's
/// units at their places in the input.
///
/// # Panics
///
/// Where `start..end` is not a span of `bytes`.
#[must_use]
pub fn read_span(bytes: &[u8], units: &TokenUnits, start: usize, end: usize) -> MemoryReading {
    let places = units.places(start, end);
    let token_fluctuation = if places.is_empty() { Fluctuation::identity() } else { units.fluctuation(places.clone()) };
    span_reading(&bytes[start..end], &Fluctuation::of_byte_span(bytes, start, end), &units.units[places], &token_fluctuation)
}

/// What each of `spans`, spans of the input `bytes`, remembers, as
/// [`read_span`] reads it over `units`, the input's token reading: the spans
/// read across the cores.
///
/// # Panics
///
/// Where one of `spans` is not a span of `bytes`.
#[must_use]
pub fn read_spans(bytes: &[u8], units: &TokenUnits, spans: &[(usize, usize)]) -> Vec<MemoryReading> {
    crate::filled::filled(spans.len(), 1, |first, slots| {
        for &(start, end) in &spans[first..first + slots.len()] {
            slots.push(read_span(bytes, units, start, end));
        }
    })
}

/// What `input` remembers, handed back to keep as long as the caller likes.
/// Through an [`Input`](crate::lattice::Input) it is the reading the input's
/// lattice keeps, made on the first ask over the lex the lattice keeps; over
/// bytes it is made for this call over a lex of them.
#[must_use]
pub fn read_in(input: &(impl crate::lattice::AsInput + ?Sized)) -> std::sync::Arc<MemoryReading> {
    use crate::lattice::input::sealed::{Given, Token as Asked};
    match crate::lattice::AsInput::given(input, Asked(())) {
        Given::Bytes(bytes) => std::sync::Arc::new(read(bytes, &crate::lattice::whole_lex(bytes))),
        Given::Input(input) => std::sync::Arc::clone(input.read().memory()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text of a few hundred bytes with repeats near and far.
    fn text() -> Vec<u8> {
        b"let total = count + 12; // the count so far\nlet count = total - 3;\nif total > count { print(total) }\n".repeat(3)
    }

    /// The fold of each unit of `values` from place `start`.
    fn folded(values: &[i64], start: u64) -> Fluctuation {
        values.iter().enumerate().fold(Fluctuation::empty(start), |run, (i, &v)| run.join(&Fluctuation::of(start + i as u64, v)))
    }

    /// `units` in the order splitmix64 draws, each draw made from its state as the
    /// counter steps on to it.
    fn shuffled_walk(units: &[u8]) -> Vec<u8> {
        let mut out = units.to_vec();
        let mut state = 0x5eed_u64;
        for i in (1..out.len()).rev() {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            let pick = usize::try_from((z ^ (z >> 31)) % (i as u64 + 1)).expect("a place below the units' count");
            out.swap(i, pick);
        }
        out
    }

    /// The fluctuation of `values` from their first unit, in one pass from the
    /// first value to the last that keeps no chunk: what reading in chunks is held
    /// to.
    fn of_values_walk(values: &[i64]) -> Fluctuation {
        let mut out = Fluctuation::empty(0);
        out.units = values.len() as u64;
        let mut waiting: [Option<Moments>; SCALES] = [None; SCALES];
        let base = scale(0) as usize;
        for (w, chunk) in values.chunks_exact(base).enumerate() {
            let mut window = Moments::default();
            for (t, &value) in chunk.iter().enumerate() {
                window = window.then(&Moments::of(t as u64, value));
            }
            out.squares[0].add(window.residual());
            out.windows[0] += 1;
            let mut k = 0;
            let mut index = w;
            while k + 1 < SCALES && index % 2 == 1 {
                let first = waiting[k].take().expect("the window before an odd one waits");
                window = first.then(&window.shifted(i128::from(scale(k))));
                k += 1;
                index /= 2;
                out.squares[k].add(window.residual());
                out.windows[k] += 1;
            }
            if k + 1 < SCALES || index % 2 == 0 {
                waiting[k] = Some(window);
            }
        }
        let whole = values.len() / base * base;
        let mut rest = Moments::default();
        for (t, &value) in values[whole..].iter().enumerate() {
            rest = rest.then(&Moments::of(t as u64, value));
        }
        for (k, ends) in out.ends.iter_mut().enumerate() {
            let size = scale(k) as usize;
            let from = values.len() / size * size;
            let mut tail = Moments::default();
            let mut place = 0i128;
            for (j, waiting) in waiting.iter().enumerate().take(k).rev() {
                if let Some(window) = waiting
                    && from + place as usize + (scale(j) as usize) <= whole
                    && (from as u64 + place as u64).is_multiple_of(scale(j))
                {
                    tail = tail.then(&window.shifted(place));
                    place += i128::from(scale(j));
                }
            }
            tail = tail.then(&rest.shifted(place));
            *ends = if values.len() < size { Ends::Inside(tail) } else { Ends::Across(Moments::default(), tail) };
        }
        out
    }

    /// Numbers drawn one after another, the same at every run.
    struct Numbers(u64);

    impl Numbers {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }

        /// `n` values, each from -`size` up to `size` less one.
        fn values(&mut self, n: usize, size: i64) -> Vec<i64> {
            (0..n).map(|_| (self.next() as i64).rem_euclid(2 * size) - size).collect()
        }

        /// `n` bytes.
        fn bytes(&mut self, n: usize) -> Vec<u8> {
            (0..n).map(|_| (self.next() & 0xff) as u8).collect()
        }
    }

    #[test]
    fn a_unit_that_names_the_next_tells_all_its_bits() {
        let units: Vec<u8> = (0..4000u32).map(|i| (i % 4) as u8).collect();
        let bits = information_at(&units, 1).expect("pairs");
        assert!((bits - 2.0).abs() < 0.01, "four values, each naming the next: {bits}");
        assert!(information_at(&shuffled_walk(&units), 1).expect("pairs") < 0.01, "shuffled, the next is no longer named");
        assert_eq!(chance_of(&units), information_at(&shuffled_walk(&units), 1), "the chance of one unit's order");
        assert_eq!(information_at(&units, 0), None);
        assert_eq!(information_at(&units[..3], 3), None, "three units have no pair three apart");
    }

    #[test]
    fn pairs_cut_at_every_place_count_as_the_whole() {
        let units = text();
        for distance in [1, 3, 8, 40] {
            let whole = Pairs::of(distance, &units);
            assert_eq!(whole.information(), information_at(&units, distance));
            for cut in 0..=units.len() {
                let joined = Pairs::of(distance, &units[..cut]).join(&Pairs::of(distance, &units[cut..]));
                assert_eq!(joined, whole, "distance {distance}, cut at {cut}");
            }
            assert_eq!(Pairs::empty(distance).join(&whole), whole);
            assert_eq!(whole.join(&Pairs::empty(distance)), whole);
        }
    }

    #[test]
    fn pairs_join_in_any_grouping() {
        let units = text();
        let distance = 9;
        for (a, b) in [(2, 5), (10, 11), (0, 30), (100, 290)] {
            let (x, y, z) = (Pairs::of(distance, &units[..a]), Pairs::of(distance, &units[a..b]), Pairs::of(distance, &units[b..]));
            assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)), "cuts at {a} and {b}");
            assert_eq!(x.join(&y).join(&z), Pairs::of(distance, &units), "cuts at {a} and {b}");
        }
    }

    #[test]
    fn a_fluctuation_cut_at_every_place_reads_as_the_whole() {
        let values = byte_values(&text());
        let whole = folded(&values, 0);
        for cut in 0..=values.len() {
            let joined = folded(&values[..cut], 0).join(&folded(&values[cut..], cut as u64));
            assert_eq!(joined, whole, "cut at {cut}");
        }
        assert!(whole.windows[0] > 0 && whole.windows[3] > 0, "the text fills windows of 4 and of 32 units");
    }

    #[test]
    fn the_one_pass_fluctuation_is_the_fold() {
        let values = byte_values(&text());
        for len in [0, 1, 3, 4, 5, 31, 32, 33, 64, 100, values.len()] {
            assert_eq!(Fluctuation::of_values(0, &values[..len]), folded(&values[..len], 0), "{len} values");
        }
    }

    #[test]
    fn the_one_pass_fluctuation_from_any_place_is_the_fold() {
        let values = byte_values(&text());
        // Every place a span can start at within the windows of 4 to 128
        // units, and places just short of and at a boundary of the largest
        // window, each with spans that end inside, at and past boundaries.
        let largest = scale(SCALES - 1);
        let starts = (0..=130u64).chain([largest - 70, largest - 4, largest - 1, largest, largest + 3, 3 * largest - 33]);
        for start in starts {
            for len in [1, 2, 3, 4, 5, 7, 8, 9, 31, 32, 33, 64, 65, 100, 127, 128, 129, values.len()] {
                let len = len.min(values.len());
                let span = &values[..len];
                assert_eq!(Fluctuation::of_values(start, span), folded(span, start), "{len} values from {start}");
            }
        }
    }

    #[test]
    fn values_with_no_memory_read_near_a_half_and_a_walk_far_above() {
        let mut state = 7u64;
        let noise: Vec<i64> = (0..1 << 16)
            .map(|_| {
                state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = state;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                ((z ^ (z >> 31)) % 256) as i64 - 128
            })
            .collect();
        let random = Fluctuation::of_values(0, &noise).hurst().expect("enough windows");
        assert!((random.exponent - 0.5).abs() < 0.08, "random values: {random:?}");
        let mut level = 0i64;
        let walk: Vec<i64> = noise
            .iter()
            .map(|&step| {
                level += step;
                level
            })
            .collect();
        let walked = Fluctuation::of_values(0, &walk).hurst().expect("enough windows");
        assert!(walked.exponent > 1.3, "a random walk: {walked:?}");
    }

    #[test]
    fn a_whole_input_reads_both_kinds_of_unit() {
        let bytes = text().repeat(20);
        let toks = crate::lexer::lex(&bytes);
        let memory = read(&bytes, &toks);
        assert_eq!(memory.bytes.units, bytes.len() as u64);
        let significant = toks.iter().filter(|t| t.is_significant()).count() as u64;
        assert_eq!(memory.tokens.units, significant);
        let distances: Vec<u64> = memory.bytes.information.iter().map(|&(d, _bits)| d).collect();
        assert_eq!(distances[0], 1);
        assert!(distances.iter().all(|&d| d * 4 <= bytes.len() as u64));
        assert!(memory.bytes.remembers.is_some_and(|d| d >= 64), "the text repeats: {:?}", memory.bytes.remembers);
        assert!(memory.bytes.hurst.is_some() && memory.tokens.decay.is_some());
        let short = read(b"abc", &crate::lexer::lex(b"abc"));
        assert!(short.bytes.information.is_empty() && short.bytes.hurst.is_none() && short.bytes.remembers.is_none());
    }

    #[test]
    fn a_drawn_place_is_the_one_the_counter_reaches() {
        for units in [2usize, 3, 17, 4096, 70_000] {
            let mut state = 0x5eed_u64;
            for at in (1..units).rev() {
                state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = state;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                assert_eq!(drawn(units, at), (z ^ (z >> 31)) % (at as u64 + 1), "{units} units, the one at {at}");
            }
        }
    }

    #[test]
    fn the_chance_of_an_order_is_the_count_of_its_neighbors() {
        let mut numbers = Numbers(11);
        for units in [0usize, 1, 2, 3, 4, 100, 1000, SHUFFLE_ACROSS - 1, SHUFFLE_ACROSS, SHUFFLE_ACROSS + 1] {
            let bytes = numbers.bytes(units);
            assert_eq!(chance_of(&bytes), information_at(&shuffled_walk(&bytes), 1), "{units} units");
        }
        assert_eq!(chance_of(&[7, 7, 7, 7, 8]), information_at(&shuffled_walk(&[7, 7, 7, 7, 8]), 1), "a few units of two kinds");
    }

    #[test]
    fn a_window_of_four_reads_the_same_by_either_sum() {
        let mut numbers = Numbers(3);
        for size in [1i64, 128, 1 << 16, (1 << 24) - 1] {
            for _ in 0..200 {
                let values: [i64; 4] = std::array::from_fn(|_| numbers.values(1, size)[0]);
                let walked = values.iter().enumerate().fold(Moments::default(), |window, (t, &value)| window.then(&Moments::of(t as u64, value)));
                assert_eq!(Moments::of_four(&values, true), walked, "{values:?}");
                assert_eq!(Moments::of_four(&values, false), walked, "{values:?}");
            }
        }
    }

    #[test]
    fn a_fluctuation_read_in_chunks_is_the_one_read_in_one_pass() {
        let mut numbers = Numbers(5);
        for len in [0, 1, 3, 4, 5, 31, 32, 33, 64, 100, 1023, 1024, 1025, CHUNK_UNITS - 1, CHUNK_UNITS, CHUNK_UNITS + 1, 2 * CHUNK_UNITS + 5, 3 * CHUNK_UNITS - 2] {
            for size in [128i64, 1 << 23, 1 << 30] {
                let values = numbers.values(len, size);
                assert_eq!(Fluctuation::of_values(0, &values), of_values_walk(&values), "{len} values of up to {size}");
            }
            let bytes = numbers.bytes(len);
            assert_eq!(Fluctuation::of_byte_span(&bytes, 0, len), of_values_walk(&byte_values(&bytes)), "{len} bytes");
            assert_eq!(Fluctuation::of_byte_span(&bytes, 0, len), Fluctuation::of_values(0, &byte_values(&bytes)), "{len} bytes read as values");
        }
        let long = numbers.values(FLUCTUATION_ACROSS + 9, 1 << 20);
        assert_eq!(Fluctuation::of_values(0, &long), of_values_walk(&long), "the values are read across the cores");
        let long = numbers.bytes(FLUCTUATION_ACROSS + 70_001);
        assert_eq!(Fluctuation::of_byte_span(&long, 0, long.len()), of_values_walk(&byte_values(&long)), "the bytes are read across the cores");
    }

    /// From any place, values read in chunks, across the cores or one after
    /// another, read as the one pass over them all from the same place.
    #[test]
    fn a_fluctuation_read_in_chunks_from_any_place_is_the_one_read_in_one_pass() {
        let mut numbers = Numbers(13);
        let chunk = CHUNK_UNITS as u64;
        for start in [1u64, 3, 4, chunk - 1, chunk, chunk + 5, 5 * chunk - 7, (1 << 23) - 9] {
            for len in [1, 5, CHUNK_UNITS - 3, CHUNK_UNITS + 2, 2 * CHUNK_UNITS + 9] {
                for size in [128i64, 1 << 30] {
                    let values = numbers.values(len, size);
                    let small = values.iter().all(|value| value.unsigned_abs() < SMALL_VALUES);
                    let pass = Fluctuation::of_part(start, len, small, |i| values[i]);
                    assert_eq!(Fluctuation::of_values(start, &values), pass, "{len} values of up to {size} from {start}");
                    let read = |at: u64, from: usize, to: usize| Fluctuation::of_part(at, to - from, small, |i| values[from + i]);
                    assert_eq!(Fluctuation::of_chunks_by(start, len, true, read), pass, "{len} values of up to {size} from {start}, across the cores");
                }
            }
        }
    }

    #[test]
    fn a_part_reads_as_the_fold_of_its_units_wherever_it_starts() {
        let mut numbers = Numbers(9);
        for start in [0u64, 7, CHUNK_UNITS as u64, 5 * CHUNK_UNITS as u64 + 3, 8 * CHUNK_UNITS as u64, 1 << 25, (1 << 25) - 2] {
            for len in [0usize, 1, 4, 5, 77, 4096, 5000] {
                let values = numbers.values(len, 1 << 18);
                let part = Fluctuation::of_part(start, len, true, |at| values[at]);
                assert_eq!(part, folded(&values, start), "{len} values from {start}");
            }
        }
        // The fold of a whole chunk is slow, so a chunk read whole is held to its
        // first half read whole joined to the fold of the rest.
        let values = numbers.values(CHUNK_UNITS, 100);
        let start = 3 * CHUNK_UNITS as u64;
        let whole = Fluctuation::of_part(start, CHUNK_UNITS, true, |at| values[at]);
        let halves = Fluctuation::of_part(start, CHUNK_UNITS / 2, true, |at| values[at]).join(&folded(&values[CHUNK_UNITS / 2..], start + (CHUNK_UNITS / 2) as u64));
        assert_eq!(whole, halves, "a chunk and its halves joined");
    }

    #[test]
    fn the_token_units_read_in_runs_are_the_ones_read_in_one_walk() {
        use crate::custom::{Precedence, ShapeSet};
        let text = b"let total = count + 12; // 2024-03-01 the count so far, 3.5kg of it\nfor i in 0..7 { f(1.5e3, \"x\", 0xff) }\n".repeat(80);
        let mut shapes = ShapeSet::new();
        shapes.declare("order = `[A-Z]{3}-[0-9]{4}`", Precedence::Before).expect("declares");
        let mut declared = text.clone();
        declared.extend_from_slice(b"ABC-1234 then DEF-5678 and more\n".repeat(50).as_slice());
        for (bytes, toks) in [
            (text.clone(), crate::lexer::lex(&text)),
            (declared.clone(), crate::lexer::lex_with_shapes(&declared, &crate::lexer::blob_runs(&declared), &shapes, 0)),
            (Vec::new(), Vec::new()),
        ] {
            let walked = token_units_walk(&toks, &bytes);
            for run_len in [1usize, 2, 7, 64, 1000, 100_000] {
                assert_eq!(token_units_in_runs(&toks, &bytes, run_len), walked, "{} tokens, {run_len} to a run", toks.len());
            }
            assert_eq!(token_units(&toks, &bytes), walked, "{} tokens", toks.len());
        }
    }

    #[test]
    fn a_token_is_found_at_its_place_by_its_first_byte() {
        let bytes = text();
        let toks = crate::lexer::lex(&bytes);
        let units = TokenUnits::read(&toks, &bytes);
        let significant: Vec<&Token> = toks.iter().filter(|t| t.is_significant()).collect();
        assert_eq!(units.starts.len(), significant.len());
        for (place, tok) in significant.iter().enumerate() {
            assert_eq!(units.place_of(tok.start()), Some(place), "the token at byte {}", tok.start());
            assert_eq!(units.places(tok.start(), tok.start() + 1), place..place + 1);
        }
        for tok in toks.iter().filter(|t| !t.is_significant()) {
            assert_eq!(units.place_of(tok.start()), None, "whitespace at byte {} has no place", tok.start());
        }
        assert_eq!(units.places(0, bytes.len()), 0..significant.len());
        assert_eq!((units.units.clone(), units.values.clone()), token_units(&toks, &bytes));
    }

    #[test]
    fn the_memory_readings_are_monoids_over_tokens() {
        let bytes = text();
        let toks = crate::lexer::lex(&bytes);
        let units = TokenUnits::read(&toks, &bytes);
        let ctx = AxisCtx { memory: Some(MemoryCtx { units: &units, distance: 2 }), ..AxisCtx::new(&bytes) };
        let significant: Vec<(usize, &Token)> = toks.iter().enumerate().filter(|(_, t)| t.is_significant()).collect();
        let fluctuation = |k: usize| Fluctuation::of_token(significant[k].0, significant[k].1, &ctx);
        let pairs = |k: usize| Pairs::of_token(significant[k].0, significant[k].1, &ctx);
        for x in [fluctuation(0), fluctuation(0).combine(&fluctuation(1)), Fluctuation::identity()] {
            assert_eq!(Fluctuation::identity().combine(&x), x);
            assert_eq!(x.combine(&Fluctuation::identity()), x);
        }
        assert_eq!(fluctuation(0).combine(&fluctuation(1)).combine(&fluctuation(2)), fluctuation(0).combine(&fluctuation(1).combine(&fluctuation(2))));
        for x in [pairs(0), pairs(0).combine(&pairs(1)).combine(&pairs(2)), Pairs::empty(2), Pairs::identity()] {
            assert_eq!(Pairs::identity().combine(&x), x);
            assert_eq!(x.combine(&Pairs::identity()), x);
        }
        assert_eq!(pairs(0).combine(&pairs(1)).combine(&pairs(2)), pairs(0).combine(&pairs(1).combine(&pairs(2))));
        assert_eq!(pairs(0).combine(&pairs(1)).combine(&pairs(2)), Pairs::of(2, &units.units[..3]));
        let bare = AxisCtx::new(&bytes);
        assert_eq!(Fluctuation::of_token(significant[0].0, significant[0].1, &bare), Fluctuation::identity(), "no token reading, no unit");
        assert_eq!(Pairs::of_token(significant[0].0, significant[0].1, &bare), Pairs::identity(), "no token reading, no unit");
    }

    /// Over the significant tokens, the fold of every token's reading, its run
    /// read in one pass, and any cut of it joined again read the same.
    #[test]
    fn the_token_rung_reads_the_same_cut_at_every_token() {
        let bytes = text().repeat(4);
        let toks = crate::lexer::lex(&bytes);
        let units = TokenUnits::read(&toks, &bytes);
        assert!(units.units.len() > 100, "the text holds tokens");
        for distance in [1, 3, 8] {
            let ctx = AxisCtx { memory: Some(MemoryCtx { units: &units, distance }), ..AxisCtx::new(&bytes) };
            let whole_fluctuation = Fluctuation::of_values(0, &units.values);
            let whole_pairs = Pairs::of(distance, &units.units);
            let (mut fluctuation, mut pairs) = (Fluctuation::identity(), Pairs::identity());
            for cut in 0..=toks.len() {
                assert_eq!(fluctuation.combine(&Fluctuation::of_run(cut, &toks[cut..], &ctx)), whole_fluctuation, "the fluctuation cut at token {cut}, distance {distance}");
                assert_eq!(pairs.combine(&Pairs::of_run(cut, &toks[cut..], &ctx)), whole_pairs, "the pairs cut at token {cut}, distance {distance}");
                assert_eq!(Fluctuation::of_run(0, &toks[..cut], &ctx), fluctuation, "the fluctuation of a run read in one pass is its fold, to token {cut}");
                assert_eq!(Pairs::of_run(0, &toks[..cut], &ctx), pairs, "the pairs of a run counted in one pass are its fold, to token {cut}");
                if let Some(tok) = toks.get(cut) {
                    fluctuation.absorb(&Fluctuation::of_token(cut, tok, &ctx));
                    pairs.absorb(&Pairs::of_token(cut, tok, &ctx));
                }
            }
            assert_eq!(fluctuation, whole_fluctuation, "the fold of every token's fluctuation");
            assert_eq!(pairs, whole_pairs, "the fold of every token's pairs");
        }
    }

    /// Over the bytes, the fluctuation of any cut joined again is the whole one,
    /// each part read at its place in the input.
    #[test]
    fn the_byte_rung_reads_the_same_cut_at_every_byte() {
        let bytes = text();
        let whole = Fluctuation::of_byte_span(&bytes, 0, bytes.len());
        assert_eq!(whole, folded(&byte_values(&bytes), 0));
        for cut in 0..=bytes.len() {
            assert_eq!(Fluctuation::of_byte_span(&bytes, 0, cut).join(&Fluctuation::of_byte_span(&bytes, cut, bytes.len())), whole, "cut at byte {cut}");
        }
    }

    /// Over the supertokens, each tile's readings are those of the units that
    /// start in it, and the tiles joined in order read as the whole input.
    #[test]
    fn the_supertoken_rung_reads_its_tiles_as_the_whole() {
        let bytes = text().repeat(4);
        let toks = crate::lexer::lex(&bytes);
        let units = TokenUnits::read(&toks, &bytes);
        let tiles = crate::supertoken::supertokens_from(&toks, &bytes);
        assert!(tiles.len() > 4, "the text holds supertokens");
        let ctx = AxisCtx { memory: Some(MemoryCtx { units: &units, distance: 1 }), ..AxisCtx::new(&bytes) };
        let fluctuations: Vec<Fluctuation> = crate::profile::fold_tiles(&tiles, &toks, bytes.len(), &ctx);
        let pairs: Vec<Pairs> = crate::profile::fold_tiles(&tiles, &toks, bytes.len(), &ctx);
        let (mut joined_fluctuation, mut joined_pairs, mut joined_bytes) = (Fluctuation::identity(), Pairs::identity(), Fluctuation::identity());
        for (k, (start, end)) in crate::supertoken::tile_spans(&tiles, bytes.len()).enumerate() {
            let places = units.places(start, end);
            let own = if places.is_empty() { Fluctuation::identity() } else { units.fluctuation(places.clone()) };
            assert_eq!(fluctuations[k], own, "tile {k}, bytes {start}..{end}");
            let counted = if places.is_empty() { Pairs::identity() } else { Pairs::of(1, &units.units[places]) };
            assert_eq!(pairs[k], counted, "tile {k}, bytes {start}..{end}");
            joined_fluctuation.absorb(&fluctuations[k]);
            joined_pairs.absorb(&pairs[k]);
            joined_bytes.absorb(&Fluctuation::of_byte_span(&bytes, start, end));
        }
        assert_eq!(joined_fluctuation, Fluctuation::of_values(0, &units.values));
        assert_eq!(joined_pairs, Pairs::of(1, &units.units));
        assert_eq!(joined_bytes, Fluctuation::of_byte_span(&bytes, 0, bytes.len()));
    }

    #[test]
    fn a_span_reads_its_own_units_at_their_places() {
        let bytes = text().repeat(20);
        let toks = crate::lexer::lex(&bytes);
        let units = TokenUnits::read(&toks, &bytes);
        assert_eq!(read_span(&bytes, &units, 0, bytes.len()), read(&bytes, &toks), "the whole input reads as the input");
        for (start, end) in [(0, 0), (37, 1500), (1000, 1001), (64, 64 + 4096), (bytes.len() - 333, bytes.len())] {
            let part = read_span(&bytes, &units, start, end);
            let places = units.places(start, end);
            assert_eq!(part.bytes.units, (end - start) as u64);
            assert_eq!(part.bytes.information, informations(&bytes[start..end]), "bytes {start}..{end}");
            assert_eq!(part.bytes.hurst, Fluctuation::of_byte_span(&bytes, start, end).hurst(), "bytes {start}..{end}");
            assert_eq!(part.tokens.units, places.len() as u64);
            assert_eq!(part.tokens.information, informations(&units.units[places.clone()]), "tokens of {start}..{end}");
            assert_eq!(part.tokens.chance, chance_of(&units.units[places.clone()]).map_or(0.0, |bits| bits.max(0.0)), "tokens of {start}..{end}");
            assert_eq!(part.tokens.hurst, Fluctuation::of_values(places.start as u64, &units.values[places]).hurst(), "tokens of {start}..{end}");
        }
    }

    /// The round `TREX_ROUND` names, for a timing a runner calls once a round.
    fn round() -> usize {
        std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count")
    }

    /// The bytes a timing reads: the file `TREX_MEMORY_FILE` names, cut to
    /// `most` bytes, or `most` bytes drawn where it names none.
    fn timed_bytes(most: usize) -> Vec<u8> {
        match std::env::var_os("TREX_MEMORY_FILE") {
            Some(path) => {
                let mut bytes = std::fs::read(path).expect("the file");
                bytes.truncate(most);
                bytes
            }
            None => Numbers(1).bytes(most),
        }
    }

    /// Runs each of `arms` once, in the order `round` rotates, and prints each
    /// one's milliseconds as `arm<TAB><cell> <its label><TAB><ms>`.
    fn time_arms(round: usize, cell: &str, arms: &[(&str, &dyn Fn())]) {
        for k in 0..arms.len() {
            let (label, arm) = arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{cell} {label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// One round of where each part of a reading spends its time, one core against
    /// the cores, at sizes up to 16 MB, for a runner that calls it once a round and
    /// reads the box's load around each call: each part read on one core, on one
    /// core again as the control the choice of cores cannot reach, and across the
    /// cores, in an order the round `TREX_ROUND` rotates, each printing its
    /// milliseconds. In round 0 a line `found<TAB><size> tokens<TAB><n> tokens, <m>
    /// significant` comes before each size's, the tokens of its lex and the
    /// significant ones among them. The bytes are read from the file
    /// `TREX_MEMORY_FILE` names, or drawn where it names none.
    #[test]
    #[ignore = "a timing round over the file TREX_MEMORY_FILE names, by TREX_ROUND"]
    fn where_each_part_spends_its_time() {
        let round = round();
        let given = timed_bytes(1 << 24);
        for size in [1usize << 16, 1 << 17, 1 << 18, 1 << 19, 1 << 20, 1 << 22, 1 << 24].into_iter().filter(|&size| size <= given.len()) {
            let bytes = &given[..size];
            let toks = crate::lexer::lex(bytes);
            let token_values = token_units_walk(&toks, bytes).1;
            if round == 0 {
                println!("found\t{size} tokens\t{} tokens, {} significant", toks.len(), token_values.len());
            }
            let one_and_across = |part: &str, run: &dyn Fn(bool)| {
                let (one, across) = (|| run(false), || run(true));
                let arms: [(&str, &dyn Fn()); 3] = [("one core", &one), ("one core again", &one), ("across", &across)];
                time_arms(round, &format!("{size} {part}"), &arms);
            };
            one_and_across("chance", &|across| {
                std::hint::black_box(chance_of_by(bytes, across));
            });
            let read_bytes = |at: u64, from: usize, to: usize| {
                let part = &bytes[from..to];
                Fluctuation::of_part(at, part.len(), true, |i| i64::from(part[i]) - 128)
            };
            one_and_across("fluctuation of the bytes", &|across| {
                std::hint::black_box(Fluctuation::of_chunks_by(0, bytes.len(), across, read_bytes));
            });
            one_and_across("fluctuation of the token values", &|across| {
                std::hint::black_box(Fluctuation::of_chunks_by(0, token_values.len(), across, |at, from, to| {
                    let part = &token_values[from..to];
                    let small = part.iter().all(|value| value.unsigned_abs() < SMALL_VALUES);
                    Fluctuation::of_part(at, part.len(), small, |i| part[i])
                }));
            });
            for run_len in [1usize << 10, 1 << 12, 1 << 14] {
                one_and_across(&format!("token units, runs of {run_len}"), &|across| {
                    if across {
                        std::hint::black_box(token_units_in_runs(&toks, bytes, run_len));
                    } else {
                        std::hint::black_box(token_units_walk(&toks, bytes));
                    }
                });
            }
            let wide = || {
                std::hint::black_box(information_every(bytes, 1));
            };
            let narrow = || {
                std::hint::black_box(information_of(&narrow_counts(bytes, 1)));
            };
            let arms: [(&str, &dyn Fn()); 3] = [("64-bit cells", &wide), ("64-bit cells again", &wide), ("32-bit cells", &narrow)];
            time_arms(round, &format!("{size} information at one"), &arms);
            one_and_across("every distance", &|across| {
                std::hint::black_box(informations_in(bytes, across, PairTable::Every));
            });
        }
    }

    #[test]
    fn narrow_counts_read_as_wide_ones() {
        let mut numbers = Numbers(17);
        let bytes = numbers.bytes(3000);
        for distance in [1, 2, 9, 40] {
            assert_eq!(information_of(&narrow_counts(&bytes, distance)), information_at(&bytes, distance), "distance {distance}");
        }
    }

    /// Every distance's I(d) and the chance of `units`, their pairs held in
    /// `table`, as the bits of each reading.
    fn table_bits(units: &[u8], across: bool, table: PairTable) -> (Vec<(u64, u64)>, Option<u64>) {
        (informations_in(units, across, table).into_iter().map(|(d, bits)| (d, bits.to_bits())).collect(), chance_in(units, across, table).map(f64::to_bits))
    }

    #[test]
    fn every_table_reads_the_bits_of_the_full_one() {
        let mut numbers = Numbers(29);
        let text = text();
        let mut parts: Vec<Vec<u8>> = vec![
            Vec::new(),
            vec![7],
            vec![7, 7],
            vec![7, 8],
            vec![9; 40],
            b"abababababab".to_vec(),
            (0..=255u8).collect(),
            (0..=255u8).rev().cycle().take(3000).collect(),
        ];
        parts.extend([1usize, 2, 3, 5, 17, 64, 300, 1000, 5000].map(|n| numbers.bytes(n)));
        parts.extend([4usize, 9, 33, 100, text.len()].map(|n| text[..n].to_vec()));
        // Three values, and sixteen high ones, drawn at random.
        parts.push(numbers.bytes(2000).into_iter().map(|b| b % 3).collect());
        parts.push(numbers.bytes(2000).into_iter().map(|b| b | 0xf0).collect());
        for units in &parts {
            assert_eq!(table_bits(units, false, PairTable::Taken), table_bits(units, false, PairTable::Every), "{} units", units.len());
            if units.len() <= 300 {
                let placed = Placed::of(units);
                for distance in 1..units.len() {
                    assert_eq!(placed.information(distance).map(f64::to_bits), information_every(units, distance).map(f64::to_bits), "{} units at {distance}", units.len());
                }
            }
        }
        let units = numbers.bytes(5000);
        let every = table_bits(&units, false, PairTable::Every);
        for table in [PairTable::Every, PairTable::Taken] {
            assert_eq!(table_bits(&units, true, table), every, "across the cores, {table:?}");
        }
    }

    /// One round of where a part's pair count spends its time in each table, over
    /// parts the size of one supertoken's tile up to the whole input, for a runner
    /// that calls it once a round and reads the box's load around each call. A part's count
    /// is every distance's I(d) and the chance, across the cores where the reading
    /// takes them there. Each set of parts is read in the full table, in the full
    /// table again as the control the choice of table cannot reach, and in the
    /// table of the values taken, in an order the round `TREX_ROUND` rotates, each
    /// printing its milliseconds as `arm<TAB><units> <part> <table><TAB><ms>`. The parts are the tiles of the supertokens of the
    /// first 128 KiB, the parts of 2^6, 2^8, ... up to 2^22 units that cover at
    /// least the first 2^17 units, and the whole, of the bytes and of the
    /// significant tokens' units. In round 0 a line `found<TAB><units>
    /// <part><TAB><parts> parts` comes before each set's, and every table's bits
    /// are held to the full one's for each part. The bytes are read from the file
    /// `TREX_MEMORY_FILE` names, up to 16 MB, or drawn where it names none.
    #[test]
    #[ignore = "a timing round over the file TREX_MEMORY_FILE names, by TREX_ROUND"]
    fn where_a_part_count_spends_its_time() {
        const COVER: usize = 1 << 17;
        const TABLES: [PairTable; 2] = [PairTable::Every, PairTable::Taken];
        let round = round();
        let bytes = timed_bytes(1 << 24);
        let units = TokenUnits::read(&crate::lexer::lex(&bytes), &bytes);
        let head = &bytes[..bytes.len().min(COVER)];
        let supertokens = crate::supertoken::supertokens_from(&crate::lexer::lex(head), head);
        let tiles: Vec<(usize, usize)> = crate::supertoken::tile_spans(&supertokens, head.len()).collect();
        for (kind, all) in [("bytes", &bytes[..]), ("tokens", &units.units[..])] {
            let mut sets: Vec<(String, Vec<&[u8]>)> = Vec::new();
            sets.push((
                "tile".to_string(),
                tiles
                    .iter()
                    .map(|&(start, end)| match kind {
                        "bytes" => &bytes[start..end],
                        _ => &units.units[units.places(start, end)],
                    })
                    .collect(),
            ));
            for size in (6..=22).step_by(2).map(|k| 1usize << k).filter(|&size| size < all.len()) {
                sets.push((size.to_string(), all[..all.len().min(COVER.max(size))].chunks_exact(size).collect()));
            }
            sets.push(("whole".to_string(), vec![all]));
            // A part's count in `table`, across the cores where the reading
            // counts there, as the bits of each reading.
            let count = |units: &[u8], table: PairTable| {
                let distances = informations_in(units, units.len() >= INFORMATION_ACROSS, table);
                (distances.into_iter().map(|(d, bits)| (d, bits.to_bits())).collect::<Vec<_>>(), chance_in(units, units.len() >= SHUFFLE_ACROSS, table).map(f64::to_bits))
            };
            for (part, parts) in &sets {
                if round == 0 {
                    println!("found\t{kind} {part}\t{} parts", parts.len());
                    for &units in parts {
                        let every = count(units, PairTable::Every);
                        for table in TABLES {
                            assert_eq!(count(units, table), every, "{kind}, part of {part}, {} units, {table:?}", units.len());
                        }
                    }
                }
                let read = |table: PairTable| {
                    for &units in parts {
                        std::hint::black_box(count(units, table));
                    }
                };
                let (every, taken) = (|| read(PairTable::Every), || read(PairTable::Taken));
                let arms: [(&str, &dyn Fn()); 3] = [("Every", &every), ("Every again", &every), ("Taken", &taken)];
                time_arms(round, &format!("{kind} {part}"), &arms);
            }
        }
    }
}
