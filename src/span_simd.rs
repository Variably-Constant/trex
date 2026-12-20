//! Exact integer sums over a run of bytes on registers: the sum of the bytes,
//! the sum of their squares, and the sum of the products of each byte and the
//! byte a lag on, which the correlation readings divide.
//!
//! The sums are of integers, so any grouping gives them exactly and the vector
//! forms need no fixed order: the bytes' sum comes from sums of absolute
//! differences against zero into 64-bit lanes, and the squares and products
//! from the bytes widened to 16 bits and multiplied in adjacent pairs into
//! 32-bit lanes, which are added into 64-bit totals before they could carry.
//!
//! Calling a `#[target_feature]` function on a CPU without the feature is
//! undefined behavior. [`crate::isa`] discharges that precondition, reporting
//! the rung and the extras this CPU can run from a probe resolved once for the
//! process.
#![allow(unsafe_code)]

/// How many bytes the byte-at-a-time forms sum in 32 bits before adding into
/// 64: 65,536 products of two bytes reach at most 4,261,478,400, under 2^32.
const RUN: usize = 1 << 16;

/// The sum of `bytes` and the sum of their squares, a byte at a time.
fn byte_sums_from(bytes: &[u8]) -> (u64, u64) {
    bytes.chunks(RUN).fold((0u64, 0u64), |(s, q), run| {
        let (rs, rq) = run.iter().fold((0u32, 0u32), |(s, q), &b| (s + u32::from(b), q + u32::from(b) * u32::from(b)));
        (s + u64::from(rs), q + u64::from(rq))
    })
}

/// The sum of the products of `a`'s and `b`'s bytes in order, a byte at a time.
fn products_from(a: &[u8], b: &[u8]) -> u64 {
    a.chunks(RUN).zip(b.chunks(RUN)).map(|(x, y)| u64::from(x.iter().zip(y).map(|(&x, &y)| u32::from(x) * u32::from(y)).sum::<u32>())).sum()
}

/// The sum of `bytes` and the sum of their squares, exactly.
#[must_use]
pub(crate) fn byte_sums(bytes: &[u8]) -> (u64, u64) {
    #[cfg(target_arch = "x86_64")]
    let (sum, squares, at) = x86::byte_sums(bytes);
    #[cfg(not(target_arch = "x86_64"))]
    let (sum, squares, at) = (0, 0, 0);
    let (rest_sum, rest_squares) = byte_sums_from(&bytes[at..]);
    (sum + rest_sum, squares + rest_squares)
}

/// The sum over `i` of `bytes[i] * bytes[i + lag]`, exactly; zero where the lag
/// reaches the end.
#[must_use]
pub(crate) fn lagged_products(bytes: &[u8], lag: usize) -> u64 {
    if lag >= bytes.len() {
        return 0;
    }
    let (a, b) = (&bytes[..bytes.len() - lag], &bytes[lag..]);
    #[cfg(target_arch = "x86_64")]
    let (sum, at) = x86::products(a, b);
    #[cfg(not(target_arch = "x86_64"))]
    let (sum, at) = (0, 0);
    sum + products_from(&a[at..], &b[at..])
}

/// About how many picoseconds [`lagged_products`] takes a byte on this CPU's
/// rung, for a plan that shares such work out by what it costs: 22 on 64-byte
/// registers, 25 on 32-byte ones, 58 on 16-byte ones and 128 with none named,
/// over four megabytes of prose in the build for x86-64.
#[must_use]
pub(crate) fn lagged_products_ps_a_byte() -> u64 {
    use crate::isa::Tier;
    match crate::isa::tier() {
        Tier::V4 => 22,
        Tier::V3 => 25,
        Tier::V2 | Tier::V1 => 58,
        Tier::Neon | Tier::Scalar => 128,
    }
}

