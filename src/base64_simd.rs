//! Base64 decoding on registers, after Muła and Lemire, "Faster Base64 Encoding
//! and Decoding Using AVX2 Instructions" (arXiv 1704.00605) and "Base64 encoding
//! and decoding at almost the speed of a memory copy" (arXiv 1910.05109).
//!
//! Both alphabets are read at once, `+` and `-` as 62 and `/` and `_` as 63, so a
//! register's characters go through the lookups of [`crate::decoded::base64`]'s
//! table in three parts: the high and the low nibble look up the alphabet, and a
//! byte outside it is one whose two lookups share a bit; the high nibble looks up
//! what to add to a character to reach its value, and the four characters that are
//! not in a run of their high nibble are corrected; multiply-adds then pack each
//! four values of six bits into three bytes.
//!
//! Calling a `#[target_feature]` function on a CPU without the feature is
//! undefined behavior. [`crate::isa`] discharges that precondition, reporting
//! the rung this CPU can run from a probe resolved once for the process.
#![allow(unsafe_code)]

/// How many bytes past the ones it makes [`decode`] writes: it makes `out` this
/// much room beyond three bytes for every four characters.
pub(crate) const SLACK: usize = 64;

/// Decodes the whole registers of characters at the start of `body` onto the end
/// of `out`, making the room it writes into, three bytes for every four
/// characters and [`SLACK`] more: how many characters it took, a multiple of
/// four, or `None` for a character in neither alphabet among them. Where the
/// rung has no registers that look up bytes it takes none and makes no room.
#[inline]
#[cfg(target_arch = "x86_64")]
pub(crate) fn decode(body: &[u8], out: &mut Vec<u8>) -> Option<usize> {
    x86::decode(body, out)
}

/// As the form above, on a CPU with no registers here that look up bytes.
#[inline]
#[cfg(not(target_arch = "x86_64"))]
pub(crate) fn decode(_body: &[u8], _out: &mut Vec<u8>) -> Option<usize> {
    Some(0)
}

/// The place of the first line feed or carriage return in `bytes` from `from`, or
/// the end.
#[must_use]
pub(crate) fn next_break(bytes: &[u8], from: usize) -> usize {
    #[cfg(target_arch = "x86_64")]
    let from = x86::past_unbroken(bytes, from);
    bytes[from..].iter().position(|&c| c == b'\n' || c == b'\r').map_or(bytes.len(), |at| from + at)
}

