//! Sums of `f32` values that come out the same whatever order the values are
//! added in.
//!
//! An `f32` add rounds its result to 24 bits. Adding the same values in
//! another order rounds them at other places, so the totals differ: magnitude's
//! total energy added in token order is 0.42% off the exact sum on 16 MB of
//! code. The sums here hold each value as an integer, so any grouping of the
//! same values gives the same sum, and the sum is rounded once, when it is
//! read. That is what lets a reading made of them fold: the reading of two
//! spans placed end to end is the join of their readings, in any bracketing.
//!
//! [`ExactSum`] holds any `f32` without rounding, and the square of any `f32`
//! a reading of tokens holds, so the variance of equal values is zero at any
//! count. [`FixedSum`] is cheaper and holds a value rounded once to a fixed
//! number of binary places, for a reading whose values have a known bound.
//! [`ExactSum64`] holds any `f64` without rounding, in more words, and the
//! `f64` square of one.

/// The flags of the values that are not finite numbers, kept beside a sum so it
/// reads as an `f32` sum of them would: infinity of one sign, or not a number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct Specials(u8);

impl Specials {
    const POSITIVE: u8 = 1;
    const NEGATIVE: u8 = 2;
    const NOT_A_NUMBER: u8 = 4;

    /// The flag of `value`, which is not finite.
    fn of(value: f32) -> Specials {
        Self::of_f64(f64::from(value))
    }

    /// The flag of the `f64` `value`, which is not finite.
    fn of_f64(value: f64) -> Specials {
        Specials(if value.is_nan() {
            Self::NOT_A_NUMBER
        } else if value > 0.0 {
            Self::POSITIVE
        } else {
            Self::NEGATIVE
        })
    }

    /// What a sum holding these values reads as, where it holds any:
    /// infinities of both signs, or a value that is not a number, read as not
    /// a number, as an `f32` sum of them does.
    fn value(self) -> Option<f64> {
        match self.0 {
            0 => None,
            Self::POSITIVE => Some(f64::INFINITY),
            Self::NEGATIVE => Some(f64::NEG_INFINITY),
            _ => Some(f64::NAN),
        }
    }
}

/// A sum of `f32` values held exactly: the sum times 2^149 as a 320-bit
/// two's-complement integer, so every finite `f32` adds in without rounding
/// and two sums join by adding their words. It reads as the exact sum rounded
/// once to the nearest `f64`, a tie to the even one.
///
/// An `f32` is a 24-bit integer times a power of two from 2^-149 to 2^104, so
/// 277 bits hold any one of them, and the 43 bits left hold the carries of
/// more values than any input holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ExactSum {
    words: [u64; 5],
    specials: Specials,
}

impl ExactSum {
    /// The sum of `value` alone.
    #[must_use]
    pub fn of(value: f32) -> ExactSum {
        let mut sum = ExactSum::default();
        sum.add(value);
        sum
    }

    /// Add `value`.
    pub fn add(&mut self, value: f32) {
        if value == 0.0 {
            return;
        }
        if !value.is_finite() {
            self.specials.0 |= Specials::of(value).0;
            return;
        }
        let bits = value.to_bits();
        let exponent = (bits >> 23) & 0xff;
        let fraction = u64::from(bits & 0x7f_ffff);
        // The value is `mantissa * 2^(shift - 149)`; a subnormal has no hidden
        // bit.
        let (mantissa, shift) = if exponent == 0 { (fraction, 0) } else { (fraction | 0x80_0000, exponent - 1) };
        let wide = u128::from(mantissa) << (shift % 64);
        let at = (shift / 64) as usize;
        if bits >> 31 == 0 {
            self.add_wide(wide, at);
        } else {
            let parts = [wide as u64, (wide >> 64) as u64];
            let mut borrow = false;
            for (k, word) in self.words.iter_mut().enumerate().skip(at) {
                let part = parts.get(k - at).copied().unwrap_or(0);
                let (diff, under_part) = word.overflowing_sub(part);
                let (diff, under_borrow) = diff.overflowing_sub(u64::from(borrow));
                *word = diff;
                borrow = under_part || under_borrow;
                if !borrow && k > at {
                    break;
                }
            }
        }
    }

