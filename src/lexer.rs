//! The typed-atom lexer: input bytes to a `Vec<Token>` with
//! bracket pairing.
//!
//! The lexer classifies each span into a [`TokenKind`] and records
//! bracket partners on the [`Token::mate`] field so the engine can
//! match a balanced group by a constant-time jump rather than a
//! match-time recursion.
//!
//! Each span is classified in one pass: whitespace runs, numbers,
//! words, quoted strings (with backslash escapes), the three bracket
//! pairs, single-character punctuation, and the richer self-delimiting
//! typed classes - IP, URL, email, timestamp, and the other
//! [`TokenKind`] variants - each recognized by a `try_*` function in
//! precedence order.

use crate::spill::{Placement, Scratch, SpillError, Store, Writer};
use crate::token::{BracketKind, Token, TokenKind};

/// The byte slice a token covers in the input.
#[must_use]
pub fn text<'a>(input: &'a [u8], t: &Token) -> &'a [u8] {
    &input[t.span()]
}

/// Tokenize `input` into a flat token stream with bracket pairing.
#[must_use]
pub fn lex(input: &[u8]) -> Vec<Token> {
    // The same estimate the parallel lexer gives each of its chunks, so this
    // path does not grow by doubling: an empty vector would reallocate about
    // twenty times for a megabyte of input, each time copying every token
    // written so far.
    lex_with_capacity(input, input.len() / TOKEN_BYTES_ESTIMATE)
}

/// The inside of `token` where it is a quoted string that holds anything: the
/// bytes between its two quote characters, which `trex grep -t` lexes again as
/// an input of their own.
#[must_use]
pub fn quoted_inside(token: &Token) -> Option<std::ops::Range<usize>> {
    (token.kind == TokenKind::Quoted && token.end() - token.start() > 2).then(|| token.start() + 1..token.end() - 1)
}

/// Hand `each` every token `trex grep -t` reads in `text`, in the order they
/// start: the tokens of `text`, and after each quoted string the tokens of its
/// inside, lexed again as an input of its own, to every depth. `each` takes
/// the text a token was lexed in, where that text starts in `text` counted
/// from `base`, and the token, whose span is in the text it was lexed in.
pub fn lex_nested(text: &[u8], base: usize, each: &mut impl FnMut(&[u8], usize, &Token)) {
    for token in lex(text) {
        each(text, base, &token);
        if let Some(inside) = quoted_inside(&token) {
            lex_nested(&text[inside.clone()], base + inside.start, each);
        }
    }
}

/// Input bytes per token, for sizing the token vector up front; the parallel
/// lexer sizes each chunk by the same divisor.
///
/// Measured across the lexer's own scaling bench: 2.28 bytes per token at
/// 16kB rising to 2.62 at 1MB, the ratio drifting only with how much of the
/// corpus is punctuation. Two reserves at most a third more than that
/// corpus fills and never grows. A divisor above the measured ratio
/// under-reserves, and the one growth that costs is not cheap: it copies
/// every token written so far, and in the lexer's profile that copy and its
/// reallocation were an eighth of the whole lex.
pub(crate) const TOKEN_BYTES_ESTIMATE: usize = 2;

/// Tokenize `input` into a token stream, pre-reserving room for `cap`
/// tokens. The parallel lexer passes a per-chunk estimate so each chunk
/// fills without the repeated reallocation an empty `Vec` would need.
#[must_use]
pub fn lex_with_capacity(input: &[u8], cap: usize) -> Vec<Token> {
    lex_with_blobs(input, &blob_runs(input), cap)
}

/// The high-entropy blob spans of `input`, in `input`-relative offsets: the
/// spectral gate's own input, exposed so a chunked caller computes it once
/// over the whole stream instead of once per chunk.
///
/// The rolling entropy window trails the cursor, so a chunk-local call reads a
/// truncated window for its first 64 bytes and can classify them differently
/// from a whole-input call. A caller that splits the input must compute this
/// here and pass the slices down through [`lex_with_blobs`].
#[must_use]
pub fn blob_runs(input: &[u8]) -> Vec<(usize, usize)> {
    crate::spectral::high_entropy_runs(
        input,
        crate::spectral::BLOB_ENTROPY_PCT,
        crate::spectral::BLOB_MIN_LEN,
    )
}

/// [`blob_runs`] computed across cores, for the parallel lexer: the same
/// table, so the chunks it hands out lex as the serial lexer would.
#[must_use]
pub fn blob_runs_parallel(input: &[u8]) -> Vec<(usize, usize)> {
    crate::spectral::high_entropy_runs_parallel(
        input,
        crate::spectral::BLOB_ENTROPY_PCT,
        crate::spectral::BLOB_MIN_LEN,
    )
}

/// [`blob_runs`] inside one whitespace-free span `a..b` of `input`: what the
/// whole-input table holds there, from the span's own flag pass.
pub(crate) fn blob_runs_in_span(input: &[u8], a: usize, b: usize) -> Vec<(usize, usize)> {
    crate::spectral::high_entropy_runs_in_span(
        input,
        a,
        b,
        crate::spectral::BLOB_ENTROPY_PCT,
        crate::spectral::BLOB_MIN_LEN,
    )
}

/// [`blob_runs`] inside `input[lo..hi]`, a stretch of lines rather than one
/// whitespace-free span: what the whole-input table holds there, each
/// whitespace-free span inside it judged on its own bytes.
pub(crate) fn blob_runs_within(input: &[u8], lo: usize, hi: usize) -> Vec<(usize, usize)> {
    crate::spectral::high_entropy_runs_within(
        input,
        lo,
        hi,
        crate::spectral::BLOB_ENTROPY_PCT,
        crate::spectral::BLOB_MIN_LEN,
    )
}

/// [`blob_runs`] inside the `stretches` of `input`, ascending and apart, each
/// beginning the input or right after a whitespace byte: what the whole-input
/// table holds there, each stretch read on to the end of the whitespace-free
/// span it ends inside, across the cores.
pub(crate) fn blob_runs_in_stretches(input: &[u8], stretches: &[(usize, usize)]) -> Vec<(usize, usize)> {
    crate::spectral::high_entropy_runs_in_stretches(
        input,
        stretches,
        crate::spectral::BLOB_ENTROPY_PCT,
        crate::spectral::BLOB_MIN_LEN,
    )
}

/// Tokenize `input` using a caller-supplied blob table, in `input`-relative
/// offsets, ascending and non-overlapping.
///
/// A sustained high-entropy run becomes one opaque token rather than a shredded
/// sequence of garbage word and number tokens. Every span in `blobs` is
/// whitespace-free, so no blob crosses a line boundary.
#[must_use]
pub fn lex_with_blobs(input: &[u8], blobs: &[(usize, usize)], cap: usize) -> Vec<Token> {
    lex_with_shapes(input, blobs, &crate::custom::ShapeSet::new(), cap)
}

/// What a chunk's lex leaves for the bracket pairing across chunks: the
/// opening brackets no close in the chunk paired, in stack order, and the
/// closing brackets that found the open stack empty, each an index into the
/// chunk's tokens. A close that found a mismatched open on the stack pairs
/// with nothing serially either, so it is not here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seams {
    /// Indices of the opens left unclosed, ascending.
    pub open: Vec<usize>,
    /// Indices of the closes met over an empty open stack, ascending.
    pub close: Vec<usize>,
}

/// Where the lexer writes what it classifies: the token vector the engines
/// read, the device path's significant kind codes and byte spans, a count, or
/// a store's writer.
///
/// The lex pairs brackets through the sink. While it runs, the opens not yet
/// closed form a chain through the sink's own mate slots, each holding the
/// open under it, so the pairing keeps no stack of its own however deep the
/// brackets nest; an open leaves the chain paired, or unpaired at the end.
pub(crate) trait TokenSink {
    /// Whether the lex pairs brackets into this sink. A sink that reads no
    /// mate pairs none and keeps no chain.
    const PAIRS: bool = true;
    /// Whether the lex keeps what its pairing leaves for the pairing across
    /// chunks: the opens left unclosed and the closes met with no open.
    const SEAMS: bool = true;
    /// Record the token `kind` over `start..end`, returning its index in this
    /// sink.
    fn emit(&mut self, kind: TokenKind, start: usize, end: usize) -> usize;
    /// Pair the bracket tokens at `open` and `close`.
    fn mate(&mut self, open: usize, close: usize);
    /// How many tokens the sink holds.
    ///
    /// Read before and after a lex to count what that lex produced, which is
    /// what keeps the counting out of the token loop: a counter incremented
    /// per token would be a branch on the hot path for every caller, to serve
    /// the one that reports statistics.
    fn held(&self) -> usize;
    /// Put the open at `open` on the chain, over `below`.
    fn link(&mut self, _open: usize, _below: Option<usize>) {
        unreachable!("a sink that pairs no bracket keeps no chain");
    }
    /// The open under `open` on the chain.
    fn below(&self, _open: usize) -> Option<usize> {
        unreachable!("a sink that pairs no bracket keeps no chain");
    }
    /// Whether the token at `index` opens a `bracket`.
    fn opens(&self, _index: usize, _bracket: BracketKind) -> bool {
        unreachable!("a sink that pairs no bracket keeps no chain");
    }
    /// Take the open at `open` off the chain unpaired.
    fn unlink(&mut self, _open: usize) {
        unreachable!("a sink that pairs no bracket keeps no chain");
    }
}

/// The bracket pairing a lex runs over the tokens it writes to a sink: the
/// top of the chain of opens not yet closed, which the sink holds.
#[derive(Default)]
struct Pairing {
    top: Option<usize>,
}

impl Pairing {
    /// The token at `index`, just written, opens a bracket.
    #[inline]
    fn open<S: TokenSink>(&mut self, toks: &mut S, index: usize) {
        if S::PAIRS {
            toks.link(index, self.top);
            self.top = Some(index);
        }
    }

    /// The token at `index`, just written, closes a `bracket`: it pairs with
    /// the nearest open only where that open is of its kind, and a close that
    /// meets a mismatched open pairs with nothing. A close met with no open is
    /// kept in `bare` for the pairing across chunks, where an earlier chunk's
    /// open may be its mate.
    #[inline]
    fn close<S: TokenSink>(&mut self, toks: &mut S, index: usize, bracket: BracketKind, bare: &mut Vec<usize>) {
        if S::PAIRS {
            match self.top {
                Some(open) if toks.opens(open, bracket) => {
                    self.top = toks.below(open);
                    toks.mate(open, index);
                }
                Some(_) => {}
                None if S::SEAMS => bare.push(index),
                None => {}
            }
        }
    }

    /// The lex is over: every open still on the chain is unclosed. Each is
    /// taken off unpaired and kept in `unclosed`, ascending, for the pairing
    /// across chunks.
    fn finish<S: TokenSink>(mut self, toks: &mut S, unclosed: &mut Vec<usize>) {
        if S::PAIRS {
            let kept = unclosed.len();
            while let Some(open) = self.top {
                self.top = toks.below(open);
                toks.unlink(open);
                if S::SEAMS {
                    unclosed.push(open);
                }
            }
            unclosed[kept..].reverse();
        }
    }
}

impl TokenSink for Vec<Token> {
    #[inline]
    fn emit(&mut self, kind: TokenKind, start: usize, end: usize) -> usize {
        let idx = self.len();
        self.push(Token::new(kind, start, end));
        idx
    }

    #[inline]
    fn mate(&mut self, open: usize, close: usize) {
        self[open].set_mate(Some(close));
        self[close].set_mate(Some(open));
    }

    #[inline]
    fn held(&self) -> usize {
        self.len()
    }

    #[inline]
    fn link(&mut self, open: usize, below: Option<usize>) {
        self[open].set_mate(below);
    }

    #[inline]
    fn below(&self, open: usize) -> Option<usize> {
        self[open].mate()
    }

    #[inline]
    fn opens(&self, index: usize, bracket: BracketKind) -> bool {
        self[index].kind == TokenKind::Open(bracket)
    }

    #[inline]
    fn unlink(&mut self, open: usize) {
        self[open].set_mate(None);
    }
}

/// The significant-token stream as the device path reads it: kind codes and
/// byte spans, whitespace dropped and no bracket paired, with `base` added to
/// every span so a chunk's spans are absolute in the whole input.
#[derive(Clone)]
pub struct Significant {
    base: usize,
    /// Kind codes, one per significant token.
    pub kinds: Vec<u32>,
    /// Byte spans, one per significant token.
    pub spans: Vec<(u32, u32)>,
}

impl Significant {
    /// An empty stream whose spans are offset by `base`, with room for `cap`
    /// tokens.
    #[must_use]
    pub fn with_base(base: usize, cap: usize) -> Self {
        Significant { base, kinds: Vec::with_capacity(cap), spans: Vec::with_capacity(cap) }
    }

    /// Empty the stream, keeping its capacity, and offset its spans by `base`.
    pub fn reset(&mut self, base: usize) {
        self.base = base;
        self.kinds.clear();
        self.spans.clear();
    }

    /// Room for `cap` tokens past those held.
    pub fn reserve(&mut self, cap: usize) {
        self.kinds.reserve(cap);
        self.spans.reserve(cap);
    }
}

impl TokenSink for Significant {
    const PAIRS: bool = false;

    #[inline]
    fn emit(&mut self, kind: TokenKind, start: usize, end: usize) -> usize {
        if kind == TokenKind::Whitespace {
            return self.kinds.len();
        }
        let base = self.base;
        let at = |offset: usize| {
            u32::try_from(offset + base).expect("a byte offset within the stored width")
        };
        self.kinds.push(kind.code());
        self.spans.push((at(start), at(end)));
        self.kinds.len() - 1
    }

    #[inline]
    fn mate(&mut self, _open: usize, _close: usize) {}

    #[inline]
    fn held(&self) -> usize {
        self.kinds.len()
    }
}

/// The mate of a token that has none: an unclosed open, a stray close, or any
/// token that is not a bracket.
pub const NO_MATE: u32 = u32::MAX;

/// The significant-token stream with its brackets paired: [`Significant`] and
/// the mate of every token in it.
///
/// A second sink type rather than a flag on the first, because `lex_inner` is
/// generic over its sink and monomorphizes: the device path, which never reads
/// a mate, uses the first sink and costs neither a branch a token nor the
/// mates it would not read - four bytes a token over millions of them.
///
/// Mates are indices into this chunk's own stream. A bracket whose pair is in
/// another chunk is left unmated here and paired by the seam walk, which is the
/// first point that knows where each chunk begins.
pub struct PairedSignificant {
    /// Kinds and spans, exactly as the device path's sink holds them.
    pub parts: Significant,
    /// The mate of each token, `NO_MATE` where it has none.
    pub mates: Vec<u32>,
}

impl PairedSignificant {
    /// An empty stream whose spans are offset by `base`, with room for `cap`
    /// tokens.
    #[must_use]
    pub fn with_base(base: usize, cap: usize) -> Self {
        PairedSignificant {
            parts: Significant::with_base(base, cap),
            mates: Vec::with_capacity(cap),
        }
    }

    /// Empty the stream, keeping its capacity, and offset its spans by `base`.
    pub fn reset(&mut self, base: usize) {
        self.parts.reset(base);
        self.mates.clear();
    }

    /// Room for `cap` tokens past those held.
    pub fn reserve(&mut self, cap: usize) {
        self.parts.reserve(cap);
        self.mates.reserve(cap);
    }
}

impl TokenSink for PairedSignificant {
    #[inline]
    fn emit(&mut self, kind: TokenKind, start: usize, end: usize) -> usize {
        // Which tokens the stream keeps is the inner sink's rule, and asking it
        // whether this one landed keeps that rule in one place: whitespace is
        // dropped there, and a mate pushed for it here would put every later
        // index out by one.
        let before = self.parts.kinds.len();
        let idx = self.parts.emit(kind, start, end);
        if self.parts.kinds.len() != before {
            self.mates.push(NO_MATE);
        }
        idx
    }

    #[inline]
    fn mate(&mut self, open: usize, close: usize) {
        self.mates[open] = u32::try_from(close).expect("a token index within the stored width");
        self.mates[close] = u32::try_from(open).expect("a token index within the stored width");
    }

    #[inline]
    fn held(&self) -> usize {
        self.parts.held()
    }

    #[inline]
    fn link(&mut self, open: usize, below: Option<usize>) {
        self.mates[open] = below.map_or(NO_MATE, |b| u32::try_from(b).expect("a token index within the stored width"));
    }

    #[inline]
    fn below(&self, open: usize) -> Option<usize> {
        let below = self.mates[open];
        (below != NO_MATE).then_some(below as usize)
    }

    #[inline]
    fn opens(&self, index: usize, bracket: BracketKind) -> bool {
        self.parts.kinds[index] == TokenKind::Open(bracket).code()
    }

    #[inline]
    fn unlink(&mut self, open: usize) {
        self.mates[open] = NO_MATE;
    }
}

/// The tokens a lex makes, counted and not kept: a cut's counting pass, which
/// sizes the store the cut then writes. Pairing changes no count, so it pairs
/// nothing and keeps no seams.
#[derive(Default)]
pub(crate) struct Count(pub(crate) usize);

impl TokenSink for Count {
    const PAIRS: bool = false;
    const SEAMS: bool = false;

    #[inline]
    fn emit(&mut self, _kind: TokenKind, _start: usize, _end: usize) -> usize {
        self.0 += 1;
        self.0 - 1
    }

    #[inline]
    fn mate(&mut self, _open: usize, _close: usize) {}

    #[inline]
    fn held(&self) -> usize {
        self.0
    }
}

/// The writer of a cut's token store as a sink: the tokens a cut writes after
/// its count, paired through the writer. A cut lexes its whole input in one
/// pass, so it keeps no seams.
impl TokenSink for Writer<Token> {
    const SEAMS: bool = false;

    #[inline]
    fn emit(&mut self, kind: TokenKind, start: usize, end: usize) -> usize {
        self.push(Token::new(kind, start, end))
    }

    #[inline]
    fn mate(&mut self, open: usize, close: usize) {
        self.update(open, |t| t.set_mate(Some(close)));
        self.update(close, |t| t.set_mate(Some(open)));
    }

    #[inline]
    fn held(&self) -> usize {
        self.len()
    }

    #[inline]
    fn link(&mut self, open: usize, below: Option<usize>) {
        self.update(open, |t| t.set_mate(below));
    }

    #[inline]
    fn below(&self, open: usize) -> Option<usize> {
        self.get(open).and_then(Token::mate)
    }

    #[inline]
    fn opens(&self, index: usize, bracket: BracketKind) -> bool {
        self.get(index).is_some_and(|t| t.kind == TokenKind::Open(bracket))
    }

    #[inline]
    fn unlink(&mut self, open: usize) {
        self.update(open, |t| t.set_mate(None));
    }
}

/// A scratch store as a sink: the tokens one lex writes there after its
/// count, paired through the store. A lex reads its whole input in one pass,
/// so it keeps no seams.
impl TokenSink for Scratch<Token> {
    const SEAMS: bool = false;

    #[inline]
    fn emit(&mut self, kind: TokenKind, start: usize, end: usize) -> usize {
        self.push(Token::new(kind, start, end))
    }

    #[inline]
    fn mate(&mut self, open: usize, close: usize) {
        self.update(open, |t| t.set_mate(Some(close)));
        self.update(close, |t| t.set_mate(Some(open)));
    }

    #[inline]
    fn held(&self) -> usize {
        self.len()
    }

    #[inline]
    fn link(&mut self, open: usize, below: Option<usize>) {
        self.update(open, |t| t.set_mate(below));
    }

    #[inline]
    fn below(&self, open: usize) -> Option<usize> {
        self.get(open).and_then(Token::mate)
    }

    #[inline]
    fn opens(&self, index: usize, bracket: BracketKind) -> bool {
        self.get(index).is_some_and(|t| t.kind == TokenKind::Open(bracket))
    }

    #[inline]
    fn unlink(&mut self, open: usize) {
        self.update(open, |t| t.set_mate(None));
    }
}

/// [`lex_with_blobs`] for one chunk of a larger input, with what its bracket
/// pairing leaves for the pairing across chunks.
#[must_use]
pub fn lex_chunk(input: &[u8], blobs: &[(usize, usize)], cap: usize) -> (Vec<Token>, Seams) {
    let mut toks = Vec::with_capacity(cap);
    let mut seams = Seams::default();
    lex_inner(input, blobs, &crate::custom::ShapeSet::new(), &mut toks, &mut seams);
    (toks, seams)
}

/// [`lex_chunk`] appending to `toks`, whose room the caller set, with the
/// chunk's seams written to `seams`.
pub fn lex_chunk_into(
    input: &[u8],
    blobs: &[(usize, usize)],
    toks: &mut Vec<Token>,
    seams: &mut Seams,
) {
    lex_inner(input, blobs, &crate::custom::ShapeSet::new(), toks, seams);
}

/// [`lex_chunk`]'s significant stream alone, spans offset by `base`: what the
/// device path reads, written without a token vector. Brackets pair with
/// nothing here; the device never reads a mate.
#[must_use]
pub fn lex_chunk_significant(
    input: &[u8],
    blobs: &[(usize, usize)],
    base: usize,
    cap: usize,
) -> Significant {
    let mut out = Significant::with_base(base, cap);
    lex_chunk_significant_into(input, blobs, &mut out);
    out
}

/// [`lex_chunk_significant`] appending to `out`, whose base and room the
/// caller set.
pub fn lex_chunk_significant_into(input: &[u8], blobs: &[(usize, usize)], out: &mut Significant) {
    lex_inner(input, blobs, &crate::custom::ShapeSet::new(), out, &mut Seams::default());
}

/// [`lex_chunk_significant_into`] pairing the brackets that close inside the
/// chunk, with what the pairing leaves for the walk across chunks written to
/// `seams`.
///
/// The seams are the caller's here where the unpaired form discards them: a
/// stream that carries mates is the one that has a use for the brackets this
/// chunk could not pair.
pub fn lex_chunk_paired_into(
    input: &[u8],
    blobs: &[(usize, usize)],
    out: &mut PairedSignificant,
    seams: &mut Seams,
) {
    lex_inner(input, blobs, &crate::custom::ShapeSet::new(), out, seams);
}

/// Tokenize `input` with a caller-supplied blob table and a set of
/// user-declared shapes.
///
/// A [`crate::custom::Precedence::Before`] shape is tried ahead of the
/// built-in recognizers and wins an overlap; a
/// [`crate::custom::Precedence::After`] shape is tried where the built-ins and
/// the default classifiers all decline, so it fuses spans they would leave as
/// separate tokens.
#[must_use]
pub fn lex_with_shapes(
    input: &[u8],
    blobs: &[(usize, usize)],
    shapes: &crate::custom::ShapeSet,
    cap: usize,
) -> Vec<Token> {
    // Sized from the input itself where `cap` is the smaller, for the reason
    // the note on `TOKEN_BYTES_ESTIMATE` gives: a token vector that starts
    // under-reserved grows by doubling the whole way up, and every growth
    // copies each token written so far. `input` is the whole of what this call
    // lexes, so its own length is an estimate no caller has to supply.
    let mut toks = Vec::with_capacity(cap.max(input.len() / TOKEN_BYTES_ESTIMATE));
    lex_inner(input, blobs, shapes, &mut toks, &mut Seams::default());
    if !shapes.pattern_kinds().is_empty() {
        fuse_pattern_kinds(input, &mut toks, shapes);
    }
    toks
}

/// Fuse the tokens each declared kind's pattern matches into one token of
/// that kind, and pair the brackets again over what remains, pass by pass as
/// [`kind_passes`] orders them.
fn fuse_pattern_kinds(input: &[u8], toks: &mut Vec<Token>, shapes: &crate::custom::ShapeSet) {
    for pass in kind_passes(shapes) {
        let spans = pass.spans(input, toks);
        if spans.is_empty() {
            continue;
        }
        let mut fused = Vec::with_capacity(toks.len());
        fuse_into(toks, &spans, &mut fused);
        *toks = fused;
    }
}

/// One pass of the declared kinds' fusion.
enum KindPass<'a> {
    /// The library's unit kinds read from the context, fused together: their
    /// patterns joined as one union, whose spans the guards sort by symbol.
    Context(Vec<&'a crate::custom::PatternKind>, crate::ast::Pattern),
    /// One other kind.
    Plain(&'a crate::custom::PatternKind),
}

/// The passes the declared kinds of `shapes` fuse in: the context's unit
/// kinds together first, where there are any, then every other kind on its
/// own, in declaration order.
fn kind_passes(shapes: &crate::custom::ShapeSet) -> Vec<KindPass<'_>> {
    let (context, plain): (Vec<&crate::custom::PatternKind>, Vec<&crate::custom::PatternKind>) =
        shapes.pattern_kinds().iter().partition(|k| crate::library::is_context_kind(k.id));
    let mut passes = Vec::with_capacity(plain.len() + 1);
    if !context.is_empty() {
        let union = crate::library::context_union(&context);
        passes.push(KindPass::Context(context, union));
    }
    passes.extend(plain.into_iter().map(KindPass::Plain));
    passes
}

impl KindPass<'_> {
    /// The spans the pass fuses over `toks`, each with the kind it fuses to.
    fn spans(&self, input: &[u8], toks: &[Token]) -> Vec<(crate::engine::Span, u8)> {
        match self {
            KindPass::Context(context, union) => kind_spans(union, input, toks)
                .into_iter()
                .filter_map(|s| {
                    let text = &input[s.start()..s.end()];
                    context.iter().find(|k| k.guard.is_some_and(|g| g.accepts(text))).map(|k| (s, k.id))
                })
                .collect(),
            KindPass::Plain(kind) => kind_spans(&kind.pattern, input, toks)
                .into_iter()
                .filter(|s| kind.guard.is_none_or(|g| g.accepts(&input[s.start()..s.end()])))
                .map(|s| (s, kind.id))
                .collect(),
        }
    }
}

/// The non-empty matches of a kind's pattern over the stream, routed as the
/// scan routes them.
fn kind_spans(pattern: &crate::ast::Pattern, input: &[u8], toks: &[Token]) -> Vec<crate::engine::Span> {
    let spans = match crate::nfa::scan_nfa_over(pattern, input, toks) {
        Some(spans) => spans,
        None => crate::engine::scan_tokens_from(pattern, input, toks, 0),
    };
    spans.into_iter().filter(|s| s.end() > s.start()).collect()
}

/// Write `toks` to `out` with the tokens each span covers replaced by one
/// token of the kind beside it, pairing the brackets as the lex does: each
/// close with the nearest open of its kind before it, every other bracket
/// unpaired. The spans are ascending and disjoint, as a scan's matches are.
fn fuse_into<S: TokenSink>(toks: &[Token], spans: &[(crate::engine::Span, u8)], out: &mut S) {
    let mut pairing = Pairing::default();
    let mut bare = Vec::new();
    let mut next = spans.iter().peekable();
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i];
        let (kind, start, end) = match next.peek() {
            Some((s, id)) if t.start() >= s.start() && t.end() <= s.end() => {
                while i < toks.len() && toks[i].end() <= s.end() {
                    i += 1;
                }
                let fused = (TokenKind::Custom(*id), s.start(), s.end());
                next.next();
                fused
            }
            _ => {
                i += 1;
                (t.kind, t.start(), t.end())
            }
        };
        let index = out.emit(kind, start, end);
        match kind {
            TokenKind::Open(_) => pairing.open(out, index),
            TokenKind::Close(bracket) => pairing.close(out, index, bracket, &mut bare),
            _ => {}
        }
    }
    pairing.finish(out, &mut Vec::new());
}

/// Tokenize `input` into `out`, cleared first, so a caller scanning many
/// inputs keeps one token buffer instead of taking a fresh one each time.
///
/// A token vector is many times the input's size, and a fresh one is a
/// fresh block from the allocator whose pages fault in as the lexer writes
/// them; a buffer held across calls has its pages already, and lexes a
/// four-megabyte input in three quarters of the time. Hold one across
/// serial work only: after a dispatched match has read the tokens on every
/// core, writing the held buffer again means invalidating its lines in every
/// core's cache, and `benches/vs_regex` measures that at more than the fresh
/// pages cost. The output is the same as [`lex`]'s.
pub fn lex_into(input: &[u8], out: &mut Vec<Token>) {
    out.clear();
    out.reserve(input.len() / TOKEN_BYTES_ESTIMATE);
    lex_inner(input, &blob_runs(input), &crate::custom::ShapeSet::new(), out, &mut Seams::default());
}

/// [`lex_with_shapes`] into `out`, reading the blob runs from `blobs`, in
/// `input`'s offsets, rather than finding them in `input`: the runs of a
/// longer input that `input` is a part of, which a part cannot find alone,
/// since a run reaches to the ends of the whitespace-free span it is in. A
/// run reaching past `input`'s end ends at it, as every token of `input` does.
pub(crate) fn lex_into_with_blobs(
    input: &[u8],
    blobs: &[(usize, usize)],
    shapes: &crate::custom::ShapeSet,
    out: &mut Vec<Token>,
) {
    out.clear();
    out.reserve(input.len() / TOKEN_BYTES_ESTIMATE);
    let n = input.len();
    let inside: Vec<(usize, usize)> = blobs.iter().take_while(|&&(start, _)| start < n).map(|&(start, end)| (start, end.min(n))).collect();
    lex_inner(input, &inside, shapes, out, &mut Seams::default());
    if !shapes.pattern_kinds().is_empty() {
        fuse_pattern_kinds(input, out, shapes);
    }
}

/// Tokenize a whitespace-free run that holds no blob into `out`, cleared
/// first: the tokens [`lex`] makes of the same bytes, with no entropy pass,
/// since the caller has read the run for blobs through [`blob_runs_in_span`]
/// and found none.
pub(crate) fn lex_run_into(input: &[u8], out: &mut Vec<Token>) {
    out.clear();
    lex_inner(input, &[], &crate::custom::ShapeSet::new(), out, &mut Seams::default());
}

/// How a lex cuts bytes into tokens.
///
/// [`Standard`] is the cut the pattern language reads, and every lex the crate
/// makes for matching uses it. Another profile is a different reader's cut over
/// the same recognizers: [`Compress`] is the one a compressor codes against,
/// where a token is a unit of prediction rather than a unit of matching.
///
/// The settings are associated constants rather than fields, so each profile
/// compiles to its own lexer with the branches it does not take removed: the
/// standard lex, which matching uses, runs none of the code another profile
/// adds.
pub trait Profile {
    /// Whether a quoted string is one [`TokenKind::Quoted`] token. Off, a quote
    /// is punctuation and what it encloses is lexed like any other bytes.
    const QUOTES: bool;
    /// Whether a number may open with a point or carry its sign: `.5`, `-.5`
    /// and `+3` are each one number. Off, a sign and a leading point are
    /// punctuation and the number starts at the first digit.
    const SIGNED_NUMBERS: bool;
    /// Whether a word is letters alone, so a digit ends it: `M632` is the word
    /// `M` and the number `632`. Off, a word runs on through digits.
    const LETTER_WORDS: bool;
    /// Whether the typed recognizers run - URL, IP, timestamp and the rest.
    /// Off, the only typed kind read is a hex color, at any of the lengths CSS
    /// writes.
    const TYPED: bool;
    /// Whether a sustained high-entropy run collapses into one opaque token
    /// rather than shredding into short words, numbers and punctuation.
    const BLOBS: bool;
    /// Whether a collapsed run is cut down to the base64 payload inside it:
    /// the longest stretch of base64 bytes, as a [`TokenKind::Base64`] token
    /// where it is base64-shaped, with what surrounds it lexed as usual. A
    /// data URI's span is whitespace-bounded, so without this the attribute
    /// name, the quote and the `data:image/png;base64,` before the payload
    /// collapse into the same opaque token as the payload.
    const PAYLOADS: bool;
    /// Whether the supertoken cut ([`crate::supertoken::supertokens_as`])
    /// reads markup and vector data: a tag's `<` and `>` divide units and an
    /// element nests what it encloses until its closing tag, whitespace inside
    /// a tag ends an attribute, and in an attribute's value a path command
    /// letter starts a unit - the segment it heads. Off, units are trex's own:
    /// ended by a newline, a `;` or a paired bracket, which reads a minified
    /// SVG as one unit a line.
    const MARKUP_UNITS: bool;
}

/// The cut the pattern language reads: every lex the crate makes for matching.
pub struct Standard;

impl Profile for Standard {
    const QUOTES: bool = true;
    const SIGNED_NUMBERS: bool = false;
    const LETTER_WORDS: bool = false;
    const TYPED: bool = true;
    const BLOBS: bool = true;
    const PAYLOADS: bool = false;
    const MARKUP_UNITS: bool = false;
}

/// The cut a compressor codes against.
///
/// A compressor predicts each token from the ones before it, so it wants the
/// units its predictions are about: the commands and coordinates inside an SVG
/// path rather than one quoted string holding them, `-.6` as the number it is
/// rather than two punctuation bytes and a digit, `M632` as a command and a
/// coordinate. Quotes are punctuation, numbers carry their sign and may open
/// with a point, words are letters alone, and the typed chain is off except for
/// hex colors, since a typed recognizer is a bet on what the bytes mean that a
/// path's numbers can lose: `1.5.5` there is two coordinates, not a version.
///
/// High-entropy runs still collapse: noise cut into tokens costs a decision a
/// shard, where one opaque run is coded at the byte grain in one go.
///
/// The cut tiles the input like every other lex: the tokens' spans cover it,
/// in order, with nothing left out.
pub struct Compress;

impl Profile for Compress {
    const QUOTES: bool = false;
    const SIGNED_NUMBERS: bool = true;
    const LETTER_WORDS: bool = true;
    const TYPED: bool = false;
    const BLOBS: bool = true;
    const PAYLOADS: bool = true;
    const MARKUP_UNITS: bool = true;
}

