//! Nesting the brackets do not write: how far each line is indented, and the
//! brackets that go unpaired.
//!
//! A line starts at the input's first byte and after each line feed. Its
//! indentation is the spaces and tabs it starts with, counted in bytes. A line
//! with nothing after them but a carriage return, its line feed or the input's
//! end is blank, and no reading here but the count of blank lines takes it in.
//! An [`IndentProfile`] reads the lines that start in a span. The rises and
//! falls of the indentation from one line that is not blank to the next are
//! the nesting the indentation writes: a rise opens a level, and a fall closes
//! one or more.
//!
//! A [`BracketProfile`] reads the brackets of each kind in a span: the opens
//! and the closes, the ones the lexer left unpaired, which the stress axis
//! reads no level from, and the span's own balance, the closes it leaves for an
//! earlier open and the opens it leaves for a later close, each kind read on
//! its own. The lexer pairs a close only with the nearest open, and only where
//! that open is of its kind, so `( [ ) ]` leaves its parentheses unpaired while
//! each kind's balance reads closed.

use crate::profile::{AxisCtx, AxisProfile};
use crate::token::{BracketKind, Token, TokenKind};

/// The bracket kinds, in the order a [`BracketProfile`]'s arrays hold them.
pub const KINDS: [BracketKind; 3] = [BracketKind::Paren, BracketKind::Square, BracketKind::Brace];

/// Where `kind` is in [`KINDS`].
#[must_use]
pub const fn kind_index(kind: BracketKind) -> usize {
    match kind {
        BracketKind::Paren => 0,
        BracketKind::Square => 1,
        BracketKind::Brace => 2,
    }
}

/// The greatest common divisor of `a` and `b`, `b` where `a` is 0.
const fn gcd(mut a: u64, mut b: u64) -> u64 {
    while a != 0 {
        let rest = b % a;
        b = a;
        a = rest;
    }
    b
}

/// One line's indentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    /// The byte the line starts at.
    pub start: usize,
    /// The spaces and tabs it starts with, in bytes.
    pub width: u64,
    /// Whether nothing but a carriage return, its line feed or the input's end
    /// follows them.
    pub blank: bool,
    /// Whether its indentation holds a tab.
    pub tab: bool,
    /// Whether its indentation holds a space.
    pub space: bool,
}

/// The line that starts at byte `start` of `bytes`.
#[must_use]
pub fn line_at(bytes: &[u8], start: usize) -> Line {
    let (mut width, mut tab, mut space) = (0u64, false, false);
    let mut at = start;
    while let Some(&b) = bytes.get(at) {
        match b {
            b' ' => space = true,
            b'\t' => tab = true,
            _ => break,
        }
        width += 1;
        at += 1;
    }
    let blank = matches!(bytes.get(at), None | Some(b'\r' | b'\n'));
    Line { start, width, blank, tab, space }
}

/// The bytes lines start at in `start..end` of `bytes`, in order.
pub fn line_starts(bytes: &[u8], start: usize, end: usize) -> impl Iterator<Item = usize> + '_ {
    let end = end.min(bytes.len());
    let start = start.min(end);
    let first = (start < end && (start == 0 || bytes[start - 1] == b'\n')).then_some(start);
    let rest = bytes[start..end].iter().enumerate().filter(|&(_, &b)| b == b'\n').map(move |(k, _)| start + k + 1).filter(move |&at| at < end);
    first.into_iter().chain(rest)
}

/// Every line of `bytes`, in order.
#[must_use]
pub fn lines(bytes: &[u8]) -> Vec<Line> {
    line_starts(bytes, 0, bytes.len()).map(|at| line_at(bytes, at)).collect()
}

/// What the lines that start in a span say of the nesting their indentation
/// writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IndentProfile {
    /// The lines that start in the span.
    pub lines: u64,
    /// Of them, the blank lines.
    pub blank: u64,
    /// The lines that are not blank and are indented.
    pub indented: u64,
    /// The lines that are not blank whose indentation holds a tab.
    pub tabbed: u64,
    /// The lines that are not blank whose indentation holds both a tab and a
    /// space.
    pub mixed: u64,
    /// The sum of the widths of the lines that are not blank, in bytes.
    pub width_sum: u64,
    /// The sum of those widths' squares.
    pub width_squares: u128,
    /// The widest indentation of a line that is not blank.
    pub widest: u64,
    /// The largest width every indented line's width is a whole multiple of:
    /// 0 where no line is indented.
    pub step: u64,
    /// How far the indentation rises from one line that is not blank to the
    /// next, in bytes.
    pub rise: u64,
    /// How far it falls.
    pub fall: u64,
    /// The widths of the span's first and last lines that are not blank, for
    /// the rise or fall across a join.
    ends: Option<(u64, u64)>,
}

