//! A pattern that is a fixed sequence of token kinds - `\W`, `\N`, `\W \N` -
//! answered over the lexer's chunk parts in place.
//!
//! Such a pattern matches wherever that many consecutive significant tokens
//! carry those kinds, leftmost and non-overlapping, which is a window over
//! the kind-code stream and needs no engine. The parts the parallel lexer
//! writes for the device path already hold that stream - kind codes and
//! absolute byte spans, whitespace dropped - one part per chunk, so the scan
//! reads them where they were lexed: no token stream is stitched and no
//! index of the significant tokens is built.
//!
//! A pattern that opens with an open run of one kind and then has such a
//! sequence, `\W+ \N`, takes a whole run of its kind from whichever token of the
//! run a match starts at, so it is answered a run at a time: over the stream read
//! as runs, each stretch of tokens of one kind in a row one entry ([`KindRuns`]),
//! where an input keeps them because they are long enough, and a token at a time
//! otherwise.

use crate::ast::{Atom, Greed, Pattern};
use crate::engine::Span;
use crate::lexer::Significant;
use crate::token::{BracketKind, TokenKind};

/// The kind codes of `pattern` when it is one token kind or a concatenation
/// of them, none whitespace, which the significant stream drops, and none a
/// custom shape, which the default lex does not make.
#[must_use]
pub fn kind_sequence(pattern: &Pattern) -> Option<Vec<u32>> {
    let atoms: &[Pattern] = match pattern {
        Pattern::Concat(v) => v,
        one => std::slice::from_ref(one),
    };
    kind_codes(atoms).filter(|codes| !codes.is_empty())
}

/// The kind codes of `atoms` read as [`kind_sequence`] reads a pattern's, one a
/// token, and none where `atoms` holds none.
fn kind_codes(atoms: &[Pattern]) -> Option<Vec<u32>> {
    let mut codes = Vec::with_capacity(atoms.len());
    for atom in atoms {
        // `\W{2}` is the window `\W \W` written shorter: a repeat whose bounds
        // meet takes a fixed count of one kind and offers no other length, so it
        // expands here rather than reaching the engine. An open or unequal bound
        // does not, having a choice of lengths that a fixed window cannot carry.
        let (kind, times) = match atom {
            Pattern::Atom(Atom::Kind(kind)) => (kind, 1usize),
            Pattern::Repeat(inner, lo, Some(hi), _) if lo == hi && *lo > 0 => {
                let Pattern::Atom(Atom::Kind(kind)) = inner.as_ref() else {
                    return None;
                };
                (kind, *lo)
            }
            _ => return None,
        };
        if matches!(kind, TokenKind::Whitespace | TokenKind::Custom(_)) {
            return None;
        }
        for _ in 0..times {
            codes.push(kind.code());
        }
    }
    Some(codes)
}

/// The token kinds a match can open with, one bit a kind code.
///
/// A set rather than one kind because a balanced group opens on any of three
/// brackets where its own kind is not fixed, and reading only one of them would
/// refuse the other two.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OpeningKinds(u64);

/// The bit standing for "a token of any declared kind opens here", rather than
/// for one kind's code.
///
/// A built-in kind codes below 33 and a declared one from 33 up, so the top bit
/// carries no built-in kind and every declared kind shares this one. It is
/// reachable only through [`OpeningKinds::with_custom`]: [`OpeningKinds::just`]
/// refuses a custom kind outright and [`OpeningKinds::admits`] answers for one
/// before it takes a code, so no declared kind can set or read this bit as
/// though it were its own.
const CUSTOM: u64 = 1 << 63;

/// The bit standing for "a sample of any form opens here". A sample kind's
/// code is past the built-in block, and a pattern names every form at once
/// through `\{sample}`, so all the forms share this one bit.
const SAMPLE: u64 = 1 << 62;

/// The bit standing for "a pixel of any form opens here", as [`SAMPLE`] does
/// for the sample forms.
const PIXEL: u64 = 1 << 61;

/// The bit standing for "an instruction of any class opens here".
const INSTRUCTION: u64 = 1 << 60;

/// The bit standing for "a cell of any storage class opens here", and the
/// one for a rowid.
const CELL: u64 = 1 << 59;
const ROWID: u64 = 1 << 58;
const EVENT: u64 = 1 << 57;

/// The bit standing for "a token a structured reading makes opens here": a
/// name, a value's head, an end tag or any other token of a JSON text, a
/// table, an XML document or a YAML stream, whose codes are past the built-in
/// block.
const STRUCTURED: u64 = 1 << 56;

impl OpeningKinds {
    /// The set holding `kind` alone, or `None` for a kind no bit can carry.
    ///
    /// A declared kind has no bit of its own, and a set that admits one says so
    /// through [`Self::with_custom`]; every sample form shares one bit.
    #[must_use]
    pub fn just(kind: TokenKind) -> Option<OpeningKinds> {
        if matches!(kind, TokenKind::Custom(_)) {
            return None;
        }
        if matches!(kind, TokenKind::Sample(_)) {
            return Some(OpeningKinds(SAMPLE));
        }
        if matches!(kind, TokenKind::Pixel(_)) {
            return Some(OpeningKinds(PIXEL));
        }
        if matches!(kind, TokenKind::Instruction(_)) {
            return Some(OpeningKinds(INSTRUCTION));
        }
        if matches!(kind, TokenKind::Cell(_)) {
            return Some(OpeningKinds(CELL));
        }
        if kind == TokenKind::Rowid {
            return Some(OpeningKinds(ROWID));
        }
        if matches!(kind, TokenKind::Event(_)) {
            return Some(OpeningKinds(EVENT));
        }
        if matches!(kind, TokenKind::Json(_)) {
            return Some(OpeningKinds(STRUCTURED));
        }
        (kind.code() < 64).then(|| OpeningKinds(1 << kind.code()))
    }

    /// Both sets.
    #[must_use]
    pub fn with(self, other: OpeningKinds) -> OpeningKinds {
        OpeningKinds(self.0 | other.0)
    }

    /// This set, and a token of any declared kind besides.
    ///
    /// For an atom that tests a token's text rather than its kind. A declared
    /// shape decides its own token boundaries, so a token of a custom kind can
    /// carry the same bytes as the atom wants and does match it; refusing that
    /// anchor would lose the match.
    #[must_use]
    pub fn with_custom(self) -> OpeningKinds {
        OpeningKinds(self.0 | CUSTOM)
    }

    /// This set, and a token of a structured reading besides.
    ///
    /// For an atom that tests a token's text rather than its kind. A name and
    /// a value's head carry a key's or a value's text whole, so either can
    /// carry the same bytes as the atom wants and does match it.
    #[must_use]
    pub fn with_structured(self) -> OpeningKinds {
        OpeningKinds(self.0 | STRUCTURED)
    }

    /// Whether a token of `kind` could open a match.
    #[must_use]
    pub fn admits(self, kind: TokenKind) -> bool {
        // Answered before a code is taken, because a declared kind's code is no
        // bit position here: the set carries one bit for all of them, and one
        // for every sample form.
        if matches!(kind, TokenKind::Custom(_)) {
            return self.0 & CUSTOM != 0;
        }
        if matches!(kind, TokenKind::Sample(_)) {
            return self.0 & SAMPLE != 0;
        }
        if matches!(kind, TokenKind::Pixel(_)) {
            return self.0 & PIXEL != 0;
        }
        if matches!(kind, TokenKind::Instruction(_)) {
            return self.0 & INSTRUCTION != 0;
        }
        if matches!(kind, TokenKind::Cell(_)) {
            return self.0 & CELL != 0;
        }
        if kind == TokenKind::Rowid {
            return self.0 & ROWID != 0;
        }
        if matches!(kind, TokenKind::Event(_)) {
            return self.0 & EVENT != 0;
        }
        if matches!(kind, TokenKind::Json(_)) {
            return self.0 & STRUCTURED != 0;
        }
        let code = kind.code();
        code < 64 && self.0 & (1u64 << code) != 0
    }
}

/// The token kinds a match of `pattern` can begin with, where the pattern forces
/// them, or `None` where it does not.
///
/// For a caller that holds an anchor's token and wants to know whether a match
/// could begin there at all - the sweep tries an attempt at every significant
/// token, and one whose kind the pattern cannot open with dies inside `advance`
/// after the work of entering it.
///
/// Conservative by construction, and it has to be: an anchor refused here is an
/// anchor never tried, so a wrong answer is a missing match rather than a slow
/// scan. Every shape that can begin on a token other than the one it appears to
/// open with answers `None`, and `None` admits every anchor.
///
/// What it reads through, and why each is safe:
///
///   a concatenation   its elements in order, past any number of leading nodes
///                     that consume none, which are never the token an anchor
///                     is on. An element that must take a token is where
///                     the match opens and ends the walk. One that may take
///                     nothing leaves the opening to whatever follows, so its
///                     kinds join the next element's and the walk goes on -
///                     `(?>\W*) "="` opens on a word or on the `=`, and over
///                     the crate's own source that refuses 173,285 anchors of
///                     875,524 where declining the whole sequence refused none.
///   a binding         the pattern it wraps, which it does not change.
///   a repeat          its inner pattern. Taking a token at all means taking
///                     the inner pattern at least once, so the bounds do not
///                     change what it opens with; whether the repeat may take
///                     nothing is a separate question, asked by the
///                     concatenation above and by `takes_no_tokens` for the
///                     pattern as a whole. `P*`, `P?` and `P+` read the same way.
///   an atomic group   the group it wraps, whose first token is its own: the
///                     group discards the lengths its body did not prefer and
///                     none of that reaches the token it began at.
///   an alternation    every branch, unioned, and only where every one of them
///                     answers. A branch that declines is a branch that could
///                     open on anything, so one is enough to decline the whole -
///                     and the mode does not matter, because first-match picks
///                     among the same branches an ordinary alternation offers.
///   a balanced group  the open bracket it must start with - one kind where the
///                     group names one, all three where it does not.
///   a literal         the kind its own bytes lex to, where they lex to exactly
///                     one token, under the identity orbit alone. The atom
///                     compares a token's text and reads no kind, so the set
///                     also admits every declared kind: a shape chooses its own
///                     boundaries and can carry those same bytes. It admits
///                     every token of a structured reading too, since a name
///                     or a value's head carries a key's or a value's text
///                     whole.
///
/// What it does not read through, and why:
///
///   an edit group     `(A B C)~k` aligns its atoms against the tokens by a
///                     Levenshtein walk whose diagonal step is a match or a
///                     substitution, so at `k >= 1` the first atom can be
///                     substituted and any token at all opens the run. Measured
///                     over the crate's own source, `("let" \W "=")~1` opens on
///                     ten kinds - number, word, quoted, punct and all six
///                     brackets - and an opening-kind route could refuse 398 of
///                     873,589 anchors, 0.0%. A set built from the leading
///                     atoms would have answered `word` and lost the rest.
#[must_use]
pub fn first_kinds(pattern: &Pattern) -> Option<OpeningKinds> {
    // A pattern that can match no tokens matches at every anchor, so it forces
    // no opening kind and every anchor has to be tried. Asked once here rather
    // than at each node, because it is a question about the whole pattern and
    // the walk below asks a different one.
    if pattern.takes_no_tokens() {
        return None;
    }
    kinds_when_consuming(pattern)
}

/// The literal every match of `pattern` opens with, where the pattern opens
/// with one literal under the identity orbit, or `None` where it does not.
///
/// For a caller that holds a token of a structured reading and wants to know
/// whether a match could begin there: a name and a value's head carry a key's
/// or a value's text whole, so a literal opens on one only where the token's
/// bytes are the literal. Read through as [`first_kinds`] reads, past the
/// nodes that take no token and into a binding, an atomic group and a repeat;
/// an opener that may take nothing, an alternation and every other shape
/// answer `None`, which leaves every structured token to the attempt.
#[must_use]
pub fn opening_literal(pattern: &Pattern) -> Option<&str> {
    if pattern.takes_no_tokens() {
        return None;
    }
    literal_when_consuming(pattern)
}

/// The literal `pattern` opens with on a match that takes at least one token,
/// as [`opening_literal`] reads it.
fn literal_when_consuming(pattern: &Pattern) -> Option<&str> {
    match pattern {
        Pattern::Concat(v) => {
            // The first node that can take a token opens the match. One that
            // may take nothing leaves the opening to what follows it as well,
            // so no one literal opens every match.
            let opener = v.iter().find(|p| p.max_tokens() != Some(0))?;
            if opener.takes_no_tokens() {
                return None;
            }
            literal_when_consuming(opener)
        }
        Pattern::Bind(_, _, inner) | Pattern::Atomic(inner) => literal_when_consuming(inner),
        Pattern::Repeat(inner, _, _, _) | Pattern::Plus(inner, _) | Pattern::Star(inner, _) | Pattern::Opt(inner, _) => {
            literal_when_consuming(inner)
        }
        Pattern::Atom(Atom::Literal(lit, crate::orbit::OrbitGroup::Identity)) => Some(lit.as_str()),
        _ => None,
    }
}

