//! CRC-32 over one polynomial, 0x04C11DB7, in either bit order: gzip, ZIP and
//! PNG read a byte's low bit first, bzip2 and Ogg its high bit first. CRC-64
//! over ECMA-182's polynomial, 0x42F0E1EBA9EA3693, low bit first, as xz reads it.
//!
//! The scalar form slices eight bytes a step through tables. The vector forms
//! fold: a register of the stream's bytes stands for a polynomial, and adding
//! its product with `x^T mod P` to the bytes `T` bits on leaves the remainder
//! unchanged, so carry-less multiplies carry registers over the stream with
//! no table. The stream's first bytes are read with the state added in, so
//! what the folding leaves behind is a shorter stream of the same remainder
//! from a state of zero, and the tables finish it and the last bytes.
//!
//! Calling a `#[target_feature]` function on a CPU without the feature is
//! undefined behavior. [`crate::isa`] discharges that precondition, reporting
//! the rung and the extras this CPU can run from a probe resolved once for the
//! process.
#![allow(unsafe_code)]

/// The polynomial below `x^32` every CRC-32 here divides by.
const POLY: u32 = 0x04C1_1DB7;

/// The polynomial below `x^64` the CRC-64 divides by.
const POLY_64: u64 = 0x42F0_E1EB_A9EA_3693;

/// What a vector body reads: a stream's bit order and its state's width.
#[cfg(target_arch = "x86_64")]
const LOW_32: u8 = 0;
#[cfg(target_arch = "x86_64")]
const HIGH_32: u8 = 1;
#[cfg(target_arch = "x86_64")]
const LOW_64: u8 = 2;

/// `x^e mod P`, a coefficient a bit.
#[cfg(target_arch = "x86_64")]
const fn x_to_the(e: u32) -> u32 {
    let (mut r, mut i) = (1u32, 0);
    while i < e {
        r = if r & 0x8000_0000 != 0 { (r << 1) ^ POLY } else { r << 1 };
        i += 1;
    }
    r
}

/// `x^e mod P`, for the CRC-64's polynomial, a coefficient a bit.
#[cfg(target_arch = "x86_64")]
const fn x_to_the_64(e: u32) -> u64 {
    let (mut r, mut i) = (1u64, 0);
    while i < e {
        r = if r & (1 << 63) != 0 { (r << 1) ^ POLY_64 } else { r << 1 };
        i += 1;
    }
    r
}

/// The constants that fold a register of a low-bit-first stream `bits` bits
/// on, as its qwords multiply them, high then low. A register's low qword `L`
/// stands for `L * x^64`, its bit 0 the highest coefficient, and a constant is
/// held with bit `j` the coefficient of `x^(32 - j)`, so the product of `L` and
/// `C`, read the same way, stands for `L * C * x^32`. Folding asks
/// `L * C * x^32 = L * x^(64 + bits)` and, for the high qword,
/// `H * C * x^32 = H * x^bits`.
#[cfg(target_arch = "x86_64")]
const fn reflected_fold(bits: u32) -> (i64, i64) {
    (((x_to_the(bits - 32).reverse_bits() as u64) << 1) as i64, ((x_to_the(bits + 32).reverse_bits() as u64) << 1) as i64)
}

/// The constants that fold a register of a high-bit-first stream `bits` bits
/// on, as its qwords multiply them, high then low: a register is
/// `H * x^64 + L`, its bits the coefficients, so `H` multiplies
/// `x^(64 + bits)` and `L` multiplies `x^bits`.
#[cfg(target_arch = "x86_64")]
const fn forward_fold(bits: u32) -> (i64, i64) {
    (x_to_the(bits + 64) as i64, x_to_the(bits) as i64)
}

/// The constants that fold a register of a CRC-64 stream `bits` bits on, as its
/// qwords multiply them, high then low. The register reads as
/// [`reflected_fold`]'s does. A constant is held with bit `j` the coefficient of
/// `x^(63 - j)`, so the product of `L` and `C`, read the same way, stands for
/// `L * C * x`. Folding asks `L * C * x = L * x^(64 + bits)` and, for the high
/// qword, `H * C * x = H * x^bits`.
#[cfg(target_arch = "x86_64")]
const fn reflected_fold_64(bits: u32) -> (i64, i64) {
    (x_to_the_64(bits - 1).reverse_bits() as i64, x_to_the_64(bits + 63).reverse_bits() as i64)
}

/// The tables slicing a low-bit-first stream by eight: entry `b` of table
/// `k` is the state from the byte `b` followed by `k` zero bytes.
const REFLECTED_TABLES: [[u32; 256]; 8] = {
    let mut tables = [[0u32; 256]; 8];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 == 1 { POLY.reverse_bits() ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        tables[0][n] = c;
        n += 1;
    }
    let mut k = 1;
    while k < 8 {
        let mut n = 0;
        while n < 256 {
            let prev = tables[k - 1][n];
            tables[k][n] = tables[0][(prev & 0xFF) as usize] ^ (prev >> 8);
            n += 1;
        }
        k += 1;
    }
    tables
};

/// The tables slicing a high-bit-first stream by eight, as
/// [`REFLECTED_TABLES`] does the other order.
const FORWARD_TABLES: [[u32; 256]; 8] = {
    let mut tables = [[0u32; 256]; 8];
    let mut n = 0;
    while n < 256 {
        let mut c = (n as u32) << 24;
        let mut k = 0;
        while k < 8 {
            c = if c & 0x8000_0000 != 0 { (c << 1) ^ POLY } else { c << 1 };
            k += 1;
        }
        tables[0][n] = c;
        n += 1;
    }
    let mut k = 1;
    while k < 8 {
        let mut n = 0;
        while n < 256 {
            let prev = tables[k - 1][n];
            tables[k][n] = (prev << 8) ^ tables[0][(prev >> 24) as usize];
            n += 1;
        }
        k += 1;
    }
    tables
};

/// The tables slicing a CRC-64 stream by eight, as [`REFLECTED_TABLES`] does the
/// CRC-32's.
const TABLES_64: [[u64; 256]; 8] = {
    let mut tables = [[0u64; 256]; 8];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u64;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 == 1 { POLY_64.reverse_bits() ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        tables[0][n] = c;
        n += 1;
    }
    let mut k = 1;
    while k < 8 {
        let mut n = 0;
        while n < 256 {
            let prev = tables[k - 1][n];
            tables[k][n] = tables[0][(prev & 0xFF) as usize] ^ (prev >> 8);
            n += 1;
        }
        k += 1;
    }
    tables
};

/// The state after eight bytes of a CRC-64 stream, `word` holding the first of
/// them lowest.
#[inline]
fn step_64(state: u64, word: u64) -> u64 {
    let t = &TABLES_64;
    let w = word ^ state;
    t[7][(w & 0xFF) as usize]
        ^ t[6][((w >> 8) & 0xFF) as usize]
        ^ t[5][((w >> 16) & 0xFF) as usize]
        ^ t[4][((w >> 24) & 0xFF) as usize]
        ^ t[3][((w >> 32) & 0xFF) as usize]
        ^ t[2][((w >> 40) & 0xFF) as usize]
        ^ t[1][((w >> 48) & 0xFF) as usize]
        ^ t[0][(w >> 56) as usize]
}

/// The state after eight bytes of a low-bit-first stream, `word` holding the
/// first of them lowest.
#[cfg(target_arch = "x86_64")]
#[inline]
fn step_reflected(state: u32, word: u64) -> u32 {
    let t = &REFLECTED_TABLES;
    let w = word ^ u64::from(state);
    t[7][(w & 0xFF) as usize]
        ^ t[6][((w >> 8) & 0xFF) as usize]
        ^ t[5][((w >> 16) & 0xFF) as usize]
        ^ t[4][((w >> 24) & 0xFF) as usize]
        ^ t[3][((w >> 32) & 0xFF) as usize]
        ^ t[2][((w >> 40) & 0xFF) as usize]
        ^ t[1][((w >> 48) & 0xFF) as usize]
        ^ t[0][(w >> 56) as usize]
}

/// The state after eight bytes of a high-bit-first stream, `word` holding the
/// first of them highest.
#[cfg(target_arch = "x86_64")]
#[inline]
fn step_forward(state: u32, word: u64) -> u32 {
    let t = &FORWARD_TABLES;
    let w = word ^ (u64::from(state) << 32);
    t[7][(w >> 56) as usize]
        ^ t[6][((w >> 48) & 0xFF) as usize]
        ^ t[5][((w >> 40) & 0xFF) as usize]
        ^ t[4][((w >> 32) & 0xFF) as usize]
        ^ t[3][((w >> 24) & 0xFF) as usize]
        ^ t[2][((w >> 16) & 0xFF) as usize]
        ^ t[1][((w >> 8) & 0xFF) as usize]
        ^ t[0][(w & 0xFF) as usize]
}

