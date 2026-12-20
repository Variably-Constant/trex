//! The scalar multiply.
//!
//! The special values first; then the 256-bit product of the two
//! significands, shifted so its top bit is at bit 240 (bit 112 of the top
//! word), with the exponent `e1 + e2 + (p - 224)` for the product's top bit
//! at `p`; then `pack_rounded`.
//!
//! ```text
//!   a \ b       | NaN | +/-Inf    | +/-0   | finite nonzero
//!   ------------|-----|-----------|--------|---------------
//!   NaN         | NaN | NaN       | NaN    | NaN
//!   +/-Inf      | NaN | +/-Inf    | NaN    | +/-Inf
//!   +/-0        | NaN | NaN       | +/-0   | +/-0
//!   fin nonzero | NaN | +/-Inf    | +/-0   | the algorithm
//! ```
//! Every result but a NaN takes the exclusive or of the two signs.

use super::{Unpacked, pack_rounded, shift_right_256, widemul_u128};
use crate::fp128::{Fp128, FpClass};

/// `a * b`, rounded to nearest with ties to even.
#[inline]
pub fn mul_scalar(a: &Fp128, b: &Fp128) -> Fp128 {
    let ca = a.classify_from_fields();
    let cb = b.classify_from_fields();
    if ca == FpClass::Nan {
        return a.quiet();
    }
    if cb == FpClass::Nan {
        return b.quiet();
    }
    let result_sign = a.sign ^ b.sign;
    if ca == FpClass::Infinity {
        if cb == FpClass::Zero {
            return Fp128::NAN;
        }
        return Fp128 { limbs: [0; 4], exp: 32_767, sign: result_sign, tag: FpClass::Infinity as u8, _pad: [0; 2] };
    }
    if cb == FpClass::Infinity {
        if ca == FpClass::Zero {
            return Fp128::NAN;
        }
        return Fp128 { limbs: [0; 4], exp: 32_767, sign: result_sign, tag: FpClass::Infinity as u8, _pad: [0; 2] };
    }
    if ca == FpClass::Zero || cb == FpClass::Zero {
        return if result_sign == 0 { Fp128::POS_ZERO } else { Fp128::NEG_ZERO };
    }
    let ua = Unpacked::from_finite(a);
    let ub = Unpacked::from_finite(b);
    let (hi_p, lo_p) = widemul_u128(ua.m, ub.m);
    debug_assert!(hi_p != 0 || lo_p != 0);
    let p: u32 = if hi_p != 0 { 128 + (127 - hi_p.leading_zeros()) } else { 127 - lo_p.leading_zeros() };
    let shift = 240_i32 - p as i32;
    let (hi_out, lo_out) = if shift > 0 {
        shift_left_256(hi_p, lo_p, shift as u32)
    } else if shift < 0 {
        shift_right_256(hi_p, lo_p, (-shift) as u32)
    } else {
        (hi_p, lo_p)
    };
    let e = ua.e + ub.e + (p as i32 - 224);
    pack_rounded(result_sign, e, hi_out, lo_out)
}

/// The 256-bit value `(hi, lo)` shifted left `shift` bits, the bits
/// shifted out of the top dropped.
pub(crate) fn shift_left_256(hi: u128, lo: u128, shift: u32) -> (u128, u128) {
    if shift == 0 {
        return (hi, lo);
    }
    if shift >= 256 {
        return (0, 0);
    }
    if shift >= 128 {
        let extra = shift - 128;
        return (lo << extra, 0);
    }
    ((hi << shift) | (lo >> (128 - shift)), lo << shift)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fp128::convert::{i64_to_fp128, i128_to_fp128};

    #[test]
    fn products_of_integers_are_exact_below_two_to_the_113() {
        let cases: [(i64, i64); 6] = [(3, 7), (44_100, 1_000_000_000), (-23_809, 600), (i64::MAX, 3), (1 << 40, 1 << 40), (-(1 << 50), (1 << 50) + 7)];
        for (a, b) in cases {
            let product = mul_scalar(&i64_to_fp128(a), &i64_to_fp128(b));
            assert_eq!(product.to_u128_bits(), i128_to_fp128(i128::from(a) * i128::from(b)).to_u128_bits(), "{a} * {b}");
        }
        assert!(mul_scalar(&Fp128::INFINITY, &Fp128::POS_ZERO).is_nan());
        assert_eq!(mul_scalar(&Fp128::ONE.neg(), &Fp128::POS_ZERO).to_u128_bits(), Fp128::NEG_ZERO.to_u128_bits());
        assert!(mul_scalar(&Fp128::MAX, &Fp128::TWO).is_infinite());
    }
}
