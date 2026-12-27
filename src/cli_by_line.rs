//! A pattern compared with each line of an input alone, for the tables the one
//! search prints: the matches are those `trex -o` writes, read from the same
//! texts of each line.

use std::ops::Range;

use trex::ast::Pattern;

/// About how many bytes of lines a core reads at a time.
const PIECE: usize = 1 << 18;

/// About how long reading a piece takes, in nanoseconds, which only says how the
/// pieces are shared.
const PIECE_NS: u32 = 2_000_000;

/// A pattern, how it reads a line, and what each match needs.
#[derive(Clone, Copy)]
pub(crate) struct ByLine<'a> {
    pub(crate) pattern: &'a Pattern,
    pub(crate) shapes: &'a trex::ShapeSet,
    /// Whether the pattern reads tokens, and so the inside of a line's quoted
    /// strings too.
    pub(crate) tokens: bool,
    /// Whether each register keeps every binding it makes under a repetition.
    pub(crate) lists: bool,
    /// Whether the longest end of each match is asked for.
    pub(crate) longest: bool,
}

/// A match, and its longest end, or its own end where that was not asked for.
type Found = (trex::Match, usize);

/// The lines one core reads, and what it found in them.
struct Piece {
    lines: Range<usize>,
    found: Vec<Found>,
}

impl ByLine<'_> {
    /// The matches in `input` that take a byte, in order, and the longest end of
    /// each, every offset counted from the input's start. Where `nul_ends`, a NUL
    /// byte ends a line too, as in a part of a program.
    pub(crate) fn matches_of(self, input: &[u8], nul_ends: bool) -> (Vec<trex::Match>, Vec<usize>) {
        let line_of = |rest: &[u8]| {
            let end = if nul_ends { rest.iter().position(|&b| b == b'\n' || b == 0) } else { trex::byte_simd::find(rest, b"\n") };
            end.unwrap_or(rest.len())
        };
        // A line without the text that every match contains has none.
        let needed = crate::cli_grep::required_text(self.pattern)
            .and_then(|(text, folded)| (self.tokens && !folded).then_some(text.as_bytes()));
        let mut pieces = pieces_of(input);
        crate::cli_files::across_cores(&mut pieces, PIECE_NS, |_, piece| {
            // A line's scans are the table's own work, so under TREX_TRACE they
            // name no route.
            let _quiet = trex::trace::Quiet::start();
            let mut at = piece.lines.start;
            while at < piece.lines.end {
                let rest = &input[at..piece.lines.end];
                let line = &rest[..line_of(rest)];
                if needed.is_none_or(|text| trex::byte_simd::contains(line, text)) {
                    self.add_line(line, at, &mut piece.found);
                }
                at += line.len() + 1;
            }
        });
        pieces.into_iter().flat_map(|piece| piece.found).unzip()
    }

    /// Whether a line of `input` has a match that takes a byte, read up to the
    /// first line that has one. A NUL byte ends a line too, as the one search
    /// reads the lines of a binary file.
    pub(crate) fn matches_in_binary(self, input: &[u8]) -> bool {
        let _quiet = trex::trace::Quiet::start();
        let mut found = Vec::new();
        input.split(|&b| b == b'\n' || b == 0).any(|line| {
            self.add_line(line, 0, &mut found);
            !found.is_empty()
        })
    }

    /// Add the matches of `line`, which starts at `at` of the input.
    fn add_line(self, line: &[u8], at: usize, found: &mut Vec<Found>) {
        let text = crate::cli_grep::text_of_line(line);
        if !self.tokens {
            self.add_text(text, at, found);
            return;
        }
        let first = found.len();
        let mut texts = 0;
        crate::cli_grep::each_token_text(text, at, &mut |text, at| {
            let before = found.len();
            self.add_text(text, at, found);
            texts += usize::from(found.len() > before);
        });
        if texts < 2 {
            return;
        }
        // The inside of a quoted string is read after the text around it, so the
        // line's matches are put in order, and one that begins inside the match
        // before it is left out.
        let mut of_line = found.split_off(first);
        of_line.sort_by_key(|(m, _longest)| (m.start, m.end));
        let mut reached = 0;
        of_line.retain(|(m, _longest)| {
            let kept = m.start >= reached;
            if kept {
                reached = m.end;
            }
            kept
        });
        found.extend(of_line);
    }

    /// Add the matches of `text`, which starts at `at` of the input.
    fn add_text(self, text: &[u8], at: usize, found: &mut Vec<Found>) {
        let ByLine { pattern, shapes, lists, .. } = self;
        let shaped = !shapes.is_empty() || !pattern.library_kinds().is_empty();
        let spans = if shaped { trex::scan_with_shapes(pattern, text, shapes) } else { trex::scan(pattern, text) };
        if spans.is_empty() {
            return;
        }
        let matches = match (shaped, lists) {
            (true, true) => trex::captures_with_shapes_and_lists(pattern, text, shapes, &spans),
            (true, false) => trex::captures_with_shapes(pattern, text, shapes, &spans),
            (false, true) => trex::captures_with_lists(pattern, text, &spans),
            (false, false) => trex::captures(pattern, text, &spans),
        };
        let longest = self.longest.then(|| trex::longest_ends_with_shapes(pattern, text, shapes, &matches));
        for (k, m) in matches.into_iter().enumerate().filter(|(_, m)| m.end > m.start) {
            let end = longest.as_ref().map_or(m.end, |ends| ends[k]);
            found.push((m.shifted(at), at + end));
        }
    }
}

