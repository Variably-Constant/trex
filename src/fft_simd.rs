//! The radix-2 transform the measured detectors' autocorrelation runs on,
//! its butterflies on the widest vectors the rung allows.
//!
//! Every form gives the scalar form's bits. A lane does one butterfly's
//! operations in the scalar order (two products and their difference, two
//! products and their sum, then the sum and the difference of the two
//! halves) with no fused multiply-add, so IEEE rounding gives each lane the
//! scalar result. The twiddles and the bit-reversal swaps come from a plan
//! made once for a size and a direction, holding the values a transform
//! computing them in place would compute.
//!
//! Calling a `#[target_feature]` function on a CPU without the feature is
//! undefined behavior. [`crate::isa::tier`] discharges that precondition,
//! reporting the rung this CPU can run from a probe resolved once for the
//! process.
#![allow(unsafe_code)]

use std::f64::consts::PI;

use crate::set_once::SetOnce;

/// One size and direction's transform, made once: the bit-reversal's swaps
/// in the order the scalar loop makes them, and each stage's twiddles laid
/// out by butterfly, the cosines apart from the sines, so a vector of
/// butterflies loads its twiddles in one load each.
struct Plan {
    swaps: Vec<(u32, u32)>,
    /// Where each position's value goes under the bit reversal: position
    /// `i` holds, after it, the value position `rev[i]` held.
    rev: Vec<u32>,
    /// Stage `s` combines runs of `2 << s` values; butterfly `k` of it takes
    /// the full table's twiddle `k * (n >> (s + 1))`.
    stages: Vec<(Vec<f64>, Vec<f64>)>,
}

impl Plan {
    fn new(n: usize, inverse: bool) -> Plan {
        let at = |v: usize| u32::try_from(v).expect("a transform of at most 2^32 values");
        let mut swaps = Vec::new();
        let mut rev = vec![0u32; n];
        let mut j = 0usize;
        for (i, slot) in rev.iter_mut().enumerate().skip(1) {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j ^= bit;
            *slot = at(j);
            if i < j {
                swaps.push((at(i), at(j)));
            }
        }
        let sign = if inverse { 1.0 } else { -1.0 };
        let full: Vec<(f64, f64)> = (0..n / 2)
            .map(|k| {
                let angle = sign * 2.0 * PI * k as f64 / n as f64;
                (angle.cos(), angle.sin())
            })
            .collect();
        let mut stages = Vec::new();
        let mut len = 2;
        while len <= n {
            let step = n / len;
            let half = len / 2;
            let cosines = (0..half).map(|k| full[k * step].0).collect();
            let sines = (0..half).map(|k| full[k * step].1).collect();
            stages.push((cosines, sines));
            len <<= 1;
        }
        Plan { swaps, rev, stages }
    }

    /// The butterflies of a run stage `s` makes for the transform's first
    /// `needed` values: all of them, but in the last stage only those that
    /// give one of those values, the butterfly at `k` giving values `k` and
    /// `k + half`.
    fn butterflies(&self, s: usize, needed: usize) -> usize {
        let half = 1usize << s;
        if s + 1 == self.stages.len() { needed.min(half) } else { half }
    }

    /// The plan of a power-of-two `n` and a direction, made on first use and
    /// kept for the process. Callers that come first together each make it,
    /// and one plan is kept: the plans they make are the same.
    fn of(n: usize, inverse: bool) -> &'static Plan {
        static PLANS: [[SetOnce<Plan>; 2]; 64] = [const { [const { SetOnce::new() }; 2] }; 64];
        PLANS[n.trailing_zeros() as usize][usize::from(inverse)].get_or_build(|| Plan::new(n, inverse))
    }
}

/// The in-place radix-2 transform of a power-of-two length, scaled by the
/// length when inverse, on the widest vectors the rung allows. `im` is read
/// to `re`'s length.
///
/// # Panics
///
/// Where `re` holds two or more values and not a power of two of them, or
/// `im` holds fewer than `re`.
pub(crate) fn transform(re: &mut [f64], im: &mut [f64], inverse: bool) {
    let n = re.len();
    let im = &mut im[..n];
    if n >= 2 {
        assert!(n.is_power_of_two(), "a transform of {n} values, which is not a power of two");
        let plan = Plan::of(n, inverse);
        permute(plan, re, im);
        butterflies(plan, re, im, 0, n);
    }
    if inverse {
        scale(re, im);
    }
}

/// [`transform`] with every butterfly scalar: the form every rung's bits
/// are held to.
///
/// # Panics
///
/// As [`transform`].
#[cfg(test)]
pub(crate) fn transform_scalar(re: &mut [f64], im: &mut [f64], inverse: bool) {
    let n = re.len();
    let im = &mut im[..n];
    if n >= 2 {
        assert!(n.is_power_of_two(), "a transform of {n} values, which is not a power of two");
        let plan = Plan::of(n, inverse);
        permute(plan, re, im);
        butterflies_scalar(plan, re, im, 0, n);
    }
    if inverse {
        scale(re, im);
    }
}

/// The cosines and the sines of `2 * PI * k / n` for `k` in `0..=n / 2`,
/// apart so a vector loads either in one load, made once for each `n` and
/// kept for the process, as [`Plan::of`] keeps a plan: the factors that split
/// a transform of `n / 2` packed points into the spectrum of `n` real values,
/// and that fold a real even spectrum back.
fn split_factors(n: usize) -> &'static (Vec<f64>, Vec<f64>) {
    static FACTORS: [SetOnce<(Vec<f64>, Vec<f64>)>; 64] = [const { SetOnce::new() }; 64];
    FACTORS[n.trailing_zeros() as usize].get_or_build(|| {
        (0..=n / 2)
            .map(|k| {
                let angle = 2.0 * PI * k as f64 / n as f64;
                (angle.cos(), angle.sin())
            })
            .unzip()
    })
}

/// Adds the power spectrum of `2 * m` real values packed two a point to
/// `powers`, its bins `0..=m`: `xr[j]` and `xi[j]` hold values `2j` and
/// `2j + 1`, and `re` and `im`, of `m` values each, are left holding the
/// forward transform. The bit reversal and the first three stages run in one
/// pass ([`first_stages`]), then the plan's other stages; the transform is
/// split into the real values' spectrum and squared to its power, two mirrored
/// bins at a time, as [`packed_autocorrelation`] does. Power spectra added bin
/// by bin are the spectrum of the sums of products at each lag added across
/// the blocks, so one call of [`packed_lags_of_power`] turns any number of
/// blocks' powers into their lags.
///
/// # Panics
///
/// Where `xr` holds under two values or not a power of two of them, `xi`,
/// `re` or `im` holds fewer than `xr`, or `powers` fewer than `m + 1`.
pub(crate) fn add_packed_power(xr: &[f64], xi: &[f64], re: &mut [f64], im: &mut [f64], powers: &mut [f64]) {
    let m = xr.len();
    let (xi, re, im, powers) = (&xi[..m], &mut re[..m], &mut im[..m], &mut powers[..=m]);
    assert!(m >= 2 && m.is_power_of_two(), "a packed power spectrum of {m} points, which is not a power of two from two");
    transform_points(Plan::of(m, false), xr, xi, re, im, m);
    let (wc, ws) = split_factors(2 * m);
    // Bin 0 is its own mirror: from Z_0 = a + ib the spectrum takes a + b at
    // bin 0 and a - b at bin m.
    let (a, b) = (re[0], im[0]);
    powers[0] += (a + b) * (a + b);
    powers[m] += (a - b) * (a - b);
    add_split_powers(re, im, wc, ws, powers);
}

/// Adds the powers at bins `1..m` to `powers` from the packed transform `re`,
/// `im` of `m` points: a bin `k` from 1 to `m / 2` and its mirror `m - k` at a
/// time, on the widest vectors the rung allows. A lane does its bin's
/// operations in the scalar order with no fused multiply-add, and each bin is
/// added to once, so every rung gives the scalar form's bits.
///
/// # Panics
///
/// Where `im` does not hold `re`'s `m` values, or `wc`, `ws` or `powers`
/// holds fewer than `m + 1`.
fn add_split_powers(re: &[f64], im: &[f64], wc: &[f64], ws: &[f64], powers: &mut [f64]) {
    let m = re.len();
    assert!(
        im.len() == m && wc.len() > m && ws.len() > m && powers.len() > m,
        "a split of {m} points given {} imaginary parts, {} and {} factors and {} powers",
        im.len(),
        wc.len(),
        ws.len(),
        powers.len()
    );
    // SAFETY on each arm: the tier is resolved once per process from the
    // CPU's own feature report, lowered by any cap, and a rung implies every
    // rung below it, so reaching an arm is the guarantee that the features
    // its body was compiled for are present; the lengths each body asks are
    // asserted just above.
    #[cfg(target_arch = "x86_64")]
    let from = match crate::isa::tier() {
        crate::isa::Tier::V4 => unsafe { split_powers_avx512(re, im, wc, ws, powers) },
        crate::isa::Tier::V3 => unsafe { split_powers_avx2(re, im, wc, ws, powers) },
        crate::isa::Tier::V2 | crate::isa::Tier::V1 => unsafe { split_powers_sse2(re, im, wc, ws, powers) },
        crate::isa::Tier::Neon | crate::isa::Tier::Scalar => 1,
    };
    #[cfg(not(target_arch = "x86_64"))]
    let from = 1;
    split_powers_scalar(re, im, wc, ws, powers, from);
}

/// The split loop from bin `from` to `m / 2`, a bin and its mirror at a time.
fn split_powers_scalar(re: &[f64], im: &[f64], wc: &[f64], ws: &[f64], powers: &mut [f64], from: usize) {
    let m = re.len();
    for k in from..=m / 2 {
        let l = m - k;
        let (zk, zl) = ((re[k], im[k]), (re[l], im[l]));
        powers[k] += power(zk, zl, (wc[k], ws[k]));
        // Bin m / 2 is its own mirror, and its power is added once.
        if l != k {
            powers[l] += power(zl, zk, (wc[l], ws[l]));
        }
    }
}

/// [`split_powers_scalar`] eight bins and their mirrors at a time, while the
/// eight are all below the middle bin; returns the bin the scalar loop goes on
/// from. The mirrors of bins `k` to `k + 7` are `m - k - 7` to `m - k`, read
/// and added to reversed.
///
/// # Safety
///
/// avx512f must be present; `re` and `im` hold `m` values, and `wc`, `ws`
/// and `powers` at least `m + 1`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn split_powers_avx512(re: &[f64], im: &[f64], wc: &[f64], ws: &[f64], powers: &mut [f64]) -> usize {
    use core::arch::x86_64::{_mm512_add_pd, _mm512_loadu_pd, _mm512_permutexvar_pd, _mm512_set1_pd, _mm512_setr_epi64, _mm512_storeu_pd};
    let m = re.len();
    debug_assert!(im.len() == m && wc.len() > m && ws.len() > m && powers.len() > m);
    let reverse = _mm512_setr_epi64(7, 6, 5, 4, 3, 2, 1, 0);
    let half = _mm512_set1_pd(0.5);
    let mut k = 1;
    while k + 8 <= m / 2 {
        let l = m - k - 7;
        // SAFETY: k + 8 <= m / 2 and l + 8 = m - k + 1 <= m, so both runs of
        // eight are within re and im, of m values, and within wc, ws and
        // powers, of at least m + 1.
        unsafe {
            let zr = _mm512_loadu_pd(re.as_ptr().add(k));
            let zi = _mm512_loadu_pd(im.as_ptr().add(k));
            let mr = _mm512_permutexvar_pd(reverse, _mm512_loadu_pd(re.as_ptr().add(l)));
            let mi = _mm512_permutexvar_pd(reverse, _mm512_loadu_pd(im.as_ptr().add(l)));
            let ck = _mm512_loadu_pd(wc.as_ptr().add(k));
            let sk = _mm512_loadu_pd(ws.as_ptr().add(k));
            let cl = _mm512_permutexvar_pd(reverse, _mm512_loadu_pd(wc.as_ptr().add(l)));
            let sl = _mm512_permutexvar_pd(reverse, _mm512_loadu_pd(ws.as_ptr().add(l)));
            let pk = power_avx512((zr, zi), (mr, mi), (ck, sk), half);
            let pl = power_avx512((mr, mi), (zr, zi), (cl, sl), half);
            let at_k = powers.as_mut_ptr().add(k);
            _mm512_storeu_pd(at_k, _mm512_add_pd(_mm512_loadu_pd(at_k), pk));
            let at_l = powers.as_mut_ptr().add(l);
            _mm512_storeu_pd(at_l, _mm512_add_pd(_mm512_loadu_pd(at_l), _mm512_permutexvar_pd(reverse, pl)));
        }
        k += 8;
    }
    k
}