    /// Add `wide` at word `at`, carrying as far as it goes.
    fn add_wide(&mut self, wide: u128, at: usize) {
        let parts = [wide as u64, (wide >> 64) as u64];
        let mut carry = false;
        for (k, word) in self.words.iter_mut().enumerate().skip(at) {
            let part = parts.get(k - at).copied().unwrap_or(0);
            let (sum, over_part) = word.overflowing_add(part);
            let (sum, over_carry) = sum.overflowing_add(u64::from(carry));
            *word = sum;
            carry = over_part || over_carry;
            if !carry && k > at {
                break;
            }
        }
    }

    /// The sum of the square of `value` alone.
    #[must_use]
    pub fn of_square(value: f32) -> ExactSum {
        let mut sum = ExactSum::default();
        sum.add_square(value);
        sum
    }

    /// Add the square of `value`, held exactly from 2^-51 up to 2^64. A smaller
    /// value's square rounds once at 2^-149, and a larger one's is the `f32`
    /// square, which is infinite from 2^64 up.
    pub fn add_square(&mut self, value: f32) {
        if value == 0.0 {
            return;
        }
        let magnitude = value.abs();
        if magnitude.is_nan() || magnitude >= SQUARE_HELD_BELOW {
            self.add(value * value);
            return;
        }
        let bits = magnitude.to_bits();
        let exponent = bits >> 23;
        let fraction = u128::from(bits & 0x7f_ffff);
        let (mantissa, shift) = if exponent == 0 { (fraction, 0i32) } else { (fraction | 0x80_0000, exponent as i32 - 1) };
        // The square is `mantissa^2 * 2^(2 * shift - 298)`, so in the sum's
        // units of 2^-149 it is the 48-bit `mantissa^2` at this place.
        let square = mantissa * mantissa;
        let place = 2 * shift - 149;
        if place >= 0 {
            self.add_wide(square << (place % 64), (place / 64) as usize);
        } else {
            let s = (-place).min(100);
            let (kept, rest, half) = (square >> s, square & ((1u128 << s) - 1), 1u128 << (s - 1));
            self.add_wide(kept + u128::from(rest > half || (rest == half && kept & 1 == 1)), 0);
        }
    }

    /// The variance of `count` values, given their sum and the sum of their
    /// squares, worked out in integers as `count * squares - sum^2` over
    /// `count^2`, so it is zero exactly where the values are all equal.
    #[must_use]
    pub fn variance_of(sum: &ExactSum, squares: &ExactSum, count: u32) -> f64 {
        if count == 0 {
            return 0.0;
        }
        let n = f64::from(count);
        if sum.specials.0 != 0 || squares.specials.0 != 0 {
            let mean = sum.value() / n;
            return (squares.value() / n - mean * mean).max(0.0);
        }
        // `sum` in words, its sign dropped, since only its square is read.
        let mut held = sum.words;
        if held[4] >> 63 == 1 {
            let mut carry = true;
            for word in &mut held {
                let (next, over) = (!*word).overflowing_add(u64::from(carry));
                *word = next;
                carry = over;
            }
        }
        // `sum^2`, in units of 2^-298.
        let mut square = [0u64; 10];
        for (i, &a) in held.iter().enumerate() {
            if a == 0 {
                continue;
            }
            let mut carry = 0u128;
            for (j, &b) in held.iter().enumerate() {
                let next = u128::from(a) * u128::from(b) + u128::from(square[i + j]) + carry;
                square[i + j] = next as u64;
                carry = next >> 64;
            }
            square[i + 5] = square[i + 5].wrapping_add(carry as u64);
        }
        // `count * squares`, in units of 2^-149, then moved to units of 2^-298:
        // 149 places is two words and 21 bits.
        let mut scaled = [0u64; 6];
        let mut carry = 0u128;
        for (k, &word) in squares.words.iter().enumerate() {
            let next = u128::from(word) * u128::from(count) + carry;
            scaled[k] = next as u64;
            carry = next >> 64;
        }
        scaled[5] = carry as u64;
        let mut moved = [0u64; 10];
        for (k, &word) in scaled.iter().enumerate() {
            moved[k + 2] |= word << 21;
            moved[k + 3] |= word >> 43;
        }
        // The difference, which is not negative unless a square was rounded.
        let mut gap = [0u64; 10];
        let mut borrow = false;
        for k in 0..10 {
            let (next, under_part) = moved[k].overflowing_sub(square[k]);
            let (next, under_borrow) = next.overflowing_sub(u64::from(borrow));
            gap[k] = next;
            borrow = under_part || under_borrow;
        }
        if borrow {
            return 0.0;
        }
        rounded_once(&gap, -298) / n / n
    }

