//! The forms an input's whole default lex is kept in, each made from another
//! with no second lex.
//!
//! The single-pass engine reads a lex's significant parts: a kind code and a
//! span for each significant token, no bracket paired. The set engine, the
//! axes and the split read every token, whitespace among them, each bracket
//! paired, and the token fields read the significant tokens among those. Every
//! byte of an input is in one token, and the bytes between two significant
//! tokens are whitespace, which the lexer cuts into runs of ASCII whitespace and
//! into a token of its own for each character of other whitespace. So every
//! token is made from the significant parts and the bytes, by cutting each gap
//! as the lexer cuts it and pairing the brackets as it pairs them.
//!
//! The parts of a lex made across the cores are one a chunk, and a form is made
//! from them across the cores too: each part's tokens by a leaf of their own,
//! their brackets paired inside the part, and the brackets a part leaves open
//! or closes over none paired across the parts after, as the parallel lexer
//! pairs them across its chunks.

use crate::lexer::{Seams, Significant};
use crate::token::{Token, TokenKind};

/// Each whitespace token the lexer cuts `gap` into, as its start and end in the
/// input, `at` being where `gap` starts: a run of ASCII whitespace is one token,
/// and each character of other whitespace one of its own. `gap` holds the
/// bytes between two significant tokens, which are whitespace alone, so a gap
/// of one byte is one ASCII whitespace byte: the usual gap, between two words,
/// cut with no search, as the lexer cuts a lone whitespace byte.
fn cut_gap(gap: &[u8], at: usize, mut each: impl FnMut(usize, usize)) {
    if gap.len() == 1 {
        each(at, at + 1);
        return;
    }
    let mut i = 0;
    while i < gap.len() {
        let start = i;
        i += if !gap[i].is_ascii_whitespace() {
            crate::lexer::utf8_char_at(gap, i).1
        } else if gap.get(i + 1).is_some_and(u8::is_ascii_whitespace) {
            crate::byte_simd::space_run(&gap[i..])
        } else {
            1
        };
        each(at + start, at + i);
    }
}

/// How many whitespace tokens the lexer cuts `gap` into, as [`cut_gap`] cuts
/// it.
fn gap_tokens(gap: &[u8]) -> usize {
    let mut count = 0;
    cut_gap(gap, 0, |_start, _end| count += 1);
    count
}

/// The brackets not yet closed, as the lexer pairs them: a close pairs with the
/// nearest open where that open is of its kind, a close that meets an open of
/// another kind pairs with nothing and leaves it open, and a close with no open
/// pairs with nothing.
#[derive(Default)]
struct Opens {
    /// Each open's index in the output and its index among every token.
    held: Vec<(usize, usize)>,
}

impl Opens {
    /// Read the token of `kind` at `at` in `out`, `index` among every token,
    /// pairing it where it closes the nearest open.
    fn read(&mut self, out: &mut [Token], at: usize, index: usize, kind: TokenKind) {
        match kind {
            TokenKind::Open(_) => self.held.push((at, index)),
            TokenKind::Close(bracket) => {
                if let Some(&(open_at, open_index)) = self.held.last()
                    && out[open_at].kind == TokenKind::Open(bracket)
                {
                    self.held.pop();
                    out[open_at].set_mate(Some(index));
                    out[at].set_mate(Some(open_index));
                }
            }
            _ => {}
        }
    }

    /// Whether the token of `kind` is a close that meets no open here: one
    /// that, in a part, the pairing across the parts decides.
    fn meets_none(&self, kind: TokenKind) -> bool {
        matches!(kind, TokenKind::Close(_)) && self.held.is_empty()
    }
}

/// Where each part's first gap starts: the end of the last significant token
/// of the parts before it, or the input's start where they hold none.
fn first_gaps(parts: &[Significant]) -> Vec<usize> {
    let mut at = 0;
    parts
        .iter()
        .map(|part| {
            let first = at;
            if let Some(&(_, end)) = part.spans.last() {
                at = end as usize;
            }
            first
        })
        .collect()
}

