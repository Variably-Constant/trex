//! The matches inside the quoted strings of an input.
//!
//! A scan takes a quoted string as one token, so `\E` finds no address in
//! `{"email":"ann@example.com"}`. A redaction has to mask that address too.
//! [`with_matches_in_strings`] adds to the matches of a scan those that the
//! pattern has inside the strings: the text inside each string is read as an
//! input of its own, and so is the text of each string in it.
//!
//! ```
//! use trex::ShapeSet;
//! use trex::quoted::with_matches_in_strings;
//!
//! let email = trex::parse(r"\E").expect("a pattern");
//! let line = br#"{"email":"ann@example.com"}"#;
//! let found = trex::captures(&email, line, &trex::scan(&email, line));
//! assert!(found.is_empty());
//! let found = with_matches_in_strings(&email, line, &ShapeSet::new(), found);
//! assert_eq!(&line[found[0].start..found[0].end], b"ann@example.com");
//! ```

use std::ops::Range;

use crate::ast::Pattern;
use crate::custom::ShapeSet;
use crate::engine::Match;
use crate::prefilter::{boundary_at_or_after, boundary_at_or_before};
use crate::token::Token;

/// About how many bytes of an input one core reads at a time.
const PIECE: usize = 1 << 18;

/// About how long it takes to read a piece, in nanoseconds, which only says how
/// the pieces are shared out.
const PIECE_NS: u32 = 2_000_000;

/// `found`, the matches of `pattern` over `input`, together with the matches of
/// the pattern inside each quoted string, in order. A match inside a string is
/// left out where a match of `found` has a part of it.
///
/// A regular expression reads the text inside a string already, and
/// [`not_searched`] names the patterns that have no answer there, so for both
/// `found` comes back as it is.
#[must_use]
pub fn with_matches_in_strings(pattern: &Pattern, input: &[u8], shapes: &ShapeSet, found: Vec<Match>) -> Vec<Match> {
    joined(found, matches_in_strings(pattern, input, shapes, 0..input.len()))
}

/// The condition for which [`with_matches_in_strings`] does not search the
/// strings of `input`: one that compares with the rest of the input, such as
/// `@novel`, since a string is read alone. `None` where `pattern` has no such
/// condition, and where `input` has no quote.
#[must_use]
pub fn not_searched(pattern: &Pattern, input: &[u8]) -> Option<&'static str> {
    pattern.reads_other_lines().filter(|_| has_quote(input))
}

/// The text where the match `start..end` of `input` was found: the whole input,
/// or the inside of the string that the match is in, to any depth. An
/// explanation of the match reads its tokens there.
#[must_use]
pub fn text_around(input: &[u8], start: usize, end: usize) -> Range<usize> {
    let mut text = 0..input.len();
    let (mut from, mut to) = (boundary_at_or_before(input, start), boundary_at_or_after(input, end));
    loop {
        let tokens = crate::lexer::lex(&input[from..to]);
        let string = tokens
            .iter()
            .filter_map(crate::lexer::quoted_inside)
            .map(|inside| from + inside.start..from + inside.end)
            .find(|inside| inside.start <= start && end <= inside.end);
        let Some(inside) = string else { return text };
        (from, to) = (inside.start, inside.end);
        text = inside;
    }
}

/// The start of the token that goes on over byte `at` of `text`, or `at` where
/// none does. A token starts at byte `from`.
pub(crate) fn token_edge(text: &[u8], from: usize, at: usize) -> usize {
    if at <= from || at >= text.len() || text[at - 1] == b'\n' {
        return at;
    }
    let line = text[from..at].iter().rposition(|&b| b == b'\n').map_or(from, |k| from + k + 1);
    let end = crate::byte_simd::find(&text[at..], b"\n").map_or(text.len(), |k| at + k);
    let over = crate::lexer::lex(&text[line..end]).iter().find(|t| line + t.start() < at && at < line + t.end()).map(|t| line + t.start());
    over.unwrap_or(at)
}

