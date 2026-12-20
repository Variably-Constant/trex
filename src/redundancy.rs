//! Redundancy at the byte grain: how much of an input repeats bytes that came
//! before it, and where.
//!
//! Each byte's longest earlier copy, the longest previous factor, is the
//! longest run starting at that byte that also starts at some earlier byte.
//! [`copies`] reads every byte's exactly from the input's suffix array: of the
//! suffixes that start before a byte, the two nearest it in the array, one on
//! each side, share the longest prefix with it, and the prefix a stretch of
//! the array shares is the least of the common prefixes of the neighbors in
//! it. Under 256 KB the suffix array is made by induced sorting (SA-IS), in time
//! linear in the input; from there its suffixes are sorted across the cores, by
//! induced sorting where they share too much to be told apart that way.
//!
//! The greedy LZ77 parse over those copies takes a copy wherever the longest
//! earlier copy holds [`COPY_FROM`] bytes or more, and a literal byte
//! elsewhere. [`CopyProfile`] reads a span: its bytes, the bytes the parse
//! copies, the phrases and the copies that start in it, the bits their
//! distances take, and the longest earlier copy that starts in it; exact
//! counts that add, and the longest a maximum.

use crate::profile::{AxisCtx, AxisProfile};
use crate::token::Token;

mod across;

/// The fewest bytes a copy of the parse holds: a shorter repeat costs about as
/// much to name as to write.
pub const COPY_FROM: u32 = 4;

/// An entry of a suffix array not filled yet.
const EMPTY: u32 = u32::MAX;

/// Each byte's longest earlier copy, and the input's greedy parse over them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyField {
    /// The bytes of each byte's longest earlier copy: 0 where the byte starts
    /// no run seen before.
    pub lengths: Vec<u32>,
    /// The byte each longest earlier copy starts at, the byte itself where the
    /// copy is empty.
    pub sources: Vec<u32>,
    /// The bytes the parse's phrases start at, in order: a copy where its
    /// byte's longest earlier copy holds [`COPY_FROM`] bytes or more, a literal
    /// byte elsewhere.
    pub phrases: Vec<u32>,
}

impl CopyField {
    /// The reading of the bytes `start..end`.
    #[must_use]
    pub fn profile(&self, start: usize, end: usize) -> CopyProfile {
        let end = end.min(self.lengths.len());
        if start >= end {
            return CopyProfile::default();
        }
        let first = self.phrases.partition_point(|&p| (p as usize) < start);
        let last = self.phrases.partition_point(|&p| (p as usize) < end);
        let mut profile = CopyProfile { bytes: (end - start) as u64, phrases: (last - first) as u64, ..CopyProfile::default() };
        // The phrase that starts before the span can copy bytes into it.
        let reach = first.saturating_sub(1);
        for &at in &self.phrases[reach..last] {
            let at = at as usize;
            let len = self.lengths[at];
            if len < COPY_FROM {
                continue;
            }
            let (from, to) = (at.max(start), (at + len as usize).min(end));
            if from < to {
                profile.copied += (to - from) as u64;
            }
            if at >= start {
                profile.copies += 1;
                profile.distance_bits += u64::from(u32::BITS - (at as u32 - self.sources[at]).leading_zeros());
            }
        }
        profile.longest = self.lengths[start..end].iter().copied().fold(0, u32::max);
        profile
    }
}

/// What a span repeats of the bytes before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CopyProfile {
    /// The span's bytes.
    pub bytes: u64,
    /// The span's bytes the parse copies from earlier bytes.
    pub copied: u64,
    /// The parse's phrases that start in the span, copies and literal bytes.
    pub phrases: u64,
    /// The parse's copies that start in the span.
    pub copies: u64,
    /// The bits the distances of those copies take, each its distance's
    /// length in binary digits.
    pub distance_bits: u64,
    /// The longest earlier copy of a byte in the span.
    pub longest: u32,
}

impl AxisProfile for CopyProfile {
    fn identity() -> Self {
        CopyProfile::default()
    }

