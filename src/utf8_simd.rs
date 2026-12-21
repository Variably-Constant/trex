//! UTF-8 validation on registers, by the three lookups of Keiser and Lemire,
//! "Validating UTF-8 In Less Than One Instruction Per Byte" (arXiv 2010.03090).
//!
//! Nearly every way a sequence goes wrong shows in two neighboring bytes: the
//! high nibble and the low nibble of the first and the high nibble of the second
//! each look up the set of errors they allow, and only an error all three allow
//! has happened. The one such set that is not an error is two continuation bytes
//! where a lead byte two or three positions back asks for them, so those
//! positions are read too and that bit flipped. A block of nothing but ASCII
//! takes no lookup, only a check that the block before asked for no more
//! bytes.
//!
//! The Rust standard library's validator is the scalar form, and it gives the
//! error when a stream fails: the error's position and message are its own.
//!
//! Calling a `#[target_feature]` function on a CPU without the feature is
//! undefined behavior. [`crate::isa`] discharges that precondition, reporting
//! the rung this CPU can run from a probe resolved once for the process.
#![allow(unsafe_code)]

use std::str::Utf8Error;

/// `bytes` as text where they are UTF-8, as [`std::str::from_utf8`] gives it, the
/// same result and the same error.
///
/// # Errors
///
/// [`Utf8Error`] for bytes that are not UTF-8.
#[inline]
pub(crate) fn from_utf8(bytes: &[u8]) -> Result<&str, Utf8Error> {
    #[cfg(target_arch = "x86_64")]
    if bytes.len() >= x86::LEAST && x86::valid(bytes) == Some(true) {
        // SAFETY: the kernel has just found the bytes to be UTF-8.
        return Ok(unsafe { std::str::from_utf8_unchecked(bytes) });
    }
    std::str::from_utf8(bytes)
}

/// Whether `bytes` are UTF-8, as [`std::str::from_utf8`] judges them, with no
/// second reading for bytes that are not.
#[inline]
pub(crate) fn is_utf8(bytes: &[u8]) -> bool {
    #[cfg(target_arch = "x86_64")]
    if bytes.len() >= x86::LEAST
        && let Some(valid) = x86::valid(bytes)
    {
        return valid;
    }
    std::str::from_utf8(bytes).is_ok()
}

/// Whether [`is_utf8`] reads `len` bytes on registers here: the rung has
/// registers that look bytes up, and the bytes are enough for them to take
/// less time than the standard library's form.
#[cfg(target_arch = "x86_64")]
#[inline]
pub(crate) fn reads_on_registers(len: usize) -> bool {
    len >= x86::LEAST && crate::isa::tier() >= crate::isa::Tier::V2
}

