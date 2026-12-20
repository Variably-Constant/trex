//! Where the lexer can start: for each chunk of an input, the first point in it
//! from which a lex gives the tokens a lex of the whole input gives there.
//!
//! The lexer carries what it has read across bytes in two ways. A quoted string
//! runs to its close, which can be lines away, and a whitespace run and a few
//! recognizers, such as a card's digit groups, read past one token into the next.
//! A restart point is a byte where neither reaches across. It is the end of a
//! whitespace run that holds a newline no quoted string crosses, or, where a
//! stretch of the input has no such newline, the end of a whitespace run outside
//! every quoted string that no recognizer reads across. These are the points
//! [`crate::parallel_lex::safe_boundaries`] cuts an input at to lex it across
//! the cores, by the same rule. The input's start and its end are restart points
//! too.
//!
//! Lexed from one restart point to another, or to the input's end, the bytes give
//! the tokens a lex of the whole input gives there, kind for kind and byte for
//! byte, where the lex reads the input's blob runs as a lex of the whole input
//! reads them. Only the pairing of brackets differs: a lex of a part pairs the
//! brackets inside the part.
//!
//! Finding them reads each chunk on its own, across the cores, for its first
//! newline no string crosses, which the bytes beside it show, and then the
//! quotes of the lines that chunks without one are in. A chunk keeps two bytes:
//! how far into it its first restart point is.

use crate::lattice::CHUNK;
use crate::lexer::Significant;
use crate::token::Token;

/// What a chunk keeps where it holds no restart point.
const NONE: u16 = u16::MAX;
const _: () = assert!(CHUNK < NONE as usize, "a place in a chunk fits beside the mark for none");

/// The restart points of an input: the first one in each chunk, where the chunk
/// holds one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restarts {
    /// For each chunk, how far into it its first restart point is, or [`NONE`].
    first: Vec<u16>,
    /// How long the input is.
    len: usize,
}

impl Restarts {
    /// The restart points of `bytes`, its chunks read across the cores.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Restarts {
        let len = bytes.len();
        let mut first = vec![NONE; len.div_ceil(CHUNK)];
        let stretch = |k: usize| (k * CHUNK, (k * CHUNK + CHUNK).min(len));
        let offset_of = |cut: usize, from: usize| u16::try_from(cut - from).expect("a cut inside its chunk");
        // A plan counts its items in a u32, and past that the count only sizes how
        // the work is shared, so it stops there.
        let batch = first.len().min(u32::MAX as usize) as u32;
        let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut first, 1, |base, offsets| {
            for (k, offset) in offsets.iter_mut().enumerate() {
                let (from, to) = stretch(base + k);
                // The input's start is where a lex of the whole input starts.
                let cut = if from == 0 { Some(0) } else { crate::parallel_lex::newline_cut_in(bytes, from, to) };
                if let Some(cut) = cut {
                    *offset = offset_of(cut, from);
                }
            }
        });
        // The chunks with no newline to start after, and for each the end of a
        // whitespace run, where one is a restart point.
        let mut without: Vec<(usize, u16)> = (0..first.len()).filter(|&k| first[k] == NONE).map(|k| (k, NONE)).collect();
        if !without.is_empty() {
            let stretches: Vec<(usize, usize)> = without.iter().map(|&(k, _)| stretch(k)).collect();
            let strings = crate::parallel_lex::strings_of_lines(bytes, &stretches, None);
            let batch = without.len().min(u32::MAX as usize) as u32;
            let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
            flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut without, 1, |_base, chunks| {
                for (k, offset) in chunks {
                    let (from, to) = stretch(*k);
                    if let Some(cut) = crate::parallel_lex::space_cut_in(bytes, &strings, from, to) {
                        *offset = offset_of(cut, from);
                    }
                }
            });
            for (k, offset) in without {
                first[k] = offset;
            }
        }
        Restarts { first, len }
    }

    /// How long the input the reading was made of is.
    #[must_use]
    pub fn input_len(&self) -> usize {
        self.len
    }

    /// How many chunks the reading has an entry for: every chunk of the input,
    /// the last one short where the input ends inside it.
    #[must_use]
    pub fn chunks(&self) -> usize {
        self.first.len()
    }

    /// Where the first restart point in chunk `k` is, from the input's start.
    /// `None` where the chunk holds none, or there is no chunk `k`.
    #[must_use]
    pub fn in_chunk(&self, k: usize) -> Option<usize> {
        let offset = *self.first.get(k)?;
        (offset != NONE).then(|| k * CHUNK + usize::from(offset))
    }

    /// The nearest restart point at or before `at` that the reading keeps: the
    /// input's start where none nearer is kept, and its end for an `at` at or
    /// past the end.
    #[must_use]
    pub fn at_or_before(&self, at: usize) -> usize {
        if at >= self.len {
            return self.len;
        }
        let mut k = at / CHUNK;
        loop {
            if let Some(point) = self.in_chunk(k)
                && point <= at
            {
                return point;
            }
            if k == 0 {
                return 0;
            }
            k -= 1;
        }
    }

    /// The nearest restart point at or after `at` that the reading keeps: the
    /// input's end where none nearer is kept.
    #[must_use]
    pub fn at_or_after(&self, at: usize) -> usize {
        if at >= self.len {
            return self.len;
        }
        let mut k = at / CHUNK;
        if let Some(point) = self.in_chunk(k)
            && point >= at
        {
            return point;
        }
        k += 1;
        while k < self.first.len() {
            if let Some(point) = self.in_chunk(k) {
                return point;
            }
            k += 1;
        }
        self.len
    }

    /// How many bytes the reading takes.
    #[must_use]
    pub fn size(&self) -> usize {
        std::mem::size_of_val(self.first.as_slice()) + std::mem::size_of::<Restarts>()
    }
}

