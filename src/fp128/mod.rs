//! `Fp128`: IEEE 754 binary128, the value type of trex-pcs's fp128 kind,
//! carried here as a prototype to measure it as the time line's keys.
//!
//! The files beneath this one are the trex-pcs port's own (`src/fp128` there:
//! this module, `cmp`, `convert`, `ieee`, `round`, and the scalar kernels),
//! with the parts a time key needs: the value type, the exact integer
//! conversions, the comparisons, the bit patterns, and the scalar multiply
//! and correctly rounded divide. Three things differ from the port, each
//! because this crate allows no unsafe code: the class is read from its tag
//! by a match, a mantissa is put together from its four limbs, and the
//! scalar kernels are the port's portable ones (the schoolbook 128-bit
//! product and the Goldschmidt divide with its long-division check), not its
//! x86_64 paths through BMI2, FMA and the hardware divide.
//!
//! The value is stored unpacked: the leading 1 of a normal number is kept at
//! bit 112 of the mantissa, so every kernel sees the 113-bit significand in
//! `limbs`. A subnormal has no leading 1 there (bit 112 is zero).
//!
//! The `tag` field repeats what `exp` and `limbs` say, so hot paths branch
//! on one byte instead of working the class out again.

#![allow(
    clippy::pedantic,
    clippy::nursery,
    clippy::style,
    clippy::complexity,
    clippy::perf,
    reason = "the trex-pcs port of quartz's binary128 arithmetic, carried as written"
)]

use core::fmt;

pub mod cmp;
pub mod convert;
pub mod ieee;
pub mod round;
pub mod scalar;

/// The exponent bias of binary128: 2^14 - 1.
pub const FP128_BIAS: i32 = 16_383;

/// The largest unbiased exponent of a finite normal number.
pub const FP128_EMAX: i32 = 16_383;
/// The smallest unbiased exponent of a finite normal number.
pub const FP128_EMIN: i32 = -16_382;

/// The significand's precision, the leading bit included: 113 bits.
pub const FP128_PRECISION: u32 = 113;
/// The stored significand's width, the leading bit left out: 112 bits.
pub const FP128_MANTISSA_BITS: u32 = 112;

/// The class of an `Fp128` value.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FpClass {
    /// Finite, normalized, nonzero: `limbs` holds the leading 1 at bit 112,
    /// and `exp` is in `[1, 32766]`.
    Normal = 0,
    /// Finite, subnormal, nonzero: `limbs` holds no leading 1 at bit 112,
    /// and `exp` is stored as `0` for the smallest exponent, `-16382`.
    Subnormal = 1,
    /// A signed zero: `limbs == [0; 4]`, `exp == 0`.
    Zero = 2,
    /// A signed infinity: `limbs == [0; 4]`, `exp == 32767`.
    Infinity = 3,
    /// Not a number: `exp == 32767` and `limbs` nonzero. Bit 111, the
    /// stored significand's top bit, is set for a quiet NaN and clear for a
    /// signaling one.
    Nan = 4,
}

/// A 128-bit IEEE 754 binary128 value in its unpacked form.
///
/// The layout is `#[repr(C)]` in a fixed field order, so the byte pattern is
/// known to whatever loads it. The struct is 24 bytes.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Fp128 {
    /// The significand: 128 bits in four little-endian `u32` limbs,
    /// `limbs[0]` the lowest. A normal value has bit 112 (`limbs[3] &
    /// (1 << 16)`) set, and a subnormal has it clear. A zero and an infinity
    /// have every limb zero. A NaN has at least one limb nonzero, and bit
    /// 111 (`limbs[3] & (1 << 15)`) is its quiet flag.
    pub limbs: [u32; 4],
    /// The biased exponent, in `[0, 32767]`: `0` for a zero and a
    /// subnormal, `32767` for an infinity and a NaN; the tag tells them
    /// apart.
    pub exp: i32,
    /// The sign: `0` positive, `1` negative.
    pub sign: u8,
    /// The class, as `classify_from_fields` gives it.
    pub tag: u8,
    /// Padding that makes `size_of::<Fp128>() == 24`; always zero.
    pub(crate) _pad: [u8; 2],
}

impl Fp128 {
    /// Positive zero.
    pub const POS_ZERO: Fp128 = Fp128 { limbs: [0; 4], exp: 0, sign: 0, tag: FpClass::Zero as u8, _pad: [0; 2] };

    /// Negative zero.
    pub const NEG_ZERO: Fp128 = Fp128 { limbs: [0; 4], exp: 0, sign: 1, tag: FpClass::Zero as u8, _pad: [0; 2] };

    /// Positive infinity.
    pub const INFINITY: Fp128 = Fp128 { limbs: [0; 4], exp: 32_767, sign: 0, tag: FpClass::Infinity as u8, _pad: [0; 2] };