/// Whether a lex under `P` makes the tokens [`Standard`] makes, which the
/// parallel lexer makes across the cores: every setting that bears on the
/// tokens is Standard's. The supertoken cut's setting bears on none.
fn makes_standard_tokens<P: Profile>() -> bool {
    P::QUOTES == Standard::QUOTES
        && P::SIGNED_NUMBERS == Standard::SIGNED_NUMBERS
        && P::LETTER_WORDS == Standard::LETTER_WORDS
        && P::TYPED == Standard::TYPED
        && P::BLOBS == Standard::BLOBS
        && P::PAYLOADS == Standard::PAYLOADS
}

/// Whether `b` is a base64 byte, either alphabet, padding included.
fn is_base64_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_' | b'=')
}

/// Each blob cut down to the longest run of base64 bytes inside it, where
/// that run is still as long as a blob must be, so what surrounds the payload
/// lexes as usual. A blob with no such run - noise, packed binary - is kept
/// whole: it is opaque for a reason other than carrying a payload.
pub(crate) fn payloads(input: &[u8], blobs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    blobs.iter().map(|&(a, b)| payload(input, a, b)).collect()
}

/// The blob `a..b` cut down as [`payloads`] cuts each one.
fn payload(input: &[u8], a: usize, b: usize) -> (usize, usize) {
    let (mut best, mut i) = ((a, a), a);
    while i < b {
        if !is_base64_byte(input[i]) {
            i += 1;
            continue;
        }
        let s = i;
        while i < b && is_base64_byte(input[i]) {
            i += 1;
        }
        if i - s > best.1 - best.0 {
            best = (s, i);
        }
    }
    if best.1 - best.0 >= crate::spectral::BLOB_MIN_LEN { best } else { (a, b) }
}

/// The blob table a lex under `P` reads, found a stretch at a time as the lex
/// reaches it: the runs [`blob_runs`] gives, each cut down to its payload
/// where `P` reads payloads, and none where `P` collapses no blob.
fn blob_stream<P: Profile>(input: &[u8]) -> impl Iterator<Item = (usize, usize)> + '_ {
    P::BLOBS
        .then(|| crate::spectral::BlobRuns::new(input, crate::spectral::BLOB_ENTROPY_PCT, crate::spectral::BLOB_MIN_LEN))
        .into_iter()
        .flatten()
        .map(move |(a, b)| if P::PAYLOADS { payload(input, a, b) } else { (a, b) })
}

/// The tokens of `input` under profile `P` and the declared `shapes`, the
/// tokens [`lex_with_shapes_as`] makes, in a store made at their exact count.
/// Standard tokens with no shape declared, where they are sure to fit in
/// memory, are the parallel lexer's, made across the cores in one pass.
/// Otherwise a counting lex runs first, which keeps no token, then the lex
/// that writes them, in memory or spilled as `place` decides for their size,
/// and each declared kind's fusion is counted and written the same way.
///
/// # Errors
///
/// What the placement or a store reports: `TREX_SPILL` holds a value it does
/// not take, the system refused a spill file, or a count disagrees with what
/// was written.
pub(crate) fn lex_stored_as<P: Profile>(input: &[u8], shapes: &crate::custom::ShapeSet, place: &Placement) -> Result<Store<Token>, SpillError> {
    // There is a token a byte at most, so that many fitting is the tokens
    // being sure to fit.
    if makes_standard_tokens::<P>() && shapes.is_empty() {
        let most = (input.len() as u64).saturating_mul(size_of::<Token>() as u64);
        if place.holds(most)? {
            return Ok(Store::from(crate::lattice::whole_lex(input)));
        }
    }
    let mut count = Count::default();
    lex_inner_as::<_, P>(input, blob_stream::<P>(input), shapes, &mut count, &mut Seams::default());
    let mut tokens = stored_tokens(count.0, place, |writer| {
        lex_inner_as::<_, P>(input, blob_stream::<P>(input), shapes, writer, &mut Seams::default());
    })?;
    for pass in kind_passes(shapes) {
        let spans = pass.spans(input, &tokens);
        if spans.is_empty() {
            continue;
        }
        let mut count = Count::default();
        fuse_into(&tokens, &spans, &mut count);
        tokens = stored_tokens(count.0, place, |writer| fuse_into(&tokens, &spans, writer))?;
    }
    Ok(tokens)
}

/// Two scratch stores that a run of lexes takes turns with. A lex writes its
/// tokens into one, and each declared kind's fusion reads one and writes the
/// other. Each store is made again at a lex's count only where it has room
/// for fewer, so a run of many small lexes makes few stores.
#[derive(Default)]
pub(crate) struct LexScratch {
    held: [Scratch<Token>; 2],
}

impl LexScratch {
    /// The tokens of `input` under profile `P` and the declared `shapes`, the
    /// tokens [`lex_stored_as`] makes, written into the scratch stores, each
    /// in memory or spilled as `place` decides for its size.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take, or a spill file could not
    /// be made.
    pub(crate) fn lex<P: Profile>(&mut self, input: &[u8], shapes: &crate::custom::ShapeSet, place: &Placement) -> Result<&[Token], SpillError> {
        let mut count = Count::default();
        lex_inner_as::<_, P>(input, blob_stream::<P>(input), shapes, &mut count, &mut Seams::default());
        let [first, second] = &mut self.held;
        first.start(count.0, place)?;
        lex_inner_as::<_, P>(input, blob_stream::<P>(input), shapes, first, &mut Seams::default());
        let (mut from, mut to) = (first, second);
        for pass in kind_passes(shapes) {
            let spans = pass.spans(input, from.as_slice());
            if spans.is_empty() {
                continue;
            }
            let mut count = Count::default();
            fuse_into(from.as_slice(), &spans, &mut count);
            to.start(count.0, place)?;
            fuse_into(from.as_slice(), &spans, to);
            std::mem::swap(&mut from, &mut to);
        }
        Ok(from.as_slice())
    }
}

/// The texts one leaf of [`TextTokens::of`] lexes before the pool balances
/// the rest: enough to amortize a leaf's scratch, few enough that a leaf is
/// outnumbered by the workers over a table of a few thousand cells.
const TEXTS_A_RUN: usize = 64;

/// The standard cut's tokens of many texts under the declared shapes, each
/// text's run of them in order, lexed once across the cores: what a cut over
/// a table or a JSON text reads of its cells and strings, for the detection
/// of its layout and for its tokens alike. A token's span is in its text.
pub(crate) struct TextTokens {
    tokens: Store<Token>,
    /// Where each text's tokens start among `tokens`, with one more entry,
    /// the end; a text that is none has none.
    starts: Store<u64>,
}

impl TextTokens {
    /// The tokens of texts `0..n` under `shapes`, text `k` as `text(k)` gives
    /// it and none where it gives none, lexed in runs of [`TEXTS_A_RUN`] into
    /// stores placed by `place`: across the cores where there are two runs or
    /// more, and on this thread where there is one, so a cut of a few texts
    /// never starts the pool.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take, or a store could not be
    /// made or written.
    pub(crate) fn of<'a>(n: usize, text: impl Fn(usize) -> Option<std::borrow::Cow<'a, [u8]>> + Sync, shapes: &crate::custom::ShapeSet, place: &Placement) -> Result<TextTokens, SpillError> {
        let runs = n.div_ceil(TEXTS_A_RUN);
        // Each run's tokens, text after text, with how many each text has.
        let mut lexed: Vec<LexedRun> = vec![Ok((Vec::new(), Vec::new())); runs];
        let lex_runs = |base: usize, slots: &mut [LexedRun]| {
            let mut scratch = LexScratch::default();
            for (i, slot) in slots.iter_mut().enumerate() {
                let run = base + i;
                *slot = lex_run(run * TEXTS_A_RUN..((run + 1) * TEXTS_A_RUN).min(n), &text, shapes, place, &mut scratch);
            }
        };
        if runs < 2 {
            lex_runs(0, &mut lexed);
        } else {
            let batch = u32::try_from(runs.min(u32::MAX as usize)).expect("capped at what a plan counts");
            let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
            flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut lexed, 1, lex_runs);
        }
        let mut by_run = Vec::with_capacity(lexed.len());
        for run in lexed {
            by_run.push(run?);
        }
        let total: usize = by_run.iter().map(|(tokens, _)| tokens.len()).sum();
        let mut tokens: Writer<Token> = Writer::placed(total, place)?;
        let mut starts: Writer<u64> = Writer::placed(n + 1, place)?;
        let mut at = 0u64;
        for (run_tokens, counts) in by_run {
            for &count in &counts {
                starts.push(at);
                at += u64::from(count);
            }
            for token in run_tokens {
                tokens.push(token);
            }
        }
        starts.push(at);
        Ok(TextTokens { tokens: tokens.finish()?, starts: starts.finish()? })
    }

    /// No tokens for any text: what a cut whose values hold no text makes,
    /// without a store an entry a value.
    pub(crate) fn none() -> TextTokens {
        TextTokens { tokens: Store::default(), starts: Store::from(vec![0]) }
    }

    /// The tokens of text `k`; none past the texts the store was made for.
    pub(crate) fn get(&self, k: usize) -> &[Token] {
        if k + 1 >= self.starts.len() {
            return &[];
        }
        let at = |i: usize| usize::try_from(self.starts[i]).expect("a count of tokens fits in memory");
        &self.tokens[at(k)..at(k + 1)]
    }

    /// Whether the tokens are in a spill file.
    #[cfg(test)]
    pub(crate) fn is_spilled(&self) -> bool {
        self.tokens.is_spilled()
    }
}

/// One run's tokens, text after text, with how many each text has; or what
/// lexing it refused.
type LexedRun = Result<(Vec<Token>, Vec<u32>), SpillError>;

/// The tokens of the texts `range` names, text after text, with how many
/// each text has, lexed into `scratch`.
fn lex_run<'a>(range: std::ops::Range<usize>, text: &impl Fn(usize) -> Option<std::borrow::Cow<'a, [u8]>>, shapes: &crate::custom::ShapeSet, place: &Placement, scratch: &mut LexScratch) -> LexedRun {
    let (mut tokens, mut counts) = (Vec::new(), Vec::with_capacity(range.len()));
    for k in range {
        let count = match text(k) {
            Some(text) => {
                let lexed = scratch.lex::<Standard>(&text, shapes, place)?;
                tokens.extend_from_slice(lexed);
                lexed.len()
            }
            None => 0,
        };
        counts.push(u32::try_from(count).expect("a text's tokens fit thirty-two bits"));
    }
    Ok((tokens, counts))
}

/// A store of `count` tokens, placed by `place` and written by `write`.
fn stored_tokens(count: usize, place: &Placement, write: impl FnOnce(&mut Writer<Token>)) -> Result<Store<Token>, SpillError> {
    let folder = place.folder_for(count, size_of::<Token>())?;
    let mut writer = Writer::new(count, folder.as_deref())?;
    write(&mut writer);
    writer.finish()
}

/// Tokenize `input` under profile `P`.
///
/// [`lex`] is this under [`Standard`].
///
/// ```
/// use trex::lexer::{Compress, Standard, lex, lex_as};
///
/// let path = b"M628.24 5.68c-.6-1.59";
/// let cut: Vec<&[u8]> = lex_as::<Compress>(path)
///     .iter()
///     .filter(|t| t.is_significant())
///     .map(|t| &path[t.span()])
///     .collect();
/// // Under Compress each path command and each number is a token of its own.
/// assert_eq!(cut, [&b"M"[..], b"628.24", b"5.68", b"c", b"-.6", b"-1.59"]);
/// // Standard is the cut patterns read, the one `lex` makes.
/// assert_eq!(lex_as::<Standard>(path), lex(path));
/// ```
#[must_use]
pub fn lex_as<P: Profile>(input: &[u8]) -> Vec<Token> {
    lex_with_shapes_as::<P>(input, &crate::custom::ShapeSet::new())
}

/// Tokenize `input` under profile `P` and the declared `shapes`: the
/// shapes are tried as [`lex_with_shapes`] tries them under [`Standard`],
/// and each declared kind fuses the tokens its pattern matches.
#[must_use]
pub fn lex_with_shapes_as<P: Profile>(input: &[u8], shapes: &crate::custom::ShapeSet) -> Vec<Token> {
    let mut out = Vec::with_capacity(input.len() / TOKEN_BYTES_ESTIMATE);
    let blobs = if P::BLOBS { blob_runs(input) } else { Vec::new() };
    let blobs = if P::PAYLOADS { payloads(input, &blobs) } else { blobs };
    lex_inner_as::<_, P>(input, blobs.iter().copied(), shapes, &mut out, &mut Seams::default());
    if !shapes.pattern_kinds().is_empty() {
        fuse_pattern_kinds(input, &mut out, shapes);
    }
    out
}

fn lex_inner<S: TokenSink>(
    input: &[u8],
    blobs: &[(usize, usize)],
    shapes: &crate::custom::ShapeSet,
    toks: &mut S,
    seams: &mut Seams,
) {
    lex_inner_as::<S, Standard>(input, blobs.iter().copied(), shapes, toks, seams);
}

fn lex_inner_as<S: TokenSink, P: Profile>(
    input: &[u8],
    blobs: impl Iterator<Item = (usize, usize)>,
    shapes: &crate::custom::ShapeSet,
    toks: &mut S,
    seams: &mut Seams,
) {
    // Every lex in the crate reaches here, whichever entry point was called
    // and whether it runs over a whole input or one chunk of one, so this is
    // the one place that can count them all. The flag is read once, the clock
    // only where it is set, and the tokens are counted from the sink's own
    // length rather than in the loop below.
    if crate::trace::keeping() {
        let held = toks.held();
        let began = std::time::Instant::now();
        lex_counted::<S, P>(input, blobs, shapes, toks, seams);
        crate::trace::lexed(toks.held().saturating_sub(held), began.elapsed());
        return;
    }
    lex_counted::<S, P>(input, blobs, shapes, toks, seams);
}

/// [`lex_inner_as`] with the counting taken off it, so the counted and
/// uncounted paths run exactly the same code.
fn lex_counted<S: TokenSink, P: Profile>(
    input: &[u8],
    blobs: impl Iterator<Item = (usize, usize)>,
    shapes: &crate::custom::ShapeSet,
    toks: &mut S,
    seams: &mut Seams,
) {
    lex_routed::<S, P>(input, blobs, shapes, toks, seams, lex_route());
}

/// How [`lex_routed`] sends an input to the lexer's two forms, which make the
/// same tokens: the plain form, whose word branch decodes a letter beyond
/// ASCII where it finds one, and the span form, which lexes a span of
/// [`LEX_SPAN`] bytes at a time, each by the plain form's loop where the span
/// holds no byte beyond ASCII and otherwise by the cold form's, whose word
/// branch hands a run of such letters to [`word_end_past_ascii`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// The whole input to the plain form, with no byte read ahead of the lex.
    Plain,
    /// The whole input to the span form.
    Spans,
    /// Chunks of `bytes` bytes, each read for bytes beyond ASCII ahead of its
    /// lex: a run of chunks that each hold at least `beyond` of them goes to
    /// the span form, and a run of chunks that hold fewer to the plain form.
    /// A `bytes` of `usize::MAX` makes the whole input one chunk.
    Chunks { bytes: usize, beyond: usize },
}

/// The bytes a span of the span form holds.
const LEX_SPAN: usize = 4096;

/// The route where `TREX_LEX_ROUTE` names none: chunks of 16 kB, each sent to
/// the span form where an eighth of its bytes or more are beyond ASCII, as in
/// text whose letters run beyond it, and to the plain form where fewer are, as
/// in plain text with a few marks or names beyond it.
const LEX_ROUTE: Route = Route::Chunks { bytes: 16 * 1024, beyond: 2 * 1024 };

/// The route [`lex_counted`] takes: the one [`route_from_env`] reads, or
/// [`LEX_ROUTE`] where the environment names none. Read once a process.
fn lex_route() -> Route {
    static ROUTE: crate::set_once::SetOnce<Route> = crate::set_once::SetOnce::new();
    *ROUTE.get_or_build(|| route_from_env().unwrap_or_else(|why| panic!("{why}")).unwrap_or(LEX_ROUTE))
}

/// The route `TREX_LEX_ROUTE` names, `None` where the variable is not set or is
/// blank: `plain`, `spans`, `input` for the whole input as one chunk that holds
/// one byte beyond ASCII, the bytes a chunk holds, or those bytes and the bytes
/// beyond ASCII that send one to the span form, as `16384/2048`.
///
/// # Errors
///
/// Any other value, a count of 0 included.
pub(crate) fn route_from_env() -> Result<Option<Route>, String> {
    const VARIABLE: &str = "TREX_LEX_ROUTE";
    let Some(setting) = crate::environment::text_of(VARIABLE)? else {
        return Ok(None);
    };
    let route = match setting.as_str() {
        "plain" => Route::Plain,
        "spans" => Route::Spans,
        "input" => Route::Chunks { bytes: usize::MAX, beyond: 1 },
        chunks => {
            let (bytes, beyond) = chunks.split_once('/').unwrap_or((chunks, "1"));
            let count = |text: &str| match text.parse::<std::num::NonZeroUsize>() {
                Ok(count) => Ok(count.get()),
                Err(why) => Err(format!("{VARIABLE} is {chunks:?}; it takes plain, spans, input, or the bytes of a chunk such as 16384 or 16384/2048 ({why})")),
            };
            Route::Chunks { bytes: count(bytes)?, beyond: count(beyond)? }
        }
    };
    Ok(Some(route))
}

/// [`lex_counted`] by the route given. Each run of the input goes to one form;
/// a token can run past the end of its run, and the next run opens where it
/// ends. The runs share one cursor, one blob table and one bracket pairing,
/// which [`Place`] carries from each to the next.
fn lex_routed<S: TokenSink, P: Profile>(
    input: &[u8],
    mut blobs: impl Iterator<Item = (usize, usize)>,
    shapes: &crate::custom::ShapeSet,
    toks: &mut S,
    seams: &mut Seams,
    route: Route,
) {
    let n = input.len();
    let Seams { open: unclosed, close: bare_closes } = seams;

    // The first blob that ends past the cursor, the one it can be inside.
    let first = blobs.next();
    let mut place = Place { i: 0, blob: first, pairing: Pairing::default(), ahead: Ahead::default() };

    match route {
        Route::Plain => place = lex_plain::<S, P>(input, n, &mut blobs, place, shapes, toks, bare_closes),
        Route::Spans => place = lex_spans::<S, P>(input, n, &mut blobs, place, shapes, toks, bare_closes),
        Route::Chunks { bytes, beyond } => {
            while place.i < n {
                let (to, dense) = run_of_chunks(input, place.i, bytes, beyond);
                place = if dense {
                    lex_spans::<S, P>(input, to, &mut blobs, place, shapes, toks, bare_closes)
                } else {
                    lex_plain::<S, P>(input, to, &mut blobs, place, shapes, toks, bare_closes)
                };
            }
        }
    }
    place.pairing.finish(toks, unclosed);
}

/// The end of the run of chunks of `bytes` bytes from `i` that agree on
/// whether each holds `beyond` bytes beyond ASCII or more, and whether they do.
fn run_of_chunks(input: &[u8], i: usize, bytes: usize, beyond: usize) -> (usize, bool) {
    let n = input.len();
    let mut to = i.saturating_add(bytes).min(n);
    let dense = crate::byte_simd::beyond_ascii_reach(&input[i..to], beyond);
    while to < n {
        let next = to.saturating_add(bytes).min(n);
        if crate::byte_simd::beyond_ascii_reach(&input[to..next], beyond) != dense {
            break;
        }
        to = next;
    }
    (to, dense)
}

/// The state of a lex between two of its runs: the cursor, the first blob
/// that ends past it, the bracket pairing, and what the walks past the cursor
/// found.
struct Place {
    i: usize,
    blob: Option<(usize, usize)>,
    pairing: Pairing,
    ahead: Ahead,
}

/// The tokens that open from `place`'s cursor up to `to` by the plain form,
/// and the lex's state after the last of them, whose end can be past
/// `to`. The state comes in and goes out by value, so the loop holds it as
/// locals, as a lex of a whole input in one run does.
#[inline(never)]
fn lex_plain<S: TokenSink, P: Profile>(
    input: &[u8],
    to: usize,
    mut blobs: impl Iterator<Item = (usize, usize)>,
    place: Place,
    shapes: &crate::custom::ShapeSet,
    toks: &mut S,
    bare_closes: &mut Vec<usize>,
) -> Place {
    // The run's end, never past the input's, so the loop's own test bounds
    // every index the body takes at the cursor.
    let n = to.min(input.len());
    let Place { mut i, mut blob, mut pairing, ahead: mut kept } = place;
    let ahead = &mut kept;

    while i < n {
        // Collapse a high-entropy blob covering the cursor into one token.
        while let Some((_, end)) = blob
            && end <= i
        {
            blob = blobs.next();
        }
        if let Some((start, end)) = blob
            && i >= start
        {
            // A high-entropy blob that is exactly base64-shaped is a Base64
            // token; every other blob stays Other.
            let kind = if ahead.base64(input, i) == Some(end) {
                TokenKind::Base64
            } else {
                TokenKind::Other
            };
            toks.emit(kind, i, end);
            i = end;
            blob = blobs.next();
            continue;
        }
        // A `Before` shape outranks every built-in, so it is tried first.
        if !shapes.is_empty()
            && let Some((id, end)) =
                shapes.longest_at(input, i, crate::custom::Precedence::Before)
        {
            toks.emit(TokenKind::Custom(id), i, end);
            i = end;
            continue;
        }
        let b = input[i];
        if b.is_ascii_whitespace() {
            let start = i;
            // A lone whitespace byte, the usual case between two words, is
            // its own run; the SIMD run search is for the longer ones.
            i += if input.get(i + 1).is_some_and(u8::is_ascii_whitespace) {
                crate::byte_simd::space_run(&input[i..])
            } else {
                1
            };
            toks.emit(TokenKind::Whitespace, start, i);
        } else if P::QUOTES
            && b == b'"'
            && let Some(end) = ahead.strings.double(input, i)
        {
            toks.emit(TokenKind::Quoted, i, end);
            i = end;
        } else if P::QUOTES && b == b'\'' && char_literal_end(input, i).is_some() {
            // A bounded single-quoted char literal (`'a'`, `'\n'`, `'"'`). The
            // bound is what makes this safe across languages: a Rust lifetime
            // (`'static`) and a multi-char single-quoted string (`'hello'`) have
            // no closing quote within the char-literal window, so they fall
            // through to the punctuation path unchanged. Scanning it as one
            // Quoted token stops an inner `"` (as in `'"'`) from opening a
            // string that swallows the rest of the file.
            let start = i;
            i = char_literal_end(input, i).unwrap_or(i + 1);
            toks.emit(TokenKind::Quoted, start, i);
        } else if P::QUOTES
            && b == b'\''
            && let Some(end) = ahead.strings.single(input, i)
        {
            toks.emit(TokenKind::Quoted, i, end);
            i = end;
        } else {
            // The typed recognizers and the word branch both begin by walking
            // the word run at `i`; it is walked once here and both read it.
            let (typed, word_end) = if P::TYPED {
                if typed_token_possible(b) { try_typed_token(input, i, ahead) } else { (None, i) }
            } else if b == b'#' {
                (css_color_end(input, i).map(|end| (TokenKind::HexColor, end)), i)
            } else {
                (None, i)
            };
            let typed = match typed {
                None if P::TYPED && !shapes.is_empty() => address_before_shapes(input, i, word_end, ahead),
                read => read,
            };
            if let Some((kind, end)) = typed {
                toks.emit(kind, i, end);
                i = end;
            } else if !shapes.is_empty()
                && let Some((id, end)) =
                    shapes.longest_at(input, i, crate::custom::Precedence::After)
            {
                // No built-in recognized this span, so an `After` shape may
                // fuse what the default classifiers would split.
                toks.emit(TokenKind::Custom(id), i, end);
                i = end;
            } else if P::SIGNED_NUMBERS
                && matches!(b, b'-' | b'+' | b'.')
                && let Some(end) = signed_number_end(input, i)
            {
                toks.emit(TokenKind::Number, i, end);
                i = end;
            } else if b.is_ascii_digit() {
                let start = i;
                i = scan_number(input, i);
                toks.emit(TokenKind::Number, start, i);
            } else if P::LETTER_WORDS
                && (b == b'_' || b.is_ascii_alphabetic() || utf8_letter_at(input, i).is_some())
            {
                let start = i;
                i = letter_word_end(input, i);
                toks.emit(TokenKind::Word, start, i);
            } else if b == b'_' || b.is_ascii_alphabetic() || utf8_letter_at(input, i).is_some() {
                let start = i;
                // SIMD-classify the identifier run: 32 bytes per step,
                // stopping at the first non-word byte. The SIMD path is ASCII
                // (a byte >= 0x80 stops it); the loop then decodes the UTF-8
                // char there and continues while it is alphabetic, so a
                // multi-byte letter joins the word instead of shattering into
                // per-byte tokens. An ASCII word start already has its run.
                i = if word_end > i { word_end } else { i + crate::byte_simd::word_run(&input[i..]) };
                let mut kind = TokenKind::Word;
                if input.get(i).is_some_and(|&c| c >= 0x80) {
                    let ascii = i;
                    while let Some(len) = utf8_letter_at(input, i) {
                        i += len;
                        i += crate::byte_simd::word_run(&input[i..]);
                    }
                    if P::TYPED && address_goes_on(input, i, i > ascii) {
                        (kind, i) = address_or_word(input, start, i, ahead);
                    }
                }
                toks.emit(kind, start, i);
            } else if let Some(bk) = open_bracket(b) {
                let idx = toks.emit(TokenKind::Open(bk), i, i + 1);
                pairing.open(toks, idx);
                i += 1;
            } else if let Some(bk) = close_bracket(b) {
                let idx = toks.emit(TokenKind::Close(bk), i, i + 1);
                pairing.close(toks, idx, bk, bare_closes);
                i += 1;
            } else if P::TYPED
                && b == 0xE2
                && input.get(i + 1..i + 3) == Some(&[0x88, 0x92])
                && let Some(end) = crate::quantity::recognize(input, i)
            {
                // The minus sign U+2212 opens a signed quantity as `-` does.
                toks.emit(TokenKind::Quantity, i, end);
                i = end;
            } else {
                // A non-ASCII, non-letter char is one whole token, never
                // split into its UTF-8 bytes: unicode whitespace lexes as
                // Whitespace, everything else (em-dash, curly quote, emoji)
                // as Punct.
                let (c, len) = utf8_char_at(input, i);
                let kind = if len > 1 && c.is_whitespace() {
                    TokenKind::Whitespace
                } else {
                    TokenKind::Punct
                };
                toks.emit(kind, i, i + len);
                i += len;
            }
        }
    }
    Place { i, blob, pairing, ahead: kept }
}

/// The tokens that open from `place`'s cursor up to `to` by the span form,
/// and the lex's state after the last of them.
fn lex_spans<S: TokenSink, P: Profile>(
    input: &[u8],
    to: usize,
    blobs: &mut impl Iterator<Item = (usize, usize)>,
    place: Place,
    shapes: &crate::custom::ShapeSet,
    toks: &mut S,
    bare_closes: &mut Vec<usize>,
) -> Place {
    let Place { mut i, mut blob, mut pairing, mut ahead } = place;
    while i < to {
        let end = (i + LEX_SPAN).min(to);
        i = if crate::byte_simd::beyond_ascii(&input[i..end]) {
            lex_span::<S, P, true>(input, i, end, blobs, &mut blob, shapes, toks, &mut pairing, &mut ahead, bare_closes)
        } else {
            lex_span::<S, P, false>(input, i, end, blobs, &mut blob, shapes, toks, &mut pairing, &mut ahead, bare_closes)
        };
    }
    Place { i, blob, pairing, ahead }
}

/// The tokens of [`lex_spans`] that open in `i..to`, by the cold form where
/// `COLD` holds and by the plain form's loop where it does not; the end of
/// the last of them, which can be past `to`.
#[allow(clippy::too_many_arguments)]
fn lex_span<S: TokenSink, P: Profile, const COLD: bool>(
    input: &[u8],
    mut i: usize,
    to: usize,
    blobs: &mut impl Iterator<Item = (usize, usize)>,
    blob: &mut Option<(usize, usize)>,
    shapes: &crate::custom::ShapeSet,
    toks: &mut S,
    pairing: &mut Pairing,
    ahead: &mut Ahead,
    bare_closes: &mut Vec<usize>,
) -> usize {
    while i < to {
        // Collapse a high-entropy blob covering the cursor into one token.
        while let Some((_, end)) = *blob
            && end <= i
        {
            *blob = blobs.next();
        }
        if let Some((start, end)) = *blob
            && i >= start
        {
            // A high-entropy blob that is exactly base64-shaped is a Base64
            // token; every other blob stays Other.
            let kind = if ahead.base64(input, i) == Some(end) {
                TokenKind::Base64
            } else {
                TokenKind::Other
            };
            toks.emit(kind, i, end);
            i = end;
            *blob = blobs.next();
            continue;
        }
        // A `Before` shape outranks every built-in, so it is tried first.
        if !shapes.is_empty()
            && let Some((id, end)) =
                shapes.longest_at(input, i, crate::custom::Precedence::Before)
        {
            toks.emit(TokenKind::Custom(id), i, end);
            i = end;
            continue;
        }
        let b = input[i];
        if b.is_ascii_whitespace() {
            let start = i;
            // A lone whitespace byte, the usual case between two words, is
            // its own run; the SIMD run search is for the longer ones.
            i += if input.get(i + 1).is_some_and(u8::is_ascii_whitespace) {
                crate::byte_simd::space_run(&input[i..])
            } else {
                1
            };
            toks.emit(TokenKind::Whitespace, start, i);
        } else if P::QUOTES
            && b == b'"'
            && let Some(end) = ahead.strings.double(input, i)
        {
            toks.emit(TokenKind::Quoted, i, end);
            i = end;
        } else if P::QUOTES && b == b'\'' && char_literal_end(input, i).is_some() {
            // A bounded single-quoted char literal (`'a'`, `'\n'`, `'"'`). The
            // bound is what makes this safe across languages: a Rust lifetime
            // (`'static`) and a multi-char single-quoted string (`'hello'`) have
            // no closing quote within the char-literal window, so they fall
            // through to the punctuation path unchanged. Scanning it as one
            // Quoted token stops an inner `"` (as in `'"'`) from opening a
            // string that swallows the rest of the file.
            let start = i;
            i = char_literal_end(input, i).unwrap_or(i + 1);
            toks.emit(TokenKind::Quoted, start, i);
        } else if P::QUOTES
            && b == b'\''
            && let Some(end) = ahead.strings.single(input, i)
        {
            toks.emit(TokenKind::Quoted, i, end);
            i = end;
        } else {
            // The typed recognizers and the word branch both begin by walking
            // the word run at `i`; it is walked once here and both read it.
            let (typed, word_end) = if P::TYPED {
                if typed_token_possible(b) { try_typed_token(input, i, ahead) } else { (None, i) }
            } else if b == b'#' {
                (css_color_end(input, i).map(|end| (TokenKind::HexColor, end)), i)
            } else {
                (None, i)
            };
            let typed = match typed {
                None if P::TYPED && !shapes.is_empty() => address_before_shapes(input, i, word_end, ahead),
                read => read,
            };
            if let Some((kind, end)) = typed {
                toks.emit(kind, i, end);
                i = end;
            } else if !shapes.is_empty()
                && let Some((id, end)) =
                    shapes.longest_at(input, i, crate::custom::Precedence::After)
            {
                // No built-in recognized this span, so an `After` shape may
                // fuse what the default classifiers would split.
                toks.emit(TokenKind::Custom(id), i, end);
                i = end;
            } else if P::SIGNED_NUMBERS
                && matches!(b, b'-' | b'+' | b'.')
                && let Some(end) = signed_number_end(input, i)
            {
                toks.emit(TokenKind::Number, i, end);
                i = end;
            } else if b.is_ascii_digit() {
                let start = i;
                i = scan_number(input, i);
                toks.emit(TokenKind::Number, start, i);
            } else if P::LETTER_WORDS
                && (b == b'_' || b.is_ascii_alphabetic() || utf8_letter_at(input, i).is_some())
            {
                let start = i;
                i = letter_word_end(input, i);
                toks.emit(TokenKind::Word, start, i);
            } else if b == b'_' || b.is_ascii_alphabetic() || utf8_letter_at(input, i).is_some() {
                let start = i;
                // SIMD-classify the identifier run: 32 bytes per step,
                // stopping at the first non-word byte. The SIMD path is ASCII
                // (a byte >= 0x80 stops it); the plain form then decodes the
                // UTF-8 char there and continues while it is alphabetic, and
                // the cold form hands that to `word_end_past_ascii`, so a
                // multi-byte letter joins the word instead of shattering into
                // per-byte tokens. An ASCII word start already has its run.
                i = if word_end > i { word_end } else { i + crate::byte_simd::word_run(&input[i..]) };
                let mut kind = TokenKind::Word;
                if input.get(i).is_some_and(|&c| c >= 0x80) {
                    let ascii = i;
                    if COLD {
                        i = word_end_past_ascii(input, i);
                    } else {
                        while let Some(len) = utf8_letter_at(input, i) {
                            i += len;
                            i += crate::byte_simd::word_run(&input[i..]);
                        }
                    }
                    if P::TYPED && address_goes_on(input, i, i > ascii) {
                        (kind, i) = address_or_word(input, start, i, ahead);
                    }
                }
                toks.emit(kind, start, i);
            } else if let Some(bk) = open_bracket(b) {
                let idx = toks.emit(TokenKind::Open(bk), i, i + 1);
                pairing.open(toks, idx);
                i += 1;
            } else if let Some(bk) = close_bracket(b) {
                let idx = toks.emit(TokenKind::Close(bk), i, i + 1);
                pairing.close(toks, idx, bk, bare_closes);
                i += 1;
            } else if P::TYPED
                && b == 0xE2
                && input.get(i + 1..i + 3) == Some(&[0x88, 0x92])
                && let Some(end) = crate::quantity::recognize(input, i)
            {
                // The minus sign U+2212 opens a signed quantity as `-` does.
                toks.emit(TokenKind::Quantity, i, end);
                i = end;
            } else {
                // A non-ASCII, non-letter char is one whole token, never
                // split into its UTF-8 bytes: unicode whitespace lexes as
                // Whitespace, everything else (em-dash, curly quote, emoji)
                // as Punct.
                let (c, len) = utf8_char_at(input, i);
                let kind = if len > 1 && c.is_whitespace() {
                    TokenKind::Whitespace
                } else {
                    TokenKind::Punct
                };
                toks.emit(kind, i, i + len);
                i += len;
            }
        }
    }
    i
}