impl IndentProfile {
    /// The reading of one line.
    #[must_use]
    pub fn of_line(line: &Line) -> Self {
        if line.blank {
            return IndentProfile { lines: 1, blank: 1, ..IndentProfile::default() };
        }
        let w = line.width;
        IndentProfile {
            lines: 1,
            indented: u64::from(w > 0),
            tabbed: u64::from(line.tab),
            mixed: u64::from(line.tab && line.space),
            width_sum: w,
            width_squares: u128::from(w) * u128::from(w),
            widest: w,
            step: w,
            ends: Some((w, w)),
            ..IndentProfile::default()
        }
    }

    /// The reading of the lines that start in `start..end` of `bytes`, each read
    /// against the bytes after it whether or not they are in the span.
    #[must_use]
    pub fn of_lines(bytes: &[u8], start: usize, end: usize) -> Self {
        line_starts(bytes, start, end).fold(IndentProfile::default(), |joined, at| joined.combine(&IndentProfile::of_line(&line_at(bytes, at))))
    }

    /// How many steps deep a line of `width` bytes is, the step being this
    /// reading's: 0 where no line is indented.
    #[must_use]
    pub fn depth_of(&self, width: u64) -> u64 {
        width.checked_div(self.step).unwrap_or(0)
    }
}

impl AxisProfile for IndentProfile {
    fn identity() -> Self {
        IndentProfile::default()
    }

    /// The reading of two spans one after the other: the counts and the sums
    /// add, the widest is the larger, the step the greatest common divisor, and
    /// the indentation rises or falls across the join from the first span's last
    /// line that is not blank to the second's first.
    fn combine(&self, later: &Self) -> Self {
        let (rise, fall) = match (self.ends, later.ends) {
            (Some((_, last)), Some((first, _))) => (first.saturating_sub(last), last.saturating_sub(first)),
            _ => (0, 0),
        };
        let ends = match (self.ends, later.ends) {
            (Some((first, _)), Some((_, last))) => Some((first, last)),
            (Some(ends), None) | (None, Some(ends)) => Some(ends),
            (None, None) => None,
        };
        IndentProfile {
            lines: self.lines + later.lines,
            blank: self.blank + later.blank,
            indented: self.indented + later.indented,
            tabbed: self.tabbed + later.tabbed,
            mixed: self.mixed + later.mixed,
            width_sum: self.width_sum + later.width_sum,
            width_squares: self.width_squares + later.width_squares,
            widest: self.widest.max(later.widest),
            step: gcd(self.step, later.step),
            rise: self.rise + later.rise + rise,
            fall: self.fall + later.fall + fall,
            ends,
        }
    }

    /// The reading of the lines that start inside the token.
    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        IndentProfile::of_lines(ctx.bytes, tok.start(), tok.end())
    }
}

/// The closes a span leaves for an earlier open and the opens it leaves for a
/// later close, of one bracket kind read on its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Balance {
    /// The closes no open in the span meets.
    pub closes: u64,
    /// The opens no close in the span meets.
    pub opens: u64,
}

impl Balance {
    /// The balance of two spans one after the other: the first's opens meet the
    /// second's closes.
    #[must_use]
    pub fn then(self, later: Balance) -> Balance {
        let met = self.opens.min(later.closes);
        Balance { closes: self.closes + later.closes - met, opens: self.opens - met + later.opens }
    }
}

/// What the brackets of each kind in a span do, the kinds in [`KINDS`]'s order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BracketProfile {
    /// The opens.
    pub opens: [u64; 3],
    /// The closes.
    pub closes: [u64; 3],
    /// The opens the lexer paired with no close.
    pub unpaired_opens: [u64; 3],
    /// The closes the lexer paired with no open.
    pub unpaired_closes: [u64; 3],
    /// Each kind's balance over the span.
    pub balance: [Balance; 3],
}

impl BracketProfile {
    /// The brackets the lexer left unpaired, of every kind.
    #[must_use]
    pub fn unpaired(&self) -> u64 {
        self.unpaired_opens.iter().chain(&self.unpaired_closes).sum()
    }

    /// Whether every kind's opens and closes meet inside the span.
    #[must_use]
    pub fn balanced(&self) -> bool {
        self.balance.iter().all(|b| *b == Balance::default())
    }
}

