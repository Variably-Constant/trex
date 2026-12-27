//! The measured detectors: types read from the bytes' structure alone, each
//! by a rule measured on real data and ranked under
//! [`Strength::Measured`]. Raw pixel rows are read by their row period, a
//! headerless PCM stream by the smoothness of the samples each layout
//! decodes, machine code by its byte model, random bytes by a histogram as
//! flat as random bytes give, and, in text, a log by its templates. Text
//! decoded from UTF-16 is read as text, or as data that was decoded, by a
//! fused reading of its profile ([`decoded_reads_as_text`]).
//!
//! The readings are public so that `examples/measure_detectors.rs` measures
//! the same statistics the detectors apply, over the corpus and the real
//! data of the host it runs on; the thresholds below carry the numbers that
//! run gave, each stated where it is used.

use crate::set_once::SetOnce;

use crate::detect::{Category, DetectedType, Field, Strength};
use crate::token::TokenKind;

/// The byte histogram of an input, and the histogram of each of its four
/// byte lanes, byte `i` in lane `i mod 4`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Histogram {
    pub counts: [u64; 256],
    pub lanes: [[u64; 256]; 4],
    pub n: usize,
}

impl Histogram {
    /// The length from which [`Histogram::of`] fills the lanes alone and adds
    /// them into the whole. Under it each byte is counted twice, since the
    /// adding is 768 sums whatever the length: over prose and a log the lanes
    /// alone took 1.03 of the twice-counted form's time at 128 bytes, 0.86 at
    /// 256, 0.52 at 2 KB and 0.42 at 64 KB.
    const LANES_ALONE_FROM: usize = 256;

    #[must_use]
    pub fn of(bytes: &[u8]) -> Histogram {
        if bytes.len() < Self::LANES_ALONE_FROM { Self::counted_twice(bytes) } else { Self::from_the_lanes(bytes) }
    }

    /// The histogram with each byte counted in the whole and in its lane.
    fn counted_twice(bytes: &[u8]) -> Histogram {
        let mut counts = [0u64; 256];
        let mut lanes = [[0u64; 256]; 4];
        for (i, &c) in bytes.iter().enumerate() {
            counts[usize::from(c)] += 1;
            lanes[i & 3][usize::from(c)] += 1;
        }
        Histogram { counts, lanes, n: bytes.len() }
    }

    /// The histogram with each byte counted in its lane alone, four bytes a
    /// step, each into its own table, and the whole as the lanes added.
    fn from_the_lanes(bytes: &[u8]) -> Histogram {
        let mut lanes = [[0u64; 256]; 4];
        let (fours, rest) = bytes.as_chunks::<4>();
        for four in fours {
            lanes[0][usize::from(four[0])] += 1;
            lanes[1][usize::from(four[1])] += 1;
            lanes[2][usize::from(four[2])] += 1;
            lanes[3][usize::from(four[3])] += 1;
        }
        for (lane, &c) in lanes.iter_mut().zip(rest) {
            lane[usize::from(c)] += 1;
        }
        let counts = std::array::from_fn(|value| lanes[0][value] + lanes[1][value] + lanes[2][value] + lanes[3][value]);
        Histogram { counts, lanes, n: bytes.len() }
    }

    /// The Shannon entropy in bits a byte.
    #[must_use]
    pub fn entropy(&self) -> f64 {
        if self.n == 0 {
            return 0.0;
        }
        let total = self.n as f64;
        self.counts
            .iter()
            .filter(|&&c| c > 0)
            .map(|&c| {
                let p = c as f64 / total;
                -p * p.log2()
            })
            .sum()
    }

    /// The chi-square statistic of the histogram against a flat one: the sum
    /// over the 256 values of the squared difference from the expected count
    /// over the expected count. Random bytes give about 255, one for each
    /// degree of freedom, whatever the length.
    #[must_use]
    pub fn chi_square(&self) -> f64 {
        if self.n == 0 {
            return 0.0;
        }
        let expected = self.n as f64 / 256.0;
        self.counts.iter().map(|&c| (c as f64 - expected).powi(2) / expected).sum()
    }

    /// The share of the bytes that are foreign control bytes, as
    /// [`foreign_control`] reads them, the statistic
    /// [`TEXT_CONTROL_CEILING`] bounds.
    #[must_use]
    pub fn control_share(&self) -> f64 {
        if self.n == 0 {
            return 0.0;
        }
        let controls: u64 = (0u8..0x20).filter(|&b| foreign_control(b)).map(|b| self.counts[usize::from(b)]).sum();
        controls as f64 / self.n as f64
    }
}

/// One block of the autocorrelation, in values; the lags one pass measures
/// reach half of it.
pub const BLOCK: usize = 1 << 16;

/// A value the autocorrelation reads: a byte, or the mean of several.
pub trait Sample: Copy + Send + Sync {
    fn value(self) -> f64;
}

impl Sample for u8 {
    fn value(self) -> f64 {
        f64::from(self)
    }
}

impl Sample for f32 {
    fn value(self) -> f64 {
        f64::from(self)
    }
}

/// The most runs of consecutive blocks that [`autocorrelation`] adds
/// separately: one spectrum is kept for each run until the runs are added,
/// and the runs are fixed by the input's length alone, so the spectra kept
/// and the order in which they are added are the same however many cores
/// share the work and however it is divided among them.
const RUNS: usize = 64;

/// The autocorrelation of `values` at lags `0..=max_lag`, normalized so lag
/// zero is one: over blocks of `block` values, each centered on its own
/// mean, the sum of the products at each lag, over the sum of the squares.
/// Each block's power spectrum comes from a transform, the blocks across
/// cores in at most 64 runs of consecutive blocks, fixed by the length of
/// `values`: a run's spectra are added bin by bin in the blocks' order, then
/// the runs' sums in the runs' order, and one inverse transform gives every
/// lag's sum. A lag of a block's length or more is zero.
#[must_use]
pub fn autocorrelation<T: Sample>(values: &[T], block: usize, max_lag: usize) -> Vec<f64> {
    let max_lag = max_lag.min(values.len() / 2);
    let blocks = values.len().div_ceil(block);
    if blocks == 0 {
        return vec![0.0; max_lag + 1];
    }
    // The first block is the longest; every block is transformed at the
    // length it takes, padded with zeros to twice its length or more, so no
    // lag under it wraps and the blocks' spectra add bin by bin.
    let longest = block.min(values.len());
    let points = (2 * longest).next_power_of_two().max(8) / 2;
    // Run `r` of `runs` is the blocks from `r * blocks / runs` up to
    // `(r + 1) * blocks / runs`.
    let runs = blocks.min(RUNS);
    let mut powers: Vec<Option<Vec<f64>>> = (0..runs).map(|_| None).collect();
    // A block's transform and power take about 6 ns a value, and a run as
    // long as its blocks together; the plan divides the runs among the cores
    // by that cost. On one core of a Ryzen 9 7900X at x86-64-v4: 3.4 ns at
    // 4,096 values, 5.7 at BLOCK and 6.9 at twice it.
    let run_cost = (block as u64).saturating_mul(6).saturating_mul(blocks.div_ceil(runs) as u64);
    let cost = u32::try_from(run_cost.min(u64::from(u32::MAX))).expect("clamped to u32");
    let leaves = u32::try_from(runs).expect("at most RUNS runs");
    let plan = flynnel::JobPlan::set_profile(0, leaves, flynnel::DispatchProfile::PortBound).with_cost_ns_per_elem(cost);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut powers, 1, |base, chunk| {
        let mut scratch = [vec![0.0f64; points], vec![0.0f64; points], vec![0.0f64; points], vec![0.0f64; points]];
        for (k, kept) in chunk.iter_mut().enumerate() {
            let run = base + k;
            let mut power = vec![0.0f64; points + 1];
            for at in run * blocks / runs..(run + 1) * blocks / runs {
                let start = at * block;
                let end = (start + block).min(values.len());
                block_power(&values[start..end], &mut scratch, &mut power);
            }
            *kept = Some(power);
        }
    });
    let mut total = vec![0.0f64; points + 1];
    for power in powers.into_iter().flatten() {
        for (t, p) in total.iter_mut().zip(&power) {
            *t += p;
        }
    }
    let (mut xr, mut xi) = (vec![0.0f64; points], vec![0.0f64; points]);
    let (mut out_re, mut out_im) = (vec![0.0f64; points], vec![0.0f64; points]);
    // A point holds two lags, and a lag past the longest block is not read.
    let needed = max_lag.min(longest - 1) / 2 + 1;
    crate::fft_simd::packed_lags_of_power(&total, needed, &mut xr, &mut xi, &mut out_re, &mut out_im);
    let scale = 1.0 / points as f64;
    let sums: Vec<f64> = (0..=max_lag)
        .map(|lag| {
            if lag >= longest {
                0.0
            } else if lag % 2 == 0 {
                out_re[lag / 2] * scale
            } else {
                out_im[lag / 2] * scale
            }
        })
        .collect();
    let energy = sums[0];
    if energy <= f64::EPSILON {
        return vec![0.0; max_lag + 1];
    }
    sums.iter().map(|s| s / energy).collect()
}

/// Adds one block's power spectrum into `power`, by a transform of the block
/// centered on its mean and padded with zeros to twice the arrays' length: its
/// real values are packed two per point, in order, into the first two arrays
/// of `scratch`, and the transform is made in the last two. All four have the
/// same length, at least one point per value of the block.
fn block_power<T: Sample>(block: &[T], scratch: &mut [Vec<f64>; 4], power: &mut [f64]) {
    if block.is_empty() {
        return;
    }
    let [xr, xi, re, im] = scratch;
    let mean = block.iter().map(|v| v.value()).sum::<f64>() / block.len() as f64;
    let (pairs, rest) = block.as_chunks::<2>();
    for ((x, y), [a, b]) in xr.iter_mut().zip(xi.iter_mut()).zip(pairs) {
        (*x, *y) = (a.value() - mean, b.value() - mean);
    }
    xr[pairs.len()..].fill(0.0);
    xi[pairs.len()..].fill(0.0);
    if let [last] = rest {
        xr[pairs.len()] = last.value() - mean;
    }
    crate::fft_simd::add_packed_power(xr, xi, re, im, power);
}

/// An in-place radix-2 transform of a power-of-two length, scaled by the
/// length when inverse: the same bits on every instruction-set rung, its
/// twiddles and bit-reversal swaps planned once for each size and direction.
///
/// # Panics
///
/// Where `re` has two or more values and their count is not a power of two,
/// or `im` has fewer values than `re`.
pub fn fft(re: &mut [f64], im: &mut [f64], inverse: bool) {
    crate::fft_simd::transform(re, im, inverse);
}

/// The Pearson correlation between each value and the next.
#[must_use]
pub fn lag1(values: impl Iterator<Item = f64>) -> f64 {
    let (mut m, mut sa, mut sb, mut saa, mut sbb, mut sab) = (0usize, 0.0, 0.0, 0.0, 0.0, 0.0);
    let mut prev: Option<f64> = None;
    for x in values {
        if let Some(a) = prev {
            m += 1;
            sa += a;
            sb += x;
            saa += a * a;
            sbb += x * x;
            sab += a * x;
        }
        prev = Some(x);
    }
    if m < 2 {
        return 0.0;
    }
    let m = m as f64;
    let denominator = ((m * saa - sa * sa) * (m * sbb - sb * sb)).sqrt();
    if denominator <= f64::EPSILON { 0.0 } else { (m * sab - sa * sb) / denominator }
}

/// The correlation of `bytes` with itself `lag` bytes on, centered on the
/// whole input's mean and normalized by its variance.
#[must_use]
pub fn correlation_at(bytes: &[u8], lag: usize) -> f64 {
    if lag == 0 || lag >= bytes.len() {
        return 0.0;
    }
    let n = bytes.len() as i128;
    let (sum, squares) = crate::span_simd::byte_sums(bytes);
    // The energy n times over, and the products n squared times over, both
    // exact: the bytes' own sums and the lag's, no rounding until the ratio.
    let energy = n * i128::from(squares) - i128::from(sum) * i128::from(sum);
    if energy == 0 {
        return 0.0;
    }
    let products = centered_products(bytes, lag, sum);
    products as f64 / (n * energy) as f64
}

/// The sum of the bytes and the sum of their squares, one byte per step: the
/// reference against which [`crate::span_simd::byte_sums`] is checked.
#[cfg(test)]
pub(crate) fn byte_sums_a_byte_a_step(bytes: &[u8]) -> (u64, u64) {
    bytes.iter().fold((0u64, 0u64), |(s, q), &b| (s + u64::from(b), q + u64::from(b) * u64::from(b)))
}

/// The sum of the products of each byte and the byte `lag` on, one byte per
/// step: the reference against which [`crate::span_simd::lagged_products`] is
/// checked.
#[cfg(test)]
pub(crate) fn lagged_products_a_byte_a_step(bytes: &[u8], lag: usize) -> u64 {
    bytes.iter().zip(&bytes[lag..]).map(|(&a, &b)| u64::from(a) * u64::from(b)).sum()
}

/// The sum over `i` of `(x[i] - m) * (x[i + lag] - m)`, `m` the bytes' mean
/// `sum / n`, times `n` squared, exactly: `n^2` times the lagged products,
/// less `n * sum` times the sums of the products' leading and trailing bytes,
/// plus the products' count times `sum` squared. Zero where `lag` reaches the
/// end.
fn centered_products(bytes: &[u8], lag: usize, sum: u64) -> i128 {
    let n = bytes.len();
    if lag >= n {
        return 0;
    }
    let products = crate::span_simd::lagged_products(bytes, lag);
    let ((tail, _), (head, _)) = (crate::span_simd::byte_sums(&bytes[n - lag..]), crate::span_simd::byte_sums(&bytes[..lag]));
    let (leading, trailing) = (i128::from(sum - tail), i128::from(sum - head));
    let (n, sum) = (n as i128, i128::from(sum));
    n * n * i128::from(products) - n * sum * (leading + trailing) + (n - lag as i128) * sum * sum
}

/// [`autocorrelation`] of bytes at lags `0..=max_lag` computed directly and
/// exactly rather than by transform, for a few lags: over blocks of `block`
/// bytes, each centered on its own mean, the sum of the products at each
/// lag from the bytes' integer sums, over the sum of the squares. The
/// blocks are read across cores and summed in their order, so the answer
/// is the same however many there are.
#[must_use]
pub fn lag_autocorrelation(bytes: &[u8], block: usize, max_lag: usize) -> Vec<f64> {
    let max_lag = max_lag.min(bytes.len() / 2);
    let blocks = bytes.len().div_ceil(block);
    if blocks == 0 {
        return vec![0.0; max_lag + 1];
    }
    let mut sums: Vec<Vec<f64>> = vec![Vec::new(); blocks];
    // Each lag of a block costs, per byte, what the products at one lag cost
    // on this CPU's rung.
    let ps = (block * (max_lag + 1)) as u64 * crate::span_simd::lagged_products_ps_a_byte();
    let cost = u32::try_from((ps / 1000).min(u64::from(u32::MAX))).expect("clamped to u32");
    let leaves = u32::try_from((blocks as u64).min(u64::from(u32::MAX))).expect("clamped to u32");
    let plan = flynnel::JobPlan::set_profile(0, leaves, flynnel::DispatchProfile::PortBound)
        .with_cost_ns_per_elem(cost);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut sums, 1, |base, chunk| {
        for (k, slot) in chunk.iter_mut().enumerate() {
            let start = (base + k) * block;
            let part = &bytes[start..(start + block).min(bytes.len())];
            let (sum, _) = crate::span_simd::byte_sums(part);
            let n2 = (part.len() as f64) * (part.len() as f64);
            *slot = (0..=max_lag).map(|lag| centered_products(part, lag, sum) as f64 / n2).collect();
        }
    });
    let mut total = vec![0.0f64; max_lag + 1];
    for acc in &sums {
        for (t, a) in total.iter_mut().zip(acc) {
            *t += a;
        }
    }
    let energy = total[0];
    if energy <= f64::EPSILON {
        return vec![0.0; max_lag + 1];
    }
    total.iter().map(|s| s / energy).collect()
}

/// The means of consecutive pairs of `values`, half as many.
fn decimate<T: Sample>(values: &[T]) -> Vec<f32> {
    values.chunks(2).map(|pair| (pair.iter().map(|v| v.value()).sum::<f64>() / pair.len() as f64) as f32).collect()
}

/// The strongest local maximum of `acf` from lag `from` on: the lag and its
/// correlation, where any lag there has a correlation above zero.
fn peak(acf: &[f64], from: usize) -> Option<(usize, f64)> {
    let mut best: Option<(usize, f64)> = None;
    for lag in from.max(1)..acf.len() {
        let here = acf[lag];
        let rises = lag == 0 || here >= acf[lag - 1];
        let falls = acf.get(lag + 1).is_none_or(|&next| here >= next);
        if here > 0.0 && rises && falls && best.is_none_or(|(_, r)| here > r) {
            best = Some((lag, here));
        }
    }
    best
}

/// The row period of an input read as pixel rows: the lag, its correlation,
/// how far it rises above its neighbors, and the level of decimation that
/// found it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowPeriod {
    pub lag: usize,
    pub r: f64,
    pub sharpness: f64,
    pub level: u32,
}

/// The first lag the row search reads: PCM frames reach eight bytes, and
/// their multiples up to the eighth are the frame structure, not a row.
pub const ROW_MIN_LAG: usize = 64;

/// The autocorrelation a row period must reach.
pub const ROW_FLOOR: f64 = 0.9;

/// The autocorrelation at one of lags one to four below which the short
/// lags say nothing like pixels, so the row search does not escalate.
pub const LANE_FLOOR: f64 = 0.7;

/// The row period of `bytes`, by an adaptive search: blocks of [`BLOCK`]
/// values first, lags to half a block; where the strongest lag is in the
/// top quarter of the range, or no lag reaches [`ROW_FLOOR`] while the short
/// lags reach [`LANE_FLOOR`], the search starts over with the block doubled
/// while twice the doubled block's transform fits the cache the cores share,
/// then with the values averaged in pairs once per level, the peak it finds
/// refined at full resolution; it stops at a peak, or once the lags cover
/// half the input, past which nothing repeats twice.
#[must_use]
pub fn row_period(bytes: &[u8]) -> Option<RowPeriod> {
    let n = bytes.len();
    if n < 2 * ROW_MIN_LAG {
        return None;
    }
    let caches = crate::host::caches();
    let workers = crate::cores::count() as u64;
    let mut block = BLOCK;
    let mut level = 0u32;
    let mut coarse: Vec<f32> = Vec::new();
    loop {
        let scale = 1usize << level;
        let max_lag = (block / 2).min(n.div_ceil(scale) / 2);
        let acf = if level == 0 { autocorrelation(bytes, block, max_lag) } else { autocorrelation(&coarse, block, max_lag) };
        let found = peak(&acf, ROW_MIN_LAG.div_ceil(scale));
        let covers_half = max_lag.saturating_mul(scale) >= n / 2;
        if let Some((lag, r)) = found
            && r >= ROW_FLOOR
            && (lag < max_lag * 3 / 4 || covers_half)
        {
            return Some(refine(bytes, &acf, lag, r, level));
        }
        if covers_half {
            return None;
        }
        let lanes_say_pixels = acf.iter().skip(1).take(4).any(|&r| r >= LANE_FLOOR);
        if found.is_none_or(|(_, r)| r < ROW_FLOOR) && !lanes_say_pixels {
            return None;
        }
        let doubled = block * 2;
        // Two f64 arrays of twice the block: 32 bytes a value, one block a
        // core.
        let fits = caches.last_level_bytes.is_some_and(|cache| (doubled as u64).saturating_mul(32 * workers) <= cache);
        if fits {
            block = doubled;
        } else {
            coarse = if level == 0 { decimate(bytes) } else { decimate(&coarse) };
            level += 1;
        }
    }
}

