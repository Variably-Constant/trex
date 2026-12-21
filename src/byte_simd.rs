//! Hand-rolled SIMD byte search: a memchr-style substring find with
//! runtime CPU-feature dispatch (x86-64-v4 / v3 / v1 / scalar) and a bit-
//! identical contract - every path returns the same leftmost match
//! position as the scalar baseline. This is the speed layer under the
//! content guard, which searches a window for a literal.
//!
//! The SIMD paths probe the first needle byte 64 (AVX-512 at x86-64-v4),
//! 32 (AVX2 at v3) or 16 (SSE2 at v1) positions at a time, then verify the
//! full needle at each candidate.
//! Calling a `#[target_feature]` function on a CPU lacking the feature
//! is undefined behavior; [`crate::isa::tier`] discharges that
//! precondition, reporting the rungs this CPU can run from a probe
//! resolved once for the process. These searches run per guard literal
//! per position, so the answer is read from there rather than re-tested
//! at each call.
//!
//! The tests below probe the features directly instead. A test that
//! verifies a path is the wrong place to depend on the cache that
//! selects it, and `crate::isa` carries its own test that the two match.

#![allow(unsafe_code)]

use crate::byte_nfa::ByteClass;

#[cfg(target_arch = "aarch64")]
mod neon;

/// The bytes one step of a NEON body reads, a register's sixteen. A shorter
/// input runs none of a body's steps, only its scalar tail, so its dispatcher
/// reads it with the scalar form in place, where it inlines, and makes no call
/// into the body.
#[cfg(target_arch = "aarch64")]
const NEON_STEP: usize = 16;

/// The leftmost position at which `needle` occurs in `haystack`, or
/// `None`. An empty needle matches at position 0.
#[must_use]
pub fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > haystack.len() {
        return None;
    }
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: `crate::isa::tier` reports the rungs this CPU
        // can run, resolved once for the process, and a rung implies every
        // rung below it - so reaching an arm is the guarantee that the
        // features its body was compiled for are present. A search runs per
        // guard literal per position, which is why the probe is read from
        // there rather than re-tested here.
        match crate::isa::tier() {
            crate::isa::Tier::V4 => return unsafe { find_avx512(haystack, needle) },
            crate::isa::Tier::V3 => return unsafe { find_avx2(haystack, needle) },
            crate::isa::Tier::V2 | crate::isa::Tier::V1 => return unsafe { find_sse2(haystack, needle) },
            crate::isa::Tier::Neon | crate::isa::Tier::Scalar => {}
        }
    }
    find_scalar(haystack, needle)
}

/// Whether `needle` occurs anywhere in `haystack`.
#[must_use]
pub fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    find(haystack, needle).is_some()
}

/// How common each byte is, 0 for the rarest and 255 for the commonest, each of
/// a code, a log and a prose sample of about ten megabytes counting the same.
const BYTE_RANK: [u8; 256] = [
      0,   1,   2,   3,   4,   5,   6,   7,   8,   9, 240,  10,  11, 226,  12,  13,
     14,  15,  16,  17,  18,  19,  20,  21,  22,  23,  24,  25,  26,  27,  28,  29,
    255, 190, 207, 164, 154, 155, 189, 177, 215, 216, 161, 165, 229, 225, 243, 235,
    233, 241, 234, 223, 227, 219, 224, 213, 214, 212, 230, 209, 174, 220, 188, 206,
    198, 192, 176, 180, 167, 208, 196, 204, 170, 205, 158, 163, 172, 168, 203, 201,
    179, 159, 202, 191, 217, 162, 166, 184, 157, 160, 197, 186, 175, 185, 153, 210,
    187, 252, 228, 242, 244, 254, 236, 231, 246, 250, 193, 221, 248, 237, 247, 251,
    239, 181, 245, 249, 253, 238, 218, 232, 211, 222, 178, 195, 183, 194, 151,  30,
    200, 146, 143, 118, 139, 111,  88, 106,  83, 102,  90, 109, 122, 107, 108, 116,
     91,  82,  95, 128, 173, 115,  92, 101, 156, 182,  93,  89, 171, 169,  76, 110,
     74,  96,  85, 126,  84,  97, 149,  99, 121, 142,  80,  78,  86, 112, 113, 120,
    138, 124, 104,  94, 100, 130,  87, 117, 137, 129, 131, 114, 136, 133, 125, 134,
     31,  32, 123, 152,  79, 135,  33,  34,  35,  36,  37,  38,  39,  40, 150, 147,
    148, 140,  41,  42,  43,  44,  45,  98,  77,  81,  46,  47,  48,  49,  50,  51,
     52,  53, 199, 145, 127, 144, 141, 119, 132, 105,  54,  72,  73,  55,  56, 103,
     75,  57,  58,  59,  60,  61,  62,  63,  64,  65,  66,  67,  68,  69,  70,  71,
];

/// About what share of ordinary text `byte` makes up, read from `BYTE_RANK`, in
/// which eight ranks down halves a byte's share in the samples' commoner bytes.
/// All the shares sum to about one. A search weighing what to look for needs the
/// shares only in proportion.
#[must_use]
pub fn byte_share(byte: u8) -> f64 {
    2f64.powf((f64::from(BYTE_RANK[usize::from(byte)]) - 255.0) / 8.0) / 12.0
}

/// A needle made ready for many searches: it probes the two of its bytes rarest
/// in ordinary text, so a window turns away everything but the positions where
/// both occur, where [`find`], which runs per position and sets nothing up, probes
/// the first byte and the last whatever they are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finder {
    needle: Vec<u8>,
    /// The offset in the needle of the rarer of the two bytes it probes, or the
    /// earlier where they tie.
    low: usize,
    /// The offset of the other, at or after `low`.
    high: usize,
}

impl Finder {
    /// `needle` made ready. An empty one is found at the start of any haystack.
    #[must_use]
    pub fn new(needle: &[u8]) -> Finder {
        let rank = |at: &usize| BYTE_RANK[usize::from(needle[*at])];
        let rarest = (0..needle.len()).min_by_key(rank).unwrap_or(0);
        let next = (0..needle.len()).filter(|&at| at != rarest).min_by_key(rank).unwrap_or(rarest);
        Finder { needle: needle.to_vec(), low: rarest.min(next), high: rarest.max(next) }
    }

    /// The bytes this finds.
    #[must_use]
    pub fn needle(&self) -> &[u8] {
        &self.needle
    }

    /// The leftmost position at which the needle occurs in `haystack`, or `None`.
    #[must_use]
    pub fn find(&self, haystack: &[u8]) -> Option<usize> {
        if self.needle.is_empty() {
            return Some(0);
        }
        if self.needle.len() > haystack.len() {
            return None;
        }
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY on each arm: as in `find`, reaching an arm is the guarantee
            // that the features its body was compiled for are present.
            match crate::isa::tier() {
                crate::isa::Tier::V4 => return unsafe { self.find_avx512(haystack) },
                crate::isa::Tier::V3 => return unsafe { self.find_avx2(haystack) },
                crate::isa::Tier::V2 | crate::isa::Tier::V1 => return unsafe { self.find_sse2(haystack) },
                crate::isa::Tier::Neon | crate::isa::Tier::Scalar => {}
            }
        }
        find_scalar(haystack, &self.needle)
    }

    /// The bytes from `at` on, a position past the probes, walked one position
    /// at a time, for the windows too near the end to load. Only the bodies on
    /// registers call it, so it is compiled where they are.
    #[cfg(target_arch = "x86_64")]
    fn find_from(&self, haystack: &[u8], at: usize) -> Option<usize> {
        let n = self.needle.len();
        (at..=haystack.len() - n).find(|&pos| &haystack[pos..pos + n] == self.needle.as_slice())
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn find_avx2(&self, haystack: &[u8]) -> Option<usize> {
        use core::arch::x86_64::{
            _mm256_and_si256, _mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_set1_epi8,
        };
        let (n, low, high) = (self.needle.len(), self.low, self.high);
        let last = haystack.len() - n;
        let rare = _mm256_set1_epi8(self.needle[low] as i8);
        let other = _mm256_set1_epi8(self.needle[high] as i8);
        let mut i = 0;
        while i + high + 32 <= haystack.len() {
            // SAFETY: both loads read 32 bytes at or before `i + high`, which the
            // loop guard bounds, `low` being at most `high`.
            let (one, two) = unsafe {
                (
                    _mm256_loadu_si256(haystack.as_ptr().add(i + low).cast()),
                    _mm256_loadu_si256(haystack.as_ptr().add(i + high).cast()),
                )
            };
            let both = _mm256_and_si256(_mm256_cmpeq_epi8(one, rare), _mm256_cmpeq_epi8(two, other));
            let mut mask = _mm256_movemask_epi8(both) as u32;
            while mask != 0 {
                let pos = i + mask.trailing_zeros() as usize;
                if pos <= last && &haystack[pos..pos + n] == self.needle.as_slice() {
                    return Some(pos);
                }
                mask &= mask - 1;
            }
            i += 32;
        }
        if i > last {
            return None;
        }
        // The positions left, read as one window ending at the haystack's end,
        // which goes back over positions the loop read and leaves those out.
        let Some(window) = haystack.len().checked_sub(high + 32) else {
            return self.find_from(haystack, i);
        };
        // SAFETY: both loads read 32 bytes at or before `window + high`, which
        // ends at the haystack's end.
        let (one, two) = unsafe {
            (
                _mm256_loadu_si256(haystack.as_ptr().add(window + low).cast()),
                _mm256_loadu_si256(haystack.as_ptr().add(window + high).cast()),
            )
        };
        let both = _mm256_and_si256(_mm256_cmpeq_epi8(one, rare), _mm256_cmpeq_epi8(two, other));
        // The loop ending with a position left puts `i` within 31 of `window`.
        let mut mask = (_mm256_movemask_epi8(both) as u32) & (u32::MAX << (i - window));
        while mask != 0 {
            let pos = window + mask.trailing_zeros() as usize;
            if pos <= last && &haystack[pos..pos + n] == self.needle.as_slice() {
                return Some(pos);
            }
            mask &= mask - 1;
        }
        None
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "sse2")]
    unsafe fn find_sse2(&self, haystack: &[u8]) -> Option<usize> {
        use core::arch::x86_64::{_mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_set1_epi8};
        let (n, low, high) = (self.needle.len(), self.low, self.high);
        let last = haystack.len() - n;
        let rare = _mm_set1_epi8(self.needle[low] as i8);
        let other = _mm_set1_epi8(self.needle[high] as i8);
        let mut i = 0;
        while i + high + 16 <= haystack.len() {
            // SAFETY: both loads read 16 bytes at or before `i + high`, which the
            // loop guard bounds, `low` being at most `high`.
            let (one, two) = unsafe {
                (
                    _mm_loadu_si128(haystack.as_ptr().add(i + low).cast()),
                    _mm_loadu_si128(haystack.as_ptr().add(i + high).cast()),
                )
            };
            let mut mask = _mm_movemask_epi8(_mm_and_si128(_mm_cmpeq_epi8(one, rare), _mm_cmpeq_epi8(two, other))) as u32;
            while mask != 0 {
                let pos = i + mask.trailing_zeros() as usize;
                if pos <= last && &haystack[pos..pos + n] == self.needle.as_slice() {
                    return Some(pos);
                }
                mask &= mask - 1;
            }
            i += 16;
        }
        if i > last {
            return None;
        }
        // The positions left, read as one window ending at the haystack's end,
        // which goes back over positions the loop read and leaves those out.
        let Some(window) = haystack.len().checked_sub(high + 16) else {
            return self.find_from(haystack, i);
        };
        // SAFETY: both loads read 16 bytes at or before `window + high`, which
        // ends at the haystack's end.
        let (one, two) = unsafe {
            (
                _mm_loadu_si128(haystack.as_ptr().add(window + low).cast()),
                _mm_loadu_si128(haystack.as_ptr().add(window + high).cast()),
            )
        };
        // The loop ending with a position left puts `i` within 15 of `window`.
        let mut mask = (_mm_movemask_epi8(_mm_and_si128(_mm_cmpeq_epi8(one, rare), _mm_cmpeq_epi8(two, other))) as u32) & (u32::MAX << (i - window));
        while mask != 0 {
            let pos = window + mask.trailing_zeros() as usize;
            if pos <= last && &haystack[pos..pos + n] == self.needle.as_slice() {
                return Some(pos);
            }
            mask &= mask - 1;
        }
        None
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx512f,avx512bw")]
    unsafe fn find_avx512(&self, haystack: &[u8]) -> Option<usize> {
        use core::arch::x86_64::{
            _mm512_cmpeq_epi8_mask, _mm512_loadu_si512, _mm512_mask_cmpeq_epi8_mask, _mm512_maskz_loadu_epi8, _mm512_set1_epi8,
        };
        let (n, low, high) = (self.needle.len(), self.low, self.high);
        let last = haystack.len() - n;
        let rare = _mm512_set1_epi8(self.needle[low] as i8);
        let other = _mm512_set1_epi8(self.needle[high] as i8);
        let mut i = 0;
        while i + high + 64 <= haystack.len() {
            // SAFETY: both loads read 64 bytes at or before `i + high`, which the
            // loop guard bounds, `low` being at most `high`.
            let (one, two) = unsafe {
                (
                    _mm512_loadu_si512(haystack.as_ptr().add(i + low).cast()),
                    _mm512_loadu_si512(haystack.as_ptr().add(i + high).cast()),
                )
            };
            let mut mask: u64 = _mm512_cmpeq_epi8_mask(one, rare) & _mm512_cmpeq_epi8_mask(two, other);
            while mask != 0 {
                let pos = i + mask.trailing_zeros() as usize;
                if pos <= last && &haystack[pos..pos + n] == self.needle.as_slice() {
                    return Some(pos);
                }
                mask &= mask - 1;
            }
            i += 64;
        }
        if i > last {
            return None;
        }
        // The positions left, at most 64 of them, read with loads that touch
        // only the bytes of those positions, so none reads past the haystack's
        // end.
        let places = last + 1 - i;
        let wanted = if places >= 64 { u64::MAX } else { (1u64 << places) - 1 };
        // SAFETY: a masked load reads only the bytes its mask selects, and
        // each of those is within the needle's length of a position at or
        // before `last`.
        let (one, two) = unsafe {
            (
                _mm512_maskz_loadu_epi8(wanted, haystack.as_ptr().add(i + low).cast()),
                _mm512_maskz_loadu_epi8(wanted, haystack.as_ptr().add(i + high).cast()),
            )
        };
        let mut mask: u64 = _mm512_mask_cmpeq_epi8_mask(wanted, one, rare) & _mm512_mask_cmpeq_epi8_mask(wanted, two, other);
        while mask != 0 {
            let pos = i + mask.trailing_zeros() as usize;
            if &haystack[pos..pos + n] == self.needle.as_slice() {
                return Some(pos);
            }
            mask &= mask - 1;
        }
        None
    }
}

/// The most bytes in a row a [`Prints`] reads from a position.
pub const PRINT_WIDTH: usize = 3;
/// The most groups a [`Prints`] keeps separate.
pub const PRINT_GROUPS: usize = 8;

/// Classes of bytes to find in a row, up to [`PRINT_GROUPS`] sets of them at once,
/// each kept separate from the others: a position fits where its bytes fit the
/// classes of one group, not where each byte fits a class of some group.
///
/// A byte is looked up twice in each vector, by its low four bits and by its high
/// four, in two tables of a byte each whose bits are the groups. A group's class
/// is kept as the bytes whose low bits occur in it and whose high bits do, which
/// represents a range of digits or a letter of either case exactly and a wider
/// class with some bytes beside it, so a position found fits or nearly does
/// and is for a search to check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prints {
    /// How many bytes in a row are read from a position.
    width: usize,
    /// The groups a byte at each offset can be in, by its low four bits.
    low: [[u8; 16]; PRINT_WIDTH],
    /// The groups a byte at each offset can be in, by its high four bits.
    high: [[u8; 16]; PRINT_WIDTH],
}

impl Prints {
    /// `groups` made ready: each is the classes of the bytes running from a
    /// position, past which a group fits whatever follows. Past [`PRINT_GROUPS`]
    /// groups and past [`PRINT_WIDTH`] classes a group's are left out, which a
    /// caller with more has to join first.
    #[must_use]
    pub fn new(groups: &[Vec<ByteClass>]) -> Prints {
        let width = groups.iter().map(Vec::len).max().map_or(1, |most| most.clamp(1, PRINT_WIDTH));
        let mut low = [[0u8; 16]; PRINT_WIDTH];
        let mut high = [[0u8; 16]; PRINT_WIDTH];
        for (group, classes) in groups.iter().take(PRINT_GROUPS).enumerate() {
            let bit = 1u8 << group;
            for offset in 0..width {
                let class = classes.get(offset).copied().unwrap_or(ByteClass::any());
                for byte in (0..=255u8).filter(|&byte| class.has(byte)) {
                    low[offset][usize::from(byte & 15)] |= bit;
                    high[offset][usize::from(byte >> 4)] |= bit;
                }
            }
        }
        Prints { width, low, high }
    }

    /// These prints as the device reads them: a row of 256 bytes for each of
    /// [`PRINT_WIDTH`] offsets, whose bits are the groups a byte there can be in,
    /// an offset past `Self::width` letting every group through.
    #[must_use]
    pub fn table(&self) -> [u8; 256 * PRINT_WIDTH] {
        let mut table = [u8::MAX; 256 * PRINT_WIDTH];
        for offset in 0..self.width {
            for byte in 0..=255u8 {
                table[offset * 256 + usize::from(byte)] = self.low[offset][usize::from(byte & 15)] & self.high[offset][usize::from(byte >> 4)];
            }
        }
        table
    }

    /// The first position in `haystack` at or after `at` that fits a group. Near
    /// the end a position fits on the bytes there are.
    #[must_use]
    pub fn find(&self, haystack: &[u8], at: usize) -> Option<usize> {
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY on each arm: as in `find`, reaching an arm is the guarantee
            // that the features its body was compiled for are present.
            match (crate::isa::tier(), self.width) {
                (crate::isa::Tier::V4, 1) => return unsafe { self.find_avx512::<1>(haystack, at) },
                (crate::isa::Tier::V4, 2) => return unsafe { self.find_avx512::<2>(haystack, at) },
                (crate::isa::Tier::V4, _) => return unsafe { self.find_avx512::<3>(haystack, at) },
                (crate::isa::Tier::V3, 1) => return unsafe { self.find_avx2::<1>(haystack, at) },
                (crate::isa::Tier::V3, 2) => return unsafe { self.find_avx2::<2>(haystack, at) },
                (crate::isa::Tier::V3, _) => return unsafe { self.find_avx2::<3>(haystack, at) },
                (crate::isa::Tier::V2, 1) => return unsafe { self.find_ssse3::<1>(haystack, at) },
                (crate::isa::Tier::V2, 2) => return unsafe { self.find_ssse3::<2>(haystack, at) },
                (crate::isa::Tier::V2, _) => return unsafe { self.find_ssse3::<3>(haystack, at) },
                (crate::isa::Tier::V1 | crate::isa::Tier::Neon | crate::isa::Tier::Scalar, _) => {}
            }
        }
        self.find_each(haystack, at)
    }

    /// [`Self::find`] one position at a time, for the windows too near the end
    /// to load and for a CPU with no byte shuffle.
    fn find_each(&self, haystack: &[u8], at: usize) -> Option<usize> {
        (at..haystack.len()).find(|&place| {
            let mut groups = u8::MAX;
            for (offset, &byte) in haystack[place..].iter().take(self.width).enumerate() {
                groups &= self.low[offset][usize::from(byte & 15)] & self.high[offset][usize::from(byte >> 4)];
            }
            groups != 0
        })
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx512f,avx512bw")]
    unsafe fn find_avx512<const WIDTH: usize>(&self, haystack: &[u8], at: usize) -> Option<usize> {
        use core::arch::x86_64::{
            _mm_loadu_si128, _mm512_and_si512, _mm512_broadcast_i32x4, _mm512_loadu_si512, _mm512_set1_epi8, _mm512_setzero_si512,
            _mm512_shuffle_epi8, _mm512_srli_epi16, _mm512_test_epi8_mask,
        };
        let nibble = _mm512_set1_epi8(0x0F);
        let mut low = [_mm512_setzero_si512(); WIDTH];
        let mut high = [_mm512_setzero_si512(); WIDTH];
        for offset in 0..WIDTH {
            // SAFETY: each table is 16 bytes, which is what the load reads.
            unsafe {
                low[offset] = _mm512_broadcast_i32x4(_mm_loadu_si128(self.low[offset].as_ptr().cast()));
                high[offset] = _mm512_broadcast_i32x4(_mm_loadu_si128(self.high[offset].as_ptr().cast()));
            }
        }
        let mut i = at;
        while i + WIDTH + 63 <= haystack.len() {
            let mut groups = _mm512_set1_epi8(-1);
            for offset in 0..WIDTH {
                // SAFETY: the load reads 64 bytes from `i + offset`, which is at
                // most `i + WIDTH - 1`, and the loop guard bounds that.
                let bytes = unsafe { _mm512_loadu_si512(haystack.as_ptr().add(i + offset).cast()) };
                let by_low = _mm512_shuffle_epi8(low[offset], _mm512_and_si512(bytes, nibble));
                let by_high = _mm512_shuffle_epi8(high[offset], _mm512_and_si512(_mm512_srli_epi16::<4>(bytes), nibble));
                groups = _mm512_and_si512(groups, _mm512_and_si512(by_low, by_high));
            }
            let fits: u64 = _mm512_test_epi8_mask(groups, groups);
            if fits != 0 {
                return Some(i + fits.trailing_zeros() as usize);
            }
            i += 64;
        }
        self.find_each(haystack, i)
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn find_avx2<const WIDTH: usize>(&self, haystack: &[u8], at: usize) -> Option<usize> {
        use core::arch::x86_64::{
            _mm_loadu_si128, _mm256_and_si256, _mm256_broadcastsi128_si256, _mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8,
            _mm256_set1_epi8, _mm256_setzero_si256, _mm256_shuffle_epi8, _mm256_srli_epi16,
        };
        let nibble = _mm256_set1_epi8(0x0F);
        let mut low = [_mm256_setzero_si256(); WIDTH];
        let mut high = [_mm256_setzero_si256(); WIDTH];
        for offset in 0..WIDTH {
            // SAFETY: each table is 16 bytes, which is what the load reads.
            unsafe {
                low[offset] = _mm256_broadcastsi128_si256(_mm_loadu_si128(self.low[offset].as_ptr().cast()));
                high[offset] = _mm256_broadcastsi128_si256(_mm_loadu_si128(self.high[offset].as_ptr().cast()));
            }
        }
        let mut i = at;
        while i + WIDTH + 31 <= haystack.len() {
            let mut groups = _mm256_set1_epi8(-1);
            for offset in 0..WIDTH {
                // SAFETY: the load reads 32 bytes from `i + offset`, which is at
                // most `i + WIDTH - 1`, and the loop guard bounds that.
                let bytes = unsafe { _mm256_loadu_si256(haystack.as_ptr().add(i + offset).cast()) };
                let by_low = _mm256_shuffle_epi8(low[offset], _mm256_and_si256(bytes, nibble));
                let by_high = _mm256_shuffle_epi8(high[offset], _mm256_and_si256(_mm256_srli_epi16::<4>(bytes), nibble));
                groups = _mm256_and_si256(groups, _mm256_and_si256(by_low, by_high));
            }
            let none = _mm256_movemask_epi8(_mm256_cmpeq_epi8(groups, _mm256_setzero_si256())) as u32;
            if none != u32::MAX {
                return Some(i + (!none).trailing_zeros() as usize);
            }
            i += 32;
        }
        self.find_each(haystack, i)
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "ssse3")]
    unsafe fn find_ssse3<const WIDTH: usize>(&self, haystack: &[u8], at: usize) -> Option<usize> {
        use core::arch::x86_64::{
            _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_set1_epi8, _mm_setzero_si128, _mm_shuffle_epi8, _mm_srli_epi16,
        };
        let nibble = _mm_set1_epi8(0x0F);
        let mut low = [_mm_setzero_si128(); WIDTH];
        let mut high = [_mm_setzero_si128(); WIDTH];
        for offset in 0..WIDTH {
            // SAFETY: each table is 16 bytes, which is what the load reads.
            unsafe {
                low[offset] = _mm_loadu_si128(self.low[offset].as_ptr().cast());
                high[offset] = _mm_loadu_si128(self.high[offset].as_ptr().cast());
            }
        }
        let mut i = at;
        while i + WIDTH + 15 <= haystack.len() {
            let mut groups = _mm_set1_epi8(-1);
            for offset in 0..WIDTH {
                // SAFETY: the load reads 16 bytes from `i + offset`, which is at
                // most `i + WIDTH - 1`, and the loop guard bounds that.
                let bytes = unsafe { _mm_loadu_si128(haystack.as_ptr().add(i + offset).cast()) };
                let by_low = _mm_shuffle_epi8(low[offset], _mm_and_si128(bytes, nibble));
                let by_high = _mm_shuffle_epi8(high[offset], _mm_and_si128(_mm_srli_epi16::<4>(bytes), nibble));
                groups = _mm_and_si128(groups, _mm_and_si128(by_low, by_high));
            }
            let none = _mm_movemask_epi8(_mm_cmpeq_epi8(groups, _mm_setzero_si128())) as u32;
            if none != 0xFFFF {
                return Some(i + (!none).trailing_zeros() as usize);
            }
            i += 16;
        }
        self.find_each(haystack, i)
    }
}

