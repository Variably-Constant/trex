//! The token reading of the lattice: which token kinds and token texts the lines of
//! a run of chunks contain, read as `trex grep -t` reads them, so a token search
//! of a held file can skip every run of chunks that cannot contain a match.
//!
//! grep -t lexes each line alone, and the inside of each quoted string of a line
//! again as an input of its own, and a match is a match in one of those lexes. A
//! chunk's reading here is of the lines that start in it, each read that way
//! whole however far past the chunk it runs. So it reads lines, not bytes: it is
//! a [`Monoid`] and not a [`crate::lattice::Cut`], since two runs of lines placed
//! end to end read as the join of their readings, while a line cut in two lexes
//! as two other lines. The join is a union, so a run of chunks reads as what any
//! line starting in it may contain, and the question put to a reading is whether
//! a token may be there.
//!
//! A token pattern's [`RequiredTokens`] are the tokens a line must contain for a
//! match there: a literal atom matches one token whose whole text equals it under
//! its orbit, and a kind atom one token of that kind, so either requires such a
//! token in the line or in a quoted string's inside.

use crate::ast::{Atom, Pattern};
use crate::lattice::{CHUNK, Monoid, Pyramid};
use crate::orbit::{CaseFold, OrbitGroup};
use crate::token::{Token, TokenKind};

/// How many bits the text filter of a reading has, a power of two. A 2 KB chunk
/// holds about 220 distinct folded texts in prose, 146 in code and 107 in logs,
/// and at this size, with [`TEXT_PROBES`] bits a text, a text a chunk does not
/// hold keeps 1.2%, 0.3% and 0.1% of the chunks, measured over each kind.
pub const TEXT_BITS: usize = 2048;
/// How many bits of the text filter each text sets: near the best count for a
/// chunk of prose, the fullest, at `TEXT_BITS / 220 * ln 2`, about 6.4.
pub const TEXT_PROBES: u32 = 6;
const TEXT_WORDS: usize = TEXT_BITS / 64;

/// Which token kinds and texts a run of lines contains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenPresence {
    /// A bit for each kind, by [`TokenKind::code`]; the codes past 62 share the
    /// last bit.
    pub kinds: u64,
    /// A Bloom filter of the tokens' texts, each under simple case folding, as
    /// the case orbit folds it, so an exact literal and one under the case orbit
    /// test the same bits.
    pub texts: [u64; TEXT_WORDS],
}

impl Monoid for TokenPresence {
    fn identity() -> Self {
        TokenPresence { kinds: 0, texts: [0; TEXT_WORDS] }
    }

    fn join(&self, later: &Self) -> Self {
        TokenPresence { kinds: self.kinds | later.kinds, texts: std::array::from_fn(|word| self.texts[word] | later.texts[word]) }
    }
}

impl crate::lattice::Commutative for TokenPresence {}

impl TokenPresence {
    /// The bit of `kind` in [`TokenPresence::kinds`].
    #[must_use]
    pub fn kind_bit(kind: TokenKind) -> u64 {
        1 << kind.code().min(63)
    }

    /// Whether a token whose text has the [`text_hash`] `folded` may be here.
    #[must_use]
    pub fn may_have_text(&self, folded: u64) -> bool {
        probes(folded, TEXT_BITS, TEXT_PROBES).all(|bit| (self.texts[bit >> 6] >> (bit & 63)) & 1 == 1)
    }

    /// The reading of `line` lexed as grep -t lexes a line: its tokens, and those
    /// of each quoted string's inside, lexed again on its own.
    #[must_use]
    pub fn of_line(line: &[u8]) -> Self {
        let mut read = Self::identity();
        read.add_lexed(line);
        read
    }

    fn add_lexed(&mut self, text: &[u8]) {
        crate::lexer::lex_nested(text, 0, &mut |lexed, _base, token| self.add_token(lexed, token));
    }

    /// Read `token`, a token of `text`, into this reading: its kind and its text.
    fn add_token(&mut self, text: &[u8], token: &Token) {
        self.kinds |= Self::kind_bit(token.kind);
        for bit in probes(text_hash(&text[token.start()..token.end()]), TEXT_BITS, TEXT_PROBES) {
            self.texts[bit >> 6] |= 1 << (bit & 63);
        }
    }
}

/// The hash a token's text is kept under: the text under Unicode simple case
/// folding, as the case orbit folds it, which for ASCII text is its lowercase.
/// No string is made for either.
#[must_use]
pub fn text_hash(text: &[u8]) -> u64 {
    if text.is_ascii() {
        mixed(text.iter().map(u8::to_ascii_lowercase))
    } else {
        folded_hash(text)
    }
}

/// [`text_hash`] of a text holding a byte past ASCII, a function of its own
/// so the ASCII path, which most tokens take, stays a few instructions where
/// a reading calls it for every token.
#[inline(never)]
fn folded_hash(text: &[u8]) -> u64 {
    mixed(crate::casefold::simple_bytes(text))
}

/// FNV-1a over `bytes`, then a finalizer, so both halves of the hash, which the
/// probes take apart, depend on every byte of a short text.
fn mixed(bytes: impl Iterator<Item = u8>) -> u64 {
    let mut hash = bytes.fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3));
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    hash ^ (hash >> 33)
}