/// The matches of `pattern` inside the quoted strings of `input[range]`, in
/// order. A token starts where the range does, and one ends where it does.
pub(crate) fn matches_in_strings(pattern: &Pattern, input: &[u8], shapes: &ShapeSet, range: Range<usize>) -> Vec<Match> {
    if matches!(pattern, Pattern::Raw(_)) || pattern.reads_other_lines().is_some() {
        return Vec::new();
    }
    let reader = Reader::of(pattern, shapes);
    if !reader.can_read(&input[range.clone()]) {
        return Vec::new();
    }
    let mut pieces: Vec<(Range<usize>, Vec<Match>)> = pieces_of(input, range).into_iter().map(|piece| (piece, Vec::new())).collect();
    let read = |(piece, found): &mut (Range<usize>, Vec<Match>)| {
        // Each string is a scan of its own, which names no route in the trace.
        let _quiet = crate::trace::Quiet::start();
        let text = &input[piece.clone()];
        if reader.can_read(text) {
            reader.strings_among(&tokens_of(input, piece), text, piece.start, found);
        }
    };
    if let [only] = pieces.as_mut_slice() {
        read(only);
    } else {
        let plan = flynnel::JobPlan::new(0, pieces.len() as u32)
            .with_leaf_shape(flynnel::LeafShape::PortCompute)
            .with_estimated_per_item_ns(PIECE_NS);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut pieces, 1, |_first, part| part.iter_mut().for_each(read));
    }
    pieces.into_iter().flat_map(|(_piece, found)| found).collect()
}

/// `found`, matches in order that do not overlap, together with each of `inside`
/// that overlaps none of them.
pub(crate) fn joined(found: Vec<Match>, inside: Vec<Match>) -> Vec<Match> {
    if inside.is_empty() {
        return found;
    }
    let mut all: Vec<Match> = Vec::with_capacity(found.len() + inside.len());
    let mut outside = found.into_iter().peekable();
    for one in inside {
        while let Some(before) = outside.next_if(|m| m.start <= one.start) {
            all.push(before);
        }
        let covered = all.last().is_some_and(|before| before.end > one.start) || outside.peek().is_some_and(|after| after.start < one.end);
        if !covered {
            all.push(one);
        }
    }
    all.extend(outside);
    all
}

/// `range` of `input` in pieces of about [`PIECE`] bytes, each of which has the
/// tokens alone that it has in the input.
fn pieces_of(input: &[u8], range: Range<usize>) -> Vec<Range<usize>> {
    let mut pieces = Vec::with_capacity(range.len() / PIECE + 1);
    let mut from = range.start;
    while from < range.end {
        let to = match from.checked_add(PIECE) {
            Some(want) if want < range.end => boundary_at_or_after(input, want).min(range.end),
            _the_last => range.end,
        };
        pieces.push(from..to);
        from = to;
    }
    pieces
}

/// The tokens that `input` has in `piece`, their places counted from its start.
fn tokens_of(input: &[u8], piece: &Range<usize>) -> Vec<Token> {
    // Whether a run of random characters is one token depends on the bytes
    // before it.
    let runs: Vec<(usize, usize)> = crate::lexer::blob_runs_within(input, piece.start, piece.end)
        .into_iter()
        .map(|(from, to)| (from - piece.start, to - piece.start))
        .collect();
    crate::lexer::lex_with_blobs(&input[piece.clone()], &runs, piece.len() / crate::lexer::TOKEN_BYTES_ESTIMATE)
}

/// Whether `text` has a quote, with which every quoted string starts.
fn has_quote(text: &[u8]) -> bool {
    crate::byte_simd::contains(text, b"\"") || crate::byte_simd::contains(text, b"'")
}

/// How the text of a string is searched.
struct Reader<'a> {
    pattern: &'a Pattern,
    shapes: &'a ShapeSet,
    /// The texts that every match has in it.
    needed: Vec<Vec<u8>>,
    /// Whether the text is cut into tokens under declared shapes or kinds.
    shaped: bool,
    /// Whether a name keeps every value it saves under a repetition.
    lists: bool,
}