/// The plan a fan-out of one leaf a part runs under, over `bytes` bytes in
/// `parts` parts. A leaf walks its part's gaps and writes its tokens, which the
/// serial forms do at 2.5 to 4.2 ns a byte over the 4 and 16 MB heads of
/// prose, code and logs, so a part is reckoned at three nanoseconds a byte.
fn leaf_plan(parts: usize, bytes: usize) -> flynnel::JobPlan {
    let per_part_ns = ((bytes / parts.max(1)) as u64 * 3).min(u64::from(u32::MAX)) as u32;
    flynnel::JobPlan::new(0, u32::try_from(parts).expect("a part count within the plan's width"))
        .with_leaf_shape(flynnel::LeafShape::Streaming)
        .with_estimated_per_item_ns(per_part_ns)
}

/// Every token of the whole default lex of `bytes` whose significant parts are
/// `parts`: the tokens [`crate::lattice::whole_lex`] gives of `bytes`, made
/// with no second lex, in a vector of their count exactly. The parts of a lex
/// made across the cores are made into tokens across the cores, a leaf a part.
#[must_use]
pub fn tokens_of_parts(parts: &[Significant], bytes: &[u8]) -> Vec<Token> {
    if parts.len() < 2 {
        return tokens_of_parts_serial(parts, bytes);
    }
    let firsts = first_gaps(parts);
    let last = parts.len() - 1;
    let mut leaves: Vec<(Vec<Token>, Seams)> = std::iter::repeat_with(Default::default).take(parts.len()).collect();
    let leafing = crate::trace::phase("every token from the parts: a part a leaf");
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&leaf_plan(parts.len(), bytes.len()), &mut leaves, 1, |start, slots| {
        for (k, (tokens, seams)) in (start..).zip(slots.iter_mut()) {
            let end = if k == last { bytes.len() } else { firsts[k + 1] };
            part_tokens(&parts[k], bytes, firsts[k]..end, tokens, seams);
        }
    });
    drop(leafing);
    // Each leaf's spans are the input's own, so no part is shifted; and the
    // vector holds the tokens' count exactly before the stitch fills it, which
    // then reserves nothing more.
    let unshifted = vec![(0, 0); leaves.len()];
    let mut out = Vec::with_capacity(leaves.iter().map(|(tokens, _seams)| tokens.len()).sum());
    crate::parallel_lex::stitch_parallel_into(&leaves, &unshifted, &mut out);
    out
}

/// [`tokens_of_parts`] made on the calling thread: one walk over the parts
/// counts the tokens, and a second makes them.
fn tokens_of_parts_serial(parts: &[Significant], bytes: &[u8]) -> Vec<Token> {
    let mut count = 0;
    let mut at = 0;
    for part in parts {
        for &(start, end) in &part.spans {
            count += gap_tokens(&bytes[at..start as usize]) + 1;
            at = end as usize;
        }
    }
    count += gap_tokens(&bytes[at..]);
    let mut out = Vec::with_capacity(count);
    let mut opens = Opens::default();
    let mut at = 0;
    for part in parts {
        for (&code, &(start, end)) in part.kinds.iter().zip(&part.spans) {
            cut_gap(&bytes[at..start as usize], at, |from, to| out.push(Token::new(TokenKind::Whitespace, from, to)));
            let kind = TokenKind::from_code(code);
            let index = out.len();
            out.push(Token::new(kind, start as usize, end as usize));
            opens.read(&mut out, index, index, kind);
            at = end as usize;
        }
    }
    cut_gap(&bytes[at..], at, |from, to| out.push(Token::new(TokenKind::Whitespace, from, to)));
    out
}