/// [`power`] eight lanes at a time, each its operations in their order.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
fn power_avx512(
    (zr, zi): (core::arch::x86_64::__m512d, core::arch::x86_64::__m512d),
    (mr, mi): (core::arch::x86_64::__m512d, core::arch::x86_64::__m512d),
    (c, s): (core::arch::x86_64::__m512d, core::arch::x86_64::__m512d),
    half: core::arch::x86_64::__m512d,
) -> core::arch::x86_64::__m512d {
    use core::arch::x86_64::{_mm512_add_pd, _mm512_mul_pd, _mm512_sub_pd};
    let (er, ei) = (_mm512_mul_pd(half, _mm512_add_pd(zr, mr)), _mm512_mul_pd(half, _mm512_sub_pd(zi, mi)));
    let (or, oi) = (_mm512_mul_pd(half, _mm512_add_pd(zi, mi)), _mm512_mul_pd(half, _mm512_sub_pd(mr, zr)));
    let yr = _mm512_add_pd(er, _mm512_add_pd(_mm512_mul_pd(c, or), _mm512_mul_pd(s, oi)));
    let yi = _mm512_add_pd(ei, _mm512_sub_pd(_mm512_mul_pd(c, oi), _mm512_mul_pd(s, or)));
    _mm512_add_pd(_mm512_mul_pd(yr, yr), _mm512_mul_pd(yi, yi))
}

/// [`split_powers_scalar`] four bins and their mirrors at a time, as
/// [`split_powers_avx512`] eight.
///
/// # Safety
///
/// avx2 must be present; `re` and `im` hold `m` values, and `wc`, `ws` and
/// `powers` at least `m + 1`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn split_powers_avx2(re: &[f64], im: &[f64], wc: &[f64], ws: &[f64], powers: &mut [f64]) -> usize {
    use core::arch::x86_64::{_mm256_add_pd, _mm256_loadu_pd, _mm256_permute4x64_pd, _mm256_set1_pd, _mm256_storeu_pd};
    let m = re.len();
    debug_assert!(im.len() == m && wc.len() > m && ws.len() > m && powers.len() > m);
    let half = _mm256_set1_pd(0.5);
    let mut k = 1;
    while k + 4 <= m / 2 {
        let l = m - k - 3;
        // SAFETY: k + 4 <= m / 2 and l + 4 = m - k + 1 <= m, so both runs of
        // four are within re and im, of m values, and within wc, ws and
        // powers, of at least m + 1.
        unsafe {
            let zr = _mm256_loadu_pd(re.as_ptr().add(k));
            let zi = _mm256_loadu_pd(im.as_ptr().add(k));
            let mr = _mm256_permute4x64_pd::<0x1B>(_mm256_loadu_pd(re.as_ptr().add(l)));
            let mi = _mm256_permute4x64_pd::<0x1B>(_mm256_loadu_pd(im.as_ptr().add(l)));
            let ck = _mm256_loadu_pd(wc.as_ptr().add(k));
            let sk = _mm256_loadu_pd(ws.as_ptr().add(k));
            let cl = _mm256_permute4x64_pd::<0x1B>(_mm256_loadu_pd(wc.as_ptr().add(l)));
            let sl = _mm256_permute4x64_pd::<0x1B>(_mm256_loadu_pd(ws.as_ptr().add(l)));
            let pk = power_avx2((zr, zi), (mr, mi), (ck, sk), half);
            let pl = power_avx2((mr, mi), (zr, zi), (cl, sl), half);
            let at_k = powers.as_mut_ptr().add(k);
            _mm256_storeu_pd(at_k, _mm256_add_pd(_mm256_loadu_pd(at_k), pk));
            let at_l = powers.as_mut_ptr().add(l);
            _mm256_storeu_pd(at_l, _mm256_add_pd(_mm256_loadu_pd(at_l), _mm256_permute4x64_pd::<0x1B>(pl)));
        }
        k += 4;
    }
    k
}

/// [`power`] four lanes at a time, each its operations in their order.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn power_avx2(
    (zr, zi): (core::arch::x86_64::__m256d, core::arch::x86_64::__m256d),
    (mr, mi): (core::arch::x86_64::__m256d, core::arch::x86_64::__m256d),
    (c, s): (core::arch::x86_64::__m256d, core::arch::x86_64::__m256d),
    half: core::arch::x86_64::__m256d,
) -> core::arch::x86_64::__m256d {
    use core::arch::x86_64::{_mm256_add_pd, _mm256_mul_pd, _mm256_sub_pd};
    let (er, ei) = (_mm256_mul_pd(half, _mm256_add_pd(zr, mr)), _mm256_mul_pd(half, _mm256_sub_pd(zi, mi)));
    let (or, oi) = (_mm256_mul_pd(half, _mm256_add_pd(zi, mi)), _mm256_mul_pd(half, _mm256_sub_pd(mr, zr)));
    let yr = _mm256_add_pd(er, _mm256_add_pd(_mm256_mul_pd(c, or), _mm256_mul_pd(s, oi)));
    let yi = _mm256_add_pd(ei, _mm256_sub_pd(_mm256_mul_pd(c, oi), _mm256_mul_pd(s, or)));
    _mm256_add_pd(_mm256_mul_pd(yr, yr), _mm256_mul_pd(yi, yi))
}

/// [`split_powers_scalar`] two bins and their mirrors at a time, as
/// [`split_powers_avx512`] eight.
///
/// # Safety
///
/// sse2 must be present; `re` and `im` hold `m` values, and `wc`, `ws` and
/// `powers` at least `m + 1`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn split_powers_sse2(re: &[f64], im: &[f64], wc: &[f64], ws: &[f64], powers: &mut [f64]) -> usize {
    use core::arch::x86_64::{_mm_add_pd, _mm_loadu_pd, _mm_set1_pd, _mm_shuffle_pd, _mm_storeu_pd};
    let m = re.len();
    debug_assert!(im.len() == m && wc.len() > m && ws.len() > m && powers.len() > m);
    let half = _mm_set1_pd(0.5);
    let mut k = 1;
    while k + 2 <= m / 2 {
        let l = m - k - 1;
        // SAFETY: k + 2 <= m / 2 and l + 2 = m - k + 1 <= m, so both runs of
        // two are within re and im, of m values, and within wc, ws and
        // powers, of at least m + 1.
        unsafe {
            let zr = _mm_loadu_pd(re.as_ptr().add(k));
            let zi = _mm_loadu_pd(im.as_ptr().add(k));
            let (lr, li) = (_mm_loadu_pd(re.as_ptr().add(l)), _mm_loadu_pd(im.as_ptr().add(l)));
            let (mr, mi) = (_mm_shuffle_pd::<1>(lr, lr), _mm_shuffle_pd::<1>(li, li));
            let ck = _mm_loadu_pd(wc.as_ptr().add(k));
            let sk = _mm_loadu_pd(ws.as_ptr().add(k));
            let (lc, ls) = (_mm_loadu_pd(wc.as_ptr().add(l)), _mm_loadu_pd(ws.as_ptr().add(l)));
            let (cl, sl) = (_mm_shuffle_pd::<1>(lc, lc), _mm_shuffle_pd::<1>(ls, ls));
            let pk = power_sse2((zr, zi), (mr, mi), (ck, sk), half);
            let pl = power_sse2((mr, mi), (zr, zi), (cl, sl), half);
            let at_k = powers.as_mut_ptr().add(k);
            _mm_storeu_pd(at_k, _mm_add_pd(_mm_loadu_pd(at_k), pk));
            let at_l = powers.as_mut_ptr().add(l);
            _mm_storeu_pd(at_l, _mm_add_pd(_mm_loadu_pd(at_l), _mm_shuffle_pd::<1>(pl, pl)));
        }
        k += 2;
    }
    k
}

/// [`power`] two lanes at a time, each its operations in their order.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
fn power_sse2(
    (zr, zi): (core::arch::x86_64::__m128d, core::arch::x86_64::__m128d),
    (mr, mi): (core::arch::x86_64::__m128d, core::arch::x86_64::__m128d),
    (c, s): (core::arch::x86_64::__m128d, core::arch::x86_64::__m128d),
    half: core::arch::x86_64::__m128d,
) -> core::arch::x86_64::__m128d {
    use core::arch::x86_64::{_mm_add_pd, _mm_mul_pd, _mm_sub_pd};
    let (er, ei) = (_mm_mul_pd(half, _mm_add_pd(zr, mr)), _mm_mul_pd(half, _mm_sub_pd(zi, mi)));
    let (or, oi) = (_mm_mul_pd(half, _mm_add_pd(zi, mi)), _mm_mul_pd(half, _mm_sub_pd(mr, zr)));
    let yr = _mm_add_pd(er, _mm_add_pd(_mm_mul_pd(c, or), _mm_mul_pd(s, oi)));
    let yi = _mm_add_pd(ei, _mm_sub_pd(_mm_mul_pd(c, oi), _mm_mul_pd(s, or)));
    _mm_add_pd(_mm_mul_pd(yr, yr), _mm_mul_pd(yi, yi))
}

/// The sums of products at the lags of the real values whose power spectrum
/// at bins `0..=m` is `powers`, `m` being `out_re`'s length: on return
/// `out_re[j]` and `out_im[j]`, for each `j` below `needed`, hold the sums at
/// lags `2j` and `2j + 1` times `m`. The power, real and even, is folded into
/// packed points in their own order in `xr` and `xi`, two mirrored bins at a
/// time, and transformed back once, the last stage only as far as those points
/// ask. For one block's power added to zeros, a value times `1.0 / m as f64` is
/// [`packed_autocorrelation`]'s bit for bit, and a caller that reads a few lags
/// multiplies only those.
///
/// # Panics
///
/// Where `out_re` holds under two values or not a power of two of them,
/// `out_im`, `xr` or `xi` holds fewer than `out_re`, or `powers` fewer than
/// `m + 1`.
pub(crate) fn packed_lags_of_power(powers: &[f64], needed: usize, xr: &mut [f64], xi: &mut [f64], out_re: &mut [f64], out_im: &mut [f64]) {
    let m = out_re.len();
    let (xr, xi, out_im, powers) = (&mut xr[..m], &mut xi[..m], &mut out_im[..m], &powers[..=m]);
    assert!(m >= 2 && m.is_power_of_two(), "the lags of {m} packed points, which is not a power of two from two");
    let (wc, ws) = split_factors(2 * m);
    xr[0] = 0.5 * (powers[0] + powers[m]);
    xi[0] = 0.5 * (powers[0] - powers[m]);
    fold_points(powers, wc, ws, xr, xi);
    transform_points(Plan::of(m, true), xr, xi, out_re, out_im, needed);
}

