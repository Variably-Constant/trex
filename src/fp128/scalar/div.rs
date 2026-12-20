//! The scalar divide: the port's portable kernel.
//!
//!  1. The special values, by the table below.
//!  2. Both significands normalized so their top bits are at bit 127.
//!  3. `q = floor(m1 * 2^113 / m2)` with its exact remainder `r`: a
//!     Goldschmidt refinement of the reciprocal from an f64 seed, then a
//!     correction driven by the exact remainder, which leaves the same
//!     quotient as long division.
//!  4. `q`'s top bit is at bit 112 when the ratio is under 1 and at 113 when
//!     it is 1 or more; the guard and a sticky summary of `r / m2` go to
//!     `pack_rounded`, which rounds and handles overflow and underflow.
//!
//! ```text
//!   a \ b       | NaN | +/-Inf    | +/-0        | finite nonzero
//!   ------------|-----|-----------|-------------|----------------
//!   NaN         | NaN | NaN       | NaN         | NaN
//!   +/-Inf      | NaN | NaN       | +/-Inf      | +/-Inf
//!   +/-0        | NaN | +/-0      | NaN         | +/-0
//!   fin nonzero | NaN | +/-0      | +/-Inf      | the algorithm
//! ```
//! Every result but a NaN takes the exclusive or of the two signs.

use super::{Unpacked, pack_rounded, widemul_u128, widemul_u128_top};
use crate::fp128::{Fp128, FpClass};

/// The Goldschmidt iterations: three take the f64 seed past the 114 bits
/// the quotient needs, and the correction loop makes it exact.
pub(super) const NR_ITERS_DEFAULT: usize = 3;

/// `a / b`, rounded to nearest with ties to even.
#[inline]
pub fn div_scalar(a: &Fp128, b: &Fp128) -> Fp128 {
    let ca = a.classify_from_fields();
    let cb = b.classify_from_fields();
    if ca == FpClass::Nan {
        return a.quiet();
    }
    if cb == FpClass::Nan {
        return b.quiet();
    }
    let result_sign = a.sign ^ b.sign;
    if ca == FpClass::Infinity && cb == FpClass::Infinity {
        return Fp128::NAN;
    }
    if ca == FpClass::Zero && cb == FpClass::Zero {
        return Fp128::NAN;
    }
    if ca == FpClass::Infinity {
        return Fp128 { limbs: [0; 4], exp: 32_767, sign: result_sign, tag: FpClass::Infinity as u8, _pad: [0; 2] };
    }
    if cb == FpClass::Infinity {
        return if result_sign == 0 { Fp128::POS_ZERO } else { Fp128::NEG_ZERO };
    }
    if cb == FpClass::Zero {
        return Fp128 { limbs: [0; 4], exp: 32_767, sign: result_sign, tag: FpClass::Infinity as u8, _pad: [0; 2] };
    }
    if ca == FpClass::Zero {
        return if result_sign == 0 { Fp128::POS_ZERO } else { Fp128::NEG_ZERO };
    }
    let ua = Unpacked::from_finite(a);
    let ub = Unpacked::from_finite(b);
    let m1_msb = 127 - ua.m.leading_zeros() as i32;
    let m2_msb = 127 - ub.m.leading_zeros() as i32;
    let m1_n = ua.m << (127 - m1_msb) as u32;
    let m2_n = ub.m << (127 - m2_msb) as u32;
    let (q, r) = divmod_m1_by_m2_goldschmidt::<NR_ITERS_DEFAULT>(m1_n, m2_n);
    let q_has_113 = q >> 113 != 0;
    let (hi_out, lo_out, k) = if q_has_113 {
        // The top bit at 113: the bit shifted off is the guard.
        let guard = q & 1 != 0;
        let sticky = r != 0;
        let lo_bits = (if guard { 1u128 << 127 } else { 0 }) | u128::from(sticky);
        (q >> 1, lo_bits, 113_i32)
    } else {
        // The top bit at 112: the guard is the first bit of r / m2, set
        // where 2r >= m2, and 2r may pass 128 bits.
        let r_hi_bit = r >> 127;
        let r_shifted = r << 1;
        let guard = r_hi_bit != 0 || r_shifted >= m2_n;
        let two_r_gt_m2 = r_hi_bit != 0 || r_shifted > m2_n;
        let sticky = if guard { two_r_gt_m2 } else { r != 0 };
        let lo_bits = (if guard { 1u128 << 127 } else { 0 }) | u128::from(sticky);
        (q, lo_bits, 112_i32)
    };
    // The value is q * 2^(ua.e - ub.e + m1_msb - m2_msb - 113), so with q's
    // top bit at k the exponent of the top bit is that plus k.
    let e_packed = ua.e - ub.e + m1_msb - m2_msb - 113 + k;
    pack_rounded(result_sign, e_packed, hi_out, lo_out)
}

