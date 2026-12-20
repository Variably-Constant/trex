//! The spectral period scan's kernels on registers: its window's sums of the
//! products of each byte and the byte each lag on, slid on as the window moves,
//! and the search of those sums for the lag of the greatest correlation.
//!
//! The sums are 32-bit, one lag a lane, wrapping as the scan's own sums do, so
//! any grouping gives them exactly: each byte leaving or entering the window is
//! a row, its value times the run of bytes a lag from it. A block of lags is
//! kept in registers over every row of a call, two rows to a multiply-add: the
//! run under the first row, widened to 16 bits, gives the even lags of both
//! rows, the same from a byte further on the odd ones, and the two rows' values
//! are the halves of each 32-bit lane they multiply. Where the lags do not fill
//! the last block, it is moved back to end at the last lag, and only the lags
//! no earlier block took are added in.
//!
//! The search makes each lag's correlation with the scan's own operations in
//! their order, one lag a lane, so every correlation has the same bits as the
//! scan's; each lane keeps the first lag of its greatest, and of the lanes'
//! lags, taken in order, the first of the greatest is the scan's answer.
//!
//! Calling a `#[target_feature]` function on a CPU without the feature is
//! undefined behavior. [`crate::isa`] discharges that precondition, reporting
//! the rung and the extras this CPU can run from a probe resolved once for the
//! process.
#![allow(unsafe_code)]

/// Adds into `sums[k]`, or takes from it where `subtract`, the sum over `i` of
/// `scalars[i]` times `partners[i + k]`, for every `k` of `sums`, or puts it at
/// `sums.len() - 1 - k` where `reversed`, wrapping as 32-bit integers do.
///
/// # Panics
///
/// Where `partners` is shorter than `scalars.len() + sums.len() - 1`.
fn rows(sums: &mut [i32], scalars: &[u8], partners: &[u8], subtract: bool, reversed: bool) {
    assert!(partners.len() + 1 >= scalars.len() + sums.len(), "the rows reach past their partners");
    #[cfg(target_arch = "x86_64")]
    if x86::rows(sums, scalars, partners, subtract, reversed) {
        return;
    }
    rows_by_bytes(sums, scalars, partners, subtract, reversed);
}

/// [`rows`] a byte at a time, each of its four ways a loop of its own, so that
/// none asks its way at every product.
fn rows_by_bytes(sums: &mut [i32], scalars: &[u8], partners: &[u8], subtract: bool, reversed: bool) {
    let len = sums.len();
    for (i, &x) in scalars.iter().enumerate() {
        let x = i32::from(x);
        let row = &partners[i..i + len];
        match (subtract, reversed) {
            (false, false) => {
                for (sum, &y) in sums.iter_mut().zip(row) {
                    *sum = sum.wrapping_add(x * i32::from(y));
                }
            }
            (true, false) => {
                for (sum, &y) in sums.iter_mut().zip(row) {
                    *sum = sum.wrapping_sub(x * i32::from(y));
                }
            }
            (false, true) => {
                for (sum, &y) in sums.iter_mut().zip(row.iter().rev()) {
                    *sum = sum.wrapping_add(x * i32::from(y));
                }
            }
            (true, true) => {
                for (sum, &y) in sums.iter_mut().zip(row.iter().rev()) {
                    *sum = sum.wrapping_sub(x * i32::from(y));
                }
            }
        }
    }
}

/// The period scan's lagged sums slid on: for each `t` of `leaving`,
/// `cross[k]` less `input[t]` times `input[t + 2 + k]`, then for each `u` of
/// `entering`, `cross[k]` plus `input[u]` times `input[u - 2 - k]`, for every
/// `k` of `cross`, wrapping as 32-bit integers do.
///
/// # Panics
///
/// Where a byte those products name is outside `input`.
pub(crate) fn slide_lagged(cross: &mut [i32], input: &[u8], leaving: std::ops::Range<usize>, entering: std::ops::Range<usize>) {
    let len = cross.len();
    if len == 0 {
        return;
    }
    if !on_registers() {
        slide_lagged_a_byte_a_step(cross, input, leaving, entering, len + 1);
        return;
    }
    if !leaving.is_empty() {
        rows(cross, &input[leaving.start..leaving.end], &input[leaving.start + 2..leaving.end + 1 + len], true, false);
    }
    if !entering.is_empty() {
        rows(cross, &input[entering.start..entering.end], &input[entering.start - 1 - len..entering.end - 2], false, true);
    }
}

/// The period scan's lagged sums of the window `start..end` from nothing: for
/// each `t` of it, `cross[k]` plus `input[t]` times `input[t + 2 + k]` for every
/// `k` whose byte is inside the window.
///
/// # Panics
///
/// Where `end` is past `input`.
pub(crate) fn seed_lagged(cross: &mut [i32], input: &[u8], start: usize, end: usize) {
    if !on_registers() {
        seed_lagged_a_byte_a_step(cross, input, start, end, cross.len() + 1);
        return;
    }
    cross.fill(0);
    let len = cross.len();
    if len == 0 || end < start + 3 {
        return;
    }
    // The rows before `split` have every partner inside the window. The rest
    // reach its end, and take their partners from a copy of its last bytes
    // followed by zeros, whose products are zero.
    let split = end.saturating_sub(len + 1).clamp(start, end - 2);
    if split > start {
        rows(cross, &input[start..split], &input[start + 2..split + 1 + len], false, false);
    }
    let rest = end - 2 - split;
    let (mut short, mut long) = ([0u8; 1024], Vec::new());
    let padded: &mut [u8] = if rest + len <= short.len() {
        &mut short[..rest + len]
    } else {
        long.resize(rest + len, 0);
        &mut long
    };
    padded[..rest].copy_from_slice(&input[split + 2..end]);
    rows(cross, &input[split..end - 2], padded, false, false);
}

/// The period scan's search of a window's sums: the lag of
/// `2..=cross.len() + 1` with the greatest correlation above zero, the first of
/// them where two are equal, and that correlation; lag 0 and zero where no
/// lag's is above zero.
///
/// `cross[lag - 2]` is the window's sum of the products a lag apart, `prefix`
/// the window's running byte sums, from its start to its end, `m` its mean and
/// `denom` its variance times its length. A lag's correlation is its sum
/// centered on `m`, over `denom`, made as the period scan makes it.
///
/// # Panics
///
/// Where the lags reach past the window.
#[must_use]
pub(crate) fn strongest_lag(cross: &[i32], prefix: &[i64], m: f64, denom: f64) -> (usize, f64) {
    let hi = cross.len() + 1;
    assert!(hi < prefix.len(), "the lags reach past the window");
    #[cfg(target_arch = "x86_64")]
    let (mut lag, mut best, from) = x86::strongest(cross, prefix, m, denom);
    #[cfg(not(target_arch = "x86_64"))]
    let (mut lag, mut best, from) = (0, 0.0, 2);
    for at in from..=hi {
        let r = reading(cross, prefix, m, denom, at);
        if r > best {
            (lag, best) = (at, r);
        }
    }
    (lag, best)
}