    /// The sum of this sum's values and `later`'s.
    #[must_use]
    pub fn join(&self, later: &ExactSum) -> ExactSum {
        let mut words = [0u64; 5];
        let mut carry = false;
        for (k, word) in words.iter_mut().enumerate() {
            let (sum, over_word) = self.words[k].overflowing_add(later.words[k]);
            let (sum, over_carry) = sum.overflowing_add(u64::from(carry));
            *word = sum;
            carry = over_word || over_carry;
        }
        ExactSum { words, specials: Specials(self.specials.0 | later.specials.0) }
    }

    /// The exact sum rounded once to the nearest `f64`, a tie to the even
    /// one. A sum holding an infinity reads as it, and one holding infinities
    /// of both signs or a value that is not a number reads as not a number.
    #[must_use]
    pub fn value(&self) -> f64 {
        if let Some(special) = self.specials.value() {
            return special;
        }
        let negative = self.words[4] >> 63 == 1;
        let mut magnitude = self.words;
        if negative {
            let mut carry = true;
            for word in &mut magnitude {
                let (sum, over) = (!*word).overflowing_add(u64::from(carry));
                *word = sum;
                carry = over;
            }
        }
        let unsigned = rounded_once(&magnitude, -149);
        if negative { -unsigned } else { unsigned }
    }
}

/// A sum of `f32` values each rounded once to `PLACES` binary places, held as
/// an `i128`, so any grouping of the same values gives the same sum. Cheaper
/// than [`ExactSum`], it suits a reading whose values have a known bound: a
/// sum must stay under `2^(127 - PLACES)`, and a value is held exactly where
/// its last bit is at `2^-PLACES` or above. It reads as the sum rounded once to
/// the nearest `f64`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FixedSum<const PLACES: u32> {
    sum: i128,
    specials: Specials,
}

impl<const PLACES: u32> FixedSum<PLACES> {
    /// The sum of `value` alone.
    #[must_use]
    pub fn of(value: f32) -> Self {
        let mut sum = Self::default();
        sum.add(value);
        sum
    }

    /// Add `value`, rounded to the nearest multiple of `2^-PLACES`, a tie to
    /// the even one.
    pub fn add(&mut self, value: f32) {
        if value == 0.0 {
            return;
        }
        if !value.is_finite() {
            self.specials.0 |= Specials::of(value).0;
            return;
        }
        self.sum += fixed(value, PLACES);
    }

    /// The sum of this sum's values and `later`'s.
    #[must_use]
    pub fn join(&self, later: &Self) -> Self {
        FixedSum { sum: self.sum + later.sum, specials: Specials(self.specials.0 | later.specials.0) }
    }

    /// The sum rounded once to the nearest `f64`, a tie to the even one. A sum
    /// holding an infinity reads as it, and one holding infinities of both
    /// signs or a value that is not a number reads as not a number.
    #[must_use]
    pub fn value(&self) -> f64 {
        if let Some(special) = self.specials.value() {
            return special;
        }
        if self.sum == 0 {
            return 0.0;
        }
        self.sum as f64 * power_of_two(-(PLACES as i32))
    }
}

/// How many words [`ExactSum64`] holds: an `f64` is a 53-bit integer times a
/// power of two from 2^-1074 to 2^971, so 2,098 bits hold any one of them,
/// and the bits past those hold the carries of more values than any input
/// holds.
const WORDS_64: usize = 34;

/// A sum of `f64` values held exactly: the sum times 2^1074 as a 2,176-bit
/// two's-complement integer, so every finite `f64` adds in without rounding
/// and two sums join by adding their words. It reads as the exact sum rounded
/// once to the nearest `f64`, a tie to the even one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ExactSum64 {
    words: [u64; WORDS_64],
    specials: Specials,
}

