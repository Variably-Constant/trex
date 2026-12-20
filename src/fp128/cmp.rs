//! IEEE 754 order and equality for `Fp128`.
//!
//! `PartialEq`: `+0 == -0`, and a NaN equals nothing, itself included.
//! `PartialOrd`: a comparison with a NaN in it gives `None`.
//!
//! `Eq` is not implemented, since `NaN != NaN` breaks reflexivity, as for
//! `f64`. `total_cmp` is IEEE 754-2008's `totalOrder`, a total order even
//! over the NaNs, and `sort_key` is the integer that orders as it does.

use core::cmp::Ordering;

use crate::fp128::{Fp128, FpClass};

impl PartialEq for Fp128 {
    fn eq(&self, other: &Self) -> bool {
        let ca = self.classify_from_fields();
        let cb = other.classify_from_fields();
        if ca == FpClass::Nan || cb == FpClass::Nan {
            return false;
        }
        if ca == FpClass::Zero && cb == FpClass::Zero {
            return true;
        }
        self.sign == other.sign && self.exp == other.exp && self.limbs == other.limbs
    }
}

impl PartialOrd for Fp128 {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        let ca = self.classify_from_fields();
        let cb = other.classify_from_fields();
        if ca == FpClass::Nan || cb == FpClass::Nan {
            return None;
        }
        if ca == FpClass::Zero && cb == FpClass::Zero {
            return Some(Ordering::Equal);
        }
        match (self.sign, other.sign) {
            (0, 1) => return Some(Ordering::Greater),
            (1, 0) => return Some(Ordering::Less),
            _ => {}
        }
        let mag = cmp_magnitudes(self, other);
        Some(if self.sign == 0 { mag } else { mag.reverse() })
    }
}

/// The order of two values that are not NaNs by their magnitudes alone.
fn cmp_magnitudes(a: &Fp128, b: &Fp128) -> Ordering {
    let ca = a.classify_from_fields();
    let cb = b.classify_from_fields();
    match (ca, cb) {
        (FpClass::Infinity, FpClass::Infinity) => return Ordering::Equal,
        (FpClass::Infinity, _) => return Ordering::Greater,
        (_, FpClass::Infinity) => return Ordering::Less,
        _ => {}
    }
    match (ca, cb) {
        (FpClass::Zero, FpClass::Zero) => return Ordering::Equal,
        (FpClass::Zero, _) => return Ordering::Less,
        (_, FpClass::Zero) => return Ordering::Greater,
        _ => {}
    }
    // A subnormal's stored exponent is below any normal's, so the exponents
    // order a normal against a subnormal.
    match a.exp.cmp(&b.exp) {
        Ordering::Equal => {}
        ord => return ord,
    }
    for i in (0..4).rev() {
        match a.limbs[i].cmp(&b.limbs[i]) {
            Ordering::Equal => continue,
            ord => return ord,
        }
    }
    Ordering::Equal
}

/// IEEE 754-2008 `totalOrder`: -NaN < -infinity < ... < -0 < +0 < ... <
/// +infinity < +NaN, the NaNs among themselves by their payloads.
pub fn total_cmp(a: &Fp128, b: &Fp128) -> Ordering {
    sort_key(a).cmp(&sort_key(b))
}

/// The unsigned integer whose order is `totalOrder`'s: a positive value's
/// bits with the sign bit set, above every negative value, and a negative
/// value's bits inverted, so a larger magnitude sorts lower.
#[inline]
pub fn sort_key(x: &Fp128) -> u128 {
    let bits = x.to_u128_bits();
    let sign_mask = 1u128 << 127;
    if bits & sign_mask == 0 { bits | sign_mask } else { !bits }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zeros_are_equal_and_nans_are_not() {
        assert_eq!(Fp128::POS_ZERO, Fp128::NEG_ZERO);
        assert_ne!(Fp128::POS_ZERO.to_u128_bits(), Fp128::NEG_ZERO.to_u128_bits());
        assert_ne!(Fp128::NAN, Fp128::NAN);
        assert!(Fp128::NAN.partial_cmp(&Fp128::ONE).is_none());
    }

    #[test]
    fn values_order_and_the_sort_key_orders_alike() {
        let ordered = [Fp128::NEG_INFINITY, Fp128::TWO.neg(), Fp128::ONE.neg(), Fp128::NEG_ZERO, Fp128::MIN_POSITIVE_SUBNORMAL, Fp128::MIN_POSITIVE_NORMAL, Fp128::ONE, Fp128::TWO, Fp128::MAX, Fp128::INFINITY];
        for pair in ordered.windows(2) {
            assert!(pair[0] <= pair[1], "{:?} {:?}", pair[0], pair[1]);
            assert!(sort_key(&pair[0]) < sort_key(&pair[1]), "{:?} {:?}", pair[0], pair[1]);
        }
        assert_eq!(total_cmp(&Fp128::NEG_ZERO, &Fp128::POS_ZERO), Ordering::Less);
        assert_eq!(total_cmp(&Fp128::NAN.neg(), &Fp128::INFINITY), Ordering::Greater);
        assert_eq!(total_cmp(&Fp128::NAN, &Fp128::NEG_INFINITY), Ordering::Less);
    }
}