    /// The reading of two spans one after the other.
    fn combine(&self, later: &Self) -> Self {
        CopyProfile {
            bytes: self.bytes + later.bytes,
            copied: self.copied + later.copied,
            phrases: self.phrases + later.phrases,
            copies: self.copies + later.copies,
            distance_bits: self.distance_bits + later.distance_bits,
            longest: self.longest.max(later.longest),
        }
    }

    /// The reading of the token's bytes, from the field in `ctx`; a token read
    /// with no field reads its bytes and nothing copied.
    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        match ctx.copies {
            Some(field) => field.profile(tok.start(), tok.end()),
            None => CopyProfile { bytes: (tok.end() - tok.start()) as u64, ..CopyProfile::default() },
        }
    }
}

/// From this many bytes the copies and the suffix array are read across the
/// cores.
const ACROSS_FROM: usize = 1 << 18;

/// Whether an input of `len` bytes is read across the cores.
fn goes_across(len: usize) -> bool {
    len >= ACROSS_FROM && crate::cores::count() > 1
}

/// Every byte's longest earlier copy in `bytes` and the greedy parse over
/// them; none for an input of `u32::MAX` bytes or more, which the suffix
/// array's entries cannot name.
#[must_use]
pub fn copies(bytes: &[u8]) -> Option<CopyField> {
    if bytes.len() >= EMPTY as usize {
        return None;
    }
    let (lengths, sources) = if goes_across(bytes.len()) { across::copies(bytes, across::PARTS) } else { copies_in_one_walk(bytes) };
    let mut phrases = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        phrases.push(at as u32);
        let len = lengths[at];
        at += if len >= COPY_FROM { len as usize } else { 1 };
    }
    Some(CopyField { lengths, sources, phrases })
}

/// Each byte's longest earlier copy and the byte it starts at, the byte itself
/// where it is empty, read on one core.
fn copies_in_one_walk(bytes: &[u8]) -> (Vec<u32>, Vec<u32>) {
    let sa = sa_is(bytes, u32::from(u8::MAX));
    let lcp = common_prefixes(bytes, &sa);
    earlier_copies(&sa, &lcp)
}

/// The suffix array of `bytes`: every suffix's start, the suffixes in order.
///
/// # Panics
///
/// For an input of `u32::MAX` bytes or more.
#[must_use]
pub fn suffix_array(bytes: &[u8]) -> Vec<u32> {
    assert!(bytes.len() < EMPTY as usize, "a suffix array names its suffixes in 32 bits");
    if goes_across(bytes.len()) { across::suffixes(bytes, across::PARTS) } else { sa_is(bytes, u32::from(u8::MAX)) }
}