impl Default for ExactSum64 {
    fn default() -> Self {
        ExactSum64 { words: [0; WORDS_64], specials: Specials::default() }
    }
}

impl ExactSum64 {
    /// The sum of `value` alone.
    #[must_use]
    pub fn of(value: f64) -> ExactSum64 {
        let mut sum = ExactSum64::default();
        sum.add(value);
        sum
    }

    /// Add `value`.
    pub fn add(&mut self, value: f64) {
        if value == 0.0 {
            return;
        }
        if !value.is_finite() {
            self.specials.0 |= Specials::of_f64(value).0;
            return;
        }
        let bits = value.to_bits();
        let exponent = (bits >> 52) & 0x7ff;
        let fraction = bits & ((1 << 52) - 1);
        // The value is `mantissa * 2^(shift - 1074)`; a subnormal has no hidden
        // bit.
        let (mantissa, shift) = if exponent == 0 { (fraction, 0) } else { (fraction | (1 << 52), exponent - 1) };
        let wide = u128::from(mantissa) << (shift % 64);
        let parts = [wide as u64, (wide >> 64) as u64];
        let at = (shift / 64) as usize;
        if bits >> 63 == 0 {
            add_at(&mut self.words, parts, at);
        } else {
            take_at(&mut self.words, parts, at);
        }
    }

    /// Add the square of `value`, the `f64` square rounded once: a value whose
    /// square is finite adds that square, and a larger one adds an infinity.
    pub fn add_square(&mut self, value: f64) {
        self.add(value * value);
    }

    /// The sum of this sum's values and `later`'s.
    #[must_use]
    pub fn join(&self, later: &ExactSum64) -> ExactSum64 {
        let mut words = [0u64; WORDS_64];
        let mut carry = false;
        for (k, word) in words.iter_mut().enumerate() {
            let (sum, over_word) = self.words[k].overflowing_add(later.words[k]);
            let (sum, over_carry) = sum.overflowing_add(u64::from(carry));
            *word = sum;
            carry = over_word || over_carry;
        }
        ExactSum64 { words, specials: Specials(self.specials.0 | later.specials.0) }
    }

    /// The exact sum rounded once to the nearest `f64`, a tie to the even
    /// one. A sum holding an infinity reads as it, and one holding infinities
    /// of both signs or a value that is not a number reads as not a number.
    #[must_use]
    pub fn value(&self) -> f64 {
        if let Some(special) = self.specials.value() {
            return special;
        }
        let negative = self.words[WORDS_64 - 1] >> 63 == 1;
        let mut magnitude = self.words;
        if negative {
            let mut carry = true;
            for word in &mut magnitude {
                let (sum, over) = (!*word).overflowing_add(u64::from(carry));
                *word = sum;
                carry = over;
            }
        }
        let unsigned = nearest_f64(&magnitude);
        if negative { -unsigned } else { unsigned }
    }
}

/// Adds `parts`, a 128-bit value as two words, low first, at word `at` of
/// `words`, carrying as far as it goes.
fn add_at(words: &mut [u64], parts: [u64; 2], at: usize) {
    let mut carry = false;
    for (k, word) in words.iter_mut().enumerate().skip(at) {
        let part = if k - at < 2 { parts[k - at] } else { 0 };
        let (sum, over_part) = word.overflowing_add(part);
        let (sum, over_carry) = sum.overflowing_add(u64::from(carry));
        *word = sum;
        carry = over_part || over_carry;
        if !carry && k > at {
            break;
        }
    }
}

/// Takes `parts`, a 128-bit value as two words, low first, away at word `at`
/// of `words`, borrowing as far as it goes.
fn take_at(words: &mut [u64], parts: [u64; 2], at: usize) {
    let mut borrow = false;
    for (k, word) in words.iter_mut().enumerate().skip(at) {
        let part = if k - at < 2 { parts[k - at] } else { 0 };
        let (diff, under_part) = word.overflowing_sub(part);
        let (diff, under_borrow) = diff.overflowing_sub(u64::from(borrow));
        *word = diff;
        borrow = under_part || under_borrow;
        if !borrow && k > at {
            break;
        }
    }
}