/// The plan's transform, unscaled, of `m` points, `xr` and `xi`, in their own
/// order, into `re` and `im`, for its first `needed` values: from eight points
/// the bit reversal and the first three stages in one pass ([`first_stages`]),
/// then the plan's other stages.
fn transform_points(plan: &Plan, xr: &[f64], xi: &[f64], re: &mut [f64], im: &mut [f64], needed: usize) {
    let from = if xr.len() >= 8 {
        first_stages(plan, xr, xi, re, im);
        3
    } else {
        for (j, &at) in plan.rev.iter().enumerate() {
            re[at as usize] = xr[j];
            im[at as usize] = xi[j];
        }
        0
    };
    butterflies(plan, re, im, from, needed);
}

/// Folds the power spectrum at bins `1..m` into points `1..m`, `xr` and `xi`,
/// a bin `k` from 1 to `m / 2` and its mirror `m - k` at a time, on the widest
/// vectors the rung allows. A lane does its bin's operations in the scalar
/// order with no fused multiply-add, so every rung gives the scalar form's bits.
///
/// # Panics
///
/// Where `xi` does not hold `xr`'s `m` values, or `powers`, `wc` or `ws`
/// holds fewer than `m + 1`.
fn fold_points(powers: &[f64], wc: &[f64], ws: &[f64], xr: &mut [f64], xi: &mut [f64]) {
    let m = xr.len();
    assert!(
        xi.len() == m && powers.len() > m && wc.len() > m && ws.len() > m,
        "a fold into {m} points given {} imaginary parts, {} powers and {} and {} factors",
        xi.len(),
        powers.len(),
        wc.len(),
        ws.len()
    );
    // SAFETY on each arm: the tier is resolved once per process from the
    // CPU's own feature report, lowered by any cap, and a rung implies every
    // rung below it, so reaching an arm is the guarantee that the features
    // its body was compiled for are present; the lengths each body asks are
    // asserted just above.
    #[cfg(target_arch = "x86_64")]
    let from = match crate::isa::tier() {
        crate::isa::Tier::V4 => unsafe { fold_points_avx512(powers, wc, ws, xr, xi) },
        crate::isa::Tier::V3 => unsafe { fold_points_avx2(powers, wc, ws, xr, xi) },
        crate::isa::Tier::V2 | crate::isa::Tier::V1 => unsafe { fold_points_sse2(powers, wc, ws, xr, xi) },
        crate::isa::Tier::Neon | crate::isa::Tier::Scalar => 1,
    };
    #[cfg(not(target_arch = "x86_64"))]
    let from = 1;
    fold_points_scalar(powers, wc, ws, xr, xi, from);
}

/// The fold from bin `from` to `m / 2`, a bin and its mirror at a time.
fn fold_points_scalar(powers: &[f64], wc: &[f64], ws: &[f64], xr: &mut [f64], xi: &mut [f64], from: usize) {
    let m = xr.len();
    for k in from..=m / 2 {
        let l = m - k;
        (xr[k], xi[k]) = fold(powers[k], powers[l], (wc[k], ws[k]));
        (xr[l], xi[l]) = fold(powers[l], powers[k], (wc[l], ws[l]));
    }
}

/// [`fold_points_scalar`] eight bins and their mirrors at a time, while the
/// eight are all below the middle bin; returns the bin the scalar loop goes
/// on from. The mirrors of bins `k` to `k + 7` are `m - k - 7` to `m - k`, read
/// and written reversed.
///
/// # Safety
///
/// avx512f must be present; `xr` and `xi` hold `m` values, and `powers`, `wc`
/// and `ws` at least `m + 1`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn fold_points_avx512(powers: &[f64], wc: &[f64], ws: &[f64], xr: &mut [f64], xi: &mut [f64]) -> usize {
    use core::arch::x86_64::{_mm512_loadu_pd, _mm512_mul_pd, _mm512_permutexvar_pd, _mm512_set1_pd, _mm512_setr_epi64, _mm512_storeu_pd, _mm512_add_pd, _mm512_sub_pd};
    let m = xr.len();
    debug_assert!(xi.len() == m && powers.len() > m && wc.len() > m && ws.len() > m);
    let reverse = _mm512_setr_epi64(7, 6, 5, 4, 3, 2, 1, 0);
    let half = _mm512_set1_pd(0.5);
    let (pr, pi) = (xr.as_mut_ptr(), xi.as_mut_ptr());
    let mut k = 1;
    while k + 8 <= m / 2 {
        let l = m - k - 7;
        // SAFETY: k + 8 <= m / 2 and l + 8 = m - k + 1 <= m, so both runs of
        // eight are within xr and xi, of m values, and within powers, wc and
        // ws, of at least m + 1.
        unsafe {
            let pk = _mm512_loadu_pd(powers.as_ptr().add(k));
            let pl = _mm512_permutexvar_pd(reverse, _mm512_loadu_pd(powers.as_ptr().add(l)));
            let (ck, sk) = (_mm512_loadu_pd(wc.as_ptr().add(k)), _mm512_loadu_pd(ws.as_ptr().add(k)));
            let cl = _mm512_permutexvar_pd(reverse, _mm512_loadu_pd(wc.as_ptr().add(l)));
            let sl = _mm512_permutexvar_pd(reverse, _mm512_loadu_pd(ws.as_ptr().add(l)));
            let (sum, diff) = (_mm512_mul_pd(half, _mm512_add_pd(pk, pl)), _mm512_mul_pd(half, _mm512_sub_pd(pk, pl)));
            _mm512_storeu_pd(pr.add(k), _mm512_sub_pd(sum, _mm512_mul_pd(diff, sk)));
            _mm512_storeu_pd(pi.add(k), _mm512_mul_pd(diff, ck));
            let (sum, diff) = (_mm512_mul_pd(half, _mm512_add_pd(pl, pk)), _mm512_mul_pd(half, _mm512_sub_pd(pl, pk)));
            _mm512_storeu_pd(pr.add(l), _mm512_permutexvar_pd(reverse, _mm512_sub_pd(sum, _mm512_mul_pd(diff, sl))));
            _mm512_storeu_pd(pi.add(l), _mm512_permutexvar_pd(reverse, _mm512_mul_pd(diff, cl)));
        }
        k += 8;
    }
    k
}

/// [`fold_points_scalar`] four bins and their mirrors at a time, as
/// [`fold_points_avx512`] eight.
///
/// # Safety
///
/// avx2 must be present; `xr` and `xi` hold `m` values, and `powers`, `wc` and
/// `ws` at least `m + 1`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn fold_points_avx2(powers: &[f64], wc: &[f64], ws: &[f64], xr: &mut [f64], xi: &mut [f64]) -> usize {
    use core::arch::x86_64::{_mm256_add_pd, _mm256_loadu_pd, _mm256_mul_pd, _mm256_permute4x64_pd, _mm256_set1_pd, _mm256_storeu_pd, _mm256_sub_pd};
    let m = xr.len();
    debug_assert!(xi.len() == m && powers.len() > m && wc.len() > m && ws.len() > m);
    let half = _mm256_set1_pd(0.5);
    let (pr, pi) = (xr.as_mut_ptr(), xi.as_mut_ptr());
    let mut k = 1;
    while k + 4 <= m / 2 {
        let l = m - k - 3;
        // SAFETY: k + 4 <= m / 2 and l + 4 = m - k + 1 <= m, so both runs of
        // four are within xr and xi, of m values, and within powers, wc and
        // ws, of at least m + 1.
        unsafe {
            let pk = _mm256_loadu_pd(powers.as_ptr().add(k));
            let pl = _mm256_permute4x64_pd::<0x1B>(_mm256_loadu_pd(powers.as_ptr().add(l)));
            let (ck, sk) = (_mm256_loadu_pd(wc.as_ptr().add(k)), _mm256_loadu_pd(ws.as_ptr().add(k)));
            let cl = _mm256_permute4x64_pd::<0x1B>(_mm256_loadu_pd(wc.as_ptr().add(l)));
            let sl = _mm256_permute4x64_pd::<0x1B>(_mm256_loadu_pd(ws.as_ptr().add(l)));
            let (sum, diff) = (_mm256_mul_pd(half, _mm256_add_pd(pk, pl)), _mm256_mul_pd(half, _mm256_sub_pd(pk, pl)));
            _mm256_storeu_pd(pr.add(k), _mm256_sub_pd(sum, _mm256_mul_pd(diff, sk)));
            _mm256_storeu_pd(pi.add(k), _mm256_mul_pd(diff, ck));
            let (sum, diff) = (_mm256_mul_pd(half, _mm256_add_pd(pl, pk)), _mm256_mul_pd(half, _mm256_sub_pd(pl, pk)));
            _mm256_storeu_pd(pr.add(l), _mm256_permute4x64_pd::<0x1B>(_mm256_sub_pd(sum, _mm256_mul_pd(diff, sl))));
            _mm256_storeu_pd(pi.add(l), _mm256_permute4x64_pd::<0x1B>(_mm256_mul_pd(diff, cl)));
        }
        k += 4;
    }
    k
}

/// [`fold_points_scalar`] two bins and their mirrors at a time, as
/// [`fold_points_avx512`] eight.
///
/// # Safety
///
/// sse2 must be present; `xr` and `xi` hold `m` values, and `powers`, `wc` and
/// `ws` at least `m + 1`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn fold_points_sse2(powers: &[f64], wc: &[f64], ws: &[f64], xr: &mut [f64], xi: &mut [f64]) -> usize {
    use core::arch::x86_64::{_mm_add_pd, _mm_loadu_pd, _mm_mul_pd, _mm_set1_pd, _mm_shuffle_pd, _mm_storeu_pd, _mm_sub_pd};
    let m = xr.len();
    debug_assert!(xi.len() == m && powers.len() > m && wc.len() > m && ws.len() > m);
    let half = _mm_set1_pd(0.5);
    let (pr, pi) = (xr.as_mut_ptr(), xi.as_mut_ptr());
    let mut k = 1;
    while k + 2 <= m / 2 {
        let l = m - k - 1;
        // SAFETY: k + 2 <= m / 2 and l + 2 = m - k + 1 <= m, so both runs of
        // two are within xr and xi, of m values, and within powers, wc and
        // ws, of at least m + 1.
        unsafe {
            let pk = _mm_loadu_pd(powers.as_ptr().add(k));
            let held = _mm_loadu_pd(powers.as_ptr().add(l));
            let pl = _mm_shuffle_pd::<1>(held, held);
            let (ck, sk) = (_mm_loadu_pd(wc.as_ptr().add(k)), _mm_loadu_pd(ws.as_ptr().add(k)));
            let (lc, ls) = (_mm_loadu_pd(wc.as_ptr().add(l)), _mm_loadu_pd(ws.as_ptr().add(l)));
            let (cl, sl) = (_mm_shuffle_pd::<1>(lc, lc), _mm_shuffle_pd::<1>(ls, ls));
            let (sum, diff) = (_mm_mul_pd(half, _mm_add_pd(pk, pl)), _mm_mul_pd(half, _mm_sub_pd(pk, pl)));
            _mm_storeu_pd(pr.add(k), _mm_sub_pd(sum, _mm_mul_pd(diff, sk)));
            _mm_storeu_pd(pi.add(k), _mm_mul_pd(diff, ck));
            let (sum, diff) = (_mm_mul_pd(half, _mm_add_pd(pl, pk)), _mm_mul_pd(half, _mm_sub_pd(pl, pk)));
            let (lr, li) = (_mm_sub_pd(sum, _mm_mul_pd(diff, sl)), _mm_mul_pd(diff, cl));
            _mm_storeu_pd(pr.add(l), _mm_shuffle_pd::<1>(lr, lr));
            _mm_storeu_pd(pi.add(l), _mm_shuffle_pd::<1>(li, li));
        }
        k += 2;
    }
    k
}