/// The exact row period under a coarse peak: at level zero the peak itself;
/// at a deeper level the lag within the peak's span with the highest
/// correlation over the whole input.
fn refine(bytes: &[u8], acf: &[f64], lag: usize, r: f64, level: u32) -> RowPeriod {
    if level == 0 {
        let neighbors = acf[lag - 1].max(acf.get(lag + 1).copied().unwrap_or(0.0));
        return RowPeriod { lag, r, sharpness: r - neighbors, level };
    }
    let scale = 1usize << level;
    let center = lag * scale;
    let (mut best_lag, mut best_r) = (center, f64::NEG_INFINITY);
    for candidate in center.saturating_sub(scale - 1)..=center + scale - 1 {
        let here = correlation_at(bytes, candidate);
        if here > best_r {
            best_lag = candidate;
            best_r = here;
        }
    }
    let neighbors = correlation_at(bytes, best_lag - 1).max(correlation_at(bytes, best_lag + 1));
    RowPeriod { lag: best_lag, r: best_r, sharpness: best_r - neighbors, level }
}

/// One way of decoding bytes as PCM, and what the samples it decodes are
/// like: the lag-one correlation of the channel whose samples correlate
/// least, the bits a byte the first differences cost (the mean of log2 of a
/// difference's size plus one, over the sample's bytes), the share of
/// differences that are not zero, the share of consecutive differences that
/// change sign (sound swings about its level, a table climbs), and how far
/// the samples' mean is from zero in units of their spread.
#[derive(Clone, Debug, PartialEq)]
pub struct PcmReading {
    pub bits_per_sample: u32,
    pub channels: u32,
    pub little: bool,
    pub signed: bool,
    pub smoothness: f64,
    pub bits: f64,
    pub moving: f64,
    pub turns: f64,
    pub offset: f64,
}

/// The reading the pcm detector picks among `readings`: of the layouts whose
/// least smooth channel reaches [`PCM_SMOOTHNESS_FLOOR`], whose differences
/// move at least [`PCM_MOVING_FLOOR`] of the time, and whose samples center
/// within [`PCM_OFFSET_CEILING`] of zero in units of their spread, the one
/// whose differences cost the fewest bits a byte, where that is at most
/// [`PCM_BITS_CEILING`].
#[must_use]
pub fn pcm_pick(readings: &[PcmReading]) -> Option<&PcmReading> {
    readings.iter().filter(|r| pcm_admits(r)).min_by(|a, b| a.bits.total_cmp(&b.bits)).filter(|r| r.bits <= PCM_BITS_CEILING)
}

/// Whether [`pcm_pick`] weighs a reading's bits at all: its least smooth
/// channel, its moving share and its offset each within their bound. None of
/// the three reads the bits.
fn pcm_admits(r: &PcmReading) -> bool {
    r.smoothness >= PCM_SMOOTHNESS_FLOOR && r.moving >= PCM_MOVING_FLOOR && r.offset <= PCM_OFFSET_CEILING
}

impl PcmReading {
    /// The layout as the harness names it: `s16lex2`.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}{}{}x{}", if self.signed { 's' } else { 'u' }, self.bits_per_sample, if self.little { "le" } else { "be" }, self.channels)
    }
}

/// Every PCM layout of one to four bytes a sample and one or two channels,
/// little- or big-endian, signed or not, read over `bytes`.
#[must_use]
pub fn pcm_readings(bytes: &[u8]) -> Vec<PcmReading> {
    pcm_readings_where(bytes, |_| true)
}

/// The readings of the layouts `wanted` takes, in [`pcm_readings`]' order.
/// `wanted` sees a reading's smoothness, moving share and offset, with its
/// bits and turns at zero: those come from a second pass over the steps,
/// made only for a wanted layout, where the first come from one pass of sums
/// for each width, byte order and signedness that serves its one channel and
/// its two.
fn pcm_readings_where(bytes: &[u8], wanted: impl Fn(&PcmReading) -> bool) -> Vec<PcmReading> {
    let mut out = Vec::with_capacity(28);
    for width in 1..=4usize {
        let orders: &[bool] = if width == 1 { &[true] } else { &[true, false] };
        let sums: Vec<[[ChannelSums; 3]; 2]> = orders.iter().map(|&little| [true, false].map(|signed| layout_sums(bytes, width, little, signed))).collect();
        for channels in [1usize, 2] {
            for (by_order, &little) in sums.iter().zip(orders) {
                for (by_sign, signed) in by_order.iter().zip([true, false]) {
                    let streams = if channels == 1 { &by_sign[..1] } else { &by_sign[1..] };
                    let read: Vec<(f64, f64, f64)> = streams.iter().map(ChannelSums::read).collect();
                    let mut reading = PcmReading {
                        bits_per_sample: 8 * width as u32,
                        channels: channels as u32,
                        little,
                        signed,
                        smoothness: read.iter().map(|r| r.0).fold(f64::INFINITY, f64::min),
                        bits: 0.0,
                        moving: read.iter().map(|r| r.1).sum::<f64>() / channels as f64,
                        turns: 0.0,
                        offset: read.iter().map(|r| r.2).fold(0.0, f64::max),
                    };
                    if wanted(&reading) {
                        let steps: Vec<(f64, f64)> = (0..channels).map(|ch| channel_steps(bytes, width, channels, ch, little, signed)).collect();
                        reading.bits = steps.iter().map(|s| s.0).sum::<f64>() / channels as f64;
                        reading.turns = steps.iter().map(|s| s.1).fold(f64::INFINITY, f64::min);
                        out.push(reading);
                    }
                }
            }
        }
    }
    out
}

/// One decoded channel's sums over its samples, every one exact.
#[derive(Clone, Copy, Default)]
struct ChannelSums {
    count: usize,
    sum: i128,
    squares: i128,
    /// The sum of each sample times the one before it.
    products: i128,
    /// The steps between consecutive samples that are not zero.
    moving: usize,
    first: i64,
    last: i64,
}

impl ChannelSums {
    /// The channel's lag-one correlation, its share of steps that move, and
    /// its mean's distance from zero over its root mean square. The pairs'
    /// sums are the channel's own less its first or its last sample.
    fn read(&self) -> (f64, f64, f64) {
        let (first, last) = (i128::from(self.first), i128::from(self.last));
        let smoothness = PairSums {
            m: self.count as i128 - 1,
            sa: self.sum - last,
            sb: self.sum - first,
            saa: self.squares - last * last,
            sbb: self.squares - first * first,
            sab: self.products,
        }
        .correlation();
        if self.count < 2 {
            return (smoothness, 0.0, 0.0);
        }
        let rms = (self.squares as f64 / self.count as f64).sqrt();
        let offset = if rms <= f64::EPSILON { 0.0 } else { (self.sum as f64 / self.count as f64).abs() / rms };
        (smoothness, self.moving as f64 / (self.count - 1) as f64, offset)
    }
}

/// The integer type in which a block of [`layout_sums_of`] adds its sums.
trait Partial: Copy + Default + std::ops::AddAssign + std::ops::Mul<Output = Self> + Into<i128> {
    fn of(x: i64) -> Self;
}

impl Partial for i64 {
    fn of(x: i64) -> i64 {
        x
    }
}

impl Partial for i128 {
    fn of(x: i64) -> i128 {
        i128::from(x)
    }
}

/// The samples a block of [`layout_sums_of`] adds in an `i64`: a product of
/// two samples of up to three bytes is under 2^48, so 2^14 of them sum
/// under 2^62.
const SUMS_BLOCK: usize = 1 << 14;

/// The sums of the PCM layouts that decode `width` bytes a sample in one byte
/// order and signedness: its one channel, then the two channels of two, from
/// one pass over the samples. A sample of four bytes squares past an `i64`,
/// so its blocks add in an `i128`.
fn layout_sums(bytes: &[u8], width: usize, little: bool, signed: bool) -> [ChannelSums; 3] {
    match width {
        1 => layout_sums_of::<1, i64>(bytes, little, signed),
        2 => layout_sums_of::<2, i64>(bytes, little, signed),
        3 => layout_sums_of::<3, i64>(bytes, little, signed),
        _ => layout_sums_of::<4, i128>(bytes, little, signed),
    }
}

/// [`layout_sums`] for `W` bytes a sample, over the samples two at a time:
/// the first of a pair is the first channel's and the second the second's,
/// each one channel's next sample, so a pair adds to the one channel's
/// products twice and to each of the two channels' once. The one channel's
/// sum and squares are the two channels' and those of the sample the two
/// channels leave over, if any.
fn layout_sums_of<const W: usize, A: Partial>(bytes: &[u8], little: bool, signed: bool) -> [ChannelSums; 3] {
    let decode = sample_decoder(W, little, signed);
    let samples = bytes.len() / W;
    let paired = bytes.len() / (2 * W) * 2;
    let mut one = ChannelSums { count: samples, ..ChannelSums::default() };
    let mut two = [ChannelSums { count: paired / 2, ..ChannelSums::default() }; 2];
    // The last sample of each channel of two, and whether there is one yet.
    let mut prev = [0i64; 2];
    let mut started = false;
    let (sample_bytes, _) = bytes[..paired * W].as_chunks::<W>();
    for block in sample_bytes.chunks(SUMS_BLOCK) {
        let (mut sum, mut squares, mut lagged) = ([A::default(); 2], [A::default(); 2], [A::default(); 2]);
        let (mut products, mut moving, mut stepped) = (A::default(), 0usize, [0usize; 2]);
        // A block holds an even number of samples, as `paired` and
        // SUMS_BLOCK are even, so it splits into pairs with none left over.
        let (pairs, _) = block.as_chunks::<2>();
        for [first, second] in pairs {
            let x = [decode(&first[..]), decode(&second[..])];
            for c in 0..2 {
                sum[c] += A::of(x[c]);
                squares[c] += A::of(x[c]) * A::of(x[c]);
            }
            if started {
                products += A::of(prev[1]) * A::of(x[0]);
                moving += usize::from(prev[1] != x[0]);
                for c in 0..2 {
                    lagged[c] += A::of(prev[c]) * A::of(x[c]);
                    stepped[c] += usize::from(prev[c] != x[c]);
                }
            } else {
                two[0].first = x[0];
                two[1].first = x[1];
                started = true;
            }
            products += A::of(x[0]) * A::of(x[1]);
            moving += usize::from(x[0] != x[1]);
            prev = x;
        }
        one.products += products.into();
        one.moving += moving;
        for c in 0..2 {
            two[c].sum += sum[c].into();
            two[c].squares += squares[c].into();
            two[c].products += lagged[c].into();
            two[c].moving += stepped[c];
        }
    }
    two[0].last = prev[0];
    two[1].last = prev[1];
    one.sum = two[0].sum + two[1].sum;
    one.squares = two[0].squares + two[1].squares;
    one.first = two[0].first;
    one.last = prev[1];
    if samples > paired {
        let x = decode(&bytes[paired * W..(paired + 1) * W]);
        one.sum += i128::from(x);
        one.squares += i128::from(x) * i128::from(x);
        if started {
            one.products += i128::from(prev[1]) * i128::from(x);
            one.moving += usize::from(prev[1] != x);
        } else {
            one.first = x;
        }
        one.last = x;
    }
    [one, two[0], two[1]]
}

/// The decoder of one sample of `width` bytes, one to four.
fn sample_decoder(width: usize, little: bool, signed: bool) -> impl Fn(&[u8]) -> i64 {
    let shift = 32 - 8 * u32::try_from(width).expect("a width of one to four");
    move |s: &[u8]| {
        let mut word = 0u32;
        for k in 0..width {
            let byte = if little { s[width - 1 - k] } else { s[k] };
            word = (word << 8) | u32::from(byte);
        }
        if signed { i64::from(((word << shift) as i32) >> shift) } else { i64::from(word) }
    }
}

/// The unit in which [`step_fixed`] counts: 2^-52.
const STEP_UNIT: f64 = (1u64 << 52) as f64;

/// `log2(k)` in units of 2^-52, exactly: the `log2` of a whole number from
/// one up is zero or at least one, so it has no bit below 2^-52 and is a
/// whole number of the units. Looked up for `k` up to 65,536, which every step
/// of an 8-bit or 16-bit stream is, and worked out past it. The table is made
/// on first use; callers that come first together each make it, the same
/// table, and one is kept.
fn step_fixed(k: u64) -> u128 {
    const TABLED: u64 = 1 << 16;
    static TABLE: crate::set_once::SetOnce<Vec<u64>> = crate::set_once::SetOnce::new();
    let fixed = |k: u64| if k == 0 { 0 } else { ((k as f64).log2() * STEP_UNIT) as u64 };
    if k <= TABLED {
        let table = TABLE.get_or_build(|| (0..=TABLED).map(fixed).collect());
        return u128::from(table[k as usize]);
    }
    u128::from(fixed(k))
}

/// The sums the lag-one correlation of a sequence of whole numbers reads,
/// over its consecutive pairs, exactly.
#[derive(Default)]
struct PairSums {
    m: i128,
    sa: i128,
    sb: i128,
    saa: i128,
    sbb: i128,
    sab: i128,
}

impl PairSums {
    fn add(&mut self, a: i64, b: i64) {
        let (a, b) = (i128::from(a), i128::from(b));
        self.m += 1;
        self.sa += a;
        self.sb += b;
        self.saa += a * a;
        self.sbb += b * b;
        self.sab += a * b;
    }

    /// [`lag1`]'s correlation from the sums: the covariance and the two
    /// variances, each `m` times over, exact where they fit an `i128`, and
    /// rounded once each before the root and the ratio.
    fn correlation(&self) -> f64 {
        let PairSums { m, sa, sb, saa, sbb, sab } = *self;
        if m < 2 {
            return 0.0;
        }
        let exact = || {
            Some((
                m.checked_mul(saa)?.checked_sub(sa.checked_mul(sa)?)?,
                m.checked_mul(sbb)?.checked_sub(sb.checked_mul(sb)?)?,
                m.checked_mul(sab)?.checked_sub(sa.checked_mul(sb)?)?,
            ))
        };
        let (va, vb, cov) = match exact() {
            Some((va, vb, cov)) => (va as f64, vb as f64, cov as f64),
            None => {
                let (m, sa, sb) = (m as f64, sa as f64, sb as f64);
                (m * saa as f64 - sa * sa, m * sbb as f64 - sb * sb, m * sab as f64 - sa * sb)
            }
        };
        let denominator = (va * vb).sqrt();
        if denominator <= f64::EPSILON { 0.0 } else { cov / denominator }
    }
}

/// [`lag1`] of whole numbers, from their exact sums.
fn lag1_whole(values: impl Iterator<Item = i64>) -> f64 {
    let mut sums = PairSums::default();
    let mut prev: Option<i64> = None;
    for x in values {
        if let Some(a) = prev {
            sums.add(a, x);
        }
        prev = Some(x);
    }
    sums.correlation()
}

/// The steps of channel `ch` of `bytes` decoded as PCM of `width` bytes a
/// sample and `channels` channels: the bits a byte they cost, and the share
/// of the consecutive nonzero steps that change sign. The bits are a
/// sum of whole numbers of 2^-52, exact, and round once at the end.
fn channel_steps(bytes: &[u8], width: usize, channels: usize, ch: usize, little: bool, signed: bool) -> (f64, f64) {
    let decode = sample_decoder(width, little, signed);
    let (mut pairs, mut bits) = (0usize, 0u128);
    let (mut turning_pairs, mut turns) = (0usize, 0usize);
    let mut prev: Option<i64> = None;
    let mut last_step: Option<i64> = None;
    for x in bytes.chunks_exact(width * channels).map(|f| decode(&f[ch * width..(ch + 1) * width])) {
        if let Some(a) = prev {
            pairs += 1;
            let step = x - a;
            bits += step_fixed(step.unsigned_abs() + 1);
            if step != 0 {
                if let Some(before) = last_step {
                    turning_pairs += 1;
                    if (before < 0) != (step < 0) {
                        turns += 1;
                    }
                }
                last_step = Some(step);
            }
        }
        prev = Some(x);
    }
    if pairs == 0 {
        return (8.0, 0.0);
    }
    (bits as f64 / STEP_UNIT / (pairs * width) as f64, if turning_pairs == 0 { 0.0 } else { turns as f64 / turning_pairs as f64 })
}

/// What the lines of a text are like: how many templates they group into,
/// how many lines there are, the share of lines in a template that two or
/// more lines share, the share whose first eight significant tokens include
/// a timestamp, and the share whose first two significant tokens include a
/// number or a timestamp; then how many lines open with neither a space nor
/// a tab and have a significant token, and the last two shares over those
/// lines, which an indented stack trace does not dilute; then how the
/// timestamp and the number move over the lines that have each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LogReading {
    pub templates: usize,
    pub lines: usize,
    pub repeated: f64,
    pub stamped: f64,
    pub numbered: f64,
    pub flush: usize,
    pub stamped_flush: f64,
    pub numbered_flush: f64,
    pub stamp_clock: LeadClock,
    pub number_clock: LeadClock,
}

/// How many significant tokens into a line a stamp is looked for: a log
/// line's stamp follows at most a few fields of its own, a host, a level, a
/// process, and precedes the message.
pub const LOG_STAMP_WITHIN: usize = 8;

/// How a log's lead moves from each line that has it to the next, as a
/// monoid over lines: the first and the last value, how many values, how
/// many steps between them go down, stay equal and rise as an index does,
/// how many of the lines have a word after the lead, and how many lead
/// tokens have no value that TREX reads. A value is the lead's one or two
/// numbers compared in order, so a date and a clock written as two numbers
/// read as one time; an index step raises the first number by exactly 1, or
/// keeps it and raises the second by exactly 1. Two readings join with the one
/// step from the first's last value to the second's first, so lines read in
/// blocks across cores fold to the reading of the whole.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LeadClock {
    pub first: Option<(f64, f64)>,
    pub last: Option<(f64, f64)>,
    pub values: usize,
    pub down: usize,
    pub equal: usize,
    pub index: usize,
    pub worded: usize,
    pub unread: usize,
}

impl LeadClock {
    /// One line whose lead reads `value`, a word after the lead or not, with
    /// `unread` lead tokens beside it that have no value TREX reads.
    #[must_use]
    pub fn of(value: (f64, f64), worded: bool, unread: usize) -> LeadClock {
        LeadClock { first: Some(value), last: Some(value), values: 1, worded: usize::from(worded), unread, ..LeadClock::default() }
    }

    /// One line whose lead tokens have no value TREX reads.
    #[must_use]
    pub fn unread(tokens: usize) -> LeadClock {
        LeadClock { unread: tokens, ..LeadClock::default() }
    }

    /// `self`'s lines followed by `other`'s.
    #[must_use]
    pub fn combine(&self, other: &LeadClock) -> LeadClock {
        let step = self.last.zip(other.first).map(|(a, b)| (a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)), b.0 - a.0 == 1.0 || (b.0 == a.0 && b.1 - a.1 == 1.0)));
        LeadClock {
            first: self.first.or(other.first),
            last: other.last.or(self.last),
            values: self.values + other.values,
            down: self.down + other.down + usize::from(step.is_some_and(|(order, _)| order == std::cmp::Ordering::Greater)),
            equal: self.equal + other.equal + usize::from(step.is_some_and(|(order, _)| order == std::cmp::Ordering::Equal)),
            index: self.index + other.index + usize::from(step.is_some_and(|(order, index)| order == std::cmp::Ordering::Less && index)),
            worded: self.worded + other.worded,
            unread: self.unread + other.unread,
        }
    }

    /// The steps between consecutive values.
    #[must_use]
    pub fn steps(&self) -> usize {
        self.values.saturating_sub(1)
    }

    /// The steps that rise.
    #[must_use]
    pub fn rises(&self) -> usize {
        self.steps() - self.down - self.equal
    }

    /// Whether the values move as a clock does: read on [`LOG_MIN_LINES`]
    /// lines or more, going down on at most [`LOG_STAMP_BACK`] of the steps
    /// for a timestamp or [`LOG_NUMBER_BACK`] for a number, and rising at
    /// least once; a number must also rise as an index does on fewer than
    /// half its rises, where a timestamp ticks by the second as it may.
    #[must_use]
    pub fn is_clock(&self, stamp: bool) -> bool {
        let back = if stamp { LOG_STAMP_BACK } else { LOG_NUMBER_BACK };
        self.values >= LOG_MIN_LINES && self.down as f64 <= back * self.steps() as f64 && self.rises() > 0 && (stamp || 2 * self.index < self.rises())
    }

    /// The share of the lines in which a word follows the lead.
    #[must_use]
    pub fn message(&self) -> f64 {
        if self.values == 0 { 0.0 } else { self.worded as f64 / self.values as f64 }
    }
}