/// Every position at which `needle` occurs in `haystack`, ascending,
/// overlapping occurrences included, searched in one pass or across the cores
/// by which of the two is faster at this size.
///
/// The literal routes walk all of them, which is [`find`] resumed a byte past
/// each hit. An empty needle reports nothing rather than every position: a
/// route asking where a literal is has no use for that answer, and building it
/// would be one entry per byte.
#[must_use]
pub fn find_all(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    if haystack.len() < FIND_ALL_PARALLEL_THRESHOLD {
        crate::trace::rung("find all", "one pass, under the split's size", haystack.len());
        return find_all_one_pass(haystack, needle);
    }
    crate::trace::rung("find all", "split across the cores", haystack.len());
    find_all_across(haystack, needle)
}

/// The size at or above which [`find_all`] splits the search across the cores.
///
/// `benches/find_all_crossover` times the two forms over seven sizes and two
/// needles, on 24 cores:
///
/// | bytes | `let` | `zzzqqq` |
/// |---|---|---|
/// | 128 K | 0.60x | 0.10x |
/// | 512 K | 1.85x | 0.39x |
/// | 2 M | 4.69x | 1.32x |
/// | 7.34 M | 7.31x | 3.34x |
///
/// Two needles because the per-byte cost of the search runs over an order of
/// magnitude between them: `let` opens a quarter of the statements, so nearly
/// every vector hit is verified, and `zzzqqq` occurs nowhere, so the scan runs
/// at its own rate. The split form has a floor of about twenty microseconds
/// whatever the size, which is what the small rows are reading; the rare needle
/// is the one that has to clear it, and two megabytes is the smallest size
/// measured where both do.
///
/// Re-measure with that bench when the per-byte cost of [`find`] moves.
const FIND_ALL_PARALLEL_THRESHOLD: usize = 2 * 1024 * 1024;

/// How much of the haystack [`occurrences`] searches at a time.
///
/// Above [`FIND_ALL_PARALLEL_THRESHOLD`], so a span is still worth splitting,
/// and above the comparison corpus, so an ordinary whole-input walk is one span
/// and costs one dispatch. What the span bounds is the degenerate case: a needle
/// occurring at nearly every position costs eight bytes per occurrence, which
/// over a whole large input is several times the input itself.
const FIND_ALL_SPAN: usize = 8 * 1024 * 1024;

/// Every position at which `needle` occurs in `haystack`, ascending,
/// overlapping occurrences included, a span of the haystack at a time.
///
/// What the literal routes walk. The search is the one part of such a walk that
/// splits, an occurrence depending on its own bytes and nothing else, and this
/// splits it; what a route does with each occurrence is its own and stays
/// serial. Storing one span's occurrences rather than the whole input's is what
/// keeps a needle that occurs almost everywhere from costing a multiple of the
/// input in indices.
#[must_use]
pub fn occurrences<'a>(haystack: &'a [u8], needle: &'a [u8]) -> Occurrences<'a> {
    occurrences_by_span(haystack, needle, FIND_ALL_SPAN)
}

/// [`occurrences`] over a span the caller names, so the boundary between two
/// spans can be tested without an input the size of a real one.
fn occurrences_by_span<'a>(haystack: &'a [u8], needle: &'a [u8], span: usize) -> Occurrences<'a> {
    Occurrences { haystack, needle, span: span.max(1), from: 0, buf: Vec::new(), taken: 0 }
}

/// Every position at which `needle` occurs, each found when the walk asks for
/// it, keeping nothing between them.
///
/// The same positions [`occurrences`] yields, reached by resuming the search a
/// byte past each hit rather than by searching a span ahead. It allocates
/// nothing and splits nothing, which is what makes it the arm against which the
/// span walk is timed: a route can take either, in one process, in one rotation, so
/// the difference read between them is the two forms and not two runs.
#[must_use]
pub fn occurrences_unsplit<'a>(haystack: &'a [u8], needle: &'a [u8]) -> Unsplit<'a> {
    Unsplit { haystack, needle, from: 0 }
}

/// The walk [`occurrences_unsplit`] returns.
pub struct Unsplit<'a> {
    haystack: &'a [u8],
    needle: &'a [u8],
    from: usize,
}

impl Iterator for Unsplit<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        if self.needle.is_empty() || self.from >= self.haystack.len() {
            return None;
        }
        let rel = find(&self.haystack[self.from..], self.needle)?;
        let at = self.from + rel;
        self.from = at + 1;
        Some(at)
    }
}

/// The walk [`occurrences`] returns.
pub struct Occurrences<'a> {
    haystack: &'a [u8],
    needle: &'a [u8],
    /// How much of the haystack one span covers.
    span: usize,
    /// Where the next span begins.
    from: usize,
    /// The current span's occurrences, absolute and ascending.
    buf: Vec<usize>,
    /// How many of `buf` have been handed out.
    taken: usize,
}

impl Iterator for Occurrences<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        let n = self.haystack.len();
        while self.taken == self.buf.len() {
            if self.needle.is_empty() || self.needle.len() > n || self.from >= n {
                return None;
            }
            // The span is widened by the needle's length less one, so an
            // occurrence starting inside it is whole in what is searched, and
            // one starting at or past its end is dropped for the next span to
            // report. This is the split's own boundary rule at span scale.
            let end = (self.from + self.span).min(n);
            let edge = (end + self.needle.len() - 1).min(n);
            let base = self.from;
            self.buf = find_all(&self.haystack[base..edge], self.needle);
            self.buf.retain(|&r| base + r < end);
            for at in &mut self.buf {
                *at += base;
            }
            self.taken = 0;
            self.from = end;
        }
        let at = self.buf[self.taken];
        self.taken += 1;
        Some(at)
    }
}

/// [`find_all`] in one pass whatever the size, the form the crossover bench
/// times the split against.
#[must_use]
pub fn find_all_one_pass(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    let mut from = 0usize;
    while let Some(rel) = find(&haystack[from..], needle) {
        let at = from + rel;
        out.push(at);
        from = at + 1;
    }
    out
}

/// [`find_all`] with the haystack split across the cores.
///
/// Each leaf searches its own slice widened by `needle.len() - 1` on the far
/// side, so an occurrence straddling a boundary is whole in the slice it starts
/// in, and is reported by that leaf alone because a hit at or past the leaf's
/// own end is dropped. The leaves' results concatenate in order because their
/// slices do.
///
/// Always parallel. [`find_all`] applies the size below which splitting costs
/// more than searching, measured rather than assumed.
#[must_use]
pub fn find_all_across(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    let n = haystack.len();
    if needle.is_empty() || needle.len() > n {
        return Vec::new();
    }
    let cores = crate::cores::count();
    let width = n.div_ceil(cores * 4).max(needle.len());
    let leaves = n.div_ceil(width);
    // The leaf count, because it is what the split costs rather than what it
    // saves: each leaf has its own vector and they are joined by a copy, so a
    // reading of this route that does not know the count cannot tell a search
    // that ran too slowly from a join that ran too often.
    crate::trace::rung("find all across", "leaves", leaves);
    let mut found: Vec<Vec<usize>> = vec![Vec::new(); leaves];
    // `Streaming` is the scheduler's own name for this work - its table reads
    // "per-core bandwidth-bound: byte scan" - and it carries the SMT, cost and
    // oversubscription settings together. The batch is the number of items the
    // closure below iterates, which is the leaves, and no cost is pinned: an
    // explicit per-element cost replaces the probe that would otherwise measure
    // this workload, and what a leaf costs is exactly what is in question here.
    let plan = flynnel::JobPlan::set_profile(
        0,
        u32::try_from(leaves).unwrap_or(u32::MAX),
        flynnel::DispatchProfile::Streaming,
    );
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut found, 1, |base, slots| {
        for (k, slot) in slots.iter_mut().enumerate() {
            let lo = (base + k) * width;
            let hi = (lo + width).min(n);
            let edge = (hi + needle.len() - 1).min(n);
            // The one-pass form by name: a leaf is a slice of the split this
            // call already made, and searching it through the choosing form
            // would split it again.
            *slot = find_all_one_pass(&haystack[lo..edge], needle)
                .into_iter()
                .map(|r| lo + r)
                .filter(|&at| at < hi)
                .collect();
        }
    });
    found.concat()
}

/// Groups of literals searched for together: every position of each in one
/// pass over a haystack, rather than a pass per literal.
///
/// A pass tests each position's first two bytes against the literals'
/// opening pairs, kept as one bit of the 65,536 a pair can be, and compares
/// only the literals opening with a pair it finds there; a one-byte literal
/// is searched for alone, and is its group's only literal. A group's list
/// has each position at which any of its literals occurs, once, ascending,
/// overlapping occurrences included and none for an empty literal: for a
/// group of one literal, the list [`find_all`] gives for it.
pub(crate) struct Literals {
    needles: Vec<Vec<u8>>,
    /// The group of each literal.
    group_of: Vec<u32>,
    groups: usize,
    /// Bit `k % 64` of word `k / 64` is set where some literal of two bytes
    /// or more opens with the pair whose little-endian value is `k`.
    pairs: Box<[u64; 1024]>,
    /// Those literals by their opening pair, ascending, each with its index.
    by_pair: Vec<(u16, u32)>,
    /// The indexes of the one-byte literals.
    singles: Vec<u32>,
}

impl Literals {
    /// # Panics
    ///
    /// Where a group with a one-byte literal has another literal.
    pub(crate) fn new(groups: &[&[&[u8]]]) -> Literals {
        let mut needles = Vec::new();
        let mut group_of = Vec::new();
        let mut pairs = Box::new([0u64; 1024]);
        let mut by_pair = Vec::new();
        let mut singles = Vec::new();
        for (g, group) in groups.iter().enumerate() {
            let g = u32::try_from(g).expect("fewer than 2^32 groups");
            for needle in group.iter() {
                let i = u32::try_from(needles.len()).expect("fewer than 2^32 literals");
                match needle.len() {
                    0 => {}
                    1 => {
                        assert!(group.len() == 1, "a one-byte literal is searched for alone, so it is its group's only literal");
                        singles.push(i);
                    }
                    _ => {
                        let key = pair_key(needle[0], needle[1]);
                        pairs[usize::from(key >> 6)] |= 1 << (key & 63);
                        by_pair.push((key, i));
                    }
                }
                needles.push(needle.to_vec());
                group_of.push(g);
            }
        }
        by_pair.sort_unstable();
        Literals { needles, group_of, groups: groups.len(), pairs, by_pair, singles }
    }

    /// Every position at which each group's literals occur in `haystack`: a
    /// list for each group in the order [`Literals::new`] was given them.
    /// Split across the cores at the size [`find_all`] splits at.
    pub(crate) fn find_all(&self, haystack: &[u8]) -> Vec<Vec<usize>> {
        let n = haystack.len();
        let mut out: Vec<Vec<usize>> = vec![Vec::new(); self.groups];
        if n < FIND_ALL_PARALLEL_THRESHOLD {
            self.scan(haystack, 0, n, &mut out);
        } else {
            let cores = crate::cores::count();
            let width = n.div_ceil(cores * 4);
            let leaves = n.div_ceil(width);
            let mut found: Vec<Vec<Vec<usize>>> = vec![Vec::new(); leaves];
            // A position's pair is tested in about a nanosecond, and at the sizes
            // split here a leaf is tens of thousands of them.
            let plan = crate::filled::plan_taking(leaves, width);
            flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut found, 1, |base, slots| {
                for (k, slot) in slots.iter_mut().enumerate() {
                    let lo = (base + k) * width;
                    let mut own = vec![Vec::new(); self.groups];
                    self.scan(haystack, lo, (lo + width).min(n), &mut own);
                    *slot = own;
                }
            });
            for leaf in found {
                for (list, part) in out.iter_mut().zip(leaf) {
                    list.extend(part);
                }
            }
        }
        for &i in &self.singles {
            out[self.group_of[i as usize] as usize] = find_all(haystack, &self.needles[i as usize]);
        }
        out
    }

    /// The literals of two bytes or more found starting in `lo..hi`, read
    /// as far past `hi` as a literal runs, appended to their groups' lists:
    /// a position once to a group, however many of its literals start there.
    fn scan(&self, haystack: &[u8], lo: usize, hi: usize, out: &mut [Vec<usize>]) {
        let starts = hi.min(haystack.len().saturating_sub(1));
        for start in lo..starts {
            let key = pair_key(haystack[start], haystack[start + 1]);
            if self.pairs[usize::from(key >> 6)] >> (key & 63) & 1 == 0 {
                continue;
            }
            let first = self.by_pair.partition_point(|&(k, _)| k < key);
            for &(k, i) in &self.by_pair[first..] {
                if k != key {
                    break;
                }
                if haystack[start..].starts_with(&self.needles[i as usize]) {
                    let list = &mut out[self.group_of[i as usize] as usize];
                    if list.last() != Some(&start) {
                        list.push(start);
                    }
                }
            }
        }
    }
}

/// Two bytes as the little-endian pair key [`Literals`] indexes by.
fn pair_key(a: u8, b: u8) -> u16 {
    u16::from(a) | (u16::from(b) << 8)
}

/// The scalar baseline of [`find`], exposed so a measurement can
/// compare it against the dispatched SIMD path.
#[must_use]
pub fn find_scalar(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > haystack.len() {
        return None;
    }
    let first = needle[0];
    if needle.len() == 1 {
        return find_byte_scalar(haystack, first);
    }
    let last = haystack.len() - needle.len();
    (0..=last).find(|&i| haystack[i] == first && &haystack[i..i + needle.len()] == needle)
}