/// The literal `pattern` opens with where that literal is the pattern's first
/// node, with no node before it, or `None`.
///
/// For a caller that leaves a word's attempt to the value's head that holds it
/// whole: an attempt at the head and one at the word take the same bytes and go
/// on from the same token, so they answer alike, unless a node before the
/// literal reads the place a match starts at, as a backward assertion does,
/// which a head and the word inside it do not share. A binding and an atomic
/// group are read through, since what they bind or keep is the same span at
/// either; anything else answers `None`.
#[must_use]
pub fn leading_literal(pattern: &Pattern) -> Option<&str> {
    match pattern {
        Pattern::Concat(v) => leading_literal(v.first()?),
        Pattern::Bind(_, _, inner) | Pattern::Atomic(inner) => leading_literal(inner),
        Pattern::Atom(Atom::Literal(lit, crate::orbit::OrbitGroup::Identity)) => Some(lit.as_str()),
        _ => None,
    }
}

/// The kinds `pattern` can begin with on a match that takes at least one token,
/// or `None` where it does not force them.
///
/// Distinct from [`first_kinds`], which answers for the pattern as a whole. A
/// star forces nothing on its own, since it matches nothing anywhere, but a star
/// that does take a token takes its inner pattern's first - and that is what a
/// concatenation needs to know about an element it may have to look past.
pub(crate) fn kinds_when_consuming(pattern: &Pattern) -> Option<OpeningKinds> {
    match pattern {
        Pattern::Concat(v) => {
            let mut set: Option<OpeningKinds> = None;
            for p in v {
                // A node that consumes nothing under any match is never the
                // token an anchor is on, so it is stepped over.
                if p.max_tokens() == Some(0) {
                    continue;
                }
                let here = kinds_when_consuming(p)?;
                set = Some(set.map_or(here, |s| s.with(here)));
                // An element that must take a token is where the match opens,
                // and nothing after it can carry the anchor. One that may take
                // nothing leaves the opening to whatever follows, so its kinds
                // join theirs and the walk goes on.
                if !p.takes_no_tokens() {
                    return set;
                }
            }
            // Every element could take nothing, so the run can match nothing and
            // opens anywhere. `first_kinds` refuses that case before it reaches
            // here; a nested one reaches it and declines.
            None
        }
        Pattern::Bind(_, _, inner) | Pattern::Atomic(inner) => kinds_when_consuming(inner),
        // Taking a token at all means taking the inner pattern at least once,
        // whatever the bounds allow, so the bounds do not matter here.
        Pattern::Repeat(inner, _, _, _)
        | Pattern::Plus(inner, _)
        | Pattern::Star(inner, _)
        | Pattern::Opt(inner, _) => kinds_when_consuming(inner),
        Pattern::Alt(branches, _) => {
            let mut rest = branches.iter();
            let first = kinds_when_consuming(rest.next()?)?;
            rest.try_fold(first, |set, branch| Some(set.with(kinds_when_consuming(branch)?)))
        }
        Pattern::Balanced(which, _) => match which {
            Some(bracket) => OpeningKinds::just(TokenKind::Open(*bracket)),
            None => [BracketKind::Paren, BracketKind::Square, BracketKind::Brace]
                .into_iter()
                .try_fold(OpeningKinds(0), |set, bracket| {
                    Some(set.with(OpeningKinds::just(TokenKind::Open(bracket))?))
                }),
        },
        // Whitespace is not offered an attempt and a custom shape is not made by
        // the default lex, so neither names an anchor this could refuse.
        Pattern::Atom(Atom::Kind(kind))
            if !matches!(kind, TokenKind::Whitespace | TokenKind::Custom(_)) =>
        {
            OpeningKinds::just(*kind)
        }
        // A literal under any other orbit matches a token whose canonical form
        // agrees with its own, which is not required to carry the same kind -
        // the notation orbit reads a glyph and its name as one - so only the
        // identity orbit, a byte compare, fixes the kind.
        Pattern::Atom(Atom::Literal(lit, crate::orbit::OrbitGroup::Identity)) => {
            literal_kind(lit).and_then(OpeningKinds::just).map(|set| set.with_custom().with_structured())
        }
        _ => None,
    }
}

/// The kind a token whose text is exactly `lit` carries under the default lex,
/// or `None` where those bytes are not one token.
///
/// Bytes that lex to several tokens name no single kind, and a literal that
/// covers only part of what it lexes says nothing about a token equal to the
/// whole of it.
fn literal_kind(lit: &str) -> Option<TokenKind> {
    let toks = crate::lexer::lex(lit.as_bytes());
    let mut significant = toks.iter().filter(|t| t.is_significant());
    let only = significant.next()?;
    if significant.next().is_some() || only.start() != 0 || only.end() != lit.len() {
        return None;
    }
    Some(only.kind)
}

/// How many tokens one block of an in-part read decides at once: the bits of
/// a `u32`, one a token.
///
/// A block's kinds are compared on vector lanes into one word of bits, and the
/// matches are read off the bits, so a block takes the same few steps whatever
/// kinds it holds, and no step branches on one token's kind. A loop that
/// branches on each token's kind runs at a pace set by which 64-byte lines of
/// the decoded-op cache its few instructions take up, which the code placed
/// before it decides; a block's steps are a block of tokens' worth, so the
/// lines they take up move the read far less.
const BLOCK: usize = 32;

/// The tokens of `block` of kind `code`: bit `j` set where token `j` is.
fn kind_bits(block: &[u32; BLOCK], code: u32) -> u32 {
    let mut bits = 0;
    for (j, &kind) in block.iter().enumerate() {
        bits |= u32::from(kind == code) << j;
    }
    bits
}

/// The [`BLOCK`] tokens of `kinds` from token `at`, which it holds.
fn block_at(kinds: &[u32], at: usize) -> &[u32; BLOCK] {
    match kinds[at..].first_chunk::<BLOCK>() {
        Some(block) => block,
        None => panic!("a block from token {at} runs past the {} tokens of its part", kinds.len()),
    }
}

/// A block's bits from bit `n` on: every bit from `n`, and none where `n` is
/// the block's length or more.
fn bits_from(n: usize) -> u32 {
    if n < BLOCK { u32::MAX << n } else { 0 }
}

/// The leftmost, non-overlapping matches of the kind sequence `codes` over
/// `parts`, the significant stream in input order, as byte spans.
///
/// The windows that end in the part they start in are read a block of starts
/// at a time, by `window_starts`: each bit it leaves is a start whose whole
/// window matches, and the scan takes the lowest, clears the starts that
/// window covers, and takes the next. The starts after a part's last whole
/// block are read in place a token at a time, and only a window that starts
/// in a part's last `codes.len() - 1` tokens is read across the part
/// boundary, by `window_across`.
#[must_use]
pub fn scan_kind_sequence(codes: &[u32], parts: &[Significant]) -> Vec<Span> {
    let mut out = Vec::new();
    let Some((&first, rest)) = codes.split_first() else {
        return out;
    };
    // `(p, i)` is the next position to try; the scan resumes past a match, or
    // one token on.
    let (mut p, mut i) = (0usize, 0usize);
    'parts: while p < parts.len() {
        let (kinds, spans) = (parts[p].kinds.as_slice(), parts[p].spans.as_slice());
        // A window from a start before `inside` ends in this part.
        let inside = kinds.len().saturating_sub(rest.len());
        while i + BLOCK <= inside {
            let at = i;
            let mut starts = window_starts(codes, kinds, at);
            i = at + BLOCK;
            while starts != 0 {
                let start = at + starts.trailing_zeros() as usize;
                out.push(Span { start: spans[start].0, end: spans[start + rest.len()].1 });
                // The scan resumes past the window, so no start it covers is
                // tried, in this block or the next.
                let past = start + codes.len();
                i = i.max(past);
                starts &= bits_from(past - at);
            }
        }
        while i < inside {
            if kinds[i] == first && rest.iter().zip(&kinds[i + 1..]).all(|(code, kind)| code == kind) {
                out.push(Span { start: spans[i].0, end: spans[i + rest.len()].1 });
                i += codes.len();
            } else {
                i += 1;
            }
        }
        while i < kinds.len() {
            if let Some((q, j)) = window_across(codes, parts, p, i) {
                // The window's last token is the one before `(q, j)`, in a later
                // part `q`.
                out.push(Span { start: spans[i].0, end: parts[q].spans[j - 1].1 });
                (p, i) = (q, j);
                continue 'parts;
            }
            i += 1;
        }
        p += 1;
        i = 0;
    }
    out
}

/// Where the kind sequence `codes`, read from token `i` of part `p` on across
/// part boundaries, ends: the part its last token is in and one past that
/// token, or `None` where the tokens there do not hold it.
fn window_across(codes: &[u32], parts: &[Significant], p: usize, i: usize) -> Option<(usize, usize)> {
    let (mut q, mut j) = (p, i);
    for &code in codes {
        while q < parts.len() && j >= parts[q].kinds.len() {
            q += 1;
            j = 0;
        }
        if q >= parts.len() || parts[q].kinds[j] != code {
            return None;
        }
        j += 1;
    }
    Some((q, j))
}

/// The starts of the kind sequence `codes` among the [`BLOCK`] tokens of
/// `kinds` from token `at`: bit `j` set where the window from token `at + j`
/// matches, which `kinds` holds the whole of.
///
/// Each of the sequence's kinds is compared over the block's tokens moved on
/// by its place in the sequence, and the comparisons' bits are and-ed, so a
/// bit is left only where every token of its window is of its kind.
fn window_starts(codes: &[u32], kinds: &[u32], at: usize) -> u32 {
    let mut starts = u32::MAX;
    for (t, &code) in codes.iter().enumerate() {
        starts &= kind_bits(block_at(kinds, at + t), code);
        if starts == 0 {
            break;
        }
    }
    starts
}

/// The kind code and bounds of a pattern that is one bounded repeat of a token
/// kind whose bounds differ - `\W{2,4}` - with how many the repeat takes.
///
/// A repeat whose bounds meet is a fixed window and [`kind_sequence`] expands
/// it. One whose bounds differ is a run: it takes as many consecutive tokens of
/// that kind as it can up to the upper bound, or as few as the lower bound
/// where it is lazy, and a fixed window cannot carry that choice. An open upper
/// bound is refused, since a run to the end of the stream is what the engine's
/// own sweep is for.
#[must_use]
pub fn kind_run(pattern: &Pattern) -> Option<(u32, usize, usize)> {
    let Pattern::Repeat(inner, lo, Some(hi), greed) = pattern else {
        return None;
    };
    let (lo, hi) = (*lo, *hi);
    if lo == 0 || lo >= hi {
        return None;
    }
    let Pattern::Atom(Atom::Kind(kind)) = inner.as_ref() else {
        return None;
    };
    if matches!(kind, TokenKind::Whitespace | TokenKind::Custom(_)) {
        return None;
    }
    // A lazy repeat takes the fewest it may, which is its lower bound and so a
    // fixed window after all; it is left to the sequence route above.
    matches!(greed, crate::ast::Greed::Greedy).then(|| (kind.code(), lo, hi))
}