/// The counts the log reading's shares come from, and the clock of each
/// lead, over a run of lines: a monoid, so blocks of lines read across cores
/// fold in order to the pass over the whole text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct LinePass {
    stamped: usize,
    numbered: usize,
    flush: usize,
    stamped_flush: usize,
    numbered_flush: usize,
    stamp: LeadClock,
    number: LeadClock,
}

impl LinePass {
    /// One line, lexed on its own as [`crate::templates::silhouette`] lexes
    /// it: whether a timestamp appears within its first [`LOG_STAMP_WITHIN`]
    /// significant tokens and a number or a timestamp within its first two,
    /// whether it opens with neither a space nor a tab and has a significant
    /// token, and the value of each lead with a word after it or not: the
    /// timestamp's instant, and the numbers and timestamps among the first
    /// two tokens read together. Beside it, the line's leads as bits:
    /// [`STAMP_LEAD`] and [`NUMBER_LEAD`].
    fn of_line(line: &[u8]) -> (LinePass, u8) {
        let toks = crate::lexer::lex(line);
        LinePass::of_significant(line, &SigToken::of(&toks), !matches!(line.first(), Some(b' ' | b'\t')))
    }

    /// One line read from its significant tokens `sig`, whose places are in
    /// `text`, the line opening with neither a space nor a tab where
    /// `unindented`: the reading [`LinePass::of_line`] gives the line.
    fn of_significant(text: &[u8], sig: &[SigToken], unindented: bool) -> (LinePass, u8) {
        let worded = |after: usize| sig[after + 1..].iter().any(|t| t.kind == TokenKind::Word);
        let value = |t: SigToken| lead_value(t.kind, &text[t.start..t.end]);
        let (stamp_at, numbers) = leads_in(sig);
        let stamp = match stamp_at {
            None => LeadClock::default(),
            Some(at) => match value(sig[at]) {
                Some(instant) => LeadClock::of((instant, 0.0), worded(at), 0),
                None => LeadClock::unread(1),
            },
        };
        let read: Vec<f64> = numbers.iter().filter_map(|&k| value(sig[k])).collect();
        let unread = numbers.len() - read.len();
        let number = match (numbers.last(), read.as_slice()) {
            (None, _) => LeadClock::default(),
            (Some(_), []) => LeadClock::unread(unread),
            (Some(&last), [only]) => LeadClock::of((*only, 0.0), worded(last), unread),
            (Some(&last), [first, second, ..]) => LeadClock::of((*first, *second), worded(last), unread),
        };
        let flush = !sig.is_empty() && unindented;
        let (stamped, numbered) = (stamp_at.is_some(), !numbers.is_empty());
        let pass = LinePass {
            stamped: usize::from(stamped),
            numbered: usize::from(numbered),
            flush: usize::from(flush),
            stamped_flush: usize::from(flush && stamped),
            numbered_flush: usize::from(flush && numbered),
            stamp,
            number,
        };
        (pass, if stamped { STAMP_LEAD } else { 0 } | if numbered { NUMBER_LEAD } else { 0 })
    }

    /// `self`'s lines followed by `other`'s.
    fn combine(&self, other: &LinePass) -> LinePass {
        LinePass {
            stamped: self.stamped + other.stamped,
            numbered: self.numbered + other.numbered,
            flush: self.flush + other.flush,
            stamped_flush: self.stamped_flush + other.stamped_flush,
            numbered_flush: self.numbered_flush + other.numbered_flush,
            stamp: self.stamp.combine(&other.stamp),
            number: self.number.combine(&other.number),
        }
    }
}

/// A significant token as the line pass reads it: its kind and its byte span.
#[derive(Clone, Copy)]
struct SigToken {
    kind: TokenKind,
    start: usize,
    end: usize,
}

impl SigToken {
    /// The significant tokens of `toks`, in order.
    fn of(toks: &[crate::token::Token]) -> Vec<SigToken> {
        toks.iter().filter(|t| t.is_significant()).map(|t| SigToken { kind: t.kind, start: t.start(), end: t.end() }).collect()
    }
}

/// Where a line's leads are among its significant tokens `sig`: the first
/// timestamp within [`LOG_STAMP_WITHIN`] of them, and the numbers and
/// timestamps within the first two.
fn leads_in(sig: &[SigToken]) -> (Option<usize>, Vec<usize>) {
    let stamp_at = sig.iter().take(LOG_STAMP_WITHIN).position(|t| t.kind == TokenKind::Timestamp);
    let numbers = (0..sig.len().min(2)).filter(|&k| matches!(sig[k].kind, TokenKind::Number | TokenKind::Timestamp)).collect();
    (stamp_at, numbers)
}

/// Whether `line`'s lead is the value of its cell in a table split at
/// `separator`, the line lexed as [`LinePass::of_line`] lexes it: the lead,
/// the timestamp within its first [`LOG_STAMP_WITHIN`] significant tokens
/// where `stamps` and the first number or timestamp within its first two
/// where not, has no word after it before the next separator outside a
/// bracket pair or the line's end. A log line's message follows its lead in
/// the same field.
fn lead_is_a_cell_value(line: &[u8], stamps: bool, separator: u8) -> bool {
    let toks = crate::lexer::lex(line);
    let sig = SigToken::of(&toks);
    let (stamp_at, numbers) = leads_in(&sig);
    let Some(at) = (if stamps { stamp_at } else { numbers.first().copied() }) else {
        return false;
    };
    let mut depth = 0usize;
    for t in toks.iter().filter(|t| t.start() >= sig[at].end) {
        match t.kind {
            TokenKind::Word => return false,
            TokenKind::Open(_) => depth += 1,
            TokenKind::Close(_) => depth = depth.saturating_sub(1),
            TokenKind::Punct | TokenKind::Whitespace if depth == 0 && line[t.start()..t.end()].contains(&separator) => return true,
            _ => {}
        }
    }
    true
}

/// The bit of a line's leads saying a timestamp appears within its first
/// [`LOG_STAMP_WITHIN`] significant tokens.
const STAMP_LEAD: u8 = 1;

/// The bit of a line's leads saying a number or a timestamp appears within its
/// first two significant tokens.
const NUMBER_LEAD: u8 = 2;

/// How many lines a block of the line pass has, at the least and at the most, each
/// block lexed on one core. A text of no more lines than the most is read on one.
const LINE_BLOCK: [usize; 2] = [1 << 8, 1 << 12];

/// About how many nanoseconds a line of the line pass takes, lexed and read, which
/// only says how the blocks are shared.
const LINE_NS: usize = 300;

/// The pass over the lines `spans` names in `text`, in blocks of lines across
/// cores, folded in order, and each line's leads.
fn line_pass(text: &[u8], spans: &[(usize, usize)]) -> (LinePass, Vec<u8>) {
    line_pass_by(spans.len(), |k| {
        let (s, e) = spans[k];
        LinePass::of_line(&text[s..e])
    })
}

/// [`line_pass`] read from `stream`, the significant tokens of `text`'s
/// default lex in order: a line reads the tokens inside it, and a line whose
/// edge a token crosses is lexed on its own, so every line reads as
/// [`line_pass`] reads it.
fn line_pass_over<S: crate::nfa::SigStream + Sync>(text: &[u8], spans: &[(usize, usize)], stream: &S) -> (LinePass, Vec<u8>) {
    line_pass_by(spans.len(), |k| {
        let (s, e) = spans[k];
        let first = stream.first_at_or_after(s);
        if first > 0 && stream.span(first - 1).1 > s {
            return LinePass::of_line(&text[s..e]);
        }
        let mut sig = Vec::new();
        for t in first..stream.len() {
            let (start, end) = stream.span(t);
            if start >= e {
                break;
            }
            if end > e {
                return LinePass::of_line(&text[s..e]);
            }
            sig.push(SigToken { kind: stream.kind(t), start, end });
        }
        LinePass::of_significant(text, &sig, !(s < e && matches!(text[s], b' ' | b'\t')))
    })
}

/// The pass over `lines` lines, line `k` read by `read_line(k)`, in blocks of an
/// eighth of a core's share of them, within [`LINE_BLOCK`], across cores, folded in
/// order, and each line's leads.
fn line_pass_by(lines: usize, read_line: impl Fn(usize) -> (LinePass, u8) + Sync) -> (LinePass, Vec<u8>) {
    let read = |from: usize, to: usize| {
        let mut leads = Vec::with_capacity(to - from);
        let pass = (from..to).fold(LinePass::default(), |acc, k| {
            let (line, lead) = read_line(k);
            leads.push(lead);
            acc.combine(&line)
        });
        (pass, leads)
    };
    let [least, most] = LINE_BLOCK;
    if lines <= most {
        return read(0, lines);
    }
    let cores = crate::cores::count();
    let block = lines.div_ceil(cores * 8).clamp(least, most);
    let parts = crate::filled::made_taking(lines.div_ceil(block), block * LINE_NS, |k| read(k * block, ((k + 1) * block).min(lines)));
    let mut leads = Vec::with_capacity(lines);
    let pass = parts.into_iter().fold(LinePass::default(), |acc, (p, l)| {
        leads.extend(l);
        acc.combine(&p)
    });
    (pass, leads)
}

/// How many of the lines whose leads have `bit` set are a table's rows:
/// lines in a run of [`LOG_MIN_LINES`] or more such lines in a row that
/// TREX's table reading reads as a table, whose lead is the value of its
/// cell. A dump's or an export's rows have a time or a key in a column of
/// their own and their words in other columns. A log line's message follows
/// its lead in the same field, and a separator inside the message, as in a
/// retry message's `; maxRetries=45`, does not make the line a table's row.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports.
fn tabled_lines(text: &[u8], spans: &[(usize, usize)], leads: &[u8], bit: u8) -> Result<usize, String> {
    let mut tabled = 0;
    let mut i = 0;
    while i < spans.len() {
        if leads[i] & bit == 0 {
            i += 1;
            continue;
        }
        let first = i;
        while i < spans.len() && leads[i] & bit != 0 {
            i += 1;
        }
        if i - first >= LOG_MIN_LINES
            && let Some(table) = crate::csv::read_table(&text[spans[first].0..spans[i - 1].1])?
        {
            let stamps = bit == STAMP_LEAD;
            tabled += spans[first..i].iter().filter(|&&(s, e)| lead_is_a_cell_value(&text[s..e], stamps, table.layout.separator)).count();
        }
    }
    Ok(tabled)
}

/// How many of `text`'s lines have its lead, the timestamp where `stamps`
/// and the number where not, and how many of those are a table's rows, as
/// [`text`] reads them.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports.
pub fn lead_lines_tabled(text: &[u8], stamps: bool) -> Result<(usize, usize), String> {
    let spans = crate::records::lines(text);
    let (pass, leads) = line_pass(text, &spans);
    let (lines, bit) = if stamps { (pass.stamped, STAMP_LEAD) } else { (pass.numbered, NUMBER_LEAD) };
    Ok((lines, tabled_lines(text, &spans, &leads, bit)?))
}

/// A lead token's value: a number's value, or a timestamp's
/// instant in seconds, placed on a clock at the epoch, or its seconds into
/// the day where it has no date. A number's float is the one
/// [`crate::typed::number_f64`] gives, with a hexadecimal floating literal's
/// rounded from its digits.
fn lead_value(kind: TokenKind, bytes: &[u8]) -> Option<f64> {
    if matches!(kind, TokenKind::Number) {
        return crate::typed::number_f64(&String::from_utf8_lossy(bytes));
    }
    match crate::typed::value_of_bytes(kind, bytes)? {
        crate::typed::TypedValue::Num(n) => n.as_f64(),
        crate::typed::TypedValue::Instant(c) => {
            let (secs, nanos) = c.epoch(crate::typed::Clock::fixed(0, 0)).or_else(|| c.seconds_of_day())?;
            Some(secs as f64 + f64::from(nanos) / 1e9)
        }
        _ => None,
    }
}

/// What `text` reads as a log, as [`LogReading`] gives it: the templates mined
/// over its lines, and the timestamps and numbers with which its lines open,
/// read in one pass over the lines.
#[must_use]
pub fn log_reading(text: &[u8]) -> LogReading {
    let spans = crate::records::lines(text);
    let (pass, _leads) = line_pass(text, &spans);
    reading_of(&pass, spans.len(), &crate::templates::Mining::mine(text))
}

/// The share `count` is of `of`, zero where `of` is zero.
fn share(count: usize, of: usize) -> f64 {
    if of == 0 { 0.0 } else { count as f64 / of as f64 }
}

/// The log reading of `lines` lines from their line pass and the templates
/// mined over them.
fn reading_of(pass: &LinePass, lines: usize, mined: &crate::templates::Mining) -> LogReading {
    let repeated: usize = mined.templates.iter().map(crate::templates::Template::count).filter(|&c| c >= 2).sum();
    LogReading {
        templates: mined.templates.len(),
        lines,
        repeated: share(repeated, lines),
        stamped: share(pass.stamped, lines),
        numbered: share(pass.numbered, lines),
        flush: pass.flush,
        stamped_flush: share(pass.stamped_flush, pass.flush),
        numbered_flush: share(pass.numbered_flush, pass.flush),
        stamp_clock: pass.stamp,
        number_clock: pass.number,
    }
}

/// Bytes read as pixel rows: the row period, the pixel period among lags one
/// to four, the least correlation of the row's diagonal neighbors, one pixel
/// to either side of a row apart, over the row's own, and the least lag-one
/// correlation of the byte lanes under the pixel period.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelReading {
    pub row: RowPeriod,
    pub channels: usize,
    pub channel_r: f64,
    pub diagonal: f64,
    pub lane_min: f64,
}

/// `bytes` read as pixel rows, where a row period is found; the detector
/// decides from the reading.
#[must_use]
pub fn pixel_reading(bytes: &[u8]) -> Option<PixelReading> {
    let row = row_period(bytes)?;
    let short = lag_autocorrelation(bytes, BLOCK, 4);
    let channels = (1..=4usize).max_by(|&a, &b| short[a].total_cmp(&short[b])).expect("four lags");
    let diagonal = if row.r <= 0.0 || row.lag <= channels {
        0.0
    } else {
        correlation_at(bytes, row.lag - channels).min(correlation_at(bytes, row.lag + channels)) / row.r
    };
    let lane_min = (0..channels).map(|k| lag1_whole(bytes.iter().skip(k).step_by(channels).map(|&c| i64::from(c)))).fold(f64::INFINITY, f64::min);
    Some(PixelReading { row, channels, channel_r: short[channels], diagonal, lane_min })
}

/// The counts from which a byte model is fitted: 256 of the byte values,
/// then 256 of each of the four lanes; the sum of the histograms of its
/// samples.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelCounts {
    pub bytes: Vec<u64>,
    pub lanes: Vec<u64>,
}

impl Default for ModelCounts {
    fn default() -> Self {
        ModelCounts { bytes: vec![0; 256], lanes: vec![0; 1024] }
    }
}

impl ModelCounts {
    /// Adds a sample's histogram.
    pub fn add(&mut self, hist: &Histogram) {
        for (slot, &c) in self.bytes.iter_mut().zip(&hist.counts) {
            *slot += c;
        }
        for (slot, &c) in self.lanes.iter_mut().zip(hist.lanes.iter().flatten()) {
            *slot += c;
        }
    }

    /// Takes a sample's histogram out again, for scoring that sample under a
    /// model fitted on every other.
    pub fn remove(&mut self, hist: &Histogram) {
        for (slot, &c) in self.bytes.iter_mut().zip(&hist.counts) {
            *slot -= c;
        }
        for (slot, &c) in self.lanes.iter_mut().zip(hist.lanes.iter().flatten()) {
            *slot -= c;
        }
    }

    /// The counts as a table: five lines of 256 counts separated by tabs,
    /// the bytes then the four lanes.
    #[must_use]
    pub fn table(&self) -> String {
        let line = |counts: &[u64]| counts.iter().map(ToString::to_string).collect::<Vec<_>>().join("\t");
        let mut out = line(&self.bytes);
        for lane in self.lanes.chunks(256) {
            out.push('\n');
            out.push_str(&line(lane));
        }
        out.push('\n');
        out
    }

    /// The counts in a table.
    ///
    /// # Errors
    ///
    /// A line that is not 256 counts, naming it; an empty table is the
    /// counts of no sample at all.
    pub fn parse(table: &str) -> Result<ModelCounts, String> {
        let mut rows: Vec<Vec<u64>> = Vec::with_capacity(5);
        for (k, line) in table.lines().filter(|l| !l.is_empty()).enumerate() {
            let mut counts = Vec::with_capacity(256);
            for cell in line.split('\t') {
                counts.push(cell.parse::<u64>().map_err(|e| format!("line {}: {cell:?}: {e}", k + 1))?);
            }
            if counts.len() != 256 {
                return Err(format!("line {}: {} counts, not 256", k + 1, counts.len()));
            }
            rows.push(counts);
        }
        if rows.is_empty() {
            return Ok(ModelCounts::default());
        }
        if rows.len() != 5 {
            return Err(format!("{} lines, not five", rows.len()));
        }
        let lanes = rows[1..].concat();
        Ok(ModelCounts { bytes: rows.swap_remove(0), lanes })
    }

    /// The log2 probability of each value, one count added to every value.
    fn log2(&self) -> Model {
        let smoothed = |counts: &[u64]| {
            let total = counts.iter().sum::<u64>() as f64 + 256.0;
            counts.iter().map(|&c| ((c as f64 + 1.0) / total).log2()).collect::<Vec<f64>>()
        };
        Model { bytes: smoothed(&self.bytes), lanes: self.lanes.chunks(256).flat_map(smoothed).collect() }
    }
}

/// A byte model: the log2 probability of each byte value, and of each value
/// in each of the four lanes.
struct Model {
    bytes: Vec<f64>,
    lanes: Vec<f64>,
}

/// The mean log2-likelihood ratio of the bytes `hist` counts under the model
/// `code` against the model `data`: under their byte models, and under their
/// lane models.
#[must_use]
pub fn score(hist: &Histogram, code: &ModelCounts, data: &ModelCounts) -> (f64, f64) {
    score_models(hist, &code.log2(), &data.log2())
}

fn score_models(hist: &Histogram, code: &Model, data: &Model) -> (f64, f64) {
    if hist.n == 0 {
        return (0.0, 0.0);
    }
    let n = hist.n as f64;
    let bytes: f64 = hist.counts.iter().enumerate().filter(|&(_, &c)| c > 0).map(|(b, &c)| c as f64 * (code.bytes[b] - data.bytes[b])).sum::<f64>() / n;
    let lanes: f64 = hist
        .lanes
        .iter()
        .enumerate()
        .flat_map(|(k, lane)| lane.iter().enumerate().filter(|&(_, &c)| c > 0).map(move |(b, &c)| c as f64 * (code.lanes[k * 256 + b] - data.lanes[k * 256 + b])))
        .sum::<f64>()
        / n;
    (bytes, lanes)
}

/// The tables of each architecture's code and of binary data that is not
/// code, each fitted by `examples/measure_detectors.rs --tables` over
/// System32, SysWOW64 and the corpus's sections.
const MODEL_TABLES: [(&str, &str); 4] =
    [("x86-64", include_str!("measured/x86-64.tsv")), ("x86", include_str!("measured/x86.tsv")), ("arm64", include_str!("measured/arm64.tsv")), ("powerpc", include_str!("measured/powerpc.tsv"))];
const DATA_TABLE: &str = include_str!("measured/data.tsv");