/// The circular autocorrelation of `2 * m` real values packed two a point,
/// in place, scaled as an inverse transform scales: on entry `re[j]` and
/// `im[j]` hold values `2j` and `2j + 1`, on return the sums of products at
/// lags `2j` and `2j + 1`.
///
/// It takes a transform of `m` points each way where the real values' own
/// transform takes `2 * m`: the forward transform is split into the real
/// values' spectrum, squared to its power, and the power, real and even, is
/// folded back for the inverse, two mirrored bins at a time. Every rung gives
/// the same bits, as the transforms do and the split is scalar.
///
/// # Panics
///
/// Where `re` holds under two values or not a power of two of them, or `im`
/// holds fewer than `re`.
#[cfg(test)]
pub(crate) fn packed_autocorrelation(re: &mut [f64], im: &mut [f64]) {
    let m = re.len();
    let im = &mut im[..m];
    assert!(m >= 2 && m.is_power_of_two(), "a packed autocorrelation of {m} points, which is not a power of two from two");
    transform(re, im, false);
    let (wc, ws) = split_factors(2 * m);
    // Bin 0 is its own mirror: from Z_0 = a + ib the spectrum takes a + b at
    // bin 0 and a - b at bin m.
    let (a, b) = (re[0], im[0]);
    let (p0, pm) = ((a + b) * (a + b), (a - b) * (a - b));
    re[0] = 0.5 * (p0 + pm);
    im[0] = 0.5 * (p0 - pm);
    for k in 1..=m / 2 {
        let l = m - k;
        let (zk, zl) = ((re[k], im[k]), (re[l], im[l]));
        let (wk, wl) = ((wc[k], ws[k]), (wc[l], ws[l]));
        let (pk, pl) = (power(zk, zl, wk), power(zl, zk, wl));
        (re[k], im[k]) = fold(pk, pl, wk);
        (re[l], im[l]) = fold(pl, pk, wl);
    }
    transform(re, im, true);
}

/// The power of the real values' spectrum at bin `k`, from the packed
/// transform's bin `k` and its mirror: Y = E + W O, where E is half of
/// Z_k + conj(Z_mirror), O half of (Z_k - conj(Z_mirror)) over i, and W the
/// factor's cosine less i times its sine.
fn power((zr, zi): (f64, f64), (mr, mi): (f64, f64), (c, s): (f64, f64)) -> f64 {
    let (er, ei) = (0.5 * (zr + mr), 0.5 * (zi - mi));
    let (or, oi) = (0.5 * (zi + mi), 0.5 * (mr - zr));
    let (yr, yi) = (er + (c * or + s * oi), ei + (c * oi - s * or));
    yr * yr + yi * yi
}

/// The packed point an inverse transform reads for bin `k`, from the real
/// even spectrum's power at `k` and at its mirror: half their sum, less the
/// sine times half their difference, plus i times the cosine times it.
fn fold(pk: f64, pm: f64, (c, s): (f64, f64)) -> (f64, f64) {
    let (sum, diff) = (0.5 * (pk + pm), 0.5 * (pk - pm));
    (sum - diff * s, diff * c)
}

/// The point of a base each place of a run of eight takes under the bit
/// reversal: place `t` holds point `base + REV3[t] * m / 8`.
const REV3: [usize; 8] = [0, 4, 2, 6, 1, 5, 3, 7];

/// The bit reversal and the first three stages of the forward transform of
/// `m` points, eight or more, in one pass: `xr` and `xi` hold the points in
/// their own order, and on return `re` and `im` hold the values [`permute`]
/// and the plan's first three stages give. After the reversal the run of
/// eight at `rev[b]` holds the points `b + REV3[t] * m / 8`, for each base `b`
/// below `m / 8`, and the three stages combine a run's eight with no others,
/// so a base's points are read at a stride of `m / 8`, run through the stages
/// in registers, and written to their run together. A lane does each
/// butterfly's operations in the scalar order with no fused multiply-add, so
/// every rung gives the scalar form's bits.
///
/// # Panics
///
/// Where the plan is of under eight points, or `xr`, `xi`, `re` or `im` does
/// not hold the plan's `m` values.
fn first_stages(plan: &Plan, xr: &[f64], xi: &[f64], re: &mut [f64], im: &mut [f64]) {
    let m = plan.rev.len();
    assert!(
        m >= 8 && xr.len() == m && xi.len() == m && re.len() == m && im.len() == m,
        "the first stages of a plan of {m} points given {}, {}, {} and {} values",
        xr.len(),
        xi.len(),
        re.len(),
        im.len()
    );
    // SAFETY on each arm: the tier is resolved once per process from the
    // CPU's own feature report, lowered by any cap, and a rung implies every
    // rung below it, so reaching an arm is the guarantee that the features
    // its body was compiled for are present; the lengths each body asks are
    // asserted just above, and a plan is of a power of two.
    #[cfg(target_arch = "x86_64")]
    let from = match crate::isa::tier() {
        crate::isa::Tier::V4 => unsafe { first_stages_avx512(plan, xr, xi, re, im) },
        crate::isa::Tier::V3 => unsafe { first_stages_avx(plan, xr, xi, re, im) },
        crate::isa::Tier::V2 | crate::isa::Tier::V1 => unsafe { first_stages_sse2(plan, xr, xi, re, im) },
        crate::isa::Tier::Neon | crate::isa::Tier::Scalar => 0,
    };
    #[cfg(not(target_arch = "x86_64"))]
    let from = 0;
    first_stages_scalar(plan, xr, xi, re, im, from);
}

/// [`first_stages`] a base at a time from base `from`.
fn first_stages_scalar(plan: &Plan, xr: &[f64], xi: &[f64], re: &mut [f64], im: &mut [f64], from: usize) {
    let eighth = xr.len() / 8;
    for b in from..eighth {
        let (mut r, mut i) = ([0.0f64; 8], [0.0f64; 8]);
        for (t, &place) in REV3.iter().enumerate() {
            r[t] = xr[b + place * eighth];
            i[t] = xi[b + place * eighth];
        }
        for (s, (wr, wi)) in plan.stages.iter().enumerate().take(3) {
            let half = 1usize << s;
            for start in (0..8).step_by(2 * half) {
                for k in 0..half {
                    let (tr, ti) = (wr[k], wi[k]);
                    let (a, x) = (start + k, start + k + half);
                    let (vr, vi) = (r[x] * tr - i[x] * ti, r[x] * ti + i[x] * tr);
                    let (ur, ui) = (r[a], i[a]);
                    (r[a], i[a]) = (ur + vr, ui + vi);
                    (r[x], i[x]) = (ur - vr, ui - vi);
                }
            }
        }
        let at = plan.rev[b] as usize;
        re[at..at + 8].copy_from_slice(&r);
        im[at..at + 8].copy_from_slice(&i);
    }
}

/// One butterfly of the first three stages over places `$a` and `$x` of `$r`
/// and `$i` in registers, by twiddle `$t` of `$w`: a lane does its operations
/// in the scalar order.
#[cfg(target_arch = "x86_64")]
macro_rules! butterfly {
    ($r:ident, $i:ident, $w:ident, $add:ident, $sub:ident, $mul:ident, $a:literal, $x:literal, $t:literal) => {{
        let (tr, ti) = $w[$t];
        let vr = $sub($mul($r[$x], tr), $mul($i[$x], ti));
        let vi = $add($mul($r[$x], ti), $mul($i[$x], tr));
        let (ur, ui) = ($r[$a], $i[$a]);
        ($r[$a], $i[$a]) = ($add(ur, vr), $add(ui, vi));
        ($r[$x], $i[$x]) = ($sub(ur, vr), $sub(ui, vi));
    }};
}

/// The twelve butterflies of the first three stages over the eight places of
/// `$r` and `$i` in registers, by the seven twiddles `$w`, written out so the
/// places stay in registers: stage one's four, stage two's four by its two
/// twiddles, and stage three's four by its four.
#[cfg(target_arch = "x86_64")]
macro_rules! first_three_stages {
    ($r:ident, $i:ident, $w:ident, $add:ident, $sub:ident, $mul:ident) => {
        butterfly!($r, $i, $w, $add, $sub, $mul, 0, 1, 0);
        butterfly!($r, $i, $w, $add, $sub, $mul, 2, 3, 0);
        butterfly!($r, $i, $w, $add, $sub, $mul, 4, 5, 0);
        butterfly!($r, $i, $w, $add, $sub, $mul, 6, 7, 0);
        butterfly!($r, $i, $w, $add, $sub, $mul, 0, 2, 1);
        butterfly!($r, $i, $w, $add, $sub, $mul, 1, 3, 2);
        butterfly!($r, $i, $w, $add, $sub, $mul, 4, 6, 1);
        butterfly!($r, $i, $w, $add, $sub, $mul, 5, 7, 2);
        butterfly!($r, $i, $w, $add, $sub, $mul, 0, 4, 3);
        butterfly!($r, $i, $w, $add, $sub, $mul, 1, 5, 4);
        butterfly!($r, $i, $w, $add, $sub, $mul, 2, 6, 5);
        butterfly!($r, $i, $w, $add, $sub, $mul, 3, 7, 6);
    };
}

/// The seven twiddles of the first three stages, each broadcast by `$set1`:
/// stage one's, stage two's two and stage three's four.
#[cfg(target_arch = "x86_64")]
macro_rules! seven_twiddles {
    ($plan:ident, $set1:ident) => {{
        let st = &$plan.stages;
        [
            ($set1(st[0].0[0]), $set1(st[0].1[0])),
            ($set1(st[1].0[0]), $set1(st[1].1[0])),
            ($set1(st[1].0[1]), $set1(st[1].1[1])),
            ($set1(st[2].0[0]), $set1(st[2].1[0])),
            ($set1(st[2].0[1]), $set1(st[2].1[1])),
            ($set1(st[2].0[2]), $set1(st[2].1[2])),
            ($set1(st[2].0[3]), $set1(st[2].1[3])),
        ]
    }};
}

/// The eight places of base `$b` read by `$load` from `$p`, in [`REV3`]'s
/// order, written out so the places stay in registers. Used inside `unsafe`,
/// where a whole vector from each place's point is within the array.
#[cfg(target_arch = "x86_64")]
macro_rules! load_places {
    ($load:ident, $p:expr, $b:ident, $eighth:ident) => {
        [
            $load($p.add($b)),
            $load($p.add($b + 4 * $eighth)),
            $load($p.add($b + 2 * $eighth)),
            $load($p.add($b + 6 * $eighth)),
            $load($p.add($b + $eighth)),
            $load($p.add($b + 5 * $eighth)),
            $load($p.add($b + 3 * $eighth)),
            $load($p.add($b + 7 * $eighth)),
        ]
    };
}