/// The 64 bits of `words`, lowest word first, from bit `at` up, the bits past
/// the last word read as zeros.
fn bits_at(words: &[u64], at: usize) -> u64 {
    let (word, bit) = (at / 64, at % 64);
    let low = words[word] >> bit;
    if bit == 0 {
        return low;
    }
    match words.get(word + 1) {
        Some(&next) => low | (next << (64 - bit)),
        None => low,
    }
}

/// The integer in `words`, lowest word first, times 2^-1074, rounded once to
/// the nearest `f64`, a tie to the even one: an integer under 2^53 is an
/// `f64`'s own bits, a subnormal or one of the least normals, and a larger
/// one keeps its highest 53 bits, rounded by the bits below them.
fn nearest_f64(words: &[u64]) -> f64 {
    let Some(top) = (0..words.len()).rev().find(|&k| words[k] != 0) else { return 0.0 };
    let high = top * 64 + 63 - words[top].leading_zeros() as usize;
    if high < 53 {
        return f64::from_bits(words[0]);
    }
    let shift = high - 52;
    let kept = bits_at(words, shift) & ((1u64 << 53) - 1);
    let half = shift - 1;
    let round = (words[half / 64] >> (half % 64)) & 1 == 1;
    let below = words[..half / 64].iter().any(|&word| word != 0) || words[half / 64] & ((1u64 << (half % 64)) - 1) != 0;
    let mut mantissa = kept + u64::from(round && (below || kept & 1 == 1));
    // The value is `mantissa * 2^(shift - 1074)`, so its exponent field is
    // `shift + 1`; a carry out of the top bit moves it up one.
    let mut exponent = shift as u64 + 1;
    if mantissa >> 53 == 1 {
        mantissa >>= 1;
        exponent += 1;
    }
    if exponent >= 0x7ff {
        return f64::INFINITY;
    }
    f64::from_bits((exponent << 52) | (mantissa & ((1u64 << 52) - 1)))
}

/// `2^power` as an `f64`, for a power a normal `f64` holds.
fn power_of_two(power: i32) -> f64 {
    f64::from_bits(((power + 1023) as u64) << 52)
}

/// The value at or above which [`ExactSum::add_square`] takes the `f32` square:
/// 2^64, whose `f32` square is infinite.
const SQUARE_HELD_BELOW: f32 = 18_446_744_073_709_551_616.0;

/// The integer in `words`, lowest word first, times `2^scale`, rounded once to
/// the nearest `f64`, a tie to the even one.
fn rounded_once(words: &[u64], scale: i32) -> f64 {
    let Some(top) = (0..words.len()).rev().find(|&k| words[k] != 0) else { return 0.0 };
    let high = top * 64 + 63 - words[top].leading_zeros() as usize;
    // The 64 bits from the highest set bit down, with every bit below them
    // folded into the lowest one, round to an `f64` as the whole does: the
    // folded bit is below the rounding place and only breaks a tie.
    let (window, below) = if high < 64 {
        (words[0], false)
    } else {
        let shift = high - 63;
        let (word, bit) = (shift / 64, shift % 64);
        let low = words[word] >> bit;
        let window = if bit == 0 { low } else { low | (words.get(word + 1).copied().unwrap_or(0) << (64 - bit)) };
        let below = words[..word].iter().any(|&w| w != 0) || (bit > 0 && words[word] & ((1u64 << bit) - 1) != 0);
        (window, below)
    };
    (window | u64::from(below)) as f64 * power_of_two(high.saturating_sub(63) as i32 + scale)
}