/// The leftmost, non-overlapping matches of a run of between `lo` and `hi`
/// consecutive tokens of kind `code` over `parts`, as byte spans.
///
/// Greedy: a run takes as many as it can up to `hi`, and the scan resumes past
/// what it took. A run shorter than `lo` is no match and the scan steps one
/// token on, which is what the engine does with it. `lo` is at least one, as
/// [`kind_run`] gives it.
///
/// A part's whole blocks are read by `stretches_in_blocks`, a stretch of
/// tokens of the kind in a row at a time. The tokens after the last whole
/// block, with a stretch that reaches them, are counted in place a token at a
/// time, and a run is read on across the part boundary, by `run_across`,
/// only where it reaches the part's end short of `hi`.
#[must_use]
pub fn scan_kind_run(code: u32, lo: usize, hi: usize, parts: &[Significant]) -> Vec<Span> {
    debug_assert!(lo >= 1, "a run takes at least one token");
    let mut out = Vec::new();
    // A run never takes more than `hi`, so below `lo` it is never long enough.
    if hi < lo {
        return out;
    }
    let (mut p, mut i) = (0usize, 0usize);
    'parts: while p < parts.len() {
        let (kinds, spans) = (parts[p].kinds.as_slice(), parts[p].spans.as_slice());
        i = stretches_in_blocks(code, (lo, hi), kinds, spans, i, &mut out);
        while i < kinds.len() {
            if kinds[i] != code {
                i += 1;
                continue;
            }
            // How many of this kind follow inside the part, never past the
            // upper bound.
            let end = kinds.len().min(i + hi);
            let k = i + 1 + kinds[i + 1..end].iter().take_while(|&&kind| kind == code).count();
            if k < kinds.len() || k - i == hi {
                if k - i >= lo {
                    out.push(Span { start: spans[i].0, end: spans[k - 1].1 });
                    i = k;
                } else {
                    i += 1;
                }
                continue;
            }
            // The run reaches the part's end short of the upper bound, and the
            // parts after it may carry it on.
            let (q, j, took) = run_across(code, hi, parts, p, i);
            if took >= lo {
                let (e, last) = token_before(parts, q, j);
                out.push(Span { start: spans[i].0, end: parts[e].spans[last].1 });
                (p, i) = (q, j);
                continue 'parts;
            }
            i += 1;
        }
        p += 1;
        i = 0;
    }
    out
}

/// Reads the stretches of tokens of kind `code` in `kinds`' whole blocks from
/// token `i` on, adding their matches under the bounds `(lo, hi)` to `out`, and
/// gives the first token left unread: the start of a stretch that reaches past
/// the last whole block, or the first token after that block.
///
/// A stretch is the tokens of the kind in a row from the token the scan is at
/// to a token of another kind, and its matches are [`stretch_matches`]'. A
/// block's bits of the kind give each stretch that starts in it, at the lowest
/// bit left, and its length, the ones in a row from there; a stretch that
/// reaches the block's end is carried into the next block's leading ones.
fn stretches_in_blocks(code: u32, (lo, hi): (usize, usize), kinds: &[u32], spans: &[(u32, u32)], mut i: usize, out: &mut Vec<Span>) -> usize {
    // The start of a stretch that reaches the end of the blocks read so far.
    let mut open = None;
    while i + BLOCK <= kinds.len() {
        let at = i;
        let bits = kind_bits(block_at(kinds, at), code);
        i = at + BLOCK;
        let mut from = 0;
        if let Some(start) = open {
            let lead = bits.trailing_ones() as usize;
            if lead == BLOCK {
                continue;
            }
            stretch_matches(start, at + lead, (lo, hi), spans, out);
            open = None;
            from = lead;
        }
        let mut left = bits & bits_from(from);
        while left != 0 {
            let j = left.trailing_zeros() as usize;
            let len = (bits >> j).trailing_ones() as usize;
            if j + len == BLOCK {
                open = Some(at + j);
                break;
            }
            stretch_matches(at + j, at + j + len, (lo, hi), spans, out);
            left &= bits_from(j + len);
        }
    }
    if let Some(start) = open {
        i = start;
    }
    i
}

/// Adds to `out` the matches under the bounds `(lo, hi)` of the stretch of
/// tokens of one kind from token `start`, the token the scan is at, to before
/// token `end`, which is of another kind: as many of `hi` tokens as it holds,
/// and one of the tokens left after them where they are at least `lo`.
fn stretch_matches(start: usize, end: usize, (lo, hi): (usize, usize), spans: &[(u32, u32)], out: &mut Vec<Span>) {
    let mut at = start;
    while end - at >= hi {
        out.push(Span { start: spans[at].0, end: spans[at + hi - 1].1 });
        at += hi;
    }
    if end - at >= lo {
        out.push(Span { start: spans[at].0, end: spans[end - 1].1 });
    }
}

/// How many tokens of kind `code` follow from token `i` of part `p` on,
/// counted across part boundaries and never past `hi`, with the place one past
/// the last of them.
fn run_across(code: u32, hi: usize, parts: &[Significant], p: usize, i: usize) -> (usize, usize, usize) {
    let (mut q, mut j, mut took) = (p, i, 0usize);
    while took < hi {
        while q < parts.len() && j >= parts[q].kinds.len() {
            q += 1;
            j = 0;
        }
        if q >= parts.len() || parts[q].kinds[j] != code {
            break;
        }
        j += 1;
        took += 1;
    }
    (q, j, took)
}

/// The token before the place `(q, j)`: in part `q` where `j` is past its
/// first token, and otherwise the last token of the nearest part before it
/// that holds any.
fn token_before(parts: &[Significant], q: usize, j: usize) -> (usize, usize) {
    let (mut e, mut k) = (q, j);
    while k == 0 {
        e -= 1;
        k = parts[e].kinds.len();
    }
    (e, k - 1)
}

/// The significant kind stream read as runs: each longest stretch of
/// consecutive tokens of one kind is one run, held as its kind and how many
/// tokens it holds.
///
/// A pattern that opens with an open run of one kind, `\W+ \N`, takes all of a
/// run of that kind from whichever of its tokens a match starts at, so the run
/// is the unit such a pattern reads, and a walk of the runs reads one entry
/// where a walk of the tokens reads every token of the run. A run holds no
/// bytes: a match's bytes are read from the stream's spans, at its first and
/// last token.
///
/// Made from the lexer's parts across the cores, each array allocated once at
/// its full length: how many runs each part holds, then each part's runs written
/// into its own stretch. A run that a chunk boundary cuts in two, where one
/// part's last run and the next part's first are of one kind, is one run of the
/// stream, so the later part's first run is added to the run before it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KindRuns {
    /// Each run's kind code.
    kinds: Vec<u32>,
    /// How many tokens each run holds.
    lens: Vec<u32>,
}

/// How many runs `kinds` holds.
fn runs_in(kinds: &[u32]) -> usize {
    if kinds.is_empty() {
        return 0;
    }
    1 + kinds.windows(2).filter(|pair| pair[0] != pair[1]).count()
}

/// Write the runs of `codes` into `kinds` and `lens`, which hold exactly as
/// many, less the first where `joins`: that one goes on from the run before
/// `codes`, and its length is given back to be added there.
fn fill_runs(codes: &[u32], joins: bool, kinds: &mut [u32], lens: &mut [u32]) -> u32 {
    let mut out = 0usize;
    let mut joined = 0u32;
    let mut at = 0usize;
    while at < codes.len() {
        let kind = codes[at];
        let mut past = at + 1;
        while past < codes.len() && codes[past] == kind {
            past += 1;
        }
        let len = u32::try_from(past - at).expect("a run's length within the stored width");
        if joins && at == 0 {
            joined = len;
        } else {
            kinds[out] = kind;
            lens[out] = len;
            out += 1;
        }
        at = past;
    }
    joined
}

/// The fewest tokens a run, on average over the whole stream, at which a held
/// input keeps its runs for the open-run route: three tokens for every two runs.
///
/// Measured on PC2 over 16 MB of each corpus kind, a walk of kept runs took 0.6
/// of the token walk's time over prose (3.3 tokens a run) and wiki text (2.0),
/// about as long over code (1.33), and 1.2 to 1.4 times as long over data (1.13)
/// and logs (1.00), where a run is a token and the runs only add a read.
const LONG_RUNS_FROM: (usize, usize) = (3, 2);

/// How many runs each part of a stream holds, where each part's runs begin in
/// the whole, and whether a part's first run goes on from the last run of a part
/// before it, with how many runs and tokens the whole stream holds.
struct Counted {
    counts: Vec<usize>,
    places: Vec<(usize, bool)>,
    runs: usize,
    tokens: usize,
}

impl Counted {
    /// The runs of `parts` counted across the cores.
    fn of(parts: &[Significant], plan: &flynnel::JobPlan) -> Counted {
        let mut counts = vec![0usize; parts.len()];
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(plan, &mut counts, 1, |base, slots| {
            for (k, slot) in slots.iter_mut().enumerate() {
                *slot = runs_in(&parts[base + k].kinds);
            }
        });
        let mut places = Vec::with_capacity(parts.len());
        let (mut runs, mut tokens) = (0usize, 0usize);
        let mut last: Option<u32> = None;
        for (part, &count) in parts.iter().zip(&counts) {
            let joins = count > 0 && last.is_some() && part.kinds.first().copied() == last;
            places.push((runs, joins));
            runs += count - usize::from(joins);
            tokens += part.kinds.len();
            if let Some(&kind) = part.kinds.last() {
                last = Some(kind);
            }
        }
        Counted { counts, places, runs, tokens }
    }

    /// Whether the runs are long enough for a held input to keep them.
    fn long_enough(&self) -> bool {
        self.tokens * LONG_RUNS_FROM.1 >= self.runs * LONG_RUNS_FROM.0
    }
}

impl KindRuns {
    /// The runs of the stream `parts` holds, in order.
    #[must_use]
    pub fn of(parts: &[Significant]) -> KindRuns {
        let _making = crate::trace::phase("the runs of the kind stream");
        // A stream in one part, as the lexer leaves an input below the size it
        // splits at, has no boundary to join across and nothing to share out.
        if let [only] = parts {
            return KindRuns::of_part(only);
        }
        let plan = KindRuns::plan(parts);
        KindRuns::filled(parts, &plan, &Counted::of(parts, &plan))
    }

    /// The runs of the stream `parts` holds where they are long enough for a
    /// held input to keep them, which is where the stream averages at least
    /// three tokens for every two runs (`LONG_RUNS_FROM`); `None` where it holds
    /// fewer, and the open-run route walks the tokens.
    #[must_use]
    pub fn if_long_enough(parts: &[Significant]) -> Option<KindRuns> {
        let _making = crate::trace::phase("the runs of the kind stream, if long enough");
        let plan = KindRuns::plan(parts);
        let counted = Counted::of(parts, &plan);
        counted.long_enough().then(|| KindRuns::filled(parts, &plan, &counted))
    }

    /// The plan the runs are counted and written across the cores by, one item
    /// a part.
    fn plan(parts: &[Significant]) -> flynnel::JobPlan {
        // A plan counts its items in a u32, and past that the count only sizes
        // how the work is shared, so it stops there.
        let batch = parts.len().min(u32::MAX as usize) as u32;
        flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming)
    }

    /// The runs of `parts`, counted already, written across the cores.
    fn filled(parts: &[Significant], plan: &flynnel::JobPlan, counted: &Counted) -> KindRuns {
        let Counted { counts, places, runs: total, .. } = counted;
        let total = *total;
        let mut kinds = vec![0u32; total];
        let mut lens = vec![0u32; total];
        {
            // Each part's own stretch of the two, cut in order, with what its
            // first run adds to the run before it where it joins one.
            let mut stretches: Vec<(usize, &mut [u32], &mut [u32], u32)> = Vec::with_capacity(parts.len());
            let (mut kinds_left, mut lens_left) = (kinds.as_mut_slice(), lens.as_mut_slice());
            for (p, (&count, &(_, joins))) in counts.iter().zip(places.iter()).enumerate() {
                let n = count - usize::from(joins);
                let (here, after) = std::mem::take(&mut kinds_left).split_at_mut(n);
                kinds_left = after;
                let (held, rest) = std::mem::take(&mut lens_left).split_at_mut(n);
                lens_left = rest;
                stretches.push((p, here, held, 0));
            }
            flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(plan, &mut stretches, 1, |_, slots| {
                for (p, kinds, lens, joined) in slots.iter_mut() {
                    *joined = fill_runs(&parts[*p].kinds, places[*p].1, kinds, lens);
                }
            });
            let joined: Vec<(usize, u32)> =
                stretches.iter().filter(|stretch| places[stretch.0].1).map(|stretch| (places[stretch.0].0, stretch.3)).collect();
            drop(stretches);
            // In order, so a run crossing several parts adds up whole: a part
            // that holds nothing but such a run writes no run of its own, and
            // the part after it adds to the same one.
            for (start, len) in joined {
                lens[start - 1] += len;
            }
        }
        KindRuns { kinds, lens }
    }

    /// The runs of one part of the stream, the kinds read in order.
    fn of_part(part: &Significant) -> KindRuns {
        let count = runs_in(&part.kinds);
        let (mut kinds, mut lens) = (vec![0u32; count], vec![0u32; count]);
        fill_runs(&part.kinds, false, &mut kinds, &mut lens);
        KindRuns { kinds, lens }
    }

    /// How many runs there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.kinds.len()
    }

    /// Whether there are none, which is a stream holding no token.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }

    /// How many bytes it takes.
    #[must_use]
    pub fn size(&self) -> usize {
        (self.kinds.capacity() + self.lens.capacity()) * std::mem::size_of::<u32>()
    }
}