    /// Negative infinity.
    pub const NEG_INFINITY: Fp128 = Fp128 { limbs: [0; 4], exp: 32_767, sign: 1, tag: FpClass::Infinity as u8, _pad: [0; 2] };

    /// The quiet NaN every invalid operation gives (0/0, inf - inf, 0 * inf,
    /// inf / inf), as SoftFloat and Berkeley TestFloat write it for
    /// binary128: sign 1, exponent 0x7fff, bit 111 set and the rest clear,
    /// the packed bits `0xFFFF_8000_0000_0000_0000_0000_0000_0000`.
    pub const NAN: Fp128 = Fp128 { limbs: [0, 0, 0, 0x0000_8000], exp: 32_767, sign: 1, tag: FpClass::Nan as u8, _pad: [0; 2] };

    /// The NaN with its quiet bit (bit 111) set, which every arithmetic
    /// operation returning a NaN gives (IEEE 754-2008 section 6.2.1). The
    /// value must be a NaN.
    #[inline]
    pub fn quiet(mut self) -> Self {
        self.limbs[3] |= 1u32 << 15;
        self
    }

    /// One.
    pub const ONE: Fp128 = Fp128 { limbs: [0, 0, 0, 1 << 16], exp: FP128_BIAS, sign: 0, tag: FpClass::Normal as u8, _pad: [0; 2] };

    /// Two.
    pub const TWO: Fp128 = Fp128 { limbs: [0, 0, 0, 1 << 16], exp: FP128_BIAS + 1, sign: 0, tag: FpClass::Normal as u8, _pad: [0; 2] };

    /// The smallest positive normal number, 2^-16382.
    pub const MIN_POSITIVE_NORMAL: Fp128 = Fp128 { limbs: [0, 0, 0, 1 << 16], exp: 1, sign: 0, tag: FpClass::Normal as u8, _pad: [0; 2] };

    /// The largest finite number, (2 - 2^-112) * 2^16383: every one of the
    /// 113 significand bits set.
    pub const MAX: Fp128 = Fp128 { limbs: [u32::MAX, u32::MAX, u32::MAX, 0x0001_FFFF], exp: 32_766, sign: 0, tag: FpClass::Normal as u8, _pad: [0; 2] };

    /// The smallest positive subnormal, 2^-16494.
    pub const MIN_POSITIVE_SUBNORMAL: Fp128 = Fp128 { limbs: [1, 0, 0, 0], exp: 0, sign: 0, tag: FpClass::Subnormal as u8, _pad: [0; 2] };

    /// The IEEE 754 class, read from the `tag` byte; a debug build checks it
    /// against `classify_from_fields`.
    #[inline]
    pub fn classify(self) -> FpClass {
        debug_assert_eq!(self.tag, self.classify_from_fields() as u8, "Fp128 tag out of step with its fields: {self:?}");
        match self.tag {
            0 => FpClass::Normal,
            1 => FpClass::Subnormal,
            2 => FpClass::Zero,
            3 => FpClass::Infinity,
            _ => FpClass::Nan,
        }
    }

    /// The class worked out from the fields.
    pub fn classify_from_fields(self) -> FpClass {
        let all_zero = self.limbs == [0; 4];
        if self.exp == 0 {
            if all_zero { FpClass::Zero } else { FpClass::Subnormal }
        } else if self.exp == 32_767 {
            if all_zero { FpClass::Infinity } else { FpClass::Nan }
        } else {
            FpClass::Normal
        }
    }

    /// Whether the value is a zero of either sign.
    #[inline]
    pub fn is_zero(self) -> bool {
        self.classify() == FpClass::Zero
    }
    /// Whether the value is subnormal.
    #[inline]
    pub fn is_subnormal(self) -> bool {
        self.classify() == FpClass::Subnormal
    }
    /// Whether the value is finite and normalized.
    #[inline]
    pub fn is_normal(self) -> bool {
        self.classify() == FpClass::Normal
    }
    /// Whether the value is an infinity of either sign.
    #[inline]
    pub fn is_infinite(self) -> bool {
        self.classify() == FpClass::Infinity
    }
    /// Whether the value is a NaN.
    #[inline]
    pub fn is_nan(self) -> bool {
        self.classify() == FpClass::Nan
    }
    /// Whether the value is finite: normal, subnormal or zero.
    #[inline]
    pub fn is_finite(self) -> bool {
        matches!(self.classify(), FpClass::Normal | FpClass::Subnormal | FpClass::Zero)
    }
    /// Whether the sign bit is set. A NaN's payload may carry either sign.
    #[inline]
    pub fn is_sign_negative(self) -> bool {
        self.sign != 0
    }
    /// Whether the sign bit is clear.
    #[inline]
    pub fn is_sign_positive(self) -> bool {
        self.sign == 0
    }

