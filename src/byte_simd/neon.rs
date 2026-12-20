//! The byte searches of the line commands on Advanced SIMD, the floor of every
//! arm64 CPU: sixteen bytes a step, each giving what its scalar reference in
//! the parent module gives.
//!
//! A compare leaves each of its sixteen lanes 0xFF or 0. [`nibbles`] narrows
//! them to four bits a byte in one 64-bit word, the low byte first, so the
//! first lane set is that word's trailing zeros over four and the lanes set
//! are its bits counted over four. Every function here that works on a vector
//! register enables Advanced SIMD by name, as a caller of its intrinsics must
//! even on a target that has it, so the parent module calls the bodies in
//! unsafe blocks where [`crate::isa::tier`] reports [`crate::isa::Tier::Neon`]:
//! the CPU's own report of the feature, which a cap of the rung turns off.
//!
//! The lexer's runs of word, space, other and digit bytes, as on x86-64 below
//! v3, and its checks for bytes beyond ASCII have no body here and run their
//! scalar forms on this rung: the lexer calls them a few times a line over a
//! few bytes each, and a token search lexed slower on an arm64 core with
//! sixteen-byte bodies for them than with none.

#![allow(unsafe_code)]

use core::arch::aarch64::{
    uint8x16_t, vaddlvq_u8, vandq_u8, vceqq_u8, vcgeq_u8, vcleq_u8, vdupq_n_u8, vget_lane_u64, vld1q_u8, vreinterpret_u64_u8,
    vreinterpretq_u16_u8, vshrn_n_u16, vsubq_u8,
};

/// The sixteen bytes of `block` in one register.
#[inline]
#[target_feature(enable = "neon")]
fn load(block: &[u8; 16]) -> uint8x16_t {
    // SAFETY: the load reads the sixteen bytes in `block`.
    unsafe { vld1q_u8(block.as_ptr()) }
}

/// The sixteen bytes of `b` from `at`, where it has that many.
#[inline]
#[target_feature(enable = "neon")]
fn load_at(b: &[u8], at: usize) -> Option<uint8x16_t> {
    let block = b.get(at..)?.first_chunk::<16>()?;
    Some(load(block))
}

/// The lanes of a compare, four bits a byte, the low byte first.
#[inline]
#[target_feature(enable = "neon")]
fn nibbles(lanes: uint8x16_t) -> u64 {
    vget_lane_u64::<0>(vreinterpret_u64_u8(vshrn_n_u16::<4>(vreinterpretq_u16_u8(lanes))))
}

/// The byte of the `k`th lane set in `mask`, a mask [`nibbles`] made, counting
/// from one at the low byte; `mask` has at least `k` lanes set.
#[inline]
fn nth_lane(mask: u64, k: usize) -> usize {
    let mut lanes = mask & 0x8888_8888_8888_8888;
    for _ in 1..k {
        lanes &= lanes - 1;
    }
    (lanes.trailing_zeros() / 4) as usize
}

/// The byte of the `k`th lane set in `mask` counting from one at the high
/// byte; `mask` has at least `k` lanes set.
#[inline]
fn nth_lane_from_top(mask: u64, k: usize) -> usize {
    let mut lanes = mask & 0x8888_8888_8888_8888;
    for _ in 1..k {
        lanes &= !(1u64 << (63 - lanes.leading_zeros()));
    }
    ((63 - lanes.leading_zeros()) / 4) as usize
}

/// The lanes of `v` that hold an ASCII digit.
#[inline]
#[target_feature(enable = "neon")]
fn digit_lanes(v: uint8x16_t) -> uint8x16_t {
    vandq_u8(vcgeq_u8(v, vdupq_n_u8(b'0')), vcleq_u8(v, vdupq_n_u8(b'9')))
}

/// [`super::count_byte`].
#[target_feature(enable = "neon")]
pub(super) fn count_byte(haystack: &[u8], byte: u8) -> usize {
    let wanted = vdupq_n_u8(byte);
    let (blocks, rest) = haystack.as_chunks::<16>();
    let mut count = 0usize;
    // Each lane counts down by one per match, so 255 blocks fill no lane.
    for run in blocks.chunks(255) {
        let mut counters = vdupq_n_u8(0);
        for block in run {
            counters = vsubq_u8(counters, vceqq_u8(load(block), wanted));
        }
        count += usize::from(vaddlvq_u8(counters));
    }
    count + super::count_byte_scalar(rest, byte)
}

