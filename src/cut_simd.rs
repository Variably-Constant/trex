//! The counts the byte cuts read, on registers: a span's line feeds, its
//! carriage returns and the line feeds that come right after one; the UTF-16
//! code units its UTF-8 text makes; its zero bytes at even and at odd places;
//! how many of each byte value it holds; and the bit cut's two forms of
//! these: how many of its bits are set, and the values of its atoms of nine
//! to sixteen bits read high bit first.
//!
//! Each count is a sum over the bytes, so any grouping gives it. A register of
//! bytes is compared at once, the bytes that match are a mask, and the masks'
//! bits are counted: by the population count where the rung has one, and on the
//! baseline by taking each mask from a register of byte counters, which are
//! added into the totals before one could pass 255. A line feed after a
//! carriage return is the line feeds' mask met with the carriage returns' moved
//! one place on, the last place of a register carried into the next. The
//! bytes past the last whole register, and every byte where the rung names no
//! registers, are counted in runs short enough for one byte to hold a run's
//! count.
//!
//! The counts of each byte value have no register form. From 4 KB they go
//! through four tables in turn, a byte each, so a run of one value does not
//! wait on one counter, and the tables are added at the end. Which values a
//! span holds has none either: a table takes a one for each byte, eight bytes a
//! step.
//!
//! Calling a `#[target_feature]` function on a CPU without the feature is
//! undefined behavior. [`crate::isa`] discharges that precondition, reporting
//! the rung this CPU can run from a probe resolved once for the process.
#![allow(unsafe_code)]

/// The line feeds of `bytes`, its carriage returns, and how many of its line
/// feeds come right after a carriage return.
#[must_use]
pub(crate) fn line_marks(bytes: &[u8]) -> (u64, u64, u64) {
    #[cfg(target_arch = "x86_64")]
    let (feeds, returns, pairs, at) = x86::line_marks(bytes);
    #[cfg(not(target_arch = "x86_64"))]
    let (feeds, returns, pairs, at) = (0, 0, 0, 0);
    let (more_feeds, more_returns, more_pairs) = line_marks_from(bytes, at);
    (feeds + more_feeds, returns + more_returns, pairs + more_pairs)
}

/// How many bytes of `bytes` `is` is true of, counted in runs of 255 bytes,
/// each run's count one byte wide.
fn count_where(bytes: &[u8], is: impl Fn(u8) -> bool) -> u64 {
    bytes.chunks(255).map(|run| u64::from(run.iter().map(|&byte| u8::from(is(byte))).sum::<u8>())).sum()
}

/// How many places have a carriage return in `before` and a line feed in
/// `after`, the two as long as each other, counted as [`count_where`] counts.
fn count_pairs(before: &[u8], after: &[u8]) -> u64 {
    let runs = before.chunks(255).zip(after.chunks(255));
    runs.map(|(returns, feeds)| u64::from(returns.iter().zip(feeds).map(|(&r, &f)| u8::from(r == b'\r' && f == b'\n')).sum::<u8>())).sum()
}

/// [`line_marks`] of the bytes from place `from` on, with no registers named.
/// A line feed at `from` pairs with a carriage return at the place before it.
fn line_marks_from(bytes: &[u8], from: usize) -> (u64, u64, u64) {
    let rest = &bytes[from..];
    // The first line feed that has a byte before it is at `from`, or at place
    // 1 where `from` is the start.
    let first = from.max(1);
    let pairs = if first < bytes.len() { count_pairs(&bytes[first - 1..bytes.len() - 1], &bytes[first..]) } else { 0 };
    (count_where(rest, |byte| byte == b'\n'), count_where(rest, |byte| byte == b'\r'), pairs)
}

/// How many UTF-16 code units the UTF-8 text `bytes` makes: one for each byte
/// that is no continuation byte, and one more for each byte at or above 0xF0,
/// which opens a character beyond the Basic Multilingual Plane.
#[must_use]
pub(crate) fn utf16_units(bytes: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    let (units, at) = x86::utf16_units(bytes);
    #[cfg(not(target_arch = "x86_64"))]
    let (units, at) = (0, 0);
    units + utf16_units_from(&bytes[at..])
}

/// [`utf16_units`] with no registers named, counted in runs of 127 bytes, each
/// run's count one byte wide: a byte counts twice at most.
fn utf16_units_from(bytes: &[u8]) -> usize {
    bytes.chunks(127).map(|run| usize::from(run.iter().map(|&byte| u8::from(byte & 0xC0 != 0x80) + u8::from(byte >= 0xF0)).sum::<u8>())).sum()
}

/// The zero bytes of `bytes` at even places and at odd places, its first byte
/// at place 0.
#[must_use]
pub(crate) fn nul_parity(bytes: &[u8]) -> (usize, usize) {
    #[cfg(target_arch = "x86_64")]
    let (even, odd, at) = x86::nul_parity(bytes);
    #[cfg(not(target_arch = "x86_64"))]
    let (even, odd, at) = (0, 0, 0);
    let (more_even, more_odd) = nul_parity_from(&bytes[at..]);
    (even + more_even, odd + more_odd)
}

/// [`nul_parity`] a pair of bytes at a time, of bytes that start at an even
/// place.
fn nul_parity_from(bytes: &[u8]) -> (usize, usize) {
    let (pairs, rest) = bytes.as_chunks::<2>();
    let even = pairs.iter().filter(|pair| pair[0] == 0).count() + usize::from(rest.first() == Some(&0));
    let odd = pairs.iter().filter(|pair| pair[1] == 0).count();
    (even, odd)
}

/// Which byte values `bytes` holds, one bit for each, the bit of value `v` bit
/// `v & 63` of word `v >> 6`.
///
/// A table of a byte a value takes a one for each byte, eight bytes of the
/// input a step, each from one word read once, so the steps do not wait on one
/// another; the table's 256 bytes are then gathered eight to a multiply into
/// the four words.
#[must_use]
pub(crate) fn present(bytes: &[u8]) -> [u64; 4] {
    let mut seen = [0u8; 256];
    let (eights, rest) = bytes.as_chunks::<8>();
    for eight in eights {
        let word = u64::from_le_bytes(*eight);
        seen[(word & 0xFF) as usize] = 1;
        seen[((word >> 8) & 0xFF) as usize] = 1;
        seen[((word >> 16) & 0xFF) as usize] = 1;
        seen[((word >> 24) & 0xFF) as usize] = 1;
        seen[((word >> 32) & 0xFF) as usize] = 1;
        seen[((word >> 40) & 0xFF) as usize] = 1;
        seen[((word >> 48) & 0xFF) as usize] = 1;
        seen[(word >> 56) as usize] = 1;
    }
    for &byte in rest {
        seen[usize::from(byte)] = 1;
    }
    let (groups, _) = seen.as_chunks::<8>();
    std::array::from_fn(|word| {
        let eights = groups[word * 8..word * 8 + 8].iter().enumerate();
        eights.fold(0u64, |bits, (group, eight)| bits | ((u64::from_le_bytes(*eight).wrapping_mul(GATHER) >> 56) << (group * 8)))
    })
}