/// The bits a text of the hash `folded` sets in a filter of `bits` bits, a power
/// of two, `count` of them by double hashing; an odd step keeps them distinct.
pub fn probes(folded: u64, bits: usize, count: u32) -> impl Iterator<Item = usize> {
    let mask = bits as u64 - 1;
    let step = (folded >> 32) | 1;
    (0..u64::from(count)).map(move |k| (folded.wrapping_add(k.wrapping_mul(step)) & mask) as usize)
}

/// The reading of the lines of `bytes` that start in chunk `k`, each read whole.
/// A line starts at the input's start or after a line feed, so a chunk with no
/// line feed in it or just before it starts none; lines end at a line feed, so a
/// search whose NULs end lines too does not use this.
#[must_use]
pub fn reading_of_chunk(bytes: &[u8], k: usize) -> TokenPresence {
    let from = k * CHUNK;
    let to = (from + CHUNK).min(bytes.len());
    let mut at = if from == 0 {
        0
    } else {
        match crate::byte_simd::find(&bytes[from - 1..to], b"\n") {
            Some(feed) => from + feed,
            None => return TokenPresence::identity(),
        }
    };
    let mut read = TokenPresence::identity();
    while at < to {
        let end = match crate::byte_simd::find(&bytes[at..], b"\n") {
            Some(feed) => at + feed,
            None => bytes.len(),
        };
        read.add_lexed(&bytes[at..end]);
        at = end + 1;
    }
    read
}

/// About how many nanoseconds a byte of text takes to read, its lines lexed, and how
/// many its tokens take where they are there already, a byte of the text and a token
/// of any kind, which only say how the work is shared.
const LEXED_BYTE_NS: usize = 5;
const READ_BYTE_NS: usize = 2;
const READ_TOKEN_NS: usize = 5;

/// The token reading of the lines of `bytes`, its chunks read across the cores: a
/// reading for each chunk, of the lines that start in it, the last chunk the bytes
/// past the last whole one where there are any, so every line has a reading.
#[must_use]
pub fn lines_reading(bytes: &[u8]) -> Pyramid<TokenPresence> {
    Pyramid::over(crate::filled::made_taking(bytes.len().div_ceil(CHUNK), CHUNK * LEXED_BYTE_NS, |k| reading_of_chunk(bytes, k)))
}

/// The token reading of `bytes` as `trex scan` reads them: one lex of the whole
/// input, across the cores, each significant token read into the chunk it starts
/// in. A scan matches the input's own tokens, so a quoted string is one token
/// here and its inside is not lexed again as grep -t lexes a line's, and a token
/// is read into its first chunk however far past it the token runs. Whitespace
/// is left out, since no pattern needs a token of it.
#[must_use]
pub fn scan_reading(bytes: &[u8]) -> Pyramid<TokenPresence> {
    let mut first = vec![TokenPresence::identity(); bytes.len().div_ceil(CHUNK)];
    crate::parallel_lex::lex_parallel_held(bytes, |tokens| {
        let plan = crate::filled::plan_taking(first.len(), CHUNK * READ_BYTE_NS);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut first, 1, |base, readings| {
            let from = tokens.partition_point(|token| token.start() < base * CHUNK);
            for token in &tokens[from..] {
                match readings.get_mut(token.start() / CHUNK - base) {
                    Some(reading) if token.is_significant() => reading.add_token(bytes, token),
                    Some(_whitespace) => {}
                    None => break,
                }
            }
        });
    });
    Pyramid::over(first)
}

/// [`scan_reading`] read out of `parts`, the significant tokens of a whole
/// default lex of `bytes`, the parts across the cores: the same reading, with
/// nothing lexed.
#[doc(hidden)]
#[must_use]
pub fn scan_reading_of_parts(bytes: &[u8], parts: &[crate::lexer::Significant]) -> Pyramid<TokenPresence> {
    let each = crate::filled::made_taking(parts.len(), bytes.len() / parts.len().max(1) * READ_BYTE_NS, |k| {
        let part = &parts[k];
        let (Some(&(from, _)), Some(&(last, _))) = (part.spans.first(), part.spans.last()) else {
            return (0, Vec::new());
        };
        let first = from as usize / CHUNK;
        let mut readings = vec![TokenPresence::identity(); last as usize / CHUNK - first + 1];
        for (&code, &(start, end)) in part.kinds.iter().zip(&part.spans) {
            let (start, end) = (start as usize, end as usize);
            let reading = &mut readings[start / CHUNK - first];
            reading.kinds |= 1 << code.min(63);
            for bit in probes(text_hash(&bytes[start..end]), TEXT_BITS, TEXT_PROBES) {
                reading.texts[bit >> 6] |= 1 << (bit & 63);
            }
        }
        (first, readings)
    });
    let mut first = vec![TokenPresence::identity(); bytes.len().div_ceil(CHUNK)];
    for (at, readings) in each {
        for (k, reading) in readings.iter().enumerate() {
            first[at + k] = first[at + k].join(reading);
        }
    }
    Pyramid::over(first)
}

/// How many tokens one core reads at a time into [`scan_reading_of_tokens`].
const TOKENS_A_PIECE: usize = 1 << 16;