impl AxisProfile for BracketProfile {
    fn identity() -> Self {
        BracketProfile::default()
    }

    /// The reading of two spans one after the other: the counts add and each
    /// kind's balance joins.
    fn combine(&self, later: &Self) -> Self {
        let add = |a: [u64; 3], b: [u64; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
        BracketProfile {
            opens: add(self.opens, later.opens),
            closes: add(self.closes, later.closes),
            unpaired_opens: add(self.unpaired_opens, later.unpaired_opens),
            unpaired_closes: add(self.unpaired_closes, later.unpaired_closes),
            balance: [0, 1, 2].map(|k| self.balance[k].then(later.balance[k])),
        }
    }

    /// The reading of one token: a bracket's kind, and whether the lexer paired
    /// it; nothing for any other token.
    fn of_token(_idx: usize, tok: &Token, _ctx: &AxisCtx<'_>) -> Self {
        let mut p = BracketProfile::default();
        match tok.kind {
            TokenKind::Open(kind) => {
                let k = kind_index(kind);
                p.opens[k] = 1;
                p.balance[k].opens = 1;
                p.unpaired_opens[k] = u64::from(tok.mate().is_none());
            }
            TokenKind::Close(kind) => {
                let k = kind_index(kind);
                p.closes[k] = 1;
                p.balance[k].closes = 1;
                p.unpaired_closes[k] = u64::from(tok.mate().is_none());
            }
            _ => {}
        }
        p
    }
}

/// The tokens of `tokens` that are brackets the lexer left unpaired, by their
/// index.
pub fn unpaired(tokens: &[Token]) -> impl Iterator<Item = usize> + '_ {
    tokens.iter().enumerate().filter(|(_, t)| matches!(t.kind, TokenKind::Open(_) | TokenKind::Close(_)) && t.mate().is_none()).map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::fold_tokens;