/// `(q, r)` with `q = floor(m1_n * 2^113 / m2_n)` and `r` its remainder, for
/// two significands with their top bits at bit 127: a Goldschmidt
/// refinement, whose two multiplies an iteration do not wait on each other,
/// then the correction loop on the exact remainder, and long division in the
/// case the loop does not settle.
///
/// The refinement: a reciprocal seed `r` from f64, then `n = (m1 / 2) * r`
/// and `d = m2 * r` at a scale of 2^127 (the half keeps `n` in 128 bits when
/// the ratio is 1 or more), and each iteration multiplies both by
/// `f = 2 - d`. After them `n` holds about `(m1 / m2) * 2^126`.
pub fn divmod_m1_by_m2_goldschmidt<const NR_ITERS: usize>(m1_n: u128, m2_n: u128) -> (u128, u128) {
    debug_assert!(m1_n >> 127 == 1);
    debug_assert!(m2_n >> 127 == 1);
    let d_scaled_f64 = (m2_n >> 64) as f64 / (1u64 << 63) as f64;
    let recip_f64 = 1.0 / d_scaled_f64;
    let x_mid = (recip_f64 * (1u128 << 62) as f64) as u128;
    let mut r: u128 = x_mid << 65;
    if r >= 1u128 << 127 {
        r = (1u128 << 127) - 1;
    }
    let (nr_hi, nr_lo) = widemul_u128(m1_n >> 1, r);
    let mut n: u128 = (nr_hi << 1) | (nr_lo >> 127);
    let (dr_hi, dr_lo) = widemul_u128(m2_n, r);
    let mut d: u128 = (dr_hi << 1) | (dr_lo >> 127);
    for _iteration in 0..NR_ITERS {
        let f = (0u128).wrapping_sub(d);
        let nf_top = widemul_u128_top(n, f);
        let df_top = widemul_u128_top(d, f);
        n = nf_top << 1;
        d = df_top << 1;
    }
    let q_approx = n >> 13;
    let d_hi = m1_n >> 15;
    let d_lo = m1_n << 113;
    let mut corrected_q = q_approx;
    for _step in 0..8 {
        let (qb_hi, qb_lo) = widemul_u128(corrected_q, m2_n);
        let (r_lo, borrow_lo) = d_lo.overflowing_sub(qb_lo);
        let (r_hi_stage, borrow_hi1) = d_hi.overflowing_sub(qb_hi);
        let (r_hi_res, borrow_hi2) = r_hi_stage.overflowing_sub(borrow_lo as u128);
        if borrow_hi1 || borrow_hi2 {
            corrected_q = corrected_q.wrapping_sub(1);
            continue;
        }
        if r_hi_res > 0 || r_lo >= m2_n {
            corrected_q = corrected_q.wrapping_add(1);
            continue;
        }
        return (corrected_q, r_lo);
    }
    divmod_256_by_128(m1_n >> 15, m1_n << 113, m2_n)
}