/// Decode the UTF-8 char starting at byte `i`, returning `(char, byte_len)`.
/// An invalid or truncated sequence decodes as one replacement char of length
/// 1, so the lexer always advances and never splits a valid sequence. The one
/// decoder the crate reads bytes as characters with.
pub(crate) fn utf8_char_at(input: &[u8], i: usize) -> (char, usize) {
    let b0 = input[i];
    // An ASCII byte is its own char; every punctuation token comes through
    // here, so it is not decoded as a one-byte string.
    if b0 < 0x80 {
        return (char::from(b0), 1);
    }
    utf8_wide_at(input, i).unwrap_or(('\u{FFFD}', 1))
}

/// The char that a sequence of two to four bytes at `i` spells, and its
/// length, where the bytes there are well-formed UTF-8: a lead byte, then the
/// continuation bytes it asks for, the first of them held to the narrower
/// range that rules out overlong forms, surrogates and values past U+10FFFF.
/// That is the Unicode standard's table 3-7, which `std::str::from_utf8`
/// follows too, so a sequence decodes here exactly where it decodes there.
#[inline]
fn utf8_wide_at(input: &[u8], i: usize) -> Option<(char, usize)> {
    let lead = input[i];
    let (len, second) = match lead {
        0xC2..=0xDF => (2, 0x80..=0xBF),
        0xE0 => (3, 0xA0..=0xBF),
        0xE1..=0xEC | 0xEE..=0xEF => (3, 0x80..=0xBF),
        0xED => (3, 0x80..=0x9F),
        0xF0 => (4, 0x90..=0xBF),
        0xF1..=0xF3 => (4, 0x80..=0xBF),
        0xF4 => (4, 0x80..=0x8F),
        _ => return None,
    };
    let bytes = input.get(i..i + len)?;
    if !second.contains(&bytes[1]) || bytes[2..].iter().any(|&b| b & 0xC0 != 0x80) {
        return None;
    }
    let mut value = u32::from(lead & (0x7F >> len));
    for &b in &bytes[1..] {
        value = (value << 6) | u32::from(b & 0x3F);
    }
    char::from_u32(value).map(|c| (c, len))
}

// `LETTER_PLANE`: a bit a char over the Basic Multilingual Plane, set where
// `char::is_alphabetic` holds, which build.rs writes from that answer.
include!(concat!(env!("OUT_DIR"), "/letter_plane.rs"));

/// Whether `c` is alphabetic, as `char::is_alphabetic` answers: from the
/// letter plane built with the library over the Basic Multilingual Plane, and
/// from the answer itself above the plane, where text seldom goes. The
/// standard library's answer for a char past ASCII is a search of its ranges;
/// the plane is one load, with nothing to build when a process starts.
fn is_letter(c: char) -> bool {
    let v = u32::from(c);
    if v >= 0x1_0000 {
        return c.is_alphabetic();
    }
    (LETTER_PLANE[(v >> 6) as usize] >> (v & 63)) & 1 == 1
}

/// When a multi-byte alphabetic char starts at byte `i`, its byte length;
/// `None` for ASCII, non-letters, and invalid sequences. The word path uses
/// this to extend an identifier across unicode letters, and the quantity
/// recognizer to end a unit symbol before one.
pub(crate) fn utf8_letter_at(input: &[u8], i: usize) -> Option<usize> {
    if i >= input.len() || input[i] < 0x80 {
        return None;
    }
    let (c, len) = utf8_wide_at(input, i)?;
    is_letter(c).then_some(len)
}

/// If a bounded single-quoted char literal starts at byte `i` (`'a'`, `'\n'`,
/// `'"'`, `'\''`), return the byte just past its closing quote. The window is
/// deliberately tight - one char, or a backslash escape and one char - so a
/// Rust lifetime (`'static`) and a multi-char single-quoted string (`'hello'`),
/// which have no closing quote in that window, return `None` and are lexed by
/// the ordinary paths. This is what stops an inner quote (`'"'`) desyncing the
/// scan without disturbing lifetimes or single-quoted strings.
pub(crate) fn char_literal_end(input: &[u8], i: usize) -> Option<usize> {
    if input.get(i) != Some(&b'\'') {
        return None;
    }
    // '\X' - opening quote, backslash, one char, closing quote.
    if input.get(i + 1) == Some(&b'\\') {
        return (input.get(i + 3) == Some(&b'\'')).then_some(i + 4);
    }
    // 'X' - opening quote, one char that is neither a quote nor a backslash,
    // closing quote.
    if input.get(i + 1).is_some_and(|&c| c != b'\'' && c != b'\\')
        && input.get(i + 2) == Some(&b'\'')
    {
        return Some(i + 3);
    }
    None
}

/// An identifier byte.
const fn is_word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// A byte that continues a word across a quote: an identifier byte, or any
/// byte of a letter beyond ASCII.
const fn joins_word(c: u8) -> bool {
    is_word_byte(c) || c >= 0x80
}

/// How many bytes a backslash at `j` in a quoted string takes with what it
/// escapes: the byte after it, or a CRLF, which ends a line as an LF does.
fn escape_width(input: &[u8], j: usize) -> usize {
    if input.get(j + 1) == Some(&b'\r') && input.get(j + 2) == Some(&b'\n') { 3 } else { 2 }
}

/// Whether a backslash is directly before the line ending at the newline
/// `nl`, before the LF itself or before the CR of a CRLF: the only line ending
/// a quoted string can continue past.
pub(crate) fn backslash_before_newline(input: &[u8], nl: usize) -> bool {
    let end = if nl > 0 && input[nl - 1] == b'\r' { nl - 1 } else { nl };
    end > 0 && input[end - 1] == b'\\'
}

/// Whether a char literal holds the newline at `newline`: a quote, the
/// newline and a quote, or a quote, a backslash, the newline and a quote.
/// The lexer reads those bytes as one token, so the newline parts no two.
pub(crate) fn char_literal_holds(input: &[u8], newline: usize) -> bool {
    let held = |quote: usize| char_literal_end(input, quote) == Some(newline + 2);
    (newline >= 1 && held(newline - 1)) || (newline >= 2 && held(newline - 2))
}

/// Whether the newline at `newline` parts two tokens, as far as the bytes
/// beside it show: no backslash is before it, directly or before its CR, and
/// no char literal holds it.
///
/// A string runs on over a line's end only where a backslash escapes it, and
/// no other token crosses one, so a newline this passes is outside every
/// token wherever the strings before it open and close. One with a backslash
/// before it is taken as holding whether a string is open there or not, which
/// joins its two lines into one stretch that lexes as the whole input does.
pub(crate) fn newline_breaks(input: &[u8], newline: usize) -> bool {
    !backslash_before_newline(input, newline) && !char_literal_holds(input, newline)
}

/// Where the lexer is once it has read every token it starts before `to`,
/// reading from `from`, a byte it starts one at: the end of the last of them,
/// at `to` or past it. `blobs` are the input's blob runs.
pub(crate) fn lexed_past(input: &[u8], blobs: &[(usize, usize)], from: usize, to: usize) -> usize {
    let mut later = blobs[blobs.partition_point(|&(_, end)| end <= from)..].iter().copied();
    let place = Place { i: from, blob: later.next(), pairing: Pairing::default(), ahead: Ahead::default() };
    lex_plain::<Count, Standard>(input, to, later, place, &crate::custom::ShapeSet::new(), &mut Count::default(), &mut Vec::new()).i
}

/// Whether a token that opens at `at`, or after one space there, reads bytes
/// before `at`. A path's slash, a single quote, a sign and the lead byte of the
/// minus sign read the byte before them. A number after a comma, with at most
/// one space between, reads the comma, which makes it a column and no latitude
/// ([`try_geo`]). A group in a list of hex digits, as `CD` in `AB:CD`, reads the
/// groups before it ([`goes_on_a_list`]).
///
/// A lex that starts there with those bytes gone reads the input's start, where
/// the lex of the whole input reads the bytes, so a part of an input is not cut
/// to begin at such a byte.
pub(crate) fn reads_back(input: &[u8], at: usize) -> bool {
    let Some(&b) = input.get(at) else {
        return false;
    };
    let in_a_list = |b: u8| b.is_ascii_hexdigit() || matches!(b, b':' | b'-');
    let before = input[..at].strip_suffix(b" ").unwrap_or(&input[..at]);
    matches!(b, b'/' | b'\'' | b'-' | b'+' | 0xE2)
        || ((b.is_ascii_digit() || b == b' ') && before.ends_with(b","))
        || (at > 0 && in_a_list(input[at - 1]) && in_a_list(b))
}

/// More separators than any recognizer reads across: a card's groups, a
/// phone number's, the double space of a syslog stamp. Past each one it
/// crosses, a recognizer reads to the next byte [`stops_recognizers`] names
/// at the furthest.
const SEPARATORS_READ: usize = 8;

/// Whether every recognizer that reads from a token's start stops at `b`,
/// unless it crosses `b` as one of a bounded number of separators: a URL ends
/// there, and every other recognizer's bytes are a subset of a URL's.
const fn stops_recognizers(b: u8) -> bool {
    ends_a_url(b)
}

/// How many of `toks`, the tokens a lex of `input` made from its first byte on
/// under `shapes`, which declare no kind fused from a pattern, a lex of any
/// longer input that begins with `input` makes alike, `blobs` being that
/// longer input's blob runs: the tokens before the first whose deciding reads
/// reach `input`'s end. Where shapes are declared, the lex tries each at every
/// start a blob does not cover, so every such token's reads reach at least
/// the longest shape's window from its start.
///
/// What deciding a token reads, by the branch of the lex that made it: a blob
/// from the table, through the run's end there, which can be past `input`'s
/// end where the lex cut the run short; a whitespace run, the byte after it; a quote,
/// what its string or char literal reads, which stops at the first newline
/// that no backslash or char literal carries over, and the bytes
/// [`char_literal_holds`] reads beside that newline; a byte no recognizer
/// opens at and no branch reads past, only itself; any other byte beyond
/// ASCII, its character; a plain word or number that its runs decide
/// ([`decided_by_its_runs`]), those runs, the bytes
/// [`refused_before_the_chain`] reads and the byte after the runs; and any
/// other start, past the [`SEPARATORS_READ`]th byte at or after it that
/// [`stops_recognizers`] names.
///
/// A kind declared from a pattern fuses the tokens its pattern matches over
/// that lex, its matches taken leftmost and apart, each reading no more
/// significant tokens than its pattern spans; so the fused tokens are settled
/// up to the start of the significant token that many back, summed over the
/// kinds, from where the unfused lex is settled. A kind whose pattern spans no
/// bounded number of tokens, or holds an anchor, leaves none settled.
pub(crate) fn settled_count(input: &[u8], toks: &[Token], blobs: &[(usize, usize)], shapes: &crate::custom::ShapeSet) -> usize {
    if shapes.pattern_kinds().is_empty() {
        return settled_unfused(input, toks, blobs, shapes);
    }
    let spans: Option<usize> = shapes
        .pattern_kinds()
        .iter()
        .map(|k| if k.pattern.holds_an_anchor() { None } else { k.pattern.tokens_read() })
        .sum();
    let Some(back) = spans else { return 0 };
    let n = input.len();
    let inside: Vec<(usize, usize)> = blobs.iter().take_while(|&&(start, _)| start < n).map(|&(start, end)| (start, end.min(n))).collect();
    let mut unfused = Vec::with_capacity(n / TOKEN_BYTES_ESTIMATE);
    lex_inner(input, &inside, shapes, &mut unfused, &mut Seams::default());
    let mut k = settled_unfused(input, &unfused, blobs, shapes);
    let mut stepped = 0;
    while k > 0 && stepped < back {
        k -= 1;
        stepped += usize::from(unfused[k].is_significant());
    }
    if stepped < back || k == 0 {
        return 0;
    }
    let frontier = unfused[k].start();
    toks.partition_point(|t| t.end() <= frontier)
}

/// [`settled_count`] for tokens no kind has fused.
fn settled_unfused(input: &[u8], toks: &[Token], blobs: &[(usize, usize)], shapes: &crate::custom::ShapeSet) -> usize {
    let n = input.len();
    let shape_window = shapes.shapes().iter().map(|s| s.window).max().unwrap_or(0);
    let mut blob = 0;
    // The positions of the stop bytes at or after the current token's start,
    // read forward once from `scanned`.
    let mut stops: std::collections::VecDeque<usize> = std::collections::VecDeque::with_capacity(SEPARATORS_READ);
    let mut scanned = 0;
    // The first newline at or after `newline_from` no string runs past.
    let mut newline: Option<usize> = None;
    let mut newline_from = 0;
    for (k, t) in toks.iter().enumerate() {
        let (start, end) = (t.start(), t.end());
        if end > n {
            return k;
        }
        while blob < blobs.len() && blobs[blob].1 <= start {
            blob += 1;
        }
        let reach = if blob < blobs.len() && blobs[blob].0 == start {
            blobs[blob].1.max(end)
        } else {
            let b = input[start];
            let by_branch = if b.is_ascii_whitespace() {
                end + 1
            } else if b == b'"' || b == b'\'' {
                if newline.is_none_or(|nl| nl <= start) {
                    let mut from = newline_from.max(start + 1);
                    newline = loop {
                        let Some(rel) = crate::byte_simd::find(&input[from.min(n)..], b"\n") else { break None };
                        let nl = from + rel;
                        if newline_breaks(input, nl) {
                            break Some(nl);
                        }
                        from = nl + 1;
                    };
                    newline_from = newline.map_or(n, |nl| nl + 1);
                }
                match newline {
                    Some(nl) => (nl + 3).max(start + 4),
                    None => return k,
                }
            } else if b < 0x80 && !typed_token_possible(b) {
                end
            } else if b >= 0x80 && b != 0xE2 && utf8_letter_at(input, start).is_none() {
                (start + 4).max(end)
            } else if b.is_ascii_alphanumeric() && decided_by_its_runs(input, start) {
                (end + 4).max(start + 6)
            } else {
                while stops.front().is_some_and(|&s| s < start) {
                    stops.pop_front();
                }
                scanned = scanned.max(start);
                while stops.len() < SEPARATORS_READ && scanned < n {
                    if stops_recognizers(input[scanned]) {
                        stops.push_back(scanned);
                    }
                    scanned += 1;
                }
                match stops.get(SEPARATORS_READ - 1) {
                    Some(&last) => last + 1,
                    None => return k,
                }
            };
            by_branch.max(start + shape_window)
        };
        if reach > n {
            return k;
        }
    }
    toks.len()
}

/// The strings of one scan, which comes to the quotes of an input in order.
///
/// The walk from a quote ends at the quote that closes the string, or at the
/// byte that shows that no string opened. Each quote of its kind before that
/// byte is one that a backslash escapes, and a walk from there takes the same
/// steps to the same byte. So the scan keeps what the last walk found, and
/// answers a quote inside it without a walk: a line of a thousand `\"` is read
/// once and not a thousand times.
#[derive(Clone, Copy, Default)]
pub(crate) struct Strings {
    double: Walk,
    single: Walk,
}

/// What the last walk from a quote found.
#[derive(Clone, Copy, Default)]
struct Walk {
    /// The byte the walk ended at: a quote of its kind before it has the same
    /// answer.
    to: usize,
    /// The byte just past the close, or `None` where no string opened.
    end: Option<usize>,
}

impl Strings {
    /// If a double-quoted string starts at byte `i`, return the byte just past
    /// its closing quote: the first unescaped quote after it on the same line.
    /// Inside the string a backslash escapes the byte after it, so an escaped
    /// quote does not close it and an escaped line ending, LF or CRLF,
    /// continues it onto the next line, as a C string continues. A newline
    /// reached first, or the input's end, means no string opened, and the quote
    /// is a plain byte.
    ///
    /// The string is held to its line so an odd quote cannot invert the reading
    /// of every line after it: a stray quote in a comment, a regular
    /// expression, a raw string of another syntax or a sentence costs the rest
    /// of its own line and no more. A multi-line string, a Python docstring
    /// among them, lexes as the tokens it holds, as a single-quoted string that
    /// runs past its line does.
    pub(crate) fn double(&mut self, input: &[u8], i: usize) -> Option<usize> {
        if input.get(i) != Some(&b'"') {
            return None;
        }
        if i >= self.double.to {
            let mut j = i + 1;
            let mut end = None;
            while j < input.len() {
                match input[j] {
                    b'\\' => j += escape_width(input, j),
                    b'"' => {
                        end = Some(j + 1);
                        break;
                    }
                    b'\n' => break,
                    _ => j += 1,
                }
            }
            self.double = Walk { to: j, end };
        }
        self.double.end
    }

    /// [`Strings::double`] read off `closes`, the double quotes and newlines of
    /// `input`, rather than walked to: the first of them after the opening quote
    /// that no backslash escapes decides, a quote closing the string and a
    /// newline leaving none, as the input's end does. A byte is escaped where an
    /// odd run of backslashes is directly before it, or before the CR of the
    /// CRLF whose LF it is, counted back no further than the opening quote,
    /// which is the walk's pairing read from the other end.
    ///
    /// The parallel lexer's and the byte routes' quote scans visit only a file's
    /// quote bytes, and a walk would cost them every byte of every string - on
    /// JSON, half the file. Reading the positions instead costs a string only
    /// the quotes and newlines inside it, its bytes classified a block at a
    /// time. Two searches per string, one for the close and one for a newline
    /// before it, measured 1.6 to 1.9 times as slow on 4 and 16 MB of
    /// configuration and data files, whose strings are short enough that a
    /// search's setup costs more than its speed saves. The lexer, which reads
    /// every byte of a string anyway, walks. A test holds the two to one answer
    /// at every double quote of real source.
    pub(crate) fn double_at(
        &mut self,
        input: &[u8],
        i: usize,
        closes: &mut crate::byte_simd::CloseOrNewlinePositions<'_>,
    ) -> Option<usize> {
        if input.get(i) != Some(&b'"') {
            return None;
        }
        if i >= self.double.to {
            let mut from = i + 1;
            self.double = loop {
                let Some(q) = closes.next_at_or_after(from) else {
                    break Walk { to: input.len(), end: None };
                };
                let at = if input[q] == b'\n' && q > i + 1 && input[q - 1] == b'\r' { q - 1 } else { q };
                let mut run = 0;
                while at - run > i + 1 && input[at - run - 1] == b'\\' {
                    run += 1;
                }
                if run % 2 == 0 {
                    break Walk { to: q, end: (input[q] == b'"').then_some(q + 1) };
                }
                from = q + 1;
            };
        }
        self.double.end
    }

    /// If a single-quoted string starts at byte `i`, return the byte just past
    /// its closing quote. The quote opens one only where no word byte precedes
    /// it, so the apostrophe of `don't`, the elision of `Γι' αυτό` and the foot
    /// mark of `5'10` open nothing; nor does a quote followed by one lowercase
    /// letter and whitespace, the article and elisions Afrikaans and Dutch write
    /// as `'n`, `'t`, `'s` and `'k`, while `'I was there,'` opens; nor does a
    /// quote beside another, the `''` of wiki markup and of an empty string. The
    /// first unescaped quote after it on the same line decides: it closes the
    /// string where no word byte follows it, and where one does nothing opened,
    /// since no language that writes such strings holds an unescaped quote
    /// inside one - so the second quote of `&'a str) -> &'a str` and of `'90s
    /// and '80s` leaves those without a string, while `'n 'massiewe aanval'`
    /// holds one string. A backslash escapes the byte after it, or
    /// the CRLF after it. An opener with no quote after it on its line -
    /// `'static` - is left to the ordinary paths.
    pub(crate) fn single(&mut self, input: &[u8], i: usize) -> Option<usize> {
        if input.get(i) != Some(&b'\'') || (i > 0 && joins_word(input[i - 1])) {
            return None;
        }
        if (i > 0 && input[i - 1] == b'\'') || input.get(i + 1) == Some(&b'\'') {
            return None;
        }
        if input.get(i + 1).is_some_and(u8::is_ascii_lowercase)
            && input.get(i + 2).is_none_or(|&c| c.is_ascii_whitespace())
        {
            return None;
        }
        if i >= self.single.to {
            let mut j = i + 1;
            let mut end = None;
            while j < input.len() {
                match input[j] {
                    b'\\' => j += escape_width(input, j),
                    b'\n' => break,
                    b'\'' => {
                        end = (!input.get(j + 1).is_some_and(|&c| joins_word(c))).then_some(j + 1);
                        break;
                    }
                    _ => j += 1,
                }
            }
            self.single = Walk { to: j, end };
        }
        self.single.end
    }
}

/// The end of the number that opens at the digit `input[start]`.
///
/// A plain number is digits, then a point and more digits where a digit
/// follows the point, and anything may follow it: `10M` is the number `10`
/// and the word `M`. A longer number - a `0x`, `0b` or `0o` prefix and digits
/// of that radix, a hexadecimal floating literal (`0x1.8p-1`), or decimal
/// digits with `_` before each further group of three, a fraction and an
/// exponent (`1_000.5e-3`) - is one number only where no letter, digit,
/// underscore or non-ASCII byte follows it, so `1e3` is one number and
/// `1e3a` is the number `1` and the word `e3a`. Where several readings fit,
/// the token is the longest: a hexadecimal floating literal reaches past the
/// `0x` number its digits begin.
fn scan_number(input: &[u8], start: usize) -> usize {
    let n = input.len();
    let mut plain = start + crate::byte_simd::digit_run(&input[start..]);
    if plain + 1 < n && input[plain] == b'.' && input[plain + 1].is_ascii_digit() {
        plain += 1 + crate::byte_simd::digit_run(&input[plain + 1..]);
    }
    match hex_float_end(input, start).or_else(|| radix_number_end(input, start)).or_else(|| decimal_number_end(input, start)) {
        Some(end) if end > plain => end,
        _ => plain,
    }
}

/// The end of a number that opens with a sign or a point at `i`, under a
/// profile with [`Profile::SIGNED_NUMBERS`]: a `-` or `+` followed by a number
/// [`scan_number`] reads or by a point and digits, or a point and digits on
/// their own. `None` where neither follows, so the byte is punctuation.
///
/// A number opening with a point takes its digits and nothing more: `.5.5` is
/// two numbers, which is how a minified path writes two coordinates.
fn signed_number_end(input: &[u8], i: usize) -> Option<usize> {
    let mut j = i;
    if matches!(input[j], b'-' | b'+') {
        j += 1;
    }
    match input.get(j) {
        Some(d) if d.is_ascii_digit() => Some(scan_number(input, j)),
        Some(b'.') if input.get(j + 1).is_some_and(u8::is_ascii_digit) => {
            Some(j + 1 + crate::byte_simd::digit_run(&input[j + 1..]))
        }
        _ => None,
    }
}

/// The end of a word whose run of ASCII word bytes stops at `i`, on a byte
/// past ASCII: each letter beyond ASCII from there joins the word. After a
/// letter, the letters beyond ASCII that follow it are read a window at a
/// time where their leads open blocks of letters, and the ASCII run is asked
/// for only where an ASCII word byte follows, since in text of multi-byte
/// letters the next byte is mostly another lead byte, where the run would
/// end at once. Kept out of line and cold, so the word loop's code over
/// ASCII text is the small test that leads here.
#[cold]
#[inline(never)]
fn word_end_past_ascii(input: &[u8], mut i: usize) -> usize {
    while let Some(len) = utf8_letter_at(input, i) {
        i += len;
        i += crate::byte_simd::letter_run(&input[i..]);
        if input.get(i).is_some_and(|&c| c == b'_' || c.is_ascii_alphanumeric()) {
            i += crate::byte_simd::word_run(&input[i..]);
        }
    }
    i
}

/// Whether an email address that has the word before `at` in its local part can
/// go on at `at`. Where the word has a letter `beyond` ASCII, an `@`, a sign of
/// a local part or a combining mark can follow it, and every byte beyond ASCII
/// can be a mark's. Where it has none, the mark is one for Latin letters,
/// `U+0300` to `U+036F`, whose first byte is `0xCC` or `0xCD`.
#[inline(always)]
fn address_goes_on(input: &[u8], at: usize, beyond: bool) -> bool {
    match input.get(at) {
        Some(b'@' | b'.' | b'%' | b'+' | b'-' | 0x80..) if beyond => true,
        Some(0xCC | 0xCD) => true,
        _ => false,
    }
}

/// The token at `start`, where the word from there to `end` can be in an email
/// address by [`address_goes_on`]: the address, the word, or the word as far as
/// an address that opens inside it. Kept out of line and cold, as
/// [`word_end_past_ascii`] is.
#[cold]
#[inline(never)]
fn address_or_word(input: &[u8], start: usize, end: usize, ahead: &mut Ahead) -> (TokenKind, usize) {
    if let Some(address) = try_email(input, start, ahead) {
        return (TokenKind::Email, address);
    }
    let cut = if start < ahead.address && ahead.address < end { ahead.address } else { end };
    (TokenKind::Word, cut)
}

/// The email address at `i`, where the ASCII word bytes from there end at
/// `word_end`, before a byte beyond ASCII. Read before the shapes that are
/// tried after the built-in kinds, as an address of ASCII letters is.
#[cold]
#[inline(never)]
fn address_before_shapes(input: &[u8], i: usize, word_end: usize, ahead: &mut Ahead) -> Option<(TokenKind, usize)> {
    let opens = is_word_byte(input[i]) || utf8_letter_at(input, i).is_some();
    if !opens || !matches!(input.get(word_end), Some(0x80..)) {
        return None;
    }
    try_email(input, i, ahead).map(|end| (TokenKind::Email, end))
}

/// The end of the word of letters starting at `i`, under a profile with
/// [`Profile::LETTER_WORDS`]: ASCII letters, `_` and multi-byte letters, with a
/// digit or anything else ending it.
fn letter_word_end(input: &[u8], mut i: usize) -> usize {
    while i < input.len() {
        let b = input[i];
        if b == b'_' || b.is_ascii_alphabetic() {
            i += 1;
        } else if let Some(len) = utf8_letter_at(input, i) {
            i += len;
        } else {
            break;
        }
    }
    i
}

/// A hex color as CSS writes one: `#` then three, four, six or eight hex
/// digits, not run into an adjacent letter, digit or `_`. The profiles that
/// leave the typed chain off still read this one kind, since a color's digits
/// lexed as numbers and words would be split at every letter.
fn css_color_end(input: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while j < input.len() && input[j].is_ascii_hexdigit() {
        j += 1;
    }
    if !matches!(j - (i + 1), 3 | 4 | 6 | 8) {
        return None;
    }
    if j < input.len() && (input[j].is_ascii_alphanumeric() || input[j] == b'_') {
        return None;
    }
    Some(j)
}

/// Whether a word cannot continue at `at`: the input ends there, or the byte
/// there is not a letter, a digit, `_` or a non-ASCII byte.
fn word_ends_at(input: &[u8], at: usize) -> bool {
    input.get(at).is_none_or(|&b| !(b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80))
}

/// The end of a `0x`, `0b` or `0o` number at `start`: the prefix, then
/// digits of its radix with one `_` allowed between two of them, and no
/// letter, digit, underscore or non-ASCII byte after. `None` where there is
/// no such number.
fn radix_number_end(input: &[u8], start: usize) -> Option<usize> {
    if input[start] != b'0' {
        return None;
    }
    let digit: fn(u8) -> bool = match input.get(start + 1)? {
        b'x' | b'X' => |b| b.is_ascii_hexdigit(),
        b'b' | b'B' => |b| matches!(b, b'0' | b'1'),
        b'o' | b'O' => |b| matches!(b, b'0'..=b'7'),
        _ => return None,
    };
    let mut i = start + 2;
    let mut digits = 0usize;
    loop {
        match input.get(i) {
            Some(&b) if digit(b) => {
                digits += 1;
                i += 1;
            }
            Some(&b'_') if digits > 0 && input.get(i + 1).is_some_and(|&b| digit(b)) => i += 1,
            _ => break,
        }
    }
    (digits > 0 && word_ends_at(input, i)).then_some(i)
}

/// The end of a hexadecimal floating literal at `start`, as C, Java and Go
/// write one: `0x` or `0X`, hex digits with a point among or after them or
/// before them all, at least one hex digit, one `_` allowed between two of
/// them, then `p` or `P`, a sign or none, and decimal digits (`0x1.8p-1`,
/// `0x1p10`, `0x.8p1`), with no letter, digit, underscore or non-ASCII byte
/// after it. `None` where there is no such number.
fn hex_float_end(input: &[u8], start: usize) -> Option<usize> {
    if input[start] != b'0' || !matches!(input.get(start + 1), Some(b'x' | b'X')) {
        return None;
    }
    // The hex digits from `i`, one `_` allowed between two of them: where
    // they end, and how many there are.
    let hex_run = |mut i: usize| {
        let mut digits = 0usize;
        loop {
            match input.get(i) {
                Some(b) if b.is_ascii_hexdigit() => {
                    digits += 1;
                    i += 1;
                }
                Some(&b'_') if digits > 0 && input.get(i + 1).is_some_and(u8::is_ascii_hexdigit) => i += 1,
                _ => return (i, digits),
            }
        }
    };
    let (mut i, mut digits) = hex_run(start + 2);
    if input.get(i) == Some(&b'.') {
        let (end, after) = hex_run(i + 1);
        i = end;
        digits += after;
    }
    if digits == 0 || !matches!(input.get(i), Some(b'p' | b'P')) {
        return None;
    }
    let mut j = i + 1;
    if matches!(input.get(j), Some(b'+' | b'-')) {
        j += 1;
    }
    let exponent = crate::byte_simd::digit_run(input.get(j..)?);
    (exponent > 0 && word_ends_at(input, j + exponent)).then_some(j + exponent)
}