/// [`first_stages`] eight bases at a time, a base a lane: `r[t]` holds place
/// `t` of the eight bases' runs, and an eight-by-eight transpose turns the
/// places into each base's run for the stores. Returns the bases done, every
/// one where `m / 8` is eight or more and none otherwise.
///
/// # Safety
///
/// avx512f must be present; `xr`, `xi`, `re` and `im` hold `m` values, a
/// power of two of at least eight, and `plan` is the forward plan of `m`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn first_stages_avx512(plan: &Plan, xr: &[f64], xi: &[f64], re: &mut [f64], im: &mut [f64]) -> usize {
    use core::arch::x86_64::{_mm512_add_pd, _mm512_loadu_pd, _mm512_mul_pd, _mm512_set1_pd, _mm512_storeu_pd, _mm512_sub_pd};
    let eighth = xr.len() / 8;
    if eighth < 8 {
        return 0;
    }
    let w = seven_twiddles!(plan, _mm512_set1_pd);
    let (pr, pi) = (re.as_mut_ptr(), im.as_mut_ptr());
    let mut b = 0;
    while b < eighth {
        // SAFETY: b + 8 <= m / 8 and a place is at most 7, so the eight points
        // from b + place * m / 8 are within xr and xi.
        let (mut r, mut i) = unsafe { (load_places!(_mm512_loadu_pd, xr.as_ptr(), b, eighth), load_places!(_mm512_loadu_pd, xi.as_ptr(), b, eighth)) };
        first_three_stages!(r, i, w, _mm512_add_pd, _mm512_sub_pd, _mm512_mul_pd);
        let (runs_r, runs_i) = (transpose_avx512(r), transpose_avx512(i));
        for (j, (run_r, run_i)) in runs_r.into_iter().zip(runs_i).enumerate() {
            let at = plan.rev[b + j] as usize;
            // SAFETY: rev[b + j] is eight times the reversal of a base below
            // m / 8, so its run of eight is within re and im.
            unsafe {
                _mm512_storeu_pd(pr.add(at), run_r);
                _mm512_storeu_pd(pi.add(at), run_i);
            }
        }
        b += 8;
    }
    eighth
}

/// The eight-by-eight transpose: lane `j` of row `t` to lane `t` of row `j`.
#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "avx512f")]
fn transpose_avx512(rows: [core::arch::x86_64::__m512d; 8]) -> [core::arch::x86_64::__m512d; 8] {
    use core::arch::x86_64::{_mm512_shuffle_f64x2, _mm512_unpackhi_pd, _mm512_unpacklo_pd};
    let [r0, r1, r2, r3, r4, r5, r6, r7] = rows;
    let (t0, t1) = (_mm512_unpacklo_pd(r0, r1), _mm512_unpackhi_pd(r0, r1));
    let (t2, t3) = (_mm512_unpacklo_pd(r2, r3), _mm512_unpackhi_pd(r2, r3));
    let (t4, t5) = (_mm512_unpacklo_pd(r4, r5), _mm512_unpackhi_pd(r4, r5));
    let (t6, t7) = (_mm512_unpacklo_pd(r6, r7), _mm512_unpackhi_pd(r6, r7));
    let (u0, u1) = (_mm512_shuffle_f64x2::<0x88>(t0, t2), _mm512_shuffle_f64x2::<0xDD>(t0, t2));
    let (u2, u3) = (_mm512_shuffle_f64x2::<0x88>(t1, t3), _mm512_shuffle_f64x2::<0xDD>(t1, t3));
    let (u4, u5) = (_mm512_shuffle_f64x2::<0x88>(t4, t6), _mm512_shuffle_f64x2::<0xDD>(t4, t6));
    let (u6, u7) = (_mm512_shuffle_f64x2::<0x88>(t5, t7), _mm512_shuffle_f64x2::<0xDD>(t5, t7));
    [
        _mm512_shuffle_f64x2::<0x88>(u0, u4),
        _mm512_shuffle_f64x2::<0x88>(u2, u6),
        _mm512_shuffle_f64x2::<0x88>(u1, u5),
        _mm512_shuffle_f64x2::<0x88>(u3, u7),
        _mm512_shuffle_f64x2::<0xDD>(u0, u4),
        _mm512_shuffle_f64x2::<0xDD>(u2, u6),
        _mm512_shuffle_f64x2::<0xDD>(u1, u5),
        _mm512_shuffle_f64x2::<0xDD>(u3, u7),
    ]
}

/// [`first_stages`] four bases at a time, as [`first_stages_avx512`] eight:
/// two four-by-four transposes turn the places into each base's run. Returns
/// the bases done, every one where `m / 8` is four or more and none otherwise.
///
/// # Safety
///
/// avx must be present; `xr`, `xi`, `re` and `im` hold `m` values, a power of
/// two of at least eight, and `plan` is the forward plan of `m`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx")]
unsafe fn first_stages_avx(plan: &Plan, xr: &[f64], xi: &[f64], re: &mut [f64], im: &mut [f64]) -> usize {
    use core::arch::x86_64::{_mm256_add_pd, _mm256_loadu_pd, _mm256_mul_pd, _mm256_set1_pd, _mm256_storeu_pd, _mm256_sub_pd};
    let eighth = xr.len() / 8;
    if eighth < 4 {
        return 0;
    }
    let w = seven_twiddles!(plan, _mm256_set1_pd);
    let (pr, pi) = (re.as_mut_ptr(), im.as_mut_ptr());
    let mut b = 0;
    while b < eighth {
        // SAFETY: b + 4 <= m / 8 and a place is at most 7, so the four points
        // from b + place * m / 8 are within xr and xi.
        let (mut r, mut i) = unsafe { (load_places!(_mm256_loadu_pd, xr.as_ptr(), b, eighth), load_places!(_mm256_loadu_pd, xi.as_ptr(), b, eighth)) };
        first_three_stages!(r, i, w, _mm256_add_pd, _mm256_sub_pd, _mm256_mul_pd);
        let (low_r, high_r) = (transpose_avx([r[0], r[1], r[2], r[3]]), transpose_avx([r[4], r[5], r[6], r[7]]));
        let (low_i, high_i) = (transpose_avx([i[0], i[1], i[2], i[3]]), transpose_avx([i[4], i[5], i[6], i[7]]));
        for j in 0..4 {
            let at = plan.rev[b + j] as usize;
            // SAFETY: rev[b + j] is eight times the reversal of a base below
            // m / 8, so its run of eight is within re and im.
            unsafe {
                _mm256_storeu_pd(pr.add(at), low_r[j]);
                _mm256_storeu_pd(pr.add(at + 4), high_r[j]);
                _mm256_storeu_pd(pi.add(at), low_i[j]);
                _mm256_storeu_pd(pi.add(at + 4), high_i[j]);
            }
        }
        b += 4;
    }
    eighth
}

/// The four-by-four transpose: lane `j` of row `t` to lane `t` of row `j`.
#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "avx")]
fn transpose_avx(rows: [core::arch::x86_64::__m256d; 4]) -> [core::arch::x86_64::__m256d; 4] {
    use core::arch::x86_64::{_mm256_permute2f128_pd, _mm256_unpackhi_pd, _mm256_unpacklo_pd};
    let [r0, r1, r2, r3] = rows;
    let (t0, t1) = (_mm256_unpacklo_pd(r0, r1), _mm256_unpackhi_pd(r0, r1));
    let (t2, t3) = (_mm256_unpacklo_pd(r2, r3), _mm256_unpackhi_pd(r2, r3));
    [
        _mm256_permute2f128_pd::<0x20>(t0, t2),
        _mm256_permute2f128_pd::<0x20>(t1, t3),
        _mm256_permute2f128_pd::<0x31>(t0, t2),
        _mm256_permute2f128_pd::<0x31>(t1, t3),
    ]
}

/// [`first_stages`] two bases at a time, as [`first_stages_avx512`] eight: each
/// two places' low lanes are the first base's and their high lanes the
/// second's. Returns the bases done, every one where `m / 8` is two or more
/// and none otherwise.
///
/// # Safety
///
/// sse2 must be present; `xr`, `xi`, `re` and `im` hold `m` values, a power
/// of two of at least eight, and `plan` is the forward plan of `m`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn first_stages_sse2(plan: &Plan, xr: &[f64], xi: &[f64], re: &mut [f64], im: &mut [f64]) -> usize {
    use core::arch::x86_64::{_mm_add_pd, _mm_loadu_pd, _mm_mul_pd, _mm_set1_pd, _mm_storeu_pd, _mm_sub_pd, _mm_unpackhi_pd, _mm_unpacklo_pd};
    let eighth = xr.len() / 8;
    if eighth < 2 {
        return 0;
    }
    let w = seven_twiddles!(plan, _mm_set1_pd);
    let (pr, pi) = (re.as_mut_ptr(), im.as_mut_ptr());
    let mut b = 0;
    while b < eighth {
        // SAFETY: b + 2 <= m / 8 and a place is at most 7, so the two points
        // from b + place * m / 8 are within xr and xi.
        let (mut r, mut i) = unsafe { (load_places!(_mm_loadu_pd, xr.as_ptr(), b, eighth), load_places!(_mm_loadu_pd, xi.as_ptr(), b, eighth)) };
        first_three_stages!(r, i, w, _mm_add_pd, _mm_sub_pd, _mm_mul_pd);
        let (first, second) = (plan.rev[b] as usize, plan.rev[b + 1] as usize);
        for t in (0..8).step_by(2) {
            // SAFETY: rev[b] and rev[b + 1] are each eight times the reversal
            // of a base below m / 8, so their runs of eight are within re and
            // im, and t + 2 <= 8.
            unsafe {
                _mm_storeu_pd(pr.add(first + t), _mm_unpacklo_pd(r[t], r[t + 1]));
                _mm_storeu_pd(pr.add(second + t), _mm_unpackhi_pd(r[t], r[t + 1]));
                _mm_storeu_pd(pi.add(first + t), _mm_unpacklo_pd(i[t], i[t + 1]));
                _mm_storeu_pd(pi.add(second + t), _mm_unpackhi_pd(i[t], i[t + 1]));
            }
        }
        b += 2;
    }
    eighth
}

fn permute(plan: &Plan, re: &mut [f64], im: &mut [f64]) {
    for &(i, j) in &plan.swaps {
        re.swap(i as usize, j as usize);
        im.swap(i as usize, j as usize);
    }
}

fn scale(re: &mut [f64], im: &mut [f64]) {
    let scale = 1.0 / re.len() as f64;
    for (x, y) in re.iter_mut().zip(im.iter_mut()) {
        *x *= scale;
        *y *= scale;
    }
}

/// The plan's stages from stage `from` on, on the widest vectors the rung
/// allows, for the transform's first `needed` values: the rest may be left
/// short of the transform's.
///
/// # Panics
///
/// Where `re` or `im` does not hold the plan's `n` values.
fn butterflies(plan: &Plan, re: &mut [f64], im: &mut [f64], from: usize, needed: usize) {
    let n = plan.rev.len();
    assert!(re.len() == n && im.len() == n, "the stages of a plan of {n} values given {} and {}", re.len(), im.len());
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: the tier is resolved once per process from the
        // CPU's own feature report, lowered by any cap, and a rung implies
        // every rung below it, so reaching an arm is the guarantee that the
        // features its body was compiled for are present. The arrays hold the
        // plan's power of two of values, asserted just above, which every
        // stage's run divides; a stage's twiddles and its count of
        // butterflies are the plan's own.
        match crate::isa::tier() {
            crate::isa::Tier::V4 => return unsafe { butterflies_avx512(plan, re, im, from, needed) },
            crate::isa::Tier::V3 => return unsafe { butterflies_avx(plan, re, im, from, needed) },
            crate::isa::Tier::V2 | crate::isa::Tier::V1 => return unsafe { butterflies_sse2(plan, re, im, from, needed) },
            crate::isa::Tier::Neon | crate::isa::Tier::Scalar => {}
        }
    }
    butterflies_scalar(plan, re, im, from, needed);
}

fn butterflies_scalar(plan: &Plan, re: &mut [f64], im: &mut [f64], from: usize, needed: usize) {
    for (s, (wr, wi)) in plan.stages.iter().enumerate().skip(from) {
        stage_scalar(re, im, 1 << s, plan.butterflies(s, needed), wr, wi);
    }
}