/// `input` in pieces of about [`PIECE`] bytes, each ending with a whole line.
fn pieces_of(input: &[u8]) -> Vec<Piece> {
    let mut pieces = Vec::with_capacity(input.len() / PIECE + 1);
    let mut from = 0;
    while from < input.len() {
        let least = (from + PIECE).min(input.len());
        let to = trex::byte_simd::find(&input[least..], b"\n").map_or(input.len(), |k| least + k + 1);
        pieces.push(Piece { lines: from..to, found: Vec::new() });
        from = to;
    }
    pieces
}

#[cfg(test)]
mod tests {
    use trex::Spanned;

    use super::*;

    /// The start, the text and the first register of each match.
    type Read = Vec<(usize, String, Option<String>)>;

    fn found(pattern: &str, input: &str) -> Read {
        read(pattern, input, true)
    }

    fn read(pattern: &str, input: &str, tokens: bool) -> Read {
        let shapes = if tokens { trex::ShapeSet::new() } else { trex::ShapeSet::raw() };
        let pattern = trex::parser::parse_with_shapes(pattern, &shapes).expect("a pattern");
        let by_line = ByLine { pattern: &pattern, shapes: &shapes, tokens, lists: false, longest: true };
        let (matches, longest) = by_line.matches_of(input.as_bytes(), false);
        assert_eq!(matches.len(), longest.len());
        assert!(matches.iter().zip(&longest).all(|(m, &end)| end >= m.end));
        matches
            .iter()
            .map(|m| (m.start, input[m.start..m.end].to_string(), m.register(0).map(|s| input[s.start..s.end].to_string())))
            .collect()
    }

    #[test]
    fn a_match_ends_with_its_line_and_its_registers_are_placed_in_the_input() {
        let input = "a=1 b\r\nc\n=2 d=3\n";
        assert_eq!(found("\\W:k \"=\" \\N", input), [(0, "a=1".to_string(), Some("a".to_string())), (12, "d=3".to_string(), Some("d".to_string()))]);
        let ends: Vec<String> = read("\\S+$", input, false).into_iter().map(|(_, text, _)| text).collect();
        assert_eq!(ends, ["b", "c", "d=3"]);
        assert!(read("c\\s=", input, false).is_empty());
    }

    #[test]
    fn the_inside_of_a_quoted_string_is_compared_too_and_no_match_overlaps_another() {
        let input = "msg=\"login ok\" by login\n";
        let words: Vec<String> = found("\"login\":w", input).into_iter().map(|(_, text, _)| text).collect();
        assert_eq!(words, ["login", "login"]);
        assert_eq!(found("\\W:w \"=\" .", input), [(0, "msg=\"login ok\"".to_string(), Some("msg".to_string()))]);
        assert_eq!(found("(\\W \"=\" . | \"ok\"):w", input).len(), 1);
    }

    #[test]
    fn the_pieces_are_the_input_and_each_ends_with_a_whole_line() {
        let input = "one line of words here\n".repeat(3 * PIECE / 23);
        let pieces = pieces_of(input.as_bytes());
        assert!(pieces.len() > 1);
        assert_eq!(pieces.iter().map(|p| p.lines.len()).sum::<usize>(), input.len());
        assert!(pieces.iter().all(|p| input[p.lines.clone()].ends_with('\n')));
        assert!(pieces.windows(2).all(|two| two[0].lines.end == two[1].lines.start));
        assert_eq!(found("\"words\"", &input).len(), 3 * PIECE / 23);
        assert!(pieces_of(b"").is_empty());
    }
}