/// Eight bytes of zero or one, the first the lowest, times this have the eight
/// as bits in the product's top byte, the first the lowest: byte `i` meets the
/// constant's bit `7 * (8 - i)` at bit `56 + i`, and no two of the sixty-four
/// partial products share a bit, so none carries.
const GATHER: u64 = 0x0102_0408_1020_4080;

/// Whether the rung reads atoms of nine to sixteen bits on registers.
#[must_use]
pub(crate) fn atoms_on_registers() -> bool {
    cfg!(target_arch = "x86_64") && crate::isa::tier() >= crate::isa::Tier::V3
}

/// The values of atoms of `width` bits, nine to sixteen, read high bit first
/// from the start of `bytes`, written into `out` from its start on the
/// widest registers the rung allows: how many were written, a multiple of
/// eight, and none where the rung has no registers for them.
#[cfg(target_arch = "x86_64")]
#[must_use]
pub(crate) fn atoms_high(bytes: &[u8], width: u32, out: &mut [u16]) -> usize {
    x86::atoms_high(bytes, width, out)
}

/// How many bits of `bytes` are set.
#[must_use]
pub(crate) fn ones(bytes: &[u8]) -> u64 {
    #[cfg(target_arch = "x86_64")]
    let (count, at) = x86::ones(bytes);
    #[cfg(not(target_arch = "x86_64"))]
    let (count, at) = (0, 0);
    count + ones_from(&bytes[at..])
}

/// [`ones`] with no registers named: eight bytes a step, each word's bits
/// counted as the target counts them, and the bytes past the last word one
/// at a time.
fn ones_from(bytes: &[u8]) -> u64 {
    let (words, rest) = bytes.as_chunks::<8>();
    let whole: u64 = words.iter().map(|word| u64::from(u64::from_le_bytes(*word).count_ones())).sum();
    whole + rest.iter().map(|&byte| u64::from(byte.count_ones())).sum::<u64>()
}

/// The length from which [`byte_counts`] counts through four tables. Under it
/// one table is filled, since four are 4 KB to clear and to add: over prose,
/// a log and text of three-byte characters, four tables took 1.01 to 1.07 of
/// one table's time at 2 KB, 0.87 to 0.97 at 4 KB and 0.79 to 0.86 at 64 KB.
const FOUR_TABLES_FROM: usize = 4096;

/// How many bytes four tables take before they are added into the counts: a
/// table's count of one value stays under 2^32.
const A_RUN: usize = 1 << 30;

/// How many of each byte value `bytes` holds.
#[must_use]
pub(crate) fn byte_counts(bytes: &[u8]) -> [u64; 256] {
    if bytes.len() < FOUR_TABLES_FROM { by_one_table(bytes) } else { by_four_tables(bytes) }
}

/// [`byte_counts`] a byte at a step into one table.
fn by_one_table(bytes: &[u8]) -> [u64; 256] {
    let mut counts = [0u64; 256];
    for &byte in bytes {
        counts[usize::from(byte)] += 1;
    }
    counts
}