/// One stage's butterflies over the whole array: each run of `2 * half`
/// values combines its halves with the stage's twiddles, the first `count` of
/// each run's `half` butterflies.
fn stage_scalar(re: &mut [f64], im: &mut [f64], half: usize, count: usize, wr: &[f64], wi: &[f64]) {
    for start in (0..re.len()).step_by(2 * half) {
        for k in 0..count {
            let (tr, ti) = (wr[k], wi[k]);
            let (ur, ui) = (re[start + k], im[start + k]);
            let (xr, xi) = (re[start + k + half], im[start + k + half]);
            let (vr, vi) = (xr * tr - xi * ti, xr * ti + xi * tr);
            re[start + k] = ur + vr;
            im[start + k] = ui + vi;
            re[start + k + half] = ur - vr;
            im[start + k + half] = ui - vi;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn butterflies_sse2(plan: &Plan, re: &mut [f64], im: &mut [f64], from: usize, needed: usize) {
    for (s, (wr, wi)) in plan.stages.iter().enumerate().skip(from) {
        let (half, count) = (1 << s, plan.butterflies(s, needed));
        if half >= 2 {
            // SAFETY: sse2 is present, as this body requires; half is a power
            // of two of at least two, so a multiple of two, count is at most
            // half, the stage holds half twiddles, and the arrays hold whole
            // runs of 2 * half.
            unsafe { stage_sse2(re, im, half, count, wr, wi) };
        } else {
            stage_scalar(re, im, half, count, wr, wi);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx")]
unsafe fn butterflies_avx(plan: &Plan, re: &mut [f64], im: &mut [f64], from: usize, needed: usize) {
    for (s, (wr, wi)) in plan.stages.iter().enumerate().skip(from) {
        let (half, count) = (1 << s, plan.butterflies(s, needed));
        // SAFETY on each call: avx, and with it sse2, is present, as this
        // body requires; half is a power of two at least the call's lane
        // count, so a multiple of it, count is at most half, the stage holds
        // half twiddles, and the arrays hold whole runs of 2 * half.
        if half >= 4 {
            unsafe { stage_avx(re, im, half, count, wr, wi) };
        } else if half >= 2 {
            unsafe { stage_sse2(re, im, half, count, wr, wi) };
        } else {
            stage_scalar(re, im, half, count, wr, wi);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn butterflies_avx512(plan: &Plan, re: &mut [f64], im: &mut [f64], from: usize, needed: usize) {
    for (s, (wr, wi)) in plan.stages.iter().enumerate().skip(from) {
        let (half, count) = (1 << s, plan.butterflies(s, needed));
        // SAFETY on each call: avx512f, and with it avx and sse2, is present,
        // as this body requires; half is a power of two at least the call's
        // lane count, so a multiple of it, count is at most half, the stage
        // holds half twiddles, and the arrays hold whole runs of 2 * half.
        if half >= 8 {
            unsafe { stage_avx512(re, im, half, count, wr, wi) };
        } else if half >= 4 {
            unsafe { stage_avx(re, im, half, count, wr, wi) };
        } else if half >= 2 {
            unsafe { stage_sse2(re, im, half, count, wr, wi) };
        } else {
            stage_scalar(re, im, half, count, wr, wi);
        }
    }
}

/// [`stage_scalar`] two butterflies at a time, each lane its operations in
/// its order, as many as cover the first `count` of each run's butterflies.
///
/// # Safety
///
/// sse2 must be present; `half` is a multiple of two, `count` at most `half`,
/// `wr` and `wi` hold at least `half` values, and `re` and `im` hold the same
/// whole number of runs `2 * half` long.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn stage_sse2(re: &mut [f64], im: &mut [f64], half: usize, count: usize, wr: &[f64], wi: &[f64]) {
    use core::arch::x86_64::{_mm_add_pd, _mm_loadu_pd, _mm_mul_pd, _mm_storeu_pd, _mm_sub_pd};
    debug_assert!(half.is_multiple_of(2) && count <= half && wr.len() >= half && wi.len() >= half && re.len() == im.len() && re.len().is_multiple_of(2 * half));
    let n = re.len();
    let (pr, pi) = (re.as_mut_ptr(), im.as_mut_ptr());
    let mut start = 0;
    while start < n {
        let mut k = 0;
        while k < count {
            let (a, b) = (start + k, start + k + half);
            // SAFETY: a + 2 <= b + 2 <= start + 2 * half <= n, the length of
            // re and im, and k + 2 <= half, within wr and wi.
            unsafe {
                let tr = _mm_loadu_pd(wr.as_ptr().add(k));
                let ti = _mm_loadu_pd(wi.as_ptr().add(k));
                let ur = _mm_loadu_pd(pr.add(a));
                let ui = _mm_loadu_pd(pi.add(a));
                let xr = _mm_loadu_pd(pr.add(b));
                let xi = _mm_loadu_pd(pi.add(b));
                let vr = _mm_sub_pd(_mm_mul_pd(xr, tr), _mm_mul_pd(xi, ti));
                let vi = _mm_add_pd(_mm_mul_pd(xr, ti), _mm_mul_pd(xi, tr));
                _mm_storeu_pd(pr.add(a), _mm_add_pd(ur, vr));
                _mm_storeu_pd(pi.add(a), _mm_add_pd(ui, vi));
                _mm_storeu_pd(pr.add(b), _mm_sub_pd(ur, vr));
                _mm_storeu_pd(pi.add(b), _mm_sub_pd(ui, vi));
            }
            k += 2;
        }
        start += 2 * half;
    }
}

/// [`stage_scalar`] four butterflies at a time, each lane its operations in
/// its order, as many as cover the first `count` of each run's butterflies.
///
/// # Safety
///
/// avx must be present; `half` is a multiple of four, `count` at most `half`,
/// `wr` and `wi` hold at least `half` values, and `re` and `im` hold the same
/// whole number of runs `2 * half` long.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx")]
unsafe fn stage_avx(re: &mut [f64], im: &mut [f64], half: usize, count: usize, wr: &[f64], wi: &[f64]) {
    use core::arch::x86_64::{_mm256_add_pd, _mm256_loadu_pd, _mm256_mul_pd, _mm256_storeu_pd, _mm256_sub_pd};
    debug_assert!(half.is_multiple_of(4) && count <= half && wr.len() >= half && wi.len() >= half && re.len() == im.len() && re.len().is_multiple_of(2 * half));
    let n = re.len();
    let (pr, pi) = (re.as_mut_ptr(), im.as_mut_ptr());
    let mut start = 0;
    while start < n {
        let mut k = 0;
        while k < count {
            let (a, b) = (start + k, start + k + half);
            // SAFETY: a + 4 <= b + 4 <= start + 2 * half <= n, the length of
            // re and im, and k + 4 <= half, within wr and wi.
            unsafe {
                let tr = _mm256_loadu_pd(wr.as_ptr().add(k));
                let ti = _mm256_loadu_pd(wi.as_ptr().add(k));
                let ur = _mm256_loadu_pd(pr.add(a));
                let ui = _mm256_loadu_pd(pi.add(a));
                let xr = _mm256_loadu_pd(pr.add(b));
                let xi = _mm256_loadu_pd(pi.add(b));
                let vr = _mm256_sub_pd(_mm256_mul_pd(xr, tr), _mm256_mul_pd(xi, ti));
                let vi = _mm256_add_pd(_mm256_mul_pd(xr, ti), _mm256_mul_pd(xi, tr));
                _mm256_storeu_pd(pr.add(a), _mm256_add_pd(ur, vr));
                _mm256_storeu_pd(pi.add(a), _mm256_add_pd(ui, vi));
                _mm256_storeu_pd(pr.add(b), _mm256_sub_pd(ur, vr));
                _mm256_storeu_pd(pi.add(b), _mm256_sub_pd(ui, vi));
            }
            k += 4;
        }
        start += 2 * half;
    }
}

/// [`stage_scalar`] eight butterflies at a time, each lane its operations
/// in its order, as many as cover the first `count` of each run's butterflies.
///
/// # Safety
///
/// avx512f must be present; `half` is a multiple of eight, `count` at most
/// `half`, `wr` and `wi` hold at least `half` values, and `re` and `im` hold
/// the same whole number of runs `2 * half` long.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn stage_avx512(re: &mut [f64], im: &mut [f64], half: usize, count: usize, wr: &[f64], wi: &[f64]) {
    use core::arch::x86_64::{_mm512_add_pd, _mm512_loadu_pd, _mm512_mul_pd, _mm512_storeu_pd, _mm512_sub_pd};
    debug_assert!(half.is_multiple_of(8) && count <= half && wr.len() >= half && wi.len() >= half && re.len() == im.len() && re.len().is_multiple_of(2 * half));
    let n = re.len();
    let (pr, pi) = (re.as_mut_ptr(), im.as_mut_ptr());
    let mut start = 0;
    while start < n {
        let mut k = 0;
        while k < count {
            let (a, b) = (start + k, start + k + half);
            // SAFETY: a + 8 <= b + 8 <= start + 2 * half <= n, the length of
            // re and im, and k + 8 <= half, within wr and wi.
            unsafe {
                let tr = _mm512_loadu_pd(wr.as_ptr().add(k));
                let ti = _mm512_loadu_pd(wi.as_ptr().add(k));
                let ur = _mm512_loadu_pd(pr.add(a));
                let ui = _mm512_loadu_pd(pi.add(a));
                let xr = _mm512_loadu_pd(pr.add(b));
                let xi = _mm512_loadu_pd(pi.add(b));
                let vr = _mm512_sub_pd(_mm512_mul_pd(xr, tr), _mm512_mul_pd(xi, ti));
                let vi = _mm512_add_pd(_mm512_mul_pd(xr, ti), _mm512_mul_pd(xi, tr));
                _mm512_storeu_pd(pr.add(a), _mm512_add_pd(ur, vr));
                _mm512_storeu_pd(pi.add(a), _mm512_add_pd(ui, vi));
                _mm512_storeu_pd(pr.add(b), _mm512_sub_pd(ur, vr));
                _mm512_storeu_pd(pi.add(b), _mm512_sub_pd(ui, vi));
            }
            k += 8;
        }
        start += 2 * half;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The transform as `measured::fft` computed it before it had a plan: the
    /// bit reversal and the twiddles worked out in place on every call.
    fn unplanned(re: &mut [f64], im: &mut [f64], inverse: bool) {
        let n = re.len();
        let mut j = 0;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j ^= bit;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let sign = if inverse { 1.0 } else { -1.0 };
        let twiddles: Vec<(f64, f64)> = (0..n / 2)
            .map(|k| {
                let angle = sign * 2.0 * PI * k as f64 / n as f64;
                (angle.cos(), angle.sin())
            })
            .collect();
        let mut len = 2;
        while len <= n {
            let step = n / len;
            let half = len / 2;
            for start in (0..n).step_by(len) {
                for k in 0..half {
                    let (wr, wi) = twiddles[k * step];
                    let (ur, ui) = (re[start + k], im[start + k]);
                    let (xr, xi) = (re[start + k + half], im[start + k + half]);
                    let (vr, vi) = (xr * wr - xi * wi, xr * wi + xi * wr);
                    re[start + k] = ur + vr;
                    im[start + k] = ui + vi;
                    re[start + k + half] = ur - vr;
                    im[start + k + half] = ui - vi;
                }
            }
            len <<= 1;
        }
        if inverse {
            let scale = 1.0 / n as f64;
            for (x, y) in re.iter_mut().zip(im.iter_mut()) {
                *x *= scale;
                *y *= scale;
            }
        }
    }

    /// Seeded values with a spread of magnitudes and signs, both halves.
    fn values(n: usize, seed: u64) -> (Vec<f64>, Vec<f64>) {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let mantissa = (x >> 11) as f64 / (1u64 << 53) as f64;
            let exponent = ((x >> 3) % 40) as i32 - 20;
            (mantissa - 0.5) * 2f64.powi(exponent)
        };
        let re = (0..n).map(|_| next()).collect();
        let im = (0..n).map(|_| next()).collect();
        (re, im)
    }

    fn same_bits(a: &[f64], b: &[f64]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
    }

    /// A transform in place over the real and imaginary halves, forward or
    /// inverse.
    type Transform<'a> = &'a dyn Fn(&mut [f64], &mut [f64], bool);

    /// A body over a copy, forward then inverse with a step between, as the
    /// autocorrelation runs it.
    fn run(body: Transform<'_>, re: &[f64], im: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let (mut r, mut i) = (re.to_vec(), im.to_vec());
        body(&mut r, &mut i, false);
        for (x, y) in r.iter_mut().zip(i.iter_mut()) {
            *x = *x * *x + *y * *y;
            *y = 0.0;
        }
        body(&mut r, &mut i, true);
        (r, i)
    }

    #[test]
    fn the_planned_scalar_transform_gives_the_unplanned_ones_bits() {
        for log in 0..=14 {
            let n = 1usize << log;
            for seed in 1..=3 {
                let (re, im) = values(n, seed);
                for inverse in [false, true] {
                    let (mut a_re, mut a_im) = (re.clone(), im.clone());
                    let (mut b_re, mut b_im) = (re.clone(), im.clone());
                    unplanned(&mut a_re, &mut a_im, inverse);
                    transform_scalar(&mut b_re, &mut b_im, inverse);
                    assert!(same_bits(&a_re, &b_re) && same_bits(&a_im, &b_im), "n {n} seed {seed} inverse {inverse}");
                }
            }
            let (re, im) = values(n, 7);
            let a = run(&unplanned, &re, &im);
            let b = run(&transform_scalar, &re, &im);
            assert!(same_bits(&a.0, &b.0) && same_bits(&a.1, &b.1), "n {n}, forward, power, inverse");
        }
    }

    #[test]
    fn every_rung_gives_the_scalar_transforms_bits() {
        let sizes: Vec<usize> = (1..=14).map(|log| 1usize << log).chain([1 << 17]).collect();
        for &n in &sizes {
            let (re, im) = values(n, n as u64);
            let want = run(&transform_scalar, &re, &im);
            let got = run(&transform, &re, &im);
            assert!(same_bits(&want.0, &got.0) && same_bits(&want.1, &got.1), "the dispatched transform at n {n}");
            #[cfg(target_arch = "x86_64")]
            {
                type Body = unsafe fn(&Plan, &mut [f64], &mut [f64], usize, usize);
                let mut bodies: Vec<(&str, Body)> = vec![("sse2", butterflies_sse2)];
                if std::is_x86_feature_detected!("avx") {
                    bodies.push(("avx", butterflies_avx));
                }
                if std::is_x86_feature_detected!("avx512f") {
                    bodies.push(("avx512f", butterflies_avx512));
                }
                for (name, body) in bodies {
                    let direct = |r: &mut [f64], i: &mut [f64], inverse: bool| {
                        let plan = Plan::of(r.len(), inverse);
                        permute(plan, r, i);
                        // SAFETY: the body's feature was detected on this host
                        // just above, or is sse2, which x86-64 guarantees.
                        unsafe { body(plan, r, i, 0, r.len()) };
                        if inverse {
                            scale(r, i);
                        }
                    };
                    let got = run(&direct, &re, &im);
                    assert!(same_bits(&want.0, &got.0) && same_bits(&want.1, &got.1), "the {name} body at n {n}");
                }
            }
        }
    }

    /// numpy 2.4.2's transform of the first sixteen digits of pi, by
    /// `python -c "import numpy as np; X = np.fft.fft(np.array([3,1,4,1,5,9,2,6,5,3,5,8,9,7,9,3], dtype=np.float64)); print(X.real, X.imag)"`,
    /// to rounding: numpy's algorithm is a different one, so the bits differ.
    #[test]
    fn the_transform_agrees_with_numpy() {
        let digits = [3.0, 1.0, 4.0, 1.0, 5.0, 9.0, 2.0, 6.0, 5.0, 3.0, 5.0, 8.0, 9.0, 7.0, 9.0, 3.0];
        let want_re = [
            80.0, -5.8209078667229575, -14.485281374238571, 0.15885794365684802, 2.0, -12.644139317895416,
            2.4852813742385713, 10.306189240961526, 4.0, 10.306189240961526, 2.4852813742385713, -12.644139317895418, 2.0,
            0.15885794365684625, -14.485281374238571, -5.820907866722956,
        ];
        let want_im = [
            0.0, 13.893568479683722, 10.485281374238571, -1.1804424448443553, -2.0, -4.4941509438291165, 6.485281374238571,
            -5.420140019301035, 0.0, 5.420140019301036, -6.485281374238571, 4.4941509438291165, 2.0, 1.1804424448443553,
            -10.485281374238571, -13.893568479683724,
        ];
        let (mut re, mut im) = (digits.to_vec(), vec![0.0; 16]);
        transform(&mut re, &mut im, false);
        for k in 0..16 {
            assert!((re[k] - want_re[k]).abs() < 1e-12 && (im[k] - want_im[k]).abs() < 1e-12, "bin {k}: {} {} against {} {}", re[k], im[k], want_re[k], want_im[k]);
        }
        transform(&mut re, &mut im, true);
        for (k, (&x, &d)) in re.iter().zip(&digits).enumerate() {
            assert!((x - d).abs() < 1e-12 && im[k].abs() < 1e-12, "value {k} back as {x}, {}", im[k]);
        }
    }

    /// The full complex path the packed one replaces: the values with a zero
    /// imaginary half, transformed, squared, and transformed back.
    fn full_autocorrelation(values: &[f64]) -> Vec<f64> {
        let (mut re, mut im) = (values.to_vec(), vec![0.0; values.len()]);
        transform(&mut re, &mut im, false);
        for (x, y) in re.iter_mut().zip(im.iter_mut()) {
            *x = *x * *x + *y * *y;
            *y = 0.0;
        }
        transform(&mut re, &mut im, true);
        re
    }

    /// [`packed_autocorrelation`] over real values, unpacked to a lag each.
    fn packed(values: &[f64]) -> Vec<f64> {
        let m = values.len() / 2;
        let mut re: Vec<f64> = (0..m).map(|j| values[2 * j]).collect();
        let mut im: Vec<f64> = (0..m).map(|j| values[2 * j + 1]).collect();
        packed_autocorrelation(&mut re, &mut im);
        (0..2 * m).map(|lag| if lag % 2 == 0 { re[lag / 2] } else { im[lag / 2] }).collect()
    }

    #[test]
    fn the_packed_autocorrelation_agrees_with_the_full_transform() {
        for log in 2..=16 {
            let n = 1usize << log;
            for seed in 1..=3u64 {
                // Values in the lower half and zeros above, as a block and
                // its padding are laid out.
                let (mut padded, _) = values(n / 2, seed);
                padded.resize(n, 0.0);
                let want = full_autocorrelation(&padded);
                let got = packed(&padded);
                let scale = want[0].abs();
                for lag in 0..n {
                    assert!(
                        (got[lag] - want[lag]).abs() <= 1e-11 * scale,
                        "n {n} seed {seed} lag {lag}: {} packed, {} full",
                        got[lag],
                        want[lag]
                    );
                }
            }
        }
    }

    /// numpy 2.4.2's direct sums of products of the first sixteen digits of
    /// pi, less their mean, with themselves at lags 0 to 15, by
    /// `python -c "import numpy as np; x = np.array([3,1,4,1,5,9,2,6,5,3,5,8,9,7,9,3], dtype=np.float64); y = x - x.mean(); print(np.correlate(y, y, mode='full')[15:])"`.
    #[test]
    fn the_packed_autocorrelation_agrees_with_numpys_direct_sums() {
        let digits = [3.0, 1.0, 4.0, 1.0, 5.0, 9.0, 2.0, 6.0, 5.0, 3.0, 5.0, 8.0, 9.0, 7.0, 9.0, 3.0];
        let want = [116.0, 21.0, 16.0, 18.0, -32.0, -10.0, 16.0, 14.0, -10.0, 7.0, -32.0, -40.0, -12.0, -18.0, 0.0, 4.0];
        let mean = digits.iter().sum::<f64>() / 16.0;
        let mut padded: Vec<f64> = digits.iter().map(|d| d - mean).collect();
        padded.resize(32, 0.0);
        let got = packed(&padded);
        for (lag, &w) in want.iter().enumerate() {
            assert!((got[lag] - w).abs() < 1e-9, "lag {lag}: {} against numpy's {w}", got[lag]);
        }
    }

    /// The bit reversal and the first three stages in one pass give what the
    /// permutation and the three stages give, bit for bit, on every rung's
    /// body, over seeded points at every size from 8 to 65,536.
    #[test]
    fn the_first_three_stages_in_one_pass_give_the_stages_bits() {
        for log in 3..=16 {
            let m = 1usize << log;
            let plan = Plan::of(m, false);
            for seed in 1..=3u64 {
                let (xr, xi) = values(m, seed);
                let (mut want_re, mut want_im) = (xr.clone(), xi.clone());
                permute(plan, &mut want_re, &mut want_im);
                for (s, (wr, wi)) in plan.stages.iter().enumerate().take(3) {
                    stage_scalar(&mut want_re, &mut want_im, 1 << s, 1 << s, wr, wi);
                }
                let (mut re, mut im) = (vec![0.0; m], vec![0.0; m]);
                first_stages_scalar(plan, &xr, &xi, &mut re, &mut im, 0);
                assert!(same_bits(&want_re, &re) && same_bits(&want_im, &im), "the scalar form, m {m} seed {seed}");
                let (mut re, mut im) = (vec![0.0; m], vec![0.0; m]);
                first_stages(plan, &xr, &xi, &mut re, &mut im);
                assert!(same_bits(&want_re, &re) && same_bits(&want_im, &im), "the dispatched form, m {m} seed {seed}");
                #[cfg(target_arch = "x86_64")]
                {
                    type Body = unsafe fn(&Plan, &[f64], &[f64], &mut [f64], &mut [f64]) -> usize;
                    let mut bodies: Vec<(&str, Body)> = vec![("sse2", first_stages_sse2)];
                    if std::is_x86_feature_detected!("avx") {
                        bodies.push(("avx", first_stages_avx));
                    }
                    if std::is_x86_feature_detected!("avx512f") {
                        bodies.push(("avx512f", first_stages_avx512));
                    }
                    for (name, body) in bodies {
                        let (mut re, mut im) = (vec![0.0; m], vec![0.0; m]);
                        // SAFETY: the body's feature was detected on this host
                        // just above, or is sse2, which x86-64 guarantees; the
                        // lengths and the plan are the ones it asks.
                        let from = unsafe { body(plan, &xr, &xi, &mut re, &mut im) };
                        first_stages_scalar(plan, &xr, &xi, &mut re, &mut im, from);
                        assert!(same_bits(&want_re, &re) && same_bits(&want_im, &im), "the {name} body, m {m} seed {seed}");
                    }
                }
            }
        }
    }

    /// The lags [`packed_lags_of_power`] gives for `powers`, scaled, a lag
    /// each.
    fn lags_of(powers: &[f64], m: usize) -> Vec<f64> {
        let (mut xr, mut xi) = (vec![0.0; m], vec![0.0; m]);
        let (mut out_re, mut out_im) = (vec![0.0; m], vec![0.0; m]);
        packed_lags_of_power(powers, m, &mut xr, &mut xi, &mut out_re, &mut out_im);
        let scale = 1.0 / m as f64;
        (0..2 * m).map(|lag| if lag % 2 == 0 { out_re[lag / 2] } else { out_im[lag / 2] } * scale).collect()
    }

    #[test]
    fn one_blocks_power_turned_back_gives_the_packed_bits() {
        for log in 1..=16 {
            let m = 1usize << log;
            for seed in 1..=3u64 {
                let (re, im) = values(m, seed);
                let (mut want_re, mut want_im) = (re.clone(), im.clone());
                packed_autocorrelation(&mut want_re, &mut want_im);
                let want: Vec<f64> = (0..2 * m).map(|lag| if lag % 2 == 0 { want_re[lag / 2] } else { want_im[lag / 2] }).collect();
                let (mut out_re, mut out_im) = (vec![0.0; m], vec![0.0; m]);
                let mut powers = vec![0.0; m + 1];
                add_packed_power(&re, &im, &mut out_re, &mut out_im, &mut powers);
                assert!(same_bits(&want, &lags_of(&powers, m)), "m {m} seed {seed}");
            }
        }
    }

    /// Asking the inverse for its first values alone gives those values' bits,
    /// on the dispatched rung, at every size and from one value to all of them.
    #[test]
    fn an_inverse_for_its_first_values_gives_those_values_bits() {
        for log in 1..=14 {
            let m = 1usize << log;
            let (powers, _) = values(m + 1, log + 200);
            let want = lags_of(&powers, m);
            for needed in [1, 2, 3, m / 4, m / 4 + 1, m / 2 - 1, m / 2, m / 2 + 1, m] {
                let needed = needed.clamp(1, m);
                let (mut xr, mut xi) = (vec![0.0; m], vec![0.0; m]);
                let (mut out_re, mut out_im) = (vec![0.0; m], vec![0.0; m]);
                packed_lags_of_power(&powers, needed, &mut xr, &mut xi, &mut out_re, &mut out_im);
                let scale = 1.0 / m as f64;
                let got: Vec<f64> = (0..2 * needed).map(|lag| if lag % 2 == 0 { out_re[lag / 2] } else { out_im[lag / 2] } * scale).collect();
                assert!(same_bits(&want[..2 * needed], &got), "m {m} needed {needed}");
            }
        }
    }

    /// Every rung's fold gives the scalar fold's bits, over seeded powers of
    /// every size.
    #[test]
    fn every_rung_gives_the_scalar_folds_bits() {
        for log in 1..=16 {
            let m = 1usize << log;
            let (powers, _) = values(m + 1, log + 300);
            let (wc, ws) = split_factors(2 * m);
            let (mut want_r, mut want_i) = (vec![0.0; m], vec![0.0; m]);
            fold_points_scalar(&powers, wc, ws, &mut want_r, &mut want_i, 1);
            let (mut got_r, mut got_i) = (vec![0.0; m], vec![0.0; m]);
            fold_points(&powers, wc, ws, &mut got_r, &mut got_i);
            assert!(same_bits(&want_r, &got_r) && same_bits(&want_i, &got_i), "the dispatched fold at m {m}");
            #[cfg(target_arch = "x86_64")]
            {
                type Body = unsafe fn(&[f64], &[f64], &[f64], &mut [f64], &mut [f64]) -> usize;
                let mut bodies: Vec<(&str, Body)> = vec![("sse2", fold_points_sse2)];
                if std::is_x86_feature_detected!("avx2") {
                    bodies.push(("avx2", fold_points_avx2));
                }
                if std::is_x86_feature_detected!("avx512f") {
                    bodies.push(("avx512f", fold_points_avx512));
                }
                for (name, body) in bodies {
                    let (mut got_r, mut got_i) = (vec![0.0; m], vec![0.0; m]);
                    // SAFETY: the body's feature was detected on this host
                    // just above, or is sse2, which x86-64 guarantees, and the
                    // lengths are the ones it asks.
                    let from = unsafe { body(&powers, wc, ws, &mut got_r, &mut got_i) };
                    fold_points_scalar(&powers, wc, ws, &mut got_r, &mut got_i, from);
                    assert!(same_bits(&want_r, &got_r) && same_bits(&want_i, &got_i), "the {name} body at m {m}");
                }
            }
        }
    }

    /// Every rung's split loop gives the scalar loop's bits, over seeded
    /// spectra of every size and seeded powers to add to.
    #[test]
    fn every_rung_gives_the_scalar_split_loops_bits() {
        for log in 1..=16 {
            let m = 1usize << log;
            let (re, im) = values(m, log);
            let (start, _) = values(m + 1, log + 100);
            let (wc, ws) = split_factors(2 * m);
            let mut want = start.clone();
            split_powers_scalar(&re, &im, wc, ws, &mut want, 1);
            let mut dispatched = start.clone();
            add_split_powers(&re, &im, wc, ws, &mut dispatched);
            assert!(same_bits(&want, &dispatched), "the dispatched split loop at m {m}");
            #[cfg(target_arch = "x86_64")]
            {
                type Body = unsafe fn(&[f64], &[f64], &[f64], &[f64], &mut [f64]) -> usize;
                let mut bodies: Vec<(&str, Body)> = vec![("sse2", split_powers_sse2)];
                if std::is_x86_feature_detected!("avx2") {
                    bodies.push(("avx2", split_powers_avx2));
                }
                if std::is_x86_feature_detected!("avx512f") {
                    bodies.push(("avx512f", split_powers_avx512));
                }
                for (name, body) in bodies {
                    let mut got = start.clone();
                    // SAFETY: the body's feature was detected on this host
                    // just above, or is sse2, which x86-64 guarantees, and the
                    // lengths are the ones it asks.
                    let from = unsafe { body(&re, &im, wc, ws, &mut got) };
                    split_powers_scalar(&re, &im, wc, ws, &mut got, from);
                    assert!(same_bits(&want, &got), "the {name} body at m {m}");
                }
            }
        }
    }

    /// Several blocks' power spectra added bin by bin and turned back once
    /// give the sums of each block's own lags, to rounding: blocks of values
    /// in the lower half and zeros above, as a block and its padding are laid
    /// out, so no lag wraps.
    #[test]
    fn summed_power_spectra_give_the_blocks_lags_summed() {
        for log in 2..=13 {
            let m = 1usize << log;
            let mut powers = vec![0.0; m + 1];
            let mut want = vec![0.0; 2 * m];
            for seed in 0..5u64 {
                let (mut padded, _) = values(m, seed + 11);
                padded.resize(2 * m, 0.0);
                for (sum, lag) in want.iter_mut().zip(packed(&padded)) {
                    *sum += lag;
                }
                let (even, odd): (Vec<f64>, Vec<f64>) = padded.as_chunks::<2>().0.iter().map(|&[a, b]| (a, b)).unzip();
                let (mut re, mut im) = (vec![0.0; m], vec![0.0; m]);
                add_packed_power(&even, &odd, &mut re, &mut im, &mut powers);
            }
            let got = lags_of(&powers, m);
            let scale = want[0].abs();
            for (lag, (g, w)) in got.iter().zip(&want).enumerate() {
                assert!((g - w).abs() <= 1e-11 * scale, "m {m} lag {lag}: {g} summed, {w} block by block");
            }
        }
    }

    /// One round of where a transform of each size spends its time, for a
    /// runner that calls it once a round: the forward and the inverse
    /// transform of seeded values at five sizes from 8 to 32,768, and the
    /// packed power spectrum with its lags turned back at four counts of
    /// points from 8 to 4,096, about four million values an arm, in an order
    /// the round `TREX_ROUND` names rotates. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round named by TREX_ROUND"]
    fn where_a_transform_of_each_size_spends_its_time() {
        type Arm<'a> = (String, Box<dyn Fn() + 'a>);
        const SIZES: [usize; 5] = [8, 64, 512, 4096, 32_768];
        const POINTS: [usize; 4] = [8, 64, 512, 4096];
        const AN_ARM: usize = 1 << 22;
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let values: Vec<f64> = (0..2 * SIZES[4])
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 11) as f64 / (1u64 << 53) as f64 - 0.5
            })
            .collect();
        let values = &values;
        let mut arms: Vec<Arm<'_>> = Vec::new();
        for n in SIZES {
            arms.push((
                format!("transform {n}"),
                Box::new(move || {
                    let (mut re, mut im) = (values[..n].to_vec(), values[n..2 * n].to_vec());
                    for _ in 0..AN_ARM / n {
                        transform(&mut re, &mut im, false);
                        transform(&mut re, &mut im, true);
                    }
                    std::hint::black_box((re[0], im[0]));
                }),
            ));
        }
        for m in POINTS {
            arms.push((
                format!("packed power and its lags {m}"),
                Box::new(move || {
                    let (xr, xi) = (&values[..m], &values[m..2 * m]);
                    let (mut re, mut im, mut powers) = (vec![0.0; m], vec![0.0; m], vec![0.0; m + 1]);
                    let (mut pr, mut pi, mut out_re, mut out_im) = (vec![0.0; m], vec![0.0; m], vec![0.0; m], vec![0.0; m]);
                    for _ in 0..AN_ARM / m {
                        powers.fill(0.0);
                        add_packed_power(xr, xi, &mut re, &mut im, &mut powers);
                        packed_lags_of_power(&powers, m, &mut pr, &mut pi, &mut out_re, &mut out_im);
                    }
                    std::hint::black_box((out_re[0], out_im[0]));
                }),
            ));
        }
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.6}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    #[test]
    fn a_length_not_a_power_of_two_is_refused() {
        let caught = std::panic::catch_unwind(|| {
            let (mut re, mut im) = (vec![0.0; 6], vec![0.0; 6]);
            transform(&mut re, &mut im, false);
        });
        assert!(caught.is_err(), "six values are no radix-2 transform");
        let (mut re, mut im) = (vec![2.5], vec![-1.0]);
        transform(&mut re, &mut im, true);
        assert_eq!((re[0], im[0]), (2.5, -1.0), "one value is its own transform");
    }

    /// A slice shorter than a body asks is refused by the safe entry that
    /// hands it on, on every rung, before a body reads or writes past it: too
    /// few powers for the split and for the fold, and too few values for the
    /// first stages and for the stages after them.
    #[test]
    fn a_slice_shorter_than_a_body_asks_is_refused() {
        let (wc, ws) = split_factors(32);
        let split = std::panic::catch_unwind(|| {
            let (re, im, mut powers) = (vec![0.0; 16], vec![0.0; 16], vec![0.0; 16]);
            add_split_powers(&re, &im, wc, ws, &mut powers);
        });
        assert!(split.is_err(), "sixteen powers are one too few for a split of sixteen points");
        let fold = std::panic::catch_unwind(|| {
            let (powers, mut xr, mut xi) = (vec![0.0; 16], vec![0.0; 16], vec![0.0; 16]);
            fold_points(&powers, wc, ws, &mut xr, &mut xi);
        });
        assert!(fold.is_err(), "sixteen powers are one too few for a fold into sixteen points");
        let first = std::panic::catch_unwind(|| {
            let (xr, xi, mut re, mut im) = (vec![0.0; 16], vec![0.0; 16], vec![0.0; 16], vec![0.0; 8]);
            first_stages(Plan::of(16, false), &xr, &xi, &mut re, &mut im);
        });
        assert!(first.is_err(), "eight imaginary parts are too few for the first stages of sixteen points");
        let stages = std::panic::catch_unwind(|| {
            let (mut re, mut im) = (vec![0.0; 16], vec![0.0; 8]);
            butterflies(Plan::of(16, false), &mut re, &mut im, 0, 16);
        });
        assert!(stages.is_err(), "eight imaginary parts are too few for the stages of sixteen values");
    }
}