    /// Texts that indent with spaces, with tabs and with both, end with and
    /// without a line feed, end their lines in carriage returns, and hold blank
    /// lines of every kind.
    fn texts() -> Vec<&'static [u8]> {
        vec![
            b"def f(x):\n    if x:\n        return 1\n\n    return 2\n",
            b"a\n\tb\n\t\tc\n\t d\n  \t e\nf",
            b"top\r\n  one\r\n    two\r\n\r\n  back\r\n",
            b"\n\n   \n\t\n",
            b"",
            b"no line feed at all",
            b"   leading\nx\n      deep\n  shallow\n",
        ]
    }

    #[test]
    fn a_line_reads_its_indentation_and_whether_it_is_blank() {
        let bytes = b"  a\n\t\tb\n \t\n\r\nx";
        let got = lines(bytes);
        let want = [(0, 2, false, false, true), (4, 2, false, true, false), (8, 2, true, true, true), (11, 0, true, false, false), (13, 0, false, false, false)];
        assert_eq!(got.len(), want.len());
        for (line, &(start, width, blank, tab, space)) in got.iter().zip(&want) {
            assert_eq!((line.start, line.width, line.blank, line.tab, line.space), (start, width, blank, tab, space), "{line:?}");
        }
    }

    #[test]
    fn the_indentation_reads_its_lines_their_step_and_how_far_it_rises_and_falls() {
        let bytes = b"def f(x):\n    if x:\n        return 1\n\n    return 2\n";
        let p = IndentProfile::of_lines(bytes, 0, bytes.len());
        assert_eq!((p.lines, p.blank, p.indented, p.tabbed, p.mixed), (5, 1, 3, 0, 0));
        assert_eq!((p.width_sum, p.width_squares, p.widest, p.step), (16, 96, 8, 4));
        assert_eq!((p.rise, p.fall), (8, 4), "two levels open and one closes");
        assert_eq!((p.depth_of(8), p.depth_of(4), p.depth_of(0)), (2, 1, 0));
        let flat = IndentProfile::of_lines(b"a\nb\n", 0, 4);
        assert_eq!((flat.step, flat.depth_of(3)), (0, 0), "no line is indented, so none is deep");
    }

    #[test]
    fn the_indentation_of_a_span_cut_at_any_byte_reads_as_the_whole() {
        for bytes in texts() {
            let whole = IndentProfile::of_lines(bytes, 0, bytes.len());
            assert_eq!(whole.lines as usize, lines(bytes).len(), "{bytes:?}");
            for cut in 0..=bytes.len() {
                let joined = IndentProfile::of_lines(bytes, 0, cut).combine(&IndentProfile::of_lines(bytes, cut, bytes.len()));
                assert_eq!(joined, whole, "{bytes:?} cut at {cut}");
            }
            assert_eq!(IndentProfile::default().combine(&whole), whole);
            assert_eq!(whole.combine(&IndentProfile::default()), whole);
        }
    }

    #[test]
    fn the_tokens_fold_to_the_indentation_of_the_whole_input_cut_at_any_token() {
        for bytes in texts() {
            let toks = crate::lexer::lex(bytes);
            let ctx = AxisCtx::new(bytes);
            let whole = IndentProfile::of_lines(bytes, 0, bytes.len());
            for mid in 0..=toks.len() {
                let left: IndentProfile = fold_tokens(0, &toks[..mid], &ctx);
                let right: IndentProfile = fold_tokens(mid, &toks[mid..], &ctx);
                assert_eq!(left.combine(&right), whole, "{bytes:?} cut at token {mid}");
            }
        }
    }

    #[test]
    fn a_balance_joins_the_opens_of_one_span_to_the_closes_of_the_next() {
        let b = |closes, opens| Balance { closes, opens };
        assert_eq!(b(1, 2).then(b(3, 1)), b(2, 1), "two opens meet two of three closes");
        assert_eq!(b(0, 1).then(b(1, 0)), b(0, 0));
        for x in 0..4 {
            for y in 0..4 {
                for z in 0..4 {
                    let (p, q, r) = (b(x, y), b(y, z), b(z, x));
                    assert_eq!(p.then(q).then(r), p.then(q.then(r)), "{p:?} {q:?} {r:?}");
                }
            }
        }
    }

    #[test]
    fn the_brackets_read_their_kinds_what_the_lexer_left_unpaired_and_each_kind_s_balance() {
        let fold = |text: &[u8]| -> BracketProfile {
            let toks = crate::lexer::lex(text);
            fold_tokens(0, &toks, &AxisCtx::new(text))
        };
        // The lexer pairs a close only with the nearest open of its kind, so the
        // crossing parentheses go unpaired though each kind balances alone.
        let crossed = fold(b"( [ ) ]");
        assert_eq!((crossed.opens, crossed.closes), ([1, 1, 0], [1, 1, 0]));
        assert_eq!((crossed.unpaired_opens, crossed.unpaired_closes), ([1, 0, 0], [1, 0, 0]));
        assert!(crossed.balanced());
        let cut = fold(b"{\"a\": [1, 2, {\"b\": 3}");
        assert_eq!((cut.unpaired_opens, cut.unpaired_closes, cut.unpaired()), ([0, 1, 1], [0, 0, 0], 2));
        assert_eq!(cut.balance, [Balance::default(), Balance { closes: 0, opens: 1 }, Balance { closes: 0, opens: 1 }]);
        assert!(!cut.balanced());
        let toks = crate::lexer::lex(b"x ) ( y");
        assert_eq!(unpaired(&toks).collect::<Vec<_>>(), [2, 4]);
    }

    #[test]
    fn with_one_kind_the_balance_is_what_the_lexer_left_unpaired() {
        for text in [&b"(()))("[..], b"))((", b"((a)(b))", b"[[]", b"}{}{"] {
            let toks = crate::lexer::lex(text);
            let p: BracketProfile = fold_tokens(0, &toks, &AxisCtx::new(text));
            for ((balance, closes), opens) in p.balance.iter().zip(p.unpaired_closes).zip(p.unpaired_opens) {
                assert_eq!((balance.closes, balance.opens), (closes, opens), "{text:?}");
            }
        }
    }

    #[test]
    fn the_brackets_of_a_text_cut_at_any_token_read_as_the_whole() {
        let mut text = b"fn f(a: [u8; 4]) { if a[0] { (a[1], {a[2]}) } else { [a[3]] } } ) ] { ( [ ".repeat(5);
        text.extend_from_slice(b"} ( ] ) [ {");
        let toks = crate::lexer::lex(&text);
        let ctx = AxisCtx::new(&text);
        let whole: BracketProfile = fold_tokens(0, &toks, &ctx);
        assert!(whole.unpaired() > 0 && !whole.balanced(), "{whole:?}");
        assert_eq!(whole.unpaired() as usize, unpaired(&toks).count());
        for mid in 0..=toks.len() {
            let left: BracketProfile = fold_tokens(0, &toks[..mid], &ctx);
            let right: BracketProfile = fold_tokens(mid, &toks[mid..], &ctx);
            assert_eq!(left.combine(&right), whole, "cut at token {mid}");
        }
    }
}