/// The first `byte` of `haystack`, eight bytes per step with no registers
/// named: a word with `byte` taken out of each of its bytes by exclusive or
/// has a zero byte where the haystack has `byte`, and the lowest byte the
/// zero test marks is always such a one.
fn find_byte_scalar(haystack: &[u8], byte: u8) -> Option<usize> {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let spread = u64::from(byte) * ONES;
    let (words, rest) = haystack.as_chunks::<8>();
    for (k, word) in words.iter().enumerate() {
        let x = u64::from_le_bytes(*word) ^ spread;
        let zero = x.wrapping_sub(ONES) & !x & HIGH;
        if zero != 0 {
            return Some(8 * k + (zero.trailing_zeros() / 8) as usize);
        }
    }
    rest.iter().position(|&b| b == byte).map(|at| 8 * words.len() + at)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn find_avx2(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    use core::arch::x86_64::{
        _mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_set1_epi8,
    };
    let n = needle.len();
    let last = haystack.len() - n;
    let first = _mm256_set1_epi8(needle[0] as i8);
    let final_byte = _mm256_set1_epi8(needle[n - 1] as i8);
    let mut i = 0;
    while i + 32 <= haystack.len() {
        // SAFETY: the load reads 32 bytes from `i`, and `i + 32 <=
        // haystack.len()` is the loop guard.
        let chunk = unsafe { _mm256_loadu_si256(haystack.as_ptr().add(i).cast()) };
        let mut mask = _mm256_movemask_epi8(_mm256_cmpeq_epi8(chunk, first)) as u32;
        // A second load at the needle's last byte turns candidates away
        // wholesale, and there is nothing to turn away when the first byte
        // matched nowhere in this window.
        if mask != 0 && i + n - 1 + 32 <= haystack.len() {
            // SAFETY: the load reads 32 bytes from `i + n - 1`, which the
            // guard above bounds.
            let tail = unsafe { _mm256_loadu_si256(haystack.as_ptr().add(i + n - 1).cast()) };
            mask &= _mm256_movemask_epi8(_mm256_cmpeq_epi8(tail, final_byte)) as u32;
        }
        while mask != 0 {
            let pos = i + mask.trailing_zeros() as usize;
            if pos <= last && &haystack[pos..pos + n] == needle {
                return Some(pos);
            }
            mask &= mask - 1;
        }
        i += 32;
    }
    while i <= last {
        if haystack[i] == needle[0] && &haystack[i..i + n] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn find_sse2(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    use core::arch::x86_64::{
        _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_set1_epi8,
    };
    let n = needle.len();
    let last = haystack.len() - n;
    let first = _mm_set1_epi8(needle[0] as i8);
    let final_byte = _mm_set1_epi8(needle[n - 1] as i8);
    let mut i = 0;
    while i + 16 <= haystack.len() {
        // SAFETY: the load reads 16 bytes from `i`, and `i + 16 <=
        // haystack.len()` is the loop guard.
        let chunk = unsafe { _mm_loadu_si128(haystack.as_ptr().add(i).cast()) };
        let mut mask = _mm_movemask_epi8(_mm_cmpeq_epi8(chunk, first)) as u32;
        // A second load at the needle's last byte turns candidates away
        // wholesale, and there is nothing to turn away when the first byte
        // matched nowhere in this window.
        if mask != 0 && i + n - 1 + 16 <= haystack.len() {
            // SAFETY: the load reads 16 bytes from `i + n - 1`, which the
            // guard above bounds.
            let tail = unsafe { _mm_loadu_si128(haystack.as_ptr().add(i + n - 1).cast()) };
            mask &= _mm_movemask_epi8(_mm_cmpeq_epi8(tail, final_byte)) as u32;
        }
        while mask != 0 {
            let pos = i + mask.trailing_zeros() as usize;
            if pos <= last && &haystack[pos..pos + n] == needle {
                return Some(pos);
            }
            mask &= mask - 1;
        }
        i += 16;
    }
    while i <= last {
        if haystack[i] == needle[0] && &haystack[i..i + n] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// AVX-512 search: probe the first needle byte 64 positions at a time with a
/// single masked compare, turn a candidate away on the needle's last byte,
/// and verify the full needle at what is left. Twice the window of the AVX2
/// path.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn find_avx512(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    use core::arch::x86_64::{_mm512_cmpeq_epi8_mask, _mm512_loadu_si512, _mm512_set1_epi8};
    let n = needle.len();
    let last = haystack.len() - n;
    let first = _mm512_set1_epi8(needle[0] as i8);
    let final_byte = _mm512_set1_epi8(needle[n - 1] as i8);
    let mut i = 0;
    loop {
        // The probe alone, with no call in it: a window that found nothing
        // costs one load and one compare, with nothing kept on the stack.
        let mut mask = 0u64;
        while i + 64 <= haystack.len() {
            // SAFETY: the load reads 64 bytes from `i`, and `i + 64 <=
            // haystack.len()` is the loop guard.
            let chunk = unsafe { _mm512_loadu_si512(haystack.as_ptr().add(i).cast()) };
            mask = _mm512_cmpeq_epi8_mask(chunk, first);
            if mask != 0 {
                break;
            }
            i += 64;
        }
        if mask == 0 {
            break;
        }
        // A second load at the needle's last byte turns candidates away
        // wholesale, and only a window with something to filter runs the
        // filter.
        if i + n - 1 + 64 <= haystack.len() {
            // SAFETY: the load reads 64 bytes from `i + n - 1`, which the
            // guard above bounds.
            let tail = unsafe { _mm512_loadu_si512(haystack.as_ptr().add(i + n - 1).cast()) };
            mask &= _mm512_cmpeq_epi8_mask(tail, final_byte);
        }
        while mask != 0 {
            let pos = i + mask.trailing_zeros() as usize;
            if pos <= last && &haystack[pos..pos + n] == needle {
                return Some(pos);
            }
            mask &= mask - 1;
        }
        i += 64;
    }
    while i <= last {
        if haystack[i] == needle[0] && &haystack[i..i + n] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// A scalar emulation of the exact `find_avx512` algorithm: the same 64-byte
/// first-byte probe, the same last-byte rejection, the same masked candidate
/// walk, the same verify, but the 64-bit match mask is built with scalar
/// comparisons so it runs on any CPU. This is the verification path for hosts
/// without AVX-512 (it is slow by design): a test asserts it is
/// byte-identical to the scalar baseline, which proves the 64-wide algorithm
/// is exact even where the real AVX-512 instructions cannot be executed.
#[must_use]
pub fn find_avx512_emulated(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > haystack.len() {
        return None;
    }
    let n = needle.len();
    let last = haystack.len() - n;
    let first = needle[0];
    let final_byte = needle[n - 1];
    let mut i = 0;
    while i + 64 <= haystack.len() {
        // The mask an AVX-512 byte compare would produce for this window.
        let mut mask: u64 = 0;
        for j in 0..64 {
            if haystack[i + j] == first {
                mask |= 1u64 << j;
            }
        }
        // The second compare, taken only where the first found something,
        // exactly as the vector path takes its second load.
        if mask != 0 && i + n - 1 + 64 <= haystack.len() {
            let mut tail: u64 = 0;
            for j in 0..64 {
                if haystack[i + n - 1 + j] == final_byte {
                    tail |= 1u64 << j;
                }
            }
            mask &= tail;
        }
        while mask != 0 {
            let pos = i + mask.trailing_zeros() as usize;
            if pos <= last && &haystack[pos..pos + n] == needle {
                return Some(pos);
            }
            mask &= mask - 1;
        }
        i += 64;
    }
    while i <= last {
        if haystack[i] == first && &haystack[i..i + n] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// The position of the `n`th occurrence of `byte` in `haystack`, counting
/// from one at the start, or `None` where it has fewer than `n` or `n` is
/// zero. The first `n` lines of an input end at its `n`th newline.
#[must_use]
pub fn nth_byte(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    if n == 0 {
        return None;
    }
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: `crate::isa::tier` reports the rungs this CPU
        // can run, resolved once for the process, and a rung implies every
        // rung below it.
        match crate::isa::tier() {
            crate::isa::Tier::V4 => return unsafe { nth_byte_avx512(haystack, byte, n) },
            crate::isa::Tier::V3 => return unsafe { nth_byte_avx2(haystack, byte, n) },
            crate::isa::Tier::V2 | crate::isa::Tier::V1 => return unsafe { nth_byte_sse2(haystack, byte, n) },
            crate::isa::Tier::Neon | crate::isa::Tier::Scalar => {}
        }
    }
    #[cfg(target_arch = "aarch64")]
    if haystack.len() >= NEON_STEP && crate::isa::tier() == crate::isa::Tier::Neon {
        // SAFETY: the rung is Neon only where the CPU reports Advanced SIMD.
        return unsafe { neon::nth_byte(haystack, byte, n) };
    }
    nth_byte_scalar(haystack, byte, n)
}

/// The scalar baseline of [`nth_byte`].
#[must_use]
pub fn nth_byte_scalar(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    let skip = n.checked_sub(1)?;
    haystack.iter().enumerate().filter(|&(_, &b)| b == byte).nth(skip).map(|(i, _)| i)
}

/// The position of the `n`th occurrence of `byte` in `haystack`, counting
/// from one at the end, or `None` where it has fewer than `n` or `n` is
/// zero. The last lines of an input are found from its end this way, reading
/// only the bytes they span.
#[must_use]
pub fn nth_byte_back(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    if n == 0 {
        return None;
    }
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: as in `nth_byte`.
        match crate::isa::tier() {
            crate::isa::Tier::V4 => return unsafe { nth_byte_back_avx512(haystack, byte, n) },
            crate::isa::Tier::V3 => return unsafe { nth_byte_back_avx2(haystack, byte, n) },
            crate::isa::Tier::V2 | crate::isa::Tier::V1 => {
                return unsafe { nth_byte_back_sse2(haystack, byte, n) };
            }
            crate::isa::Tier::Neon | crate::isa::Tier::Scalar => {}
        }
    }
    #[cfg(target_arch = "aarch64")]
    if haystack.len() >= NEON_STEP && crate::isa::tier() == crate::isa::Tier::Neon {
        // SAFETY: as in `nth_byte`.
        return unsafe { neon::nth_byte_back(haystack, byte, n) };
    }
    nth_byte_back_scalar(haystack, byte, n)
}

/// The scalar baseline of [`nth_byte_back`].
#[must_use]
pub fn nth_byte_back_scalar(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    let skip = n.checked_sub(1)?;
    haystack.iter().enumerate().rev().filter(|&(_, &b)| b == byte).nth(skip).map(|(i, _)| i)
}

/// How many times `byte` occurs in `haystack`, in one pass. The lines ahead
/// of a window are counted this way where its line numbers are printed.
#[must_use]
pub fn count_byte(haystack: &[u8], byte: u8) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: as in `nth_byte`.
        match crate::isa::tier() {
            crate::isa::Tier::V4 => return unsafe { count_byte_avx512(haystack, byte) },
            crate::isa::Tier::V3 => return unsafe { count_byte_avx2(haystack, byte) },
            crate::isa::Tier::V2 | crate::isa::Tier::V1 => return unsafe { count_byte_sse2(haystack, byte) },
            crate::isa::Tier::Neon | crate::isa::Tier::Scalar => {}
        }
    }
    #[cfg(target_arch = "aarch64")]
    if haystack.len() >= NEON_STEP && crate::isa::tier() == crate::isa::Tier::Neon {
        // SAFETY: as in `nth_byte`.
        return unsafe { neon::count_byte(haystack, byte) };
    }
    count_byte_scalar(haystack, byte)
}

/// The scalar baseline of [`count_byte`].
#[must_use]
pub fn count_byte_scalar(haystack: &[u8], byte: u8) -> usize {
    haystack.iter().filter(|&&b| b == byte).count()
}

/// [`count_byte`] with the haystack split across the cores, each leaf
/// counting its own slice. Always split; [`count_byte_split`] splits only
/// from the size at which `benches/count_byte_crossover` measured it winning.
#[must_use]
pub fn count_byte_across(haystack: &[u8], byte: u8) -> usize {
    let n = haystack.len();
    if n == 0 {
        return 0;
    }
    let cores = crate::cores::count();
    let width = n.div_ceil(cores * 4).max(1);
    let leaves = n.div_ceil(width);
    crate::trace::rung("count byte across", "leaves", leaves);
    let mut counts = vec![0usize; leaves];
    // The byte scan's own profile, as `find_all_across` takes it, and no cost
    // pinned, since what a leaf costs is what the crossover bench measures.
    let plan = flynnel::JobPlan::set_profile(
        0,
        u32::try_from(leaves).expect("the leaves number at most four per core"),
        flynnel::DispatchProfile::Streaming,
    );
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut counts, 1, |base, slots| {
        for (k, slot) in slots.iter_mut().enumerate() {
            let lo = (base + k) * width;
            let hi = (lo + width).min(n);
            *slot = count_byte(&haystack[lo..hi], byte);
        }
    });
    counts.iter().sum()
}

/// The size from which [`count_byte_split`] splits a count across the cores.
/// `benches/count_byte_crossover` read the split at 0.39-0.49x the one pass at
/// 1 MiB and 1.17-1.28x at 4 MiB, over its corpus and six real files and for
/// both bytes it counts, on a Ryzen 9 7900X with 24 threads.
pub const SPLIT_FROM: usize = 4 * 1024 * 1024;

/// How many times `byte` occurs in `haystack`: [`count_byte`] below
/// [`SPLIT_FROM`] bytes and [`count_byte_across`] from it. For a count on the
/// calling thread over text kept whole in memory. A count that already runs
/// on a core of its own takes [`count_byte`], and so does a reader counting
/// each block it reads: there the read is the bottleneck, and a one-shot `trex`
/// run measured the split 7 to 11% slower on ranges read from 12 to 131 MB
/// files, the pool's start included.
#[must_use]
pub fn count_byte_split(haystack: &[u8], byte: u8) -> usize {
    if haystack.len() < SPLIT_FROM { count_byte(haystack, byte) } else { count_byte_across(haystack, byte) }
}

/// The position in a block of up to 64 bytes of the `k`th set bit of `mask`,
/// counting from one at the lowest; `mask` has at least `k` set bits.
#[cfg(target_arch = "x86_64")]
#[inline]
fn nth_set_bit(mut mask: u64, k: usize) -> usize {
    for _ in 1..k {
        mask &= mask - 1;
    }
    mask.trailing_zeros() as usize
}

/// The position in a block of the `k`th set bit of `mask`, counting from one
/// at the highest; `mask` has at least `k` set bits.
#[cfg(target_arch = "x86_64")]
#[inline]
fn nth_set_bit_from_top(mut mask: u64, k: usize) -> usize {
    for _ in 1..k {
        mask ^= 1u64 << (63 - mask.leading_zeros());
    }
    (63 - mask.leading_zeros()) as usize
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
unsafe fn nth_byte_avx2(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    use core::arch::x86_64::{_mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_set1_epi8};
    let wanted = _mm256_set1_epi8(byte as i8);
    let mut left = n;
    let mut i = 0;
    while i + 32 <= haystack.len() {
        // SAFETY: the load reads 32 bytes from `i`, and `i + 32 <=
        // haystack.len()` is the loop guard.
        let chunk = unsafe { _mm256_loadu_si256(haystack.as_ptr().add(i).cast()) };
        let mask = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(chunk, wanted)) as u32);
        let here = mask.count_ones() as usize;
        if here >= left {
            return Some(i + nth_set_bit(mask, left));
        }
        left -= here;
        i += 32;
    }
    nth_byte_scalar(&haystack[i..], byte, left).map(|at| i + at)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn nth_byte_sse2(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    use core::arch::x86_64::{_mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_set1_epi8};
    let wanted = _mm_set1_epi8(byte as i8);
    let mut left = n;
    let mut i = 0;
    while i + 16 <= haystack.len() {
        // SAFETY: the load reads 16 bytes from `i`, and `i + 16 <=
        // haystack.len()` is the loop guard.
        let chunk = unsafe { _mm_loadu_si128(haystack.as_ptr().add(i).cast()) };
        let mask = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(chunk, wanted)) as u32);
        let here = mask.count_ones() as usize;
        if here >= left {
            return Some(i + nth_set_bit(mask, left));
        }
        left -= here;
        i += 16;
    }
    nth_byte_scalar(&haystack[i..], byte, left).map(|at| i + at)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,popcnt")]
unsafe fn nth_byte_avx512(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    use core::arch::x86_64::{_mm512_cmpeq_epi8_mask, _mm512_loadu_si512, _mm512_set1_epi8};
    let wanted = _mm512_set1_epi8(byte as i8);
    let mut left = n;
    let mut i = 0;
    while i + 64 <= haystack.len() {
        // SAFETY: the load reads 64 bytes from `i`, and `i + 64 <=
        // haystack.len()` is the loop guard.
        let chunk = unsafe { _mm512_loadu_si512(haystack.as_ptr().add(i).cast()) };
        let mask: u64 = _mm512_cmpeq_epi8_mask(chunk, wanted);
        let here = mask.count_ones() as usize;
        if here >= left {
            return Some(i + nth_set_bit(mask, left));
        }
        left -= here;
        i += 64;
    }
    nth_byte_scalar(&haystack[i..], byte, left).map(|at| i + at)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
unsafe fn nth_byte_back_avx2(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    use core::arch::x86_64::{_mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_set1_epi8};
    let wanted = _mm256_set1_epi8(byte as i8);
    let mut left = n;
    let mut end = haystack.len();
    while end >= 32 {
        let start = end - 32;
        // SAFETY: the load reads 32 bytes from `start`, which is `end - 32`,
        // and `end` never exceeds `haystack.len()`.
        let chunk = unsafe { _mm256_loadu_si256(haystack.as_ptr().add(start).cast()) };
        let mask = u64::from(_mm256_movemask_epi8(_mm256_cmpeq_epi8(chunk, wanted)) as u32);
        let here = mask.count_ones() as usize;
        if here >= left {
            return Some(start + nth_set_bit_from_top(mask, left));
        }
        left -= here;
        end = start;
    }
    nth_byte_back_scalar(&haystack[..end], byte, left)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn nth_byte_back_sse2(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    use core::arch::x86_64::{_mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_set1_epi8};
    let wanted = _mm_set1_epi8(byte as i8);
    let mut left = n;
    let mut end = haystack.len();
    while end >= 16 {
        let start = end - 16;
        // SAFETY: the load reads 16 bytes from `start`, which is `end - 16`,
        // and `end` never exceeds `haystack.len()`.
        let chunk = unsafe { _mm_loadu_si128(haystack.as_ptr().add(start).cast()) };
        let mask = u64::from(_mm_movemask_epi8(_mm_cmpeq_epi8(chunk, wanted)) as u32);
        let here = mask.count_ones() as usize;
        if here >= left {
            return Some(start + nth_set_bit_from_top(mask, left));
        }
        left -= here;
        end = start;
    }
    nth_byte_back_scalar(&haystack[..end], byte, left)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,popcnt")]
unsafe fn nth_byte_back_avx512(haystack: &[u8], byte: u8, n: usize) -> Option<usize> {
    use core::arch::x86_64::{_mm512_cmpeq_epi8_mask, _mm512_loadu_si512, _mm512_set1_epi8};
    let wanted = _mm512_set1_epi8(byte as i8);
    let mut left = n;
    let mut end = haystack.len();
    while end >= 64 {
        let start = end - 64;
        // SAFETY: the load reads 64 bytes from `start`, which is `end - 64`,
        // and `end` never exceeds `haystack.len()`.
        let chunk = unsafe { _mm512_loadu_si512(haystack.as_ptr().add(start).cast()) };
        let mask: u64 = _mm512_cmpeq_epi8_mask(chunk, wanted);
        let here = mask.count_ones() as usize;
        if here >= left {
            return Some(start + nth_set_bit_from_top(mask, left));
        }
        left -= here;
        end = start;
    }
    nth_byte_back_scalar(&haystack[..end], byte, left)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
unsafe fn count_byte_avx2(haystack: &[u8], byte: u8) -> usize {
    use core::arch::x86_64::{_mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_set1_epi8};
    let wanted = _mm256_set1_epi8(byte as i8);
    let mut count = 0usize;
    let mut i = 0;
    while i + 32 <= haystack.len() {
        // SAFETY: the load reads 32 bytes from `i`, and `i + 32 <=
        // haystack.len()` is the loop guard.
        let chunk = unsafe { _mm256_loadu_si256(haystack.as_ptr().add(i).cast()) };
        count += (_mm256_movemask_epi8(_mm256_cmpeq_epi8(chunk, wanted)) as u32).count_ones() as usize;
        i += 32;
    }
    count + count_byte_scalar(&haystack[i..], byte)
}

/// Sixteen bytes per step with no population count, which baseline x86-64
/// lacks: each match adds one to its lane's byte counter, which counts to 255
/// at most, so the sixteen counters are added into the count every 255 blocks.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn count_byte_sse2(haystack: &[u8], byte: u8) -> usize {
    use core::arch::x86_64::{
        _mm_add_epi64, _mm_cmpeq_epi8, _mm_cvtsi128_si64, _mm_loadu_si128, _mm_sad_epu8, _mm_set1_epi8, _mm_setzero_si128, _mm_srli_si128, _mm_sub_epi8,
    };
    let (wanted, zero) = (_mm_set1_epi8(byte as i8), _mm_setzero_si128());
    let (blocks, rest) = haystack.as_chunks::<16>();
    let mut count = 0usize;
    for run in blocks.chunks(255) {
        let mut counters = zero;
        for block in run {
            // SAFETY: a block is sixteen bytes.
            let chunk = unsafe { _mm_loadu_si128(block.as_ptr().cast()) };
            counters = _mm_sub_epi8(counters, _mm_cmpeq_epi8(chunk, wanted));
        }
        let halves = _mm_sad_epu8(counters, zero);
        count += _mm_cvtsi128_si64(_mm_add_epi64(halves, _mm_srli_si128::<8>(halves))) as usize;
    }
    count + count_byte_scalar(rest, byte)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,popcnt")]
unsafe fn count_byte_avx512(haystack: &[u8], byte: u8) -> usize {
    use core::arch::x86_64::{_mm512_cmpeq_epi8_mask, _mm512_loadu_si512, _mm512_set1_epi8};
    let wanted = _mm512_set1_epi8(byte as i8);
    let mut count = 0usize;
    let mut i = 0;
    while i + 64 <= haystack.len() {
        // SAFETY: the load reads 64 bytes from `i`, and `i + 64 <=
        // haystack.len()` is the loop guard.
        let chunk = unsafe { _mm512_loadu_si512(haystack.as_ptr().add(i).cast()) };
        count += _mm512_cmpeq_epi8_mask(chunk, wanted).count_ones() as usize;
        i += 64;
    }
    count + count_byte_scalar(&haystack[i..], byte)
}

/// Length of the leading run of "word" bytes -- ASCII alphanumerics and
/// `_` -- at the start of `b`. The lexer scans an identifier this way; the
/// SIMD path classifies 32 bytes per step and stops at the first non-word
/// byte, where the scalar loop tested one byte per comparison. A byte
/// `>= 128` is a negative `i8`, below every ASCII threshold, so it is
/// non-word -- matching the scalar `is_ascii_alphanumeric` exactly. The
/// lexer's word loop decodes the UTF-8 char at that stop and continues the
/// run while it is a letter, so this stays the pure-ASCII fast path.
#[must_use]
#[inline]
pub fn word_run(b: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: the tier is resolved once per process from the
        // CPU's own feature report, and a rung implies every rung below it,
        // so reaching an arm is the guarantee that the features its body was
        // compiled for are present.
        if crate::isa::tier() >= crate::isa::Tier::V4 {
            return unsafe { word_run_avx512(b) };
        }
        if crate::isa::tier() >= crate::isa::Tier::V3 {
            return unsafe { word_run_avx2(b) };
        }
    }
    word_run_scalar(b)
}

/// Scalar reference for [`word_run`].
#[must_use]
pub fn word_run_scalar(b: &[u8]) -> usize {
    b.iter().take_while(|&&c| c == b'_' || c.is_ascii_alphanumeric()).count()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn word_run_avx2(b: &[u8]) -> usize {
    use core::arch::x86_64::{
        _mm256_and_si256, _mm256_cmpeq_epi8, _mm256_cmpgt_epi8, _mm256_loadu_si256,
        _mm256_movemask_epi8, _mm256_or_si256, _mm256_set1_epi8,
    };
    let n = b.len();
    let mut i = 0;
    while i + 32 <= n {
        // SAFETY: the 32-byte load is bounded by `i + 32 <= n`.
        let v = unsafe { _mm256_loadu_si256(b.as_ptr().add(i).cast()) };
        // Each class is a half-open ASCII range tested with two signed
        // compares; `'a'..='z'` is `b > 96 && 123 > b`, and so on.
        let lower = _mm256_and_si256(
            _mm256_cmpgt_epi8(v, _mm256_set1_epi8(96)),
            _mm256_cmpgt_epi8(_mm256_set1_epi8(123), v),
        );
        let upper = _mm256_and_si256(
            _mm256_cmpgt_epi8(v, _mm256_set1_epi8(64)),
            _mm256_cmpgt_epi8(_mm256_set1_epi8(91), v),
        );
        let digit = _mm256_and_si256(
            _mm256_cmpgt_epi8(v, _mm256_set1_epi8(47)),
            _mm256_cmpgt_epi8(_mm256_set1_epi8(58), v),
        );
        let under = _mm256_cmpeq_epi8(v, _mm256_set1_epi8(95));
        let word = _mm256_or_si256(_mm256_or_si256(lower, upper), _mm256_or_si256(digit, under));
        let mask = _mm256_movemask_epi8(word) as u32;
        if mask != 0xFFFF_FFFF {
            // The lowest zero bit is the first non-word byte in this window.
            return i + (!mask).trailing_zeros() as usize;
        }
        i += 32;
    }
    i + word_run_scalar(&b[i..])
}

/// [`word_run_avx2`] over 64 bytes a step, the compare yielding the mask
/// itself rather than a vector to be moved into one.
///
/// This is called with the rest of the input and stops at the first byte
/// outside the class, so a token shorter than a window is answered by one
/// window whatever the window's width. `examples/simd_search` reads it against
/// the 32-byte step on tokens either side of both widths.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn word_run_avx512(b: &[u8]) -> usize {
    use core::arch::x86_64::{
        _mm512_cmpeq_epi8_mask, _mm512_cmpgt_epi8_mask, _mm512_loadu_si512, _mm512_set1_epi8,
    };
    let n = b.len();
    let mut i = 0;
    while i + 64 <= n {
        // SAFETY: the 64-byte load is bounded by `i + 64 <= n`.
        let v = unsafe { _mm512_loadu_si512(b.as_ptr().add(i).cast()) };
        // Each class is a half-open ASCII range tested with two signed
        // compares; `'a'..='z'` is `b > 96 && 123 > b`, and so on.
        let lower = _mm512_cmpgt_epi8_mask(v, _mm512_set1_epi8(96))
            & _mm512_cmpgt_epi8_mask(_mm512_set1_epi8(123), v);
        let upper = _mm512_cmpgt_epi8_mask(v, _mm512_set1_epi8(64))
            & _mm512_cmpgt_epi8_mask(_mm512_set1_epi8(91), v);
        let digit = _mm512_cmpgt_epi8_mask(v, _mm512_set1_epi8(47))
            & _mm512_cmpgt_epi8_mask(_mm512_set1_epi8(58), v);
        let under = _mm512_cmpeq_epi8_mask(v, _mm512_set1_epi8(95));
        let word: u64 = lower | upper | digit | under;
        if word != u64::MAX {
            // The lowest zero bit is the first non-word byte in this window.
            return i + (!word).trailing_zeros() as usize;
        }
        i += 64;
    }
    i + word_run_scalar(&b[i..])
}

/// Length of the leading run of letters beyond ASCII in `b` that a window of
/// bytes can vouch for at once: chars of one width, two bytes or three as the
/// first byte says, each a lead byte that opens a block of chars that are all
/// letters, followed by the continuation bytes it asks for. A two-byte lead
/// fixes the top five bits of its char, so it opens 64 chars; a three-byte
/// lead fixes the top four, so it opens 4096. `LETTER_BLOCKS_2` and
/// `LETTER_BLOCKS_3`, which build.rs writes from `char::is_alphabetic`, mark
/// the leads whose every char is alphabetic, and any well-formed sequence a
/// marked lead opens is a letter. The run stops at a char of the other width,
/// at a lead whose block contains a char that is not a letter, at a byte out of
/// place and at the end of `b`; the lexer's word loop decodes the char there
/// one at a time.
#[must_use]
#[inline]
pub fn letter_run(b: &[u8]) -> usize {
    let Some(width) = b.first().and_then(|&lead| letter_width(lead)) else {
        return 0;
    };
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: the tier is resolved once per process from the
        // CPU's own feature report, and a rung implies every rung below it,
        // so reaching an arm is the guarantee that the features its body was
        // compiled for are present.
        if crate::isa::tier() >= crate::isa::Tier::V4 {
            return unsafe { letter_run_avx512(b, width) };
        }
        if crate::isa::tier() >= crate::isa::Tier::V3 {
            return unsafe { letter_run_avx2(b, width) };
        }
    }
    letter_run_scalar(b, width)
}

/// The width of the chars in a letter run that opens on `lead`: 2 for a
/// lead of two bytes, 3 for a lead of three, none for any other byte.
#[inline]
fn letter_width(lead: u8) -> Option<usize> {
    match lead {
        0xC2..=0xDF => Some(2),
        0xE0..=0xEF => Some(3),
        _ => None,
    }
}

/// Whether `lead` opens chars of `width` bytes, all of them letters.
#[inline]
fn lead_opens_letters(lead: u8, width: usize) -> bool {
    if width == 2 {
        (0xC2..=0xDF).contains(&lead) && crate::lexer::LETTER_BLOCKS_2[usize::from(lead & 0x1F)] != 0
    } else {
        (0xE0..=0xEF).contains(&lead) && crate::lexer::LETTER_BLOCKS_3[usize::from(lead & 0x0F)] != 0
    }
}

/// Scalar reference for [`letter_run`], over chars of `width` bytes.
#[must_use]
pub fn letter_run_scalar(b: &[u8], width: usize) -> usize {
    let mut i = 0;
    while let Some(char_bytes) = b.get(i..i + width)
        && lead_opens_letters(char_bytes[0], width)
        && char_bytes[1..].iter().all(|&c| c & 0xC0 == 0x80)
    {
        i += width;
    }
    i
}

/// [`letter_run`] over 32 bytes a step. The lead lanes of a window are every
/// second lane from its first for two-byte chars and every third for
/// three-byte ones; a lead lane must hold a lead of the width whose block is
/// marked, read from the marks by a shuffle on the lead's low four bits, and
/// every other lane a continuation byte. The window's whole chars before the
/// first lane that fails are the run's, and a window passed whole moves the
/// next one on by its chars.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn letter_run_avx2(b: &[u8], width: usize) -> usize {
    use core::arch::x86_64::{
        __m128i, _mm_loadu_si128, _mm256_and_si256, _mm256_broadcastsi128_si256, _mm256_cmpeq_epi8,
        _mm256_cmpgt_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_set1_epi8,
        _mm256_setzero_si256, _mm256_shuffle_epi8,
    };
    // A lead's bytes read as `i8`: C2..DF are -62..-33 and E0..EF -32..-17,
    // each range tested with two signed compares; a continuation byte, 80..BF,
    // is under -64.
    let (lead_lanes, whole_window, above, below, marks) = if width == 2 {
        (0x5555_5555_u32, 32, -63_i8, -32_i8, &crate::lexer::LETTER_BLOCKS_2[..])
    } else {
        (0x4924_9249_u32, 30, -33_i8, -16_i8, &crate::lexer::LETTER_BLOCKS_3[..])
    };
    // SAFETY: each load reads 16 bytes of a mark table: the two halves of the
    // 32 two-byte marks, or the 16 three-byte marks twice.
    let low = _mm256_broadcastsi128_si256(unsafe { _mm_loadu_si128(marks.as_ptr().cast::<__m128i>()) });
    let high = _mm256_broadcastsi128_si256(unsafe {
        _mm_loadu_si128(marks.as_ptr().add(marks.len() - 16).cast::<__m128i>())
    });
    let zero = _mm256_setzero_si256();
    let n = b.len();
    let mut i = 0;
    while i + 32 <= n {
        // SAFETY: the 32-byte load is bounded by `i + 32 <= n`.
        let v = unsafe { _mm256_loadu_si256(b.as_ptr().add(i).cast()) };
        let lead = _mm256_movemask_epi8(_mm256_and_si256(
            _mm256_cmpgt_epi8(v, _mm256_set1_epi8(above)),
            _mm256_cmpgt_epi8(_mm256_set1_epi8(below), v),
        )) as u32;
        let low_bits = _mm256_and_si256(v, _mm256_set1_epi8(0x0F));
        let in_low = !(_mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_shuffle_epi8(low, low_bits), zero)) as u32);
        let in_high = !(_mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_shuffle_epi8(high, low_bits), zero)) as u32);
        // A two-byte lead's fifth bit picks the half of its marks.
        let fifth = _mm256_movemask_epi8(_mm256_cmpeq_epi8(
            _mm256_and_si256(v, _mm256_set1_epi8(0x10)),
            _mm256_set1_epi8(0x10),
        )) as u32;
        let marked = if width == 2 { (in_low & !fifth) | (in_high & fifth) } else { in_low };
        let continuation = _mm256_movemask_epi8(_mm256_cmpgt_epi8(_mm256_set1_epi8(-64), v)) as u32;
        let good = (lead & marked & lead_lanes) | (continuation & !lead_lanes);
        let passed = good.trailing_ones() as usize;
        let whole = passed - passed % width;
        i += whole;
        if whole < whole_window {
            return i;
        }
    }
    i + letter_run_scalar(&b[i..], width)
}

