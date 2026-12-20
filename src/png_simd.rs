//! PNG's row filters undone: Sub, Up, Average and Paeth, each byte the file's
//! byte plus a prediction from the bytes to its left, above it, or both.
//!
//! Up reads none of the row it makes, so its vectors run at the rung's full
//! width. Sub's bytes each add the byte `step` back, which makes a register's
//! bytes running sums: adding the register to itself moved up by `step`, then
//! by twice that and so on gives them, and the last `step` bytes of the register
//! before, repeated across this one, carry the sums on. A wider register asks
//! a further round of those and a shift across its lanes, about what two narrow
//! registers ask, so one width serves every rung.
//!
//! The baseline has no shuffle, so its Sub moves the block before's last pixel
//! down to the first bytes and lets the running sums carry it on.
//!
//! Average and Paeth read the bytes `step` back and predict from them through
//! a mean or a choice, so each pixel waits for the one before it and a register
//! takes one pixel at a time, at every rung. A register's first `step` bytes
//! are the pixel; the bytes after it are computed and left unread.
//!
//! Calling a `#[target_feature]` function on a CPU without the feature is
//! undefined behavior. [`crate::isa`] discharges that precondition, reporting
//! the rung this CPU can run from a probe resolved once for the process.
#![allow(unsafe_code)]