    /// The value of the fields given; a debug build checks the tag against
    /// them.
    #[inline]
    pub fn from_parts(limbs: [u32; 4], exp: i32, sign: u8, tag: FpClass) -> Self {
        let v = Fp128 { limbs, exp, sign, tag: tag as u8, _pad: [0; 2] };
        debug_assert_eq!(v.tag, v.classify_from_fields() as u8, "from_parts: the tag given, {tag:?}, is not the fields' {:?}", v.classify_from_fields());
        v
    }

    /// The value of the fields given, its tag worked out from them.
    #[inline]
    pub fn from_parts_auto(limbs: [u32; 4], exp: i32, sign: u8) -> Self {
        let mut v = Fp128 { limbs, exp, sign, tag: 0, _pad: [0; 2] };
        v.tag = v.classify_from_fields() as u8;
        v
    }

    /// The value with its sign flipped; a NaN stays a NaN, its payload kept.
    #[inline]
    pub fn neg(self) -> Self {
        Fp128 { sign: self.sign ^ 1, ..self }
    }

    /// The value with its sign cleared.
    #[inline]
    pub fn abs(self) -> Self {
        Fp128 { sign: 0, ..self }
    }
}

impl Default for Fp128 {
    fn default() -> Self {
        Fp128::POS_ZERO
    }
}

impl fmt::Debug for Fp128 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let class = self.classify_from_fields();
        let sign = if self.sign == 0 { '+' } else { '-' };
        match class {
            FpClass::Zero => write!(f, "Fp128({sign}0)"),
            FpClass::Infinity => write!(f, "Fp128({sign}inf)"),
            FpClass::Nan => write!(f, "Fp128(nan[{:08x}{:08x}{:08x}{:08x}])", self.limbs[3], self.limbs[2], self.limbs[1], self.limbs[0]),
            FpClass::Normal | FpClass::Subnormal => write!(
                f,
                "Fp128({}{{mant=[{:08x},{:08x},{:08x},{:08x}], exp={}, class={:?}}})",
                sign, self.limbs[3], self.limbs[2], self.limbs[1], self.limbs[0], self.exp, class
            ),
        }
    }
}

// `PartialEq` and `PartialOrd` follow IEEE 754 (a NaN equals nothing, and
// the two zeros are equal); they are in `cmp.rs`.

impl core::hash::Hash for Fp128 {
    /// Equal values hash equally: the zeros of either sign are one value to
    /// `==`, so a zero hashes by its class alone. A NaN hashes by its fields,
    /// since `NaN != NaN` leaves no value to agree with.
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        state.write_u8(self.tag);
        if self.tag == FpClass::Zero as u8 {
            return;
        }
        state.write_u8(self.sign);
        state.write_i32(self.exp);
        for limb in self.limbs {
            state.write_u32(limb);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_classify_correctly() {
        assert_eq!(Fp128::POS_ZERO.classify(), FpClass::Zero);
        assert_eq!(Fp128::NEG_ZERO.classify(), FpClass::Zero);
        assert_eq!(Fp128::INFINITY.classify(), FpClass::Infinity);
        assert_eq!(Fp128::NEG_INFINITY.classify(), FpClass::Infinity);
        assert_eq!(Fp128::NAN.classify(), FpClass::Nan);
        assert_eq!(Fp128::ONE.classify(), FpClass::Normal);
        assert_eq!(Fp128::TWO.classify(), FpClass::Normal);
        assert_eq!(Fp128::MIN_POSITIVE_NORMAL.classify(), FpClass::Normal);
        assert_eq!(Fp128::MAX.classify(), FpClass::Normal);
        assert_eq!(Fp128::MIN_POSITIVE_SUBNORMAL.classify(), FpClass::Subnormal);
    }

    #[test]
    fn neg_flips_the_sign_and_keeps_the_class() {
        assert_eq!(Fp128::ONE.neg().sign, 1);
        assert_eq!(Fp128::ONE.neg().classify(), FpClass::Normal);
        assert_eq!(Fp128::INFINITY.neg().to_u128_bits(), Fp128::NEG_INFINITY.to_u128_bits());
        assert_eq!(Fp128::NAN.neg().classify(), FpClass::Nan);
        assert_eq!(Fp128::NEG_INFINITY.abs().to_u128_bits(), Fp128::INFINITY.to_u128_bits());
    }

    #[test]
    fn the_struct_is_24_bytes_with_the_leading_bit_at_112() {
        assert_eq!(core::mem::size_of::<Fp128>(), 24);
        assert_eq!(Fp128::ONE.limbs[3], 1 << 16);
        assert_eq!(Fp128::ONE.exp, FP128_BIAS);
        assert_eq!(Fp128::from_parts_auto([0, 0, 0, 1 << 16], FP128_BIAS, 0).classify(), FpClass::Normal);
    }
}