/// Where a scan takes what is kept of an input's lex from: its lattice, which
/// makes the runs of its kind stream on their first need where they are long
/// enough ([`KindRuns::if_long_enough`]) and keeps its tokens where a scan
/// made them.
pub(crate) trait RunsOf {
    /// The runs of the stream `parts` holds, which is the input's whole default
    /// lex, or `None` where they are too short to keep.
    fn kind_runs(&self, parts: &[Significant]) -> Option<&KindRuns>;

    /// Every token of the input's whole default lex, where kept: what a route
    /// that reads the bracket pairs the lexer recorded reads in place of a lex.
    fn kept_tokens(&self) -> Option<&[crate::token::Token]>;
}

/// A pattern that is an open run of one token kind and then a fixed sequence of
/// other kinds, or the run alone: `\W+ \N`, `\W{2,} \N \P`, `\N+`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRun {
    /// The run's kind code.
    code: u32,
    /// The fewest tokens the run takes.
    lo: usize,
    /// The kinds after the run, each with how many come in a row: `\N \N \W` is
    /// two numbers and then a word.
    then: Vec<(u32, usize)>,
}

impl OpenRun {
    /// Where the runs after run `r` of `runs` carry this pattern's kinds, the
    /// run holding the last token a match from `r` takes; `None` where they do
    /// not. The run alone ends in `r` itself.
    fn follows(&self, runs: &KindRuns, r: usize) -> Option<usize> {
        let Some((&(code, least), between)) = self.then.split_last() else {
            return Some(r);
        };
        let last = r + self.then.len();
        if last >= runs.kinds.len() {
            return None;
        }
        // A run before the last is as long as the sequence has its kind in a
        // row and no longer, since the kind after it differs. The last may run
        // on past what the match takes of it.
        let exact = between
            .iter()
            .zip(r + 1..)
            .all(|(&(kind, count), at)| runs.kinds[at] == kind && runs.lens[at] as usize == count);
        (exact && runs.kinds[last] == code && runs.lens[last] as usize >= least).then_some(last)
    }
}

/// The open run `pattern` is, where it is one: a greedy repeat of one token
/// kind that takes at least one token and has no upper bound, then a fixed
/// sequence of kinds as [`kind_sequence`] reads one that does not open with the
/// run's kind, or nothing after it.
///
/// Those two conditions are what let a run be read as one entry. The sequence
/// cannot take a token of the run's kind first, so a match from any token of a
/// run takes the rest of the run and then the sequence: every start in one run
/// reaches the same end, and the run's first token is the leftmost of them.
#[must_use]
pub fn open_run(pattern: &Pattern) -> Option<OpenRun> {
    let atoms: &[Pattern] = match pattern {
        Pattern::Concat(v) => v,
        one => std::slice::from_ref(one),
    };
    let (head, rest) = atoms.split_first()?;
    let (inner, lo) = match head {
        Pattern::Plus(inner, Greed::Greedy) => (inner, 1),
        Pattern::Repeat(inner, lo, None, Greed::Greedy) if *lo > 0 => (inner, *lo),
        _ => return None,
    };
    let Pattern::Atom(Atom::Kind(kind)) = inner.as_ref() else {
        return None;
    };
    if matches!(kind, TokenKind::Whitespace | TokenKind::Custom(_)) {
        return None;
    }
    let code = kind.code();
    let codes = kind_codes(rest)?;
    if codes.first() == Some(&code) {
        return None;
    }
    let mut then: Vec<(u32, usize)> = Vec::new();
    for next in codes {
        match then.last_mut() {
            Some((kind, count)) if *kind == next => *count += 1,
            _ => then.push((next, 1)),
        }
    }
    Some(OpenRun { code, lo, then })
}

/// The spans of a stream held in parts, read by index in the stream, each read
/// at or after the one before it.
struct Forward<'p> {
    parts: &'p [Significant],
    /// The part the last read was in, and the stream index that part begins at.
    part: usize,
    base: usize,
}

impl Forward<'_> {
    fn span(&mut self, k: usize) -> (u32, u32) {
        while k - self.base >= self.parts[self.part].spans.len() {
            self.base += self.parts[self.part].spans.len();
            self.part += 1;
        }
        self.parts[self.part].spans[k - self.base]
    }
}

/// The leftmost, non-overlapping matches of `open` over the stream `runs` reads
/// as runs, as byte spans. `parts` are that same stream, read only at a match's
/// first and last token.
///
/// A run of `open`'s kind holding at least the fewest tokens the run takes is a
/// match exactly where the runs after it carry `open`'s kinds in order, so each
/// run is one test and no token inside a run is read. Where a match takes only
/// the front of its last run, the walk reads on from the token after it, which
/// opens the next match when that run is of `open`'s kind.
#[must_use]
pub fn scan_open_run(open: &OpenRun, runs: &KindRuns, parts: &[Significant]) -> Vec<Span> {
    let _walking = crate::trace::phase("the open run route: the walk of the runs");
    let mut out = Vec::new();
    let mut tokens = Forward { parts, part: 0, base: 0 };
    let count = runs.kinds.len();
    // The run being read, the stream index of its first token, and how many of
    // its tokens the match before took.
    let (mut r, mut first, mut taken) = (0usize, 0usize, 0usize);
    while r < count {
        let len = runs.lens[r] as usize;
        let matched =
            if runs.kinds[r] == open.code && len - taken >= open.lo { open.follows(runs, r) } else { None };
        let Some(last) = matched else {
            (r, first, taken) = (r + 1, first + len, 0);
            continue;
        };
        let start = tokens.span(first + taken).0;
        // The stream index of the last run's first token, and how many of its
        // tokens the match takes: all of them where the run is the match's own,
        // else as many as the sequence has of that kind in a row.
        let at = first + runs.lens[r..last].iter().map(|&n| n as usize).sum::<usize>();
        let held = runs.lens[last] as usize;
        let upto = open.then.last().map_or(held, |&(_, n)| n);
        out.push(Span { start, end: tokens.span(at + upto - 1).1 });
        if upto == held {
            (r, first, taken) = (last + 1, at + held, 0);
        } else {
            (r, first, taken) = (last, at, upto);
        }
    }
    out
}

/// [`scan_open_run`] read from the kind stream itself, with no runs made: what
/// a scan of an open run reads where no runs are kept, a scan of fresh bytes or
/// of a held input whose runs are too short to keep.
///
/// It reads the stream a stretch of the run's kind at a time, the tokens of
/// that kind in a row from the token the scan is at, as `stretch_read` decides
/// one: a stretch holding at least the fewest tokens the run takes is a match
/// where the kinds after the run follow it in order. The scan goes on past a
/// match, or from the token where those kinds differ, which opens the next
/// stretch where it is of the run's kind; a stretch too short goes on from the
/// token after it.
///
/// A part's whole blocks are read off their bits: by `open_run_candidates`
/// where kinds follow the run, only the stretches the first of them follows,
/// and by `open_runs_in_blocks` for the run alone, every stretch. The tokens
/// after the last whole block, a stretch that reaches them, and one whose
/// kinds after it run past the part's end are read a stretch at a time, found
/// off the bits of the block each is in, and read on across the part boundary
/// where they reach it.
#[must_use]
pub fn scan_open_run_tokens(open: &OpenRun, parts: &[Significant]) -> Vec<Span> {
    let then: Vec<u32> = open.then.iter().flat_map(|&(kind, count)| std::iter::repeat_n(kind, count)).collect();
    let mut out = Vec::new();
    // `(p, i)` is the part and the token the scan is at, with no run open.
    let (mut p, mut i) = (0usize, 0usize);
    'parts: while p < parts.len() {
        i = if then.is_empty() {
            open_runs_in_blocks(open, &then, &parts[p], i, &mut out)
        } else {
            open_run_candidates(open, &then, &parts[p], i, &mut out)
        };
        let mut here = KindBits::new(&parts[p].kinds, open.code);
        loop {
            let first = here.next_of(i);
            if first == here.kinds.len() {
                break;
            }
            // The token after the stretch's last, read on across the part
            // boundary where the stretch reaches this part's end, and how many
            // tokens the stretch holds.
            let past = here.next_other(first + 1);
            let (after, held) = if past < here.kinds.len() {
                ((p, past), past - first)
            } else {
                let (q, j, more) = stretch_on(open.code, parts, p + 1);
                ((q, j), past - first + more)
            };
            let resume = if held < open.lo {
                after
            } else if then.is_empty() {
                let (e, last) = token_before(parts, after.0, after.1);
                out.push(Span { start: parts[p].spans[first].0, end: parts[e].spans[last].1 });
                after
            } else {
                let (q, j, followed) = then_from(&then, parts, after.0, after.1);
                if followed == then.len() {
                    let (e, last) = token_before(parts, q, j);
                    out.push(Span { start: parts[p].spans[first].0, end: parts[e].spans[last].1 });
                }
                (q, j)
            };
            if resume.0 != p {
                (p, i) = resume;
                continue 'parts;
            }
            i = resume.1;
        }
        p += 1;
        i = 0;
    }
    out
}

/// Reads the stretches of `open`'s kind in `part`'s whole blocks from token
/// `i` on, as [`scan_open_run_tokens`] reads them, the kinds after the run
/// `then`, adding their matches to `out`, and gives the first token left
/// unread: the start of a stretch that reaches past the last whole block or
/// whose kinds after it run past the part's end, or the first token after the
/// last whole block.
///
/// A block's bits of the kind give each stretch that starts in it, at the
/// lowest bit left, and its length, the ones in a row from there; a stretch
/// that reaches the block's end is carried into the next block's leading ones.
/// The scan goes on from the token `stretch_read` gives, in the same block or
/// a later one.
fn open_runs_in_blocks(open: &OpenRun, then: &[u32], part: &Significant, mut i: usize, out: &mut Vec<Span>) -> usize {
    let kinds = part.kinds.as_slice();
    // The start of a stretch that reaches the end of the blocks read so far.
    let mut open_from = None;
    'blocks: while i + BLOCK <= kinds.len() {
        let at = i;
        let bits = kind_bits(block_at(kinds, at), open.code);
        i = at + BLOCK;
        let mut from = 0;
        if let Some(start) = open_from {
            let lead = bits.trailing_ones() as usize;
            if lead == BLOCK {
                continue;
            }
            open_from = None;
            match stretch_read(open, then, part, (start, at + lead), out) {
                Some(resume) if resume >= at + BLOCK => {
                    i = resume;
                    continue;
                }
                Some(resume) => from = resume - at,
                None => return start,
            }
        }
        let mut left = bits & bits_from(from);
        while left != 0 {
            let j = left.trailing_zeros() as usize;
            let len = (bits >> j).trailing_ones() as usize;
            if j + len == BLOCK {
                open_from = Some(at + j);
                break;
            }
            match stretch_read(open, then, part, (at + j, at + j + len), out) {
                Some(resume) if resume >= at + BLOCK => {
                    i = resume;
                    continue 'blocks;
                }
                Some(resume) => left = bits & bits_from(resume - at),
                None => return at + j,
            }
        }
    }
    if let Some(start) = open_from {
        i = start;
    }
    i
}

/// Reads `open` over `part`'s whole blocks from token `i` on, as
/// [`scan_open_run_tokens`] reads it, the kinds after the run `then`, at least
/// one, adding its matches to `out`, and gives the first token left unread.
///
/// A match ends its stretch with the first of `then`, so a stretch followed by
/// any other kind is no match, and the scan passes it with nothing changed.
/// The stretches worth reading are found off two kinds' bits at once: a
/// block's tokens of `then`'s first kind whose token before is of the run's
/// kind. A candidate's stretch begins after the last token before it of
/// another kind, found off the bits as well, or at the token the scan is at
/// where that is later, and `stretch_read` decides it. A stretch that reaches
/// the block's end is carried into the next block, where its candidate may be
/// the block's first token.
fn open_run_candidates(open: &OpenRun, then: &[u32], part: &Significant, mut i: usize, out: &mut Vec<Span>) -> usize {
    let kinds = part.kinds.as_slice();
    // The first token the scan has not passed.
    let mut resume = i;
    // The start of the stretch of the run's kind that reaches the end of the
    // blocks read so far.
    let mut carried = None;
    while i + BLOCK <= kinds.len() {
        let at = i;
        let block = block_at(kinds, at);
        let run = kind_bits(block, open.code);
        i = at + BLOCK;
        let mut ends = kind_bits(block, then[0]) & (run << 1 | u32::from(carried.is_some())) & bits_from(resume.saturating_sub(at));
        while ends != 0 {
            let e = ends.trailing_zeros() as usize;
            // The tokens of another kind before the candidate; the stretch
            // begins after the last of them, or where the stretch carried in
            // began where the block holds none.
            let other = !(run | bits_from(e));
            let mut begun = at;
            if let Some(start) = carried {
                begun = start;
            }
            if other != 0 {
                begun = at + (u32::BITS - other.leading_zeros()) as usize;
            }
            match stretch_read(open, then, part, (begun.max(resume), at + e), out) {
                Some(next) => {
                    resume = next;
                    ends &= bits_from(resume.saturating_sub(at).max(e + 1));
                }
                None => return begun.max(resume),
            }
        }
        if run >> (BLOCK - 1) == 0 {
            carried = None;
        } else if run != u32::MAX {
            carried = Some(at + BLOCK - run.leading_ones() as usize);
        } else if carried.is_none() {
            carried = Some(at);
        }
    }
    if let Some(start) = carried {
        i = start;
    }
    i.max(resume)
}