/// The end of the longest decimal number at `start` that is longer than a
/// plain one - with `_` before each further group of exactly three digits,
/// with an exponent, or both - with no letter, digit, underscore or
/// non-ASCII byte after it. `None` where there is none.
fn decimal_number_end(input: &[u8], start: usize) -> Option<usize> {
    let digit_at = |at: usize| input.get(at).is_some_and(u8::is_ascii_digit);
    let mut i = start + crate::byte_simd::digit_run(&input[start..]);
    let mut grouped = false;
    let mut longest = None;
    while input.get(i) == Some(&b'_')
        && digit_at(i + 1)
        && digit_at(i + 2)
        && digit_at(i + 3)
        && !digit_at(i + 4)
    {
        i += 4;
        grouped = true;
    }
    if grouped && word_ends_at(input, i) {
        longest = Some(i);
    }
    if input.get(i) == Some(&b'.') && digit_at(i + 1) {
        i += 1 + crate::byte_simd::digit_run(&input[i + 1..]);
        if grouped && word_ends_at(input, i) {
            longest = Some(i);
        }
    }
    if matches!(input.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(input.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if digit_at(j) {
            j += crate::byte_simd::digit_run(&input[j..]);
            if word_ends_at(input, j) {
                longest = Some(j);
            }
        }
    }
    longest
}

fn open_bracket(b: u8) -> Option<BracketKind> {
    match b {
        b'(' => Some(BracketKind::Paren),
        b'[' => Some(BracketKind::Square),
        b'{' => Some(BracketKind::Brace),
        _ => None,
    }
}

fn close_bracket(b: u8) -> Option<BracketKind> {
    match b {
        b')' => Some(BracketKind::Paren),
        b']' => Some(BracketKind::Square),
        b'}' => Some(BracketKind::Brace),
        _ => None,
    }
}

/// The kind of the one-byte token a punctuation byte lexes as on its own: an
/// opening or closing bracket, else `Punct`.
pub(crate) fn punct_kind(b: u8) -> TokenKind {
    if let Some(bk) = open_bracket(b) {
        TokenKind::Open(bk)
    } else if let Some(bk) = close_bracket(b) {
        TokenKind::Close(bk)
    } else {
        TokenKind::Punct
    }
}

/// Whether any typed recognizer can begin with this byte.
///
/// The recognizers each check their own start byte, but reaching that check
/// costs a call, and the chain is run at every token start, so without this
/// an ordinary `=` or `;` would go through eighteen rejections before its own
/// one-line path. This is the same check as one table read.
///
/// The set is deliberately generous. Everything alphanumeric is in it, since
/// an email or a path or a hex-lettered digest may start there, and so are the
/// punctuation marks that anchor a recognizer: `+` a phone, `$` money, `#` a
/// hex color, `/` a path, `.` a relative path, `~` a path from the home folder,
/// `\` a UNC path, `-` a signed coordinate, `:` an IPv6 run, `_` an
/// identifier-ish local part. A byte outside it starts no typed token, so
/// skipping the chain there changes nothing.
const fn typed_token_possible(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(b, b'+' | b'$' | b'#' | b'/' | b'.' | b'-' | b':' | b'_' | b'~' | b'\\')
}

/// The shortest word run that can hold a typed token: the fourteen-byte
/// body of the shortest base64 blob, whose two bytes of `=` padding make the
/// sixteen it needs. A shorter run that opens with a letter or underscore and
/// that no byte after it joins to a typed token is a Word token whatever its
/// bytes; the byte route in `prefilter` answers such runs on that.
pub(crate) const TYPED_WORD_RUN: usize = 14;

/// What every recognizer begins by walking, walked once per token start.
///
/// Each recognizer scans the run of word bytes at the start and then asks
/// what follows it: a `:` after a scheme, an `@` after a mail local part,
/// a `.` after an octet. Over a plain identifier that is the same run walked
/// by every recognizer whose start byte allows it, and every one of them
/// then refuses. The run's end and the digit run's end, read once with the
/// SIMD classifier, let a recognizer be skipped when the byte after the run
/// is one it could never accept.
struct RunFacts {
    /// End of the `[A-Za-z0-9_]` run starting at the token start.
    word_end: usize,
    /// End of the ASCII digit run starting at the token start.
    digit_end: usize,
}

impl RunFacts {
    fn at(input: &[u8], i: usize) -> Self {
        let word_end = i + crate::byte_simd::word_run(&input[i..]);
        let mut digit_end = i;
        while digit_end < word_end && input[digit_end].is_ascii_digit() {
            digit_end += 1;
        }
        Self { word_end, digit_end }
    }
}

/// What one lex keeps of the walks that read past its cursor.
///
/// Some tokens show only at the far end of a run: an email address at its `@`,
/// a URL at its `://`. Where that byte is missing, each word of the run would
/// walk to the same end again, and the time of a long `a.a.a.a` would grow with
/// the square of its length. The cursor of a lex only moves forward, so a start
/// before one of these bytes is inside the run that was walked last, and the
/// run has the same answer for it.
#[derive(Clone, Copy, Default)]
struct Ahead {
    strings: Strings,
    /// No URL opens before this byte.
    url: usize,
    /// No email address opens before this byte.
    email: usize,
    /// Where an email address opens that was found from a start before it. A
    /// word that reaches past this byte ends there, as `联系` does in
    /// `联系ann@example.com`.
    address: usize,
    /// No JWT opens before this byte.
    jwt: usize,
    /// No version has a suffix that opens before this byte.
    suffix: usize,
    /// The end of the run of base64 characters that was walked last. Whether a
    /// start in it opens a token depends on the length from there, so only the
    /// end is kept.
    base64: usize,
}

impl Ahead {
    /// [`try_base64`] at `i`, the end of the run walked to once for all the
    /// starts in it.
    fn base64(&mut self, input: &[u8], i: usize) -> Option<usize> {
        if i >= self.base64 {
            self.base64 = base64_run_end(input, i);
        }
        base64_end(input, i, self.base64)
    }
}

/// Recognize a typed token at `i`, also returning the end of the word run
/// there so the word branch that follows a refusal does not walk it again.
///
/// Most token starts are a plain word or a plain number, where every gate
/// of the chain is false: a word run under fourteen bytes that no joining
/// byte follows and that does not open a JWT header, or a bare digit run
/// under thirteen digits that no joining byte follows and that is not a
/// four-digit group before a space. Such a start is refused here, inside the
/// lexer loop this is inlined into, without entering the chain's frame. Where
/// a letter beyond ASCII continues such a word, the word branch reads the email
/// address that can open there ([`address_or_word`]).
#[inline(always)]
fn try_typed_token(input: &[u8], i: usize, ahead: &mut Ahead) -> (Option<(TokenKind, usize)>, usize) {
    let facts = RunFacts::at(input, i);
    if refused_before_the_chain(input, i, &facts) {
        return (None, facts.word_end);
    }
    (try_typed_token_chain(input, i, Some(&facts), ahead), facts.word_end)
}

/// Whether the start at `i`, whose runs are `facts`, is a plain word or a
/// plain number, which no recognizer in the chain can take: a word run under
/// [`TYPED_WORD_RUN`] bytes that no joining byte follows, does not open a JWT
/// header and is no syslog month, or a digit run under thirteen digits that
/// no joining byte, byte beyond ASCII or unit symbol follows and that is not
/// a four-digit group before a space. Reads the runs, the two bytes after
/// them and at most six bytes from `i`.
#[inline(always)]
fn refused_before_the_chain(input: &[u8], i: usize, facts: &RunFacts) -> bool {
    let b = input[i];
    let run = facts.word_end - i;
    let after = input.get(facts.word_end).copied();
    let joined = matches!(after, Some(b':' | b'+' | b'.' | b'-' | b'@' | b'%' | b'/'));
    let plain_word = b.is_ascii_alphabetic()
        && !joined
        && run < TYPED_WORD_RUN
        && !(b == b'e' && input[i..].starts_with(b"eyJ"))
        && !(run == 3 && after == Some(b' ') && syslog_head(input, i));
    // A digit run a space then a unit symbol could follow, or a byte beyond
    // ASCII (a degree sign, a micro sign, a no-break space), may open a
    // quantity, so those enter the chain.
    let plain_number = b.is_ascii_digit()
        && !joined
        && facts.digit_end == facts.word_end
        && run < 13
        && !(run == 4 && after == Some(b' '))
        && !after.is_some_and(|c| c >= 0x80)
        && !(after == Some(b' ')
            && crate::quantity::opens_a_symbol(input.get(facts.word_end + 1).copied()));
    plain_word || plain_number
}

/// Whether the runs at `start`, a letter or a digit, decide the token there:
/// the chain is not entered, and no byte beyond ASCII follows them. A letter
/// there continues the word, and the word can open an email address, whose
/// `@` is further on.
fn decided_by_its_runs(input: &[u8], start: usize) -> bool {
    let facts = RunFacts::at(input, start);
    refused_before_the_chain(input, start, &facts) && !matches!(input.get(facts.word_end), Some(0x80..))
}

/// The recognizer chain, most distinctive first: each recognizer checks its
/// start byte and returns `None` cheaply when the span is not its shape, so an
/// ordinary number or word falls through to the default classifier. With
/// `facts`, a recognizer is called only where the bytes after the runs leave
/// it a way to succeed; without, every recognizer its start byte allows is
/// called. The two must agree everywhere, which is what the gate test checks,
/// and so must a chain with what `ahead` keeps and one with nothing in it.
/// Kept out of line: its frame holds every recognizer's locals, and the plain
/// starts [`try_typed_token`] refuses never enter it.
#[inline(never)]
fn try_typed_token_chain(
    input: &[u8],
    i: usize,
    facts: Option<&RunFacts>,
    ahead: &mut Ahead,
) -> Option<(TokenKind, usize)> {
    // Each recognizer already refuses a start byte it cannot begin with, but
    // reaching that refusal costs a call, and the chain runs at every token
    // start. These are the same refusals hoisted to three flags computed once,
    // so a call is made only where it could succeed. The order is untouched,
    // because it is precedence - a MAC must be tried before an IPv6 address,
    // a CIDR block before a bare IPv4 - and a guard only ever skips a call
    // that would have returned nothing.
    //
    // The run facts sharpen each guard from the start byte to the byte after
    // the run. Every gate is a condition the recognizer's own success
    // implies, so a recognizer that would have matched is always called;
    // over a plain identifier none of them is.
    let b = input[i];
    let digit = b.is_ascii_digit();
    let alpha = b.is_ascii_alphabetic();
    let hex = b.is_ascii_hexdigit();
    let gate = |ok: &dyn Fn(&RunFacts) -> bool| facts.is_none_or(ok);
    let after_word = |f: &RunFacts| input.get(f.word_end).copied();
    let after_digits = |f: &RunFacts| input.get(f.digit_end).copied();

    // A scheme is letters, digits and `+.-`, then `://`, so the word run ends
    // at the colon or at one of those three.
    if alpha
        && gate(&|f| matches!(after_word(f), Some(b':' | b'+' | b'.' | b'-')))
        && let Some(end) = try_url(input, i, &mut ahead.url)
    {
        return Some((TokenKind::Url, end));
    }
    // A JWT is anchored by its `eyJ` header prefix, so it never steals a plain
    // dotted identifier.
    if b == b'e' && let Some(end) = try_jwt(input, i, &mut ahead.jwt) {
        return Some((TokenKind::Jwt, end));
    }
    // Anchored by a leading `+`, so it never steals a bare number.
    if b == b'+' && let Some(end) = try_phone(input, i) {
        return Some((TokenKind::Phone, end));
    }
    // The same number written nationally: an area code, or a `1`, then a
    // hyphen.
    if digit
        && gate(&|f| {
            (f.word_end - i == 3 || (f.word_end - i == 1 && b == b'1'))
                && after_word(f) == Some(b'-')
        })
        && let Some(end) = try_nanp(input, i)
    {
        return Some((TokenKind::Phone, end));
    }
    // UUID and MAC before IPv6, CIDR before IPv4: the more specific shape
    // wins, so a hex-lettered MAC is not swallowed as an IPv6 address and a
    // `/prefix` block stays one token. A UUID's first group is eight hex
    // digits then a dash; a MAC's is two then a separator.
    if hex
        && gate(&|f| f.word_end - i == 8 && after_word(f) == Some(b'-'))
        && let Some(end) = try_uuid(input, i)
    {
        return Some((TokenKind::Uuid, end));
    }
    if hex
        && gate(&|f| f.word_end - i == 2 && matches!(after_word(f), Some(b':' | b'-')))
        && let Some(end) = try_mac(input, i)
    {
        return Some((TokenKind::Mac, end));
    }
    // A hash digest is a dashless fixed-length hex run, so it never collides
    // with the dash-bearing UUID/MAC above; the run is the whole word.
    if hex && gate(&|f| matches!(f.word_end - i, 32 | 40 | 64)) && let Some(end) = try_hash(input, i) {
        return Some((TokenKind::HashDigest, end));
    }
    // A hex run of any other length from 32 up: a key, a dump, a digest of
    // another size. The hash lengths above are taken first.
    if hex && gate(&|f| f.word_end - i >= 32) && let Some(end) = try_hex(input, i) {
        return Some((TokenKind::Hex, end));
    }
    // An address opens with an octet of up to three digits then a dot.
    let octet_then_dot = |f: &RunFacts| f.word_end - i <= 3 && after_word(f) == Some(b'.');
    if digit && gate(&octet_then_dot) && let Some(end) = try_cidr(input, i) {
        return Some((TokenKind::Cidr, end));
    }
    // A local part has word bytes, `.%+-` and letters beyond ASCII before
    // its `@`.
    if (alpha || digit || b == b'_')
        && gate(&|f| matches!(after_word(f), Some(b'@' | b'.' | b'%' | b'+' | b'-' | 0x80..)))
        && let Some(end) = try_email(input, i, ahead)
    {
        return Some((TokenKind::Email, end));
    }
    // Hex groups and colons: from a hex start the word run ends at a colon.
    if (hex || b == b':')
        && gate(&|f| b == b':' || after_word(f) == Some(b':'))
        && let Some(end) = try_ipv6(input, i)
    {
        return Some((TokenKind::Ip, end));
    }
    if digit && gate(&octet_then_dot) && let Some(end) = try_ipv4(input, i) {
        return Some((TokenKind::Ip, end));
    }
    // 13-19 digits, contiguous or in an issuer's grouping, opening with a
    // prefix a card network issues at that length and passing Luhn: a card,
    // not a number. Contiguous, the run is at least thirteen long;
    // grouped, the first group is four digits and a space or a hyphen
    // follows it.
    if digit
        && gate(&|f| {
            f.word_end - i >= 13
                || (f.word_end - i == 4 && matches!(after_word(f), Some(b' ' | b'-')))
        })
        && let Some(end) = try_creditcard(input, i)
    {
        return Some((TokenKind::CreditCard, end));
    }
    // A lat,long pair with in-range decimals; the comma and ranges keep an
    // integer pair from being a coordinate. The latitude needs a fractional
    // part, so from a digit the digits end at a dot.
    if (digit || b == b'-')
        && gate(&|f| b == b'-' || after_digits(f) == Some(b'.'))
        && let Some(end) = try_geo(input, i)
    {
        return Some((TokenKind::Geo, end));
    }
    if b == b'$' && let Some(end) = try_money(input, i) {
        return Some((TokenKind::Money, end));
    }
    // Semver reads exactly three dotted numeric parts, so it never steals a
    // four-part IPv4 address (which the IPv4 recognizer above already took).
    // The first part, `v`-prefixed or not, is the word run and ends at a dot.
    if (digit || b == b'v' || b == b'V')
        && gate(&|f| after_word(f) == Some(b'.'))
        && let Some(end) = try_semver(input, i, &mut ahead.suffix)
    {
        return Some((TokenKind::Version, end));
    }
    // Byte-size (ends in a B unit) and percent (ends in %) before the plain
    // number branch fuses them, and after semver/IP so a dotted address wins.
    // A unit is letters, so the digits end inside the word run or at the
    // decimal point; a percent sign or the decimal point ends the digits.
    let digits_then_unit = |f: &RunFacts| f.digit_end < f.word_end || after_digits(f) == Some(b'.');
    if digit && gate(&digits_then_unit) && let Some(end) = try_bytesize(input, i) {
        return Some((TokenKind::ByteSize, end));
    }
    if digit
        && gate(&|f| matches!(after_digits(f), Some(b'.' | b'%')))
        && let Some(end) = try_percent(input, i)
    {
        return Some((TokenKind::Percent, end));
    }
    if digit && gate(&digits_then_unit) && let Some(end) = try_duration(input, i) {
        return Some((TokenKind::Duration, end));
    }
    // A quantity: digits, or a sign then digits, then a unit symbol attached
    // or one separator away. After the digits comes a letter, a byte of a
    // non-ASCII symbol, `%`, a decimal point or a space; from a sign the
    // digits are past the start and the run facts say nothing.
    if (digit || b == b'-' || b == b'+')
        && gate(&|f| {
            !digit
                || matches!(after_digits(f), Some(c) if c.is_ascii_alphabetic() || c >= 0x80 || matches!(c, b'%' | b'.' | b' '))
        })
        && let Some(end) = crate::quantity::recognize(input, i)
    {
        return Some((TokenKind::Quantity, end));
    }
    if b == b'#' && let Some(end) = try_hexcolor(input, i) {
        return Some((TokenKind::HexColor, end));
    }
    // From a letter the only path form is a drive letter then a colon.
    if (alpha || b == b'/' || b == b'.' || b == b'~' || b == b'\\')
        && gate(&|f| !alpha || (f.word_end - i == 1 && after_word(f) == Some(b':')))
        && let Some(end) = try_path(input, i)
    {
        return Some((TokenKind::Path, end));
    }
    // Base64 is greedy over alnum, so it runs late - the specific recognizers
    // above win first, and it catches the leftover base64-shaped runs that the
    // entropy blob gate did not already collapse. Its body is at least
    // fourteen bytes when it is inside the word run, and continues past
    // the run only through `+` or `/`.
    if gate(&|f| f.word_end - i >= TYPED_WORD_RUN || matches!(after_word(f), Some(b'+' | b'/')))
        && let Some(end) = ahead.base64(input, i)
    {
        return Some((TokenKind::Base64, end));
    }
    // A date's year ends at a dash and a time's hour at a colon; an Apache
    // day ends at a slash; a syslog month is three letters then a space.
    if gate(&|f| {
        (digit && matches!(after_word(f), Some(b'-' | b':' | b'/')))
            || (alpha && f.word_end - i == 3 && after_word(f) == Some(b' '))
    }) && let Some(end) = try_timestamp(input, i)
    {
        return Some((TokenKind::Timestamp, end));
    }
    None
}

/// A JSON Web Token: three `.`-separated base64url segments, the last of them
/// empty where the token has no signature (RFC 7519 section 6.1). Anchored by
/// the `eyJ` header prefix (the base64url of a JSON object's `{"`), which every
/// JWT carries and which makes a false positive essentially impossible.
///
/// What follows the header does not depend on where in it the walk starts, so a
/// header with no token refuses every start in it: `none_before` is its end.
fn try_jwt(input: &[u8], i: usize, none_before: &mut usize) -> Option<usize> {
    if i < *none_before || !input[i..].starts_with(b"eyJ") {
        return None;
    }
    let is_b64url = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    let segment_end = |j: usize| j + input[j..].iter().take_while(|&b| is_b64url(b)).count();
    let dot_at = |j: usize| input.get(j) == Some(&b'.');
    let header = segment_end(i);
    if dot_at(header) {
        let payload = segment_end(header + 1);
        if payload > header + 1 && dot_at(payload) {
            return Some(segment_end(payload + 1));
        }
    }
    *none_before = header;
    None
}

/// The group lengths a grouped card number is printed in, longest first so
/// a nineteen-digit card is not cut at sixteen: `4-4-4-4-3` (nineteen
/// digits), `4-4-4-4` (sixteen), `4-6-5` (fifteen) and `4-6-4` (fourteen).
const CARD_LAYOUTS: [&[usize]; 4] = [&[4, 4, 4, 4, 3], &[4, 4, 4, 4], &[4, 6, 5], &[4, 6, 4]];

/// The most digits a fixed layout reads: a nineteen-digit card.
const DIGITS_MAX: usize = 19;

/// Digit values in a fixed buffer of [`DIGITS_MAX`].
struct Digits {
    buf: [u8; DIGITS_MAX],
    len: usize,
}

impl Digits {
    fn as_slice(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

/// The digits of exactly the group lengths in `widths`, joined by `sep`,
/// read from `i`, with the end offset. `None` when the bytes there are not
/// that shape: a group of a different length, or a missing separator, ends
/// the read. The caller checks what follows the last group. The
/// widths sum to at most [`DIGITS_MAX`].
fn fixed_groups(input: &[u8], i: usize, widths: &[usize], sep: u8) -> Option<(Digits, usize)> {
    assert!(
        widths.iter().sum::<usize>() <= DIGITS_MAX,
        "a fixed layout holds at most {} digits",
        DIGITS_MAX
    );
    let mut digits = Digits { buf: [0; DIGITS_MAX], len: 0 };
    let mut j = i;
    for (k, &len) in widths.iter().enumerate() {
        if k > 0 {
            if input.get(j) != Some(&sep) {
                return None;
            }
            j += 1;
        }
        let start = j;
        while j - start < len && input.get(j).is_some_and(u8::is_ascii_digit) {
            digits.buf[digits.len] = input[j] - b'0';
            digits.len += 1;
            j += 1;
        }
        if j - start != len || input.get(j).is_some_and(u8::is_ascii_digit) {
            return None;
        }
    }
    Some((digits, j))
}

/// A run of digit groups joined by single separators, read from `i`.
struct DigitRun {
    /// Every digit's value, groups concatenated.
    digits: Vec<u8>,
    /// The length of each group.
    groups: Vec<usize>,
    /// The separator before each group after the first.
    seps: Vec<u8>,
    /// The offset just past the run.
    end: usize,
}

/// The run of digit groups at `i`, joined by single spaces, hyphens or
/// dots; `None` when there is no digit there. A separator not followed by a
/// digit ends the run.
fn digit_run(input: &[u8], i: usize) -> Option<DigitRun> {
    if !input.get(i).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let mut run = DigitRun { digits: Vec::new(), groups: Vec::new(), seps: Vec::new(), end: i };
    loop {
        let start = run.end;
        while run.end < input.len() && input[run.end].is_ascii_digit() {
            run.digits.push(input[run.end] - b'0');
            run.end += 1;
        }
        run.groups.push(run.end - start);
        let Some(&c) = input.get(run.end) else { break };
        if !matches!(c, b' ' | b'-' | b'.')
            || !input.get(run.end + 1).is_some_and(u8::is_ascii_digit)
        {
            break;
        }
        run.seps.push(c);
        run.end += 1;
    }
    Some(run)
}

/// The number of leading digits forming an assigned ITU-T E.164 country
/// calling code, or `None` when the digits open with none.
///
/// The assigned codes are a prefix code, so the length is unambiguous:
/// zones 1 and 7 are one digit, the codes listed here are two, and every
/// other assigned code is three, which is taken on length rather than from
/// a list so a code assigned later still reads as one. Zero opens no code: it
/// is the trunk prefix a national number drops.
pub(crate) fn country_code_len(digits: &[u8]) -> Option<usize> {
    const TWO_DIGIT: [u8; 44] = [
        20, 27, 30, 31, 32, 33, 34, 36, 39, 40, 41, 43, 44, 45, 46, 47, 48, 49, 51, 52, 53, 54,
        55, 56, 57, 58, 60, 61, 62, 63, 64, 65, 66, 81, 82, 84, 86, 90, 91, 92, 93, 94, 95, 98,
    ];
    match digits {
        [0, ..] => None,
        [1, ..] | [7, ..] => Some(1),
        [a, b, ..] if TWO_DIGIT.contains(&(*a * 10 + *b)) => Some(2),
        [_, _, _, ..] => Some(3),
        _ => None,
    }
}

/// A payment-card number: 13-19 digits, contiguous or grouped in one of
/// [`CARD_LAYOUTS`] with one separator throughout, a space or a hyphen, that
/// open with a prefix a card network issues, at a length that network
/// issues, and pass the Luhn checksum.
///
/// Luhn alone passes about a tenth of arbitrary digit runs, so the network
/// and the layout are gates beside it: an epoch time in milliseconds or a
/// long id opening with a prefix no network issues is the number it looks
/// like, separate numbers in any other layout stay those numbers, and a card
/// followed by a number is the card and then the number. Groups laid out as
/// a card, opening as one and passing Luhn are read as one whatever they
/// meant, there being nothing in the bytes to separate them.
fn try_creditcard(input: &[u8], i: usize) -> Option<usize> {
    let mut first = i;
    while first < input.len() && input[first].is_ascii_digit() {
        first += 1;
    }
    // A run continuing into a letter is part of a longer token.
    let ends_cleanly = |end: usize| !input.get(end).is_some_and(|b| b.is_ascii_alphabetic());
    // Contiguous: thirteen to nineteen digits.
    if (13..=19).contains(&(first - i)) {
        let mut digits = Digits { buf: [0; DIGITS_MAX], len: first - i };
        for (d, &b) in digits.buf.iter_mut().zip(&input[i..first]) {
            *d = b - b'0';
        }
        return (ends_cleanly(first) && issued(digits.as_slice()) && luhn_ok(digits.as_slice())).then_some(first);
    }
    // Grouped: one of the layouts, with one separator throughout.
    for layout in CARD_LAYOUTS {
        for &sep in b" -" {
            if let Some((digits, end)) = fixed_groups(input, i, layout, sep)
                && ends_cleanly(end)
                && issued(digits.as_slice())
                && luhn_ok(digits.as_slice())
            {
                return Some(end);
            }
        }
    }
    None
}

/// Whether a card network issues numbers opening with these digit values at
/// their length.
fn issued(digits: &[u8]) -> bool {
    crate::checksum::card_network(digits).is_some_and(|(_, lengths)| lengths.contains(&digits.len()))
}

/// The Luhn (mod-10) checksum over decimal digits, most-significant first.
fn luhn_ok(digits: &[u8]) -> bool {
    crate::checksum::luhn_values(digits)
}

/// A base64 / base64url blob: a `[A-Za-z0-9+/]` run whose length (with any `=`
/// padding) is a multiple of four and at least 16, and which carries a
/// base64-only char (`+` `/` `=`) or a mix of a digit with both cases - so a
/// plain word or a camelCase identifier is not read as base64.
pub(crate) fn try_base64(input: &[u8], i: usize) -> Option<usize> {
    base64_end(input, i, base64_run_end(input, i))
}

/// The end of the run of `[A-Za-z0-9+/]` from `i` on.
fn base64_run_end(input: &[u8], i: usize) -> usize {
    i + input[i..].iter().take_while(|&&b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')).count()
}

/// The end of the token that [`try_base64`] reads at `i`, a start in a run that
/// ends at `body`.
fn base64_end(input: &[u8], i: usize, body: usize) -> Option<usize> {
    let mut j = body;
    let mut pad = 0;
    while j < input.len() && input[j] == b'=' && pad < 2 {
        j += 1;
        pad += 1;
    }
    let len = j - i;
    if len < 16 || !len.is_multiple_of(4) {
        return None;
    }
    // Do not stop mid-token: the next byte must be a boundary.
    if input.get(j).is_some_and(|&b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')) {
        return None;
    }
    let s = &input[i..body];
    let special = pad > 0 || s.iter().any(|&b| matches!(b, b'+' | b'/'));
    let diverse = s.iter().any(u8::is_ascii_digit)
        && s.iter().any(u8::is_ascii_uppercase)
        && s.iter().any(u8::is_ascii_lowercase);
    (special || diverse).then_some(j)
}

/// The fractional digits a decimal degree needs before it names a point
/// rather than a region. A ten-thousandth of a degree is about eleven
/// meters, the width of a building; above that a pair could as well be two
/// measurements.
const GEO_MIN_FRACTION: usize = 4;

/// A decimal-degree coordinate `lat,long`: two signed decimals separated by
/// a comma and an optional space, with lat in -90..90 and long in
/// -180..180.
///
/// Two further gates keep a row of figures from reading as a pair. The
/// comma-separated run is exactly two members, so a comma directly before
/// the first, or a comma and a third number after the second, makes it a
/// row of columns. And each part carries [`GEO_MIN_FRACTION`] fractional
/// digits.
fn try_geo(input: &[u8], i: usize) -> Option<usize> {
    // A comma just before, over at most one literal space, puts this inside
    // a longer run. Only a space is stepped over, never a newline, and no part
    // of an input that is lexed alone begins at such a number on its line
    // ([`reads_back`] and the parallel lexer's cuts), so a part reads this as
    // the whole input does.
    let before = input[..i].strip_suffix(b" ").unwrap_or(&input[..i]);
    if before.ends_with(b",") {
        return None;
    }
    let (lat, lat_frac, a) = signed_decimal(input, i)?;
    let mut j = a;
    if input.get(j) != Some(&b',') {
        return None;
    }
    j += 1;
    if input.get(j) == Some(&b' ') {
        j += 1;
    }
    let (long, long_frac, b) = signed_decimal(input, j)?;
    if input.get(b).is_some_and(|&c| c.is_ascii_alphanumeric()) {
        return None;
    }
    // A third column after the pair.
    let mut k = b;
    if input.get(k) == Some(&b',') {
        k += 1;
        if input.get(k) == Some(&b' ') {
            k += 1;
        }
        if matches!(input.get(k), Some(b'-' | b'+')) || input.get(k).is_some_and(u8::is_ascii_digit)
        {
            return None;
        }
    }
    if lat_frac < GEO_MIN_FRACTION || long_frac < GEO_MIN_FRACTION {
        return None;
    }
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&long)).then_some(b)
}

/// A signed decimal that requires a fractional part (a `.`), returning the
/// value, how many fractional digits it carries, and the end offset. Used by
/// the geo recognizer to reject bare integers and coarse pairs.
///
/// The digits are accumulated rather than parsed, so the read is total: the
/// value serves a range comparison, for which the last place of a long
/// fraction does not matter.
fn signed_decimal(input: &[u8], i: usize) -> Option<(f64, usize, usize)> {
    let mut j = i;
    let negative = input.get(j) == Some(&b'-');
    if matches!(input.get(j), Some(b'-' | b'+')) {
        j += 1;
    }
    let int_start = j;
    let mut value = 0.0f64;
    while j < input.len() && input[j].is_ascii_digit() {
        value = value * 10.0 + f64::from(input[j] - b'0');
        j += 1;
    }
    if j == int_start || input.get(j) != Some(&b'.') {
        return None;
    }
    j += 1;
    let frac_start = j;
    let mut place = 1.0f64;
    while j < input.len() && input[j].is_ascii_digit() {
        place /= 10.0;
        value += f64::from(input[j] - b'0') * place;
        j += 1;
    }
    if j == frac_start {
        return None;
    }
    Some((if negative { -value } else { value }, j - frac_start, j))
}

/// A telephone number in international form: `+`, an ITU-T E.164 country
/// calling code, then the national number, 7 to 15 digits in all, which is
/// E.164's maximum, written in one group or in groups joined by single
/// spaces, hyphens or dots.
///
/// The `+` alone is not marker enough - any signed number followed by
/// figures would fuse - so three properties of the standard decide it. The
/// digits open with an assigned country code, and the first group holds the
/// whole of it, since a code is not written across a separator. A dot
/// separates only where every separator is a dot, a lone dot between digits
/// being a decimal point. And a number under code 1 is a North American
/// plan number, which is fixed at ten national digits.
fn try_phone(input: &[u8], i: usize) -> Option<usize> {
    if input.get(i) != Some(&b'+') {
        return None;
    }
    let run = digit_run(input, i + 1)?;
    if !(7..=15).contains(&run.digits.len()) {
        return None;
    }
    if run.seps.contains(&b'.') && !run.seps.iter().all(|s| *s == b'.') {
        return None;
    }
    let code = country_code_len(&run.digits)?;
    if run.groups[0] < code || (code == 1 && run.digits.len() != 11) {
        return None;
    }
    Some(run.end)
}

/// A North American Numbering Plan number written nationally:
/// `NPA-NXX-XXXX`, optionally prefixed `1-`, joined by hyphens.
///
/// The area code and the central-office code each open with a digit in
/// 2..=9 and neither is an N11 service code; that structure is the marker,
/// a national number carrying no `+`. A space-separated or unbroken
/// ten-digit run carries no marker at all and stays the figures it looks
/// like.
fn try_nanp(input: &[u8], i: usize) -> Option<usize> {
    let (digits, end) = fixed_groups(input, i, &[3, 3, 4], b'-')
        .or_else(|| fixed_groups(input, i, &[1, 3, 3, 4], b'-').filter(|(d, _)| d.as_slice()[0] == 1))?;
    let plan = &digits.as_slice()[digits.len - 10..];
    let assignable = |g: &[u8]| (2..=9).contains(&g[0]) && !(g[1] == 1 && g[2] == 1);
    if !assignable(&plan[..3]) || !assignable(&plan[3..6]) {
        return None;
    }
    if input.get(end).is_some_and(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some(end)
}

/// Whether the byte at `j` joins the token before it to more of that token:
/// `sep` holds of it and a letter or digit comes next. A separator with nothing
/// to join is the text's punctuation, as the dot ending a sentence is.
fn joins_on(input: &[u8], j: usize, sep: impl Fn(u8) -> bool) -> bool {
    input.get(j).is_some_and(|&b| sep(b)) && input.get(j + 1).is_some_and(u8::is_ascii_alphanumeric)
}

/// How much of `body`, a URL's bytes after its `://`, belongs to the URL: all
/// of it but the punctuation closing the text around it, a run of `.` `,` `;`
/// `:` `!` `?` and backticks, and of closing brackets more than the URL opens.
/// So `(https://a.com/x).` keeps `https://a.com/x`, and a closing bracket the
/// URL opened stays, as in `https://a.com/x_(y)`.
fn url_kept(body: &[u8]) -> usize {
    let closes = |b: u8| matches!(b, b'.' | b',' | b';' | b':' | b'!' | b'?' | b'`' | b')' | b']' | b'}');
    if !body.last().copied().is_some_and(closes) {
        return body.len();
    }
    let unmatched = |open: u8, close: u8| {
        let count = |b: u8| crate::byte_simd::count_byte(body, b);
        count(close).saturating_sub(count(open))
    };
    let (mut round, mut square, mut curly) = (unmatched(b'(', b')'), unmatched(b'[', b']'), unmatched(b'{', b'}'));
    let mut end = body.len();
    while end > 0 {
        let left = match body[end - 1] {
            b'.' | b',' | b';' | b':' | b'!' | b'?' | b'`' => {
                end -= 1;
                continue;
            }
            b')' => &mut round,
            b']' => &mut square,
            b'}' => &mut curly,
            _ => break,
        };
        if *left == 0 {
            break;
        }
        *left -= 1;
        end -= 1;
    }
    end
}

/// Whether a URL's body ends at `b`, which is not part of it: a space or a
/// control byte, such as a newline or the NUL between two strings of a program,
/// a double quote or an angle bracket.
pub(crate) const fn ends_a_url(b: u8) -> bool {
    b.is_ascii_control() || matches!(b, b' ' | b'"' | b'<' | b'>')
}

/// `scheme://rest`, where `rest` runs to the next byte that [`ends_a_url`]
/// names, less the punctuation [`url_kept`] leaves out.
///
/// What follows the scheme does not depend on where in it the walk starts, so a
/// scheme with no URL refuses every start in it: `none_before` is its end.
fn try_url(input: &[u8], i: usize, none_before: &mut usize) -> Option<usize> {
    if i < *none_before || !input.get(i).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let scheme = i + input[i..].iter().take_while(|&&b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')).count();
    if input[scheme..].starts_with(b"://") {
        let body = scheme + 3;
        let end = body + input[body..].iter().take_while(|&&b| !ends_a_url(b)).count();
        let kept = url_kept(&input[body..end]);
        if kept > 0 {
            return Some(body + kept);
        }
    }
    *none_before = scheme;
    None
}

/// `local@domain.tld`, with letters of any script (RFC 6531 and RFC 5890) and a
/// top-level domain of two letters or more. A dot or a hyphen after the domain
/// is the text's, as the dot ending a sentence is.
///
/// A text in another script directly before or after an address is not a part
/// of it: `联系ann@example.com谢谢` has the address `ann@example.com`. Where the
/// address opens after `i`, there is none at `i`, and `ahead` keeps where it
/// opens.
///
/// What follows the local part does not depend on where in it the walk starts,
/// so a local part with no address refuses every start in it: `ahead` keeps its
/// end.
fn try_email(input: &[u8], i: usize, ahead: &mut Ahead) -> Option<usize> {
    if i < ahead.email {
        return None;
    }
    let ascii = i + input[i..].iter().take_while(|&&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')).count();
    let local = match input.get(ascii) {
        Some(0x80..) => local_part(input, i),
        _ => LocalPart { start: i, end: ascii, tail: None },
    };
    let end = if local.end > i && input.get(local.end) == Some(&b'@') { domain_end(input, local.end + 1) } else { None };
    let Some(end) = end else {
        ahead.email = local.end;
        return None;
    };
    let opens = local.opens(input, &input[local.end + 1..end]);
    if opens == i {
        return Some(end);
    }
    ahead.email = opens;
    ahead.address = opens;
    None
}

/// The scripts that the email recognizer tells apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    /// Latin, with the letters of ASCII.
    Latin,
    /// A script with no space between two words, such as Chinese, Japanese and
    /// Thai, or Korean, whose endings follow a foreign word with no space.
    Unspaced,
    /// Every other script.
    Spaced,
}

impl Script {
    /// The script of the letter `c`. `None` for a digit, a sign and a combining
    /// mark, which are written with the letters of any script.
    fn of(c: char) -> Option<Self> {
        if c.is_ascii() {
            return c.is_ascii_alphabetic().then_some(Self::Latin);
        }
        is_letter(c).then(|| match u32::from(c) {
            0x00AA..=0x02FF | 0x1D00..=0x1DBF | 0x1E00..=0x1EFF | 0x2C60..=0x2C7F | 0xA720..=0xA7FF | 0xAB30..=0xAB6F => Self::Latin,
            0x0E00..=0x109F | 0x1100..=0x11FF | 0x1780..=0x17FF | 0x1950..=0x19FF | 0x1A20..=0x1AAF | 0x2E80..=0xA4CF
            | 0xA960..=0xA9FF | 0xAA60..=0xAADF | 0xAC00..=0xD7FF | 0xF900..=0xFAFF | 0xFF66..=0xFFDC | 0x1B000..=0x1B2FF
            | 0x20000..=0x3FFFF => Self::Unspaced,
            _ => Self::Spaced,
        })
    }
}

/// Whether a token that ends at `end` cuts a word: it ends with a letter or a
/// digit, and a letter, a digit or `_` follows. No word is cut beside a letter
/// of a script with no space between two words, since nothing in such a text
/// shows where a word ends.
pub(crate) fn cuts_a_word(input: &[u8], end: usize) -> bool {
    let in_a_word = |c: char| crate::bytepat::is_word_char(c) && Script::of(c) != Some(Script::Unspaced);
    let after = match input.get(end) {
        Some(&b) if b < 0x80 => Some(char::from(b)),
        Some(_wide) => utf8_wide_at(input, end).map(|(c, _)| c),
        None => None,
    };
    if !after.is_some_and(in_a_word) {
        return false;
    }
    let before = match end.checked_sub(1).map(|at| input[at]) {
        Some(b) if b < 0x80 => Some(char::from(b)),
        Some(_wide) => (2..=end.min(4)).find_map(|width| utf8_wide_at(input, end - width).filter(|&(_, length)| length == width)).map(|(c, _)| c),
        None => None,
    };
    before.is_some_and(|c| c != '_' && in_a_word(c))
}

/// The character at `at` and its length, where an address can have it: a letter
/// of any script, a combining mark, a digit of ASCII or of a script's own
/// block, or one of `signs`.
fn address_char(input: &[u8], at: usize, signs: &[u8]) -> Option<(char, usize)> {
    let &b = input.get(at)?;
    if b < 0x80 {
        return (b.is_ascii_alphanumeric() || signs.contains(&b)).then_some((char::from(b), 1));
    }
    utf8_wide_at(input, at).filter(|&(c, _)| {
        is_letter(c)
            || unicode_normalization::char::is_combining_mark(c)
            || (c.is_numeric() && matches!(u32::from(c), 0x0660..=0x1A99 | 0xA620..=0xABF9))
    })
}

/// The local part of an address, with the text directly before the address.
struct LocalPart {
    /// Where the characters after the last letter of another script start.
    start: usize,
    /// Where the characters end, which is at the `@` of an address.
    end: usize,
    /// Where the digits and signs after the last letter start, where the
    /// script of that letter is [`Script::Unspaced`].
    tail: Option<usize>,
}

/// The local part whose characters start at `i`.
fn local_part(input: &[u8], i: usize) -> LocalPart {
    let (mut start, mut at, mut letters_end) = (i, i, i);
    let mut script = None;
    while let Some((c, len)) = address_char(input, at, b"._%+-") {
        if let Some(of) = Script::of(c) {
            if script.is_some_and(|before| before != of) {
                start = letters_end;
            }
            script = Some(of);
            letters_end = at + len;
        } else if letters_end == at && !c.is_ascii() {
            letters_end = at + len;
        }
        at += len;
    }
    LocalPart { start, end: at, tail: (script == Some(Script::Unspaced)).then_some(letters_end) }
}

impl LocalPart {
    /// Where the address opens, `domain` being its domain name. Digits after a
    /// letter of a script without spaces are an address of their own, as in
    /// `发到12345@qq.com`, unless the domain name is in such a script too.
    fn opens(&self, input: &[u8], domain: &[u8]) -> usize {
        let past_signs = |at: usize| at + input[at..self.end].iter().take_while(|b| matches!(b, b'.' | b'%' | b'+' | b'-')).count();
        let unspaced = std::str::from_utf8(domain).is_ok_and(|name| name.chars().any(|c| Script::of(c) == Some(Script::Unspaced)));
        match self.tail.map(past_signs) {
            Some(tail) if tail < self.end && !unspaced => tail,
            _ => past_signs(self.start),
        }
    }
}

/// The end of the domain name at `domain`, or `None` where the letters, digits,
/// dots and hyphens there have no top-level domain.
fn domain_end(input: &[u8], domain: usize) -> Option<usize> {
    let ascii = domain + input[domain..].iter().take_while(|&&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')).count();
    let run = if let Some(0x80..) = input.get(ascii) { domain_run(input, domain) } else { ascii };
    let name = without_closing_signs(&input[domain..run]);
    let last_dot = name.iter().rposition(|&c| c == b'.')?;
    is_top_level(&name[last_dot + 1..]).then_some(domain + name.len())
}

/// Where the characters of the domain name at `domain` end: before a letter of
/// another script than the letters before it, where those are a top-level
/// domain, as in `example.com谢谢`, and otherwise after its last character.
fn domain_run(input: &[u8], domain: usize) -> usize {
    let (mut label, mut at) = (domain, domain);
    let mut script = None;
    while let Some((c, len)) = address_char(input, at, b".-") {
        if c == '.' {
            label = at + 1;
            script = None;
        } else if let Some(of) = Script::of(c) {
            if label > domain && script.is_some_and(|before| before != of) && is_top_level(without_closing_signs(&input[label..at])) {
                return at;
            }
            script = Some(of);
        }
        at += len;
    }
    at
}

/// `name` without the dots and hyphens at its end.
fn without_closing_signs(name: &[u8]) -> &[u8] {
    &name[..name.iter().rposition(|&c| !matches!(c, b'.' | b'-')).map_or(0, |last| last + 1)]
}

/// Whether `label` is written as a top-level domain is: two letters or more of
/// one script with their combining marks, or `xn--` and the ASCII form of such
/// a name (RFC 5890).
fn is_top_level(label: &[u8]) -> bool {
    if label.is_ascii() {
        return match label {
            [b'x' | b'X', b'n' | b'N', b'-', b'-', name @ ..] => !name.is_empty(),
            _ => label.len() >= 2 && label.iter().all(u8::is_ascii_alphabetic),
        };
    }
    std::str::from_utf8(label).is_ok_and(|label| {
        let scripts: Vec<Option<Script>> =
            label.chars().filter(|&c| !unicode_normalization::char::is_combining_mark(c)).map(Script::of).collect();
        scripts.len() >= 2 && scripts[0].is_some() && scripts.iter().all(|&of| of == scripts[0])
    })
}

/// Dotted-quad IPv4 with each octet in `0..=255`, and no fifth part, which a
/// dot with a letter or digit after it would begin.
fn try_ipv4(input: &[u8], i: usize) -> Option<usize> {
    let end = octets_end(input, i)?;
    if input.get(end).is_some_and(u8::is_ascii_alphanumeric) || joins_on(input, end, |b| b == b'.') {
        return None;
    }
    Some(end)
}

/// Where four octets joined by dots, each in `0..=255`, end from `i` on, or
/// `None` where the bytes there are not that.
fn octets_end(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    let mut j = i;
    for group in 0..4 {
        let start = j;
        let mut count = 0;
        while j < n && input[j].is_ascii_digit() && count < 3 {
            j += 1;
            count += 1;
        }
        if j == start {
            return None;
        }
        let val = input[start..j].iter().fold(0u32, |a, &c| a * 10 + u32::from(c - b'0'));
        if val > 255 {
            return None;
        }
        if group < 3 {
            if j >= n || input[j] != b'.' {
                return None;
            }
            j += 1;
        }
    }
    Some(j)
}

/// An IPv6 address: groups of one to four hex digits joined by single
/// colons, eight of them, or up to seven with one `::` standing for the
/// rest, at least one group written, and no word byte after the last. The
/// last two groups can be written as an IPv4 address, as in
/// `::ffff:10.0.0.7` (RFC 4291, section 2.2); where the dots after the last
/// group are not that, as in the port of `fe80::1.5353`, the address ends
/// before them. A clock time has at most three groups, and a path separator
/// between identifiers is told apart by the boundary: `std::alpha` carries a
/// word byte after `::a`, and `Vec::new` writes no group. The end of a longer
/// list is no address ([`goes_on_a_list`]).
fn try_ipv6(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    let mut j = i;
    let mut groups = 0usize;
    let mut double_colon = false;
    let last = loop {
        let start = j;
        while j < n && input[j].is_ascii_hexdigit() {
            j += 1;
        }
        if j > start {
            groups += 1;
        }
        // Past the eighth group no address is left to read, so a long list
        // costs each of its groups a few bytes and not the rest of the list.
        if j - start > 4 || groups > 8 {
            return None;
        }
        if j + 1 < n && input[j] == b':' && input[j + 1] == b':' {
            if double_colon {
                return None;
            }
            double_colon = true;
            j += 2;
            continue;
        }
        if j > start && j + 1 < n && input[j] == b':' && input[j + 1].is_ascii_hexdigit() {
            j += 1;
            continue;
        }
        break start;
    };
    let complete = |groups: usize| if double_colon { (1..=7).contains(&groups) } else { groups == 8 };
    let ends_at = |end: usize| !input.get(end).copied().is_some_and(is_word_byte);
    let end = if j > last
        && input.get(j) == Some(&b'.')
        && complete(groups + 1)
        && let Some(end) = octets_end(input, last)
        && ends_at(end)
    {
        end
    } else if complete(groups) && ends_at(j) {
        j
    } else {
        return None;
    };
    (!goes_on_a_list(input, i, b':', 1..=4)).then_some(end)
}

/// Whether what starts at `i` is the rest of a longer list and no address: two
/// groups of hex digits are directly before it, each as long as `lengths`
/// allows and with `sep` after it, as before the third pair of a certificate's
/// fingerprint `AB:CD:EF:01`. One group before an address is a label or the
/// number of a line, as in `12:AB:CD:EF:01:23:45`. After a number, `i` can be
/// inside a group, as at the `D` of `5D`, whose `5` is the number.
fn goes_on_a_list(input: &[u8], i: usize, sep: u8, lengths: std::ops::RangeInclusive<usize>) -> bool {
    let i = i - input[..i].iter().rev().take(*lengths.end()).take_while(|b| b.is_ascii_hexdigit()).count();
    let group_before = |end: usize| -> Option<usize> {
        let close = end.checked_sub(1).filter(|&at| input[at] == sep)?;
        let len = input[..close].iter().rev().take(lengths.end() + 1).take_while(|b| b.is_ascii_hexdigit()).count();
        let start = close - len;
        let bounded = start == 0 || !is_word_byte(input[start - 1]);
        (lengths.contains(&len) && bounded).then_some(start)
    };
    group_before(i).and_then(group_before).is_some()
}

/// A timestamp in any of the forms logs write: ISO `YYYY-MM-DD`, the slash
/// dates `YYYY/MM/DD`, `D/M/YYYY` and `M/D/YYYY`, a clock time, a date and a
/// clock joined by `T` or by a single space, RFC 3339's fractional seconds
/// and zone on the time, syslog's `Mon DD HH:MM:SS`, and Apache's
/// `DD/Mon/YYYY:HH:MM:SS` with an optional ` +hhmm`.
///
/// Each form that spans a space carries a marker the standard writes: the
/// whole date shape directly before the whole clock shape, a month name
/// before a day and a clock, a month name between slashes before a
/// colon-joined clock.
fn try_timestamp(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    if let Some(end) = try_syslog(input, i) {
        return Some(end);
    }
    if let Some(end) = try_apache(input, i) {
        return Some(end);
    }
    if let Some(mut j) = try_date(input, i) {
        if j < n && matches!(input[j], b'T' | b't' | b' ')
            && let Some(jt) = try_time(input, j + 1, false)
        {
            j = comma_fraction_end(input, jt).unwrap_or(jt);
        }
        return Some(j);
    }
    try_time(input, i, false)
}

/// The end of a fraction of a second written after a comma at `j`, as ISO
/// 8601 allows and log4j and Python's logging write it, where a space or a
/// tab follows its digits: a date and a clock before it, and the space
/// after it, are the marker a table cell does not carry.
fn comma_fraction_end(input: &[u8], j: usize) -> Option<usize> {
    let seconds = j.checked_sub(6).is_some_and(|s| input[s] == b':' && input[s + 3] == b':');
    if !seconds || input.get(j) != Some(&b',') || !input.get(j + 1).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let mut k = j + 1;
    while input.get(k).is_some_and(u8::is_ascii_digit) {
        k += 1;
    }
    matches!(input.get(k), Some(b' ' | b'\t')).then_some(k)
}

/// Whether a month abbreviation at `i` opens a syslog timestamp: three
/// letters, a space, and a day that may be padded by a second space.
fn syslog_head(input: &[u8], i: usize) -> bool {
    crate::typed::month_abbrev(&input[i..]).is_some()
        && input.get(i + 3) == Some(&b' ')
        && (input.get(i + 4).is_some_and(u8::is_ascii_digit)
            || (input.get(i + 4) == Some(&b' ') && input.get(i + 5).is_some_and(u8::is_ascii_digit)))
}

/// syslog: a month abbreviation, one or two spaces, a day of one or two
/// digits in `1..=31`, a space, and a clock time carrying seconds (`Sep 14
/// 18:50:53`, `Sep  5 03:04:05`). A month and a day with no clock after them
/// stay a word and a number.
pub(crate) fn try_syslog(input: &[u8], i: usize) -> Option<usize> {
    if !syslog_head(input, i) {
        return None;
    }
    let mut j = i + 4;
    if input.get(j) == Some(&b' ') {
        j += 1;
    }
    let day_start = j;
    let mut day = 0u32;
    while j < input.len() && input[j].is_ascii_digit() && j - day_start < 2 {
        day = day * 10 + u32::from(input[j] - b'0');
        j += 1;
    }
    if j == day_start || day == 0 || day > 31 || input.get(j) != Some(&b' ') {
        return None;
    }
    let end = try_time(input, j + 1, false)?;
    (end - (j + 1) >= 8).then_some(end)
}

/// Apache: `DD/Mon/YYYY:HH:MM:SS`, then an optional space and a signed
/// four-digit zone. The month name between the slashes and the colon joining
/// the year to the clock are the markers.
fn try_apache(input: &[u8], i: usize) -> Option<usize> {
    let digit_at = |k: usize| input.get(k).is_some_and(u8::is_ascii_digit);
    if !(digit_at(i) && digit_at(i + 1) && input.get(i + 2) == Some(&b'/')) {
        return None;
    }
    crate::typed::month_abbrev(input.get(i + 3..)?)?;
    if input.get(i + 6) != Some(&b'/') || !(i + 7..i + 11).all(digit_at) {
        return None;
    }
    if input.get(i + 11) != Some(&b':') {
        return None;
    }
    let end = try_time(input, i + 12, true)?;
    (end - (i + 12) >= 8).then_some(end)
}

/// A date with no clock: ISO `YYYY-MM-DD`, or one of the slash forms
/// [`crate::typed::slash_date`] reads. The slash forms are read there so the
/// shape the lexer spans and the fields a predicate reads out of it are one
/// piece of code; the extent it answers is the same under either order.
fn try_date(input: &[u8], i: usize) -> Option<usize> {
    try_iso_date(input, i).or_else(|| crate::typed::slash_date(input, i).map(|d| d.end))
}

/// ISO `YYYY-MM-DD`, not run into a further digit.
fn try_iso_date(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    let mut j = i;
    let digits = |count: usize, j: &mut usize| -> bool {
        for _ in 0..count {
            if *j < n && input[*j].is_ascii_digit() {
                *j += 1;
            } else {
                return false;
            }
        }
        true
    };
    if !digits(4, &mut j) {
        return None;
    }
    if j >= n || input[j] != b'-' {
        return None;
    }
    j += 1;
    if !digits(2, &mut j) {
        return None;
    }
    if j >= n || input[j] != b'-' {
        return None;
    }
    j += 1;
    if !digits(2, &mut j) {
        return None;
    }
    if j < n && input[j].is_ascii_digit() {
        return None;
    }
    Some(j)
}

/// A UUID / GUID: `8-4-4-4-12` hex digits joined by dashes, not run into an
/// adjacent hex or word byte.
fn try_uuid(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    const GROUPS: [usize; 5] = [8, 4, 4, 4, 12];
    let mut j = i;
    for (g, &len) in GROUPS.iter().enumerate() {
        for _ in 0..len {
            if j < n && input[j].is_ascii_hexdigit() {
                j += 1;
            } else {
                return None;
            }
        }
        if g < GROUPS.len() - 1 {
            if j >= n || input[j] != b'-' {
                return None;
            }
            j += 1;
        }
    }
    if j < n && (input[j].is_ascii_alphanumeric() || input[j] == b'-') {
        return None;
    }
    Some(j)
}

/// A MAC / EUI-48 address: six two-hex-digit groups joined by a single
/// separator, either `:` or `-`. The separator is fixed by the byte after
/// the first pair so a mixed-separator run is rejected. Six pairs of a longer
/// list, such as the last six of a fingerprint, are no address
/// ([`goes_on_a_list`]).
fn try_mac(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    let sep = *input.get(i + 2)?;
    if sep != b':' && sep != b'-' {
        return None;
    }
    let mut j = i;
    for group in 0..6 {
        if j + 2 > n || !input[j].is_ascii_hexdigit() || !input[j + 1].is_ascii_hexdigit() {
            return None;
        }
        j += 2;
        if group < 5 {
            if j >= n || input[j] != sep {
                return None;
            }
            j += 1;
        }
    }
    if input.get(j).is_some_and(u8::is_ascii_alphanumeric)
        || joins_on(input, j, |b| matches!(b, b':' | b'-'))
        || goes_on_a_list(input, i, sep, 2..=2)
    {
        return None;
    }
    Some(j)
}

/// A CIDR block: an IPv4 address then `/` and a 0-32 prefix length. Reuses
/// the IPv4 recognizer, whose trailing guard already accepts the `/`.
fn try_cidr(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    let after_ip = try_ipv4(input, i)?;
    if after_ip >= n || input[after_ip] != b'/' {
        return None;
    }
    let start = after_ip + 1;
    let mut j = start;
    while j < n && input[j].is_ascii_digit() && j - start < 2 {
        j += 1;
    }
    if j == start {
        return None;
    }
    let prefix = input[start..j].iter().fold(0u32, |a, &c| a * 10 + u32::from(c - b'0'));
    if prefix > 32 {
        return None;
    }
    if input.get(j).is_some_and(u8::is_ascii_alphanumeric) || joins_on(input, j, |b| b == b'.') {
        return None;
    }
    Some(j)
}

/// A semantic version: three dot-separated numeric parts, with an optional
/// `-prerelease` and/or `+build` suffix. Rejected when a fourth dotted
/// number follows (that is an IPv4 address, not a version).
///
/// Every suffix that opens inside another one ends where that one ends, so
/// where a word byte follows it and there is no version, `none_before` is that
/// end, and the suffixes that open before it are refused without a walk.
fn try_semver(input: &[u8], i: usize, none_before: &mut usize) -> Option<usize> {
    let n = input.len();
    let mut j = i;
    // An optional `v` / `V` prefix (the git-tag style `v1.2.3`), taken only
    // when a digit follows, so the word `version` is not mistaken for one.
    if matches!(input.get(j), Some(b'v' | b'V')) && input.get(j + 1).is_some_and(u8::is_ascii_digit) {
        j += 1;
    }
    for part in 0..3 {
        let start = j;
        while j < n && input[j].is_ascii_digit() {
            j += 1;
        }
        if j == start {
            return None;
        }
        if part < 2 {
            if j >= n || input[j] != b'.' {
                return None;
            }
            j += 1;
        }
    }
    if j < n && input[j] == b'.' && input.get(j + 1).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    // Optional `-prerelease` and `+build`: dot- or dash-joined alphanumerics,
    // each taken only when an alphanumeric follows the introducer. A dot joins
    // two of them, so one with nothing after it is the text's.
    let ident = |j: &mut usize| {
        while *j < n && (input[*j].is_ascii_alphanumeric() || matches!(input[*j], b'.' | b'-')) {
            *j += 1;
        }
        while input[*j - 1] == b'.' {
            *j -= 1;
        }
    };
    let opens = |j: usize, introducer: u8| input.get(j) == Some(&introducer) && input.get(j + 1).is_some_and(u8::is_ascii_alphanumeric);
    if j < *none_before && (opens(j, b'-') || opens(j, b'+')) {
        return None;
    }
    if opens(j, b'-') {
        j += 1;
        ident(&mut j);
    }
    if opens(j, b'+') {
        j += 1;
        ident(&mut j);
    }
    if j < n && (input[j].is_ascii_alphanumeric() || input[j] == b'_') {
        *none_before = j;
        return None;
    }
    Some(j)
}

/// A hash digest: a run of exactly 32, 40, or 64 hex characters with at least
/// one hex letter (md5 / sha1 / sha256). The letter requirement keeps a long
/// all-decimal number from reading as a hash; the exact-length requirement and
/// the trailing-word guard keep a longer hex/word run from matching.
fn try_hash(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    let mut j = i;
    let mut has_letter = false;
    while j < n && input[j].is_ascii_hexdigit() {
        has_letter |= input[j].is_ascii_alphabetic();
        j += 1;
    }
    let len = j - i;
    if !matches!(len, 32 | 40 | 64) || !has_letter {
        return None;
    }
    if j < n && (input[j].is_ascii_alphanumeric() || input[j] == b'_') {
        return None;
    }
    Some(j)
}

/// A hex run: 32 or more hex characters with at least one hex letter, at a
/// length no hash digest has, ending where the word does. The letter keeps a
/// long decimal number from reading as hex.
fn try_hex(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    let mut j = i;
    let mut has_letter = false;
    while j < n && input[j].is_ascii_hexdigit() {
        has_letter |= input[j].is_ascii_alphabetic();
        j += 1;
    }
    let len = j - i;
    if len < 32 || matches!(len, 32 | 40 | 64) || !has_letter {
        return None;
    }
    if j < n && (input[j].is_ascii_alphanumeric() || input[j] == b'_') {
        return None;
    }
    Some(j)
}

/// A money amount: `$` then a digit, optional thousands commas, and an
/// optional decimal part. `$5`, `$1,000`, `$1,234.56`, `$3.99`.
fn try_money(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    if input.get(i) != Some(&b'$') || !input.get(i + 1).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let mut j = i + 1;
    while j < n && (input[j].is_ascii_digit() || input[j] == b',') {
        j += 1;
    }
    // A trailing comma is not part of the amount.
    if input[j - 1] == b',' {
        j -= 1;
    }
    if j + 1 < n && input[j] == b'.' && input[j + 1].is_ascii_digit() {
        j += 1;
        while j < n && input[j].is_ascii_digit() {
            j += 1;
        }
    }
    if j < n && input[j].is_ascii_alphanumeric() {
        return None;
    }
    Some(j)
}

/// A percentage: a number (optional decimal) immediately followed by `%`.
fn try_percent(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    let mut j = i;
    let start = j;
    while j < n && input[j].is_ascii_digit() {
        j += 1;
    }
    if j == start {
        return None;
    }
    if j + 1 < n && input[j] == b'.' && input[j + 1].is_ascii_digit() {
        j += 1;
        while j < n && input[j].is_ascii_digit() {
            j += 1;
        }
    }
    (j < n && input[j] == b'%').then_some(j + 1)
}

/// A byte size: a number (optional decimal) then a unit ending in `B` (with an
/// optional `K`/`M`/`G`/`T`/`P`/`E` magnitude and optional binary `i`):
/// `10B`, `512KB`, `10MB`, `1.5GiB`, `2TB`. The trailing `B` is required, so a
/// bare `10M` stays a number plus a word rather than being read as bytes.
fn try_bytesize(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    let mut j = i;
    let start = j;
    while j < n && input[j].is_ascii_digit() {
        j += 1;
    }
    if j == start {
        return None;
    }
    if j + 1 < n && input[j] == b'.' && input[j + 1].is_ascii_digit() {
        j += 1;
        while j < n && input[j].is_ascii_digit() {
            j += 1;
        }
    }
    let mag = j;
    if j < n && matches!(input[j] | 0x20, b'k' | b'm' | b'g' | b't' | b'p' | b'e') {
        j += 1;
    }
    if j > mag && j < n && input[j] == b'i' {
        j += 1;
    }
    if j >= n || (input[j] | 0x20) != b'b' {
        return None;
    }
    j += 1;
    if j < n && input[j].is_ascii_alphanumeric() || opens_a_rate(input, i, j) {
        return None;
    }
    Some(j)
}

/// Whether the size or the duration `input[i..end]` is the front of a rate, as
/// in `10MB/s` and `5m/s`: a `/` follows it, and the quantity that starts at `i`
/// goes on past it. The chain reads the whole as that quantity. A slash before
/// anything else, as in `100MB/5`, joins nothing.
fn opens_a_rate(input: &[u8], i: usize, end: usize) -> bool {
    input.get(end) == Some(&b'/') && crate::quantity::recognize(input, i).is_some_and(|whole| whole > end)
}

/// A duration: one or more `number + time-unit` segments (`1500ms`, `2.5s`,
/// `3h20m`, `90s`). Units are the two-letter `ns` / `us` / `ms` and the
/// single-letter `s` / `m` / `h` / `d` / `w` / `y` (lowercase, the
/// conventional form). A unit run into more letters is a word, not a unit, so
/// `5string` stays a number plus a word; a bare non-time letter (`5x`) is not a
/// duration. The single-letter units are accepted at a boundary, so `5m` reads
/// as five minutes - the common log/config reading (documented trade-off).
fn try_duration(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    let mut j = i;
    let mut segments = 0usize;
    loop {
        let num_start = j;
        while j < n && input[j].is_ascii_digit() {
            j += 1;
        }
        if j == num_start {
            break;
        }
        if j + 1 < n && input[j] == b'.' && input[j + 1].is_ascii_digit() {
            j += 1;
            while j < n && input[j].is_ascii_digit() {
                j += 1;
            }
        }
        let two = input.get(j..j + 2).unwrap_or(&[]);
        if matches!(two, b"ns" | b"us" | b"ms") {
            j += 2;
        } else if j < n && matches!(input[j], b's' | b'm' | b'h' | b'd' | b'w' | b'y') {
            j += 1;
        } else {
            // A number with no time unit ends the duration; rewind it.
            j = num_start;
            break;
        }
        segments += 1;
        // A unit run into another letter is a word (e.g. `5string`), not a unit.
        if j < n && input[j].is_ascii_alphabetic() {
            return None;
        }
        // Continue only into another `number + unit` segment (`3h20m`).
        if !(j < n && input[j].is_ascii_digit()) {
            break;
        }
    }
    if segments == 0 || (j < n && input[j].is_ascii_alphanumeric()) || opens_a_rate(input, i, j) {
        return None;
    }
    Some(j)
}

/// The path-body scan shared by every path form: consume path characters from
/// `j` and accept only when the whole span (from `start`) is at least three
/// bytes, so a lone `/x` or `./` does not read as a path.
fn consume_path(input: &[u8], mut j: usize, start: usize) -> Option<usize> {
    let n = input.len();
    while j < n
        && (input[j].is_ascii_alphanumeric()
            || matches!(input[j], b'/' | b'\\' | b'.' | b'_' | b'-' | b'~'))
    {
        j += 1;
    }
    let end = path_kept(input, start, j);
    (end - start >= 3).then_some(end)
}

/// Where a path running from `start` to `end` stops: before the dots that close
/// the text around it, as the one ending a sentence does. A last component of
/// dots alone keeps them, since `../..` and `./...` are paths as they are.
fn path_kept(input: &[u8], start: usize, end: usize) -> usize {
    let name = input[start..end].iter().rposition(|&b| matches!(b, b'/' | b'\\')).map_or(start, |slash| start + slash + 1);
    input[name..end].iter().rposition(|&b| b != b'.').map_or(end, |last| name + last + 1)
}

/// A filesystem path. Recognized forms: a Unix absolute `/a/b` (only at a clean
/// boundary, so the `/` in `a/b` division is not a path), the relative
/// introducers `./` `../` `~/`, a Windows drive path `X:\...` or `X:/...`, and
/// a UNC `\\server\share`: two backslashes, a server name, a backslash and a
/// share's first byte, so an escaped backslash in a string (`\\n`) is no path.
fn try_path(input: &[u8], i: usize) -> Option<usize> {
    let b = input[i];
    // Windows drive path: X:\ or X:/
    if b.is_ascii_alphabetic()
        && input.get(i + 1) == Some(&b':')
        && matches!(input.get(i + 2), Some(b'\\' | b'/'))
    {
        return consume_path(input, i + 3, i);
    }
    // UNC: \\server\share
    if b == b'\\' && input.get(i + 1) == Some(&b'\\') {
        let name = |c: &u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-');
        let server = input[i + 2..].iter().take_while(|c| name(c)).count();
        let shared = server > 0 && input.get(i + 2 + server) == Some(&b'\\') && input.get(i + 3 + server).is_some_and(name);
        return if shared { consume_path(input, i + 2, i) } else { None };
    }
    // Relative introducers: ./  ../  ~/
    let rel = (b == b'.' && input.get(i + 1) == Some(&b'/'))
        || (b == b'.' && input.get(i + 1) == Some(&b'.') && input.get(i + 2) == Some(&b'/'))
        || (b == b'~' && input.get(i + 1) == Some(&b'/'));
    if rel {
        return consume_path(input, i, i);
    }
    // Unix absolute: /a/b, but only after a clean left boundary (start of
    // input, any of the ASCII whitespace bytes a whitespace run holds, a quote,
    // or an opening bracket). This keeps `a/b` division and an HTML close tag
    // `</div>` from reading as a path, while a real path is preceded by a
    // space, a quote, or a bracket.
    if b == b'/'
        && (i == 0 || input[i - 1].is_ascii_whitespace() || matches!(input[i - 1], b'"' | b'\'' | b'(' | b'[' | b'{'))
        && input.get(i + 1).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    {
        return consume_path(input, i, i);
    }
    None
}

/// A hex color literal: `#` then exactly three or six hex digits, not run
/// into an adjacent hex or word byte.
fn try_hexcolor(input: &[u8], i: usize) -> Option<usize> {
    let n = input.len();
    if input.get(i) != Some(&b'#') {
        return None;
    }
    let mut j = i + 1;
    while j < n && input[j].is_ascii_hexdigit() {
        j += 1;
    }
    let len = j - (i + 1);
    if len != 3 && len != 6 {
        return None;
    }
    if j < n && (input[j].is_ascii_alphanumeric() || input[j] == b'_') {
        return None;
    }
    Some(j)
}

/// `HH:MM`, `HH:MM:SS`, `HH:MM:SS.frac`, then, after seconds, an optional
/// zone: `Z`, `z`, `+HH:MM`, `-HHMM` or `+HH`. With `space_zone`, a single
/// space may come before a signed four-digit zone, which only the Apache
/// form writes; elsewhere a time followed by a space and a signed number is
/// a time and a number.
fn try_time(input: &[u8], i: usize, space_zone: bool) -> Option<usize> {
    let n = input.len();
    let mut j = i;
    if j + 2 > n || !input[j].is_ascii_digit() || !input[j + 1].is_ascii_digit() {
        return None;
    }
    j += 2;
    if j >= n || input[j] != b':' {
        return None;
    }
    j += 1;
    if j + 2 > n || !input[j].is_ascii_digit() || !input[j + 1].is_ascii_digit() {
        return None;
    }
    j += 2;
    let mut seconds = false;
    if j + 2 < n && input[j] == b':' && input[j + 1].is_ascii_digit() && input[j + 2].is_ascii_digit()
    {
        j += 3;
        seconds = true;
        if j + 1 < n && input[j] == b'.' && input[j + 1].is_ascii_digit() {
            j += 1;
            while j < n && input[j].is_ascii_digit() {
                j += 1;
            }
        }
    }
    if j < n && input[j].is_ascii_digit() {
        return None;
    }
    if !seconds {
        return Some(j);
    }
    match zone_end(input, j, space_zone) {
        Some(end) => Some(end),
        None => Some(j),
    }
}

/// The end of a zone at `j`, or `None` where none is written: `Z` or `z`; a
/// sign, two hour digits, then `:MM`, `MM` or nothing; with `space_zone`, a
/// space then a sign and four digits. A zone that runs into a letter or a
/// digit, directly or over a colon or a dot, is not one, so
/// `12:30:45-13:00:00` stays two times and a dot ending a sentence does not
/// take the zone from `2026-11-04T01:02:03Z.`.
fn zone_end(input: &[u8], j: usize, space_zone: bool) -> Option<usize> {
    let digit_at = |k: usize| input.get(k).is_some_and(u8::is_ascii_digit);
    let ends_cleanly = |e: usize| {
        !input.get(e).is_some_and(u8::is_ascii_alphanumeric) && !joins_on(input, e, |b| matches!(b, b':' | b'.'))
    };
    match input.get(j) {
        Some(b'Z' | b'z') => ends_cleanly(j + 1).then_some(j + 1),
        Some(b'+' | b'-') => {
            if !(digit_at(j + 1) && digit_at(j + 2)) {
                return None;
            }
            let mut e = j + 3;
            if input.get(e) == Some(&b':') && digit_at(e + 1) && digit_at(e + 2) {
                e += 3;
            } else if digit_at(e) && digit_at(e + 1) {
                e += 2;
            }
            ends_cleanly(e).then_some(e)
        }
        Some(b' ') if space_zone && matches!(input.get(j + 1), Some(b'+' | b'-')) => {
            let e = j + 6;
            ((j + 2..e).all(digit_at) && ends_cleanly(e)).then_some(e)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mates and seams a stack of the opens not yet closed gives: a close
    /// pairs with the open on top where that open is of its kind, leaves a
    /// mismatched open alone, and is a bare close over none.
    fn paired_by_a_stack(toks: &[Token]) -> (Vec<Option<usize>>, Seams) {
        let mut mates = vec![None; toks.len()];
        let mut stack: Vec<(BracketKind, usize)> = Vec::new();
        let mut seams = Seams::default();
        for (i, t) in toks.iter().enumerate() {
            match t.kind {
                TokenKind::Open(bk) => stack.push((bk, i)),
                TokenKind::Close(bk) => match stack.last() {
                    Some(&(open_bk, open)) if open_bk == bk => {
                        stack.pop();
                        mates[open] = Some(i);
                        mates[i] = Some(open);
                    }
                    Some(_) => {}
                    None => seams.close.push(i),
                },
                _ => {}
            }
        }
        seams.open = stack.into_iter().map(|(_, i)| i).collect();
        (mates, seams)
    }

    /// Inputs that carry what a lex reads past a token or before one: strings
    /// that close, run past a backslash-ended line or never close, char
    /// literals holding a newline, brackets, the typed recognizers including
    /// those that read across spaces, lists of hex pairs, columns of
    /// coordinates, blobs, letters and symbols beyond ASCII, email addresses
    /// with such letters and beside them, and binary bytes with a word, a number
    /// and a URL among NULs.
    fn reaching_corpora() -> Vec<(&'static str, Vec<u8>)> {
        let code = b"let s = \"a \\\"quoted\\\" str\";\nlet c = '\n';\nlet q = '\\'';\nlet t = 'x'; // a \"stray quote\n\
let r = \"carried \\\nover\" + \"crlf \\\r\nnext\";\nfn f<'a>(x: &'a str) -> [u8; 4] { [1, 2, 3, 4] }\n\
('90s and '80s) 'n 'massiewe aanval' don't \"unclosed at the end"
            .to_vec();
        let typed = b"2024-01-15T10:30:00.123456Z host 192.168.1.10/24 GET http://example.com/a/b?q=1#x 200\n\
Mar  1 12:00:00 sshd[42]: user=alice@example.org card 4111 1111 1111 1111 phone +1 202 555 0100\n\
[10/Oct/2000:13:55:36 -0700] 202-555-0100 at 40.7128, -74.0060 paid $1,234.56 for 12 kg and 5\xC2\xA0km\n\
uuid 123e4567-e89b-12d3-a456-426614174000 mac 00:1A:2B:3C:4D:5E sha 9e107d9d372bb6826bd81d3542a419d6\n\
v1.2.3-beta.1+build.5 50% 10MB 1500ms #ff8800 ./src/lib.rs C:\\Users\\x ~/notes \\\\server\\share\\f\n\
eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.SflKxwRJSMeKKF2QT4fw 0x1.8p-1 1_000.5e-3 -12.5 +7 \xE2\x88\x923 V\n\
status=200 bytes=5120 ms=48 took 5 ms:48 after 12 ms: ok at 10MB/s 5m/s 100MB/5 of 7 km/h=2\n\
::ffff:10.0.0.7 ::ffff:10.0.0.7.51022 ::ffff:10.0.0 0:0:0:0:0:ffff:192.168.1.10 0:0:0:0:0:0:0:1 fe80::1.5353: x\n\
2001:db8::1 fe80::1%eth0 3h20m 1.5GiB 25\xC2\xB0C 4111-1111-1111-1111 (202) 555-0100 2024-01-15 10:30:00,123 x\n\
MD5 Fingerprint=16:27:AC:A5:76:28:2D:36:63:1B:56:4D:EB:DF:A6:48 serial 0A:1B:2C:3D:4E:5F:60:71:82 eui 00-1A-2B-FF-FE-3C-4D-5E x\n\
at 1.2345, 2.3456, 3.4567 12:00:1A:2B:3C:4D:5E 1:2:3:4:5:6:7:8:9:10 a.b.c-d%e.f 1.2.3-1.2.3-rc_1 \\\"k\\\": \\\"v.w.x\\\" x\n"
            .to_vec();
        let mut binary = vec![0u8; 300];
        binary.extend_from_slice(b"word");
        binary.extend_from_slice(&[0u8; 40]);
        binary.extend_from_slice(b"12345");
        binary.extend_from_slice(&[0, 1, 2, 0x7F, 0x1B, 0]);
        binary.extend_from_slice(b"http://x.y/");
        binary.extend_from_slice(&[0u8; 120]);
        binary.extend_from_slice(b" after (bracket] {x} <tag> word2 ");
        binary.extend_from_slice(&[0u8; 60]);
        binary.extend_from_slice("\u{1F600}\u{2014}\u{e9}t\u{e9}".as_bytes());
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        for _ in 0..600 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            binary.push(state.to_le_bytes()[3]);
        }
        binary.extend_from_slice(&[0u8; 100]);
        binary.extend_from_slice(b"needle");
        let letters = "\u{e9}t\u{e9} na\u{ef}ve \u{3a9}mega \u{6771}\u{4eac} caf\u{e9}\u{a0}12 Stra\u{df}e \u{1F600} \u{2014} \u{201e}quote\u{201c}\n\
\u{2bb}okina \u{3b1}\u{3b2}\u{3b3} x\u{301}y 25\u{b0}C 5\u{a0}\u{b5}s \u{2212}3 V \u{43a}\u{438}\u{440}\n"
            .repeat(6)
            .into_bytes();
        let addresses = "jürgen@müller.de, 请联系ann@example.com谢谢。发到12345@qq.com 5émile@x.org _ann@x.org-\n\
пишитеann@example.comспасибо иван.п@пример.рф! 联系①ann@x.org②bob@x.org 张三90@例子.中国 @x é@ ü.ö%ß\n\
संपर्क@डाटामेल.भारत 이메일은ann@xn--mller-kva.de으로 ann@例子 internationalé@x.org x=é.ann@a.b.c谢谢\n"
            .repeat(2)
            .into_bytes();
        let mut blobs = blobbed();
        blobs.truncate(2500);
        vec![
            ("code", code), ("typed", typed), ("binary", binary), ("letters", letters), ("addresses", addresses), ("blobs", blobs),
        ]
    }

    /// Every token of a prefix's lex that [`settled_count`] calls settled is
    /// the token the whole input's lex makes there; and the lex of the input
    /// from the last settled token's end that opens no token reading back, its
    /// bytes before gone and its blob runs moved to it, makes the whole lex's
    /// tokens from there on. That is what a stream cutting there reads, at
    /// every prefix of every corpus, some of the cuts inside a line.
    #[test]
    fn a_settled_cut_lexes_as_the_whole_input_does() {
        let mut declared = crate::custom::ShapeSet::new();
        declared.declare("order = `[A-Z]{3}-[0-9]{4}`", crate::custom::Precedence::Before).expect("declare the shape");
        let none = crate::custom::ShapeSet::new();
        let mut kinded = crate::custom::ShapeSet::new();
        kinded.declare_kind("pair = \\W \"=\" \\N").expect("declare the kind");
        let mut orders = vec![0u8; 200];
        orders.extend_from_slice(b"ABC-1234");
        orders.extend_from_slice(&[0u8; 30]);
        orders.extend_from_slice(b"XYZ-0007 order QRS-12 near\x01DEF-9000 key = 42\x00\x00k2=7");
        orders.extend_from_slice(&[0u8; 50]);
        let mut corpora = reaching_corpora();
        corpora.push(("orders", orders));
        for (name, input) in corpora {
            for shapes in [&none, &declared, &kinded] {
                settled_cuts_lex_as_the_whole_input_does(name, &input, shapes);
            }
        }
    }

    /// [`a_settled_cut_lexes_as_the_whole_input_does`] for one corpus under
    /// one set of shapes.
    fn settled_cuts_lex_as_the_whole_input_does(name: &str, input: &[u8], shapes: &crate::custom::ShapeSet) {
        let lexed = |bytes: &[u8], runs: &[(usize, usize)]| -> Vec<Token> {
            let mut toks = Vec::new();
            lex_into_with_blobs(bytes, runs, shapes, &mut toks);
            toks
        };
        let spans = |toks: &[Token], by: usize| -> Vec<(TokenKind, usize, usize)> {
            toks.iter().map(|t| (t.kind, t.start() + by, t.end() + by)).collect()
        };
        {
            let blobs = blob_runs(input);
            let whole = spans(&lex_with_shapes(input, &blobs, shapes, 0), 0);
            assert_eq!(spans(&lexed(input, &blobs), 0), whole, "{name}: a lex reading the runs is the lex");
            let mut inside_a_line = 0usize;
            for p in 0..=input.len() {
                let prefix = &input[..p];
                let toks = lexed(prefix, &blobs);
                let settled = settled_count(prefix, &toks, &blobs, shapes);
                assert_eq!(spans(&toks[..settled], 0), whole[..settled], "{name}: the settled tokens of the first {p} bytes");
                let ends_at = |k: usize| if k == 0 { 0 } else { toks[k - 1].end() };
                let kept = (0..=settled)
                    .rev()
                    .find(|&k| k == 0 || !reads_back(input, ends_at(k)))
                    .unwrap_or(0);
                let cut = ends_at(kept);
                let moved: Vec<(usize, usize)> =
                    blobs.iter().filter(|&&(_, end)| end > cut).map(|&(start, end)| (start.saturating_sub(cut), end - cut)).collect();
                assert_eq!(
                    spans(&lexed(&input[cut..], &moved), cut),
                    whole[kept..],
                    "{name}: the lex resumed at {cut}, settled from the first {p} bytes"
                );
                inside_a_line += usize::from(cut > 0 && input[cut - 1] != b'\n');
            }
            assert!(inside_a_line > 0, "{name}: a settled cut is inside a line");
        }
    }

    /// Words with runs of base64 between them, which the lex collapses into
    /// blob tokens.
    fn blobbed() -> Vec<u8> {
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut out = Vec::new();
        for line in 0..200 {
            out.extend_from_slice(format!("line {line} = ").as_bytes());
            for _ in 0..(40 + line % 90) {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                out.push(alphabet[(state % 64) as usize]);
            }
            out.extend_from_slice(b" (done)\n");
        }
        out
    }

    /// Brackets nested deep, left open, stray and crossed, beside code, text
    /// and blobs.
    fn bracket_inputs() -> Vec<Vec<u8>> {
        let mut deep = Vec::new();
        for _ in 0..5000 {
            deep.extend_from_slice(b"[{(");
        }
        deep.extend_from_slice(b" x ");
        for _ in 0..4000 {
            deep.extend_from_slice(b")}]");
        }
        vec![
            deep,
            b")) ]} ([)] {(}) [[ ((".to_vec(),
            b"(".to_vec(),
            b")".to_vec(),
            Vec::new(),
            blobbed(),
            include_bytes!("lexer.rs").to_vec(),
            include_bytes!("supertoken.rs").to_vec(),
        ]
    }

    #[test]
    fn the_chain_of_opens_pairs_brackets_as_a_stack_of_them_does() {
        assert!(lex(&blobbed()).iter().any(|t| matches!(t.kind, TokenKind::Base64 | TokenKind::Other)), "the blobs collapse");
        for input in bracket_inputs() {
            let toks = lex(&input);
            let (mates, _) = paired_by_a_stack(&toks);
            assert_eq!(toks.iter().map(Token::mate).collect::<Vec<_>>(), mates, "the mates over {} bytes", input.len());
            let (chunk, seams) = lex_chunk(&input, &blob_runs(&input), 0);
            assert_eq!(chunk, toks);
            assert_eq!(seams, paired_by_a_stack(&chunk).1, "the seams a chunk of {} bytes leaves", input.len());
        }
    }

    #[test]
    fn a_counted_and_stored_lex_makes_the_tokens_the_lex_makes() {
        let folder = std::env::temp_dir();
        let empty = crate::custom::ShapeSet::new();
        let mut declared = crate::custom::ShapeSet::new();
        declared.declare_text("kind assign = \\W \"=\" \\N").expect("declares");
        let sets = [&empty, &declared, crate::library::standard()];
        let mut inputs = bracket_inputs();
        inputs.push(b"f(x = 1) y = 2 (z = 3".to_vec());
        for input in &inputs {
            for set in sets {
                let lexed = lex_with_shapes_as::<Standard>(input, set);
                let compressed = lex_with_shapes_as::<Compress>(input, set);
                for place in [Placement::Measured, Placement::Spill(folder.clone())] {
                    let stored = lex_stored_as::<Standard>(input, set, &place).expect("stores");
                    assert_eq!(stored.as_slice(), &lexed[..], "{} bytes under the standard profile", input.len());
                    let stored = lex_stored_as::<Compress>(input, set, &place).expect("stores");
                    assert_eq!(stored.as_slice(), &compressed[..], "{} bytes under the compress profile", input.len());
                }
            }
        }
    }

    #[test]
    fn a_kind_from_a_pattern_fuses_its_match_into_one_token_and_pairs_the_brackets_again() {
        let mut set = crate::custom::ShapeSet::new();
        set.declare_text("kind assign = \\W \"=\" \\N").expect("declares");
        let input = b"f(x = 1) y";
        let toks = lex_with_shapes(input, &[], &set, 0);
        let kinds: Vec<TokenKind> =
            toks.iter().filter(|t| t.is_significant()).map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Word,
                TokenKind::Open(BracketKind::Paren),
                TokenKind::Custom(0),
                TokenKind::Close(BracketKind::Paren),
                TokenKind::Word,
            ]
        );
        let open = toks
            .iter()
            .position(|t| t.kind == TokenKind::Open(BracketKind::Paren))
            .expect("an open");
        let close = toks
            .iter()
            .position(|t| t.kind == TokenKind::Close(BracketKind::Paren))
            .expect("a close");
        assert_eq!(toks[open].mate(), Some(close));
        assert_eq!(toks[close].mate(), Some(open));
        let pat = crate::parser::parse_with_shapes("\\{assign}", &set).expect("parses");
        let spans = crate::engine::scan_with_shapes(&pat, input, &set);
        assert_eq!(spans.len(), 1);
        assert_eq!((spans[0].start(), spans[0].end()), (2, 7));
    }

    /// What the lexer reads `text` as, each token's text and kind.
    fn read(text: &str) -> Vec<(&str, TokenKind)> {
        lex(text.as_bytes()).iter().filter(|t| t.is_significant()).map(|t| (&text[t.start()..t.end()], t.kind)).collect()
    }

    /// The dot closing a sentence leaves an email, an address, a block, a
    /// time's zone and a path whole, and is a token of its own.
    #[test]
    fn a_sentence_s_final_dot_leaves_the_token_before_it_whole() {
        let cases = [
            ("bob@x.com", TokenKind::Email),
            ("10.1.2.3", TokenKind::Ip),
            ("10.0.0.0/8", TokenKind::Cidr),
            ("2026-11-04T01:02:03Z", TokenKind::Timestamp),
            ("2026-11-04T01:02:03+05:30", TokenKind::Timestamp),
            ("/var/log/a.log", TokenKind::Path),
            ("C:\\x\\y.txt", TokenKind::Path),
            ("./a/b.txt", TokenKind::Path),
            ("https://a.com/x", TokenKind::Url),
            ("1.2.3-rc.1", TokenKind::Version),
            ("1.2.3+build.5", TokenKind::Version),
        ];
        for (token, kind) in cases {
            for closing in [".", "..", ".)"] {
                let text = format!("see {token}{closing} next");
                let got = read(&text);
                assert_eq!(got[1], (token, kind), "{text}");
                assert_eq!(got[2].0, ".", "{text}");
            }
        }
    }

    /// A separator with a letter or digit after it still joins: a fifth part
    /// is no address, a longer dotted name no email ends early, and the
    /// separator after a time's zone begins another time.
    #[test]
    fn a_separator_before_more_of_the_token_still_joins_it() {
        assert_ne!(read("1.2.3.4.5")[0], ("1.2.3.4", TokenKind::Ip));
        assert_ne!(read("10.1.2.3.example")[0], ("10.1.2.3", TokenKind::Ip));
        assert_ne!(read("10.0.0.0/8.1")[0], ("10.0.0.0/8", TokenKind::Cidr));
        assert_eq!(read("bob@x.com.au")[0], ("bob@x.com.au", TokenKind::Email));
        assert_eq!(read("12:30:45-13:00:00")[0].1, TokenKind::Timestamp);
        assert_ne!(read("12:30:45-13:00:00")[0].0, "12:30:45-13:00:00");
        assert_ne!(read("00:1a:2b:3c:4d:5e:6f")[0], ("00:1a:2b:3c:4d:5e", TokenKind::Mac));
        assert_eq!(read("the 00:1a:2b:3c:4d:5e: next")[1], ("00:1a:2b:3c:4d:5e", TokenKind::Mac));
    }

    /// An email address has letters of any script, with their combining marks,
    /// in the local part, in the domain name or in both.
    #[test]
    fn an_address_with_letters_of_any_script_is_one_email() {
        let addresses = [
            "jürgen@müller.de", "jurgen@müller.de", "jürgen@mueller.de", "ju\u{308}rgen@mu\u{308}ller.de", "Dörte@Sörensen.example.com",
            "5émile@example.com", "Pelé@example.com", "internationalé@example.com", "kɔkɔ@example.com", "иван@пример.рф",
            "иван1990@example.com", "чебурашка@ящик-с-апельсинами.рф", "二ノ宮@黒川.日本", "χρήστης@παράδειγμα.ελ", "संपर्क@डाटामेल.भारत", "用户@例子.广告", "用户@example.com", "张三1990@例子.中国", "ann@例子.中国",
            "山田タロウ@例え.テスト", "사용자@예시.한국", "ผู้ใช้@ตัวอย่าง.ไทย", "משתמש@דוגמה.ישראל", "مستخدم@مثال.السعودية",
            "_ann@example.com", "ann@xn--mller-kva.de", "ivan@xn--e1afmkfd.xn--p1ai",
        ];
        for address in addresses {
            for (before, after) in [("", ""), ("to ", " now"), ("<", ">"), ("x=", ",y"), ("", "."), ("", "-->"), ("(", ").")] {
                let text = format!("{before}{address}{after}");
                assert!(read(&text).contains(&(address, TokenKind::Email)), "{text}: {:?}", read(&text));
            }
        }
        for text in ["用户@例子", "ann@例子", "ü@host", "é@", "a@b.c谢谢", "ann@example.1é", "谢谢"] {
            assert!(read(text).iter().all(|t| t.1 != TokenKind::Email), "{text}: {:?}", read(text));
        }
    }

    /// A text in another script directly before or after an address is not a
    /// part of it. In a script without spaces, digits after a word are an
    /// address of their own.
    #[test]
    fn a_text_in_another_script_beside_an_address_is_not_a_part_of_it() {
        use TokenKind::{Email, Number, Punct, Word};
        let cases: [(&str, &[(&str, TokenKind)]); 10] = [
            ("请联系ann@example.com谢谢", &[("请联系", Word), ("ann@example.com", Email), ("谢谢", Word)]),
            ("メールはann.lee@example.co.jpまで", &[("メールは", Word), ("ann.lee@example.co.jp", Email), ("まで", Word)]),
            ("이메일은ann@example.com으로", &[("이메일은", Word), ("ann@example.com", Email), ("으로", Word)]),
            ("пишитеann@example.comспасибо", &[("пишите", Word), ("ann@example.com", Email), ("спасибо", Word)]),
            ("发到12345@qq.com即可", &[("发到", Word), ("12345@qq.com", Email), ("即可", Word)]),
            ("联系.ann@example.com-谢谢", &[("联系", Word), (".", Punct), ("ann@example.com", Email), ("-", Punct), ("谢谢", Word)]),
            ("第5章ann@x.org", &[("第5章", Word), ("ann@x.org", Email)]),
            ("5章ann@x.org", &[("5", Number), ("章", Word), ("ann@x.org", Email)]),
            ("ann@x.org的邮箱.txt", &[("ann@x.org", Email), ("的邮箱", Word), (".", Punct), ("txt", Word)]),
            ("①ann@x.org②bob@x.org", &[("①", Punct), ("ann@x.org", Email), ("②", Punct), ("bob@x.org", Email)]),
        ];
        for (text, tokens) in cases {
            assert_eq!(read(text), tokens, "{text}");
        }
    }

    /// An address with a letter beyond ASCII goes before a shape that is tried
    /// after the built-in kinds, as one of ASCII letters does.
    #[test]
    fn an_address_goes_before_a_shape_tried_after_the_built_in_kinds() {
        let mut set = crate::custom::ShapeSet::new();
        set.declare("run = `[^ ]{1,40}`", crate::custom::Precedence::After).expect("declares");
        for address in ["ann@example.com", "jürgen@example.com", "用户@例子.广告", "ann@müller.de", "u\u{308}mit@example.com"] {
            let text = format!("{address} jürgen {address}");
            let kinds: Vec<TokenKind> = lex_with_shapes(text.as_bytes(), &blob_runs(text.as_bytes()), &set, 0)
                .iter()
                .filter(|t| t.is_significant())
                .map(|t| t.kind)
                .collect();
            assert!(matches!(kinds[..], [TokenKind::Email, TokenKind::Custom(_), TokenKind::Email]), "{address}: {kinds:?}");
        }
    }

    /// A URL leaves out the punctuation closing the text around it, and a
    /// closing bracket only where the URL did not open it, however they mix.
    /// The expected ends are what GitHub's autolinks give, read off goldmark's
    /// through Hugo, but for the marks this rule treats differently: `;` and
    /// `}` leave the URL, and `*` `_` `~` stay in it.
    #[test]
    fn a_url_leaves_out_the_punctuation_closing_the_text_around_it() {
        let cases = [
            ("see https://a.com/x. next", "https://a.com/x"),
            ("see https://a.com/x, next", "https://a.com/x"),
            ("see https://a.com/x; next", "https://a.com/x"),
            ("see https://a.com/x: next", "https://a.com/x"),
            ("see https://a.com/x! next", "https://a.com/x"),
            ("see https://a.com/x? next", "https://a.com/x"),
            ("see https://a.com/x) next", "https://a.com/x"),
            ("see https://a.com/x] next", "https://a.com/x"),
            ("see https://a.com/x} next", "https://a.com/x"),
            ("see https://a.com/x.. next", "https://a.com/x"),
            ("see https://a.com/x.) next", "https://a.com/x"),
            ("see https://a.com/x). next", "https://a.com/x"),
            ("see `https://a.com/x` next", "https://a.com/x"),
            ("see `https://a.com/x`. next", "https://a.com/x"),
            ("see (https://a.com/x) next", "https://a.com/x"),
            ("see https://a.com/x(a) next", "https://a.com/x(a)"),
            ("see (https://a.com/x(a)) next", "https://a.com/x(a)"),
            ("see https://a.com/a(b(c)d)e) next", "https://a.com/a(b(c)d)e"),
            ("see https://a.com/x?a=1, next", "https://a.com/x?a=1"),
            ("see https://a.com/a,b next", "https://a.com/a,b"),
            ("see https://a.com/x/ next", "https://a.com/x/"),
            ("see https://a.com/x' next", "https://a.com/x'"),
            ("see https://a.com/x* next", "https://a.com/x*"),
            ("see https://a.com/x_ next", "https://a.com/x_"),
            ("see https://a.com/x~ next", "https://a.com/x~"),
        ];
        for (text, url) in cases {
            assert_eq!(read(text).iter().find(|t| t.1 == TokenKind::Url), Some(&(url, TokenKind::Url)), "{text}");
        }
        assert!(read("see https://... next").iter().all(|t| t.1 != TokenKind::Url), "punctuation alone is no URL");
    }

    /// A path keeps a last component of dots alone, so a parent directory and
    /// Go's package wildcard read as they did.
    #[test]
    fn a_path_keeps_a_last_component_of_dots() {
        for path in ["../..", "/a/..", "./...", "/a/."] {
            assert_eq!(read(path)[0], (path, TokenKind::Path), "{path}");
        }
    }

    fn kinds(input: &str) -> Vec<TokenKind> {
        lex(input.as_bytes()).iter().map(|t| t.kind).collect()
    }

    #[test]
    fn a_path_separator_is_not_an_address() {
        // `::` between identifiers is two punctuation tokens: an address
        // writes at least one group of at most four hex digits and ends
        // before a word byte, and without a `::` it writes eight of them.
        let sep = vec![TokenKind::Word, TokenKind::Punct, TokenKind::Punct, TokenKind::Word];
        assert_eq!(kinds("std::alpha"), sep);
        assert_eq!(kinds("Vec::new"), sep);
        assert_eq!(kinds("::"), vec![TokenKind::Punct, TokenKind::Punct]);
        assert_eq!(kinds("deadbeef::1"), vec![TokenKind::Word, TokenKind::Ip]);
        assert_eq!(
            kinds("a:b:c"),
            vec![TokenKind::Word, TokenKind::Punct, TokenKind::Word, TokenKind::Punct, TokenKind::Word]
        );
        for addr in [
            "fe80::1",
            "::1",
            "2001:db8::ff00:42:8329",
            "2001:0db8:85a3:0000:0000:8a2e:0370:7334",
            "a::b",
            "fe80::",
        ] {
            assert_eq!(kinds(addr), vec![TokenKind::Ip], "{addr}");
        }
        assert_eq!(kinds("12:30:45"), vec![TokenKind::Timestamp]);
    }

    /// An address writes its last two groups as an IPv4 address or all eight in
    /// digits, and the dot before a port ends it.
    #[test]
    fn an_ipv6_address_is_read_in_each_form_of_rfc_4291() {
        for addr in [
            "::ffff:10.0.0.7",
            "::10.0.0.7",
            "64:ff9b::192.0.2.33",
            "0:0:0:0:0:ffff:10.0.0.7",
            "1:2:3:4:5:6:10.0.0.7",
            "0:0:0:0:0:0:0:1",
            "1:2:3:4:5:6:7:8",
        ] {
            assert_eq!(read(addr), [(addr, TokenKind::Ip)], "{addr}");
        }
        for (text, addr) in [
            ("[::ffff:10.0.0.7]:51022", "::ffff:10.0.0.7"),
            ("::ffff:10.0.0.7.51022: Flags", "::ffff:10.0.0.7"),
            ("fe80::1.5353: x", "fe80::1"),
            ("from ::ffff:10.0.0.7, next", "::ffff:10.0.0.7"),
        ] {
            assert!(read(text).contains(&(addr, TokenKind::Ip)), "{text}: {:?}", read(text));
        }
        for text in ["1:2:3:4:5:6:7", "1:2:3:4:5:10.0.0.7", "12:30:45"] {
            assert!(read(text)[0].1 != TokenKind::Ip, "{text}: {:?}", read(text));
        }
    }

    /// The last pairs of a longer list, such as a certificate's fingerprint, are
    /// neither a MAC address nor an IPv6 address; one group before an address is
    /// a label or the number of a line.
    #[test]
    fn the_end_of_a_longer_list_is_no_address() {
        let address = |t: &(&str, TokenKind)| matches!(t.1, TokenKind::Mac | TokenKind::Ip);
        for sep in [":", "-"] {
            for pairs in [10, 16, 20, 32] {
                let list = (0..pairs).map(|k| format!("{:02X}", (k * 37 + 0xA1) % 256)).collect::<Vec<_>>().join(sep);
                for text in [list.clone(), format!("Fingerprint={list}"), format!("{list}\nnext")] {
                    assert!(!read(&text).iter().any(address), "{text}: {:?}", read(&text));
                }
            }
        }
        assert!(!read("00-1A-2B-FF-FE-3C-4D-5E").iter().any(address), "an EUI-64 is no MAC address");
        assert!(!read("1:2:3:4:5:6:7:8:9:10").iter().any(address), "ten numbers are no address");
        for (text, addr) in [
            ("12:AB:CD:EF:01:23:45", ("AB:CD:EF:01:23:45", TokenKind::Mac)),
            ("7-AB-CD-EF-01-23-45", ("AB-CD-EF-01-23-45", TokenKind::Mac)),
            ("12:2001:db8:0:0:0:0:0:1", ("2001:db8:0:0:0:0:0:1", TokenKind::Ip)),
        ] {
            assert_eq!(read(text).last(), Some(&addr), "{text}");
        }
    }

    /// A rate written without a space is one quantity, and a slash before
    /// anything else ends the size or the duration before it.
    #[test]
    fn a_rate_without_a_space_is_one_quantity() {
        for rate in ["10MB/s", "10KiB/s", "5B/s", "5m/s", "1.5GB/s"] {
            assert_eq!(read(rate), [(rate, TokenKind::Quantity)], "{rate}");
        }
        assert_eq!(read("100MB/5")[0], ("100MB", TokenKind::ByteSize));
        assert_eq!(read("5m/x")[0], ("5m", TokenKind::Duration));
        assert_eq!(read("3h20m/s")[0], ("3h20m", TokenKind::Duration));
    }

    /// A URL ends at a control byte, as at the NUL between two strings of a
    /// program and at the escape byte of a terminal's color.
    #[test]
    fn a_url_ends_at_a_control_byte() {
        for end in ["\0", "\u{1b}[0m", "\u{7f}", "\u{1}", "\r\n", "\t"] {
            let text = format!("https://a.com/x{end}next");
            assert_eq!(read(&text)[0], ("https://a.com/x", TokenKind::Url), "before {end:?}");
        }
    }

    /// A long run costs one read, whichever token each of its words could open.
    /// Read again from each word, one of these would take a minute or more;
    /// read once it takes a few milliseconds.
    #[test]
    fn a_long_run_is_read_once_and_not_once_for_each_word() {
        let units = [
            "a.", "a-", "a%", "1.", "1-", "1:", "a:", "ab:", "+1.", "4111-", "eyJ-", "eyJ.", "1.2.3-", "abc/", "abc+", "\\\"", "\\'",
            "é", "é.", "1é-", "联a.", "联1", "x\u{301}",
        ];
        for unit in units {
            for tail in ["z", "_", "=x", "@", "@a", "@a.bc", "://", "\"", "' "] {
                let mut input = unit.repeat(1 << 18).into_bytes();
                input.extend_from_slice(tail.as_bytes());
                let clock = std::time::Instant::now();
                let tokens = lex(&input).len();
                let strings = crate::parallel_lex::quoted_spans(&input).len();
                let took = clock.elapsed();
                assert!(took.as_secs() < 10, "{unit:?} and {tail:?}: {tokens} tokens and {strings} strings in {took:?}");
            }
        }
    }

    #[test]
    fn recognizer_gates_skip_only_refusals() {
        // Every typed shape the chain recognizes, each also in a form one
        // byte short of it, plus the plain identifiers and numbers the gates
        // exist to spare, and runs that a walk reads to their end for nothing.
        // The gated chain, which keeps what its walks found, must agree at
        // every position a typed token could start with the ungated one, which
        // keeps nothing.
        let corpus = concat!(
            "a.b.c-d%e.f x.y.z://. x.y.z:// a.b@c.d.e 1.2.3-1.2.3-rc.1_ 1.2.3-a+b.c-1.2.3-d_ 1.2.3-a.b. 1.2.3-a.1.2.3-b+c\n",
            "eyJa-eyJb-eyJ.c eyJ.eyJ-eyJ eyJa-eyJb.eyJc.d abc/def/ghi/jkl/m=x abc+def+ghi+jkl+mn abc/def/ghi/jk==\n",
            "AB:CD:EF:01:23:45:67:89:0A:1B AB-CD-EF-01-23-45-67-89 7:AB:CD:EF:01:23:45 1:2:3:4:5:6:7:8:9:10:11 a:b:c:d\n",
            "https://example.com/a?b=1 svn+ssh://host/x ftp.example.com eyJhbGci.eyJzdWI.SflKx eyJ\n",
            "+1 555-123-4567 550e8400-e29b-41d4-a716-446655440000 550e8400-e29b 00:1a:2b:3c:4d:5e 00-1a-2b\n",
            "d41d8cd98f00b204e9800998ecf8427e da39a3ee5e6b4b0d3255bfef95601890afd80709 d41d8cd98f00b204e9800998ecf8427eX\n",
            "192.168.1.0/24 192.168.1.1 10.0.0.256 1234 fe80::1 2001:db8::ff00:42:8329 12:30 12:30:45 ::1\n",
            "user@example.com first.last+tag@mail.co a.b-c%d@x.y user@ user_name@host.org _ann@x.org- ann@xn--p1ai.xn--p1ai\n",
            "jürgen@müller.de jurgen@müller.de 5émile@x.org internationalé@x.org ann@例子.中国 ann@example.com谢谢 5é 5°C 90日 x_é@\n",
            "4111111111111111 4111 1111 1111 1111 4111-1111-1111-1111 1234567890123 12345678901234567\n",
            "698 27 54 164 196 330 3782 822463 10005 4111 1111 1111 1111 003 4111 1111-1111 1111 10000 00000 00009\n",
            "212-555-1234 1-800-555-0199 123-456-7890 555-123-4567 2024-01-02 12-34-56 +1 555-123-4567\n",
            "+44 20 7123 4567 +33 1 42 68 53 00 +5 10 20 30 40 +3.5 7 8 9 10 11 +1.555.123.4567 +55 10 20 30 40\n",
            "37.7749,-122.4194 55.7558, 37.6173 12.5,34.7 1.25,2.50,3.75 40.7,-74.0 x,37.7749,-122.4194\n",
            "40.7128,-74.0060 -33.8688, 151.2093 12,34 $1,234.56 $5 $ v1.2.3 1.2.3 1.2 version\n",
            "10MB 1.5GiB 512KB 10M 50% 12.5% 1500ms 2.5s 3h20m 5string 5x 90s\n",
            "10MB/s 10KiB/s 5B/s 5m/s 3km/h 100MB/5 5m/x 3h20m/s 5120 ms=48 5120 ms:48 12 ms: ok 5 GB/s=4\n",
            "::ffff:10.0.0.7 ::10.1.2.3 ::ffff:10.0.0.7.51022 ::ffff:10.0.0.256 0:0:0:0:0:0:0:1 1:2:3:4:5:6:10.0.0.7 fe80::1.53\n",
            "#fff #a1b2c3 #ab C:\\Users\\x D:/data ./rel/path ../up ~/home /usr/bin a/b </div>\n",
            "SGVsbG8gV29ybGQhIQ== YWJjZGVmZ2hpamtsbW5vcA abcdefghijklmnop_x abc+def/ghi+jkl/mnop==\n",
            "2024-01-02 2024-01-02T12:30:00 2024-1-2 let value_123 = 4551 ; call_7(alpha, beta, 7) ;\n",
            "key_9: item_9, item_10 ; if (cond_3) { do_3(x) ; } snake_case_name CamelCase x_ _y 0x1F 007\n",
            "e ey eyJ eyJa.b.c beyJa.b.c plain, word; text) tail. 42, 1234 56789 1234-5678 4111 1111 9 0 007. 1e5 12x 3rd\n",
            "abcdefghijklm abcdefghijklmn abcdefghijklmn+ word/ word: word- word@ word% 123456789012 1234567890123 12345:\n",
            "Sep 14 18:50:53 Sep  5 03:04:05 Dec 31 23:59:59 Sep 14 apples Sep 99 10:00:00 dec 1 10:00\n",
            "10/Oct/2000:13:55:36 -0700 10/Oct/2000:13:55:36 10/Xyz/2000:13:55:36 2026-09-01T12:00:00Z\n",
            "2026-09-01T12:00:00.123456+02:00 2026-09-01 12:00:00 12:30:45-13:00:00 12:30-13:00 12:30:45 -0700\n",
        );
        let input = corpus.as_bytes();
        let mut ahead = Ahead::default();
        for i in 0..input.len() {
            if !typed_token_possible(input[i]) {
                continue;
            }
            let facts = RunFacts::at(input, i);
            let gated = try_typed_token_chain(input, i, Some(&facts), &mut ahead);
            let ungated = try_typed_token_chain(input, i, None, &mut Ahead::default());
            assert_eq!(
                gated,
                ungated,
                "at {i} ({:?})",
                String::from_utf8_lossy(&input[i..(i + 24).min(input.len())])
            );
        }
    }

    /// An unsigned token ends with its second dot, whatever follows, and a dot
    /// after a signed token stays outside it.
    #[test]
    fn a_token_without_a_signature_is_one_jwt() {
        let unsigned = "eyJhbGciOiJub25lIn0.eyJzdWIiOiJldmUiLCJleHAiOjE3NzI1MzU2MDB9.";
        let jwts = |input: &str| -> Vec<String> {
            lex(input.as_bytes())
                .iter()
                .filter(|t| t.kind == TokenKind::Jwt)
                .map(|t| input[t.start()..t.end()].to_string())
                .collect()
        };
        for after in ["", "\n", "\r\nnext", " ok", ", ok", "; ok", ")", "\\", ".", "/x"] {
            assert_eq!(jwts(&format!("eve {unsigned}{after}")), [unsigned], "before {after:?}");
        }
        assert_eq!(kinds(&format!("{unsigned},ok")), [TokenKind::Jwt, TokenKind::Punct, TokenKind::Word]);
        assert_eq!(jwts(&format!("See {unsigned}c2ln. Next")), [format!("{unsigned}c2ln")]);
        for two_segments in ["eyJhbGciOiJub25lIn0.eyJzdWIiOiJldmUifQ", "eyJhbGciOiJub25lIn0.eyJzdWIiOiJldmUifQ next.", "eyJhbGciOiJub25lIn0..sig"] {
            assert!(jwts(two_segments).is_empty(), "{two_segments}");
        }
    }

    #[test]
    fn jwt_and_credit_card() {
        // JWT: three base64url segments, anchored by the eyJ header prefix.
        assert_eq!(
            kinds("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.SflKxwRJSMeKKF2QT4fwpMeJf"),
            vec![TokenKind::Jwt]
        );
        // A plain dotted identifier / semver is not a JWT.
        assert!(!kinds("1.2.3").contains(&TokenKind::Jwt));
        assert!(!kinds("a.b.c").contains(&TokenKind::Jwt));
        // Credit card: Luhn-valid, contiguous or in an issuer's grouping.
        assert_eq!(kinds("4111 1111 1111 1111"), vec![TokenKind::CreditCard]);
        assert_eq!(kinds("4111-1111-1111-1111"), vec![TokenKind::CreditCard]);
        assert_eq!(kinds("4111111111111111"), vec![TokenKind::CreditCard]);
        assert_eq!(kinds("3782 822463 10005"), vec![TokenKind::CreditCard], "fifteen digits, 4-6-5");
        assert_eq!(kinds("3056 930902 5904"), vec![TokenKind::CreditCard], "fourteen digits, 4-6-4");
        assert_eq!(
            kinds("4111 1111 1111 1111 003"),
            vec![TokenKind::CreditCard],
            "nineteen digits, 4-4-4-4-3"
        );
        // A 16-digit run that fails Luhn is a plain number, not a card.
        assert!(!kinds("1234567812345678").contains(&TokenKind::CreditCard));
    }

    #[test]
    fn digit_groups_in_no_issuers_layout_are_the_numbers_they_look_like() {
        // Luhn-valid as a whole, laid out as no card is: six numbers.
        let numbers = |s: &str| kinds(s).into_iter().filter(|k| *k == TokenKind::Number).count();
        assert!(!kinds("698 27 54 164 196 330").contains(&TokenKind::CreditCard));
        assert_eq!(numbers("698 27 54 164 196 330"), 6);
        assert!(!kinds("10000 00000 00009").contains(&TokenKind::CreditCard), "5-5-5, Luhn-valid");
        assert!(!kinds("4111 1111-1111 1111").contains(&TokenKind::CreditCard), "two separators");
        assert!(!kinds("4111 1111 1111 11111").contains(&TokenKind::CreditCard), "a five-digit group");
        // A card followed by a number is the card, then the number.
        let then_number = kinds("4111 1111 1111 1111 42");
        assert_eq!(then_number.first(), Some(&TokenKind::CreditCard));
        assert_eq!(then_number.last(), Some(&TokenKind::Number));
        assert_eq!(numbers("4111 1111 1111 1111 42"), 1);
    }

    #[test]
    fn a_luhn_valid_run_no_card_network_issues_is_a_number() {
        // Each passes Luhn, and none opens with a prefix a network issues at
        // its length: an epoch time in milliseconds, a nineteen-digit id, a
        // run opening with 9, and fifteen digits opening as a Visa, which
        // issues 13, 16 or 19.
        for run in ["1696758363000", "1234567890123456785", "9111111111111110", "411111111111116"] {
            assert_eq!(kinds(run), vec![TokenKind::Number], "{run}");
        }
        assert_eq!(kinds("2200000000000004"), vec![TokenKind::CreditCard], "a Mir number");
        assert_eq!(kinds("4111111111111111"), vec![TokenKind::CreditCard], "a Visa number");
    }

    #[test]
    fn runs_of_separate_numbers_never_lex_as_a_card() {
        // Lines of one to ten digit groups of one to four digits each, the
        // shape of a table row or a measurement stream. Luhn passes about a
        // tenth of them as a whole. A line holding no run of groups laid out
        // as a card must not lex as one; a line that does hold such a run is
        // counted instead, since those groups are what a card looks like and
        // nothing in the bytes separates the two.
        let mut state = 0x9e37_79b9u32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        let card_shaped = |widths: &[usize]| {
            (0..widths.len())
                .any(|i| CARD_LAYOUTS.iter().any(|l| widths[i..].starts_with(l)))
        };
        let mut lines = 0usize;
        let mut fused = 0usize;
        let mut shaped = 0usize;
        for _ in 0..10_000 {
            let n = 1 + next() % 10;
            let mut widths: Vec<usize> = Vec::new();
            let mut line = String::new();
            for _ in 0..n {
                let width = (1 + next() % 4) as usize;
                widths.push(width);
                let value = next() % 10u32.pow(width as u32);
                line.push_str(&format!("{value:0width$} "));
            }
            if card_shaped(&widths) {
                shaped += 1;
                continue;
            }
            lines += 1;
            if lex(line.as_bytes()).iter().any(|t| t.kind == TokenKind::CreditCard) {
                fused += 1;
            }
        }
        assert!(lines > 9_000, "{lines} lines generated, {shaped} card-shaped");
        assert_eq!(fused, 0, "{fused} of {lines} lines of separate numbers lexed as a card");
    }

    #[test]
    fn base64_geo_phone() {
        // Base64: mult-of-4, >= 16, with padding or charset diversity.
        assert!(kinds("aGVsbG8gd29ybGQhIQ==").contains(&TokenKind::Base64));
        assert!(kinds("YWJjMTIzWFlaZGVmR0hJ").contains(&TokenKind::Base64));
        // A long lowercase word is not base64 (no diversity, no padding).
        assert!(!kinds("supercalifragilistic").contains(&TokenKind::Base64));
        // Geo: in-range decimals separated by a comma.
        assert!(kinds("37.7749,-122.4194").contains(&TokenKind::Geo));
        assert!(!kinds("12,34").contains(&TokenKind::Geo)); // no decimals
        assert!(!kinds("91.0000,10.0000").contains(&TokenKind::Geo)); // lat out of range
        // Phone: + prefix then 7-15 digits.
        assert_eq!(kinds("+15551234567"), vec![TokenKind::Phone]);
        assert!(!kinds("12345").contains(&TokenKind::Phone)); // no + prefix
    }

    #[test]
    fn a_coordinate_is_a_pair_at_a_points_precision() {
        // Every continent, each written as a mapping service writes it.
        for coord in [
            "37.7749,-122.4194",
            "40.7128,-74.0060",
            "-33.8688, 151.2093",
            "51.5074,-0.1278",
            "35.6762,139.6503",
            "-22.9068,-43.1729",
            "1.3521,103.8198",
            "55.7558, 37.6173",
        ] {
            assert_eq!(kinds(coord), vec![TokenKind::Geo], "{coord}");
        }
        // A row of columns is not a pair, wherever the reading starts.
        for row in ["1.2500,2.5000,3.7500", "1.2500, 2.5000, 3.7500", "0.1111,0.2222,0.3333,0.4444"] {
            assert!(!kinds(row).contains(&TokenKind::Geo), "{row}");
        }
        // A pair coarser than a ten-thousandth of a degree reads as two
        // numbers: at that width it names a region, not a point.
        for coarse in ["12.5,34.7", "40.7,-74.0", "1.25,2.50"] {
            assert!(!kinds(coarse).contains(&TokenKind::Geo), "{coarse}");
        }
    }

    #[test]
    fn a_phone_number_opens_with_an_assigned_country_code() {
        // Written as each country writes it.
        for phone in [
            "+15551234567",
            "+1 555 123 4567",
            "+1-555-123-4567",
            "+1 555-123-4567",
            "+1.555.123.4567",
            "+44 20 7123 4567",
            "+49 30 12345678",
            "+81 3 1234 5678",
            "+33 1 42 68 53 00",
            "+86 10 8888 8888",
            "+351 21 123 4567",
        ] {
            assert_eq!(kinds(phone), vec![TokenKind::Phone], "{phone}");
        }
        // A signed number followed by figures opens with no country code,
        // since zone 5 has no one-digit code and a code is not written
        // across a separator.
        for run in ["+5 10 20 30 40", "+1 2 3 4 5 6 7", "+3 51 234 5678"] {
            assert!(!kinds(run).contains(&TokenKind::Phone), "{run}");
        }
        // A decimal is not a group separator unless every separator is a dot.
        for run in ["+44.5 20 30 40 50", "+3.5 7 8 9 10 11"] {
            assert!(!kinds(run).contains(&TokenKind::Phone), "{run}");
        }
        // Under code 1 the plan is fixed at ten national digits.
        assert!(!kinds("+1 234 5678").contains(&TokenKind::Phone));
        // A leading zero is a trunk prefix, not the start of a code.
        assert!(!kinds("+07 123 456 78").contains(&TokenKind::Phone));
    }

    #[test]
    fn a_north_american_number_is_read_without_its_country_code() {
        for phone in ["212-555-1234", "1-800-555-0199", "800-555-0199", "1-212-555-1234"] {
            assert_eq!(kinds(phone), vec![TokenKind::Phone], "{phone}");
        }
        // An area code or an exchange opening with 0 or 1, or an N11 service
        // code in either place, is not assignable.
        for not_a_number in ["123-456-7890", "555-123-4567", "211-555-1234", "212-411-1234"] {
            assert!(!kinds(not_a_number).contains(&TokenKind::Phone), "{not_a_number}");
        }
        // Space-separated and unbroken ten-digit runs carry no marker.
        assert!(!kinds("212 555 1234").contains(&TokenKind::Phone));
        assert!(!kinds("2125551234").contains(&TokenKind::Phone));
        // A date keeps its own reading.
        assert_eq!(kinds("2024-01-02"), vec![TokenKind::Timestamp]);
    }

    #[test]
    fn rows_of_decimals_never_lex_as_a_coordinate() {
        // Comma-separated decimal rows, the shape of a measurement CSV: two
        // to eight columns, one to six fractional digits, values in 0..100.
        // A two-column row at four or more fractional digits is a coordinate
        // pair in every observable respect and is counted, not asserted.
        let mut state = 0x1357_9bdfu32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        let mut rows = 0usize;
        let mut fused = 0usize;
        for _ in 0..10_000 {
            let columns = 2 + next() % 7;
            let frac = 1 + next() % 6;
            if columns == 2 && frac >= GEO_MIN_FRACTION as u32 {
                continue;
            }
            let sep = if next() % 2 == 0 { "," } else { ", " };
            let mut row = String::new();
            for k in 0..columns {
                if k > 0 {
                    row.push_str(sep);
                }
                let whole = next() % 100;
                let f = next() % 10u32.pow(frac);
                row.push_str(&format!("{whole}.{f:0width$}", width = frac as usize));
            }
            rows += 1;
            if lex(row.as_bytes()).iter().any(|t| t.kind == TokenKind::Geo) {
                fused += 1;
            }
        }
        assert!(rows > 8_000, "{rows} rows generated");
        assert_eq!(fused, 0, "{fused} of {rows} decimal rows lexed as a coordinate");
    }

    #[test]
    fn unicode_letters_join_words() {
        // A multi-byte letter is part of a Word token, never per-byte shards.
        assert_eq!(kinds("\u{03B8}"), vec![TokenKind::Word]); // Greek theta
        assert_eq!(kinds("na\u{EF}ve caf\u{E9}"), vec![
            TokenKind::Word,
            TokenKind::Whitespace,
            TokenKind::Word
        ]);
        // Mixed ASCII + unicode + ASCII stays one word.
        let toks = lex("Gr\u{FC}\u{DF}e42".as_bytes());
        assert_eq!(toks.len(), 1, "one token: {toks:?}");
        assert_eq!(toks[0].kind, TokenKind::Word);
        assert_eq!(toks[0].len(), "Gr\u{FC}\u{DF}e42".len());
    }

    #[test]
    fn cjk_runs_are_single_word_tokens() {
        // The byte-tokenizer failure mode: a CJK char shattering into three
        // byte tokens. Here a CJK run is one Word token, boundaries only at
        // real separators.
        let toks = lex("\u{4E2D}\u{6587}\u{5206}\u{8BCD}".as_bytes()); // 中文分词
        assert_eq!(toks.len(), 1, "one Word token: {toks:?}");
        assert_eq!(toks[0].kind, TokenKind::Word);
        assert_eq!(toks[0].end - toks[0].start, 12, "4 chars x 3 bytes, unsplit");
        // Mixed script: ASCII and CJK words separated by real whitespace.
        assert_eq!(kinds("hello \u{4E16}\u{754C} ok"), vec![
            TokenKind::Word,
            TokenKind::Whitespace,
            TokenKind::Word,
            TokenKind::Whitespace,
            TokenKind::Word
        ]);
        // Japanese mixed kana/kanji joins too (all alphabetic).
        assert_eq!(kinds("\u{65E5}\u{672C}\u{3054}\u{3068}"), vec![TokenKind::Word]);
    }

    #[test]
    fn unicode_non_letters_are_whole_tokens() {
        // An em-dash is one 3-byte Punct token; NBSP is Whitespace.
        let toks = lex("a\u{2014}b".as_bytes());
        let ks: Vec<TokenKind> = toks.iter().map(|t| t.kind).collect();
        assert_eq!(ks, vec![TokenKind::Word, TokenKind::Punct, TokenKind::Word]);
        assert_eq!(toks[1].end - toks[1].start, 3, "em-dash is one whole token");
        assert_eq!(kinds("a\u{A0}b"), vec![
            TokenKind::Word,
            TokenKind::Whitespace,
            TokenKind::Word
        ]);
        // An invalid sequence (a lone continuation byte) still advances.
        assert_eq!(lex(&[0x80, b'a']).len(), 2);
    }

    /// The char at `i` as the standard library's UTF-8 validation reads it,
    /// the reference the hand decoder is held to: a lead byte asks for its
    /// length, and the bytes there are one char where the first valid chunk
    /// the standard library finds in them runs their whole length. Anything
    /// else, a sequence cut short by the end of the input among them, reads
    /// as one replacement char of length 1.
    fn char_at_by_the_standard_library(input: &[u8], i: usize) -> (char, usize) {
        let b0 = input[i];
        if b0 < 0x80 {
            return (char::from(b0), 1);
        }
        let len = match b0 {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => return ('\u{FFFD}', 1),
        };
        if let Some(sequence) = input.get(i..i + len)
            && let Some(chunk) = sequence.utf8_chunks().next()
            && chunk.valid().len() == len
            && let Some(c) = chunk.valid().chars().next()
        {
            return (c, len);
        }
        ('\u{FFFD}', 1)
    }

    #[test]
    fn the_hand_decoder_reads_every_sequence_as_the_standard_library_reads_it() {
        // Every ASCII byte; every byte from 0x80 with every second byte, which
        // holds the stray continuation bytes, the overlong leads C0 and C1 and
        // the leads past U+10FFFF, F5 to FF; every three-byte lead with every
        // second and third byte, which holds the overlongs after E0 and the
        // surrogates after ED; every four-byte lead with every second byte and
        // the bytes at each edge of the continuation range in the last two
        // places, which holds the overlongs after F0 and the values past
        // U+10FFFF after F4. Each sequence is read whole, cut short at every
        // length as the end of the input cuts it, and with an ASCII byte after
        // it, as a char and as a letter.
        let check = |seq: &[u8]| {
            let mut followed = [b'x'; 5];
            followed[..seq.len()].copy_from_slice(seq);
            for input in (1..=seq.len()).map(|cut| &seq[..cut]).chain([&followed[..=seq.len()]]) {
                let want = char_at_by_the_standard_library(input, 0);
                assert_eq!(utf8_char_at(input, 0), want, "{input:02x?}");
                let letter = (want.1 > 1 && want.0.is_alphabetic()).then_some(want.1);
                assert_eq!(utf8_letter_at(input, 0), letter, "{input:02x?}");
            }
        };
        for b0 in 0..0x80u8 {
            check(&[b0]);
        }
        let edges = [0x00u8, 0x7F, 0x80, 0x8F, 0x90, 0x9F, 0xA0, 0xBF, 0xC0, 0xFF];
        for b0 in 0x80..=0xFFu8 {
            for b1 in 0..=0xFFu8 {
                check(&[b0, b1]);
                if (0xE0..=0xEF).contains(&b0) {
                    for b2 in 0..=0xFFu8 {
                        check(&[b0, b1, b2]);
                    }
                }
                if (0xF0..=0xF4).contains(&b0) {
                    for b2 in edges {
                        for b3 in edges {
                            check(&[b0, b1, b2, b3]);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_letter_table_answers_every_char_as_the_standard_library_does() {
        for c in (0..=0x10_FFFF_u32).filter_map(char::from_u32) {
            assert_eq!(is_letter(c), c.is_alphabetic(), "U+{:04X}", u32::from(c));
        }
    }

    #[test]
    fn every_route_between_the_two_forms_lexes_the_same_tokens() {
        // Stretches of plain ASCII long enough to hold whole spans, between
        // stretches that mix in letters beyond ASCII, with brackets paired and
        // unpaired, combining marks and blobs, lexed by the plain form whole,
        // by the span form whole, and in chunks of a byte, of a few bytes, of
        // a span, of several and of the whole input, each sent to the span
        // form by one byte beyond ASCII or by more: the forms make the same
        // tokens and leave the same seams wherever a run ends.
        const BASE64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let plain_pieces: [&str; 3] = ["plain words and_more 123 ", "(a [b] {c}) ", "} (a ] [ "];
        let other_pieces: [&str; 7] = [
            "\u{41c}\u{43e}\u{441}\u{43a}\u{432}\u{430} ",
            "caf\u{e9}s ",
            "\u{6771}\u{4eac}x ",
            "x\u{301}y ",
            "j\u{fc}rgen@m\u{fc}ller.de. ",
            "\u{8054}\u{7cfb}ann@example.com\u{8c22}\u{8c22} ",
            "\u{8054}.\u{7cfb}ann@x ",
        ];
        let mut input = Vec::new();
        let mut x = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let mut plain_only = false;
        while input.len() < 8 * LEX_SPAN {
            // Stretches take turns: plain ASCII for two spans and up, then a
            // mix for half a span and up.
            plain_only = !plain_only;
            let least = if plain_only { 2 * LEX_SPAN } else { LEX_SPAN / 2 };
            let until = input.len() + least + (next() >> 8) as usize % LEX_SPAN;
            while input.len() < until {
                let pick = next();
                if pick % 9 == 8 {
                    for _ in 0..96 {
                        input.push(BASE64[(next() % 64) as usize]);
                    }
                    input.push(b' ');
                } else if plain_only || pick % 2 == 0 {
                    input.extend_from_slice(plain_pieces[(pick >> 8) as usize % 3].as_bytes());
                } else {
                    input.extend_from_slice(other_pieces[(pick >> 8) as usize % other_pieces.len()].as_bytes());
                }
            }
        }
        let blobs = blob_runs(&input);
        assert!(!blobs.is_empty(), "the input holds blobs");
        let longest_plain = input.split(|&b| b >= 0x80).map(<[u8]>::len).max();
        assert!(longest_plain >= Some(2 * LEX_SPAN), "a stretch of plain ASCII holds a whole span");
        let lexed = |route: Route| {
            let mut out = Vec::new();
            let mut seams = Seams::default();
            let shapes = crate::custom::ShapeSet::new();
            lex_routed::<_, Standard>(&input, blobs.iter().copied(), &shapes, &mut out, &mut seams, route);
            (out, seams)
        };
        let plain = lexed(Route::Plain);
        assert!(plain.0 == lex(&input), "the plain form lexes as lex does");
        assert!(!plain.1.open.is_empty() && !plain.1.close.is_empty(), "the input leaves seams");
        assert!(lexed(Route::Spans) == plain, "the span form");
        assert!(lexed(LEX_ROUTE) == plain, "the route where none is named");
        let chunks = [
            (1, 1),
            (2, 1),
            (7, 1),
            (64, 1),
            (64, 8),
            (1000, 1),
            (1000, 100),
            (LEX_SPAN, 1),
            (LEX_SPAN, 512),
            (3 * LEX_SPAN, 1),
            (3 * LEX_SPAN, 1500),
            (usize::MAX, 1),
            (usize::MAX, usize::MAX),
        ];
        for (bytes, beyond) in chunks {
            assert!(lexed(Route::Chunks { bytes, beyond }) == plain, "chunks of {bytes} bytes, {beyond} beyond ASCII");
        }
    }

    #[test]
    fn every_script_lexes_its_words_whole() {
        // Letters of many scripts in one, two, three and four bytes; combining
        // marks, which are letters only where the standard calls them
        // alphabetic; invalid bytes; sequences cut short, at the end of the
        // input and before it. Each Word holds word chars only and ends where
        // the next char is not one, as the standard library reads the chars.
        let samples: [&[u8]; 12] = [
            "\u{41C}\u{43E}\u{441}\u{43A}\u{432}\u{430} \u{438} \u{421}\u{430}\u{43D}\u{43A}\u{442}".as_bytes(),
            "\u{6771}\u{4EAC}\u{90FD} \u{6E0B}\u{8C37}\u{533A}".as_bytes(),
            "\u{1F00}\u{3C1}\u{3C7}\u{1F74} \u{3BB}\u{3CC}\u{3B3}\u{3BF}\u{3C2}".as_bytes(),
            "\u{5E9}\u{5DC}\u{5D5}\u{5DD} \u{645}\u{631}\u{62D}\u{628}\u{627}".as_bytes(),
            "\u{928}\u{92E}\u{938}\u{94D}\u{924}\u{947} \u{926}\u{941}\u{928}\u{93F}\u{92F}\u{93E}".as_bytes(),
            "x\u{303}y e\u{301}t\u{20DD}o".as_bytes(),
            "\u{D55C}\u{AD6D}\u{C5B4} \u{3042}\u{3099}\u{30AB}\u{309B}".as_bytes(),
            "\u{1D518}\u{1D52B}\u{1D526} \u{10437}\u{1F600}a".as_bytes(),
            b"ab\xC3",
            b"\xE2\x82 caf\xC3\xA9 \xF0\x9F\x98",
            b"\xFF\xFE\x80abc\xED\xA0\x80d\xC0\xAFe",
            b"G\xC3\xBC\xC3\x9F\xC3e\xE4\xB8\xADx\xE4\xB8",
        ];
        let word_char_at = |input: &[u8], at: usize| {
            let (c, len) = char_at_by_the_standard_library(input, at);
            (c == '_' || c.is_ascii_alphanumeric() || (len > 1 && c.is_alphabetic()), len)
        };
        for input in samples {
            let toks = lex(input);
            assert!(tiles(input, &toks), "{input:02x?} does not tile");
            for t in toks.iter().filter(|t| t.kind == TokenKind::Word) {
                let mut at = t.start();
                while at < t.end() {
                    let (word, len) = word_char_at(input, at);
                    assert!(word, "{input:02x?}: byte {at} of a Word is no word char");
                    at += len;
                }
                assert_eq!(at, t.end(), "{input:02x?}: a Word ends inside a char");
                assert!(
                    t.end() == input.len() || !word_char_at(input, t.end()).0,
                    "{input:02x?}: the Word at {} stops before a word char",
                    t.start()
                );
            }
        }
    }

    #[test]
    fn classifies_core_kinds() {
        let k = kinds("ab 12 3.5 \"x\" ,");
        assert_eq!(
            k,
            vec![
                TokenKind::Word,
                TokenKind::Whitespace,
                TokenKind::Number,
                TokenKind::Whitespace,
                TokenKind::Number,
                TokenKind::Whitespace,
                TokenKind::Quoted,
                TokenKind::Whitespace,
                TokenKind::Punct,
            ]
        );
    }

    #[test]
    fn pairs_nested_brackets() {
        // f(g(x))
        let toks = lex(b"f(g(x))");
        // indices: 0 f, 1 (, 2 g, 3 (, 4 x, 5 ), 6 )
        assert_eq!(toks[1].kind, TokenKind::Open(BracketKind::Paren));
        assert_eq!(toks[1].mate(), Some(6));
        assert_eq!(toks[3].mate(), Some(5));
        assert_eq!(toks[5].mate(), Some(3));
        assert_eq!(toks[6].mate(), Some(1));
    }

    #[test]
    fn mismatched_close_is_unpaired() {
        // a) has a close with no open.
        let toks = lex(b"a)");
        assert_eq!(toks[1].kind, TokenKind::Close(BracketKind::Paren));
        assert_eq!(toks[1].mate(), None);
    }

    #[test]
    fn char_literal_with_inner_quote_does_not_swallow() {
        // `'"'` is one char literal; the inner `"` must not open a string that
        // eats the following `x`. Tokens: '"' , x.
        let toks: Vec<_> = lex(b"'\"' x").into_iter().filter(Token::is_significant).collect();
        assert_eq!(toks.len(), 2);
        assert_eq!(toks[0].kind, TokenKind::Quoted);
        assert_eq!(toks[1].kind, TokenKind::Word);
    }

    #[test]
    fn rust_lifetime_is_not_a_char_literal() {
        // `'static` has no closing quote in the window, so the apostrophe stays
        // punctuation and `static` is its own word - lifetimes are preserved.
        let toks: Vec<_> = lex(b"&'static T").into_iter().filter(Token::is_significant).collect();
        assert!(toks.iter().any(|t| t.kind == TokenKind::Word && text(b"&'static T", t) == b"static"));
        assert!(toks.iter().all(|t| t.kind != TokenKind::Quoted));
    }

    #[test]
    fn a_single_quoted_string_is_one_token_where_its_quotes_open_and_close() {
        // The quote opens a string where no word byte precedes it and a
        // quote on the same line that no word byte follows closes it: what
        // a Dart, JavaScript, Python or shell string looks like, and what a
        // Rust lifetime, a contraction, a decade and a foot mark do not.
        // The Quoted tokens opening with a single quote; a double-quoted
        // string holding single quotes, or opened by an unbalanced double
        // quote, is not one of them.
        let quoted = |input: &str| {
            lex(input.as_bytes())
                .iter()
                .filter(|t| t.kind == TokenKind::Quoted && input.as_bytes()[t.start()] == b'\'')
                .count()
        };
        assert_eq!(quoted("'hello world'"), 1);
        assert_eq!(quoted("x = 'ab \"b\" c' ;"), 1);
        assert_eq!(quoted("\"a 'b' c\""), 0);
        assert_eq!(quoted("'it\\'s'"), 1);
        // A quote beside another opens nothing: SQL's doubled quote leaves
        // one string, wiki markup and an empty string leave none.
        assert_eq!(quoted("'foo''bar'"), 1);
        assert_eq!(quoted("''αρχηγός αποθήκης'', δείχνει ''μέχρι το τέλος''."), 0);
        assert_eq!(quoted("x = '' ;"), 0);
        assert_eq!(quoted("'\\u{10000}\\u{10001}\\u{10002}'"), 1);
        assert_eq!(kinds("'\\u{10000}\\u{10001}'"), vec![TokenKind::Quoted]);
        assert_eq!(quoted("rock 'n' roll"), 1);
        // Afrikaans writes its article as 'n, which opens nothing: the first
        // quote after it is followed by a word byte, or there is none.
        assert_eq!(quoted("sê hy 'ja' en 'n ander"), 1);
        assert_eq!(quoted("'n 'massiewe aanval' teen"), 1);
        assert_eq!(lex(b"'n 'massiewe aanval' teen").iter().filter(|t| t.kind == TokenKind::Quoted).map(|t| t.start()).collect::<Vec<_>>(), vec![3]);
        for open in [
            "&'a str) -> &'a str", "impl<'a, 'b>", "where 'a: 'b", "&'static T", "don't stop, it's late",
            "the '90s and '80s", "5'10 tall", "'abc\ndef'", "r'raw'", "'n dag 'n beer met 'n karakter",
            "'Hello, world,' he said, 'it's late'", "'n harde \"doo-doo-du-du''.", "'s morgens en 't is 'k",
            "Γι' αυτό θα παραμείνει θρύλος στ' όνομά του", "'I was there,' she said",
        ] {
            let strings = usize::from(open.starts_with("'Hello") || open.starts_with("'I "));
            assert_eq!(quoted(open), strings, "{open}");
        }
        // The word after a closed string is its own token.
        let toks: Vec<_> = lex(b"'ab c' d").into_iter().filter(Token::is_significant).collect();
        assert_eq!(toks.iter().map(|t| t.kind).collect::<Vec<_>>(), vec![TokenKind::Quoted, TokenKind::Word]);
    }

    #[test]
    fn escaped_char_literal_is_one_token() {
        // `'\n'` and `'\''` are single Quoted tokens.
        let toks: Vec<_> = lex(b"'\\n'").into_iter().filter(Token::is_significant).collect();
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0].kind, TokenKind::Quoted);
    }

    #[test]
    fn quoted_handles_escaped_quote() {
        let toks = lex(b"\"a\\\"b\"");
        assert_eq!(toks.len(), 1);
        assert_eq!(toks[0].kind, TokenKind::Quoted);
        assert_eq!(toks[0].end, 6);
    }

    #[test]
    fn a_double_quoted_string_closes_on_its_own_line_or_is_no_string() {
        let quoted = |input: &str| -> Vec<String> {
            lex(input.as_bytes())
                .iter()
                .filter(|t| t.kind == TokenKind::Quoted)
                .map(|t| input[t.start()..t.end()].to_string())
                .collect()
        };
        // Closed on its line, an escaped quote inside it.
        assert_eq!(quoted("x = \"a \\\" b\" ;"), vec!["\"a \\\" b\""]);
        // A quote its line does not close opens nothing, and the quotes of the
        // lines after it are read afresh rather than as its close.
        assert_eq!(quoted("it's 5\" long\nthe \"real\" one\n"), vec!["\"real\""]);
        assert_eq!(quoted("say \"no close\nx = \"y\" ;"), vec!["\"y\""]);
        // A backslash before the newline carries the string over it.
        assert_eq!(quoted("\"a\\\nb\" c"), vec!["\"a\\\nb\""]);
        // An escaped quote leaves the string waiting on a close its line does
        // not hold, and the input's end closes nothing either.
        assert!(quoted("\"a\\\"\nb").is_empty());
        assert!(quoted("tail \"never closed").is_empty());
        // The words a quote left open would have taken into a string are words.
        let input = "say \"no close\nnext";
        let words: Vec<&str> =
            lex(input.as_bytes()).iter().filter(|t| t.kind == TokenKind::Word).map(|t| &input[t.start()..t.end()]).collect();
        assert_eq!(words, vec!["say", "no", "close", "next"]);
    }

    /// The double-quote rule read off the positions gives the walk's answer at
    /// every double quote of two real source files and of the constructs that
    /// decide it: an escaped quote, an escaped backslash before a quote, runs of
    /// backslashes of both parities, a newline before the close with a
    /// backslash and without, a backslash before a carriage return, a quote
    /// right after the opening one, and no close at all. The positions are
    /// asked in the order a scan asks them, one reader an input, then from the
    /// last quote back to the first, so every ask behind the block last read
    /// is made too.
    #[test]
    fn the_double_quote_rule_read_off_the_positions_is_the_rule_walked() {
        let lexer_src: &[u8] = include_bytes!("lexer.rs");
        let scan_src: &[u8] = include_bytes!("parallel_lex.rs");
        let edges: [&[u8]; 11] = [
            b"\"a\\\"b\" x",
            b"\"a\\\\\" x",
            b"\"a\nb\"",
            b"\"a\\\nb\" c",
            b"\"a\\\r\nb\"",
            b"\"\\\\\\\"\\\\\"",
            b"\"\"",
            b"\"",
            b"\"never closed",
            b"\"a\\",
            b"x \" y \" z \"\n\"",
        ];
        let mut read = 0usize;
        for input in [lexer_src, scan_src].into_iter().chain(edges) {
            let quotes: Vec<usize> = (0..input.len()).filter(|&i| input[i] == b'"').collect();
            let mut ascending = crate::byte_simd::CloseOrNewlinePositions::new(input);
            let mut descending = crate::byte_simd::CloseOrNewlinePositions::new(input);
            for (&up, &down) in quotes.iter().zip(quotes.iter().rev()) {
                for (i, closes) in [(up, &mut ascending), (down, &mut descending)] {
                    let context = String::from_utf8_lossy(&input[i.saturating_sub(24)..(i + 40).min(input.len())]);
                    let read_off = Strings::default().double_at(input, i, closes);
                    assert_eq!(read_off, Strings::default().double(input, i), "at {i}: {context:?}");
                }
                read += 1;
            }
        }
        assert!(read > 1000, "the two sources hold the quotes this is about: {read}");
    }

    /// A scan keeps what its last walk found and gives, at every quote of
    /// either kind, the answer that a walk from there gives: over two real
    /// source files and over lines of escaped quotes that close, that a word
    /// byte follows, and that never close.
    #[test]
    fn a_quote_inside_the_last_walk_has_the_answer_of_a_walk_from_it() {
        let sources: [&[u8]; 2] = [include_bytes!("lexer.rs"), include_bytes!("parallel_lex.rs")];
        let edges: [&[u8]; 8] = [
            b"\\\"a\\\"b\\\"c\" d",
            b"\\\"a\\\"b\\\"c\n\" d",
            b"\\\"a\\\"b\\\"c",
            b"\\'a\\' b\\' c' d",
            b"\\' a\\' b\\' c'd e'",
            b"\\' a\\' b\\' c\n' d",
            b"\\' a\\' b\\' c",
            b"\\' a\\\\' b\\\\\\' c\\",
        ];
        let mut inside = 0usize;
        for input in sources.into_iter().chain(edges) {
            let mut closes = crate::byte_simd::CloseOrNewlinePositions::new(input);
            let (mut walked, mut read_off) = (Strings::default(), Strings::default());
            for i in (0..input.len()).filter(|&i| matches!(input[i], b'"' | b'\'')) {
                inside += usize::from(i < walked.double.to || i < walked.single.to);
                let double = Strings::default().double(input, i);
                assert_eq!(walked.double(input, i), double, "at {i}");
                assert_eq!(read_off.double_at(input, i, &mut closes), double, "at {i}");
                assert_eq!(walked.single(input, i), Strings::default().single(input, i), "at {i}");
            }
        }
        assert!(inside > 20, "only {inside} quotes were inside the last walk");
    }

    /// A backslash ending a line inside a quoted string continues the string
    /// onto the next line whether the line ends in LF or CRLF, so the numbers
    /// written inside it are the string's either way and only those outside
    /// are numbers.
    #[test]
    fn a_string_continued_across_a_crlf_reads_as_across_an_lf() {
        let lf = "let a = 1;\nlet s = \"see \\\n 10/3 here\";\nlet t = 'ab \\\n 7';\nlet b = 2;\n";
        let crlf = lf.replace('\n', "\r\n");
        let pattern = crate::parse("\\N").expect("the pattern parses");
        for text in [lf, crlf.as_str()] {
            let found: Vec<&str> =
                crate::scan(&pattern, text.as_bytes()).iter().map(|s| &text[s.start as usize..s.end as usize]).collect();
            assert_eq!(found, ["1", "2"], "{text:?}");
        }
    }

    #[test]
    fn timestamps_in_every_form_are_one_token() {
        for ts in [
            "2026-09-01T12:00:00Z",
            "2026-09-01T12:00:00.123456+02:00",
            "2026-09-01T12:00:00-0700",
            "2026-09-01t12:00:00+05",
            "2026-09-01 12:00:00",
            "2026-09-01 12:00",
            "Sep 14 18:50:53",
            "Sep  5 03:04:05",
            "dec 31 23:59:59.5",
            "10/Oct/2000:13:55:36 -0700",
            "10/Oct/2000:13:55:36",
            "12:30:45.5",
            "12:30:45Z",
        ] {
            assert_eq!(kinds(ts), vec![TokenKind::Timestamp], "{ts}");
        }
        // A range of times is two times: a zone runs into nothing.
        let two_times = vec![TokenKind::Timestamp, TokenKind::Punct, TokenKind::Timestamp];
        assert_eq!(kinds("12:30:45-13:00:00"), two_times);
        assert_eq!(kinds("12:30-13:00"), two_times);
        // A zone that runs into a word is not a zone.
        assert_eq!(kinds("2026-09-01T12:00:00Zulu"), vec![TokenKind::Timestamp, TokenKind::Word]);
        // The space-joined zone is Apache's alone; after a bare time a signed
        // number is a number.
        assert_eq!(
            kinds("12:30:45 -0700"),
            vec![TokenKind::Timestamp, TokenKind::Whitespace, TokenKind::Punct, TokenKind::Number]
        );
        // A month and a day with no clock after them, or a day no month
        // has, stay a word and a number.
        assert_eq!(
            kinds("Sep 14 apples"),
            vec![
                TokenKind::Word,
                TokenKind::Whitespace,
                TokenKind::Number,
                TokenKind::Whitespace,
                TokenKind::Word
            ]
        );
        assert_eq!(kinds("Sep 99 10:00:00")[0], TokenKind::Word);
        assert_eq!(kinds("10/Xyz/2000:13:55:36")[0], TokenKind::Number);
        // A date and a number after it stay apart; only a clock joins.
        assert_eq!(
            kinds("2026-09-01 12345"),
            vec![TokenKind::Timestamp, TokenKind::Whitespace, TokenKind::Number]
        );
    }

    #[test]
    fn a_comma_fraction_joins_a_dated_stamp_where_a_space_follows() {
        // log4j and Python's logging write the fraction after a comma.
        assert_eq!(
            kinds("2015-10-17 16:52:25,635 INFO"),
            vec![TokenKind::Timestamp, TokenKind::Whitespace, TokenKind::Word]
        );
        assert_eq!(kinds("2015-10-17T16:52:25,635\tx")[0], TokenKind::Timestamp);
        // Without a space after the digits, or without a date and seconds
        // before the comma, the comma stays a separator.
        assert_eq!(
            kinds("2015-10-17 16:52:25,635,7"),
            vec![TokenKind::Timestamp, TokenKind::Punct, TokenKind::Number, TokenKind::Punct, TokenKind::Number]
        );
        assert_eq!(kinds("16:52:25,635 INFO")[..3], [TokenKind::Timestamp, TokenKind::Punct, TokenKind::Number]);
        assert_eq!(kinds("2015-10-17 16:52,635 x")[..3], [TokenKind::Timestamp, TokenKind::Punct, TokenKind::Number]);
    }

    #[test]
    fn a_slash_date_is_one_timestamp_in_every_order_the_calendar_holds() {
        for ts in [
            "2026/09/15",
            "2026/09/15 10:11:12",
            "2026/09/15T10:11:12Z",
            "09/15/2026",
            "15/09/2026",
            "3/4/2026",
            "15/09/2026 10:11",
        ] {
            assert_eq!(kinds(ts), vec![TokenKind::Timestamp], "{ts}");
        }
        // The year's four digits are what tell a date from a run of figures,
        // and no reading of the leading fields is a valid date.
        let figures = vec![
            TokenKind::Number,
            TokenKind::Punct,
            TokenKind::Number,
            TokenKind::Punct,
            TokenKind::Number,
        ];
        assert_eq!(kinds("1/2/3"), figures);
        assert_eq!(kinds("13/13/2026"), figures);
        assert_eq!(kinds("2026/13/01"), figures);
        // Which of the two leading fields is the day never moves the extent,
        // so the span is the same under either order.
        assert_eq!(kinds("03/04/2026"), vec![TokenKind::Timestamp]);
    }

    #[test]
    fn classifies_typed_spans() {
        assert_eq!(kinds("1.2.3.4"), vec![TokenKind::Ip]);
        assert_eq!(kinds("fe80::1"), vec![TokenKind::Ip]);
        assert_eq!(kinds("a@b.com"), vec![TokenKind::Email]);
        assert_eq!(kinds("http://x.com/p"), vec![TokenKind::Url]);
        assert_eq!(kinds("2026-06-16"), vec![TokenKind::Timestamp]);
        assert_eq!(kinds("12:30:45"), vec![TokenKind::Timestamp]);
        assert_eq!(kinds("2026-06-16T12:30:45"), vec![TokenKind::Timestamp]);
    }

    #[test]
    fn typed_recognizers_leave_plain_numbers_alone() {
        assert_eq!(kinds("12.34"), vec![TokenKind::Number]);
        assert_eq!(kinds("2026"), vec![TokenKind::Number]);
        // An over-range octet is not an IP.
        assert!(!kinds("999.1.1.1").contains(&TokenKind::Ip));
    }

    /// The text of every token `input` lexes to, whitespace left out.
    fn texts(input: &str) -> Vec<&str> {
        lex(input.as_bytes())
            .iter()
            .filter(|t| t.kind != TokenKind::Whitespace)
            .map(|t| &input[t.start()..t.end()])
            .collect()
    }

    #[test]
    fn a_number_is_read_whole_through_an_exponent_a_radix_or_groups_of_three() {
        for whole in [
            "1e3", "1E3", "2.5e-4", "6.02e23", "1e+10", "0e5", "0x3e8", "0X3E8", "0b1010", "0o17",
            "0xFFFF_FFFF", "0b1010_1010", "1_000_000", "12_345.75", "1_000e5", "1_000.5e-3",
        ] {
            assert_eq!(kinds(whole), vec![TokenKind::Number], "{whole} is one number");
        }
        // A form with a letter, digit or underscore right after it, or one
        // grouped other than in threes, lexes as the plain number and what
        // follows it.
        assert_eq!(texts("1e3a"), ["1", "e3a"]);
        assert_eq!(texts("3e8m/s"), ["3", "e8m", "/", "s"]);
        assert_eq!(texts("1_0000"), ["1", "_0000"]);
        assert_eq!(texts("2024_01_02"), ["2024", "_01_02"]);
        assert_eq!(texts("20_11"), ["20", "_11"]);
        assert_eq!(texts("0x_ff"), ["0", "x_ff"]);
        assert_eq!(texts("0xff_"), ["0", "xff_"]);
        assert_eq!(texts("1.e3"), ["1", ".", "e3"]);
        assert_eq!(texts("10e"), ["10", "e"]);
        assert_eq!(texts("10M"), ["10", "M"]);
        // A hexadecimal floating literal is one number: hex digits with a
        // point among them, then a binary exponent. With no exponent, no
        // digit in it or a letter after it, it is not one.
        for whole in ["0x1.8p-1", "0x1p10", "0X1.FFFFFFFFFFFFFP+1023", "0x.8p1", "0x1.p3", "0x1_0p-2", "0x1.921fb54442d18p+1"] {
            assert_eq!(kinds(whole), vec![TokenKind::Number], "{whole} is one number");
        }
        assert_eq!(texts("0x1.8"), ["0x1", ".", "8"]);
        assert_eq!(texts("0x1p"), ["0", "x1p"]);
        assert_eq!(texts("0x1.8p-1f"), ["0x1", ".", "8", "p", "-", "1", "f"]);
        // A comma stays a separator: a CSV row writes `1,000` as two fields.
        assert_eq!(texts("1,000"), ["1", ",", "000"]);
        // Where several readings fit, the longest wins: the groups end before
        // a point with no digit after it.
        assert_eq!(texts("1_000."), ["1_000", "."]);
    }

    #[test]
    fn classifies_new_typed_atoms() {
        assert_eq!(kinds("550e8400-e29b-41d4-a716-446655440000"), vec![TokenKind::Uuid]);
        assert_eq!(kinds("1.2.3"), vec![TokenKind::Version]);
        assert_eq!(kinds("v1.2.3"), vec![TokenKind::Version]);
        assert_eq!(kinds("1.0.0-alpha.1"), vec![TokenKind::Version]);
        assert_eq!(kinds("01:23:45:67:89:ab"), vec![TokenKind::Mac]);
        assert_eq!(kinds("aa-bb-cc-dd-ee-ff"), vec![TokenKind::Mac]);
        assert_eq!(kinds("#ff8800"), vec![TokenKind::HexColor]);
        assert_eq!(kinds("#f80"), vec![TokenKind::HexColor]);
        assert_eq!(kinds("192.168.0.0/24"), vec![TokenKind::Cidr]);
    }

    #[test]
    fn classifies_unit_typed_atoms() {
        assert_eq!(kinds("42%"), vec![TokenKind::Percent]);
        assert_eq!(kinds("3.14%"), vec![TokenKind::Percent]);
        assert_eq!(kinds("512KB"), vec![TokenKind::ByteSize]);
        assert_eq!(kinds("1.5GiB"), vec![TokenKind::ByteSize]);
        assert_eq!(kinds("2TB"), vec![TokenKind::ByteSize]);
        assert_eq!(kinds("10B"), vec![TokenKind::ByteSize]);
        assert_eq!(kinds("$5"), vec![TokenKind::Money]);
        assert_eq!(kinds("$1,234.56"), vec![TokenKind::Money]);
    }

    #[test]
    fn unit_typed_recognizers_reject_near_misses() {
        // A bare magnitude with no `B` is a number plus a word, not a size.
        assert_eq!(kinds("10M"), vec![TokenKind::Number, TokenKind::Word]);
        // A plain number is neither a percent nor a size.
        assert_eq!(kinds("50"), vec![TokenKind::Number]);
        // `$` before a non-digit is punctuation, not money.
        assert!(!kinds("$word").contains(&TokenKind::Money));
    }

    #[test]
    fn classifies_durations() {
        assert_eq!(kinds("1500ms"), vec![TokenKind::Duration]);
        assert_eq!(kinds("2.5s"), vec![TokenKind::Duration]);
        assert_eq!(kinds("3h20m"), vec![TokenKind::Duration]);
        assert_eq!(kinds("90s"), vec![TokenKind::Duration]);
        // A non-time unit letter is a number plus a word, not a duration.
        assert_eq!(kinds("5x"), vec![TokenKind::Number, TokenKind::Word]);
        assert_eq!(kinds("50"), vec![TokenKind::Number]);
    }

    #[test]
    fn classifies_quantities() {
        assert_eq!(kinds("5kg"), vec![TokenKind::Quantity]);
        assert_eq!(kinds("5 kg"), vec![TokenKind::Quantity]);
        assert_eq!(kinds("20\u{b0}C"), vec![TokenKind::Quantity]);
        assert_eq!(kinds("-40\u{b0}C"), vec![TokenKind::Quantity]);
        assert_eq!(kinds("3.2 GHz"), vec![TokenKind::Quantity]);
        assert_eq!(kinds("40 %"), vec![TokenKind::Quantity]);
        assert_eq!(kinds("5\u{a0}kg"), vec![TokenKind::Quantity]);
        assert_eq!(kinds("\u{2212}5 dB"), vec![TokenKind::Quantity]);
        assert_eq!(kinds("5in"), vec![TokenKind::Quantity]);
        assert_eq!(kinds("5A"), vec![TokenKind::Quantity]);
        assert_eq!(kinds("5 m/s"), vec![TokenKind::Quantity]);
        assert_eq!(kinds("5 m\u{b2}"), vec![TokenKind::Quantity]);
        // The attached forms `\Z`, `\R` and `\%` read keep their kinds.
        assert_eq!(kinds("10MB"), vec![TokenKind::ByteSize]);
        assert_eq!(kinds("5m"), vec![TokenKind::Duration]);
        assert_eq!(kinds("40%"), vec![TokenKind::Percent]);
        // A single letter, an English word and the kelvin after a space are
        // left to the context, and a symbol run into more letters is a word.
        let apart = vec![TokenKind::Number, TokenKind::Whitespace, TokenKind::Word];
        assert_eq!(kinds("5 m"), apart);
        assert_eq!(kinds("3 in"), apart);
        assert_eq!(kinds("5 items"), apart);
        assert_eq!(kinds("5  kg"), apart);
        assert_eq!(kinds("5K"), vec![TokenKind::Number, TokenKind::Word]);
        assert_eq!(kinds("5kgs"), vec![TokenKind::Number, TokenKind::Word]);
        // A dash after a digit is a range dash and a sign after a letter is
        // no sign; after a bracket it is the quantity's own.
        assert_eq!(kinds("10-20kg"), vec![TokenKind::Number, TokenKind::Punct, TokenKind::Quantity]);
        assert_eq!(kinds("x-5kg"), vec![TokenKind::Word, TokenKind::Punct, TokenKind::Quantity]);
        assert_eq!(
            kinds("(-5kg)"),
            vec![
                TokenKind::Open(BracketKind::Paren),
                TokenKind::Quantity,
                TokenKind::Close(BracketKind::Paren)
            ]
        );
    }

    #[test]
    fn classifies_paths() {
        assert_eq!(kinds("/usr/bin/x"), vec![TokenKind::Path]);
        assert_eq!(kinds("./rel/f.txt"), vec![TokenKind::Path]);
        assert_eq!(kinds("../up/one"), vec![TokenKind::Path]);
        assert_eq!(kinds("C:\\dir\\file"), vec![TokenKind::Path]);
        assert_eq!(kinds("~/a/b"), vec![TokenKind::Path]);
        assert_eq!(kinds("\\\\server\\share"), vec![TokenKind::Path]);
        assert_eq!(
            kinds("see \\\\nas-1\\docs\\f.txt now"),
            vec![TokenKind::Word, TokenKind::Whitespace, TokenKind::Path, TokenKind::Whitespace, TokenKind::Word]
        );
        // A Unix path opens after each byte a whitespace run holds.
        for space in [" ", "\t", "\n", "\r", "\x0C"] {
            assert_eq!(kinds(&format!("x{space}/usr/bin")), vec![TokenKind::Word, TokenKind::Whitespace, TokenKind::Path], "{space:?}");
        }
        // `a/b` is division / a bare pair, not a path (the `/` is glued to a
        // word), so it does not read as a single Path token.
        assert!(!kinds("a/b").contains(&TokenKind::Path));
        // A lone `~` or `\`, `~user`, and an escaped backslash in a string
        // read as they do with no path rule.
        assert!(!kinds("~").contains(&TokenKind::Path));
        assert!(!kinds("~user").contains(&TokenKind::Path));
        assert!(!kinds("\\").contains(&TokenKind::Path));
        assert!(!kinds("\"a\\\\nb\"").contains(&TokenKind::Path));
        assert!(!kinds("\\\\server").contains(&TokenKind::Path));
    }

    #[test]
    fn classifies_hash_digests() {
        assert_eq!(kinds("d41d8cd98f00b204e9800998ecf8427e"), vec![TokenKind::HashDigest]); // md5
        assert_eq!(
            kinds("da39a3ee5e6b4b0d3255bfef95601890afd80709"),
            vec![TokenKind::HashDigest]
        ); // sha1
        // Too short is a word; an all-decimal 32-run has no hex letter so it
        // stays a number, not a hash.
        assert!(!kinds("deadbeef").contains(&TokenKind::HashDigest));
        assert!(!kinds("12345678901234567890123456789012").contains(&TokenKind::HashDigest));
    }

    #[test]
    fn new_typed_recognizers_reject_near_misses() {
        // Eight hex with no dashes is a word, not a UUID.
        assert!(!kinds("deadbeef").contains(&TokenKind::Uuid));
        // A fourth dotted number is an IPv4 address, not a version.
        assert_eq!(kinds("1.2.3.4"), vec![TokenKind::Ip]);
        assert!(!kinds("1.2.3.4").contains(&TokenKind::Version));
        // The word `version` is not a version string.
        assert!(!kinds("version").contains(&TokenKind::Version));
        // An IPv6 address is not a MAC.
        assert_eq!(kinds("fe80::1"), vec![TokenKind::Ip]);
        assert!(!kinds("fe80::1").contains(&TokenKind::Mac));
        // Wrong hex-digit count is not a color.
        assert!(!kinds("#12345").contains(&TokenKind::HexColor));
        // A plain IP is not a CIDR, and an over-32 prefix is not a CIDR.
        assert!(!kinds("10.0.0.1").contains(&TokenKind::Cidr));
        assert!(!kinds("1.2.3.4/99").contains(&TokenKind::Cidr));
        // A clock time keeps its timestamp class (not stolen by MAC).
        assert_eq!(kinds("12:30:45"), vec![TokenKind::Timestamp]);
    }

    /// The significant stream pairs a bracket exactly where the token stream
    /// does, read over one chunk so every pair that exists is one the chunk
    /// closed itself.
    ///
    /// The two streams are indexed differently - one holds whitespace and the
    /// other drops it - so the token stream's mates are carried across that
    /// difference before they are compared, which is also what catches a mate
    /// slot pushed for a token the stream dropped.
    #[test]
    fn the_paired_sink_pairs_what_the_token_stream_pairs() {
        for src in [
            &b""[..],
            b"()",
            b"(a)",
            b"a (b) c",
            b"f(x) g(yy) h(zzz)",
            b"{ [ ( ) ] }",
            b"( ( ) ( ) )",
            b"a ( b [ c ] d ) e",
            // Unpaired on both sides, and a mismatched close, none of which
            // the token stream pairs either.
            b"(",
            b")",
            b"( ]",
            b"a ( b",
            b"a ) b",
            b"if (cond) { do(x) ; }",
        ] {
            let toks = lex(src);
            let mut paired = PairedSignificant::with_base(0, 0);
            lex_chunk_paired_into(src, &blob_runs(src), &mut paired, &mut Seams::default());

            // Where each token is in the significant stream, and which token
            // each significant slot came from.
            let mut sig_of = vec![usize::MAX; toks.len()];
            let mut tok_of: Vec<usize> = Vec::new();
            for (i, t) in toks.iter().enumerate() {
                if t.kind != TokenKind::Whitespace {
                    sig_of[i] = tok_of.len();
                    tok_of.push(i);
                }
            }

            assert_eq!(
                paired.mates.len(),
                tok_of.len(),
                "one mate slot per significant token in {:?}",
                String::from_utf8_lossy(src)
            );
            assert_eq!(
                paired.parts.kinds.len(),
                tok_of.len(),
                "the mates keep step with the kinds in {:?}",
                String::from_utf8_lossy(src)
            );
            for (s, &t) in tok_of.iter().enumerate() {
                let want = toks[t].mate().map(|m| sig_of[m]);
                let got =
                    (paired.mates[s] != NO_MATE).then(|| paired.mates[s] as usize);
                assert_eq!(
                    got,
                    want,
                    "token {t} (significant {s}) in {:?}",
                    String::from_utf8_lossy(src)
                );
            }
        }
    }

    /// The tokens a profile cuts `input` into, as (kind, text) pairs.
    fn cut<P: Profile>(input: &str) -> Vec<(TokenKind, &str)> {
        lex_as::<P>(input.as_bytes()).iter().map(|t| (t.kind, &input[t.span()])).collect()
    }

    /// Whether `toks` tile `input`: each starts where the last ended, the first
    /// at zero and the last at the end, none empty.
    fn tiles(input: &[u8], toks: &[Token]) -> bool {
        let mut at = 0usize;
        for t in toks {
            if t.start() != at || t.end() <= t.start() {
                return false;
            }
            at = t.end();
        }
        at == input.len()
    }

    #[test]
    fn the_standard_profile_is_the_lex() {
        let mut samples: Vec<Vec<u8>> = vec![
            b"ping 10.0.0.1 at 2024-01-05T10:00:00Z, \"quoted \\\" str\" 'c' 1.5e3 0x1F #fff".to_vec(),
            "na\u{EF}ve caf\u{E9} \u{4E2D}\u{6587} a\u{2014}b \u{2212}5\u{B0}C".as_bytes().to_vec(),
            b"<path fill=\"#6e2b0f\" d=\"M628.24 5.68c-.6-1.59 3.26-.4\" opacity=\".95\"/>".to_vec(),
        ];
        let mut s = 0x243f_6a88_85a3_08d3u64;
        samples.push(
            (0..4096)
                .map(|_| {
                    s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    (s >> 56) as u8
                })
                .collect(),
        );
        for input in &samples {
            assert_eq!(lex_as::<Standard>(input), lex(input), "the standard profile cut {:?} differently", String::from_utf8_lossy(input));
        }
    }

    #[test]
    fn the_compress_profile_cuts_path_data_into_commands_and_numbers() {
        use TokenKind::{Number as N, Whitespace as S, Word as W};
        assert_eq!(cut::<Compress>("M628.24 5.68c-.6-1.59 3.26-.4"), vec![
            (W, "M"),
            (N, "628.24"),
            (S, " "),
            (N, "5.68"),
            (W, "c"),
            (N, "-.6"),
            (N, "-1.59"),
            (S, " "),
            (N, "3.26"),
            (N, "-.4"),
        ]);
        // A point with digits after a number is the next coordinate, and a
        // version-shaped run is coordinates when the typed chain is off.
        assert_eq!(cut::<Compress>("1.5.5 +3"), vec![(N, "1.5"), (N, ".5"), (S, " "), (N, "+3")]);
        // A sign or point with no digit after it stays punctuation.
        assert_eq!(cut::<Compress>("a-b ."), vec![
            (W, "a"),
            (TokenKind::Punct, "-"),
            (W, "b"),
            (S, " "),
            (TokenKind::Punct, ".")
        ]);
    }

    #[test]
    fn the_compress_profile_opens_quotes_and_keeps_colors() {
        use TokenKind::{HexColor as H, Number as N, Punct as P, Whitespace as S, Word as W};
        assert_eq!(cut::<Compress>("<path fill=\"#6e2b0f\" d=\"M1 2\"/>"), vec![
            (P, "<"),
            (W, "path"),
            (S, " "),
            (W, "fill"),
            (P, "="),
            (P, "\""),
            (H, "#6e2b0f"),
            (P, "\""),
            (S, " "),
            (W, "d"),
            (P, "="),
            (P, "\""),
            (W, "M"),
            (N, "1"),
            (S, " "),
            (N, "2"),
            (P, "\""),
            (P, "/"),
            (P, ">"),
        ]);
        // Every length CSS writes a color at; a run of another length is not one.
        for c in ["#fff", "#ffff", "#ffffff", "#ffffff80"] {
            assert_eq!(cut::<Compress>(c), vec![(H, c)], "{c}");
        }
        assert_eq!(cut::<Compress>("#fffff")[0], (P, "#"));
    }

    #[test]
    fn the_compress_profile_cuts_a_data_uri_down_to_its_payload() {
        let mut s = 0x1234_5678_9abc_def0u64;
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let payload: String = (0..400)
            .map(|_| {
                s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                char::from(alphabet[(s >> 58) as usize])
            })
            .collect();
        let input = format!("<image xlink:href=\"data:image/png;base64,{payload}\"/>");
        let toks = lex_as::<Compress>(input.as_bytes());
        assert!(tiles(input.as_bytes(), &toks));
        let blob: Vec<_> = toks.iter().filter(|t| t.len() >= 100).collect();
        assert_eq!(blob.len(), 1, "one token holds the payload: {toks:?}");
        assert_eq!(&input[blob[0].span()], payload, "and only the payload");
        assert_eq!(blob[0].kind, TokenKind::Base64);
        // The standard profile's cut is unchanged.
        assert!(lex(input.as_bytes()).iter().any(|t| t.kind == TokenKind::Other && t.len() > payload.len()));
    }

    #[test]
    fn the_compress_profile_ends_words_at_digits_and_tiles_everything() {
        use TokenKind::{Number as N, Word as W};
        assert_eq!(cut::<Compress>("utf8 h1"), vec![
            (W, "utf"),
            (N, "8"),
            (TokenKind::Whitespace, " "),
            (W, "h"),
            (N, "1")
        ]);
        assert_eq!(cut::<Compress>("Gr\u{FC}\u{DF}e42"), vec![(W, "Gr\u{FC}\u{DF}e"), (N, "42")]);
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let noise: Vec<u8> = (0..20_000)
            .map(|_| {
                s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (s >> 56) as u8
            })
            .collect();
        let mut samples: Vec<Vec<u8>> = vec![
            noise,
            b"\"unterminated 'quote -. +. .. -- ++ 1e-5 0x1F 1_000 #g #12345 \t\r\n".to_vec(),
            "\u{1F600}\u{2014}\u{2212}5 \u{3000}x".as_bytes().to_vec(),
        ];
        samples.push((0..=255u8).cycle().take(3000).collect());
        for input in &samples {
            let toks = lex_as::<Compress>(input);
            assert!(tiles(input, &toks), "the compress profile did not tile {:?}", String::from_utf8_lossy(input));
        }
    }

    /// A digest of `tokens`: each one's kind, start, end and mate, in order.
    fn token_digest(tokens: &[Token]) -> u64 {
        use std::hash::Hasher;
        let mut digest = std::hash::DefaultHasher::new();
        for token in tokens {
            digest.write_u32(token.kind.code());
            digest.write_u32(token.start);
            digest.write_u32(token.end);
            digest.write_u32(token.mate_plus_one.map_or(0, std::num::NonZeroU32::get));
        }
        digest.finish()
    }

    /// One round of what the serial lexer costs, for a runner that calls it
    /// once a round: each file `TREX_LEX_FILES` lists, separated by `;`, lexed
    /// five times, the files in an order the round `TREX_ROUND` names rotates.
    /// Each line gives the median of the five in milliseconds, and a line for
    /// each file gives its tokens and their digest, which every build that
    /// lexes the file alike gives too.
    #[test]
    #[ignore = "a timing round over the files TREX_LEX_FILES lists, by TREX_ROUND"]
    fn where_the_serial_lex_spends_its_time_on_each_file() {
        let files = match std::env::var("TREX_LEX_FILES") {
            Ok(files) => files,
            Err(why) => panic!("TREX_LEX_FILES names the files to time: {why}"),
        };
        let round: usize = match std::env::var("TREX_ROUND") {
            Ok(round) => match round.parse() {
                Ok(round) => round,
                Err(why) => panic!("TREX_ROUND is a count, not {round:?}: {why}"),
            },
            Err(why) => panic!("TREX_ROUND names the round: {why}"),
        };
        let paths: Vec<&str> = files.split(';').filter(|path| !path.is_empty()).collect();
        for k in 0..paths.len() {
            let path = paths[(round + k) % paths.len()];
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |name| name.to_string_lossy().into_owned());
            let tokens = lex(&bytes);
            println!("found\tlex {name}\t{} tokens, digest {:016x}", tokens.len(), token_digest(&tokens));
            drop(tokens);
            let mut times = [0.0f64; 5];
            for time in &mut times {
                let clock = std::time::Instant::now();
                std::hint::black_box(lex(std::hint::black_box(&bytes)));
                *time = clock.elapsed().as_secs_f64() * 1e3;
            }
            times.sort_by(f64::total_cmp);
            println!("arm\tlex {name}\t{:.3}", times[2]);
        }
    }

    /// The tokens of each file the list `TREX_LEX_DIGEST_LIST` names, a path a
    /// line: a line for each file with its count of tokens and their digest,
    /// so two builds that lex alike print the same lines. A file that cannot
    /// be read gets a line saying why.
    #[test]
    #[ignore = "a check over the files the list TREX_LEX_DIGEST_LIST names"]
    fn the_tokens_of_each_listed_file() {
        let list = match std::env::var("TREX_LEX_DIGEST_LIST") {
            Ok(list) => list,
            Err(why) => panic!("TREX_LEX_DIGEST_LIST names the list of files: {why}"),
        };
        let paths = match std::fs::read_to_string(&list) {
            Ok(paths) => paths,
            Err(why) => panic!("{list}: {why}"),
        };
        for path in paths.lines().map(str::trim).filter(|path| !path.is_empty()) {
            match std::fs::read(path) {
                Ok(bytes) => {
                    let tokens = lex(&bytes);
                    println!("digest\t{path}\t{}\t{:016x}", tokens.len(), token_digest(&tokens));
                }
                Err(why) => println!("unread\t{path}\t{why}"),
            }
        }
    }
}