/// [`scan_reading`] read out of `tokens`, every token of a whole default lex of
/// `bytes`, in pieces across the cores: the same reading, with nothing lexed.
#[must_use]
pub(crate) fn scan_reading_of_tokens(bytes: &[u8], tokens: &[Token]) -> Pyramid<TokenPresence> {
    let each = crate::filled::made_taking(tokens.len().div_ceil(TOKENS_A_PIECE), TOKENS_A_PIECE * READ_TOKEN_NS, |k| {
        let at = k * TOKENS_A_PIECE;
        let piece = &tokens[at..(at + TOKENS_A_PIECE).min(tokens.len())];
        let first = piece[0].start() / CHUNK;
        let mut readings = vec![TokenPresence::identity(); piece[piece.len() - 1].start() / CHUNK - first + 1];
        for token in piece.iter().filter(|token| token.is_significant()) {
            readings[token.start() / CHUNK - first].add_token(bytes, token);
        }
        (first, readings)
    });
    let mut first = vec![TokenPresence::identity(); bytes.len().div_ceil(CHUNK)];
    for (at, readings) in each {
        for (k, reading) in readings.iter().enumerate() {
            first[at + k] = first[at + k].join(reading);
        }
    }
    Pyramid::over(first)
}

/// The readings of the chunks the tokens of `bytes[from..to]` start in, where the
/// part runs from one boundary of [`crate::parallel_lex::safe_boundaries`] to the
/// next and so lexes as the whole input's lex does there: the first chunk's index
/// and a reading for each chunk from it on, through the chunk holding `to - 1`. A
/// chunk holding a boundary has a reading from each part, and the two join.
#[must_use]
pub fn scan_readings_of_part(bytes: &[u8], from: usize, to: usize) -> (usize, Vec<TokenPresence>) {
    let first = from / CHUNK;
    if to <= from {
        return (first, Vec::new());
    }
    let part = &bytes[from..to];
    let mut readings = vec![TokenPresence::identity(); (to - 1) / CHUNK - first + 1];
    for token in crate::lexer::lex(part).iter().filter(|token| token.is_significant()) {
        readings[(from + token.start()) / CHUNK - first].add_token(part, token);
    }
    (first, readings)
}

/// One token a match requires: a token of a kind, by its bit in
/// [`TokenPresence::kinds`], or a token whose text has a [`text_hash`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Required {
    /// A token of the kind with this bit.
    Kind(u64),
    /// A token whose text folds to this hash.
    Text(u64),
}

impl Required {
    /// Whether a token this requires may be among those `read` read.
    #[must_use]
    pub fn may_be_in(self, read: &TokenPresence) -> bool {
        match self {
            Required::Kind(bit) => read.kinds & bit != 0,
            Required::Text(folded) => read.may_have_text(folded),
        }
    }
}

/// The most clauses an alternation's requirements are kept at. Past it some
/// clauses of the cross product are left out, which requires less of a line and
/// so skips no line that contains a match.
const MOST_CLAUSES: usize = 16;

/// The tokens a line must contain for a token pattern to match there: every
/// clause, and in a clause any one of its tokens.
///
/// The requirements err one way only: a token required here is in every line
/// that contains a match, so requiring too few costs a skip and requiring one too
/// many loses a match. So a case that is not certain requires nothing: a guard
/// tests bytes that can be inside a token, a negated guard or assertion passes on
/// absence, a part that may match zero times or a counted repetition requires
/// nothing, and a literal under an orbit other than the case orbit, or under
/// its full or lowercase width, compares by a symmetry the text filter does not
/// fold by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequiredTokens {
    clauses: Vec<Vec<Required>>,
}

impl RequiredTokens {
    /// The tokens `pattern` requires.
    #[must_use]
    pub fn of(pattern: &Pattern) -> RequiredTokens {
        RequiredTokens { clauses: clauses_of(pattern, &required_of) }
    }

    /// Whether the pattern requires nothing a reading can rule out, so no chunk
    /// can be skipped.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.clauses.is_empty()
    }

    /// The clauses, each one satisfied by any one of its tokens.
    #[must_use]
    pub fn clauses(&self) -> &[Vec<Required>] {
        &self.clauses
    }

    /// Whether lines that read as `read` may contain a match: every clause has a
    /// token that may be there. A join of readings only adds bits, so in a run of
    /// chunks that cannot contain a match no chunk can, which
    /// [`Pyramid::chunks_where`] relies on.
    #[must_use]
    pub fn may_match(&self, read: &TokenPresence) -> bool {
        self.clauses.iter().all(|clause| clause.iter().any(|required| required.may_be_in(read)))
    }
}