/// Whether [`is_utf8`] reads `len` bytes on registers here: no registers read
/// UTF-8 on this architecture.
#[cfg(not(target_arch = "x86_64"))]
#[inline]
pub(crate) fn reads_on_registers(_len: usize) -> bool {
    false
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use core::arch::x86_64::{
        __m128i, __m256i, __m512i, _mm_alignr_epi8, _mm_and_si128, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8, _mm_setzero_si128,
        _mm_shuffle_epi8, _mm_srli_epi16, _mm_subs_epu8, _mm_testz_si128, _mm_xor_si128, _mm256_alignr_epi8, _mm256_and_si256, _mm256_broadcastsi128_si256,
        _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_or_si256, _mm256_permute2x128_si256, _mm256_set1_epi8, _mm256_setzero_si256, _mm256_shuffle_epi8,
        _mm256_srli_epi16, _mm256_subs_epu8, _mm256_testz_si256, _mm256_xor_si256, _mm512_alignr_epi8, _mm512_alignr_epi64, _mm512_and_si512,
        _mm512_broadcast_i32x4, _mm512_loadu_si512, _mm512_maskz_loadu_epi8, _mm512_movepi8_mask, _mm512_or_si512, _mm512_set1_epi8, _mm512_setzero_si512, _mm512_shuffle_epi8,
        _mm512_srli_epi16, _mm512_subs_epu8, _mm512_test_epi64_mask, _mm512_xor_si512,
    };

    use crate::isa::Tier;

    /// The shortest stream over which the registers take less time than the
    /// standard library's form.
    pub(super) const LEAST: usize = 32;

    /// A lead byte or ASCII followed by a lead byte.
    const TOO_SHORT: u8 = 1 << 0;
    /// ASCII followed by a continuation byte.
    const TOO_LONG: u8 = 1 << 1;
    /// 0xE0 followed by 0x80 to 0x9F.
    const OVERLONG_3: u8 = 1 << 2;
    /// 0xF4 followed by 0x90 or above, or a lead above 0xF4 and 0x90 or above.
    const TOO_LARGE: u8 = 1 << 3;
    /// 0xED followed by 0xA0 to 0xBF.
    const SURROGATE: u8 = 1 << 4;
    /// 0xC0 or 0xC1 followed by a continuation byte.
    const OVERLONG_2: u8 = 1 << 5;
    /// A lead above 0xF4 followed by 0x80 to 0x8F, or 0xF0 and the same, the
    /// low nibble and the second byte telling the two apart.
    const LARGE_OR_OVERLONG_4: u8 = 1 << 6;
    /// A continuation byte followed by a continuation byte.
    const TWO_CONTINUATIONS: u8 = 1 << 7;
    /// The errors that a first byte's low nibble does not affect.
    const CARRY: u8 = TOO_SHORT | TOO_LONG | TWO_CONTINUATIONS;

    /// The errors each high nibble of a first byte allows.
    const FIRST_HIGH: [u8; 16] = [
        TOO_LONG,
        TOO_LONG,
        TOO_LONG,
        TOO_LONG,
        TOO_LONG,
        TOO_LONG,
        TOO_LONG,
        TOO_LONG,
        TWO_CONTINUATIONS,
        TWO_CONTINUATIONS,
        TWO_CONTINUATIONS,
        TWO_CONTINUATIONS,
        TOO_SHORT | OVERLONG_2,
        TOO_SHORT,
        TOO_SHORT | OVERLONG_3 | SURROGATE,
        TOO_SHORT | TOO_LARGE | LARGE_OR_OVERLONG_4,
    ];

    /// The errors each low nibble of a first byte allows.
    const FIRST_LOW: [u8; 16] = [
        CARRY | OVERLONG_3 | OVERLONG_2 | LARGE_OR_OVERLONG_4,
        CARRY | OVERLONG_2,
        CARRY,
        CARRY,
        CARRY | TOO_LARGE,
        CARRY | TOO_LARGE | LARGE_OR_OVERLONG_4,
        CARRY | TOO_LARGE | LARGE_OR_OVERLONG_4,
        CARRY | TOO_LARGE | LARGE_OR_OVERLONG_4,
        CARRY | TOO_LARGE | LARGE_OR_OVERLONG_4,
        CARRY | TOO_LARGE | LARGE_OR_OVERLONG_4,
        CARRY | TOO_LARGE | LARGE_OR_OVERLONG_4,
        CARRY | TOO_LARGE | LARGE_OR_OVERLONG_4,
        CARRY | TOO_LARGE | LARGE_OR_OVERLONG_4,
        CARRY | TOO_LARGE | LARGE_OR_OVERLONG_4 | SURROGATE,
        CARRY | TOO_LARGE | LARGE_OR_OVERLONG_4,
        CARRY | TOO_LARGE | LARGE_OR_OVERLONG_4,
    ];

    /// The errors each high nibble of a second byte allows.
    const SECOND_HIGH: [u8; 16] = [
        TOO_SHORT,
        TOO_SHORT,
        TOO_SHORT,
        TOO_SHORT,
        TOO_SHORT,
        TOO_SHORT,
        TOO_SHORT,
        TOO_SHORT,
        TOO_LONG | OVERLONG_2 | TWO_CONTINUATIONS | OVERLONG_3 | LARGE_OR_OVERLONG_4,
        TOO_LONG | OVERLONG_2 | TWO_CONTINUATIONS | OVERLONG_3 | TOO_LARGE,
        TOO_LONG | OVERLONG_2 | TWO_CONTINUATIONS | SURROGATE | TOO_LARGE,
        TOO_LONG | OVERLONG_2 | TWO_CONTINUATIONS | SURROGATE | TOO_LARGE,
        TOO_SHORT,
        TOO_SHORT,
        TOO_SHORT,
        TOO_SHORT,
    ];

    /// The highest a byte at each of a block's last positions can be and ask
    /// for no more bytes: any above these leads a sequence the block has not
    /// finished.
    const fn last_bytes<const W: usize>() -> [u8; W] {
        let mut out = [0xFF; W];
        out[W - 3] = 0xF0 - 1;
        out[W - 2] = 0xE0 - 1;
        out[W - 1] = 0xC0 - 1;
        out
    }

    /// A lead byte two positions back asks for a third byte where it is 0xE0 or
    /// more, and one three positions back for a fourth where it is 0xF0 or
    /// more: subtracting these leaves the high bit set for just those bytes.
    const THIRD_BYTE: i8 = (0xE0u8 - 0x80) as i8;
    const FOURTH_BYTE: i8 = (0xF0u8 - 0x80) as i8;

    /// Whether `bytes` are UTF-8, on the widest registers the rung allows; `None`
    /// where it has none that look up bytes.
    pub(super) fn valid(bytes: &[u8]) -> Option<bool> {
        let rung = crate::isa::tier();
        // SAFETY on each arm: the rung is resolved once per process from the
        // CPU's own feature report, lowered by any cap, and a rung has every
        // feature its body was compiled for.
        if rung >= Tier::V4 {
            return Some(unsafe { valid_512(bytes) });
        }
        if rung >= Tier::V3 {
            return Some(unsafe { valid_256(bytes) });
        }
        if rung >= Tier::V2 {
            return Some(unsafe { valid_128(bytes) });
        }
        None
    }

    /// The errors of a block on 16-byte registers, given the block before.
    #[inline]
    #[target_feature(enable = "ssse3")]
    fn errors_128(v: __m128i, before: __m128i, tables: [__m128i; 3]) -> __m128i {
        let (prev1, prev2, prev3) = (_mm_alignr_epi8::<15>(v, before), _mm_alignr_epi8::<14>(v, before), _mm_alignr_epi8::<13>(v, before));
        let nibble = _mm_set1_epi8(0x0F);
        let first_high = _mm_shuffle_epi8(tables[0], _mm_and_si128(_mm_srli_epi16::<4>(prev1), nibble));
        let first_low = _mm_shuffle_epi8(tables[1], _mm_and_si128(prev1, nibble));
        let second_high = _mm_shuffle_epi8(tables[2], _mm_and_si128(_mm_srli_epi16::<4>(v), nibble));
        let special = _mm_and_si128(_mm_and_si128(first_high, first_low), second_high);
        let asked = _mm_or_si128(_mm_subs_epu8(prev2, _mm_set1_epi8(THIRD_BYTE)), _mm_subs_epu8(prev3, _mm_set1_epi8(FOURTH_BYTE)));
        _mm_xor_si128(special, _mm_and_si128(asked, _mm_set1_epi8(i8::MIN)))
    }

    /// Whether `bytes` are UTF-8, on 16-byte registers.
    #[target_feature(enable = "ssse3,sse4.1")]
    pub(super) fn valid_128(bytes: &[u8]) -> bool {
        const LAST: [u8; 16] = last_bytes::<16>();
        // SAFETY: each table holds sixteen bytes.
        let (tables, last_bytes) = unsafe {
            ([_mm_loadu_si128(FIRST_HIGH.as_ptr().cast()), _mm_loadu_si128(FIRST_LOW.as_ptr().cast()), _mm_loadu_si128(SECOND_HIGH.as_ptr().cast())], _mm_loadu_si128(LAST.as_ptr().cast()))
        };
        let (mut before, mut incomplete) = (_mm_setzero_si128(), _mm_setzero_si128());
        let mut fine = |v: __m128i| {
            if _mm_movemask_epi8(v) == 0 {
                if _mm_testz_si128(incomplete, incomplete) == 0 {
                    return false;
                }
            } else {
                let errors = errors_128(v, before, tables);
                if _mm_testz_si128(errors, errors) == 0 {
                    return false;
                }
                incomplete = _mm_subs_epu8(v, last_bytes);
            }
            before = v;
            true
        };
        let (blocks, rest) = bytes.as_chunks::<16>();
        let (fours, ones) = blocks.as_chunks::<4>();
        for four in fours {
            // SAFETY: each of the four blocks holds sixteen bytes.
            let v = unsafe {
                [
                    _mm_loadu_si128(four[0].as_ptr().cast()),
                    _mm_loadu_si128(four[1].as_ptr().cast()),
                    _mm_loadu_si128(four[2].as_ptr().cast()),
                    _mm_loadu_si128(four[3].as_ptr().cast()),
                ]
            };
            // Four blocks of ASCII read as the last of them alone does: it
            // ends what the block before them left open, and the block after
            // them follows ASCII whichever of them it follows.
            let fine_here = if _mm_movemask_epi8(_mm_or_si128(_mm_or_si128(v[0], v[1]), _mm_or_si128(v[2], v[3]))) == 0 {
                fine(v[3])
            } else {
                fine(v[0]) && fine(v[1]) && fine(v[2]) && fine(v[3])
            };
            if !fine_here {
                return false;
            }
        }
        for block in ones {
            // SAFETY: a block holds sixteen bytes.
            if !fine(unsafe { _mm_loadu_si128(block.as_ptr().cast()) }) {
                return false;
            }
        }
        if let Some(from) = bytes.len().checked_sub(16) {
            // SAFETY: sixteen bytes are readable from `from`.
            if _mm_movemask_epi8(unsafe { _mm_loadu_si128(bytes.as_ptr().add(from).cast()) }) == 0 {
                return fine(_mm_setzero_si128());
            }
        }
        let mut last = [b' '; 16];
        last[..rest.len()].copy_from_slice(rest);
        // SAFETY: `last` holds sixteen bytes.
        fine(unsafe { _mm_loadu_si128(last.as_ptr().cast()) })
    }

    /// The errors of a block on 32-byte registers, given the block before.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn errors_256(v: __m256i, before: __m256i, tables: [__m256i; 3]) -> __m256i {
        let carried = _mm256_permute2x128_si256::<0x21>(before, v);
        let (prev1, prev2, prev3) = (_mm256_alignr_epi8::<15>(v, carried), _mm256_alignr_epi8::<14>(v, carried), _mm256_alignr_epi8::<13>(v, carried));
        let nibble = _mm256_set1_epi8(0x0F);
        let first_high = _mm256_shuffle_epi8(tables[0], _mm256_and_si256(_mm256_srli_epi16::<4>(prev1), nibble));
        let first_low = _mm256_shuffle_epi8(tables[1], _mm256_and_si256(prev1, nibble));
        let second_high = _mm256_shuffle_epi8(tables[2], _mm256_and_si256(_mm256_srli_epi16::<4>(v), nibble));
        let special = _mm256_and_si256(_mm256_and_si256(first_high, first_low), second_high);
        let asked = _mm256_or_si256(_mm256_subs_epu8(prev2, _mm256_set1_epi8(THIRD_BYTE)), _mm256_subs_epu8(prev3, _mm256_set1_epi8(FOURTH_BYTE)));
        _mm256_xor_si256(special, _mm256_and_si256(asked, _mm256_set1_epi8(i8::MIN)))
    }

    /// Whether `bytes` are UTF-8, on 32-byte registers.
    #[target_feature(enable = "avx2")]
    pub(super) fn valid_256(bytes: &[u8]) -> bool {
        const LAST: [u8; 32] = last_bytes::<32>();
        // SAFETY: each table holds sixteen bytes, and LAST thirty-two.
        let (tables, last_bytes) = unsafe {
            (
                [
                    _mm256_broadcastsi128_si256(_mm_loadu_si128(FIRST_HIGH.as_ptr().cast())),
                    _mm256_broadcastsi128_si256(_mm_loadu_si128(FIRST_LOW.as_ptr().cast())),
                    _mm256_broadcastsi128_si256(_mm_loadu_si128(SECOND_HIGH.as_ptr().cast())),
                ],
                _mm256_loadu_si256(LAST.as_ptr().cast()),
            )
        };
        let (mut before, mut incomplete) = (_mm256_setzero_si256(), _mm256_setzero_si256());
        let mut fine = |v: __m256i| {
            if _mm256_movemask_epi8(v) == 0 {
                if _mm256_testz_si256(incomplete, incomplete) == 0 {
                    return false;
                }
            } else {
                let errors = errors_256(v, before, tables);
                if _mm256_testz_si256(errors, errors) == 0 {
                    return false;
                }
                incomplete = _mm256_subs_epu8(v, last_bytes);
            }
            before = v;
            true
        };
        let (blocks, rest) = bytes.as_chunks::<32>();
        for block in blocks {
            // SAFETY: a block holds thirty-two bytes.
            if !fine(unsafe { _mm256_loadu_si256(block.as_ptr().cast()) }) {
                return false;
            }
        }
        if let Some(from) = bytes.len().checked_sub(32) {
            // SAFETY: thirty-two bytes are readable from `from`.
            if _mm256_movemask_epi8(unsafe { _mm256_loadu_si256(bytes.as_ptr().add(from).cast()) }) == 0 {
                return fine(_mm256_setzero_si256());
            }
        }
        let mut last = [b' '; 32];
        last[..rest.len()].copy_from_slice(rest);
        // SAFETY: `last` holds thirty-two bytes.
        fine(unsafe { _mm256_loadu_si256(last.as_ptr().cast()) })
    }

    /// The errors of a block on 64-byte registers, given the block before.
    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    fn errors_512(v: __m512i, before: __m512i, tables: [__m512i; 3]) -> __m512i {
        let carried = _mm512_alignr_epi64::<6>(v, before);
        let (prev1, prev2, prev3) = (_mm512_alignr_epi8::<15>(v, carried), _mm512_alignr_epi8::<14>(v, carried), _mm512_alignr_epi8::<13>(v, carried));
        let nibble = _mm512_set1_epi8(0x0F);
        let first_high = _mm512_shuffle_epi8(tables[0], _mm512_and_si512(_mm512_srli_epi16::<4>(prev1), nibble));
        let first_low = _mm512_shuffle_epi8(tables[1], _mm512_and_si512(prev1, nibble));
        let second_high = _mm512_shuffle_epi8(tables[2], _mm512_and_si512(_mm512_srli_epi16::<4>(v), nibble));
        let special = _mm512_and_si512(_mm512_and_si512(first_high, first_low), second_high);
        let asked = _mm512_or_si512(_mm512_subs_epu8(prev2, _mm512_set1_epi8(THIRD_BYTE)), _mm512_subs_epu8(prev3, _mm512_set1_epi8(FOURTH_BYTE)));
        _mm512_xor_si512(special, _mm512_and_si512(asked, _mm512_set1_epi8(i8::MIN)))
    }

    /// Whether `bytes` are UTF-8, on 64-byte registers.
    #[target_feature(enable = "avx512f,avx512bw")]
    pub(super) fn valid_512(bytes: &[u8]) -> bool {
        const LAST: [u8; 64] = last_bytes::<64>();
        // SAFETY: each table holds sixteen bytes, and LAST sixty-four.
        let (tables, last_bytes) = unsafe {
            (
                [
                    _mm512_broadcast_i32x4(_mm_loadu_si128(FIRST_HIGH.as_ptr().cast())),
                    _mm512_broadcast_i32x4(_mm_loadu_si128(FIRST_LOW.as_ptr().cast())),
                    _mm512_broadcast_i32x4(_mm_loadu_si128(SECOND_HIGH.as_ptr().cast())),
                ],
                _mm512_loadu_si512(LAST.as_ptr().cast()),
            )
        };
        let (mut before, mut incomplete) = (_mm512_setzero_si512(), _mm512_setzero_si512());
        let mut fine = |v: __m512i| {
            if _mm512_movepi8_mask(v) == 0 {
                if _mm512_test_epi64_mask(incomplete, incomplete) != 0 {
                    return false;
                }
            } else {
                let errors = errors_512(v, before, tables);
                if _mm512_test_epi64_mask(errors, errors) != 0 {
                    return false;
                }
                incomplete = _mm512_subs_epu8(v, last_bytes);
            }
            before = v;
            true
        };
        let (blocks, rest) = bytes.as_chunks::<64>();
        for block in blocks {
            // SAFETY: a block holds sixty-four bytes.
            if !fine(unsafe { _mm512_loadu_si512(block.as_ptr().cast()) }) {
                return false;
            }
        }
        // SAFETY: the mask reads `rest`'s bytes only, and fewer than sixty-four;
        // the bytes it leaves zero are ASCII, on which a sequence cut short fails.
        fine(unsafe { _mm512_maskz_loadu_epi8((1u64 << rest.len()) - 1, rest.as_ptr().cast()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A form's name and whether it takes the bytes as UTF-8.
    type Named = (&'static str, fn(&[u8]) -> bool);

    /// Every body on this host, with the dispatched form.
    fn bodies() -> Vec<Named> {
        #[cfg_attr(not(target_arch = "x86_64"), expect(unused_mut, reason = "x86-64 alone adds bodies of its own to the list"))]
        let mut out: Vec<Named> = vec![("dispatched", |b| from_utf8(b).is_ok()), ("is_utf8", is_utf8)];
        #[cfg(target_arch = "x86_64")]
        {
            if std::is_x86_feature_detected!("ssse3") && std::is_x86_feature_detected!("sse4.1") {
                // SAFETY: the host reports ssse3 and sse4.1.
                out.push(("128", |b| unsafe { x86::valid_128(b) }));
            }
            if std::is_x86_feature_detected!("avx2") {
                // SAFETY: the host reports avx2.
                out.push(("256", |b| unsafe { x86::valid_256(b) }));
            }
            if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") {
                // SAFETY: the host reports avx512f and avx512bw.
                out.push(("512", |b| unsafe { x86::valid_512(b) }));
            }
        }
        out
    }

    /// The seeded stream `tools/utf8_oracle.py` draws from.
    struct Draws(u64);

    impl Draws {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// The text `tools/utf8_oracle.py` cuts and changes.
    const TEXT: &str = "plain ascii words héllo wörld ñandú €uro 日本語のテキスト 😀🎉 Grüße Здравствуйте مرحبا ";

    /// The cases for one length: the text repeated and cut to `length` bytes, one
    /// byte of it set to a drawn value, the same as the oracle's.
    fn cases(length: usize, count: usize) -> impl Iterator<Item = Vec<u8>> {
        let text: Vec<u8> = TEXT.as_bytes().iter().copied().cycle().take(length).collect();
        let mut draws = Draws(0x9E37_79B9_7F4A_7C15 ^ length as u64);
        (0..count).map(move |_| {
            let mut case = text.clone();
            let r = draws.next();
            if length > 0 {
                let at = ((r >> 8) % length as u64) as usize;
                case[at] = (r & 0xFF) as u8;
            }
            case
        })
    }

    /// For each length, the CRC-32 of a byte for each case, 1 where Python's
    /// strict UTF-8 decoder takes the case and 0 where it refuses, by
    /// `python -u -I -X utf8 tools/utf8_oracle.py`.
    const ORACLE: [(usize, u32); 16] = [
        (0, 0x50727C8B),
        (1, 0x37B27EF0),
        (15, 0x2B596369),
        (16, 0xBFE129AE),
        (17, 0xAB4F4DCF),
        (31, 0x2CDF9CC9),
        (32, 0x11FFBE5D),
        (33, 0xF233B390),
        (63, 0x3462636B),
        (64, 0xC5521693),
        (65, 0x78F958DF),
        (127, 0x276E2093),
        (128, 0xB740BBFA),
        (129, 0xDE4E6265),
        (1000, 0x764ED304),
        (4097, 0x244C251E),
    ];

    #[test]
    fn every_body_judges_the_cases_as_python_does() {
        for (name, body) in bodies() {
            for &(length, want) in &ORACLE {
                let flags: Vec<u8> = cases(length, 2000).map(|case| u8::from(body(&case))).collect();
                assert_eq!(crate::inflate::crc32(&flags), want, "{name} over {length} bytes");
            }
        }
    }

    /// The same result as the standard library's, the error with it, on every
    /// byte pair, and on the three- and four-byte sequences at the edges of what
    /// is allowed, at positions on either side of each register's edge.
    #[test]
    fn every_short_sequence_is_judged_as_the_standard_library_judges_it() {
        const EDGES: [u8; 13] = [0x00, 0x7F, 0x80, 0x8F, 0x90, 0x9F, 0xA0, 0xBF, 0xC0, 0xC1, 0xC2, 0xF4, 0xFF];
        const LEADS: [u8; 16] = [0xC0, 0xC1, 0xC2, 0xDF, 0xE0, 0xE1, 0xEC, 0xED, 0xEE, 0xEF, 0xF0, 0xF1, 0xF3, 0xF4, 0xF5, 0xFF];
        let bodies = bodies();
        let check = |case: &[u8]| {
            let want = std::str::from_utf8(case);
            assert_eq!(from_utf8(case), want, "{case:02X?}");
            for &(name, body) in &bodies {
                assert_eq!(body(case), want.is_ok(), "{name} over {case:02X?}");
            }
        };
        for place in [14usize, 15, 31, 63, 64] {
            for tail in [0usize, 1, 2, 3, 70] {
                let (head, end) = (vec![b'a'; place], vec![b'b'; tail]);
                let frame = |middle: &[u8]| [&head[..], middle, &end[..]].concat();
                for a in 0..=255u8 {
                    if tail == 1 {
                        for b in 0..=255u8 {
                            check(&frame(&[a, b]));
                        }
                    } else {
                        check(&frame(&[a]));
                    }
                }
                for &lead in &LEADS {
                    for &b in &EDGES {
                        for &c in &EDGES {
                            check(&frame(&[lead, b, c]));
                            for &d in &EDGES {
                                check(&frame(&[lead, b, c, d]));
                            }
                        }
                    }
                }
            }
        }
    }

    /// One byte changed at each position of a long stream of many-byte
    /// characters, and the stream cut at each position, are judged as the
    /// standard library judges them.
    #[test]
    fn a_change_and_a_cut_at_every_position_are_judged_as_the_standard_library_judges_them() {
        let bytes: Vec<u8> = TEXT.as_bytes().iter().copied().cycle().take(600).collect();
        let bodies = bodies();
        for at in 0..bytes.len() {
            for value in [0x20, 0x80, 0xBF, 0xC0, 0xE0, 0xED, 0xF0, 0xF5, 0xFF] {
                let mut case = bytes.clone();
                case[at] = value;
                let want = std::str::from_utf8(&case);
                assert_eq!(from_utf8(&case), want, "{value:02X} at {at}");
                for &(name, body) in &bodies {
                    assert_eq!(body(&case), want.is_ok(), "{name}, {value:02X} at {at}");
                }
            }
            let cut = &bytes[..at];
            let want = std::str::from_utf8(cut);
            assert_eq!(from_utf8(cut), want, "cut at {at}");
            for &(name, body) in &bodies {
                assert_eq!(body(cut), want.is_ok(), "{name}, cut at {at}");
            }
        }
    }

    /// A character, whole or cut short, and a byte that makes no character, at
    /// each position of a long stream of ASCII, where the 16-byte body reads
    /// four registers at a time, are judged as the standard library judges
    /// them: at lengths on either side of four registers of each width and of
    /// twice that.
    #[test]
    fn a_change_at_every_position_of_ascii_is_judged_as_the_standard_library_judges_it() {
        let bodies = bodies();
        let ascii = vec![b'a'; 1_100];
        for len in [63usize, 64, 65, 127, 128, 129, 255, 256, 257, 511, 512, 513, 1_024, 1_100] {
            for at in 0..len {
                for patch in [&b"\x80"[..], b"\xC3", b"\xC3\xA9", b"\xE2\x82", b"\xE2\x82\xAC", b"\xF0\x9F\x98", b"\xF0\x9F\x98\x80", b"\xFF"] {
                    if at + patch.len() > len {
                        continue;
                    }
                    let mut case = ascii[..len].to_vec();
                    case[at..at + patch.len()].copy_from_slice(patch);
                    let want = std::str::from_utf8(&case);
                    assert_eq!(from_utf8(&case), want, "{patch:02X?} at {at} of {len}");
                    for &(name, body) in &bodies {
                        assert_eq!(body(&case), want.is_ok(), "{name}, {patch:02X?} at {at} of {len}");
                    }
                }
            }
        }
    }
}
