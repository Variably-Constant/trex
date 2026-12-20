//! Round to nearest, ties to even: the one rounding the port supports.
//!
//! IEEE 754's rounding to nearest reads three bits past the last one kept:
//! the guard (the first bit dropped), the round bit (the second) and the
//! sticky bit (any bit below that). It needs only whether the round or the
//! sticky bit is set, so the kernels carry the guard and a flag for the
//! rest. The value is rounded up when the guard is set and either the rest
//! or the last kept bit is: a tie goes to the even neighbor.

/// Whether the kept value is rounded up one unit in the last place.
#[inline]
pub const fn should_round_up(guard: bool, tail_nonzero: bool, lsb: bool) -> bool {
    guard && (tail_nonzero | lsb)
}

/// `m` rounded, with `dropped` the `shift` bits shifted off it, bit
/// `shift - 1` the guard; and whether the increment carried out of the top
/// bit, which the caller handles by shifting right and raising the exponent.
#[inline]
pub fn apply_rne_u128(m: u128, dropped: u128, shift: u32) -> (u128, bool) {
    debug_assert!((1..=128).contains(&shift), "shift must be from 1 to 128 (got {shift})");
    let g_pos = shift - 1;
    let guard = ((dropped >> g_pos) & 1) != 0;
    let tail_mask = if g_pos == 0 { 0 } else { (1u128 << g_pos) - 1 };
    let tail_nonzero = (dropped & tail_mask) != 0;
    let lsb = (m & 1) != 0;
    if should_round_up(guard, tail_nonzero, lsb) { m.overflowing_add(1) } else { (m, false) }
}

/// `hi` rounded with `lo` as the bits after it, the guard its top bit; and
/// whether `hi` carried out.
#[inline]
pub fn round_wide_discard_lo(hi: u128, lo: u128) -> (u128, bool) {
    let guard = (lo >> 127) & 1 != 0;
    let tail_nonzero = (lo & ((1u128 << 127) - 1)) != 0;
    let lsb = (hi & 1) != 0;
    if should_round_up(guard, tail_nonzero, lsb) { hi.overflowing_add(1) } else { (hi, false) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_takes_the_nearest_and_a_tie_the_even() {
        assert!(!should_round_up(false, true, true));
        assert!(should_round_up(true, true, false));
        assert!(!should_round_up(true, false, false));
        assert!(should_round_up(true, false, true));
        assert_eq!(apply_rne_u128(0b100, 1, 1), (0b100, false));
        assert_eq!(apply_rne_u128(0b101, 1, 1), (0b110, false));
        assert_eq!(apply_rne_u128(0xFF, 0b1011, 4), (0x100, false));
        assert_eq!(apply_rne_u128(u128::MAX, u128::MAX, 128), (0, true));
        assert_eq!(round_wide_discard_lo(0, 1u128 << 127), (0, false));
        assert_eq!(round_wide_discard_lo(1, 1u128 << 127), (2, false));
        assert_eq!(round_wide_discard_lo(5, (1u128 << 127) - 1), (5, false));
        assert_eq!(round_wide_discard_lo(u128::MAX, u128::MAX), (0, true));
    }
}
