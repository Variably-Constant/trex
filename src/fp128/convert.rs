//! Conversions of integers into `Fp128`: the port's `i64` and `u64`, exact
//! for every value, and a `u128` one in the same form, exact below 2^113 and
//! correctly rounded above it, for a time's numerator wider than 64 bits.

use crate::fp128::scalar::pack_rounded;
use crate::fp128::{FP128_BIAS, Fp128, FpClass};

impl From<i64> for Fp128 {
    fn from(x: i64) -> Self {
        i64_to_fp128(x)
    }
}

/// `x` as an `Fp128`, exactly: every `i64`, `i64::MIN` among them, fits
/// the 113-bit significand.
pub fn i64_to_fp128(x: i64) -> Fp128 {
    if x == 0 {
        return Fp128::POS_ZERO;
    }
    let sign: u8 = if x < 0 { 1 } else { 0 };
    u64_mag_to_fp128(x.unsigned_abs(), sign)
}

impl From<u64> for Fp128 {
    fn from(x: u64) -> Self {
        if x == 0 { Fp128::POS_ZERO } else { u64_mag_to_fp128(x, 0) }
    }
}

/// The nonzero magnitude `mag` with the sign `sign`, exactly.
pub fn u64_mag_to_fp128(mag: u64, sign: u8) -> Fp128 {
    debug_assert!(mag != 0);
    let msb_pos = 63 - mag.leading_zeros() as i32;
    let m128: u128 = (mag as u128) << (112 - msb_pos);
    let limbs = [m128 as u32, (m128 >> 32) as u32, (m128 >> 64) as u32, (m128 >> 96) as u32];
    Fp128 { limbs, exp: msb_pos + FP128_BIAS, sign, tag: FpClass::Normal as u8, _pad: [0; 2] }
}

/// The magnitude `mag` with the sign `sign`: exact below 2^113, the nearest
/// value with ties to even above it, as the port's kernels round.
pub fn u128_mag_to_fp128(mag: u128, sign: u8) -> Fp128 {
    if mag == 0 {
        return if sign == 0 { Fp128::POS_ZERO } else { Fp128::NEG_ZERO };
    }
    // `mag` placed as the top word of a 256-bit significand anchored at
    // bit 112, so its own bits are at exponent 0.
    pack_rounded(sign, 112, mag, 0)
}

/// `x` as an `Fp128`: exact when its magnitude is below 2^113.
pub fn i128_to_fp128(x: i128) -> Fp128 {
    u128_mag_to_fp128(x.unsigned_abs(), u8::from(x < 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_convert_exactly() {
        assert_eq!(i64_to_fp128(1).to_u128_bits(), Fp128::ONE.to_u128_bits());
        assert_eq!(i64_to_fp128(2).to_u128_bits(), Fp128::TWO.to_u128_bits());
        assert_eq!(i64_to_fp128(0).to_u128_bits(), Fp128::POS_ZERO.to_u128_bits());
        for x in [1i64, 3, 1000, 44_100, 1_000_000_000, i64::MAX, i64::MIN, -7, 1 << 53, (1 << 53) + 1] {
            let wide = i128_to_fp128(i128::from(x));
            assert_eq!(wide.to_u128_bits(), i64_to_fp128(x).to_u128_bits(), "{x}");
        }
        // 2^113 - 1 holds; 2^113 + 1 rounds to 2^113, a tie to even.
        let top = (1u128 << 113) - 1;
        assert_eq!(u128_mag_to_fp128(top, 0).to_u128_bits() & ((1u128 << 112) - 1), (1u128 << 112) - 1);
        assert_eq!(u128_mag_to_fp128((1u128 << 113) + 1, 0).to_u128_bits(), u128_mag_to_fp128(1u128 << 113, 0).to_u128_bits());
        assert_eq!(u128_mag_to_fp128((1u128 << 113) + 3, 0).to_u128_bits(), u128_mag_to_fp128((1u128 << 113) + 4, 0).to_u128_bits());
    }
}