fn models() -> &'static (Vec<(&'static str, Model)>, Model) {
    static MODELS: SetOnce<(Vec<(&'static str, Model)>, Model)> = SetOnce::new();
    MODELS.get_or_build(|| {
        let shipped = |name: &str, table: &str| ModelCounts::parse(table).unwrap_or_else(|e| panic!("src/measured/{name}.tsv: {e}")).log2();
        (MODEL_TABLES.iter().map(|&(name, table)| (name, shipped(name, table))).collect(), shipped("data", DATA_TABLE))
    })
}

/// The mean log2-likelihood ratio of the bytes `hist` counts under each
/// shipped architecture model against the shipped model of binary data that
/// is not code: the architecture, the ratio under the byte models, and
/// under the lane models.
#[must_use]
pub fn code_scores(hist: &Histogram) -> Vec<(&'static str, f64, f64)> {
    let (archs, data) = models();
    archs
        .iter()
        .map(|(name, model)| {
            let (bytes, lanes) = score_models(hist, model, data);
            (*name, bytes, lanes)
        })
        .collect()
}

/// The lag-one correlation a PCM layout's least smooth channel must reach.
pub const PCM_SMOOTHNESS_FLOOR: f64 = 0.9;

/// The share of nonzero sample differences that a PCM stream must reach, so
/// that a run of one value is not audio.
pub const PCM_MOVING_FLOOR: f64 = 0.5;

/// How far from zero, in units of their root mean square, the mean of a PCM
/// stream's samples may be: sound is centered on its level, and the 81 WAV
/// data chunks measured 0.054 at most, where UTF-16 string tables and
/// address tables that decode as smooth 16-bit samples measured 0.44 and
/// above, and the nearest section 0.011. The share of steps that turn does
/// not tell them apart: sound at 22 to 48 kHz turns on 2 to 44 steps in a
/// hundred.
pub const PCM_OFFSET_CEILING: f64 = 0.06;

/// The most bits per byte that a PCM layout's first differences may cost.
pub const PCM_BITS_CEILING: f64 = 6.0;

/// The fewest bytes over which a PCM stream is read: the shortest real
/// stream on which the rule was measured, Focus3_48000Hz.raw of Windows
/// Media, 3858 bytes; a header-only skeleton of twelve bytes decodes as three
/// smooth samples and is nothing of the kind.
pub const PCM_MIN_BYTES: usize = 3858;

/// The fewest bytes over which pixel rows are read: the smallest real image
/// on which the rule was measured, a 32 by 32 icon of three channels, 3072
/// bytes.
pub const PIXELS_MIN_BYTES: usize = 3072;

/// The share of the row's correlation its diagonal neighbors must reach
/// for rows to be pixels: an image is smooth across a row and down it, a
/// table of records correlates at the record length alone.
pub const PIXEL_DIAGONAL_FLOOR: f64 = 0.6;

/// The log2-likelihood ratio a byte lane model must reach over the model of
/// binary data for a section to be code of that architecture.
pub const CODE_FLOOR: f64 = 0.3;

/// The entropy in bits per byte that code reaches, at least and at most: a
/// run of one value is below it, a compressed or random stream above.
pub const CODE_ENTROPY_FLOOR: f64 = 3.0;
pub const CODE_ENTROPY_CEILING: f64 = 7.0;

/// The fewest bytes over which code is read: the size at and above which
/// the models were measured, where they named 3711 of 4103 x86-64 sections and
/// 2109 of 2423 x86 sections, and a header-only skeleton of a few dozen
/// bytes says nothing.
pub const CODE_MIN_BYTES: usize = 1024;

/// The chi-square statistic against a flat histogram at most, for bytes to
/// be random: the value random bytes exceed once in a million draws, by the
/// chi-square distribution over 255 degrees of freedom. The eight files of
/// operating-system random bytes and the random megabyte measured 232 to
/// 286; every FLAC frame body of 4 KB and more measured 2016 and more, and
/// code, text, sections and PCM thousands and more.
pub const RANDOM_CHI_SQUARE_CEILING: f64 = 377.0;

/// The fewest bytes over which the chi-square statistic is read: five
/// expected counts per value.
pub const RANDOM_MIN_BYTES: usize = 1280;

/// The share of lines in a template that two or more lines share, for text
/// to be a log. Of Loghub's 978 full Hadoop logs, the 964 of twenty lines or more
/// average 0.686, their messages varying; with the lead a log has, 856
/// reach 0.6 and 64 reach 0.9. Of the corpus's 15,519 other texts, 165 have
/// twenty lines and that lead, and 161 of them reach 0.6, six more than
/// reach 0.9; a table reading names 155 of the 161 first.
pub const LOG_REPEATED_FLOOR: f64 = 0.6;

/// The share of lines a timestamp opens, within [`LOG_STAMP_WITHIN`]
/// tokens, or a number leads, for text to be a log, counted over the lines
/// that open with neither a space nor a tab and have a token, so that an
/// indented stack trace does not dilute it. All 964 of Loghub's full Hadoop
/// logs of twenty lines or more reach it, where counted over every line 952
/// do; of the corpus's 15,519 other texts, 165 of twenty lines or more
/// reach it, and 163 over every line.
pub const LOG_LEAD_FLOOR: f64 = 0.5;

/// The fewest lines over which a log is read, and the fewest lines on which
/// its lead must appear.
pub const LOG_MIN_LINES: usize = 20;

/// The share of a timestamp lead's steps that may go back, for text to be a
/// log. Loghub's Apache sample goes back on 33 of its 1,999 steps, its lines
/// written a little out of order, and every full Hadoop log on 0.11% or
/// fewer; change logs dated newest first go back on 13.7% of their steps
/// and more, and test tables of random dates on about half.
pub const LOG_STAMP_BACK: f64 = 0.02;

/// The share of a number lead's steps that may go back, for text to be a
/// log. No number-led log measured goes back at all: Loghub's BGL and HDFS
/// samples and NetBeans' stacktrace.log; a listing's offsets reset at each
/// block, and 425 of the 463 DSL corpus listings that read as logs by
/// templates and lead alone go back on more than 0.5% of their steps.
pub const LOG_NUMBER_BACK: f64 = 0.005;

/// The share of the lines with a log's lead that have a word after it, for
/// text to be a log: a log line carries a message. Every lead line of all
/// 856 Hadoop logs and of the 14 Loghub samples the clock keeps has one. Of
/// the 1,968 code corpus inputs that templates and lead alone read as logs,
/// 16 have a lead that moves as a clock, and 2 of those reach this share:
/// NetBeans' stacktrace.log, and a database dump's rows, which are a
/// table's.
pub const LOG_MESSAGE_FLOOR: f64 = 0.9;

/// The share of bytes that may be foreign control bytes, below which bytes
/// that contain one still read as text. Over 827,564 files of the corpus, the
/// code and DSL trees, enwik8 and enwik9, 598 well-formed UTF-8 files read
/// as binary data for such a byte; read by hand, 404 were text and 191
/// binary. Under 2%, with [`TEXT_ENTROPY_FLOOR`], 253 of the texts read as
/// text and none of the binaries: autoconf scripts with a bell, texts that
/// end in a DOS Ctrl-Z, terminal captures. The nearest binaries, strings
/// with length bytes, measured 3.1% and 4.6%.
pub const TEXT_CONTROL_CEILING: f64 = 0.02;

/// The entropy in bits per byte that bytes with a foreign control byte must
/// reach to read as text. One byte repeated with control bytes among
/// it is not text: brotli's backward65536 measured 0.07 bits. Two texts of
/// one repeated character measured 0.15 and 0.94, and every other text
/// under [`TEXT_CONTROL_CEILING`] 1.27 and more.
pub const TEXT_ENTROPY_FLOOR: f64 = 1.0;

/// Whether `b` is a foreign control byte: below 0x20, and not tab, line
/// feed, vertical tab, form feed, carriage return or escape, which text
/// contains.
#[must_use]
pub fn foreign_control(b: u8) -> bool {
    b < 0x20 && !matches!(b, b'\t' | b'\n' | 0x0B | 0x0C | b'\r' | 0x1B)
}

/// Whether well-formed UTF-8 `bytes` read as text by the foreign control
/// bytes they contain: none, or fewer than [`TEXT_CONTROL_CEILING`] of them
/// with an entropy of [`TEXT_ENTROPY_FLOOR`] at least.
#[must_use]
pub fn text_by_controls(bytes: &[u8]) -> bool {
    // The control bytes are counted a block at a time and the ceiling checked
    // after each, so bytes thick with them are left at most a block past the
    // byte that reaches it.
    const BLOCK: usize = 16 * 255;
    let ceiling = TEXT_CONTROL_CEILING * bytes.len() as f64;
    let mut controls = 0usize;
    for block in bytes.chunks(BLOCK) {
        controls += crate::span_simd::foreign_controls(block);
        if controls != 0 && controls as f64 >= ceiling {
            return false;
        }
    }
    controls == 0 || crate::decoded::entropy(bytes) >= TEXT_ENTROPY_FLOOR
}

/// [`text_by_controls`] one byte per step, leaving at the byte that reaches
/// the ceiling: the reference against which the reading a block at a time
/// is checked.
#[cfg(test)]
pub(crate) fn text_by_controls_a_byte_a_step(bytes: &[u8]) -> bool {
    let ceiling = TEXT_CONTROL_CEILING * bytes.len() as f64;
    let mut controls = 0usize;
    for &b in bytes {
        if foreign_control(b) {
            controls += 1;
            if controls as f64 >= ceiling {
                return false;
            }
        }
    }
    controls == 0 || crate::decoded::entropy(bytes) >= TEXT_ENTROPY_FLOOR
}

/// The readings of a decoded text the fused reading weighs, in the order
/// [`text_readings`] gives them and `src/measured/utf16.tsv` lists them:
/// the share of the significant tokens that are words, supertokens per
/// significant token, then each axis's mean or share over every token of
/// the text's lex, as `yaml::readings` reads a profile.
pub const TEXT_READINGS: [&str; 24] = [
    "words",
    "supertokens",
    "magnitude_mean",
    "magnitude_spread",
    "stress_depth",
    "shape_distinct",
    "spectral_entropy",
    "echo_novel",
    "echo_recurring",
    "observation_causal",
    "observation_anticausal",
    "observation_centered",
    "observation_disagreement",
    "observation_revision",
    "seam_forward",
    "seam_backward",
    "seam_strength",
    "seam_asymmetry",
    "flow_slope",
    "flow_drift",
    "flow_volatility",
    "observation_contested",
    "flow_steady",
    "spectral_period_strength",
];

/// The spectral entropy at or above which a decoded text reads as text
/// whatever the fused reading says: 0.559 as measured, where the readings
/// were written to three decimals, so 0.5585 and more. A script written
/// without spaces lexes a run of its characters as one word, so its
/// magnitude reads as data does, and the fused reading was fitted on almost
/// no such text without ASCII among it; its bytes vary as the bytes of data
/// decoded as UTF-16 do not. glibc's Japanese and Chinese lorem ipsum
/// measured 0.768 and 0.819, the CJK lines of five READMEs 0.717; each of
/// 23 picture regions that open with a UTF-16 byte order mark 0.552 at
/// most, and none of the 26 corpus texts the byte rule reads in the wrong
/// byte order reaches it.
pub const DECODED_ENTROPY_FLOOR: f64 = 0.5585;

/// The fewest code units that a text behind a UTF-16 byte order mark must
/// have for [`decoded_reads_as_text`] to weigh it; a shorter text is UTF-16
/// as the mark says. The readings refused three real texts behind a
/// mark, each too short to read: a file that is only the mark, the mark and
/// `{}`, and xmltest's ext-sa/014.ent of 5 units. Each of 23 picture regions
/// that open with a mark has 31 units or more.
pub const MARKED_TEXT_WEIGHED_FROM: usize = 16;

/// The readings of `text`, UTF-8 made by decoding bytes in another
/// encoding, in the order of [`TEXT_READINGS`]. Each axis is folded
/// over every token with its own field alone, the field dropped before the
/// next is built; the shape axis's share of distinct silhouette classes is
/// counted from the classes, since its monoid appends silhouettes, which a
/// fold copies at each token, and the shares of novel and echoed tokens from
/// the keys' counts, with no frame made. The fields, the folds and the counts
/// are read across the cores from the sizes at which that is faster, each
/// reading the same bits as one walk's.
#[must_use]
pub fn text_readings(text: &[u8]) -> [f64; 24] {
    let tokens = crate::lexer::lex(text);
    readings_beside(text, &tokens, &spectral_of(text, &tokens))
}

/// The spectral profile of `text` folded over `tokens`, its default lex,
/// from a field that reads the entropy and the period alone: the two
/// readings the profile carries, each made just as a field of every reading
/// makes it.
fn spectral_of(text: &[u8], tokens: &[crate::token::Token]) -> crate::profile::SpectralProfile {
    use crate::profile::{AxisCtx, fold_across_cores};
    let mut needs = crate::spectral::Needs::none();
    needs.entropy = true;
    needs.period = true;
    let field = crate::spectral::analyze_needing(text, &crate::spectral::SpectralConfig::default(), needs);
    fold_across_cores(tokens, &AxisCtx { spectral: Some(&field), ..AxisCtx::new(text) })
}

/// The half of [`spectral_of`] a field of the entropy alone makes, with no
/// period, or the half a field of the period alone makes, with no entropy:
/// each token is read from the field and joined as [`spectral_of`]'s fold joins
/// it, in runs across the cores. The sums are exact and the period is the first
/// strongest token's, so each half is the whole profile's, bit for bit.
fn spectral_half(text: &[u8], tokens: &[crate::token::Token], half: SpectralHalf) -> crate::profile::SpectralProfile {
    use crate::profile::{AxisProfile, SpectralProfile, UnitSum, fold_profiles, runs_across_cores};
    let mut needs = crate::spectral::Needs::none();
    match half {
        SpectralHalf::Entropy => needs.entropy = true,
        SpectralHalf::Period => needs.period = true,
    }
    let field = crate::spectral::analyze_needing(text, &crate::spectral::SpectralConfig::default(), needs);
    fold_profiles(&runs_across_cores(tokens, |_, run| {
        run.iter().fold(SpectralProfile::identity(), |sum, t| {
            let (entropy, period, period_strength) = field.entropy_and_period(t.start(), t.end());
            sum.combine(&match half {
                SpectralHalf::Entropy => SpectralProfile { entropy_sum: UnitSum::of(entropy), count: 1, period: 0, period_strength: 0.0 },
                SpectralHalf::Period => SpectralProfile { entropy_sum: UnitSum::default(), count: 1, period, period_strength },
            })
        })
    }))
}

/// Which half of a spectral profile [`spectral_half`] makes.
#[derive(Clone, Copy)]
enum SpectralHalf {
    Entropy,
    Period,
}

/// What [`readings_beside`] counts of a run of tokens: how many are significant,
/// how many are words, and their silhouette classes, each once, ascending.
struct Counted {
    significant: usize,
    words: usize,
    classes: Vec<u32>,
}

impl Counted {
    /// What `tokens`, a lex of `text`, count, in runs across the cores.
    fn of(text: &[u8], tokens: &[crate::token::Token]) -> Counted {
        let each_once = |mut classes: Vec<u32>| {
            classes.sort_unstable();
            classes.dedup();
            classes
        };
        let runs = crate::profile::runs_across_cores(tokens, |_, run| Counted {
            significant: run.iter().filter(|t| t.is_significant()).count(),
            words: run.iter().filter(|t| t.kind == TokenKind::Word).count(),
            classes: each_once(run.iter().map(|t| crate::shape::shape_class(t.kind, &text[t.span()])).collect()),
        });
        Counted {
            significant: runs.iter().map(|run| run.significant).sum(),
            words: runs.iter().map(|run| run.words).sum(),
            classes: each_once(runs.into_iter().flat_map(|run| run.classes).collect()),
        }
    }
}

/// The seam profile of `text` over `tokens`, its default lex.
fn seam_of(text: &[u8], tokens: &[crate::token::Token]) -> crate::profile::SeamProfile {
    use crate::profile::{AxisCtx, fold_across_cores};
    let cfg = crate::seam::SeamConfig::default();
    let field = if crate::seam::reads_across_cores(text, &cfg) {
        crate::seam::read_across_cores(text, tokens, &cfg)
    } else {
        crate::seam::analyze(text)
    };
    fold_across_cores(tokens, &AxisCtx { seam: Some(&field), ..AxisCtx::new(text) })
}

/// [`text_readings`] of `text`, with `tokens` its default lex and `spectral`
/// its spectral profile already made.
fn readings_beside(
    text: &[u8],
    tokens: &[crate::token::Token],
    spectral: &crate::profile::SpectralProfile,
) -> [f64; 24] {
    use crate::profile::{AxisCtx, FlowProfile, MagnitudeProfile, ObservationProfile, StressProfile, fold_across_cores};
    let bare = AxisCtx::new(text);
    let magnitude: MagnitudeProfile = fold_across_cores(tokens, &bare);
    let stress: StressProfile =
        fold_across_cores(tokens, &AxisCtx { stress: Some((&crate::stress::analyze_across_cores(tokens, text), tokens)), ..bare });
    let (novel, echoed) = crate::echo::novel_and_echoed(tokens, text);
    let observation: ObservationProfile =
        fold_across_cores(tokens, &AxisCtx { observation: Some(&crate::observation::analyze_across_cores(text)), ..bare });
    let seam = seam_of(text, tokens);
    let flow: FlowProfile =
        fold_across_cores(tokens, &AxisCtx { flow: Some((&crate::flow::analyze_across_cores(tokens, text), tokens)), ..bare });
    let Counted { significant, words, classes } = Counted::of(text, tokens);
    let supertokens = crate::supertoken::supertokens_from(tokens, text).len();
    let count = tokens.len().max(1) as f64;
    let share = |n: usize| if significant == 0 { 0.0 } else { n as f64 / significant as f64 };
    let per_token = |n: usize| n as f64 / count;
    [
        share(words),
        share(supertokens),
        f64::from(magnitude.mean()),
        f64::from(magnitude.std_dev()),
        f64::from(stress.mean_depth()),
        classes.len() as f64 / count,
        f64::from(spectral.mean_entropy()),
        per_token(novel),
        per_token(echoed),
        f64::from(observation.mean_causal()),
        f64::from(observation.mean_anticausal()),
        f64::from(observation.mean_centered()),
        f64::from(observation.mean_disagreement()),
        f64::from(observation.revision()),
        f64::from(seam.mean_fwd()),
        f64::from(seam.mean_bwd()),
        f64::from(seam.mean_strength()),
        f64::from(seam.asymmetry()),
        f64::from(flow.mean_slope()),
        f64::from(flow.drift()),
        f64::from(flow.volatility()),
        per_token(observation.contested as usize),
        per_token(flow.steady as usize),
        f64::from(spectral.period_strength),
    ]
}

/// The fused reading's table, fitted by `examples/measure_utf16.rs --fit`:
/// a logistic regression over [`TEXT_READINGS`], each class weighed
/// equally, with a ridge of 0.001 a row, on the training half (the CRC-32
/// of the path even) of every text of the corpus and of 36,923 texts in 38
/// languages from the code corpus (the tldr pages, glibc's message
/// catalogs and strcoll inputs, and one file of the Japanese and Chinese
/// lines of five READMEs, nine in ten of their characters other than
/// ASCII), each written as UTF-16 and read in its own byte order against
/// the other order. On every text held out of the fit, as the byte rule's
/// veto with [`DECODED_ENTROPY_FLOOR`] beside it, 16,059 of 16,093
/// right BOM-less readings held, and all 26 wrong-order readings and
/// brotli's empty.compressed.18, a binary the byte rule reads, did not;
/// behind a byte order mark, 11 real UTF-16 files held and none of 23
/// picture regions that open with a mark.
///
/// The fit read each sum in a profile as `f32`s added in runs of 64 joined in
/// pairs. [`text_readings`] reads the same sums kept exactly, and on all
/// 52,858 rows `measure_utf16 --encode --verdict` gives over the corpus the
/// two give the same verdict in each byte order.
const FUSED_TABLE: &str = include_str!("measured/utf16.tsv");

/// One reading's term in the fused reading: whether it enters on a log
/// scale, `ln(1 + x)` with its sign, its weight, and the mean and spread by
/// which it is standardized.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FusedTerm {
    log: bool,
    weight: f64,
    mean: f64,
    spread: f64,
}

/// The fused reading: its intercept and a term for each of
/// [`TEXT_READINGS`], in their order.
#[derive(Clone, Debug, PartialEq)]
struct Fused {
    intercept: f64,
    terms: Vec<FusedTerm>,
}

/// The fused reading in a table: a header, the intercept, then one line
/// for each of [`TEXT_READINGS`] in order, each a name, a scale (`linear`
/// or `log`), the weight, the mean and the spread, separated by tabs.
///
/// # Errors
///
/// A line that is not the reading it should be with a scale and three
/// numbers, naming it.
fn parse_fused(table: &str) -> Result<Fused, String> {
    let mut lines = table.lines().filter(|l| !l.is_empty());
    match lines.next() {
        Some("reading\tscale\tweight\tmean\tspread") => {}
        other => return Err(format!("the header is {other:?}")),
    }
    let mut row = |name: &str| -> Result<FusedTerm, String> {
        let line = lines.next().ok_or_else(|| format!("no line for {name}"))?;
        let cells: Vec<&str> = line.split('\t').collect();
        let [read, scale, weight, mean, spread] = cells[..] else {
            return Err(format!("{line:?}: {} cells, not five", cells.len()));
        };
        if read != name {
            return Err(format!("{line:?}: {read} where {name} belongs"));
        }
        let log = match scale {
            "linear" => false,
            "log" => true,
            other => return Err(format!("{line:?}: the scale {other:?}, not linear or log")),
        };
        let number = |cell: &str| cell.parse::<f64>().map_err(|e| format!("{line:?}: {cell:?}: {e}"));
        Ok(FusedTerm { log, weight: number(weight)?, mean: number(mean)?, spread: number(spread)? })
    };
    let intercept = row("intercept")?.weight;
    let terms = TEXT_READINGS.iter().map(|name| row(name)).collect::<Result<Vec<_>, String>>()?;
    match lines.next() {
        None => Ok(Fused { intercept, terms }),
        Some(extra) => Err(format!("{extra:?}: a line past the last reading")),
    }
}

fn fused() -> &'static Fused {
    static FUSED: SetOnce<Fused> = SetOnce::new();
    FUSED.get_or_build(|| parse_fused(FUSED_TABLE).unwrap_or_else(|e| panic!("src/measured/utf16.tsv: {e}")))
}