/// The correlation at `lag`, as [`strongest_lag`] reads it.
fn reading(cross: &[i32], prefix: &[i64], m: f64, denom: f64, lag: usize) -> f64 {
    let win = prefix.len() - 1;
    let a = (prefix[win - lag] - prefix[0]) as f64;
    let b = (prefix[win] - prefix[lag]) as f64;
    let len = (win - lag) as f64;
    let corr = f64::from(cross[lag - 2]) - m * (a + b) + len * m * m;
    corr / denom
}

/// Whether a body on registers reads the rows in this process: on every
/// x86-64 rung but the one that names none. Elsewhere the forms a byte at a
/// step read them, which took 0.86 to 0.91 of the rows by bytes' time there.
fn on_registers() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        crate::isa::tier() >= crate::isa::Tier::V1
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// [`slide_lagged`] a byte at a step, one lag after another over lags to `hi`:
/// what the slide on registers is held to, and what a process with no
/// registers named runs.
pub(crate) fn slide_lagged_a_byte_a_step(cross: &mut [i32], input: &[u8], leaving: std::ops::Range<usize>, entering: std::ops::Range<usize>, hi: usize) {
    for t in leaving {
        let x = i32::from(input[t]);
        for (c, &y) in cross.iter_mut().zip(&input[t + 2..=t + hi]) {
            *c -= x * i32::from(y);
        }
    }
    for u in entering {
        let x = i32::from(input[u]);
        for (c, &y) in cross.iter_mut().zip(input[u - hi..=u - 2].iter().rev()) {
            *c += x * i32::from(y);
        }
    }
}

/// [`seed_lagged`] a byte at a step over lags to `hi`: what the seed on
/// registers is held to, and what a process with no registers named runs.
pub(crate) fn seed_lagged_a_byte_a_step(cross: &mut [i32], input: &[u8], start: usize, end: usize, hi: usize) {
    cross.fill(0);
    for t in start..end.saturating_sub(2) {
        let x = i32::from(input[t]);
        let last = hi.min(end - 1 - t);
        for (c, &y) in cross.iter_mut().zip(&input[t + 2..=t + last]) {
            *c += x * i32::from(y);
        }
    }
}

/// [`strongest_lag`] a lag at a step, which the search on registers is held
/// to.
#[cfg(test)]
pub(crate) fn strongest_lag_a_lag_a_step(cross: &[i32], prefix: &[i64], m: f64, denom: f64) -> (usize, f64) {
    let win = prefix.len() - 1;
    let (mut best_lag, mut best) = (0usize, 0.0f64);
    for lag in 2..=cross.len() + 1 {
        let a = (prefix[win - lag] - prefix[0]) as f64;
        let b = (prefix[win] - prefix[lag]) as f64;
        let len = (win - lag) as f64;
        let corr = f64::from(cross[lag - 2]) - m * (a + b) + len * m * m;
        let r = corr / denom;
        if r > best {
            best = r;
            best_lag = lag;
        }
    }
    (best_lag, best)
}