/// [`letter_run_avx2`] over 64 bytes a step, the compares yielding the masks
/// themselves rather than vectors to be moved into them.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn letter_run_avx512(b: &[u8], width: usize) -> usize {
    use core::arch::x86_64::{
        __m128i, _mm_loadu_si128, _mm512_and_si512, _mm512_broadcast_i32x4, _mm512_cmpgt_epi8_mask,
        _mm512_loadu_si512, _mm512_set1_epi8, _mm512_shuffle_epi8, _mm512_test_epi8_mask,
    };
    let (lead_lanes, whole_window, above, below, marks) = if width == 2 {
        (0x5555_5555_5555_5555_u64, 64, -63_i8, -32_i8, &crate::lexer::LETTER_BLOCKS_2[..])
    } else {
        (0x9249_2492_4924_9249_u64, 63, -33_i8, -16_i8, &crate::lexer::LETTER_BLOCKS_3[..])
    };
    // SAFETY: as in `letter_run_avx2`.
    let low = _mm512_broadcast_i32x4(unsafe { _mm_loadu_si128(marks.as_ptr().cast::<__m128i>()) });
    let high = _mm512_broadcast_i32x4(unsafe {
        _mm_loadu_si128(marks.as_ptr().add(marks.len() - 16).cast::<__m128i>())
    });
    let all = _mm512_set1_epi8(-1);
    let n = b.len();
    let mut i = 0;
    while i + 64 <= n {
        // SAFETY: the 64-byte load is bounded by `i + 64 <= n`.
        let v = unsafe { _mm512_loadu_si512(b.as_ptr().add(i).cast()) };
        let lead = _mm512_cmpgt_epi8_mask(v, _mm512_set1_epi8(above))
            & _mm512_cmpgt_epi8_mask(_mm512_set1_epi8(below), v);
        let low_bits = _mm512_and_si512(v, _mm512_set1_epi8(0x0F));
        let in_low = _mm512_test_epi8_mask(_mm512_shuffle_epi8(low, low_bits), all);
        let in_high = _mm512_test_epi8_mask(_mm512_shuffle_epi8(high, low_bits), all);
        let fifth = _mm512_test_epi8_mask(v, _mm512_set1_epi8(0x10));
        let marked = if width == 2 { (in_low & !fifth) | (in_high & fifth) } else { in_low };
        let continuation = _mm512_cmpgt_epi8_mask(_mm512_set1_epi8(-64), v);
        let good = (lead & marked & lead_lanes) | (continuation & !lead_lanes);
        let passed = good.trailing_ones() as usize;
        let whole = passed - passed % width;
        i += whole;
        if whole < whole_window {
            return i;
        }
    }
    i + letter_run_scalar(&b[i..], width)
}

/// Whether `b` contains a byte beyond ASCII, 0x80 and above. The lexer calls it
/// on a stretch of its input to choose the form that lexes the stretch. Every
/// body reads 64 bytes per step, a cache line, and stops at the first step that
/// contains such a byte, so a stretch that contains one answers there and a
/// stretch of plain ASCII is read through once.
#[must_use]
#[inline]
pub fn beyond_ascii(b: &[u8]) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: the tier is resolved once per process from the
        // CPU's own feature report, and a rung implies every rung below it,
        // so reaching an arm is the guarantee that the features its body was
        // compiled for are present.
        let tier = crate::isa::tier();
        if tier >= crate::isa::Tier::V4 {
            return unsafe { beyond_ascii_avx512(b) };
        }
        if tier >= crate::isa::Tier::V3 {
            return unsafe { beyond_ascii_avx2(b) };
        }
        if tier >= crate::isa::Tier::V1 {
            return unsafe { beyond_ascii_sse2(b) };
        }
    }
    beyond_ascii_scalar(b)
}

/// [`beyond_ascii`] with no registers named: a step's eight words are joined
/// by or, and the join has a byte's high bit set where any of them does.
#[must_use]
pub fn beyond_ascii_scalar(b: &[u8]) -> bool {
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let (lines, rest) = b.as_chunks::<64>();
    for line in lines {
        let (words, _) = line.as_chunks::<8>();
        if words.iter().fold(0, |join, word| join | u64::from_le_bytes(*word)) & HIGH != 0 {
            return true;
        }
    }
    rest.iter().any(|&c| c >= 0x80)
}

/// [`beyond_ascii`] in SSE2, the x86-64 baseline: four 16-byte loads joined by
/// or, whose byte mask is each byte's high bit.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn beyond_ascii_sse2(b: &[u8]) -> bool {
    use core::arch::x86_64::{_mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128};
    let (lines, rest) = b.as_chunks::<64>();
    for line in lines {
        let at = line.as_ptr();
        // SAFETY: the four 16-byte loads read the 64 bytes of `line`.
        let join = unsafe {
            _mm_or_si128(
                _mm_or_si128(_mm_loadu_si128(at.cast()), _mm_loadu_si128(at.add(16).cast())),
                _mm_or_si128(_mm_loadu_si128(at.add(32).cast()), _mm_loadu_si128(at.add(48).cast())),
            )
        };
        if _mm_movemask_epi8(join) != 0 {
            return true;
        }
    }
    rest.iter().any(|&c| c >= 0x80)
}

/// [`beyond_ascii_sse2`] with two 32-byte loads.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn beyond_ascii_avx2(b: &[u8]) -> bool {
    use core::arch::x86_64::{_mm256_loadu_si256, _mm256_movemask_epi8, _mm256_or_si256};
    let (lines, rest) = b.as_chunks::<64>();
    for line in lines {
        let at = line.as_ptr();
        // SAFETY: the two 32-byte loads read the 64 bytes of `line`.
        let join = unsafe { _mm256_or_si256(_mm256_loadu_si256(at.cast()), _mm256_loadu_si256(at.add(32).cast())) };
        if _mm256_movemask_epi8(join) != 0 {
            return true;
        }
    }
    rest.iter().any(|&c| c >= 0x80)
}

/// [`beyond_ascii_sse2`] with one 64-byte load, the high bits read into a mask
/// by one instruction.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn beyond_ascii_avx512(b: &[u8]) -> bool {
    use core::arch::x86_64::{_mm512_loadu_si512, _mm512_movepi8_mask};
    let (lines, rest) = b.as_chunks::<64>();
    for line in lines {
        // SAFETY: the 64-byte load reads `line`.
        let v = unsafe { _mm512_loadu_si512(line.as_ptr().cast()) };
        if _mm512_movepi8_mask(v) != 0 {
            return true;
        }
    }
    rest.iter().any(|&c| c >= 0x80)
}

/// Whether `b` contains at least `count` bytes beyond ASCII. One such byte is
/// [`beyond_ascii`]'s question; a count above it is the lexer's question about
/// a chunk whose letters run beyond ASCII, as against plain text with a few
/// such marks. Every body counts the high bits of 64 bytes per step and stops
/// at the step that reaches the count.
#[must_use]
#[inline]
pub fn beyond_ascii_reach(b: &[u8], count: usize) -> bool {
    if count <= 1 {
        return count == 0 || beyond_ascii(b);
    }
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: the tier is resolved once per process from the
        // CPU's own feature report, and a rung implies every rung below it,
        // so reaching an arm is the guarantee that the features its body was
        // compiled for are present.
        let tier = crate::isa::tier();
        if tier >= crate::isa::Tier::V4 {
            return unsafe { beyond_ascii_reach_avx512(b, count) };
        }
        if tier >= crate::isa::Tier::V3 {
            return unsafe { beyond_ascii_reach_avx2(b, count) };
        }
        if tier >= crate::isa::Tier::V1 {
            return unsafe { beyond_ascii_reach_sse2(b, count) };
        }
    }
    beyond_ascii_reach_scalar(b, count)
}

/// [`beyond_ascii_reach`] with no registers named: each byte's high bit is
/// moved to the foot of its byte, a step's eight words are summed lane by
/// lane, at most eight per lane, and one multiply adds the lanes into the top
/// byte.
#[must_use]
pub fn beyond_ascii_reach_scalar(b: &[u8], count: usize) -> bool {
    const ONES: u64 = 0x0101_0101_0101_0101;
    let (lines, rest) = b.as_chunks::<64>();
    let mut seen = 0;
    for line in lines {
        let (words, _) = line.as_chunks::<8>();
        let lanes = words.iter().fold(0, |sum, word| sum + ((u64::from_le_bytes(*word) >> 7) & ONES));
        seen += (lanes.wrapping_mul(ONES) >> 56) as usize;
        if seen >= count {
            return true;
        }
    }
    seen + rest.iter().filter(|&&c| c >= 0x80).count() >= count
}

/// [`beyond_ascii_reach`] in SSE2, the x86-64 baseline: the byte masks of four
/// 16-byte loads make one 64-bit mask, whose bits are counted.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn beyond_ascii_reach_sse2(b: &[u8], count: usize) -> bool {
    use core::arch::x86_64::{_mm_loadu_si128, _mm_movemask_epi8};
    let (lines, rest) = b.as_chunks::<64>();
    let mut seen = 0;
    for line in lines {
        let at = line.as_ptr();
        // SAFETY: the four 16-byte loads read the 64 bytes of `line`.
        let (w, x, y, z) = unsafe {
            (
                _mm_loadu_si128(at.cast()),
                _mm_loadu_si128(at.add(16).cast()),
                _mm_loadu_si128(at.add(32).cast()),
                _mm_loadu_si128(at.add(48).cast()),
            )
        };
        let mask = u64::from(_mm_movemask_epi8(w) as u16)
            | (u64::from(_mm_movemask_epi8(x) as u16) << 16)
            | (u64::from(_mm_movemask_epi8(y) as u16) << 32)
            | (u64::from(_mm_movemask_epi8(z) as u16) << 48);
        seen += mask.count_ones() as usize;
        if seen >= count {
            return true;
        }
    }
    seen + rest.iter().filter(|&&c| c >= 0x80).count() >= count
}

/// [`beyond_ascii_reach_sse2`] with two 32-byte loads.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
unsafe fn beyond_ascii_reach_avx2(b: &[u8], count: usize) -> bool {
    use core::arch::x86_64::{_mm256_loadu_si256, _mm256_movemask_epi8};
    let (lines, rest) = b.as_chunks::<64>();
    let mut seen = 0;
    for line in lines {
        let at = line.as_ptr();
        // SAFETY: the two 32-byte loads read the 64 bytes of `line`.
        let (low, high) = unsafe { (_mm256_loadu_si256(at.cast()), _mm256_loadu_si256(at.add(32).cast())) };
        let mask = u64::from(_mm256_movemask_epi8(low) as u32) | (u64::from(_mm256_movemask_epi8(high) as u32) << 32);
        seen += mask.count_ones() as usize;
        if seen >= count {
            return true;
        }
    }
    seen + rest.iter().filter(|&&c| c >= 0x80).count() >= count
}

/// [`beyond_ascii_reach_sse2`] with one 64-byte load, the high bits read into
/// a mask by one instruction.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,popcnt")]
unsafe fn beyond_ascii_reach_avx512(b: &[u8], count: usize) -> bool {
    use core::arch::x86_64::{_mm512_loadu_si512, _mm512_movepi8_mask};
    let (lines, rest) = b.as_chunks::<64>();
    let mut seen = 0;
    for line in lines {
        // SAFETY: the 64-byte load reads `line`.
        let v = unsafe { _mm512_loadu_si512(line.as_ptr().cast()) };
        seen += _mm512_movepi8_mask(v).count_ones() as usize;
        if seen >= count {
            return true;
        }
    }
    seen + rest.iter().filter(|&&c| c >= 0x80).count() >= count
}

/// Length of the leading run of ASCII whitespace bytes (the five
/// `is_ascii_whitespace` bytes: tab, newline, form feed, carriage return,
/// space). The lexer skips an inter-token whitespace run this way.
#[must_use]
#[inline]
pub fn space_run(b: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: the tier is resolved once per process from the
        // CPU's own feature report, and a rung implies every rung below it,
        // so reaching an arm is the guarantee that the features its body was
        // compiled for are present.
        if crate::isa::tier() >= crate::isa::Tier::V4 {
            return unsafe { space_run_avx512(b) };
        }
        if crate::isa::tier() >= crate::isa::Tier::V3 {
            return unsafe { space_run_avx2(b) };
        }
    }
    space_run_scalar(b)
}

/// Scalar reference for [`space_run`].
#[must_use]
pub fn space_run_scalar(b: &[u8]) -> usize {
    b.iter().take_while(|&&c| c.is_ascii_whitespace()).count()
}

/// Length of the leading run of bytes that are not ASCII whitespace: the
/// span between two whitespace bytes, which the entropy pre-pass reads as
/// one unit, since a blob run never contains whitespace.
#[must_use]
#[inline]
pub fn nonspace_run(b: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: the tier is resolved once per process from the
        // CPU's own feature report, and a rung implies every rung below it,
        // so reaching an arm is the guarantee that the features its body was
        // compiled for are present.
        if crate::isa::tier() >= crate::isa::Tier::V4 {
            return unsafe { nonspace_run_avx512(b) };
        }
        if crate::isa::tier() >= crate::isa::Tier::V3 {
            return unsafe { nonspace_run_avx2(b) };
        }
    }
    nonspace_run_scalar(b)
}

/// Scalar reference for [`nonspace_run`].
#[must_use]
pub fn nonspace_run_scalar(b: &[u8]) -> usize {
    b.iter().take_while(|&&c| !c.is_ascii_whitespace()).count()
}

/// The maximal runs of bytes that are not ASCII whitespace in `b`, at least
/// `min_len` long and never empty, as ascending `b`-relative ranges. The
/// entropy pre-pass reads these and nothing else.
#[must_use]
pub fn nonspace_spans_at_least(b: &[u8], min_len: usize) -> Vec<(usize, usize)> {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: the tier is resolved once per process from the
        // CPU's own feature report, and a rung implies every rung below it,
        // so reaching an arm is the guarantee that the features its body was
        // compiled for are present.
        if crate::isa::tier() >= crate::isa::Tier::V4 {
            return unsafe { nonspace_spans_at_least_avx512(b, min_len) };
        }
        if crate::isa::tier() >= crate::isa::Tier::V3 {
            return unsafe { nonspace_spans_at_least_avx2(b, min_len) };
        }
    }
    nonspace_spans_at_least_scalar(b, min_len)
}