/// The fused reading's score for `readings`, [`text_readings`] of a decoded
/// text: zero or more where they read as text.
#[must_use]
pub fn fused_score(readings: &[f64; 24]) -> f64 {
    let model = fused();
    model.terms.iter().zip(readings).fold(model.intercept, |score, (term, &x)| {
        let x = if term.log { x.signum() * x.abs().ln_1p() } else { x };
        score + term.weight * (x - term.mean) / term.spread
    })
}

/// Whether `text`, UTF-8 made by decoding bytes in another encoding, reads
/// as text rather than as decoded data: its spectral entropy reaches
/// [`DECODED_ENTROPY_FLOOR`], or the fused reading scores its
/// [`text_readings`] as text.
#[must_use]
pub fn decoded_reads_as_text(text: &[u8]) -> bool {
    use std::hash::BuildHasher;
    let key = (DECODED_KEYS.with(|keys| keys.hash_one(text)), text.len());
    if let Some(read) = DECODED.with_borrow(|seen| seen.iter().find(|(k, _)| *k == key).map(|&(_, read)| read)) {
        return read;
    }
    // The spectral entropy answers for most texts by itself, so it is read
    // first, over the default lex made across the cores, which gives the
    // tokens the serial lexer gives, from a field of the entropy alone; the
    // other readings, the period among them, are made only where it is under
    // the floor.
    let tokens = crate::lattice::whole_lex(text);
    let entropy = spectral_half(text, &tokens, SpectralHalf::Entropy);
    let read = f64::from(entropy.mean_entropy()) >= DECODED_ENTROPY_FLOOR || {
        let period = spectral_half(text, &tokens, SpectralHalf::Period);
        let spectral = crate::profile::SpectralProfile { period: period.period, period_strength: period.period_strength, ..entropy };
        fused_score(&readings_beside(text, &tokens, &spectral)) >= 0.0
    };
    DECODED.with_borrow_mut(|seen| {
        seen.insert(0, (key, read));
        seen.truncate(DECODED_KEPT);
    });
    read
}

/// For how many of the last texts it weighed [`decoded_reads_as_text`] keeps
/// the answer on each thread, by the text's hash and length: detection
/// and a decode weigh one input's text several times over, and each
/// weighing makes its spectral entropy, and every axis of it under the
/// floor.
const DECODED_KEPT: usize = 4;

thread_local! {
    static DECODED: std::cell::RefCell<Vec<((u64, usize), bool)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The keys with which [`decoded_reads_as_text`] hashes texts, drawn at
    /// random for each thread, so no input can be made to share another's
    /// hash.
    static DECODED_KEYS: std::hash::RandomState = std::hash::RandomState::new();
}

/// The measured types of binary `input`: a PCM stream, pixel rows, code of
/// an architecture, random bytes, each where its rule holds. A stable tone
/// has a row period too and pixel rows change smoothly, so the two are told
/// apart by the center: samples center on zero, pixel values do not, and
/// where the PCM rule holds the rows are not named.
#[must_use]
pub fn binary(input: &[u8]) -> Vec<DetectedType> {
    let hist = Histogram::of(input);
    let mut out = Vec::new();
    match pcm(input) {
        Some(found) => out.push(found),
        None => out.extend(pixels(input)),
    }
    // A sample stream is neither code nor random, whatever its bytes score.
    if out.is_empty() {
        out.extend(code(&hist));
        out.extend(random(&hist));
    }
    out
}

/// The measured type of text `input`: a log, where its lines say so. Its
/// lead is the timestamp where timestamps lead the unindented lines, the
/// number where numbers do; it must move as a clock with words after it, on
/// lines that are not a table's rows, and the templates are mined only for
/// a text whose lead does.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports for a run of lead lines.
pub fn text(input: &[u8]) -> Result<Option<DetectedType>, String> {
    Ok(read_lines(input)?.found.map(|(found, _)| found))
}

/// [`text`] read from `toks`, the tokens the default lex of `input` makes,
/// as a scan keeps them: the same reading, with no line lexed again except
/// one whose edge a significant token crosses.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports for a run of lead lines.
pub fn text_over(input: &[u8], toks: &[crate::token::Token]) -> Result<Option<DetectedType>, String> {
    let sig = crate::nfa::Stitched::significant_of(toks);
    Ok(read_lines_over(input, &crate::nfa::Stitched::new(toks, &sig))?.found.map(|(found, _)| found))
}

/// The entries of a log whose entries run several lines, and the seam: the
/// byte where the first entry opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntries {
    /// The byte where the first entry opens. Each line before it is a record
    /// of its own, as it is without entries, and together they are the
    /// log's lines before its first entry.
    pub seam: usize,
    /// Each entry, ascending: from its opening line's start to the end of the
    /// last line before the next opening line, or of the input's last line.
    pub entries: Vec<(usize, usize)>,
}

impl LogEntries {
    /// The records of `input` under these entries: each line before the
    /// seam, then each entry.
    #[must_use]
    pub fn records(&self, input: &[u8]) -> Vec<(usize, usize)> {
        let mut out = crate::records::lines(&input[..self.seam]);
        out.extend_from_slice(&self.entries);
        out
    }
}

/// The entries of `input` where it reads as a log whose entries run several
/// lines, as [`text`] reads it, cut as `entries_of` cuts them; `None`
/// where it does not read as a log, or reads as a log each of whose lines
/// opens an entry.
/// Read over one lex of `input` into the lexer's parts.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports for a run of lead lines.
pub fn log_entries(input: &[u8]) -> Result<Option<LogEntries>, String> {
    crate::parallel_lex::lex_significant_parts_held(input, |parts| log_entries_parts(input, parts))
}

/// [`log_entries`] read from `lexed`, a whole default lex of `input` through
/// which a scan read it.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports for a run of lead lines.
pub(crate) fn log_entries_lexed(input: &[u8], lexed: crate::engine::Lexed<'_>) -> Result<Option<LogEntries>, String> {
    match lexed {
        crate::engine::Lexed::Parts(parts) => log_entries_parts(input, parts.parts()),
        crate::engine::Lexed::Tokens(toks) => log_entries_over(input, toks.tokens()),
    }
}

/// [`log_entries`] read from `parts`, the significant parts of a whole default
/// lex of `input`.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports for a run of lead lines.
fn log_entries_parts(input: &[u8], parts: &[crate::lexer::Significant]) -> Result<Option<LogEntries>, String> {
    let bases = crate::nfa::Parts::bases_of(parts);
    log_entries_in(input, &crate::nfa::Parts::new(parts, &bases))
}

/// [`log_entries`] read from `toks`, the tokens the default lex of `input`
/// makes, as [`text_over`] reads them.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports for a run of lead lines.
pub fn log_entries_over(input: &[u8], toks: &[crate::token::Token]) -> Result<Option<LogEntries>, String> {
    let sig = crate::nfa::Stitched::significant_of(toks);
    log_entries_in(input, &crate::nfa::Stitched::new(toks, &sig))
}

/// [`log_entries`] read from `stream`, the significant tokens of `input`'s
/// default lex in order, in whichever form a scan keeps them.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports for a run of lead lines.
pub(crate) fn log_entries_in<S: crate::nfa::SigStream + Sync>(input: &[u8], stream: &S) -> Result<Option<LogEntries>, String> {
    read_lines_over(input, stream).map(|read| read.entries())
}

/// A text's log reading with the lines it was read over: the log it reads
/// as and the lead bit of that log's lines, and each line with its leads.
struct LogLines {
    found: Option<(DetectedType, u8)>,
    spans: Vec<(usize, usize)>,
    leads: Vec<u8>,
}

impl LogLines {
    /// The entries of the log these lines read as, cut at its lead.
    fn entries(&self) -> Option<LogEntries> {
        let (_, bit) = self.found.as_ref()?;
        entries_of(&self.spans, &self.leads, *bit)
    }
}

/// The log reading of `input` over its lines, each lexed on its own.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports for a run of lead lines.
fn read_lines(input: &[u8]) -> Result<LogLines, String> {
    read_with(input, |spans| line_pass(input, spans), || crate::templates::Mining::mine(input))
}

/// The log reading of `input` over `stream`, the significant tokens of its
/// default lex.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports for a run of lead lines.
fn read_lines_over<S: crate::nfa::SigStream + Sync>(input: &[u8], stream: &S) -> Result<LogLines, String> {
    read_with(input, |spans| line_pass_over(input, spans, stream), || crate::templates::Mining::mine_stream(stream, input))
}

/// The log reading of `input`: its lines, the pass `pass_of` reads over
/// them, and the log [`log_of`] decides, `mine` giving the templates.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports for a run of lead lines.
fn read_with(
    input: &[u8],
    pass_of: impl FnOnce(&[(usize, usize)]) -> (LinePass, Vec<u8>),
    mine: impl FnOnce() -> crate::templates::Mining,
) -> Result<LogLines, String> {
    let spans = crate::records::lines(input);
    if spans.len() < LOG_MIN_LINES {
        return Ok(LogLines { found: None, spans, leads: Vec::new() });
    }
    let (pass, leads) = pass_of(&spans);
    let found = log_of(input, &spans, &pass, &leads, mine)?;
    Ok(LogLines { found, spans, leads })
}

/// The entries of a log whose lines `spans` lead with `bit`, each line's
/// leads in `leads`: an entry opens at a line with the lead, and every
/// other line, blank ones included, continues the entry above it, so an
/// entry runs from its opening line's start to the end of the line before
/// the next opening line. The seam is the first opening line's start, and
/// the lines before it are in no entry. `None` where every line from the
/// first opening line on opens an entry, so that no entry runs past its own
/// line.
fn entries_of(spans: &[(usize, usize)], leads: &[u8], bit: u8) -> Option<LogEntries> {
    let opens: Vec<usize> = (0..spans.len()).filter(|&k| leads[k] & bit != 0).collect();
    let first = *opens.first()?;
    if opens.len() == spans.len() - first {
        return None;
    }
    let entries = opens
        .iter()
        .enumerate()
        .map(|(i, &k)| {
            let last = opens.get(i + 1).map_or(spans.len(), |&next| next) - 1;
            (spans[k].0, spans[last].1)
        })
        .collect();
    Some(LogEntries { seam: spans[first].0, entries })
}

/// The log `input` reads as, from `pass` over its lines `spans` and each
/// line's `leads`, as [`text`] decides it, with the lead bit that log's
/// lines have: [`STAMP_LEAD`] where timestamps lead them, [`NUMBER_LEAD`]
/// where numbers do. `mine` gives the templates of `input`'s lines, and is
/// called only for a text whose lead moves as a clock with a message and
/// is not a table's rows.
///
/// # Errors
///
/// What [`crate::csv::read_table`] reports for a run of lead lines.
fn log_of(
    input: &[u8],
    spans: &[(usize, usize)],
    pass: &LinePass,
    leads: &[u8],
    mine: impl FnOnce() -> crate::templates::Mining,
) -> Result<Option<(DetectedType, u8)>, String> {
    let (clock, stamp, led, leading, lead_lines, bit) = if share(pass.stamped_flush, pass.flush) >= LOG_LEAD_FLOOR {
        (pass.stamp, true, "a timestamp", pass.stamped_flush, pass.stamped, STAMP_LEAD)
    } else if share(pass.numbered_flush, pass.flush) >= LOG_LEAD_FLOOR {
        (pass.number, false, "a number", pass.numbered_flush, pass.numbered, NUMBER_LEAD)
    } else {
        return Ok(None);
    };
    if !clock.is_clock(stamp) || clock.message() < LOG_MESSAGE_FLOOR {
        return Ok(None);
    }
    let tabled = tabled_lines(input, spans, leads, bit)?;
    if 2 * tabled >= lead_lines {
        return Ok(None);
    }
    let reading = reading_of(pass, spans.len(), &mine());
    if reading.repeated < LOG_REPEATED_FLOOR {
        return Ok(None);
    }
    let mut evidence = vec![
        format!("{} of {} lines in a template two or more lines share", (reading.repeated * reading.lines as f64).round(), reading.lines),
        format!("{leading} of {} unindented lines led by {led}", pass.flush),
        if stamp {
            format!("the lead goes back on {} of {} steps and rises on {}", clock.down, clock.steps(), clock.rises())
        } else {
            format!("the lead goes back on {} of {} steps and rises on {}, {} of them as an index does", clock.down, clock.steps(), clock.rises(), clock.index)
        },
        format!("{} of {} lead lines with a word after the lead", clock.worded, clock.values),
    ];
    if tabled > 0 {
        evidence.push(format!("{tabled} of {lead_lines} lead lines read as a table's rows, the lead the value of its cell"));
    }
    if clock.unread > 0 {
        evidence.push(format!("{} lead tokens with no value TREX reads", clock.unread));
    }
    let found = DetectedType {
        name: "log",
        what: "a log",
        category: Category::Text,
        strength: Strength::Measured,
        fields: vec![
            Field::int("lines", reading.lines as u64),
            Field::int("templates", reading.templates as u64),
            Field::num("covered", reading.repeated, 3),
            Field::num("stamped", reading.stamped_flush, 3),
        ],
        evidence,
        lens: None,
        inner: None,
    };
    Ok(Some((found, bit)))
}

/// The rows the pixel detector names for `input`: the row length in bytes,
/// the channels a pixel has, the pixels in a row, and how many whole rows
/// the bytes contain, with the row period's strength.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelRows {
    pub row_length: usize,
    pub channels: usize,
    pub width: usize,
    pub rows: usize,
    pub strength: f64,
}

/// The pixel rows `input` reads as, by the rule the pixel detector applies:
/// over at least [`PIXELS_MIN_BYTES`], a row period a whole number of
/// channels long whose diagonal neighbors reach [`PIXEL_DIAGONAL_FLOOR`]
/// of it and whose every lane is smooth to [`LANE_FLOOR`]; `None` where the
/// bytes do not read as pixel rows.
#[must_use]
pub fn pixel_layout(input: &[u8]) -> Option<PixelRows> {
    if input.len() < PIXELS_MIN_BYTES {
        return None;
    }
    let reading = pixel_reading(input)?;
    let found = reading.row;
    if found.lag % reading.channels != 0 || reading.diagonal < PIXEL_DIAGONAL_FLOOR || reading.lane_min < LANE_FLOOR {
        return None;
    }
    Some(PixelRows {
        row_length: found.lag,
        channels: reading.channels,
        width: found.lag / reading.channels,
        rows: input.len() / found.lag,
        strength: found.r,
    })
}

/// The measured type of the pixel rows that `input` reads as, by the rule of
/// [`pixel_layout`].
pub(crate) fn pixels(input: &[u8]) -> Option<DetectedType> {
    if input.len() < PIXELS_MIN_BYTES {
        return None;
    }
    let reading = pixel_reading(input)?;
    let found = reading.row;
    if found.lag % reading.channels != 0 || reading.diagonal < PIXEL_DIAGONAL_FLOOR || reading.lane_min < LANE_FLOOR {
        return None;
    }
    let channels = reading.channels;
    let fields = vec![
        Field::int("row_length", found.lag as u64),
        Field::int("channels", channels as u64),
        Field::int("width", (found.lag / channels) as u64),
        Field::int("bits_per_channel", 8u64),
        Field::int("rows", (input.len() / found.lag) as u64),
        Field::num("period_strength", found.r, 3),
    ];
    Some(DetectedType {
        name: "pixels",
        what: "raw pixel rows",
        category: Category::Image,
        strength: Strength::Measured,
        fields,
        evidence: vec![
            format!("a row period of {} bytes, correlation {:.3}, its diagonal neighbors at {:.2} of it", found.lag, found.r, reading.diagonal),
            format!("a pixel period of {channels} bytes, correlation {:.3}, every lane smooth to {:.2}", reading.channel_r, reading.lane_min),
        ],
        lens: None,
        inner: None,
    })
}

/// The PCM layout `input` reads as, by the rule the pcm detector applies:
/// over at least [`PCM_MIN_BYTES`], the reading [`pcm_pick`] picks among
/// [`pcm_readings`]; `None` where the bytes do not read as PCM. Only the
/// layouts [`pcm_pick`] weighs have their steps read.
#[must_use]
pub fn pcm_layout(input: &[u8]) -> Option<PcmReading> {
    if input.len() < PCM_MIN_BYTES {
        return None;
    }
    let readings = pcm_readings_where(input, pcm_admits);
    pcm_pick(&readings).cloned()
}

/// The measured type of the PCM samples that `input` reads as, by the rule of
/// [`pcm_layout`].
pub(crate) fn pcm(input: &[u8]) -> Option<DetectedType> {
    let best = pcm_layout(input)?;
    let frame = (best.bits_per_sample / 8 * best.channels) as usize;
    Some(DetectedType {
        name: "pcm",
        what: "PCM audio samples",
        category: Category::Audio,
        strength: Strength::Measured,
        fields: vec![
            Field::text("encoding", "pcm"),
            Field::int("bits_per_sample", u64::from(best.bits_per_sample)),
            Field::int("channels", u64::from(best.channels)),
            Field::text("byte_order", if best.little { "little" } else { "big" }),
            Field::flag("signed", best.signed),
            Field::int("samples", (input.len() / frame) as u64),
        ],
        evidence: vec![format!(
            "the samples of this layout change least between neighbors: {:.2} bits a byte, correlation {:.3}, {:.0}% of the steps moving, the mean {:.3} of the spread from zero",
            best.bits,
            best.smoothness,
            best.moving * 100.0,
            best.offset
        )],
        lens: None,
        inner: None,
    })
}

fn code(hist: &Histogram) -> Option<DetectedType> {
    let entropy = hist.entropy();
    if hist.n < CODE_MIN_BYTES || !(CODE_ENTROPY_FLOOR..=CODE_ENTROPY_CEILING).contains(&entropy) {
        return None;
    }
    let scores = code_scores(hist);
    let (arch, bytes, lanes) = scores.iter().copied().max_by(|a, b| a.2.total_cmp(&b.2))?;
    if lanes < CODE_FLOOR {
        return None;
    }
    Some(DetectedType {
        name: "code",
        what: "machine code",
        category: Category::Code,
        strength: Strength::Measured,
        fields: vec![Field::text("architecture", arch), Field::num("model_bits", lanes, 3)],
        evidence: vec![format!("{lanes:.3} bits a byte over binary data under the {arch} lane model, {bytes:.3} under its byte model")],
        lens: None,
        inner: None,
    })
}