/// The predictor of filter type 4: whichever of the left, the upper and the
/// upper-left byte is nearest their sum less the upper-left.
#[inline]
fn paeth_of(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = ((p - i16::from(a)).abs(), (p - i16::from(b)).abs(), (p - i16::from(c)).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Sub from byte `from` of the row to its end, the bytes before `from` made.
fn sub_from(row: &mut [u8], cur: &[u8], step: usize, from: usize) {
    for x in from..row.len() {
        let a = if x >= step { row[x - step] } else { 0 };
        row[x] = cur[x].wrapping_add(a);
    }
}

/// Up from byte `from` of the row to its end.
fn up_from(row: &mut [u8], cur: &[u8], prior: &[u8], from: usize) {
    for ((out, &c), &b) in row[from..].iter_mut().zip(&cur[from..]).zip(&prior[from..]) {
        *out = c.wrapping_add(b);
    }
}

/// Average from byte `from` of the row to its end, the bytes before `from` made.
fn average_from(row: &mut [u8], cur: &[u8], prior: &[u8], step: usize, from: usize) {
    for x in from..row.len() {
        let a = if x >= step { row[x - step] } else { 0 };
        row[x] = cur[x].wrapping_add(((u16::from(a) + u16::from(prior[x])) >> 1) as u8);
    }
}

/// Paeth from byte `from` of the row to its end, the bytes before `from` made.
fn paeth_from(row: &mut [u8], cur: &[u8], prior: &[u8], step: usize, from: usize) {
    for x in from..row.len() {
        let (a, c) = if x >= step { (row[x - step], prior[x - step]) } else { (0, 0) };
        row[x] = cur[x].wrapping_add(paeth_of(a, prior[x], c));
    }
}

/// Filter type 1 undone: `row` from the file's bytes `cur`, a pixel `step` bytes
/// wide.
pub(crate) fn sub(row: &mut [u8], cur: &[u8], step: usize) {
    #[cfg(target_arch = "x86_64")]
    let from = x86::sub(row, cur, step);
    #[cfg(not(target_arch = "x86_64"))]
    let from = 0;
    sub_from(row, cur, step, from);
}

/// Filter type 2 undone: `row` from the file's bytes `cur` and the row above.
pub(crate) fn up(row: &mut [u8], cur: &[u8], prior: &[u8]) {
    #[cfg(target_arch = "x86_64")]
    let from = x86::up(row, cur, prior);
    #[cfg(not(target_arch = "x86_64"))]
    let from = 0;
    up_from(row, cur, prior, from);
}

/// Filter type 3 undone: `row` from the file's bytes `cur` and the row above, a
/// pixel `step` bytes wide.
pub(crate) fn average(row: &mut [u8], cur: &[u8], prior: &[u8], step: usize) {
    #[cfg(target_arch = "x86_64")]
    let from = x86::average(row, cur, prior, step);
    #[cfg(not(target_arch = "x86_64"))]
    let from = 0;
    average_from(row, cur, prior, step, from);
}

/// Filter type 4 undone: `row` from the file's bytes `cur` and the row above, a
/// pixel `step` bytes wide.
pub(crate) fn paeth(row: &mut [u8], cur: &[u8], prior: &[u8], step: usize) {
    #[cfg(target_arch = "x86_64")]
    let from = x86::paeth(row, cur, prior, step);
    #[cfg(not(target_arch = "x86_64"))]
    let from = 0;
    paeth_from(row, cur, prior, step, from);
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use core::arch::x86_64::{
        __m128i, __m256i, __m512i, _mm_abs_epi16, _mm_add_epi8, _mm_add_epi16, _mm_and_si128, _mm_andnot_si128, _mm_avg_epu8, _mm_blendv_epi8, _mm_cmpgt_epi16,
        _mm_loadl_epi64, _mm_loadu_si128, _mm_max_epi16, _mm_min_epi16, _mm_or_si128, _mm_srli_si128, _mm_packus_epi16, _mm_set1_epi8, _mm_set1_epi16, _mm_setzero_si128, _mm_shuffle_epi8, _mm_slli_si128, _mm_storel_epi64, _mm_storeu_si128, _mm_sub_epi8,
        _mm_sub_epi16, _mm_unpacklo_epi8, _mm_xor_si128, _mm256_add_epi8, _mm256_loadu_si256, _mm256_storeu_si256, _mm512_add_epi8, _mm512_loadu_si512,
        _mm512_storeu_si512,
    };

    use crate::isa::Tier;

    /// The register a block of Sub adds to carry the sums on: the block before's
    /// last `step` bytes, repeated from the first of them.
    const fn carry(step: usize) -> [u8; 16] {
        let mut out = [0u8; 16];
        let mut i = 0;
        while i < 16 {
            out[i] = (16 - step + i % step) as u8;
            i += 1;
        }
        out
    }

    /// One pixel width of Sub: the shifts are that width doubled until a further
    /// doubling leaves the register. Gives how many bytes it made.
    macro_rules! sub_body {
        ($name:ident, $step:literal, $($shift:literal),+) => {
            #[target_feature(enable = "ssse3")]
            pub(super) fn $name(row: &mut [u8], cur: &[u8]) -> usize {
                const CARRY: [u8; 16] = carry($step);
                // SAFETY: CARRY holds sixteen bytes.
                let carry = unsafe { _mm_loadu_si128(CARRY.as_ptr().cast()) };
                let mut last = _mm_setzero_si128();
                let mut made = 0;
                for (out, block) in row.as_chunks_mut::<16>().0.iter_mut().zip(cur.as_chunks::<16>().0) {
                    // SAFETY: a block holds sixteen bytes.
                    let mut v = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
                    $(v = _mm_add_epi8(v, _mm_slli_si128::<$shift>(v));)+
                    last = _mm_add_epi8(v, _mm_shuffle_epi8(last, carry));
                    // SAFETY: a block of the row holds sixteen bytes.
                    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), last) };
                    made += 16;
                }
                made
            }
        };
    }

    sub_body!(sub_1, 1, 1, 2, 4, 8);
    sub_body!(sub_2, 2, 2, 4, 8);
    sub_body!(sub_3, 3, 3, 6, 12);
    sub_body!(sub_4, 4, 4, 8);
    sub_body!(sub_6, 6, 6, 12);
    sub_body!(sub_8, 8, 8);

    /// One pixel width of Sub on the baseline, which has no shuffle: the block
    /// before's last pixel moves down to the first bytes, the place `16 - step`
    /// up, and the running sums carry it on from there. Gives how many bytes it
    /// made.
    macro_rules! sub_body_sse2 {
        ($name:ident, $down:literal, $($shift:literal),+) => {
            #[target_feature(enable = "sse2")]
            pub(super) fn $name(row: &mut [u8], cur: &[u8]) -> usize {
                let mut last = _mm_setzero_si128();
                let mut made = 0;
                for (out, block) in row.as_chunks_mut::<16>().0.iter_mut().zip(cur.as_chunks::<16>().0) {
                    // SAFETY: a block holds sixteen bytes.
                    let mut v = _mm_add_epi8(unsafe { _mm_loadu_si128(block.as_ptr().cast()) }, _mm_srli_si128::<$down>(last));
                    $(v = _mm_add_epi8(v, _mm_slli_si128::<$shift>(v));)+
                    last = v;
                    // SAFETY: a block of the row holds sixteen bytes.
                    unsafe { _mm_storeu_si128(out.as_mut_ptr().cast(), last) };
                    made += 16;
                }
                made
            }
        };
    }

    sub_body_sse2!(sub_1_sse2, 15, 1, 2, 4, 8);
    sub_body_sse2!(sub_2_sse2, 14, 2, 4, 8);
    sub_body_sse2!(sub_3_sse2, 13, 3, 6, 12);
    sub_body_sse2!(sub_4_sse2, 12, 4, 8);
    sub_body_sse2!(sub_6_sse2, 10, 6, 12);
    sub_body_sse2!(sub_8_sse2, 8, 8);

    /// Sub on the vectors the rung allows: how many bytes it made.
    pub(super) fn sub(row: &mut [u8], cur: &[u8], step: usize) -> usize {
        let rung = crate::isa::tier();
        // SAFETY on each arm: the rung is resolved once per process from the
        // CPU's own feature report, lowered by any cap; x86-64-v2 has ssse3,
        // and every rung above the scalar one has sse2.
        unsafe {
            if rung >= Tier::V2 {
                match step {
                    1 => sub_1(row, cur),
                    2 => sub_2(row, cur),
                    3 => sub_3(row, cur),
                    4 => sub_4(row, cur),
                    6 => sub_6(row, cur),
                    8 => sub_8(row, cur),
                    _ => 0,
                }
            } else if rung >= Tier::V1 {
                match step {
                    1 => sub_1_sse2(row, cur),
                    2 => sub_2_sse2(row, cur),
                    3 => sub_3_sse2(row, cur),
                    4 => sub_4_sse2(row, cur),
                    6 => sub_6_sse2(row, cur),
                    8 => sub_8_sse2(row, cur),
                    _ => 0,
                }
            } else {
                0
            }
        }
    }

    /// Up on 32-byte registers: how many bytes it made.
    #[target_feature(enable = "avx2")]
    pub(super) fn up_256(row: &mut [u8], cur: &[u8], prior: &[u8]) -> usize {
        let mut made = 0;
        let (rows, curs, priors) = (row.as_chunks_mut::<32>().0, cur.as_chunks::<32>().0, prior.as_chunks::<32>().0);
        for ((out, c), b) in rows.iter_mut().zip(curs).zip(priors) {
            // SAFETY: each block holds thirty-two bytes.
            unsafe {
                let sum = _mm256_add_epi8(_mm256_loadu_si256(c.as_ptr().cast::<__m256i>()), _mm256_loadu_si256(b.as_ptr().cast::<__m256i>()));
                _mm256_storeu_si256(out.as_mut_ptr().cast::<__m256i>(), sum);
            }
            made += 32;
        }
        made
    }

    /// Up on 64-byte registers: how many bytes it made.
    #[target_feature(enable = "avx512f,avx512bw")]
    pub(super) fn up_512(row: &mut [u8], cur: &[u8], prior: &[u8]) -> usize {
        let mut made = 0;
        let (rows, curs, priors) = (row.as_chunks_mut::<64>().0, cur.as_chunks::<64>().0, prior.as_chunks::<64>().0);
        for ((out, c), b) in rows.iter_mut().zip(curs).zip(priors) {
            // SAFETY: each block holds sixty-four bytes.
            unsafe {
                let sum = _mm512_add_epi8(_mm512_loadu_si512(c.as_ptr().cast::<__m512i>()), _mm512_loadu_si512(b.as_ptr().cast::<__m512i>()));
                _mm512_storeu_si512(out.as_mut_ptr().cast::<__m512i>(), sum);
            }
            made += 64;
        }
        made
    }

    /// Up on the widest registers the rung allows: how many bytes it made. The
    /// rest is the plain loop, which the baseline's own registers vectorize.
    pub(super) fn up(row: &mut [u8], cur: &[u8], prior: &[u8]) -> usize {
        let rung = crate::isa::tier();
        // SAFETY on each arm: the rung is resolved once per process from the
        // CPU's own feature report, lowered by any cap, and a rung has every
        // feature its body was compiled for.
        if rung >= Tier::V4 {
            return unsafe { up_512(row, cur, prior) };
        }
        if rung >= Tier::V3 {
            return unsafe { up_256(row, cur, prior) };
        }
        0
    }

    /// Average a pixel at a time, while a whole register's bytes are the row's:
    /// the byte after the last pixel it made. A mean of two bytes rounded down
    /// is their mean rounded up, less one where their low bits differ.
    ///
    /// It assumes a step from one to eight, the bytes a PNG pixel takes: a
    /// register carries eight bytes from one pixel to the next, so a longer
    /// step leaves the bytes between unmade, and a step of nothing never
    /// ends. [`average`] hands it no other step. Its loads and stores are
    /// inside the three slices at any step.
    #[target_feature(enable = "sse2")]
    pub(super) fn average_pixels(row: &mut [u8], cur: &[u8], prior: &[u8], step: usize) -> usize {
        let n = row.len().min(cur.len()).min(prior.len());
        let one = _mm_set1_epi8(1);
        let mut left = _mm_setzero_si128();
        let mut x = 0;
        while x + 8 <= n {
            // SAFETY: x + 8 is within all three.
            unsafe {
                let above = _mm_loadl_epi64(prior.as_ptr().add(x).cast());
                let mean = _mm_sub_epi8(_mm_avg_epu8(left, above), _mm_and_si128(_mm_xor_si128(left, above), one));
                left = _mm_add_epi8(_mm_loadl_epi64(cur.as_ptr().add(x).cast()), mean);
                _mm_storel_epi64(row.as_mut_ptr().add(x).cast(), left);
            }
            x += step;
        }
        x
    }

    /// Average on the vectors the rung allows: the byte after the last pixel it
    /// made. A step that is not from one to eight makes none here and is left
    /// to the plain loop.
    pub(super) fn average(row: &mut [u8], cur: &[u8], prior: &[u8], step: usize) -> usize {
        if crate::isa::tier() < Tier::V1 || !(1..=8).contains(&step) {
            return 0;
        }
        // SAFETY: x86-64 has sse2 at every rung above the scalar one.
        unsafe { average_pixels(row, cur, prior, step) }
    }

    /// Paeth a pixel at a time, while a whole register's bytes are the row's, in
    /// 16-bit lanes: the byte after the last pixel it made. The distances from
    /// the sum less the upper-left reduce to `b - c`, `a - c` and their sum, and
    /// only the second depends on the pixel before, so a pixel waits on the one
    /// before through as few steps as the choice allows.
    ///
    /// It assumes a step from one to eight, as [`average_pixels`] does, and
    /// [`paeth`] hands it no other.
    #[target_feature(enable = "ssse3,sse4.1")]
    pub(super) fn paeth_pixels(row: &mut [u8], cur: &[u8], prior: &[u8], step: usize) -> usize {
        let n = row.len().min(cur.len()).min(prior.len());
        let zero = _mm_setzero_si128();
        let low_bytes = _mm_set1_epi16(0x00FF);
        let (mut a, mut c) = (zero, zero);
        let mut x = 0;
        while x + 8 <= n {
            // SAFETY: x + 8 is within all three.
            let (b, file) = unsafe { (_mm_unpacklo_epi8(_mm_loadl_epi64(prior.as_ptr().add(x).cast()), zero), _mm_unpacklo_epi8(_mm_loadl_epi64(cur.as_ptr().add(x).cast()), zero)) };
            let above = _mm_sub_epi16(b, c);
            let left = _mm_sub_epi16(a, c);
            let pa = _mm_abs_epi16(above);
            let pb = _mm_abs_epi16(left);
            let pc = _mm_abs_epi16(_mm_add_epi16(left, above));
            let not_a = _mm_cmpgt_epi16(pa, _mm_min_epi16(pb, pc));
            let is_c = _mm_cmpgt_epi16(pb, pc);
            let nearest = _mm_blendv_epi8(a, _mm_blendv_epi8(b, c, is_c), not_a);
            a = _mm_and_si128(_mm_add_epi16(file, nearest), low_bytes);
            // SAFETY: x + 8 is within the row.
            unsafe { _mm_storel_epi64(row.as_mut_ptr().add(x).cast(), _mm_packus_epi16(a, a)) };
            c = b;
            x += step;
        }
        x
    }

    /// [`paeth_pixels`] on the baseline, which has no absolute value and no
    /// blend: the larger of a lane and its negation, and a mask's choice of two.
    #[target_feature(enable = "sse2")]
    pub(super) fn paeth_pixels_sse2(row: &mut [u8], cur: &[u8], prior: &[u8], step: usize) -> usize {
        let n = row.len().min(cur.len()).min(prior.len());
        let zero = _mm_setzero_si128();
        let low_bytes = _mm_set1_epi16(0x00FF);
        let abs = |x: __m128i| _mm_max_epi16(x, _mm_sub_epi16(zero, x));
        let choose = |mask: __m128i, unset: __m128i, set: __m128i| _mm_or_si128(_mm_and_si128(mask, set), _mm_andnot_si128(mask, unset));
        let (mut a, mut c) = (zero, zero);
        let mut x = 0;
        while x + 8 <= n {
            // SAFETY: x + 8 is within all three.
            let (b, file) = unsafe { (_mm_unpacklo_epi8(_mm_loadl_epi64(prior.as_ptr().add(x).cast()), zero), _mm_unpacklo_epi8(_mm_loadl_epi64(cur.as_ptr().add(x).cast()), zero)) };
            let above = _mm_sub_epi16(b, c);
            let left = _mm_sub_epi16(a, c);
            let pa = abs(above);
            let pb = abs(left);
            let pc = abs(_mm_add_epi16(left, above));
            let not_a = _mm_cmpgt_epi16(pa, _mm_min_epi16(pb, pc));
            let is_c = _mm_cmpgt_epi16(pb, pc);
            let nearest = choose(not_a, a, choose(is_c, b, c));
            a = _mm_and_si128(_mm_add_epi16(file, nearest), low_bytes);
            // SAFETY: x + 8 is within the row.
            unsafe { _mm_storel_epi64(row.as_mut_ptr().add(x).cast(), _mm_packus_epi16(a, a)) };
            c = b;
            x += step;
        }
        x
    }

    /// Paeth on the vectors the rung allows: the byte after the last pixel it
    /// made. A step that is not from one to eight makes none here and is left
    /// to the plain loop.
    pub(super) fn paeth(row: &mut [u8], cur: &[u8], prior: &[u8], step: usize) -> usize {
        if !(1..=8).contains(&step) {
            return 0;
        }
        let rung = crate::isa::tier();
        // SAFETY on each arm: the rung is resolved once per process from the
        // CPU's own feature report, lowered by any cap; x86-64-v2 has ssse3 and
        // sse4.1, and every rung above the scalar one has sse2.
        unsafe {
            if rung >= Tier::V2 {
                paeth_pixels(row, cur, prior, step)
            } else if rung >= Tier::V1 {
                paeth_pixels_sse2(row, cur, prior, step)
            } else {
                0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seeded stream `tools/png_oracle.py` reads, its first `n` bytes.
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

    /// The bytes all four filters read from a row: the file's and the row
    /// above, and a row made in a buffer with a guard on each side, so a form
    /// that reads what it has not made or writes past the row is seen.
    struct Case {
        file: Vec<u8>,
        above: Vec<u8>,
    }

    impl Case {
        fn new(n: usize) -> Case {
            let bytes = stream(2 * n);
            Case { file: bytes[..n].to_vec(), above: bytes[n..].to_vec() }
        }

        fn made(&self, form: impl Fn(&mut [u8], &[u8], &[u8])) -> Vec<u8> {
            let n = self.file.len();
            let mut buffer = vec![0xA5u8; n + 128];
            form(&mut buffer[64..64 + n], &self.file, &self.above);
            assert!(buffer[..64].iter().all(|&b| b == 0xA5), "a write before the row of {n} bytes");
            assert!(buffer[64 + n..].iter().all(|&b| b == 0xA5), "a write past the row of {n} bytes");
            buffer[64..64 + n].to_vec()
        }
    }

    const STEPS: [usize; 6] = [1, 2, 3, 4, 6, 8];

    fn lengths() -> impl Iterator<Item = usize> {
        (0..300).chain([1000, 4095, 4096, 4097])
    }

    /// A step no PNG pixel has, nothing or over eight bytes, is left to the
    /// plain loops: the dispatched Average and Paeth end, and give the rows
    /// those loops give.
    #[test]
    fn a_step_no_png_pixel_has_is_left_to_the_plain_loops() {
        let bytes = stream(200);
        let (cur, prior) = bytes.split_at(100);
        for step in [0usize, 9, 12, 16, 40] {
            let (mut want, mut made) = (vec![0u8; 100], vec![0u8; 100]);
            average_from(&mut want, cur, prior, step, 0);
            average(&mut made, cur, prior, step);
            assert_eq!(made, want, "Average at a step of {step}");
            let (mut want, mut made) = (vec![0u8; 100], vec![0u8; 100]);
            paeth_from(&mut want, cur, prior, step, 0);
            paeth(&mut made, cur, prior, step);
            assert_eq!(made, want, "Paeth at a step of {step}");
        }
    }

    #[test]
    fn the_dispatched_forms_give_the_scalar_forms_rows() {
        for n in lengths() {
            let case = Case::new(n);
            for step in STEPS {
                let want = case.made(|r, c, _| sub_from(r, c, step, 0));
                assert_eq!(case.made(|r, c, _| sub(r, c, step)), want, "sub, {n} bytes, step {step}");
                let want = case.made(|r, c, p| average_from(r, c, p, step, 0));
                assert_eq!(case.made(|r, c, p| average(r, c, p, step)), want, "average, {n} bytes, step {step}");
                let want = case.made(|r, c, p| paeth_from(r, c, p, step, 0));
                assert_eq!(case.made(|r, c, p| paeth(r, c, p, step)), want, "paeth, {n} bytes, step {step}");
            }
            let want = case.made(|r, c, p| up_from(r, c, p, 0));
            assert_eq!(case.made(up), want, "up, {n} bytes");
        }
    }

    /// Every body, whatever the rung's cap, on a host that has it.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn every_rung_gives_the_scalar_forms_rows() {
        let (ssse3, sse41, avx2, avx512) = (
            std::is_x86_feature_detected!("ssse3"),
            std::is_x86_feature_detected!("sse4.1"),
            std::is_x86_feature_detected!("avx2"),
            std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw"),
        );
        for n in lengths() {
            let case = Case::new(n);
            let want = case.made(|r, c, p| up_from(r, c, p, 0));
            if avx2 {
                let made = case.made(|r, c, p| {
                    // SAFETY: the host reports avx2.
                    let from = unsafe { x86::up_256(r, c, p) };
                    up_from(r, c, p, from);
                });
                assert_eq!(made, want, "avx2 up, {n} bytes");
            }
            if avx512 {
                let made = case.made(|r, c, p| {
                    // SAFETY: the host reports avx512f and avx512bw.
                    let from = unsafe { x86::up_512(r, c, p) };
                    up_from(r, c, p, from);
                });
                assert_eq!(made, want, "avx512 up, {n} bytes");
            }
            for step in STEPS {
                let want = case.made(|r, c, p| average_from(r, c, p, step, 0));
                let made = case.made(|r, c, p| {
                    // SAFETY: x86-64 has sse2.
                    let from = unsafe { x86::average_pixels(r, c, p, step) };
                    average_from(r, c, p, step, from);
                });
                assert_eq!(made, want, "sse2 average, {n} bytes, step {step}");
                let want_paeth = case.made(|r, c, p| paeth_from(r, c, p, step, 0));
                let made = case.made(|r, c, p| {
                    // SAFETY: x86-64 has sse2.
                    let from = unsafe { x86::paeth_pixels_sse2(r, c, p, step) };
                    paeth_from(r, c, p, step, from);
                });
                assert_eq!(made, want_paeth, "sse2 paeth, {n} bytes, step {step}");
                let want_sub = case.made(|r, c, _| sub_from(r, c, step, 0));
                let made = case.made(|r, c, _| {
                    // SAFETY: x86-64 has sse2.
                    let from = unsafe {
                        match step {
                            1 => x86::sub_1_sse2(r, c),
                            2 => x86::sub_2_sse2(r, c),
                            3 => x86::sub_3_sse2(r, c),
                            4 => x86::sub_4_sse2(r, c),
                            6 => x86::sub_6_sse2(r, c),
                            _ => x86::sub_8_sse2(r, c),
                        }
                    };
                    sub_from(r, c, step, from);
                });
                assert_eq!(made, want_sub, "sse2 sub, {n} bytes, step {step}");
                if ssse3 && sse41 {
                    let want = case.made(|r, c, p| paeth_from(r, c, p, step, 0));
                    let made = case.made(|r, c, p| {
                        // SAFETY: the host reports ssse3 and sse4.1.
                        let from = unsafe { x86::paeth_pixels(r, c, p, step) };
                        paeth_from(r, c, p, step, from);
                    });
                    assert_eq!(made, want, "paeth, {n} bytes, step {step}");
                }
                if ssse3 {
                    let want = case.made(|r, c, _| sub_from(r, c, step, 0));
                    let made = case.made(|r, c, _| {
                        // SAFETY: the host reports ssse3.
                        let from = unsafe {
                            match step {
                                1 => x86::sub_1(r, c),
                                2 => x86::sub_2(r, c),
                                3 => x86::sub_3(r, c),
                                4 => x86::sub_4(r, c),
                                6 => x86::sub_6(r, c),
                                _ => x86::sub_8(r, c),
                            }
                        };
                        sub_from(r, c, step, from);
                    });
                    assert_eq!(made, want, "ssse3 sub, {n} bytes, step {step}");
                }
            }
        }
    }

    /// The CRC-32 of the samples of ten rows of the stream, each row's filter
    /// byte being (row + width) mod 5, by color type, bit depth and width, by
    /// `python -u -I -X utf8 tools/png_filter_oracle.py`, which checks them
    /// against Pillow's reading of the same file.
    const ORACLE: [(u8, u8, u32, u32); 112] = [
        (0, 8, 1, 0x2A6B1F5D),
        (0, 8, 2, 0x37544C54),
        (0, 8, 3, 0xDD959780),
        (0, 8, 5, 0xD23989BC),
        (0, 8, 7, 0xD39C0645),
        (0, 8, 8, 0x8104583A),
        (0, 8, 15, 0xFD057394),
        (0, 8, 16, 0x2EC36645),
        (0, 8, 17, 0x8D500C0A),
        (0, 8, 31, 0xC9CCBEAE),
        (0, 8, 33, 0x8FE52764),
        (0, 8, 65, 0xC89E9DB1),
        (0, 8, 100, 0x4D013EF0),
        (0, 8, 257, 0x05DE4CE9),
        (0, 16, 1, 0x80F888F2),
        (0, 16, 2, 0x4527F3D2),
        (0, 16, 3, 0xEE6F3910),
        (0, 16, 5, 0x5797BBBC),
        (0, 16, 7, 0xFD03B4EA),
        (0, 16, 8, 0x1D97B4E1),
        (0, 16, 15, 0xFB79DE9C),
        (0, 16, 16, 0x626FC530),
        (0, 16, 17, 0x39A0EBD9),
        (0, 16, 31, 0x74CADD59),
        (0, 16, 33, 0xB26A008C),
        (0, 16, 65, 0x57B7529F),
        (0, 16, 100, 0x5AEE4221),
        (0, 16, 257, 0x3801EB03),
        (4, 8, 1, 0x80F888F2),
        (4, 8, 2, 0x4527F3D2),
        (4, 8, 3, 0xEE6F3910),
        (4, 8, 5, 0x5797BBBC),
        (4, 8, 7, 0xFD03B4EA),
        (4, 8, 8, 0x1D97B4E1),
        (4, 8, 15, 0xFB79DE9C),
        (4, 8, 16, 0x626FC530),
        (4, 8, 17, 0x39A0EBD9),
        (4, 8, 31, 0x74CADD59),
        (4, 8, 33, 0xB26A008C),
        (4, 8, 65, 0x57B7529F),
        (4, 8, 100, 0x5AEE4221),
        (4, 8, 257, 0x3801EB03),
        (4, 16, 1, 0xF43F8AC6),
        (4, 16, 2, 0x4BB477E6),
        (4, 16, 3, 0x6804E2D3),
        (4, 16, 5, 0xB9604A21),
        (4, 16, 7, 0x02075455),
        (4, 16, 8, 0xC30FF748),
        (4, 16, 15, 0x829AC104),
        (4, 16, 16, 0xAAA6B2FB),
        (4, 16, 17, 0x59C1ED0B),
        (4, 16, 31, 0x83E48438),
        (4, 16, 33, 0xDAE5FBB8),
        (4, 16, 65, 0xC1372B33),
        (4, 16, 100, 0x540EFF10),
        (4, 16, 257, 0x94C9E091),
        (2, 8, 1, 0x04025C16),
        (2, 8, 2, 0xB80BC16C),
        (2, 8, 3, 0xDC506AC6),
        (2, 8, 5, 0x11E3B258),
        (2, 8, 7, 0x3496F18F),
        (2, 8, 8, 0x56471678),
        (2, 8, 15, 0x385DDA6C),
        (2, 8, 16, 0x00CF4D07),
        (2, 8, 17, 0xA94AF36E),
        (2, 8, 31, 0x0A281FC8),
        (2, 8, 33, 0x5EBE9F7B),
        (2, 8, 65, 0xA05D67BE),
        (2, 8, 100, 0x5126660A),
        (2, 8, 257, 0x7BAB1168),
        (2, 16, 1, 0x6F904AF1),
        (2, 16, 2, 0x82829B47),
        (2, 16, 3, 0xE19F6266),
        (2, 16, 5, 0xB2E622DF),
        (2, 16, 7, 0x8422C47A),
        (2, 16, 8, 0x43382F12),
        (2, 16, 15, 0x89986E0A),
        (2, 16, 16, 0x84B1622B),
        (2, 16, 17, 0x39499A7B),
        (2, 16, 31, 0xD3E95781),
        (2, 16, 33, 0x28C5CCCF),
        (2, 16, 65, 0x96549863),
        (2, 16, 100, 0x9C98F34B),
        (2, 16, 257, 0x4DCF5420),
        (6, 8, 1, 0xF43F8AC6),
        (6, 8, 2, 0x4BB477E6),
        (6, 8, 3, 0x6804E2D3),
        (6, 8, 5, 0xB9604A21),
        (6, 8, 7, 0x02075455),
        (6, 8, 8, 0xC30FF748),
        (6, 8, 15, 0x829AC104),
        (6, 8, 16, 0xAAA6B2FB),
        (6, 8, 17, 0x59C1ED0B),
        (6, 8, 31, 0x83E48438),
        (6, 8, 33, 0xDAE5FBB8),
        (6, 8, 65, 0xC1372B33),
        (6, 8, 100, 0x540EFF10),
        (6, 8, 257, 0x94C9E091),
        (6, 16, 1, 0x628D1912),
        (6, 16, 2, 0xD183AFC8),
        (6, 16, 3, 0x4114FCFE),
        (6, 16, 5, 0xFB800532),
        (6, 16, 7, 0x029E7DE4),
        (6, 16, 8, 0x2AEE7DFB),
        (6, 16, 15, 0xDB4533CC),
        (6, 16, 16, 0xE6D4853E),
        (6, 16, 17, 0xBF44D999),
        (6, 16, 31, 0xB2F07FCA),
        (6, 16, 33, 0x9A615477),
        (6, 16, 65, 0xE017AEDF),
        (6, 16, 100, 0xDBD7A9D2),
        (6, 16, 257, 0xD999683A),
    ];

    #[test]
    fn whole_files_give_the_samples_pillow_reads() {
        const HEIGHT: usize = 10;
        for &(color, depth, width, want) in &ORACLE {
            let channels = match color {
                0 => 1,
                4 => 2,
                2 => 3,
                _ => 4,
            };
            let row_bytes = width as usize * channels * usize::from(depth) / 8;
            let bytes = stream(HEIGHT * row_bytes);
            let mut filtered = Vec::new();
            for (y, row) in bytes.chunks_exact(row_bytes).enumerate() {
                filtered.push(((y + width as usize) % 5) as u8);
                filtered.extend_from_slice(row);
            }
            let file = crate::png::build::png(crate::png::build::ihdr(width, HEIGHT as u32, depth, color, false), &[], &filtered, 1 << 16);
            let image = crate::png::decode(&file).expect("reads");
            assert_eq!(crate::inflate::crc32(&image.pixels), want, "color {color}, depth {depth}, width {width}");
        }
    }

    /// The predictor's three answers and its ties, which go to the left byte,
    /// then to the upper one, as PNG's specification words them.
    #[test]
    fn the_predictor_breaks_its_ties_as_the_specification_does() {
        assert_eq!(paeth_of(10, 20, 30), 10);
        assert_eq!(paeth_of(30, 20, 10), 30);
        assert_eq!(paeth_of(20, 20, 20), 20);
        assert_eq!(paeth_of(10, 10, 10), 10);
        assert_eq!(paeth_of(0, 100, 50), 50);
        assert_eq!(paeth_of(100, 0, 50), 50);
        assert_eq!(paeth_of(0, 255, 0), 255);
        assert_eq!(paeth_of(255, 0, 0), 255);
        assert_eq!(paeth_of(0, 3, 2), 0, "the left and the upper-left tie");
        assert_eq!(paeth_of(3, 0, 2), 0, "the upper and the upper-left tie");
    }

    /// One round of where a row of each filter spends its time, for a runner
    /// that calls it once a round: Sub, Up, Average and Paeth undone over
    /// rows of 32 bytes and of 4 KB of seeded bytes, at each step a PNG pixel
    /// takes, eight megabytes an arm, in an order the round `TREX_ROUND` names
    /// rotates. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round named by TREX_ROUND"]
    fn where_a_row_of_each_filter_spends_its_time() {
        type Arm<'a> = (String, Box<dyn Fn() + 'a>);
        const STEPS: [usize; 6] = [1, 2, 3, 4, 6, 8];
        const LENGTHS: [usize; 2] = [32, 4096];
        const AN_ARM: usize = 8 << 20;
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let bytes = stream(2 * LENGTHS[1]);
        let bytes = &bytes;
        let mut arms: Vec<Arm<'_>> = Vec::new();
        for len in LENGTHS {
            let (cur, prior) = (&bytes[..len], &bytes[LENGTHS[1]..LENGTHS[1] + len]);
            arms.push((
                format!("up {len}"),
                Box::new(move || {
                    let mut row = vec![0u8; len];
                    for _ in 0..AN_ARM / len {
                        up(&mut row, std::hint::black_box(cur), prior);
                    }
                    std::hint::black_box(row[len - 1]);
                }),
            ));
            for step in STEPS {
                arms.push((
                    format!("sub {len} step {step}"),
                    Box::new(move || {
                        let mut row = vec![0u8; len];
                        for _ in 0..AN_ARM / len {
                            sub(&mut row, std::hint::black_box(cur), step);
                        }
                        std::hint::black_box(row[len - 1]);
                    }),
                ));
                arms.push((
                    format!("average {len} step {step}"),
                    Box::new(move || {
                        let mut row = vec![0u8; len];
                        for _ in 0..AN_ARM / len {
                            average(&mut row, std::hint::black_box(cur), prior, step);
                        }
                        std::hint::black_box(row[len - 1]);
                    }),
                ));
                arms.push((
                    format!("paeth {len} step {step}"),
                    Box::new(move || {
                        let mut row = vec![0u8; len];
                        for _ in 0..AN_ARM / len {
                            paeth(&mut row, std::hint::black_box(cur), prior, step);
                        }
                        std::hint::black_box(row[len - 1]);
                    }),
                ));
            }
        }
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.6}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }
}