/// [`super::nth_byte`] for `n` of one or more.
#[target_feature(enable = "neon")]
pub(super) fn nth_byte(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    let wanted = vdupq_n_u8(byte);
    let mut left = n;
    let mut at = 0;
    while let Some(v) = load_at(haystack, at) {
        let mask = nibbles(vceqq_u8(v, wanted));
        let here = (mask.count_ones() / 4) as usize;
        if here >= left {
            return Some(at + nth_lane(mask, left));
        }
        left -= here;
        at += 16;
    }
    super::nth_byte_scalar(&haystack[at..], byte, left).map(|k| at + k)
}

/// [`super::nth_byte_back`] for `n` of one or more.
#[target_feature(enable = "neon")]
pub(super) fn nth_byte_back(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    let wanted = vdupq_n_u8(byte);
    let mut left = n;
    let mut end = haystack.len();
    while let Some(start) = end.checked_sub(16) {
        let Some(v) = load_at(haystack, start) else { break };
        let mask = nibbles(vceqq_u8(v, wanted));
        let here = (mask.count_ones() / 4) as usize;
        if here >= left {
            return Some(start + nth_lane_from_top(mask, left));
        }
        left -= here;
        end = start;
    }
    super::nth_byte_back_scalar(&haystack[..end], byte, left)
}

/// [`super::digit_find`].
#[target_feature(enable = "neon")]
pub(super) fn digit_find(b: &[u8]) -> Option<usize> {
    let mut at = 0;
    while let Some(v) = load_at(b, at) {
        let mask = nibbles(digit_lanes(v));
        if mask != 0 {
            return Some(at + (mask.trailing_zeros() / 4) as usize);
        }
        at += 16;
    }
    super::digit_find_scalar(&b[at..]).map(|k| at + k)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes drawn from a seeded generator over `alphabet`, so every class's
    /// edges and the bytes either side of them come up often.
    fn drawn(len: usize, alphabet: &[u8], seed: u64) -> Vec<u8> {
        let mut state = seed | 1;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                alphabet[((state >> 33) as usize) % alphabet.len()]
            })
            .collect()
    }

    /// Alphabets that put each class's bounds and their neighbors side by side.
    fn alphabets() -> Vec<Vec<u8>> {
        vec![
            b"az09AZ_@[`{/:\x0b\t\n\x0c\r \x7f\x80\xff".to_vec(),
            b"aaaaaaaaaaaaaaab ".to_vec(),
            b"\n\n\nx".to_vec(),
            (0..=255u8).collect(),
            b"0123456789.".to_vec(),
        ]
    }

    /// Every body against its scalar reference over each alphabet, length,
    /// start, byte and count, with Advanced SIMD on as the bodies need it.
    #[target_feature(enable = "neon")]
    fn every_body_against_its_reference() {
        use super::super::{count_byte_scalar, digit_find_scalar, nth_byte_back_scalar, nth_byte_scalar};
        for (k, alphabet) in alphabets().iter().enumerate() {
            for len in [0usize, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 255 * 16 + 40, 5000] {
                let b = drawn(len, alphabet, (k * 7919 + len) as u64);
                for start in [0usize, 1, 7, 15, 16, 17].into_iter().filter(|&s| s <= b.len()) {
                    let s = &b[start..];
                    assert_eq!(digit_find(s), digit_find_scalar(s), "digit find, alphabet {k}, {len} bytes from {start}");
                    for byte in [b'\n', b'a', 0u8, 0xFF] {
                        assert_eq!(count_byte(s, byte), count_byte_scalar(s, byte), "count {byte}, alphabet {k}, {len} from {start}");
                        for n in [1usize, 2, 3, 16, 17, 100] {
                            assert_eq!(nth_byte(s, byte, n), nth_byte_scalar(s, byte, n), "nth {n} of {byte}, alphabet {k}, {len} from {start}");
                            assert_eq!(nth_byte_back(s, byte, n), nth_byte_back_scalar(s, byte, n), "nth {n} back of {byte}, alphabet {k}, {len} from {start}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_body_gives_what_its_scalar_reference_gives() {
        assert!(std::arch::is_aarch64_feature_detected!("neon"), "an arm64 CPU without Advanced SIMD");
        // SAFETY: the CPU reports Advanced SIMD, as asserted above.
        unsafe { every_body_against_its_reference() }
    }

    #[test]
    fn a_count_past_255_blocks_of_one_byte_counts_every_one() {
        assert!(std::arch::is_aarch64_feature_detected!("neon"), "an arm64 CPU without Advanced SIMD");
        let b = vec![b'x'; 16 * 600 + 9];
        // SAFETY: the CPU reports Advanced SIMD, as asserted above.
        assert_eq!(unsafe { count_byte(&b, b'x') }, b.len());
    }
}
