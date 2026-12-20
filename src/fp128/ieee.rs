//! The packed IEEE 754 binary128 bit pattern of an `Fp128`, both ways.
//!
//! The packed form is 128 bits:
//!
//! ```text
//!  bit 127 | bits 126..112 | bits 111..0
//!   sign   |   exp (15b)   | stored significand (112b, no leading bit)
//! ```
//!
//! `Fp128` unpacks it into fields, the leading 1 of a normal number put at
//! bit 112 of `limbs` and the class worked out. The two forms map one to
//! one for finite values, the zeros and the infinities, and a NaN keeps
//! every payload bit and its quiet flag.

use crate::fp128::{Fp128, FpClass};

/// A packed binary128 bit pattern as two little-endian `u64` halves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct Fp128Bits {
    /// The low 64 bits: significand bits 0..63.
    pub lo: u64,
    /// The high 64 bits: significand bits 64..111, the biased exponent and
    /// the sign.
    pub hi: u64,
}

impl Fp128Bits {
    /// The halves of the native `u128` bit pattern `x`.
    pub const fn from_u128(x: u128) -> Self {
        Fp128Bits { lo: x as u64, hi: (x >> 64) as u64 }
    }
    /// The native `u128` bit pattern.
    pub const fn to_u128(self) -> u128 {
        (self.lo as u128) | ((self.hi as u128) << 64)
    }
}

impl Fp128 {
    /// The packed bit pattern.
    pub fn to_bits(self) -> Fp128Bits {
        let sign_bit = (self.sign as u64 & 1) << 63;
        match self.classify_from_fields() {
            FpClass::Zero => Fp128Bits { lo: 0, hi: sign_bit },
            FpClass::Infinity => Fp128Bits { lo: 0, hi: sign_bit | (0x7FFF << 48) },
            FpClass::Nan => {
                let stored_mantissa_hi = (self.limbs[3] as u64) & 0xFFFF;
                let lo = (self.limbs[0] as u64) | ((self.limbs[1] as u64) << 32);
                let hi = sign_bit | (0x7FFF_u64 << 48) | (stored_mantissa_hi << 32) | (self.limbs[2] as u64);
                Fp128Bits { lo, hi }
            }
            FpClass::Subnormal => {
                let lo = (self.limbs[0] as u64) | ((self.limbs[1] as u64) << 32);
                let hi = sign_bit | (((self.limbs[3] as u64) & 0xFFFF) << 32) | (self.limbs[2] as u64);
                Fp128Bits { lo, hi }
            }
            FpClass::Normal => {
                // The leading 1 at bit 112 (bit 16 of limbs[3]) is left out
                // of the packed form.
                let stored_hi_mant = ((self.limbs[3] as u64) & 0xFFFF) & !(1 << 16);
                let biased_exp = (self.exp as u64) & 0x7FFF;
                let lo = (self.limbs[0] as u64) | ((self.limbs[1] as u64) << 32);
                let hi = sign_bit | (biased_exp << 48) | (stored_hi_mant << 32) | (self.limbs[2] as u64);
                Fp128Bits { lo, hi }
            }
        }
    }

    /// The value of the packed bit pattern `bits`.
    pub fn from_bits(bits: Fp128Bits) -> Self {
        let sign = ((bits.hi >> 63) & 1) as u8;
        let biased_exp = ((bits.hi >> 48) & 0x7FFF) as u32;
        let mant_hi = bits.hi & 0x0000_FFFF_FFFF_FFFF;
        let mant_lo = bits.lo;
        let mut limbs = [mant_lo as u32, (mant_lo >> 32) as u32, mant_hi as u32, (mant_hi >> 32) as u32 & 0xFFFF];
        let all_mantissa_zero = (mant_lo | mant_hi) == 0;
        if biased_exp == 0 {
            if all_mantissa_zero {
                return Fp128 { limbs: [0; 4], exp: 0, sign, tag: FpClass::Zero as u8, _pad: [0; 2] };
            }
            return Fp128 { limbs, exp: 0, sign, tag: FpClass::Subnormal as u8, _pad: [0; 2] };
        }
        if biased_exp == 0x7FFF {
            if all_mantissa_zero {
                return Fp128 { limbs: [0; 4], exp: 32_767, sign, tag: FpClass::Infinity as u8, _pad: [0; 2] };
            }
            return Fp128 { limbs, exp: 32_767, sign, tag: FpClass::Nan as u8, _pad: [0; 2] };
        }
        limbs[3] |= 1 << 16;
        Fp128 { limbs, exp: biased_exp as i32, sign, tag: FpClass::Normal as u8, _pad: [0; 2] }
    }

    /// The value of the native `u128` bit pattern `x`.
    pub fn from_u128_bits(x: u128) -> Self {
        Fp128::from_bits(Fp128Bits::from_u128(x))
    }

    /// The native `u128` bit pattern.
    pub fn to_u128_bits(self) -> u128 {
        self.to_bits().to_u128()
    }
}

/// The bit pattern of 1: sign 0, exponent 0x3FFF, significand 0.
pub const BITS_ONE: u128 = 0x3FFF_0000_0000_0000_0000_0000_0000_0000;
/// The bit pattern of 2.
pub const BITS_TWO: u128 = 0x4000_0000_0000_0000_0000_0000_0000_0000;
/// The bit pattern of the largest finite value.
pub const BITS_MAX: u128 = 0x7FFE_FFFF_FFFF_FFFF_FFFF_FFFF_FFFF_FFFF;

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(x: u128) -> u128 {
        Fp128::from_u128_bits(x).to_u128_bits()
    }

    #[test]
    fn the_bit_patterns_hold_and_round_trip() {
        assert_eq!(Fp128::ONE.to_u128_bits(), BITS_ONE);
        assert_eq!(Fp128::TWO.to_u128_bits(), BITS_TWO);
        assert_eq!(Fp128::MAX.to_u128_bits(), BITS_MAX);
        assert_eq!(Fp128::NAN.to_u128_bits(), 0xFFFF_8000_0000_0000_0000_0000_0000_0000);
        assert_eq!(Fp128::NEG_ZERO.to_u128_bits(), 1u128 << 127);
        for x in [0, 1u128 << 127, BITS_ONE, BITS_TWO, BITS_MAX, 1, 0x0000_8000_0000_0000_0000_0000_0000_0000, 0x7FFF_0000_0000_0000_0000_0000_0000_0001, 0x7FFF_DEAD_BEEF_CAFE_1234_5678_9ABC_DEF0] {
            assert_eq!(roundtrip(x), x, "{x:032x}");
        }
        assert_eq!(Fp128::from_u128_bits(BITS_ONE).limbs, [0, 0, 0, 1 << 16]);
        assert_eq!(Fp128::from_u128_bits(1).limbs[3] & (1 << 16), 0, "a subnormal has no leading bit");
    }
}