/// The blob runs of `input` inside `lo..hi`, from `lo`: the runs a lex of the
/// whole input reads there, each judged on its own bytes and the bytes before it.
fn blobs_from(input: &[u8], lo: usize, hi: usize) -> Vec<(usize, usize)> {
    crate::lexer::blob_runs_within(input, lo, hi).into_iter().map(|(a, b)| (a - lo, b - lo)).collect()
}

/// The tokens of `input[lo..hi]`, their spans from the input's start, where `lo`
/// and `hi` are restart points: the tokens a lex of the whole input gives there,
/// but for brackets, which pair only inside `lo..hi`.
#[must_use]
pub(crate) fn lex_between(input: &[u8], lo: usize, hi: usize) -> Vec<Token> {
    let mut tokens = crate::lexer::lex_with_blobs(&input[lo..hi], &blobs_from(input, lo, hi), (hi - lo) / crate::lexer::TOKEN_BYTES_ESTIMATE);
    let shift = u32::try_from(lo).expect("a byte offset within the stored width");
    for token in &mut tokens {
        token.start += shift;
        token.end += shift;
    }
    tokens
}

/// The significant tokens of `input[lo..hi]` written into `out`, which is
/// emptied first, where `lo` and `hi` are restart points: the significant tokens
/// a lex of the whole input gives there, their spans from the input's start.
pub(crate) fn lex_significant_between(input: &[u8], lo: usize, hi: usize, out: &mut Significant) {
    out.reset(lo);
    out.reserve((hi - lo) / crate::lexer::TOKEN_BYTES_ESTIMATE);
    crate::lexer::lex_chunk_significant_into(&input[lo..hi], &blobs_from(input, lo, hi), out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token::TokenKind;

    /// What a token is, without the bracket it pairs with, which a lex of a
    /// part pairs only inside the part.
    fn shape(token: &Token) -> (TokenKind, usize, usize) {
        (token.kind, token.start(), token.end())
    }

    /// Lines of code: strings that a backslash carries over a newline, a CRLF,
    /// single-quoted strings, char literals, one holding a newline, a string
    /// its line does not close, indents, brackets across lines, and typed tokens.
    fn code(lines: usize) -> Vec<u8> {
        let mut out = String::new();
        for i in 0..lines {
            match i % 11 {
                0 => out.push_str(&format!("let a_{i} = \"one\\\"two\" ;\n")),
                1 => out.push_str(&format!("    let b_{i} = \"carried \\\nover\" ; (\n")),
                2 => out.push_str(&format!("let c_{i} = \"crlf \\\r\nover\" ;\r\n")),
                3 => out.push_str("        x = 'one two' + 'z' + '\\'' ; ]\n"),
                4 => out.push_str("y = '\n' ;\n"),
                5 => out.push_str(&format!("d_{i} = \"not closed on this line\n")),
                6 => out.push_str(&format!("  mail amy@x.com at 10.0.0.{} on 2024-01-02 ) }}\n", i % 250)),
                7 => out.push_str(&format!("fn f<'a>(x: &'a str) -> &'a str {{ x_{i} }}\n")),
                8 => out.push_str("\n\n   \n"),
                9 => out.push_str(&format!("\t\tcard 4111 1111 1111 1111 mass 5 kg {i}\n")),
                _ => out.push_str(&format!("plain words and {i} more\n")),
            }
        }
        out.into_bytes()
    }

    /// Prose lines alternating with lines of base64, whose blob runs a lex of a
    /// part reads only from the bytes before it.
    fn prose_and_blobs(lines: usize) -> Vec<u8> {
        const ALPHA: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        let mut x = 0x1234_5678u64;
        for i in 0..lines {
            out.extend_from_slice(format!("the quick brown fox jumps over the lazy dog line {i}\n").as_bytes());
            for _ in 0..64 {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                out.push(ALPHA[((x >> 58) % 64) as usize]);
            }
            out.push(b'\n');
        }
        out
    }

    /// Text with no newline at all, so every restart point past the start is the
    /// end of a whitespace run: cards, phones, coordinates and quantities read
    /// across single spaces, and strings and char literals hold spaces.
    fn one_line(units: usize) -> Vec<u8> {
        let parts = [
            "card 4111 1111 1111 1111 charged ",
            "call +44 20 7123 4567 or 212-555-1234 now ",
            "at 37.7749, -122.4194 here ",
            "c = ' ' d = '\\ ' f = \"a string with spaces\" ",
            "mass 5 kg at 3.2 GHz or 40 % ",
            "mail user@example.com http://example.com/a?b=1 v1.2.3 ",
            "plain words between them ",
        ];
        let mut out = String::new();
        for i in 0..units {
            out.push_str(parts[i % parts.len()]);
        }
        out.into_bytes()
    }

    /// One string that a backslash carries over many lines, so the chunks inside
    /// it hold no restart point, between lines that do.
    fn a_long_string() -> Vec<u8> {
        let mut out = b"before the string\n".repeat(200);
        out.extend_from_slice(b"s = \"");
        for i in 0..900 {
            out.extend_from_slice(format!("line {i} of the string \\\n").as_bytes());
        }
        out.extend_from_slice(b"the close\" ;\n");
        out.extend_from_slice(&b"after the string\n".repeat(200));
        out
    }

    /// Every restart point kept is a place the serial lex has a token start and
    /// no token runs across, and the tokens lexed from it to the input's end are
    /// the serial lex's from there. With `to_the_end` false, each is lexed only
    /// to the next one, which joins to the same stream.
    fn restarts_lex_as_the_whole_does(input: &[u8], to_the_end: bool, name: &str) {
        let serial: Vec<(TokenKind, usize, usize)> = crate::lexer::lex(input).iter().map(shape).collect();
        let restarts = Restarts::of(input);
        assert_eq!(restarts.chunks(), input.len().div_ceil(CHUNK), "{name}");
        assert_eq!(restarts.input_len(), input.len(), "{name}");
        let points: Vec<usize> = (0..restarts.chunks()).filter_map(|k| restarts.in_chunk(k)).collect();
        assert!(points.len() > 1, "{name}: only {} restart points", points.len());
        for &point in &points {
            let from = serial.partition_point(|&(_, start, _)| start < point);
            assert!(from == serial.len() || serial[from].1 == point, "{name}: no token starts at the restart point {point}");
            assert!(from == 0 || serial[from - 1].2 <= point, "{name}: a token runs across the restart point {point}");
        }
        if to_the_end {
            for &point in &points {
                let from = serial.partition_point(|&(_, start, _)| start < point);
                let lexed: Vec<_> = lex_between(input, point, input.len()).iter().map(shape).collect();
                assert_eq!(lexed, serial[from..], "{name}: lexed from {point} to the end");
            }
        }
        let mut joined = Vec::new();
        let mut ends = points.clone();
        ends.push(input.len());
        for pair in ends.windows(2) {
            joined.extend(lex_between(input, pair[0], pair[1]).iter().map(shape));
        }
        assert_eq!(joined, serial, "{name}: lexed from each restart point to the next");
    }

    #[test]
    fn lexing_from_each_restart_point_gives_the_serial_lex_from_there() {
        restarts_lex_as_the_whole_does(&code(2_500), true, "code");
        restarts_lex_as_the_whole_does(&prose_and_blobs(700), true, "prose and blobs");
        restarts_lex_as_the_whole_does(&one_line(1_500), true, "one line");
        restarts_lex_as_the_whole_does(&a_long_string(), true, "a long string");
        restarts_lex_as_the_whole_does(&"caf\u{e9} Gr\u{fc}\u{df}e \u{3b8} na\u{ef}ve\u{2014}done \u{a0} ok\n".repeat(900).into_bytes(), true, "text past ASCII");
    }

    /// Over a megabyte the quotes are read in pieces across the cores, and the
    /// restart points are the same ones.
    #[test]
    fn restart_points_over_a_megabyte_lex_as_the_whole_does() {
        let mut input = code(2_500);
        while input.len() <= 2 * crate::parallel_lex::QUOTE_SCAN_PARALLEL_BYTES {
            input.extend_from_slice(&code(2_500));
        }
        restarts_lex_as_the_whole_does(&input, false, "two megabytes of code");
    }

    /// A chunk inside a long string holds no restart point, and the nearest one
    /// at or before or after any byte is a kept restart point, or the input's
    /// start or end.
    #[test]
    fn the_nearest_restart_point_is_one_kept_or_an_end() {
        let input = a_long_string();
        let restarts = Restarts::of(&input);
        let open = input.windows(5).position(|w| w == b"s = \"").expect("the string opens");
        let inside = (open / CHUNK + 1..restarts.chunks()).find(|&k| restarts.in_chunk(k).is_none());
        assert!(inside.is_some(), "a chunk inside the string holds no restart point");
        let kept: Vec<usize> = (0..restarts.chunks()).filter_map(|k| restarts.in_chunk(k)).chain([input.len()]).collect();
        for at in (0..input.len()).step_by(97).chain([input.len(), input.len() + 5]) {
            let before = restarts.at_or_before(at);
            let after = restarts.at_or_after(at);
            assert!(before <= at.min(input.len()) && kept.contains(&before), "{at}: {before} before it");
            assert!(after >= at.min(input.len()) && kept.contains(&after), "{at}: {after} after it");
            assert!(kept.iter().all(|&point| point <= before || point > at.min(input.len())), "{at}: {before} is not the nearest at or before");
        }
        assert_eq!(Restarts::of(b"").chunks(), 0);
        assert_eq!(Restarts::of(b"").at_or_before(0), 0);
        assert!(restarts.size() < input.len() / 100);
    }

    /// The significant tokens lexed between two restart points are the serial
    /// lex's significant tokens there.
    #[test]
    fn the_significant_lex_between_restart_points_is_the_serial_ones() {
        let input = code(1_200);
        let restarts = Restarts::of(&input);
        let want = crate::gpu::significant_stream(&crate::lexer::lex(&input));
        let mut part = Significant::with_base(0, 0);
        let (mut kinds, mut spans) = (Vec::new(), Vec::new());
        let mut ends: Vec<usize> = (0..restarts.chunks()).filter_map(|k| restarts.in_chunk(k)).step_by(3).collect();
        ends.push(input.len());
        for pair in ends.windows(2) {
            lex_significant_between(&input, pair[0], pair[1], &mut part);
            kinds.extend_from_slice(&part.kinds);
            spans.extend_from_slice(&part.spans);
        }
        assert_eq!((kinds, spans), want);
    }
}
