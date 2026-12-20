//! UTF-16 checks and transcoding on registers, after Lemire and Mula, "Transcoding
//! billions of Unicode characters per second with SIMD instructions" (arXiv
//! 2109.10433), and Clausecker and Lemire, "Transcoding Unicode Characters with
//! AVX-512 Instructions" (arXiv 2212.05098).
//!
//! The units of a run of bytes are the whole pairs of them, in the byte order a
//! call names. A register of units holding only ASCII packs to bytes; one with no
//! surrogate makes each unit's one, two or three UTF-8 bytes in a 32-bit lane and
//! drops the lanes' spare bytes by a compress, or by a shuffle from a table where
//! the rung has no compress; one with a surrogate goes through the scalar form,
//! which reads a pair across the register's end. A surrogate with no partner is
//! U+FFFD, as [`String::from_utf16_lossy`] reads one.
//!
//! Calling a `#[target_feature]` function on a CPU without the feature is
//! undefined behavior. [`crate::isa`] discharges that precondition, reporting
//! the rung and the extras this CPU can run from a probe resolved once for the
//! process.
#![allow(unsafe_code)]

/// One unit in the byte order `BIG` names.
#[inline]
fn unit<const BIG: bool>(c: &[u8; 2]) -> u16 {
    if BIG { u16::from_be_bytes(*c) } else { u16::from_le_bytes(*c) }
}

/// Whether a unit is neither a surrogate nor a control other than tab, line feed
/// and carriage return.
#[inline]
fn is_plain(u: u16) -> bool {
    !matches!(u, 0..=8 | 0x0B | 0x0C | 0x0E..=0x1F | 0x7F..=0x9F | 0xD800..=0xDFFF)
}

/// How many units of `units` from place `at` are plain, counted from `at`.
fn plain_from<const BIG: bool>(units: &[[u8; 2]], at: usize) -> usize {
    units[at..].iter().take_while(|c| is_plain(unit::<BIG>(c))).count()
}