/// The state after `data` from `state`, low bit first, eight bytes a step as
/// two halves of 32 bits, then one. A short stream's steps wait on no step
/// before them, so the fewer instructions of the halves show there. It is
/// always inlined: an entry that called it would make a frame and a call
/// for every short stream.
#[inline(always)]
fn slice_reflected(mut state: u32, data: &[u8]) -> u32 {
    let t = &REFLECTED_TABLES;
    let (words, rest) = data.as_chunks::<8>();
    for word in words {
        let lo = u32::from_le_bytes([word[0], word[1], word[2], word[3]]) ^ state;
        let hi = u32::from_le_bytes([word[4], word[5], word[6], word[7]]);
        state = t[7][(lo & 0xFF) as usize]
            ^ t[6][((lo >> 8) & 0xFF) as usize]
            ^ t[5][((lo >> 16) & 0xFF) as usize]
            ^ t[4][(lo >> 24) as usize]
            ^ t[3][(hi & 0xFF) as usize]
            ^ t[2][((hi >> 8) & 0xFF) as usize]
            ^ t[1][((hi >> 16) & 0xFF) as usize]
            ^ t[0][(hi >> 24) as usize];
    }
    for &b in rest {
        state = t[0][((state ^ u32::from(b)) & 0xFF) as usize] ^ (state >> 8);
    }
    state
}

/// The state after `data` from `state`, high bit first, eight bytes a step as
/// two halves of 32 bits, then one; always inlined, as [`slice_reflected`]
/// is.
#[inline(always)]
fn slice_forward(mut state: u32, data: &[u8]) -> u32 {
    let t = &FORWARD_TABLES;
    let (words, rest) = data.as_chunks::<8>();
    for word in words {
        let hi = u32::from_be_bytes([word[0], word[1], word[2], word[3]]) ^ state;
        let lo = u32::from_be_bytes([word[4], word[5], word[6], word[7]]);
        state = t[7][(hi >> 24) as usize]
            ^ t[6][((hi >> 16) & 0xFF) as usize]
            ^ t[5][((hi >> 8) & 0xFF) as usize]
            ^ t[4][(hi & 0xFF) as usize]
            ^ t[3][(lo >> 24) as usize]
            ^ t[2][((lo >> 16) & 0xFF) as usize]
            ^ t[1][((lo >> 8) & 0xFF) as usize]
            ^ t[0][(lo & 0xFF) as usize];
    }
    for &b in rest {
        state = (state << 8) ^ t[0][((state >> 24) as u8 ^ b) as usize];
    }
    state
}

/// The state after `data` from `state`, as a CRC-64, eight bytes a step, then
/// one; always inlined, as [`slice_reflected`] is.
#[inline(always)]
fn slice_64(mut state: u64, data: &[u8]) -> u64 {
    let (words, rest) = data.as_chunks::<8>();
    for word in words {
        state = step_64(state, u64::from_le_bytes(*word));
    }
    for &b in rest {
        state = TABLES_64[0][((state ^ u64::from(b)) & 0xFF) as usize] ^ (state >> 8);
    }
    state
}

/// The shortest stream a CRC-32 is folded over: by rung, the fold took 0.94
/// to 1.16 of the tables' time at 32 bytes and 0.55 to 0.73 at 64. A CRC-64
/// is folded from [`x86::WIDE_SHORT`], where it took 0.78 to 0.84.
#[cfg(target_arch = "x86_64")]
const FOLD_32_FROM: usize = 64;

/// The CRC-32 of `data` as gzip, ZIP and PNG write it: low bit first, from
/// all ones, the end inverted. One compare of the length with the least
/// length a stream is folded from, a constant, decides: a shorter stream
/// runs straight on into the tables' steps with no call made and no load,
/// and a stream that long asks whether the process folds, one load, and
/// where it does is a jump away.
#[must_use]
#[inline]
pub(crate) fn gzip(data: &[u8]) -> u32 {
    #[cfg(target_arch = "x86_64")]
    if data.len() >= FOLD_32_FROM {
        // The long path is laid out of line, so a short stream falls
        // through the compare with no branch taken.
        core::hint::cold_path();
        if x86::folds() {
            return x86::gzip_folded(data);
        }
    }
    !slice_reflected(!0, data)
}

/// The CRC-32 of `data` as bzip2 writes it: high bit first, from all ones,
/// the end inverted; read as [`gzip`]'s is.
#[must_use]
#[inline]
pub(crate) fn bzip2(data: &[u8]) -> u32 {
    #[cfg(target_arch = "x86_64")]
    if data.len() >= FOLD_32_FROM {
        core::hint::cold_path();
        if x86::folds() {
            return x86::bzip2_folded(data);
        }
    }
    !slice_forward(!0, data)
}

/// The CRC-32 of `data` as Ogg writes a page's: high bit first, from zero,
/// the end as it is; read as [`gzip`]'s is.
#[must_use]
#[inline]
pub(crate) fn ogg(data: &[u8]) -> u32 {
    // A stream under one word has one test before its bytes, and its first
    // four, where it has four, take one step: from zero their state is the
    // four tables' entries for them.
    if data.len() < 8 {
        let t = &FORWARD_TABLES;
        let (mut state, mut rest) = (0u32, data);
        if let Some((four, after)) = rest.split_first_chunk::<4>() {
            let x = u32::from_be_bytes(*four);
            state = t[3][(x >> 24) as usize] ^ t[2][((x >> 16) & 0xFF) as usize] ^ t[1][((x >> 8) & 0xFF) as usize] ^ t[0][(x & 0xFF) as usize];
            rest = after;
        }
        for &b in rest {
            state = (state << 8) ^ t[0][((state >> 24) as u8 ^ b) as usize];
        }
        return state;
    }
    #[cfg(target_arch = "x86_64")]
    if data.len() >= FOLD_32_FROM {
        core::hint::cold_path();
        if x86::folds() {
            return x86::ogg_folded(data);
        }
    }
    slice_forward(0, data)
}

/// The CRC-64 of `data` as xz writes it: low bit first, from all ones, the
/// end inverted; read as [`gzip`]'s is.
#[must_use]
#[inline]
pub(crate) fn xz(data: &[u8]) -> u64 {
    #[cfg(target_arch = "x86_64")]
    if data.len() >= x86::WIDE_SHORT {
        core::hint::cold_path();
        if x86::folds() {
            return x86::xz_folded(data);
        }
    }
    !slice_64(!0, data)
}

/// The registers a process folds a CRC on: none, where the tables read every
/// stream, or registers 16, 32 or 64 bytes wide, which x86-64 alone folds
/// on. One thread's time over a stream follows it, and with that the size
/// from which pieces across the cores read the stream faster.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fold {
    Tables,
    #[cfg(target_arch = "x86_64")]
    Bytes16,
    #[cfg(target_arch = "x86_64")]
    Bytes32,
    #[cfg(target_arch = "x86_64")]
    Bytes64,
}

impl Fold {
    /// Every width this target has, for a test that asks each one's rule.
    #[cfg(all(test, target_arch = "x86_64"))]
    pub(crate) const ALL: [Fold; 4] = [Fold::Tables, Fold::Bytes16, Fold::Bytes32, Fold::Bytes64];
    /// Every width this target has, for a test that asks each one's rule.
    #[cfg(all(test, not(target_arch = "x86_64")))]
    pub(crate) const ALL: [Fold; 1] = [Fold::Tables];
}