impl<'a> Reader<'a> {
    fn of(pattern: &'a Pattern, shapes: &'a ShapeSet) -> Reader<'a> {
        let mut needed = Vec::new();
        crate::prefilter::collect_contained_literals(pattern, &mut needed);
        let shaped = !shapes.is_empty() || !pattern.library_kinds().is_empty();
        Reader { pattern, shapes, needed, shaped, lists: pattern.has_list_registers() }
    }

    /// Whether `text` can have a string with a match in it.
    fn can_read(&self, text: &[u8]) -> bool {
        has_quote(text) && self.can_match(text)
    }

    fn can_match(&self, text: &[u8]) -> bool {
        self.needed.iter().all(|needed| crate::byte_simd::contains(text, needed))
    }

    /// Add to `found` the matches inside each quoted string among `tokens`, the
    /// tokens of `text`, which starts at `base` of the input.
    fn strings_among(&self, tokens: &[Token], text: &[u8], base: usize, found: &mut Vec<Match>) {
        for inside in tokens.iter().filter_map(crate::lexer::quoted_inside) {
            self.inside_of(&text[inside.clone()], base + inside.start, found);
        }
    }

    /// Add to `found` the matches in `text`, the inside of a string, and those
    /// inside its own strings, in order.
    fn inside_of(&self, text: &[u8], base: usize, found: &mut Vec<Match>) {
        if !self.can_match(text) {
            return;
        }
        let first = found.len();
        let (pattern, shapes) = (self.pattern, self.shapes);
        let spans = if self.shaped { crate::scan_with_shapes(pattern, text, shapes) } else { crate::scan(pattern, text) };
        if !spans.is_empty() {
            let matches = match (self.shaped, self.lists) {
                (true, true) => crate::captures_with_shapes_and_lists(pattern, text, shapes, &spans),
                (true, false) => crate::captures_with_shapes(pattern, text, shapes, &spans),
                (false, true) => crate::captures_with_lists(pattern, text, &spans),
                (false, false) => crate::captures(pattern, text, &spans),
            };
            found.extend(matches.into_iter().map(|m| m.shifted(base)));
        }
        let own = found.len();
        if has_quote(text) {
            self.strings_among(&crate::lexer::lex(text), text, base, found);
        }
        if own > first && found.len() > own {
            let deeper = found.split_off(own);
            let here = found.split_off(first);
            found.extend(joined(here, deeper));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(pattern: &str, input: &str) -> Vec<String> {
        let pattern = crate::parse(pattern).expect(pattern);
        let shapes = ShapeSet::new();
        let outside = crate::captures(&pattern, input.as_bytes(), &crate::scan(&pattern, input.as_bytes()));
        let all = with_matches_in_strings(&pattern, input.as_bytes(), &shapes, outside);
        assert!(all.windows(2).all(|two| two[0].end <= two[1].start), "{input:?}: the matches are in order and apart");
        all.iter().map(|m| input[m.start..m.end].to_string()).collect()
    }

    #[test]
    fn the_strings_are_read_to_every_depth_and_in_order() {
        assert_eq!(found("\\N", r#"1 "2 '3' 4" 5 '6 "7 8"' 9"#), ["1", "2", "3", "4", "5", "6", "7", "8", "9"]);
        assert_eq!(found("\\E", r#"{"to":"ann@x.com","cc":"{\"to\":\"bob@x.com\"}"}"#), ["ann@x.com", "bob@x.com"]);
        // A match with the string itself has the matches inside it.
        assert_eq!(found("\\W \"=\" \\Q | \\N", r#"a="1 2" "3""#), [r#"a="1 2""#, "3"]);
        // A match does not go from a string to the text around it.
        assert_eq!(found("\\N \\N", r#"1 "2 3" 4"#), ["2 3"]);
    }

    #[test]
    fn a_condition_on_the_input_leaves_the_strings_out() {
        let novel = crate::parse("@novel \\N").expect("parses");
        assert_eq!(not_searched(&novel, b"1 \"2\""), Some("@novel"));
        assert_eq!(not_searched(&novel, b"1 2"), None);
        assert_eq!(not_searched(&crate::parse("^ \\N").expect("parses"), b"1 \"2\""), None);
        assert_eq!(found("@novel \\N", "1 \"2\" 1"), ["1"]);
    }

    /// The pieces of a large input give what one reading of it gives.
    #[test]
    fn a_large_input_is_read_in_pieces() {
        let line = |i: usize| format!("{i} say \"item {i} of '{i}'\"\n");
        let input: String = (0..40_000).map(line).collect();
        assert!(input.len() > 3 * PIECE);
        let numbers = found("\\N", &input);
        let want: Vec<String> = (0..40_000).flat_map(|i| std::iter::repeat_n(i.to_string(), 3)).collect();
        assert!(numbers == want, "{} numbers of {}", numbers.len(), want.len());
    }

    #[test]
    fn the_text_around_a_match_is_the_string_it_is_in() {
        let input = "a 1\nb \"2 '3'\" 4\n";
        let around = |digit: char| {
            let at = input.find(digit).expect("the digit is there");
            &input[text_around(input.as_bytes(), at, at + 1)]
        };
        assert_eq!((around('1'), around('2'), around('3'), around('4')), (input, "2 '3'", "3", input));
    }

    #[test]
    fn a_cut_moves_back_to_the_start_of_the_token_it_is_in() {
        let text = b"a 1\nb \"2 3\" 4\n";
        let edges: Vec<usize> = (0..=text.len()).map(|at| token_edge(text, 0, at)).collect();
        assert_eq!(edges, [0, 1, 2, 3, 4, 5, 6, 6, 6, 6, 6, 11, 12, 13, 14]);
    }
}