/// Decides the stretch of `open`'s kind from token `start` of `part` to before
/// token `end`, which is of another kind: adds its match to `out` where it is
/// one, the kinds after the run `then` read in place, and gives the token the
/// scan goes on from: the one after a match, the one where the kinds after the
/// run differ, or `end` where the stretch is too short. `None` where those
/// kinds run past the part's end.
fn stretch_read(open: &OpenRun, then: &[u32], part: &Significant, (start, end): (usize, usize), out: &mut Vec<Span>) -> Option<usize> {
    if end - start < open.lo {
        return Some(end);
    }
    let spans = part.spans.as_slice();
    if then.is_empty() {
        out.push(Span { start: spans[start].0, end: spans[end - 1].1 });
        return Some(end);
    }
    let after = part.kinds.get(end..end + then.len())?;
    let followed = then.iter().zip(after).take_while(|(code, kind)| code == kind).count();
    if followed == then.len() {
        out.push(Span { start: spans[start].0, end: spans[end + followed - 1].1 });
    }
    Some(end + followed)
}

/// The tokens of one kind among a part's kinds, as bits a block at a time,
/// each block's made once: what a walk from one token of the kind, or of
/// another kind, to the next reads.
struct KindBits<'k> {
    kinds: &'k [u32],
    code: u32,
    /// The first token of the block whose bits are held, a multiple of
    /// [`BLOCK`], or `usize::MAX` before any are.
    at: usize,
    /// That block's bits: bit `j` set where token `at + j` is of the kind.
    bits: u32,
}

impl<'k> KindBits<'k> {
    fn new(kinds: &'k [u32], code: u32) -> Self {
        KindBits { kinds, code, at: usize::MAX, bits: 0 }
    }

    /// The bits of the block holding token `i`, which the part holds, with the
    /// block's first token.
    fn block_of(&mut self, i: usize) -> (usize, u32) {
        let at = i - i % BLOCK;
        if at != self.at {
            self.at = at;
            self.bits = if at + BLOCK <= self.kinds.len() {
                kind_bits(block_at(self.kinds, at), self.code)
            } else {
                // The part's last tokens, fewer than a block: no bit past them.
                let mut bits = 0;
                for (j, &kind) in self.kinds[at..].iter().enumerate() {
                    bits |= u32::from(kind == self.code) << j;
                }
                bits
            };
        }
        (at, self.bits)
    }

    /// The first token from token `i` on that is of the kind, or the part's
    /// length where none is.
    fn next_of(&mut self, mut i: usize) -> usize {
        while i < self.kinds.len() {
            let (at, bits) = self.block_of(i);
            let left = bits & bits_from(i - at);
            if left != 0 {
                return at + left.trailing_zeros() as usize;
            }
            i = at + BLOCK;
        }
        self.kinds.len()
    }

    /// The first token from token `i` on that is of another kind, or the
    /// part's length where none is.
    fn next_other(&mut self, mut i: usize) -> usize {
        while i < self.kinds.len() {
            let (at, bits) = self.block_of(i);
            let left = !bits & bits_from(i - at);
            if left != 0 {
                // A short last block's bits past the part read as another
                // kind's; the part's length stands for them.
                return (at + left.trailing_zeros() as usize).min(self.kinds.len());
            }
            i = at + BLOCK;
        }
        self.kinds.len()
    }
}

/// How many tokens of kind `code` open the stream from part `from` on, read
/// across part boundaries, with the place of the first token after them: the
/// first of another kind, or the stream's end, `(parts.len(), 0)`.
fn stretch_on(code: u32, parts: &[Significant], from: usize) -> (usize, usize, usize) {
    let mut held = 0;
    for (q, part) in parts.iter().enumerate().skip(from) {
        let past = KindBits::new(&part.kinds, code).next_other(0);
        if past < part.kinds.len() {
            return (q, past, held + past);
        }
        held += past;
    }
    (parts.len(), 0, held)
}

/// How many of the kinds `then` the tokens from token `i` of part `p` on carry
/// in order, read across part boundaries, with the place of the first token
/// past them: the token whose kind differs, the one after the last of `then`,
/// or the stream's end.
fn then_from(then: &[u32], parts: &[Significant], p: usize, i: usize) -> (usize, usize, usize) {
    let (mut q, mut j) = (p, i);
    for (followed, &code) in then.iter().enumerate() {
        while q < parts.len() && j >= parts[q].kinds.len() {
            q += 1;
            j = 0;
        }
        if q >= parts.len() || parts[q].kinds[j] != code {
            return (q, j, followed);
        }
        j += 1;
    }
    (q, j, then.len())
}

/// The bracket kind a balanced group accepts, or `None` for any kind, when its
/// interior is unconstrained.
///
/// Bare `\B` parses to a balanced group over `.*`: any bracket kind, any
/// interior. Such a group asks only where the brackets pair, and the lexer has
/// already decided that. One whose interior constrains anything needs an engine
/// that can test it, and this reports nothing for it.
#[must_use]
pub fn bare_balanced(pattern: &Pattern) -> Option<Option<crate::token::BracketKind>> {
    let Pattern::Balanced(kind, inner) = pattern else {
        return None;
    };
    let Pattern::Star(body, _) = inner.as_ref() else {
        return None;
    };
    matches!(body.as_ref(), Pattern::Atom(Atom::Any)).then_some(*kind)
}

/// Every balanced pair of `kind` in `toks`, leftmost and non-overlapping, from
/// the mates the lexer recorded.
///
/// The lexer pairs each bracket as it reads and writes the partner on both
/// tokens, so the answer exists the moment the lex ends and this is one pass
/// over it: an open bracket beginning at or after the last match's end opens
/// the next match, and one inside that match is the nesting the selection
/// skips. The set-reachability engine, which is what this shape reaches
/// otherwise, read 44.6203 ms over 7.34 MB where the lex alone is 2.9.
///
/// An unpaired bracket has no mate and is no match: the lexer leaves an
/// unclosed open and a stray close unpaired, which is what a scan reports of
/// them too.
#[must_use]
pub fn scan_balanced(
    kind: Option<crate::token::BracketKind>,
    toks: &[crate::token::Token],
) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut from = 0usize;
    for t in toks {
        let TokenKind::Open(k) = t.kind else { continue };
        if kind.is_some_and(|want| want != k) {
            continue;
        }
        let Some(m) = t.mate() else { continue };
        let start = t.start();
        if start < from {
            continue;
        }
        let end = toks[m].end();
        out.push(Span { start: start as u32, end: end as u32 });
        from = end;
    }
    out
}

