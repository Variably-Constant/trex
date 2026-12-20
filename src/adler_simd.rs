//! Adler-32 as zlib writes it: `a` is one plus the sum of the bytes and `b` the
//! sum of every value `a` took, both modulo 65521.
//!
//! The vector forms read a block of `W` bytes at a time. Over a block `a` grows
//! by the sum of its bytes, and `b` by `W` times `a`'s value before the block
//! plus each byte times how many of the block's `a`s it reaches: `W` for the
//! first byte and 1 for the last. Registers of 32-bit lanes keep those sums, and
//! a register's lanes add up to the value the scalar form holds, so the bytes
//! that keep that value under 2^32 keep every lane under it too.
//!
//! Calling a `#[target_feature]` function on a CPU without the feature is
//! undefined behavior. [`crate::isa`] discharges that precondition, reporting
//! the rung and the extras this CPU can run from a probe resolved once for the
//! process.
#![allow(unsafe_code)]

/// The modulus of both sums.
const MODULUS: u32 = 65521;

/// The most bytes that keep `b` under 2^32 from `a` and `b` under the modulus,
/// zlib's NMAX.
const MOST: usize = 5552;

/// The sums after `data` from `a` and `b`, a byte at a time.
fn scalar(mut a: u32, mut b: u32, data: &[u8]) -> (u32, u32) {
    for chunk in data.chunks(MOST) {
        for &x in chunk {
            a += u32::from(x);
            b += a;
        }
        a %= MODULUS;
        b %= MODULUS;
    }
    (a, b)
}