/// What `pattern` requires of a line, each atom's requirement given by `of`:
/// every clause, and in a clause any one of what it lists.
fn clauses_of<'p, R: Copy + PartialEq>(pattern: &'p Pattern, of: &dyn Fn(&'p Atom) -> Option<R>) -> Vec<Vec<R>> {
    match pattern {
        Pattern::Atom(atom) => match of(atom) {
            Some(required) => vec![vec![required]],
            None => Vec::new(),
        },
        Pattern::Assert(inner, false, look) => {
            if look.satisfied_by_absence() {
                Vec::new()
            } else {
                clauses_of(inner, of)
            }
        }
        Pattern::Plus(inner, _) | Pattern::Bind(_, _, inner) | Pattern::Balanced(_, inner) | Pattern::Field(_, inner) | Pattern::Atomic(inner) => {
            clauses_of(inner, of)
        }
        Pattern::Concat(parts) => parts.iter().flat_map(|part| clauses_of(part, of)).collect(),
        Pattern::Alt(branches, _) => either_of(branches, of),
        Pattern::Guard(..)
        | Pattern::Assert(_, true, _)
        | Pattern::Within(..)
        | Pattern::Star(..)
        | Pattern::Opt(..)
        | Pattern::Repeat(..)
        | Pattern::Empty
        | Pattern::Anchor(_)
        | Pattern::Raw(_)
        | Pattern::ByteSpan(_) => Vec::new(),
    }
}

/// What an alternation requires. A match of it is a match of one branch, so
/// where each branch's requirements are clauses, every clause made of one clause
/// from each branch is required, up to [`MOST_CLAUSES`] of them. A branch that
/// requires nothing leaves the alternation requiring nothing.
fn either_of<'p, R: Copy + PartialEq>(branches: &'p [Pattern], of: &dyn Fn(&'p Atom) -> Option<R>) -> Vec<Vec<R>> {
    if branches.is_empty() {
        return Vec::new();
    }
    let mut joined: Vec<Vec<R>> = vec![Vec::new()];
    for branch in branches {
        let theirs = clauses_of(branch, of);
        if theirs.is_empty() {
            return Vec::new();
        }
        let mut next = Vec::new();
        'pairs: for mine in &joined {
            for clause in &theirs {
                if next.len() == MOST_CLAUSES {
                    break 'pairs;
                }
                let mut both = mine.clone();
                for &required in clause {
                    if !both.contains(&required) {
                        both.push(required);
                    }
                }
                next.push(both);
            }
        }
        joined = next;
    }
    joined
}

/// What the one token an atom matches must be: of the atom's kind, or with its
/// text, where the atom is a literal compared as bytes, or under the case orbit
/// at its simple or its ASCII width. Each of those reads two texts as one only
/// where simple case folding does, which is the folding [`text_hash`] keeps a
/// text under. Full folding and lowercase read some texts as one that simple
/// folding keeps apart, so a literal under either requires nothing.
fn required_of(atom: &Atom) -> Option<Required> {
    match atom {
        Atom::Kind(kind) => Some(Required::Kind(TokenPresence::kind_bit(*kind))),
        Atom::Literal(text, OrbitGroup::Identity | OrbitGroup::Case(CaseFold::Ascii | CaseFold::Simple)) if !text.is_empty() => {
            Some(Required::Text(text_hash(text.as_bytes())))
        }
        _nothing_a_reading_can_rule_out => None,
    }
}

/// The texts a line holds the bytes of where a token pattern matches there,
/// for a trigram sketch to place: every clause, and in a clause any one of its
/// texts. A literal gives its text where the text is three bytes or more and
/// every token the literal matches spells the text's bytes up to ASCII case, as
/// a sketch folds them: a literal compared as bytes, or under the case orbit at
/// its ASCII width, or at its simple width where the text is ASCII with no k
/// and no s, letters simple folding also matches to the Kelvin sign and the
/// long s. Any other atom gives nothing, so the clauses err as
/// [`RequiredTokens`]'s do: a line with a match holds a text of every clause.
#[doc(hidden)]
#[must_use]
pub fn placed_texts(pattern: &Pattern) -> Vec<Vec<&str>> {
    clauses_of(pattern, &placed_text_of)
}