/// [`scan_balanced`] over the lexer's parts, which carry mates of their own, so
/// the route answers where the chunks were lexed instead of over a token stream
/// stitched into one array first.
///
/// It reads the four things the token form reads - an open's kind, its mate,
/// its start, and the mate's end - and nothing else of a token, which is what
/// lets the parts stand in for one.
#[must_use]
pub fn scan_balanced_parts(
    kind: Option<crate::token::BracketKind>,
    parts: &[(crate::lexer::PairedSignificant, crate::lexer::Seams)],
) -> Vec<Span> {
    use crate::token::BracketKind;
    // The codes an open of the wanted bracket carries, read once. Asking which
    // bracket a code stands for walks the bracket block, and a scan asking it
    // per token would walk it over the whole stream to answer what one integer
    // compare answers here.
    let mut codes = [0u32; 3];
    let wanted = match kind {
        Some(k) => {
            codes = [TokenKind::Open(k).code(); 3];
            &codes[..1]
        }
        None => {
            for (slot, k) in codes
                .iter_mut()
                .zip([BracketKind::Paren, BracketKind::Square, BracketKind::Brace])
            {
                *slot = TokenKind::Open(k).code();
            }
            &codes[..]
        }
    };
    // The lowest and highest of them, so one comparison rejects every token
    // that is no open bracket at all - which is nearly every token - and the
    // exact test runs only for the few it lets through. Read off the codes
    // rather than assumed contiguous, so it stays a necessary condition
    // whatever the encoding does.
    let (lo, hi) = wanted.iter().fold((u32::MAX, 0), |(lo, hi), &c| (lo.min(c), hi.max(c)));

    // Where each part's run begins in the whole stream, with the total past the
    // end, so a mate resolves to the part holding it.
    let mut bases: Vec<u32> = Vec::with_capacity(parts.len() + 1);
    let mut acc = 0u32;
    for (part, _) in parts {
        bases.push(acc);
        acc += u32::try_from(part.mates.len()).expect("a token index within the stored width");
    }
    bases.push(acc);
    let end_of = |at: u32| -> u32 {
        let ci = bases.partition_point(|&b| b <= at) - 1;
        parts[ci].0.parts.spans[(at - bases[ci]) as usize].1
    };

    let _walking = crate::trace::phase("the balanced pass over the parts");
    let mut out: Vec<Span> = Vec::new();
    let mut from = 0u32;
    for (ci, (part, _)) in parts.iter().enumerate() {
        let base = bases[ci];
        let past = bases[ci + 1];
        for (i, &code) in part.parts.kinds.iter().enumerate() {
            if code < lo || code > hi || !wanted.contains(&code) {
                continue;
            }
            // An unpaired bracket has no mate and is no match, exactly as the
            // token form reports it.
            let mate = part.mates[i];
            if mate == crate::lexer::NO_MATE {
                continue;
            }
            let start = part.parts.spans[i].0;
            if start < from {
                continue;
            }
            // A bracket closes in the chunk that opened it unless it is one of
            // the few the seam walk paired, so the mate is looked for here
            // before it is looked for anywhere.
            let end = if mate >= base && mate < past {
                part.parts.spans[(mate - base) as usize].1
            } else {
                end_of(mate)
            };
            out.push(Span { start, end });
            from = end;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(src: &str, input: &[u8]) -> Vec<Span> {
        let p = crate::parse(src).expect("pattern parses");
        crate::nfa::scan_nfa(&p, input).expect("the single-pass engine takes these patterns")
    }

    fn routed(src: &str, input: &[u8]) -> Vec<Span> {
        let p = crate::parse(src).expect("pattern parses");
        let codes = kind_sequence(&p).expect("a kind sequence");
        crate::parallel_lex::lex_significant_parts_held(input, |parts| scan_kind_sequence(&codes, parts))
    }

    fn opens(src: &str) -> Option<OpeningKinds> {
        first_kinds(&crate::parse(src).expect("pattern parses"))
    }

    fn just(kind: TokenKind) -> Option<OpeningKinds> {
        OpeningKinds::just(kind)
    }

    /// The opening kind is read only where the pattern forces it, and declining
    /// is the answer everywhere else.
    ///
    /// An anchor this refuses is an anchor the sweep never tries, so the cost of
    /// reading a kind out of a pattern that does not force one is a match that
    /// is never found. A pattern that can match no tokens at all is the case
    /// that must decline: it matches at every anchor, so no kind is forced.
    #[test]
    fn an_opening_kind_is_read_only_where_the_pattern_forces_one() {
        assert_eq!(opens("\\W \\B"), just(TokenKind::Word), "a kind leads it");
        assert_eq!(opens("\\N \"=\""), just(TokenKind::Number), "and so here");
        assert_eq!(opens("\\W"), just(TokenKind::Word), "one atom is its own first");
        assert_eq!(opens("\\W:a \\B"), just(TokenKind::Word), "a binding is transparent");
        assert_eq!(opens("\\W{2} \\B"), just(TokenKind::Word), "a repeat that must take one");
        assert_eq!(opens("\\W+ \\B"), just(TokenKind::Word), "a plus always takes one");
        assert_eq!(opens("\\W*"), None, "a star alone matches nothing anywhere");
        assert_eq!(opens("\\W{0,3}"), None, "and so does a repeat from zero");
        assert_eq!(opens("(?>\\W*)"), None, "a group around one is the same case");
    }

    /// A literal opens on the kind its own bytes lex to, and on a declared kind
    /// besides.
    ///
    /// The atom compares a token's text and reads no kind at all, so the kinds
    /// it can match are the kinds a token carrying those bytes can have. Under
    /// the default lex that is one kind. Under a shape set it is also whatever
    /// shape claimed those bytes, and refusing that anchor would lose a match
    /// `scan_with_shapes` does find - which a pattern naming a library kind
    /// reaches without declaring anything, since those join the set themselves.
    ///
    /// A kind atom is the contrasting case and is asserted here beside it: that
    /// one tests the kind, so a declared kind is rightly refused.
    #[test]
    fn a_literal_opens_on_the_kind_its_bytes_lex_to() {
        let word = opens("\"let\" \\W \"=\"").expect("a literal leads it");
        assert!(word.admits(TokenKind::Word), "`let` lexes to a word");
        assert!(!word.admits(TokenKind::Number), "and to no other built-in kind");
        assert!(word.admits(TokenKind::Custom(0)), "a declared shape can carry those bytes");
        assert!(word.admits(TokenKind::Custom(200)), "whatever id it was given");

        let number = opens("\"200\" \\W").expect("a number literal leads it");
        assert!(number.admits(TokenKind::Number), "`200` lexes to a number");
        assert!(!number.admits(TokenKind::Word), "and not to a word");

        assert_eq!(opens("\"x=\" \\W"), None, "bytes that lex to two tokens name no kind");
        assert_eq!(opens("(?orbit:case \"Cat\") \\W"), None, "another orbit does not fix a kind");

        let kind_led = opens("\\W \\B").expect("a kind leads it");
        assert!(!kind_led.admits(TokenKind::Custom(0)), "a kind atom tests the kind itself");
    }

    /// A literal opens on a structured reading's tokens too, and a structured
    /// kind atom opens on them alone.
    ///
    /// A name and a value's head carry a key's or a value's text whole, so a
    /// literal equal to that text matches them, and refusing their anchors
    /// would lose a header field, a key or an element's name. Every structured
    /// kind shares one bit, as the sample forms do.
    #[test]
    fn a_literal_opens_on_a_structured_readings_names_and_heads() {
        use crate::json::ValueKind;
        let word = opens("\"level\"").expect("a literal leads it");
        for kind in ValueKind::ALL {
            assert!(word.admits(TokenKind::Json(kind)), "a literal opens on a token of kind {}", kind.name());
        }
        let string = opens(r"\{string}").expect("a structured kind leads it");
        assert!(string.admits(TokenKind::Json(ValueKind::Str)), "the kind itself");
        assert!(!string.admits(TokenKind::Word), "and no word");
        let word_atom = opens(r"\W").expect("a kind leads it");
        assert!(!word_atom.admits(TokenKind::Json(ValueKind::Name)), "a word atom refuses a name");
    }

    /// A pattern opens with a literal where its first token must be that
    /// literal under the identity orbit, and with none anywhere else.
    ///
    /// A structured token is tried for a literal only where its bytes are the
    /// literal, so a literal read where the opening is not fixed would refuse
    /// an anchor a match does open on; every unsure shape answers `None`.
    #[test]
    fn a_literal_that_opens_every_match_is_read_and_nothing_else_is() {
        let lit = |src: &str| opening_literal(&crate::parse(src).expect("pattern parses")).map(str::to_string);
        assert_eq!(lit("\"level\""), Some("level".to_string()));
        assert_eq!(lit("\"worker\" \"-\""), Some("worker".to_string()), "the first of a sequence");
        assert_eq!(lit("\"worker-22\""), None, "a text of several tokens opens on the first of them, or on one token with all of it");
        assert_eq!(lit("\"x\":a \\W"), Some("x".to_string()), "a binding is transparent");
        assert_eq!(lit("\"x\"{2} \\W"), Some("x".to_string()), "a repeat that must take one");
        assert_eq!(lit("\"x\"? \"y\""), None, "an opener that may take nothing");
        assert_eq!(lit("(?orbit:case \"x\")"), None, "another orbit compares no bytes");
        assert_eq!(lit("(\"x\" | \"y\") \\W"), None, "an alternation");
        assert_eq!(lit("\\W \"x\""), None, "a kind leads it");
    }

    /// A literal leads a pattern only where it is the pattern's first node.
    ///
    /// A word's attempt is left to the head that holds it only where the
    /// literal leads, so a node before it that reads the place a match starts
    /// at has to keep the word's attempt: the head and the word are two places.
    #[test]
    fn a_literal_leads_only_where_nothing_comes_before_it() {
        let lead = |src: &str| leading_literal(&crate::parse(src).expect("pattern parses")).map(str::to_string);
        assert_eq!(lead("\"level\""), Some("level".to_string()));
        assert_eq!(lead("\"worker\" \"-\""), Some("worker".to_string()), "the first of a sequence");
        assert_eq!(lead("\"x\":a \\W"), Some("x".to_string()), "a binding is transparent");
        assert_eq!(lead("~<(\\{string}) \"x\""), None, "a backward assertion comes before it");
        assert_eq!(lead("\"x\"{2} \\W"), None, "a repeat is not read through");
        assert_eq!(lead("(?orbit:case \"x\")"), None, "another orbit compares no bytes");
        assert_eq!(lead("\\W \"x\""), None, "a kind leads it");
    }

    /// The route admits the kind of every token that actually opens a match.
    ///
    /// The route reads the kind a literal's bytes lex to on their own, and the
    /// lexer's classification can turn on what surrounds a span: the blob gate
    /// reads entropy over the whole input, so a span read one way alone can be
    /// read another way in company. A literal whose kind moved between the two
    /// would refuse a real anchor, so the check is made against the matches
    /// rather than against the reading that produced them.
    ///
    /// The literals are the ones whose classification has the most room to
    /// move - a base64 run, a hex digest - beside a plain word and a number.
    #[test]
    fn the_route_admits_every_kind_that_opens_a_match() {
        let inputs: &[&[u8]] = &[
            b"let x = 1",
            b"a let = 2 let = 3",
            b"200 = x",
            b"aGVsbG8gd29ybGQhIQ== = x",
            b"deadbeefdeadbeefdeadbeefdeadbeef = x",
            b"tail aGVsbG8gd29ybGQhIQ== = x head",
        ];
        let sources = [
            "\"let\" \\W \"=\"",
            "\"200\" \"=\"",
            "\"aGVsbG8gd29ybGQhIQ==\" \"=\"",
            "\"deadbeefdeadbeefdeadbeefdeadbeef\" \"=\"",
        ];
        for src in sources {
            let pattern = crate::parse(src).expect("pattern parses");
            match first_kinds(&pattern) {
                // A route that declines admits every anchor, so it refuses none.
                None => {}
                Some(set) => {
                    for input in inputs {
                        let toks = crate::lexer::lex(input);
                        for span in crate::scan(&pattern, input) {
                            let opener = toks
                                .iter()
                                .find(|t| t.start() == span.start())
                                .expect("a match begins at a token");
                            assert!(
                                set.admits(opener.kind),
                                "{src} opens on {} over {:?}, and the route refuses it",
                                opener.kind.name(),
                                String::from_utf8_lossy(input)
                            );
                        }
                    }
                }
            }
        }
    }

    /// A declared shape that claims a literal's bytes still opens a match there.
    ///
    /// The route reads the kind those bytes lex to under the default lex, and a
    /// shape set can give the same bytes a kind of its own. The anchor has to
    /// survive that: `atom_test` compares a literal against the token's text and
    /// never against its kind, so the match is real and refusing its anchor
    /// would lose it. A pattern naming a library kind reaches this without
    /// declaring anything, since `scan_with_shapes` adds those to the set.
    ///
    /// This is the case the corpora cannot check - they declare no shapes - so
    /// it is asserted here rather than read off a table.
    #[test]
    fn a_declared_shape_carrying_a_literals_bytes_still_matches() {
        use crate::custom::{Precedence, ShapeSet};
        let pattern = crate::parse("\"let\" \\W \"=\"").expect("pattern parses");
        let input = b"let x = 1";

        let plain = crate::engine::scan_with_shapes(&pattern, input, &ShapeSet::new());
        assert_eq!(plain.len(), 1, "the default lex reads `let` as a word and matches");

        let mut shapes = ShapeSet::new();
        shapes.declare("keyword = `let`", Precedence::Before).expect("declares");
        let claimed = crate::engine::scan_with_shapes(&pattern, input, &shapes);
        assert_eq!(claimed, plain, "a shape claiming the bytes does not lose the match");
    }

    /// An alternation opens on any of its branches, and declines where one of
    /// them could open on anything.
    ///
    /// The union is the point: reading one branch would refuse every anchor the
    /// others begin at. The declining case is the guard on it - a branch that
    /// answers `None` is a branch whose first token is not forced, so no union
    /// over the rest describes what the pattern can start with.
    #[test]
    fn an_alternation_opens_on_every_branch_or_on_none() {
        for src in ["(\\N | \\W) \"=\"", "(\\N |> \\W) \"=\""] {
            let set = opens(src).unwrap_or_else(|| panic!("both branches force a kind: {src}"));
            assert!(set.admits(TokenKind::Number), "the number branch: {src}");
            assert!(set.admits(TokenKind::Word), "the word branch: {src}");
            assert!(!set.admits(TokenKind::Punct), "and nothing else: {src}");
        }
        // A branch that may take nothing does not decline the alternation: the
        // match opens on that branch or, where it takes nothing, on what
        // follows the alternation, so all three kinds join.
        let optional = opens("(\\N | \\W*) \"=\"").expect("the run must take a token");
        assert!(optional.admits(TokenKind::Number), "the number branch");
        assert!(optional.admits(TokenKind::Word), "the star branch when it takes one");
        assert!(optional.admits(TokenKind::Punct), "and the `=` when it takes none");
        let mixed = opens("(\\N | \"let\") \"=\"").expect("a literal branch forces a kind too");
        assert!(mixed.admits(TokenKind::Number), "the kind branch");
        assert!(mixed.admits(TokenKind::Word), "the literal branch, which lexes to a word");
        assert!(mixed.admits(TokenKind::Custom(0)), "and the literal's declared kinds");
        assert!(!mixed.admits(TokenKind::Punct), "and nothing else");
    }

    /// A leading node that takes no token is read through, and the kind is the
    /// first element's that can take one.
    ///
    /// A node matching no token is between tokens, so it is never the token
    /// an anchor is on. The first token a match takes is the first
    /// consuming element's, and that is the kind the anchor has to carry.
    /// Reading through one is what lets an anchored shape name a kind at all,
    /// because the anchor is written first and consumes nothing.
    #[test]
    fn a_leading_node_that_takes_no_token_is_read_through() {
        assert_eq!(opens("~\"lit\" \\W"), just(TokenKind::Word), "a guard is zero width");
        assert_eq!(opens("~(\\W) \\N"), just(TokenKind::Number), "so is an assertion");
        assert_eq!(opens("!~(\\W) \\N"), just(TokenKind::Number), "and its negation");
        assert_eq!(opens("@seam \\W"), just(TokenKind::Word), "and an axis anchor");
        assert_eq!(opens("@nested>0 \\N"), just(TokenKind::Number), "and a stress anchor");
    }

    /// A leading node that may take nothing joins its kinds to what follows.
    ///
    /// This declined until the union was measured, on the reading that no
    /// single set of kinds describes a node that may take nothing. A union
    /// does describe it, and exactly: a concatenation's match begins either
    /// with that element or, where it takes nothing, with whatever follows,
    /// and there is no third case. So the two sets together are complete
    /// rather than approximate, and refuse only anchors that are neither.
    ///
    /// The shape that made it worth doing is `(?>\W*) "="`, which over the
    /// crate's own source refuses 173,285 anchors of 875,524 under a route
    /// naming `word` and `punct`, and refused none while this declined. The
    /// kinds asserted here are the ones measured to open a match there.
    #[test]
    fn a_leading_node_that_may_take_nothing_joins_what_follows() {
        for (src, second) in [
            ("\\W{0,3} \"=\"", TokenKind::Punct),
            ("(?>\\W*) \"=\"", TokenKind::Punct),
            ("\\W* \\N", TokenKind::Number),
            ("\\W? \\N", TokenKind::Number),
        ] {
            let set = opens(src).unwrap_or_else(|| panic!("the run must take a token: {src}"));
            assert!(set.admits(TokenKind::Word), "the node itself can open it: {src}");
            assert!(set.admits(second), "and so can what follows, when it takes none: {src}");
            assert!(!set.admits(TokenKind::Quoted), "and nothing else does: {src}");
        }

        // A run whose every element may take nothing can match nothing, so it
        // opens at every anchor and forces no kind at all.
        assert_eq!(opens("\\W* \\N*"), None, "every element may take nothing");
        assert_eq!(opens("\\W*"), None, "and a star alone is that case");
    }

    /// A balanced group opens on a bracket, and on all three where it names no
    /// kind of its own.
    ///
    /// This is the shape the set exists for: reading one bracket where three
    /// are possible would refuse the other two, and every match beginning on
    /// them would be lost.
    #[test]
    fn a_balanced_group_opens_on_the_brackets_it_admits() {
        let set = opens("\\B").expect("a bare balanced group forces a bracket");
        for bracket in [BracketKind::Paren, BracketKind::Square, BracketKind::Brace] {
            assert!(set.admits(TokenKind::Open(bracket)), "{bracket:?} opens a bare group");
        }
        assert!(!set.admits(TokenKind::Word), "a word does not");
        assert!(!set.admits(TokenKind::Close(BracketKind::Paren)), "nor a close");
    }

    #[test]
    fn a_sequence_of_kinds_is_routable_and_nothing_else_is() {
        for src in ["\\W", "\\N", "\\W \\N", "\\N \\N \\W", "\\Q"] {
            let p = crate::parse(src).expect("pattern parses");
            assert!(kind_sequence(&p).is_some(), "{src} is a kind sequence");
        }
        // A repeat whose bounds meet is a fixed count of one kind and expands
        // to the window it is short for.
        for (src, want) in [("\\W{2}", 2usize), ("\\N{3}", 3), ("\\W{2} \\N", 3), ("\\W{1}", 1)] {
            let p = crate::parse(src).expect("pattern parses");
            let codes = kind_sequence(&p).unwrap_or_else(|| panic!("{src} is a kind sequence"));
            assert_eq!(codes.len(), want, "{src} spans {want} tokens");
        }
        // A literal, an alternation and a bind are not a fixed sequence of
        // kinds, and neither is a repeat that has a choice of lengths: an open
        // upper bound, unequal bounds, or a count of none.
        for src in
            ["\"alpha\"", "\\W \"=\"", "\\W*", "(\\W | \\N)", "\\W:n", "\\W{2,}", "\\W{2,4}"]
        {
            let p = crate::parse(src).expect("pattern parses");
            assert_eq!(kind_sequence(&p), None, "{src} must not route");
        }
    }

    #[test]
    fn the_kind_route_answers_what_the_engine_answers() {
        let inputs: &[&[u8]] = &[
            b"tag 1 tag 2 tag 3",
            b"1 2 3 tag tag 4 5 tag",
            b"alpha (beta) 42 \"q\" 7 8 9 x",
            b"",
            b"   ",
            b"tag\n1\ntag\n2",
            b"x",
        ];
        // The written-out windows, then the repeats they are short for, which
        // must give the same spans as the engine and as each other.
        for src in [
            "\\W", "\\N", "\\W \\N", "\\N \\W", "\\N \\N", "\\W \\W \\N", "\\Q", "\\W{2}",
            "\\N{2}", "\\W{3}", "\\W{2} \\N",
        ] {
            for input in inputs {
                assert_eq!(routed(src, input), engine(src, input), "{src} on {input:?}");
            }
        }
        for (long, short) in [("\\N \\N", "\\N{2}"), ("\\W \\W \\N", "\\W{2} \\N")] {
            for input in inputs {
                assert_eq!(routed(long, input), routed(short, input), "{long} against {short}");
            }
        }
    }

    /// A run of a kind reports what the engine reports, at every pair of bounds
    /// and over runs shorter than the lower bound, exactly as long as it, and
    /// longer than the upper bound - which is where a greedy run and a fixed
    /// window differ.
    #[test]
    fn a_kind_run_reports_what_the_engine_reports() {
        let mut corpus = String::new();
        for i in 0..300u32 {
            // Runs of one, two, three, four and six words, and numbers between
            // them so a run ends where the kind changes rather than at a line.
            corpus.push_str(&format!("a{i} {i}\n"));
            corpus.push_str(&format!("b{i} c{i} {i}\n"));
            corpus.push_str(&format!("d{i} e{i} f{i} {i}\n"));
            corpus.push_str(&format!("g{i} h{i} i{i} j{i} {i}\n"));
            corpus.push_str(&format!("k{i} l{i} m{i} n{i} o{i} p{i} {i}\n"));
        }
        let input = corpus.as_bytes();
        for src in ["\\W{2,4}", "\\W{1,2}", "\\W{3,6}", "\\W{2,3}", "\\N{1,2}"] {
            let p = crate::parse(src).expect("pattern parses");
            let (code, lo, hi) = kind_run(&p).expect("this shape is a kind run");
            let got = crate::parallel_lex::lex_significant_parts_held(input, |parts| {
                scan_kind_run(code, lo, hi, parts)
            });
            assert_eq!(got, engine(src, input), "{src}");
        }
        // Shapes this route is not for: bounds that meet are a fixed window the
        // sequence route expands, an open bound is a sweep, and a lazy repeat
        // takes its lower bound and so is a window too.
        for src in ["\\W{2}", "\\W{2,}", "\\W{2,4}?"] {
            let p = crate::parse(src).expect("pattern parses");
            assert!(kind_run(&p).is_none(), "{src} is not a greedy bounded run");
        }
    }

    /// The kind sequence's walk a token at a time, every step of every window
    /// read with the part boundary check: the reference the in-part read is
    /// held to.
    fn walked_sequence(codes: &[u32], parts: &[Significant]) -> Vec<Span> {
        let mut out = Vec::new();
        if codes.is_empty() {
            return out;
        }
        let (mut p, mut i) = (0usize, 0usize);
        loop {
            while p < parts.len() && i >= parts[p].kinds.len() {
                p += 1;
                i = 0;
            }
            if p >= parts.len() {
                break;
            }
            let (mut q, mut j) = (p, i);
            let mut matched = true;
            for &code in codes {
                while q < parts.len() && j >= parts[q].kinds.len() {
                    q += 1;
                    j = 0;
                }
                if q >= parts.len() || parts[q].kinds[j] != code {
                    matched = false;
                    break;
                }
                j += 1;
            }
            if matched {
                out.push(Span { start: parts[p].spans[i].0, end: parts[q].spans[j - 1].1 });
                p = q;
                i = j;
            } else {
                i += 1;
            }
        }
        out
    }

    /// The kind run's walk a token at a time, every count read with the part
    /// boundary check: the reference the in-part count is held to.
    fn walked_run(code: u32, lo: usize, hi: usize, parts: &[Significant]) -> Vec<Span> {
        let mut out = Vec::new();
        let (mut p, mut i) = (0usize, 0usize);
        loop {
            while p < parts.len() && i >= parts[p].kinds.len() {
                p += 1;
                i = 0;
            }
            if p >= parts.len() {
                break;
            }
            let (mut q, mut j, mut took) = (p, i, 0usize);
            while took < hi {
                while q < parts.len() && j >= parts[q].kinds.len() {
                    q += 1;
                    j = 0;
                }
                if q >= parts.len() || parts[q].kinds[j] != code {
                    break;
                }
                j += 1;
                took += 1;
            }
            if took >= lo {
                let (mut e, mut k) = (q, j);
                while k == 0 {
                    e -= 1;
                    k = parts[e].kinds.len();
                }
                out.push(Span { start: parts[p].spans[i].0, end: parts[e].spans[k - 1].1 });
                p = q;
                i = j;
            } else {
                i += 1;
            }
        }
        out
    }

    /// The open run's walk a token at a time, each token read against the state
    /// of the run and of the kinds after it: the reference the read a stretch
    /// at a time is held to.
    fn walked_open_run(open: &OpenRun, parts: &[Significant]) -> Vec<Span> {
        let then: Vec<u32> = open.then.iter().flat_map(|&(kind, count)| std::iter::repeat_n(kind, count)).collect();
        let mut out = Vec::new();
        let mut tokens = Forward { parts, part: 0, base: 0 };
        // The stream index of the open run's first token, how many of its kind
        // have come, and how many of `then` have followed the run.
        let (mut opened, mut count, mut matched) = (None::<usize>, 0usize, 0usize);
        let mut k = 0usize;
        for part in parts {
            for &kind in &part.kinds {
                if let Some(first) = opened {
                    if matched == 0 && kind == open.code {
                        count += 1;
                        k += 1;
                        continue;
                    }
                    if count >= open.lo && matched < then.len() && kind == then[matched] {
                        matched += 1;
                        if matched == then.len() {
                            out.push(Span { start: tokens.span(first).0, end: tokens.span(k).1 });
                            (opened, count, matched) = (None, 0, 0);
                        }
                        k += 1;
                        continue;
                    }
                    if then.is_empty() && count >= open.lo {
                        out.push(Span { start: tokens.span(first).0, end: tokens.span(k - 1).1 });
                    }
                    (opened, count, matched) = (None, 0, 0);
                }
                if kind == open.code {
                    (opened, count) = (Some(k), 1);
                }
                k += 1;
            }
        }
        if let Some(first) = opened
            && then.is_empty()
            && count >= open.lo
        {
            out.push(Span { start: tokens.span(first).0, end: tokens.span(k - 1).1 });
        }
        out
    }

    /// `kinds` cut into parts of the given lengths, empty parts among them,
    /// each token two bytes with a byte of space after it.
    fn cut_into_parts(kinds: &[u32], lengths: &[usize]) -> Vec<Significant> {
        let mut parts = Vec::new();
        let mut at = 0;
        for &len in lengths {
            let mut part = Significant::with_base(0, len);
            for (k, &kind) in kinds.iter().enumerate().skip(at).take(len) {
                part.kinds.push(kind);
                let start = u32::try_from(3 * k).expect("a short test stream");
                part.spans.push((start, start + 2));
            }
            parts.push(part);
            at += len;
        }
        assert_eq!(at, kinds.len(), "the lengths cut every token");
        parts
    }

    /// Windows, runs and open runs that cross part boundaries and block
    /// boundaries, start at a part's first token, end at its last and pass over
    /// empty parts find what the walk a token at a time finds, over streams of
    /// three kinds cut into parts of a few tokens up to several blocks. The
    /// kinds are drawn evenly, or with one kind three times in four or 31 times
    /// in 32, so that blocks hold many windows and stretches of one kind run
    /// across blocks. The open runs take the run alone and with kinds after it,
    /// lower bounds past a block, and kinds after the run that hold or end in
    /// the run's own kind.
    #[test]
    fn the_in_part_reads_find_what_the_walk_across_parts_finds() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % bound
        };
        // A window longer than a block, of one kind and then another.
        let long: Vec<u32> = std::iter::repeat_n(0, BLOCK + 1).chain([1]).collect();
        let sequences: [&[u32]; 8] = [&[0], &[0, 1], &[0, 0, 1], &[1, 0, 1, 0], &[2, 2, 2], &[0, 1, 2, 0, 1], &[0; 40], &long];
        let runs = [(0, 1, 2), (0, 2, 3), (1, 2, 4), (0, 3, 6), (2, 1, 5), (1, 1, 1), (0, 3, 2), (0, 1, 40), (0, 5, 70), (0, 2, 33)];
        let opens = [
            OpenRun { code: 0, lo: 1, then: vec![] },
            OpenRun { code: 0, lo: 3, then: vec![] },
            OpenRun { code: 0, lo: 1, then: vec![(1, 1)] },
            OpenRun { code: 0, lo: 2, then: vec![(1, 2)] },
            OpenRun { code: 0, lo: 1, then: vec![(1, 1), (0, 1)] },
            OpenRun { code: 0, lo: 1, then: vec![(1, 1), (0, 2), (2, 1)] },
            OpenRun { code: 1, lo: 1, then: vec![(0, 2)] },
            OpenRun { code: 0, lo: BLOCK + 8, then: vec![(2, 1)] },
            OpenRun { code: 2, lo: 1, then: vec![(0, 1), (1, 1)] },
        ];
        for case in 0..600 {
            let tokens = next(400) as usize;
            let kinds: Vec<u32> = (0..tokens)
                .map(|_| match case % 3 {
                    0 => next(3) as u32,
                    1 => u32::from(next(4) == 0) * (1 + next(2) as u32),
                    _ => u32::from(next(32) == 0) * (1 + next(2) as u32),
                })
                .collect();
            let longest = match case % 4 {
                0 => 7,
                1 => 60,
                2 => 140,
                _ => 401,
            };
            let mut lengths = Vec::new();
            let mut left = tokens;
            while left > 0 || lengths.len() < 2 {
                let len = (next(longest) as usize).min(left);
                lengths.push(len);
                left -= len;
            }
            let parts = cut_into_parts(&kinds, &lengths);
            for codes in sequences {
                assert_eq!(scan_kind_sequence(codes, &parts), walked_sequence(codes, &parts), "case {case}: {codes:?} over {lengths:?}");
            }
            for (code, lo, hi) in runs {
                assert_eq!(scan_kind_run(code, lo, hi, &parts), walked_run(code, lo, hi, &parts), "case {case}: {code} {lo}..={hi} over {lengths:?}");
            }
            for open in &opens {
                assert_eq!(scan_open_run_tokens(open, &parts), walked_open_run(open, &parts), "case {case}: {open:?} over {lengths:?}");
            }
        }
        assert!(scan_kind_sequence(&[0], &[]).is_empty() && scan_kind_run(0, 1, 2, &[]).is_empty(), "no parts");
        assert!(opens.iter().all(|open| scan_open_run_tokens(open, &[]).is_empty()), "no parts");
    }

    /// The serial sweep's matches, one thread carrying every attempt at once: the
    /// reference the open run route and the dispatched engine are held to.
    fn swept(src: &str, input: &[u8]) -> Vec<Span> {
        let p = crate::parse(src).expect("pattern parses");
        crate::nfa::scan_nfa_over_serial(&p, input, &crate::lexer::lex(input))
            .expect("the single-pass engine takes these patterns")
    }

    /// The open run route's matches over a fresh lex, its runs made from it,
    /// checked equal to the same route read a token at a time.
    fn open_routed(src: &str, input: &[u8]) -> Vec<Span> {
        let p = crate::parse(src).expect("pattern parses");
        let open = open_run(&p).unwrap_or_else(|| panic!("{src} is an open run"));
        crate::parallel_lex::lex_significant_parts_held(input, |parts| {
            let by_runs = scan_open_run(&open, &KindRuns::of(parts), parts);
            assert_eq!(scan_open_run_tokens(&open, parts), by_runs, "{src}: a token at a time");
            by_runs
        })
    }

    /// Runs of one to seven words, each ended by a different kind in turn - one
    /// number, two numbers and a word, punctuation, a quoted string, nothing but
    /// the line's end so the run goes on into the next line, and a number,
    /// punctuation and a number - so a run ends at every kind the sequences
    /// below test, and some runs cross lines.
    fn open_run_corpus(lines: u32) -> String {
        let mut out = String::new();
        for i in 0..lines {
            for w in 0..=(i % 7) {
                out.push_str(&format!("w{i}x{w} "));
            }
            match i % 6 {
                0 => out.push_str(&format!("{i}\n")),
                1 => out.push_str(&format!("{i} {} t{i}\n", i + 1)),
                2 => out.push_str(", next\n"),
                3 => out.push_str("\"q\" 5\n"),
                4 => out.push('\n'),
                _ => out.push_str(&format!("{i} . {i}\n")),
            }
        }
        out
    }

    /// The open run shapes these tests hold to the serial sweep: the run alone
    /// and with a lower bound past one, one kind after it, two of a kind after
    /// it, sequences ending in the run's own kind so the next match starts
    /// partway into a run, and runs of numbers and of punctuation.
    const OPEN_RUNS: [&str; 12] = [
        "\\W+ \\N",
        "\\W+",
        "\\W{2,} \\N",
        "\\W{3,}",
        "\\N+ \\W",
        "\\W+ \\N \\W",
        "\\W+ \\N \\N",
        "\\W+ \\N \\P \\N",
        "\\W+ \\P \\W",
        "\\W+ \\Q \\N",
        "\\P+ \\W",
        "\\W{2,} \\N \\N \\W",
    ];

    #[test]
    fn an_open_run_is_routable_and_nothing_else_is() {
        for src in OPEN_RUNS.iter().copied().chain(["\\W+ \\N{2}", "\\W{1,} \\N"]) {
            let p = crate::parse(src).expect("pattern parses");
            assert!(open_run(&p).is_some(), "{src} is an open run");
        }
        // A lazy run, a run that may take nothing, a sequence opening with the
        // run's own kind, a bounded run, a literal after the run, a run of
        // anything but one kind, a run that is not the opening, and a second
        // open run each take the engine.
        for src in [
            "\\W+? \\N",
            "\\W* \\N",
            "\\W{0,} \\N",
            "\\W+ \\W",
            "\\W+ \\W \\N",
            "\\W{2,5} \\N",
            "\\W+ \"x\"",
            "(\\W | \\N)+ \\P",
            "\\N \\W+",
            "\\W+ \\N+",
        ] {
            let p = crate::parse(src).expect("pattern parses");
            assert_eq!(open_run(&p), None, "{src} must not route");
        }
    }

    /// The open run route reports what the serial sweep reports, over inputs
    /// where every edge of a run is the first or last token of the input.
    #[test]
    fn an_open_run_reports_what_the_sweep_reports_at_the_edges() {
        let inputs: &[&[u8]] = &[
            b"",
            b"   ",
            b"x",
            b"7",
            b"x 7",
            b"x y 7",
            b"7 x y",
            b"x y 7 8 z",
            b"x y 7 z w 8 8 q",
            b"x 7 y 7 z 7",
            b"a b , c . d e 9 \"s\" 9",
            b"1 2 3 a 4 5 b c",
        ];
        for src in OPEN_RUNS {
            for input in inputs {
                assert_eq!(open_routed(src, input), swept(src, input), "{src} on {:?}", String::from_utf8_lossy(input));
            }
        }
    }

    /// The open run route reports what the serial sweep reports over the corpus,
    /// split into chunks across the cores and whole.
    #[test]
    fn an_open_run_reports_what_the_sweep_reports() {
        for lines in [300, 60_000] {
            let corpus = open_run_corpus(lines);
            let input = corpus.as_bytes();
            for src in OPEN_RUNS {
                let want = swept(src, input);
                assert!(!want.is_empty(), "{src} matches the corpus of {lines} lines");
                assert_eq!(open_routed(src, input), want, "{src} over {lines} lines");
            }
        }
        assert!(open_run_corpus(60_000).len() > crate::parallel_lex::active_parallel_threshold());
    }

    /// The runs are long enough to keep where the stream averages three tokens
    /// for every two runs or more, in one part and split into many, and are the
    /// stream's own runs where they are.
    #[test]
    fn the_runs_are_kept_from_three_tokens_for_every_two_runs() {
        for (line, long) in [("a b c 1\n", true), ("a b 1\n", true), ("a b 1 c 2 d ,\n", false), ("a 1 b 2\n", false)] {
            for times in [1, 200_000] {
                let text = line.repeat(times);
                crate::parallel_lex::lex_significant_parts_held(text.as_bytes(), |parts| {
                    let kept = KindRuns::if_long_enough(parts);
                    assert_eq!(kept.is_some(), long, "{line:?} {times} times over {} parts", parts.len());
                    if let Some(runs) = kept {
                        assert_eq!(runs, KindRuns::of(parts), "{line:?} {times} times");
                    }
                });
            }
        }
    }

    /// The runs made across the parts are the runs of the stream the parts
    /// hold: a run that chunk boundaries cut is one run, however many parts it
    /// crosses.
    #[test]
    fn the_runs_made_across_the_parts_are_the_runs_of_the_stream() {
        // Lines of three words with a number only every fifth line, so a run of
        // words crosses four line ends, and most boundaries the lexer splits at
        // cut a run in two.
        let mut corpus = String::new();
        for i in 0..200_000u32 {
            corpus.push_str(&format!("a{i} b{i} c{i}"));
            corpus.push_str(if i % 5 == 4 { " 7\n" } else { "\n" });
        }
        let input = corpus.as_bytes();
        crate::parallel_lex::lex_significant_parts_held(input, |parts| {
            let cut = parts.windows(2).filter(|pair| pair[0].kinds.last().is_some() && pair[0].kinds.last() == pair[1].kinds.first()).count();
            assert!(cut > 0, "some chunk boundary cuts a run, over {} parts", parts.len());
            let mut whole = Significant::with_base(0, 0);
            for part in parts {
                whole.kinds.extend_from_slice(&part.kinds);
                whole.spans.extend_from_slice(&part.spans);
            }
            let runs = KindRuns::of(parts);
            assert_eq!(runs, KindRuns::of_part(&whole), "the joined runs are the stream's own");
            assert_eq!(runs.lens.iter().map(|&n| n as usize).sum::<usize>(), whole.kinds.len());
            assert!(runs.kinds.windows(2).all(|pair| pair[0] != pair[1]), "no two runs in a row share a kind");
        });
        for src in ["\\W+ \\N", "\\W+", "\\W{4,} \\N", "\\N+ \\W"] {
            assert_eq!(open_routed(src, input), swept(src, input), "{src} across the boundaries");
        }
    }

    /// The balanced route reports what the set engine reports, over the cases
    /// that separate reading the lexer's mates from matching brackets naively:
    /// nesting, adjacency, an unclosed open, a stray close, a mismatched pair,
    /// all three kinds, and brackets inside a string, which the lexer does not
    /// pair because they are not tokens.
    #[test]
    fn the_balanced_route_reports_what_the_set_engine_reports() {
        let mut corpus = String::new();
        for i in 0..300u32 {
            corpus.push_str(&format!("if (cond_{i}) {{ do_{i}(x) ; }}\n"));
            corpus.push_str(&format!("call_{i}(alpha, [beta, {i}], gamma) ;\n"));
            corpus.push_str(&format!("bare_{i} = \"a ( b ) c\" ;\n"));
        }
        corpus.push_str("unclosed ( a b\nstray ) c\nmixed ( a ] b\n");
        let input = corpus.as_bytes();
        let toks = crate::lexer::lex(input);
        for src in ["\\B", "\\B(.*)", "\\B[.*]", "\\B{.*}"] {
            let p = crate::parse(src).expect("pattern parses");
            let kind = bare_balanced(&p).expect("this shape is a bare balanced group");
            let got = scan_balanced(kind, &toks);
            let want = crate::engine::scan_set_reachability(&p, input);
            assert_eq!(got, want, "{src}");
        }
        // A constrained interior is not this route's shape and must be refused,
        // or a group the engine has to test would be answered without testing.
        for src in ["\\B(\\W)", "\\B(\\N .*)", "\\B[\\W]"] {
            let p = crate::parse(src).expect("pattern parses");
            assert!(bare_balanced(&p).is_none(), "{src} constrains its interior");
        }
    }

    #[test]
    fn a_window_crossing_a_chunk_boundary_is_read_across_it() {
        // Above the parallel threshold the lex splits at newlines, so a
        // number ending one chunk and the word opening the next are one
        // window of `\N \W`.
        let mut input = String::new();
        for i in 0..200_000u32 {
            input.push_str("tag ");
            input.push_str(&(i % 1000).to_string());
            input.push('\n');
        }
        let bytes = input.as_bytes();
        assert!(bytes.len() > crate::parallel_lex::active_parallel_threshold());
        for src in ["\\N \\W", "\\W \\N", "\\N", "\\W \\N \\W"] {
            assert_eq!(routed(src, bytes), engine(src, bytes), "{src}");
        }
    }

    /// The balanced route over the parts answers what it answers over the
    /// stitched tokens, at every bracket kind and over an input long enough to
    /// be split - so the groups that span a chunk boundary are in it.
    #[test]
    fn the_balanced_route_over_parts_answers_what_it_answers_over_tokens() {
        use crate::token::BracketKind;
        let mut src = String::from("( {\n");
        for i in 0..20_000 {
            src.push_str(&format!("f_{i} [ a_{i} ] b_{i} ( c_{i} )\n"));
        }
        src.push_str("} )\n");
        let input = src.as_bytes();
        let toks = crate::parallel_lex::lex_parallel(input);
        for kind in [
            None,
            Some(BracketKind::Paren),
            Some(BracketKind::Square),
            Some(BracketKind::Brace),
        ] {
            let want = scan_balanced(kind, &toks);
            let got = crate::parallel_lex::lex_paired_parts_held(input, |parts| {
                scan_balanced_parts(kind, parts)
            });
            assert_eq!(got, want, "bracket kind {kind:?}");
        }
        // A short input takes the one-part path, which pairs everything inside
        // that part and joins nothing.
        for short in [&b""[..], b"()", b"a (b [c] d) e", b"( ]", b"a ) b ( c"] {
            let toks = crate::parallel_lex::lex_parallel(short);
            let want = scan_balanced(None, &toks);
            let got = crate::parallel_lex::lex_paired_parts_held(short, |parts| {
                scan_balanced_parts(None, parts)
            });
            assert_eq!(got, want, "{:?}", String::from_utf8_lossy(short));
        }
    }
}