/// The Adler-32 of `data`.
#[must_use]
pub(crate) fn adler32(data: &[u8]) -> u32 {
    #[cfg(target_arch = "x86_64")]
    if data.len() >= x86::LEAST {
        let (a, b, rest) = x86::blocks(1, 0, data);
        let (a, b) = scalar(a, b, rest);
        return (b << 16) | a;
    }
    let (a, b) = scalar(1, 0, data);
    (b << 16) | a
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use core::arch::x86_64::{
        __m128i, __m256i, _mm_add_epi32, _mm_cvtsi32_si128, _mm_cvtsi128_si32, _mm_loadu_si128, _mm_madd_epi16, _mm_maddubs_epi16, _mm_sad_epu8, _mm_set1_epi16,
        _mm_setr_epi16, _mm_setzero_si128, _mm_shuffle_epi32, _mm_slli_epi32, _mm_unpackhi_epi8, _mm_unpacklo_epi8, _mm256_add_epi32, _mm256_castsi256_si128,
        _mm256_extracti128_si256, _mm256_loadu_si256, _mm256_madd_epi16, _mm256_maddubs_epi16, _mm256_sad_epu8, _mm256_set1_epi16, _mm256_setzero_si256,
        _mm256_slli_epi32, _mm256_zextsi128_si256, _mm512_add_epi32, _mm512_dpbusd_epi32, _mm512_loadu_si512, _mm512_madd_epi16, _mm512_maddubs_epi16,
        _mm512_reduce_add_epi32, _mm512_sad_epu8, _mm512_set1_epi16, _mm512_setzero_si512, _mm512_slli_epi32, _mm512_zextsi128_si512,
    };

    use super::{MODULUS, MOST};
    use crate::isa::Tier;

    /// The shortest stream the vectors take less time over than the scalar
    /// form, the rung and the extras read and a call made.
    pub(super) const LEAST: usize = 32;

    /// How many of a block's values of `a` each of its bytes reaches, first
    /// byte first.
    const fn weights<const W: usize>() -> [i8; W] {
        let mut out = [0i8; W];
        let mut i = 0;
        while i < W {
            out[i] = (W - i) as i8;
            i += 1;
        }
        out
    }

    /// The lanes of a register added up.
    #[inline]
    #[target_feature(enable = "sse2")]
    fn sum_128(x: __m128i) -> u32 {
        let pairs = _mm_add_epi32(x, _mm_shuffle_epi32::<0b01_00_11_10>(x));
        let all = _mm_add_epi32(pairs, _mm_shuffle_epi32::<0b10_11_00_01>(pairs));
        _mm_cvtsi128_si32(all).cast_unsigned()
    }

    /// The lanes of a register added up.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn sum_256(x: __m256i) -> u32 {
        sum_128(_mm_add_epi32(_mm256_castsi256_si128(x), _mm256_extracti128_si256::<1>(x)))
    }

    /// The sums after the whole blocks of `data` from `a` and `b`, on the widest
    /// registers the rung and the extras allow and then narrower ones, and the
    /// bytes they leave, fewer than sixteen where the CPU has any vectors.
    pub(super) fn blocks(mut a: u32, mut b: u32, mut data: &[u8]) -> (u32, u32, &[u8]) {
        let (rung, has) = (crate::isa::tier(), crate::isa::extras());
        // SAFETY on each arm: the rung and the extras are resolved once per
        // process from the CPU's own feature report, lowered by any cap, and a
        // rung implies every rung below it, so reaching an arm is the guarantee
        // that the features its body was compiled for are present.
        if rung >= Tier::V4 && data.len() >= 64 {
            let (blocks, rest) = data.as_chunks::<64>();
            (a, b) = if has.avx512vnni { unsafe { blocks_vnni(a, b, blocks) } } else { unsafe { blocks_512(a, b, blocks) } };
            data = rest;
        }
        if rung >= Tier::V3 && data.len() >= 32 {
            let (blocks, rest) = data.as_chunks::<32>();
            (a, b) = unsafe { blocks_256(a, b, blocks) };
            data = rest;
        }
        if rung >= Tier::V1 && data.len() >= 16 {
            let (blocks, rest) = data.as_chunks::<16>();
            (a, b) = if rung >= Tier::V2 { unsafe { blocks_ssse3(a, b, blocks) } } else { unsafe { blocks_sse2(a, b, blocks) } };
            data = rest;
        }
        (a, b, data)
    }

    /// The sums after `blocks` from `a` and `b`, each byte weighed through
    /// 16-bit lanes the baseline can multiply.
    #[target_feature(enable = "sse2")]
    pub(super) fn blocks_sse2(mut a: u32, mut b: u32, blocks: &[[u8; 16]]) -> (u32, u32) {
        let low_weights = _mm_setr_epi16(16, 15, 14, 13, 12, 11, 10, 9);
        let high_weights = _mm_setr_epi16(8, 7, 6, 5, 4, 3, 2, 1);
        let zero = _mm_setzero_si128();
        for chunk in blocks.chunks(MOST / 16) {
            let mut sum_a = _mm_cvtsi32_si128(a.cast_signed());
            let mut sum_b = _mm_cvtsi32_si128(b.cast_signed());
            let mut sums_of_a = zero;
            for block in chunk {
                // SAFETY: a block holds sixteen bytes.
                let bytes = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
                sums_of_a = _mm_add_epi32(sums_of_a, sum_a);
                sum_a = _mm_add_epi32(sum_a, _mm_sad_epu8(bytes, zero));
                let low = _mm_madd_epi16(_mm_unpacklo_epi8(bytes, zero), low_weights);
                let high = _mm_madd_epi16(_mm_unpackhi_epi8(bytes, zero), high_weights);
                sum_b = _mm_add_epi32(sum_b, _mm_add_epi32(low, high));
            }
            sum_b = _mm_add_epi32(sum_b, _mm_slli_epi32::<4>(sums_of_a));
            a = sum_128(sum_a) % MODULUS;
            b = sum_128(sum_b) % MODULUS;
        }
        (a, b)
    }

    /// The sums after `blocks` from `a` and `b`, 16 bytes at a time.
    #[target_feature(enable = "ssse3")]
    pub(super) fn blocks_ssse3(mut a: u32, mut b: u32, blocks: &[[u8; 16]]) -> (u32, u32) {
        const WEIGHTS: [i8; 16] = weights::<16>();
        // SAFETY: WEIGHTS holds sixteen bytes.
        let weights = unsafe { _mm_loadu_si128(WEIGHTS.as_ptr().cast()) };
        let ones = _mm_set1_epi16(1);
        let zero = _mm_setzero_si128();
        for chunk in blocks.chunks(MOST / 16) {
            let mut sum_a = _mm_cvtsi32_si128(a.cast_signed());
            let mut sum_b = _mm_cvtsi32_si128(b.cast_signed());
            let mut sums_of_a = zero;
            for block in chunk {
                // SAFETY: a block holds sixteen bytes.
                let bytes = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
                sums_of_a = _mm_add_epi32(sums_of_a, sum_a);
                sum_a = _mm_add_epi32(sum_a, _mm_sad_epu8(bytes, zero));
                sum_b = _mm_add_epi32(sum_b, _mm_madd_epi16(_mm_maddubs_epi16(bytes, weights), ones));
            }
            sum_b = _mm_add_epi32(sum_b, _mm_slli_epi32::<4>(sums_of_a));
            a = sum_128(sum_a) % MODULUS;
            b = sum_128(sum_b) % MODULUS;
        }
        (a, b)
    }

    /// The sums after `blocks` from `a` and `b`, 32 bytes at a time.
    #[target_feature(enable = "avx2")]
    pub(super) fn blocks_256(mut a: u32, mut b: u32, blocks: &[[u8; 32]]) -> (u32, u32) {
        const WEIGHTS: [i8; 32] = weights::<32>();
        // SAFETY: WEIGHTS holds thirty-two bytes.
        let weights = unsafe { _mm256_loadu_si256(WEIGHTS.as_ptr().cast()) };
        let ones = _mm256_set1_epi16(1);
        let zero = _mm256_setzero_si256();
        for chunk in blocks.chunks(MOST / 32) {
            let mut sum_a = _mm256_zextsi128_si256(_mm_cvtsi32_si128(a.cast_signed()));
            let mut sum_b = _mm256_zextsi128_si256(_mm_cvtsi32_si128(b.cast_signed()));
            let mut sums_of_a = zero;
            for block in chunk {
                // SAFETY: a block holds thirty-two bytes.
                let bytes = unsafe { _mm256_loadu_si256(block.as_ptr().cast()) };
                sums_of_a = _mm256_add_epi32(sums_of_a, sum_a);
                sum_a = _mm256_add_epi32(sum_a, _mm256_sad_epu8(bytes, zero));
                sum_b = _mm256_add_epi32(sum_b, _mm256_madd_epi16(_mm256_maddubs_epi16(bytes, weights), ones));
            }
            sum_b = _mm256_add_epi32(sum_b, _mm256_slli_epi32::<5>(sums_of_a));
            a = sum_256(sum_a) % MODULUS;
            b = sum_256(sum_b) % MODULUS;
        }
        (a, b)
    }

    /// The sums after `blocks` from `a` and `b`, 64 bytes at a time.
    #[target_feature(enable = "avx512f,avx512bw")]
    pub(super) fn blocks_512(mut a: u32, mut b: u32, blocks: &[[u8; 64]]) -> (u32, u32) {
        const WEIGHTS: [i8; 64] = weights::<64>();
        // SAFETY: WEIGHTS holds sixty-four bytes.
        let weights = unsafe { _mm512_loadu_si512(WEIGHTS.as_ptr().cast()) };
        let ones = _mm512_set1_epi16(1);
        let zero = _mm512_setzero_si512();
        for chunk in blocks.chunks(MOST / 64) {
            let mut sum_a = _mm512_zextsi128_si512(_mm_cvtsi32_si128(a.cast_signed()));
            let mut sum_b = _mm512_zextsi128_si512(_mm_cvtsi32_si128(b.cast_signed()));
            let mut sums_of_a = zero;
            for block in chunk {
                // SAFETY: a block holds sixty-four bytes.
                let bytes = unsafe { _mm512_loadu_si512(block.as_ptr().cast()) };
                sums_of_a = _mm512_add_epi32(sums_of_a, sum_a);
                sum_a = _mm512_add_epi32(sum_a, _mm512_sad_epu8(bytes, zero));
                sum_b = _mm512_add_epi32(sum_b, _mm512_madd_epi16(_mm512_maddubs_epi16(bytes, weights), ones));
            }
            sum_b = _mm512_add_epi32(sum_b, _mm512_slli_epi32::<6>(sums_of_a));
            a = _mm512_reduce_add_epi32(sum_a).cast_unsigned() % MODULUS;
            b = _mm512_reduce_add_epi32(sum_b).cast_unsigned() % MODULUS;
        }
        (a, b)
    }

    /// The sums after `blocks` from `a` and `b`, 64 bytes at a time, one
    /// instruction weighing a lane's bytes and adding them in.
    #[target_feature(enable = "avx512f,avx512bw,avx512vnni")]
    pub(super) fn blocks_vnni(mut a: u32, mut b: u32, blocks: &[[u8; 64]]) -> (u32, u32) {
        const WEIGHTS: [i8; 64] = weights::<64>();
        // SAFETY: WEIGHTS holds sixty-four bytes.
        let weights = unsafe { _mm512_loadu_si512(WEIGHTS.as_ptr().cast()) };
        let zero = _mm512_setzero_si512();
        for chunk in blocks.chunks(MOST / 64) {
            let mut sum_a = _mm512_zextsi128_si512(_mm_cvtsi32_si128(a.cast_signed()));
            let mut sum_b = _mm512_zextsi128_si512(_mm_cvtsi32_si128(b.cast_signed()));
            let mut sums_of_a = zero;
            for block in chunk {
                // SAFETY: a block holds sixty-four bytes.
                let bytes = unsafe { _mm512_loadu_si512(block.as_ptr().cast()) };
                sums_of_a = _mm512_add_epi32(sums_of_a, sum_a);
                sum_a = _mm512_add_epi32(sum_a, _mm512_sad_epu8(bytes, zero));
                sum_b = _mm512_dpbusd_epi32(sum_b, bytes, weights);
            }
            sum_b = _mm512_add_epi32(sum_b, _mm512_slli_epi32::<6>(sums_of_a));
            a = _mm512_reduce_add_epi32(sum_a).cast_unsigned() % MODULUS;
            b = _mm512_reduce_add_epi32(sum_b).cast_unsigned() % MODULUS;
        }
        (a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seeded stream `tools/adler_oracle.py` reads, its first `n` bytes.
    fn stream(n: usize) -> Vec<u8> {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 40) as u8
            })
            .collect()
    }

    /// Python's zlib's Adler-32 of the stream's first bytes and of that many
    /// bytes of 0xFF, by `python -u -I -X utf8 tools/adler_oracle.py`.
    const ORACLE: [(usize, u32, u32); 48] = [
        (0, 0x00000001, 0x00000001),
        (1, 0x00780078, 0x01000100),
        (2, 0x01DE0166, 0x02FF01FF),
        (3, 0x04120234, 0x05FD02FE),
        (4, 0x064B0239, 0x09FA03FD),
        (7, 0x0E53034D, 0x1BEB06FA),
        (8, 0x121903C6, 0x23E407F9),
        (9, 0x162D0414, 0x2CDC08F8),
        (15, 0x3A7F078C, 0x77970EF2),
        (16, 0x425B07DC, 0x87880FF1),
        (17, 0x4B3308D8, 0x987810F0),
        (31, 0xF3B80F4D, 0xEE3E1EE2),
        (32, 0x03840FBD, 0x0E2E1FE1),
        (33, 0x13F3106F, 0x2F0E20E0),
        (47, 0x2E1F1743, 0x64032ED2),
        (48, 0x45D717B8, 0x93D42FD1),
        (63, 0xE2271E82, 0xD8C83EC2),
        (64, 0x019E1F68, 0x18983FC1),
        (65, 0x21111F73, 0x595840C0),
        (79, 0x070025F3, 0x4CAB4EB2),
        (80, 0x2DD526D5, 0x9C5C4FB1),
        (95, 0x9F442CCA, 0xBF8E5EA2),
        (96, 0xCCF32DAF, 0x1F3E5FA1),
        (111, 0xB4933501, 0x318F6E92),
        (112, 0xEA3535A2, 0xA1206F91),
        (127, 0x60C63F41, 0xA2907E82),
        (128, 0xA0493F83, 0x22207F81),
        (129, 0xE02E3FE5, 0xA2A08080),
        (255, 0x0D117F6C, 0x08F0FE02),
        (256, 0x8D498038, 0x0800FF01),
        (257, 0x0DDE8086, 0x080F000F),
        (1023, 0x5F7D0EBC, 0x7D69FB2F),
        (1024, 0x6E3F0EC2, 0x79A6FC2E),
        (1025, 0x7D820F43, 0x76E2FD2D),
        (5503, 0x1F50BC9A, 0xBDB46ABD),
        (5504, 0xDBEFBC9F, 0x297F6BBC),
        (5505, 0x98E3BCE5, 0x963A6CBB),
        (5535, 0x94D9CBAC, 0x24348A9D),
        (5536, 0x613BCC53, 0xAFD08B9C),
        (5537, 0x2DE5CC9B, 0x3C7A8C9B),
        (5551, 0x99F9D4B5, 0x56039A8D),
        (5552, 0x6F52D54A, 0xF18F9B8C),
        (5553, 0x453ED5DD, 0x8E299C8B),
        (11104, 0x5634C12B, 0xFF6F3726),
        (11105, 0x1775C132, 0x37A33825),
        (65535, 0xA6ABAC81, 0x68A50DF3),
        (65536, 0x5363ACA9, 0x77970EF2),
        (1048577, 0x079B78FB, 0x7EA7F010),
    ];

    #[test]
    fn every_length_agrees_with_zlib_through_the_dispatched_form() {
        let last = ORACLE[ORACLE.len() - 1].0;
        let (seeded, ones) = (stream(last), vec![0xFFu8; last]);
        for &(n, want, want_ones) in &ORACLE {
            assert_eq!(adler32(&seeded[..n]), want, "the stream's first {n} bytes");
            assert_eq!(adler32(&ones[..n]), want_ones, "{n} bytes of 0xFF");
            let (a, b) = scalar(1, 0, &seeded[..n]);
            assert_eq!((b << 16) | a, want, "the stream's first {n} bytes by the scalar form");
            let (a, b) = scalar(1, 0, &ones[..n]);
            assert_eq!((b << 16) | a, want_ones, "{n} bytes of 0xFF by the scalar form");
        }
    }

    /// The value Wikipedia's article on Adler-32 works through by hand.
    #[test]
    fn the_published_check_value_holds() {
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    /// Every body gives the scalar form's sums on the seeded stream and on the
    /// bytes that bring the sums closest to overflow, from sums at the modulus's
    /// edge, at every length to a few of the widest blocks, past a few reductions,
    /// and at every offset to 64 bytes in.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn every_rung_gives_the_scalar_forms_sums() {
        type Body = fn(u32, u32, &[u8]) -> (u32, u32);
        let sse2: Body = |a, b, data| {
            let (blocks, rest) = data.as_chunks::<16>();
            // SAFETY: the baseline of this target has sse2.
            let (a, b) = unsafe { x86::blocks_sse2(a, b, blocks) };
            scalar(a, b, rest)
        };
        let ssse3: Body = |a, b, data| {
            let (blocks, rest) = data.as_chunks::<16>();
            // SAFETY: pushed below only where the host reports ssse3.
            let (a, b) = unsafe { x86::blocks_ssse3(a, b, blocks) };
            scalar(a, b, rest)
        };
        let avx2: Body = |a, b, data| {
            let (blocks, rest) = data.as_chunks::<32>();
            // SAFETY: pushed below only where the host reports avx2.
            let (a, b) = unsafe { x86::blocks_256(a, b, blocks) };
            scalar(a, b, rest)
        };
        let avx512: Body = |a, b, data| {
            let (blocks, rest) = data.as_chunks::<64>();
            // SAFETY: pushed below only where the host reports avx512f and avx512bw.
            let (a, b) = unsafe { x86::blocks_512(a, b, blocks) };
            scalar(a, b, rest)
        };
        let vnni: Body = |a, b, data| {
            let (blocks, rest) = data.as_chunks::<64>();
            // SAFETY: pushed below only where the host reports avx512f, avx512bw and avx512vnni.
            let (a, b) = unsafe { x86::blocks_vnni(a, b, blocks) };
            scalar(a, b, rest)
        };
        let mut bodies = vec![("sse2", sse2)];
        if std::is_x86_feature_detected!("ssse3") {
            bodies.push(("ssse3", ssse3));
        }
        if std::is_x86_feature_detected!("avx2") {
            bodies.push(("avx2", avx2));
        }
        if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") {
            bodies.push(("avx512", avx512));
            if std::is_x86_feature_detected!("avx512vnni") {
                bodies.push(("vnni", vnni));
            }
        }
        let lengths: Vec<usize> = (0..600).chain([5503, 5504, 5505, 5535, 5536, 5537, 5551, 5552, 5553, 11104, 11200, 16656, 17000]).collect();
        let (seeded, ones) = (stream(17100), vec![0xFFu8; 17100]);
        for bytes in [&seeded, &ones] {
            for offset in [0usize, 1, 15, 16, 31, 32, 63, 64] {
                for &n in &lengths {
                    let part = &bytes[offset..offset + n];
                    for (a, b) in [(1u32, 0u32), (65520, 65520), (12345, 54321)] {
                        let want = scalar(a, b, part);
                        for &(name, body) in &bodies {
                            assert_eq!(body(a, b, part), want, "{name} over {n} bytes at {offset} from ({a}, {b})");
                        }
                    }
                }
            }
        }
    }
}