/// Of the lanes' greatest correlations and their lags, the first lag of the
/// greatest, as the scan takes its lags in order: each lane's correlation is
/// zero, at lag 0, or above zero, so its bits order as its value does.
#[cfg(target_arch = "x86_64")]
fn first_greatest(readings: &[f64], lags: &[u64]) -> (usize, f64) {
    let (mut lag, mut best) = (0u64, 0u64);
    for (&r, &at) in readings.iter().zip(lags) {
        let bits = r.to_bits();
        if bits > best || (bits == best && bits != 0 && at < lag) {
            (lag, best) = (at, bits);
        }
    }
    (lag as usize, f64::from_bits(best))
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use core::arch::x86_64::{
        __m128d, __m128i, __m256d, __m256i, __m512i, _CMP_GT_OQ, _mm_add_epi32, _mm_add_epi64, _mm_add_pd, _mm_and_pd, _mm_and_si128, _mm_andnot_pd,
        _mm_andnot_si128, _mm_castpd_si128, _mm_castsi128_pd, _mm_cmpgt_pd, _mm_cvtepi32_pd, _mm_div_pd, _mm_loadl_epi64, _mm_loadu_si128, _mm_madd_epi16,
        _mm_mul_pd, _mm_or_pd, _mm_or_si128, _mm_set_epi64x, _mm_set1_epi32, _mm_set1_epi64x, _mm_set1_pd, _mm_setzero_pd, _mm_setzero_si128,
        _mm_shuffle_epi32, _mm_storeu_pd, _mm_storeu_si128, _mm_sub_epi32, _mm_sub_epi64, _mm_sub_pd, _mm_unpackhi_epi32, _mm_unpacklo_epi8,
        _mm_unpacklo_epi32, _mm256_add_epi32, _mm256_add_epi64, _mm256_add_pd, _mm256_blendv_pd, _mm256_castpd_si256, _mm256_castsi256_pd,
        _mm256_cmp_pd, _mm256_cvtepi32_pd, _mm256_cvtepu8_epi16, _mm256_div_pd, _mm256_loadu_si256, _mm256_madd_epi16, _mm256_mul_pd, _mm256_or_si256,
        _mm256_permute2x128_si256, _mm256_permute4x64_epi64, _mm256_permutevar8x32_epi32, _mm256_set1_epi32, _mm256_set1_epi64x, _mm256_set1_pd,
        _mm256_setr_epi32, _mm256_setr_epi64x, _mm256_setzero_pd, _mm256_setzero_si256, _mm256_storeu_pd, _mm256_storeu_si256, _mm256_sub_epi32,
        _mm256_sub_epi64, _mm256_sub_pd, _mm256_unpackhi_epi32, _mm256_unpacklo_epi32, _mm512_add_epi32, _mm512_add_epi64, _mm512_add_pd,
        _mm512_cmp_pd_mask, _mm512_cvtepi32_pd, _mm512_cvtepi64_pd, _mm512_cvtepu8_epi16, _mm512_div_pd, _mm512_dpwssd_epi32, _mm512_loadu_si512,
        _mm512_madd_epi16, _mm512_mask_blend_epi64, _mm512_mask_blend_pd, _mm512_mul_pd, _mm512_permutex2var_epi64, _mm512_permutexvar_epi32,
        _mm512_permutexvar_epi64, _mm512_set1_epi32, _mm512_set1_epi64, _mm512_set1_pd, _mm512_setr_epi32, _mm512_setr_epi64, _mm512_setzero_pd,
        _mm512_setzero_si512, _mm512_storeu_pd, _mm512_storeu_si512, _mm512_sub_epi32, _mm512_sub_epi64, _mm512_sub_pd, _mm512_unpackhi_epi32,
        _mm512_unpacklo_epi32,
    };

    use super::first_greatest;
    use crate::isa::Tier;

    /// The rows on the widest registers the rung and the extras allow; false
    /// where there are none here, or the rows are too few or too short for
    /// their blocks.
    pub(super) fn rows(sums: &mut [i32], scalars: &[u8], partners: &[u8], subtract: bool, reversed: bool) -> bool {
        let (rung, has, len) = (crate::isa::tier(), crate::isa::extras(), sums.len());
        if scalars.len() < 2 {
            return false;
        }
        // SAFETY on each arm: the rung is resolved once per process from the
        // CPU's own feature report, lowered by any cap, and a rung has every
        // feature its body was compiled for; the extras as the rung.
        unsafe {
            if rung >= Tier::V4 && has.avx512vnni && len >= 32 {
                rows_vnni(sums, scalars, partners, subtract, reversed);
            } else if rung >= Tier::V4 && len >= 32 {
                rows_512(sums, scalars, partners, subtract, reversed);
            } else if rung >= Tier::V3 && len >= 16 {
                rows_256(sums, scalars, partners, subtract, reversed);
            } else if rung >= Tier::V1 && len >= 8 {
                rows_128(sums, scalars, partners, subtract, reversed);
            } else {
                return false;
            }
        }
        true
    }

    /// How many blocks a pass takes with `left` to go: four, two or one, the
    /// most that `left` fills.
    fn blocks_a_pass(left: usize) -> usize {
        if left >= 4 {
            4
        } else if left >= 2 {
            2
        } else {
            1
        }
    }

    /// A block's totals in lag order from lag `off`, added into `sums` or taken
    /// from it a lag at a time from lag `covered` on: the last block, moved back
    /// over lags the block before it took.
    fn combine_from(sums: &mut [i32], off: usize, covered: usize, lanes: &[i32], subtract: bool, reversed: bool) {
        let len = sums.len();
        for lag in covered.max(off)..off + lanes.len() {
            let at = if reversed { len - 1 - lag } else { lag };
            let total = lanes[lag - off];
            sums[at] = if subtract { sums[at].wrapping_sub(total) } else { sums[at].wrapping_add(total) };
        }
    }

    /// One rung's rows: blocks of `$block` lags, four, two or one a pass.
    macro_rules! passes {
        ($rows:ident, $pass:ident, $add_rows:ident, $combine:ident, $block:literal, $features:literal, $zero:ident, $set1:ident) => {
            #[target_feature(enable = $features)]
            pub(super) fn $rows(sums: &mut [i32], scalars: &[u8], partners: &[u8], subtract: bool, reversed: bool) {
                assert!(
                    sums.len() >= $block && scalars.len() >= 2 && partners.len() + 1 >= scalars.len() + sums.len(),
                    "the rows are too short for the blocks or reach past their partners"
                );
                let blocks = sums.len().div_ceil($block);
                let mut first = 0;
                while first < blocks {
                    let take = blocks_a_pass(blocks - first);
                    match take {
                        4 => $pass::<4>(sums, scalars, partners, subtract, reversed, first),
                        2 => $pass::<2>(sums, scalars, partners, subtract, reversed, first),
                        _ => $pass::<1>(sums, scalars, partners, subtract, reversed, first),
                    }
                    first += take;
                }
            }

            /// `G` blocks from block `first` on, their sums in registers over
            /// every row: two rows at a time, and an odd last row with a row of
            /// zeros before it. The last block of all ends at the last lag.
            #[target_feature(enable = $features)]
            fn $pass<const G: usize>(sums: &mut [i32], scalars: &[u8], partners: &[u8], subtract: bool, reversed: bool, first: usize) {
                let (len, n) = (sums.len(), scalars.len());
                let offsets: [usize; G] = core::array::from_fn(|b| ((first + b) * $block).min(len - $block));
                let (mut even, mut odd) = ([$zero(); G], [$zero(); G]);
                let mut i = 0;
                while i + 1 < n {
                    $add_rows(&mut even, &mut odd, partners, i, &offsets, $set1(i32::from(scalars[i]) | (i32::from(scalars[i + 1]) << 16)));
                    i += 2;
                }
                if n % 2 == 1 {
                    $add_rows(&mut even, &mut odd, partners, n - 2, &offsets, $set1(i32::from(scalars[n - 1]) << 16));
                }
                let mut covered = first * $block;
                for ((&off, &e), &o) in offsets.iter().zip(&even).zip(&odd) {
                    $combine(sums, off, covered, e, o, subtract, reversed);
                    covered = off + $block;
                }
            }
        };
    }

    passes!(rows_128, pass_128, add_rows_128, combine_128, 8, "sse2", _mm_setzero_si128, _mm_set1_epi32);
    passes!(rows_256, pass_256, add_rows_256, combine_256, 16, "avx2", _mm256_setzero_si256, _mm256_set1_epi32);
    passes!(rows_512, pass_512, add_rows_512, combine_512, 32, "avx512f,avx512bw", _mm512_setzero_si512, _mm512_set1_epi32);
    passes!(rows_vnni, pass_vnni, add_rows_vnni, combine_512, 32, "avx512f,avx512bw,avx512vnni", _mm512_setzero_si512, _mm512_set1_epi32);

    /// Two rows' products into each block's even and odd lags on the baseline:
    /// the rows at `i` and `i + 1` of `partners`, their values the low and the
    /// high 16 bits of each lane of `xs`. A block's eight bytes from its offset,
    /// widened to 16 bits, give the even lags of both rows in pairs of halves;
    /// the eight from a byte on give the odd ones.
    #[inline]
    #[target_feature(enable = "sse2")]
    fn add_rows_128<const G: usize>(even: &mut [__m128i; G], odd: &mut [__m128i; G], partners: &[u8], i: usize, offsets: &[usize; G], xs: __m128i) {
        let zero = _mm_setzero_si128();
        for ((even, odd), &off) in even.iter_mut().zip(odd.iter_mut()).zip(offsets) {
            // SAFETY: the nine bytes from i + off are within `partners`: i is
            // at most `scalars.len() - 2` and an offset at most
            // `sums.len() - 8`, and rows_128 asserts `partners` reaches
            // `scalars.len() + sums.len() - 1` bytes.
            let (e, o) = unsafe {
                let at = partners.as_ptr().add(i + off);
                (_mm_loadl_epi64(at.cast()), _mm_loadl_epi64(at.add(1).cast()))
            };
            *even = _mm_add_epi32(*even, _mm_madd_epi16(_mm_unpacklo_epi8(e, zero), xs));
            *odd = _mm_add_epi32(*odd, _mm_madd_epi16(_mm_unpacklo_epi8(o, zero), xs));
        }
    }

    /// A block's even and odd lags, put back in lag order and added into `sums`
    /// or taken from it, from lag `off`, or from lag `covered` on where the
    /// block was moved back over an earlier one.
    #[inline]
    #[target_feature(enable = "sse2")]
    fn combine_128(sums: &mut [i32], off: usize, covered: usize, e: __m128i, o: __m128i, subtract: bool, reversed: bool) {
        let halves = [_mm_unpacklo_epi32(e, o), _mm_unpackhi_epi32(e, o)];
        if off < covered {
            let mut lanes = [0i32; 8];
            for (k, v) in halves.into_iter().enumerate() {
                // SAFETY: four lanes from 4k are within `lanes`.
                unsafe { _mm_storeu_si128(lanes.as_mut_ptr().add(4 * k).cast(), v) };
            }
            combine_from(sums, off, covered, &lanes, subtract, reversed);
            return;
        }
        let len = sums.len();
        for (k, v) in halves.into_iter().enumerate() {
            let (at, v) = if reversed { (len - 4 - off - 4 * k, _mm_shuffle_epi32::<0b00_01_10_11>(v)) } else { (off + 4 * k, v) };
            let place = &mut sums[at..at + 4];
            // SAFETY: `place` is four lanes long.
            unsafe {
                let s = _mm_loadu_si128(place.as_ptr().cast());
                _mm_storeu_si128(place.as_mut_ptr().cast(), if subtract { _mm_sub_epi32(s, v) } else { _mm_add_epi32(s, v) });
            }
        }
    }

    /// [`add_rows_128`] on 32-byte registers, sixteen lags a block.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn add_rows_256<const G: usize>(even: &mut [__m256i; G], odd: &mut [__m256i; G], partners: &[u8], i: usize, offsets: &[usize; G], xs: __m256i) {
        for ((even, odd), &off) in even.iter_mut().zip(odd.iter_mut()).zip(offsets) {
            // SAFETY: the seventeen bytes from i + off are within `partners`,
            // as in add_rows_128, an offset at most `sums.len() - 16`.
            let (e, o) = unsafe {
                let at = partners.as_ptr().add(i + off);
                (_mm_loadu_si128(at.cast()), _mm_loadu_si128(at.add(1).cast()))
            };
            *even = _mm256_add_epi32(*even, _mm256_madd_epi16(_mm256_cvtepu8_epi16(e), xs));
            *odd = _mm256_add_epi32(*odd, _mm256_madd_epi16(_mm256_cvtepu8_epi16(o), xs));
        }
    }

    /// [`combine_128`] on 32-byte registers.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn combine_256(sums: &mut [i32], off: usize, covered: usize, e: __m256i, o: __m256i, subtract: bool, reversed: bool) {
        let (low, high) = (_mm256_unpacklo_epi32(e, o), _mm256_unpackhi_epi32(e, o));
        let halves = [_mm256_permute2x128_si256::<0x20>(low, high), _mm256_permute2x128_si256::<0x31>(low, high)];
        if off < covered {
            let mut lanes = [0i32; 16];
            for (k, v) in halves.into_iter().enumerate() {
                // SAFETY: eight lanes from 8k are within `lanes`.
                unsafe { _mm256_storeu_si256(lanes.as_mut_ptr().add(8 * k).cast(), v) };
            }
            combine_from(sums, off, covered, &lanes, subtract, reversed);
            return;
        }
        let (len, reverse) = (sums.len(), _mm256_setr_epi32(7, 6, 5, 4, 3, 2, 1, 0));
        for (k, v) in halves.into_iter().enumerate() {
            let (at, v) = if reversed { (len - 8 - off - 8 * k, _mm256_permutevar8x32_epi32(v, reverse)) } else { (off + 8 * k, v) };
            let place = &mut sums[at..at + 8];
            // SAFETY: `place` is eight lanes long.
            unsafe {
                let s = _mm256_loadu_si256(place.as_ptr().cast());
                _mm256_storeu_si256(place.as_mut_ptr().cast(), if subtract { _mm256_sub_epi32(s, v) } else { _mm256_add_epi32(s, v) });
            }
        }
    }

    /// [`add_rows_128`] on 64-byte registers, thirty-two lags a block.
    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    fn add_rows_512<const G: usize>(even: &mut [__m512i; G], odd: &mut [__m512i; G], partners: &[u8], i: usize, offsets: &[usize; G], xs: __m512i) {
        for ((even, odd), &off) in even.iter_mut().zip(odd.iter_mut()).zip(offsets) {
            // SAFETY: the thirty-three bytes from i + off are within `partners`,
            // as in add_rows_128, an offset at most `sums.len() - 32`.
            let (e, o) = unsafe {
                let at = partners.as_ptr().add(i + off);
                (_mm256_loadu_si256(at.cast()), _mm256_loadu_si256(at.add(1).cast()))
            };
            *even = _mm512_add_epi32(*even, _mm512_madd_epi16(_mm512_cvtepu8_epi16(e), xs));
            *odd = _mm512_add_epi32(*odd, _mm512_madd_epi16(_mm512_cvtepu8_epi16(o), xs));
        }
    }

    /// [`add_rows_512`] with the multiply-add and the add as one instruction.
    #[inline]
    #[target_feature(enable = "avx512f,avx512bw,avx512vnni")]
    fn add_rows_vnni<const G: usize>(even: &mut [__m512i; G], odd: &mut [__m512i; G], partners: &[u8], i: usize, offsets: &[usize; G], xs: __m512i) {
        for ((even, odd), &off) in even.iter_mut().zip(odd.iter_mut()).zip(offsets) {
            // SAFETY: as in add_rows_512.
            let (e, o) = unsafe {
                let at = partners.as_ptr().add(i + off);
                (_mm256_loadu_si256(at.cast()), _mm256_loadu_si256(at.add(1).cast()))
            };
            *even = _mm512_dpwssd_epi32(*even, _mm512_cvtepu8_epi16(e), xs);
            *odd = _mm512_dpwssd_epi32(*odd, _mm512_cvtepu8_epi16(o), xs);
        }
    }

    /// [`combine_128`] on 64-byte registers.
    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    fn combine_512(sums: &mut [i32], off: usize, covered: usize, e: __m512i, o: __m512i, subtract: bool, reversed: bool) {
        let (low, high) = (_mm512_unpacklo_epi32(e, o), _mm512_unpackhi_epi32(e, o));
        let halves = [
            _mm512_permutex2var_epi64(low, _mm512_setr_epi64(0, 1, 8, 9, 2, 3, 10, 11), high),
            _mm512_permutex2var_epi64(low, _mm512_setr_epi64(4, 5, 12, 13, 6, 7, 14, 15), high),
        ];
        if off < covered {
            let mut lanes = [0i32; 32];
            for (k, v) in halves.into_iter().enumerate() {
                // SAFETY: sixteen lanes from 16k are within `lanes`.
                unsafe { _mm512_storeu_si512(lanes.as_mut_ptr().add(16 * k).cast(), v) };
            }
            combine_from(sums, off, covered, &lanes, subtract, reversed);
            return;
        }
        let (len, reverse) = (sums.len(), _mm512_setr_epi32(15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0));
        for (k, v) in halves.into_iter().enumerate() {
            let (at, v) = if reversed { (len - 16 - off - 16 * k, _mm512_permutexvar_epi32(reverse, v)) } else { (off + 16 * k, v) };
            let place = &mut sums[at..at + 16];
            // SAFETY: `place` is sixteen lanes long.
            unsafe {
                let s = _mm512_loadu_si512(place.as_ptr().cast());
                _mm512_storeu_si512(place.as_mut_ptr().cast(), if subtract { _mm512_sub_epi32(s, v) } else { _mm512_add_epi32(s, v) });
            }
        }
    }

    /// The search on the widest registers the rung allows: the first lag of
    /// the lanes' greatest correlation, that correlation, and the lag the rest
    /// begins at, 2 where there are no registers here or too few lags to fill
    /// one, past the last lag where the registers took them all.
    ///
    /// Each body takes a register of lags at a time from lag 2, the last of
    /// them moved back to end at the last lag: the lags of it a lane took
    /// before come again in a later lane, at the same correlation, so each
    /// lane's lags still rise and the first lag of the greatest is unchanged.
    pub(super) fn strongest(cross: &[i32], prefix: &[i64], m: f64, denom: f64) -> (usize, f64, usize) {
        let (rung, win) = (crate::isa::tier(), prefix.len() - 1);
        // The baseline's and AVX2's conversions to floating point are exact for
        // integers from 0 to 2^52, where a running sum's differences are while
        // its whole is, and the window's lengths less a lag while the window's.
        let exact = prefix[win] - prefix[0] < 1 << 52 && win < 1 << 52;
        // SAFETY on each arm: as in `rows`.
        unsafe {
            if rung >= Tier::V4 {
                strongest_512(cross, prefix, m, denom)
            } else if rung >= Tier::V3 && exact {
                strongest_256(cross, prefix, m, denom)
            } else if rung >= Tier::V1 && exact {
                strongest_128(cross, prefix, m, denom)
            } else {
                (0, 0.0, 2)
            }
        }
    }

    /// Two lags a register on the baseline: the integers turned to floating
    /// point through the bits of 2^52 plus them, which is exact below 2^52.
    #[target_feature(enable = "sse2")]
    pub(super) fn strongest_128(cross: &[i32], prefix: &[i64], m: f64, denom: f64) -> (usize, f64, usize) {
        assert!(cross.len() + 1 < prefix.len(), "the lags reach past the window's running sums");
        let (win, hi) = (prefix.len() - 1, cross.len() + 1);
        let (ms, ds) = (_mm_set1_pd(m), _mm_set1_pd(denom));
        let (first, last, wins) = (_mm_set1_epi64x(prefix[0]), _mm_set1_epi64x(prefix[win]), _mm_set1_epi64x(win as i64));
        let (magic, offset) = (_mm_set1_epi64x(0x4330_0000_0000_0000), _mm_set1_pd(4_503_599_627_370_496.0));
        let lanes = _mm_set_epi64x(1, 0);
        let (mut best, mut best_lags) = (_mm_setzero_pd(), _mm_setzero_si128());
        let mut lag = 2;
        while lag < hi {
            let lags = _mm_add_epi64(_mm_set1_epi64x(lag as i64), lanes);
            // SAFETY: lag + 1 is at most hi, and the assert at the top holds hi
            // under the count of running sums: the two running sums from
            // win - lag - 1 and from lag, and the two lagged sums from
            // lag - 2, are within their slices.
            let (down, up, sums) = unsafe {
                (
                    _mm_loadu_si128(prefix.as_ptr().add(win - lag - 1).cast()),
                    _mm_loadu_si128(prefix.as_ptr().add(lag).cast()),
                    _mm_loadl_epi64(cross.as_ptr().add(lag - 2).cast()),
                )
            };
            let a = float_128(_mm_sub_epi64(_mm_shuffle_epi32::<0b01_00_11_10>(down), first), magic, offset);
            let b = float_128(_mm_sub_epi64(last, up), magic, offset);
            let len = float_128(_mm_sub_epi64(wins, lags), magic, offset);
            let corr = _mm_add_pd(_mm_sub_pd(_mm_cvtepi32_pd(sums), _mm_mul_pd(ms, _mm_add_pd(a, b))), _mm_mul_pd(_mm_mul_pd(len, ms), ms));
            let r = _mm_div_pd(corr, ds);
            let above = _mm_cmpgt_pd(r, best);
            best = _mm_or_pd(_mm_and_pd(above, r), _mm_andnot_pd(above, best));
            let mask = _mm_castpd_si128(above);
            best_lags = _mm_or_si128(_mm_and_si128(mask, lags), _mm_andnot_si128(mask, best_lags));
            lag = if lag + 2 <= hi && lag + 3 > hi { hi - 1 } else { lag + 2 };
        }
        let (mut readings, mut at) = ([0.0f64; 2], [0u64; 2]);
        // SAFETY: two lanes fill each.
        unsafe {
            _mm_storeu_pd(readings.as_mut_ptr(), best);
            _mm_storeu_si128(at.as_mut_ptr().cast(), best_lags);
        }
        let (found, value) = first_greatest(&readings, &at);
        (found, value, lag)
    }

    /// Integers from 0 to 2^52 in floating point, exactly.
    #[inline]
    #[target_feature(enable = "sse2")]
    fn float_128(v: __m128i, magic: __m128i, offset: __m128d) -> __m128d {
        _mm_sub_pd(_mm_castsi128_pd(_mm_or_si128(v, magic)), offset)
    }

    /// [`strongest_128`] four lags a register.
    #[target_feature(enable = "avx2")]
    pub(super) fn strongest_256(cross: &[i32], prefix: &[i64], m: f64, denom: f64) -> (usize, f64, usize) {
        assert!(cross.len() + 1 < prefix.len(), "the lags reach past the window's running sums");
        let (win, hi) = (prefix.len() - 1, cross.len() + 1);
        let (ms, ds) = (_mm256_set1_pd(m), _mm256_set1_pd(denom));
        let (first, last, wins) = (_mm256_set1_epi64x(prefix[0]), _mm256_set1_epi64x(prefix[win]), _mm256_set1_epi64x(win as i64));
        let (magic, offset) = (_mm256_set1_epi64x(0x4330_0000_0000_0000), _mm256_set1_pd(4_503_599_627_370_496.0));
        let lanes = _mm256_setr_epi64x(0, 1, 2, 3);
        let (mut best, mut best_lags) = (_mm256_setzero_pd(), _mm256_setzero_si256());
        let mut lag = 2;
        while lag + 3 <= hi {
            let lags = _mm256_add_epi64(_mm256_set1_epi64x(lag as i64), lanes);
            // SAFETY: as in strongest_128, four of each from lag + 3 at most hi.
            let (down, up, sums) = unsafe {
                (
                    _mm256_loadu_si256(prefix.as_ptr().add(win - lag - 3).cast()),
                    _mm256_loadu_si256(prefix.as_ptr().add(lag).cast()),
                    _mm_loadu_si128(cross.as_ptr().add(lag - 2).cast()),
                )
            };
            let a = float_256(_mm256_sub_epi64(_mm256_permute4x64_epi64::<0b00_01_10_11>(down), first), magic, offset);
            let b = float_256(_mm256_sub_epi64(last, up), magic, offset);
            let len = float_256(_mm256_sub_epi64(wins, lags), magic, offset);
            let corr = _mm256_add_pd(_mm256_sub_pd(_mm256_cvtepi32_pd(sums), _mm256_mul_pd(ms, _mm256_add_pd(a, b))), _mm256_mul_pd(_mm256_mul_pd(len, ms), ms));
            let r = _mm256_div_pd(corr, ds);
            let above = _mm256_cmp_pd::<_CMP_GT_OQ>(r, best);
            best = _mm256_blendv_pd(best, r, above);
            best_lags = _mm256_castpd_si256(_mm256_blendv_pd(_mm256_castsi256_pd(best_lags), _mm256_castsi256_pd(lags), above));
            lag = if lag + 4 <= hi && lag + 7 > hi { hi - 3 } else { lag + 4 };
        }
        let (mut readings, mut at) = ([0.0f64; 4], [0u64; 4]);
        // SAFETY: four lanes fill each.
        unsafe {
            _mm256_storeu_pd(readings.as_mut_ptr(), best);
            _mm256_storeu_si256(at.as_mut_ptr().cast(), best_lags);
        }
        let (found, value) = first_greatest(&readings, &at);
        (found, value, lag)
    }

    /// [`float_128`] on 32-byte registers.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn float_256(v: __m256i, magic: __m256i, offset: __m256d) -> __m256d {
        _mm256_sub_pd(_mm256_castsi256_pd(_mm256_or_si256(v, magic)), offset)
    }

    /// [`strongest_128`] eight lags a register, the integers turned to
    /// floating point by AVX-512's own conversion.
    #[target_feature(enable = "avx512f,avx512dq")]
    pub(super) fn strongest_512(cross: &[i32], prefix: &[i64], m: f64, denom: f64) -> (usize, f64, usize) {
        assert!(cross.len() + 1 < prefix.len(), "the lags reach past the window's running sums");
        let (win, hi) = (prefix.len() - 1, cross.len() + 1);
        let (ms, ds) = (_mm512_set1_pd(m), _mm512_set1_pd(denom));
        let (first, last, wins) = (_mm512_set1_epi64(prefix[0]), _mm512_set1_epi64(prefix[win]), _mm512_set1_epi64(win as i64));
        let (reverse, lanes) = (_mm512_setr_epi64(7, 6, 5, 4, 3, 2, 1, 0), _mm512_setr_epi64(0, 1, 2, 3, 4, 5, 6, 7));
        let (mut best, mut best_lags) = (_mm512_setzero_pd(), _mm512_setzero_si512());
        let mut lag = 2;
        while lag + 7 <= hi {
            let lags = _mm512_add_epi64(_mm512_set1_epi64(lag as i64), lanes);
            // SAFETY: as in strongest_128, eight of each from lag + 7 at most hi.
            let (down, up, sums) = unsafe {
                (
                    _mm512_loadu_si512(prefix.as_ptr().add(win - lag - 7).cast()),
                    _mm512_loadu_si512(prefix.as_ptr().add(lag).cast()),
                    _mm256_loadu_si256(cross.as_ptr().add(lag - 2).cast()),
                )
            };
            let a = _mm512_cvtepi64_pd(_mm512_sub_epi64(_mm512_permutexvar_epi64(reverse, down), first));
            let b = _mm512_cvtepi64_pd(_mm512_sub_epi64(last, up));
            let len = _mm512_cvtepi64_pd(_mm512_sub_epi64(wins, lags));
            let corr = _mm512_add_pd(_mm512_sub_pd(_mm512_cvtepi32_pd(sums), _mm512_mul_pd(ms, _mm512_add_pd(a, b))), _mm512_mul_pd(_mm512_mul_pd(len, ms), ms));
            let r = _mm512_div_pd(corr, ds);
            let above = _mm512_cmp_pd_mask::<_CMP_GT_OQ>(r, best);
            best = _mm512_mask_blend_pd(above, best, r);
            best_lags = _mm512_mask_blend_epi64(above, best_lags, lags);
            lag = if lag + 8 <= hi && lag + 15 > hi { hi - 7 } else { lag + 8 };
        }
        let (mut readings, mut at) = ([0.0f64; 8], [0u64; 8]);
        // SAFETY: eight lanes fill each.
        unsafe {
            _mm512_storeu_pd(readings.as_mut_ptr(), best);
            _mm512_storeu_si512(at.as_mut_ptr().cast(), best_lags);
        }
        let (found, value) = first_greatest(&readings, &at);
        (found, value, lag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seeded stream `tools/period_oracle.py` reads, its first `n` bytes.
    fn stream(n: usize) -> Vec<u8> {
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

    /// A period of 37 under the stream's low bits, as the oracle makes it.
    fn periodic(seeded: &[u8]) -> Vec<u8> {
        seeded.iter().enumerate().map(|(i, &s)| (((i % 37) * 7 + usize::from(s & 15)) & 255) as u8).collect()
    }

    /// The window's running sums from zero, and its mean and its variance times
    /// its length, as the period scan makes them: `None` where the variance
    /// is too small for the scan to search.
    fn search_inputs(window: &[u8]) -> (Vec<i64>, Option<(f64, f64)>) {
        let mut prefix = vec![0i64];
        let mut squares = 0i64;
        for &b in window {
            prefix.push(prefix[prefix.len() - 1] + i64::from(b));
            squares += i64::from(b) * i64::from(b);
        }
        let n = window.len() as f64;
        let m = prefix[window.len()] as f64 / n;
        let denom = squares as f64 - n * m * m;
        (prefix, (denom > f64::EPSILON).then_some((m, denom)))
    }

    /// numpy's sums and search of windows of the seeded stream (0) and of a
    /// period of 37 under it (1), by `python -u -I -X utf8
    /// tools/period_oracle.py`: the input, the window, the lags asked, the
    /// window's end, the sums as one number (each lag's sum times its place
    /// from one, added), and the search's lag and correlation's bits.
    const ORACLE: [(usize, usize, usize, usize, i64, usize, u64); 22] = [
        (0, 512, 128, 512, 59240995662, 85, 0x3FB54108B55EB244),
        (0, 512, 128, 4096, 52729772903, 60, 0x3FB704E7558D5236),
        (0, 512, 128, 9999, 60148521821, 15, 0x3FBDA249F68F5ADD),
        (0, 256, 64, 300, 6943675866, 23, 0x3FC06AC204540356),
        (0, 100, 50, 5000, 1192628909, 8, 0x3FC4DEDC9EFB88C3),
        (0, 64, 32, 64, 332376642, 15, 0x3FCF37B6E1F22DEC),
        (0, 8, 4, 1000, 424527, 3, 0x3FC1CB66354C57FF),
        (0, 4096, 1000, 8192, 27859966369616, 62, 0x3FA98C47F6A4E877),
        (0, 512, 7, 2000, 173416663, 7, 0x3FB5AA08D69E125E),
        (0, 512, 9, 2000, 296903896, 7, 0x3FB5AA08D69E125E),
        (0, 512, 10, 2000, 370235077, 7, 0x3FB5AA08D69E125E),
        (1, 512, 128, 512, 56800332258, 74, 0x3FE9C75A5CB1CF3E),
        (1, 512, 128, 4096, 53859236813, 37, 0x3FEA6EFB28A4AF1B),
        (1, 512, 128, 9999, 55723349127, 37, 0x3FEB3DF35F7C0136),
        (1, 256, 64, 300, 6881435560, 37, 0x3FE86CEE5CB34E71),
        (1, 100, 50, 5000, 1423647442, 2, 0x3FE535EC44C469D8),
        (1, 64, 32, 64, 280053680, 2, 0x3FE732609B302A96),
        (1, 8, 4, 1000, 543018, 2, 0x3FC34164BF41DFE3),
        (1, 4096, 1000, 8192, 27234606482455, 37, 0x3FEC0756461855B1),
        (1, 512, 7, 2000, 190125877, 2, 0x3FE6156AC980F461),
        (1, 512, 9, 2000, 310738052, 2, 0x3FE6156AC980F461),
        (1, 512, 10, 2000, 379652789, 2, 0x3FE6156AC980F461),
    ];

    #[test]
    fn the_sums_and_the_search_agree_with_numpy() {
        let seeded = stream(10_000);
        let shaped = periodic(&seeded);
        for &(kind, win, max_lag, end, digest, lag, bits) in &ORACLE {
            let input = if kind == 0 { &seeded } else { &shaped };
            let hi = max_lag.min(win / 2);
            let mut cross = vec![0i32; hi - 1];
            seed_lagged(&mut cross, input, end - win, end);
            let got: i64 = cross.iter().zip(1i64..).map(|(&c, place)| place * i64::from(c)).sum();
            assert_eq!(got, digest, "the sums of input {kind}, window {win} to {end}, lags to {hi}");
            let (prefix, inputs) = search_inputs(&input[end - win..end]);
            let found = inputs.map_or((0, 0.0), |(m, denom)| strongest_lag(&cross, &prefix, m, denom));
            assert_eq!((found.0, found.1.to_bits()), (lag, bits), "the search of input {kind}, window {win} to {end}, lags to {hi}");
        }
    }

    /// Every body's rows, added, taken away and put at the lags turned around,
    /// give the scalar form's: at every count of lags from one block to past
    /// four blocks of the body's registers and a few beyond, for even and odd
    /// counts of rows, on the seeded stream and on 0xFF, onto sums that wrap.
    /// The dispatched form too, at every count of lags to 300, the short
    /// counts read by the scalar form.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn every_bodys_rows_give_the_scalar_forms() {
        type Rows = fn(&mut [i32], &[u8], &[u8], bool, bool);
        let (avx2, avx512) = (std::is_x86_feature_detected!("avx2"), std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw"));
        // SAFETY in each closure: the body's features were detected on this
        // host just above, or are x86-64's own.
        let mut bodies: Vec<(&str, usize, Rows)> = vec![("128", 8, |s, x, p, sub, rev| unsafe { x86::rows_128(s, x, p, sub, rev) })];
        if avx2 {
            bodies.push(("256", 16, |s, x, p, sub, rev| unsafe { x86::rows_256(s, x, p, sub, rev) }));
        }
        if avx512 {
            bodies.push(("512", 32, |s, x, p, sub, rev| unsafe { x86::rows_512(s, x, p, sub, rev) }));
            if std::is_x86_feature_detected!("avx512vnni") {
                bodies.push(("vnni", 32, |s, x, p, sub, rev| unsafe { x86::rows_vnni(s, x, p, sub, rev) }));
            }
        }
        let start: Vec<i32> = (0..300i32).map(|k| k.wrapping_mul(0x2F6B_3A17)).collect();
        let forms = [(false, false), (true, false), (false, true), (true, true)];
        let (seeded, ones) = (stream(800), vec![0xFFu8; 800]);
        for bytes in [&seeded, &ones] {
            for &(name, block, body) in &bodies {
                for len in (block..=4 * block + 40).chain([127, 255, 300]) {
                    for n in [2usize, 3, 4, 5, 7, 64, 65, 200] {
                        let (scalars, partners) = (&bytes[..n], &bytes[7..7 + n + len - 1]);
                        for (subtract, reversed) in forms {
                            let mut want = start[..len].to_vec();
                            rows_by_bytes(&mut want, scalars, partners, subtract, reversed);
                            let mut got = start[..len].to_vec();
                            body(&mut got, scalars, partners, subtract, reversed);
                            assert_eq!(got, want, "{name}, {len} lags, {n} rows, subtract {subtract}, reversed {reversed}");
                        }
                    }
                }
            }
            for len in 1..=300 {
                for n in [1usize, 2, 3, 64] {
                    let (scalars, partners) = (&bytes[..n], &bytes[7..7 + n + len - 1]);
                    for (subtract, reversed) in forms {
                        let mut want = start[..len].to_vec();
                        rows_by_bytes(&mut want, scalars, partners, subtract, reversed);
                        let mut got = start[..len].to_vec();
                        rows(&mut got, scalars, partners, subtract, reversed);
                        assert_eq!(got, want, "dispatched, {len} lags, {n} rows, subtract {subtract}, reversed {reversed}");
                    }
                }
            }
        }
    }

    /// The slide and the seed give the sums a byte at a step gives, window
    /// after window, for the scan's window and lags and a few others, at the
    /// rung the run is capped to.
    #[test]
    fn the_period_scans_sums_slide_and_seed_as_a_byte_at_a_step_does() {
        let input = stream(6000);
        for (win, max_lag, hop) in [(512usize, 128usize, 64usize), (512, 128, 68), (256, 64, 1), (100, 50, 7), (64, 2, 3), (4096, 1000, 900)] {
            let hi = max_lag.min(win / 2);
            let (mut want, mut got) = (vec![0i32; hi - 1], vec![0i32; hi - 1]);
            seed_lagged_a_byte_a_step(&mut want, &input, 0, win, hi);
            seed_lagged(&mut got, &input, 0, win);
            assert_eq!(got, want, "seed of a window of {win}, lags to {hi}");
            let mut end = win;
            while end + hop <= input.len() {
                let (prev, next) = (end, end + hop);
                slide_lagged_a_byte_a_step(&mut want, &input, prev - win..next - win, prev..next, hi);
                slide_lagged(&mut got, &input, prev - win..next - win, prev..next);
                assert_eq!(got, want, "slide to {next}, window {win}, lags to {hi}");
                let mut fresh = vec![0i32; hi - 1];
                seed_lagged(&mut fresh, &input, next - win, next);
                assert_eq!(fresh, want, "the slide to {next} reads as a fresh seed, window {win}");
                end = next;
            }
        }
    }

    /// Every body refuses lags that reach past the window's running sums
    /// before it loads one of either, by an assert of its own.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn every_body_refuses_lags_that_reach_past_the_running_sums() {
        type Search = fn(&[i32], &[i64], f64, f64) -> (usize, f64, usize);
        let (avx2, avx512) = (std::is_x86_feature_detected!("avx2"), std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512dq"));
        // SAFETY in each closure: the body's features were detected on this
        // host just above, or are x86-64's own.
        let mut bodies: Vec<(&str, Search)> = vec![("128", |c, p, m, d| unsafe { x86::strongest_128(c, p, m, d) })];
        if avx2 {
            bodies.push(("256", |c, p, m, d| unsafe { x86::strongest_256(c, p, m, d) }));
        }
        if avx512 {
            bodies.push(("512", |c, p, m, d| unsafe { x86::strongest_512(c, p, m, d) }));
        }
        // A window's running sums are one more than its bytes, and its lags
        // end under its length: sums for as many lags as there are running
        // sums, or one fewer, reach past them, and a body loads none of them.
        for (name, body) in bodies {
            for (lags, sums) in [(16usize, 16usize), (16, 17), (40, 8), (1, 0)] {
                let caught = std::panic::catch_unwind(|| {
                    let (cross, prefix) = (vec![1i32; lags], vec![0i64; sums]);
                    body(&cross, &prefix, 1.0, 1.0)
                });
                assert!(caught.is_err(), "{name}: {lags} lags over {sums} running sums");
            }
        }
    }

    /// Every body's search, and the dispatched one, gives the lag and the
    /// correlation a lag at a step gives, to the bit: over windows of both
    /// inputs at every count of lags to 129, and over sums made to tie, to
    /// peak in the last lane, in the lags past the last register, and to stay
    /// at or under zero.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn every_bodys_search_gives_what_a_lag_at_a_step_gives() {
        type Search = fn(&[i32], &[i64], f64, f64) -> (usize, f64, usize);
        let (avx2, avx512) = (std::is_x86_feature_detected!("avx2"), std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512dq"));
        // SAFETY in each closure: the body's features were detected on this
        // host just above, or are x86-64's own.
        let mut bodies: Vec<(&str, Search)> = vec![("128", |c, p, m, d| unsafe { x86::strongest_128(c, p, m, d) })];
        if avx2 {
            bodies.push(("256", |c, p, m, d| unsafe { x86::strongest_256(c, p, m, d) }));
        }
        if avx512 {
            bodies.push(("512", |c, p, m, d| unsafe { x86::strongest_512(c, p, m, d) }));
        }
        let check = |name: &str, cross: &[i32], prefix: &[i64], m: f64, denom: f64| {
            let want = strongest_lag_a_lag_a_step(cross, prefix, m, denom);
            let got = strongest_lag(cross, prefix, m, denom);
            assert_eq!((got.0, got.1.to_bits()), (want.0, want.1.to_bits()), "dispatched, {name}, {} lags", cross.len());
            for &(body_name, body) in &bodies {
                let (mut lag, mut best, from) = body(cross, prefix, m, denom);
                for at in from..=cross.len() + 1 {
                    let r = reading(cross, prefix, m, denom, at);
                    if r > best {
                        (lag, best) = (at, r);
                    }
                }
                assert_eq!((lag, best.to_bits()), (want.0, want.1.to_bits()), "{body_name}, {name}, {} lags", cross.len());
            }
        };
        let seeded = stream(6000);
        let shaped = periodic(&seeded);
        for (kind, input) in [("seeded", &seeded), ("periodic", &shaped)] {
            for win in [256usize, 512] {
                for end in (win..input.len()).step_by(397) {
                    let window = &input[end - win..end];
                    let (prefix, inputs) = search_inputs(window);
                    let Some((m, denom)) = inputs else { continue };
                    for hi in 2..=129usize.min(win / 2) {
                        let mut cross = vec![0i32; hi - 1];
                        seed_lagged(&mut cross, input, end - win, end);
                        check(kind, &cross, &prefix, m, denom);
                    }
                }
            }
        }
        let prefix: Vec<i64> = (0..=600).collect();
        for len in 1..=60usize {
            let ties = vec![7i32; len];
            check("ties", &ties, &prefix, 0.0, 1.0);
            let mut rising: Vec<i32> = (0..len as i32).collect();
            check("rising", &rising, &prefix, 0.0, 1.0);
            rising.reverse();
            check("descending", &rising, &prefix, 0.0, 1.0);
            let mut twice = vec![1i32; len];
            twice[len / 3] = 9;
            twice[len - 1] = 9;
            check("twice", &twice, &prefix, 0.0, 1.0);
            check("none above zero", &vec![-3i32; len], &prefix, 0.0, 1.0);
            check("zeros", &vec![0i32; len], &prefix, 0.0, 1.0);
        }
    }
}
