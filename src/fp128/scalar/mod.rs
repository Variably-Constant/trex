//! The scalar kernels: every one gives the bit-exact IEEE 754 binary128
//! result, rounded to nearest with ties to even. These are the port's
//! portable kernels.

pub mod div;
pub mod mul;

pub use div::div_scalar;
pub use mul::mul_scalar;

use crate::fp128::{FP128_BIAS, Fp128, FpClass};

/// A finite `Fp128`'s magnitude unpacked for arithmetic: `m * 2^(e - 112)`.
/// A normal value has the top bit of `m` at bit 112 and
/// `e = biased exponent - FP128_BIAS`; a subnormal has it lower and
/// `e = 1 - FP128_BIAS`, the smallest normal's, so the two line up by a
/// shift of the significand alone. The kernels read the sign from the value
/// itself.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Unpacked {
    pub m: u128,
    pub e: i32,
}

impl Unpacked {
    /// The finite value `x`, neither a NaN nor an infinity, unpacked.
    #[inline(always)]
    pub fn from_finite(x: &Fp128) -> Self {
        let m: u128 = (x.limbs[0] as u128) | ((x.limbs[1] as u128) << 32) | ((x.limbs[2] as u128) << 64) | ((x.limbs[3] as u128) << 96);
        let e = if x.exp == 0 { 1 - FP128_BIAS } else { x.exp - FP128_BIAS };
        Unpacked { m, e }
    }
}

/// The 256-bit product of `a` and `b` as `(hi, lo)`: schoolbook on four
/// 64-by-64 products.
#[inline]
pub fn widemul_u128(a: u128, b: u128) -> (u128, u128) {
    let a0 = a as u64 as u128;
    let a1 = a >> 64;
    let b0 = b as u64 as u128;
    let b1 = b >> 64;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let bits_0_64 = p00 as u64 as u128;
    let sum_64_128 = (p00 >> 64) + (p01 as u64 as u128) + (p10 as u64 as u128);
    let bits_64_128 = sum_64_128 as u64 as u128;
    let carry_to_128 = sum_64_128 >> 64;
    let sum_128_192 = (p11 as u64 as u128) + (p01 >> 64) + (p10 >> 64) + carry_to_128;
    let bits_128_192 = sum_128_192 as u64 as u128;
    let carry_to_192 = sum_128_192 >> 64;
    let bits_192_256 = (p11 >> 64) + carry_to_192;
    (bits_128_192 | (bits_192_256 << 64), bits_0_64 | (bits_64_128 << 64))
}

/// About the top 128 bits of `a * b`, the low partial product left out: at
/// most one unit under the true top word. For the divide's refinement,
/// whose correction loop takes up that unit.
#[inline]
pub(crate) fn widemul_u128_top(a: u128, b: u128) -> u128 {
    let a0 = a as u64 as u128;
    let a1 = a >> 64;
    let b0 = b as u64 as u128;
    let b1 = b >> 64;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid_sum = (p01 as u64 as u128) + (p10 as u64 as u128);
    let mid_carry = mid_sum >> 64;
    p11.wrapping_add(p01 >> 64).wrapping_add(p10 >> 64).wrapping_add(mid_carry)
}