/// [`byte_counts`] through four tables in turn, a byte each, added at the end
/// of each run of [`A_RUN`] bytes.
fn by_four_tables(bytes: &[u8]) -> [u64; 256] {
    let mut counts = [0u64; 256];
    for run in bytes.chunks(A_RUN) {
        let mut tables = [[0u32; 256]; 4];
        let (fours, rest) = run.as_chunks::<4>();
        for four in fours {
            tables[0][usize::from(four[0])] += 1;
            tables[1][usize::from(four[1])] += 1;
            tables[2][usize::from(four[2])] += 1;
            tables[3][usize::from(four[3])] += 1;
        }
        for &byte in rest {
            tables[0][usize::from(byte)] += 1;
        }
        for (value, count) in counts.iter_mut().enumerate() {
            *count += u64::from(tables[0][value]) + u64::from(tables[1][value]) + u64::from(tables[2][value]) + u64::from(tables[3][value]);
        }
    }
    counts
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use core::arch::x86_64::{
        __m128i, _mm_add_epi64, _mm_and_si128, _mm_cmpeq_epi8, _mm_cmpgt_epi8, _mm_cvtsi128_si64, _mm_loadu_si128, _mm_max_epu8, _mm_or_si128,
        _mm_sad_epu8, _mm_set1_epi8, _mm_set1_epi16, _mm_setzero_si128, _mm_slli_si128, _mm_srli_si128, _mm_storeu_si128, _mm_sub_epi8,
        _mm256_and_si256, _mm256_castsi128_si256, _mm256_castsi256_si128, _mm256_cmpeq_epi8, _mm256_cmpgt_epi8, _mm256_inserti128_si256,
        _mm256_loadu_si256, _mm256_max_epu8, _mm256_movemask_epi8, _mm256_packus_epi32, _mm256_permute4x64_epi64, _mm256_set1_epi8,
        _mm256_set1_epi32, _mm256_setzero_si256, _mm256_shuffle_epi8, _mm256_srlv_epi32, _mm512_cmpeq_epi8_mask, _mm512_cmpge_epu8_mask,
        _mm512_cmpgt_epi8_mask, _mm512_loadu_si512, _mm512_set1_epi8, _mm512_setzero_si512,
    };

    use crate::isa::Tier;

    /// The byte a continuation byte is at most, read as a signed byte: 0xBF.
    const LAST_CONTINUATION: i8 = -65;
    /// The first byte that opens a four-byte character, as a signed byte: 0xF0.
    const FIRST_OF_FOUR: i8 = -16;

    /// The line marks on the widest registers the rung allows: the line feeds,
    /// the carriage returns, the pairs, and how many bytes they took.
    pub(super) fn line_marks(bytes: &[u8]) -> (u64, u64, u64, usize) {
        let rung = crate::isa::tier();
        // SAFETY on each arm: the rung is resolved once per process from the
        // CPU's own feature report, lowered by any cap, and a rung has every
        // feature its body was compiled for.
        unsafe {
            if rung >= Tier::V4 {
                line_marks_512(bytes)
            } else if rung >= Tier::V3 {
                line_marks_256(bytes)
            } else if rung >= Tier::V1 {
                line_marks_128(bytes)
            } else {
                (0, 0, 0, 0)
            }
        }
    }

    /// The UTF-16 units on the widest registers the rung allows, and how many
    /// bytes they took.
    pub(super) fn utf16_units(bytes: &[u8]) -> (usize, usize) {
        let rung = crate::isa::tier();
        // SAFETY on each arm: as in `line_marks`.
        unsafe {
            if rung >= Tier::V4 {
                utf16_units_512(bytes)
            } else if rung >= Tier::V3 {
                utf16_units_256(bytes)
            } else if rung >= Tier::V1 {
                utf16_units_128(bytes)
            } else {
                (0, 0)
            }
        }
    }

    /// The zero bytes at even and at odd places on the widest registers the
    /// rung allows, and how many bytes they took, an even number.
    pub(super) fn nul_parity(bytes: &[u8]) -> (usize, usize, usize) {
        let rung = crate::isa::tier();
        // SAFETY on each arm: as in `line_marks`.
        unsafe {
            if rung >= Tier::V4 {
                nul_parity_512(bytes)
            } else if rung >= Tier::V3 {
                nul_parity_256(bytes)
            } else if rung >= Tier::V1 {
                nul_parity_128(bytes)
            } else {
                (0, 0, 0)
            }
        }
    }

    /// The set bits of the whole eight-byte words of `bytes`, by the
    /// population count where the rung has one, and how many bytes they took.
    pub(super) fn ones(bytes: &[u8]) -> (u64, usize) {
        let rung = crate::isa::tier();
        // SAFETY: as in `line_marks`.
        unsafe { if rung >= Tier::V2 { ones_popcnt(bytes) } else { (0, 0) } }
    }

    /// The values of atoms of `width` bits, nine to sixteen, read high bit
    /// first, on the widest registers the rung allows: how many were written
    /// into `out`, a multiple of eight.
    pub(super) fn atoms_high(bytes: &[u8], width: u32, out: &mut [u16]) -> usize {
        if !(9..=16).contains(&width) {
            return 0;
        }
        let rung = crate::isa::tier();
        // SAFETY: as in `line_marks`.
        unsafe { if rung >= Tier::V3 { atoms_high_256(bytes, width, out) } else { 0 } }
    }

    /// The sum of a register's sixteen byte counters.
    #[inline]
    #[target_feature(enable = "sse2")]
    fn summed(counters: __m128i) -> u64 {
        let halves = _mm_sad_epu8(counters, _mm_setzero_si128());
        _mm_cvtsi128_si64(_mm_add_epi64(halves, _mm_srli_si128::<8>(halves))).cast_unsigned()
    }

    /// Sixteen bytes a step on the baseline, which has no population count:
    /// each mask is taken from a register of byte counters, one count a byte
    /// a step at most, added out every 255 steps.
    #[target_feature(enable = "sse2")]
    pub(super) fn line_marks_128(bytes: &[u8]) -> (u64, u64, u64, usize) {
        let (feed, ret, zero) = (_mm_set1_epi8(b'\n'.cast_signed()), _mm_set1_epi8(b'\r'.cast_signed()), _mm_setzero_si128());
        let (blocks, _) = bytes.as_chunks::<16>();
        let (mut feeds, mut returns, mut pairs) = (0u64, 0u64, 0u64);
        // The carriage returns of the register before, as its mask.
        let mut before = zero;
        for run in blocks.chunks(255) {
            let (mut feed_counters, mut return_counters, mut pair_counters) = (zero, zero, zero);
            for block in run {
                // SAFETY: a block holds sixteen bytes.
                let v = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
                let (f, r) = (_mm_cmpeq_epi8(v, feed), _mm_cmpeq_epi8(v, ret));
                let moved = _mm_or_si128(_mm_slli_si128::<1>(r), _mm_srli_si128::<15>(before));
                feed_counters = _mm_sub_epi8(feed_counters, f);
                return_counters = _mm_sub_epi8(return_counters, r);
                pair_counters = _mm_sub_epi8(pair_counters, _mm_and_si128(f, moved));
                before = r;
            }
            feeds += summed(feed_counters);
            returns += summed(return_counters);
            pairs += summed(pair_counters);
        }
        (feeds, returns, pairs, blocks.len() * 16)
    }

    /// Sixteen bytes a step on the baseline, as [`line_marks_128`] counts: a
    /// byte counts once as no continuation byte and once more at 0xF0 or
    /// above, two counts a byte a step at most, added out every 127 steps.
    #[target_feature(enable = "sse2")]
    pub(super) fn utf16_units_128(bytes: &[u8]) -> (usize, usize) {
        let (last, four, zero) = (_mm_set1_epi8(LAST_CONTINUATION), _mm_set1_epi8(FIRST_OF_FOUR), _mm_setzero_si128());
        let (blocks, _) = bytes.as_chunks::<16>();
        let mut units = 0u64;
        for run in blocks.chunks(127) {
            let mut counters = zero;
            for block in run {
                // SAFETY: a block holds sixteen bytes.
                let v = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
                let opens = _mm_cmpgt_epi8(v, last);
                let of_four = _mm_cmpeq_epi8(_mm_max_epu8(v, four), v);
                counters = _mm_sub_epi8(_mm_sub_epi8(counters, opens), of_four);
            }
            units += summed(counters);
        }
        (units as usize, blocks.len() * 16)
    }

    /// Sixteen bytes a step on the baseline, as [`line_marks_128`] counts: the
    /// zero bytes, and those of them at even places.
    #[target_feature(enable = "sse2")]
    pub(super) fn nul_parity_128(bytes: &[u8]) -> (usize, usize, usize) {
        let (zero, even_places) = (_mm_setzero_si128(), _mm_set1_epi16(0x00FF));
        let (blocks, _) = bytes.as_chunks::<16>();
        let (mut all, mut even) = (0u64, 0u64);
        for run in blocks.chunks(255) {
            let (mut all_counters, mut even_counters) = (zero, zero);
            for block in run {
                // SAFETY: a block holds sixteen bytes.
                let v = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
                let nul = _mm_cmpeq_epi8(v, zero);
                all_counters = _mm_sub_epi8(all_counters, nul);
                even_counters = _mm_sub_epi8(even_counters, _mm_and_si128(nul, even_places));
            }
            all += summed(all_counters);
            even += summed(even_counters);
        }
        (even as usize, (all - even) as usize, blocks.len() * 16)
    }

    /// Thirty-two bytes a step: each compare's mask moved to a word and its
    /// bits counted.
    #[target_feature(enable = "avx2,popcnt")]
    pub(super) fn line_marks_256(bytes: &[u8]) -> (u64, u64, u64, usize) {
        let (feed, ret) = (_mm256_set1_epi8(b'\n'.cast_signed()), _mm256_set1_epi8(b'\r'.cast_signed()));
        let (blocks, _) = bytes.as_chunks::<32>();
        let (mut feeds, mut returns, mut pairs, mut carried) = (0u64, 0u64, 0u64, 0u32);
        for block in blocks {
            // SAFETY: a block holds thirty-two bytes.
            let v = unsafe { _mm256_loadu_si256(block.as_ptr().cast()) };
            let f = _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, feed)).cast_unsigned();
            let r = _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, ret)).cast_unsigned();
            feeds += u64::from(f.count_ones());
            returns += u64::from(r.count_ones());
            pairs += u64::from((f & (r << 1 | carried)).count_ones());
            carried = r >> 31;
        }
        (feeds, returns, pairs, blocks.len() * 32)
    }

    /// Thirty-two bytes a step, as [`line_marks_256`] counts.
    #[target_feature(enable = "avx2,popcnt")]
    pub(super) fn utf16_units_256(bytes: &[u8]) -> (usize, usize) {
        let (last, four) = (_mm256_set1_epi8(LAST_CONTINUATION), _mm256_set1_epi8(FIRST_OF_FOUR));
        let (blocks, _) = bytes.as_chunks::<32>();
        let mut units = 0usize;
        for block in blocks {
            // SAFETY: a block holds thirty-two bytes.
            let v = unsafe { _mm256_loadu_si256(block.as_ptr().cast()) };
            let opens = _mm256_movemask_epi8(_mm256_cmpgt_epi8(v, last)).cast_unsigned();
            let of_four = _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_max_epu8(v, four), v)).cast_unsigned();
            units += opens.count_ones() as usize + of_four.count_ones() as usize;
        }
        (units, blocks.len() * 32)
    }

    /// Thirty-two bytes a step, as [`line_marks_256`] counts.
    #[target_feature(enable = "avx2,popcnt")]
    pub(super) fn nul_parity_256(bytes: &[u8]) -> (usize, usize, usize) {
        let zero = _mm256_setzero_si256();
        let (blocks, _) = bytes.as_chunks::<32>();
        let (mut even, mut odd) = (0usize, 0usize);
        for block in blocks {
            // SAFETY: a block holds thirty-two bytes.
            let v = unsafe { _mm256_loadu_si256(block.as_ptr().cast()) };
            let nul = _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, zero)).cast_unsigned();
            even += (nul & 0x5555_5555).count_ones() as usize;
            odd += (nul & 0xAAAA_AAAA).count_ones() as usize;
        }
        (even, odd, blocks.len() * 32)
    }

    /// Sixty-four bytes a step: each compare is a mask register, its bits
    /// counted.
    #[target_feature(enable = "avx512f,avx512bw,popcnt")]
    pub(super) fn line_marks_512(bytes: &[u8]) -> (u64, u64, u64, usize) {
        let (feed, ret) = (_mm512_set1_epi8(b'\n'.cast_signed()), _mm512_set1_epi8(b'\r'.cast_signed()));
        let (blocks, _) = bytes.as_chunks::<64>();
        let (mut feeds, mut returns, mut pairs, mut carried) = (0u64, 0u64, 0u64, 0u64);
        for block in blocks {
            // SAFETY: a block holds sixty-four bytes.
            let v = unsafe { _mm512_loadu_si512(block.as_ptr().cast()) };
            let (f, r) = (_mm512_cmpeq_epi8_mask(v, feed), _mm512_cmpeq_epi8_mask(v, ret));
            feeds += u64::from(f.count_ones());
            returns += u64::from(r.count_ones());
            pairs += u64::from((f & (r << 1 | carried)).count_ones());
            carried = r >> 63;
        }
        (feeds, returns, pairs, blocks.len() * 64)
    }

    /// Sixty-four bytes a step, as [`line_marks_512`] counts.
    #[target_feature(enable = "avx512f,avx512bw,popcnt")]
    pub(super) fn utf16_units_512(bytes: &[u8]) -> (usize, usize) {
        let (last, four) = (_mm512_set1_epi8(LAST_CONTINUATION), _mm512_set1_epi8(FIRST_OF_FOUR));
        let (blocks, _) = bytes.as_chunks::<64>();
        let mut units = 0usize;
        for block in blocks {
            // SAFETY: a block holds sixty-four bytes.
            let v = unsafe { _mm512_loadu_si512(block.as_ptr().cast()) };
            units += _mm512_cmpgt_epi8_mask(v, last).count_ones() as usize + _mm512_cmpge_epu8_mask(v, four).count_ones() as usize;
        }
        (units, blocks.len() * 64)
    }

    /// Sixty-four bytes a step, as [`line_marks_512`] counts.
    #[target_feature(enable = "avx512f,avx512bw,popcnt")]
    pub(super) fn nul_parity_512(bytes: &[u8]) -> (usize, usize, usize) {
        let zero = _mm512_setzero_si512();
        let (blocks, _) = bytes.as_chunks::<64>();
        let (mut even, mut odd) = (0usize, 0usize);
        for block in blocks {
            // SAFETY: a block holds sixty-four bytes.
            let v = unsafe { _mm512_loadu_si512(block.as_ptr().cast()) };
            let nul = _mm512_cmpeq_epi8_mask(v, zero);
            even += (nul & 0x5555_5555_5555_5555).count_ones() as usize;
            odd += (nul & 0xAAAA_AAAA_AAAA_AAAA).count_ones() as usize;
        }
        (even, odd, blocks.len() * 64)
    }

    /// Eight bytes a step, each word's bits counted by the population count.
    #[target_feature(enable = "popcnt")]
    pub(super) fn ones_popcnt(bytes: &[u8]) -> (u64, usize) {
        let (words, _) = bytes.as_chunks::<8>();
        (words.iter().map(|word| u64::from(u64::from_le_bytes(*word).count_ones())).sum(), words.len() * 8)
    }

    /// Eight atoms a step. Eight atoms take `width` bytes, so every step
    /// starts at a byte and gathers the same way: atoms 0 to 3 from the
    /// sixteen bytes at the step's first byte and atoms 4 to 7 from the
    /// sixteen at the byte atom 4 starts in, each atom's four bytes gathered
    /// high byte first into a 32-bit lane, moved down by the bits after it in
    /// the lane, and masked, then the eight lanes narrowed to 16 bits.
    #[target_feature(enable = "avx2")]
    pub(super) fn atoms_high_256(bytes: &[u8], width: u32, out: &mut [u16]) -> usize {
        let w = width as usize;
        let second = (4 * w) >> 3;
        let mut gather = [0u8; 32];
        let mut moves = [0u32; 8];
        for (i, shift) in moves.iter_mut().enumerate() {
            let bit = i * w;
            let base = if i < 4 { 0 } else { second };
            let byte = (bit >> 3) - base;
            let slot = (i >> 2) * 16 + (i & 3) * 4;
            for (k, place) in gather[slot..slot + 4].iter_mut().enumerate() {
                *place = (byte + 3 - k) as u8;
            }
            *shift = (32 - (bit & 7) - w) as u32;
        }
        // SAFETY: each array holds the 32 bytes a load reads.
        let (gather, moves) = unsafe { (_mm256_loadu_si256(gather.as_ptr().cast()), _mm256_loadu_si256(moves.as_ptr().cast())) };
        let mask = _mm256_set1_epi32(((1u32 << w) - 1).cast_signed());
        let reach = second + 16;
        let steps = if bytes.len() < reach { 0 } else { ((bytes.len() - reach) / w + 1).min(out.len() / 8) };
        for step in 0..steps {
            let at = step * w;
            let (low, high) = (&bytes[at..at + 16], &bytes[at + second..at + second + 16]);
            // SAFETY: each slice holds the sixteen bytes a load reads.
            let (low, high) = unsafe { (_mm_loadu_si128(low.as_ptr().cast()), _mm_loadu_si128(high.as_ptr().cast())) };
            let both = _mm256_inserti128_si256::<1>(_mm256_castsi128_si256(low), high);
            let lanes = _mm256_and_si256(_mm256_srlv_epi32(_mm256_shuffle_epi8(both, gather), moves), mask);
            let narrowed = _mm256_permute4x64_epi64::<0b00_00_10_00>(_mm256_packus_epi32(lanes, lanes));
            let slot = &mut out[step * 8..step * 8 + 8];
            // SAFETY: the slice holds the eight 16-bit values a store writes.
            unsafe { _mm_storeu_si128(slot.as_mut_ptr().cast(), _mm256_castsi256_si128(narrowed)) };
        }
        steps * 8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seeded stream `tools/cut_oracle.py` draws from.
    struct Draws(u64);

    impl Draws {
        fn draw(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// The pieces a kind of input is drawn from, as `tools/cut_oracle.py` has
    /// them: text with every line ending, text of every UTF-8 width, and bytes
    /// thick with zeros.
    const KINDS: [&[&str]; 3] = [
        &["a", "b", " ", "\n", "\r\n", "\r", "\n\n", "\r\r\n", "word", "\t"],
        &["a", "e", "\u{E9}", "\u{4E2D}", "\u{1F600}", " ", "\n", "\u{A0}", "\u{10FFFF}", "z"],
        &["\0", "\0\0", "a", "\0b", "c\0", "\n", "ab", "\0\0\0", "\r\n", "x"],
    ];

    /// Whole pieces of the kind `kind`, drawn until the bytes reach `count`,
    /// as the oracle draws them: `count` bytes or a few more, and text where
    /// the pieces are.
    fn drawn(kind: usize, count: usize) -> Vec<u8> {
        let mut draws = Draws(0x9E37_79B9_7F4A_7C15 ^ (kind as u64 * 1_000_003 + count as u64));
        let mut out = Vec::with_capacity(count + 8);
        while out.len() < count {
            let piece = KINDS[kind][(draws.draw() >> 33) as usize % KINDS[kind].len()];
            out.extend_from_slice(piece.as_bytes());
        }
        out
    }

    /// A span's 256 counts as one number: the sum over the values v of the
    /// count of v times 1,000,003 to the power v, modulo 2^61 - 1, as the
    /// oracle sums it.
    fn digest(counts: &[u64; 256]) -> u64 {
        const MODULUS: u128 = (1 << 61) - 1;
        let (mut total, mut power) = (0u128, 1u128);
        for &count in counts {
            total = (total + u128::from(count) * power) % MODULUS;
            power = power * 1_000_003 % MODULUS;
        }
        u64::try_from(total).expect("under 2^61")
    }

    /// A row of [`ORACLE`]: the kind, the length asked for, the line feeds, the
    /// carriage returns, the line feeds right after a carriage return, the
    /// UTF-16 code units, the zeros at even and at odd places, and the digest
    /// of the count of each byte value.
    type Row = (usize, usize, u64, u64, u64, usize, usize, usize, u64);

    /// Python's counts of each kind's drawn bytes, by
    /// `python -u -I -X utf8 tools/cut_oracle.py`, the code units the ones its
    /// codecs make of the text.
    const ORACLE: [Row; 72] = [
        (0, 0, 0, 0, 0, 0, 0, 0, 0),
        (0, 1, 0, 1, 0, 1, 0, 0, 1250534689913523303),
        (0, 2, 0, 1, 0, 5, 0, 0, 1000610171691108185),
        (0, 15, 5, 9, 5, 16, 0, 0, 2232629501747079192),
        (0, 16, 5, 0, 0, 18, 0, 0, 578745335134842178),
        (0, 17, 4, 3, 1, 17, 0, 0, 1280782880519140119),
        (0, 31, 13, 11, 6, 32, 0, 0, 2196690364130439804),
        (0, 32, 14, 8, 5, 32, 0, 0, 1132529932958729419),
        (0, 33, 5, 5, 3, 33, 0, 0, 1444732499632898322),
        (0, 63, 16, 10, 6, 63, 0, 0, 1261419651166524944),
        (0, 64, 19, 16, 10, 65, 0, 0, 2277313535124872690),
        (0, 65, 17, 15, 9, 67, 0, 0, 2015565275032477497),
        (0, 127, 28, 24, 15, 127, 0, 0, 2084648617575761047),
        (0, 128, 43, 38, 20, 130, 0, 0, 443176666179896628),
        (0, 129, 35, 29, 18, 131, 0, 0, 2256607403084523270),
        (0, 255, 71, 59, 33, 257, 0, 0, 325847148951609305),
        (0, 256, 75, 58, 35, 256, 0, 0, 2241017481642461525),
        (0, 1000, 278, 243, 131, 1000, 0, 0, 170266310238238315),
        (0, 2048, 625, 493, 286, 2048, 0, 0, 451742794445604663),
        (0, 4096, 1173, 988, 527, 4096, 0, 0, 1311834933204806767),
        (0, 4097, 1224, 933, 512, 4097, 0, 0, 1205187031848201663),
        (0, 65536, 19260, 15217, 8461, 65539, 0, 0, 1078910898516759112),
        (0, 70001, 20666, 16511, 9110, 70001, 0, 0, 1586118989002261242),
        (0, 1048581, 308605, 246388, 135576, 1048581, 0, 0, 1558450938056578740),
        (1, 0, 0, 0, 0, 0, 0, 0, 0),
        (1, 1, 1, 0, 0, 1, 0, 0, 118580385041196403),
        (1, 2, 1, 0, 0, 2, 0, 0, 1849521112328963252),
        (1, 15, 2, 0, 0, 9, 0, 0, 933066458078309436),
        (1, 16, 0, 0, 0, 9, 0, 0, 769821234815475768),
        (1, 17, 0, 0, 0, 12, 0, 0, 2130056306243746994),
        (1, 31, 1, 0, 0, 20, 0, 0, 135330012116854533),
        (1, 32, 1, 0, 0, 21, 0, 0, 871108615102246630),
        (1, 33, 2, 0, 0, 20, 0, 0, 715752747411629708),
        (1, 63, 1, 0, 0, 39, 0, 0, 1233096873106153949),
        (1, 64, 8, 0, 0, 41, 0, 0, 2174558512886902042),
        (1, 65, 4, 0, 0, 44, 0, 0, 490625243642982508),
        (1, 127, 5, 0, 0, 76, 0, 0, 4535320643178917),
        (1, 128, 9, 0, 0, 77, 0, 0, 755698275852964574),
        (1, 129, 4, 0, 0, 79, 0, 0, 1403966260160471060),
        (1, 255, 14, 0, 0, 153, 0, 0, 2036439020642827831),
        (1, 256, 13, 0, 0, 155, 0, 0, 1576207503649287022),
        (1, 1000, 47, 0, 0, 593, 0, 0, 1966897283186532442),
        (1, 2048, 93, 0, 0, 1227, 0, 0, 662006935087072047),
        (1, 4096, 209, 0, 0, 2479, 0, 0, 1575123057672398541),
        (1, 4097, 197, 0, 0, 2474, 0, 0, 284983822171859433),
        (1, 65536, 3297, 0, 0, 39425, 0, 0, 1225518325257968897),
        (1, 70001, 3501, 0, 0, 41929, 0, 0, 212460849167163919),
        (1, 1048581, 52492, 0, 0, 629176, 0, 0, 1339987221329157044),
        (2, 0, 0, 0, 0, 0, 0, 0, 0),
        (2, 1, 0, 0, 0, 2, 1, 1, 2),
        (2, 2, 0, 0, 0, 4, 2, 2, 4),
        (2, 15, 0, 0, 0, 15, 6, 4, 2288815228960194785),
        (2, 16, 1, 0, 0, 17, 5, 3, 1659647663521912606),
        (2, 17, 1, 0, 0, 18, 4, 5, 1750836730491476756),
        (2, 31, 3, 0, 0, 31, 4, 7, 1045172225888134270),
        (2, 32, 3, 2, 2, 32, 7, 6, 576549609162872085),
        (2, 33, 5, 1, 1, 34, 8, 7, 188369900862446224),
        (2, 63, 3, 1, 1, 64, 23, 21, 919803239949144741),
        (2, 64, 9, 5, 5, 65, 17, 18, 692529753304625538),
        (2, 65, 3, 1, 1, 66, 22, 18, 643731901570089527),
        (2, 127, 14, 4, 4, 127, 32, 34, 31158112976448151),
        (2, 128, 17, 7, 7, 129, 32, 25, 2038982844533389610),
        (2, 129, 22, 8, 8, 130, 28, 24, 132808017670134020),
        (2, 255, 24, 9, 9, 255, 60, 74, 512021872157226353),
        (2, 256, 32, 18, 18, 256, 63, 64, 686312531585895409),
        (2, 1000, 103, 53, 53, 1000, 234, 233, 1556419507341494067),
        (2, 2048, 226, 117, 117, 2049, 511, 504, 713493270071517511),
        (2, 4096, 461, 217, 217, 4096, 986, 990, 90947744237593022),
        (2, 4097, 484, 243, 243, 4097, 975, 972, 634120449493597408),
        (2, 65536, 7901, 3967, 3967, 65538, 15333, 15413, 48253322001029649),
        (2, 70001, 8290, 4108, 4108, 70002, 16576, 16520, 506501629880652845),
        (2, 1048581, 123222, 61724, 61724, 1048582, 246934, 247064, 305080694765418982),
    ];

    #[test]
    fn the_counts_agree_with_python() {
        for &(kind, n, feeds, returns, pairs, units, even, odd, counts) in &ORACLE {
            let bytes = drawn(kind, n);
            assert_eq!(line_marks(&bytes), (feeds, returns, pairs), "line marks of kind {kind} drawn to {n} bytes");
            assert_eq!(utf16_units(&bytes), units, "units of kind {kind} drawn to {n} bytes");
            assert_eq!(nul_parity(&bytes), (even, odd), "zeros of kind {kind} drawn to {n} bytes");
            assert_eq!(digest(&byte_counts(&bytes)), counts, "counts of kind {kind} drawn to {n} bytes");
        }
    }

    /// Python's sets of the byte values each kind's drawn bytes hold, by
    /// `python -u -I -X utf8 tools/cut_oracle.py`, the rows after its line
    /// "the values held": the kind, the length asked for, and the four words.
    const HELD: [(usize, usize, [u64; 4]); 21] = [
        (0, 0, [0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000]),
        (0, 1, [0x0000000000002000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000]),
        (0, 7, [0x0000000000002400, 0x0000000600000000, 0x0000000000000000, 0x0000000000000000]),
        (0, 8, [0x0000000000002400, 0x0084801000000000, 0x0000000000000000, 0x0000000000000000]),
        (0, 9, [0x0000000000002400, 0x0000000200000000, 0x0000000000000000, 0x0000000000000000]),
        (0, 2048, [0x0000000100002600, 0x0084801600000000, 0x0000000000000000, 0x0000000000000000]),
        (0, 70001, [0x0000000100002600, 0x0084801600000000, 0x0000000000000000, 0x0000000000000000]),
        (1, 0, [0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000]),
        (1, 1, [0x0000000000000400, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000]),
        (1, 7, [0x0000000000000000, 0x0000000000000000, 0x8100200100008000, 0x0010001000000004]),
        (1, 8, [0x0000000000000400, 0x0400000200000000, 0x0000000100000000, 0x0000000000000004]),
        (1, 9, [0x0000000000000400, 0x0400002200000000, 0x0000000100000000, 0x0000000000000004]),
        (1, 2048, [0x0000000100000400, 0x0400002200000000, 0x8100220181008001, 0x001100100000000C]),
        (1, 70001, [0x0000000100000400, 0x0400002200000000, 0x8100220181008001, 0x001100100000000C]),
        (2, 0, [0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000]),
        (2, 1, [0x0000000000000001, 0x0000000000000000, 0x0000000000000000, 0x0000000000000000]),
        (2, 7, [0x0000000000000001, 0x0000000E00000000, 0x0000000000000000, 0x0000000000000000]),
        (2, 8, [0x0000000000000001, 0x0100000000000000, 0x0000000000000000, 0x0000000000000000]),
        (2, 9, [0x0000000000000001, 0x0100000E00000000, 0x0000000000000000, 0x0000000000000000]),
        (2, 2048, [0x0000000000002401, 0x0100000E00000000, 0x0000000000000000, 0x0000000000000000]),
        (2, 70001, [0x0000000000002401, 0x0100000E00000000, 0x0000000000000000, 0x0000000000000000]),
    ];

    #[test]
    fn the_values_held_agree_with_python() {
        for &(kind, n, words) in &HELD {
            assert_eq!(present(&drawn(kind, n)), words, "kind {kind} drawn to {n} bytes");
        }
    }

    /// The values held are the ones a search for each value finds: at every
    /// length to 300 from every offset to 8, over every kind, over bytes of
    /// every value in turn and over bytes of every value mixed.
    #[test]
    fn the_values_held_are_the_values_a_search_finds() {
        let mut inputs: Vec<Vec<u8>> = (0..KINDS.len()).map(|kind| drawn(kind, 320)).collect();
        inputs.push((0..=255u8).cycle().take(320).collect());
        inputs.push((0..320u32).map(|k| (k.wrapping_mul(2_654_435_761) >> 24) as u8).collect());
        for bytes in &inputs {
            for offset in 0..9 {
                for n in 0..=300 {
                    let part = &bytes[offset..offset + n];
                    let want: [u64; 4] = std::array::from_fn(|word| (0..64).filter(|bit| part.contains(&((word * 64 + bit) as u8))).fold(0u64, |bits, bit| bits | (1 << bit)));
                    assert_eq!(present(part), want, "{n} bytes at {offset}");
                }
            }
        }
    }

    /// The line marks as they are defined, a byte at a step.
    fn marks_a_byte_a_step(bytes: &[u8]) -> (u64, u64, u64) {
        let (mut feeds, mut returns, mut pairs) = (0u64, 0u64, 0u64);
        for (at, &byte) in bytes.iter().enumerate() {
            feeds += u64::from(byte == b'\n');
            returns += u64::from(byte == b'\r');
            pairs += u64::from(byte == b'\n' && at > 0 && bytes[at - 1] == b'\r');
        }
        (feeds, returns, pairs)
    }

    /// The UTF-16 units as they are defined, a byte at a step.
    fn units_a_byte_a_step(bytes: &[u8]) -> usize {
        bytes.iter().map(|&byte| usize::from(byte & 0xC0 != 0x80) + usize::from(byte >= 0xF0)).sum()
    }

    /// The zeros at even and at odd places as they are defined, a byte at a
    /// step.
    fn parity_a_byte_a_step(bytes: &[u8]) -> (usize, usize) {
        let zeros = |from: usize| bytes.iter().skip(from).step_by(2).filter(|&&byte| byte == 0).count();
        (zeros(0), zeros(1))
    }

    /// The dispatched counts, and the forms with no registers named, give the
    /// counts a byte at a step gives at every length to 700, from every offset
    /// to 3, over every kind, and four tables give one table's at every one of
    /// those lengths, short of where they start too.
    #[test]
    fn every_length_counts_as_a_byte_at_a_step_does() {
        for kind in 0..KINDS.len() {
            let bytes = drawn(kind, 720);
            for offset in 0..4 {
                for n in 0..=700 {
                    let part = &bytes[offset..offset + n];
                    assert_eq!(line_marks(part), marks_a_byte_a_step(part), "line marks, kind {kind}, {n} bytes at {offset}");
                    assert_eq!(line_marks_from(part, 0), marks_a_byte_a_step(part), "line marks with no registers, kind {kind}, {n} bytes at {offset}");
                    assert_eq!(utf16_units(part), units_a_byte_a_step(part), "units, kind {kind}, {n} bytes at {offset}");
                    assert_eq!(utf16_units_from(part), units_a_byte_a_step(part), "units with no registers, kind {kind}, {n} bytes at {offset}");
                    assert_eq!(nul_parity(part), parity_a_byte_a_step(part), "zeros, kind {kind}, {n} bytes at {offset}");
                    assert_eq!(nul_parity_from(part), parity_a_byte_a_step(part), "zeros with no registers, kind {kind}, {n} bytes at {offset}");
                    assert_eq!(byte_counts(part), by_one_table(part), "counts, kind {kind}, {n} bytes at {offset}");
                    assert_eq!(by_four_tables(part), by_one_table(part), "four tables, kind {kind}, {n} bytes at {offset}");
                }
            }
        }
    }

    /// The line marks from a place on are the marks of the whole less the
    /// marks before the place: a line feed at the place pairs with a carriage
    /// return before it, and at every place of text thick with both.
    #[test]
    fn the_line_marks_from_a_place_join_the_marks_before_it() {
        let bytes = drawn(0, 700);
        let (feeds, returns, pairs) = marks_a_byte_a_step(&bytes);
        for from in 0..=bytes.len() {
            let (first_feeds, first_returns, first_pairs) = marks_a_byte_a_step(&bytes[..from]);
            assert_eq!(line_marks_from(&bytes, from), (feeds - first_feeds, returns - first_returns, pairs - first_pairs), "from {from}");
        }
    }

    /// Every body, with the form with no registers named over the bytes past
    /// its last register, gives the counts a byte at a step gives, whatever
    /// the rung's cap, on a host that has it: at every length to 300 over
    /// every kind, and over bytes where every place matches, past the steps
    /// after which the baseline's byte counters are added out.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn every_rung_counts_as_a_byte_at_a_step_does() {
        type Marks = fn(&[u8]) -> (u64, u64, u64, usize);
        type Units = fn(&[u8]) -> (usize, usize);
        type Parity = fn(&[u8]) -> (usize, usize, usize);
        let (avx2, avx512) = (
            std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("popcnt"),
            std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") && std::is_x86_feature_detected!("popcnt"),
        );
        // SAFETY in each closure: the body's features were detected on this
        // host just above, or are x86-64's own.
        let mut bodies: Vec<(&str, Marks, Units, Parity)> =
            vec![("128", |b| unsafe { x86::line_marks_128(b) }, |b| unsafe { x86::utf16_units_128(b) }, |b| unsafe { x86::nul_parity_128(b) })];
        if avx2 {
            bodies.push(("256", |b| unsafe { x86::line_marks_256(b) }, |b| unsafe { x86::utf16_units_256(b) }, |b| unsafe { x86::nul_parity_256(b) }));
        }
        if avx512 {
            bodies.push(("512", |b| unsafe { x86::line_marks_512(b) }, |b| unsafe { x86::utf16_units_512(b) }, |b| unsafe { x86::nul_parity_512(b) }));
        }
        let mut inputs: Vec<(String, Vec<u8>)> = Vec::new();
        for kind in 0..KINDS.len() {
            let bytes = drawn(kind, 300);
            for n in 0..=300 {
                inputs.push((format!("kind {kind}, {n} bytes"), bytes[..n].to_vec()));
            }
        }
        for (name, byte) in [("line feeds", b'\n'), ("carriage returns", b'\r'), ("zeros", 0u8), ("0xF4", 0xF4u8)] {
            inputs.push((format!("{name}, 5,000 bytes"), vec![byte; 5000]));
        }
        inputs.push(("pairs, 5,000 bytes".to_string(), b"\r\n".repeat(2500)));
        let mut after_a_feed = vec![b'\n'];
        after_a_feed.extend_from_slice(&b"\r\n".repeat(2500));
        inputs.push(("pairs after a line feed, 5,001 bytes".to_string(), after_a_feed));
        for (what, bytes) in &inputs {
            for &(name, marks, units, parity) in &bodies {
                let (feeds, returns, pairs, at) = marks(bytes);
                let (more_feeds, more_returns, more_pairs) = line_marks_from(bytes, at);
                assert_eq!((feeds + more_feeds, returns + more_returns, pairs + more_pairs), marks_a_byte_a_step(bytes), "{name} line marks, {what}");
                let (counted, at) = units(bytes);
                assert_eq!(counted + utf16_units_from(&bytes[at..]), units_a_byte_a_step(bytes), "{name} units, {what}");
                let (even, odd, at) = parity(bytes);
                let (more_even, more_odd) = nul_parity_from(&bytes[at..]);
                assert_eq!((even + more_even, odd + more_odd), parity_a_byte_a_step(bytes), "{name} zeros, {what}");
            }
        }
    }

    /// Four tables give one table's counts past the length they start at and
    /// over a run of one value.
    #[test]
    fn four_tables_count_as_one_does() {
        let mixed = drawn(1, 70_000);
        assert_eq!(byte_counts(&mixed), by_one_table(&mixed));
        let run = vec![0x41u8; 70_001];
        let counts = byte_counts(&run);
        assert_eq!(counts[0x41], 70_001);
        assert_eq!(counts.iter().sum::<u64>(), 70_001);
    }

    /// The set bits counted eight bytes a step, with the population count and
    /// without it, are the bits a bit at a time counts, at every length to
    /// 300 from every offset to 8, over every kind and over every value.
    #[test]
    fn the_set_bits_count_as_a_bit_at_a_time_counts_them() {
        let mut inputs: Vec<Vec<u8>> = (0..KINDS.len()).map(|kind| drawn(kind, 320)).collect();
        inputs.push((0..=255u8).cycle().take(320).collect());
        for bytes in &inputs {
            for offset in 0..9 {
                for n in 0..=300 {
                    let part = &bytes[offset..offset + n];
                    let want = part.iter().map(|&byte| (0..8).filter(|&k| (byte >> k) & 1 == 1).count() as u64).sum::<u64>();
                    assert_eq!(ones(part), want, "{n} bytes at {offset}");
                    assert_eq!(ones_from(part), want, "{n} bytes at {offset} with no registers");
                }
            }
        }
    }

    /// Atoms read eight a step on registers are the atoms each read alone
    /// gives, at every width the registers take, over bytes of every value,
    /// from every starting byte to 8 and every count of atoms to 400, and the
    /// registers read every whole step of atoms the bytes hold.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn atoms_on_registers_read_as_each_atom_read_alone_does() {
        use crate::bits::{BitOrder, atom};
        let bytes: Vec<u8> = (0..1_200u32).map(|k| (k.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        for width in 9..=16u32 {
            for start in 0..9usize {
                let from = &bytes[start..];
                for count in 0..=400usize {
                    let mut out = vec![0u16; count];
                    let done = atoms_high(from, width, &mut out);
                    let whole = if atoms_on_registers() { count / 8 * 8 } else { 0 };
                    assert_eq!(done, whole, "{width} bits from byte {start}, {count} atoms");
                    for (k, &value) in out[..done].iter().enumerate() {
                        let bit = k as u64 * u64::from(width);
                        assert_eq!(u32::from(value), atom(from, bit, width, BitOrder::High), "{width} bits from byte {start}, atom {k}");
                    }
                }
            }
            let mut out = vec![0u16; 64];
            let short = &bytes[..usize::try_from(width).expect("a width") + 8];
            assert!(atoms_high(short, width, &mut out) <= 8, "no step reads past the bytes");
        }
    }

    /// One round of where the counts of each byte value spend their time, for
    /// a runner that calls it once a round: one table and four tables over the
    /// first four megabytes of the file `TREX_CUT_FIXTURE` names, in pieces of
    /// each length, in an order the round `TREX_ROUND` names rotates. Each arm
    /// prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_CUT_FIXTURE and TREX_ROUND"]
    fn where_the_byte_counts_spend_their_time() {
        type Counts = fn(&[u8]) -> [u64; 256];
        const LENGTHS: [usize; 8] = [64, 128, 256, 512, 1024, 2048, 4096, 65_536];
        const AN_ARM: usize = 4 << 20;
        let path = std::env::var("TREX_CUT_FIXTURE").expect("TREX_CUT_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let all = std::fs::read(&path).expect("the fixture reads");
        assert!(all.len() >= AN_ARM, "the fixture holds four megabytes");
        let forms: [(&str, Counts); 2] = [("one table", by_one_table), ("four tables", by_four_tables)];
        let mut arms: Vec<(String, Counts, usize)> = Vec::new();
        for &(name, form) in &forms {
            for &len in &LENGTHS {
                arms.push((format!("{name} {len}"), form, len));
            }
        }
        for k in 0..arms.len() {
            let (label, form, len) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            let mut seen = 0u64;
            for piece in all[..AN_ARM].chunks_exact(*len) {
                seen ^= form(piece)[usize::from(piece[0])];
            }
            std::hint::black_box(seen);
            println!("arm\t{label}\t{:.6}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }
}