/// The UTF-8 of the units from `at` until the unit at `end` or past it, a pair
/// read whole across `end`: the place after the last unit read.
fn push_units<const BIG: bool>(units: &[[u8; 2]], mut at: usize, end: usize, out: &mut Vec<u8>) -> usize {
    while at < end {
        let u = unit::<BIG>(&units[at]);
        at += 1;
        match u {
            0..=0x7F => out.push(u as u8),
            0x80..=0x7FF => out.extend_from_slice(&[0xC0 | (u >> 6) as u8, 0x80 | (u & 0x3F) as u8]),
            0xD800..=0xDBFF => {
                let low = units.get(at).map(unit::<BIG>).filter(|l| (0xDC00..0xE000).contains(l));
                if let Some(low) = low {
                    at += 1;
                    let c = 0x10000 + ((u32::from(u) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                    out.extend_from_slice(&[0xF0 | (c >> 18) as u8, 0x80 | ((c >> 12) & 0x3F) as u8, 0x80 | ((c >> 6) & 0x3F) as u8, 0x80 | (c & 0x3F) as u8]);
                } else {
                    out.extend_from_slice("\u{FFFD}".as_bytes());
                }
            }
            0xDC00..=0xDFFF => out.extend_from_slice("\u{FFFD}".as_bytes()),
            _ => out.extend_from_slice(&[0xE0 | (u >> 12) as u8, 0x80 | ((u >> 6) & 0x3F) as u8, 0x80 | (u & 0x3F) as u8]),
        }
    }
    at
}

/// How many of the first whole units of `raw` are plain: none is a surrogate or a
/// control other than tab, line feed and carriage return.
#[must_use]
pub(crate) fn plain_units(raw: &[u8], big: bool) -> usize {
    let (units, _) = raw.as_chunks::<2>();
    if big { plain_units_of::<true>(units) } else { plain_units_of::<false>(units) }
}

fn plain_units_of<const BIG: bool>(units: &[[u8; 2]]) -> usize {
    #[cfg(target_arch = "x86_64")]
    let at = x86::plain::<BIG>(units);
    #[cfg(not(target_arch = "x86_64"))]
    let at = 0;
    at + plain_from::<BIG>(units, at)
}

/// How many units a run read by [`ascii_run`] holds.
pub(crate) const RUN: usize = 64;

/// The bytes of a run of units that are all plain ASCII, a unit from 0x20 to
/// 0x7E, a tab, a line feed or a carriage return, in the byte order `big`
/// names, and whether one of them is a letter; `None` for any other run.
#[must_use]
pub(crate) fn ascii_run(run: &[[u8; 2]; RUN], big: bool) -> Option<([u8; RUN], bool)> {
    #[cfg(target_arch = "x86_64")]
    if crate::isa::tier() >= crate::isa::Tier::V1 {
        return if big { x86::ascii_run::<true>(run) } else { x86::ascii_run::<false>(run) };
    }
    if big { ascii_run_of::<true>(run) } else { ascii_run_of::<false>(run) }
}

/// Whether the unit `u` is plain ASCII as [`ascii_run`] reads it: a printing
/// character, a tab, a line feed or a carriage return.
#[must_use]
#[inline]
pub(crate) const fn is_plain_ascii(u: u16) -> bool {
    matches!(u, 0x20..=0x7E | 0x09 | 0x0A | 0x0D)
}

/// [`ascii_run`] a unit at a step.
fn ascii_run_of<const BIG: bool>(run: &[[u8; 2]; RUN]) -> Option<([u8; RUN], bool)> {
    let mut bytes = [0u8; RUN];
    let mut letter = false;
    for (byte, c) in bytes.iter_mut().zip(run) {
        let u = unit::<BIG>(c);
        if !is_plain_ascii(u) {
            return None;
        }
        *byte = u as u8;
        letter |= byte.is_ascii_alphabetic();
    }
    Some((bytes, letter))
}

/// The UTF-8 text of the whole units of `raw`, as [`String::from_utf16_lossy`]
/// reads them.
#[must_use]
pub(crate) fn text(raw: &[u8], big: bool) -> String {
    let (units, _) = raw.as_chunks::<2>();
    let bytes = if big { text_of::<true>(units) } else { text_of::<false>(units) };
    // SAFETY: every path writes whole UTF-8 sequences: one byte under 0x80, two
    // under 0x800, three for a unit that is no surrogate, four for a pair, and
    // U+FFFD's three for a surrogate with no partner.
    unsafe { String::from_utf8_unchecked(bytes) }
}

fn text_of<const BIG: bool>(units: &[[u8; 2]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.len() * 3 + 64);
    #[cfg(target_arch = "x86_64")]
    let at = x86::text::<BIG>(units, &mut out);
    #[cfg(not(target_arch = "x86_64"))]
    let at = 0;
    push_units::<BIG>(units, at, units.len(), &mut out);
    out.shrink_to_fit();
    out
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use core::arch::x86_64::{
        __m128i, __m256i, __m512i, _mm_add_epi32, _mm_and_si128, _mm_cmpeq_epi16, _mm_cmplt_epi32, _mm_cvtepu16_epi32, _mm_castsi128_ps, _mm_loadu_si128, _mm_movemask_epi8,
        _mm_movemask_ps, _mm_or_si128, _mm_packus_epi16, _mm_blendv_epi8, _mm_set1_epi16, _mm_set1_epi32, _mm_setzero_si128, _mm_shuffle_epi8, _mm_slli_epi16,
        _mm_slli_epi32, _mm_srli_epi16, _mm_srli_epi32, _mm_srli_si128, _mm_storel_epi64, _mm_storeu_si128, _mm_sub_epi16, _mm_subs_epu16, _mm_testz_si128,
        _mm256_and_si256, _mm256_castsi256_si128, _mm256_cmpeq_epi16, _mm256_extracti128_si256, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_or_si256,
        _mm256_packus_epi16, _mm256_permute4x64_epi64, _mm256_set1_epi16, _mm256_setzero_si256, _mm256_slli_epi16, _mm256_srli_epi16, _mm256_storeu_si256,
        _mm256_sub_epi16, _mm256_subs_epu16, _mm256_testz_si256, _mm512_add_epi32, _mm512_and_si512, _mm512_cmpeq_epi16_mask, _mm512_cmple_epu16_mask,
        _mm512_cmplt_epu32_mask, _mm512_cvtepi16_epi8, _mm512_cvtepu16_epi32, _mm512_loadu_si512, _mm512_mask_blend_epi32, _mm512_maskz_compress_epi8,
        _mm512_or_si512, _mm512_set1_epi16, _mm512_set1_epi32, _mm512_slli_epi16, _mm512_slli_epi32, _mm512_srli_epi16, _mm512_srli_epi32, _mm512_storeu_si512,
        _mm512_castsi512_si256, _mm512_extracti64x4_epi64, _mm512_sub_epi16, _mm512_test_epi8_mask, _mm512_test_epi16_mask,
    };

    use super::push_units;
    use crate::isa::Tier;

    /// The units of a 16-byte register as the CPU reads them.
    #[inline]
    #[target_feature(enable = "sse2")]
    fn native_128<const BIG: bool>(v: __m128i) -> __m128i {
        if BIG { _mm_or_si128(_mm_slli_epi16::<8>(v), _mm_srli_epi16::<8>(v)) } else { v }
    }

    /// The units of a 32-byte register as the CPU reads them.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn native_256<const BIG: bool>(v: __m256i) -> __m256i {
        if BIG { _mm256_or_si256(_mm256_slli_epi16::<8>(v), _mm256_srli_epi16::<8>(v)) } else { v }
    }

    /// How many of the first units are plain, on registers, stopping at the
    /// register that holds the first that is not: the scalar form goes on from
    /// the place given.
    pub(super) fn plain<const BIG: bool>(units: &[[u8; 2]]) -> usize {
        let rung = crate::isa::tier();
        // SAFETY on each arm: the rung is resolved once per process from the
        // CPU's own feature report, lowered by any cap, and a rung has every
        // feature its body was compiled for.
        if rung >= Tier::V4 {
            return unsafe { plain_512::<BIG>(units) };
        }
        if rung >= Tier::V3 {
            return unsafe { plain_256::<BIG>(units) };
        }
        if rung >= Tier::V1 {
            return unsafe { plain_128::<BIG>(units) };
        }
        0
    }

    #[target_feature(enable = "sse2")]
    pub(super) fn plain_128<const BIG: bool>(units: &[[u8; 2]]) -> usize {
        let (blocks, _) = units.as_chunks::<8>();
        let zero = _mm_setzero_si128();
        for (i, block) in blocks.iter().enumerate() {
            // SAFETY: a block holds sixteen bytes.
            let u = native_128::<BIG>(unsafe { _mm_loadu_si128(block.as_ptr().cast()) });
            let surrogate = _mm_cmpeq_epi16(_mm_and_si128(u, _mm_set1_epi16(0xF800u16.cast_signed())), _mm_set1_epi16(0xD800u16.cast_signed()));
            let low_control = _mm_cmpeq_epi16(_mm_subs_epu16(u, _mm_set1_epi16(0x1F)), zero);
            let tab_or_line_feed = _mm_cmpeq_epi16(_mm_subs_epu16(_mm_sub_epi16(u, _mm_set1_epi16(9)), _mm_set1_epi16(1)), zero);
            let carriage_return = _mm_cmpeq_epi16(u, _mm_set1_epi16(0x0D));
            let high_control = _mm_cmpeq_epi16(_mm_subs_epu16(_mm_sub_epi16(u, _mm_set1_epi16(0x7F)), _mm_set1_epi16(0x20)), zero);
            let allowed = _mm_or_si128(tab_or_line_feed, carriage_return);
            let controls = _mm_or_si128(high_control, _mm_and_si128(low_control, _mm_cmpeq_epi16(allowed, zero)));
            if _mm_movemask_epi8(_mm_or_si128(surrogate, controls)) != 0 {
                return i * 8;
            }
        }
        blocks.len() * 8
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn plain_256<const BIG: bool>(units: &[[u8; 2]]) -> usize {
        let (blocks, _) = units.as_chunks::<16>();
        let zero = _mm256_setzero_si256();
        for (i, block) in blocks.iter().enumerate() {
            // SAFETY: a block holds thirty-two bytes.
            let u = native_256::<BIG>(unsafe { _mm256_loadu_si256(block.as_ptr().cast()) });
            let surrogate = _mm256_cmpeq_epi16(_mm256_and_si256(u, _mm256_set1_epi16(0xF800u16.cast_signed())), _mm256_set1_epi16(0xD800u16.cast_signed()));
            let low_control = _mm256_cmpeq_epi16(_mm256_subs_epu16(u, _mm256_set1_epi16(0x1F)), zero);
            let tab_or_line_feed = _mm256_cmpeq_epi16(_mm256_subs_epu16(_mm256_sub_epi16(u, _mm256_set1_epi16(9)), _mm256_set1_epi16(1)), zero);
            let carriage_return = _mm256_cmpeq_epi16(u, _mm256_set1_epi16(0x0D));
            let high_control = _mm256_cmpeq_epi16(_mm256_subs_epu16(_mm256_sub_epi16(u, _mm256_set1_epi16(0x7F)), _mm256_set1_epi16(0x20)), zero);
            let allowed = _mm256_or_si256(tab_or_line_feed, carriage_return);
            let controls = _mm256_or_si256(high_control, _mm256_and_si256(low_control, _mm256_cmpeq_epi16(allowed, zero)));
            if _mm256_movemask_epi8(_mm256_or_si256(surrogate, controls)) != 0 {
                return i * 16;
            }
        }
        blocks.len() * 16
    }

    #[target_feature(enable = "avx512f,avx512bw")]
    pub(super) fn plain_512<const BIG: bool>(units: &[[u8; 2]]) -> usize {
        let (blocks, _) = units.as_chunks::<32>();
        for (i, block) in blocks.iter().enumerate() {
            // SAFETY: a block holds sixty-four bytes.
            let v = unsafe { _mm512_loadu_si512(block.as_ptr().cast()) };
            let u = if BIG { _mm512_or_si512(_mm512_slli_epi16::<8>(v), _mm512_srli_epi16::<8>(v)) } else { v };
            let surrogate = _mm512_cmpeq_epi16_mask(_mm512_and_si512(u, _mm512_set1_epi16(0xF800u16.cast_signed())), _mm512_set1_epi16(0xD800u16.cast_signed()));
            let low_control = _mm512_cmple_epu16_mask(u, _mm512_set1_epi16(0x1F));
            let allowed = _mm512_cmple_epu16_mask(_mm512_sub_epi16(u, _mm512_set1_epi16(9)), _mm512_set1_epi16(1)) | _mm512_cmpeq_epi16_mask(u, _mm512_set1_epi16(0x0D));
            let high_control = _mm512_cmple_epu16_mask(_mm512_sub_epi16(u, _mm512_set1_epi16(0x7F)), _mm512_set1_epi16(0x20));
            if surrogate | high_control | (low_control & !allowed) != 0 {
                return i * 32;
            }
        }
        blocks.len() * 32
    }

    /// A run of plain ASCII on the widest registers the rung allows, x86-64's
    /// own at the least: its bytes and whether one is a letter, `None` for any
    /// other run.
    pub(super) fn ascii_run<const BIG: bool>(run: &[[u8; 2]; super::RUN]) -> Option<([u8; super::RUN], bool)> {
        let rung = crate::isa::tier();
        // SAFETY on each arm: as in `plain`; the last arm's body is compiled
        // for sse2, which every x86-64 CPU has.
        unsafe {
            if rung >= Tier::V4 {
                ascii_run_512::<BIG>(run)
            } else if rung >= Tier::V3 {
                ascii_run_256::<BIG>(run)
            } else {
                ascii_run_128::<BIG>(run)
            }
        }
    }

    /// Eight units a register: a unit is plain where it is from 0x20 to 0x7E,
    /// a tab or a line feed, or a carriage return, and a letter where, with
    /// its bit 0x20 set, it is from `a` to `z`.
    #[target_feature(enable = "sse2")]
    pub(super) fn ascii_run_128<const BIG: bool>(run: &[[u8; 2]; super::RUN]) -> Option<([u8; super::RUN], bool)> {
        let zero = _mm_setzero_si128();
        let within = |u: __m128i, from: i16, span: i16| _mm_cmpeq_epi16(_mm_subs_epu16(_mm_sub_epi16(u, _mm_set1_epi16(from)), _mm_set1_epi16(span)), zero);
        let mut bytes = [0u8; super::RUN];
        let (mut plain, mut letters) = (_mm_cmpeq_epi16(zero, zero), zero);
        for (k, out) in bytes.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            // SAFETY: the sixteen units from 16k are within the run's 64.
            let (a, b) = unsafe { (_mm_loadu_si128(run.as_ptr().add(16 * k).cast()), _mm_loadu_si128(run.as_ptr().add(16 * k + 8).cast())) };
            for u in [native_128::<BIG>(a), native_128::<BIG>(b)] {
                plain = _mm_and_si128(plain, _mm_or_si128(_mm_or_si128(within(u, 0x20, 0x5E), within(u, 0x09, 1)), _mm_cmpeq_epi16(u, _mm_set1_epi16(0x0D))));
                letters = _mm_or_si128(letters, within(_mm_or_si128(u, _mm_set1_epi16(0x20)), 0x61, 25));
            }
            // SAFETY: `out` holds sixteen bytes.
            unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), _mm_packus_epi16(native_128::<BIG>(a), native_128::<BIG>(b))) };
            // A run that is not plain most often shows it in its first
            // sixteen units, so the rest are not read for it.
            if k == 0 && _mm_movemask_epi8(plain) != 0xFFFF {
                return None;
            }
        }
        (_mm_movemask_epi8(plain) == 0xFFFF).then(|| (bytes, _mm_movemask_epi8(letters) != 0))
    }

    /// [`ascii_run_128`] sixteen units a register.
    #[target_feature(enable = "avx2")]
    pub(super) fn ascii_run_256<const BIG: bool>(run: &[[u8; 2]; super::RUN]) -> Option<([u8; super::RUN], bool)> {
        let zero = _mm256_setzero_si256();
        let within = |u: __m256i, from: i16, span: i16| _mm256_cmpeq_epi16(_mm256_subs_epu16(_mm256_sub_epi16(u, _mm256_set1_epi16(from)), _mm256_set1_epi16(span)), zero);
        let mut bytes = [0u8; super::RUN];
        let (mut plain, mut letters) = (_mm256_cmpeq_epi16(zero, zero), zero);
        for (k, out) in bytes.as_chunks_mut::<32>().0.iter_mut().enumerate() {
            // SAFETY: the thirty-two units from 32k are within the run's 64.
            let (a, b) = unsafe { (_mm256_loadu_si256(run.as_ptr().add(32 * k).cast()), _mm256_loadu_si256(run.as_ptr().add(32 * k + 16).cast())) };
            let (a, b) = (native_256::<BIG>(a), native_256::<BIG>(b));
            for u in [a, b] {
                plain = _mm256_and_si256(plain, _mm256_or_si256(_mm256_or_si256(within(u, 0x20, 0x5E), within(u, 0x09, 1)), _mm256_cmpeq_epi16(u, _mm256_set1_epi16(0x0D))));
                letters = _mm256_or_si256(letters, within(_mm256_or_si256(u, _mm256_set1_epi16(0x20)), 0x61, 25));
            }
            // The pack takes each register's halves in turn, so its quarters
            // are put back in the units' order.
            let packed = _mm256_permute4x64_epi64::<0b11_01_10_00>(_mm256_packus_epi16(a, b));
            // SAFETY: `out` holds thirty-two bytes.
            unsafe { _mm256_storeu_si256(out.as_mut_ptr().cast(), packed) };
            // As in `ascii_run_128`, the second half is not read for a run
            // its first half ends.
            if k == 0 && _mm256_movemask_epi8(plain) != -1 {
                return None;
            }
        }
        (_mm256_movemask_epi8(plain) == -1).then(|| (bytes, _mm256_movemask_epi8(letters) != 0))
    }

    /// [`ascii_run_128`] thirty-two units a register, each test a mask.
    #[target_feature(enable = "avx512f,avx512bw")]
    pub(super) fn ascii_run_512<const BIG: bool>(run: &[[u8; 2]; super::RUN]) -> Option<([u8; super::RUN], bool)> {
        let within = |u: __m512i, from: i16, span: i16| _mm512_cmple_epu16_mask(_mm512_sub_epi16(u, _mm512_set1_epi16(from)), _mm512_set1_epi16(span));
        let mut bytes = [0u8; super::RUN];
        let (mut plain, mut letters) = (u32::MAX, 0u32);
        for (k, out) in bytes.as_chunks_mut::<32>().0.iter_mut().enumerate() {
            // SAFETY: the thirty-two units from 32k are within the run's 64.
            let v = unsafe { _mm512_loadu_si512(run.as_ptr().add(32 * k).cast()) };
            let u = if BIG { _mm512_or_si512(_mm512_slli_epi16::<8>(v), _mm512_srli_epi16::<8>(v)) } else { v };
            plain &= within(u, 0x20, 0x5E) | within(u, 0x09, 1) | _mm512_cmpeq_epi16_mask(u, _mm512_set1_epi16(0x0D));
            letters |= within(_mm512_or_si512(u, _mm512_set1_epi16(0x20)), 0x61, 25);
            // SAFETY: `out` holds thirty-two bytes.
            unsafe { _mm256_storeu_si256(out.as_mut_ptr().cast(), _mm512_cvtepi16_epi8(u)) };
            // As in `ascii_run_128`, the second half is not read for a run
            // its first half ends.
            if k == 0 && plain != u32::MAX {
                return None;
            }
        }
        (plain == u32::MAX).then_some((bytes, letters != 0))
    }

    /// The transcoding on the registers the rung and the extras allow, up to a
    /// place the scalar form goes on from. It makes `out`'s room itself, three
    /// bytes a unit and sixty-four more, so the bodies' stores are inside the
    /// vector whatever room the caller gave it; with no registers named it
    /// transcodes nothing and makes none.
    pub(super) fn text<const BIG: bool>(units: &[[u8; 2]], out: &mut Vec<u8>) -> usize {
        let (rung, has) = (crate::isa::tier(), crate::isa::extras());
        if rung < Tier::V1 {
            return 0;
        }
        out.reserve(units.len() * 3 + 64);
        // SAFETY on each arm: the rung and the extras are resolved once per
        // process from the CPU's own feature report, lowered by any cap, and a
        // rung has every feature its body was compiled for; the room every
        // body asks is reserved just above.
        unsafe {
            if rung >= Tier::V4 && has.avx512vbmi2 {
                text_compress::<BIG>(units, out)
            } else if rung >= Tier::V3 {
                text_256::<BIG>(units, out)
            } else if rung >= Tier::V2 {
                text_128::<BIG>(units, out)
            } else if rung >= Tier::V1 {
                text_ascii::<BIG>(units, out)
            } else {
                0
            }
        }
    }

    /// For a group of four units, by which are under 0x800 (the high four bits)
    /// and which under 0x80 (the low four): the shuffle that takes each lane's
    /// UTF-8 bytes, and how many there are.
    const GROUP: [([u8; 16], u8); 256] = {
        let mut table = [([0x80u8; 16], 0u8); 256];
        let mut index = 0;
        while index < 256 {
            let mut made = 0;
            let mut lane = 0;
            while lane < 4 {
                let length = if index >> lane & 1 != 0 {
                    1
                } else if index >> (lane + 4) & 1 != 0 {
                    2
                } else {
                    3
                };
                let mut k = 0;
                while k < length {
                    table[index].0[made] = (lane * 4 + k) as u8;
                    made += 1;
                    k += 1;
                }
                lane += 1;
            }
            table[index].1 = made as u8;
            index += 1;
        }
        table
    };

    /// The UTF-8 of four units with no surrogate, in 32-bit lanes, written at
    /// `to`: how many bytes.
    ///
    /// # Safety
    ///
    /// Sixteen bytes must be writable at `to`.
    #[inline]
    #[target_feature(enable = "ssse3,sse4.1")]
    unsafe fn group(w: __m128i, to: *mut u8) -> usize {
        let six = _mm_set1_epi32(0x3F);
        let continuation = _mm_set1_epi32(0x80);
        let last = _mm_or_si128(_mm_and_si128(w, six), continuation);
        let middle = _mm_or_si128(_mm_and_si128(_mm_srli_epi32::<6>(w), six), continuation);
        let one = w;
        let two = _mm_add_epi32(_mm_or_si128(_mm_srli_epi32::<6>(w), _mm_set1_epi32(0xC0)), _mm_slli_epi32::<8>(last));
        let three = _mm_add_epi32(_mm_add_epi32(_mm_or_si128(_mm_srli_epi32::<12>(w), _mm_set1_epi32(0xE0)), _mm_slli_epi32::<8>(middle)), _mm_slli_epi32::<16>(last));
        let under_80 = _mm_cmplt_epi32(w, _mm_set1_epi32(0x80));
        let under_800 = _mm_cmplt_epi32(w, _mm_set1_epi32(0x800));
        let lanes = _mm_blendv_epi8(_mm_blendv_epi8(three, two, under_800), one, under_80);
        let index = (_mm_movemask_ps(_mm_castsi128_ps(under_800)) << 4 | _mm_movemask_ps(_mm_castsi128_ps(under_80))).cast_unsigned() as usize;
        let (order, made) = &GROUP[index];
        // SAFETY: an order holds sixteen bytes; the room is the caller's contract.
        unsafe { _mm_storeu_si128(to.cast(), _mm_shuffle_epi8(lanes, _mm_loadu_si128(order.as_ptr().cast()))) };
        usize::from(*made)
    }

    /// Whether a register of units holds a surrogate.
    #[inline]
    #[target_feature(enable = "sse2")]
    fn has_surrogate(u: __m128i) -> bool {
        _mm_movemask_epi8(_mm_cmpeq_epi16(_mm_and_si128(u, _mm_set1_epi16(0xF800u16.cast_signed())), _mm_set1_epi16(0xD800u16.cast_signed()))) != 0
    }

    /// ASCII registers packed, the rest by the scalar form: all the baseline has.
    ///
    /// # Safety
    ///
    /// `out` must have room for three bytes a unit and sixty-four more.
    #[target_feature(enable = "sse2")]
    unsafe fn text_ascii<const BIG: bool>(units: &[[u8; 2]], out: &mut Vec<u8>) -> usize {
        let not_ascii = _mm_set1_epi16(0xFF80u16.cast_signed());
        let zero = _mm_setzero_si128();
        let mut at = 0;
        while at + 8 <= units.len() {
            // SAFETY: eight units from `at` are within `units`.
            let u = native_128::<BIG>(unsafe { _mm_loadu_si128(units.as_ptr().add(at).cast()) });
            if _mm_movemask_epi8(_mm_cmpeq_epi16(_mm_and_si128(u, not_ascii), zero)) == 0xFFFF {
                let made = out.len();
                // SAFETY: the room is the caller's contract, and the eight bytes
                // were just written.
                unsafe {
                    _mm_storel_epi64(out.as_mut_ptr().add(made).cast(), _mm_packus_epi16(u, u));
                    out.set_len(made + 8);
                }
                at += 8;
            } else {
                at = push_units::<BIG>(units, at, at + 8, out);
            }
        }
        at
    }

    /// Eight units at a time: ASCII packed, the rest through the table, a register
    /// with a surrogate by the scalar form.
    ///
    /// # Safety
    ///
    /// `out` must have room for three bytes a unit and sixty-four more.
    #[target_feature(enable = "ssse3,sse4.1")]
    pub(super) unsafe fn text_128<const BIG: bool>(units: &[[u8; 2]], out: &mut Vec<u8>) -> usize {
        let not_ascii = _mm_set1_epi16(0xFF80u16.cast_signed());
        let mut at = 0;
        while at + 8 <= units.len() {
            // SAFETY: eight units from `at` are within `units`.
            let u = native_128::<BIG>(unsafe { _mm_loadu_si128(units.as_ptr().add(at).cast()) });
            let made = out.len();
            if _mm_testz_si128(u, not_ascii) != 0 {
                // SAFETY: the room is the caller's contract, and the eight bytes
                // were just written.
                unsafe {
                    _mm_storel_epi64(out.as_mut_ptr().add(made).cast(), _mm_packus_epi16(u, u));
                    out.set_len(made + 8);
                }
                at += 8;
            } else if has_surrogate(u) {
                at = push_units::<BIG>(units, at, at + 8, out);
            } else {
                // SAFETY: the room is the caller's contract, and the bytes `group`
                // reports were just written.
                unsafe {
                    let p = out.as_mut_ptr().add(made);
                    let first = group(_mm_cvtepu16_epi32(u), p);
                    let second = group(_mm_cvtepu16_epi32(_mm_srli_si128::<8>(u)), p.add(first));
                    out.set_len(made + first + second);
                }
                at += 8;
            }
        }
        at
    }

    /// Sixteen units at a time: ASCII packed, the rest through the table, a
    /// register with a surrogate by the scalar form.
    ///
    /// # Safety
    ///
    /// `out` must have room for three bytes a unit and sixty-four more.
    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn text_256<const BIG: bool>(units: &[[u8; 2]], out: &mut Vec<u8>) -> usize {
        let not_ascii = _mm256_set1_epi16(0xFF80u16.cast_signed());
        let (surrogate_top, surrogates) = (_mm256_set1_epi16(0xF800u16.cast_signed()), _mm256_set1_epi16(0xD800u16.cast_signed()));
        let mut at = 0;
        while at + 16 <= units.len() {
            // SAFETY: sixteen units from `at` are within `units`.
            let u = native_256::<BIG>(unsafe { _mm256_loadu_si256(units.as_ptr().add(at).cast()) });
            let made = out.len();
            let surrogate = _mm256_movemask_epi8(_mm256_cmpeq_epi16(_mm256_and_si256(u, surrogate_top), surrogates)) != 0;
            if _mm256_testz_si256(u, not_ascii) != 0 {
                let bytes = _mm256_permute4x64_epi64::<0b00_00_10_00>(_mm256_packus_epi16(u, u));
                // SAFETY: the room is the caller's contract, and the sixteen bytes
                // were just written.
                unsafe {
                    _mm_storeu_si128(out.as_mut_ptr().add(made).cast(), _mm256_castsi256_si128(bytes));
                    out.set_len(made + 16);
                }
                at += 16;
            } else if surrogate {
                at = push_units::<BIG>(units, at, at + 16, out);
            } else {
                let mut to = made;
                for half in [_mm256_castsi256_si128(u), _mm256_extracti128_si256::<1>(u)] {
                    // SAFETY: the room is the caller's contract: sixteen units
                    // make at most forty-eight bytes, and sixty-four more are held.
                    unsafe {
                        to += group(_mm_cvtepu16_epi32(half), out.as_mut_ptr().add(to));
                        to += group(_mm_cvtepu16_epi32(_mm_srli_si128::<8>(half)), out.as_mut_ptr().add(to));
                    }
                }
                // SAFETY: the bytes up to `to` were just written.
                unsafe { out.set_len(to) };
                at += 16;
            }
        }
        at
    }

    /// Thirty-two units at a time where they are ASCII; else sixteen at a time,
    /// each in a 32-bit lane with its UTF-8 bytes, the spare bytes dropped by a
    /// compress.
    ///
    /// # Safety
    ///
    /// `out` must have room for three bytes a unit and sixty-four more.
    #[target_feature(enable = "avx512f,avx512bw,avx512vbmi2")]
    pub(super) unsafe fn text_compress<const BIG: bool>(units: &[[u8; 2]], out: &mut Vec<u8>) -> usize {
        let not_ascii = _mm512_set1_epi16(0xFF80u16.cast_signed());
        let surrogate_top = _mm512_set1_epi16(0xF800u16.cast_signed());
        let surrogates = _mm512_set1_epi16(0xD800u16.cast_signed());
        let (six, continuation) = (_mm512_set1_epi32(0x3F), _mm512_set1_epi32(0x80));
        let (two_lead, three_lead) = (_mm512_set1_epi32(0xC0), _mm512_set1_epi32(0xE0));
        let (under_80, under_800) = (_mm512_set1_epi32(0x80), _mm512_set1_epi32(0x800));
        let (keep_one, keep_two, keep_three) = (_mm512_set1_epi32(0xFF), _mm512_set1_epi32(0xFFFF), _mm512_set1_epi32(0x00FF_FFFF));
        let mut at = 0;
        while at + 32 <= units.len() {
            // SAFETY: thirty-two units from `at` are within `units`.
            let v = unsafe { _mm512_loadu_si512(units.as_ptr().add(at).cast()) };
            let u = if BIG { _mm512_or_si512(_mm512_slli_epi16::<8>(v), _mm512_srli_epi16::<8>(v)) } else { v };
            let made = out.len();
            if _mm512_test_epi16_mask(u, not_ascii) == 0 {
                // SAFETY: the room is the caller's contract, and the thirty-two
                // bytes were just written.
                unsafe {
                    _mm256_storeu_si256(out.as_mut_ptr().add(made).cast(), _mm512_cvtepi16_epi8(u));
                    out.set_len(made + 32);
                }
                at += 32;
            } else if _mm512_cmpeq_epi16_mask(_mm512_and_si512(u, surrogate_top), surrogates) != 0 {
                at = push_units::<BIG>(units, at, at + 32, out);
            } else {
                let mut to = made;
                for half in [_mm512_castsi512_si256(u), _mm512_extracti64x4_epi64::<1>(u)] {
                    let w = _mm512_cvtepu16_epi32(half);
                    let last = _mm512_or_si512(_mm512_and_si512(w, six), continuation);
                    let middle = _mm512_or_si512(_mm512_and_si512(_mm512_srli_epi32::<6>(w), six), continuation);
                    let two = _mm512_add_epi32(_mm512_or_si512(_mm512_srli_epi32::<6>(w), two_lead), _mm512_slli_epi32::<8>(last));
                    let three = _mm512_add_epi32(_mm512_add_epi32(_mm512_or_si512(_mm512_srli_epi32::<12>(w), three_lead), _mm512_slli_epi32::<8>(middle)), _mm512_slli_epi32::<16>(last));
                    let (is_one, is_two) = (_mm512_cmplt_epu32_mask(w, under_80), _mm512_cmplt_epu32_mask(w, under_800));
                    let lanes = _mm512_mask_blend_epi32(is_one, _mm512_mask_blend_epi32(is_two, three, two), w);
                    let keep = _mm512_mask_blend_epi32(is_one, _mm512_mask_blend_epi32(is_two, keep_three, keep_two), keep_one);
                    let bytes = _mm512_test_epi8_mask(keep, keep);
                    // SAFETY: the room is the caller's contract: sixteen units make
                    // at most forty-eight bytes, and sixty-four more are held.
                    unsafe { _mm512_storeu_si512(out.as_mut_ptr().add(to).cast(), _mm512_maskz_compress_epi8(bytes, lanes)) };
                    to += bytes.count_ones() as usize;
                }
                // SAFETY: the bytes up to `to` were just written.
                unsafe { out.set_len(to) };
                at += 32;
            }
        }
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seeded stream `tools/utf16_oracle.py` draws from.
    struct Draws(u64);

    impl Draws {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// `count` units of the kinds `mix` names, drawn, as `tools/utf16_oracle.py`
    /// draws them. Each kind stands for one eighth of the draws; a pair takes two
    /// units and may be cut by the end.
    fn drawn(count: usize, mix: &[u8; 8], seed: u64) -> Vec<u16> {
        let mut draws = Draws(0x9E37_79B9_7F4A_7C15 ^ seed);
        let mut out = Vec::with_capacity(count + 1);
        while out.len() < count {
            let r = draws.next();
            let v = (r >> 16) as u16;
            match mix[(r & 7) as usize] {
                b'a' => out.push(v % 0x60 + 0x20),
                b'c' => out.push(v % 0x20),
                b'2' => out.push(v % 0x780 + 0x80),
                b'3' => out.push(v % 0x4000 + 0x4E00),
                b'p' => {
                    out.push(v % 0x400 + 0xD800);
                    out.push((r >> 32) as u16 % 0x400 + 0xDC00);
                }
                b'h' => out.push(v % 0x400 + 0xD800),
                _ => out.push(v % 0x400 + 0xDC00),
            }
        }
        out.truncate(count);
        out
    }

    fn bytes_of(units: &[u16], big: bool) -> Vec<u8> {
        units.iter().flat_map(|u| if big { u.to_be_bytes() } else { u.to_le_bytes() }).collect()
    }

    /// The mixes the oracle draws from: ASCII, Latin and CJK text with and without
    /// astral characters, with controls, and with surrogates that have no partner.
    const MIXES: [&[u8; 8]; 8] = [b"aaaaaaaa", b"aaaaaa22", b"22222222", b"33333333", b"aa223333", b"aaa23ppp", b"aaaaaaac", b"aa23pphl"];

    /// For each mix and length, the CRC-32 of the UTF-8 Python's decoder makes of
    /// the drawn units, a surrogate with no partner replaced, in both byte
    /// orders' decoders, by `python -u -I -X utf8 tools/utf16_oracle.py`.
    const ORACLE: [(usize, usize, u32); 152] = [
        (0, 0, 0x00000000),
        (0, 1, 0x83DCEFB7),
        (0, 2, 0x2547B5FB),
        (0, 7, 0x08780318),
        (0, 8, 0x132B48FB),
        (0, 9, 0xEBA63B61),
        (0, 15, 0xBF3F2C28),
        (0, 16, 0x469CD7E0),
        (0, 17, 0xA6CDCE78),
        (0, 31, 0xBD3C6B68),
        (0, 32, 0xBC5E8A6B),
        (0, 33, 0x6C0E8770),
        (0, 63, 0x5CE46B1D),
        (0, 64, 0x7A3F4769),
        (0, 65, 0x8145B993),
        (0, 100, 0x881E859E),
        (0, 257, 0xEF957F67),
        (0, 1000, 0x11553E70),
        (0, 4099, 0x247F1975),
        (1, 0, 0x00000000),
        (1, 1, 0x76D32BE0),
        (1, 2, 0xE54564F3),
        (1, 7, 0x53CE3043),
        (1, 8, 0x1A729FEC),
        (1, 9, 0xA88C2AFC),
        (1, 15, 0x10A83C4C),
        (1, 16, 0xA8F1AB01),
        (1, 17, 0x44C1097B),
        (1, 31, 0xA1AA253D),
        (1, 32, 0x61239764),
        (1, 33, 0x7E82B2DF),
        (1, 63, 0xB23BC596),
        (1, 64, 0x1A1D0CC1),
        (1, 65, 0xD0BE3EDA),
        (1, 100, 0xE06AFF92),
        (1, 257, 0xE502C2C8),
        (1, 1000, 0x09F65AAE),
        (1, 4099, 0x1DB6941D),
        (2, 0, 0x00000000),
        (2, 1, 0x9817FF64),
        (2, 2, 0xCFF91208),
        (2, 7, 0x4A2EA92B),
        (2, 8, 0x1642679D),
        (2, 9, 0x2503E720),
        (2, 15, 0x201A5106),
        (2, 16, 0xEE8B10CA),
        (2, 17, 0xB993E773),
        (2, 31, 0x85606B04),
        (2, 32, 0x423B8F99),
        (2, 33, 0x11346008),
        (2, 63, 0xE6B86142),
        (2, 64, 0xAC46238F),
        (2, 65, 0xF72CFB6C),
        (2, 100, 0x6C6E2AD8),
        (2, 257, 0x65AC096D),
        (2, 1000, 0x7ED222F2),
        (2, 4099, 0x7E5FD963),
        (3, 0, 0x00000000),
        (3, 1, 0x1C337DDA),
        (3, 2, 0x9F79BB30),
        (3, 7, 0x4BE36B1B),
        (3, 8, 0xE8D726DF),
        (3, 9, 0xEDA1F762),
        (3, 15, 0x812E0EF4),
        (3, 16, 0x56E224BE),
        (3, 17, 0x0BB4EEB1),
        (3, 31, 0xF586C627),
        (3, 32, 0x8BE61261),
        (3, 33, 0x86D87B52),
        (3, 63, 0x02D4C557),
        (3, 64, 0x8EC33F04),
        (3, 65, 0x0BF098A4),
        (3, 100, 0x57DBFA1C),
        (3, 257, 0x5E8BE7E0),
        (3, 1000, 0x54B36F8C),
        (3, 4099, 0x9D093650),
        (4, 0, 0x00000000),
        (4, 1, 0x5A85DDFD),
        (4, 2, 0xC080B6F5),
        (4, 7, 0x8E2E4280),
        (4, 8, 0x6D578447),
        (4, 9, 0x19DE2073),
        (4, 15, 0xF10BC289),
        (4, 16, 0x335830B3),
        (4, 17, 0x526C3083),
        (4, 31, 0x7EA42909),
        (4, 32, 0x6C869567),
        (4, 33, 0x141591AB),
        (4, 63, 0xF6730D8A),
        (4, 64, 0x524A2689),
        (4, 65, 0x8C33DDFE),
        (4, 100, 0xF23F7CED),
        (4, 257, 0xD973D7BE),
        (4, 1000, 0xDF66C7FE),
        (4, 4099, 0x79C4023E),
        (5, 0, 0x00000000),
        (5, 1, 0x3ABA3BBE),
        (5, 2, 0x76DF0A9F),
        (5, 7, 0x8A7407DF),
        (5, 8, 0xD7A49E2F),
        (5, 9, 0xBCEDB1DB),
        (5, 15, 0x496F6605),
        (5, 16, 0x4A75A678),
        (5, 17, 0xDAA7EFFE),
        (5, 31, 0xF7B2215F),
        (5, 32, 0x5DCCDAA9),
        (5, 33, 0xAAE7A92F),
        (5, 63, 0xB9139E34),
        (5, 64, 0x058CD5DB),
        (5, 65, 0x560D80B3),
        (5, 100, 0xB682DACB),
        (5, 257, 0x57BC8FFE),
        (5, 1000, 0x7695C320),
        (5, 4099, 0x020CBE10),
        (6, 0, 0x00000000),
        (6, 1, 0x79D3D2D4),
        (6, 2, 0x46F6647E),
        (6, 7, 0x388FDCF9),
        (6, 8, 0xDBC05B1D),
        (6, 9, 0x861BE7B2),
        (6, 15, 0x7B0BDCD8),
        (6, 16, 0x29E29D38),
        (6, 17, 0x2AD10514),
        (6, 31, 0xF699FBF0),
        (6, 32, 0xFE4326CF),
        (6, 33, 0xC8350626),
        (6, 63, 0xD9EBC9E6),
        (6, 64, 0x51CCA9A1),
        (6, 65, 0x6B0D7C83),
        (6, 100, 0xB89CFB25),
        (6, 257, 0x27C33600),
        (6, 1000, 0xE4E37708),
        (6, 4099, 0xC516C140),
        (7, 0, 0x00000000),
        (7, 1, 0x8B7233C9),
        (7, 2, 0xB1314972),
        (7, 7, 0xF71D192F),
        (7, 8, 0x6EC9C378),
        (7, 9, 0x7B5149E6),
        (7, 15, 0x3AA19E3D),
        (7, 16, 0x3CC879D8),
        (7, 17, 0xA2D7C474),
        (7, 31, 0x41D1BC60),
        (7, 32, 0x9BFCED14),
        (7, 33, 0x049FE934),
        (7, 63, 0x231DB257),
        (7, 64, 0xE55A4A29),
        (7, 65, 0xE60427A0),
        (7, 100, 0xDB354003),
        (7, 257, 0x11204C63),
        (7, 1000, 0x13675D36),
        (7, 4099, 0xAB2AD83F),
    ];

    #[test]
    fn every_mix_reads_as_python_reads_it() {
        for &(m, n, want) in &ORACLE {
            let units = drawn(n, MIXES[m], (m * 10_000 + n) as u64);
            for big in [false, true] {
                let raw = bytes_of(&units, big);
                assert_eq!(crate::inflate::crc32(text(&raw, big).as_bytes()), want, "mix {m}, {n} units, big {big}");
            }
        }
    }

    #[test]
    fn every_mix_and_length_reads_as_the_standard_library_reads_it() {
        for (m, mix) in MIXES.iter().enumerate() {
            for n in (0..300).chain([1000, 4099]) {
                let units = drawn(n, mix, (m * 10_000 + n) as u64);
                let want = String::from_utf16_lossy(&units);
                let plain = units.iter().take_while(|&&u| is_plain(u)).count();
                for big in [false, true] {
                    let raw = bytes_of(&units, big);
                    assert_eq!(text(&raw, big), want, "text, mix {m}, {n} units, big {big}");
                    assert_eq!(plain_units(&raw, big), plain, "plain_units, mix {m}, {n} units, big {big}");
                }
            }
        }
    }

    /// A run of plain ASCII reads as its bytes, with a letter where it has
    /// one, and any other run as no such run: every body and the dispatched
    /// form against what the units are by definition, with each kind of unit
    /// that is not plain at each place, and each letter at each place among
    /// the signs next to the letters, in both byte orders.
    #[test]
    fn a_run_of_plain_ascii_reads_as_its_bytes_and_no_other_run_does() {
        type Body = fn(&[[u8; 2]; RUN], bool) -> Option<([u8; RUN], bool)>;
        #[cfg_attr(not(target_arch = "x86_64"), expect(unused_mut, reason = "x86-64 alone adds bodies of its own to the list"))]
        let mut bodies: Vec<(&str, Body)> =
            vec![("dispatched", ascii_run), ("a unit at a step", |run, big| if big { ascii_run_of::<true>(run) } else { ascii_run_of::<false>(run) })];
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY in each closure: sse2 is x86-64's own, and the other
            // bodies' features are detected on this host before they are
            // listed.
            bodies.push(("128", |run, big| unsafe { if big { x86::ascii_run_128::<true>(run) } else { x86::ascii_run_128::<false>(run) } }));
            if std::is_x86_feature_detected!("avx2") {
                bodies.push(("256", |run, big| unsafe { if big { x86::ascii_run_256::<true>(run) } else { x86::ascii_run_256::<false>(run) } }));
            }
            if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") {
                bodies.push(("512", |run, big| unsafe { if big { x86::ascii_run_512::<true>(run) } else { x86::ascii_run_512::<false>(run) } }));
            }
        }
        // Spaces, digits, the three controls text holds, and the signs on
        // either side of the letters: no letter among them.
        let plain: [u16; RUN] = std::array::from_fn(|k| [0x20, 0x30, 0x39, 0x7E, 0x09, 0x0A, 0x0D, 0x40, 0x5B, 0x60, 0x7B][k % 11]);
        let check = |units: &[u16; RUN], what: &str| {
            let all_plain = units.iter().all(|&u| matches!(u, 0x20..=0x7E | 0x09 | 0x0A | 0x0D));
            let want = all_plain.then(|| (units.map(|u| u as u8), units.iter().any(|&u| (u as u8).is_ascii_alphabetic())));
            for big in [false, true] {
                let run = units.map(|u| if big { u.to_be_bytes() } else { u.to_le_bytes() });
                for &(name, body) in &bodies {
                    assert_eq!(body(&run, big), want, "{name}, {what}, big {big}");
                }
            }
        };
        check(&plain, "no letter");
        for at in 0..RUN {
            for other in [0x00u16, 0x08, 0x0B, 0x0C, 0x0E, 0x1F, 0x7F, 0x80, 0xFF, 0x100, 0x2000, 0x4100, 0x7E00, 0xD800, 0xDC00, 0xFFFF] {
                let mut units = plain;
                units[at] = other;
                check(&units, &format!("{other:04X} at {at}"));
            }
            for letter in *b"AZazm" {
                let mut units = plain;
                units[at] = u16::from(letter);
                check(&units, &format!("letter {letter:02X} at {at}"));
            }
        }
    }

    /// The transcoding makes the room it writes into: onto a vector with no
    /// room at all, and onto one that is full, the units of every mix and
    /// every length to 200 come out as the standard library's text after the
    /// bytes the vector held, and the vector then has the room the bodies'
    /// stores take.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_transcoding_makes_the_room_it_writes_into() {
        for (m, mix) in MIXES.iter().enumerate() {
            for n in (0..200).chain([1000]) {
                let units = drawn(n, mix, (m * 10_000 + n) as u64);
                let want = String::from_utf16_lossy(&units);
                for big in [false, true] {
                    let raw = bytes_of(&units, big);
                    let (pairs, _) = raw.as_chunks::<2>();
                    for held in [0usize, 3] {
                        let mut out: Vec<u8> = vec![0xA5; held];
                        out.shrink_to_fit();
                        assert_eq!(out.capacity(), held, "a vector of {held} bytes with no room");
                        let at = if big { x86::text::<true>(pairs, &mut out) } else { x86::text::<false>(pairs, &mut out) };
                        if at > 0 {
                            assert!(out.capacity() - held >= n * 3 + 64, "room for {n} units and sixty-four bytes");
                        }
                        if big {
                            push_units::<true>(pairs, at, pairs.len(), &mut out);
                        } else {
                            push_units::<false>(pairs, at, pairs.len(), &mut out);
                        }
                        assert_eq!(&out[..held], vec![0xA5; held].as_slice(), "the bytes held before, mix {m}, {n} units");
                        assert_eq!(&out[held..], want.as_bytes(), "mix {m}, {n} units, big {big}, onto {held} bytes");
                    }
                }
            }
        }
    }

    /// Every body, whatever the rung's cap, on a host that has it.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn every_rung_gives_the_scalar_forms_answers() {
        let (sse41, avx2, avx512, vbmi2) = (
            std::is_x86_feature_detected!("ssse3") && std::is_x86_feature_detected!("sse4.1"),
            std::is_x86_feature_detected!("avx2"),
            std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw"),
            std::is_x86_feature_detected!("avx512vbmi2"),
        );
        for (m, mix) in MIXES.iter().enumerate() {
            for n in (0..200).chain([1000]) {
                let units = drawn(n, mix, (m * 10_000 + n) as u64);
                let want = String::from_utf16_lossy(&units);
                let plain = units.iter().take_while(|&&u| is_plain(u)).count();
                let raw = bytes_of(&units, false);
                let (little, _) = raw.as_chunks::<2>();
                let big_raw = bytes_of(&units, true);
                let (big, _) = big_raw.as_chunks::<2>();
                // SAFETY: x86-64 has sse2.
                let at = unsafe { x86::plain_128::<false>(little) };
                assert_eq!(at + plain_from::<false>(little, at), plain, "sse2 plain, mix {m}, {n} units");
                // SAFETY: x86-64 has sse2.
                let at = unsafe { x86::plain_128::<true>(big) };
                assert_eq!(at + plain_from::<true>(big, at), plain, "sse2 plain big, mix {m}, {n} units");
                if avx2 {
                    // SAFETY: the host reports avx2.
                    let at = unsafe { x86::plain_256::<true>(big) };
                    assert_eq!(at + plain_from::<true>(big, at), plain, "avx2 plain big, mix {m}, {n} units");
                }
                if avx512 {
                    // SAFETY: the host reports avx512f and avx512bw.
                    let at = unsafe { x86::plain_512::<false>(little) };
                    assert_eq!(at + plain_from::<false>(little, at), plain, "avx512 plain, mix {m}, {n} units");
                }
                let transcoded = |body: unsafe fn(&[[u8; 2]], &mut Vec<u8>) -> usize, part: &[[u8; 2]], is_big: bool| {
                    let mut out = Vec::with_capacity(part.len() * 3 + 64);
                    // SAFETY: the body's features were detected on this host, and
                    // `out` has the room it asks.
                    let at = unsafe { body(part, &mut out) };
                    if is_big {
                        push_units::<true>(part, at, part.len(), &mut out);
                    } else {
                        push_units::<false>(part, at, part.len(), &mut out);
                    }
                    out
                };
                if sse41 {
                    assert_eq!(transcoded(x86::text_128::<false>, little, false), want.as_bytes(), "128, mix {m}, {n} units");
                    assert_eq!(transcoded(x86::text_128::<true>, big, true), want.as_bytes(), "128 big, mix {m}, {n} units");
                }
                if avx2 {
                    assert_eq!(transcoded(x86::text_256::<false>, little, false), want.as_bytes(), "256, mix {m}, {n} units");
                    assert_eq!(transcoded(x86::text_256::<true>, big, true), want.as_bytes(), "256 big, mix {m}, {n} units");
                }
                if avx512 && vbmi2 {
                    assert_eq!(transcoded(x86::text_compress::<false>, little, false), want.as_bytes(), "compress, mix {m}, {n} units");
                    assert_eq!(transcoded(x86::text_compress::<true>, big, true), want.as_bytes(), "compress big, mix {m}, {n} units");
                }
            }
        }
    }
}