fn random(hist: &Histogram) -> Option<DetectedType> {
    if hist.n < RANDOM_MIN_BYTES {
        return None;
    }
    let chi_square = hist.chi_square();
    if chi_square > RANDOM_CHI_SQUARE_CEILING {
        return None;
    }
    Some(DetectedType {
        name: "random",
        what: "random bytes",
        category: Category::Random,
        strength: Strength::Measured,
        fields: vec![Field::num("entropy", hist.entropy(), 3), Field::num("chi_square", chi_square, 1)],
        evidence: vec![format!("a byte histogram as flat as random bytes give: chi-square {chi_square:.1} over 255 degrees of freedom")],
        lens: None,
        inner: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect;

    fn corpus_dir() -> std::path::PathBuf {
        match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        }
    }

    /// The directory of the corpus source `source`, as tools/corpus.tsv names
    /// it in its `#dir` lines.
    fn corpus_source_dir(source: &str) -> std::path::PathBuf {
        let dir = include_str!("../tools/corpus.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("#dir\t"))
            .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
            .expect("the manifest names the source's directory");
        corpus_dir().join(dir)
    }

    fn corpus_file(source: &str, path: &str) -> Vec<u8> {
        let file = corpus_source_dir(source).join(path);
        std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", file.display()))
    }

    fn shown(fields: &[Field]) -> Vec<String> {
        fields.iter().map(Field::shown).collect()
    }

    /// The corpus WAV's data chunk, detected inside the WAV, reads as PCM of
    /// the layout its header gives: sixteen bits, two channels, little-endian,
    /// signed.
    #[test]
    fn the_corpus_wavs_data_reads_as_the_pcm_its_header_says() {
        let found = detect(&corpus_file("file-type", "fixture/fixture.wav"));
        assert_eq!(found.types[0].name, "wav");
        let inner = found.types[0].inner.as_deref().expect("the data chunk is detected");
        assert_eq!((inner.types[0].name, inner.types[0].strength), ("pcm", Strength::Measured));
        let fields = shown(&inner.types[0].fields);
        assert_eq!(fields[..5], ["encoding=pcm", "bits_per_sample=16", "channels=2", "byte_order=little", "signed=true"], "{fields:?}");
        assert!(fields.contains(&"samples=27012".to_string()), "{fields:?}");
    }

    /// Channel `ch`'s smoothness, bits, moving share, turns and offset by a
    /// single pass over its samples, every statistic from its own exact sums:
    /// the reference against which the split passes are checked.
    fn one_pass_channel(bytes: &[u8], width: usize, channels: usize, ch: usize, little: bool, signed: bool) -> [f64; 5] {
        let decode = sample_decoder(width, little, signed);
        let mut lag = PairSums::default();
        let (mut count, mut sum, mut squares) = (0usize, 0i128, 0i128);
        let (mut pairs, mut bits, mut moving) = (0usize, 0u128, 0usize);
        let (mut turning_pairs, mut turns) = (0usize, 0usize);
        let mut prev: Option<i64> = None;
        let mut last_step: Option<i64> = None;
        for x in bytes.chunks_exact(width * channels).map(|f| decode(&f[ch * width..(ch + 1) * width])) {
            count += 1;
            sum += i128::from(x);
            squares += i128::from(x) * i128::from(x);
            if let Some(a) = prev {
                lag.add(a, x);
                pairs += 1;
                let step = x - a;
                bits += step_fixed(step.unsigned_abs() + 1);
                if step != 0 {
                    moving += 1;
                    if let Some(before) = last_step {
                        turning_pairs += 1;
                        if (before < 0) != (step < 0) {
                            turns += 1;
                        }
                    }
                    last_step = Some(step);
                }
            }
            prev = Some(x);
        }
        let smoothness = lag.correlation();
        if pairs == 0 {
            return [smoothness, 8.0, 0.0, 0.0, 0.0];
        }
        let rms = (squares as f64 / count as f64).sqrt();
        let offset = if rms <= f64::EPSILON { 0.0 } else { (sum as f64 / count as f64).abs() / rms };
        let turns = if turning_pairs == 0 { 0.0 } else { turns as f64 / turning_pairs as f64 };
        [smoothness, bits as f64 / STEP_UNIT / (pairs * width) as f64, moving as f64 / pairs as f64, turns, offset]
    }

    /// Every layout's reading from [`one_pass_channel`], its channels
    /// combined as [`pcm_readings`] combines them.
    fn one_pass_readings(bytes: &[u8]) -> Vec<PcmReading> {
        let mut out = Vec::new();
        for width in 1..=4usize {
            for channels in [1usize, 2] {
                let orders: &[bool] = if width == 1 { &[true] } else { &[true, false] };
                for &little in orders {
                    for signed in [true, false] {
                        let stats: Vec<[f64; 5]> = (0..channels).map(|ch| one_pass_channel(bytes, width, channels, ch, little, signed)).collect();
                        let mean = |i: usize| stats.iter().map(|s| s[i]).sum::<f64>() / channels as f64;
                        out.push(PcmReading {
                            bits_per_sample: 8 * width as u32,
                            channels: channels as u32,
                            little,
                            signed,
                            smoothness: stats.iter().map(|s| s[0]).fold(f64::INFINITY, f64::min),
                            bits: mean(1),
                            moving: mean(2),
                            turns: stats.iter().map(|s| s[3]).fold(f64::INFINITY, f64::min),
                            offset: stats.iter().map(|s| s[4]).fold(0.0, f64::max),
                        });
                    }
                }
            }
        }
        out
    }

    /// `n` bytes of splitmix64 output from `seed`.
    fn splitmix_bytes(n: usize, seed: u64) -> Vec<u8> {
        let mut state = seed;
        (0..n)
            .map(|_| {
                state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = state;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                (z ^ (z >> 31)) as u8
            })
            .collect()
    }

    /// Two channels of tones, `frames` frames of `width` bytes a sample,
    /// each sample `encode`d from its value at `amplitude` of a full scale.
    fn tones(frames: usize, amplitude: f64, encode: impl Fn(i64) -> Vec<u8>) -> Vec<u8> {
        (0..frames)
            .flat_map(|k| {
                let t = k as f64;
                let left = (amplitude * (t * 0.031).sin()).round() as i64;
                let right = (amplitude * (t * 0.017 + 1.0).sin()).round() as i64;
                encode(left).into_iter().chain(encode(right))
            })
            .collect()
    }

    /// Every reading the split passes give is the single pass's, every float
    /// bit for bit, over noise of every length to two samples of four bytes
    /// each side of a pair, noise across several blocks of sums, tones that
    /// read as PCM in three layouts, and the corpus WAV; and the detector's
    /// pick, which reads the steps of only the layouts it weighs, is the pick
    /// among them all.
    #[test]
    fn the_split_pcm_passes_give_the_single_pass_readings_bit_for_bit() {
        let mut inputs: Vec<Vec<u8>> = (0..=17).map(|n| splitmix_bytes(n, n as u64)).collect();
        inputs.push(splitmix_bytes(4 * SUMS_BLOCK * 2 + 13, 99));
        inputs.push(tones(6000, 9000.0, |v| (v as i16).to_le_bytes().to_vec()));
        inputs.push(tones(6000, 100.0, |v| vec![v as i8 as u8]));
        inputs.push(tones(SUMS_BLOCK + 3000, 3.0e6, |v| vec![(v >> 16) as u8, (v >> 8) as u8, v as u8]));
        inputs.push(corpus_file("file-type", "fixture/fixture.wav"));
        let floats = |r: &PcmReading| [r.smoothness, r.bits, r.moving, r.turns, r.offset].map(f64::to_bits);
        let mut picked = 0;
        for (i, bytes) in inputs.iter().enumerate() {
            let want = one_pass_readings(bytes);
            let got = pcm_readings(bytes);
            assert_eq!(got.len(), 28, "input {i}");
            for (g, w) in got.iter().zip(&want) {
                assert_eq!(g.key(), w.key(), "input {i}");
                assert_eq!(floats(g), floats(w), "input {i} layout {}: {g:?} against {w:?}", g.key());
            }
            if bytes.len() >= PCM_MIN_BYTES {
                let pick = pcm_layout(bytes);
                assert_eq!(pick.as_ref().map(floats), pcm_pick(&want).map(floats), "input {i}");
                assert_eq!(pick.as_ref().map(PcmReading::key), pcm_pick(&want).map(PcmReading::key), "input {i}");
                picked += usize::from(pick.is_some());
            }
        }
        assert!(picked >= 4, "the tones and the WAV read as PCM, so the detector weighs their steps: {picked} picks");
    }

    /// The corpus BMP's pixels, detected inside the BMP, read as rows of
    /// 600 bytes, three channels, 200 pixels wide, as the header says.
    #[test]
    fn the_corpus_bmps_pixels_read_as_rows_of_the_images_width() {
        let found = detect(&corpus_file("file-type", "fixture/fixture.bmp"));
        assert_eq!(found.types[0].name, "bmp");
        let inner = found.types[0].inner.as_deref().expect("the pixels are detected");
        assert_eq!((inner.types[0].name, inner.types[0].strength), ("pixels", Strength::Measured));
        let fields = shown(&inner.types[0].fields);
        assert_eq!(fields[..3], ["row_length=600", "channels=3", "width=200"], "{fields:?}");
        assert!(fields.contains(&"rows=133".to_string()), "{fields:?}");
    }

    /// The random source's megabyte reads as random, and the corpus's
    /// compressed bodies, as near to flat as they are, do not.
    #[test]
    fn the_random_megabyte_reads_as_random_and_a_compressed_body_does_not() {
        let found = detect(&corpus_file("random", "2010-01-01.bin"));
        assert_eq!((found.types[0].name, found.types[0].strength), ("random", Strength::Measured));
        let fields = shown(&found.types[0].fields);
        assert!(fields[0].starts_with("entropy=7.99") || fields[0] == "entropy=8", "{fields:?}");
        let flac = corpus_file("flac", "subset/01 - blocksize 4096.flac");
        let frames = flac_frames(&flac);
        assert!(frames.len() > RANDOM_MIN_BYTES);
        let hist = Histogram::of(frames);
        assert!(hist.entropy() > 7.5 && hist.chi_square() > RANDOM_CHI_SQUARE_CEILING, "entropy {} chi-square {}", hist.entropy(), hist.chi_square());
        assert!(binary(frames).iter().all(|t| t.name != "random"));
    }

    /// Brotli's alice29.txt, a text that ends in a DOS Ctrl-Z, reads as text.
    #[test]
    fn a_text_that_ends_in_a_ctrl_z_reads_as_text() {
        let alice = corpus_file("brotli", "alice29.txt");
        assert_eq!(alice.last(), Some(&0x1A));
        let found = detect(&alice);
        assert_eq!(found.types[0].category, Category::Text, "{}", found.types[0].name);
    }

    /// Foreign control bytes under 2% of a text leave it text, 2% and more
    /// make it data, and one byte repeated among them is data at any share.
    #[test]
    fn foreign_control_bytes_under_the_ceiling_leave_text_text() {
        let line = b"The quick brown fox jumps over the lazy dog, again and again.\n";
        let mut text = line.repeat(10);
        assert!(text_by_controls(&text));
        text.push(0x07);
        assert!(Histogram::of(&text).control_share() < TEXT_CONTROL_CEILING);
        assert!(text_by_controls(&text));
        let mut dense = line.repeat(2);
        dense.extend([0x07, 0x07, 0x07]);
        assert!(Histogram::of(&dense).control_share() >= TEXT_CONTROL_CEILING);
        assert!(!text_by_controls(&dense));
        let mut flat = vec![b'a'; 1000];
        flat.push(0x00);
        assert!(Histogram::of(&flat).control_share() < TEXT_CONTROL_CEILING);
        assert!(!text_by_controls(&flat));
        assert!(text_by_controls(b""));
        assert!(text_by_controls(b"aaaa"));
    }

    /// The reading by control bytes a block at a time is the reading one byte
    /// per step gives: over prose and over one byte repeated, at lengths about a
    /// block and its runs, with every count of control bytes from none to
    /// four past the ceiling, put at the start, spread through, and at the
    /// end.
    #[test]
    fn the_text_reading_by_controls_is_the_one_a_byte_at_a_step_gives() {
        const PROSE: &[u8] = b"The quick brown fox jumps over the lazy dog, and the dog sleeps on. ";
        for len in [0usize, 1, 49, 50, 51, 254, 255, 256, 1000, 4079, 4080, 4081, 8161, 20_000] {
            let ceiling = (TEXT_CONTROL_CEILING * len as f64).ceil() as usize;
            for flat in [false, true] {
                let plain: Vec<u8> = if flat { vec![b'a'; len] } else { PROSE.iter().copied().cycle().take(len).collect() };
                for controls in 0..=(ceiling + 4).min(len) {
                    for placed in 0..3 {
                        let mut bytes = plain.clone();
                        for k in 0..controls {
                            let at = match placed {
                                0 => k,
                                1 => k * len / controls,
                                _ => len - 1 - k,
                            };
                            bytes[at] = 0x07;
                        }
                        assert_eq!(text_by_controls(&bytes), text_by_controls_a_byte_a_step(&bytes), "{controls} control bytes in {len}, flat {flat}, placed {placed}");
                    }
                }
            }
        }
    }

    /// The frames of the FLAC file `b`, past its metadata blocks.
    fn flac_frames(b: &[u8]) -> &[u8] {
        let mut at = 4;
        loop {
            let header = &b[at..at + 4];
            let last = header[0] & 0x80 != 0;
            at += 4 + usize::from(header[1]) * 65536 + usize::from(header[2]) * 256 + usize::from(header[3]);
            if last {
                break;
            }
        }
        &b[at..]
    }

    /// Thirteen of the sixteen Loghub samples read as a log of their 2000
    /// lines. HealthApp's reads whole as a table, every line of it but one
    /// four fields split at a bar, and a log is measured only where no
    /// reading names a type; OpenStack's lines each open with the log file's
    /// own name, so no stamp or number leads them and they read as text;
    /// HPC's lines are out of time order, their lead going down on 1,165 of
    /// the 1,999 steps, so it does not move as a clock and they read as text.
    /// TREX's own source, the corpus's markup and its prose do not read as
    /// logs.
    #[test]
    fn the_loghub_samples_read_as_logs_and_source_and_markup_do_not() {
        let base = corpus_source_dir("loghub");
        let mut logs = 0;
        for entry in std::fs::read_dir(&base).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", base.display())) {
            let system = entry.expect("an entry reads").path();
            if !system.is_dir() {
                continue;
            }
            for file in std::fs::read_dir(&system).expect("a system's directory lists") {
                let file = file.expect("an entry reads").path();
                if file.extension().is_some_and(|e| e == "log") {
                    let found = detect(&std::fs::read(&file).expect("a log reads"));
                    if file.ends_with("OpenStack_2k.log") || file.ends_with("HPC_2k.log") {
                        assert_eq!(found.types[0].name, "text", "{}", file.display());
                        continue;
                    }
                    if file.ends_with("HealthApp_2k.log") {
                        assert_eq!(found.types[0].name, "csv", "{}", file.display());
                        continue;
                    }
                    assert_eq!((found.types[0].name, found.types[0].strength), ("log", Strength::Measured), "{}", file.display());
                    assert!(shown(&found.types[0].fields).contains(&"lines=2000".to_string()), "{}: {:?}", file.display(), found.types[0].fields);
                    logs += 1;
                }
            }
        }
        assert_eq!(logs, 13);
        for (source, path) in [("small", "html5.html"), ("small", "rust.rs"), ("small", "README.md"), ("file-type", "fixture/fixture.xml")] {
            let found = detect(&corpus_file(source, path));
            assert!(found.types.iter().all(|t| t.name != "log"), "{source}/{path} reads as a log");
        }
        let own = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("measured.rs")).expect("this file reads");
        assert!(detect(&own).types.iter().all(|t| t.name != "log"));
    }

    /// The serial fold of the line pass over `spans`, and each line's leads.
    fn serial_pass(text: &[u8], spans: &[(usize, usize)]) -> (LinePass, Vec<u8>) {
        let mut leads = Vec::new();
        let pass = spans.iter().fold(LinePass::default(), |acc, &(s, e)| {
            let (line, lead) = LinePass::of_line(&text[s..e]);
            leads.push(lead);
            acc.combine(&line)
        });
        (pass, leads)
    }

    /// The line pass is a monoid: folded over the lines on either side of any
    /// split it joins to the pass over the whole, the empty pass changes
    /// nothing on either side, and the pass across cores over more than one
    /// block of lines is the serial one.
    #[test]
    fn the_line_pass_joins_at_every_split_and_across_cores() {
        let mut text = String::new();
        for i in 0..60 {
            text.push_str(&format!("2015-10-17 16:52:{:02},{:03} INFO [main] Task {i} started\n", i / 3, (i * 37) % 1000));
            if i % 7 == 0 {
                text.push_str("\tat org.example.Task.run(Task.java:42)\n\t... 3 more\n");
            }
        }
        let text = text.as_bytes();
        let spans = crate::records::lines(text);
        let (whole, _) = serial_pass(text, &spans);
        for k in 0..=spans.len() {
            assert_eq!(serial_pass(text, &spans[..k]).0.combine(&serial_pass(text, &spans[k..]).0), whole, "split at line {k}");
        }
        assert_eq!(LinePass::default().combine(&whole), whole);
        assert_eq!(whole.combine(&LinePass::default()), whole);
        let many: String = (0..3 * LINE_BLOCK[1]).map(|i| format!("{} {} event {i} done\n", 1_445_000_000 + i / 3, i % 5)).collect();
        let spans = crate::records::lines(many.as_bytes());
        assert_eq!(line_pass(many.as_bytes(), &spans), serial_pass(many.as_bytes(), &spans));
    }

    /// The line pass over the significant tokens of a whole lex, read from
    /// the token vector or from the lexer's parts, reads every line as the
    /// line pass lexing each line on its own does, and the log reading over
    /// those tokens gives what [`text`] gives: on a quoted string that runs
    /// across a line end, on CRLF and indented lines, and on every UTF-8
    /// file of the corpus, the whole lex of each file over 32 MiB read from
    /// a spill file.
    #[test]
    fn the_line_pass_over_a_whole_lex_reads_as_the_line_pass() {
        let same = |text: &[u8]| {
            let spans = crate::records::lines(text);
            let (lines, read) = (line_pass(text, &spans), super::text(text));
            // One lex is kept at a time: the readings over the tokens are
            // taken and the tokens let go before the parts are lexed. The
            // tokens of a text over 32 MiB are written to a spill file.
            let (over_tokens, read_tokens) = {
                let stored = if text.len() > 32 << 20 {
                    crate::lexer::lex_stored_as::<crate::lexer::Standard>(text, &crate::custom::ShapeSet::new(), &crate::spill::Placement::Spill(std::env::temp_dir())).expect("the tokens store")
                } else {
                    crate::spill::Store::from(crate::lexer::lex(text))
                };
                let toks = stored.as_slice();
                let sig = crate::nfa::Stitched::significant_of(toks);
                (line_pass_over(text, &spans, &crate::nfa::Stitched::new(toks, &sig)), text_over(text, toks))
            };
            let (over_parts, read_parts) = crate::parallel_lex::lex_significant_parts_held(text, |parts| {
                let bases = crate::nfa::Parts::bases_of(parts);
                let stream = crate::nfa::Parts::new(parts, &bases);
                (line_pass_over(text, &spans, &stream), read_lines_over(text, &stream).map(|r| r.found.map(|(found, _)| found)))
            });
            over_tokens == lines && over_parts == lines && read_tokens == read && read_parts == read
        };
        let made = "2015-10-17 15:38:12,522 INFO [main] a \"quoted\nacross\" line\r\n\tat x.y(Z.java:1)\r\n2015-10-17 15:38:13,000 WARN done\n";
        assert!(same(made.as_bytes()));
        let mut dirs = vec![corpus_dir()];
        let mut read = 0usize;
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
                let path = entry.expect("an entry reads").path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                if std::str::from_utf8(&bytes).is_err() {
                    continue;
                }
                read += 1;
                assert!(same(&bytes), "{}", path.display());
            }
        }
        assert!(read > 10_000, "{read} UTF-8 files read");
    }

    /// A log's entries open at the lines with its lead: a stamped line
    /// opens one, and the flush-left exception line, the stack frame, the
    /// `... 3 more` line and the blank line under it continue it, while a
    /// banner line before the first stamped line is in no entry: the seam is
    /// where the first entry opens, and the banner is a record of its own. A
    /// log each of whose lines is stamped has no entry of several lines, a
    /// listing does not read as a log, and the entries over a whole lex, read as
    /// tokens or in the lexer's parts, are the entries over the lines.
    #[test]
    fn a_logs_entries_open_at_its_lead_and_run_over_the_lines_below() {
        let entries = |text: &str| {
            let bytes = text.as_bytes();
            let found = log_entries(bytes).expect("the table reading of the lead lines runs");
            let toks = crate::lexer::lex(bytes);
            assert_eq!(log_entries_over(bytes, &toks).expect("the table reading of the lead lines runs"), found);
            assert_eq!(read_lines(bytes).expect("the table reading of the lead lines runs").entries(), found);
            found
        };
        let banner = "=== container log ===\n";
        let mut log = banner.to_string();
        for i in 0..30 {
            log.push_str(&format!("2015-10-17 16:52:{:02},{:03} INFO [main] Task {i} started\n", i / 3, (i % 3) * 300));
            if i % 7 == 0 {
                log.push_str("java.io.IOException: retry\n\tat org.example.Task.run(Task.java:42)\n\t... 3 more\n\n");
            }
        }
        let cut = entries(&log).expect("a log with traces under its stamped lines has entries of several lines");
        assert_eq!(cut.entries.len(), 30);
        assert_eq!(cut.seam, banner.len());
        assert_eq!(cut.entries[0].0, cut.seam);
        assert_eq!(
            &log[cut.entries[0].0..cut.entries[0].1],
            "2015-10-17 16:52:00,000 INFO [main] Task 0 started\njava.io.IOException: retry\n\tat org.example.Task.run(Task.java:42)\n\t... 3 more\n"
        );
        assert_eq!(&log[cut.entries[1].0..cut.entries[1].1], "2015-10-17 16:52:00,300 INFO [main] Task 1 started");
        assert!(cut.entries.iter().all(|&(s, _)| log[s..].starts_with("2015-10-17 ")));
        let records = cut.records(log.as_bytes());
        assert_eq!(records.len(), 31);
        assert_eq!(&log[records[0].0..records[0].1], "=== container log ===");
        assert_eq!(&records[1..], &cut.entries[..]);
        let stamped: String = (0..40).map(|i| format!("2015-10-17 16:52:{:02},000 INFO [main] Task {i} started\n", i / 3)).collect();
        assert!(log_of(&stamped).is_some());
        assert_eq!(entries(&stamped), None);
        let listing: String = (0..4).flat_map(|_| (0..10).map(|k| format!("{:04} putobject value {k}\n", 2 * k))).collect();
        assert_eq!(entries(&listing), None);
    }

    /// Over Loghub's full Hadoop logs, the 856 the manifest names as logs
    /// open their entries at their stamped lines: 135 have entries of
    /// several lines, 128,797 entries over 213,396 lines that continue one,
    /// as a count of the lines opening with a date and a clock gives, and
    /// none has a line before its first entry. The entries tile the lines,
    /// the entries over a whole lex are the entries over the lines, and the
    /// files the manifest does not name as logs have none.
    #[test]
    fn the_hadoop_logs_entries_open_at_their_stamped_lines() {
        let base = corpus_source_dir("loghub-hadoop");
        let (mut logs, mut several, mut opened, mut continued) = (0, 0, 0, 0);
        for row in include_str!("../tools/corpus.tsv").lines().filter_map(|line| line.strip_prefix("loghub-hadoop\t")) {
            let mut cells = row.split('\t');
            let (path, truth) = (cells.next().expect("a row names a path"), cells.next().expect("a row names a type"));
            let file = base.join(path);
            let bytes = std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", file.display()));
            let found = log_entries(&bytes).expect("the table reading of the lead lines runs");
            let toks = crate::lexer::lex(&bytes);
            assert_eq!(log_entries_over(&bytes, &toks).expect("the table reading of the lead lines runs"), found, "{path}");
            assert_eq!(read_lines(&bytes).expect("the table reading of the lead lines runs").entries(), found, "{path}");
            if truth != "log" {
                assert_eq!(found, None, "{path}");
                continue;
            }
            logs += 1;
            let Some(cut) = found else {
                continue;
            };
            let lines = crate::records::lines(&bytes);
            assert_eq!(cut.seam, lines[0].0, "{path}: a line before the first entry");
            assert_eq!(cut.records(&bytes), cut.entries, "{path}");
            assert!(cut.entries.windows(2).all(|pair| pair[0].1 + 1 == pair[1].0), "{path}: entries that do not tile the lines");
            assert_eq!(cut.entries.last().map(|e| e.1), lines.last().map(|l| l.1), "{path}");
            several += 1;
            opened += cut.entries.len();
            continued += lines.len() - cut.entries.len();
        }
        assert_eq!((logs, several, opened, continued), (856, 135, 128_797, 213_396));
    }

    /// The measured log type of `text`, its table reading run.
    fn log_of(text: &str) -> Option<DetectedType> {
        super::text(text.as_bytes()).expect("the table reading of the lead lines runs")
    }

    /// A log's lead moves as a clock with words after it: a stamp-led log
    /// whose times repeat and rise unevenly reads as a log, and so does one
    /// led by a date and a clock written as two numbers. A listing's offsets
    /// reset at each block, a counter rises as an index does, and sorted
    /// numbers carry no words after them, so none of the three reads as one.
    #[test]
    fn a_log_leads_with_a_clock_and_a_message_and_listings_do_not() {
        let log: String = (0..40).map(|i| format!("2015-10-17 16:52:{:02},000 INFO [main] Task {i} started\n", i / 3)).collect();
        let found = log_of(&log).expect("a stamp-led log with a clock reads as a log");
        assert_eq!(found.name, "log");
        assert!(found.evidence.iter().any(|e| e == "the lead goes back on 0 of 39 steps and rises on 13"), "{:?}", found.evidence);
        let numbered: String = (0..40).map(|i| format!("081109 {} 148 INFO dfs.DataNode: Received block blk_{i}\n", 203_600 + 7 * i)).collect();
        let found = log_of(&numbered).expect("a log led by a date and a clock as two numbers reads as a log");
        assert!(found.evidence.iter().any(|e| e == "the lead goes back on 0 of 39 steps and rises on 39, 0 of them as an index does"), "{:?}", found.evidence);
        let listing: String = (0..4).flat_map(|_| (0..10).map(|k| format!("{:04} putobject value {k}\n", 2 * k))).collect();
        let reading = log_reading(listing.as_bytes());
        assert!(!reading.number_clock.is_clock(false), "{:?}", reading.number_clock);
        assert!(log_of(&listing).is_none());
        let counter: String = (1..=40).map(|i| format!("{i} item named thing\n")).collect();
        assert_eq!(log_reading(counter.as_bytes()).number_clock.index, 39);
        assert!(log_of(&counter).is_none());
        let data: String = (0..40).map(|i| format!("{} {}\n", 3 * i * i, 7 * i)).collect();
        let reading = log_reading(data.as_bytes());
        assert!(reading.number_clock.is_clock(false) && reading.number_clock.message() == 0.0, "{:?}", reading.number_clock);
        assert!(log_of(&data).is_none());
    }

    /// Lines that have a log's lead but read as a table's rows are not a log: a
    /// database dump's block of stamped rows split at a tab, between the SQL
    /// that opens and closes it, moves as a clock and carries words, and
    /// reads as a table.
    #[test]
    fn a_dumps_stamped_table_rows_are_not_a_log() {
        let mut dump = String::from("--\n-- PostgreSQL database dump\n--\n\nCOPY public.routes (id, created_at, name, hosts, preserve) FROM stdin;\n");
        for i in 0..40 {
            dump.push_str(&format!("{i:08x}-1ee8-4064-817e-5f904bdcf0e1\t2022-05-26 09:04:{:02}\troute{i}\t{{http,https}}\tt\n", i / 4));
        }
        dump.push_str("\\.\n\n");
        let reading = log_reading(dump.as_bytes());
        assert!(reading.stamp_clock.is_clock(true) && reading.stamp_clock.message() == 1.0, "{:?}", reading.stamp_clock);
        assert_eq!(lead_lines_tabled(dump.as_bytes(), true).expect("the table reading runs"), (40, 40));
        assert!(log_of(&dump).is_none());
    }

    /// A separator inside a log's messages does not make its lines a table's
    /// rows: a retry loop whose every message has one semicolon reads as a
    /// table split there, as two of Loghub's full Hadoop logs do, but words
    /// follow its stamp in the stamp's own cell, so the lines read as a log.
    /// A lead is its cell's value where no word follows it before the next
    /// separator outside a bracket pair, or before the line's end.
    #[test]
    fn a_separator_inside_a_logs_messages_makes_no_table_rows() {
        let retries: String = (0..40)
            .map(|i| format!("2015-10-17 15:{:02}:{:02},784 INFO [main] org.apache.hadoop.ipc.Client: Retrying connect to server: 04dn8iq.fareast.corp.microsoft.com/10.86.164.9:49470. Already tried {i} time(s); maxRetries=45\n", 42 + i / 3, 20 * (i % 3)))
            .collect();
        let table = crate::csv::read_table(retries.as_bytes()).expect("the table reading runs").expect("the retries read as a table");
        assert_eq!(table.layout.separator, b';');
        assert_eq!(lead_lines_tabled(retries.as_bytes(), true).expect("the table reading runs"), (40, 0));
        assert_eq!(log_of(&retries).expect("the retry loop reads as a log").name, "log");
        assert!(lead_is_a_cell_value(b"x, 2022-05-26 09:04:20 ,y", true, b','));
        assert!(lead_is_a_cell_value(b"x\t2022-05-26 09:04:20\r", true, b'\t'));
        assert!(lead_is_a_cell_value(b"20171223-22:15:29:606|Step_LSC|30002312|onStandStepChanged 3579", true, b'|'));
        assert!(lead_is_a_cell_value(b"0, 0, Header, 1, 2, 480", false, b','));
        assert!(!lead_is_a_cell_value(b"2022-05-26 09:04:20 INFO a; b", true, b';'));
        assert!(!lead_is_a_cell_value(b"x;2022-05-26 09:04:20 [1;2] INFO; b", true, b';'));
        assert!(!lead_is_a_cell_value(b"081109 203600 148 INFO dfs.DataNode: Received; x", false, b';'));
    }

    /// The autocorrelation by transform over one block is the correlation of
    /// the block with itself at each lag, computed directly, to rounding.
    #[test]
    fn the_block_autocorrelation_agrees_with_the_direct_one() {
        let wav = corpus_file("file-type", "fixture/fixture.wav");
        // A block from the middle of the sound, past the silence it opens with.
        let block = &wav[60000..64096];
        let by_transform = autocorrelation(block, 4096, 16);
        for (lag, &value) in by_transform.iter().enumerate() {
            let expected = if lag == 0 { 1.0 } else { correlation_at(block, lag) };
            assert!((value - expected).abs() < 1e-9, "lag {lag}: {value} by transform, {expected} direct");
        }
        let mut re = vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let mut im = vec![0.0; 8];
        fft(&mut re, &mut im, false);
        assert!(re.iter().all(|&x| (x - 1.0).abs() < 1e-12) && im.iter().all(|&y| y.abs() < 1e-12), "an impulse transforms to ones");
    }

    #[test]
    fn the_shipped_fused_table_has_a_term_for_every_reading() {
        let fused = parse_fused(FUSED_TABLE).expect("the shipped table parses");
        assert_eq!(fused.terms.len(), TEXT_READINGS.len());
        assert_eq!(TEXT_READINGS[SPECTRAL_ENTROPY], "spectral_entropy");
        assert!(fused.intercept.is_finite());
        assert!(fused.terms.iter().all(|t| t.weight.is_finite() && t.mean.is_finite() && t.spread > 0.0));
    }

    #[test]
    fn a_fused_table_names_each_reading_in_its_place() {
        let renamed = FUSED_TABLE.replacen("words\t", "word\t", 1);
        assert!(parse_fused(&renamed).is_err_and(|e| e.contains("word where words belongs")), "{:?}", parse_fused(&renamed));
        let short = "reading\tscale\tweight\tmean\tspread\nintercept\tlinear\t0\n";
        assert!(parse_fused(short).is_err_and(|e| e.contains("3 cells, not five")));
        let scaled = FUSED_TABLE.replacen("\tlog\t", "\tsquare\t", 1);
        assert!(parse_fused(&scaled).is_err_and(|e| e.contains("not linear or log")));
    }

    /// numpy 2.4.2's correlations of the first sixteen digits of pi at lags 1
    /// to 5, and its blocked autocorrelation over two blocks of eight, by
    /// `python -c "import numpy as np; x = np.array([3,1,4,1,5,9,2,6,5,3,5,8,9,7,9,3], dtype=np.float64); y = x - x.mean(); e = (y*y).sum(); print([(y[:-l]*y[l:]).sum()/e for l in range(1,6)])"`
    /// and the same per block of eight, each centered on its own mean, the
    /// lags' sums added over the blocks before dividing. Both sides divide
    /// one exact sum by another once, so the bits agree.
    #[test]
    fn the_exact_correlations_agree_with_numpy() {
        let digits: [u8; 16] = [3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3];
        let at = [0.1810344827586207, 0.13793103448275862, 0.15517241379310345, -0.27586206896551724, -0.08620689655172414];
        for (k, &want) in at.iter().enumerate() {
            assert_eq!(correlation_at(&digits, k + 1), want, "lag {}", k + 1);
        }
        let blocks = [1.0, -0.030352480417754568, 0.01762402088772846, -0.08322454308093995, -0.3877284595300261];
        assert_eq!(lag_autocorrelation(&digits, 8, 4), blocks.to_vec());
        assert_eq!(correlation_at(&[7u8; 40], 3), 0.0, "constant bytes correlate with nothing");
        assert_eq!(lag_autocorrelation(&[7u8; 40], 8, 4), vec![0.0; 5]);
    }

    /// The sums on registers are the ones taken one byte per step: at
    /// every length to 300 from every offset to 3 and at lags to past the
    /// length, over real audio and over bytes of 0xFF, the ones nearest to
    /// carrying, and over the whole of each.
    #[test]
    fn the_sums_on_registers_are_the_sums_a_byte_at_a_step_takes() {
        let wav = corpus_file("file-type", "fixture/fixture.wav");
        let ones = vec![0xFFu8; 25_000];
        for bytes in [&wav[60_000..85_000], &ones[..]] {
            for offset in 0..4 {
                for len in 0..=300 {
                    let span = &bytes[offset..offset + len];
                    assert_eq!(crate::span_simd::byte_sums(span), byte_sums_a_byte_a_step(span), "{len} bytes at {offset}");
                    for lag in [1usize, 2, 3, 15, 16, 17, 64, 65] {
                        let want = if lag >= len { 0 } else { lagged_products_a_byte_a_step(span, lag) };
                        assert_eq!(crate::span_simd::lagged_products(span, lag), want, "{len} bytes at {offset}, lag {lag}");
                    }
                }
            }
            assert_eq!(crate::span_simd::byte_sums(bytes), byte_sums_a_byte_a_step(bytes));
            assert_eq!(crate::span_simd::lagged_products(bytes, 80), lagged_products_a_byte_a_step(bytes, 80));
        }
    }

    /// The seeded stream `tools/histogram_oracle.py` reads, its first `n` bytes.
    fn histogram_stream(n: usize) -> Vec<u8> {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 40) as u8
            })
            .collect()
    }

    /// A histogram as one number: the sum over the values v of the count of v
    /// times 1,000,003 to the power v, modulo 2^61 - 1, as the oracle sums it.
    fn histogram_digest(counts: &[u64; 256]) -> u64 {
        const MODULUS: u128 = (1 << 61) - 1;
        let (mut total, mut power) = (0u128, 1u128);
        for &count in counts {
            total = (total + u128::from(count) * power) % MODULUS;
            power = power * 1_000_003 % MODULUS;
        }
        u64::try_from(total).expect("under 2^61")
    }

    /// numpy's histograms of three inputs' first bytes, whole and in each of
    /// the four lanes, by `python -u -I -X utf8 tools/histogram_oracle.py`: the
    /// input (the seeded stream, zeros, a line of prose repeated), the length,
    /// then the digests of the whole and of lanes 0 to 3.
    const HISTOGRAMS: [(usize, usize, u64, u64, u64, u64, u64); 39] = [
        (0, 0, 0, 0, 0, 0, 0),
        (0, 1, 1111605187980795691, 1111605187980795691, 0, 0, 0),
        (0, 3, 1370676122577677412, 1111605187980795691, 420235011220919192, 2144678932589656480, 0),
        (0, 4, 1988831407539291709, 1111605187980795691, 420235011220919192, 2144678932589656480, 618155284961614297),
        (0, 5, 1207244142944934483, 330017923386438465, 420235011220919192, 2144678932589656480, 618155284961614297),
        (0, 63, 1722757523463818692, 542372218146803140, 1803803847503692255, 737748605086200224, 944675861940817024),
        (0, 64, 1438886797817985263, 542372218146803140, 1803803847503692255, 737748605086200224, 660805136294983595),
        (0, 255, 35492405817909902, 566869346412396529, 2246456905039496573, 1131663128686332170, 702189044107072532),
        (0, 256, 2098647438643752524, 566869346412396529, 2246456905039496573, 1131663128686332170, 459501067719221203),
        (0, 257, 2153625997487270106, 621847905255914111, 2246456905039496573, 1131663128686332170, 459501067719221203),
        (0, 1000, 205852654026189100, 437792362998380213, 1000417542001892236, 963168734215428120, 110317024024182482),
        (0, 4096, 626815394493622411, 1078767113576387222, 2215884548568989529, 208882617591912910, 1734967133183720652),
        (0, 65537, 1718918489662340876, 277112761662900558, 1116703989346921916, 2296075795991956228, 334868951874256125),
        (1, 0, 0, 0, 0, 0, 0),
        (1, 1, 1, 1, 0, 0, 0),
        (1, 3, 3, 1, 1, 1, 0),
        (1, 4, 4, 1, 1, 1, 1),
        (1, 5, 5, 2, 1, 1, 1),
        (1, 63, 63, 16, 16, 16, 15),
        (1, 64, 64, 16, 16, 16, 16),
        (1, 255, 255, 64, 64, 64, 63),
        (1, 256, 256, 64, 64, 64, 64),
        (1, 257, 257, 65, 64, 64, 64),
        (1, 1000, 1000, 250, 250, 250, 250),
        (1, 4096, 4096, 1024, 1024, 1024, 1024),
        (1, 65537, 65537, 16385, 16384, 16384, 16384),
        (2, 0, 0, 0, 0, 0, 0),
        (2, 1, 364006128223732429, 364006128223732429, 0, 0, 0),
        (2, 3, 1595846703817696493, 364006128223732429, 1909105995667331226, 1628577589140326789, 0),
        (2, 4, 1372554563386085943, 364006128223732429, 1909105995667331226, 1628577589140326789, 2082550868782083401),
        (2, 5, 1782666329397291259, 774117894234937745, 1909105995667331226, 1628577589140326789, 2082550868782083401),
        (2, 63, 721539146537012579, 1114540671732512376, 1055183272729391771, 823255438074734223, 34402773214068160),
        (2, 64, 498247006105402029, 1114540671732512376, 1055183272729391771, 823255438074734223, 2116953641996151561),
        (2, 255, 1182812881961013024, 1257552520081735880, 1804073307808305537, 2303937745362686509, 428935327135673000),
        (2, 256, 505547461887645862, 1257552520081735880, 1804073307808305537, 2303937745362686509, 2057512916275999789),
        (2, 257, 282255321456035312, 1034260379650125330, 1804073307808305537, 2303937745362686509, 2057512916275999789),
        (2, 1000, 1404159672031363544, 1727510883049165569, 1435021370123085629, 40845666650427735, 506624761422378562),
        (2, 4096, 1021351842566315922, 206001188563718134, 386974120543547244, 2141500896055474779, 592718646617269716),
        (2, 65537, 374994058889226939, 760796804755780106, 709542500483337346, 548077614232960428, 662420148630843010),
    ];

    #[test]
    fn the_histograms_agree_with_numpy() {
        const PROSE: &[u8] = b"The quick brown fox jumps over the lazy dog, and the dog sleeps on. ";
        let longest = HISTOGRAMS.iter().map(|row| row.1).max().expect("rows");
        let inputs = [histogram_stream(longest), vec![0u8; longest], PROSE.iter().copied().cycle().take(longest).collect()];
        for &(kind, n, whole, l0, l1, l2, l3) in &HISTOGRAMS {
            let h = Histogram::of(&inputs[kind][..n]);
            assert_eq!(h.n, n, "the length of input {kind}'s first {n} bytes");
            assert_eq!(histogram_digest(&h.counts), whole, "the histogram of input {kind}'s first {n} bytes");
            for (lane, want) in [l0, l1, l2, l3].into_iter().enumerate() {
                assert_eq!(histogram_digest(&h.lanes[lane]), want, "lane {lane} of input {kind}'s first {n} bytes");
            }
        }
    }

    /// The histogram from the lanes alone is the one that counts each byte
    /// twice, at every length to 1,100, on the seeded stream and on zeros, and
    /// so is the one `Histogram::of` gives on both sides of where it changes
    /// forms.
    #[test]
    fn the_histogram_from_the_lanes_is_the_one_counted_twice() {
        for bytes in [histogram_stream(1100), vec![0u8; 1100]] {
            for n in 0..=1100 {
                let part = &bytes[..n];
                let twice = Histogram::counted_twice(part);
                assert_eq!(Histogram::from_the_lanes(part), twice, "{n} bytes from the lanes");
                assert_eq!(Histogram::of(part), twice, "{n} bytes");
            }
        }
    }

    /// One round of where a histogram spends its time, for a runner that calls
    /// it once a round: each byte counted twice, and the lanes alone, over the
    /// first four megabytes of the file `TREX_HISTOGRAM_FIXTURE` names in
    /// pieces of each length, in an order the round `TREX_ROUND` names
    /// rotates. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_HISTOGRAM_FIXTURE and TREX_ROUND"]
    fn where_a_histogram_spends_its_time() {
        type Form = fn(&[u8]) -> Histogram;
        const LENGTHS: [usize; 9] = [64, 128, 256, 384, 512, 1024, 2048, 4096, 65_536];
        const AN_ARM: usize = 4 << 20;
        let path = std::env::var("TREX_HISTOGRAM_FIXTURE").expect("TREX_HISTOGRAM_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let all = std::fs::read(&path).expect("the fixture reads");
        assert!(all.len() >= AN_ARM, "the fixture has at least four megabytes");
        let forms: [(&str, Form); 2] = [("counted twice", Histogram::counted_twice), ("from the lanes", Histogram::from_the_lanes)];
        let mut arms: Vec<(String, Form, usize)> = Vec::new();
        for &(name, form) in &forms {
            for &len in &LENGTHS {
                arms.push((format!("{name} {len}"), form, len));
            }
        }
        for k in 0..arms.len() {
            let (label, form, len) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            let mut seen = 0u64;
            for piece in all[..AN_ARM].chunks_exact(*len) {
                seen ^= form(piece).counts[usize::from(piece[0])];
            }
            std::hint::black_box(seen);
            println!("arm\t{label}\t{:.6}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// numpy 2.4.2's blocked autocorrelation of the first twenty digits of pi
    /// over blocks of eight, the last four long, each centered on its own
    /// mean, the lags' sums added over the blocks before dividing, by
    /// `python -c "import numpy as np; x = np.array([3,1,4,1,5,9,2,6,5,3,5,8,9,7,9,3,2,3,8,4], dtype=np.float64); ys = [x[s:s+8] - x[s:s+8].mean() for s in range(0, 20, 8)]; S = sum(np.pad(np.correlate(y, y, mode='full')[len(y)-1:], (0, 8))[:5] for y in ys); print([float(v) for v in S / S[0]])"`.
    /// The transform's summed spectra agree to rounding, the short block's
    /// spectrum taken at the long blocks' length, and so do the direct sums.
    #[test]
    fn the_summed_spectra_agree_with_numpys_blocked_sums() {
        let digits: [u8; 20] = [3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3, 2, 3, 8, 4];
        let want = [1.0, -0.049087982832618025, -0.05525751072961373, -0.06357296137339055, -0.3186695278969957];
        for (name, got) in [("summed spectra", autocorrelation(&digits, 8, 4)), ("direct sums", lag_autocorrelation(&digits, 8, 4))] {
            assert_eq!(got.len(), want.len(), "{name}");
            for (lag, (g, w)) in got.iter().zip(&want).enumerate() {
                assert!((g - w).abs() < 1e-12, "lag {lag}: {g} by the {name}, {w} by numpy");
            }
        }
        assert_eq!(autocorrelation(&[7u8; 40], 8, 4), vec![0.0; 5], "constant bytes correlate with nothing");
        let lags = autocorrelation(&digits, 4, 6);
        assert_eq!(lags[4..].to_vec(), vec![0.0; 3], "a lag of the longest block's length or more is zero: {lags:?}");
    }

    /// The direct lags agree with the transform's, to rounding, over real
    /// audio across several blocks.
    #[test]
    fn the_direct_lags_agree_with_the_transform() {
        let wav = corpus_file("file-type", "fixture/fixture.wav");
        let span = &wav[60000..60000 + 6 * 4096 + 1000];
        let direct = lag_autocorrelation(span, 4096, 8);
        let transform = autocorrelation(span, 4096, 8);
        assert_eq!(direct.len(), transform.len());
        for (lag, (d, t)) in direct.iter().zip(&transform).enumerate() {
            assert!((d - t).abs() < 1e-9, "lag {lag}: {d} direct, {t} by transform");
        }
    }

    /// A step's fixed-point `log2` is the `log2` of the step exactly, in and
    /// past the table.
    #[test]
    fn a_steps_fixed_log2_is_its_log2_exactly() {
        let steps = (1..=(1u64 << 16) + 3).chain([(1 << 20) + 7, 1 << 32, (1 << 33) - 1]);
        for k in steps {
            let back = step_fixed(k) as f64 / STEP_UNIT;
            assert_eq!(back.to_bits(), (k as f64).log2().to_bits(), "{k}");
        }
    }

    /// The exact lag-one correlation of whole numbers agrees with numpy's
    /// Pearson correlation of the sequence's consecutive pairs, by
    /// `python -c "import numpy as np; x = np.array([3,1,4,1,5,9,2,6,5,3,5,8,9,7,9,3], dtype=np.float64); print(np.corrcoef(x[:-1], x[1:])[0, 1])"`,
    /// and with the float form to rounding.
    #[test]
    fn the_whole_number_lag1_agrees_with_numpy() {
        let digits: [i64; 16] = [3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3];
        let r = lag1_whole(digits.iter().copied());
        assert!((r - 0.1855608591885441).abs() < 1e-15, "{r}");
        let float = lag1(digits.iter().map(|&d| d as f64));
        assert!((r - float).abs() < 1e-12, "{r} whole, {float} float");
        assert_eq!(lag1_whole([5i64; 9].into_iter()), 0.0, "a constant sequence correlates with nothing");
        assert_eq!(lag1_whole([1i64, 2].into_iter()), 0.0, "one pair gives no correlation");
        let big: Vec<i64> = (0..1000).map(|i| ((i * 7919) % 4_294_967_291) - 2_147_483_648).collect();
        let (whole, float) = (lag1_whole(big.iter().copied()), lag1(big.iter().map(|&v| v as f64)));
        assert!((whole - float).abs() < 1e-9, "32-bit samples: {whole} whole, {float} float");
    }

    #[test]
    fn a_decoded_text_reads_as_text_in_its_own_byte_order_alone() {
        let text = "It was the best of times, it was the worst of times, it was the age of wisdom, it was the age of \
                    foolishness, it was the epoch of belief, it was the epoch of incredulity.";
        let units: Vec<u16> = text.encode_utf16().map(u16::swap_bytes).collect();
        let swapped = String::from_utf16_lossy(&units);
        assert!(decoded_reads_as_text(text.as_bytes()));
        assert!(!decoded_reads_as_text(swapped.as_bytes()));
        assert!(fused_score(&text_readings(text.as_bytes())) >= 0.0);
        assert!(fused_score(&text_readings(swapped.as_bytes())) < 0.0);
    }

    /// Where `spectral_entropy` and `spectral_period_strength` are in
    /// [`TEXT_READINGS`].
    const SPECTRAL_ENTROPY: usize = 6;
    const PERIOD_STRENGTH: usize = 23;

    /// The readings of `text` from the serial lex, a spectral field of every
    /// reading and one walk over each axis's field.
    fn readings_of_the_whole_field(text: &[u8]) -> [f64; 24] {
        use crate::profile::{AxisCtx, EchoProfile, FlowProfile, MagnitudeProfile, ObservationProfile, SeamProfile, StressProfile, fold_tokens};
        let tokens = crate::lexer::lex(text);
        let field = crate::spectral::analyze(text);
        let bare = AxisCtx::new(text);
        let spectral: crate::profile::SpectralProfile = fold_tokens(0, &tokens, &AxisCtx { spectral: Some(&field), ..bare });
        let magnitude: MagnitudeProfile = fold_tokens(0, &tokens, &bare);
        let stress: StressProfile =
            fold_tokens(0, &tokens, &AxisCtx { stress: Some((&crate::stress::analyze(&tokens, text), &tokens)), ..bare });
        let echo: EchoProfile = fold_tokens(0, &tokens, &AxisCtx { echo: Some(&crate::echo::analyze(&tokens, text)), ..bare });
        let observation: ObservationProfile =
            fold_tokens(0, &tokens, &AxisCtx { observation: Some(&crate::observation::analyze(text)), ..bare });
        let seam: SeamProfile = fold_tokens(0, &tokens, &AxisCtx { seam: Some(&crate::seam::analyze(text)), ..bare });
        let flow: FlowProfile = fold_tokens(
            0,
            &tokens,
            &AxisCtx { flow: Some((&crate::flow::analyze(&tokens, text, crate::flow::Signal::Magnitude), &tokens)), ..bare },
        );
        let mut classes: Vec<u32> = tokens.iter().map(|t| crate::shape::shape_class(t.kind, &text[t.span()])).collect();
        let silhouette = classes.len().max(1) as f64;
        classes.sort_unstable();
        classes.dedup();
        let significant = tokens.iter().filter(|t| t.is_significant()).count();
        let words = tokens.iter().filter(|t| t.kind == TokenKind::Word).count();
        let supertokens = crate::supertoken::supertokens_from(&tokens, text).len();
        let share = |n: usize| if significant == 0 { 0.0 } else { n as f64 / significant as f64 };
        let per_token = |n: u32| f64::from(n) / f64::from(echo.count.max(1));
        [
            share(words),
            share(supertokens),
            f64::from(magnitude.mean()),
            f64::from(magnitude.std_dev()),
            f64::from(stress.mean_depth()),
            classes.len() as f64 / silhouette,
            f64::from(spectral.mean_entropy()),
            per_token(echo.novel),
            per_token(echo.echoed),
            f64::from(observation.mean_causal()),
            f64::from(observation.mean_anticausal()),
            f64::from(observation.mean_centered()),
            f64::from(observation.mean_disagreement()),
            f64::from(observation.revision()),
            f64::from(seam.mean_fwd()),
            f64::from(seam.mean_bwd()),
            f64::from(seam.mean_strength()),
            f64::from(seam.asymmetry()),
            f64::from(flow.mean_slope()),
            f64::from(flow.drift()),
            f64::from(flow.volatility()),
            per_token(observation.contested),
            per_token(flow.steady),
            f64::from(spectral.period_strength),
        ]
    }

    /// The readings made across the cores are one walk's, bit for bit: over
    /// prose, tables of hexadecimal numbers, brackets nested deep, a text with no
    /// word twice and one in Chinese, from no byte to enough tokens for many runs,
    /// at token counts on both sides of a run's.
    #[test]
    fn the_readings_across_the_cores_are_the_one_walks() {
        let table: String = (0..60_000u64).map(|i| format!("case,{i},{:016x},{:08x}\r\n", i.wrapping_mul(0x9E37_79B9_7F4A_7C15), i * 7)).collect();
        let nested: String = (0..4_000usize).map(|i| format!("{}v{i} = [{i}, ({i})]{}\n", "{".repeat(i % 40), "}".repeat(i % 37))).collect();
        let prose = "the walk reports what it found, 42 of 57 hosts at 3.5 ms; ".repeat(3_000);
        let chinese = "\u{4efd}\u{3002}\u{53ef}\u{4ee5}\u{901a}\u{8fc7} project \u{56e2}\u{961f}\u{6765}\u{62a5}\u{544a} 7\u{3002}\n".repeat(4_000);
        let once: String = (0..90_000u64).map(|i| format!("w{:x} ", i.wrapping_mul(0xD129_0BD3_2CF3_7C15))).collect();
        let run = crate::profile::RUN_TOKENS;
        for (name, text) in [("a table", &table), ("brackets", &nested), ("prose", &prose), ("Chinese", &chinese), ("no word twice", &once)] {
            // A token and the space after it are two tokens of the lex, so these
            // ends are near a run's and near two runs'.
            let mut ends = vec![0, 1, 40, 3_000, text.len() / 3, text.len()];
            let tokens = crate::lexer::lex(text.as_bytes());
            ends.extend([run - 1, run, run + 1, 2 * run, 2 * run + 1].iter().filter_map(|&k| tokens.get(k)).map(crate::token::Token::start));
            for end in ends {
                let part = match std::str::from_utf8(&text.as_bytes()[..end]) {
                    Ok(part) => part,
                    Err(cut) => &text[..cut.valid_up_to()],
                };
                assert_eq!(
                    text_readings(part.as_bytes()).map(f64::to_bits),
                    readings_of_the_whole_field(part.as_bytes()).map(f64::to_bits),
                    "{name}, {end} bytes"
                );
            }
        }
    }

    /// Every file under `dir`, in name order.
    fn files_under(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => panic!("{}: {e}", dir.display()),
        };
        let mut paths = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => paths.push(entry.path()),
                Err(e) => panic!("an entry of {}: {e}", dir.display()),
            }
        }
        paths.sort();
        for path in paths {
            if path.is_dir() {
                files_under(&path, out);
            } else {
                out.push(path);
            }
        }
    }

    /// The texts a decode of `raw` weighs, and more: behind a UTF-16 mark, the
    /// text as far as it decodes where it has enough units to be weighed;
    /// with no mark, where the rules before the strict decode leave the bytes
    /// to it, the strict decode in each byte order that reads, where a decode
    /// tries the second order only when the first refuses.
    fn texts_weighed(raw: &[u8]) -> Vec<Vec<u8>> {
        use crate::encoding::{Encoding, utf16};
        let (encoding, mark) = Encoding::declared(raw);
        if mark > 0 {
            if !matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be) {
                return Vec::new();
            }
            let decoded = utf16::decode(&raw[mark..], encoding, mark);
            let (extent, text) = match decoded.cut.first_disallowed {
                Some(cut) => cut,
                None => ((raw.len() - mark) & !1, decoded.text.len()),
            };
            return if extent / 2 >= MARKED_TEXT_WEIGHED_FROM {
                vec![decoded.text[..text].to_vec()]
            } else {
                Vec::new()
            };
        }
        let printable =
            raw.iter().filter(|&&b| (0x20..0x7F).contains(&b) || matches!(b, b'\t' | b'\n' | b'\r')).count();
        if (!raw.contains(&0) && std::str::from_utf8(raw).is_ok()) || raw.len() < 8 || printable * 5 >= raw.len() * 4 {
            return Vec::new();
        }
        [Encoding::Utf16Le, Encoding::Utf16Be]
            .into_iter()
            .filter_map(|order| utf16::strict(raw, order))
            .map(|decoded| decoded.text)
            .collect()
    }

    /// Checks the ways of reading `text`, a text a UTF-16 decode weighs,
    /// against the readings made whole, naming it `name`: the readings through
    /// the field of the entropy and the period alone, the mean entropy and the
    /// period's strength each through a field of it alone over the lex made
    /// across the cores, and the answer of the check that reads the entropy
    /// first. Returns whether the entropy reaches the floor.
    fn reads_as_the_whole(name: &str, text: &[u8]) -> bool {
        let whole = readings_of_the_whole_field(text);
        assert_eq!(text_readings(text).map(f64::to_bits), whole.map(f64::to_bits), "{name}: the readings");
        let tokens = crate::lattice::whole_lex(text);
        assert!(tokens == crate::lexer::lex(text), "{name}: the lex across the cores");
        let entropy = spectral_half(text, &tokens, SpectralHalf::Entropy);
        assert_eq!(f64::from(entropy.mean_entropy()).to_bits(), whole[SPECTRAL_ENTROPY].to_bits(), "{name}: the entropy");
        let period = spectral_half(text, &tokens, SpectralHalf::Period);
        assert_eq!(f64::from(period.period_strength).to_bits(), whole[PERIOD_STRENGTH].to_bits(), "{name}: the period's strength");
        let read = whole[SPECTRAL_ENTROPY] >= DECODED_ENTROPY_FLOOR || fused_score(&whole) >= 0.0;
        assert_eq!(decoded_reads_as_text(text), read, "{name}: the answer");
        whole[SPECTRAL_ENTROPY] >= DECODED_ENTROPY_FLOOR
    }

    /// The entropy folded in runs across the cores over a text of many runs is
    /// the readings' entropy, bit for bit.
    #[test]
    fn the_entropy_folded_in_runs_is_the_readings_entropy() {
        let text = "the walk reports what it found, 42 of 57 hosts at 3.5 ms; ".repeat(2_000);
        let tokens = crate::lattice::whole_lex(text.as_bytes());
        assert!(tokens.len() > 4 * crate::profile::RUN_TOKENS, "{} tokens", tokens.len());
        let whole = readings_of_the_whole_field(text.as_bytes());
        let entropy = spectral_half(text.as_bytes(), &tokens, SpectralHalf::Entropy);
        assert_eq!(f64::from(entropy.mean_entropy()).to_bits(), whole[SPECTRAL_ENTROPY].to_bits());
    }

    /// Every text a UTF-16 decode weighs over the corpus, and pixels behind a
    /// mark, reads alike in the ways [`reads_as_the_whole`] checks, and the check
    /// answers each as the readings made whole do, over the floor and under
    /// it.
    #[test]
    fn the_entropy_read_first_answers_as_the_whole_readings_over_the_corpus() {
        let root = corpus_dir();
        assert!(
            root.is_dir(),
            "{} is absent: run `python tools/fetch_corpus.py` to fetch the corpus, or name its directory in TREX_CORPUS",
            root.display()
        );
        let mut files = Vec::new();
        files_under(&root, &mut files);
        let (mut weighed, mut over_the_floor) = (0usize, 0usize);
        for path in &files {
            let raw = match std::fs::read(path) {
                Ok(raw) => raw,
                Err(e) => panic!("{}: {e}", path.display()),
            };
            for text in texts_weighed(&raw) {
                over_the_floor += usize::from(reads_as_the_whole(&path.display().to_string(), &text));
                weighed += 1;
            }
        }
        // Pixels behind a mark: near white, a gradient and noise.
        let mut state = 7u64;
        let noise: Vec<u8> = (0..8192)
            .map(|_| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (state >> 56) as u8
            })
            .collect();
        let made = [
            ("white", [&[0xFF, 0xFE][..], &[0xFF; 8192][..]].concat()),
            ("gradient", [0xFF, 0xFE].into_iter().chain((0..8192u32).map(|i| (i % 251) as u8)).collect()),
            ("noise", [&[0xFE, 0xFF][..], &noise[..]].concat()),
        ];
        for (name, raw) in &made {
            for text in texts_weighed(raw) {
                over_the_floor += usize::from(reads_as_the_whole(name, &text));
                weighed += 1;
            }
        }
        assert!(
            weighed > over_the_floor && over_the_floor > 0,
            "{weighed} texts weighed, {over_the_floor} at the floor or over"
        );
    }
}