/// How many bytes of `bytes` are foreign control bytes, as
/// [`crate::measured::foreign_control`] names them: below 0x20 and none of
/// 0x09 to 0x0D or 0x1B, which is three ranges that share no byte. Counted in
/// runs of 255 bytes, each run's count one byte wide, with no branch on a
/// byte, so the compiler puts it on the registers the build's target has.
#[must_use]
pub(crate) fn foreign_controls(bytes: &[u8]) -> usize {
    let is = |byte: u8| u8::from(byte < 0x09) + u8::from(byte.wrapping_sub(0x0E) < 0x0D) + u8::from(byte.wrapping_sub(0x1C) < 0x04);
    bytes.chunks(255).map(|run| usize::from(run.iter().map(|&byte| is(byte)).sum::<u8>())).sum()
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use core::arch::x86_64::{
        __m128i, __m256i, __m512i, _mm_add_epi32, _mm_add_epi64, _mm_cvtsi128_si64, _mm_loadu_si128, _mm_madd_epi16, _mm_sad_epu8, _mm_setzero_si128,
        _mm_shuffle_epi32, _mm_unpackhi_epi8, _mm_unpackhi_epi32, _mm_unpacklo_epi8, _mm_unpacklo_epi32, _mm256_add_epi32, _mm256_add_epi64,
        _mm256_castsi256_si128, _mm256_cvtepu8_epi16, _mm256_cvtepu32_epi64, _mm256_extracti128_si256, _mm256_loadu_si256, _mm256_madd_epi16,
        _mm256_sad_epu8, _mm256_setzero_si256, _mm512_add_epi32, _mm512_add_epi64, _mm512_castsi512_si256, _mm512_cvtepu8_epi16, _mm512_cvtepu32_epi64,
        _mm512_dpwssd_epi32, _mm512_extracti64x4_epi64, _mm512_loadu_si512, _mm512_madd_epi16, _mm512_reduce_add_epi64, _mm512_sad_epu8,
        _mm512_setzero_si512,
    };

    use crate::isa::Tier;

    /// How many blocks the 32-bit lanes take before they are added into the
    /// 64-bit totals: a lane gains at most four squares or products of bytes a
    /// block, 260,100, so this many keep it under 2^31.
    const FLUSH: usize = 4096;

    /// The byte sums on the widest registers the rung allows: the sum, the
    /// squares, and how many bytes they took.
    pub(super) fn byte_sums(bytes: &[u8]) -> (u64, u64, usize) {
        let rung = crate::isa::tier();
        // SAFETY on each arm: the rung is resolved once per process from the
        // CPU's own feature report, lowered by any cap, and a rung has every
        // feature its body was compiled for.
        unsafe {
            if rung >= Tier::V4 {
                sums_512(bytes)
            } else if rung >= Tier::V3 {
                sums_256(bytes)
            } else if rung >= Tier::V1 {
                sums_128(bytes)
            } else {
                (0, 0, 0)
            }
        }
    }

    /// The products of `a` and `b` in order on the widest registers the rung
    /// and the extras allow: the sum and how many bytes of each it took.
    pub(super) fn products(a: &[u8], b: &[u8]) -> (u64, usize) {
        let (rung, has) = (crate::isa::tier(), crate::isa::extras());
        // SAFETY on each arm: as in `byte_sums`, the extras as the rung.
        unsafe {
            if rung >= Tier::V4 && has.avx512vnni {
                products_vnni(a, b)
            } else if rung >= Tier::V4 {
                products_512(a, b)
            } else if rung >= Tier::V3 {
                products_256(a, b)
            } else if rung >= Tier::V1 {
                products_128(a, b)
            } else {
                (0, 0)
            }
        }
    }

    /// A register's four 32-bit lanes, each under 2^31, added into a 64-bit
    /// total.
    #[inline]
    #[target_feature(enable = "sse2")]
    fn widen_128(lanes: __m128i) -> u64 {
        let zero = _mm_setzero_si128();
        let pairs = _mm_add_epi64(_mm_unpacklo_epi32(lanes, zero), _mm_unpackhi_epi32(lanes, zero));
        let both = _mm_add_epi64(pairs, _mm_shuffle_epi32::<0b01_00_11_10>(pairs));
        _mm_cvtsi128_si64(both).cast_unsigned()
    }

    /// A register's two 64-bit lanes added.
    #[inline]
    #[target_feature(enable = "sse2")]
    fn add_64(lanes: __m128i) -> u64 {
        _mm_cvtsi128_si64(_mm_add_epi64(lanes, _mm_shuffle_epi32::<0b01_00_11_10>(lanes))).cast_unsigned()
    }

    #[target_feature(enable = "sse2")]
    pub(super) fn sums_128(bytes: &[u8]) -> (u64, u64, usize) {
        let zero = _mm_setzero_si128();
        let (blocks, _) = bytes.as_chunks::<16>();
        let (mut sum, mut squares) = (zero, 0u64);
        for run in blocks.chunks(FLUSH) {
            let mut lanes = zero;
            for block in run {
                // SAFETY: a block holds sixteen bytes.
                let v = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
                sum = _mm_add_epi64(sum, _mm_sad_epu8(v, zero));
                let (low, high) = (_mm_unpacklo_epi8(v, zero), _mm_unpackhi_epi8(v, zero));
                lanes = _mm_add_epi32(lanes, _mm_add_epi32(_mm_madd_epi16(low, low), _mm_madd_epi16(high, high)));
            }
            squares += widen_128(lanes);
        }
        (add_64(sum), squares, blocks.len() * 16)
    }

    #[target_feature(enable = "sse2")]
    pub(super) fn products_128(a: &[u8], b: &[u8]) -> (u64, usize) {
        let zero = _mm_setzero_si128();
        let n = a.len().min(b.len()) / 16;
        let mut total = 0u64;
        let mut at = 0;
        while at < n {
            let end = (at + FLUSH).min(n);
            let mut lanes = zero;
            for k in at..end {
                // SAFETY: sixteen bytes from k * 16 are within both.
                let (x, y) = unsafe { (_mm_loadu_si128(a.as_ptr().add(k * 16).cast()), _mm_loadu_si128(b.as_ptr().add(k * 16).cast())) };
                let low = _mm_madd_epi16(_mm_unpacklo_epi8(x, zero), _mm_unpacklo_epi8(y, zero));
                let high = _mm_madd_epi16(_mm_unpackhi_epi8(x, zero), _mm_unpackhi_epi8(y, zero));
                lanes = _mm_add_epi32(lanes, _mm_add_epi32(low, high));
            }
            total += widen_128(lanes);
            at = end;
        }
        (total, n * 16)
    }

    /// A register's eight 32-bit lanes, each under 2^31, added into a 64-bit
    /// total.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn widen_256(lanes: __m256i) -> u64 {
        let wide = _mm256_add_epi64(_mm256_cvtepu32_epi64(_mm256_castsi256_si128(lanes)), _mm256_cvtepu32_epi64(_mm256_extracti128_si256::<1>(lanes)));
        add_64(_mm_add_epi64(_mm256_castsi256_si128(wide), _mm256_extracti128_si256::<1>(wide)))
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn sums_256(bytes: &[u8]) -> (u64, u64, usize) {
        let zero = _mm256_setzero_si256();
        let (blocks, _) = bytes.as_chunks::<32>();
        let (mut sum, mut squares) = (zero, 0u64);
        for run in blocks.chunks(FLUSH) {
            let mut lanes = zero;
            for block in run {
                // SAFETY: a block holds thirty-two bytes.
                let v = unsafe { _mm256_loadu_si256(block.as_ptr().cast()) };
                sum = _mm256_add_epi64(sum, _mm256_sad_epu8(v, zero));
                let (low, high) = (_mm256_cvtepu8_epi16(_mm256_castsi256_si128(v)), _mm256_cvtepu8_epi16(_mm256_extracti128_si256::<1>(v)));
                lanes = _mm256_add_epi32(lanes, _mm256_add_epi32(_mm256_madd_epi16(low, low), _mm256_madd_epi16(high, high)));
            }
            squares += widen_256(lanes);
        }
        (add_64(_mm_add_epi64(_mm256_castsi256_si128(sum), _mm256_extracti128_si256::<1>(sum))), squares, blocks.len() * 32)
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn products_256(a: &[u8], b: &[u8]) -> (u64, usize) {
        let zero = _mm256_setzero_si256();
        let n = a.len().min(b.len()) / 32;
        let mut total = 0u64;
        let mut at = 0;
        while at < n {
            let end = (at + FLUSH).min(n);
            let mut lanes = zero;
            for k in at..end {
                // SAFETY: thirty-two bytes from k * 32 are within both.
                let (x, y) = unsafe { (_mm256_loadu_si256(a.as_ptr().add(k * 32).cast()), _mm256_loadu_si256(b.as_ptr().add(k * 32).cast())) };
                let low = _mm256_madd_epi16(_mm256_cvtepu8_epi16(_mm256_castsi256_si128(x)), _mm256_cvtepu8_epi16(_mm256_castsi256_si128(y)));
                let high = _mm256_madd_epi16(_mm256_cvtepu8_epi16(_mm256_extracti128_si256::<1>(x)), _mm256_cvtepu8_epi16(_mm256_extracti128_si256::<1>(y)));
                lanes = _mm256_add_epi32(lanes, _mm256_add_epi32(low, high));
            }
            total += widen_256(lanes);
            at = end;
        }
        (total, n * 32)
    }

    /// A register's sixteen 32-bit lanes, each under 2^31, added into a 64-bit
    /// total.
    #[inline]
    #[target_feature(enable = "avx512f")]
    fn widen_512(lanes: __m512i) -> u64 {
        let wide = _mm512_add_epi64(_mm512_cvtepu32_epi64(_mm512_castsi512_si256(lanes)), _mm512_cvtepu32_epi64(_mm512_extracti64x4_epi64::<1>(lanes)));
        _mm512_reduce_add_epi64(wide).cast_unsigned()
    }

    #[target_feature(enable = "avx512f,avx512bw")]
    pub(super) fn sums_512(bytes: &[u8]) -> (u64, u64, usize) {
        let zero = _mm512_setzero_si512();
        let (blocks, _) = bytes.as_chunks::<64>();
        let (mut sum, mut squares) = (zero, 0u64);
        for run in blocks.chunks(FLUSH) {
            let mut lanes = zero;
            for block in run {
                // SAFETY: a block holds sixty-four bytes.
                let v = unsafe { _mm512_loadu_si512(block.as_ptr().cast()) };
                sum = _mm512_add_epi64(sum, _mm512_sad_epu8(v, zero));
                let (low, high) = (_mm512_cvtepu8_epi16(_mm512_castsi512_si256(v)), _mm512_cvtepu8_epi16(_mm512_extracti64x4_epi64::<1>(v)));
                lanes = _mm512_add_epi32(lanes, _mm512_add_epi32(_mm512_madd_epi16(low, low), _mm512_madd_epi16(high, high)));
            }
            squares += widen_512(lanes);
        }
        (_mm512_reduce_add_epi64(sum).cast_unsigned(), squares, blocks.len() * 64)
    }

    #[target_feature(enable = "avx512f,avx512bw")]
    pub(super) fn products_512(a: &[u8], b: &[u8]) -> (u64, usize) {
        let zero = _mm512_setzero_si512();
        let n = a.len().min(b.len()) / 64;
        let mut total = 0u64;
        let mut at = 0;
        while at < n {
            let end = (at + FLUSH).min(n);
            let mut lanes = zero;
            for k in at..end {
                // SAFETY: sixty-four bytes from k * 64 are within both.
                let (x, y) = unsafe { (_mm512_loadu_si512(a.as_ptr().add(k * 64).cast()), _mm512_loadu_si512(b.as_ptr().add(k * 64).cast())) };
                let low = _mm512_madd_epi16(_mm512_cvtepu8_epi16(_mm512_castsi512_si256(x)), _mm512_cvtepu8_epi16(_mm512_castsi512_si256(y)));
                let high = _mm512_madd_epi16(_mm512_cvtepu8_epi16(_mm512_extracti64x4_epi64::<1>(x)), _mm512_cvtepu8_epi16(_mm512_extracti64x4_epi64::<1>(y)));
                lanes = _mm512_add_epi32(lanes, _mm512_add_epi32(low, high));
            }
            total += widen_512(lanes);
            at = end;
        }
        (total, n * 64)
    }

    /// [`products_512`] with the multiply-add and the add as one instruction.
    #[target_feature(enable = "avx512f,avx512bw,avx512vnni")]
    pub(super) fn products_vnni(a: &[u8], b: &[u8]) -> (u64, usize) {
        let zero = _mm512_setzero_si512();
        let n = a.len().min(b.len()) / 64;
        let mut total = 0u64;
        let mut at = 0;
        while at < n {
            let end = (at + FLUSH).min(n);
            let mut lanes = zero;
            for k in at..end {
                // SAFETY: sixty-four bytes from k * 64 are within both.
                let (x, y) = unsafe { (_mm512_loadu_si512(a.as_ptr().add(k * 64).cast()), _mm512_loadu_si512(b.as_ptr().add(k * 64).cast())) };
                lanes = _mm512_dpwssd_epi32(lanes, _mm512_cvtepu8_epi16(_mm512_castsi512_si256(x)), _mm512_cvtepu8_epi16(_mm512_castsi512_si256(y)));
                lanes = _mm512_dpwssd_epi32(lanes, _mm512_cvtepu8_epi16(_mm512_extracti64x4_epi64::<1>(x)), _mm512_cvtepu8_epi16(_mm512_extracti64x4_epi64::<1>(y)));
            }
            total += widen_512(lanes);
            at = end;
        }
        (total, n * 64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seeded stream `tools/span_oracle.py` reads, its first `n` bytes.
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

    /// numpy's sums of the stream's first bytes, of their squares, and of the
    /// products at a lag, and the same over that many bytes of 0xFF, by
    /// `python -u -I -X utf8 tools/span_oracle.py`.
    const ORACLE: [(usize, usize, u64, u64, u64, u64, u64); 19] = [
        (0, 1, 0, 0, 0, 0, 0),
        (1, 1, 119, 14161, 0, 65025, 0),
        (15, 1, 1931, 322113, 240327, 975375, 910350),
        (16, 1, 2011, 328513, 252567, 1040400, 975375),
        (17, 2, 2263, 392017, 221217, 1105425, 975375),
        (63, 3, 7809, 1288121, 858274, 4096575, 3901500),
        (64, 1, 8039, 1341021, 1024297, 4161600, 4096575),
        (65, 64, 8050, 1341142, 1309, 4226625, 65025),
        (127, 7, 16192, 2793296, 1954469, 8258175, 7803000),
        (128, 17, 16258, 2797652, 1737361, 8323200, 7217775),
        (1000, 1, 131804, 22731558, 17375099, 65025000, 64959975),
        (1000, 2, 131804, 22731558, 17252475, 65025000, 64894950),
        (1000, 65, 131804, 22731558, 16051374, 65025000, 60798375),
        (4096, 300, 526074, 90209416, 63147026, 266342400, 246834900),
        (65536, 1, 8365367, 1425466253, 1066835628, 4261478400, 4261413375),
        (65537, 4096, 8365479, 1425478797, 1000494759, 4261543425, 3995201025),
        (262144, 3, 33479945, 5708888661, 4274163008, 17045913600, 17045718525),
        (1048576, 1, 133890161, 22822356977, 17096409999, 68183654400, 68183589375),
        (1048613, 777, 133894282, 22823048636, 17080951267, 68186060325, 68135535900),
    ];

    #[test]
    fn the_sums_agree_with_numpy() {
        let last = ORACLE[ORACLE.len() - 1].0;
        let (seeded, ones) = (stream(last), vec![0xFFu8; last]);
        for &(n, lag, sum, squares, products, ones_squares, ones_products) in &ORACLE {
            assert_eq!(byte_sums(&seeded[..n]), (sum, squares), "the sums of {n} bytes");
            assert_eq!(lagged_products(&seeded[..n], lag), products, "the products of {n} bytes at lag {lag}");
            assert_eq!(byte_sums(&ones[..n]).1, ones_squares, "the squares of {n} bytes of 0xFF");
            assert_eq!(lagged_products(&ones[..n], lag), ones_products, "the products of {n} bytes of 0xFF at lag {lag}");
        }
    }

    /// Every body gives the scalar form's sums at every length to a few blocks
    /// of the widest registers, at lags to past the length, at every offset to
    /// 64, on the seeded stream and on 0xFF.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn every_rung_gives_the_scalar_forms_sums() {
        type Sums = fn(&[u8]) -> (u64, u64, usize);
        type Products = fn(&[u8], &[u8]) -> (u64, usize);
        let (avx2, avx512, vnni) = (
            std::is_x86_feature_detected!("avx2"),
            std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw"),
            std::is_x86_feature_detected!("avx512vnni"),
        );
        // SAFETY in each closure: the body's features were detected on this
        // host just above, or are x86-64's own.
        let mut sums: Vec<(&str, Sums)> = vec![("128", |b| unsafe { x86::sums_128(b) })];
        let mut products: Vec<(&str, Products)> = vec![("128", |a, b| unsafe { x86::products_128(a, b) })];
        if avx2 {
            sums.push(("256", |b| unsafe { x86::sums_256(b) }));
            products.push(("256", |a, b| unsafe { x86::products_256(a, b) }));
        }
        if avx512 {
            sums.push(("512", |b| unsafe { x86::sums_512(b) }));
            products.push(("512", |a, b| unsafe { x86::products_512(a, b) }));
            if vnni {
                products.push(("vnni", |a, b| unsafe { x86::products_vnni(a, b) }));
            }
        }
        let (seeded, ones) = (stream(1200), vec![0xFFu8; 1200]);
        for bytes in [&seeded, &ones] {
            for offset in [0usize, 1, 15, 16, 33, 63, 64] {
                for n in 0..1000 {
                    let part = &bytes[offset..offset + n];
                    let want = byte_sums_from(part);
                    assert_eq!(byte_sums(part), want, "dispatched, {n} bytes at {offset}");
                    for &(name, body) in &sums {
                        let (s, q, at) = body(part);
                        let (rs, rq) = byte_sums_from(&part[at..]);
                        assert_eq!((s + rs, q + rq), want, "{name}, {n} bytes at {offset}");
                    }
                    for lag in [1usize, 2, 3, 7, 16, 17, 64, 65, 300, n.saturating_sub(1), n, n + 1] {
                        let want = if lag >= n { 0 } else { products_from(&part[..n - lag], &part[lag..]) };
                        assert_eq!(lagged_products(part, lag), want, "dispatched, {n} bytes at {offset}, lag {lag}");
                        if lag >= n {
                            continue;
                        }
                        for &(name, body) in &products {
                            let (a, b) = (&part[..n - lag], &part[lag..]);
                            let (s, at) = body(a, b);
                            assert_eq!(s + products_from(&a[at..], &b[at..]), want, "{name}, {n} bytes at {offset}, lag {lag}");
                        }
                    }
                }
            }
        }
    }

    /// The 32-bit lanes are added out before they carry: past `FLUSH` blocks of
    /// the widest registers, on the bytes that bring them closest to it.
    #[test]
    fn the_lanes_carry_into_the_totals_before_they_overflow() {
        let ones = vec![0xFFu8; (1 << 20) + 37];
        let n = ones.len() as u64;
        assert_eq!(byte_sums(&ones), (255 * n, 255 * 255 * n));
        assert_eq!(lagged_products(&ones, 5), 255 * 255 * (n - 5));
    }

    /// The foreign control bytes counted are the ones the reading names:
    /// every byte value alone, a run of each value longer than a count one
    /// byte wide carries, and streams thick with control bytes at every
    /// length to 600 from every offset to 3.
    #[test]
    fn the_foreign_controls_counted_are_the_ones_the_reading_names() {
        let named = |bytes: &[u8]| bytes.iter().filter(|&&byte| crate::measured::foreign_control(byte)).count();
        for value in 0..=255u8 {
            assert_eq!(foreign_controls(&[value]), named(&[value]), "{value:#04X} alone");
            let run = vec![value; 700];
            assert_eq!(foreign_controls(&run), named(&run), "700 of {value:#04X}");
        }
        let thick: Vec<u8> = stream(700).iter().map(|&byte| byte % 0x30).collect();
        for offset in 0..4 {
            for n in 0..=600 {
                let part = &thick[offset..offset + n];
                assert_eq!(foreign_controls(part), named(part), "{n} bytes at {offset}");
            }
        }
    }
}