/// Scalar reference for [`nonspace_spans_at_least`].
#[must_use]
pub fn nonspace_spans_at_least_scalar(b: &[u8], min_len: usize) -> Vec<(usize, usize)> {
    let min_len = min_len.max(1);
    let mut spans = Vec::new();
    let mut start = 0;
    for (j, &c) in b.iter().enumerate() {
        if c.is_ascii_whitespace() {
            if j - start >= min_len {
                spans.push((start, j));
            }
            start = j + 1;
        }
    }
    if b.len() - start >= min_len {
        spans.push((start, b.len()));
    }
    spans
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn nonspace_spans_at_least_avx2(b: &[u8], min_len: usize) -> Vec<(usize, usize)> {
    use core::arch::x86_64::_mm256_loadu_si256;
    let min_len = min_len.max(1);
    let n = b.len();
    let mut spans = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i + 32 <= n {
        // SAFETY: the 32-byte load is bounded by `i + 32 <= n`, and the
        // lane test runs under the same feature as this function.
        let mask = unsafe { whitespace_lanes(_mm256_loadu_si256(b.as_ptr().add(i).cast())) };
        if mask != 0 {
            // The run reaching the chunk's first whitespace byte; then the
            // runs between whitespace bytes inside the chunk, which reach
            // `min_len` only when it is under the chunk width; then the run
            // opening after the chunk's last whitespace byte.
            let first = mask.trailing_zeros() as usize;
            if i + first - start >= min_len {
                spans.push((start, i + first));
            }
            // A run between two whitespace bytes of this chunk needs `min_len`
            // zero lanes between them, so a chunk with fewer zeros than that
            // in total cannot contain one and the walk would push nothing.
            // The walk costs an iteration per whitespace byte, which is what
            // text with whitespace every few bytes gives it.
            if min_len < 32 && 32 - mask.count_ones() as usize >= min_len {
                let mut rest = mask & (mask - 1);
                let mut prev = first;
                while rest != 0 {
                    let q = rest.trailing_zeros() as usize;
                    if q - prev > min_len {
                        spans.push((i + prev + 1, i + q));
                    }
                    prev = q;
                    rest &= rest - 1;
                }
            }
            start = i + 32 - mask.leading_zeros() as usize;
        }
        i += 32;
    }
    for (j, &c) in b.iter().enumerate().skip(i) {
        if c.is_ascii_whitespace() {
            if j - start >= min_len {
                spans.push((start, j));
            }
            start = j + 1;
        }
    }
    if n - start >= min_len {
        spans.push((start, n));
    }
    spans
}

/// [`nonspace_spans_at_least_avx2`] over 64 bytes a step. The whole input is
/// classified here, once per scan, where a run function reads one window per
/// token: the wider step is the gain.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn nonspace_spans_at_least_avx512(b: &[u8], min_len: usize) -> Vec<(usize, usize)> {
    use core::arch::x86_64::_mm512_loadu_si512;
    let min_len = min_len.max(1);
    let n = b.len();
    let mut spans = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i + 64 <= n {
        // SAFETY: the 64-byte load is bounded by `i + 64 <= n`, and the lane
        // test runs under the same features as this function.
        let mask =
            unsafe { whitespace_lanes_512(_mm512_loadu_si512(b.as_ptr().add(i).cast())) };
        if mask != 0 {
            // The run reaching the chunk's first whitespace byte; then the
            // runs between whitespace bytes inside the chunk, which reach
            // `min_len` only when it is under the chunk width; then the run
            // opening after the chunk's last whitespace byte.
            let first = mask.trailing_zeros() as usize;
            if i + first - start >= min_len {
                spans.push((start, i + first));
            }
            // A run between two whitespace bytes of this chunk needs `min_len`
            // zero lanes between them, so a chunk with fewer zeros than that
            // in total cannot contain one anywhere and the walk below would push
            // nothing. The walk costs an iteration per whitespace byte, and
            // text with whitespace every few bytes - which is what code is -
            // reaches that condition on most chunks.
            //
            // What the guard is worth, over 3,688,563 bytes of this crate's own
            // src/*.rs, arms alternated four rounds with `leaves` as the
            // control: this scan 1084.06 -> 539.74 us at 4 MB, the blob
            // pre-pass around it -41.5%, and the fused significant lex 3.76 ->
            // 3.12 ms, a ratio of 0.830. The saving is a property of the bytes,
            // not of the guard: it saves time where whitespace is dense and
            // saves nothing on a corpus of long unbroken runs.
            if min_len < 64 && 64 - mask.count_ones() as usize >= min_len {
                let mut rest = mask & (mask - 1);
                let mut prev = first;
                while rest != 0 {
                    let q = rest.trailing_zeros() as usize;
                    if q - prev > min_len {
                        spans.push((i + prev + 1, i + q));
                    }
                    prev = q;
                    rest &= rest - 1;
                }
            }
            start = i + 64 - mask.leading_zeros() as usize;
        }
        i += 64;
    }
    for (j, &c) in b.iter().enumerate().skip(i) {
        if c.is_ascii_whitespace() {
            if j - start >= min_len {
                spans.push((start, j));
            }
            start = j + 1;
        }
    }
    if n - start >= min_len {
        spans.push((start, n));
    }
    spans
}

/// [`whitespace_lanes`] over 64 lanes, where the compare yields the mask
/// itself rather than a vector to be moved into one.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
#[inline]
unsafe fn whitespace_lanes_512(v: core::arch::x86_64::__m512i) -> u64 {
    use core::arch::x86_64::{_mm512_cmpeq_epi8_mask, _mm512_set1_epi8};
    _mm512_cmpeq_epi8_mask(v, _mm512_set1_epi8(9))
        | _mm512_cmpeq_epi8_mask(v, _mm512_set1_epi8(10))
        | _mm512_cmpeq_epi8_mask(v, _mm512_set1_epi8(12))
        | _mm512_cmpeq_epi8_mask(v, _mm512_set1_epi8(13))
        | _mm512_cmpeq_epi8_mask(v, _mm512_set1_epi8(32))
}

/// The lanes of `v` with one of the five whitespace bytes, a bit per
/// lane. The five (9, 10, 12, 13, 32) are not a contiguous range - 11,
/// vertical tab, is not `is_ascii_whitespace` - so each is tested by
/// equality rather than the set by a range.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn whitespace_lanes(v: core::arch::x86_64::__m256i) -> u32 {
    use core::arch::x86_64::{_mm256_cmpeq_epi8, _mm256_movemask_epi8, _mm256_or_si256, _mm256_set1_epi8};
    let ws = _mm256_or_si256(
        _mm256_or_si256(
            _mm256_or_si256(
                _mm256_cmpeq_epi8(v, _mm256_set1_epi8(9)),
                _mm256_cmpeq_epi8(v, _mm256_set1_epi8(10)),
            ),
            _mm256_or_si256(
                _mm256_cmpeq_epi8(v, _mm256_set1_epi8(12)),
                _mm256_cmpeq_epi8(v, _mm256_set1_epi8(13)),
            ),
        ),
        _mm256_cmpeq_epi8(v, _mm256_set1_epi8(32)),
    );
    _mm256_movemask_epi8(ws) as u32
}

/// The positions in `b` of the bytes `X` and `Y`, ascending, each asked for
/// from any position. The bytes are classified sixty-four per step and the
/// positions read off the block's mask, so a hit costs a few instructions where
/// a search restarted at every one cost a call each. The block last classified
/// is kept, so the asks a scan makes inside one block classify it once.
pub struct PairPositions<'a, const X: u8, const Y: u8> {
    b: &'a [u8],
    tier: crate::isa::Tier,
    /// The first byte of the block `mask` covers.
    base: usize,
    /// That block's bytes equal to `X` or `Y`, one bit per byte from `base`.
    mask: u64,
}

/// The quote bytes, `"` and `'`: where a scan over strings finds each string
/// or char literal that may open, and nothing else.
pub type QuotePositions<'a> = PairPositions<'a, b'"', b'\''>;

/// The double quotes and the newlines: where a double-quoted string closes, or
/// where its line ends before it does.
pub type CloseOrNewlinePositions<'a> = PairPositions<'a, b'"', b'\n'>;

impl<'a, const X: u8, const Y: u8> PairPositions<'a, X, Y> {
    #[must_use]
    pub fn new(b: &'a [u8]) -> Self {
        let tier = crate::isa::tier();
        let mask = pair_lanes_at::<X, Y>(b, 0, tier);
        PairPositions { b, tier, base: 0, mask }
    }

    /// The first `X` or `Y` at or past `from`, or `None` where none is left.
    ///
    /// `from` may be anywhere. A scan passes over a string or a char literal
    /// by asking from its end, which is the common ask and stays in the block
    /// it read or moves on from it; one that asks behind the block it read -
    /// a string's close searched for, then the quotes inside it visited after
    /// all - costs the block containing `from` classified again.
    pub fn next_at_or_after(&mut self, from: usize) -> Option<usize> {
        let n = self.b.len();
        if from >= n {
            return None;
        }
        if from < self.base || from >= self.base + 64 {
            self.base = from & !63;
            self.mask = pair_lanes_at::<X, Y>(self.b, self.base, self.tier);
        }
        let mask = self.mask & (!0u64 << (from - self.base));
        if mask != 0 {
            return Some(self.base + mask.trailing_zeros() as usize);
        }
        // The blocks after this one are passed over inside one call, up to the
        // first that contains a hit.
        let (base, mask) = pair_lanes_from::<X, Y>(self.b, self.base + 64, self.tier)?;
        (self.base, self.mask) = (base, mask);
        Some(base + mask.trailing_zeros() as usize)
    }
}

/// The first block at or past `base`, a multiple of sixty-four, that contains
/// an `X` or a `Y`, and its mask; `None` where no block from there does. The
/// whole blocks are passed over inside one call on a rung with a lane test,
/// so a stretch with no hit costs a load and a compare per block and no call.
fn pair_lanes_from<const X: u8, const Y: u8>(b: &[u8], mut base: usize, tier: crate::isa::Tier) -> Option<(usize, u64)> {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: as in `pair_lanes_at`; the last arm's body is
        // compiled for sse2, which every x86-64 CPU has.
        let (at, mask) = if tier >= crate::isa::Tier::V4 {
            unsafe { pair_skip_512::<X, Y>(b, base) }
        } else if tier >= crate::isa::Tier::V3 {
            unsafe { pair_skip_avx2::<X, Y>(b, base) }
        } else if tier >= crate::isa::Tier::V1 {
            unsafe { pair_skip_sse2::<X, Y>(b, base) }
        } else {
            (base, 0)
        };
        if mask != 0 {
            return Some((at, mask));
        }
        base = at;
    }
    while base < b.len() {
        let mask = pair_lanes_at::<X, Y>(b, base, tier);
        if mask != 0 {
            return Some((base, mask));
        }
        base += 64;
    }
    None
}

/// The first whole block from `base` that contains an `X` or a `Y`, with its
/// mask, on 64-byte registers; where none does, the position where the last
/// whole block ends and a mask of zero.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn pair_skip_512<const X: u8, const Y: u8>(b: &[u8], mut base: usize) -> (usize, u64) {
    use core::arch::x86_64::{_mm512_cmpeq_epi8_mask, _mm512_loadu_si512, _mm512_set1_epi8};
    let (x, y) = (_mm512_set1_epi8(X as i8), _mm512_set1_epi8(Y as i8));
    if base > b.len() {
        return (base, 0);
    }
    while b.len() - base >= 64 {
        // SAFETY: `base` is at most `b`'s length, by the test above and then
        // by each step's own, so the loop's test is that the sixty-four
        // bytes from `base` are inside `b`.
        let v = unsafe { _mm512_loadu_si512(b.as_ptr().add(base).cast()) };
        let mask = _mm512_cmpeq_epi8_mask(v, x) | _mm512_cmpeq_epi8_mask(v, y);
        if mask != 0 {
            return (base, mask);
        }
        base += 64;
    }
    (base, 0)
}

/// [`pair_skip_512`] as two thirty-two lane halves per block.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn pair_skip_avx2<const X: u8, const Y: u8>(b: &[u8], mut base: usize) -> (usize, u64) {
    use core::arch::x86_64::{_mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_or_si256, _mm256_set1_epi8};
    let (x, y) = (_mm256_set1_epi8(X as i8), _mm256_set1_epi8(Y as i8));
    if base > b.len() {
        return (base, 0);
    }
    while b.len() - base >= 64 {
        // SAFETY: both thirty-two byte loads are inside the sixty-four bytes
        // from `base`, which the test above and the loop's own keep inside
        // `b`, as in `pair_skip_512`.
        let (low, high) = unsafe { (_mm256_loadu_si256(b.as_ptr().add(base).cast()), _mm256_loadu_si256(b.as_ptr().add(base + 32).cast())) };
        let low = _mm256_movemask_epi8(_mm256_or_si256(_mm256_cmpeq_epi8(low, x), _mm256_cmpeq_epi8(low, y))) as u32;
        let high = _mm256_movemask_epi8(_mm256_or_si256(_mm256_cmpeq_epi8(high, x), _mm256_cmpeq_epi8(high, y))) as u32;
        let mask = u64::from(low) | (u64::from(high) << 32);
        if mask != 0 {
            return (base, mask);
        }
        base += 64;
    }
    (base, 0)
}

/// [`pair_skip_512`] as four sixteen lane quarters per block.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn pair_skip_sse2<const X: u8, const Y: u8>(b: &[u8], mut base: usize) -> (usize, u64) {
    use core::arch::x86_64::{_mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8};
    let (x, y) = (_mm_set1_epi8(X as i8), _mm_set1_epi8(Y as i8));
    if base > b.len() {
        return (base, 0);
    }
    while b.len() - base >= 64 {
        let mut mask = 0u64;
        for quarter in 0..4 {
            // SAFETY: each sixteen byte load is inside the sixty-four bytes
            // from `base`, which the test above and the loop's own keep
            // inside `b`, as in `pair_skip_512`.
            let v = unsafe { _mm_loadu_si128(b.as_ptr().add(base + 16 * quarter).cast()) };
            let lanes = _mm_movemask_epi8(_mm_or_si128(_mm_cmpeq_epi8(v, x), _mm_cmpeq_epi8(v, y))) as u32;
            mask |= u64::from(lanes) << (16 * quarter);
        }
        if mask != 0 {
            return (base, mask);
        }
        base += 64;
    }
    (base, 0)
}

/// The bytes equal to `X` or `Y` among `b[base..base + 64]`, one bit per byte,
/// over as many as `b` has from `base`; the last partial block is read a byte
/// at a time, as is every block on a target with no lane test.
#[cfg_attr(not(target_arch = "x86_64"), allow(unused_variables))]
fn pair_lanes_at<const X: u8, const Y: u8>(b: &[u8], base: usize, tier: crate::isa::Tier) -> u64 {
    let end = (base + 64).min(b.len());
    let block = &b[base..end];
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: the tier is the CPU's own feature report, and
        // a rung implies every rung below it, so reaching an arm is the
        // guarantee that the features its body was compiled for are present.
        if block.len() == 64 {
            if tier >= crate::isa::Tier::V4 {
                return unsafe { pair_lanes_512::<X, Y>(block) };
            }
            if tier >= crate::isa::Tier::V3 {
                return unsafe { pair_lanes_avx2::<X, Y>(block) };
            }
            if tier >= crate::isa::Tier::V1 {
                return unsafe { pair_skip_sse2::<X, Y>(block, 0) }.1;
            }
        }
    }
    let mut mask = 0u64;
    for (i, &c) in block.iter().enumerate() {
        if c == X || c == Y {
            mask |= 1u64 << i;
        }
    }
    mask
}

/// [`pair_lanes_at`]'s block of exactly sixty-four bytes, where the two
/// compares yield the mask itself.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn pair_lanes_512<const X: u8, const Y: u8>(block: &[u8]) -> u64 {
    use core::arch::x86_64::{_mm512_cmpeq_epi8_mask, _mm512_loadu_si512, _mm512_set1_epi8};
    // SAFETY: the caller hands a block of exactly sixty-four bytes.
    let v = unsafe { _mm512_loadu_si512(block.as_ptr().cast()) };
    _mm512_cmpeq_epi8_mask(v, _mm512_set1_epi8(X as i8)) | _mm512_cmpeq_epi8_mask(v, _mm512_set1_epi8(Y as i8))
}

/// [`pair_lanes_512`] as two thirty-two lane halves.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn pair_lanes_avx2<const X: u8, const Y: u8>(block: &[u8]) -> u64 {
    use core::arch::x86_64::{_mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_or_si256, _mm256_set1_epi8};
    let half = |at: usize| {
        // SAFETY: the caller hands a block of exactly sixty-four bytes, so
        // both thirty-two byte loads are inside it.
        let v = unsafe { _mm256_loadu_si256(block.as_ptr().add(at).cast()) };
        let q = _mm256_or_si256(
            _mm256_cmpeq_epi8(v, _mm256_set1_epi8(X as i8)),
            _mm256_cmpeq_epi8(v, _mm256_set1_epi8(Y as i8)),
        );
        _mm256_movemask_epi8(q) as u32 as u64
    };
    half(0) | (half(32) << 32)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn space_run_avx2(b: &[u8]) -> usize {
    use core::arch::x86_64::_mm256_loadu_si256;
    let n = b.len();
    let mut i = 0;
    while i + 32 <= n {
        // SAFETY: the 32-byte load is bounded by `i + 32 <= n`, and the
        // lane test runs under the same feature as this function.
        let mask = unsafe { whitespace_lanes(_mm256_loadu_si256(b.as_ptr().add(i).cast())) };
        if mask != 0xFFFF_FFFF {
            return i + (!mask).trailing_zeros() as usize;
        }
        i += 32;
    }
    i + space_run_scalar(&b[i..])
}

/// [`space_run_avx2`] over 64 bytes a step.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn space_run_avx512(b: &[u8]) -> usize {
    use core::arch::x86_64::_mm512_loadu_si512;
    let n = b.len();
    let mut i = 0;
    while i + 64 <= n {
        // SAFETY: the 64-byte load is bounded by `i + 64 <= n`, and the lane
        // test runs under the same features as this function.
        let mask =
            unsafe { whitespace_lanes_512(_mm512_loadu_si512(b.as_ptr().add(i).cast())) };
        if mask != u64::MAX {
            return i + (!mask).trailing_zeros() as usize;
        }
        i += 64;
    }
    i + space_run_scalar(&b[i..])
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn nonspace_run_avx2(b: &[u8]) -> usize {
    use core::arch::x86_64::_mm256_loadu_si256;
    let n = b.len();
    let mut i = 0;
    while i + 32 <= n {
        // SAFETY: the 32-byte load is bounded by `i + 32 <= n`, and the
        // lane test runs under the same feature as this function.
        let mask = unsafe { whitespace_lanes(_mm256_loadu_si256(b.as_ptr().add(i).cast())) };
        if mask != 0 {
            return i + mask.trailing_zeros() as usize;
        }
        i += 32;
    }
    i + nonspace_run_scalar(&b[i..])
}

/// [`nonspace_run_avx2`] over 64 bytes a step.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn nonspace_run_avx512(b: &[u8]) -> usize {
    use core::arch::x86_64::_mm512_loadu_si512;
    let n = b.len();
    let mut i = 0;
    while i + 64 <= n {
        // SAFETY: the 64-byte load is bounded by `i + 64 <= n`, and the lane
        // test runs under the same features as this function.
        let mask =
            unsafe { whitespace_lanes_512(_mm512_loadu_si512(b.as_ptr().add(i).cast())) };
        if mask != 0 {
            return i + mask.trailing_zeros() as usize;
        }
        i += 64;
    }
    i + nonspace_run_scalar(&b[i..])
}

/// Length of the leading run of ASCII digit bytes (`'0'..='9'`). The lexer
/// scans the integer and fractional parts of a number this way.
#[must_use]
#[inline]
pub fn digit_run(b: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: the tier is resolved once per process from the
        // CPU's own feature report, and a rung implies every rung below it,
        // so reaching an arm is the guarantee that the features its body was
        // compiled for are present.
        if crate::isa::tier() >= crate::isa::Tier::V4 {
            return unsafe { digit_run_avx512(b) };
        }
        if crate::isa::tier() >= crate::isa::Tier::V3 {
            return unsafe { digit_run_avx2(b) };
        }
    }
    digit_run_scalar(b)
}

/// Scalar reference for [`digit_run`].
#[must_use]
pub fn digit_run_scalar(b: &[u8]) -> usize {
    b.iter().take_while(|c| c.is_ascii_digit()).count()
}