/// `(dividend_hi * 2^128 + dividend_lo) / divisor` and its remainder by long
/// division, one bit a step: the reference the refinement is held to, and
/// its answer where the correction loop does not settle. The quotient must
/// fit 128 bits: `dividend_hi < divisor`.
pub(super) fn divmod_256_by_128(dividend_hi: u128, dividend_lo: u128, divisor: u128) -> (u128, u128) {
    debug_assert!(divisor != 0, "divmod_256_by_128: the divisor is zero");
    debug_assert!(dividend_hi < divisor, "divmod_256_by_128: the quotient passes 128 bits");
    let mut rem = dividend_hi;
    let mut bits = dividend_lo;
    let mut q = 0u128;
    for _bit in 0..128 {
        let carry_out = rem >> 127;
        rem = (rem << 1) | (bits >> 127);
        bits <<= 1;
        q <<= 1;
        if carry_out != 0 || rem >= divisor {
            rem = rem.wrapping_sub(divisor);
            q |= 1;
        }
    }
    (q, rem)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fp128::convert::{i64_to_fp128, i128_to_fp128};

    #[test]
    fn the_refinement_gives_what_long_division_gives() {
        let mut s0: u64 = 0x3141_5926_5358_9793;
        let mut s1: u64 = 0x2384_6264_3383_2795;
        let mut next = move || {
            let r = s0.wrapping_add(s1);
            s1 ^= s0;
            s0 = s0.rotate_left(24) ^ s1 ^ (s1 << 16);
            s1 = s1.rotate_left(37);
            r
        };
        for _case in 0..4000 {
            let m1_n = ((next() as u128) | ((next() as u128) << 64)) | (1u128 << 127);
            let m2_n = ((next() as u128) | ((next() as u128) << 64)) | (1u128 << 127);
            assert_eq!(divmod_m1_by_m2_goldschmidt::<NR_ITERS_DEFAULT>(m1_n, m2_n), divmod_256_by_128(m1_n >> 15, m1_n << 113, m2_n), "{m1_n:032x} / {m2_n:032x}");
        }
    }

    #[test]
    fn a_quotient_of_integers_is_the_nearest_binary128() {
        // Expected, from Python: each exact Fraction rounded to the nearest
        // binary128, ties to even, by integer division of its significand:
        //   7 4001c000...; 3/4 3ffe8000...; 1/3 3ffd5555...5555;
        //   2/3 3ffe5555...5555; (2^100 + 1)/2^20 404f0000...00001000;
        //   1/44100 3fef7c6f8c751f176dcea2667e2d5f2e;
        //   1445175094696/1000 401d588e7cdac8b4395810624dd2f1aa.
        let quotient = |num: i128, den: i64| div_scalar(&i128_to_fp128(num), &i64_to_fp128(den)).to_u128_bits();
        assert_eq!(quotient(44_100 * 7, 44_100), 0x4001_c000_0000_0000_0000_0000_0000_0000);
        assert_eq!(quotient(3, 4), 0x3ffe_8000_0000_0000_0000_0000_0000_0000);
        assert_eq!(quotient(1, 3), 0x3ffd_5555_5555_5555_5555_5555_5555_5555);
        assert_eq!(quotient(2, 3), 0x3ffe_5555_5555_5555_5555_5555_5555_5555);
        assert_eq!(quotient((1i128 << 100) + 1, 1 << 20), 0x404f_0000_0000_0000_0000_0000_0000_1000);
        assert_eq!(quotient(1, 44_100), 0x3fef_7c6f_8c75_1f17_6dce_a266_7e2d_5f2e);
        assert_eq!(quotient(1_445_175_094_696, 1000), 0x401d_588e_7cda_c8b4_3958_1062_4dd2_f1aa);
        assert!(div_scalar(&Fp128::POS_ZERO, &Fp128::POS_ZERO).is_nan());
        assert!(div_scalar(&Fp128::ONE, &Fp128::POS_ZERO).is_infinite());
    }
}