/// The tokens of `part` and of the gaps around them within `within`, the
/// bytes from the end of the last significant token before the part to where
/// the next part's first gap starts, into `out`, each mate an index into
/// `out`: the brackets paired inside the part, and what that pairing leaves to
/// the pairing across the parts written to `seams`, as a chunk's lex leaves
/// it.
fn part_tokens(part: &Significant, bytes: &[u8], within: std::ops::Range<usize>, out: &mut Vec<Token>, seams: &mut Seams) {
    out.reserve((part.kinds.len() << 1) + 1);
    let mut opens = Opens::default();
    let mut at = within.start;
    for (&code, &(start, end)) in part.kinds.iter().zip(&part.spans) {
        cut_gap(&bytes[at..start as usize], at, |from, to| out.push(Token::new(TokenKind::Whitespace, from, to)));
        let kind = TokenKind::from_code(code);
        let here = out.len();
        out.push(Token::new(kind, start as usize, end as usize));
        if opens.meets_none(kind) {
            seams.close.push(here);
        } else {
            opens.read(out, here, here, kind);
        }
        at = end as usize;
    }
    cut_gap(&bytes[at..within.end], at, |from, to| out.push(Token::new(TokenKind::Whitespace, from, to)));
    seams.open.extend(opens.held.iter().map(|&(open_at, _index)| open_at));
}

/// One part's significant tokens, made by a leaf of their own: each mate an
/// index among every token counted from the part's first gap, how many tokens
/// of every kind the part and its gaps hold, and the brackets the pairing
/// inside the part leaves to the pairing across the parts, each as its place
/// among the part's tokens and its index among every token.
#[derive(Default)]
struct SignificantLeaf {
    tokens: Vec<Token>,
    every: usize,
    opens: Vec<(usize, usize)>,
    closes: Vec<(usize, usize)>,
}

/// The significant tokens of the whole default lex of `bytes` whose significant
/// parts are `parts`: the tokens [`crate::lattice::significant_lex`] gives of
/// `bytes`, each mate an index among every token of the lex, made with no
/// second lex and no token of whitespace made, in a vector of their count
/// exactly. The parts of a lex made across the cores are read across the
/// cores, a leaf a part.
#[must_use]
pub fn significant_of_parts(parts: &[Significant], bytes: &[u8]) -> Vec<Token> {
    if parts.len() < 2 {
        return significant_of_parts_serial(parts, bytes);
    }
    let firsts = first_gaps(parts);
    let mut leaves: Vec<SignificantLeaf> = std::iter::repeat_with(SignificantLeaf::default).take(parts.len()).collect();
    let plan = leaf_plan(parts.len(), bytes.len());
    let leafing = crate::trace::phase("the significant tokens from the parts: a part a leaf");
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut leaves, 1, |start, slots| {
        for (k, leaf) in (start..).zip(slots.iter_mut()) {
            part_significant(&parts[k], bytes, firsts[k], leaf);
        }
    });
    drop(leafing);
    // Each leaf's first index among every token, and each mate made one.
    let mut indices = Vec::with_capacity(leaves.len());
    let mut index = 0;
    for leaf in &leaves {
        indices.push(index);
        index += leaf.every;
    }
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut leaves, 1, |start, slots| {
        for (k, leaf) in (start..).zip(slots.iter_mut()) {
            for token in &mut leaf.tokens {
                if let Some(mate) = token.mate() {
                    token.set_mate(Some(indices[k] + mate));
                }
            }
        }
    });
    let mut out = Vec::with_capacity(leaves.iter().map(|leaf| leaf.tokens.len()).sum());
    let mut held: Vec<(usize, usize)> = Vec::new();
    for (leaf, &first) in leaves.iter().zip(&indices) {
        let place = out.len();
        out.extend_from_slice(&leaf.tokens);
        // Every close that met no open in the part comes before every open
        // the part leaves open, as an open before it would have been met; so
        // the part's closes meet the opens the parts before it left, and then
        // the part's own opens go on top of those.
        for &(at, index) in &leaf.closes {
            let (at, index) = (place + at, first + index);
            if let TokenKind::Close(bracket) = out[at].kind
                && let Some(&(open_at, open_index)) = held.last()
                && out[open_at].kind == TokenKind::Open(bracket)
            {
                held.pop();
                out[open_at].set_mate(Some(index));
                out[at].set_mate(Some(open_index));
            }
        }
        held.extend(leaf.opens.iter().map(|&(at, index)| (place + at, first + index)));
    }
    out
}