/// Offset of the first ASCII digit byte in `b`, or `None` where there is none.
///
/// The mirror of [`digit_run`], which reports where a run of digits stops: the
/// same compare pair, read for the first bit set rather than the first clear. A
/// byte route looking for where a number token could begin reads the input this
/// way rather than one byte at a time.
#[must_use]
#[inline]
pub fn digit_find(b: &[u8]) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY on each arm: the tier is resolved once per process from the
        // CPU's own feature report, and a rung implies every rung below it, so
        // reaching an arm is the guarantee that the features its body was
        // compiled for are present.
        if crate::isa::tier() >= crate::isa::Tier::V4 {
            return unsafe { digit_find_avx512(b) };
        }
        if crate::isa::tier() >= crate::isa::Tier::V3 {
            return unsafe { digit_find_avx2(b) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    if b.len() >= NEON_STEP && crate::isa::tier() == crate::isa::Tier::Neon {
        // SAFETY: the rung is Neon only where the CPU reports Advanced SIMD.
        return unsafe { neon::digit_find(b) };
    }
    digit_find_scalar(b)
}

/// Scalar reference for [`digit_find`].
#[must_use]
pub fn digit_find_scalar(b: &[u8]) -> Option<usize> {
    b.iter().position(u8::is_ascii_digit)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn digit_find_avx2(b: &[u8]) -> Option<usize> {
    use core::arch::x86_64::{
        _mm256_and_si256, _mm256_cmpgt_epi8, _mm256_loadu_si256, _mm256_movemask_epi8,
        _mm256_set1_epi8,
    };
    let n = b.len();
    let mut i = 0;
    while i + 32 <= n {
        // SAFETY: the 32-byte load is bounded by `i + 32 <= n`.
        let v = unsafe { _mm256_loadu_si256(b.as_ptr().add(i).cast()) };
        // `'0'..='9'` is the signed range `b > 47 && 58 > b`.
        let digit = _mm256_and_si256(
            _mm256_cmpgt_epi8(v, _mm256_set1_epi8(47)),
            _mm256_cmpgt_epi8(_mm256_set1_epi8(58), v),
        );
        let mask = _mm256_movemask_epi8(digit) as u32;
        if mask != 0 {
            return Some(i + mask.trailing_zeros() as usize);
        }
        i += 32;
    }
    digit_find_scalar(&b[i..]).map(|k| i + k)
}

/// [`digit_find_avx2`] over 64 bytes a step.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn digit_find_avx512(b: &[u8]) -> Option<usize> {
    use core::arch::x86_64::{_mm512_cmpgt_epi8_mask, _mm512_loadu_si512, _mm512_set1_epi8};
    let n = b.len();
    let mut i = 0;
    while i + 64 <= n {
        // SAFETY: the 64-byte load is bounded by `i + 64 <= n`.
        let v = unsafe { _mm512_loadu_si512(b.as_ptr().add(i).cast()) };
        // `'0'..='9'` is the signed range `b > 47 && 58 > b`.
        let digit: u64 = _mm512_cmpgt_epi8_mask(v, _mm512_set1_epi8(47))
            & _mm512_cmpgt_epi8_mask(_mm512_set1_epi8(58), v);
        if digit != 0 {
            return Some(i + digit.trailing_zeros() as usize);
        }
        i += 64;
    }
    digit_find_scalar(&b[i..]).map(|k| i + k)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn digit_run_avx2(b: &[u8]) -> usize {
    use core::arch::x86_64::{
        _mm256_and_si256, _mm256_cmpgt_epi8, _mm256_loadu_si256, _mm256_movemask_epi8,
        _mm256_set1_epi8,
    };
    let n = b.len();
    let mut i = 0;
    while i + 32 <= n {
        // SAFETY: the 32-byte load is bounded by `i + 32 <= n`.
        let v = unsafe { _mm256_loadu_si256(b.as_ptr().add(i).cast()) };
        // `'0'..='9'` is the signed range `b > 47 && 58 > b`.
        let digit = _mm256_and_si256(
            _mm256_cmpgt_epi8(v, _mm256_set1_epi8(47)),
            _mm256_cmpgt_epi8(_mm256_set1_epi8(58), v),
        );
        let mask = _mm256_movemask_epi8(digit) as u32;
        if mask != 0xFFFF_FFFF {
            return i + (!mask).trailing_zeros() as usize;
        }
        i += 32;
    }
    i + digit_run_scalar(&b[i..])
}

/// [`digit_run_avx2`] over 64 bytes a step.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn digit_run_avx512(b: &[u8]) -> usize {
    use core::arch::x86_64::{_mm512_cmpgt_epi8_mask, _mm512_loadu_si512, _mm512_set1_epi8};
    let n = b.len();
    let mut i = 0;
    while i + 64 <= n {
        // SAFETY: the 64-byte load is bounded by `i + 64 <= n`.
        let v = unsafe { _mm512_loadu_si512(b.as_ptr().add(i).cast()) };
        // `'0'..='9'` is the signed range `b > 47 && 58 > b`.
        let digit: u64 = _mm512_cmpgt_epi8_mask(v, _mm512_set1_epi8(47))
            & _mm512_cmpgt_epi8_mask(_mm512_set1_epi8(58), v);
        if digit != u64::MAX {
            return i + (!digit).trailing_zeros() as usize;
        }
        i += 64;
    }
    i + digit_run_scalar(&b[i..])
}

/// A byte class compiled to the pair of sixteen-entry tables a shuffle
/// instruction indexes, so membership is answered thirty-two bytes at a time.
///
/// `vpshufb` looks up thirty-two bytes against a sixteen-entry table in one
/// instruction, and sixteen entries is four bits of index, so a byte's two
/// nibbles are two lookups and its membership is their meet. `lo[l]` carries a
/// bit for each high nibble `h` under eight such that the byte `h << 4 | l` is
/// in the class, and `hi[h]` carries that one bit.
///
/// Distinct from the searches above in what it answers and therefore in what
/// it costs. [`find`] locates a byte string; this reports which bytes belong
/// to a set, the terms in which a run-length question is asked - a base64
/// blob is a run of at least sixteen base64 bytes, a hash digest a hex run of
/// exactly thirty-two, forty or sixty-four. Those are necessary conditions for
/// their kinds, so an input with no long enough run has no token of the kind,
/// and a scan can answer without lexing.
///
/// It carries no state between bytes, which is what separates it from
/// [`crate::byte_dfa::ByteDfa`]: that steps a table with the value it just
/// loaded, a dependent load chain that cannot vectorize however it is written.
#[derive(Clone, Copy, Debug)]
pub struct ClassTables {
    lo: [u8; 16],
    hi: [u8; 16],
}

impl ClassTables {
    /// The tables for `class`, or `None` where it contains a byte at or above
    /// `0x80`.
    ///
    /// One pair of tables spells the high nibbles nought to seven, so a class
    /// reaching above ASCII cannot be answered by it. Refused rather than
    /// answered over its lower half, because a filter that silently drops the
    /// upper half of a class refuses inputs that match.
    #[must_use]
    pub fn for_class(class: &crate::byte_nfa::ByteClass) -> Option<ClassTables> {
        let mut lo = [0u8; 16];
        for b in 0..=255u8 {
            if !class.has(b) {
                continue;
            }
            if b >= 0x80 {
                return None;
            }
            lo[(b & 0x0F) as usize] |= 1 << (b >> 4);
        }
        let mut hi = [0u8; 16];
        for (h, slot) in hi.iter_mut().enumerate() {
            *slot = if h < 8 { 1 << h } else { 0 };
        }
        Some(ClassTables { lo, hi })
    }

    /// Whether `b` is in the class these tables describe.
    #[must_use]
    pub fn has(&self, b: u8) -> bool {
        self.lo[(b & 0x0F) as usize] & self.hi[((b >> 4) & 0x0F) as usize] != 0
    }

    /// Whether `input` contains a run of at least `least` class bytes.
    ///
    /// What a necessary condition actually asks, and it stops at the first run
    /// that reaches `least` rather than reading to the end. The saving is
    /// entirely in the case where the answer is yes: an input that contains the
    /// run is answered where the run is, and one that does not is read in full
    /// either way, because absence is not knowable from a prefix.
    #[must_use]
    pub fn has_run_of(&self, input: &[u8], least: usize) -> bool {
        if least == 0 {
            return true;
        }
        self.run_scan(input, Some(least)) >= least
    }

    /// The longest run of class bytes in `input`.
    ///
    /// The form a necessary condition takes: a kind whose shortest
    /// token is `n` bytes of this class cannot occur in an input whose longest
    /// run is shorter.
    #[must_use]
    pub fn longest_run(&self, input: &[u8]) -> usize {
        self.run_scan(input, None)
    }

    /// The longest run of class bytes in `input`, stopping once one reaches
    /// `stop_at` where a bound is given.
    ///
    /// One implementation for both questions, so the bounded form cannot drift
    /// from the unbounded one. A bounded scan's answer is the longest run it
    /// saw, which is at least `stop_at` when it stopped early and the true
    /// longest when it did not - enough for a threshold test and not to be
    /// read as a maximum.
    fn run_scan(&self, input: &[u8], stop_at: Option<usize>) -> usize {
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY: as every arm above - `crate::isa::tier` reports the rungs
            // this CPU can run, resolved once for the process, and a rung
            // implies every rung below it.
            if crate::isa::tier() >= crate::isa::Tier::V3 {
                return unsafe { self.run_scan_avx2(input, stop_at) };
            }
        }
        self.run_scan_scalar(input, stop_at)
    }

    /// [`ClassTables::longest_run`] a byte at a time, which is what a target
    /// without AVX2 runs and what the vector path is checked against.
    #[must_use]
    pub fn longest_run_scalar(&self, input: &[u8]) -> usize {
        self.run_scan_scalar(input, None)
    }

    /// [`ClassTables::run_scan`] a byte at a time.
    fn run_scan_scalar(&self, input: &[u8], stop_at: Option<usize>) -> usize {
        let mut longest = 0usize;
        let mut run = 0usize;
        for &b in input {
            if self.has(b) {
                run += 1;
                if run > longest {
                    longest = run;
                    if stop_at.is_some_and(|n| longest >= n) {
                        return longest;
                    }
                }
            } else {
                run = 0;
            }
        }
        longest
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn run_scan_avx2(&self, input: &[u8], stop_at: Option<usize>) -> usize {
        use core::arch::x86_64::{
            __m256i, _mm256_and_si256, _mm256_broadcastsi128_si256, _mm256_cmpeq_epi8,
            _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_set1_epi8, _mm256_setzero_si256,
            _mm256_shuffle_epi8, _mm256_srli_epi16, _mm_loadu_si128,
        };

        // SAFETY: both loads are of sixteen bytes from a sixteen-byte array.
        let lo_tbl =
            _mm256_broadcastsi128_si256(unsafe { _mm_loadu_si128(self.lo.as_ptr().cast()) });
        let hi_tbl =
            _mm256_broadcastsi128_si256(unsafe { _mm_loadu_si128(self.hi.as_ptr().cast()) });
        let low_nibble = _mm256_set1_epi8(0x0F);
        let zero = _mm256_setzero_si256();

        let mut longest = 0usize;
        let mut run = 0usize;
        let mut at = 0usize;

        while at + 32 <= input.len() {
            // SAFETY: the 32-byte load is bounded by `at + 32 <= input.len()`.
            let v: __m256i = unsafe { _mm256_loadu_si256(input.as_ptr().add(at).cast()) };
            let lo_idx = _mm256_and_si256(v, low_nibble);
            // `srli_epi16` shifts sixteen bits at a time, so the byte below
            // each pair brings its top four bits down into this one; the mask
            // removes them and leaves the high nibble alone.
            let hi_idx = _mm256_and_si256(_mm256_srli_epi16::<4>(v), low_nibble);
            let met = _mm256_and_si256(
                _mm256_shuffle_epi8(lo_tbl, lo_idx),
                _mm256_shuffle_epi8(hi_tbl, hi_idx),
            );
            let absent = _mm256_movemask_epi8(_mm256_cmpeq_epi8(met, zero)) as u32;
            let present = !absent;

            // Bit `i` is byte `i`, so a run has three parts: the ones at the
            // bottom continue the run carried in, the ones at the top become
            // the run carried out, and every run between them is whole inside
            // this word. A word that is all ones is not one of the three and
            // extends the carry.
            if present == u32::MAX {
                run += 32;
                if run > longest {
                    longest = run;
                }
            } else {
                let head = present.trailing_ones() as usize;
                run += head;
                if run > longest {
                    longest = run;
                }
                let tail = present.leading_ones() as usize;
                let mut rest = present >> head;
                let mut seen = head;
                while rest != 0 {
                    let gap = rest.trailing_zeros() as usize;
                    rest >>= gap;
                    seen += gap;
                    if rest == 0 {
                        break;
                    }
                    let ones = rest.trailing_ones() as usize;
                    // A run reaching the top of the word is the tail, counted
                    // once below as the carry rather than twice here.
                    if seen + ones < 32 && ones > longest {
                        longest = ones;
                    }
                    rest >>= ones;
                    seen += ones;
                }
                run = tail;
                if run > longest {
                    longest = run;
                }
            }
            // Checked a vector at a time rather than at each of the four
            // places above: the answer a bounded caller wants is a threshold
            // test, and thirty-two bytes of extra reading cannot change it.
            if stop_at.is_some_and(|n| longest >= n) {
                return longest;
            }
            at += 32;
        }

        // The tail, by the same rule as the body so a run crossing into it is
        // one run and not two.
        for &b in &input[at..] {
            if self.has(b) {
                run += 1;
                if run > longest {
                    longest = run;
                }
            } else {
                run = 0;
            }
        }
        longest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every quote of this file's own bytes, asked for from the quote before
    /// it and from positions jumped past the way a scan over strings jumps
    /// them - by strides inside a block, across blocks and over many - is the
    /// quote a byte-by-byte reading finds, and nothing is left past the end.
    /// The same is true of the double quotes and newlines from which a
    /// string's close is read, and of asks that move back, as a scan's do when
    /// it visits the quotes inside a string whose close it has already read.
    #[test]
    fn pair_positions_are_the_bytes_a_reading_finds() {
        fn check<const X: u8, const Y: u8>(text: &[u8]) {
            let want: Vec<usize> =
                text.iter().enumerate().filter(|&(_, &c)| c == X || c == Y).map(|(i, _)| i).collect();
            assert!(want.len() > 100, "the file has the bytes to find");
            let first_at_or_after = |from: usize| want[want.partition_point(|&q| q < from)..].first().copied();
            for stride in [1usize, 2, 5, 63, 64, 65, 200, 4097] {
                let mut found = PairPositions::<'_, X, Y>::new(text);
                let mut from = 0;
                let mut handed = 0;
                while let Some(p) = found.next_at_or_after(from) {
                    assert_eq!(Some(p), first_at_or_after(from), "from {from}, stride {stride}");
                    handed += 1;
                    from = p + stride;
                }
                assert_eq!(first_at_or_after(from), None, "stride {stride}: a byte at or past {from} was not handed out");
                if stride == 1 {
                    assert_eq!(handed, want.len());
                }
            }
            // From the end of the text back to its start, then back and forth
            // across the first blocks' edges.
            let mut found = PairPositions::<'_, X, Y>::new(text);
            for from in (0..text.len()).rev().step_by(37).chain([0, 130, 1, 64, 63, 5000, 64, 0]) {
                assert_eq!(found.next_at_or_after(from), first_at_or_after(from), "from {from}, asked out of order");
            }
            assert_eq!(found.next_at_or_after(text.len()), None);
            assert_eq!(found.next_at_or_after(text.len() + 100), None);
        }
        let text: &[u8] = include_bytes!("byte_simd.rs");
        check::<b'"', b'\''>(text);
        check::<b'"', b'\n'>(text);
        assert_eq!(QuotePositions::new(b"").next_at_or_after(0), None);
        assert_eq!(QuotePositions::new(b"no quote here").next_at_or_after(0), None);
        assert_eq!(CloseOrNewlinePositions::new(b"no close here").next_at_or_after(0), None);
    }

    /// A needle of one byte is found by words where a byte at a step finds
    /// it: for bytes at both ends of the range and beside the values the
    /// zero test's borrow passes through, at every position of every length to
    /// 40, among bytes one bit and one count away from it, and where it is
    /// not there.
    #[test]
    fn a_one_byte_needle_is_found_by_words_as_a_byte_at_a_step_finds_it() {
        for byte in [0x00u8, 0x01, 0x22, 0x7F, 0x80, 0x81, 0xFE, 0xFF] {
            for filler in [byte ^ 0x01, byte.wrapping_add(1), byte.wrapping_sub(1), byte ^ 0x80] {
                for len in 0..=40usize {
                    let none = vec![filler; len];
                    assert_eq!(find_scalar(&none, &[byte]), None, "{byte:#04X} among {len} of {filler:#04X}");
                    for at in 0..len {
                        let mut one = none.clone();
                        one[at] = byte;
                        assert_eq!(find_scalar(&one, &[byte]), Some(at), "{byte:#04X} at {at} of {len} among {filler:#04X}");
                        // A second one after it does not move the answer.
                        one[len - 1] = byte;
                        assert_eq!(find_scalar(&one, &[byte]), Some(at), "{byte:#04X} at {at} and at the end of {len}");
                    }
                }
            }
        }
    }

    /// A block asked for past the bytes contains no pair, however far past, and
    /// no body loads from it: a kernel tests the position against the length
    /// before its first load, with no sum that could wrap.
    #[test]
    fn a_block_asked_for_past_the_bytes_contains_no_pair_and_is_not_read() {
        let text = vec![b'"'; 200];
        let tier = crate::isa::tier();
        assert_eq!(pair_lanes_from::<b'"', b'\''>(&text, 128, tier), Some((128, u64::MAX)), "a whole block of quotes");
        assert_eq!(pair_lanes_from::<b'"', b'\''>(&text, 192, tier), Some((192, 0xFF)), "the last eight bytes");
        for base in [256usize, 320, 1 << (usize::BITS - 24), usize::MAX & !63] {
            assert_eq!(pair_lanes_from::<b'"', b'\''>(&text, base, tier), None, "a block from {base} of 200 bytes");
        }
    }

    /// A quote after a stretch of blocks that contain none is found from every
    /// position before it, at lengths about the edges of a block, and past it
    /// nothing is: the whole blocks are passed over in one call and the last
    /// part of a block is read after them.
    #[test]
    fn a_pair_is_found_past_blocks_that_contain_none() {
        for len in [0usize, 1, 63, 64, 65, 127, 128, 129, 191, 192, 193, 1_000] {
            for at in (0..len).filter(|at| at % 7 == 0 || at % 64 >= 62 || *at + 3 >= len) {
                for &value in b"\"'" {
                    let mut text = vec![b'a'; len];
                    text[at] = value;
                    for from in (0..=len).filter(|from| from % 5 == 0 || from % 64 >= 62 || from.abs_diff(at) < 3) {
                        let want = (from <= at).then_some(at);
                        assert_eq!(QuotePositions::new(&text).next_at_or_after(from), want, "a quote at {at} of {len}, asked from {from}");
                    }
                    let mut quotes = QuotePositions::new(&text);
                    assert_eq!(quotes.next_at_or_after(0), Some(at), "a quote at {at} of {len}");
                    assert_eq!(quotes.next_at_or_after(at + 1), None, "past the quote at {at} of {len}");
                    assert_eq!(quotes.next_at_or_after(0), Some(at), "asked again from the start, a quote at {at} of {len}");
                }
            }
            let none = vec![b'a'; len];
            assert_eq!(QuotePositions::new(&none).next_at_or_after(0), None, "{len} bytes with no quote");
        }
    }

    #[test]
    fn digit_find_matches_scalar() {
        // The tier arms are what this checks: a haystack crossing many vector
        // windows and with bytes >= 128, read for the first digit rather
        // than the end of a run, so a mask taken for the wrong bit shows here.
        let big: Vec<u8> = (0..6000u32)
            .map(|i| {
                let r = i.wrapping_mul(2_654_435_761) >> 23;
                match r % 5 {
                    0 => (r & 0xFF) as u8,
                    1 => b'0' + (r % 10) as u8,
                    2 => b' ',
                    _ => b'a' + (r % 26) as u8,
                }
            })
            .collect();
        for start in [0usize, 1, 31, 32, 33, 63, 64, 65, 1000, 5999] {
            let tail = &big[start.min(big.len())..];
            assert_eq!(digit_find(tail), digit_find_scalar(tail), "from {start}");
        }
        // The edges of the vector loop: nothing at all, no digit anywhere, one
        // in the first lane, one in the last lane of a full 64-byte block, and
        // one past every full block so only the scalar tail finds it.
        assert_eq!(digit_find(b""), None);
        assert_eq!(digit_find(&[b'x'; 200]), None);
        let mut first = [b'x'; 200];
        first[0] = b'7';
        assert_eq!(digit_find(&first), Some(0));
        let mut block = [b'x'; 200];
        block[63] = b'7';
        assert_eq!(digit_find(&block), Some(63));
        let mut tail = [b'x'; 200];
        tail[199] = b'7';
        assert_eq!(digit_find(&tail), Some(199));
    }

    #[test]
    fn run_finders_match_scalar() {
        // A haystack crossing many 32-byte windows, including bytes >= 128.
        let big: Vec<u8> = (0..6000u32)
            .map(|i| {
                let r = i.wrapping_mul(2_654_435_761) >> 23;
                if r % 4 == 0 {
                    (r & 0xFF) as u8
                } else {
                    b" \t\n0189abcXYZ_"[(r % 13) as usize]
                }
            })
            .collect();
        for start in [0usize, 1, 5, 31, 32, 33, 63, 64, 100, 1000, 5990, 5999] {
            let s = &big[start..];
            assert_eq!(space_run(s), space_run_scalar(s), "space @ {start}");
            assert_eq!(digit_run(s), digit_run_scalar(s), "digit @ {start}");
        }
        assert_eq!(space_run(b"   \t\nx"), 5);
        assert_eq!(space_run(b"\x0b spaces"), 0); // vertical tab is not whitespace
        assert_eq!(digit_run(b"0123456789012345678901234567890123!"), 34);
        assert_eq!(digit_run(b"12.5"), 2);
    }

    /// One round of where the lexer's runs spend their time on each body, for
    /// a runner that calls it once per round: over the file `TREX_LEX_FIXTURE`
    /// names, the word, space, non-space and digit runs are each called at
    /// every position where a run of their class opens, on the AVX-512 body, on
    /// the AVX2 body, on the scalar form the rungs without a body run, and on
    /// the AVX-512 body again, whose time over the first is what two readings
    /// of one body differ by in a round, in an order the round `TREX_ROUND`
    /// names rotates. Each arm prints its milliseconds; on a CPU without
    /// AVX-512 the round prints no arm.
    #[cfg(target_arch = "x86_64")]
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_LEX_FIXTURE and TREX_ROUND"]
    fn where_the_lexers_runs_spend_their_time_on_each_body() {
        type Body = unsafe fn(&[u8]) -> usize;
        /// A run's name, the positions where it opens, its AVX-512 and AVX2
        /// bodies and its scalar form.
        type Run = (&'static str, Vec<usize>, Body, Body, fn(&[u8]) -> usize);
        if crate::isa::tier() < crate::isa::Tier::V4 {
            return;
        }
        let path = std::env::var("TREX_LEX_FIXTURE").expect("TREX_LEX_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let all = std::fs::read(&path).expect("the fixture reads");
        // The positions where a run of each class opens: a byte of the class
        // after one that is not, the class read off the scalar form of its run.
        let opens = |scalar: fn(&[u8]) -> usize| -> Vec<usize> {
            let mut held = false;
            let mut at = Vec::new();
            for i in 0..all.len() {
                let is = scalar(&all[i..=i]) == 1;
                if is && !held {
                    at.push(i);
                }
                held = is;
            }
            at
        };
        let runs: [Run; 4] = [
            ("word run", opens(word_run_scalar), word_run_avx512 as Body, word_run_avx2 as Body, word_run_scalar),
            ("space run", opens(space_run_scalar), space_run_avx512 as Body, space_run_avx2 as Body, space_run_scalar),
            ("nonspace run", opens(nonspace_run_scalar), nonspace_run_avx512 as Body, nonspace_run_avx2 as Body, nonspace_run_scalar),
            ("digit run", opens(digit_run_scalar), digit_run_avx512 as Body, digit_run_avx2 as Body, digit_run_scalar),
        ];
        for (name, at, wide, narrow, scalar) in &runs {
            for &place in at.iter().step_by(997) {
                let rest = &all[place..];
                // SAFETY: the rung is x86-64-v4, which has every feature both
                // bodies were compiled for.
                let (w, n) = unsafe { (wide(rest), narrow(rest)) };
                assert_eq!((w, n), (scalar(rest), scalar(rest)), "{name} at {place}");
            }
        }
        let mut arms: Vec<(String, usize, Body)> = Vec::new();
        for (k, (name, _, wide, narrow, scalar)) in runs.iter().enumerate() {
            arms.push((format!("{name} v4"), k, *wide));
            arms.push((format!("{name} v3"), k, *narrow));
            arms.push((format!("{name} scalar"), k, *scalar as Body));
            arms.push((format!("{name} v4 again"), k, *wide));
        }
        for k in 0..arms.len() {
            let (label, which, body) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            let mut seen = 0usize;
            let body = std::hint::black_box(*body);
            for &place in &runs[*which].1 {
                // SAFETY: as above.
                seen += unsafe { body(&all[place..]) };
            }
            std::hint::black_box(seen);
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    #[test]
    fn word_run_matches_scalar() {
        // A haystack that crosses many 32-byte windows and mixes word and
        // non-word bytes, including bytes >= 128 (non-word, negative i8).
        let big: Vec<u8> = (0..5000u32)
            .map(|i| {
                let r = i.wrapping_mul(2_654_435_761) >> 24;
                // Bias toward word bytes so runs span SIMD windows.
                if r % 5 == 0 { (r & 0xFF) as u8 } else { b"abcXYZ_0189"[(r % 11) as usize] }
            })
            .collect();
        for start in [0usize, 1, 5, 31, 32, 33, 63, 64, 100, 1000, 4990, 4999] {
            assert_eq!(
                word_run(&big[start..]),
                word_run_scalar(&big[start..]),
                "mismatch at start {start}"
            );
        }
        // Edge cases: empty, immediate non-word, and a run ending exactly on
        // each window width so the vector loop and its tail both decide one.
        assert_eq!(word_run(b""), 0);
        assert_eq!(word_run(b" abc"), 0);
        assert_eq!(word_run(b"abcdefghijklmnopqrstuvwxyz012345!"), 32);
        assert_eq!(word_run(b"name_1 rest"), 6);
        for len in [31usize, 32, 33, 63, 64, 65, 127, 128, 129] {
            let mut run: Vec<u8> = std::iter::repeat_n(b'w', len).collect();
            run.push(b' ');
            run.extend_from_slice(b"tail");
            assert_eq!(word_run(&run), len, "a run of {len} word bytes");
            assert_eq!(word_run_scalar(&run), len, "the scalar reference at {len}");
        }
    }

    #[test]
    fn a_letter_run_reads_as_its_scalar_reference_on_every_body() {
        // Chars of two bytes and of three, from blocks of letters and from
        // blocks with other chars, repeated into runs that cross many
        // windows of either width, broken by a char of the other width, by an
        // ASCII byte, by a stray continuation byte, by a lead cut short and by
        // the end of the input.
        let pieces: [&str; 12] = [
            "\u{43c}\u{43e}\u{441}\u{43a}\u{432}\u{430}",
            "\u{3b1}\u{3b2}\u{3b3}",
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd}",
            "\u{e9}\u{e8}",
            "\u{d7}",
            "\u{6771}\u{4eac}\u{90fd}",
            "\u{d55c}\u{ad6d}\u{c5b4}",
            "\u{3042}\u{30ab}",
            "\u{2014}",
            " ",
            "a",
            "\u{1f600}",
        ];
        let mut input = Vec::new();
        let mut x = 0x2545_F491_4F6C_DD1D_u64;
        for _ in 0..3000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let piece = pieces[(x % 12) as usize];
            for _ in 0..(x >> 8) % 9 {
                input.extend_from_slice(piece.as_bytes());
            }
            match (x >> 20) % 16 {
                0 => input.push(0x80),
                1 => input.push(0xD0),
                2 => input.push(0xE4),
                _ => {}
            }
        }
        for at in 0..input.len() {
            let b = &input[at..];
            let Some(width) = letter_width(b[0]) else {
                assert_eq!(letter_run(b), 0, "at {at}");
                continue;
            };
            let want = letter_run_scalar(b, width);
            assert_eq!(letter_run(b), want, "at {at}");
            #[cfg(target_arch = "x86_64")]
            {
                if std::is_x86_feature_detected!("avx2") {
                    assert_eq!(unsafe { letter_run_avx2(b, width) }, want, "AVX2 at {at}");
                }
                if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") {
                    assert_eq!(unsafe { letter_run_avx512(b, width) }, want, "AVX-512 at {at}");
                }
            }
        }
        assert_eq!(letter_run(b""), 0);
    }

    #[test]
    fn beyond_ascii_reads_as_a_byte_at_a_time_on_every_body() {
        // Plain ASCII of every length to past three steps of 64 bytes, and the
        // same with one byte beyond ASCII at each position in turn, every value
        // of such a byte met along the way.
        let mut x = 0x0123_4567_89AB_CDEF_u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let check = |input: &[u8], want: bool, what: &str| {
            assert_eq!(beyond_ascii_scalar(input), want, "scalar, {what}");
            assert_eq!(beyond_ascii(input), want, "{what}");
            #[cfg(target_arch = "x86_64")]
            {
                if std::is_x86_feature_detected!("sse2") {
                    assert_eq!(unsafe { beyond_ascii_sse2(input) }, want, "SSE2, {what}");
                }
                if std::is_x86_feature_detected!("avx2") {
                    assert_eq!(unsafe { beyond_ascii_avx2(input) }, want, "AVX2, {what}");
                }
                if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") {
                    assert_eq!(unsafe { beyond_ascii_avx512(input) }, want, "AVX-512, {what}");
                }
            }
        };
        for len in 0..200_usize {
            let plain: Vec<u8> = (0..len).map(|_| (next() >> 40) as u8 & 0x7F).collect();
            check(&plain, false, &format!("plain, len {len}"));
            for at in 0..len {
                let mut input = plain.clone();
                input[at] = 0x80 | (next() >> 32) as u8;
                check(&input, true, &format!("len {len}, beyond at {at}"));
            }
        }
    }

    #[test]
    fn beyond_ascii_reach_reads_as_a_count_a_byte_at_a_time_on_every_body() {
        // Inputs of every length to past three steps of 64 bytes, with bytes
        // beyond ASCII placed none, sparse, dense and every one, each asked
        // for counts from none to past the input's own.
        let mut x = 0x0123_4567_89AB_CDEF_u64;
        for len in 0..200_usize {
            for density in [0_u64, 1, 8, 32, 64] {
                let input: Vec<u8> = (0..len)
                    .map(|_| {
                        x ^= x << 13;
                        x ^= x >> 7;
                        x ^= x << 17;
                        if x % 64 < density { 0x80 | (x >> 32) as u8 } else { (x >> 40) as u8 & 0x7F }
                    })
                    .collect();
                let held = input.iter().filter(|&&c| c >= 0x80).count();
                for count in [0, 1, 2, 63, 64, 65, held.saturating_sub(1), held, held + 1, len + 1] {
                    let want = held >= count;
                    assert_eq!(beyond_ascii_reach_scalar(&input, count), want, "scalar, len {len}, count {count}");
                    assert_eq!(beyond_ascii_reach(&input, count), want, "len {len}, density {density}, count {count}");
                    #[cfg(target_arch = "x86_64")]
                    {
                        if std::is_x86_feature_detected!("sse2") {
                            assert_eq!(unsafe { beyond_ascii_reach_sse2(&input, count) }, want, "SSE2, len {len}, count {count}");
                        }
                        if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("popcnt") {
                            assert_eq!(unsafe { beyond_ascii_reach_avx2(&input, count) }, want, "AVX2, len {len}, count {count}");
                        }
                        if std::is_x86_feature_detected!("avx512f")
                            && std::is_x86_feature_detected!("avx512bw")
                            && std::is_x86_feature_detected!("popcnt")
                        {
                            assert_eq!(unsafe { beyond_ascii_reach_avx512(&input, count) }, want, "AVX-512, len {len}, count {count}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_letter_run_takes_only_letters_and_its_marks_are_the_blocks_of_letters() {
        // Every sequence of two bytes and of three that a run takes whole is
        // one well-formed char, and alphabetic.
        for lead in 0xC2..=0xDF_u8 {
            for second in 0x80..=0xBF_u8 {
                let bytes = [lead, second];
                if letter_run_scalar(&bytes, 2) == 2 {
                    let (c, len) = crate::lexer::utf8_char_at(&bytes, 0);
                    assert!(len == 2 && c.is_alphabetic(), "{bytes:02x?}");
                }
            }
        }
        for lead in 0xE0..=0xEF_u8 {
            for second in 0x80..=0xBF_u8 {
                for third in 0x80..=0xBF_u8 {
                    let bytes = [lead, second, third];
                    if letter_run_scalar(&bytes, 3) == 3 {
                        let (c, len) = crate::lexer::utf8_char_at(&bytes, 0);
                        assert!(len == 3 && c.is_alphabetic(), "{bytes:02x?}");
                    }
                }
            }
        }
        // A block is marked exactly where every value in it is a letter.
        let all_letters = |first: u32, count: u32| {
            (first..first + count).all(|at| char::from_u32(at).is_some_and(char::is_alphabetic))
        };
        for block in 0..32_u32 {
            let marked = crate::lexer::LETTER_BLOCKS_2[block as usize] != 0;
            assert_eq!(marked, all_letters(block << 6, 64), "two-byte block {block}");
        }
        for block in 0..16_u32 {
            let marked = crate::lexer::LETTER_BLOCKS_3[block as usize] != 0;
            assert_eq!(marked, all_letters(block << 12, 4096), "three-byte block {block}");
        }
    }

    #[test]
    fn every_run_function_matches_its_reference_at_both_window_widths() {
        // A run ending exactly on each width, and one byte either side of it,
        // so the vector loop decides some and its tail decides others on a
        // 32-byte step and on a 64-byte one.
        for len in [0usize, 1, 31, 32, 33, 63, 64, 65, 127, 128, 129, 200] {
            for (class, other) in [(b'w', b' '), (b'7', b'x'), (b' ', b'w'), (b'x', b'\n')] {
                let mut run: Vec<u8> = std::iter::repeat_n(class, len).collect();
                run.push(other);
                run.extend_from_slice(b"tail rest");
                assert_eq!(word_run(&run), word_run_scalar(&run), "word at {len}");
                assert_eq!(digit_run(&run), digit_run_scalar(&run), "digit at {len}");
                assert_eq!(space_run(&run), space_run_scalar(&run), "space at {len}");
                assert_eq!(
                    nonspace_run(&run),
                    nonspace_run_scalar(&run),
                    "nonspace at {len}"
                );
            }
        }
    }

    /// A space run gives what the scalar form gives at every start of up to
    /// three bytes of whitespace, the near miss (vertical tab) and other
    /// bytes, alone and followed by a run long enough for the body on
    /// registers.
    #[test]
    fn a_short_space_run_is_read_as_the_scalar_form_reads_it() {
        let alphabet = [b' ', b'\t', b'\n', b'\r', 0x0C, 11, b'a', b'_', 0x80];
        let tail = [b' '; 80];
        for &a in &alphabet {
            for &b in &alphabet {
                for &c in &alphabet {
                    for len in 0..=3usize {
                        let head = [a, b, c];
                        let short = &head[..len];
                        assert_eq!(space_run(short), space_run_scalar(short), "{short:?}");
                        let mut long = short.to_vec();
                        long.extend_from_slice(&tail);
                        assert_eq!(space_run(&long), space_run_scalar(&long), "{short:?} before eighty spaces");
                    }
                }
            }
        }
    }

    #[test]
    fn nonspace_run_matches_scalar() {
        // Whitespace bytes and the near miss (11, vertical tab, is not one)
        // scattered through long runs of everything else, so the SIMD
        // windows contain both and every whitespace byte ends a run where the
        // scalar reference says.
        let big: Vec<u8> = (0..5000u32)
            .map(|i| {
                let r = i.wrapping_mul(2_654_435_761) >> 24;
                match r % 23 {
                    0 => b' ',
                    1 => b'\n',
                    2 => b'\t',
                    3 => 11,
                    _ => b"abcXYZ_0189+/=."[(r % 15) as usize],
                }
            })
            .collect();
        for start in [0usize, 1, 5, 31, 32, 33, 63, 64, 100, 1000, 4990, 4999] {
            assert_eq!(
                nonspace_run(&big[start..]),
                nonspace_run_scalar(&big[start..]),
                "mismatch at start {start}"
            );
        }
        assert_eq!(nonspace_run(b""), 0);
        assert_eq!(nonspace_run(b" abc"), 0);
        assert_eq!(nonspace_run(b"abcdefghijklmnopqrstuvwxyz012345 "), 32);
        assert_eq!(nonspace_run(b"name_1\x0bx rest"), 8);
        assert_eq!(nonspace_run(b"\x0c"), 0);
    }

    #[test]
    fn nonspace_spans_match_scalar() {
        // Whitespace at chunk edges, runs crossing chunks, runs at both ends
        // and none at all; every min_len around the chunk width, where the
        // SIMD path changes shape, matches the scalar reference.
        let big: Vec<u8> = (0..6000u32)
            .map(|i| {
                let r = i.wrapping_mul(2_654_435_761) >> 24;
                if r % 41 == 0 || i % 1000 == 31 || i % 1000 == 32 {
                    b' '
                } else {
                    b"abcXYZ_0189+/=."[(r % 15) as usize]
                }
            })
            .collect();
        // The ladder crosses both chunk widths, 32 and 64, because each SIMD
        // path changes shape where `min_len` reaches its own.
        for min_len in [1usize, 2, 16, 31, 32, 33, 48, 63, 64, 65, 100, 1000] {
            for start in [0usize, 1, 31, 32, 33, 63, 64, 65, 100, 127, 128, 5990] {
                assert_eq!(
                    nonspace_spans_at_least(&big[start..], min_len),
                    nonspace_spans_at_least_scalar(&big[start..], min_len),
                    "min_len {min_len} from {start}"
                );
            }
        }
        assert_eq!(nonspace_spans_at_least(b"", 1), Vec::new());
        assert_eq!(nonspace_spans_at_least(b"   ", 1), Vec::new());
        assert_eq!(nonspace_spans_at_least(b"abc", 3), vec![(0, 3)]);
        assert_eq!(nonspace_spans_at_least(b"abc def", 3), vec![(0, 3), (4, 7)]);
        assert_eq!(nonspace_spans_at_least(b"ab cdef", 3), vec![(3, 7)]);
        let long: Vec<u8> =
            std::iter::repeat_n(b'x', 70).chain(*b"\n").chain(std::iter::repeat_n(b'y', 47)).collect();
        assert_eq!(nonspace_spans_at_least(&long, 48), vec![(0, 70)]);
    }

    #[test]
    fn dispatched_find_matches_scalar_on_small_cases() {
        let cases: &[(&[u8], &[u8])] = &[
            (b"hello world", b"world"),
            (b"hello world", b"xyz"),
            (b"aaaaaaab", b"ab"),
            (b"abcabcabc", b"cab"),
            (b"", b"x"),
            (b"x", b""),
            (b"needle at end NEEDLE", b"NEEDLE"),
            (b"\x00\x01\x02\x03", b"\x02\x03"),
        ];
        for &(h, n) in cases {
            assert_eq!(find(h, n), find_scalar(h, n), "h={h:?} n={n:?}");
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn each_simd_path_matches_scalar_on_large_input() {
        // A long pseudo-random haystack that crosses many SIMD chunks.
        let big: Vec<u8> =
            (0..5000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let needles: Vec<&[u8]> = vec![
            &big[0..1],
            &big[100..104],
            &big[2500..2506],
            &big[4996..5000], // only at the very end, past the last window
            &big[1000..1100], // longer than the window the probe reads
            b"\xff\xff\xff",
            b"\xff\xff", // first byte and last byte the same
        ];
        if std::is_x86_feature_detected!("avx2") {
            for nd in &needles {
                assert_eq!(unsafe { find_avx2(&big, nd) }, find_scalar(&big, nd));
            }
        }
        if std::is_x86_feature_detected!("sse2") {
            for nd in &needles {
                assert_eq!(unsafe { find_sse2(&big, nd) }, find_scalar(&big, nd));
            }
        }
        // The real AVX-512 path, exercised only where the hardware has it.
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") {
            for nd in &needles {
                assert_eq!(unsafe { find_avx512(&big, nd) }, find_scalar(&big, nd));
            }
        }
    }

    /// A prepared needle finds what the scalar baseline finds, on every path this
    /// machine can run: needles of every length at every offset of a haystack
    /// that contains them more than once, a needle only at the very end, one
    /// longer than a window, one not in the haystack, and a haystack shorter than
    /// a window. The two bytes it probes can be anywhere in the needle, so the
    /// needles run with the rare bytes at each end and in the middle.
    #[test]
    fn a_prepared_needle_finds_what_the_scalar_baseline_finds() {
        let big: Vec<u8> = (0..5000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let text = b"the quick brown fox jumps over the lazy dog, zqx at the end\n".repeat(30);
        let mut needles: Vec<Vec<u8>> = vec![
            big[4996..5000].to_vec(),
            big[1000..1100].to_vec(),
            b"\xff\xff\xff".to_vec(),
            b"\xff\xff".to_vec(),
            b"the".to_vec(),
            b"zqx".to_vec(),
            b"qthe".to_vec(),
            b"the q".to_vec(),
            b"e zq e".to_vec(),
            b"not here at all".to_vec(),
            b"e".to_vec(),
            Vec::new(),
        ];
        for length in 1..80 {
            needles.extend((0..600).step_by(37).map(|at| text[at..at + length].to_vec()));
        }
        let check = |found: Option<usize>, haystack: &[u8], needle: &[u8]| {
            assert_eq!(found, find_scalar(haystack, needle), "needle {:?}", String::from_utf8_lossy(needle));
        };
        for needle in &needles {
            let finder = Finder::new(needle);
            assert!(finder.low <= finder.high);
            assert_eq!(finder.needle(), needle.as_slice());
            for haystack in [big.as_slice(), &text, &text[..1], &text[..31], &text[..65], &text[3..200], b""] {
                check(finder.find(haystack), haystack, needle);
                #[cfg(target_arch = "x86_64")]
                if !needle.is_empty() && needle.len() <= haystack.len() {
                    if std::is_x86_feature_detected!("avx2") {
                        check(unsafe { finder.find_avx2(haystack) }, haystack, needle);
                    }
                    if std::is_x86_feature_detected!("sse2") {
                        check(unsafe { finder.find_sse2(haystack) }, haystack, needle);
                    }
                    if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") {
                        check(unsafe { finder.find_avx512(haystack) }, haystack, needle);
                    }
                }
            }
        }
    }

    /// It probes its two rarest bytes, the first of a run in a tie.
    #[test]
    fn a_prepared_needle_probes_its_rarest_bytes() {
        let probes = |needle: &[u8]| {
            let finder = Finder::new(needle);
            (finder.low, finder.high)
        };
        assert_eq!(probes(b"the whale"), (1, 4), "w, then the first h");
        assert_eq!(probes(b"zqx"), (0, 1));
        assert_eq!(probes(b"a"), (0, 0));
        assert_eq!(probes(b"aa"), (0, 1));
        assert_eq!(probes(b""), (0, 0));
    }

    /// Every vector path finds what one position at a time finds, from every
    /// start, at every width, with groups kept separate, over haystacks long
    /// enough to cross many vectors and short enough to be all tail.
    #[test]
    fn prints_find_what_one_position_at_a_time_finds() {
        let digits = ByteClass::range(b'0', b'9');
        let letter = |byte: u8| ByteClass::just(byte).union(ByteClass::just(byte.to_ascii_uppercase()));
        let groups = [
            vec![vec![digits]],
            vec![vec![digits, digits]],
            vec![vec![digits, digits, digits]],
            vec![vec![letter(b'w'), letter(b'h')], vec![digits, letter(b'z'), letter(b'q')], vec![ByteClass::just(0xE2)]],
            vec![vec![ByteClass::just(b'z')], vec![ByteClass::just(b'q'), ByteClass::just(b'x')]],
            vec![vec![ByteClass::none()]],
            Vec::new(),
        ];
        let big: Vec<u8> = (0..4099u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let quiet: Vec<u8> = (0..4099usize).map(|i| if i % 977 == 0 { b'7' } else { b'a' }).collect();
        let texts: [&[u8]; 7] = [&big, &quiet, &quiet[1..17], &quiet[1..33], &quiet[1..65], b"Wh z", b""];
        for group in &groups {
            let prints = Prints::new(group);
            for text in texts {
                for at in (0..text.len().min(70)).chain([text.len()]) {
                    let walked = prints.find_each(text, at);
                    assert_eq!(prints.find(text, at), walked);
                    #[cfg(target_arch = "x86_64")]
                    for found in print_paths(&prints, text, at) {
                        assert_eq!(found, walked);
                    }
                }
            }
        }
    }

    /// What each vector path this CPU has answers, by its width.
    #[cfg(target_arch = "x86_64")]
    fn print_paths(prints: &Prints, text: &[u8], at: usize) -> Vec<Option<usize>> {
        let mut found = Vec::new();
        // SAFETY: each call is behind the detection of the feature it needs.
        unsafe {
            if std::is_x86_feature_detected!("ssse3") {
                found.push(match prints.width {
                    1 => prints.find_ssse3::<1>(text, at),
                    2 => prints.find_ssse3::<2>(text, at),
                    _widest => prints.find_ssse3::<3>(text, at),
                });
            }
            if std::is_x86_feature_detected!("avx2") {
                found.push(match prints.width {
                    1 => prints.find_avx2::<1>(text, at),
                    2 => prints.find_avx2::<2>(text, at),
                    _widest => prints.find_avx2::<3>(text, at),
                });
            }
            if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") {
                found.push(match prints.width {
                    1 => prints.find_avx512::<1>(text, at),
                    2 => prints.find_avx512::<2>(text, at),
                    _widest => prints.find_avx512::<3>(text, at),
                });
            }
        }
        found
    }

    /// A class is kept exactly where its low and high bits say no more than it
    /// does, which is what makes a class of digits or a letter of either case cost
    /// no false positions.
    #[test]
    fn prints_keep_digits_and_both_cases_exactly() {
        let digits = Prints::new(&[vec![ByteClass::range(b'0', b'9')]]);
        let cased = Prints::new(&[vec![ByteClass::just(b'w').union(ByteClass::just(b'W'))]]);
        for byte in 0..=255u8 {
            assert_eq!(digits.find(&[byte], 0).is_some(), byte.is_ascii_digit(), "{byte}");
            assert_eq!(cased.find(&[byte], 0).is_some(), byte == b'w' || byte == b'W', "{byte}");
        }
    }

    /// The counting searches answer what their scalar baselines answer: the
    /// `n`th occurrence from each end at every `n` from zero (none) to one past
    /// the last (none), and the count, one pass and split, over a haystack that
    /// crosses many blocks and ends partway into one, and over inputs short
    /// enough to be all tail.
    #[test]
    fn the_counting_searches_answer_what_the_scalar_baselines_answer() {
        let big: Vec<u8> = (0..5003u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let texts: Vec<&[u8]> = vec![&big, &big[..1], &big[..15], &big[..31], &big[..63], &big[..65], b"", b"\n\n\n"];
        for text in &texts {
            for byte in [big[0], b'\n', 0xFF] {
                let total = count_byte_scalar(text, byte);
                assert_eq!(count_byte(text, byte), total, "count of {byte} over {} bytes", text.len());
                assert_eq!(count_byte_across(text, byte), total, "split count of {byte} over {} bytes", text.len());
                for n in 0..=total + 1 {
                    assert_eq!(nth_byte(text, byte, n), nth_byte_scalar(text, byte, n), "{n}th {byte}");
                    assert_eq!(nth_byte_back(text, byte, n), nth_byte_back_scalar(text, byte, n), "{n}th {byte} from the end");
                }
            }
        }
    }

    /// Each vector path of the counting searches, called by name where this CPU
    /// has its features, answers what the scalar baseline answers.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn each_counting_path_matches_scalar() {
        let big: Vec<u8> = (0..5003u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let byte = big[7];
        let total = count_byte_scalar(&big, byte);
        let check = |name: &str,
                     nth: &dyn Fn(usize) -> Option<usize>,
                     back: &dyn Fn(usize) -> Option<usize>,
                     count: &dyn Fn() -> usize| {
            assert_eq!(count(), total, "{name} count");
            // From one: a count of zero is answered by the dispatch, before a
            // vector path is chosen.
            for n in 1..=total + 1 {
                assert_eq!(nth(n), nth_byte_scalar(&big, byte, n), "{name} {n}th");
                assert_eq!(back(n), nth_byte_back_scalar(&big, byte, n), "{name} {n}th from the end");
            }
        };
        if std::is_x86_feature_detected!("sse2") {
            // SAFETY: each call is behind the detection of the feature it needs.
            check(
                "sse2",
                &|n| unsafe { nth_byte_sse2(&big, byte, n) },
                &|n| unsafe { nth_byte_back_sse2(&big, byte, n) },
                &|| unsafe { count_byte_sse2(&big, byte) },
            );
            // Every position a match, over more blocks than the byte counters
            // take before they are added out.
            let feeds = vec![b'\n'; 5_003];
            // SAFETY: as above.
            assert_eq!(unsafe { count_byte_sse2(&feeds, b'\n') }, 5_003);
            assert_eq!(count_byte(&feeds, b'\n'), 5_003);
        }
        let popcnt = std::is_x86_feature_detected!("popcnt");
        if std::is_x86_feature_detected!("avx2") && popcnt {
            // SAFETY: as above.
            check(
                "avx2",
                &|n| unsafe { nth_byte_avx2(&big, byte, n) },
                &|n| unsafe { nth_byte_back_avx2(&big, byte, n) },
                &|| unsafe { count_byte_avx2(&big, byte) },
            );
        }
        if std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw") && popcnt {
            // SAFETY: as above.
            check(
                "avx512",
                &|n| unsafe { nth_byte_avx512(&big, byte, n) },
                &|n| unsafe { nth_byte_back_avx512(&big, byte, n) },
                &|| unsafe { count_byte_avx512(&big, byte) },
            );
        }
    }

    #[test]
    fn avx512_algorithm_is_byte_exact_via_emulation() {
        // The scalar emulation of the 64-wide AVX-512 algorithm must
        // equal the scalar baseline on every case, which proves the
        // AVX-512 logic is byte-exact on a host that cannot run the real
        // instructions.
        let big: Vec<u8> =
            (0..5000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let needles: Vec<&[u8]> = vec![
            &big[0..1],
            &big[63..67],     // a needle straddling the 64-byte window edge
            &big[64..68],     // a needle at the next window's start
            &big[100..104],
            &big[2500..2506],
            &big[4996..5000], // only at the very end, past the last window
            &big[1000..1100], // longer than the window the probe reads
            b"\xff\xff\xff",
            b"\xff\xff",      // first byte and last byte the same
            b"",
        ];
        for nd in &needles {
            assert_eq!(
                find_avx512_emulated(&big, nd),
                find_scalar(&big, nd),
                "emulated AVX-512 differs from scalar on needle {nd:?}"
            );
        }
        // Also the small/edge cases the dispatcher table covers.
        let cases: &[(&[u8], &[u8])] = &[
            (b"hello world", b"world"),
            (b"hello world", b"xyz"),
            (b"", b"x"),
            (b"x", b""),
            (b"\x00\x01\x02\x03", b"\x02\x03"),
        ];
        for &(h, n) in cases {
            assert_eq!(find_avx512_emulated(h, n), find_scalar(h, n), "h={h:?} n={n:?}");
        }
    }

    /// The literals searched together report what each literal's own search
    /// reports: overlapping occurrences, literals sharing an opening pair, a
    /// one-byte literal and an empty one, haystacks too short to contain a
    /// pair, and one past the size the search splits at, with occurrences at
    /// every distance from a leaf's edge. A group of several literals reports
    /// the union of theirs, each position once: literals sharing a pair and
    /// starting at the same position, overlapping ones, and separate ones.
    #[test]
    fn literals_found_together_are_each_ones_own_find_all() {
        let needles: Vec<&[u8]> = vec![
            b"PK\x03\x04",
            b"PK\x05\x06",
            b"PK",
            b"\x89PNG\r\n\x1a\n",
            b"GIF8",
            b"aa",
            b"aaaa",
            b"a",
            b"",
            b"ab",
            b"ba",
            b"zzzqqq_nowhere",
            b"\x00\x00\x01\xba",
        ];
        let several: Vec<Vec<&[u8]>> = vec![
            vec![b"PK\x03\x04", b"PK\x05\x06", b"PK"],
            vec![b"aa", b"aaaa", b"ab", b"ba"],
            vec![b"GIF8", b"\x89PNG\r\n\x1a\n", b"", b"zzzqqq_nowhere"],
        ];
        let mut groups: Vec<&[&[u8]]> = needles.iter().map(std::slice::from_ref).collect();
        groups.extend(several.iter().map(Vec::as_slice));
        let literals = Literals::new(&groups);
        let check = |hay: &[u8]| {
            let got = literals.find_all(hay);
            assert_eq!(got.len(), groups.len());
            for (i, needle) in needles.iter().enumerate() {
                assert_eq!(got[i], find_all(hay, needle), "literal {i} ({needle:?}) over {} bytes", hay.len());
            }
            for (k, group) in several.iter().enumerate() {
                let mut union: Vec<usize> = group.iter().flat_map(|needle| find_all(hay, needle)).collect();
                union.sort_unstable();
                union.dedup();
                assert_eq!(got[needles.len() + k], union, "group {k} over {} bytes", hay.len());
            }
        };
        for hay in [&b""[..], b"a", b"P", b"PK", b"aaaaaaa", b"abababab", b"PK\x03\x04PK\x05\x06PKPK"] {
            check(hay);
        }
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut big: Vec<u8> = (0..FIND_ALL_PARALLEL_THRESHOLD + 70_001)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 40) as u8
            })
            .collect();
        let mut at = 5;
        let mut k = 0;
        while at + 16 < big.len() {
            let planted = needles[k % needles.len()];
            big[at..at + planted.len()].copy_from_slice(planted);
            at += 997 + k % 13;
            k += 1;
        }
        big[1000..1024].copy_from_slice(&[b'a'; 24]);
        check(&big);
        check(&big[..300_000]);
    }

    /// The split search reports what the one-pass search reports, in every
    /// case a boundary makes: an occurrence straddling one, two
    /// occurrences overlapping across one, a needle longer than a leaf's
    /// slice, and a needle that occurs nowhere.
    #[test]
    fn the_split_find_all_reports_what_one_pass_reports() {
        let mut hay = Vec::new();
        for i in 0..20_000u32 {
            hay.extend_from_slice(format!("let value_{i} = {i} ; call_{i}(alpha) ;\n").as_bytes());
        }
        // Overlapping occurrences, so a leaf that reported only the first per
        // window would differ; and a run of them long enough to cross a leaf.
        hay.extend_from_slice(&b"aaaaaaaaaaaaaaaaaaaaaaaa\n".repeat(400));
        for needle in [
            &b"let"[..],
            &b"alpha"[..],
            &b"aa"[..],
            &b"aaaa"[..],
            &b"zzzqqq"[..],
            &b"\n"[..],
            &b"value_19999 = 19999"[..],
        ] {
            assert_eq!(
                find_all_across(&hay, needle),
                find_all_one_pass(&hay, needle),
                "needle {needle:?} over {} bytes",
                hay.len()
            );
        }
        // Inputs shorter than one leaf, and the refusals.
        for n in [0usize, 1, 2, 3, 64, 4096] {
            let small = &hay[..n.min(hay.len())];
            assert_eq!(find_all_across(small, b"let"), find_all(small, b"let"), "{n} bytes");
        }
        assert!(find_all_across(&hay, b"").is_empty(), "an empty needle reports nothing");
        assert!(find_all(&hay, b"").is_empty(), "and the one-pass form reports nothing too");
    }

    /// The spanned walk reports what the one-pass search reports, over spans
    /// small enough that the boundary between two of them is at every position
    /// it can be: inside an occurrence, between two overlapping ones, and on a span
    /// whose search finds nothing at all.
    ///
    /// The span is named here rather than taken from the constant, because the
    /// real one is eight megabytes and every case below would need an input
    /// that size to reach a boundary.
    #[test]
    fn the_spanned_walk_reports_what_one_pass_reports() {
        let mut hay = Vec::new();
        for i in 0..600u32 {
            hay.extend_from_slice(format!("let value_{i} = {i} ; call_{i}(alpha) ;\n").as_bytes());
        }
        hay.extend_from_slice(&b"aaaaaaaaaaaaaaaaaaaaaaaa\n".repeat(40));
        for needle in [
            &b"let"[..],
            &b"alpha"[..],
            &b"aa"[..],
            &b"aaaa"[..],
            &b"zzzqqq"[..],
            &b"\n"[..],
            &b"a"[..],
        ] {
            let want = find_all_one_pass(&hay, needle);
            // Spans down to one byte, so a boundary is at every position in
            // turn and a needle longer than a whole span is covered too.
            for span in [1usize, 2, 3, 7, 64, 4096, hay.len(), hay.len() * 2] {
                let got: Vec<usize> = occurrences_by_span(&hay, needle, span).collect();
                assert_eq!(got, want, "needle {needle:?} at span {span}");
            }
        }
        // The refusals, and an input shorter than one span.
        for span in [1usize, 8, 4096] {
            assert!(occurrences_by_span(&hay, b"", span).next().is_none(), "an empty needle");
            for n in [0usize, 1, 2, 3, 64] {
                let small = &hay[..n.min(hay.len())];
                let got: Vec<usize> = occurrences_by_span(small, b"let", span).collect();
                assert_eq!(got, find_all_one_pass(small, b"let"), "{n} bytes at span {span}");
            }
        }
        // A span of zero is taken as one rather than looping forever.
        let got: Vec<usize> = occurrences(&hay, b"let").collect();
        assert_eq!(got, find_all_one_pass(&hay, b"let"), "the shipped span");
        let got: Vec<usize> = occurrences_by_span(&hay, b"let", 0).collect();
        assert_eq!(got, find_all_one_pass(&hay, b"let"), "a span of zero");
    }

    /// The three forms report the same positions.
    ///
    /// Two of them exist to be timed against each other inside one process, and
    /// that reading is worth nothing unless they give the same answers: equal
    /// cost is the question, equal answers is the precondition. A needle that
    /// overlaps itself is the case that separates a walk resuming a byte past
    /// each hit from one resuming past the whole needle.
    #[test]
    fn the_split_walk_and_the_unsplit_walk_report_the_same_positions() {
        let mut hay = Vec::new();
        for i in 0..900u32 {
            hay.extend_from_slice(format!("let value_{i} = {i} ; call_{i}(alpha) ;\n").as_bytes());
        }
        hay.extend_from_slice(&b"aaaaaaaaaaaaaaaaaaaaaaaa\n".repeat(60));
        for needle in [
            &b"let"[..],
            &b"alpha"[..],
            &b"aa"[..],
            &b"aaaa"[..],
            &b"a"[..],
            &b"zzzqqq"[..],
            &b"\n"[..],
            &b""[..],
        ] {
            let one = find_all_one_pass(&hay, needle);
            let spanned: Vec<usize> = occurrences(&hay, needle).collect();
            let unsplit: Vec<usize> = occurrences_unsplit(&hay, needle).collect();
            assert_eq!(spanned, one, "the span walk against one pass, needle {needle:?}");
            assert_eq!(unsplit, one, "the unsplit walk against one pass, needle {needle:?}");
        }
        // An input shorter than the needle, and an empty one, through both.
        for n in [0usize, 1, 2, 3] {
            let small = &hay[..n];
            let spanned: Vec<usize> = occurrences(small, b"let").collect();
            let unsplit: Vec<usize> = occurrences_unsplit(small, b"let").collect();
            assert_eq!(spanned, find_all_one_pass(small, b"let"), "{n} bytes, span walk");
            assert_eq!(unsplit, find_all_one_pass(small, b"let"), "{n} bytes, unsplit walk");
        }
    }

    /// The classes a necessary-condition refusal uses.
    fn classes() -> Vec<(&'static str, crate::byte_nfa::ByteClass)> {
        use crate::byte_nfa::ByteClass;
        let digits = ByteClass::range(b'0', b'9');
        let lower = ByteClass::range(b'a', b'z');
        let upper = ByteClass::range(b'A', b'Z');
        vec![
            ("digits", digits),
            ("hex", digits.union(ByteClass::range(b'a', b'f')).union(ByteClass::range(b'A', b'F'))),
            (
                "base64",
                digits
                    .union(lower)
                    .union(upper)
                    .union(ByteClass::just(b'+'))
                    .union(ByteClass::just(b'/')),
            ),
            ("word", digits.union(lower).union(upper).union(ByteClass::just(b'_'))),
            ("one byte", ByteClass::just(b'q')),
            ("none", ByteClass::none()),
        ]
    }

    /// The tables answer membership for the class they were built from, on
    /// every byte there is. A table that is wrong about one byte refuses an
    /// input that contains it, which is a lost match rather than a slow one.
    #[test]
    fn the_nibble_tables_match_the_class_on_every_byte() {
        for (name, class) in classes() {
            let tables = ClassTables::for_class(&class).expect("an ASCII class compiles");
            for b in 0..=255u8 {
                assert_eq!(tables.has(b), class.has(b), "{name} differs on byte {b:#04x}");
            }
        }
    }

    /// A class reaching past ASCII is refused rather than answered over its
    /// lower half.
    #[test]
    fn a_class_above_ascii_has_no_tables() {
        use crate::byte_nfa::ByteClass;
        assert!(ClassTables::for_class(&ByteClass::any()).is_none());
        assert!(ClassTables::for_class(&ByteClass::just(0x80)).is_none());
        assert!(ClassTables::for_class(&ByteClass::range(b'a', b'z')).is_some());
    }

    /// The vector path answers what the byte-at-a-time path answers. A faster
    /// reading that differs is not a reading.
    ///
    /// The inputs carry the cases the run arithmetic divides on: a run ending
    /// exactly at a thirty-two byte boundary, one spanning several, one
    /// opening the input, one closing it, and inputs shorter than one vector.
    #[test]
    fn the_vector_run_answers_what_the_scalar_run_answers() {
        let mut inputs: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"q".to_vec(),
            b"abc def".to_vec(),
            b"a".repeat(31),
            b"a".repeat(32),
            b"a".repeat(33),
            b"a".repeat(1000),
            [b" ".repeat(32), b"a".repeat(32), b" ".repeat(32)].concat(),
            [b"a".repeat(30), b" ".to_vec(), b"a".repeat(40)].concat(),
            [b"a".repeat(64), b" ".to_vec()].concat(),
            [b" ".to_vec(), b"a".repeat(64)].concat(),
        ];
        // A run at every offset within a vector, so the head, tail and
        // interior arms are each reached with the carry set and clear.
        for k in 0..40usize {
            inputs.push([b" ".repeat(k), b"abcdef".to_vec(), b" ".repeat(40 - k)].concat());
        }
        for (name, class) in classes() {
            let tables = ClassTables::for_class(&class).expect("an ASCII class compiles");
            for input in &inputs {
                assert_eq!(
                    tables.longest_run(input),
                    tables.longest_run_scalar(input),
                    "{name} over {} bytes",
                    input.len()
                );
            }
        }
    }

    /// The bounded scan answers the threshold question the unbounded one
    /// answers, at every threshold around a run's own length. A scan that
    /// stops early and stops one byte too soon reads a present run as absent,
    /// which is a lost match.
    #[test]
    fn stopping_early_answers_the_threshold_the_full_scan_answers() {
        let inputs: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"a".to_vec(),
            b"a".repeat(31),
            b"a".repeat(32),
            b"a".repeat(33),
            [b" ".repeat(40), b"a".repeat(20), b" ".repeat(40)].concat(),
            [b"a".repeat(10), b" ".to_vec(), b"a".repeat(20), b" ".to_vec(), b"a".repeat(5)]
                .concat(),
            [b"a".repeat(200), b" ".to_vec(), b"a".repeat(3)].concat(),
        ];
        for (name, class) in classes() {
            let tables = ClassTables::for_class(&class).expect("an ASCII class compiles");
            for input in &inputs {
                let longest = tables.longest_run(input);
                for least in 0..=(longest + 3) {
                    assert_eq!(
                        tables.has_run_of(input, least),
                        longest >= least,
                        "{name}, {} bytes, threshold {least} against a longest of {longest}",
                        input.len()
                    );
                }
            }
        }
    }

    /// The reading on which the refusal is built: a longest run shorter than a
    /// kind's shortest token means the input has no token of that kind.
    #[test]
    fn the_longest_run_is_what_a_necessary_condition_reads() {
        use crate::byte_nfa::ByteClass;
        let hex = ByteClass::range(b'0', b'9')
            .union(ByteClass::range(b'a', b'f'))
            .union(ByteClass::range(b'A', b'F'));
        let tables = ClassTables::for_class(&hex).expect("an ASCII class compiles");
        // A digest is thirty-two hex bytes at the least, so thirty-one refuses
        // and thirty-two does not.
        assert_eq!(tables.longest_run(&b"a".repeat(31)), 31);
        assert_eq!(tables.longest_run(&b"a".repeat(32)), 32);
        // Two short runs are not one long one.
        let split = [b"a".repeat(20), b" ".to_vec(), b"a".repeat(20)].concat();
        assert_eq!(tables.longest_run(&split), 20);
        // A byte outside the class ends a run at any position.
        assert_eq!(tables.longest_run(b"abcdefzabcdef"), 6);
    }
}