/// The text a sketch places for the token `atom` matches, or for the tokens of a
/// text of several, as [`placed_texts`] reads it.
fn placed_text_of(atom: &Atom) -> Option<&str> {
    let (Atom::Literal(text, group) | Atom::Text(text, group)) = atom else { return None };
    let placed = match group {
        OrbitGroup::Identity | OrbitGroup::Case(CaseFold::Ascii) => true,
        OrbitGroup::Case(CaseFold::Simple) => {
            text.is_ascii() && !text.bytes().any(|b| matches!(b.to_ascii_lowercase(), b'k' | b's'))
        }
        _of_other_letters => false,
    };
    (placed && text.len() >= 3).then_some(text.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines of every kind of token grep -t meets: words, numbers, mail and web
    /// addresses, brackets, punctuation, quoted strings with tokens inside, a
    /// quote its line does not close, and text that is not ASCII.
    fn lines(count: usize, seed: u64) -> Vec<Vec<u8>> {
        let words: [&[u8]; 16] = [
            b"write",
            b"Main",
            b"amy@x.com",
            b"http://a.b/c",
            b"500",
            b"3.25",
            b"(",
            b")",
            b"{",
            b";",
            b"\"hi amy@y.org 42\"",
            b"\"",
            "caf\u{e9}".as_bytes(),
            b"STRUCT",
            b"x",
            b"==",
        ];
        let mut state = seed;
        (0..count)
            .map(|_line| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let length = (state >> 60) as usize;
                let mut line = Vec::new();
                for _word in 0..length {
                    state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    line.extend_from_slice(words[(state >> 59) as usize % words.len()]);
                    line.push(b' ');
                }
                line
            })
            .collect()
    }

    /// Whether grep -t finds a match of `pattern` in `line`: in the line's lex, or
    /// in the lex of a quoted string's inside.
    fn grep_finds(pattern: &Pattern, line: &[u8]) -> bool {
        !crate::scan(pattern, line).is_empty()
            || crate::lexer::lex(line).iter().any(|token| {
                token.kind == TokenKind::Quoted && token.end() - token.start() > 2 && grep_finds(pattern, &line[token.start() + 1..token.end() - 1])
            })
    }

    fn pattern(source: &str) -> Pattern {
        match crate::parser::parse(source) {
            Ok(pattern) => pattern,
            Err(why) => panic!("{source}: {}", why.msg),
        }
    }

    /// The slots of `bytes` a line runs across with two others or more, from
    /// each slot's line feeds, as a resident finds them when it sketches a file.
    fn lines_across(bytes: &[u8]) -> Vec<u64> {
        let feeds: Vec<u32> = bytes.chunks(crate::byte_search::PlaceMap::SLOT_BYTES).map(|slot| slot.iter().filter(|&&byte| byte == b'\n').count() as u32).collect();
        crate::byte_search::GramSketch::lines_across(&feeds)
    }

    #[test]
    fn joining_readings_in_any_grouping_gives_the_same_reading() {
        let lines = lines(60, 3);
        let (x, y, z) = (TokenPresence::of_line(&lines[1]), TokenPresence::of_line(&lines[2]), TokenPresence::of_line(&lines[3]));
        assert_eq!(TokenPresence::identity().join(&x), x);
        assert_eq!(x.join(&TokenPresence::identity()), x);
        assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)));
    }

    /// Every token a line lexes to, and every token inside a quoted string of it,
    /// is in the line's reading: the reading drops none, and it is those tokens'
    /// kinds and texts and no more.
    #[test]
    fn a_line_reading_includes_every_token_in_the_line() {
        fn each_token(text: &[u8], seen: &mut Vec<(TokenKind, Vec<u8>)>) {
            for token in crate::lexer::lex(text) {
                let (start, end) = (token.start(), token.end());
                seen.push((token.kind, text[start..end].to_vec()));
                if token.kind == TokenKind::Quoted && end - start > 2 {
                    each_token(&text[start + 1..end - 1], seen);
                }
            }
        }
        for line in lines(400, 11) {
            let read = TokenPresence::of_line(&line);
            let mut seen = Vec::new();
            each_token(&line, &mut seen);
            let mut only = TokenPresence::identity();
            for (kind, text) in seen {
                assert!(read.kinds & TokenPresence::kind_bit(kind) != 0, "{kind:?} in {:?}", String::from_utf8_lossy(&line));
                assert!(read.may_have_text(text_hash(&text)), "{:?} in {:?}", String::from_utf8_lossy(&text), String::from_utf8_lossy(&line));
                only.kinds |= TokenPresence::kind_bit(kind);
                for bit in probes(text_hash(&text), TEXT_BITS, TEXT_PROBES) {
                    only.texts[bit >> 6] |= 1 << (bit & 63);
                }
            }
            assert_eq!(read, only, "the reading of {:?}", String::from_utf8_lossy(&line));
        }
        // A string inside a string is read too.
        let deep = TokenPresence::of_line(b"x = \"outer 'inner deepest 42' end\"");
        for text in ["x", "outer", "inner", "deepest", "42", "end"] {
            assert!(deep.may_have_text(text_hash(text.as_bytes())), "{text} is read");
        }
        assert!(!deep.may_have_text(text_hash(b"absent")), "a text the line does not hold is not read");
    }

    /// A text in upper case, lower case or mixed case hashes the same, the way the
    /// case orbit compares texts, ASCII or not.
    #[test]
    fn upper_and_lower_case_text_hash_the_same() {
        assert_eq!(text_hash(b"WRITE"), text_hash(b"write"));
        assert_eq!(text_hash(b"Write"), text_hash(b"wRiTe"));
        assert_eq!(text_hash("CAF\u{c9}".as_bytes()), text_hash("caf\u{e9}".as_bytes()));
        assert_ne!(text_hash(b"write"), text_hash(b"writ"));
    }

    /// A token's text is kept under simple case folding: two texts hash alike
    /// exactly where the Unicode Consortium's CaseFolding.txt folds them to
    /// one text by its C and S lines, over the pairs of python_texts.tsv,
    /// which `python tools/case_folding_oracle.py` writes. A literal requires
    /// its text where its comparison reads two texts as one only if simple
    /// folding does, and nothing under a width or a rung that reads more as
    /// one.
    #[test]
    fn a_text_is_kept_under_simple_case_folding() {
        let file = crate::oracle::case_foldings();
        let pairs = crate::oracle::python_text_pairs();
        assert_eq!(pairs.len(), 80);
        for pair in &pairs {
            let alike = file.simply(&pair.a) == file.simply(&pair.b);
            assert_eq!(text_hash(pair.a.as_bytes()) == text_hash(pair.b.as_bytes()), alike, "{:?} and {:?}", pair.a, pair.b);
            assert!(alike || !(pair.equal || pair.ascii), "{:?} and {:?}: equal as written or by ASCII folding, so by simple folding", pair.a, pair.b);
        }
        let sharp = "stra\u{df}e";
        let required = |group: OrbitGroup| required_of(&Atom::Literal(sharp.to_string(), group));
        let kept = Some(Required::Text(text_hash(sharp.as_bytes())));
        for group in [OrbitGroup::Identity, OrbitGroup::Case(CaseFold::Ascii), OrbitGroup::Case(CaseFold::Simple)] {
            assert_eq!(required(group), kept, "{}", group.label());
        }
        for group in [OrbitGroup::Case(CaseFold::Full), OrbitGroup::Case(CaseFold::Lower), OrbitGroup::Fold] {
            assert_eq!(required(group), None, "{}", group.label());
        }
        // A line with `is` written with a long s holds the token a literal
        // under the case orbit names, by the line `017F; C; 0073`.
        let line = TokenPresence::of_line("see i\u{17F} here".as_bytes());
        assert!(RequiredTokens::of(&pattern("(?orbit:case \"IS\")")).may_match(&line));
        assert!(RequiredTokens::of(&pattern("(?orbit:case/ascii \"SEE\")")).may_match(&line));
        assert!(!RequiredTokens::of(&pattern("(?orbit:case \"it\")")).may_match(&line));
        assert!(RequiredTokens::of(&pattern("(?orbit:case/full \"it\")")).is_empty());
        assert!(RequiredTokens::of(&pattern("(?orbit:case/lower \"it\")")).is_empty());
    }

    /// Each chunk's reading is the join of the readings of the lines that start in
    /// it, however far a line runs, the bytes past the last whole chunk included.
    #[test]
    fn each_chunk_covers_the_lines_that_start_in_it() {
        let mut bytes = Vec::new();
        for line in lines(3_000, 5) {
            bytes.extend_from_slice(&line);
            bytes.push(b'\n');
        }
        let long = vec![b'z'; 3 * CHUNK + 11];
        bytes.extend_from_slice(&long);
        bytes.extend_from_slice(b"\nlast write\n\nend");
        let read = lines_reading(&bytes);
        let mut own = vec![TokenPresence::identity(); bytes.len().div_ceil(CHUNK)];
        let mut at = 0;
        while at < bytes.len() {
            let end = bytes[at..].iter().position(|&byte| byte == b'\n').map_or(bytes.len(), |feed| at + feed);
            own[at / CHUNK] = own[at / CHUNK].join(&TokenPresence::of_line(&bytes[at..end]));
            at = end + 1;
        }
        assert_eq!(read.chunks(), own.len());
        for (k, reading) in own.iter().enumerate() {
            assert_eq!(read.chunk(k), Some(reading), "chunk {k}");
        }
    }

    /// A scan's token reading reads every significant token of the whole input's
    /// lex into the chunk it starts in, a quoted string as one token.
    #[test]
    fn a_scan_reading_reads_each_token_into_the_chunk_it_starts_in() {
        let mut input = Vec::new();
        for line in lines(3_000, 11) {
            input.extend_from_slice(&line);
            input.push(b'\n');
        }
        let scanned = scan_reading(&input);
        assert_eq!(scanned.chunks(), input.len().div_ceil(CHUNK));
        for token in crate::lexer::lex(&input).into_iter().filter(Token::is_significant) {
            let read = scanned.chunk(token.start() / CHUNK).expect("a chunk for every token's start");
            assert!(read.kinds & TokenPresence::kind_bit(token.kind) != 0, "{token:?}");
            assert!(read.may_have_text(text_hash(&input[token.start()..token.end()])), "{token:?}");
        }
    }

    /// The token reading read out of a kept lex, its significant parts or every
    /// token of it, is the reading a lex of the whole input gives, chunk for
    /// chunk, over prose lines and over input past the parallel lexer's threshold.
    #[test]
    fn the_scan_reading_of_a_kept_lex_is_the_reading_of_a_lex() {
        for count in [300, 8_000] {
            let mut input = Vec::new();
            for line in lines(count, 17) {
                input.extend_from_slice(&line);
                input.push(b'\n');
            }
            let whole = scan_reading(&input);
            let of_parts = crate::parallel_lex::lex_significant_parts_held(&input, |parts| scan_reading_of_parts(&input, parts));
            let of_tokens = scan_reading_of_tokens(&input, &crate::lexer::lex(&input));
            for (made, how) in [(&of_parts, "its parts"), (&of_tokens, "its tokens")] {
                assert_eq!(made.chunks(), whole.chunks(), "{how}");
                for k in 0..whole.chunks() {
                    assert_eq!(made.chunk(k), whole.chunk(k), "chunk {k} of {count} lines, read out of {how}");
                }
            }
        }
    }

    /// A scan's token reading read a part at a time between the lexer's safe
    /// boundaries is the reading one lex of the whole input gives.
    #[test]
    fn a_scan_reading_read_in_parts_is_the_reading_read_whole() {
        let mut input = Vec::new();
        for line in lines(6_000, 5) {
            input.extend_from_slice(&line);
            input.push(b'\n');
        }
        let whole = scan_reading(&input);
        for parts in [1, 2, 7, 40] {
            let bounds = crate::parallel_lex::safe_boundaries(&input, parts);
            let mut readings = vec![TokenPresence::identity(); input.len().div_ceil(CHUNK)];
            for pair in bounds.windows(2) {
                let (first, theirs) = scan_readings_of_part(&input, pair[0], pair[1]);
                for (k, reading) in theirs.iter().enumerate() {
                    readings[first + k] = readings[first + k].join(reading);
                }
            }
            for (k, reading) in readings.iter().enumerate() {
                assert_eq!(Some(reading), whole.chunk(k), "chunk {k} of {parts} parts");
            }
        }
    }

    /// The tokens a pattern requires, clause by clause.
    #[test]
    fn a_pattern_requires_the_tokens_it_names() {
        let kind = |kind| Required::Kind(TokenPresence::kind_bit(kind));
        let text = |text: &str| Required::Text(text_hash(text.as_bytes()));
        assert_eq!(RequiredTokens::of(&pattern(r"\E")).clauses(), [vec![kind(TokenKind::Email)]]);
        assert_eq!(RequiredTokens::of(&pattern("\"write\"")).clauses(), [vec![text("write")]]);
        assert_eq!(RequiredTokens::of(&pattern("(?orbit:case \"WRITE\")")).clauses(), [vec![text("write")]]);
        assert_eq!(RequiredTokens::of(&pattern("\"a\" \"b\"")).clauses(), [vec![text("a")], vec![text("b")]]);
        assert_eq!(RequiredTokens::of(&pattern("(\"a\")|(\"b\")")).clauses(), [vec![text("a"), text("b")]]);
        assert_eq!(RequiredTokens::of(&pattern("(\"a\" \"b\")|(\"c\")")).clauses(), [vec![text("a"), text("c")], vec![text("b"), text("c")]]);
        assert!(RequiredTokens::of(&pattern("\"a\"?")).is_empty());
        assert!(RequiredTokens::of(&pattern("(\"a\")|(\"b\"?)")).is_empty());
    }

    /// Every line grep -t finds a match in passes the filter, over lines of every
    /// kind of token and patterns of every form a requirement is read from.
    #[test]
    fn the_filter_never_drops_a_line_that_matches() {
        let sources = [
            r"\E",
            r"\N",
            r"\U",
            "\"write\"",
            "(?orbit:case \"WRITE\")",
            "(?orbit:case \"main\")",
            "(?orbit:case/ascii \"MAIN\")",
            "(?orbit:case/full \"main\")",
            "(?orbit:case/lower \"MAIN\")",
            "(?orbit:case \"CAF\u{c9}\")",
            "(?orbit:case/ascii \"caf\u{e9}\")",
            "\"x\" \"=\"",
            "(\"amy@x.com\")|(\"STRUCT\")",
            r"\N{>=500}",
            "\"hi\"",
            r"\Q",
        ];
        let lines = lines(2_000, 7);
        for source in sources {
            let pattern = pattern(source);
            let required = RequiredTokens::of(&pattern);
            let mut found = 0;
            for line in &lines {
                if grep_finds(&pattern, line) {
                    found += 1;
                    assert!(required.may_match(&TokenPresence::of_line(line)), "{source} in {:?}", String::from_utf8_lossy(line));
                }
            }
            assert!(found > 0, "{source} matched no line, so it tested nothing");
        }
    }

    /// Skipping chunks by what a pattern requires never skips a chunk where a
    /// matching line starts, and a rare word leaves most chunks skipped.
    #[test]
    fn skipping_chunks_never_skips_one_where_a_matching_line_starts() {
        let mut bytes = Vec::new();
        let mut starts = Vec::new();
        for (n, line) in lines(6_000, 13).into_iter().enumerate() {
            starts.push(bytes.len());
            if n % 997 == 5 {
                bytes.extend_from_slice(b"rare_marker ");
            }
            bytes.extend_from_slice(&line);
            bytes.push(b'\n');
        }
        let held = lines_reading(&bytes);
        for source in ["\"rare_marker\"", r"\E", "(?orbit:case \"RARE_MARKER\")"] {
            let pattern = pattern(source);
            let required = RequiredTokens::of(&pattern);
            let kept = held.chunks_where(|read| required.may_match(read));
            for (n, &start) in starts.iter().enumerate() {
                let end = starts.get(n + 1).map_or(bytes.len(), |next| next - 1);
                if grep_finds(&pattern, &bytes[start..end]) {
                    assert!(kept.binary_search(&(start / CHUNK)).is_ok(), "{source}: line {n} at {start}");
                }
            }
            if source.contains("rare") {
                assert!(kept.len() < held.chunks() / 4, "{source} kept {} of {} chunks", kept.len(), held.chunks());
            }
        }
    }

    /// The texts a sketch places: a literal's text where it is three bytes or
    /// more, in clauses as a match requires them; nothing for a kind, a short
    /// text, a part that may match nothing or a branch with no text; and under
    /// the case orbit at its simple width, nothing for a text with a k or an s
    /// or a letter past ASCII.
    #[test]
    fn a_sketch_places_a_literal_whose_every_spelling_is_its_bytes_up_to_ascii_case() {
        let texts = |source: &str| -> Vec<Vec<String>> {
            placed_texts(&pattern(source)).iter().map(|clause| clause.iter().map(|text| (*text).to_string()).collect()).collect()
        };
        assert_eq!(texts("\"whale\""), [["whale"]]);
        assert_eq!(texts(r#""whale" \W "Ahab""#), [["whale"], ["Ahab"]]);
        assert_eq!(texts(r#""whale" | "Ahab""#), [["whale", "Ahab"]]);
        assert!(texts("\"ab\"").is_empty(), "under three bytes");
        assert!(texts(r#""whale" | \W"#).is_empty(), "a branch with no text");
        assert!(texts("\"whale\"*").is_empty(), "a part that may match nothing");
        assert_eq!(texts("(?orbit:case \"Bildad\")"), [["Bildad"]]);
        assert!(texts("(?orbit:case \"Starbuck\")").is_empty(), "k and s, which simple folding matches to the Kelvin sign and the long s");
        assert_eq!(texts("(?orbit:case/ascii \"Starbuck\")"), [["Starbuck"]]);
        assert!(texts("(?orbit:case \"caf\u{e9}\")").is_empty(), "a letter past ASCII");
    }

    /// The sketch's places for a pattern's texts leave in every line a token
    /// search finds a match in, and a rare word leaves most slots out.
    #[test]
    fn the_sketch_leaves_in_every_line_a_literal_matches_in() {
        let mut bytes = Vec::new();
        let mut starts = Vec::new();
        for (n, line) in lines(6_000, 17).into_iter().enumerate() {
            starts.push(bytes.len());
            if n % 997 == 5 {
                bytes.extend_from_slice(b"rare_word ");
            }
            bytes.extend_from_slice(&line);
            bytes.push(b'\n');
        }
        let sketch = crate::byte_search::GramSketch::of(&bytes);
        let across = lines_across(&bytes);
        for source in ["\"rare_word\"", "(?orbit:case \"RARE_WORD\")", "\"write\"", "\"write\" | \"rare_word\"", r#""Main" \W"#] {
            let pattern = pattern(source);
            let clauses: Vec<Vec<&[u8]>> = placed_texts(&pattern).iter().map(|clause| clause.iter().map(|text| text.as_bytes()).collect()).collect();
            let places = sketch.places_within(&clauses, None, &across, 1.0).expect("the pattern has a text the sketch places");
            for (n, &start) in starts.iter().enumerate() {
                let end = starts.get(n + 1).map_or(bytes.len(), |next| next - 1);
                if grep_finds(&pattern, &bytes[start..end]) {
                    assert!(places.any_in(start, end, bytes.len()), "{source}: line {n} at {start}");
                }
            }
            if !source.contains("write") && !source.contains("Main") {
                assert!(places.share_set() < 0.25, "{source} left {} of the slots", places.share_set());
            }
        }
    }

    /// A line running across several slots, with one text at its start and
    /// another slots later, is left in by the sketch's places for a pattern's
    /// texts, alone and met with the token reading's chunks, which keep the
    /// chunk the line starts in.
    #[test]
    fn a_line_across_several_slots_is_left_in_by_the_sketch_and_the_meet() {
        let mut bytes = Vec::new();
        let mut starts = Vec::new();
        for (n, line) in lines(3_000, 29).into_iter().enumerate() {
            starts.push(bytes.len());
            if n % 1_000 == 500 {
                bytes.extend_from_slice(b"whale ");
                for k in 0..1_000 {
                    bytes.extend_from_slice(format!("w{k} ").as_bytes());
                }
                bytes.extend_from_slice(b"Ahab");
            } else {
                bytes.extend_from_slice(&line);
            }
            bytes.push(b'\n');
        }
        let sketch = crate::byte_search::GramSketch::of(&bytes);
        let across = lines_across(&bytes);
        let held = lines_reading(&bytes);
        for source in [r#""whale" .*? "Ahab""#, "\"Ahab\""] {
            let pattern = pattern(source);
            let required = RequiredTokens::of(&pattern);
            let mut kept = vec![0u32; held.chunks()];
            for k in held.chunks_where(|read| required.may_match(read)) {
                kept[k] = u32::MAX;
            }
            let by_tokens = crate::byte_search::PlaceMap::new(kept, bytes.len());
            let clauses: Vec<Vec<&[u8]>> = placed_texts(&pattern).iter().map(|clause| clause.iter().map(|text| text.as_bytes()).collect()).collect();
            for (within, said) in [(None, "alone"), (Some(&by_tokens), "met with the token reading")] {
                let places = sketch.places_within(&clauses, within, &across, 1.0).expect("the pattern has a text the sketch places");
                for (n, &start) in starts.iter().enumerate() {
                    let end = starts.get(n + 1).map_or(bytes.len(), |next| next - 1);
                    if grep_finds(&pattern, &bytes[start..end]) {
                        assert!(places.any_in(start, end, bytes.len()), "{source} {said}: line {n} at {start}");
                    }
                }
            }
        }
    }
}