/// [`significant_of_parts`] made on the calling thread, in one walk over the
/// parts.
fn significant_of_parts_serial(parts: &[Significant], bytes: &[u8]) -> Vec<Token> {
    let mut out = Vec::with_capacity(parts.iter().map(|part| part.kinds.len()).sum());
    let mut opens = Opens::default();
    let mut at = 0;
    let mut whitespace = 0;
    for part in parts {
        for (&code, &(start, end)) in part.kinds.iter().zip(&part.spans) {
            whitespace += gap_tokens(&bytes[at..start as usize]);
            let kind = TokenKind::from_code(code);
            let here = out.len();
            out.push(Token::new(kind, start as usize, end as usize));
            opens.read(&mut out, here, here + whitespace, kind);
            at = end as usize;
        }
    }
    out
}

/// The significant tokens of `part` into `leaf`, its first gap starting at
/// `from`, as [`SignificantLeaf`] holds them.
fn part_significant(part: &Significant, bytes: &[u8], from: usize, leaf: &mut SignificantLeaf) {
    leaf.tokens.reserve_exact(part.kinds.len());
    let mut opens = Opens::default();
    let mut at = from;
    let mut every = 0;
    for (&code, &(start, end)) in part.kinds.iter().zip(&part.spans) {
        every += gap_tokens(&bytes[at..start as usize]);
        let kind = TokenKind::from_code(code);
        let here = leaf.tokens.len();
        leaf.tokens.push(Token::new(kind, start as usize, end as usize));
        if opens.meets_none(kind) {
            leaf.closes.push((here, every));
        } else {
            opens.read(&mut leaf.tokens, here, every, kind);
        }
        every += 1;
        at = end as usize;
    }
    leaf.every = every;
    leaf.opens = opens.held;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lattice::{significant_lex, whole_lex};

    /// The significant parts the lexer gives of `bytes`, as a scan keeps them.
    fn parts(bytes: &[u8]) -> Vec<Significant> {
        crate::parallel_lex::lex_significant_parts_owned(bytes).take()
    }

    /// Inputs that hold every whitespace the lexer cuts apart and every way a
    /// bracket pairs or does not.
    fn inputs() -> Vec<Vec<u8>> {
        let mut inputs: Vec<Vec<u8>> = [
            &b""[..],
            b" ",
            b"\n\n",
            b"word",
            b"  leading and trailing  ",
            b"tabs\tand\r\nlines\x0cform\x0bfeed",
            "no\u{a0}break \u{a0} spaces\u{3000}and\u{2028}lines\u{85}next".as_bytes(),
            b"f(g(x)) [a, {b: c}] (unclosed [ mismatched ) close ] }",
            b") close first ( open last",
            b"\"quoted ( text\" and 'c' and 1.5e3 10.0.0.1 https://example.org/a?b=c 2026-11-19 12:30:45",
            "na\u{ef}ve caf\u{e9} \u{4e16}\u{754c} \u{3b8}".as_bytes(),
            b"\xff\x80 bytes no character is made of \xc3",
        ]
        .iter()
        .map(|input| input.to_vec())
        .collect();
        // Long enough for the parallel lexer, with brackets across its chunks.
        let line = "let total = f(count, [1, 2]) + {a: b}; // done \u{a0}\t\"s ( s\"\n";
        inputs.push(line.repeat(20_000).into_bytes());
        let mut nested = "(".repeat(5_000).into_bytes();
        nested.extend(b" middle ]".iter());
        nested.extend(")".repeat(4_000).into_bytes());
        inputs.push(nested.repeat(40));
        // Chunks of whitespace alone, and brackets that close across them in
        // every order: closes first, opens last, mismatches between.
        let mut spaced = Vec::new();
        for round in 0..3_000 {
            spaced.extend(b"\n\n\n   \t\n".repeat(40));
            let brackets: &[u8] = match round % 3 {
                0 => b"] ) } x (\n",
                1 => b"[ ( {\n",
                _ => b") ] y {\n",
            };
            spaced.extend(brackets);
        }
        spaced.extend("\u{3000}\n".repeat(100_000).into_bytes());
        inputs.push(spaced);
        inputs
    }

    /// The significant tokens of `parts` cut again into parts of `step` tokens
    /// each, with an empty part after each: parts the leaves read whatever the
    /// cores, with every bracket a part leaves to the pairing across the parts
    /// at a step of one.
    fn recut(parts: &[Significant], step: usize) -> Vec<Significant> {
        let kinds: Vec<u32> = parts.iter().flat_map(|part| part.kinds.iter().copied()).collect();
        let spans: Vec<(u32, u32)> = parts.iter().flat_map(|part| part.spans.iter().copied()).collect();
        let mut cut = vec![Significant::with_base(0, 0)];
        for (kinds, spans) in kinds.chunks(step).zip(spans.chunks(step)) {
            let mut part = Significant::with_base(0, kinds.len());
            part.kinds.extend_from_slice(kinds);
            part.spans.extend_from_slice(spans);
            cut.push(part);
            cut.push(Significant::with_base(0, 0));
        }
        cut
    }

    /// Each way of parting the significant tokens of `bytes` the tests read:
    /// the lexer's own parts, then the tokens cut again at steps from one
    /// token to a seventh of them.
    fn partings(bytes: &[u8]) -> Vec<Vec<Significant>> {
        let lexed = parts(bytes);
        let count: usize = lexed.iter().map(|part| part.kinds.len()).sum();
        let mut steps = vec![3, 64, count / 7 + 1];
        if count < 20_000 {
            steps.push(1);
        }
        let mut partings: Vec<Vec<Significant>> = steps.into_iter().map(|step| recut(&lexed, step)).collect();
        partings.push(lexed);
        partings
    }

    #[test]
    fn every_token_made_from_the_parts_is_the_lex_of_the_bytes() {
        for bytes in inputs() {
            let lexed = whole_lex(&bytes);
            for parted in partings(&bytes) {
                let made = tokens_of_parts(&parted, &bytes);
                assert_eq!(made, lexed, "{} bytes in {} parts", bytes.len(), parted.len());
                assert_eq!(made.capacity(), made.len(), "a vector of their count exactly");
                assert_eq!(tokens_of_parts_serial(&parted, &bytes), lexed, "{} bytes in one walk", bytes.len());
            }
        }
    }

    #[test]
    fn the_significant_tokens_made_from_the_parts_are_those_of_the_lex() {
        for bytes in inputs() {
            let lexed = significant_lex(&bytes);
            for parted in partings(&bytes) {
                let made = significant_of_parts(&parted, &bytes);
                assert_eq!(made, lexed, "{} bytes in {} parts", bytes.len(), parted.len());
                assert_eq!(made.capacity(), made.len(), "a vector of their count exactly");
                assert_eq!(significant_of_parts_serial(&parted, &bytes), lexed, "{} bytes in one walk", bytes.len());
            }
        }
    }

    /// Over the corpus `TREX_CORPUS` names, where it is set: each file's tokens
    /// and significant tokens made from its parts are those of its lex.
    #[test]
    fn the_forms_made_from_the_parts_of_the_corpus_are_its_lex() {
        let corpus = match std::env::var("TREX_CORPUS") {
            Ok(corpus) => corpus,
            // A run with no corpus named reads none.
            Err(std::env::VarError::NotPresent) => return,
            Err(why) => panic!("TREX_CORPUS: {why}"),
        };
        let mut read = 0;
        let mut folders = vec![std::path::PathBuf::from(corpus)];
        while let Some(folder) = folders.pop() {
            let entries = match std::fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(why) => panic!("{}: {why}", folder.display()),
            };
            for entry in entries {
                let path = match entry {
                    Ok(entry) => entry.path(),
                    Err(why) => panic!("{}: {why}", folder.display()),
                };
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let bytes = match std::fs::read(&path) {
                    Ok(bytes) => bytes,
                    Err(why) => panic!("{}: {why}", path.display()),
                };
                if bytes.len() > 64 << 20 {
                    continue;
                }
                let kept = parts(&bytes);
                assert_eq!(tokens_of_parts(&kept, &bytes), whole_lex(&bytes), "{}", path.display());
                assert_eq!(significant_of_parts(&kept, &bytes), significant_lex(&bytes), "{}", path.display());
                read += 1;
            }
        }
        assert!(read > 0, "the corpus holds files");
    }
}