/// The registers this process folds a CRC on.
#[must_use]
pub(crate) fn fold() -> Fold {
    #[cfg(target_arch = "x86_64")]
    {
        match x86::registers() {
            x86::WIDE => Fold::Bytes64,
            x86::DOUBLE => Fold::Bytes32,
            x86::SINGLE => Fold::Bytes16,
            _tables => Fold::Tables,
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        Fold::Tables
    }
}

/// The state after `data` from `state`, low bit first: gzip, ZIP and PNG
/// start from all ones and invert the end.
#[cfg(any(test, target_arch = "x86_64"))]
#[must_use]
#[inline]
fn reflected(state: u32, data: &[u8]) -> u32 {
    #[cfg(target_arch = "x86_64")]
    if data.len() >= FOLD_32_FROM
        && let Some(end) = folded::<LOW_32>(u64::from(state), data)
    {
        return end as u32;
    }
    slice_reflected(state, data)
}

/// The state after `data` from `state`, high bit first: bzip2 starts from all
/// ones and inverts the end, and Ogg starts from zero and does not.
#[cfg(any(test, target_arch = "x86_64"))]
#[must_use]
#[inline]
fn forward(state: u32, data: &[u8]) -> u32 {
    #[cfg(target_arch = "x86_64")]
    if data.len() >= FOLD_32_FROM
        && let Some(end) = folded::<HIGH_32>(u64::from(state), data)
    {
        return end as u32;
    }
    slice_forward(state, data)
}

/// The CRC-64 state after `data` from `state`: xz starts from all ones and
/// inverts the end.
#[cfg(any(test, target_arch = "x86_64"))]
#[must_use]
#[inline]
fn reflected_64(state: u64, data: &[u8]) -> u64 {
    #[cfg(target_arch = "x86_64")]
    if data.len() >= x86::WIDE_SHORT
        && let Some(end) = folded::<LOW_64>(state, data)
    {
        return end;
    }
    slice_64(state, data)
}

/// The state after a stream, folded on the widest vectors the rung, the
/// extras and its length allow; `None` where the CPU has none of them, or the
/// stream is shorter than the one register the narrowest body starts from.
#[cfg(target_arch = "x86_64")]
fn folded<const ORDER: u8>(state: u64, data: &[u8]) -> Option<u64> {
    let registers = x86::registers();
    // SAFETY on each arm: `registers` is made once per process from the rung
    // and the extras the CPU's own feature report gives, lowered by any cap,
    // and names a width only where every feature that width's body was
    // compiled for is present; a wider width has the narrower ones' features
    // too, and each arm's own test of the length is the least its body asks.
    if registers == x86::WIDE && data.len() >= x86::WIDE_512 {
        return Some(unsafe { x86::fold_512::<ORDER>(state, data) });
    }
    if registers >= x86::DOUBLE && data.len() >= x86::WIDE_256 {
        return Some(unsafe { x86::fold_256::<ORDER>(state, data) });
    }
    if registers >= x86::SINGLE && data.len() >= x86::WIDE_128 {
        return Some(unsafe { x86::fold_128::<ORDER>(state, data) });
    }
    if registers >= x86::SINGLE && data.len() >= x86::SHORT_FROM {
        return Some(unsafe { x86::fold_short::<ORDER>(state, data) });
    }
    None
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use core::arch::x86_64::{
        __m128i, __m256i, __m512i, _mm_blendv_epi8, _mm_clmulepi64_si128, _mm_cvtsi64_si128, _mm_cvtsi128_si64, _mm_extract_epi64, _mm_loadu_si128, _mm_set_epi64x,
        _mm_set1_epi8, _mm_setr_epi8, _mm_shuffle_epi8, _mm_slli_si128, _mm_xor_si128, _mm256_broadcastsi128_si256, _mm256_castsi256_si128,
        _mm256_clmulepi64_epi128, _mm256_extracti128_si256, _mm256_loadu_si256, _mm256_shuffle_epi8, _mm256_xor_si256, _mm256_zextsi128_si256,
        _mm512_broadcast_i32x4, _mm512_castsi512_si128, _mm512_clmulepi64_epi128, _mm512_extracti32x4_epi32, _mm512_loadu_si512, _mm512_shuffle_epi8,
        _mm512_xor_si512, _mm512_zextsi128_si512,
    };

    use core::sync::atomic::{AtomicU8, Ordering};

    use super::{HIGH_32, LOW_32, forward_fold, reflected_fold, reflected_fold_64, step_64, step_forward, step_reflected};
    use crate::isa::Tier;

    /// The registers this process folds on: none, where the rung has no
    /// carry-less multiply, 16-byte ones, 32-byte ones or 64-byte ones.
    pub(super) const NONE: u8 = 1;
    pub(super) const SINGLE: u8 = 2;
    pub(super) const DOUBLE: u8 = 3;
    pub(super) const WIDE: u8 = 4;

    /// [`registers`]'s answer once it is made; zero before.
    static REGISTERS: AtomicU8 = AtomicU8::new(0);

    /// The registers this process folds on, made from the rung and the extras
    /// at the first stream long enough to fold and kept. Two threads that
    /// both make it make the same answer.
    #[inline]
    pub(super) fn registers() -> u8 {
        let kept = REGISTERS.load(Ordering::Relaxed);
        if kept != 0 {
            return kept;
        }
        let (rung, has) = (crate::isa::tier(), crate::isa::extras());
        let made = if rung >= Tier::V4 && has.vpclmulqdq && has.pclmulqdq {
            WIDE
        } else if rung >= Tier::V3 && has.vpclmulqdq && has.pclmulqdq {
            DOUBLE
        } else if rung >= Tier::V2 && has.pclmulqdq {
            SINGLE
        } else {
            NONE
        };
        REGISTERS.store(made, Ordering::Relaxed);
        made
    }

    /// Whether a stream may be folded: so wherever [`registers`] found a
    /// width, and until it has been made, when the first stream long enough
    /// goes to a folded entry that makes it. An entry calls it only for a
    /// stream long enough to fold, so a rung with no registers reads such a
    /// stream by the tables in line, as the tree's body did.
    #[inline]
    pub(super) fn folds() -> bool {
        REGISTERS.load(Ordering::Relaxed) != NONE
    }

    /// [`super::gzip`] of a stream long enough to fold, in a process that
    /// folds or has not yet asked: folded where it has registers to fold on,
    /// by the tables where it has none. It is out of line and cold so that
    /// its caller makes no frame for the shorter streams and lays their steps
    /// straight after its compares, this a jump away.
    #[cold]
    #[inline(never)]
    pub(super) fn gzip_folded(data: &[u8]) -> u32 {
        !super::reflected(!0, data)
    }

    /// [`super::bzip2`] of a stream long enough to fold, out of line and cold
    /// as [`gzip_folded`] is.
    #[cold]
    #[inline(never)]
    pub(super) fn bzip2_folded(data: &[u8]) -> u32 {
        !super::forward(!0, data)
    }

    /// [`super::ogg`] of a stream long enough to fold, out of line and cold
    /// as [`gzip_folded`] is.
    #[cold]
    #[inline(never)]
    pub(super) fn ogg_folded(data: &[u8]) -> u32 {
        super::forward(0, data)
    }

    /// [`super::xz`] of a stream long enough to fold, out of line and cold as
    /// [`gzip_folded`] is.
    #[cold]
    #[inline(never)]
    pub(super) fn xz_folded(data: &[u8]) -> u64 {
        !super::reflected_64(!0, data)
    }

    /// The least stream the dispatcher gives each body: two steps of its four
    /// registers, under which the next narrower body does as much for less
    /// setup, and for the one-register body two registers, under which its
    /// fold takes longer than the table steps it replaces.
    pub(super) const WIDE_SHORT: usize = 2 * 16;
    /// The least stream the one-register body reads: its first register.
    pub(super) const SHORT_FROM: usize = 16;
    pub(super) const WIDE_128: usize = 2 * 4 * 16;
    pub(super) const WIDE_256: usize = 2 * 4 * 32;
    pub(super) const WIDE_512: usize = 2 * 4 * 64;

    /// The folding constants for `bits` bits of this stream, high then low.
    const fn fold<const ORDER: u8>(bits: u32) -> (i64, i64) {
        match ORDER {
            LOW_32 => reflected_fold(bits),
            HIGH_32 => forward_fold(bits),
            _ => reflected_fold_64(bits),
        }
    }

    /// A register's bytes turned around, so a high-bit-first stream's first
    /// byte holds its highest coefficients.
    #[inline]
    #[target_feature(enable = "ssse3")]
    fn swap() -> __m128i {
        _mm_setr_epi8(15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0)
    }

    /// `state` where it adds into a stream's first register in this bit order:
    /// from there the stream's state is zero.
    #[inline]
    #[target_feature(enable = "sse2")]
    fn state_register<const ORDER: u8>(state: u64) -> __m128i {
        let low = _mm_cvtsi64_si128(state.cast_signed());
        if ORDER == HIGH_32 { _mm_slli_si128::<12>(low) } else { low }
    }

    /// A register's 128-bit lane folded `k`'s bits on.
    #[inline]
    #[target_feature(enable = "pclmulqdq,sse2")]
    fn fold_128_lane(x: __m128i, k: __m128i) -> __m128i {
        _mm_xor_si128(_mm_clmulepi64_si128::<0x00>(x, k), _mm_clmulepi64_si128::<0x11>(x, k))
    }

    /// Sixteen stream bytes as a register in this bit order.
    ///
    /// # Safety
    ///
    /// ssse3 must be present, and sixteen bytes readable at `p`.
    #[inline]
    #[target_feature(enable = "ssse3")]
    unsafe fn load_128<const ORDER: u8>(p: *const u8) -> __m128i {
        // SAFETY: the caller's contract.
        let v = unsafe { _mm_loadu_si128(p.cast()) };
        if ORDER == HIGH_32 { _mm_shuffle_epi8(v, swap()) } else { v }
    }

    /// The shuffles that move a register's bytes: read from place `t`, this
    /// moves the first `t` bytes up to its end, and with every high bit
    /// flipped it moves the rest down to its start.
    const SHIFTS: [u8; 32] = [
        0x80, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8A, 0x8B, 0x8C, 0x8D, 0x8E, 0x8F, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09,
        0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F,
    ];

    /// The state after a stream whose bytes before `at` the register `x` stands
    /// for, from a state of zero. The whole 16-byte registers left fold in. The
    /// `t` bytes left after those end a register that starts with `x`'s bytes
    /// from place `t`, and `x`'s first `t` bytes fold onto it, so one register
    /// stands for the whole stream and its sixteen bytes go through the tables.
    ///
    /// # Safety
    ///
    /// ssse3, sse4.1 and pclmulqdq must be present, and `at` at least sixteen
    /// and within `data`.
    #[target_feature(enable = "ssse3,sse4.1,pclmulqdq")]
    unsafe fn finish<const ORDER: u8>(mut x: __m128i, data: &[u8], mut at: usize) -> u64 {
        let (high, low) = const { fold::<ORDER>(128) };
        let k = _mm_set_epi64x(high, low);
        while at + 16 <= data.len() {
            // SAFETY: at + 16 is within data, and the features are the
            // caller's contract.
            let next = unsafe { load_128::<ORDER>(data.as_ptr().add(at)) };
            x = _mm_xor_si128(fold_128_lane(x, k), next);
            at += 16;
        }
        let t = data.len() - at;
        if t > 0 {
            let bytes = if ORDER == HIGH_32 { _mm_shuffle_epi8(x, swap()) } else { x };
            // SAFETY: t is under sixteen, so sixteen bytes of SHIFTS are
            // readable from it; at is at least sixteen, so the stream's last
            // sixteen bytes are data's.
            let (up, last) = unsafe { (_mm_loadu_si128(SHIFTS.as_ptr().add(t).cast()), _mm_loadu_si128(data.as_ptr().add(data.len() - 16).cast())) };
            let down = _mm_xor_si128(up, _mm_set1_epi8(i8::MIN));
            let head = _mm_shuffle_epi8(bytes, up);
            let next = _mm_blendv_epi8(last, _mm_shuffle_epi8(bytes, down), up);
            x = if ORDER == HIGH_32 {
                _mm_xor_si128(fold_128_lane(_mm_shuffle_epi8(head, swap()), k), _mm_shuffle_epi8(next, swap()))
            } else {
                _mm_xor_si128(fold_128_lane(head, k), next)
            };
        }
        tables::<ORDER>(_mm_cvtsi128_si64(x).cast_unsigned(), _mm_extract_epi64::<1>(x).cast_unsigned())
    }

    /// The state from zero after the sixteen stream bytes a register's two
    /// qwords hold. The table reads are out of line because inside a body
    /// compiled for wider registers the vectorizer makes gathers of them,
    /// which take longer than the reads.
    #[inline(never)]
    fn tables<const ORDER: u8>(low: u64, high: u64) -> u64 {
        match ORDER {
            LOW_32 => u64::from(step_reflected(step_reflected(0, low), high)),
            HIGH_32 => u64::from(step_forward(step_forward(0, high), low)),
            _ => step_64(step_64(0, low), high),
        }
    }

    /// The stream folded one 16-byte register at a time.
    ///
    /// # Safety
    ///
    /// ssse3, sse4.1 and pclmulqdq must be present, and `data` hold at least
    /// sixteen bytes.
    #[target_feature(enable = "ssse3,sse4.1,pclmulqdq")]
    pub(super) unsafe fn fold_short<const ORDER: u8>(state: u64, data: &[u8]) -> u64 {
        debug_assert!(data.len() >= 16);
        // SAFETY: data holds at least sixteen bytes.
        let head = _mm_xor_si128(unsafe { load_128::<ORDER>(data.as_ptr()) }, state_register::<ORDER>(state));
        // SAFETY: the features are this body's own, and sixteen is within data.
        unsafe { finish::<ORDER>(head, data, 16) }
    }

    /// The stream folded four 16-byte registers at a time, then one.
    ///
    /// # Safety
    ///
    /// ssse3, sse4.1 and pclmulqdq must be present, and `data` hold at least
    /// [`WIDE_128`] bytes.
    #[target_feature(enable = "ssse3,sse4.1,pclmulqdq")]
    pub(super) unsafe fn fold_128<const ORDER: u8>(state: u64, data: &[u8]) -> u64 {
        const WIDTH: usize = 16;
        const STEP: usize = 4 * WIDTH;
        debug_assert!(data.len() >= WIDE_128);
        let (high, low) = const { fold::<ORDER>(8 * STEP as u32) };
        let k_step = _mm_set_epi64x(high, low);
        let (high, low) = const { fold::<ORDER>(8 * WIDTH as u32) };
        let k_width = _mm_set_epi64x(high, low);
        let p = data.as_ptr();
        // SAFETY: data holds at least two steps.
        let mut r = unsafe {
            [
                _mm_xor_si128(load_128::<ORDER>(p), state_register::<ORDER>(state)),
                load_128::<ORDER>(p.add(WIDTH)),
                load_128::<ORDER>(p.add(2 * WIDTH)),
                load_128::<ORDER>(p.add(3 * WIDTH)),
            ]
        };
        let mut at = STEP;
        while at + STEP <= data.len() {
            for (i, x) in r.iter_mut().enumerate() {
                // SAFETY: at + STEP is within data, and i < 4.
                let next = unsafe { load_128::<ORDER>(p.add(at + i * WIDTH)) };
                *x = _mm_xor_si128(fold_128_lane(*x, k_step), next);
            }
            at += STEP;
        }
        let mut x = r[0];
        for next in &r[1..] {
            x = _mm_xor_si128(fold_128_lane(x, k_width), *next);
        }
        // SAFETY: the features are this body's own.
        unsafe { finish::<ORDER>(x, data, at) }
    }

    /// A register's lanes folded `k`'s bits on.
    #[inline]
    #[target_feature(enable = "avx2,vpclmulqdq")]
    fn fold_256_lanes(x: __m256i, k: __m256i) -> __m256i {
        _mm256_xor_si256(_mm256_clmulepi64_epi128::<0x00>(x, k), _mm256_clmulepi64_epi128::<0x11>(x, k))
    }

    /// Thirty-two stream bytes as a register in this bit order.
    ///
    /// # Safety
    ///
    /// avx2 must be present, and thirty-two bytes readable at `p`.
    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn load_256<const ORDER: u8>(p: *const u8) -> __m256i {
        // SAFETY: the caller's contract.
        let v = unsafe { _mm256_loadu_si256(p.cast()) };
        if ORDER == HIGH_32 { _mm256_shuffle_epi8(v, _mm256_broadcastsi128_si256(swap())) } else { v }
    }

    /// The stream folded four 32-byte registers at a time, then one, then the
    /// register's lanes into one and [`finish`].
    ///
    /// # Safety
    ///
    /// avx2, vpclmulqdq and pclmulqdq must be present, and `data` hold at
    /// least [`WIDE_256`] bytes.
    #[target_feature(enable = "avx2,vpclmulqdq,pclmulqdq")]
    pub(super) unsafe fn fold_256<const ORDER: u8>(state: u64, data: &[u8]) -> u64 {
        const WIDTH: usize = 32;
        const STEP: usize = 4 * WIDTH;
        debug_assert!(data.len() >= WIDE_256);
        let (high, low) = const { fold::<ORDER>(8 * STEP as u32) };
        let k_step = _mm256_broadcastsi128_si256(_mm_set_epi64x(high, low));
        let (high, low) = const { fold::<ORDER>(8 * WIDTH as u32) };
        let k_width = _mm256_broadcastsi128_si256(_mm_set_epi64x(high, low));
        let (high, low) = const { fold::<ORDER>(128) };
        let k_lane = _mm_set_epi64x(high, low);
        let p = data.as_ptr();
        // SAFETY: data holds at least two steps.
        let mut r = unsafe {
            [
                _mm256_xor_si256(load_256::<ORDER>(p), _mm256_zextsi128_si256(state_register::<ORDER>(state))),
                load_256::<ORDER>(p.add(WIDTH)),
                load_256::<ORDER>(p.add(2 * WIDTH)),
                load_256::<ORDER>(p.add(3 * WIDTH)),
            ]
        };
        let mut at = STEP;
        while at + STEP <= data.len() {
            for (i, x) in r.iter_mut().enumerate() {
                // SAFETY: at + STEP is within data, and i < 4.
                let next = unsafe { load_256::<ORDER>(p.add(at + i * WIDTH)) };
                *x = _mm256_xor_si256(fold_256_lanes(*x, k_step), next);
            }
            at += STEP;
        }
        let mut x = r[0];
        for next in &r[1..] {
            x = _mm256_xor_si256(fold_256_lanes(x, k_width), *next);
        }
        while at + WIDTH <= data.len() {
            // SAFETY: at + WIDTH is within data.
            let next = unsafe { load_256::<ORDER>(p.add(at)) };
            x = _mm256_xor_si256(fold_256_lanes(x, k_width), next);
            at += WIDTH;
        }
        let lane = _mm_xor_si128(fold_128_lane(_mm256_castsi256_si128(x), k_lane), _mm256_extracti128_si256::<1>(x));
        // SAFETY: avx2 implies ssse3, and pclmulqdq is this body's own.
        unsafe { finish::<ORDER>(lane, data, at) }
    }

    /// A register's lanes folded `k`'s bits on.
    #[inline]
    #[target_feature(enable = "avx512f,vpclmulqdq")]
    fn fold_512_lanes(x: __m512i, k: __m512i) -> __m512i {
        _mm512_xor_si512(_mm512_clmulepi64_epi128::<0x00>(x, k), _mm512_clmulepi64_epi128::<0x11>(x, k))
    }

    /// Sixty-four stream bytes as a register in this bit order.
    ///
    /// # Safety
    ///
    /// avx512f and avx512bw must be present, and sixty-four bytes readable at
    /// `p`.
    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    unsafe fn load_512<const ORDER: u8>(p: *const u8) -> __m512i {
        // SAFETY: the caller's contract.
        let v = unsafe { _mm512_loadu_si512(p.cast()) };
        if ORDER == HIGH_32 { _mm512_shuffle_epi8(v, _mm512_broadcast_i32x4(swap())) } else { v }
    }

    /// The stream folded four 64-byte registers at a time, then one, then the
    /// register's lanes into one and [`finish`].
    ///
    /// # Safety
    ///
    /// avx512f, avx512bw, vpclmulqdq and pclmulqdq must be present, and `data`
    /// hold at least [`WIDE_512`] bytes.
    #[target_feature(enable = "avx512f,avx512bw,vpclmulqdq,pclmulqdq")]
    pub(super) unsafe fn fold_512<const ORDER: u8>(state: u64, data: &[u8]) -> u64 {
        const WIDTH: usize = 64;
        const STEP: usize = 4 * WIDTH;
        debug_assert!(data.len() >= WIDE_512);
        let (high, low) = const { fold::<ORDER>(8 * STEP as u32) };
        let k_step = _mm512_broadcast_i32x4(_mm_set_epi64x(high, low));
        let (high, low) = const { fold::<ORDER>(8 * WIDTH as u32) };
        let k_width = _mm512_broadcast_i32x4(_mm_set_epi64x(high, low));
        let (high, low) = const { fold::<ORDER>(128) };
        let k_lane = _mm_set_epi64x(high, low);
        let p = data.as_ptr();
        // SAFETY: data holds at least two steps.
        let mut r = unsafe {
            [
                _mm512_xor_si512(load_512::<ORDER>(p), _mm512_zextsi128_si512(state_register::<ORDER>(state))),
                load_512::<ORDER>(p.add(WIDTH)),
                load_512::<ORDER>(p.add(2 * WIDTH)),
                load_512::<ORDER>(p.add(3 * WIDTH)),
            ]
        };
        let mut at = STEP;
        while at + STEP <= data.len() {
            for (i, x) in r.iter_mut().enumerate() {
                // SAFETY: at + STEP is within data, and i < 4.
                let next = unsafe { load_512::<ORDER>(p.add(at + i * WIDTH)) };
                *x = _mm512_xor_si512(fold_512_lanes(*x, k_step), next);
            }
            at += STEP;
        }
        let mut x = r[0];
        for next in &r[1..] {
            x = _mm512_xor_si512(fold_512_lanes(x, k_width), *next);
        }
        while at + WIDTH <= data.len() {
            // SAFETY: at + WIDTH is within data.
            let next = unsafe { load_512::<ORDER>(p.add(at)) };
            x = _mm512_xor_si512(fold_512_lanes(x, k_width), next);
            at += WIDTH;
        }
        let mut lane = _mm512_castsi512_si128(x);
        for next in [_mm512_extracti32x4_epi32::<1>(x), _mm512_extracti32x4_epi32::<2>(x), _mm512_extracti32x4_epi32::<3>(x)] {
            lane = _mm_xor_si128(fold_128_lane(lane, k_lane), next);
        }
        // SAFETY: avx512bw implies ssse3, and pclmulqdq is this body's own.
        unsafe { finish::<ORDER>(lane, data, at) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seeded stream `tools/crc_oracle.py` reads, its first `n` bytes.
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

    /// Python's zlib's CRC-32 of the stream's first bytes, of the same bytes
    /// under bzip2's and Ogg's reading, and liblzma's CRC-64 of them, by
    /// `python -u -I -X utf8 tools/crc_oracle.py`.
    const ORACLE: [(usize, u32, u32, u32, u64); 36] = [
        (0, 0x00000000, 0x00000000, 0x00000000, 0x0000000000000000),
        (1, 0x1C630B12, 0x4F040DA9, 0xFEF34DE2, 0xC1CDD09C2899B324),
        (2, 0x661532B1, 0x4014A2F2, 0xBF5C3970, 0xB193A1A293553234),
        (3, 0x12DE9612, 0xF0D7F2AF, 0xB84C7050, 0x374F1C9B5EBB546E),
        (4, 0x51C3B4DC, 0xF8787929, 0xC0835BAD, 0x30107A35E2658C6C),
        (5, 0xA9E20797, 0x30A9EF38, 0x8846AB5B, 0xFEA2C8D51E4D6B92),
        (7, 0xC9DC8C91, 0x3F28934C, 0x41D3A5F5, 0x34C6DA0EE1BB9501),
        (8, 0x7C1A594B, 0xB764318E, 0x219F7528, 0x0A2228228D0E15D0),
        (9, 0xA214015B, 0x7EB7C34D, 0x0B9F532A, 0xD3A5072C688F1A49),
        (15, 0x7ACF13B4, 0x26206F2F, 0xC1E0A4C4, 0x756A85A03E0343A3),
        (16, 0x751F06FF, 0x6BAA3F1E, 0xC178E229, 0x73042E08A0AFE116),
        (17, 0x4B7EA131, 0x209235D0, 0x9D1DC243, 0x4A162A2CA5BBC8F4),
        (31, 0xF95FD254, 0x8413C348, 0x892653DE, 0x9909CC9768022705),
        (32, 0xEEF8548E, 0x3888839E, 0x8D22D306, 0x35D0EF0717B11158),
        (33, 0xFD836B5E, 0x7FF2E873, 0xCEAED62D, 0x4A50FEEDAA0CD604),
        (63, 0xBDECCC8F, 0xF63319CF, 0xD1684CD8, 0xA49BB55743796F26),
        (64, 0xE6D1DABD, 0xCEFF543B, 0xA239E595, 0xB2D346990F60CED5),
        (65, 0xF0E628EE, 0x04EC80B9, 0xEA033301, 0xB7ABDD8838CEF333),
        (127, 0x748275A1, 0x21D5916C, 0x78876762, 0x97F9FB8F22C37663),
        (128, 0xEB75DE3A, 0xC580CC05, 0x7CDFD946, 0x572356464A846FD2),
        (129, 0xB7594395, 0xDE534340, 0xAF463D7A, 0x503A36F806FF1EAF),
        (255, 0x1FA9000B, 0x4BA5DE53, 0x7ECD7F7C, 0xFC57C337FD50A39A),
        (256, 0xD71D119E, 0x6362A3A0, 0x79C3CA10, 0x89288991BEA5707A),
        (257, 0x54062048, 0x7ABAD078, 0x09BF2D95, 0xE258A936F9036EC1),
        (511, 0x649E1F1D, 0xFA53995D, 0x0357B145, 0xD27A9F3FB289C77D),
        (512, 0xB0BB6C4D, 0x741B5B54, 0x6AB50E19, 0x15A27C29A811FE10),
        (513, 0xB9D90515, 0x24C022D3, 0x4BFD54E2, 0x20E70B3C4EF9939D),
        (1023, 0x9CA98DD1, 0x1B8E85B0, 0xBDA02E46, 0x2E2D44C7436FFF2F),
        (1024, 0xCA290177, 0x42AEADE8, 0x365B001F, 0xA03B05F0FDFB7F3D),
        (1025, 0x861691A5, 0x4F931E0B, 0xF879C27B, 0xDCBC6A26B0D983EA),
        (4095, 0x74286760, 0x5A9BCABE, 0xE030899D, 0xA1CCFC7315AE4521),
        (4096, 0xE4758D1C, 0x0F20C5D5, 0x8720FD36, 0xF9EAAE40DDA9963F),
        (4097, 0xDA8BA72D, 0xD52B9E46, 0x2BE0305B, 0xF82050BDC5CE9FF2),
        (65535, 0xEAE465BC, 0x2EA6CD7E, 0xCD08A1D7, 0x12BCA02160BDF0DB),
        (65536, 0x258A5CB5, 0x0DBC73F9, 0xDACD9A12, 0x7363F82D21F15FA5),
        (1048577, 0x8C6EA743, 0x49429996, 0x5D93BCF5, 0x495E674D31B41616),
    ];

    #[test]
    fn every_length_agrees_with_zlib_and_liblzma_through_the_dispatched_form() {
        let bytes = stream(ORACLE[ORACLE.len() - 1].0);
        for &(n, gzip, bzip2, ogg, xz) in &ORACLE {
            let part = &bytes[..n];
            assert_eq!(!reflected(!0, part), gzip, "gzip's CRC of {n} bytes");
            assert_eq!(!forward(!0, part), bzip2, "bzip2's CRC of {n} bytes");
            assert_eq!(forward(0, part), ogg, "Ogg's CRC of {n} bytes");
            assert_eq!(!reflected_64(!0, part), xz, "xz's CRC of {n} bytes");
            assert_eq!(!slice_reflected(!0, part), gzip, "gzip's CRC of {n} bytes by slicing");
            assert_eq!(!slice_forward(!0, part), bzip2, "bzip2's CRC of {n} bytes by slicing");
            assert_eq!(slice_forward(0, part), ogg, "Ogg's CRC of {n} bytes by slicing");
            assert_eq!(!slice_64(!0, part), xz, "xz's CRC of {n} bytes by slicing");
            assert_eq!(super::gzip(part), gzip, "gzip's CRC of {n} bytes, finished");
            assert_eq!(super::bzip2(part), bzip2, "bzip2's CRC of {n} bytes, finished");
            assert_eq!(super::ogg(part), ogg, "Ogg's CRC of {n} bytes, finished");
            assert_eq!(super::xz(part), xz, "xz's CRC of {n} bytes, finished");
        }
    }

    /// A finished CRC is the state its format starts from and ends with, at
    /// every length about the lengths a stream is folded from and at every
    /// offset to 16: from all ones and inverted for gzip, bzip2 and xz, from
    /// zero and as it is for Ogg.
    #[test]
    fn a_finished_crc_is_its_state_as_its_format_starts_and_ends_it() {
        let bytes = stream(400);
        for offset in 0..16 {
            for n in 0..=300 {
                let part = &bytes[offset..offset + n];
                assert_eq!(gzip(part), !slice_reflected(!0, part), "gzip, {n} bytes at {offset}");
                assert_eq!(bzip2(part), !slice_forward(!0, part), "bzip2, {n} bytes at {offset}");
                assert_eq!(ogg(part), slice_forward(0, part), "Ogg, {n} bytes at {offset}");
                assert_eq!(xz(part), !slice_64(!0, part), "xz, {n} bytes at {offset}");
            }
        }
    }

    /// The slicing forms give what a byte at a step gives, from several
    /// states, at every length to 40 and every offset to 8, so a stream of
    /// every tail ends in the steps of eight and of one; and Ogg's entry,
    /// which reads a stream under one word by a step of four and steps of
    /// one, gives what a byte at a step gives from zero.
    #[test]
    fn the_slicing_forms_give_what_a_byte_at_a_step_gives() {
        let bytes = stream(64);
        for offset in 0..8 {
            for n in 0..=40 {
                let part = &bytes[offset..offset + n];
                for state in [0u32, !0, 0x1234_5678] {
                    let low = part.iter().fold(state, |s, &b| REFLECTED_TABLES[0][((s ^ u32::from(b)) & 0xFF) as usize] ^ (s >> 8));
                    assert_eq!(slice_reflected(state, part), low, "low bit first, {n} bytes at {offset} from {state:#X}");
                    let high = part.iter().fold(state, |s, &b| (s << 8) ^ FORWARD_TABLES[0][((s >> 24) as u8 ^ b) as usize]);
                    assert_eq!(slice_forward(state, part), high, "high bit first, {n} bytes at {offset} from {state:#X}");
                }
                let from_zero = part.iter().fold(0u32, |s, &b| (s << 8) ^ FORWARD_TABLES[0][((s >> 24) as u8 ^ b) as usize]);
                assert_eq!(ogg(part), from_zero, "Ogg's entry, {n} bytes at {offset}");
                for state in [0u64, !0, 0x0123_4567_89AB_CDEF] {
                    let wide = part.iter().fold(state, |s, &b| TABLES_64[0][((s ^ u64::from(b)) & 0xFF) as usize] ^ (s >> 8));
                    assert_eq!(slice_64(state, part), wide, "CRC-64, {n} bytes at {offset} from {state:#X}");
                }
            }
        }
    }

    #[test]
    fn the_published_check_values_hold() {
        assert_eq!(!reflected(!0, b"123456789"), 0xCBF4_3926);
        assert_eq!(!forward(!0, b"123456789"), 0xFC89_1918);
        assert_eq!(forward(0, b"123456789"), 0x89A1_897F);
        assert_eq!(!reflected_64(!0, b"123456789"), 0x995D_C9BB_DF19_39FA);
    }

    /// The constants Intel's paper on fast CRC computation by carry-less
    /// multiply lists for this polynomial, low bit first, folding by 512 and
    /// 128 bits.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_folding_constants_are_the_published_ones() {
        assert_eq!(reflected_fold(512), (0x1_C6E4_1596, 0x1_5444_2BD4));
        assert_eq!(reflected_fold(128), (0x0_CCAA_009E, 0x1_7519_97D0));
    }

    /// The registers a process folds on are ones its rung has: none under
    /// x86-64-v2 whatever the extras, since the 16-byte bodies read with SSSE3
    /// and SSE4.1 and that level is the first with both; none without
    /// carry-less multiply; the 16-byte ones wherever x86-64-v2 has it; 32-byte
    /// ones only from x86-64-v3 and 64-byte ones only from x86-64-v4, each with
    /// the vector carry-less multiply. Where there are none, no length a
    /// stream has reaches a fold. Under a cap this reads the capped rung.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_registers_folded_on_are_ones_the_rung_has() {
        use crate::isa::Tier;
        let (rung, has) = (crate::isa::tier(), crate::isa::extras());
        let registers = x86::registers();
        assert!([x86::NONE, x86::SINGLE, x86::DOUBLE, x86::WIDE].contains(&registers), "{registers} names no width");
        if rung < Tier::V2 || !has.pclmulqdq {
            assert_eq!(registers, x86::NONE, "{rung:?} with {has:?} folds");
        } else {
            assert!(registers >= x86::SINGLE, "{rung:?} with {has:?} reads by the tables");
        }
        if registers >= x86::DOUBLE {
            assert!(rung >= Tier::V3 && has.vpclmulqdq, "{rung:?} with {has:?} folds on 32-byte registers");
        }
        if registers == x86::WIDE {
            assert!(rung >= Tier::V4, "{rung:?} folds on 64-byte registers");
        }
        let stream = stream(FOLD_32_FROM);
        assert_eq!(folded::<LOW_32>(0, &stream).is_some(), registers != x86::NONE, "a stream is folded where there is a width and nowhere else");
        assert_eq!(x86::folds(), registers != x86::NONE, "the entries send a stream to the fold where there is a width and nowhere else");
    }

    /// A stream shorter than one register is not folded on any rung: the entry
    /// that hands a stream to the one-register body tests its length itself.
    /// From one register up it folds to the slicing form's state wherever the
    /// process has registers.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn a_stream_under_one_register_is_not_folded() {
        let bytes = stream(64);
        let ones = u64::from(u32::MAX);
        for n in 0..x86::SHORT_FROM {
            let part = &bytes[..n];
            assert_eq!(folded::<LOW_32>(ones, part), None, "low bit first, {n} bytes");
            assert_eq!(folded::<HIGH_32>(ones, part), None, "high bit first, {n} bytes");
            assert_eq!(folded::<LOW_64>(!0, part), None, "CRC-64, {n} bytes");
        }
        if x86::registers() != x86::NONE {
            for n in x86::SHORT_FROM..=64 {
                let part = &bytes[..n];
                assert_eq!(folded::<LOW_32>(ones, part), Some(u64::from(slice_reflected(!0, part))), "low bit first, {n} bytes");
                assert_eq!(folded::<HIGH_32>(ones, part), Some(u64::from(slice_forward(!0, part))), "high bit first, {n} bytes");
                assert_eq!(folded::<LOW_64>(!0, part), Some(slice_64(!0, part)), "CRC-64, {n} bytes");
            }
        }
    }

    /// A body's name, the least length it takes, and the body.
    #[cfg(target_arch = "x86_64")]
    type Named = (&'static str, usize, unsafe fn(u64, &[u8]) -> u64);

    /// Every body of one stream's kind on this host.
    #[cfg(target_arch = "x86_64")]
    fn bodies<const ORDER: u8>() -> Vec<Named> {
        let mut out: Vec<Named> = Vec::new();
        if std::is_x86_feature_detected!("ssse3") && std::is_x86_feature_detected!("sse4.1") && std::is_x86_feature_detected!("pclmulqdq") {
            out.push(("short", 16, x86::fold_short::<ORDER>));
            out.push(("128", x86::WIDE_128, x86::fold_128::<ORDER>));
        }
        let both = std::is_x86_feature_detected!("vpclmulqdq") && std::is_x86_feature_detected!("pclmulqdq");
        if std::is_x86_feature_detected!("avx2") && both {
            out.push(("256", x86::WIDE_256, x86::fold_256::<ORDER>));
        }
        if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") && both {
            out.push(("512", x86::WIDE_512, x86::fold_512::<ORDER>));
        }
        out
    }

    /// Every body gives the slicing form's state, for all three kinds of
    /// stream, from several states, at every length to a few steps of the widest
    /// registers and at every offset to 64 bytes in.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn every_rung_gives_the_slicing_forms_state() {
        let (low, high, wide) = (bodies::<LOW_32>(), bodies::<HIGH_32>(), bodies::<LOW_64>());
        let bytes = stream(4096);
        for offset in [0usize, 1, 3, 7, 8, 15, 16, 31, 32, 63, 64] {
            for n in (0..1100).chain([1500, 2600, 3000, 3500, 4000]) {
                let Some(part) = bytes.get(offset..offset + n) else { continue };
                for state in [0u32, !0, 0x1234_5678] {
                    let want = slice_reflected(state, part);
                    assert_eq!(reflected(state, part), want, "dispatched, low bit first, {n} bytes at {offset}");
                    for &(name, least, body) in &low {
                        if n >= least {
                            // SAFETY: the body's features were detected on
                            // this host, and the length is at least its least.
                            assert_eq!(unsafe { body(u64::from(state), part) }, u64::from(want), "{name}, low bit first, {n} bytes at {offset}");
                        }
                    }
                    let want = slice_forward(state, part);
                    assert_eq!(forward(state, part), want, "dispatched, high bit first, {n} bytes at {offset}");
                    for &(name, least, body) in &high {
                        if n >= least {
                            // SAFETY: as above.
                            assert_eq!(unsafe { body(u64::from(state), part) }, u64::from(want), "{name}, high bit first, {n} bytes at {offset}");
                        }
                    }
                }
                for state in [0u64, !0, 0x0123_4567_89AB_CDEF] {
                    let want = slice_64(state, part);
                    assert_eq!(reflected_64(state, part), want, "dispatched CRC-64, {n} bytes at {offset}");
                    for &(name, least, body) in &wide {
                        if n >= least {
                            // SAFETY: as above.
                            assert_eq!(unsafe { body(state, part) }, want, "{name}, CRC-64, {n} bytes at {offset}");
                        }
                    }
                }
            }
        }
    }

    /// A stream read in two pieces gives what it gives whole, the state carried
    /// from one to the other.
    #[test]
    fn a_stream_read_in_pieces_gives_its_whole_state() {
        let bytes = stream(3000);
        for cut in [0usize, 1, 16, 63, 64, 512, 1024, 2999, 3000] {
            let (a, b) = bytes.split_at(cut);
            assert_eq!(reflected(reflected(!0, a), b), reflected(!0, &bytes), "low bit first, cut at {cut}");
            assert_eq!(forward(forward(!0, a), b), forward(!0, &bytes), "high bit first, cut at {cut}");
            assert_eq!(reflected_64(reflected_64(!0, a), b), reflected_64(!0, &bytes), "CRC-64, cut at {cut}");
        }
    }

    /// One round of where a CRC of each length spends its time over the file
    /// `TREX_CRC_FIXTURE` names, for a runner that calls it once a round and
    /// reads the box's load around each call: gzip's CRC-32, bzip2's, Ogg's
    /// and xz's CRC-64 over stretches of the file from four bytes to a megabyte
    /// and over the whole of it, eight megabytes of them an arm or the whole
    /// once, the stretches of 4 KB and under taken from the file's first 64 KB
    /// at every alignment, in an order the round `TREX_ROUND` names rotates.
    /// Each CRC is called by its address, as a caller that does not hold its
    /// body reaches it, so the round times the function and no copy of it
    /// the compiler put into the round. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_CRC_FIXTURE and TREX_ROUND"]
    fn where_a_crc_of_each_length_spends_its_time() {
        /// A CRC's function by its width.
        #[derive(Clone, Copy)]
        enum Crc {
            Bits32(fn(&[u8]) -> u32),
            Bits64(fn(&[u8]) -> u64),
        }
        const LENGTHS: [usize; 13] = [4, 8, 16, 31, 32, 64, 128, 256, 1024, 2048, 4096, 65_536, 1 << 20];
        const AN_ARM: usize = 8 << 20;
        const NEAR: usize = 64 << 10;
        let path = std::env::var("TREX_CRC_FIXTURE").expect("TREX_CRC_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let all = std::fs::read(&path).expect("the fixture reads");
        assert!(!all.is_empty(), "the fixture holds bytes");
        let crcs: [(&str, Crc); 4] = [
            ("gzip crc32", Crc::Bits32(crate::inflate::crc32)),
            ("bzip2 crc32", Crc::Bits32(crate::bzip2::crc32)),
            ("ogg crc32", Crc::Bits32(crate::ogg::crc32)),
            ("xz crc64", Crc::Bits64(crate::xz::crc64)),
        ];
        let mut arms: Vec<(String, Crc, usize)> = Vec::new();
        for &(name, crc) in &crcs {
            for &len in LENGTHS.iter().filter(|&&len| len < all.len()) {
                arms.push((format!("{name} {len}"), crc, len));
            }
            arms.push((format!("{name} whole"), crc, all.len()));
        }
        for k in 0..arms.len() {
            let (label, crc, len) = &arms[(round + k) % arms.len()];
            let within = if *len <= 4096 { NEAR.min(all.len()) } else { all.len() };
            let places = within - len + 1;
            let times = (AN_ARM / len).max(1);
            let clock = std::time::Instant::now();
            let (mut at, mut seen) = (0usize, 0u64);
            match *crc {
                Crc::Bits32(crc) => {
                    let crc = std::hint::black_box(crc);
                    for _ in 0..times {
                        seen ^= u64::from(crc(&all[at..at + len]));
                        at = (at + len + 3) % places;
                    }
                }
                Crc::Bits64(crc) => {
                    let crc = std::hint::black_box(crc);
                    for _ in 0..times {
                        seen ^= crc(&all[at..at + len]);
                        at = (at + len + 3) % places;
                    }
                }
            }
            std::hint::black_box(seen);
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// The tree's own CRC bodies, as its source had them before the kernel
    /// took their callers, each reading the tables it is handed: gzip's,
    /// bzip2's and xz's eight bytes a step, Ogg's a byte at a step.
    macro_rules! tree_bodies {
        ($gzip:ident, $bzip2:ident, $ogg:ident, $xz:ident, $reflected:expr, $forward:expr, $wide:expr) => {
            fn $gzip(data: &[u8]) -> u32 {
                let mut crc = 0xFFFF_FFFFu32;
                let (words, rest) = data.as_chunks::<8>();
                for word in words {
                    let lo = u32::from_le_bytes([word[0], word[1], word[2], word[3]]) ^ crc;
                    let hi = u32::from_le_bytes([word[4], word[5], word[6], word[7]]);
                    crc = $reflected[7][(lo & 0xFF) as usize]
                        ^ $reflected[6][((lo >> 8) & 0xFF) as usize]
                        ^ $reflected[5][((lo >> 16) & 0xFF) as usize]
                        ^ $reflected[4][(lo >> 24) as usize]
                        ^ $reflected[3][(hi & 0xFF) as usize]
                        ^ $reflected[2][((hi >> 8) & 0xFF) as usize]
                        ^ $reflected[1][((hi >> 16) & 0xFF) as usize]
                        ^ $reflected[0][(hi >> 24) as usize];
                }
                for &b in rest {
                    crc = $reflected[0][((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
                }
                !crc
            }

            fn $bzip2(data: &[u8]) -> u32 {
                let mut crc = u32::MAX;
                let (words, rest) = data.as_chunks::<8>();
                for word in words {
                    let hi = u32::from_be_bytes([word[0], word[1], word[2], word[3]]) ^ crc;
                    let lo = u32::from_be_bytes([word[4], word[5], word[6], word[7]]);
                    crc = $forward[7][(hi >> 24) as usize]
                        ^ $forward[6][((hi >> 16) & 0xFF) as usize]
                        ^ $forward[5][((hi >> 8) & 0xFF) as usize]
                        ^ $forward[4][(hi & 0xFF) as usize]
                        ^ $forward[3][(lo >> 24) as usize]
                        ^ $forward[2][((lo >> 16) & 0xFF) as usize]
                        ^ $forward[1][((lo >> 8) & 0xFF) as usize]
                        ^ $forward[0][(lo & 0xFF) as usize];
                }
                for &b in rest {
                    crc = (crc << 8) ^ $forward[0][((crc >> 24) as u8 ^ b) as usize];
                }
                !crc
            }

            fn $ogg(data: &[u8]) -> u32 {
                data.iter().fold(0u32, |crc, &b| (crc << 8) ^ $forward[0][usize::from((crc >> 24) as u8 ^ b)])
            }

            fn $xz(data: &[u8]) -> u64 {
                let mut crc = u64::MAX;
                let (words, rest) = data.as_chunks::<8>();
                for word in words {
                    let x = u64::from_le_bytes(*word) ^ crc;
                    crc = $wide[7][(x & 0xFF) as usize]
                        ^ $wide[6][((x >> 8) & 0xFF) as usize]
                        ^ $wide[5][((x >> 16) & 0xFF) as usize]
                        ^ $wide[4][((x >> 24) & 0xFF) as usize]
                        ^ $wide[3][((x >> 32) & 0xFF) as usize]
                        ^ $wide[2][((x >> 40) & 0xFF) as usize]
                        ^ $wide[1][((x >> 48) & 0xFF) as usize]
                        ^ $wide[0][(x >> 56) as usize];
                }
                for &b in rest {
                    crc = $wide[0][((crc ^ u64::from(b)) & 0xFF) as usize] ^ (crc >> 8);
                }
                !crc
            }
        };
    }

    tree_bodies!(tree_gzip, tree_bzip2, tree_ogg, tree_xz, REFLECTED_TABLES, FORWARD_TABLES, TABLES_64);

    /// Tables beside a byte that tells this copy from the constants it was
    /// made from. Equal constants are merged into one, and two bodies reading
    /// one table are one function to the linker, which folds them; with the
    /// byte the copy is content of its own, at an address of its own.
    struct Apart<T> {
        tables: T,
        _apart: u8,
    }

    /// The tables again, which the second copy of the tree's bodies reads, so
    /// that copy stays a function of its own at another address: the pair
    /// times what one body read at another address differs by.
    static REFLECTED_AGAIN: Apart<[[u32; 256]; 8]> = Apart { tables: REFLECTED_TABLES, _apart: 1 };
    static FORWARD_AGAIN: Apart<[[u32; 256]; 8]> = Apart { tables: FORWARD_TABLES, _apart: 2 };
    static TABLES_64_AGAIN: Apart<[[u64; 256]; 8]> = Apart { tables: TABLES_64, _apart: 3 };

    tree_bodies!(again_gzip, again_bzip2, again_ogg, again_xz, REFLECTED_AGAIN.tables, FORWARD_AGAIN.tables, TABLES_64_AGAIN.tables);

    /// One round of where a short CRC spends its time in the entry callers
    /// reach, beside the tree's own body and a second copy of that body at
    /// another address, for a runner that calls it once a round under each
    /// cap: gzip's, bzip2's and Ogg's CRC-32 and xz's CRC-64 over stretches
    /// of 4 to 256 bytes of the file `TREX_CRC_FIXTURE` names, taken from its
    /// first 64 KB at every alignment, eight megabytes of stretches an arm,
    /// each form called by its address, in an order the round `TREX_ROUND`
    /// names rotates. The entry's time over the body's is what the entry
    /// costs; the copy's over the body's is what an identical body read at
    /// another address differs by in the same rounds. Each arm prints its
    /// milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_CRC_FIXTURE and TREX_ROUND"]
    fn where_a_short_crc_spends_its_time_beside_the_trees_body() {
        /// A CRC's function by its width.
        #[derive(Clone, Copy)]
        enum Crc {
            Bits32(fn(&[u8]) -> u32),
            Bits64(fn(&[u8]) -> u64),
        }
        const LENGTHS: [usize; 12] = [4, 8, 12, 16, 24, 31, 32, 48, 63, 64, 128, 256];
        const AN_ARM: usize = 8 << 20;
        const NEAR: usize = 64 << 10;
        let path = std::env::var("TREX_CRC_FIXTURE").expect("TREX_CRC_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let all = std::fs::read(&path).expect("the fixture reads");
        assert!(all.len() >= NEAR, "the fixture holds 64 KB");
        let kinds: [(&str, [(&str, Crc); 3]); 4] = [
            ("gzip", [("entry", Crc::Bits32(crate::inflate::crc32)), ("tree", Crc::Bits32(tree_gzip)), ("again", Crc::Bits32(again_gzip))]),
            ("bzip2", [("entry", Crc::Bits32(crate::bzip2::crc32)), ("tree", Crc::Bits32(tree_bzip2)), ("again", Crc::Bits32(again_bzip2))]),
            ("ogg", [("entry", Crc::Bits32(crate::ogg::crc32)), ("tree", Crc::Bits32(tree_ogg)), ("again", Crc::Bits32(again_ogg))]),
            ("xz", [("entry", Crc::Bits64(crate::xz::crc64)), ("tree", Crc::Bits64(tree_xz)), ("again", Crc::Bits64(again_xz))]),
        ];
        let mut arms: Vec<(String, Crc, usize)> = Vec::new();
        for (name, forms) in &kinds {
            for &len in &LENGTHS {
                let values: Vec<u64> = forms
                    .iter()
                    .map(|&(_, crc)| match crc {
                        Crc::Bits32(f) => u64::from(f(&all[..len])),
                        Crc::Bits64(f) => f(&all[..len]),
                    })
                    .collect();
                assert!(values.iter().all(|&v| v == values[0]), "{name} at {len} bytes: the three forms give {values:?}");
                for &(form, crc) in forms {
                    arms.push((format!("{name} {len} {form}"), crc, len));
                }
            }
        }
        for k in 0..arms.len() {
            let (label, crc, len) = &arms[(round + k) % arms.len()];
            let places = NEAR - len + 1;
            let times = AN_ARM / len;
            let clock = std::time::Instant::now();
            let (mut at, mut seen) = (0usize, 0u64);
            match *crc {
                Crc::Bits32(crc) => {
                    let crc = std::hint::black_box(crc);
                    for _ in 0..times {
                        seen ^= u64::from(crc(&all[at..at + len]));
                        at = (at + len + 3) % places;
                    }
                }
                Crc::Bits64(crc) => {
                    let crc = std::hint::black_box(crc);
                    for _ in 0..times {
                        seen ^= crc(&all[at..at + len]);
                        at = (at + len + 3) % places;
                    }
                }
            }
            std::hint::black_box(seen);
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// One round of where a CRC read in pieces across the cores spends its
    /// time, for a runner that calls it once a round under each cap of the
    /// rung: gzip's CRC-32 and xz's CRC-64 of the first bytes of the file
    /// `TREX_CRC_FIXTURE` names, from 256 KB to the whole of it, on one thread
    /// and in pieces of each length from 32 KB to a megabyte that make two or
    /// more, each arm reading sixteen megabytes or the whole once, in an
    /// order the round `TREX_ROUND` names rotates. Every arm is followed by a
    /// copy of itself, whose time over the arm's is what two reads of the
    /// same bytes differ by in a round. Each arm prints the milliseconds one
    /// read took.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_CRC_FIXTURE and TREX_ROUND"]
    fn where_a_crc_in_pieces_spends_its_time() {
        type OnOneThread = fn(&[u8]) -> u64;
        type InPieces = fn(&[u8], usize) -> u64;
        const KB: usize = 1024;
        const LENGTHS: [usize; 6] = [256 * KB, 512 * KB, 1024 * KB, 2048 * KB, 4096 * KB, 8192 * KB];
        const PIECES: [usize; 6] = [32 * KB, 64 * KB, 128 * KB, 256 * KB, 512 * KB, 1024 * KB];
        const AN_ARM: usize = 16 * 1024 * KB;
        let path = std::env::var("TREX_CRC_FIXTURE").expect("TREX_CRC_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let all = std::fs::read(&path).expect("the fixture reads");
        let crcs: [(&str, OnOneThread, InPieces); 2] = [
            ("crc32", |data| u64::from(crate::inflate::crc32(data)), |data, piece| u64::from(crate::inflate::crc32_in_pieces(data, piece))),
            ("crc64", crate::xz::crc64, crate::xz::crc64_in_pieces),
        ];
        let mut lengths: Vec<(String, usize)> = LENGTHS.iter().filter(|&&len| len < all.len()).map(|&len| (format!("{} KB", len / KB), len)).collect();
        lengths.push(("the whole".to_string(), all.len()));
        // An arm: its label, the CRC on one thread and in pieces, the bytes it
        // reads, and its pieces' length, or none where it reads on one thread.
        let mut arms: Vec<(String, OnOneThread, InPieces, usize, Option<usize>)> = Vec::new();
        for &(crc, whole, pieces) in &crcs {
            for (name, len) in &lengths {
                let split = PIECES.iter().filter(|&&piece| 2 * piece <= *len).map(|&piece| (format!("in {} KB", piece / KB), Some(piece)));
                for (how, piece) in [("on one thread".to_string(), None)].into_iter().chain(split) {
                    for copy in ["", " copy"] {
                        arms.push((format!("{crc} {name} {how}{copy}"), whole, pieces, *len, piece));
                    }
                }
            }
        }
        for k in 0..arms.len() {
            let (label, whole, pieces, len, piece) = &arms[(round + k) % arms.len()];
            let data = &all[..*len];
            let reads = (AN_ARM / len).max(1);
            let clock = std::time::Instant::now();
            let mut seen = 0u64;
            for _ in 0..reads {
                seen ^= match piece {
                    Some(piece) => pieces(data, *piece),
                    None => whole(data),
                };
            }
            std::hint::black_box(seen);
            println!("arm\t{label}\t{:.6}", clock.elapsed().as_secs_f64() * 1e3 / reads as f64);
        }
    }
}