/// The suffix array of `s`, each of whose values is at most `upper`, by
/// induced sorting (Nong, Zhang and Chan's SA-IS): the suffixes that start a
/// run of smaller values after larger ones (the LMS suffixes) are sorted by
/// sorting their substrings, recursively where two are equal, and the order of
/// every other suffix is induced from theirs.
fn sa_is<T: Copy + Into<u32>>(s: &[T], upper: u32) -> Vec<u32> {
    let n = s.len();
    let at = |i: usize| -> usize {
        let value: u32 = s[i].into();
        value as usize
    };
    if n < 40 {
        let mut sa: Vec<u32> = (0..n as u32).collect();
        sa.sort_by(|&a, &b| {
            let (a, b) = (a as usize, b as usize);
            let mut k = 0;
            loop {
                match (a + k < n, b + k < n) {
                    (false, false) => return std::cmp::Ordering::Equal,
                    (false, true) => return std::cmp::Ordering::Less,
                    (true, false) => return std::cmp::Ordering::Greater,
                    (true, true) => match at(a + k).cmp(&at(b + k)) {
                        std::cmp::Ordering::Equal => k += 1,
                        order => return order,
                    },
                }
            }
        });
        return sa;
    }
    let upper = upper as usize;
    // Whether each suffix is smaller than the next (S) or not (L); the last is L.
    let mut ls = vec![false; n];
    for i in (0..n - 1).rev() {
        ls[i] = if at(i) == at(i + 1) { ls[i + 1] } else { at(i) < at(i + 1) };
    }
    // Where each value's L suffixes start and its S suffixes start in the array.
    let mut sum_l = vec![0u32; upper + 1];
    let mut sum_s = vec![0u32; upper + 1];
    for i in 0..n {
        if ls[i] {
            sum_l[at(i) + 1] += 1;
        } else {
            sum_s[at(i)] += 1;
        }
    }
    for c in 0..=upper {
        sum_s[c] += sum_l[c];
        if c < upper {
            sum_l[c + 1] += sum_s[c];
        }
    }
    let induce = |sa: &mut [u32], lms: &[u32]| {
        sa.fill(EMPTY);
        let mut buf = sum_s.clone();
        for &d in lms {
            let c = at(d as usize);
            sa[buf[c] as usize] = d;
            buf[c] += 1;
        }
        buf.copy_from_slice(&sum_l);
        let c = at(n - 1);
        sa[buf[c] as usize] = (n - 1) as u32;
        buf[c] += 1;
        for i in 0..n {
            let v = sa[i];
            if v != EMPTY && v >= 1 && !ls[v as usize - 1] {
                let c = at(v as usize - 1);
                sa[buf[c] as usize] = v - 1;
                buf[c] += 1;
            }
        }
        buf.copy_from_slice(&sum_l);
        for i in (0..n).rev() {
            let v = sa[i];
            if v != EMPTY && v >= 1 && ls[v as usize - 1] {
                let c = at(v as usize - 1) + 1;
                buf[c] -= 1;
                sa[buf[c] as usize] = v - 1;
            }
        }
    };
    // The LMS suffixes, in order of their starts, and each one's place among them.
    let mut lms_map = vec![EMPTY; n + 1];
    let mut lms: Vec<u32> = Vec::new();
    for i in 1..n {
        if !ls[i - 1] && ls[i] {
            lms_map[i] = lms.len() as u32;
            lms.push(i as u32);
        }
    }
    let m = lms.len();
    let mut sa = vec![EMPTY; n];
    induce(&mut sa, &lms);
    if m > 0 {
        let mut sorted_lms: Vec<u32> = sa.iter().copied().filter(|&v| lms_map[v as usize] != EMPTY).collect();
        // Name each LMS substring by its rank among them, equal substrings one name.
        let mut rec_s = vec![0u32; m];
        let mut rec_upper = 0u32;
        for i in 1..m {
            let (mut l, mut r) = (sorted_lms[i - 1] as usize, sorted_lms[i] as usize);
            let next = |p: usize| {
                let k = lms_map[p] as usize + 1;
                if k < m { lms[k] as usize } else { n }
            };
            let (end_l, end_r) = (next(l), next(r));
            let mut same = end_l - l == end_r - r;
            if same {
                while l < end_l && at(l) == at(r) {
                    l += 1;
                    r += 1;
                }
                same = l < n && r < n && at(l) == at(r);
            }
            if !same {
                rec_upper += 1;
            }
            rec_s[lms_map[sorted_lms[i] as usize] as usize] = rec_upper;
        }
        let rec_sa = sa_is(&rec_s, rec_upper);
        for (sorted, &rank) in sorted_lms.iter_mut().zip(&rec_sa) {
            *sorted = lms[rank as usize];
        }
        induce(&mut sa, &sorted_lms);
    }
    sa
}

/// The common prefix of each suffix in `sa` with the one before it, 0 for the
/// first, by Kasai's walk in text order.
fn common_prefixes(bytes: &[u8], sa: &[u32]) -> Vec<u32> {
    let n = bytes.len();
    let mut place = vec![0u32; n];
    for (j, &i) in sa.iter().enumerate() {
        place[i as usize] = j as u32;
    }
    let mut lcp = vec![0u32; n];
    let mut h = 0usize;
    for i in 0..n {
        let r = place[i] as usize;
        if r == 0 {
            h = 0;
            continue;
        }
        let j = sa[r - 1] as usize;
        while i + h < n && j + h < n && bytes[i + h] == bytes[j + h] {
            h += 1;
        }
        lcp[r] = h as u32;
        h = h.saturating_sub(1);
    }
    lcp
}