/// `value * 2^places` rounded once to the nearest integer, a tie to the even
/// one.
fn fixed(value: f32, places: u32) -> i128 {
    let bits = value.to_bits();
    let exponent = ((bits >> 23) & 0xff) as i32;
    let fraction = i128::from(bits & 0x7f_ffff);
    // The value is `mantissa * 2^power`; a subnormal has no hidden bit.
    let (mantissa, power) = if exponent == 0 { (fraction, -149) } else { (fraction | 0x80_0000, exponent - 150) };
    let shift = power + places as i32;
    let magnitude = if shift >= 0 {
        mantissa << shift
    } else if shift > -25 {
        let s = -shift;
        let (kept, rest, half) = (mantissa >> s, mantissa & ((1 << s) - 1), 1i128 << (s - 1));
        kept + i128::from(rest > half || (rest == half && kept & 1 == 1))
    } else {
        // Under half a unit, which rounds to nothing.
        0
    };
    if bits >> 31 == 1 { -magnitude } else { magnitude }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values of every sign and size an `f32` takes: zero and its negative,
    /// subnormals, values near one, and values near the largest.
    fn values(n: usize, seed: u64) -> Vec<f32> {
        let mut state = seed;
        (0..n)
            .map(|k| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let bits = (state >> 32) as u32;
                match k % 7 {
                    0 => f32::from_bits(bits & 0x807f_ffff),
                    1 => f32::from_bits(bits & 0x3f7f_ffff | 0x3f00_0000),
                    2 => -f32::from_bits(bits & 0x3fff_ffff),
                    3 => f32::from_bits(bits & 0x7f7f_ffff),
                    _ => f32::from_bits(bits & 0x7fff_ffff).min(1e30) * if bits & 1 == 0 { 1.0 } else { -1.0 },
                }
            })
            .filter(|v| v.is_finite())
            .collect()
    }

    /// Any grouping of the same values gives the same exact sum: in order, in
    /// reverse, in pairs, and in groupings a seed picks.
    #[test]
    fn an_exact_sum_is_the_same_in_any_grouping() {
        let all = values(3_000, 9);
        let whole = all.iter().fold(ExactSum::default(), |mut s, &v| {
            s.add(v);
            s
        });
        let reverse = all.iter().rev().fold(ExactSum::default(), |mut s, &v| {
            s.add(v);
            s
        });
        assert_eq!(whole, reverse);
        let mut parts: Vec<ExactSum> = all.iter().map(|&v| ExactSum::of(v)).collect();
        while parts.len() > 1 {
            parts = parts.chunks(2).map(|pair| pair[1..].iter().fold(pair[0], |s, next| s.join(next))).collect();
        }
        assert_eq!(parts[0], whole);
        let mut state = 3u64;
        for _ in 0..20 {
            let mut order: Vec<usize> = (0..all.len()).collect();
            for i in (1..order.len()).rev() {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                order.swap(i, (state >> 33) as usize % (i + 1));
            }
            let shuffled = order.iter().fold(ExactSum::default(), |mut s, &i| {
                s.add(all[i]);
                s
            });
            assert_eq!(shuffled, whole);
        }
    }

    /// The exact sum reads as the true sum rounded once: a few values a
    /// double adds without rounding, cancellation down to the smallest
    /// subnormal, and a tie broken by a bit far below it.
    #[test]
    fn an_exact_sum_reads_the_true_sum_rounded_once() {
        // Values a double adds without rounding, so their double sum is exact.
        let small = [1.5f32, 2.25, -0.125, 1024.0, 3.0e-3];
        let summed = small.iter().fold(ExactSum::default(), |mut s, &v| {
            s.add(v);
            s
        });
        assert_eq!(summed.value(), small.iter().map(|&v| f64::from(v)).sum::<f64>());
        let tiny = f32::from_bits(1);
        let mut cancel = ExactSum::of(1.0e30);
        cancel.add(tiny);
        cancel.add(-1.0e30);
        assert_eq!(cancel.value(), f64::from(tiny), "a huge value and its negative leave the smallest subnormal");
        // 2^53 + 1 + 2^-149: the 1 alone is a tie between two doubles, and the
        // smallest subnormal far below it rounds the sum up.
        let mut tie = ExactSum::of(9_007_199_254_740_992.0);
        tie.add(1.0);
        assert_eq!(tie.value(), 9_007_199_254_740_992.0, "a tie rounds to the even double");
        tie.add(tiny);
        assert_eq!(tie.value(), 9_007_199_254_740_994.0, "a bit far below the tie breaks it upward");
        assert_eq!(ExactSum::default().value(), 0.0);
        let mut negative = ExactSum::of(-3.5);
        negative.add(-0.25);
        assert_eq!(negative.value(), -3.75);
    }

    /// A square is held exactly, so the variance of equal values is zero at
    /// any count, and of unequal ones is what a double works out for values it
    /// holds without rounding.
    #[test]
    fn the_variance_from_exact_squares_is_zero_exactly_where_the_values_are_equal() {
        for value in [3.0f32, 0.1, 2.30103, 1.0e-7, 1234.567, -7.25, 9.0e18] {
            for count in [1u32, 2, 3, 7, 33, 1000, 100_000] {
                let (mut sum, mut squares) = (ExactSum::default(), ExactSum::default());
                for _ in 0..count {
                    sum.add(value);
                    squares.add_square(value);
                }
                assert_eq!(ExactSum::variance_of(&sum, &squares, count), 0.0, "{count} of {value}");
            }
        }
        let values = [1.5f32, 2.5, 4.0, -1.0];
        let (mut sum, mut squares) = (ExactSum::default(), ExactSum::default());
        for &v in &values {
            sum.add(v);
            squares.add_square(v);
        }
        let mean = values.iter().map(|&v| f64::from(v)).sum::<f64>() / 4.0;
        let want = values.iter().map(|&v| (f64::from(v) - mean).powi(2)).sum::<f64>() / 4.0;
        assert_eq!(ExactSum::variance_of(&sum, &squares, 4), want);
        assert_eq!(ExactSum::of_square(3.0).value(), 9.0);
        assert_eq!(ExactSum::of_square(-0.5).value(), 0.25);
        assert_eq!(ExactSum::of_square(1.0e30).value(), f64::INFINITY, "the f32 square overflows, as it did");
    }

    /// An infinite or not-a-number value reads through the sum as an `f32`
    /// sum of it would, and joins the same way.
    #[test]
    fn values_that_are_not_finite_read_as_an_f32_sum_of_them_does() {
        let mut up = ExactSum::of(1.0);
        up.add(f32::INFINITY);
        assert_eq!(up.value(), f64::INFINITY);
        let down = ExactSum::of(f32::NEG_INFINITY);
        assert!(up.join(&down).value().is_nan());
        assert!(ExactSum::of(f32::NAN).value().is_nan());
        let mut fixed = FixedSum::<96>::of(0.5);
        fixed.add(f32::INFINITY);
        assert_eq!(fixed.value(), f64::INFINITY);
        assert!(fixed.join(&FixedSum::of(f32::NEG_INFINITY)).value().is_nan());
    }

    /// A fixed-point sum is the same in any grouping, holds a value whose
    /// last bit is at its places exactly, and rounds a smaller one to the
    /// nearest multiple of its places, a tie to the even one.
    #[test]
    fn a_fixed_sum_is_the_same_in_any_grouping_and_rounds_once() {
        // Values from 0 to 1, none under 2^-73, which 96 places hold exactly.
        let floor = f32::from_bits(0x1b00_0000);
        let unit: Vec<f32> = values(3_000, 5).into_iter().map(|v| v.abs() % 1.0).filter(|&v| v == 0.0 || v >= floor).collect();
        assert!(unit.len() > 1_000, "enough values to group");
        let whole = unit.iter().fold(FixedSum::<96>::default(), |mut s, &v| {
            s.add(v);
            s
        });
        let mut parts: Vec<FixedSum<96>> = unit.iter().map(|&v| FixedSum::of(v)).collect();
        while parts.len() > 1 {
            parts = parts.chunks(2).map(|pair| pair[1..].iter().fold(pair[0], |s, next| s.join(next))).collect();
        }
        assert_eq!(parts[0], whole);
        let exact = unit.iter().fold(ExactSum::default(), |mut s, &v| {
            s.add(v);
            s
        });
        assert_eq!(whole.value(), exact.value(), "values from 2^-73 up are held exactly at 96 places");
        assert_eq!(FixedSum::<2>::of(0.375).value(), 0.5, "0.375 is a tie at two places, and rounds to the even quarter");
        assert_eq!(FixedSum::<2>::of(0.625).value(), 0.5, "and 0.625 to the even one below it");
        assert_eq!(FixedSum::<2>::of(0.7).value(), 0.75);
        assert_eq!(FixedSum::<2>::of(-0.7).value(), -0.75);
        assert_eq!(FixedSum::<2>::of(0.1).value(), 0.0, "under half a unit rounds to nothing");
    }

    /// `f64` values of every sign and size: zero and its negative,
    /// subnormals, values near one, and values near the largest.
    fn doubles(n: usize, seed: u64) -> Vec<f64> {
        let mut state = seed;
        (0..n)
            .map(|k| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let bits = state;
                match k % 5 {
                    0 => f64::from_bits(bits & 0x800f_ffff_ffff_ffff),
                    1 => f64::from_bits(bits & 0x3fef_ffff_ffff_ffff | 0x3fe0_0000_0000_0000),
                    2 => -f64::from_bits(bits & 0x3fff_ffff_ffff_ffff),
                    3 => f64::from_bits(bits & 0x7fef_ffff_ffff_ffff) / 4.0,
                    _ => f64::from_bits(bits & 0x7fff_ffff_ffff_ffff).min(1e300) * if bits & 1 == 0 { 1.0 } else { -1.0 },
                }
            })
            .filter(|v| v.is_finite())
            .collect()
    }

    /// Any grouping of the same `f64` values gives the same exact sum, and the
    /// sum reads as the true sum rounded once: values a double adds without
    /// rounding, cancellation down to the smallest subnormal, a tie broken by
    /// a bit far below it, and a sum past the largest double.
    #[test]
    fn an_exact_sum_of_doubles_is_the_same_in_any_grouping_and_reads_rounded_once() {
        fn sum_of(values: impl Iterator<Item = f64>) -> ExactSum64 {
            values.fold(ExactSum64::default(), |mut s, v| {
                s.add(v);
                s
            })
        }
        let all = doubles(3_000, 11);
        let whole = sum_of(all.iter().copied());
        assert_eq!(sum_of(all.iter().rev().copied()), whole);
        let mut parts: Vec<ExactSum64> = all.iter().map(|&v| ExactSum64::of(v)).collect();
        while parts.len() > 1 {
            parts = parts.chunks(2).map(|pair| pair[1..].iter().fold(pair[0], |s, next| s.join(next))).collect();
        }
        assert_eq!(parts[0], whole);
        // Values a double adds without rounding, so their double sum is exact.
        let small = [1.5f64, 2.25, -0.125, 1024.0, 0.0625, 1.0e10];
        assert_eq!(sum_of(small.iter().copied()).value(), small.iter().sum::<f64>());
        let tiny = f64::from_bits(1);
        let mut cancel = ExactSum64::of(1.0e300);
        cancel.add(tiny);
        cancel.add(-1.0e300);
        assert_eq!(cancel.value(), tiny, "a huge value and its negative leave the smallest subnormal");
        let mut least_normal = ExactSum64::of(f64::MIN_POSITIVE / 2.0);
        least_normal.add(f64::MIN_POSITIVE / 2.0);
        assert_eq!(least_normal.value(), f64::MIN_POSITIVE, "two halves of the least normal make it");
        // 2^53 + 1 + 2^-1074: the 1 alone is a tie between two doubles, and the
        // smallest subnormal far below it rounds the sum up.
        let mut tie = ExactSum64::of(9_007_199_254_740_992.0);
        tie.add(1.0);
        assert_eq!(tie.value(), 9_007_199_254_740_992.0, "a tie rounds to the even double");
        tie.add(tiny);
        assert_eq!(tie.value(), 9_007_199_254_740_994.0, "a bit far below the tie breaks it upward");
        let mut past = ExactSum64::of(f64::MAX);
        past.add(f64::MAX);
        assert_eq!(past.value(), f64::INFINITY, "a sum past the largest double reads as an infinity");
        let mut negative = ExactSum64::of(-3.5);
        negative.add(-0.25);
        assert_eq!(negative.value(), -3.75);
        assert_eq!(ExactSum64::default().value(), 0.0);
        let mut squares = ExactSum64::default();
        squares.add_square(3.0);
        squares.add_square(-0.5);
        assert_eq!(squares.value(), 9.25);
        squares.add_square(1.0e200);
        assert_eq!(squares.value(), f64::INFINITY, "a square past the largest double is an infinity");
        let mut both = ExactSum64::of(f64::INFINITY);
        both.add(f64::NEG_INFINITY);
        assert!(both.value().is_nan(), "infinities of both signs read as not a number");
    }
}