/// The runs of `bytes` between their line feeds and carriage returns, as
/// `(start, end)` places, the empty ones left out.
pub(crate) fn unbroken_runs(bytes: &[u8]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < bytes.len() {
            let end = next_break(bytes, at);
            let start = at;
            at = end + 1;
            if end > start {
                return Some((start, end));
            }
        }
        None
    })
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use core::arch::x86_64::{
        __m128i, __m256i, __m512i, _mm_add_epi8, _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_madd_epi16, _mm_maddubs_epi16, _mm_movemask_epi8, _mm_or_si128,
        _mm_set1_epi8, _mm_set1_epi32, _mm_setr_epi8, _mm_shuffle_epi8, _mm_srli_epi16, _mm_storeu_si128, _mm_testz_si128, _mm256_add_epi8, _mm256_and_si256,
        _mm256_broadcastsi128_si256, _mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_madd_epi16, _mm256_maddubs_epi16, _mm256_movemask_epi8, _mm256_or_si256,
        _mm256_permutevar8x32_epi32, _mm256_set1_epi8,
        _mm256_set1_epi32, _mm256_setr_epi32, _mm256_shuffle_epi8, _mm256_srli_epi16, _mm256_storeu_si256, _mm256_testz_si256, _mm512_add_epi8, _mm512_and_si512,
        _mm512_broadcast_i32x4, _mm512_loadu_si512, _mm512_madd_epi16, _mm512_maddubs_epi16, _mm512_mask_add_epi8, _mm512_cmpeq_epi8_mask, _mm512_permutexvar_epi32,
        _mm512_set1_epi8, _mm512_set1_epi32, _mm512_setr_epi32, _mm512_shuffle_epi8, _mm512_srli_epi16, _mm512_storeu_si512, _mm512_test_epi8_mask,
    };

    use crate::isa::Tier;

    /// For each high nibble, the bit that names it, and for a high nibble no
    /// character of the alphabet has, the bit every low nibble sets.
    const IN_ALPHABET_HIGH: [u8; 16] = [0x80, 0x80, 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80];
    /// For each low nibble, the bits of the high nibbles it makes no character of
    /// the alphabet with.
    const IN_ALPHABET_LOW: [u8; 16] = [0x95, 0x81, 0x81, 0x81, 0x81, 0x81, 0x81, 0x81, 0x81, 0x81, 0x83, 0xAA, 0xAB, 0xAA, 0xAB, 0xA2];
    /// For each high nibble, what its letters and digits, and `+`, add to reach
    /// their values, as wrapping bytes.
    const TO_VALUE: [i8; 16] = [0, 0, 19, 4, -65, -65, -71, -71, 0, 0, 0, 0, 0, 0, 0, 0];
    /// For the characters of high nibble 2, by low nibble, what `-` and `/` add
    /// beyond what `+` adds.
    const PUNCTUATION: [i8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, -2, 0, -3];
    /// What `_` adds beyond what the other characters of its high nibble add.
    const UNDERSCORE: i8 = 33;

    /// The bytes a register's 32-bit lanes hold after the multiply-adds, highest
    /// first, each lane's top byte dropped.
    #[inline]
    #[target_feature(enable = "ssse3")]
    fn three_of_four() -> __m128i {
        _mm_setr_epi8(2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, -1, -1, -1, -1)
    }

    /// The place of the first register from `from` that holds a line feed or a
    /// carriage return, or of the bytes after the last whole register.
    pub(super) fn past_unbroken(bytes: &[u8], from: usize) -> usize {
        let rung = crate::isa::tier();
        // SAFETY on each arm: as in `decode`.
        if rung >= Tier::V4 {
            return from + unsafe { unbroken_512(&bytes[from..]) };
        }
        if rung >= Tier::V3 {
            return from + unsafe { unbroken_256(&bytes[from..]) };
        }
        if rung >= Tier::V1 {
            return from + unsafe { unbroken_128(&bytes[from..]) };
        }
        from
    }

    #[target_feature(enable = "sse2")]
    pub(super) fn unbroken_128(bytes: &[u8]) -> usize {
        let (feed, back) = (_mm_set1_epi8(b'\n'.cast_signed()), _mm_set1_epi8(b'\r'.cast_signed()));
        let (blocks, _) = bytes.as_chunks::<16>();
        for (i, block) in blocks.iter().enumerate() {
            // SAFETY: a block holds sixteen bytes.
            let x = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
            if _mm_movemask_epi8(_mm_or_si128(_mm_cmpeq_epi8(x, feed), _mm_cmpeq_epi8(x, back))) != 0 {
                return i * 16;
            }
        }
        blocks.len() * 16
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn unbroken_256(bytes: &[u8]) -> usize {
        let (feed, back) = (_mm256_set1_epi8(b'\n'.cast_signed()), _mm256_set1_epi8(b'\r'.cast_signed()));
        let (blocks, _) = bytes.as_chunks::<32>();
        for (i, block) in blocks.iter().enumerate() {
            // SAFETY: a block holds thirty-two bytes.
            let x = unsafe { _mm256_loadu_si256(block.as_ptr().cast::<__m256i>()) };
            if _mm256_movemask_epi8(_mm256_or_si256(_mm256_cmpeq_epi8(x, feed), _mm256_cmpeq_epi8(x, back))) != 0 {
                return i * 32;
            }
        }
        blocks.len() * 32
    }

    #[target_feature(enable = "avx512f,avx512bw")]
    pub(super) fn unbroken_512(bytes: &[u8]) -> usize {
        let (feed, back) = (_mm512_set1_epi8(b'\n'.cast_signed()), _mm512_set1_epi8(b'\r'.cast_signed()));
        let (blocks, _) = bytes.as_chunks::<64>();
        for (i, block) in blocks.iter().enumerate() {
            // SAFETY: a block holds sixty-four bytes.
            let x = unsafe { _mm512_loadu_si512(block.as_ptr().cast::<__m512i>()) };
            if _mm512_cmpeq_epi8_mask(x, feed) | _mm512_cmpeq_epi8_mask(x, back) != 0 {
                return i * 64;
            }
        }
        blocks.len() * 64
    }

    /// Decodes on the widest registers the rung allows, then narrower. It
    /// makes `out`'s room itself, three bytes for every four characters and
    /// [`super::SLACK`] more, so the bodies' stores are inside the vector
    /// whatever room the caller gave it.
    pub(super) fn decode(body: &[u8], out: &mut Vec<u8>) -> Option<usize> {
        let rung = crate::isa::tier();
        if rung < Tier::V2 {
            return Some(0);
        }
        out.reserve(body.len() / 4 * 3 + super::SLACK);
        let mut taken = 0;
        // SAFETY on each arm: the rung is resolved once per process from the
        // CPU's own feature report, lowered by any cap, and a rung has every
        // feature its body was compiled for. The room reserved above is the
        // first body's contract; a body that took `n` characters made three
        // bytes for every four of them, so what is left is three bytes for
        // every four characters left and the same slack, the next body's.
        if rung >= Tier::V4 {
            taken += unsafe { decode_512(body, out) }?;
        }
        if rung >= Tier::V3 {
            taken += unsafe { decode_256(&body[taken..], out) }?;
        }
        if rung >= Tier::V2 {
            taken += unsafe { decode_128(&body[taken..], out) }?;
        }
        Some(taken)
    }

    /// Decodes sixteen characters at a time.
    ///
    /// # Safety
    ///
    /// `out` must have room for three bytes for every four characters of `body`
    /// and sixteen more.
    #[target_feature(enable = "ssse3,sse4.1")]
    pub(super) unsafe fn decode_128(body: &[u8], out: &mut Vec<u8>) -> Option<usize> {
        const WIDTH: usize = 16;
        debug_assert!(out.capacity() - out.len() >= body.len() / 4 * 3 + WIDTH);
        // SAFETY: each table holds sixteen bytes.
        let (high, low, to_value, punctuation) = unsafe {
            (
                _mm_loadu_si128(IN_ALPHABET_HIGH.as_ptr().cast()),
                _mm_loadu_si128(IN_ALPHABET_LOW.as_ptr().cast()),
                _mm_loadu_si128(TO_VALUE.as_ptr().cast()),
                _mm_loadu_si128(PUNCTUATION.as_ptr().cast()),
            )
        };
        let nibble = _mm_set1_epi8(0x0F);
        let (two, underscore, more) = (_mm_set1_epi8(2), _mm_set1_epi8(b'_'.cast_signed()), _mm_set1_epi8(UNDERSCORE));
        let (pairs, lanes) = (_mm_set1_epi32(0x0140_0140), _mm_set1_epi32(0x0001_1000));
        let order = three_of_four();
        let (blocks, _) = body.as_chunks::<WIDTH>();
        let mut made = out.len();
        for block in blocks {
            // SAFETY: a block holds sixteen bytes.
            let x = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
            let h = _mm_and_si128(_mm_srli_epi16::<4>(x), nibble);
            let l = _mm_and_si128(x, nibble);
            let (in_high, in_low) = (_mm_shuffle_epi8(high, h), _mm_shuffle_epi8(low, l));
            if _mm_testz_si128(in_high, in_low) == 0 {
                return None;
            }
            let of_two = _mm_and_si128(_mm_cmpeq_epi8(h, two), _mm_shuffle_epi8(punctuation, l));
            let of_underscore = _mm_and_si128(_mm_cmpeq_epi8(x, underscore), more);
            let values = _mm_add_epi8(_mm_add_epi8(_mm_add_epi8(x, _mm_shuffle_epi8(to_value, h)), of_two), of_underscore);
            let bytes = _mm_shuffle_epi8(_mm_madd_epi16(_mm_maddubs_epi16(values, pairs), lanes), order);
            // SAFETY: the room is the caller's contract.
            unsafe { _mm_storeu_si128(out.as_mut_ptr().add(made).cast(), bytes) };
            made += WIDTH / 4 * 3;
        }
        // SAFETY: the bytes up to `made` were each written just above.
        unsafe { out.set_len(made) };
        Some(blocks.len() * WIDTH)
    }

    /// Decodes thirty-two characters at a time.
    ///
    /// # Safety
    ///
    /// `out` must have room for three bytes for every four characters of `body`
    /// and thirty-two more.
    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn decode_256(body: &[u8], out: &mut Vec<u8>) -> Option<usize> {
        const WIDTH: usize = 32;
        debug_assert!(out.capacity() - out.len() >= body.len() / 4 * 3 + WIDTH);
        // SAFETY: each table holds sixteen bytes.
        let (high, low, to_value, punctuation) = unsafe {
            (
                _mm256_broadcastsi128_si256(_mm_loadu_si128(IN_ALPHABET_HIGH.as_ptr().cast())),
                _mm256_broadcastsi128_si256(_mm_loadu_si128(IN_ALPHABET_LOW.as_ptr().cast())),
                _mm256_broadcastsi128_si256(_mm_loadu_si128(TO_VALUE.as_ptr().cast())),
                _mm256_broadcastsi128_si256(_mm_loadu_si128(PUNCTUATION.as_ptr().cast())),
            )
        };
        let nibble = _mm256_set1_epi8(0x0F);
        let (two, underscore, more) = (_mm256_set1_epi8(2), _mm256_set1_epi8(b'_'.cast_signed()), _mm256_set1_epi8(UNDERSCORE));
        let (pairs, lanes) = (_mm256_set1_epi32(0x0140_0140), _mm256_set1_epi32(0x0001_1000));
        let order = _mm256_broadcastsi128_si256(three_of_four());
        let together = _mm256_setr_epi32(0, 1, 2, 4, 5, 6, 7, 7);
        let (blocks, _) = body.as_chunks::<WIDTH>();
        let mut made = out.len();
        for block in blocks {
            // SAFETY: a block holds thirty-two bytes.
            let x = unsafe { _mm256_loadu_si256(block.as_ptr().cast::<__m256i>()) };
            let h = _mm256_and_si256(_mm256_srli_epi16::<4>(x), nibble);
            let l = _mm256_and_si256(x, nibble);
            let (in_high, in_low) = (_mm256_shuffle_epi8(high, h), _mm256_shuffle_epi8(low, l));
            if _mm256_testz_si256(in_high, in_low) == 0 {
                return None;
            }
            let of_two = _mm256_and_si256(_mm256_cmpeq_epi8(h, two), _mm256_shuffle_epi8(punctuation, l));
            let of_underscore = _mm256_and_si256(_mm256_cmpeq_epi8(x, underscore), more);
            let values = _mm256_add_epi8(_mm256_add_epi8(_mm256_add_epi8(x, _mm256_shuffle_epi8(to_value, h)), of_two), of_underscore);
            let bytes = _mm256_shuffle_epi8(_mm256_madd_epi16(_mm256_maddubs_epi16(values, pairs), lanes), order);
            // SAFETY: the room is the caller's contract.
            unsafe { _mm256_storeu_si256(out.as_mut_ptr().add(made).cast::<__m256i>(), _mm256_permutevar8x32_epi32(bytes, together)) };
            made += WIDTH / 4 * 3;
        }
        // SAFETY: the bytes up to `made` were each written just above.
        unsafe { out.set_len(made) };
        Some(blocks.len() * WIDTH)
    }

    /// Decodes sixty-four characters at a time.
    ///
    /// # Safety
    ///
    /// `out` must have room for three bytes for every four characters of `body`
    /// and sixty-four more.
    #[target_feature(enable = "avx512f,avx512bw")]
    pub(super) unsafe fn decode_512(body: &[u8], out: &mut Vec<u8>) -> Option<usize> {
        const WIDTH: usize = 64;
        debug_assert!(out.capacity() - out.len() >= body.len() / 4 * 3 + WIDTH);
        // SAFETY: each table holds sixteen bytes.
        let (high, low, to_value, punctuation) = unsafe {
            (
                _mm512_broadcast_i32x4(_mm_loadu_si128(IN_ALPHABET_HIGH.as_ptr().cast())),
                _mm512_broadcast_i32x4(_mm_loadu_si128(IN_ALPHABET_LOW.as_ptr().cast())),
                _mm512_broadcast_i32x4(_mm_loadu_si128(TO_VALUE.as_ptr().cast())),
                _mm512_broadcast_i32x4(_mm_loadu_si128(PUNCTUATION.as_ptr().cast())),
            )
        };
        let nibble = _mm512_set1_epi8(0x0F);
        let (two, underscore, more) = (_mm512_set1_epi8(2), _mm512_set1_epi8(b'_'.cast_signed()), _mm512_set1_epi8(UNDERSCORE));
        let (pairs, lanes) = (_mm512_set1_epi32(0x0140_0140), _mm512_set1_epi32(0x0001_1000));
        let order = _mm512_broadcast_i32x4(three_of_four());
        let together = _mm512_setr_epi32(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, 15, 15, 15, 15);
        let (blocks, _) = body.as_chunks::<WIDTH>();
        let mut made = out.len();
        for block in blocks {
            // SAFETY: a block holds sixty-four bytes.
            let x = unsafe { _mm512_loadu_si512(block.as_ptr().cast::<__m512i>()) };
            let h = _mm512_and_si512(_mm512_srli_epi16::<4>(x), nibble);
            let l = _mm512_and_si512(x, nibble);
            if _mm512_test_epi8_mask(_mm512_shuffle_epi8(high, h), _mm512_shuffle_epi8(low, l)) != 0 {
                return None;
            }
            let values = _mm512_add_epi8(x, _mm512_shuffle_epi8(to_value, h));
            let values = _mm512_mask_add_epi8(values, _mm512_cmpeq_epi8_mask(h, two), values, _mm512_shuffle_epi8(punctuation, l));
            let values = _mm512_mask_add_epi8(values, _mm512_cmpeq_epi8_mask(x, underscore), values, more);
            let bytes = _mm512_shuffle_epi8(_mm512_madd_epi16(_mm512_maddubs_epi16(values, pairs), lanes), order);
            // SAFETY: the room is the caller's contract.
            unsafe { _mm512_storeu_si512(out.as_mut_ptr().add(made).cast::<__m512i>(), _mm512_permutexvar_epi32(together, bytes)) };
            made += WIDTH / 4 * 3;
        }
        // SAFETY: the bytes up to `made` were each written just above.
        unsafe { out.set_len(made) };
        Some(blocks.len() * WIDTH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoded::{base64, base64_text};

    /// The loop `crate::decoded::base64` reads characters with, alone: the scalar
    /// form every body is held to.
    fn by_characters(body: &[u8]) -> Option<Vec<u8>> {
        if body.len() % 4 == 1 {
            return None;
        }
        let mut out = Vec::new();
        let (mut acc, mut bits) = (0u32, 0u32);
        for &c in body {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => return None,
            };
            acc = (acc << 6) | u32::from(v);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push(((acc >> bits) & 0xFF) as u8);
            }
        }
        Some(out)
    }

    /// The seeded stream `tools/base64_oracle.py` reads, its first `n` bytes.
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

    /// Python's base64 of the stream's first bytes in the standard alphabet with
    /// padding and in the URL-safe one without, and the CRC-32 of the bytes, by
    /// `python -u -I -X utf8 tools/base64_oracle.py`.
    const ORACLE: [(usize, u32, u32, u32); 23] = [
        (0, 0x00000000, 0x00000000, 0x00000000),
        (1, 0xF63EC532, 0x8E2958C3, 0x1C630B12),
        (2, 0x425AA9AF, 0xB10114B4, 0x661532B1),
        (3, 0xD77CEA7C, 0xD3F196CE, 0x12DE9612),
        (4, 0x5106345D, 0xD3EF415A, 0x51C3B4DC),
        (11, 0x45D4EA64, 0xFC1E2A80, 0x473CB667),
        (12, 0xB0352052, 0x92CFF4A0, 0x9C41506F),
        (13, 0x425B68F6, 0x51E8F45C, 0x264A1B8C),
        (23, 0xCCA6B3CB, 0x2CEC649F, 0x7A00CB71),
        (24, 0xD7A716B0, 0xF1F76456, 0xB913BEB2),
        (25, 0x861023CD, 0x2E5B4C85, 0x1201909E),
        (47, 0x77F75C99, 0x0E80100C, 0xC4AB8A71),
        (48, 0x556C4371, 0xA149704F, 0xD5AB801E),
        (49, 0x55E5D101, 0xB9317816, 0x57B274D5),
        (95, 0x89E58DEB, 0xFB10ECBD, 0x41011F4B),
        (96, 0x202792C4, 0x9683636E, 0xE32D607D),
        (97, 0xDFA20D0A, 0xCE8774A3, 0x44E86A63),
        (191, 0xCE437A8E, 0x44FBE326, 0x27A67DAD),
        (192, 0x80DEF08B, 0x16BE5787, 0x1B296976),
        (193, 0x6A5B368F, 0x99AF9EB0, 0x3AA112D7),
        (1000, 0x125F356A, 0x849C232D, 0xA892F811),
        (4096, 0xB3A131BC, 0x9F4F1561, 0xE4758D1C),
        (65537, 0xB8A97621, 0x4A17F337, 0x392953EE),
    ];

    #[test]
    fn both_alphabets_decode_to_the_bytes_python_encoded() {
        let bytes = stream(ORACLE[ORACLE.len() - 1].0);
        for &(n, standard, url, made) in &ORACLE {
            let part = &bytes[..n];
            assert_eq!(crate::inflate::crc32(part), made, "the stream's first {n} bytes");
            let text = base64_text(part);
            assert_eq!(crate::inflate::crc32(text.as_bytes()), standard, "the standard text of {n} bytes");
            let url_text: Vec<u8> = text.bytes().filter(|&c| c != b'=').map(|c| match c {
                b'+' => b'-',
                b'/' => b'_',
                c => c,
            }).collect();
            assert_eq!(crate::inflate::crc32(&url_text), url, "the URL-safe text of {n} bytes");
            assert_eq!(base64(text.as_bytes()).as_deref(), Some(part), "the standard text of {n} bytes decoded");
            assert_eq!(base64(&url_text).as_deref(), Some(part), "the URL-safe text of {n} bytes decoded");
        }
    }

    /// `decode` makes the room it writes into: onto a vector with no room
    /// at all, and onto one that is full, the whole registers of every length
    /// to 300 decode to the bytes the scalar loop makes, after the bytes the
    /// vector held, and the vector then has the room the bodies' stores take.
    #[test]
    fn decode_makes_the_room_it_writes_into() {
        let text = base64_text(&stream(225));
        for n in 0..=text.len() {
            let body = &text.as_bytes()[..n];
            for held in [0usize, 5] {
                let mut out: Vec<u8> = vec![0xA5; held];
                out.shrink_to_fit();
                assert_eq!(out.capacity(), held, "a vector of {held} bytes with no room");
                let taken = decode(body, &mut out).expect("the alphabet's characters");
                assert_eq!(taken % 4, 0, "{n} characters");
                assert!(out.capacity() >= out.len(), "{n} characters");
                assert_eq!(&out[..held], vec![0xA5; held].as_slice(), "the bytes held before, {n} characters");
                assert_eq!(Some(out[held..].to_vec()), by_characters(&body[..taken]), "{n} characters onto {held} bytes");
                if taken > 0 {
                    assert!(out.capacity() - held >= taken / 4 * 3 + SLACK, "room for {taken} characters and the slack");
                }
            }
        }
    }

    /// The runs between line breaks are the bytes a plain filter keeps, in
    /// order, for breaks of every kind at every place.
    #[test]
    fn the_runs_between_breaks_are_what_a_filter_keeps() {
        let text = base64_text(&stream(400));
        for every in [1usize, 2, 3, 15, 16, 17, 31, 63, 64, 65, 76, 200, 1000] {
            for brk in [&b"\n"[..], b"\r\n", b"\r", b"\n\n\r"] {
                let mut lines = Vec::new();
                for (i, &c) in text.as_bytes().iter().enumerate() {
                    if i > 0 && i % every == 0 {
                        lines.extend_from_slice(brk);
                    }
                    lines.push(c);
                }
                lines.extend_from_slice(brk);
                let want: Vec<u8> = lines.iter().copied().filter(|&c| c != b'\n' && c != b'\r').collect();
                let joined: Vec<u8> = unbroken_runs(&lines).flat_map(|(s, e)| lines[s..e].iter().copied()).collect();
                assert_eq!(joined, want, "a break every {every} of {brk:?}");
                for at in 0..lines.len().min(300) {
                    let want = lines[at..].iter().position(|&c| c == b'\n' || c == b'\r').map_or(lines.len(), |p| at + p);
                    assert_eq!(next_break(&lines, at), want, "from {at}, a break every {every} of {brk:?}");
                }
            }
        }
    }

    /// Every byte value at every place of runs reaching past each register's
    /// width, and texts of every length, decode as the scalar loop decodes them,
    /// in the dispatched form and in each body on a host that has it.
    #[test]
    fn every_byte_at_every_place_decodes_as_the_scalar_loop_decodes_it() {
        let text = base64_text(&stream(300));
        let body = text.trim_end_matches('=').as_bytes();
        let dispatched = |b: &[u8]| {
            let mut out = Vec::with_capacity(b.len() / 4 * 3 + 2 + SLACK);
            let taken = decode(b, &mut out)?;
            let rest = by_characters(&b[taken..])?;
            out.extend_from_slice(&rest);
            Some(out)
        };
        for n in 0..body.len() {
            let part = &body[..n];
            assert_eq!(dispatched(part), by_characters(part), "{n} characters");
        }
        for at in 0..200 {
            for value in 0..=255u8 {
                let mut case = body[..200].to_vec();
                case[at] = value;
                assert_eq!(dispatched(&case), by_characters(&case), "{value:02X} at {at}");
                #[cfg(target_arch = "x86_64")]
                for (name, least) in [("128", 16), ("256", 32), ("512", 64)] {
                    let has = match name {
                        "128" => std::is_x86_feature_detected!("ssse3") && std::is_x86_feature_detected!("sse4.1"),
                        "256" => std::is_x86_feature_detected!("avx2"),
                        _ => std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw"),
                    };
                    if !has || at >= case.len() / least * least {
                        continue;
                    }
                    let mut out = Vec::with_capacity(case.len() / 4 * 3 + 2 + SLACK);
                    // SAFETY: the body's features were detected on this host just
                    // above, and `out` has the room its contract asks.
                    let taken = unsafe {
                        match name {
                            "128" => x86::decode_128(&case, &mut out),
                            "256" => x86::decode_256(&case, &mut out),
                            _ => x86::decode_512(&case, &mut out),
                        }
                    };
                    let got = taken.and_then(|t| {
                        let rest = by_characters(&case[t..])?;
                        out.extend_from_slice(&rest);
                        Some(out)
                    });
                    assert_eq!(got, by_characters(&case), "{name}, {value:02X} at {at}");
                }
            }
        }
    }
}