/// For each byte, the longest earlier copy starting there and the byte the
/// copy starts at: of the suffixes that start before it, the nearest in the
/// suffix array on either side share the longest prefix with it, and the
/// common prefix over a stretch of the array is the least in the stretch. One
/// pass each way keeps the suffixes still nearer than any later one with the
/// least common prefix since each.
fn earlier_copies(sa: &[u32], lcp: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let n = sa.len();
    let mut lengths = vec![0u32; n];
    let mut sources: Vec<u32> = (0..n as u32).collect();
    let mut stack: Vec<(usize, u32)> = Vec::new();
    let take = |stack: &[(usize, u32)], j: usize, lengths: &mut [u32], sources: &mut [u32]| {
        if let Some(&(t, h)) = stack.last()
            && h > lengths[sa[j] as usize]
        {
            lengths[sa[j] as usize] = h;
            sources[sa[j] as usize] = sa[t];
        }
    };
    for j in 0..n {
        if let Some(top) = stack.last_mut() {
            top.1 = top.1.min(lcp[j]);
        }
        while let Some(&(t, h)) = stack.last()
            && sa[t] > sa[j]
        {
            stack.pop();
            if let Some(below) = stack.last_mut() {
                below.1 = below.1.min(h);
            }
        }
        take(&stack, j, &mut lengths, &mut sources);
        stack.push((j, u32::MAX));
    }
    stack.clear();
    for j in (0..n).rev() {
        if let Some(top) = stack.last_mut()
            && j + 1 < n
        {
            top.1 = top.1.min(lcp[j + 1]);
        }
        while let Some(&(t, h)) = stack.last()
            && sa[t] > sa[j]
        {
            stack.pop();
            if let Some(below) = stack.last_mut() {
                below.1 = below.1.min(h);
            }
        }
        take(&stack, j, &mut lengths, &mut sources);
        stack.push((j, u32::MAX));
    }
    (lengths, sources)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes drawn from `alphabet` values under splitmix64 seeded by `seed`.
    fn drawn(seed: u64, len: usize, alphabet: u64) -> Vec<u8> {
        let mut state = seed;
        (0..len)
            .map(|_| {
                state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = state;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                ((z ^ (z >> 31)) % alphabet) as u8
            })
            .collect()
    }

    /// Inputs of every length to a few hundred over small and large alphabets,
    /// and runs of one byte and of a few repeated.
    fn inputs() -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for (seed, alphabet) in [(1, 1), (2, 2), (3, 3), (4, 4), (5, 26), (6, 256)] {
            for len in (0..90).chain([127, 128, 255, 300]) {
                out.push(drawn(seed * 1000 + len as u64, len, alphabet));
            }
        }
        out.push(b"abcabcabcabcabd".repeat(9));
        out.push(b"mississippi".repeat(7));
        out.push(vec![0u8; 500]);
        out.push(b"ab".repeat(150));
        out
    }

    #[test]
    fn the_suffix_array_sorts_every_suffix() {
        for bytes in inputs() {
            let mut naive: Vec<u32> = (0..bytes.len() as u32).collect();
            naive.sort_by(|&a, &b| bytes[a as usize..].cmp(&bytes[b as usize..]));
            assert_eq!(suffix_array(&bytes), naive, "{bytes:?}");
        }
    }

    /// The suffix array and the copies read across the cores are the ones read on
    /// one, however the work is cut: over the short inputs, over bytes drawn from
    /// few values and from many, one byte over and over, a block repeated, lines
    /// alike but for a number, and text.
    #[test]
    fn the_copies_across_the_cores_are_the_ones_read_on_one() {
        use across::Parts;
        let cuts = [
            across::PARTS,
            Parts { sorted: 1, heavy: 2, block: 1, run: 1 },
            Parts { sorted: 16, heavy: 40, block: 5, run: 7 },
            Parts { sorted: 300, heavy: 1_000, block: 64, run: 100 },
        ];
        let mut inputs = inputs();
        for (seed, alphabet) in [(21, 1), (22, 2), (23, 4), (24, 26), (25, 256)] {
            inputs.push(drawn(seed, 9_000, alphabet));
        }
        let block = drawn(31, 700, 60);
        inputs.push(block.repeat(13));
        inputs.push((0..400u32).flat_map(|i| format!("2026-11-25 04:{:02}:{:02} INFO task {} took {} ms\n", i / 60 % 60, i % 60, i % 13, i * 37 % 1000).into_bytes()).collect());
        inputs.push(b"The cat sat on a mat while it rained, and then it stopped at 4 (or 5). ".repeat(60));
        inputs.push(include_bytes!("redundancy.rs").to_vec());
        for bytes in inputs.iter().filter(|bytes| !bytes.is_empty()) {
            let (sa, one) = (sa_is(bytes, u32::from(u8::MAX)), copies_in_one_walk(bytes));
            for parts in cuts {
                // One suffix a part and one byte a run are for the shorter inputs.
                if parts.sorted == 1 && bytes.len() > 500 {
                    continue;
                }
                let what = format!("{} bytes from {:?} cut {parts:?}", bytes.len(), &bytes[..bytes.len().min(16)]);
                assert!(across::suffixes(bytes, parts) == sa, "{what}: the suffix array");
                assert!(across::copies(bytes, parts) == one, "{what}: the copies");
            }
        }
    }

    /// Keys sorted across the cores are sorted: none, a few, as many as one run
    /// has, many runs' worth in no order, in order and in the order reversed.
    #[test]
    fn keys_sorted_across_the_cores_are_sorted() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        for len in [0usize, 1, 2, 100, 8_192, 16_383, 16_384, 16_385, 200_001] {
            let mixed: Vec<u64> = (0..len)
                .map(|k| {
                    state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    (state >> 40 << 32) | k as u64
                })
                .collect();
            let mut sorted = mixed.clone();
            sorted.sort_unstable();
            let reversed: Vec<u64> = sorted.iter().rev().copied().collect();
            for mut keys in [mixed, sorted.clone(), reversed] {
                across::sort_across_cores(&mut keys);
                assert!(keys == sorted, "{len} keys");
            }
        }
    }

    /// Above the size the copies go across the cores from they are the ones read
    /// on one core: over text, one byte over and over, and a block repeated.
    #[test]
    fn the_copies_of_a_long_input_are_the_ones_read_on_one_core() {
        let mut text = Vec::new();
        for i in 0..5_000u32 {
            text.extend_from_slice(format!("let value_{i} = {} ; f(g({}), [{}]) // line {i}\n", i * 37, i % 12, i.wrapping_mul(i)).as_bytes());
        }
        let inputs = [text.clone(), vec![b'a'; ACROSS_FROM + 100], drawn(41, 900, 256).repeat(300), drawn(42, ACROSS_FROM + 5, 5)];
        for bytes in &inputs {
            assert!(bytes.len() >= ACROSS_FROM, "{} bytes", bytes.len());
            let (lengths, sources) = copies_in_one_walk(bytes);
            let field = copies(bytes).expect("fewer than 4 GiB");
            assert!(field.lengths == lengths && field.sources == sources, "{} bytes", bytes.len());
            assert!(suffix_array(bytes) == sa_is(bytes, u32::from(u8::MAX)), "{} bytes", bytes.len());
        }
    }

    /// How long the copies take on one core and across them, over the files
    /// `TREX_COPY_FILES` names separated by `;`, each the least of `TREX_ROUND`
    /// times taken in turn.
    #[test]
    #[ignore = "a measurement over the files TREX_COPY_FILES names, separated by ;"]
    fn how_long_the_copies_take_over_files() {
        let files = std::env::var("TREX_COPY_FILES").expect("TREX_COPY_FILES names the files");
        let rounds: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND says how many rounds").parse().expect("TREX_ROUND is a count");
        for path in files.split(';') {
            let bytes = std::fs::read(path).expect("the file reads");
            let timed = |read: &dyn Fn() -> (Vec<u32>, Vec<u32>)| {
                let began = std::time::Instant::now();
                let made = read();
                (began.elapsed().as_secs_f64() * 1e3, made)
            };
            let (mut one, mut across, mut sorting) = (f64::INFINITY, f64::INFINITY, f64::INFINITY);
            for _ in 0..rounds {
                let (ms, walk) = timed(&|| copies_in_one_walk(&bytes));
                one = one.min(ms);
                let (ms, made) = timed(&|| across::copies(&bytes, across::PARTS));
                across = across.min(ms);
                assert!(made == walk, "{path}");
                let (ms, _) = timed(&|| (across::suffixes(&bytes, across::PARTS), Vec::new()));
                sorting = sorting.min(ms);
            }
            println!("copies\t{path}\t{}\tone core {one:.1} ms\tacross {across:.1} ms\tits suffix array {sorting:.1} ms\t{:.3}", bytes.len(), across / one);
        }
    }

    #[test]
    fn each_byte_s_longest_earlier_copy_is_the_longest_any_earlier_byte_starts() {
        for bytes in inputs() {
            let field = copies(&bytes).expect("a short input");
            for i in 0..bytes.len() {
                let longest = (0..i).map(|j| bytes[i..].iter().zip(&bytes[j..]).take_while(|(a, b)| a == b).count()).fold(0, usize::max);
                assert_eq!(field.lengths[i] as usize, longest, "byte {i} of {bytes:?}");
                let (len, from) = (field.lengths[i] as usize, field.sources[i] as usize);
                if len > 0 {
                    assert!(from < i && bytes[from..from + len] == bytes[i..i + len], "byte {i}'s copy from {from} of {bytes:?}");
                }
            }
        }
    }

    #[test]
    fn the_parse_copies_runs_of_four_bytes_or_more_and_covers_the_input() {
        let field = copies(b"abcabcabc").expect("a short input");
        assert_eq!(field.lengths, [0, 0, 0, 6, 5, 4, 3, 2, 1]);
        assert_eq!(field.phrases, [0, 1, 2, 3]);
        let whole = field.profile(0, 9);
        assert_eq!((whole.bytes, whole.copied, whole.phrases, whole.copies, whole.longest), (9, 6, 4, 1, 6));
        assert_eq!(whole.distance_bits, 2, "the copy reaches back 3 bytes, 2 binary digits");
        for bytes in inputs() {
            let field = copies(&bytes).expect("a short input");
            let mut at = 0;
            for &p in &field.phrases {
                assert_eq!(p as usize, at, "{bytes:?}");
                let len = field.lengths[at];
                at += if len >= COPY_FROM { len as usize } else { 1 };
            }
            assert_eq!(at, bytes.len());
        }
    }

    #[test]
    fn a_span_split_at_every_point_reads_as_the_whole_span() {
        let mut bytes = b"the cat sat on the mat; the cat sat on the hat. ".repeat(6);
        bytes.extend(drawn(9, 120, 256));
        let field = copies(&bytes).expect("a short input");
        let whole = field.profile(0, bytes.len());
        // The parse copies 4 bytes at byte 15, 5 at 23, 15 at 28, 20 at 47 and
        // the 221 from 67 to the drawn tail, which copies none.
        assert_eq!((whole.copies, whole.copied), (5, 265), "{whole:?}");
        for cut in 0..=bytes.len() {
            assert_eq!(field.profile(0, cut).combine(&field.profile(cut, bytes.len())), whole, "split at byte {cut}");
        }
        assert_eq!(CopyProfile::default().combine(&whole), whole);
        assert_eq!(whole.combine(&CopyProfile::default()), whole);
    }

    /// Every token's reading, folded in order, reads as the whole input, cut
    /// at any token; a token read with no field reads its bytes alone.
    #[test]
    fn the_tokens_fold_to_the_whole_input_s_reading() {
        use crate::profile::fold_tokens;
        let bytes = b"let a = 12; let b = a + 12; // let a = 12 again\n".repeat(20);
        let field = copies(&bytes).expect("a short input");
        let toks = crate::lexer::lex(&bytes);
        let ctx = AxisCtx { copies: Some(&field), ..AxisCtx::new(&bytes) };
        let whole = field.profile(0, bytes.len());
        assert!(whole.copies > 0 && whole.copied > 500, "{whole:?}");
        for mid in 0..=toks.len() {
            let left: CopyProfile = fold_tokens(0, &toks[..mid], &ctx);
            let right: CopyProfile = fold_tokens(mid, &toks[mid..], &ctx);
            assert_eq!(left.combine(&right), whole, "cut at token {mid}");
        }
        let bare: CopyProfile = fold_tokens(0, &toks, &AxisCtx::new(&bytes));
        assert_eq!((bare.bytes, bare.copied, bare.phrases, bare.longest), (bytes.len() as u64, 0, 0, 0));
    }
}