/// The `Fp128` of the sign `sign` and the 256-bit significand
/// `(m_hi, m_lo)` at the exponent `e_anchor`: the value
/// `sign * ((m_hi * 2^128 + m_lo) / 2^128) * 2^(e_anchor - 112)`, normalized
/// so the top bit of the kept word is at bit 112 where the exponent allows,
/// rounded to nearest with `m_lo` as the bits after it. An all-zero input
/// gives a signed zero, an exponent past the largest an infinity, and one
/// below the smallest a subnormal or a signed zero.
#[inline(always)]
pub(crate) fn pack_rounded(sign: u8, e_anchor: i32, m_hi: u128, m_lo: u128) -> Fp128 {
    if m_hi == 0 && m_lo == 0 {
        return if sign == 0 { Fp128::POS_ZERO } else { Fp128::NEG_ZERO };
    }
    let mut hi = m_hi;
    let mut lo = m_lo;
    let mut e = e_anchor;
    while hi >> 113 != 0 {
        let dropped_hi_bit = hi & 1;
        let sticky = lo & 1;
        hi >>= 1;
        lo = (dropped_hi_bit << 127) | (lo >> 1) | sticky;
        e += 1;
    }
    if hi >> 112 == 0 && e > crate::fp128::FP128_EMIN {
        if hi == 0 {
            hi = lo;
            lo = 0;
            e -= 128;
        }
        if hi != 0 {
            let msb = 127 - hi.leading_zeros() as i32;
            let desired_shift = (112 - msb) as u32;
            let headroom = (e - crate::fp128::FP128_EMIN) as u32;
            let lshift = desired_shift.min(headroom);
            if lshift > 0 {
                // desired_shift is at most 112, so lshift is under 128.
                hi = (hi << lshift) | (lo >> (128 - lshift));
                lo <<= lshift;
                e -= lshift as i32;
            }
        }
    }
    if e < crate::fp128::FP128_EMIN {
        let shift = (crate::fp128::FP128_EMIN - e) as u32;
        if shift > 128 {
            return if sign == 0 { Fp128::POS_ZERO } else { Fp128::NEG_ZERO };
        }
        let (nh, nl) = shift_right_256(hi, lo, shift);
        hi = nh;
        lo = nl;
        e = crate::fp128::FP128_EMIN;
    }
    let (rounded_hi, carry_out) = crate::fp128::round::round_wide_discard_lo(hi, lo);
    if carry_out {
        e += 1;
        if e > crate::fp128::FP128_EMAX {
            return if sign == 0 { Fp128::INFINITY } else { Fp128::NEG_INFINITY };
        }
        return Fp128 { limbs: [0, 0, 0, 1u32 << 16], exp: e + FP128_BIAS, sign, tag: FpClass::Normal as u8, _pad: [0; 2] };
    }
    let mut final_hi = rounded_hi;
    let mut final_e = e;
    if final_hi >> 113 != 0 {
        final_hi >>= 1;
        final_e += 1;
    }
    if final_e > crate::fp128::FP128_EMAX {
        return if sign == 0 { Fp128::INFINITY } else { Fp128::NEG_INFINITY };
    }
    let is_normal = (final_hi >> 112) != 0;
    let biased = if is_normal { final_e + FP128_BIAS } else { 0 };
    if final_hi == 0 {
        return if sign == 0 { Fp128::POS_ZERO } else { Fp128::NEG_ZERO };
    }
    let limbs = [final_hi as u32, (final_hi >> 32) as u32, (final_hi >> 64) as u32, (final_hi >> 96) as u32];
    Fp128 { limbs, exp: biased, sign, tag: if is_normal { FpClass::Normal as u8 } else { FpClass::Subnormal as u8 }, _pad: [0; 2] }
}

/// The 256-bit value `(hi, lo)` shifted right `shift` bits, at most 128,
/// the bits shifted off the low end kept as a sticky bit in the low word,
/// so `round_wide_discard_lo` sees the guard at the top and the rest below.
pub(crate) fn shift_right_256(hi: u128, lo: u128, shift: u32) -> (u128, u128) {
    debug_assert!(shift <= 128);
    if shift == 0 {
        return (hi, lo);
    }
    if shift == 128 {
        return (0, hi | ((lo != 0) as u128));
    }
    let new_hi = hi >> shift;
    let from_hi_to_lo = (hi & ((1u128 << shift) - 1)) << (128 - shift);
    let new_lo_raw = from_hi_to_lo | (lo >> shift);
    let sticky = lo & ((1u128 << shift) - 1);
    (new_hi, new_lo_raw | ((sticky != 0) as u128))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wide_product_and_the_shift_hold() {
        assert_eq!(widemul_u128(0, 0), (0, 0));
        assert_eq!(widemul_u128(2, 3), (0, 6));
        assert_eq!(widemul_u128(1u128 << 64, 1u128 << 64), (1, 0));
        assert_eq!(widemul_u128(u128::MAX, u128::MAX), (u128::MAX - 1, 1));
        for (a, b) in [(0x1234_5678_9ABC_DEF0_u64, 0xFEDC_BA98_7654_3210_u64), (u64::MAX, u64::MAX), (1u64 << 60, 1u64 << 60)] {
            assert_eq!(widemul_u128(u128::from(a), u128::from(b)), (0, u128::from(a) * u128::from(b)));
        }
        assert_eq!(shift_right_256(0xAABB, 0xCCDD, 0), (0xAABB, 0xCCDD));
        assert_eq!(shift_right_256(0, 0b1100, 2), (0, 0b11));
        assert_eq!(shift_right_256(0, 0b1001, 3), (0, 1), "the bits shifted off leave a sticky bit");
    }
}
