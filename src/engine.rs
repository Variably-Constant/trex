//! The matching engine.
//!
//! The engine folds the pattern over the token stream as a set of
//! reachable states rather than a backtracking search. Each state
//! is a token position plus a register environment, deduplicated
//! through a HashSet. Because it explores positions as a set
//! instead of trying paths one at a time, it never backtracks: an
//! input that drives a backtracking matcher to exponential time
//! runs in polynomial time here, with no catastrophic-backtracking
//! cliff.
//!
//! This set-reachability form recomputes a nested quantifier's
//! closure once per starting position, so its worst case is
//! polynomial rather than linear. The single-pass NFA simulation in
//! [`crate::nfa`] visits each state once per position for a
//! worst-case-linear bound, and [`scan`] tries it first; this engine
//! handles what that one declines - balanced groups, field anchors,
//! and the axis predicates - and is the oracle the single-pass engine
//! is differential-tested against.
//!
//! The active set is the operational form of the partial-derivative
//! set of the pattern with respect to the consumed prefix: each
//! reachable position is one residual. Registers ride alongside,
//! making the machine a register-set automaton, which is what gives
//! `:name` / `=name` long-distance binding without the exponential
//! blowup of a backtracking backreference.
//!
//! The scan over a large token stream is data-parallel: the match
//! attempt anchored at each position is an independent, pure call, so
//! the attempts fan out across the available cores and only the cheap
//! leftmost, non-overlapping selection runs on one thread. Small
//! streams stay inline, where a thread spawn would cost more than the
//! scan.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use crate::ast::{Atom, ByteClass, EmptyLoop, Greed, Pattern};
use crate::lexer::text;
use crate::spectral::SpectralField;
use crate::token::{Token, TokenKind};

/// One anchor's grain and cut with the byte offsets they select, ascending.
pub(crate) type GrainCuts = (crate::ast::Grain, Option<crate::ast::AnchorCut>, Vec<usize>);

/// The offsets kept for `grain` and `cut`, or `None` where the pattern names
/// no anchor reading them.
fn cuts_for(lists: &[GrainCuts], grain: crate::ast::Grain, cut: Option<crate::ast::AnchorCut>) -> Option<&[usize]> {
    lists.iter().find(|(g, c, _)| *g == grain && *c == cut).map(|(_, _, v)| v.as_slice())
}

/// The precomputed axis fields threaded read-only through the set engine.
/// Each is built once per scan, and only when the pattern queries that axis
/// (`\F{...}` builds the spectral field, `@seam` the seam field); a pattern
/// that queries no axis carries all-`None` and costs nothing. `Copy`, so
/// threading it through the recursion costs no more than the single option it
/// replaced, and a new axis is one more field here rather than a new param at
/// every call site.
#[derive(Clone, Copy, Default)]
struct Fields<'a> {
    /// The pooled spectral signature field (`\F{...}`).
    spectral: Option<&'a SpectralField>,
    /// The seam cuts each `@seam` anchor reads, one list per grain and cut the
    /// pattern names, as ascending byte offsets, so the anchor is an O(log n)
    /// lookup.
    seams: &'a [GrainCuts],
    /// The nesting depth of every token (`@nested>k`), in the order of the slice
    /// the engine walks, so the anchor reads a token's depth by its own index.
    depths: Option<&'a [u16]>,
    /// The contested (vantage-dependent) points each `@ambiguous` anchor
    /// reads, one list per grain and cut, as ascending byte offsets.
    contested: &'a [GrainCuts],
    /// The recurrence fields (`@novel` / `@echoed` / `@echo...`), one per
    /// orbit rung the pattern counts at. Frames are index-aligned with the
    /// token stream, so an anchor is a rung lookup and an O(1) index.
    echo: &'a [(crate::orbit::OrbitGroup, crate::echo::EchoField)],
    /// The upper-grain window (`@super`): which construct each token is in.
    supers: Option<&'a crate::supertoken::SuperContext>,
    /// How each timestamp compares with the timestamp before it
    /// (`@order`): `Some(true)` at or after, `Some(false)` before, `None`
    /// where the token is not a timestamp or is the input's first.
    order: Option<&'a [Option<bool>]>,
    /// The input's line templates (`@shape:rare`): which template each
    /// token's line has, and how many lines each template covers.
    templates: Option<&'a crate::templates::Mining>,
    /// The second inputs the join anchors read (`@echoed:@other`), each
    /// keyed once at its rung against every token of this input.
    joins: &'a [Join],
    /// The pair field's readings at each grain an anchor names (`@strain`,
    /// `@bound`, `@kin`), in the slot [`grain_slot`] gives the grain.
    gravity: [Option<&'a crate::gravity::Readings>; 3],
    /// Each `@kin` anchor's grain and example, with the type the example names
    /// in this input, `None` where the input holds no such type.
    kin: &'a [(crate::ast::Grain, String, Option<u32>)],
    /// The stream's live periods and each token's index among the significant
    /// tokens (`@phase:k/p`, `@phase:k#n`).
    bands: Option<&'a Bands>,
    /// Per token index, the 1-based comma-delimited field it starts, or `0`
    /// when it does not start one (`@k`). Index-aligned with the token stream,
    /// so the anchor is an O(1) lookup.
    field_starts: Option<&'a [u32]>,
    /// The rolling window's fold at each token (`\N{>+1}`); index-aligned.
    /// It folds magnitude alone, the one axis a relative predicate reads.
    context: Option<&'a crate::context::ContextField<crate::profile::MagnitudeReading>>,
    /// The relation-admitted folds and the phase at each token
    /// (`\N{>+1:phase}`, `\N{>+1:k}`, `@phase:2`); index-aligned. Its folds
    /// hold magnitude alone, as the window's do.
    relation: Option<&'a crate::context::RelationContext<crate::profile::MagnitudeReading>>,
    /// The clock a typed predicate's timestamp clause reads (`\T{age<24h}`),
    /// one reading per scan.
    clock: crate::typed::Clock,
    /// The ids of the registers bound under a repetition, whose every
    /// binding a state keeps rather than the last.
    lists: &'a [u16],
    /// The layout of the stream the reading's cut laid out (`@frame`,
    /// `@row`, `@edge>k`, `@super:silence{>1s}`, `\{sample}{ch=1,t>1.5s}`,
    /// `\{pixel}{x=0,range<16}`); `None` over a reading that is not a sample
    /// stream or an image, where those mean nothing.
    layout: Option<&'a crate::lens::Layout>,
    /// The axes over every pixel of an image reading, which the magnitude,
    /// spectral and seam atoms read in place of the token fields.
    pixel_axes: Option<&'a crate::pixels::PixelAxes>,
    /// The record stream's header over a database member, for the names a
    /// cell's column and a row's rank clauses read.
    rows: Option<&'a crate::rows::Header>,
    /// The value of each head token over an XML document, which its bytes
    /// alone do not give: the document's entities replace its references.
    xml: Option<&'a crate::xml::Values>,
    /// The value of each head token over a YAML stream, which its bytes
    /// alone do not give: a scalar's text, its lines folded and its escapes
    /// undone.
    yaml: Option<&'a crate::yaml::Values>,
    /// Whether a token can hold the tokens after it, as a value's head holds
    /// the words inside it over a JSON text, a table, an XML document or a
    /// YAML stream. A match that takes such a token goes on past the tokens
    /// inside it, so a value is read whole or by the words inside it, never
    /// the one followed by the other.
    nests: bool,
    /// What a `\{bytes:...}` atom reads besides the tokens; `None` for a pattern
    /// with no such atom.
    spans: Option<&'a SpanEdges>,
    /// The whitespace token whose span is being watched for: a `\{bytes:...}`
    /// atom taking bytes from this token's first byte marks its state, so an
    /// attempt or a binding opening there can tell that reading from one that
    /// stepped over the whitespace.
    opening: Option<u32>,
}

impl Fields<'_> {
    /// Whether a match can open on a whitespace token.
    fn opens_on_space(&self) -> bool {
        self.spans.is_some_and(|s| s.opens_on_space)
    }

    /// The bytes a `(?bytes:...)` leaf can begin a reading with, where the
    /// pattern has one; see [`SpanEdges::cuts`].
    fn cuts(&self) -> Option<[u64; 4]> {
        self.spans.and_then(|s| s.cuts)
    }
}

/// Whether the set of 256 bits `set` has the byte `b`.
fn holds_byte(set: &[u64; 4], b: u8) -> bool {
    set[usize::from(b >> 6)] & (1 << (b & 63)) != 0
}

/// `states` without those inside a token, for a step that reads whole tokens
/// from their first bytes: a bracket group and a run within edits. Only a
/// pattern with a `(?bytes:...)` leaf has a state inside a token.
fn on_token_edges(mut states: Vec<State>, fields: &Fields<'_>) -> Vec<State> {
    if fields.cuts().is_some() {
        states.retain(|s| s.inside == 0);
    }
    states
}

/// What a scan of a pattern with a `\{bytes:...}` atom keeps beside the
/// tokens.
struct SpanEdges {
    /// The ends of the tokens, ascending, each once: the edges a span can end
    /// at.
    ends: Vec<u32>,
    /// Whether a match can open on the atom, and through it on whitespace.
    opens_on_space: bool,
    /// Over the part of a stream that has arrived, whether each attempt marks
    /// what a later byte could change of it, in [`OPEN_READINGS`]; false over a
    /// whole input, which has no later byte.
    open: bool,
    /// The bytes a `(?bytes:...)` leaf of the pattern can begin a reading
    /// with, as a set of 256 bits, where the pattern has one: a token is cut
    /// only before such a byte, and a match begins inside a token only there.
    cuts: Option<[u64; 4]>,
}

/// The readings of one attempt that a later byte could change.
struct OpenReadings {
    /// The whitespace token the attempt is anchored on, where it is on one.
    anchor: Option<usize>,
    /// The best path among those readings.
    best: Option<Rank>,
    /// The path before the outermost `||` or `|>` that is being read, where
    /// one is; see [`in_group`].
    group: Option<Rank>,
}

thread_local! {
    /// What a later byte could change of the attempt this thread is making over
    /// the part of a stream that has arrived, from the attempt's start to its
    /// take. Every reading of an attempt is made on the thread that starts it.
    static OPEN_READINGS: std::cell::RefCell<Option<OpenReadings>> = const { std::cell::RefCell::new(None) };
}

impl SpanEdges {
    /// What `pattern` reads over `toks`, where it holds such an atom. A token
    /// can hold the ones after it, as a JSON string's head holds the words
    /// inside it, so the ends in token order need not ascend.
    fn of(pattern: &Pattern, toks: &[Token]) -> Option<SpanEdges> {
        pattern.has_byte_span().then(|| {
            let mut ends: Vec<u32> = toks.iter().map(|t| t.end).collect();
            ends.sort_unstable();
            ends.dedup();
            SpanEdges { ends, opens_on_space: pattern.opens_with_byte_span(), open: false, cuts: pattern.any_byte_starts() }
        })
    }

    /// Records a reading that a later byte could change, with the path `rank`,
    /// grown from `s` and still on the token `on` where it took none. A reading
    /// that went past the whitespace its attempt is anchored on, with no span
    /// taking that whitespace, is not a reading of the attempt, so it counts for
    /// nothing.
    fn mark_open(&self, rank: &Rank, s: &State, on: Option<usize>) {
        if !self.open {
            return;
        }
        OPEN_READINGS.with_borrow_mut(|open| {
            let open = open.as_mut().expect("an attempt over a stream is read on the thread that started it");
            if open.anchor.is_some_and(|token| on != Some(token)) && !s.env.contains_key(&OPENED) {
                return;
            }
            let rank = open.group.as_ref().unwrap_or(rank);
            if open.best.as_ref().is_none_or(|best| cmp_rank(rank, best).is_lt()) {
                open.best = Some(rank.clone());
            }
        });
    }

    /// Begins an attempt, anchored on the whitespace token `anchor` where it is.
    fn start_attempt(&self, anchor: Option<usize>) {
        if self.open {
            OPEN_READINGS.with_borrow_mut(|open| *open = Some(OpenReadings { anchor, best: None, group: None }));
        }
    }

    /// The best path marked over the attempt just made.
    fn take_open(&self) -> Option<Rank> {
        if !self.open {
            return None;
        }
        OPEN_READINGS.with_borrow_mut(|open| open.take().expect("an attempt over a stream was started on this thread").best)
    }
}

/// The reading `s` asked for a token past the end of those it was handed, which
/// over the part of a stream that has arrived is not the input's end when `end`
/// is the last of them. A bound inside them, as a bracket's mate is, is the same
/// in any stream. `on` is the token the reading stays on, for a step that takes
/// none.
#[cold]
#[inline(never)]
fn ran_off(spans: Option<&SpanEdges>, toks: &[Token], end: usize, s: &State, on: Option<usize>) {
    if end == toks.len()
        && let Some(spans) = spans
    {
        spans.mark_open(&s.rank, s, on);
    }
}

/// Runs `read`, which reads the sides of a `||` or a `|>` from a state with the
/// path `rank`.
///
/// Which side such a group prefers depends on what every side finds. Over the
/// part of a stream that has arrived, a later byte that changes one side can
/// change that preference, so an open reading inside the group is recorded with
/// the path before the outermost such group, and the attempt is not final.
fn in_group<T>(fields: &Fields<'_>, rank: &Rank, read: impl FnOnce() -> T) -> T {
    let outermost = fields.spans.is_some_and(|spans| spans.open)
        && OPEN_READINGS.with_borrow_mut(|open| {
            let group = &mut open.as_mut().expect("an attempt over a stream is read on the thread that started it").group;
            let outermost = group.is_none();
            if outermost {
                *group = Some(rank.clone());
            }
            outermost
        });
    let found = read();
    if outermost {
        OPEN_READINGS.with_borrow_mut(|open| {
            open.as_mut().expect("an attempt over a stream is read on the thread that started it").group = None;
        });
    }
    found
}

/// The context fields a pattern reads, built once per scan like the axis
/// fields and only when the pattern asks for them.
struct ContextBuild {
    window: Option<crate::context::ContextField<crate::profile::MagnitudeReading>>,
    relation: Option<crate::context::RelationContext<crate::profile::MagnitudeReading>>,
}

/// Build the context fields `pattern` reads over `toks`. The spectral and
/// echo fields already built for other atoms are reused; missing ones are
/// built here.
fn build_context(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    spectral: Option<&SpectralField>,
    echo: Option<&crate::echo::EchoField>,
    pixel_axes: Option<&crate::pixels::PixelAxes>,
    code: Option<crate::instructions::CodeLayout>,
) -> ContextBuild {
    use crate::context::{ContextConfig, fold_windows_parallel_of, record_period, relate_of};
    use crate::profile::{AxisCtx, MagnitudeProfile};
    let uses = pattern.context_uses();
    // The predicates read magnitude alone, so the folds hold magnitude
    // alone. It is a function of the token's bytes, so the readings need no
    // axis field behind them; over an image the magnitude is the pixel
    // axes', and over code it is decoded under the layout.
    let mut ctx = AxisCtx::new(input);
    ctx.pixel = pixel_axes;
    ctx.code = code;
    let window = uses.window.then(|| {
        let supers = crate::supertoken::SuperContext::build(toks, input);
        fold_windows_parallel_of::<MagnitudeProfile>(toks, &ctx, &supers, &ContextConfig::default())
    });
    // Each input of the related context is built only for the scope that
    // reads it: the regime cuts come from a spectral pass, the echo and key
    // folds from the recurrence field, the phase from the record period.
    let relation = uses.any_related().then(|| {
        let own_spectral;
        let cuts: &[usize] = if uses.regime {
            match spectral {
                Some(s) => &s.boundaries,
                None => {
                    // Only the change-point boundaries are read here, so the
                    // field is built for those alone: the period scan and the
                    // k-gram novelty would each be work at every byte of the
                    // input for a reading that nothing uses.
                    own_spectral =
                        crate::spectral::analyze_needing(input, &Default::default(), crate::spectral::Needs::boundaries());
                    &own_spectral.boundaries
                }
            }
        } else {
            &[]
        };
        let own_echo;
        let echo = if uses.echo || uses.key {
            match echo {
                Some(e) => e,
                None => {
                    own_echo = crate::echo::analyze_across_cores(toks, input);
                    &own_echo
                }
            }
        } else {
            own_echo =
                crate::echo::EchoField { frames: Vec::new(), keyed: 0, distinct: 0, novel: 0, echoed: 0 };
            &own_echo
        };
        let period = if uses.phase { record_period(toks, input) } else { None };
        relate_of::<MagnitudeProfile>(toks, &ctx, cuts, echo, period)
    });
    ContextBuild { window, relation }
}

/// For each token index, the 1-based comma-delimited field that token begins,
/// or `0` when it begins none. A token begins field `k` when exactly `k - 1`
/// significant commas precede it and it is at the input start or directly
/// after a comma.
pub(crate) fn field_start_index(input: &[u8], toks: &[Token]) -> Vec<u32> {
    let mut out = vec![0u32; toks.len()];
    let mut commas = 0u32;
    let mut any_significant = false;
    let mut prev_was_comma = false;
    for (p, t) in toks.iter().enumerate() {
        if t.kind == TokenKind::Whitespace {
            // Insignificant: it neither opens a field nor closes one.
            if !any_significant || prev_was_comma {
                out[p] = commas + 1;
            }
            continue;
        }
        if !any_significant || prev_was_comma {
            out[p] = commas + 1;
        }
        any_significant = true;
        if t.kind == TokenKind::Punct && text(input, t) == b"," {
            commas += 1;
            prev_was_comma = true;
        } else {
            prev_was_comma = false;
        }
    }
    out
}

/// A register environment: register *id* to the bound value's byte span
/// `(start, end)` in the input, resolved to text only when a register-
/// equality atom compares it or a completed match reports it.
///
/// Three layers keep this off the per-state hot path, each removing a cost
/// the measurement found scaled per register:
///
/// - **Interned key.** Register names are interned to a dense `u16` id once
///   per scan (see [`collect_registers`]); the map is keyed by id, not by
///   `String`. The active-set dedup hashes the whole state per reachable
///   position, so a `String` key meant hashing register names on the hot
///   path -- a cost that grew linearly with register count (+72% for one
///   register, +120% for two). A `u16` key hashes in constant time and
///   keeps the hash well-distributed, so the dedup never degrades.
/// - **Span value.** The value is a byte span, not a `String`, so a bind
///   stores two integers instead of allocating and copying the matched
///   text; the text is resolved lazily at a register-equality check or at
///   final capture output.
/// - **Copy-on-write map.** The map is wrapped in `Rc`: a reachable state
///   is *carried* far more often than its registers are *bound* (every
///   atom match clones the state to advance its position, but a `:name`
///   bind happens only at the few positions that capture), so sharing the
///   map through `Rc` makes each carry-clone a refcount bump, and only a
///   bind costs a real clone, via `Rc::make_mut`.
///
/// `Rc<T>` derives `Hash`/`Eq`/`Ord` from the pointee, so the dedup
/// compares register contents, not pointers, and stays correct. Measured:
/// carrying one register entry cost +112% with a cloned
/// `BTreeMap<String, String>`; the three layers cut that to single digits.
type Env = Rc<BTreeMap<u16, (usize, usize)>>;

/// The distinct register names referenced by `pat`, in first-encounter
/// order. A register's id is its index here; the set engine keys its
/// environment by that id rather than by name, so names are compared once,
/// at scan setup, instead of on every dedup of a reachable state.
fn collect_registers(pat: &Pattern) -> Vec<String> {
    fn walk(pat: &Pattern, out: &mut Vec<String>) {
        let push = |name: &str, out: &mut Vec<String>| {
            if !out.iter().any(|r| r == name) {
                out.push(name.to_string());
            }
        };
        match pat {
            Pattern::Empty | Pattern::Guard(..) | Pattern::Anchor(_) | Pattern::Raw(_) => {}
            Pattern::ByteSpan(s) => s.names().for_each(|name| push(name, out)),
            Pattern::Atom(Atom::BoundBytes(b)) => b.names().for_each(|name| push(name, out)),
            Pattern::Assert(p, _, _) => walk(p, out),
            Pattern::Atom(
                Atom::RegisterEq(name, _)
                | Atom::RegisterRelated(name, _)
                | Atom::RegisterWithin(name, _, _)
                | Atom::RegisterKin(name, _),
            ) => {
                push(name, out);
            }
            // A relative magnitude predicate keyed on a register reads that
            // register, so it is referenced like an equality would be.
            Pattern::Atom(a) => {
                if let Some(name) = a.key_scope() {
                    push(name, out);
                }
            }
            Pattern::Concat(ps) | Pattern::Alt(ps, _) => ps.iter().for_each(|p| walk(p, out)),
            Pattern::Opt(p, _)
            | Pattern::Star(p, _)
            | Pattern::Plus(p, _)
            | Pattern::Repeat(p, _, _, _)
            | Pattern::Atomic(p)
            | Pattern::Balanced(_, p)
            | Pattern::Field(_, p) => walk(p, out),
            Pattern::Bind(name, _, p) => {
                push(name, out);
                walk(p, out);
            }
            Pattern::Within(v, _) => {
                for e in v {
                    if let Some((name, _)) = &e.bind {
                        push(name, out);
                    }
                    walk(&Pattern::Atom(e.atom.clone()), out);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(pat, &mut out);
    out
}

/// The interned id of register `name`, or `None` when the pattern never
/// references it (a possibility only for a malformed register-equality with
/// no matching bind, which then simply never matches).
fn reg_id(regs: &[String], name: &str) -> Option<u16> {
    regs.iter().position(|r| r == name).map(|i| i as u16)
}

/// The id under which a state's environment keeps [`Fields::opening`]'s mark:
/// past every register's, so no name reads it and no match reports it.
const OPENED: u16 = u16::MAX;

/// Binds register `name` to `span` in `state`, keeping the binding where the
/// register holds a list.
fn write_register(state: &mut State, name: &str, span: (usize, usize), regs: &[String], fields: &Fields<'_>) {
    let id = reg_id(regs, name).expect("a named group's register is collected");
    Rc::make_mut(&mut state.env).insert(id, span);
    if fields.lists.contains(&id) {
        state.hist = Some(Rc::new(HistNode { id, span, prev: state.hist.take() }));
    }
}

/// Binds in `state` the part each named group of `bound` took of the token at
/// index `p`. Out of line, so the atoms that bind nothing read past a call.
#[cold]
#[inline(never)]
fn bind_parts(bound: &crate::byte_search::BoundBytes, input: &[u8], toks: &[Token], p: usize, regs: &[String], fields: &Fields<'_>, state: &mut State) {
    let (token, at) = (text(input, &toks[p]), toks[p].start());
    for (name, (start, end)) in bound.bound_in(token) {
        write_register(state, name, (at + start, at + end), regs, fields);
    }
}

/// The choices a derivation made, one entry after another: its preference
/// path.
///
/// The first entry in which two paths differ decides between them, and the
/// lower entry is preferred: an earlier branch, one more round of a greedy
/// loop, an earlier stop of a lazy one. A path compares below every path that
/// goes on after it, so the empty one is the lowest.
///
/// The states share the paths. A step adds its entry and copies none of the
/// entries before it, so a round of a loop costs the same after ten rounds and
/// after 100,000. The last entries are in the state itself, up to six of them,
/// and every seven entries before those are one [`Chunk`] on the heap, so a
/// short path needs no allocation.
#[derive(Clone, Default)]
struct Rank {
    /// The last chunk of the path, which leads to the ones before it.
    chunks: Option<Rc<Chunk>>,
    /// The entries after the chunks, at most six, from the highest byte down.
    /// The lowest byte is how many there are, which puts a path below the ones
    /// that go on after it.
    rest: u64,
}

/// Seven entries of a preference path and the way back to the ones before
/// them; see [`Rank`].
struct Chunk {
    /// The entries, laid out as [`Rank::rest`] is.
    word: u64,
    /// How many chunks the path has, this one included.
    depth: usize,
    /// The chunk before this one, or `None` for the first.
    before: Option<Rc<Chunk>>,
    /// A chunk further back. How far depends on `depth` alone, and following
    /// these reaches any depth in a number of steps that grows with the
    /// logarithm of the path's length.
    jump: Option<Rc<Chunk>>,
}

/// How many entries a [`Chunk`] has.
const CHUNK_ENTRIES: usize = 7;

impl Chunk {
    /// The chunk of `word` on the path that ends in `before`.
    fn after(before: Option<Rc<Chunk>>, word: u64) -> Chunk {
        let depth = before.as_ref().map_or(0, |near| near.depth) + 1;
        let jump = before.as_ref().map(|near| {
            // Two jumps of one length in a row make a jump of twice the length.
            let twice = near.jump.as_ref().and_then(|far| far.jump.as_ref().filter(|last| near.depth - far.depth == far.depth - last.depth));
            Rc::clone(twice.unwrap_or(near))
        });
        Chunk { word, depth, before, jump }
    }

    /// The chunk at `depth` on the path to this one, which is at that depth or
    /// a higher one.
    fn at_depth(self: &Rc<Chunk>, depth: usize) -> &Rc<Chunk> {
        let mut chunk = self;
        while chunk.depth > depth {
            let far = chunk.jump.as_ref().filter(|far| far.depth >= depth);
            chunk = far.or(chunk.before.as_ref()).expect("a chunk after the first has one before it");
        }
        chunk
    }

    /// How many chunks the path to `a` shares with the path to `b`, two chunks
    /// at the same depth.
    fn shared(a: &Rc<Chunk>, b: &Rc<Chunk>) -> usize {
        let (mut a, mut b) = (a, b);
        while !Rc::ptr_eq(a, b) {
            let far = a.jump.as_ref().zip(b.jump.as_ref()).filter(|(a, b)| !Rc::ptr_eq(a, b));
            let Some(back) = far.or(a.before.as_ref().zip(b.before.as_ref())) else { return 0 };
            (a, b) = back;
        }
        a.depth
    }
}

impl Drop for Chunk {
    /// Frees the chunks before this one in a loop. One call inside another for
    /// each of them would use up the stack on a long path.
    fn drop(&mut self) {
        // `before` leads to the chunk a jump names, so the jump goes first and
        // frees nothing.
        self.jump = None;
        let mut before = self.before.take();
        while let Some(mut chunk) = before.and_then(Rc::into_inner) {
            chunk.jump = None;
            before = chunk.before.take();
        }
    }
}

impl std::fmt::Debug for Rank {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.entries()).finish()
    }
}

impl Rank {
    /// How many chunks the path has.
    fn depth(&self) -> usize {
        self.chunks.as_ref().map_or(0, |last| last.depth)
    }

    /// How many entries the path has.
    fn len(&self) -> usize {
        self.depth() * CHUNK_ENTRIES + (self.rest & 0xFF) as usize
    }

    /// The entries of the path, the first one first.
    fn entries(&self) -> Vec<u8> {
        let mut words = vec![self.rest];
        let mut chunk = self.chunks.as_ref();
        while let Some(at) = chunk {
            words.push(at.word);
            chunk = at.before.as_ref();
        }
        words.iter().rev().flat_map(|word| word.to_be_bytes().into_iter().take((word & 0xFF) as usize)).collect()
    }

    /// Adds `entry` at the end of the path.
    fn push(&mut self, entry: u8) {
        let len = self.rest & 0xFF;
        let word = (self.rest | u64::from(entry) << (56 - 8 * len)) + 1;
        if len + 1 < CHUNK_ENTRIES as u64 {
            self.rest = word;
        } else {
            self.chunks = Some(Rc::new(Chunk::after(self.chunks.take(), word)));
            self.rest = 0;
        }
    }

    /// Adds the entries of `code` at the end of the path.
    fn extend(&mut self, code: &PlaceCode) {
        for &entry in code.entries() {
            self.push(entry);
        }
    }

    /// This path with the entries of `code` after it.
    fn extended_by(&self, code: &PlaceCode) -> Rank {
        let mut path = self.clone();
        path.extend(code);
        path
    }

    /// The entries after the first `depth` chunks, up to seven of them, laid
    /// out as `rest` is.
    fn word_after(&self, depth: usize) -> u64 {
        let longer = self.chunks.as_ref().filter(|last| last.depth > depth);
        longer.map_or(self.rest, |last| last.at_depth(depth + 1).word)
    }

    /// The order of two paths whose last chunks are different ones.
    ///
    /// The chunks they share are skipped. The ones after those are compared in
    /// groups of one, two, four and so on, each group from its end back, so the
    /// cost depends on how far the first difference is from the shared part,
    /// and hardly on how long the paths are.
    #[cold]
    #[inline(never)]
    fn cmp_chunks(&self, other: &Rank) -> std::cmp::Ordering {
        let common = self.depth().min(other.depth());
        if let Some((a, b)) = self.chunks.as_ref().zip(other.chunks.as_ref()) {
            let (a, b) = (a.at_depth(common), b.at_depth(common));
            let (mut same, mut group) = (Chunk::shared(a, b), 1);
            while same < common {
                let until = common.min(same + group);
                let (mut x, mut y) = (a.at_depth(until), b.at_depth(until));
                let mut order = x.word.cmp(&y.word);
                while x.depth > same + 1 {
                    (x, y) = x.before.as_ref().zip(y.before.as_ref()).expect("a chunk after the first has one before it");
                    // The difference nearer the start of the paths decides.
                    order = x.word.cmp(&y.word).then(order);
                }
                if order.is_ne() {
                    return order;
                }
                (same, group) = (until, group * 2);
            }
        }
        self.word_after(common).cmp(&other.word_after(common))
    }
}

/// A number as entries of a preference path: a lower number compares below a
/// higher one, and the entries of one number never begin those of another, so
/// what follows them is compared only between paths with the same number.
///
/// A number below 240 is one entry. A higher one is an entry for how many bytes
/// it has, and then those bytes, the highest first.
struct PlaceCode {
    entries: [u8; 9],
    len: usize,
}

impl PlaceCode {
    /// The code of `place`, where the lowest place is the preferred one.
    fn of(place: usize) -> PlaceCode {
        let mut entries = [0; 9];
        if place < 240 {
            entries[0] = place as u8;
            return PlaceCode { entries, len: 1 };
        }
        let bytes = (place as u64).to_be_bytes();
        let zeros = bytes.iter().take_while(|&&byte| byte == 0).count();
        let len = bytes.len() - zeros;
        entries[0] = 239 + len as u8;
        entries[1..=len].copy_from_slice(&bytes[zeros..]);
        PlaceCode { entries, len: len + 1 }
    }

    /// The code of a loop that ran `rounds` times: a greedy loop prefers more
    /// rounds, and a lazy one fewer.
    fn of_rounds(g: Greed, rounds: usize) -> PlaceCode {
        let mut code = PlaceCode::of(rounds);
        if g == Greed::Greedy {
            code.entries = code.entries.map(|entry| !entry);
        }
        code
    }

    /// The entries that spell the number.
    fn entries(&self) -> &[u8] {
        &self.entries[..self.len]
    }
}

/// One binding of a register bound under a repetition, and the bindings
/// before it: a list shared by every state that forked after the binding, so
/// a fork copies one pointer and a binding adds one node.
#[derive(Debug)]
struct HistNode {
    id: u16,
    span: (usize, usize),
    prev: Hist,
}

impl Drop for HistNode {
    /// Frees the bindings before this one in a loop. One call inside another
    /// for each of them would use up the stack on a long list.
    fn drop(&mut self) {
        let mut prev = self.prev.take();
        while let Some(mut node) = prev.and_then(Rc::into_inner) {
            prev = node.prev.take();
        }
    }
}

/// The bindings a state's registers under a repetition have made, newest
/// first; nothing for a pattern that binds none under one.
type Hist = Option<Rc<HistNode>>;

/// One reachable matcher state.
///
/// `Eq` and `Hash` cover the position, `at` and `inside`, and `env` only, not
/// `rank` or `hist`. Two
/// derivations reaching the same position with the same registers have
/// identical futures, so they are one state and the dedup collapses them; the
/// branch path that got there decides only which of the two is preferred, and
/// the bindings it made under a repetition ride with the one kept. Keeping
/// rank out of the identity is what stops a preferred and a non-preferred
/// derivation coexisting and doubling the set at every alternation.
///
/// Deduplicating with a linear scan would make each star fixpoint quadratic
/// and the whole scan cubic, which is the difference between a matcher that
/// shrugs off adversarial input and one that stalls on it.
#[derive(Clone, Debug)]
struct State {
    /// Token index reached, which [`State::pos`] reads as an index. Four bytes,
    /// beside [`Self::inside`], keep a state the width the sweep was tuned for.
    at: u32,
    /// How far into the token at `at` the state is, in bytes, where a
    /// `(?bytes:...)` leaf's edge cut the token; 0 at the token's first byte.
    /// The [`PENDING`] bit marks a cut a token atom made by taking the token's
    /// first part, which only a leaf goes on from.
    inside: u32,
    /// Registers bound so far.
    env: Env,
    /// Preference path; see [`Rank`].
    rank: Rank,
    /// Every binding made so far under a repetition; see [`Hist`].
    hist: Hist,
}

impl PartialEq for State {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at && self.inside == other.inside && self.env == other.env
    }
}

impl Eq for State {}

impl std::hash::Hash for State {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.at.hash(h);
        self.inside.hash(h);
        self.env.hash(h);
    }
}

/// The token index `i` as a state keeps it, in four bytes: an input has under
/// 4 Gi tokens wherever its spans' offsets, four bytes too, can name its end.
fn token_index(i: usize) -> u32 {
    u32::try_from(i).expect("a state's token index is under 4 Gi")
}

/// The empty environment, shared rather than built.
///
/// [`State::start`] runs once at every anchor the sweep offers, and building a
/// map there allocated an empty `BTreeMap` behind an `Rc` for every significant
/// token in the input whether the pattern bound a register or not. Sampling the
/// callers of a scan's allocations put `State::start` among the largest.
///
/// Sharing one is safe because the map is already copy-on-write: every write
/// goes through `Rc::make_mut`, which clones when the count is above one, so a
/// state that binds a register gets a map of its own and the shared empty one
/// is never written through.
///
/// Per thread, because an `Rc` is not shared across threads - which is also
/// where the parallel sweep wants it, each worker bumping a count that is in
/// no other worker's cache line.
fn empty_env() -> Env {
    thread_local! {
        static EMPTY: Env = Rc::new(BTreeMap::new());
    }
    EMPTY.with(Clone::clone)
}

impl State {
    /// A state at `pos` with no registers and no branch choices.
    fn start(pos: usize) -> Self {
        State { at: token_index(pos), inside: 0, env: empty_env(), rank: Rank::default(), hist: None }
    }

    /// The token index reached.
    fn pos(&self) -> usize {
        self.at as usize
    }

    /// The bindings under a repetition, oldest first, as register id and
    /// byte span.
    fn history(&self) -> Vec<(u16, (usize, usize))> {
        let mut out = Vec::new();
        let mut cur = self.hist.as_ref();
        while let Some(node) = cur {
            out.push((node.id, node.span));
            cur = node.prev.as_ref();
        }
        out.reverse();
        out
    }

    /// The token reached and the byte reached inside it, which puts the state
    /// that is further on above the other.
    fn reach(&self) -> (u32, u32) {
        (self.at, self.inside & !PENDING)
    }

    /// Adds the entries of `code` at the end of the state's path.
    fn add_place(&mut self, code: &PlaceCode) {
        self.rank.extend(code);
        note_extended(self.rank.len());
    }

    /// This state with the entries of `code` at the end of its path.
    fn with_place(mut self, code: &PlaceCode) -> Self {
        self.add_place(code);
        self
    }
}

/// Order two preference paths, lower being preferred.
///
/// Every choice a derivation makes writes an entry, and each entry is already
/// oriented so that the preferred option sorts lower: an earlier alternation
/// branch, another iteration of a greedy quantifier, an earlier stop for a
/// lazy one. Two derivations therefore match entry by entry until the first
/// point where they chose differently, and that entry decides.
fn cmp_rank(a: &Rank, b: &Rank) -> std::cmp::Ordering {
    note_compared();
    match (&a.chunks, &b.chunks) {
        (None, None) => a.rest.cmp(&b.rest),
        (Some(x), Some(y)) if Rc::ptr_eq(x, y) => a.rest.cmp(&b.rest),
        (Some(_), _) | (None, Some(_)) => a.cmp_chunks(b),
    }
}

/// The order in which two states are preferred: by path, and of two with the
/// same path the one that reached further. Only the parts a token atom cuts
/// for a `(?bytes:...)` leaf have the same path.
fn preferred(a: &State, b: &State) -> std::cmp::Ordering {
    cmp_rank(&a.rank, &b.rank).then_with(|| b.reach().cmp(&a.reach()))
}

/// Where the preferred state is in `states`, or `None` for an empty set.
///
/// The index rather than the state, so a caller with the vector can keep
/// the one it names and drop the rest in place.
fn best_index(states: &[State]) -> Option<usize> {
    (0..states.len()).min_by(|&a, &b| preferred(&states[a], &states[b]))
}

/// How many register spans a match carries without allocating.
///
/// Two spans are sixteen bytes, which is what the fat pointer of the shared
/// form already costs, so carrying them inline widens nothing: [`Regs`] is the
/// size of the `Vec` it stands in for, and a match that binds nothing is no
/// larger for it.
pub const INLINE_REGS: usize = 2;

/// The register spans of one match.
///
/// A match's register count is a property of its pattern, not of the match, so
/// every match of one pattern carries the same number. What changes with that
/// number is which way of keeping it is cheapest, and the two costs are both
/// measured here: a heap allocation and its free is 60.5 nanoseconds a match,
/// and a reference count's clone and drop is 10.
///
/// So neither form wins everywhere. Up to [`INLINE_REGS`] the spans ride in the
/// match and cost neither. Beyond it they are shared by reference count, which
/// is six times cheaper than allocating per match and lets a match cross a
/// thread without copying them.
#[derive(Clone)]
pub enum Regs {
    /// No registers, which is what every match of a pattern that binds none
    /// carries.
    ///
    /// A variant of its own rather than an empty `Inline`, because this is the
    /// commonest match in the crate and it is built by a path that does nothing
    /// else: `captures` over a non-binding pattern is `Match::from` per span and
    /// no work besides. Filling a zeroed inline array there measured 6.8
    /// nanoseconds a match against writing a discriminant, which over eight rows
    /// of the comparison was 3.41 ms - more than keeping the registers inline
    /// won back on the two rows that bind.
    None,
    /// The spans a match carries itself, and how many of them are live.
    Inline(u8, [Span; INLINE_REGS]),
    /// More spans than ride inline, counted rather than copied.
    Shared(std::sync::Arc<[Span]>),
}

impl Regs {
    /// No registers.
    #[must_use]
    #[inline]
    pub const fn none() -> Self {
        Regs::None
    }

    /// The spans of `from`, inline where they fit and shared where they do not.
    #[must_use]
    #[inline]
    pub fn from_slice(from: &[Span]) -> Self {
        if from.is_empty() {
            return Regs::None;
        }
        if from.len() <= INLINE_REGS {
            let mut inline = [Span { start: 0, end: 0 }; INLINE_REGS];
            inline[..from.len()].copy_from_slice(from);
            let n = u8::try_from(from.len()).expect("at most INLINE_REGS");
            Regs::Inline(n, inline)
        } else {
            Regs::Shared(from.into())
        }
    }

    /// The spans, whichever way they are kept.
    #[must_use]
    #[inline]
    pub fn as_slice(&self) -> &[Span] {
        match self {
            Regs::None => &[],
            Regs::Inline(n, spans) => &spans[..*n as usize],
            Regs::Shared(spans) => spans,
        }
    }

    /// The spans to write through, for a caller rebasing them onto another
    /// region of the input.
    ///
    /// Spans another match still shares are copied before the first such write,
    /// so rebasing one match never rewrites another's registers.
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [Span] {
        match self {
            Regs::None => &mut [],
            Regs::Inline(n, spans) => &mut spans[..*n as usize],
            Regs::Shared(spans) => {
                if std::sync::Arc::get_mut(spans).is_none() {
                    *spans = spans.to_vec().into();
                }
                std::sync::Arc::get_mut(spans).expect("no other owner remains")
            }
        }
    }
}

impl std::ops::Deref for Regs {
    type Target = [Span];
    #[inline]
    fn deref(&self) -> &[Span] {
        self.as_slice()
    }
}

impl From<Vec<Span>> for Regs {
    #[inline]
    fn from(v: Vec<Span>) -> Self {
        Regs::from_slice(&v)
    }
}

// Filled straight into the form the match will keep, so a caller that has an
// iterator and not a slice also allocates nothing for the counts that ride
// inline. The first spans past the inline width are what says a vector is
// needed, and it is built only then.
impl FromIterator<Span> for Regs {
    fn from_iter<I: IntoIterator<Item = Span>>(iter: I) -> Self {
        let mut it = iter.into_iter();
        let mut inline = [Span { start: 0, end: 0 }; INLINE_REGS];
        let mut n = 0usize;
        for slot in &mut inline {
            let Some(span) = it.next() else { break };
            *slot = span;
            n += 1;
        }
        match it.next() {
            None if n == 0 => Regs::None,
            None => Regs::Inline(u8::try_from(n).expect("at most INLINE_REGS"), inline),
            Some(over) => {
                let mut all: Vec<Span> = Vec::with_capacity(n + 2);
                all.extend_from_slice(&inline[..n]);
                all.push(over);
                all.extend(it);
                Regs::Shared(all.into())
            }
        }
    }
}

// By the spans and not by how they are kept: the same registers kept inline and
// kept shared are the same registers, and a caller comparing two matches is
// asking about the registers.
impl PartialEq for Regs {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for Regs {}

impl std::fmt::Debug for Regs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_slice().fmt(f)
    }
}

/// A reported match: a half-open byte span plus the registers bound
/// when the match completed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Inclusive start byte offset of the match in the input.
    pub start: usize,
    /// Exclusive end byte offset of the match in the input.
    pub end: usize,
    /// Captured registers as spans, in the order of their names in
    /// [`Self::names`], which is sorted by name.
    ///
    /// Spans rather than text, because the engine binds positions and the
    /// text is a slice of the input the caller already has. A register
    /// that matched nothing carries an empty span, and so does one that took
    /// no part in the match, which `extra` names.
    ///
    /// Positions rather than pairs, because the names belong to the pattern and
    /// not to any one of its matches: carrying an owned name in each cost 58.4
    /// nanoseconds a match, half of what resolving a match cost at all.
    ///
    /// Read through [`Self::captures`], as the names are read through
    /// [`Self::names`], so that how the spans are kept stays this type's to
    /// choose. Keeping them in a `Vec` cost a heap allocation and its free per
    /// match, 60.5 nanoseconds, which on a pattern binding one register was
    /// more than the whole rest of resolving it.
    pub(crate) captures: Regs,
    /// The register names, in the order of their spans in `captures`, and
    /// nothing where the pattern names none.
    ///
    /// Shared with every other match of the same pattern, so a match carries a
    /// reference count rather than a copy of them - and a match of a pattern
    /// that names no register carries neither. A shared empty list still costs
    /// the two atomics of a clone and a drop a match, which on a scan reporting
    /// fifty thousand is half a millisecond to hand back nothing.
    names: Option<std::sync::Arc<[String]>>,
    /// What few matches carry beyond their spans: the bindings of registers
    /// bound under a repetition, and the registers that took no part. Behind
    /// one pointer, so a match that carries neither costs one word.
    extra: Option<Box<Extra>>,
}

/// The bindings the registers under a repetition made in one match: each
/// register's index in the match's names with its spans, oldest first.
type Bindings = Vec<(usize, Vec<WideSpan>)>;

/// What a [`Match`] carries that most matches do not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Extra {
    /// Every binding of each register bound under a repetition, oldest first,
    /// keyed by the register's index in the match's names.
    lists: Bindings,
    /// The registers that took no part in the match, by their index in the
    /// match's names, ascending. Each holds an empty span in the captures, as
    /// a register that took part and matched nothing does.
    no_part: Vec<usize>,
    /// Every register's span, in the order of the match's names, where one of
    /// them ends past [`u32::MAX`] bytes into the input; empty otherwise, and
    /// then the match's own registers are the spans.
    wide: Vec<WideSpan>,
}

impl Match {
    /// A match with no registers bound.
    ///
    /// Inlined because a cursor builds one per match: it is five field writes,
    /// and a call to it across the module boundary costs more than the writes.
    #[must_use]
    #[inline]
    pub fn plain(start: usize, end: usize) -> Self {
        Match { start, end, captures: Regs::none(), names: None, extra: None }
    }

    /// This match's [`Extra`], made where it has none.
    fn extra_mut(&mut self) -> &mut Extra {
        self.extra.get_or_insert_with(Box::default)
    }

    /// This match with no [`Extra`] where its extra is empty, so two matches
    /// carrying the same things compare equal however they were built.
    fn tidied(mut self) -> Self {
        if self.extra.as_deref().is_some_and(|extra| extra.lists.is_empty() && extra.no_part.is_empty() && extra.wide.is_empty()) {
            self.extra = None;
        }
        self
    }

    /// This match carrying `lists`: every binding of each register bound
    /// under a repetition, keyed by its index in [`Self::names`].
    #[must_use]
    pub(crate) fn with_lists(mut self, lists: Bindings) -> Self {
        self.extra_mut().lists = lists;
        self.tidied()
    }

    /// This match with the registers at the indices `no_part`, ascending,
    /// named as ones that took no part in it.
    #[must_use]
    pub(crate) fn with_no_part(mut self, no_part: Vec<usize>) -> Self {
        if no_part.is_empty() && self.extra.is_none() {
            return self;
        }
        self.extra_mut().no_part = no_part;
        self.tidied()
    }

    /// This match with `wide` as every register's span, for a match one of
    /// whose registers ends past [`u32::MAX`] bytes. An empty `wide` leaves the
    /// match's own registers as its spans.
    #[must_use]
    pub(crate) fn with_wide(mut self, wide: Vec<WideSpan>) -> Self {
        if wide.is_empty() {
            return self;
        }
        self.set_registers(wide);
        self.tidied()
    }

    /// The indices, ascending, of the registers that took no part in this
    /// match.
    #[must_use]
    pub(crate) fn no_part(&self) -> &[usize] {
        self.extra.as_deref().map_or(&[][..], |extra| extra.no_part.as_slice())
    }

    /// Every register's span where one of them ends past [`u32::MAX`] bytes,
    /// and nothing otherwise.
    #[must_use]
    pub(crate) fn wide_spans(&self) -> &[WideSpan] {
        self.extra.as_deref().map_or(&[][..], |extra| extra.wide.as_slice())
    }

    /// Every binding the register called `name` made in this match, oldest
    /// first, where the register is bound under a repetition; `None` for a
    /// register that is not, whose one binding [`Self::group_span`] gives.
    #[must_use]
    pub fn list(&self, name: &str) -> Option<&[WideSpan]> {
        let i = self.names().iter().position(|n| n == name)?;
        self.extra.as_ref()?.lists.iter().find(|(k, _)| *k == i).map(|(_, spans)| spans.as_slice())
    }

    /// Every register bound under a repetition, with its bindings.
    pub fn lists(&self) -> impl Iterator<Item = (&str, &[WideSpan])> {
        self.extra
            .as_deref()
            .map_or(&[][..], |extra| extra.lists.as_slice())
            .iter()
            .map(|(k, spans)| (self.names()[*k].as_str(), spans.as_slice()))
    }

    /// A match with `captures`, named by `names` in the same order.
    ///
    /// An empty `names` is kept as none, so a match of a pattern naming no
    /// register is the same match however it was built.
    #[must_use]
    #[inline]
    pub fn bound(
        start: usize,
        end: usize,
        captures: Regs,
        names: std::sync::Arc<[String]>,
    ) -> Self {
        Match { start, end, captures, names: (!names.is_empty()).then_some(names), extra: None }
    }

    /// The register names, in the order of their spans in [`Self::captures`].
    #[must_use]
    pub fn names(&self) -> &[String] {
        self.names.as_deref().unwrap_or(&[])
    }

    /// The spans this match's registers bound, in the order of their names in
    /// [`Self::names`].
    ///
    /// A register that took no part in the match has an empty span here, as
    /// one that took part and matched nothing does; [`Self::capture`]
    /// distinguishes the two.
    #[must_use]
    pub fn captures(&self) -> Vec<WideSpan> {
        match self.wide_registers() {
            Some(wide) => wide.to_vec(),
            None => self.captures.iter().copied().map(WideSpan::from).collect(),
        }
    }

    /// The span of the `i`th register, in the order of [`Self::names`], or
    /// `None` where `i` names no register or that register took no part in
    /// this match.
    ///
    /// A register that took part and matched nothing gives an empty span, so
    /// the byte pattern `(a)|(b)` over `b` gives `None` for its first group,
    /// and `(a*)b` over `b` an empty span for its one group.
    #[must_use]
    pub fn capture(&self, i: usize) -> Option<WideSpan> {
        let span = self.register(i)?;
        (self.no_part().binary_search(&i).is_err()).then_some(span)
    }

    /// The span of the register called `name`, or `None` where the pattern
    /// names no such register or it took no part in this match, as
    /// [`Self::capture`] reads it.
    #[must_use]
    pub fn capture_named(&self, name: &str) -> Option<WideSpan> {
        self.capture(self.names().iter().position(|n| n == name)?)
    }

    /// The `i`th register's span, whichever way the match keeps it: in its
    /// extra where a register ends past [`u32::MAX`] bytes, and as its own
    /// otherwise.
    pub(crate) fn register(&self, i: usize) -> Option<WideSpan> {
        match self.wide_registers() {
            Some(wide) => wide.get(i).copied(),
            None => self.captures.get(i).copied().map(WideSpan::from),
        }
    }

    /// Every register's span, kept in the extra where one of them ends past
    /// [`u32::MAX`] bytes; `None` where the match's own registers are them.
    fn wide_registers(&self) -> Option<&[WideSpan]> {
        self.extra.as_deref().map(|extra| extra.wide.as_slice()).filter(|wide| !wide.is_empty())
    }

    /// `spans` as this match's register spans: its own registers where every
    /// one ends within [`u32::MAX`] bytes, and its extra's otherwise, with its
    /// own zeroed so that two matches of the same spans compare equal.
    fn set_registers(&mut self, spans: Vec<WideSpan>) {
        if spans.iter().all(|s| s.end <= u32::MAX as usize) {
            for (slot, s) in self.captures.as_mut_slice().iter_mut().zip(&spans) {
                slot.start = s.start as u32;
                slot.end = s.end as u32;
            }
            if let Some(extra) = self.extra.as_mut() {
                extra.wide.clear();
            }
        } else {
            self.captures.as_mut_slice().fill(Span { start: 0, end: 0 });
            self.extra_mut().wide = spans;
        }
    }

    /// The register spans to write through, for a caller rebasing this match
    /// onto another region of the input.
    ///
    /// # Panics
    ///
    /// Where a register ends past [`u32::MAX`] bytes, which these narrow spans
    /// cannot address; [`Self::shifted`] and [`Self::remapped`] rebase such a
    /// match.
    #[inline]
    pub fn captures_mut(&mut self) -> &mut [Span] {
        assert!(
            self.wide_registers().is_none(),
            "captures_mut on a match whose registers end past 4 GiB; rebase it with shifted or remapped"
        );
        self.captures.as_mut_slice()
    }

    /// This match found over a window of a longer input, as a match of that
    /// input: its span, the registers that took part in it and every binding
    /// made under a repetition moved by `by`, where the window begins in it. A
    /// register that took no part keeps the span it has, as a match found over
    /// the whole input does. Registers that end within [`u32::MAX`] bytes stay
    /// the match's own; once one ends past that, every register is kept wide
    /// in the match's extra.
    #[must_use]
    pub fn shifted(mut self, by: usize) -> Match {
        self.start += by;
        self.end += by;
        let no_part = self.extra.as_deref().map_or(&[][..], |extra| extra.no_part.as_slice());
        let took_part = |i: usize| no_part.binary_search(&i).is_err();
        let narrow = self.wide_registers().is_none() && self.captures.iter().all(|s| s.end().saturating_add(by) <= u32::MAX as usize);
        if narrow {
            let by32 = by as u32;
            for (i, s) in self.captures.as_mut_slice().iter_mut().enumerate() {
                if took_part(i) {
                    s.start += by32;
                    s.end += by32;
                }
            }
        } else {
            let moved: Vec<WideSpan> = (0..self.captures.len())
                .filter_map(|i| self.register(i).map(|s| (i, s)))
                .map(|(i, s)| if took_part(i) { WideSpan { start: s.start + by, end: s.end + by } } else { s })
                .collect();
            self.set_registers(moved);
        }
        if let Some(extra) = self.extra.as_mut() {
            extra.lists.iter_mut().flat_map(|(_, spans)| spans.iter_mut()).for_each(|s| {
                s.start += by;
                s.end += by;
            });
        }
        self.tidied()
    }

    /// This match with every offset in it read through `start` and `end`:
    /// its span's start and each register's start through `start`, their ends
    /// through `end`, and every binding made under a repetition the same, as
    /// a match over a view of a reading's atoms reads back as a match over
    /// the reading. A register that took no part keeps the span it has.
    /// Registers that end within [`u32::MAX`] bytes stay the match's own; once
    /// one ends past that, every register is kept wide in the match's extra.
    #[must_use]
    pub fn remapped(mut self, start: impl Fn(usize) -> usize, end: impl Fn(usize) -> usize) -> Match {
        self.start = start(self.start);
        self.end = end(self.end);
        let no_part = self.extra.as_deref().map_or(&[][..], |extra| extra.no_part.as_slice());
        let mapped: Vec<WideSpan> = (0..self.captures.len())
            .filter_map(|i| self.register(i).map(|s| (i, s)))
            .map(|(i, s)| if no_part.binary_search(&i).is_err() { WideSpan { start: start(s.start), end: end(s.end) } } else { s })
            .collect();
        self.set_registers(mapped);
        if let Some(extra) = self.extra.as_mut() {
            extra.lists.iter_mut().flat_map(|(_, spans)| spans.iter_mut()).for_each(|s| {
                s.start = start(s.start);
                s.end = end(s.end);
            });
        }
        self.tidied()
    }

    /// The bytes the register called `name` bound, or `None` where the
    /// pattern has no such register.
    ///
    /// A register the pattern has but this match did not bind returns an
    /// empty slice, which is the same answer as binding nothing and is not
    /// the same as the pattern never naming it. [`Self::capture_named`]
    /// answers `None` for a register that took no part in the match and an
    /// empty span for one that matched nothing.
    #[must_use]
    pub fn group<'h>(&self, name: &str, input: &'h [u8]) -> Option<&'h [u8]> {
        self.group_span(name).map(|s| &input[s.range()])
    }

    /// The span the register called `name` bound: an empty span where it took
    /// no part, which [`Self::capture_named`] answers with `None`.
    #[must_use]
    pub fn group_span(&self, name: &str) -> Option<WideSpan> {
        let i = self.names().iter().position(|n| n == name)?;
        self.register(i)
    }

    /// The bytes of the `i`th register, in the order this match carries them,
    /// empty where it took no part, which [`Self::capture`] answers with
    /// `None`.
    ///
    /// Positional access exists because a caller that knows the pattern knows
    /// the positions; a caller that does not should ask by name, which is the
    /// handle the pattern actually gave the register.
    #[must_use]
    pub fn group_at<'h>(&self, i: usize, input: &'h [u8]) -> Option<&'h [u8]> {
        self.register(i).map(|s| &input[s.range()])
    }

    /// The whole match's own span.
    #[must_use]
    #[inline]
    pub fn span(&self) -> WideSpan {
        WideSpan { start: self.start, end: self.end }
    }

    /// The whole match and every register it bound, as a fixed-size array.
    ///
    /// The counterpart of the regex crate's `Captures::extract`, which exists
    /// to destructure a match in one binding rather than unwrapping a group at
    /// a time. Registers arrive in the order of [`Self::captures`],
    /// sorted by name: every TREX binding is named and there are no numbered
    /// groups, so there is no group number to order them by.
    ///
    /// [`crate::static_captures_len`] is what says `N` is right for a pattern
    /// before any input is seen. A register that took no part reads empty
    /// here; [`Self::capture`] tells it from one that matched nothing.
    ///
    /// # Panics
    ///
    /// When `N` is not the number of registers this match bound. That is the
    /// same contract regex's has, and the reason both are checked rather than
    /// truncated: a silently short array would bind the wrong register to the
    /// wrong name.
    #[must_use]
    pub fn extract<'h, const N: usize>(&self, input: &'h [u8]) -> (&'h [u8], [&'h [u8]; N]) {
        assert_eq!(
            self.captures.len(),
            N,
            "extract::<{N}> on a match that bound {} registers",
            self.captures.len()
        );
        let mut out = [&input[0..0]; N];
        for (slot, span) in out.iter_mut().zip(self.captures()) {
            *slot = &input[span.range()];
        }
        (&input[self.start..self.end], out)
    }
}

/// A match's byte span alone, for the paths that carry no captures: eight
/// bytes where a [`Match`] is fifty-six, twenty-four of them the registers a
/// plain scan never fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    /// Inclusive start byte offset of the match in the input.
    pub start: u32,
    /// Exclusive end byte offset of the match in the input.
    pub end: u32,
}

impl Span {
    /// The start offset as an index.
    #[must_use]
    pub fn start(&self) -> usize {
        self.start as usize
    }

    /// The end offset as an index.
    #[must_use]
    pub fn end(&self) -> usize {
        self.end as usize
    }

    /// How many bytes the span covers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.end().saturating_sub(self.start())
    }

    /// Whether the span covers no bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.end() <= self.start()
    }

    /// The matched bytes' range in the input.
    #[must_use]
    pub fn range(&self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

/// A span whose offsets are as wide as an input can be: what a match's
/// registers read as, so a capture past [`u32::MAX`] bytes into its input keeps
/// its offsets. [`Span`] is the eight-byte form the scans report for inputs
/// under that.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WideSpan {
    /// Inclusive start byte offset in the input.
    pub start: usize,
    /// Exclusive end byte offset in the input.
    pub end: usize,
}

impl WideSpan {
    /// The start offset.
    #[must_use]
    pub fn start(&self) -> usize {
        self.start
    }

    /// The end offset.
    #[must_use]
    pub fn end(&self) -> usize {
        self.end
    }

    /// How many bytes the span covers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Whether the span covers no bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }

    /// The covered bytes' range in the input.
    #[must_use]
    pub fn range(&self) -> std::ops::Range<usize> {
        self.start..self.end
    }
}

impl From<Span> for WideSpan {
    fn from(s: Span) -> Self {
        WideSpan { start: s.start(), end: s.end() }
    }
}

/// Refuses an input `len` bytes long where a [`Span`] cannot address all of
/// it, naming `call`, the function asked, and the call that gives offsets at
/// any length.
///
/// # Panics
///
/// Where `len` is past [`u32::MAX`].
pub(crate) fn within_span_reach(len: usize, call: &str) {
    assert!(
        len <= u32::MAX as usize,
        "trex::{call}: the input is {len} bytes, past the 4 GiB a Span can address; captures_iter gives usize offsets at any length"
    );
}

impl From<Span> for Match {
    /// The span with no captures.
    #[inline]
    fn from(s: Span) -> Self {
        Match::plain(s.start as usize, s.end as usize)
    }
}

/// Whether `pattern` matches anywhere in `input`.
///
/// Equal to `!scan(pattern, input).is_empty()`, and cheaper where the answer
/// can be reached before every match is found. The absent-literal refusal
/// answers without lexing at all; the window route stops at the first window
/// containing a match and never lexes the rest. Everywhere else the scan runs
/// as it would have, since its routes read the input once and produce their
/// matches together.
#[must_use]
pub fn is_match(pattern: &Pattern, input: &[u8]) -> bool {
    if let Some(first) = raw_first(pattern, input, 0) {
        crate::trace::rung("is_match", "a raw search", input.len());
        return first.is_some();
    }
    // Past the 4 GiB a span can address, a token pattern is read as a stream,
    // which stops at its first match.
    if input.len() > u32::MAX as usize {
        return crate::cursor::captures_iter(pattern, input).next().is_some();
    }
    if let Some(shapes) = crate::library::shapes_for(pattern) {
        return !scan_with_shapes(pattern, input, &shapes).is_empty();
    }
    if let Some(found) = routed_is_match_early(pattern, input) {
        return found;
    }
    // The same routes over the pattern with its bindings off, for the reason
    // [`routed_spans`] takes them that way: the routes are written against the
    // shapes the language spells without bindings, and a binding constrains
    // nothing, so `\W:name "="` reaches the route `\W "="` takes only once its
    // binding is off. Whether a match exists is the same question of both.
    if let Some(bare) = pattern.without_bindings()
        && let Some(found) = routed_is_match_early(&bare, input)
    {
        crate::trace::rung("is_match", "a route, with the bindings off", input.len());
        return found;
    }
    if let Some(found) = crate::prefilter::any_required_window(pattern, input) {
        crate::trace::rung("is_match", "the windows a literal opens", input.len());
        return found;
    }
    // Nothing above answered, so there is no literal to search for and the
    // only way to know whether a match exists is to lex until one does. A
    // prefix settles it where the pattern matches early, which is the common
    // case; where it does not, the full scan runs and the prefix has cost a
    // sixty-fourth of a megabyte.
    if crate::prefilter::any_in_prefix(pattern, input) == Some(true) {
        crate::trace::rung("is_match", "a prefix that found one", input.len());
        return true;
    }
    // The held walk, which stops at the first match rather than resuming past
    // it. Nothing above answered and the prefix found nothing, so a match here
    // is late or absent - and both are what the windowed walk is for, since it
    // puts the anchors it has not reached across the cores.
    if let Some(found) = crate::nfa::SerialWalk::any_match(pattern, input) {
        crate::trace::rung("is_match", "the held walk, windowed from the first ask", input.len());
        return found;
    }
    crate::trace::rung("is_match", "every match of the whole scan", input.len());
    !scan(pattern, input).is_empty()
}

/// Whether `pattern` matches anywhere in `input`, from a route that reads to
/// the first match and stops, or `None` where every such route declined.
///
/// The half of [`is_match`]'s ladder whose answer is a byte route's, kept as
/// its own function so the bindings-off form asks it and not the rungs below,
/// which lex. The counterpart of [`routed_first_early`], rung for rung.
fn routed_is_match_early(pattern: &Pattern, input: &[u8]) -> Option<bool> {
    if crate::prefilter::requires_absent(pattern, input) {
        crate::trace::rung("is_match", "an absent literal, no lex", input.len());
        return Some(false);
    }
    // One literal word token, answered from the first occurrence the bytes
    // confirm rather than from all of them. The full scan has to walk every
    // occurrence to report them; this reads to the first and stops.
    if let Some(lits) = crate::prefilter::byte_routable_literals(pattern)
        && let Some(found) = crate::prefilter::byte_route_any_word_literal(&lits, input)
    {
        crate::trace::rung("is_match", "a word literal route, no lex", input.len());
        return Some(found);
    }
    // The same literal behind `^`, read to the first occurrence that leads its
    // line. Without this rung the pattern falls to a lexed prefix, which is a
    // lex to answer what the bytes answer on every other ladder.
    if let Some(lit) = crate::prefilter::byte_routable_line_anchored_literal(pattern)
        && let Some(first) = crate::prefilter::byte_route_first_line_anchored_literal(lit, input, 0)
    {
        crate::trace::rung("is_match", "a line-anchored literal route, no lex", input.len());
        return Some(first.is_some());
    }
    // A word token then one byte of plain punctuation, answered the same way
    // from the first occurrence of that byte that is a match.
    if let Some(punct) = crate::prefilter::byte_routable_word_then_punct(pattern)
        && let Some(found) = crate::prefilter::byte_route_any_word_then_punct(punct, input)
    {
        crate::trace::rung("is_match", "a word-then-punct route, no lex", input.len());
        return Some(found);
    }
    // A byte pattern, answered from the first occurrence of its literal
    // prefix that opens a token the pattern matches whole.
    if let Some((bp, prefix)) = crate::prefilter::byte_routable_byte_pattern(pattern)
        && let Some(found) = crate::prefilter::byte_route_any_byte_pattern(bp, &prefix, input)
    {
        crate::trace::rung("is_match", "a byte-pattern route, no lex", input.len());
        return Some(found);
    }
    // A bare kind atom, answered from the first run the bytes settle as that
    // token. The route reports the leftmost match or that there is none, which
    // is this question with the span thrown away.
    if let Some(first) = crate::prefilter::byte_route_kind_from(pattern, input, 0) {
        crate::trace::rung("is_match", "a kind route, no lex", input.len());
        return Some(first.is_some());
    }
    // The windows, stopping at the first occurrence of the opening literal that
    // matches, which reads the input only as far as its answer. Above the two
    // rungs below because both read more of it than that: the required-window
    // route scans for every window a literal opens, and a prefix lexes a
    // sixty-fourth of a megabyte to settle a match that may be twenty bytes in.
    // The trace put is_match at 0.291 ms here where find, which reaches this
    // rung sooner, read 0.00172 for the same question.
    if let Some(found) = crate::prefilter::first_by_literal_windows(pattern, input) {
        crate::trace::rung("is_match", "windows to the first match", input.len());
        return Some(found.is_some());
    }
    None
}

/// A whole default lex of a scan's input, as the route that answered read
/// it: the significant tokens in the lexer's parts, or every token in one
/// vector. Both are the lexer's own buffers, moved out of the thread's held
/// workspace: a reader that keeps the lex takes them with no copy made, and
/// one that only reads leaves them to go back to the thread.
pub(crate) enum Lexed<'a> {
    Parts(&'a mut crate::parallel_lex::OwnedParts),
    Tokens(&'a mut crate::parallel_lex::OwnedTokens),
}

/// What a scan hands the whole default lex it read its input through,
/// together with the matches it found there, before what the reader leaves of
/// the lex goes back to the thread's held buffers. A route that lexed no whole
/// input never calls it, and the one that answered calls it once.
pub(crate) type LexReader<'r, 'f> = Option<&'r mut (dyn FnMut(&[Span], Lexed<'_>) + 'f)>;

/// When the chunk route of a scan through an input is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChunkTurn {
    /// Ahead of the search of the whole input for what the pattern requires,
    /// priced against that search, with readings kept already.
    AheadOfTheSearch,
    /// After the routes that lex nothing, priced against the routes that lex or
    /// walk the whole input, with whether the windows around a literal would run.
    AfterTheSearch { windows: bool },
}

/// The chunk route ([`crate::lattice::chunks`]) a scan through an input may
/// take, asked with the pattern and at which turn; `None` for a scan of bytes
/// alone, which has no readings to ask.
pub(crate) type ChunkRoute<'r> = Option<&'r dyn Fn(&Pattern, ChunkTurn) -> Option<Vec<Span>>>;

/// What the way after the word-literal route costs a scan through an input, in
/// picoseconds, asked once the route takes the pattern on an input large enough
/// for a stretch; `None` for a scan of bytes alone, whose route runs as on a
/// first scan.
pub(crate) type WordBar<'b> = Option<&'b dyn Fn() -> Option<u64>>;

/// Tokenize `input` and scan it for `pattern`, returning the
/// leftmost, non-overlapping matches.
///
/// A scan that lexes the whole input keeps the lex for a later scan over the
/// same buffer, which reads it where the buffer still holds the same bytes
/// ([`crate::lattice::plain`]).
///
/// # Panics
///
/// On an input longer than 4 GiB, past what a [`Span`] can address;
/// [`crate::captures_iter`] gives usize offsets at any length.
#[must_use]
pub fn scan(pattern: &Pattern, input: &[u8]) -> Vec<Span> {
    within_span_reach(input.len(), "scan");
    crate::lattice::plain::scan(pattern, input)
}

/// The spans of `pattern` where it is a raw search, from byte `from` on, as
/// `byte_search` finds them; `None` for a token pattern. A pattern that is one
/// `(?bytes:...)` leaf, every reading of which takes a byte, is the raw search
/// of its pattern, and is answered here before any lex.
pub(crate) fn raw_spans(pattern: &Pattern, input: &[u8], from: usize) -> Option<Vec<Span>> {
    match pattern {
        Pattern::Raw(r) => Some(r.regex().matches_from(input, from, None).map(|m| crate::byte_search::span(m.start, m.end)).collect()),
        Pattern::ByteSpan(leaf) if leaf.any_byte() && !leaf.can_be_empty() => Some(leaf.matches_from(input, from)),
        _token_pattern => None,
    }
}

/// The first match of `pattern` at or after byte `at` where it is a raw
/// search, a lone `(?bytes:...)` leaf among them as [`raw_spans`] reads one;
/// `None` for a token pattern.
pub(crate) fn raw_first(pattern: &Pattern, input: &[u8], at: usize) -> Option<Option<Span>> {
    match pattern {
        Pattern::Raw(r) => Some(r.regex().find_at(input, at).map(|m| crate::byte_search::span(m.start, m.end))),
        Pattern::ByteSpan(leaf) if leaf.any_byte() && !leaf.can_be_empty() => Some(leaf.first_from(input, at)),
        _token_pattern => None,
    }
}

/// The bytes at an input's start a raw search of one word reads by the raw
/// search first, before it chooses how to read the rest: 256 KiB. Of the
/// prefixes timed over 24 searches of five 16 MB files, 64 KiB, 256 KiB and
/// 1 MiB, with [`COLUMN_MATCHES_A_MIB`]: at 64 KiB prose's `\bdie\b`, denser
/// there than over its file, read past the cut and took the column at 4.5
/// times the raw search's time, and at 1 MiB the arms' read of the whole
/// prefix cost the one dense search 16 ms, against 3.6 ms at 256 KiB.
pub(crate) const WORD_PREFIX: usize = 256 << 10;

/// The matches a MiB of [`WORD_PREFIX`] at or past which a raw search of one
/// word reads the whole input by the split's column: 16,384. The raw search
/// spends 0.6 to 0.7 us a match, so a word that dense costs it more than the
/// column. Of the cuts timed, 64 to 16,384 a MiB, only this one left none of
/// the 24 searches slower than the raw search alone: it takes the column for a
/// log's `\bTRACE\b`, 23,664 matches a MiB, at 0.40 to 0.45 of the time, and
/// leaves prose's `\bdie\b`, 13,892, to the raw search.
pub(crate) const COLUMN_MATCHES_A_MIB: usize = 16_384;

/// [`COLUMN_MATCHES_A_MIB`] over [`WORD_PREFIX`]: 4,096 matches. The product
/// is 2^32, which does not fit a 32-bit `usize`, so it is worked in 64 bits.
pub(crate) const COLUMN_MATCHES: usize = (COLUMN_MATCHES_A_MIB as u64 * WORD_PREFIX as u64 / (1 << 20)) as usize;

/// What the raw search over an input's first [`WORD_PREFIX`] bytes says about
/// how a raw search of one word reads the input.
pub(crate) enum FirstRead {
    /// [`COLUMN_MATCHES`] or more matches start there: the split's column
    /// reads the whole input.
    ByColumn,
    /// Fewer start there: every span, the raw search gone on from the prefix
    /// with the prefix's matches kept, as [`raw_spans`] gives them.
    Spans(Vec<Span>),
}

/// The [`FirstRead`] of `pattern` over `input` where it is a raw search of one
/// word the split reads and does not read by the column first, over an input
/// longer than [`WORD_PREFIX`]. The raw search's own iteration counts the
/// matches starting in the prefix and stops at the [`COLUMN_MATCHES`]th;
/// short of it, the iteration goes on past the prefix with every match kept,
/// so a search the column does not take costs what the raw search alone does.
/// `None` for any other search, and for an input no longer than the prefix,
/// which the raw search reads whole.
pub(crate) fn first_read(pattern: &Pattern, input: &[u8]) -> Option<FirstRead> {
    let Pattern::Raw(r) = pattern else { return None };
    let split = r.split()?;
    if !split.one_word() || split.column_first() || input.len() <= WORD_PREFIX {
        return None;
    }
    let mut matches = r.regex().find_iter(input);
    let mut spans = Vec::new();
    // The iteration goes on only from a match past the prefix: one that has
    // ended searches again from the offset it ended at when asked for a next
    // match.
    while let Some(m) = matches.next() {
        spans.push(crate::byte_search::span(m.start, m.end));
        if m.start >= WORD_PREFIX {
            spans.extend(matches.map(|m| crate::byte_search::span(m.start, m.end)));
            break;
        }
        if spans.len() == COLUMN_MATCHES {
            return Some(FirstRead::ByColumn);
        }
    }
    Some(FirstRead::Spans(spans))
}

/// The match of the raw search `r` at each of `spans`, found again from
/// where each starts.
///
/// # Panics
///
/// When a span is not a match of `r` over `input`.
fn raw_captures(r: &crate::byte_search::RawSearch, input: &[u8], spans: &[Span]) -> Vec<Match> {
    spans
        .iter()
        .map(|s| match r.regex().find_at(input, s.start()) {
            Some(m) if m.start == s.start() && m.end == s.end() => r.to_match(&m),
            _ => panic!("{s:?} is not a match of the raw search {:?}", r.source()),
        })
        .collect()
}

/// [`scan`], handing `read` the whole default lex of `input` where the route
/// that answered read one: the kind route's and the single-pass engine's
/// parts, or the set engine's tokens.
pub(crate) fn scan_reading_lex(pattern: &Pattern, input: &[u8], mut read: LexReader<'_, '_>) -> Vec<Span> {
    // A raw search reads the input's bytes and lexes nothing, but for a word
    // its first read finds dense, which the split's column made for the call
    // reads.
    match first_read(pattern, input) {
        Some(FirstRead::Spans(spans)) => {
            crate::trace::rung("scan", "a raw search", input.len());
            return spans;
        }
        Some(FirstRead::ByColumn) => {
            let made = crate::lattice::Input::new(input);
            if let Some(spans) = raw_split_spans(pattern, &made.read(), true) {
                crate::trace::rung("scan", "the split's column made for the call, a raw search of a word dense in its first read", input.len());
                return spans;
            }
        }
        None => {}
    }
    if let Some(spans) = raw_spans(pattern, input, 0) {
        crate::trace::rung("scan", "a raw search", input.len());
        return spans;
    }
    // A library kind exists only in a lex told to produce it, so a pattern
    // naming one takes the shaped lex before any route reads the bytes.
    if let Some(shapes) = crate::library::shapes_for(pattern) {
        return scan_with_shapes(pattern, input, &shapes);
    }
    if let Some(spans) = routed_spans_reading(pattern, input, None, None, read.as_deref_mut(), None, None) {
        // Named for what this rung knows, which is that the engine did not run.
        // Which route answered is the inner rung's to report, and only some of
        // them skip the lex: the window route lexes the lines around every
        // occurrence of the opening literal and reaches here too.
        crate::trace::rung("scan", "a route, not the engine", input.len());
        return spans;
    }
    // The single-pass engine handles the regular core plus binding,
    // register-equality, and the content guard in linear time, over the
    // significant stream in the lexer's parts. It returns `None` for
    // patterns with a balanced group or field node, whose variable-length
    // advance the set-reachability engine below handles instead.
    //
    // The two are named separately in the trace because they are different
    // engines with different costs, and a reader attributing a pattern to "the
    // engine" cannot tell which one answered it. Measured over one corpus: a
    // balanced group takes the set engine at 44.6203 ms and a star the
    // single-pass one at 37.3523, so a mechanism for either would be sized
    // wrongly by a rung that named only "an engine".
    if let Some(matches) = crate::nfa::scan_nfa_reading(pattern, input, read.as_deref_mut()) {
        crate::trace::rung("scan", "the single-pass engine over a whole lex", input.len());
        return matches;
    }
    crate::trace::rung("scan", "the set engine over a whole lex", input.len());
    scan_set_reachability_reading(pattern, input, read)
}

/// The matches of `pattern` in `input`, which is bytes or a
/// [`crate::lattice::Input`]: the same matches [`scan`] finds in the bytes.
///
/// Through an `Input`, the scan reads what its lattice keeps. Where the
/// lattice keeps the input's lex, nothing lexes the whole input again: the kind
/// route and the engines read the kept lex. A route around a literal still
/// lexes the windows around it. A scan that lexes the whole input keeps the
/// lex, if it fits the memory limit.
///
/// # Panics
///
/// On an input longer than 4 GiB, past what a [`Span`] can address;
/// [`crate::captures_iter`] gives usize offsets at any length.
#[must_use]
pub fn scan_in(pattern: &Pattern, input: &(impl crate::lattice::AsInput + ?Sized)) -> Vec<Span> {
    use crate::lattice::input::sealed::{Given, Token};
    match crate::lattice::AsInput::given(input, Token(())) {
        Given::Bytes(bytes) => {
            within_span_reach(bytes.len(), "scan_in");
            scan(pattern, bytes)
        }
        Given::Input(input) => {
            within_span_reach(input.bytes().len(), "scan_in");
            scan_read(pattern, &input.read(), true)
        }
    }
}

/// Whether the automatic backend reads `pattern` separately from the routes on
/// the cores: not for a raw search, which the device never takes, so the
/// backend would run it as the raw search on the cores, as the fixed order
/// does, or [`ScanRoute::Raw`](crate::route_table::ScanRoute::Raw) where the
/// fixed order reads the search by the split's column first. The one function
/// that decides it, for [`scan_by_route`].
#[doc(hidden)]
#[must_use]
pub fn backend_reads_separately(pattern: &Pattern) -> bool {
    !matches!(pattern, Pattern::Raw(_))
}

/// The matches of `pattern` in `input` by `route`, whatever the gates' prices say,
/// so each route can be timed and checked on its own. `None` where the route
/// does not take the pattern.
#[doc(hidden)]
#[must_use]
pub fn scan_by_route(route: crate::route_table::ScanRoute, pattern: &Pattern, input: &crate::lattice::Input<'_>) -> Option<Vec<Span>> {
    use crate::lattice::chunks::TokensFrom;
    use crate::route_table::{ScanHeld, ScanRoute};
    let read = input.read();
    match route {
        ScanRoute::Lattice => Some(scan_read(pattern, &read, true)),
        ScanRoute::Windows => crate::prefilter::scan_by_literal_windows(pattern, read.bytes()),
        ScanRoute::Chunks => {
            let from = if crate::lattice::chunks::scan_held(pattern, &read) == Some(ScanHeld::Lex) { TokensFrom::Kept } else { TokensFrom::Lexed };
            drop(read);
            crate::lattice::chunks::scan_chunks(pattern, input, from, 1000)
        }
        // The device never takes a raw search, so the backend is not a route for one.
        ScanRoute::Backend if !backend_reads_separately(pattern) => None,
        ScanRoute::Backend => Some(crate::gpu::scan_engine(pattern, read.bytes(), &crate::gpu::Engine::PLAIN).0),
        ScanRoute::EveryRun => raw_spans_by(pattern, read.bytes(), crate::byte_search::Jump::EveryRun),
        ScanRoute::Waiting => raw_spans_by(pattern, read.bytes(), crate::byte_search::Jump::Waiting),
        ScanRoute::Opening => raw_spans_by(pattern, read.bytes(), crate::byte_search::Jump::Opening),
        ScanRoute::Column => raw_split_spans(pattern, &read, true),
        ScanRoute::Walk => raw_split_spans(pattern, &read, false),
        ScanRoute::Raw => raw_spans_alone(pattern, read.bytes()),
    }
}

/// The spans of `pattern` in `input` by the raw search alone where it is a raw
/// search the fixed order reads by the split's column first, a whole word under
/// `(?i)` or one of several whole words of ASCII: the spans [`raw_spans`] gives.
/// `None` for a token pattern, and for a raw search the fixed order reads by the
/// raw search already, so no two routes are the same work.
fn raw_spans_alone(pattern: &Pattern, input: &[u8]) -> Option<Vec<Span>> {
    let Pattern::Raw(r) = pattern else { return None };
    if !r.split().is_some_and(|split| split.column_first()) {
        return None;
    }
    raw_spans(pattern, input, 0)
}

/// The spans of `pattern` in what `read` reads where it is a raw search the
/// split reads, the spans [`raw_spans`] gives: by the column kept beside the
/// input's tokens where `by_column` is true, else by a walk of every token, the
/// tokens and the column made where they are not kept yet and kept where they
/// fit the memory limit. `None` for a token pattern and a raw search the split
/// does not read, and by the column for a run of words, which the column names
/// no units for.
fn raw_split_spans(pattern: &Pattern, read: &crate::lattice::Read<'_, '_>, by_column: bool) -> Option<Vec<Span>> {
    let Pattern::Raw(r) = pattern else { return None };
    let split = r.split()?;
    if !by_column {
        return Some(split.spans(read.bytes(), read.tokens()));
    }
    if !split.one_word() {
        return None;
    }
    split.spans_by_column(read.bytes(), read.tokens(), read.column())
}

/// The spans of `pattern` by the split's column where it is a raw search the
/// fixed order reads that way, a whole word under `(?i)` or one of several
/// whole words of ASCII ([`crate::split::Split::column_first`]), whatever the
/// input keeps: the tokens and the column are read where kept, else made for
/// the read and kept where they fit the memory limit, and the spans are those
/// [`raw_spans`] gives. Over 1 KiB to 16 MiB of prose, code, wiki text, logs
/// and data, with nothing kept, readings kept or the lex kept, and what was
/// not kept made inside its time, it took a median of 0.08 to 0.50 of the raw
/// search's time over five rounds. `None` otherwise, which leaves the search
/// to the raw search.
fn raw_spans_by_column_first(pattern: &Pattern, read: &crate::lattice::Read<'_, '_>) -> Option<Vec<Span>> {
    let Pattern::Raw(r) = pattern else { return None };
    let split = r.split()?;
    if !split.column_first() {
        return None;
    }
    split.spans_by_column(read.bytes(), read.tokens(), read.column())
}

/// The spans of `pattern` in `input` where it is a raw search, the search
/// jumping by the runs `jump` names: the spans [`raw_spans`] gives. `None`
/// for a token pattern, and where that form reads as the fixed rule's does
/// for the search, so no two routes are the same work.
fn raw_spans_by(pattern: &Pattern, input: &[u8], jump: crate::byte_search::Jump) -> Option<Vec<Span>> {
    let Pattern::Raw(r) = pattern else { return None };
    let regex = r.regex();
    regex.reads_apart(jump).then(|| regex.matches_by(input, jump).iter().map(|m| crate::byte_search::span(m.start, m.end)).collect())
}

/// [`scan_in`] over an input without the chunk route and without its readings'
/// proof of no match, for a measurement that times the scan as it ran before
/// either.
#[doc(hidden)]
#[must_use]
pub fn scan_in_without_chunks(pattern: &Pattern, input: &crate::lattice::Input<'_>) -> Vec<Span> {
    within_span_reach(input.bytes().len(), "scan_in_without_chunks");
    scan_read(pattern, &input.read(), false)
}

/// [`scan`] over an input read through its lattice. It takes the routes a scan
/// of the bytes takes, in the same order, with more where `chunked` is set. A
/// raw search of a whole word under `(?i)`, or of one of several whole words
/// of ASCII, goes by the split's column.
/// First, where the lattice keeps readings that show something every match needs
/// is in no chunk, the scan matches nothing and reads no more. Second, where
/// readings are kept, the chunk route reads only the regions around the chunks
/// they keep, where its prices say that costs less than searching the whole input
/// for what the pattern requires. Third, after the routes that lex nothing, the
/// chunk route is asked again, priced against the routes after it. Where the
/// lattice keeps the input's lex, nothing lexes the whole input again. The kind
/// route and the single-pass engine read the kept significant parts. The set engine
/// reads the kept tokens. A scan that does lex the whole input keeps what it lexed,
/// if it fits the memory limit, for the next operation on the input.
pub(crate) fn scan_read(pattern: &Pattern, read: &crate::lattice::Read<'_, '_>, chunked: bool) -> Vec<Span> {
    let input = read.bytes();
    if let Some(spans) = raw_spans_by_column_first(pattern, read) {
        crate::trace::rung("scan", "the split's column, a raw search of a word under (?i) or one of several words", input.len());
        return spans;
    }
    // A raw search of one word reads its first bytes by the raw search, then
    // the rest by it or, where the word is dense there, the whole input by the
    // split's column, whatever the input keeps.
    match first_read(pattern, input) {
        Some(FirstRead::Spans(spans)) => {
            crate::trace::rung("scan", "a raw search", input.len());
            return spans;
        }
        Some(FirstRead::ByColumn) => {
            if let Some(spans) = raw_split_spans(pattern, read, true) {
                crate::trace::rung("scan", "the split's column, a raw search of a word dense in its first read", input.len());
                return spans;
            }
        }
        None => {}
    }
    if let Some(spans) = raw_spans(pattern, input, 0) {
        crate::trace::rung("scan", "a raw search", input.len());
        return spans;
    }
    if let Some(shapes) = crate::library::shapes_for(pattern) {
        return scan_with_shapes(pattern, input, &shapes);
    }
    if chunked && crate::lattice::chunks::kept_readings_rule_out(pattern, read) {
        crate::trace::rung("scan", "the kept readings hold nothing every match needs", input.len());
        return Vec::new();
    }
    let by_chunks = |pattern: &Pattern, turn: ChunkTurn| match turn {
        ChunkTurn::AheadOfTheSearch => crate::lattice::chunks::scan_ahead_of_the_search(pattern, read),
        ChunkTurn::AfterTheSearch { windows } => crate::lattice::chunks::scan_priced(pattern, read, windows),
    };
    let chunks: ChunkRoute<'_> = if chunked { Some(&by_chunks) } else { None };
    let mut keep = |_spans: &[Span], lexed: Lexed<'_>| {
        let kept = match lexed {
            Lexed::Parts(parts) => read.keep_lexer_parts(parts),
            Lexed::Tokens(tokens) => read.keep_lexer_tokens(tokens),
        };
        if !kept {
            crate::trace::event(format_args!("the lex of {} bytes was not kept: one is kept already, or it does not fit the memory limit", input.len()));
        }
    };
    let bar_of = || word_literal_bar(read);
    if let Some(spans) = routed_spans_reading(pattern, input, read.kept_parts(), Some(read), Some(&mut keep), chunks, Some(&bar_of)) {
        crate::trace::rung("scan", "a route, not the engine", input.len());
        return spans;
    }
    if let Some(parts) = read.kept_parts()
        && let Some(spans) = crate::nfa::scan_nfa_parts(pattern, input, parts)
    {
        crate::trace::rung("scan", "the single-pass engine over the kept lex", input.len());
        return spans;
    }
    if let Some(tokens) = read.kept_tokens() {
        if let Some(spans) = crate::nfa::scan_nfa_over(pattern, input, tokens) {
            crate::trace::rung("scan", "the single-pass engine over the kept tokens", input.len());
            return spans;
        }
        let analyses = Analyses::build(pattern, input, tokens);
        crate::trace::rung("scan", "the set engine over the kept tokens", input.len());
        return scan_tokens(pattern, input, tokens, &analyses);
    }
    if let Some(matches) = crate::nfa::scan_nfa_reading(pattern, input, Some(&mut keep)) {
        crate::trace::rung("scan", "the single-pass engine over a whole lex", input.len());
        return matches;
    }
    crate::trace::rung("scan", "the set engine over a whole lex", input.len());
    scan_set_reachability_reading(pattern, input, Some(&mut keep))
}

/// The matches of `pattern` from a route that answers without the engine, or
/// `None` where every route declined and the engine must run.
///
/// This is the front of [`scan`] kept as its own function because a cursor
/// takes the same routes and must reach the same verdict: a route that
/// answers here answers for both, and only what falls through is walked one
/// match at a time. A second copy of the ladder would be a second set of
/// answers to the same question.
pub(crate) fn routed_spans(pattern: &Pattern, input: &[u8]) -> Option<Vec<Span>> {
    routed_spans_reading(pattern, input, None, None, None, None, None)
}

/// What the window routes' search for a literal costs a byte of input, in
/// picoseconds. The search reads every byte before any window is lexed, and it
/// is most of what those routes cost. Measured on one host over 80 scans of 1
/// to 16 MB of prose, code, logs, data and wiki text: 0.476 ms a megabyte, plus
/// 0.094 ms a thousand occurrences of the literal.
const WINDOW_SEARCH_PS_PER_BYTE: u64 = 476;

/// What the single-pass engine costs per significant token of a kept lex, in
/// picoseconds. Measured over the same scans: 0.938 ms a million tokens.
const KEPT_WALK_PS_PER_TOKEN: u64 = 938;

/// What the word-literal route costs, in picoseconds: a byte of its input, an
/// occurrence its search finds, one its probe reads, one a lex of its run reads,
/// a byte its reader's quote scan searches and a string that scan reads, as
/// [`crate::prefilter::WordRouteCounts`] counts them.
struct WordRoutePrices {
    byte: u64,
    found: u64,
    probed: u64,
    lexed: u64,
    quoted: u64,
    strings: u64,
}

/// The word-literal route's prices in one pass, fitted by least squares with no
/// constant and no price below zero over the 480 rows of
/// `examples/what_the_word_route_costs.rs`: 20 files of prose, code, logs, data
/// and wiki text at about 50 KB, 1, 4 and 16 MB, 24 literals from dense words to
/// an absent one, the judged build on one host. The fit is within 0.76 to 1.98
/// of the measured time on 80 of the rows in 100, and within 0.22 to 2.40 on
/// all. A lex of an occurrence's run takes no price of its own: its cost in one
/// pass is in the others.
const WORD_ROUTE_PRICES: WordRoutePrices =
    WordRoutePrices { byte: 21, found: 13_905, probed: 53_128, lexed: 0, quoted: 134, strings: 65_526 };

/// How many times faster than in one pass the route reads its rest cut across
/// the cores, where no piece of the cut is wider than that share of the rest:
/// prose, logs and wiki text, cut into 89 to 96 pieces, read about 12 times
/// faster across the 12 cores of the host the prices were fitted on. A piece
/// wider than that share is read on one core, so the rest takes as long as that
/// piece.
const WORD_ROUTE_ACROSS: u128 = 12;

/// The route stops only where its rest is priced at more than this many times
/// what the way after it costs: the fitted prices run up to about twice the
/// measured time on one row in ten, and a route stopped where it would have
/// been faster leaves the scan slower than the route alone.
const WORD_ROUTE_MARGIN: u64 = 2;

/// What the word-literal route costs over the rest of its input past `stretch`,
/// in picoseconds: the rest's bytes at the route's price a byte, and what the
/// stretch's counts cost scaled by the rest's bytes over the stretch's; across
/// the cores, that over [`WORD_ROUTE_ACROSS`], or that times the widest piece's
/// share of the rest where that share is the larger, since one core reads that
/// piece.
fn word_route_rest_ps(stretch: crate::prefilter::Stretch) -> u64 {
    let prices = &WORD_ROUTE_PRICES;
    let counts = stretch.counts;
    let in_the_stretch = u128::from(counts.found) * u128::from(prices.found)
        + u128::from(counts.probed) * u128::from(prices.probed)
        + u128::from(counts.lexed) * u128::from(prices.lexed)
        + u128::from(counts.quoted) * u128::from(prices.quoted)
        + u128::from(counts.strings) * u128::from(prices.strings);
    let left = stretch.left as u128;
    let serial = left * u128::from(prices.byte) + in_the_stretch * left / stretch.read.max(1) as u128;
    let rest = if stretch.across {
        let widest = stretch.widest as u128;
        (serial / WORD_ROUTE_ACROSS).max(serial * widest / left.max(1))
    } else {
        serial
    };
    rest.min(u128::from(u64::MAX)) as u64
}

/// Whether the routes that lex the windows around a literal may run before
/// `kept`, the kept lex of `input`, is read: only where their search of the
/// bytes alone costs less than walking the kept lex. The corpora on which the
/// costs were measured have 0.13 to 0.29 tokens per byte, and the walk wins on
/// all of them. A lex denser than about half a token per byte leaves the
/// windows their turn.
fn windows_beat_the_kept_walk(input_len: usize, kept: &[crate::lexer::Significant]) -> bool {
    let tokens: usize = kept.iter().map(|part| part.kinds.len()).sum();
    (input_len as u64).saturating_mul(WINDOW_SEARCH_PS_PER_BYTE) < (tokens as u64).saturating_mul(KEPT_WALK_PS_PER_TOKEN)
}

/// What the chunk route ([`crate::lattice::chunks`]) costs, and what the route a
/// scan takes in its place costs, in picoseconds, for one state of the lattice
/// and one kind of walk. The chunk route costs `route_byte` per byte of the
/// input and `route_chunk` per chunk its readings keep. The other route costs
/// `other` per significant token of the kept lex where the lex is kept, and
/// per byte of the input where it is not.
struct ChunkPrices {
    route_byte: u64,
    route_chunk: u64,
    other: u64,
}

/// The chunk route's prices, by [`crate::lattice::chunks::Held`] and then
/// [`crate::lattice::chunks::Walk`], each fitted by least squares with no
/// constant over the rows of `examples/what_the_chunk_route_saves.rs` that the
/// walk answers today: 15 files of prose, code, logs, data and wiki text at 1, 4
/// and 16 MB, 14 patterns, the release build on one host. With the lex kept, the
/// route reads its regions out of the kept lex. With only readings kept, it lexes
/// them, and the other route lexes the whole input. On a first scan the route
/// also makes the byte values and the restart points, and the other route lexes
/// the whole input and keeps the lex. Timed with the gate in place over the
/// same 210 rows, the scans took 185 ms in all against 1,153 without the chunk
/// route with the lex kept, 441 against 1,893 with only readings kept, and 1,947
/// against 2,134 on a first scan.
const CHUNK_ROUTE_PRICES: [[ChunkPrices; 4]; 3] = [
    // The lex kept.
    [
        ChunkPrices { route_byte: 5, route_chunk: 1_907_000, other: 956 },
        ChunkPrices { route_byte: 16, route_chunk: 2_132_000, other: 876 },
        ChunkPrices { route_byte: 39, route_chunk: 4_107_000, other: 8_603 },
        ChunkPrices { route_byte: 49, route_chunk: 2_830_000, other: 8_916 },
    ],
    // Readings kept, and no lex.
    [
        ChunkPrices { route_byte: 145, route_chunk: 5_168_000, other: 1_491 },
        ChunkPrices { route_byte: 88, route_chunk: 8_417_000, other: 799 },
        ChunkPrices { route_byte: 85, route_chunk: 8_978_000, other: 2_923 },
        ChunkPrices { route_byte: 173, route_chunk: 16_065_000, other: 3_149 },
    ],
    // Nothing kept. A run of kinds and the windows around a literal never take
    // the route on a first scan, which [`chunk_route_most_chunks`] says itself.
    // The single-pass engine's prices are the ones with readings kept, with what
    // making the byte values and the restart points cost a byte added, as the
    // set engine's rows measured it.
    [
        ChunkPrices { route_byte: 0, route_chunk: 0, other: 0 },
        ChunkPrices { route_byte: 0, route_chunk: 0, other: 0 },
        ChunkPrices { route_byte: 325, route_chunk: 8_978_000, other: 2_923 },
        ChunkPrices { route_byte: 413, route_chunk: 9_925_000, other: 2_605 },
    ],
];

/// What searching the whole input for a literal it does not contain costs per
/// byte, in picoseconds: by least squares with no constant over the 22 rows of
/// `examples/what_the_route_table_saves.rs`, the lex kept, that a route lexing
/// nothing answered with no match. By row it runs from 13 to 95, as the literal's
/// bytes are rarer or commoner in the input.
const ABSENT_SEARCH_PS_PER_BYTE: u64 = 35;

/// What the chunk route costs where its readings keep few chunks, as the fixed
/// cost and the cost per chunk, in picoseconds, by
/// [`crate::lattice::chunks::Held`] and then [`crate::lattice::chunks::Walk`],
/// fitted by least squares over the rows of at most 200 chunks of
/// `examples/what_the_chunk_route_saves.rs`.
const FEW_CHUNKS_PRICES: [[(u64, u64); 4]; 2] = [
    // The lex kept.
    [(50_800_000, 1_910_000), (88_900_000, 3_480_000), (122_500_000, 6_140_000), (220_000_000, 9_030_000)],
    // Readings kept, and no lex.
    [(819_100_000, 6_470_000), (773_600_000, 8_440_000), (462_500_000, 19_340_000), (698_700_000, 46_630_000)],
];

/// The most chunks the chunk route can keep and still cost less than searching
/// the whole `bytes` bytes for a literal: a search for the chunks can stop past
/// it. `None` where no count can, which includes a first scan, whose readings are
/// not made yet.
pub(crate) fn chunks_ahead_of_the_search(held: crate::lattice::chunks::Held, walk: crate::lattice::chunks::Walk, bytes: usize) -> Option<u64> {
    let (fixed, chunk) = *FEW_CHUNKS_PRICES.get(held as usize)?.get(walk as usize)?;
    let room = (bytes as u64).saturating_mul(ABSENT_SEARCH_PS_PER_BYTE).checked_sub(fixed)?;
    Some(room.saturating_sub(1) / chunk)
}

/// What reading the scan's token reading out of a kept lex costs per
/// significant token of it, in picoseconds: 36.9 ms over 21.8 million tokens
/// of the same 15 files, timed by the same example.
const TOKEN_READING_PS_PER_TOKEN: u64 = 1_700;

/// What the chunk route costs before it reads a chunk, in picoseconds, by
/// [`crate::lattice::chunks::Held`]: finding its regions and handing them to
/// the cores. Read off the rows of the same timing where the readings kept one
/// or two chunks: 11 to 25 us with the lex kept, and 35 to 55 us where the
/// regions are lexed.
const CHUNK_ROUTE_FIXED_PS: [u64; 3] = [20_000_000, 50_000_000, 50_000_000];

/// The most chunks the chunk route can keep and still cost less than the route
/// a scan would take in its place, over an input of `bytes` bytes whose kept
/// lex, where `held` says one is kept, holds `kept_tokens` significant tokens:
/// a search for the chunks can stop past it. `None` where no count can, which
/// includes a first scan that a run of kinds or the windows around a literal
/// answer: a first scan takes the route only for a costly engine, since it
/// must make the byte values to find its chunks, and those two cost less than
/// making them where the route cannot win.
pub(crate) fn chunk_route_most_chunks(
    held: crate::lattice::chunks::Held,
    walk: crate::lattice::chunks::Walk,
    bytes: usize,
    kept_tokens: usize,
    windows: bool,
) -> Option<u64> {
    use crate::lattice::chunks::{Held, Walk};
    if held == Held::Nothing && matches!(walk, Walk::Kind | Walk::Literal) {
        return None;
    }
    let prices = &CHUNK_ROUTE_PRICES[held as usize][walk as usize];
    let before = CHUNK_ROUTE_FIXED_PS[held as usize].saturating_add((bytes as u64).saturating_mul(prices.route_byte));
    let room = other_route_ps(held, walk, bytes, kept_tokens, windows).checked_sub(before)?;
    Some(room.saturating_sub(1) / prices.route_chunk.max(1))
}

/// What the route a scan takes where the chunk route does not costs, by the
/// prices above. Where a lex is kept and the windows around a literal would run,
/// that route is the windows, at the window gate's own price.
fn other_route_ps(held: crate::lattice::chunks::Held, walk: crate::lattice::chunks::Walk, bytes: usize, kept_tokens: usize, windows: bool) -> u64 {
    use crate::lattice::chunks::{Held, Walk};
    let prices = &CHUNK_ROUTE_PRICES[held as usize][walk as usize];
    match held {
        Held::Lex if walk == Walk::Literal && windows => (bytes as u64).saturating_mul(WINDOW_SEARCH_PS_PER_BYTE),
        Held::Lex => (kept_tokens as u64).saturating_mul(prices.other),
        Held::Readings | Held::Nothing => (bytes as u64).saturating_mul(prices.other),
    }
}

/// Whether reading the scan's token reading out of a kept lex of `kept_tokens`
/// significant tokens, and then taking the chunk route, can cost less than the
/// route the scan would take in its place. The chunks the reading keeps are not
/// known until it is made, so this prices the route at no chunk at all; once it
/// is made, [`chunk_route_most_chunks`] decides with the chunks it keeps.
pub(crate) fn token_reading_costs_less(walk: crate::lattice::chunks::Walk, bytes: usize, kept_tokens: usize, windows: bool) -> bool {
    use crate::lattice::chunks::Held;
    let prices = &CHUNK_ROUTE_PRICES[Held::Lex as usize][walk as usize];
    let making = (kept_tokens as u64)
        .saturating_mul(TOKEN_READING_PS_PER_TOKEN)
        .saturating_add(CHUNK_ROUTE_FIXED_PS[Held::Lex as usize])
        .saturating_add((bytes as u64).saturating_mul(prices.route_byte));
    making < other_route_ps(Held::Lex, walk, bytes, kept_tokens, windows)
}

/// [`routed_spans`]. Where `kept` holds the significant parts of the whole
/// default lex of `input`, a route that would lex the whole input reads them
/// instead, and the routes that lex the windows around a literal run only
/// where they cost less than walking `kept`. A route that does lex the whole
/// input hands what it lexed to `read`, where given. Where `word_bar` prices the
/// way after the word-literal route, that route prices its rest by its first
/// stretch and stops where the rest costs more.
fn routed_spans_reading(
    pattern: &Pattern,
    input: &[u8],
    kept: Option<&[crate::lexer::Significant]>,
    runs: Option<&dyn crate::kind_route::RunsOf>,
    mut read: LexReader<'_, '_>,
    chunks: ChunkRoute<'_>,
    word_bar: WordBar<'_>,
) -> Option<Vec<Span>> {
    if let Some(spans) = raw_spans(pattern, input, 0) {
        return Some(spans);
    }
    // A binding records what a match consumed and constrains nothing, so where
    // no atom reads one back the same spans match without it - and the routes
    // are written against the shapes the language spells without bindings, so
    // `\W:name "="` reaches the route `\W "="` takes only once its binding is
    // off. A caller wanting the registers resolves them against the pattern it
    // was given, over these spans.
    if let Some(bare) = pattern.without_bindings()
        && let Some(spans) = routed_spans_reading(&bare, input, kept, runs, read.as_deref_mut(), chunks, word_bar)
    {
        crate::trace::rung("scan", "a route, with the bindings off", input.len());
        return Some(spans);
    }
    let windows = kept.is_none_or(|parts| windows_beat_the_kept_walk(input.len(), parts));
    chunks
        .and_then(|route| route(pattern, ChunkTurn::AheadOfTheSearch))
        .or_else(|| routed_spans_positional_under(pattern, input, word_bar))
        .or_else(|| routed_spans_selective(pattern, input, kept, runs, windows, read, chunks))
        .or_else(|| {
            if !windows {
                return None;
            }
            // The literal windows, last because they do lex - the lines around
            // the occurrences of the literal the pattern opens with, rather
            // than the whole input. The routes above lex
            // nothing at all and answer their own shapes more cheaply.
            let spans = crate::prefilter::scan_by_literal_windows(pattern, input)?;
            crate::trace::rung("scan", "windows around the opening literal", input.len());
            Some(spans)
        })
}

/// The leftmost match a route can answer, read to that match and no further,
/// or `None` where every route declined.
///
/// [`routed_spans`] reports every match because a scan must. A caller wanting
/// only the first had to take that and discard the rest, which reads the whole
/// input to answer about a match that may be in its first hundred bytes. The
/// routes that can stop early do so here; the ones that cannot yet fall through
/// to the full set, so this is never wrong and only sometimes fast.
///
/// The absent-literal refusal comes first for the same reason it does in
/// [`routed_spans_positional`]: it is a verdict of no match that costs no lex
/// and no positional scan at all.
///
/// The rungs are taken in the order [`routed_spans`] takes them, so a pattern
/// answers here from the same route that answers a scan. Two of them read no
/// further than the match they report - the byte routes, which stop at the
/// first occurrence the bytes confirm, and the windows, which stop at the first
/// window containing a match and lex none of the rest.
///
/// The kind route is deliberately not among them. It reads the whole
/// significant stream and returns every match, so taking its first is a scan
/// spent on one answer: `\W{2}` read 4.782 ms that way against 0.551 from the
/// widening prefix [`crate::find`] falls to when this declines. A caller
/// wanting one match is better served by a path that stops at it, and the scan
/// still takes the kind route through [`routed_spans_selective`].
pub(crate) fn routed_first(pattern: &Pattern, input: &[u8]) -> Option<Option<Span>> {
    raw_first(pattern, input, 0)
        .or_else(|| routed_first_early(pattern, input))
        .or_else(|| routed_spans_positional(pattern, input).map(|v| v.into_iter().next()))
        .or_else(|| {
            // The windows, stopping at the first occurrence of the opening
            // literal that matches. The scan's form of this builds every match
            // because a scan reports every match; a caller wanting one reads
            // the bytes up to the first and no further.
            let first = crate::prefilter::first_by_literal_windows(pattern, input)?;
            crate::trace::rung("routed_first", "windows to the first match", input.len());
            Some(first)
        })
        .or_else(|| crate::prefilter::first_required_window(pattern, input))
}

/// [`routed_first`] over the positional half of the ladder only.
///
/// For a caller whose answer depends on the matches not overlapping - the
/// soonest-ending match is the first one only when no later match can end
/// earlier, which whole tokens of a fixed count guarantee and the selective
/// routes do not.
pub(crate) fn routed_first_positional(pattern: &Pattern, input: &[u8]) -> Option<Option<Span>> {
    raw_first(pattern, input, 0)
        .or_else(|| routed_first_early(pattern, input))
        .or_else(|| routed_spans_positional(pattern, input).map(|v| v.into_iter().next()))
        .or_else(|| {
            // The windows, which this half of the ladder may take for the same
            // reason the routes above it may: their shape is a flat sequence of
            // atoms, each consuming one token, so every match spans the same
            // number of whole tokens and a later match closes later. The
            // leftmost is therefore also the soonest-ending, which is what a
            // caller here is asking for.
            let first = crate::prefilter::first_by_literal_windows(pattern, input)?;
            crate::trace::rung("routed_first_positional", "windows to the first match", input.len());
            Some(first)
        })
}

/// [`routed_first`] for a caller anchored at byte `at`.
///
/// The literal route begins its scan there rather than at the start, because
/// the bytes before `at` contain no match the caller wants by definition. The
/// other routes have no anchored form yet and fall through to the positional
/// set, filtered - which is what every anchored entry point did for all of
/// them before.
pub(crate) fn routed_first_at(pattern: &Pattern, input: &[u8], at: usize) -> Option<Option<Span>> {
    if let Some(first) = raw_first(pattern, input, at) {
        return Some(first);
    }
    if crate::prefilter::requires_absent(pattern, input) {
        return Some(None);
    }
    if let Some(first) = routed_first_at_reading(pattern, input, at, &mut None) {
        crate::trace::rung("routed_first_at", "an anchored byte route, no lex", input.len());
        return Some(first);
    }
    // The same routes over the pattern with its bindings off, for the reason
    // [`routed_spans`] takes them that way. Stripped here and not inside
    // [`routed_first_at_reading`], whose caller asks once per piece: a pattern
    // rebuilt per ask would cost a copy of itself tens of thousands of times.
    if let Some(bare) = pattern.without_bindings()
        && let Some(first) = routed_first_at_reading(&bare, input, at, &mut None)
    {
        crate::trace::rung("routed_first_at", "an anchored route, with the bindings off", input.len());
        return Some(first);
    }
    // The windows, searched from `at` and stopping at the first occurrence that
    // matches. Above the whole-set fallback because that finds every match in
    // the input and throws away the ones before the offset.
    if let Some(first) = crate::prefilter::first_by_literal_windows_at(pattern, input, at) {
        crate::trace::rung("routed_first_at", "windows from the offset", input.len());
        return Some(first);
    }
    let whole = routed_spans_positional(pattern, input)?;
    // Not a byte route from the offset: every match found, then filtered. The
    // rung is named separately from the one above because they cost
    // differently and a reader attributing a row needs to know which answered.
    crate::trace::rung("routed_first_at", "the whole positional set, filtered", input.len());
    Some(whole.into_iter().find(|s| s.start() >= at))
}

/// Every match of `pattern` in `input` at or after byte `at`, from a route that
/// answers without walking the whole token stream, or `None` where every route
/// declined and the walk must run.
///
/// The anchored counterpart of [`routed_spans`], for a caller resuming a scan.
/// Both routes below begin at `at` themselves rather than answering for the
/// whole input and being filtered afterward, which is the distinction
/// [`routed_first_at`] draws when it restricts its own filter to the positional
/// set: a selected match reaching back across `at` suppresses one starting at
/// `at`, so filtering a whole-input selection would lose that second match.
///
/// An empty vector is a scan that found nothing; `None` is a route that
/// declined to answer. They are not the same and a caller must not read one as
/// the other.
#[must_use]
pub(crate) fn routed_spans_at(pattern: &Pattern, input: &[u8], at: usize) -> Option<Vec<Span>> {
    if let Some(spans) = raw_spans(pattern, input, at) {
        return Some(spans);
    }
    if crate::prefilter::requires_absent(pattern, input) {
        crate::trace::rung("routed_spans_at", "a literal the input does not contain", input.len());
        return Some(Vec::new());
    }
    let spans = crate::prefilter::scan_by_literal_windows_at(pattern, input, at)?;
    crate::trace::rung("routed_spans_at", "windows from the offset", input.len());
    Some(spans)
}

/// The byte routes of [`routed_first_at`] over a reader the caller keeps, and
/// without its whole-set fallback.
///
/// For a caller asking at one ascending position after another - a split taking
/// its pieces one at a time. Those two rungs are the reader's, and repeating
/// them over a reader built per ask costs a fresh quote scan from byte zero
/// every time, which makes such a loop quadratic.
///
/// `None` means no byte route answered. It is the same refusal for every ask,
/// so a caller meeting it falls back once rather than once per piece; the
/// absent literal is left out here for the same reason, being a verdict on the
/// whole input that a caller asks for once.
///
/// The reader is made on the first ask that reaches a route needing one. A
/// reader opens with a search for each quote byte over the whole input, which a
/// pattern no route takes must not be charged for.
pub(crate) fn routed_first_at_reading<'i>(
    pattern: &Pattern,
    input: &'i [u8],
    at: usize,
    reader: &mut Option<crate::prefilter::ByteReader<'i>>,
) -> Option<Option<Span>> {
    if let Some(first) = raw_first(pattern, input, at) {
        return Some(first);
    }
    if let Some(lits) = crate::prefilter::byte_routable_literals(pattern) {
        let byte_reader = reader.get_or_insert_with(|| crate::prefilter::ByteReader::new(input));
        if let Some(first) =
            crate::prefilter::byte_route_first_word_literal_reading(&lits, byte_reader, at)
        {
            return Some(first);
        }
    }
    // The same literal behind `^`, read to the first occurrence at or after
    // `at` that leads its line.
    if let Some(lit) = crate::prefilter::byte_routable_line_anchored_literal(pattern) {
        let byte_reader = reader.get_or_insert_with(|| crate::prefilter::ByteReader::new(input));
        if let Some(first) =
            crate::prefilter::byte_route_first_line_anchored_literal_reading(lit, byte_reader, at)
        {
            return Some(first);
        }
    }
    // A word token then one byte of plain punctuation, which the unanchored
    // ladder also takes, so the same pattern is answered from the bytes at any
    // offset.
    if let Some(punct) = crate::prefilter::byte_routable_word_then_punct(pattern) {
        let byte_reader = reader.get_or_insert_with(|| crate::prefilter::ByteReader::new(input));
        if let Some(first) =
            crate::prefilter::byte_route_first_word_then_punct_reading(punct, byte_reader, at)
        {
            return Some(first);
        }
    }
    // A byte pattern, whose match opens with a literal prefix, so the search
    // starts at `at` and every match it reaches begins there or later.
    if let Some((bp, prefix)) = crate::prefilter::byte_routable_byte_pattern(pattern) {
        let byte_reader = reader.get_or_insert_with(|| crate::prefilter::ByteReader::new(input));
        if let Some(first) =
            crate::prefilter::byte_route_first_byte_pattern_reading(bp, &prefix, byte_reader, at)
        {
            return Some(first);
        }
    }
    // The kind route takes an offset for the same reason the literal one does,
    // so an anchored ask is answered from `at` rather than from a whole set
    // filtered. These are the rows the ladder was losing worst: every "from an
    // offset" operation reached no route at all.
    crate::prefilter::byte_route_kind_reading(pattern, input, reader, at)
}

/// The leftmost match from a route that can stop at it, or `None` where no
/// such route applies and a caller must fall back to a whole set.
///
/// Every route here is positional, so both callers above may take it.
fn routed_first_early(pattern: &Pattern, input: &[u8]) -> Option<Option<Span>> {
    if crate::prefilter::requires_absent(pattern, input) {
        return Some(None);
    }
    // The same routes over the pattern with its bindings off, for the reason
    // [`routed_spans`] takes them that way. Where the first match is does not
    // depend on what it records, so the span these report is the span the
    // pattern's own first match has; a caller wanting the registers resolves
    // them against the pattern it was given, over this span.
    if let Some(bare) = pattern.without_bindings()
        && let Some(first) = routed_first_early(&bare, input)
    {
        crate::trace::rung("routed_first", "a route, with the bindings off", input.len());
        return Some(first);
    }
    if let Some(lits) = crate::prefilter::byte_routable_literals(pattern)
        && let Some(first) = crate::prefilter::byte_route_first_word_literal(&lits, input)
    {
        return Some(first);
    }
    // `^ "let"` is the literal route with one more test on each occurrence, and
    // it stops at the first that passes. The spans route filters a whole set
    // instead, because a scan must report them all.
    if let Some(lit) = crate::prefilter::byte_routable_line_anchored_literal(pattern)
        && let Some(first) = crate::prefilter::byte_route_first_line_anchored_literal(lit, input, 0)
    {
        return Some(first);
    }
    if let Some(punct) = crate::prefilter::byte_routable_word_then_punct(pattern)
        && let Some(first) = crate::prefilter::byte_route_first_word_then_punct(punct, input)
    {
        return Some(first);
    }
    if let Some((bp, prefix)) = crate::prefilter::byte_routable_byte_pattern(pattern)
        && let Some(first) = crate::prefilter::byte_route_first_byte_pattern(bp, &prefix, input)
    {
        return Some(first);
    }
    // A bare kind atom, from the first run the bytes settle as that token. One
    // token of a fixed count, so it belongs on this half of the ladder: its
    // matches cannot overlap and the leftmost also ends first.
    if let Some(first) = crate::prefilter::byte_route_kind_from(pattern, input, 0) {
        return Some(first);
    }
    None
}

/// Whether any route answers `pattern` over `input`, and with what.
///
/// For a measurement that means to time the engine: a route answering the
/// pattern makes every reading a reading of that route instead, and this is
/// how a bench says so rather than assuming.
#[doc(hidden)]
#[must_use]
pub fn routed_spans_public(pattern: &Pattern, input: &[u8]) -> Option<Vec<Span>> {
    routed_spans(pattern, input)
}

/// The part of the route ladder whose answer does not depend on where the
/// search began.
///
/// Each of these routes matches whole tokens of a fixed count - one for a
/// literal or a byte pattern, two for a word then punctuation - and two of its
/// matches can never share a token: the second token of a `\W "="` match is
/// punctuation, so no match can begin there. With no overlap possible, the
/// leftmost non-overlapping selection from a later position is exactly the
/// tail of the selection from the start, and a caller anchored at `at` may
/// take these matches and keep the ones that begin at or after it.
///
/// That is what [`routed_spans_selective`] cannot promise, which is why the
/// ladder is cut here rather than kept whole.
pub(crate) fn routed_spans_positional(pattern: &Pattern, input: &[u8]) -> Option<Vec<Span>> {
    routed_spans_positional_under(pattern, input, None)
}

/// [`routed_spans_positional`] with the word-literal route bounded by
/// `word_bar`, the price of the way after it, where there is one: the route
/// prices its rest by its first stretch, and where the rest costs more it
/// stops and the ladder goes on.
fn routed_spans_positional_under(pattern: &Pattern, input: &[u8], word_bar: WordBar<'_>) -> Option<Vec<Span>> {
    // A raw search's matches can cross any offset, so what it finds from a
    // later one is not the tail of what it finds from the start; a caller
    // anchored partway searches it from there.
    if matches!(pattern, Pattern::Raw(_)) {
        return None;
    }
    // Something every match must contain and the input does not: a byte
    // string, or - for the kinds that name no byte string - a run of one byte
    // class long enough to be a token. There is nothing to find, and answering
    // here skips the lex, which a scan that cannot match otherwise runs in full
    // and which costs 217 to 513 MB/s over the corpora on which it has been
    // read.
    if crate::prefilter::requires_absent(pattern, input) {
        return Some(Vec::new());
    }
    // One literal word token is answerable without lexing the input: a SIMD
    // search for it, the lexer's own quote reader, a neighbor test, and the
    // lexer over an occurrence's own run where the neighbors do not settle
    // it. The route hands back `None` where even that cannot, and then the
    // lex runs over the whole input. Bounded by a bar, it reads its first
    // stretch and stops where its rest costs more than the way after it.
    // An input too small for a stretch is read whole, so no bar is asked for it.
    let sampled = input.len() >= 2 * crate::prefilter::WORD_STRETCH_MIN;
    if let Some(lits) = crate::prefilter::byte_routable_literals(pattern)
        && let Some(spans) = word_literals_under(&lits, input, word_bar.filter(|_| sampled).and_then(|bar_of| bar_of()))
    {
        crate::trace::rung("scan", "a word literal route, no lex", input.len());
        return Some(spans);
    }
    // `^ "let"` is the literal route with one more test on each occurrence:
    // every byte back to the previous newline must be whitespace, which is what
    // makes the token the first significant one on its line. The occurrences it
    // rejects cost the search that found them and no lex.
    if let Some(lit) = crate::prefilter::byte_routable_line_anchored_literal(pattern)
        && let Some(spans) = crate::prefilter::byte_route_line_anchored_literal(lit, input)
    {
        crate::trace::rung("scan", "a line-anchored literal route, no lex", input.len());
        return Some(spans);
    }
    // A word token then one byte of plain punctuation, `\W "="`, is answered
    // the same way from every occurrence of that byte.
    if let Some(punct) = crate::prefilter::byte_routable_word_then_punct(pattern)
        && let Some(spans) = crate::prefilter::byte_route_word_then_punct(punct, input)
    {
        crate::trace::rung("scan", "a word-then-punctuation route, no lex", input.len());
        return Some(spans);
    }
    // A byte pattern is a whole-token match, and every match opens with the
    // pattern's literal prefix, so each occurrence of that prefix that opens
    // a token is the only position at which to try it.
    if let Some((bp, prefix)) = crate::prefilter::byte_routable_byte_pattern(pattern)
        && let Some(spans) = crate::prefilter::byte_route_byte_pattern(bp, &prefix, input)
    {
        crate::trace::rung("scan", "a byte-pattern route, no lex", input.len());
        return Some(spans);
    }
    None
}

/// The matches of `lits` by the word-literal route, bounded by `word_bar`, what
/// the way after the route costs in picoseconds, where given; `None` where the
/// route declines or stops.
///
/// The route reads its first stretch and goes on unless [`word_route_rest_ps`]
/// prices the rest above [`WORD_ROUTE_MARGIN`] times the bar.
fn word_literals_under(lits: &[&str], input: &[u8], word_bar: Option<u64>) -> Option<Vec<Span>> {
    let Some(bar) = word_bar else {
        return crate::prefilter::byte_route_word_literals(lits, input);
    };
    let most = bar.saturating_mul(WORD_ROUTE_MARGIN);
    match crate::prefilter::byte_route_word_literals_sampled(lits, input, &|stretch| word_route_rest_ps(stretch) <= most)? {
        crate::prefilter::Sampled::Spans(spans) => Some(spans),
        crate::prefilter::Sampled::Stopped => {
            crate::trace::rung("scan", "a word literal route, stopped after its first stretch", input.len());
            None
        }
    }
}

/// What the way a scan through `read` takes in place of the word-literal route
/// costs, in picoseconds, where the lattice keeps its lex: the walk of the kept
/// lex or the windows around the literal, the cheaper. `None` where the lex is
/// not kept, and the route runs unpriced, as on a first scan: with only the
/// readings kept the route goes on over the inputs it was priced on, so pricing
/// it there costs the stretch's counting and decides nothing. Asked only once
/// the route takes the pattern.
fn word_literal_bar(read: &crate::lattice::Read<'_, '_>) -> Option<u64> {
    let parts = read.kept_parts()?;
    let tokens: usize = parts.iter().map(|part| part.kinds.len()).sum();
    let walk = (tokens as u64).saturating_mul(KEPT_WALK_PS_PER_TOKEN);
    Some(walk.min((read.bytes().len() as u64).saturating_mul(WINDOW_SEARCH_PS_PER_BYTE)))
}

/// The part of the route ladder that selects leftmost non-overlapping matches
/// whose length is not fixed, so the selection from a later start can differ
/// from the tail of the selection from the start.
///
/// `\W{2}` over three words matches the first two; from the second word it
/// matches the second and third, which the first selection rejected as
/// overlapping. A caller anchored partway through must therefore run the
/// engine rather than filter these.
///
/// The kind route reads `kept`, where given, in place of a whole default lex
/// of `input`. Where it does lex, it hands what it lexed to `read`, where given.
/// The windows a literal opens are tried only where `windows` allows them.
fn routed_spans_selective(
    pattern: &Pattern,
    input: &[u8],
    kept: Option<&[crate::lexer::Significant]>,
    runs: Option<&dyn crate::kind_route::RunsOf>,
    windows: bool,
    read: LexReader<'_, '_>,
    chunks: ChunkRoute<'_>,
) -> Option<Vec<Span>> {
    // A plain literal, a word token and one byte of plain punctuation,
    // `"let" \W "="`, answered from the bytes: the literal by the word
    // literal route, the word and the punctuation by the reader's probes
    // at each anchor. First because it lexes nothing where the windows lex
    // the lines around every occurrence of the literal, and
    // selective rather than positional because a match's word may itself
    // be the literal, so the selection from a later start can differ.
    let literal_word_punct = || {
        let (lit, punct) = crate::prefilter::byte_routable_literal_word_punct(pattern)?;
        let spans = crate::prefilter::byte_route_literal_word_punct(lit, punct, input)?;
        crate::trace::rung("scan", "a literal, word, punctuation route, no lex", input.len());
        Some(spans)
    };
    literal_word_punct()
        // The chunks the input's readings say a match can need, where reading
        // only the regions around them costs less than the routes below would.
        // After the routes that lex nothing and before every route that lexes or
        // walks the whole input, the windows included, which it is priced
        // against.
        .or_else(|| chunks.and_then(|route| route(pattern, ChunkTurn::AfterTheSearch { windows })))
        // Every match contains the literals the pattern requires, and a match is
        // at most so many tokens long, so the spans around those literals'
        // occurrences are the only places a match can be. Lexing those rather
        // than the input is the saving, so the windows come before the routes
        // that lex the whole input; a pattern with no literal to anchor on
        // is handed back before a byte is read, and where the spans would cost
        // what the whole lex costs the route declines and the scan runs on.
        .or_else(|| {
            if !windows {
                return None;
            }
            let spans = crate::prefilter::scan_required_windows(pattern, input)?;
            crate::trace::rung("scan", "the windows a literal opens", input.len());
            Some(spans)
        })
        .or_else(|| routed_spans_kind(pattern, input, kept, runs, read))
        .or_else(|| routed_spans_balanced(pattern, input, runs.and_then(|kept| kept.kept_tokens())))
}

/// A balanced group with an unconstrained interior, read off the bracket
/// pairing the lexer records.
///
/// The lexer pairs each bracket as it reads, so a group that asks only where
/// the brackets are has already been answered when the lex ends, and the scan
/// is one pass over the tokens. This shape reaches the set-reachability engine
/// otherwise, which read 44.6203 ms over 7.34 MB against a lex of 2.9.
///
/// The significant parts rather than the full token vector: the parts carry
/// mates of their own, so the route reads them where the chunks were lexed and
/// no chunk is copied into one array first.
///
/// Where `kept` holds every token of the input's whole default lex, with the
/// mates the lexer recorded, the route reads those and lexes nothing.
fn routed_spans_balanced(pattern: &Pattern, input: &[u8], kept: Option<&[crate::token::Token]>) -> Option<Vec<Span>> {
    let kind = crate::kind_route::bare_balanced(pattern)?;
    if let Some(tokens) = kept {
        return Some(crate::kind_route::scan_balanced(kind, tokens));
    }
    Some(crate::parallel_lex::lex_paired_parts_held(input, |parts| {
        crate::kind_route::scan_balanced_parts(kind, parts)
    }))
}

/// A fixed sequence of token kinds - `\W`, `\N`, `\W \N` - read as a window
/// over the significant stream from the lexer's chunk parts in place.
///
/// Kept separate from the rest of [`routed_spans_selective`] because the ladder
/// has two orders to keep in step: a scan takes the rungs in this order, and
/// so must a caller wanting one match, which reaches the windows after the
/// positional set as a scan does and leaves this rung out, as
/// [`routed_first`] says. Where `kept` holds the significant parts of a whole
/// default lex of `input`, the route reads them and lexes nothing. Otherwise it
/// lexes, and hands `read`, where given, the parts it lexed, with its matches.
/// An open run reads the runs of the kind stream where `runs` keeps them, which
/// it does for a held input whose runs are long enough, and otherwise walks the
/// kinds a token at a time.
fn routed_spans_kind(
    pattern: &Pattern,
    input: &[u8],
    kept: Option<&[crate::lexer::Significant]>,
    runs: Option<&dyn crate::kind_route::RunsOf>,
    read: LexReader<'_, '_>,
) -> Option<Vec<Span>> {
    // An open run of one kind and then fixed kinds, `\W+ \N`, read a run at a
    // time: every start inside a run reaches the end the run's first token
    // reaches, so one test per run answers every start in it, where an attempt
    // from each start walks a run of r tokens about r*r/2 steps.
    if let Some(open) = crate::kind_route::open_run(pattern) {
        let walk = |parts: &[crate::lexer::Significant]| match runs.and_then(|runs| runs.kind_runs(parts)) {
            Some(runs) => crate::kind_route::scan_open_run(&open, runs, parts),
            None => crate::kind_route::scan_open_run_tokens(&open, parts),
        };
        if let Some(parts) = kept {
            crate::trace::rung("scan", "the open run route over the kept lex", input.len());
            return Some(walk(parts));
        }
        return Some(walked_parts(input, read, walk));
    }
    if let Some(codes) = crate::kind_route::kind_sequence(pattern) {
        if let Some(parts) = kept {
            crate::trace::rung("scan", "the kind route over the kept lex", input.len());
            return Some(crate::kind_route::scan_kind_sequence(&codes, parts));
        }
        return Some(walked_parts(input, read, |parts| crate::kind_route::scan_kind_sequence(&codes, parts)));
    }
    // A repeat whose bounds differ is a run rather than a fixed window, and the
    // same stream answers it: how many of one kind follow, capped at the upper
    // bound. `\W{2,4}` reached the per-anchor engine for that and read 11.3008
    // ms over 7.34 MB.
    let (code, lo, hi) = crate::kind_route::kind_run(pattern)?;
    if let Some(parts) = kept {
        crate::trace::rung("scan", "the kind route over the kept lex", input.len());
        return Some(crate::kind_route::scan_kind_run(code, lo, hi, parts));
    }
    Some(walked_parts(input, read, |parts| crate::kind_route::scan_kind_run(code, lo, hi, parts)))
}

/// The matches `walk` finds in the significant stream of `input`'s whole
/// default lex. With no reader the lex is lent from the thread's held buffers
/// for the walk. With one the buffers are moved out of the thread and handed
/// to `read` with the matches, for it to take or to leave to go back.
fn walked_parts(input: &[u8], read: LexReader<'_, '_>, walk: impl FnOnce(&[crate::lexer::Significant]) -> Vec<Span>) -> Vec<Span> {
    let Some(read) = read else {
        return crate::parallel_lex::lex_significant_parts_held(input, walk);
    };
    let mut owned = crate::parallel_lex::lex_significant_parts_owned(input);
    let spans = walk(owned.parts());
    read(&spans, Lexed::Parts(&mut owned));
    spans
}

/// Tokenize `input` and scan it for `pattern` under a named empty-loop
/// reading.
///
/// [`scan`] is this with [`EmptyLoop::Thompson`], which is the crate's reading
/// and what a pattern gets when it names none.
///
/// The reading is honored by choosing the engine that already reads that way,
/// not by teaching either engine the other's. The single-pass engine expresses
/// preference by the order it queues threads and cannot withdraw one it has
/// already queued, which is what the backtracking reading needs when a body
/// turns out to match empty; the set engine carries each derivation's path and
/// can compare them, so it has that reading natively. `\|>` and an atomic
/// group route by the same rule and for the same reason.
///
/// Only a repetition whose body can match without consuming a token is
/// affected. Everywhere else the two readings match, and the pattern stays on
/// the single-pass engine whichever it names.
///
/// A raw search keeps its own reading, the one
/// [`crate::PatternBuilder::empty_loop`] gave it, so `empty` changes nothing
/// it finds.
///
/// # Panics
///
/// On an input longer than 4 GiB, past what a [`Span`] can address;
/// [`crate::captures_iter`] gives usize offsets at any length.
#[must_use]
pub fn scan_with_empty_loop(pattern: &Pattern, input: &[u8], empty: EmptyLoop) -> Vec<Span> {
    within_span_reach(input.len(), "scan_with_empty_loop");
    if empty == EmptyLoop::Perl && crate::nfa::empty_loop_needs_set_engine(pattern) {
        return scan_set_reachability(pattern, input);
    }
    scan(pattern, input)
}

/// Tokenize `input` with `shapes` in force and scan it for `pattern`.
///
/// The shapes decide token boundaries, so they belong to the lex rather than
/// the match: a `\{name}` atom in the pattern is matching a token the shape
/// created. Pass the same set to [`crate::parser::parse_with_shapes`], or the
/// atom naming a shape has no id to resolve.
///
/// # Panics
///
/// On an input longer than 4 GiB, past what a [`Span`] can address;
/// [`crate::captures_iter`] gives usize offsets at any length.
#[must_use]
pub fn scan_with_shapes(
    pattern: &Pattern,
    input: &[u8],
    shapes: &crate::custom::ShapeSet,
) -> Vec<Span> {
    within_span_reach(input.len(), "scan_with_shapes");
    // A declared shape cuts tokens, which a raw search does not read.
    if let Some(spans) = raw_spans(pattern, input, 0) {
        return spans;
    }
    // The library kinds the pattern names join the caller's shapes, so a
    // `\{iban}` beside a declared shape is lexed as both.
    let shapes = shapes.with_library_shapes(&pattern.library_kinds());
    if shapes.is_empty() {
        return scan(pattern, input);
    }
    crate::trace::rung("scan", "the engines over a lex under the declared shapes", input.len());
    let blobs = crate::lexer::blob_runs(input);
    let toks = crate::lexer::lex_with_shapes(input, &blobs, &shapes, 0);
    // Same routing as `scan`: the single-pass engine first, the
    // set-reachability fold for what it declines. Handing the tokens over
    // rather than re-lexing is what keeps the shapes' boundaries.
    if let Some(matches) = crate::nfa::scan_nfa_over(pattern, input, &toks) {
        return matches;
    }
    scan_tokens_from(pattern, input, &toks, 0)
}

/// [`scan_with_shapes`] from the first token starting at or after byte
/// `at`, the leftmost non-overlapping selection re-run from there.
#[must_use]
pub(crate) fn scan_with_shapes_from(
    pattern: &Pattern,
    input: &[u8],
    shapes: &crate::custom::ShapeSet,
    at: usize,
) -> Vec<Span> {
    if let Some(spans) = raw_spans(pattern, input, at) {
        return spans;
    }
    // This entry point lexes `input` whole however small `at` leaves the walk,
    // so the three phases divide a cost that reads as one. A caller with a
    // lex of the same bytes already - the streaming commit is one - runs the
    // first two over again, and the division is what says how much that is.
    let preparing = crate::trace::phase("the resumed scan: its shapes and blob runs");
    let shapes = shapes.with_library_shapes(&pattern.library_kinds());
    drop(preparing);
    // The routes read the input's own bytes and know nothing of a declared
    // shape, which is the line `scan` draws above [`routed_spans`] and
    // `pattern_set` draws before it routes a member. Asked above the lex
    // because a route that answers needs no tokens at all.
    if shapes.is_empty()
        && let Some(spans) = routed_spans_at(pattern, input, at)
    {
        return spans;
    }
    let tabling = crate::trace::phase("the resumed scan: its blob runs");
    let blobs = crate::lexer::blob_runs(input);
    drop(tabling);
    let lexing = crate::trace::phase("the resumed scan: its own lex");
    let toks = crate::lexer::lex_with_shapes(input, &blobs, &shapes, 0);
    drop(lexing);
    crate::trace::counted(
        "the resumed scan: bytes it lexes",
        u64::try_from(input.len()).expect("an input within the counter's width"),
    );
    scan_over_tokens_from(pattern, input, &toks, at)
}

/// [`scan_with_shapes_from`] over a lex of `input` the caller already has.
///
/// `toks` must be the lex this call would have taken itself. For a pattern
/// drawing no library kinds that is what [`crate::lexer::lex`] returns:
/// `lex` is [`crate::lexer::lex_with_shapes`] over an empty shape set, and the
/// set this builds is empty exactly then, so the two match token for token.
#[must_use]
pub(crate) fn scan_over_tokens_from(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    at: usize,
) -> Vec<Span> {
    if let Some(spans) = raw_spans(pattern, input, at) {
        return spans;
    }
    let walking = crate::trace::phase("the resumed scan: its walk from the anchor");
    let start = toks.partition_point(|t| t.start() < at);
    let found = match crate::nfa::scan_nfa_over_serial_from(pattern, input, toks, start) {
        Some(matches) => matches,
        None => scan_tokens_from(pattern, input, toks, start),
    };
    drop(walking);
    found
}

/// The registers each of `spans` bound, one [`Match`] per span in order.
///
/// `spans` are the matches a scan of `pattern` over `input` returned. Each is
/// resolved by re-running the attempt anchored where it starts, which is how
/// the engines resolve a selected match; a pattern that binds nothing gets
/// its spans back with empty captures and no lex.
///
/// # Panics
///
/// When a span is not a match of `pattern` over `input`.
#[must_use]
pub fn captures(pattern: &Pattern, input: &[u8], spans: &[Span]) -> Vec<Match> {
    if !pattern.binds() {
        crate::trace::rung("captures", "nothing bound, the spans back", input.len());
        return spans.iter().copied().map(Match::from).collect();
    }
    if let Pattern::Raw(r) = pattern {
        crate::trace::rung("captures", "a raw search, from each span's start", input.len());
        return raw_captures(r, input, spans);
    }
    if let Some(shapes) = crate::library::shapes_for(pattern) {
        return captures_with_shapes(pattern, input, &shapes, spans);
    }
    // One span is what every first-match caller asks for, and a route found it
    // without lexing. Lexing the whole input to resolve it costs back exactly
    // what the route saved, so the tokens around the match answer it instead.
    if let [span] = spans
        && let Some(m) = captures_in_region(pattern, input, *span)
    {
        crate::trace::rung("captures", "one span, over its own region", input.len());
        return vec![m];
    }
    // A window at each span, for the reason the single-span case above gives: a
    // route found these without lexing, so reading a whole lex back to say what
    // they bound costs exactly what the route saved. A window is bounded - the
    // lines that contain its span's tokens - which is what a region settled per
    // span is not, and that difference is why this generalizes where the region
    // does not.
    // The bytes of a match say where its atoms' tokens are, for the shape whose
    // atoms are literals and word tokens, so this resolves without lexing at
    // all - which is what the route that found these spans also did.
    if let Some((ms, names)) = crate::prefilter::flat_captures_by_byte_bounds(pattern, input, spans) {
        crate::trace::rung("captures", "the registers off each match's own bytes", input.len());
        return ms
            .into_iter()
            .map(|m| {
                Match::bound(
                    m.span.start(),
                    m.span.end(),
                    Regs::from_slice(&m.regs[..names.len()]),
                    names.clone(),
                )
            })
            .collect();
    }
    if let Some(ms) = crate::prefilter::captures_by_windows(pattern, input, spans) {
        crate::trace::rung("captures", "a window at each span", input.len());
        return ms;
    }
    // The single-pass engine over the significant parts, which is the engine
    // the scan that produced these spans ran on. It declines exactly what that
    // scan routes to the set engine, and only those reach the stitched lex.
    if let Some(ms) = crate::nfa::captures_over_parts(pattern, input, spans) {
        crate::trace::rung("captures", "one attempt per span, over the lexer's parts", input.len());
        return ms;
    }
    crate::trace::rung("captures", "the set engine over a whole stitched lex", input.len());
    crate::parallel_lex::lex_parallel_held(input, |toks| {
        captures_routed(pattern, input, toks, spans, EmptyLoop::Thompson, false)
    })
}

/// [`captures`], with every binding a register bound under a repetition
/// made kept beside its last, read back through [`Match::list`].
///
/// The lists live in the set engine's states, so the spans are resolved
/// there whatever engine found them; a caller that reads only the last
/// binding takes [`captures`] and its cheaper rungs. A pattern that binds
/// nothing under a repetition resolves as [`captures`] does.
#[must_use]
pub fn captures_with_lists(pattern: &Pattern, input: &[u8], spans: &[Span]) -> Vec<Match> {
    if !pattern.has_list_registers() {
        return captures(pattern, input, spans);
    }
    if let Some(shapes) = crate::library::shapes_for(pattern) {
        return captures_with_shapes_and_lists(pattern, input, &shapes, spans);
    }
    crate::trace::rung("captures", "the set engine, keeping every binding under a repetition", input.len());
    crate::parallel_lex::lex_parallel_held(input, |toks| {
        captures_routed(pattern, input, toks, spans, EmptyLoop::Thompson, true)
    })
}

/// [`captures_with_shapes`], keeping every binding under a repetition as
/// [`captures_with_lists`] does.
#[must_use]
pub fn captures_with_shapes_and_lists(
    pattern: &Pattern,
    input: &[u8],
    shapes: &crate::custom::ShapeSet,
    spans: &[Span],
) -> Vec<Match> {
    if !pattern.has_list_registers() {
        return captures_with_shapes(pattern, input, shapes, spans);
    }
    let shapes = shapes.with_library_shapes(&pattern.library_kinds());
    if shapes.is_empty() {
        return captures_with_lists(pattern, input, spans);
    }
    let blobs = crate::lexer::blob_runs(input);
    let toks = crate::lexer::lex_with_shapes(input, &blobs, &shapes, 0);
    captures_routed(pattern, input, &toks, spans, EmptyLoop::Thompson, true)
}

/// What `span` bound, resolved over the tokens around it, or `None` where no
/// region answers for the pattern and the whole input must be lexed.
///
/// The attempt anchored at the span's start is how both engines resolve a
/// selected match, and it reads no token outside the match except through the
/// assertions [`crate::prefilter::tokens_around`] refuses to settle a region
/// for.
fn captures_in_region(pattern: &Pattern, input: &[u8], span: Span) -> Option<Match> {
    match crate::prefilter::tokens_around(pattern, input, span) {
        Ok(toks) => crate::nfa::captures_over(pattern, input, &toks, &[span])
            .and_then(|v| v.into_iter().next()),
        Err(why) => {
            debug_assert!(
                !matches!(why, crate::prefilter::RegionRefusal::NoRegionForm)
                    || crate::nfa::bounded_max_len(pattern).is_none_or(|n| n == 0)
                    || pattern.starts_with_resume()
                    || pattern.mentions_reset_start()
                    || pattern.mentions_stream_end_anchor(),
                "a region was refused as `{why}` for a pattern that has one"
            );
            None
        }
    }
}

/// [`captures`] for spans a [`scan_with_empty_loop`] under `empty` returned.
///
/// # Panics
///
/// When a span is not a match of `pattern` over `input` under that reading.
#[must_use]
pub fn captures_with_empty_loop(
    pattern: &Pattern,
    input: &[u8],
    empty: EmptyLoop,
    spans: &[Span],
) -> Vec<Match> {
    if !pattern.binds() {
        return spans.iter().copied().map(Match::from).collect();
    }
    crate::parallel_lex::lex_parallel_held(input, |toks| {
        captures_routed(pattern, input, toks, spans, empty, false)
    })
}

/// [`captures`] for spans a [`scan_with_shapes`] under `shapes` returned: the
/// input is lexed with the same shapes, so the attempts see the boundaries
/// the scan saw.
///
/// # Panics
///
/// When a span is not a match of `pattern` over `input` under those shapes.
#[must_use]
pub fn captures_with_shapes(
    pattern: &Pattern,
    input: &[u8],
    shapes: &crate::custom::ShapeSet,
    spans: &[Span],
) -> Vec<Match> {
    let shapes = shapes.with_library_shapes(&pattern.library_kinds());
    if shapes.is_empty() {
        return captures(pattern, input, spans);
    }
    if !pattern.binds() {
        return spans.iter().copied().map(Match::from).collect();
    }
    let blobs = crate::lexer::blob_runs(input);
    let toks = crate::lexer::lex_with_shapes(input, &blobs, &shapes, 0);
    captures_routed(pattern, input, &toks, spans, EmptyLoop::Thompson, false)
}

/// [`captures`] over the token stream the spans were scanned on.
///
/// # Panics
///
/// When a span is not a match of `pattern` over `toks`.
#[must_use]
pub fn captures_over(pattern: &Pattern, input: &[u8], toks: &[Token], spans: &[Span]) -> Vec<Match> {
    if !pattern.binds() {
        return spans.iter().copied().map(Match::from).collect();
    }
    captures_routed(pattern, input, toks, spans, EmptyLoop::Thompson, false)
}

/// [`captures_over`], keeping every binding under a repetition as
/// [`captures_with_lists`] does; a pattern binding nothing under one
/// resolves as [`captures_over`] does.
///
/// # Panics
///
/// When a span is not a match of `pattern` over `toks`.
#[must_use]
pub fn captures_over_with_lists(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    spans: &[Span],
) -> Vec<Match> {
    if !pattern.has_list_registers() {
        return captures_over(pattern, input, toks, spans);
    }
    captures_routed(pattern, input, toks, spans, EmptyLoop::Thompson, true)
}

/// Resolve `spans` on the engine a scan under `empty` ran them on: the
/// single-pass engine where it takes the pattern, else the set engine, whose
/// attempt at a span's start token reproduces the match with its registers.
/// Under `keep_lists` the set engine resolves every span, since only its
/// states keep every binding a register makes under a repetition.
fn captures_routed(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    spans: &[Span],
    empty: EmptyLoop,
    keep_lists: bool,
) -> Vec<Match> {
    captures_routed_over(pattern, input, toks, spans, empty, keep_lists, Over::default())
}

/// [`captures_routed`] over a reading's supertokens and layout.
fn captures_routed_over(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    spans: &[Span],
    empty: EmptyLoop,
    keep_lists: bool,
    over: Over<'_>,
) -> Vec<Match> {
    // A raw search's groups are read from the input's bytes, without regard
    // to token boundaries.
    if let Pattern::Raw(r) = pattern {
        return raw_captures(r, input, spans);
    }
    // A reading the single-pass engine does not read was scanned by the set
    // engine, and the single-pass engine reproduces that scan's spans only
    // where it walks the reading as the set engine did.
    let set_engine = (empty == EmptyLoop::Perl && crate::nfa::empty_loop_needs_set_engine(pattern))
        || (keep_lists && pattern.has_list_registers())
        || over.reading.is_some_and(|reading| !single_pass_reads(reading) && !walked_the_same_way(pattern, reading));
    if !set_engine && let Some(matches) = crate::nfa::captures_over(pattern, input, toks, spans) {
        return matches;
    }
    let n = toks.len();
    let analyses = Analyses::build_over(pattern, input, toks, over);
    let fields = &analyses.fields();
    let (absent, regs, list_ids) = (&analyses.absent, &analyses.regs, &analyses.lists);
    let (opens, opening, leading) =
        (crate::kind_route::first_kinds(pattern), crate::kind_route::opening_literal(pattern), crate::kind_route::leading_literal(pattern));
    let on_space = fields.opens_on_space();
    // The registers in name order, which is the order the single-pass engine
    // reports them in: a match from either engine carries the same registers at
    // the same positions, and the names are built once for the whole scan.
    let mut order: Vec<usize> = (0..regs.len()).collect();
    order.sort_by(|&a, &b| regs[a].cmp(&regs[b]));
    let names: std::sync::Arc<[String]> = order.iter().map(|&i| regs[i].clone()).collect();
    let any_byte = pattern.has_any_byte_span();
    let resolve = |span: Span| {
        // The attempt at the token the scan's selection took the span from, or
        // for a pattern with a `(?bytes:...)` leaf, at the byte the span starts
        // at, which can be inside a token.
        let (env, history) = if any_byte {
            byte_anchors(toks, span.start())
                .into_iter()
                .find_map(|(i, k)| {
                    best_from(pattern, input, toks, n, i, k, absent, regs, fields, |best| {
                        (end_byte(toks, i, best.pos(), best.inside), best.env.clone(), best.history())
                    })
                })
                .filter(|&(end, _, _)| end == span.end)
                .map(|(_, env, history)| (env, history))
                .expect("a span a scan of this pattern returned is reproduced by the attempt at its start")
        } else {
            attempted_at(toks, input, span.start(), opens, opening, leading, on_space)
                .find_map(|i| {
                    best_at(pattern, input, toks, n, i, absent, regs, fields, &mut 0, |best| {
                        (i, best.pos(), best.env.clone(), best.history())
                    })
                })
                .filter(|&(i, end, _, _)| toks[end - 1].end == span.end || match_end(toks, i, end) == span.end)
                .map(|(_, _, env, history)| (env, history))
                .expect("a span a scan of this pattern returned is reproduced by the attempt at its start")
        };
        // Every register the pattern names, not only the ones this match
        // bound: one that bound nothing carries an empty span, which is
        // what tells it from a register the pattern never named and is how
        // the single-pass engine reports it too. One the match never bound
        // took no part in it, and is named so.
        let captures = order
            .iter()
            .map(|&id| {
                env.iter()
                    .find(|entry| *entry.0 as usize == id)
                    .map_or(Span { start: 0, end: 0 }, |entry| Span {
                        start: entry.1.0 as u32,
                        end: entry.1.1 as u32,
                    })
            })
            .collect();
        let no_part: Vec<usize> = order
            .iter()
            .enumerate()
            .filter(|&(_, &id)| !env.iter().any(|entry| *entry.0 as usize == id))
            .map(|(at, _)| at)
            .collect();
        if !keep_lists {
            return Match::bound(span.start(), span.end(), captures, names.clone()).with_no_part(no_part);
        }
        // Every register bound under a repetition, with each binding it
        // made in this match, oldest first, at its position in name order.
        let mut lists: Bindings = list_ids
            .iter()
            .filter_map(|&id| order.iter().position(|&o| o == usize::from(id)).map(|at| (at, Vec::new())))
            .collect();
        for (id, (s, e)) in history {
            if let Some(at) = order.iter().position(|&o| o == usize::from(id))
                && let Some(slot) = lists.iter_mut().find(|(k, _)| *k == at)
            {
                slot.1.push(WideSpan { start: s, end: e });
            }
        }
        Match::bound(span.start(), span.end(), captures, names.clone()).with_lists(lists).with_no_part(no_part)
    };
    // Each span's registers come from its own attempt, which reads none of
    // the other spans', so the resolutions go across the cores as the
    // single-pass engine's do, each into its span's position in the caller's
    // order.
    let mut out: Vec<Match> = spans.iter().map(|s| Match::plain(s.start(), s.end())).collect();
    let cores = crate::cores::count();
    let min_leaf = out.len().div_ceil(cores * 4).max(16);
    let plan = flynnel::JobPlan::new(0, out.len() as u32).with_leaf_shape(flynnel::LeafShape::PortCompute);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut out, min_leaf, |start, slots| {
        for (j, slot) in slots.iter_mut().enumerate() {
            *slot = resolve(spans[start + j]);
        }
    });
    out
}

/// Whether the single-pass engine walks `reading` as the set engine does for
/// `pattern`, so that its attempt reproduces a span the set engine's scan
/// returned and binds what that scan's attempt bound. Over a reading whose
/// heads contain the words inside them, the set engine goes on past the words
/// inside a head once it takes the head, where the single-pass engine reads
/// them next: a pattern takes no head where every atom names a plain kind,
/// and goes on past none where it is one atom. An image's axes and code's
/// layout are read by the set engine alone.
fn walked_the_same_way(pattern: &Pattern, reading: &crate::lens::Reading) -> bool {
    reading.axes.is_none() && reading.instructions().is_none() && (pattern.takes_only_plain_kinds() || pattern.is_one_atom())
}

/// The tokens starting at byte `start` that the sweep makes an attempt at, in
/// the order its leftmost selection reads them, under `opens`, `opening`,
/// `leading` and `on_space` as [`worth_attempting`] reads them. The selection
/// takes a match that starts at `start` from the first of them whose attempt
/// matches. An unquoted value's head starts at the byte the first word inside
/// it starts at, so more than one token can start at one byte, and the
/// selection steps over a head whose attempt matched nothing to the word
/// inside it, unless the head is the pattern's leading literal: the word's
/// attempt would answer as the head's did, so the sweep makes none.
fn attempted_at<'a>(
    toks: &'a [Token],
    input: &'a [u8],
    start: usize,
    opens: Option<crate::kind_route::OpeningKinds>,
    opening: Option<&'a str>,
    leading: Option<&'a str>,
    on_space: bool,
) -> impl Iterator<Item = usize> + 'a {
    (toks.partition_point(|t| t.start() < start)..toks.len())
        .take_while(move |&k| toks[k].start() == start)
        .filter(move |&k| worth_attempting(opens, opening, leading, input, toks, k, on_space))
}

/// Where the longest match from `m`'s start ends: the furthest end among the
/// readings of the attempt that found `m` which report the same start, so at
/// `m.end` or after it. Where a pattern prefers a shorter reading, as
/// `"a" | "a" "b"` prefers `a` over `a b`, this is where the longer one ends.
/// A raw search's match answers from its own pass.
///
/// Each call lexes `input`, so a caller asking about more than one match of
/// an input takes [`longest_ends`], which lexes it once.
///
/// # Panics
///
/// When `m` is not a match of `pattern` over `input`.
#[must_use]
pub fn longest_end(pattern: &Pattern, input: &[u8], m: &Match) -> usize {
    longest_ends(pattern, input, std::slice::from_ref(m))[0]
}

/// [`longest_end`] for each of `matches`, in order, from one lex of `input`.
/// A pattern with `\K` takes any of the matches [`scan`] reports, each once and
/// in the order it reports them, since its attempts come from one walk of the
/// input.
///
/// # Panics
///
/// When a match is not one of `pattern`'s over `input`.
#[must_use]
pub fn longest_ends(pattern: &Pattern, input: &[u8], matches: &[Match]) -> Vec<usize> {
    longest_ends_with_empty_loop(pattern, input, EmptyLoop::Thompson, matches)
}

/// [`longest_end`] under a named empty-loop reading, for a match
/// [`scan_with_empty_loop`] found under it.
///
/// # Panics
///
/// When `m` is not a match of `pattern` over `input` under `empty`.
#[must_use]
pub fn longest_end_with_empty_loop(pattern: &Pattern, input: &[u8], empty: EmptyLoop, m: &Match) -> usize {
    longest_ends_with_empty_loop(pattern, input, empty, std::slice::from_ref(m))[0]
}

/// [`longest_ends`] under a named empty-loop reading. A raw search keeps the
/// reading it was built with, whichever is named here.
///
/// # Panics
///
/// When a match is not one of `pattern`'s over `input` under `empty`.
#[must_use]
pub fn longest_ends_with_empty_loop(pattern: &Pattern, input: &[u8], empty: EmptyLoop, matches: &[Match]) -> Vec<usize> {
    if matches.is_empty() {
        return Vec::new();
    }
    if let Pattern::Raw(r) = pattern {
        return raw_longest_ends(r, input, matches);
    }
    if let Some(shapes) = crate::library::shapes_for(pattern) {
        let blobs = crate::lexer::blob_runs(input);
        let toks = crate::lexer::lex_with_shapes(input, &blobs, &shapes, 0);
        return longest_ends_over(pattern, input, &toks, empty, matches, Over::default(), true);
    }
    crate::parallel_lex::lex_parallel_held(input, |toks| {
        longest_ends_over(pattern, input, toks, empty, matches, Over::default(), true)
    })
}

/// [`longest_end`] for a match [`scan_with_shapes`] found under `shapes`.
///
/// # Panics
///
/// When `m` is not a match of `pattern` over `input` under `shapes`.
#[must_use]
pub fn longest_end_with_shapes(pattern: &Pattern, input: &[u8], shapes: &crate::custom::ShapeSet, m: &Match) -> usize {
    longest_ends_with_shapes(pattern, input, shapes, std::slice::from_ref(m))[0]
}

/// [`longest_ends`] under `shapes`, over the lex they decide. A raw search
/// reads no tokens, so no shape changes its answer.
///
/// # Panics
///
/// When a match is not one of `pattern`'s over `input` under `shapes`.
#[must_use]
pub fn longest_ends_with_shapes(
    pattern: &Pattern,
    input: &[u8],
    shapes: &crate::custom::ShapeSet,
    matches: &[Match],
) -> Vec<usize> {
    let shapes = shapes.with_library_shapes(&pattern.library_kinds());
    if shapes.is_empty() || matches!(pattern, Pattern::Raw(_)) {
        return longest_ends(pattern, input, matches);
    }
    let blobs = crate::lexer::blob_runs(input);
    let toks = crate::lexer::lex_with_shapes(input, &blobs, &shapes, 0);
    longest_ends_over(pattern, input, &toks, EmptyLoop::Thompson, matches, Over::default(), true)
}

/// [`longest_end`] for a match of [`scan_reading`].
///
/// # Errors
///
/// As [`scan_reading`].
///
/// # Panics
///
/// When `m` is not a match of `pattern` over the reading.
pub fn longest_end_reading(pattern: &Pattern, reading: &crate::lens::Reading, m: &Match) -> Result<usize, String> {
    Ok(longest_ends_reading(pattern, reading, std::slice::from_ref(m))?[0])
}

/// [`longest_ends`] for matches of [`scan_reading`], over the reading's tokens
/// and on the engine that scan takes.
///
/// # Errors
///
/// As [`scan_reading`].
///
/// # Panics
///
/// When a match is not one of `pattern`'s over the reading.
pub fn longest_ends_reading(pattern: &Pattern, reading: &crate::lens::Reading, matches: &[Match]) -> Result<Vec<usize>, String> {
    if let Some(atoms) = reading.atoms() {
        return atoms.longest_ends(pattern, matches);
    }
    if let Pattern::Raw(r) = pattern {
        return Ok(raw_longest_ends(r, &reading.bytes, matches));
    }
    layout_for(pattern, reading)?;
    let (input, toks) = (reading.bytes.as_slice(), reading.flat_tokens());
    let values = HeadValues::of(reading)?;
    Ok(longest_ends_over(
        pattern,
        input,
        toks,
        EmptyLoop::Thompson,
        matches,
        Over::of(reading, &values),
        single_pass_reads(reading),
    ))
}

/// The longest end of each of `matches`, for the raw search `r`: what the
/// search finds at the match's start carries it.
///
/// # Panics
///
/// When a match is not one of `r`'s over `input`.
fn raw_longest_ends(r: &crate::byte_search::RawSearch, input: &[u8], matches: &[Match]) -> Vec<usize> {
    matches
        .iter()
        .map(|m| match r.regex().find_at(input, m.start) {
            Some(found) if found.start == m.start && found.end == m.end => found.longest_end,
            _ => panic!("{}..{} is not a match of the raw search {:?}", m.start, m.end, r.source()),
        })
        .collect()
}

/// The longest end of each of `matches` over the lex `toks` of `input`, on the
/// engine the scan reads the pattern with: the single-pass engine where it
/// takes the pattern under `empty` and `single_pass` allows it, the set engine
/// otherwise, whose readings all survive to the end of an attempt.
///
/// # Panics
///
/// When a match is not one of `pattern`'s over `toks`.
fn longest_ends_over(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    empty: EmptyLoop,
    matches: &[Match],
    over: Over<'_>,
    single_pass: bool,
) -> Vec<usize> {
    let set_engine = !single_pass || (empty == EmptyLoop::Perl && crate::nfa::empty_loop_needs_set_engine(pattern));
    if !set_engine && let Some(ends) = crate::nfa::longest_ends_over(pattern, input, toks, matches) {
        return ends;
    }
    let n = toks.len();
    let analyses = Analyses::build_over(pattern, input, toks, over);
    let fields = &analyses.fields();
    let (opens, opening, leading) =
        (crate::kind_route::first_kinds(pattern), crate::kind_route::opening_literal(pattern), crate::kind_route::leading_literal(pattern));
    let on_space = fields.opens_on_space();
    // A pattern with a `(?bytes:...)` leaf takes a match from the byte it starts
    // at, which can be inside a token: the first anchor there whose attempt
    // matches, as its scan took it.
    if pattern.has_any_byte_span() {
        let (absent, regs) = (&analyses.absent, &analyses.regs);
        return matches
            .iter()
            .map(|m| {
                let end = byte_anchors(toks, m.start)
                    .into_iter()
                    .find(|&(i, k)| best_from(pattern, input, toks, n, i, k, absent, regs, fields, |_| ()).is_some())
                    .and_then(|(i, k)| furthest_from(pattern, input, toks, n, i, k, absent, regs, fields))
                    .expect("a match of this pattern is reproduced by the attempt at its start") as usize;
                assert!(end >= m.end, "a match's longest end is at its end or after it");
                end
            })
            .collect();
    }
    matches
        .iter()
        .map(|m| {
            // The token the scan's selection took the match from: the first
            // at its start that the sweep attempts and whose attempt matches.
            // The last such token needs no attempt to be the one, since the
            // scan matched at one of them.
            let mut attempted = attempted_at(toks, input, m.start, opens, opening, leading, on_space).peekable();
            let mut anchor = None;
            while let Some(k) = attempted.next() {
                if attempted.peek().is_none()
                    || best_at(pattern, input, toks, n, k, &analyses.absent, &analyses.regs, fields, &mut 0, |_| ()).is_some()
                {
                    anchor = Some(k);
                    break;
                }
            }
            let (i, furthest) = anchor
                .and_then(|i| furthest_at(pattern, input, toks, n, i, &analyses.absent, &analyses.regs, fields).map(|furthest| (i, furthest)))
                .expect("a match of this pattern is reproduced by the attempt at its start");
            let end = match_end(toks, i, furthest) as usize;
            assert!(end >= m.end, "a match's longest end is at its end or after it");
            end
        })
        .collect()
}

/// The furthest token index any reading of `pattern` anchored at token index
/// `i` reaches past `i`, or `None` where none does: what [`best_at`] chooses
/// among, read for the furthest rather than the preferred.
#[allow(clippy::too_many_arguments)]
fn furthest_at(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    n: usize,
    i: usize,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> Option<usize> {
    let on_space = toks[i].kind == TokenKind::Whitespace;
    if on_space && !fields.opens_on_space() {
        return None;
    }
    let opening = if on_space { Some(i as u32) } else { fields.opening };
    let results = advance(pattern, input, toks, n, vec![State::start(i)], absent, regs, &Fields { opening, ..*fields });
    results.iter().filter(|s| opens_where_asked(s, i, on_space)).map(|s| s.pos()).filter(|&pos| pos > i).max()
}

/// Whether `state`, the end of an attempt anchored at token `i`, is a reading of
/// that anchor. An attempt anchored on whitespace runs as any other, and its
/// every atom skips that whitespace, so what opens there is a reading whose
/// `\{bytes:...}` atom took bytes from the whitespace token's first byte. One
/// that took nothing at all stays among the readings, where preferring it means
/// no match, as it does at any other anchor.
fn opens_where_asked(state: &State, i: usize, on_space: bool) -> bool {
    !on_space || state.pos() == i || state.env.contains_key(&OPENED)
}

/// The per-scan analyses the set engine reads through [`Fields`]: the guard
/// literals a prefilter proved absent, the interned register names, and each
/// axis field the pattern queries. Owned here, so an anchored attempt can be
/// run at any position after the scan that built them.
struct Analyses {
    absent: HashSet<Vec<u8>>,
    clock: crate::typed::Clock,
    regs: Vec<String>,
    spectral: Option<SpectralField>,
    seams: Vec<GrainCuts>,
    depths: Option<Vec<u16>>,
    contested: Vec<GrainCuts>,
    echo: Vec<(crate::orbit::OrbitGroup, crate::echo::EchoField)>,
    supers: Option<crate::supertoken::SuperContext>,
    order: Option<Vec<Option<bool>>>,
    templates: Option<crate::templates::Mining>,
    joins: Vec<Join>,
    gravity: [Option<crate::gravity::Readings>; 3],
    kin: Vec<(crate::ast::Grain, String, Option<u32>)>,
    bands: Option<Bands>,
    field_starts: Option<Vec<u32>>,
    context: ContextBuild,
    /// The ids of the registers bound under a repetition.
    lists: Vec<u16>,
    /// What a `\{bytes:...}` atom reads besides the tokens, where the pattern
    /// holds one.
    spans: Option<SpanEdges>,
    /// Whether the scan runs over a reading whose heads hold the words inside
    /// them, which [`Fields::nests`] carries to the matcher.
    nests: bool,
    /// The layout of the stream the tokens were cut from, where the scan
    /// runs over a reading of a sample stream or an image.
    layout: Option<crate::lens::Layout>,
    /// The axes over every pixel, where the scan runs over an image.
    pixel_axes: Option<crate::pixels::PixelAxes>,
    /// The record stream's header, where the scan runs over a database
    /// member: the column and index names a cell's or a row's clauses read.
    rows: Option<crate::rows::Header>,
    /// The value of each head token, where the scan runs over an XML
    /// document.
    xml: Option<crate::xml::Values>,
    /// The value of each head token, where the scan runs over a YAML stream.
    yaml: Option<crate::yaml::Values>,
}

/// What a scan over a reading has besides its tokens: the reading itself,
/// the layout of its stream, the axes over its pixels, the header of its
/// record stream where it is a database member, and the values of its heads
/// where it is an XML document or a YAML stream. The scan reads the
/// reading's supertokens, their folds and the layers the cut added in place
/// of the units the text rules would make over the tokens.
#[derive(Clone, Copy, Default)]
struct Over<'a> {
    reading: Option<&'a crate::lens::Reading>,
    layout: Option<crate::lens::Layout>,
    axes: Option<&'a crate::pixels::PixelAxes>,
    rows: Option<&'a crate::rows::Header>,
    xml: Option<&'a crate::xml::Values>,
    yaml: Option<&'a crate::yaml::Values>,
}

impl<'a> Over<'a> {
    /// What `reading` carries, with `values`, its header and its heads'
    /// values.
    fn of(reading: &'a crate::lens::Reading, values: &'a HeadValues) -> Over<'a> {
        Over {
            reading: Some(reading),
            layout: reading.layout,
            axes: reading.axes.as_ref(),
            rows: values.rows.as_ref(),
            xml: values.xml.as_ref(),
            yaml: values.yaml.as_ref(),
        }
    }
}

/// What a scan over a reading reads from its bytes again when it starts:
/// the header of a database member's record stream, and the value of each
/// head token of an XML document or a YAML stream.
#[derive(Default)]
struct HeadValues {
    rows: Option<crate::rows::Header>,
    xml: Option<crate::xml::Values>,
    yaml: Option<crate::yaml::Values>,
}

impl HeadValues {
    /// The header of `reading`'s record stream, where its layout is a
    /// database member's, and the values of its heads, where its layout is
    /// an XML document's or a YAML stream's.
    ///
    /// # Errors
    ///
    /// A header that does not read again, or a store the header or the
    /// values are kept in that the system refused, in words.
    fn of(reading: &crate::lens::Reading) -> Result<HeadValues, String> {
        let (input, toks) = (reading.bytes.as_slice(), reading.flat_tokens());
        let rows = match reading.layout.and_then(crate::lens::Layout::rows) {
            Some(_) => Some(crate::rows::RowsLayout::header(input)?),
            None => None,
        };
        let xml = match reading.layout.and_then(crate::lens::Layout::xml) {
            Some(_) => Some(crate::xml::values(toks, input)?),
            None => None,
        };
        let yaml = match reading.layout.and_then(crate::lens::Layout::yaml) {
            Some(_) => Some(crate::yaml::values(toks, input)?),
            None => None,
        };
        Ok(HeadValues { rows, xml, yaml })
    }
}

/// The periods a named phase anchor counts against, read once per scan.
struct Bands {
    /// The stream's live periods, strongest first.
    live: Vec<u16>,
    /// Per token, its index among the significant tokens, `u32::MAX` for an
    /// insignificant one.
    sig_index: Vec<u32>,
}

impl Bands {
    fn build(toks: &[Token], input: &[u8]) -> Bands {
        let mut next = 0u32;
        let sig_index = toks
            .iter()
            .map(|t| {
                if t.is_significant() {
                    next += 1;
                    next - 1
                } else {
                    u32::MAX
                }
            })
            .collect();
        Bands { live: crate::context::live_periods(toks, input), sig_index }
    }

    /// Whether token `p` is at column `k` of the period `period` names,
    /// where that period is live.
    fn at(&self, p: usize, k: u16, period: crate::ast::PeriodRef) -> bool {
        let named = match period {
            crate::ast::PeriodRef::Length(len) => self.live.contains(&len).then_some(len),
            crate::ast::PeriodRef::Rank(n) => usize::from(n).checked_sub(1).and_then(|i| self.live.get(i).copied()),
        };
        match (named, self.sig_index.get(p)) {
            (Some(len), Some(&i)) if i != u32::MAX => i % u32::from(len) == u32::from(k),
            (Some(_) | None, Some(_) | None) => false,
        }
    }
}

/// The seam cuts every `@seam` anchor of `pattern` reads, one list per grain
/// and cut it names. The byte field and the supertokens are each read once
/// however many cuts select from them.
pub(crate) fn seam_lists(pattern: &Pattern, input: &[u8], toks: &[Token]) -> Vec<GrainCuts> {
    use crate::ast::Grain;
    let cfg = crate::seam::SeamConfig::default();
    let mut bytes: Option<crate::seam::SeamField> = None;
    let mut units: Option<Vec<crate::supertoken::SuperToken>> = None;
    let mut lists = Vec::new();
    for (grain, cut) in pattern.seam_cuts() {
        let cuts = match grain {
            Grain::Byte => {
                let field = bytes.get_or_insert_with(|| {
                    let _building = crate::trace::phase("the seam cuts");
                    crate::seam::analyze(input)
                });
                match cut {
                    None => field.strong_cuts(),
                    Some(c) => field.cuts_past(c.value.get() as f32, c.strict()),
                }
            }
            Grain::Token => {
                let _building = crate::trace::phase("the seam cuts, over the tokens");
                crate::seam::token_cuts(toks, &cfg, cut.map(|c| (c.value.get() as f32, c.strict())))
            }
            Grain::Super => {
                let units = units.get_or_insert_with(|| crate::supertoken::supertokens_from(toks, input));
                let _building = crate::trace::phase("the seam cuts, over the supertokens");
                crate::seam::supertoken_cuts(units, &cfg, cut.map(|c| (c.value.get() as f32, c.strict())))
            }
        };
        lists.push((grain, cut, cuts));
    }
    lists
}

/// The contested points every `@ambiguous` anchor of `pattern` reads, one
/// list per grain and cut it names. A written cut replaces the reader's
/// threshold and keeps the rest of its configuration.
pub(crate) fn contested_lists(pattern: &Pattern, input: &[u8], toks: &[Token]) -> Vec<GrainCuts> {
    use crate::ast::Grain;
    use crate::observation::ObservationConfig;
    let mut units: Option<Vec<crate::supertoken::SuperToken>> = None;
    let mut lists = Vec::new();
    for (grain, cut) in pattern.contested_cuts() {
        let cfg = match cut {
            None => ObservationConfig::default(),
            Some(c) => ObservationConfig { contested_threshold: c.least_passing(), ..ObservationConfig::default() },
        };
        let points = match grain {
            Grain::Byte => {
                let _building = crate::trace::phase("the contested points");
                crate::observation::analyze_with(input, &cfg).contested
            }
            Grain::Token => {
                let _building = crate::trace::phase("the contested tokens");
                crate::observation::contested_tokens(toks, &cfg)
            }
            Grain::Super => {
                let units = units.get_or_insert_with(|| crate::supertoken::supertokens_from(toks, input));
                let _building = crate::trace::phase("the contested supertokens");
                crate::observation::contested_supertokens(units, &cfg)
            }
        };
        lists.push((grain, cut, points));
    }
    lists
}

/// The slot a grain's readings take in [`Fields::gravity`].
fn grain_slot(grain: crate::ast::Grain) -> usize {
    match grain {
        crate::ast::Grain::Byte => 0,
        crate::ast::Grain::Token => 1,
        crate::ast::Grain::Super => 2,
    }
}

impl Analyses {
    /// Build what `pattern` reads over `toks`. Each axis field is built only
    /// when the pattern queries it (`\F{...}` the spectral field, `@seam` the
    /// seam field); a pattern that queries no axis costs nothing.
    fn build(pattern: &Pattern, input: &[u8], toks: &[Token]) -> Self {
        Self::build_over(pattern, input, toks, Over::default())
    }

    /// [`Self::build`] over a reading: its supertokens where it carries
    /// them, in place of the ones the text rules make, and its layout.
    fn build_over(pattern: &Pattern, input: &[u8], toks: &[Token], over: Over<'_>) -> Self {
        let absent = crate::prefilter::absent_guard_literals(pattern, input);
        let regs = collect_registers(pattern);
        let lists: Vec<u16> =
            pattern.list_registers().iter().filter_map(|name| reg_id(&regs, name)).collect();
        // Built for the readings this pattern's atoms name and no others: the
        // field is one step per byte, so one it never reads would cost a step at
        // every byte of the input. Over an image the pixel axes carry the
        // spectral reading, so the byte field is not built.
        let spectral = (pattern.has_spectral() && over.axes.is_none()).then(|| {
            let _building = crate::trace::phase("the spectral field");
            crate::spectral::analyze_needing(input, &Default::default(), pattern.spectral_needs())
        });
        let seams = match over.axes {
            Some(axes) => pixel_seam_lists(pattern, toks, axes),
            None => seam_lists(pattern, input, toks),
        };
        let depths = pattern.has_stress().then(|| {
            let _building = crate::trace::phase("the nesting depths");
            match over.axes {
                // Over an image the stress axis is the run of pixels equal
                // to their west that each pixel ends, capped at `u16::MAX`.
                Some(axes) => axes.run.iter().map(|&r| u16::try_from(r).unwrap_or(u16::MAX)).collect(),
                None => crate::stress::depths(toks),
            }
        });
        let contested = contested_lists(pattern, input, toks);
        // One recurrence field per rung the pattern counts at, so a pattern
        // naming no orbit builds the one `@novel` and `@echoed` read. Over an
        // image a pixel recurs by its neighborhood's content address.
        let echo: Vec<(crate::orbit::OrbitGroup, crate::echo::EchoField)> = {
            let _building = crate::trace::phase("the recurrence fields");
            pattern
                .echo_orbits()
                .into_iter()
                .map(|g| {
                    let cfg = crate::echo::EchoConfig { orbit: g, ..Default::default() };
                    let field = match (over.axes, over.layout) {
                        (Some(axes), _) => crate::echo::analyze_keyed_across_cores(toks, &axes.echo, &cfg),
                        // Over code an instruction recurs by its shape.
                        (None, Some(crate::lens::Layout::Instructions(l))) => {
                            crate::echo::analyze_keyed_across_cores(toks, &crate::instructions::shape_keys(input, toks, l), &cfg)
                        }
                        (None, _) => crate::echo::analyze_across_cores_with(toks, input, &cfg),
                    };
                    (g, field)
                })
                .collect()
        };
        let supers = pattern.has_super().then(|| {
            let _building = crate::trace::phase("the supertoken tower");
            // A clone of a store shares its records, so the window copies
            // none of the reading's.
            match over.reading {
                Some(reading) => crate::supertoken::SuperContext::from_units(reading.supertokens.clone(), toks)
                    .with_folds(reading.folds.clone(), reading.bytes.clone())
                    .with_layers(reading.layers.clone(), toks),
                None => crate::supertoken::SuperContext::build(toks, input),
            }
        });
        let clock = crate::typed::Clock::current();
        let order = pattern.has_order().then(|| {
            let _building = crate::trace::phase("the timestamp order");
            timestamp_order(toks, input, clock)
        });
        let templates = pattern.has_rare().then(|| {
            let _building = crate::trace::phase("the mined templates");
            crate::templates::Mining::mine_tokens(toks, input)
        });
        // Timed whether or not the pattern names an input to join against: a
        // shape with none reads this as the cost of asking, which is the figure
        // that says whether the question is worth skipping.
        let joins: Vec<Join> = {
            let _building = crate::trace::phase("the joins, one per named input");
            pattern
                .joins()
                .into_iter()
                .map(|(other, group)| Join::build(other, group, toks, input))
                .collect()
        };
        let gravity = [crate::ast::Grain::Byte, crate::ast::Grain::Token, crate::ast::Grain::Super].map(|g| {
            pattern.has_gravity_at(g).then(|| {
                let _building = crate::trace::phase(match g {
                    crate::ast::Grain::Byte => "the pair field, over the bytes",
                    crate::ast::Grain::Token => "the pair field, over the tokens",
                    crate::ast::Grain::Super => "the pair field, over the supertokens",
                });
                crate::gravity::Readings::read(g, input, toks)
            })
        });
        let kin = pattern
            .kin_examples()
            .into_iter()
            .map(|(g, x)| {
                let named = gravity[grain_slot(g)]
                    .as_ref()
                    .and_then(|r| crate::gravity::example_key(g, x.as_bytes()).and_then(|k| r.type_named(&k)));
                (g, x, named)
            })
            .collect();
        let bands = pattern.has_phase_in().then(|| {
            let _building = crate::trace::phase("the live periods");
            Bands::build(toks, input)
        });
        let field_starts = pattern.has_field_anchor().then(|| {
            let _building = crate::trace::phase("the field starts");
            field_start_index(input, toks)
        });
        let context = {
            let _building = crate::trace::phase("the context field");
            build_context(
                pattern,
                input,
                toks,
                spectral.as_ref(),
                echo_at(&echo, crate::orbit::OrbitGroup::Identity),
                over.axes,
                over.layout.and_then(crate::lens::Layout::instructions),
            )
        };
        Analyses {
            absent,
            clock,
            regs,
            order,
            templates,
            joins,
            spectral,
            seams,
            depths,
            contested,
            echo,
            supers,
            gravity,
            kin,
            bands,
            field_starts,
            context,
            lists,
            spans: SpanEdges::of(pattern, toks),
            // The readings that place a value's head over the words inside
            // it: a JSON text or JSON Lines file, a table, an XML document
            // and a YAML stream.
            nests: over.layout.is_some_and(|layout| {
                matches!(
                    layout,
                    crate::lens::Layout::Json(_) | crate::lens::Layout::Table(_) | crate::lens::Layout::Xml(_) | crate::lens::Layout::Yaml(_)
                )
            }),
            layout: over.layout,
            pixel_axes: over.axes.cloned(),
            // The cut laid the reading out as rows after reading this
            // header, which the scan read again when it started.
            rows: over.rows.cloned(),
            // What the heads of an XML document or a YAML stream are worth,
            // read when the scan over the reading started: an XML value with
            // its references replaced, a YAML scalar's text with its lines
            // folded and its escapes undone.
            xml: over.xml.cloned(),
            yaml: over.yaml.cloned(),
        }
    }

    /// The fields as the matcher reads them.
    fn fields(&self) -> Fields<'_> {
        Fields {
            spectral: self.spectral.as_ref(),
            seams: &self.seams,
            depths: self.depths.as_deref(),
            contested: &self.contested,
            echo: &self.echo,
            supers: self.supers.as_ref(),
            order: self.order.as_deref(),
            templates: self.templates.as_ref(),
            joins: &self.joins,
            gravity: self.gravity.each_ref().map(Option::as_ref),
            kin: &self.kin,
            bands: self.bands.as_ref(),
            field_starts: self.field_starts.as_deref(),
            context: self.context.window.as_ref(),
            relation: self.context.relation.as_ref(),
            clock: self.clock,
            lists: &self.lists,
            layout: self.layout.as_ref(),
            pixel_axes: self.pixel_axes.as_ref(),
            rows: self.rows.as_ref(),
            xml: self.xml.as_ref(),
            yaml: self.yaml.as_ref(),
            nests: self.nests,
            spans: self.spans.as_ref(),
            opening: None,
        }
    }
}

/// The seam cuts every `@seam` anchor of `pattern` reads over an image: the
/// pixels whose seam class says an edge runs through them, at every grain,
/// as byte offsets. A cut `>k` or `>=k` is how far the class is from 3, no
/// edge, 0 to 3.
fn pixel_seam_lists(pattern: &Pattern, toks: &[Token], axes: &crate::pixels::PixelAxes) -> Vec<GrainCuts> {
    let mut lists = Vec::new();
    for (grain, cut) in pattern.seam_cuts() {
        let cuts: Vec<usize> = toks
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                let away = f64::from(axes.seam.get(*i).map_or(3u8, |&c| c.abs_diff(3)));
                match cut {
                    None => away > 0.0,
                    Some(c) if c.strict() => away > c.value.get(),
                    Some(c) => away >= c.value.get(),
                }
            })
            .map(|(_, t)| t.start())
            .collect();
        lists.push((grain, cut, cuts));
    }
    lists
}

/// Scan using only the set-reachability engine, bypassing the
/// single-pass engine. This is the fallback path for balanced and
/// field patterns, and the differential oracle the single-pass engine
/// is checked against.
pub(crate) fn scan_set_reachability(pattern: &Pattern, input: &[u8]) -> Vec<Span> {
    scan_set_reachability_reading(pattern, input, None)
}

/// [`scan_set_reachability`], handing `read` its whole lex with its matches,
/// after the engine's phases end.
fn scan_set_reachability_reading(pattern: &Pattern, input: &[u8], read: LexReader<'_, '_>) -> Vec<Span> {
    // The three phases a scan here spends its time in, named so a reading says
    // which one a change reached. The lex is the whole of what happens before
    // the closure runs, so its phase ends as the closure begins.
    let whole = crate::trace::phase("the set engine");
    let lexing = crate::trace::phase("its lex, stitched");
    let swept = |toks: &[Token]| {
        drop(lexing);
        let building = crate::trace::phase("its axis fields");
        let analyses = Analyses::build(pattern, input, toks);
        drop(building);
        let sweeping = crate::trace::phase("its sweep over the anchors");
        let spans = scan_tokens(pattern, input, toks, &analyses);
        drop(sweeping);
        drop(whole);
        spans
    };
    // Parallel lexer (serial under its own threshold) into this thread's
    // held buffers, so large balanced and field scans incur neither a serial
    // tokenization prefix nor fresh pages. With a reader the buffers are moved
    // out of the thread and handed to it with the matches, for it to take or
    // to leave to go back.
    let Some(read) = read else {
        return crate::parallel_lex::lex_parallel_held(input, swept);
    };
    let mut owned = crate::parallel_lex::lex_parallel_owned(input);
    let spans = swept(owned.tokens());
    read(&spans, Lexed::Tokens(&mut owned));
    spans
}

/// The matches of `pattern` over a reading: the tokens its cut made, the
/// supertokens the cut made over them, and the layout of its sample stream
/// where the cut read one, so `\{sample}{>1000}`, `@frame` and
/// `@super:silence{>1s}` read what the samples cut laid out.
///
/// # Errors
///
/// The pattern reads the fields, places or supertokens of a file that the
/// reading is not, as `@frame` does over a JSON text, or it has a time in
/// seconds and the reading's layout has no sample rate. A kind alone, such as
/// `\{sample}`, is no error there: it has no match.
pub fn scan_reading(pattern: &Pattern, reading: &crate::lens::Reading) -> Result<Vec<Span>, String> {
    // A reading of atoms keeps no token; its scan reads views of the atoms.
    if let Some(atoms) = reading.atoms() {
        return atoms.scan(pattern);
    }
    // A raw search reads the reading's bytes, as a scan of them would.
    if let Some(spans) = raw_spans(pattern, &reading.bytes, 0) {
        return Ok(spans);
    }
    layout_for(pattern, reading)?;
    let (input, toks) = (reading.bytes.as_slice(), reading.flat_tokens());
    if single_pass_reads(reading)
        && let Some(matches) = crate::nfa::scan_nfa_over(pattern, input, toks)
    {
        return Ok(matches);
    }
    let values = HeadValues::of(reading)?;
    let analyses = Analyses::build_over(pattern, input, toks, Over::of(reading, &values));
    Ok(scan_tokens(pattern, input, toks, &analyses))
}

/// Whether a scan over `reading` may take the single-pass engine.
///
/// That engine reads a token's own bytes; over an image the magnitude and
/// spectral atoms read the pixel axes, and over code an instruction decodes
/// under the section's layout, which only the set engine carries. A database
/// member, an event stream, a JSON text, a table, an XML document and a YAML
/// stream place a text's head over the words inside it, tokens the set engine
/// walks one by one.
fn single_pass_reads(reading: &crate::lens::Reading) -> bool {
    reading.axes.is_none()
        && reading.instructions().is_none()
        && reading.rows().is_none()
        && reading.events().is_none()
        && reading.json().is_none()
        && reading.table().is_none()
        && reading.xml().is_none()
        && reading.yaml().is_none()
}

/// The registers each of `spans`, matches of [`scan_reading`], bound, one
/// [`Match`] per span in order.
///
/// # Errors
///
/// As [`scan_reading`].
///
/// # Panics
///
/// When a span is not a match of `pattern` over the reading.
pub fn captures_reading(pattern: &Pattern, reading: &crate::lens::Reading, spans: &[Span]) -> Result<Vec<Match>, String> {
    if let Some(atoms) = reading.atoms() {
        return atoms.captures(pattern, spans);
    }
    layout_for(pattern, reading)?;
    if !pattern.binds() {
        return Ok(spans.iter().copied().map(Match::from).collect());
    }
    let (input, toks) = (reading.bytes.as_slice(), reading.flat_tokens());
    let values = HeadValues::of(reading)?;
    Ok(captures_routed_over(pattern, input, toks, spans, EmptyLoop::Thompson, pattern.has_list_registers(), Over::of(reading, &values)))
}

/// A file that only a lens lays out, and that a pattern can be for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LaidOut {
    /// PCM samples, in the samples cut.
    Sound,
    /// Pixels, in the pixels cut.
    Picture,
    /// Atoms of a fixed number of bits, in the bits cut.
    BitFields,
    /// Instructions, in the instructions cut.
    Code,
    /// The rows of a table, in the rows cut.
    Database,
    /// MIDI events, in the events cut.
    Music,
    /// The names and values of a JSON text, a table, an XML document, a YAML
    /// stream or a DICOM file, each in its own cut.
    Data,
    /// Vertices and faces, in the mesh cut.
    Model,
    /// The numbers of a DICOM file, in the dicom cut.
    Medical,
}

impl LaidOut {
    /// The file as a message names it.
    fn named(self) -> &'static str {
        match self {
            LaidOut::Sound => "sound",
            LaidOut::Picture => "a picture",
            LaidOut::BitFields => "bit fields",
            LaidOut::Code => "machine code",
            LaidOut::Database => "a database",
            LaidOut::Music => "a MIDI file",
            LaidOut::Data => "structured data, such as JSON",
            LaidOut::Model => "a 3D model",
            LaidOut::Medical => "a DICOM file",
        }
    }

    /// The lens that reads the file, or the lenses that do.
    fn lens(self) -> &'static str {
        match self {
            LaidOut::Sound => "samples",
            LaidOut::Picture => "pixels",
            LaidOut::BitFields => "bits",
            LaidOut::Code => "instructions",
            LaidOut::Database => "rows",
            LaidOut::Music => "events",
            LaidOut::Data => "json, jsonl, csv, tsv, xml, yaml or dicom",
            LaidOut::Model => "mesh",
            LaidOut::Medical => "dicom",
        }
    }

    /// Whether a reading with `layout` is a reading of this file. The rows of
    /// a bit cut are read as the rows of a picture are.
    fn is_read_as(self, layout: Option<&crate::lens::Layout>) -> bool {
        use crate::lens::Layout;
        let Some(layout) = layout else { return false };
        match self {
            LaidOut::Sound => matches!(layout, Layout::Samples(_)),
            LaidOut::Picture => matches!(layout, Layout::Pixels(_) | Layout::Bits(_)),
            LaidOut::BitFields => matches!(layout, Layout::Bits(_)),
            LaidOut::Code => matches!(layout, Layout::Instructions(_)),
            LaidOut::Database => matches!(layout, Layout::Rows(_)),
            LaidOut::Music => matches!(layout, Layout::Events(_)),
            LaidOut::Data => {
                matches!(layout, Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Dicom(_))
            }
            LaidOut::Model => matches!(layout, Layout::Mesh(_)),
            LaidOut::Medical => matches!(layout, Layout::Dicom(_)),
        }
    }

    /// The files that have a token of `kind`; none for a kind of text.
    fn with_kind(kind: TokenKind) -> &'static [LaidOut] {
        match kind {
            TokenKind::Sample(_) => &[LaidOut::Sound],
            TokenKind::Pixel(_) => &[LaidOut::Picture],
            TokenKind::Atom(_) => &[LaidOut::BitFields],
            TokenKind::Instruction(_) => &[LaidOut::Code],
            TokenKind::Cell(_) | TokenKind::Rowid => &[LaidOut::Database],
            TokenKind::Event(_) => &[LaidOut::Music],
            TokenKind::Json(_) => &[LaidOut::Data],
            TokenKind::Value(_) => &[LaidOut::Model, LaidOut::Medical],
            _of_text => &[],
        }
    }

    /// The files that have a supertoken of `role`; none for a role of text.
    fn with_role(role: crate::supertoken::Role) -> &'static [LaidOut] {
        use crate::supertoken::Role;
        match role {
            Role::Row => &[LaidOut::Picture, LaidOut::Database],
            Role::Reference => &[LaidOut::Data],
            role if role.is_audio() => &[LaidOut::Sound],
            role if role.is_image() => &[LaidOut::Picture],
            role if role.is_code() => &[LaidOut::Code],
            role if role.is_rows() => &[LaidOut::Database],
            role if role.is_music() => &[LaidOut::Music],
            role if role.is_json() => &[LaidOut::Data],
            role if role.is_mesh() => &[LaidOut::Model],
            _of_text => &[],
        }
    }

    /// `files` as a message names them: "a picture or a database". Structured
    /// data is the last one, since its name has a comma.
    fn list(files: &[LaidOut]) -> String {
        let (data, others): (Vec<LaidOut>, Vec<LaidOut>) = files.iter().partition(|&&file| file == LaidOut::Data);
        others.into_iter().chain(data).map(LaidOut::named).collect::<Vec<_>>().join(" or ")
    }
}

/// The file whose fields, places or supertokens `pattern` reads, where a
/// reading with `layout` is not one of that file. More than one for a row, which
/// a picture and a database both have.
fn files_missing(pattern: &Pattern, layout: Option<&crate::lens::Layout>) -> Option<Vec<LaidOut>> {
    let read = [
        (LaidOut::Sound, pattern.reads_samples() || pattern.reads_seconds()),
        (LaidOut::Picture, pattern.reads_pixels()),
        (LaidOut::Code, pattern.reads_instructions()),
        (LaidOut::Database, pattern.reads_rows()),
        (LaidOut::Music, pattern.reads_events()),
        (LaidOut::Data, pattern.reads_json()),
        (LaidOut::BitFields, pattern.reads_atoms()),
        (LaidOut::Model, pattern.reads_mesh()),
    ];
    match read.into_iter().find(|&(file, reads)| reads && !file.is_read_as(layout)) {
        Some((file, _)) => Some(vec![file]),
        None if layout.is_none() && pattern.reads_layout() => files_needed(pattern),
        None => None,
    }
}

/// The files that have the tokens and supertokens every match of `pattern`
/// needs, any one of which is enough; `None` where text can have a match. An
/// alternation needs them only where each of its branches does.
fn files_needed(pattern: &Pattern) -> Option<Vec<LaidOut>> {
    use crate::ast::AnchorKind;
    match pattern {
        Pattern::Atom(atom) => files_of_atom(atom),
        Pattern::Anchor(AnchorKind::SuperRole(role) | AnchorKind::SuperRun(role, _)) => some_of(LaidOut::with_role(*role)),
        Pattern::Bind(_, _, inner)
        | Pattern::Balanced(_, inner)
        | Pattern::Field(_, inner)
        | Pattern::Plus(inner, _)
        | Pattern::Atomic(inner) => files_needed(inner),
        Pattern::Repeat(inner, least, ..) if *least > 0 => files_needed(inner),
        Pattern::Assert(inner, false, look) if !look.satisfied_by_absence() => files_needed(inner),
        Pattern::Concat(parts) => parts.iter().find_map(files_needed),
        Pattern::Alt(branches, _) => files_of_each(branches.iter().map(files_needed)),
        // Each edit can leave out one of the atoms.
        Pattern::Within(atoms, edits) => atoms.iter().filter_map(|a| files_of_atom(&a.atom)).nth(usize::from(*edits)),
        _in_text => None,
    }
}

/// [`files_needed`] for one atom.
fn files_of_atom(atom: &Atom) -> Option<Vec<LaidOut>> {
    match atom {
        Atom::Kind(kind) | Atom::KindMag(kind, _) | Atom::KindPred(kind, _) => some_of(LaidOut::with_kind(*kind)),
        Atom::Unit(role, _) => some_of(LaidOut::with_role(*role)),
        // A token of the class is one of `any`, and one of `all` where that
        // has members.
        Atom::Class(class) if !class.negated => {
            files_of_each(class.any.iter().map(files_of_atom)).or_else(|| files_of_each(class.all.iter().map(files_of_atom)))
        }
        _in_text => None,
    }
}

/// `files`, where there are some.
fn some_of(files: &[LaidOut]) -> Option<Vec<LaidOut>> {
    (!files.is_empty()).then(|| files.to_vec())
}

/// The files of all `needs`, each once, where every one of them has some.
fn files_of_each(needs: impl Iterator<Item = Option<Vec<LaidOut>>>) -> Option<Vec<LaidOut>> {
    let mut files: Vec<LaidOut> = Vec::new();
    for need in needs {
        for file in need? {
            if !files.contains(&file) {
                files.push(file);
            }
        }
    }
    some_of(&files)
}

/// Why `pattern` has no match in text: it is for a file that only a lens lays
/// out, such as a picture or a database, which the sentence names. `None` for a
/// pattern that can match in text. A search over text alone gives this error
/// before it reads its input.
#[must_use]
pub fn refusal_over_text(pattern: &Pattern) -> Option<String> {
    let files = files_missing(pattern, None).or_else(|| files_needed(pattern))?;
    Some(format!("the pattern is for {}, and the input is read as text", LaidOut::list(&files)))
}

/// Whether `reading` has the fields, places and supertokens that `pattern`
/// reads, else an error that names the file the pattern is for, what the input
/// was read as, and the lens that reads such a file.
fn layout_for(pattern: &Pattern, reading: &crate::lens::Reading) -> Result<(), String> {
    use crate::lens::Layout;
    let layout = reading.layout.as_ref();
    if let Some(files) = files_missing(pattern, layout) {
        let read_as = match layout {
            None => "text",
            Some(Layout::Samples(_)) => "sound",
            Some(Layout::Pixels(_)) => "a picture",
            Some(Layout::Bits(_)) => "bit fields",
            Some(Layout::Instructions(_)) => "machine code",
            Some(Layout::Rows(_)) => "a table of a database",
            Some(Layout::Events(_)) => "a MIDI file",
            Some(Layout::Json(_)) => "JSON",
            Some(Layout::Table(_)) => "a CSV or TSV table",
            Some(Layout::Xml(_)) => "XML",
            Some(Layout::Yaml(_)) => "YAML",
            Some(Layout::Mesh(_)) => "a 3D model",
            Some(Layout::Dicom(_)) => "a DICOM file",
        };
        let lenses = files.iter().map(|file| file.lens()).collect::<Vec<_>>().join(" or ");
        return Err(format!(
            "the pattern is for {}, and the input was read as {read_as}; to read such a file, use the lens {lenses}",
            LaidOut::list(&files)
        ));
    }
    match layout {
        Some(Layout::Samples(samples)) if samples.rate.is_none() && pattern.reads_seconds() => Err(
            "the pattern has a time in seconds, and the input has no sample rate; write the length in frames, as 100f, or give the rate with the lens, as samples{rate=44100}"
                .to_string(),
        ),
        _ => Ok(()),
    }
}

/// Scan a pre-lexed token stream, beginning the leftmost,
/// non-overlapping selection at token index `start` and computing match
/// attempts only at or after it. Token byte offsets are absolute, so a
/// caller streaming a growing token vector can resume here without
/// rescanning the committed prefix. Used by the dual-grain pipeline,
/// where the byte grain lexes ahead and the token grain matches behind.
#[must_use]
pub fn scan_tokens_from(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    start: usize,
) -> Vec<Span> {
    // A raw search resumes at the byte the token at `start` opens on.
    let from = toks.get(start).map_or(input.len(), Token::start);
    if let Some(spans) = raw_spans(pattern, input, from) {
        return spans;
    }
    let n = toks.len();
    let analyses = Analyses::build(pattern, input, toks);
    if pattern.has_any_byte_span() {
        return scan_by_bytes(pattern, input, toks, &analyses, start);
    }
    let fields = &analyses.fields();
    let results: Vec<StartMatch> = (0..n)
        .map(|i| {
            if i < start {
                None
            } else {
                attempt_at(
                    pattern,
                    input,
                    toks,
                    n,
                    i,
                    &analyses.absent,
                    &analyses.regs,
                    fields,
                    &mut 0,
                )
            }
        })
        .collect();
    let mut matches = Vec::new();
    let mut s = start;
    let on_space = fields.opens_on_space();
    while s < n {
        let s0 = if on_space { s } else { skip_ws(toks, s, n) };
        if s0 >= n {
            break;
        }
        if let Some(best_pos) = results[s0] {
            matches.push(Span { start: toks[s0].start, end: match_end(toks, s0, best_pos) });
            s = best_pos;
        } else {
            s = s0 + 1;
        }
    }
    matches
}

/// The matches from byte `from` on of `pattern`, for which
/// [`Pattern::settles_by_its_attempts`] is true, that no later byte can change,
/// with the byte they are final to. `input` is the part of a stream that has
/// arrived and `toks` its tokens, each as it reads in the whole stream.
///
/// A reading is open where it asked for a byte or a token that `input` does
/// not contain, so a later byte could change it. Its rank is a path that only
/// ever grows, and a longer path compares later, so what it can become ranks
/// no better than it does now: an attempt is final once its best reading
/// ranks strictly above every open one, which is how a lazy span settles at
/// its first end while its threads run on. The selection walks the anchors in
/// order, as a whole scan does, so it stops at the first attempt that is not
/// final: no anchor after that one is known to be reached. A pattern with a
/// `(?bytes:...)` leaf has anchors inside tokens as well, which
/// [`settled_by_bytes`] walks, and the byte it gives can be inside a token.
#[must_use]
pub(crate) fn settled_matches(pattern: &Pattern, input: &[u8], toks: &[Token], from: usize) -> (Vec<Span>, usize) {
    let n = toks.len();
    let mut analyses = Analyses::build(pattern, input, toks);
    if let Some(spans) = &mut analyses.spans {
        spans.open = true;
    }
    let fields = &analyses.fields();
    let spans = analyses.spans.as_ref().expect("a pattern settled by its attempts has its span edges");
    if let Some(cuts) = spans.cuts {
        return settled_by_bytes(pattern, input, toks, &analyses, fields, spans, &cuts, from);
    }
    let opens = crate::kind_route::first_kinds(pattern);
    let opening = crate::kind_route::opening_literal(pattern);
    let leading = crate::kind_route::leading_literal(pattern);
    let mut matches = Vec::new();
    let mut s = toks.partition_point(|t| t.start() < from);
    while s < n {
        let s0 = if spans.opens_on_space { s } else { skip_ws(toks, s, n) };
        if s0 >= n {
            break;
        }
        let mut found = None;
        if worth_attempting(opens, opening, leading, input, toks, s0, spans.opens_on_space) {
            let on_space = toks[s0].kind == TokenKind::Whitespace;
            let opening = if on_space { Some(s0 as u32) } else { None };
            spans.start_attempt(on_space.then_some(s0));
            let states = vec![State::start(s0)];
            let results = advance(pattern, input, toks, n, states, &analyses.absent, &analyses.regs, &Fields { opening, ..*fields });
            let best = results.iter().filter(|r| opens_where_asked(r, s0, on_space)).min_by(|a, b| preferred(a, b));
            if let Some(open) = spans.take_open()
                && best.is_none_or(|b| cmp_rank(&b.rank, &open).is_ge())
            {
                return (matches, toks[s0].start());
            }
            found = best.filter(|b| b.pos() > s0).map(|b| b.pos());
        }
        if let Some(best_pos) = found {
            matches.push(Span { start: toks[s0].start, end: match_end(toks, s0, best_pos) });
            s = best_pos;
        } else {
            s = s0 + 1;
        }
    }
    (matches, input.len())
}

/// [`settled_matches`] for a pattern with a `(?bytes:...)` leaf, whose attempts
/// begin at any byte of `cuts`, the bytes such a leaf can begin with. The
/// anchors are walked from byte `from` as [`scan_by_bytes`] walks them: each
/// token's first byte, then each cut inside the token, a match that ends inside
/// a token followed by an attempt at that byte. The walk stops at the first
/// attempt a later byte could change, and the byte it is anchored on is the one
/// the matches are final to.
#[allow(clippy::too_many_arguments)]
fn settled_by_bytes(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    analyses: &Analyses,
    fields: &Fields<'_>,
    spans: &SpanEdges,
    cuts: &[u64; 4],
    from: usize,
) -> (Vec<Span>, usize) {
    let n = toks.len();
    let (mut i, mut k) = match byte_anchors(toks, from).first() {
        Some(&anchor) => anchor,
        None => (toks.partition_point(|t| t.start() < from), 0),
    };
    let mut matches = Vec::new();
    while i < n {
        let at = toks[i].start() + k as usize;
        let on_space = k == 0 && toks[i].kind == TokenKind::Whitespace;
        let attempted = if k == 0 { !on_space || fields.opens_on_space() } else { holds_byte(cuts, input[at]) };
        let mut found = None;
        if attempted {
            spans.start_attempt(on_space.then_some(i));
            let (state, opening) = match (k, on_space) {
                (0, true) => (State::start(i), Some(i as u32)),
                (0, false) => (State::start(i), fields.opening),
                _ => (inside_anchor(i, k), fields.opening),
            };
            let results = advance(pattern, input, toks, n, vec![state], &analyses.absent, &analyses.regs, &Fields { opening, ..*fields });
            let best = results
                .iter()
                .filter(|s| opens_where_asked(s, i, on_space) && s.inside & PENDING == 0)
                .min_by(|a, b| preferred(a, b));
            if let Some(open) = spans.take_open()
                && best.is_none_or(|b| cmp_rank(&b.rank, &open).is_ge())
            {
                return (matches, at);
            }
            found = best.map(|b| (b.pos(), b.inside)).filter(|&end| end > (i, k));
        }
        match found {
            Some((pos, inside)) => {
                matches.push(Span { start: toks[i].start + k, end: end_byte(toks, i, pos, inside) });
                (i, k) = (pos, inside);
            }
            None if k + 1 < toks[i].end - toks[i].start => k += 1,
            None => (i, k) = (i + 1, 0),
        }
    }
    (matches, input.len())
}

/// Where a match taking `toks[from..to]` ends: the furthest end among those
/// tokens, which is the last one's except where a token holds the ones after
/// it, as a JSON string's head holds the words inside it and its closing
/// quote.
fn match_end(toks: &[Token], from: usize, to: usize) -> u32 {
    toks[from..to].iter().fold(toks[to - 1].end, |end, t| end.max(t.end))
}

/// Token count below which the per-start scan runs on one thread while this
/// process's pool of workers has not started.
///
/// The pool spawns on its first dispatch, and a scan that only happens once
/// includes that spawn in its own time. Over prefixes of real source, each
/// reading the median of nine processes that scan once and exit:
///
///    5890 tokens    1.0362 ms on one thread    7.0672 ms across cores
///   12425           2.2382                     7.3657
///   15748           2.6766                     8.0069
///   19025           3.3565                     7.3222
///   22496           3.9576                     7.5519
///   25473          11.7819                     9.6438
///   28484          12.2419                    10.1085
///   50005          18.3677                    13.1723
///  184329          39.4007                    17.3067
///
/// Across cores the figure barely moves over the whole range - 7.07 to 10.11 ms
/// from 5890 tokens to 28484 - because what a cold wide scan cost was mostly the
/// spawn and hardly at all the scanning.
///
/// Those readings were taken where the spawn took about six and a half
/// milliseconds. A process's first dispatch costs at most 1.3 ms beyond the same
/// work on one thread (`filled::tests::what_a_processs_first_dispatch_takes`: 0.85 to
/// 1.08 ms while the stored host profile serves, 1.16 to 1.30 ms when the start
/// draws it), which puts the across column 5.2 ms lower: 1.87 at 5890 tokens,
/// 2.17 at 12425, 2.81 at 15748, 2.12 at 19025 and 2.35 at 22496. One thread
/// stays ahead at 5890, the two are within a twentieth of each other from 12425
/// to 15748, and the cores lead from 19025. This bound is inside the band where
/// they are even.
const PARALLEL_SCAN_THRESHOLD_COLD: usize = 16_384;

/// The same bound once the pool is up, when the spawn has already happened.
///
/// Warm, on the same file and sizes, the median of five rounds with the
/// spreads disjoint except where this says they meet:
///
///    192 tokens   0.0100 ms on one thread   0.0173 ms across cores
///    400          0.0227                    0.0296
///    809          0.0448                    0.0438   (the spreads meet)
///   1259          0.0888                    0.0874   (the spreads overlap)
///   1672          0.1278                    0.0970
///   3337          0.4020                    0.2591
///
/// One thread wins below about four hundred tokens, the two are worth the same
/// from about eight hundred to about thirteen hundred, and the cores win by a
/// quarter at 1672 and better than a third at 3337. This bound is inside the
/// band where they are worth the same, so crossing it can cost nothing and
/// everything above it is a reading where the cores are ahead.
///
/// The figure this replaced said the parallel path wins "from a few hundred
/// tokens up". At four hundred tokens it loses by thirty percent.
const PARALLEL_SCAN_THRESHOLD_WARM: usize = 1024;

/// Tokens this process has swept, until the pool is up.
///
/// A scan under the cold bound never spawns the pool, so a process that only
/// ever scans small inputs never reaches the warm bound however many it does -
/// and the warm bound is where the cores are ahead by a quarter. Counting what
/// has been swept lets the spawn be earned by the work in aggregate rather than
/// by one input being large enough on its own.
static TOKENS_SWEPT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Tokens a process must have swept before it spawns the pool for work that no
/// single scan would justify.
///
/// The spawn costs at most 1.3 ms beyond the same work on one thread (see
/// [`PARALLEL_SCAN_THRESHOLD_COLD`]). What warming gains is the gap between the
/// two warm paths, which is 0.0306 ms over 1672 tokens and 0.1346 over 3337 -
/// 18.3 and 40.3 nanoseconds a token. So the spawn is recovered somewhere
/// between 32,000 and 71,000 tokens of sweeping, and this is at the far end of
/// that: a process that stops short of it has lost nothing, and one that carries
/// on past it recovers the spawn several times over.
const TOKENS_BEFORE_WARMING: usize = 70_000;

/// The end position of the longest match anchored at one token index, or
/// `None` when nothing matches there.
type StartMatch = Option<usize>;

/// The set engine's answers for each start that a thread holds between its
/// sweeps, counted by the memory limit while held. A sweep over as many tokens
/// writes them into pages already mapped, where answers made anew map sixteen
/// bytes a token of fresh pages on every sweep. The limit gives them back as it
/// gives back a reading when it needs room, by when a sweep last held them, and
/// a sweep that finds them given back makes them anew.
pub(crate) struct HeldStarts {
    accountant: &'static crate::lattice::memory::Accountant,
    /// The answers while no sweep has them out, with the bytes counted for them.
    held: crate::lattice::kept::Held<HeldAnswers>,
    /// When a sweep last held them, on the accountant's clock.
    last_read: std::sync::atomic::AtomicU64,
    /// Whether the accountant has noted them.
    noted: std::sync::atomic::AtomicBool,
}

/// Answers held between sweeps and the bytes the memory limit counts for them,
/// 0 while a sweep has them out.
#[derive(Default)]
struct HeldAnswers {
    answers: Vec<StartMatch>,
    counted: usize,
}

impl HeldStarts {
    /// None held, under `accountant`'s limit.
    pub(crate) fn new_in(accountant: &'static crate::lattice::memory::Accountant) -> HeldStarts {
        HeldStarts {
            accountant,
            held: crate::lattice::kept::Held::new(),
            last_read: std::sync::atomic::AtomicU64::new(0),
            noted: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// The held answers taken out for a sweep, in the box they are held in, or
    /// a new box with none where none are held. Their bytes go back to the
    /// limit: a sweep's own answers count as no reading.
    fn lend(&self) -> Box<HeldAnswers> {
        match self.held.take() {
            Some(mut taken) => {
                self.accountant.give_back(std::mem::take(&mut taken.counted));
                taken
            }
            None => Box::default(),
        }
    }

    /// Hold the answers in `lent` after a sweep, counted by the limit, where
    /// they fit it; free them where they do not.
    fn keep(self: &std::sync::Arc<Self>, mut lent: Box<HeldAnswers>) {
        let bytes = lent.answers.capacity() * std::mem::size_of::<StartMatch>();
        if bytes == 0 || !self.accountant.admit(bytes) {
            return;
        }
        self.last_read.store(self.accountant.tick(), std::sync::atomic::Ordering::SeqCst);
        self.accountant.note(self, &self.noted);
        lent.counted = bytes;
        if let Some(before) = self.held.put(lent) {
            self.accountant.give_back(before.counted);
        }
    }
}

impl crate::lattice::memory::Keeper for HeldStarts {
    fn last_read(&self) -> u64 {
        self.last_read.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Answers are held only once counted, so whatever is held counts.
    fn keeps_any(&self) -> bool {
        self.held.is_held()
    }

    fn drop_all(&self) -> bool {
        match self.held.take() {
            Some(taken) => {
                self.accountant.give_back(taken.counted);
                true
            }
            None => false,
        }
    }
}

impl Drop for HeldStarts {
    fn drop(&mut self) {
        if let Some(held) = self.held.take() {
            self.accountant.give_back(held.counted);
        }
    }
}

/// Answers lent out of a thread's [`HeldStarts`] for one sweep, held again when
/// this drops: when the sweep returns, and when a stopped round's unwind passes
/// it.
struct LentStarts {
    home: std::sync::Arc<HeldStarts>,
    /// The answers out for the sweep, in the box they are held in, until this
    /// drops.
    lent: Option<Box<HeldAnswers>>,
}

impl LentStarts {
    fn take(home: std::sync::Arc<HeldStarts>) -> LentStarts {
        let lent = Some(home.lend());
        LentStarts { home, lent }
    }

    /// The answers out for the sweep.
    fn answers(&mut self) -> &mut Vec<StartMatch> {
        &mut self.lent.as_mut().expect("the answers are out until this drops").answers
    }
}

impl Drop for LentStarts {
    fn drop(&mut self) {
        if let Some(lent) = self.lent.take() {
            self.home.keep(lent);
        }
    }
}

thread_local! {
    /// This thread's held answers for each start, under the process's limit.
    static HELD_STARTS: std::sync::Arc<HeldStarts> =
        std::sync::Arc::new(HeldStarts::new_in(&crate::lattice::memory::PROCESS));
}

/// The set engine's leftmost, non-overlapping matches over `toks`, a run of the
/// tokens a lex of the whole of `input` gives, as a scan of a stream that held
/// only those tokens finds them.
pub(crate) fn scan_set_engine_over(pattern: &Pattern, input: &[u8], toks: &[Token]) -> Vec<Span> {
    let analyses = Analyses::build(pattern, input, toks);
    scan_tokens(pattern, input, toks, &analyses)
}

fn scan_tokens(pattern: &Pattern, input: &[u8], toks: &[Token], analyses: &Analyses) -> Vec<Span> {
    if pattern.has_any_byte_span() {
        return scan_by_bytes(pattern, input, toks, analyses, 0);
    }
    let n = toks.len();
    // The two halves of the sweep, named separately. The attempts fan out across
    // cores and the selection is one serial walk, so a share that is the whole
    // sweep cannot say whether a change belongs in the anchor's work or in the
    // walk that reads it back. The phase wraps the fan-out rather than being
    // inside its leaf: a leaf takes a lock on the way out, and a lock per
    // anchor over millions of anchors would price the watch above the work.
    let attempting = crate::trace::phase("its sweep: one attempt per start");
    // `results[i]`: the longest match anchored at token `i`. Each attempt is
    // an independent, pure `advance` call, so they fan out across cores with
    // no shared state. They are written into this thread's held answers, which
    // are held again when this returns.
    let mut lent = LentStarts::take(HELD_STARTS.with(std::sync::Arc::clone));
    per_start_matches(
        lent.answers(),
        pattern,
        input,
        toks,
        n,
        &analyses.absent,
        &analyses.regs,
        &analyses.fields(),
    );
    let results: &[StartMatch] = lent.answers();
    drop(attempting);

    let _selecting = crate::trace::phase("its sweep: the leftmost selection");

    // The leftmost, non-overlapping selection over the precomputed per-start
    // matches: a serial pass identical to the one-pass scan, so only the
    // expensive per-start attempts were parallelized.
    // `\G` requires each match to begin where the previous ended. Every
    // continuation already does, since the loop resumes at the next
    // significant token after a match; what it forbids is the other branch,
    // where a token that cannot match is stepped over. So the run covers a
    // contiguous stretch and ends at the first token the pattern cannot take.
    let contiguous = pattern.starts_with_resume();
    // Unreserved on purpose. Half of what a match costs here is the growth this
    // would remove - 1300721 matches read 4.912 ms above the walk unreserved
    // and 2.322 reserved - but the only capacity that removes it is one
    // proportional to the token count, and a `Span` is sixteen bytes: reserving
    // `n` of them is about six bytes for every input byte, so a half-gigabyte
    // input would reserve gigabytes to hold what it actually matches. A fixed
    // cap removes the early doublings, which are the cheap ones. Counting the
    // matches first costs a pass over `results` worth more than the growth.
    let mut matches = Vec::new();
    let mut start = 0;
    let on_space = analyses.fields().opens_on_space();
    while start < n {
        let s0 = if on_space { start } else { skip_ws(toks, start, n) };
        if s0 >= n {
            break;
        }
        let found = match results[s0] {
            NOT_ATTEMPTED => attempt_at(pattern, input, toks, n, s0, &analyses.absent, &analyses.regs, &analyses.fields(), &mut 0),
            answer => answer,
        };
        if let Some(best_pos) = found {
            matches.push(Span { start: toks[s0].start, end: match_end(toks, s0, best_pos) });
            start = best_pos;
        } else if contiguous {
            break;
        } else {
            start = s0 + 1;
        }
    }
    matches
}

/// The answer in a slot for a start at which no attempt was made, because it is
/// inside a match that an earlier start of the same run found: the leftmost
/// selection resumes at that match's end, so it reads the slot only where a
/// run began inside a match found before it, and attempts the start then.
const NOT_ATTEMPTED: StartMatch = Some(usize::MAX);

/// The longest match anchored at each start from `start` on, written into
/// `slots`, the starts inside a match found here written [`NOT_ATTEMPTED`]
/// rather than attempted.
#[allow(clippy::too_many_arguments)]
fn attempt_run(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    n: usize,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
    starts: (Option<crate::kind_route::OpeningKinds>, Option<&str>, Option<&str>, bool),
    start: usize,
    slots: &mut [StartMatch],
    advanced: &mut u64,
) {
    let (opens, opening, leading, on_space) = starts;
    let mut j = 0;
    while j < slots.len() {
        let i = start + j;
        slots[j] = if worth_attempting(opens, opening, leading, input, toks, i, on_space) {
            attempt_at(pattern, input, toks, n, i, absent, regs, fields, advanced)
        } else {
            None
        };
        match slots[j] {
            Some(end) if end > i + 1 => {
                let inside = (end - start).min(slots.len());
                slots[j + 1..inside].fill(NOT_ATTEMPTED);
                j = inside;
            }
            Some(_) | None => j += 1,
        }
    }
}

/// For each token index, the longest match anchored there, written into
/// `results`, which has what an earlier sweep left there: every slot is
/// written, so none of that is read. Large streams split the work across
/// the available cores; small streams stay on one thread.
#[allow(clippy::too_many_arguments)]
fn per_start_matches(
    results: &mut Vec<StartMatch>,
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    n: usize,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) {
    let cores = crate::cores::count();
    // Read once rather than once per leaf: it walks the pattern, and the pattern
    // does not change under the sweep.
    let opens = crate::kind_route::first_kinds(pattern);
    let opening = crate::kind_route::opening_literal(pattern);
    let leading = crate::kind_route::leading_literal(pattern);
    let on_space = fields.opens_on_space();
    // Which bound applies is a fact about this process rather than this scan:
    // the spawn happens once and every scan after it is warm. Until it has
    // happened, what this process has already swept stands in for it - enough small scans
    // earn the spawn between them that no one of them would earn alone.
    let warm = flynnel::sched::arena::global_local_arena_started()
        || TOKENS_SWEPT.fetch_add(n, std::sync::atomic::Ordering::Relaxed) + n
            >= TOKENS_BEFORE_WARMING;
    let threshold =
        if warm { PARALLEL_SCAN_THRESHOLD_WARM } else { PARALLEL_SCAN_THRESHOLD_COLD };
    let starts = (opens, opening, leading, on_space);
    if n < threshold || cores <= 1 {
        let mut advanced = 0u64;
        results.clear();
        results.resize(n, None);
        attempt_run(pattern, input, toks, n, absent, regs, fields, starts, 0, &mut results[..], &mut advanced);
        count_starts(opens, opening, leading, input, toks, 0, results, advanced, on_space);
        return;
    }
    // Each position's attempt is independent, so they run across cores
    // through the work-stealing pool. The unanchored attempt has a
    // triangular cost profile -- a low index attempts a longer match than a
    // high index -- so the leaf is kept fine (several per core) and the
    // pool steals the expensive low-index leaves off the workers that drew
    // them, instead of one contiguous chunk piling them onto one worker.
    use flynnel::JobPlan;
    use flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf;

    // A buffer too small for this sweep is emptied before it grows, so its old
    // contents are not copied into the larger one. The slots it keeps have an
    // earlier sweep's answers until the leaves write over them.
    if results.capacity() < n {
        results.clear();
    }
    results.truncate(n);
    results.resize(n, None);
    let min_leaf = n.div_ceil(cores * 8).max(64);
    let plan = JobPlan::new(0, n as u32)
        .with_leaf_shape(flynnel::LeafShape::PortCompute);
    for_each_chunk_indexed_min_leaf(&plan, &mut results[..], min_leaf, |start, slots| {
        let mut advanced = 0u64;
        attempt_run(pattern, input, toks, n, absent, regs, fields, starts, start, slots, &mut advanced);
        count_starts(opens, opening, leading, input, toks, start, slots, advanced, on_space);
    });
}

/// Whether an attempt anchored at `toks[i]` could match at all, given the kind
/// `opens` says the pattern must begin with, the literal `opening` it must
/// begin with, and the literal `leading` that is its first node, where it has
/// either.
///
/// One function, because the serial path, the parallel path and the counter
/// all ask it, and three spellings of one predicate diverge. `best_at` answers
/// `None` at a whitespace anchor and the selection pass only queries
/// significant positions, so an attempt there computes a value defined to be
/// absent that nothing reads; `opens` refuses a significant anchor whose token
/// the pattern's first atom cannot be.
///
/// `None` from `opens` is a pattern that does not force its first token, and it
/// admits every significant anchor - which is the sweep exactly as it was.
/// `on_space` is a pattern that can open on a `\{bytes:...}` atom, whose
/// attempts include the whitespace tokens.
///
/// `opening` is read at a token of a structured reading alone. A name and a
/// value's head open a literal's match only where their bytes are the literal,
/// by the compare the atom makes, so an attempt is made at one only where it
/// matches; any other token is left to the attempt.
///
/// `leading` is read at a word that spans the whole of a value's head, as the
/// word of a one-word value does. Where that head is the leading literal it is
/// attempted, and the two attempts take the same bytes and go on from the same
/// token, so they give the same answer: where the head's matches, the walk
/// takes it and steps past the word, and where it fails, so would the word's.
/// The word's attempt is not made.
fn worth_attempting(
    opens: Option<crate::kind_route::OpeningKinds>,
    opening: Option<&str>,
    leading: Option<&str>,
    input: &[u8],
    toks: &[Token],
    i: usize,
    on_space: bool,
) -> bool {
    let token = &toks[i];
    let kind = token.kind;
    let spells = |t: &Token, lit: &str| register_eq_matches(lit.as_bytes(), text(input, t), crate::orbit::OrbitGroup::Identity);
    (on_space || kind != TokenKind::Whitespace)
        && opens.is_none_or(|set| set.admits(kind))
        && if matches!(kind, TokenKind::Json(_)) {
            opening.is_none_or(|lit| spells(token, lit))
        } else {
            !leading.is_some_and(|lit| {
                i.checked_sub(1).map(|h| &toks[h]).is_some_and(|head| {
                    matches!(head.kind, TokenKind::Json(_)) && head.span() == token.span() && spells(head, lit)
                })
            })
        }
}

/// What a run of attempts reached, for the trace.
///
/// Handed over once per run rather than once per attempt, and read in a pass
/// of its own after the attempts rather than inside them: `counted` takes a
/// lock, and a lock per anchor over millions of anchors would price the watch
/// above the work it watches. Where rungs are not being kept this is one
/// atomic load per leaf and nothing else, so the attempts themselves carry no
/// counter.
#[allow(clippy::too_many_arguments)]
fn count_starts(
    opens: Option<crate::kind_route::OpeningKinds>,
    opening: Option<&str>,
    leading: Option<&str>,
    input: &[u8],
    toks: &[Token],
    start: usize,
    got: &[StartMatch],
    advanced: u64,
    on_space: bool,
) {
    if !crate::trace::keeping() {
        return;
    }
    let (mut skipped, mut refused, mut matched, mut covered) = (0u64, 0u64, 0u64, 0u64);
    for (j, slot) in got.iter().enumerate() {
        // Both counts read `worth_attempting`, which is the predicate the
        // attempts themselves are made under, so a count is of what happened
        // rather than of what some other rule would have done.
        if *slot == NOT_ATTEMPTED {
            covered += 1;
            continue;
        }
        if toks[start + j].kind == TokenKind::Whitespace && !on_space {
            skipped += 1;
        } else if !worth_attempting(opens, opening, leading, input, toks, start + j, on_space) {
            refused += 1;
        }
        matched += u64::from(slot.is_some());
    }
    let walked = u64::try_from(got.len()).expect("a leaf shorter than the counter's width");
    crate::trace::counted("the sweep: starts the fan-out walks", walked);
    crate::trace::counted("the sweep: starts skipped as whitespace", skipped);
    // A significant anchor whose token the pattern's first atom cannot be. The
    // sweep costs the same to enter an attempt that dies as one that matches,
    // so these are attempts whose whole cost is gone rather than shortened.
    crate::trace::counted("the sweep: starts the opening kind refuses", refused);
    crate::trace::counted("the sweep: starts inside a match an earlier start of their run found", covered);
    crate::trace::counted("the sweep: attempts made", walked - skipped - refused - covered);
    // The two ways an attempt fails, which a duration reads as one. An attempt
    // whose state set came back empty died on the way in and a cheaper
    // rejection would have caught it; one that came back with states and still
    // answered nothing did the work and was refused by the length filter, and
    // no prefilter reaches that.
    crate::trace::counted("the sweep: attempts whose state set survived", advanced);
    crate::trace::counted("the sweep: attempts that match", matched);
    report_lent();
}

/// The end position of the longest match anchored at token index `i`, or
/// `None`.
#[allow(clippy::too_many_arguments)]
fn attempt_at(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    n: usize,
    i: usize,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
    advanced: &mut u64,
) -> StartMatch {
    best_at(pattern, input, toks, n, i, absent, regs, fields, advanced, |best| best.pos())
}

/// The leftmost, non-overlapping matches from token `start` on of a pattern
/// with a `(?bytes:...)` leaf, whose readings begin at any byte. Each
/// token's first byte is tried as every scan tries it, then each byte inside
/// the token that a leaf can begin a reading with, by a state that starts
/// there, which only such a leaf takes; a match that ends inside a token is
/// followed by an attempt at that byte. A pattern that is one such leaf, which
/// takes a byte in every reading, is the raw search of its pattern.
fn scan_by_bytes(pattern: &Pattern, input: &[u8], toks: &[Token], analyses: &Analyses, start: usize) -> Vec<Span> {
    if let Pattern::ByteSpan(span) = pattern
        && !span.can_be_empty()
    {
        return span.matches_from(input, toks.get(start).map_or(input.len(), Token::start));
    }
    let n = toks.len();
    let fields = &analyses.fields();
    let cuts = fields.cuts().expect("a pattern this scans has a (?bytes:...) leaf, whose first bytes are its cuts");
    let mut matches = Vec::new();
    let (mut i, mut k) = (start, 0u32);
    while i < n {
        let found = if k == 0 {
            best_from(pattern, input, toks, n, i, 0, &analyses.absent, &analyses.regs, fields, |best| (best.pos(), best.inside))
        } else if holds_byte(&cuts, input[(toks[i].start + k) as usize]) {
            best_from(pattern, input, toks, n, i, k, &analyses.absent, &analyses.regs, fields, |best| (best.pos(), best.inside))
        } else {
            None
        };
        match found {
            Some((pos, inside)) => {
                matches.push(Span { start: toks[i].start + k, end: end_byte(toks, i, pos, inside) });
                (i, k) = (pos, inside);
            }
            None if k + 1 < toks[i].end - toks[i].start => k += 1,
            None => (i, k) = (i + 1, 0),
        }
    }
    matches
}

/// The longest match anchored at byte `k` of token `i`, read through `read`
/// from the state it ends in, or `None`: [`best_at`] where `k` is 0, the
/// token's first byte. Inside the token only a `(?bytes:...)` leaf reads from
/// the anchor; every other step refuses a state there.
#[allow(clippy::too_many_arguments)]
fn best_from<R>(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    n: usize,
    i: usize,
    k: u32,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
    read: impl FnOnce(&State) -> R,
) -> Option<R> {
    if k == 0 {
        return best_at(pattern, input, toks, n, i, absent, regs, fields, &mut 0, read);
    }
    let results = advance(pattern, input, toks, n, vec![inside_anchor(i, k)], absent, regs, fields);
    results
        .iter()
        .filter(|s| s.inside & PENDING == 0)
        .min_by(|a, b| preferred(a, b))
        .filter(|best| (best.pos(), best.inside) > (i, k))
        .map(read)
}

/// The state an attempt anchored at byte `k` inside token `i` starts from,
/// marked as a cut only a leaf goes on from, so a match that begins inside a
/// token begins with a leaf.
fn inside_anchor(i: usize, k: u32) -> State {
    State { at: token_index(i), inside: k | PENDING, env: empty_env(), rank: Rank::default(), hist: None }
}

/// The furthest byte any reading of `pattern` anchored at byte `k` of token
/// `i` ends at past the anchor, or `None` where none does: what
/// [`furthest_at`] answers for a pattern with a `(?bytes:...)` leaf.
#[allow(clippy::too_many_arguments)]
fn furthest_from(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    n: usize,
    i: usize,
    k: u32,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> Option<u32> {
    let on_space = k == 0 && toks[i].kind == TokenKind::Whitespace;
    if on_space && !fields.opens_on_space() {
        return None;
    }
    let results = if k == 0 {
        let opening = if on_space { Some(i as u32) } else { fields.opening };
        advance(pattern, input, toks, n, vec![State::start(i)], absent, regs, &Fields { opening, ..*fields })
    } else {
        advance(pattern, input, toks, n, vec![inside_anchor(i, k)], absent, regs, fields)
    };
    results
        .iter()
        .filter(|s| opens_where_asked(s, i, on_space) && s.inside & PENDING == 0 && (s.pos(), s.inside) > (i, k))
        .map(|s| end_byte(toks, i, s.pos(), s.inside))
        .max()
}

/// The byte a match anchored at token `i` ends at, where it ends at token
/// index `pos` and `inside` bytes into that token.
fn end_byte(toks: &[Token], i: usize, pos: usize, inside: u32) -> u32 {
    match inside {
        0 => match_end(toks, i, pos),
        inside => toks[pos].start + inside,
    }
}

/// Where a scan of a pattern with a `(?bytes:...)` leaf attempts a match that
/// starts at byte `start`, in the order it attempts them: each token starting
/// there, from its first byte, or else the token the byte is inside, from that
/// byte.
fn byte_anchors(toks: &[Token], start: usize) -> Vec<(usize, u32)> {
    let first = toks.partition_point(|t| t.start() < start);
    let at: Vec<(usize, u32)> = (first..toks.len()).take_while(|&j| toks[j].start() == start).map(|j| (j, 0)).collect();
    if !at.is_empty() {
        return at;
    }
    match first.checked_sub(1) {
        Some(i) if toks[i].end() > start => vec![(i, u32::try_from(start - toks[i].start()).expect("a token is under 4 GiB"))],
        Some(_before_it) => Vec::new(),
        None => Vec::new(),
    }
}

/// The longest match anchored at token index `i`, read through `read` from
/// the state it ends in, or `None` when nothing matches there. Whitespace
/// anchors return `None`, the selection pass querying only significant
/// positions, except for a pattern that can open on a `\{bytes:...}` atom.
#[allow(clippy::too_many_arguments)]
fn best_at<R>(
    pattern: &Pattern,
    input: &[u8],
    toks: &[Token],
    n: usize,
    i: usize,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
    advanced: &mut u64,
    read: impl FnOnce(&State) -> R,
) -> Option<R> {
    let on_space = toks[i].kind == TokenKind::Whitespace;
    if on_space && !fields.opens_on_space() {
        return None;
    }
    // The state vector, carried from the last attempt rather than built again.
    //
    // `advance` takes a vector by value and gives one back, and it is the same
    // allocation: the atom arm collects `State` into `State`, which reuses the
    // buffer it consumed. So one vector already serves a whole attempt - it was
    // just being built and dropped at each, which sampling put among the
    // largest allocating sites in a scan.
    //
    // Keeping it also keeps its capacity, so the doublings a fan-out needs
    // happen in the first few attempts instead of in every one.
    //
    // Taking it out leaves an empty vector behind, so an attempt that somehow
    // began inside another gets a fresh one rather than the outer attempt's
    // states, and whichever finishes last leaves a cleared vector for the next.
    let mut init = SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
    init.clear();
    let lent = init.capacity();
    init.push(State::start(i));
    let mut results = if on_space {
        advance(pattern, input, toks, n, init, absent, regs, &Fields { opening: Some(i as u32), ..*fields })
    } else {
        advance(pattern, input, toks, n, init, absent, regs, fields)
    };
    note_lent(lent, results.capacity());
    // Whether the state set survived at all, carried in a register the caller
    // owns and handed to the trace once per leaf. An attempt that comes back with
    // nothing died on the way in; one that comes back with states and still
    // answers `None` did the work and was refused by the `pos > i` filter
    // below. The two are the same row in a duration and different questions.
    *advanced += u64::from(!results.is_empty());
    // Best rank first, then longest. Rank orders the leftmost-first branches
    // that survived the whole pattern, so the preference is applied after the
    // continuation has pruned rather than before it has been consulted; length
    // breaks ties, which is the greedy reading every quantifier here takes.
    let answer = results
        .iter()
        .filter(|s| opens_where_asked(s, i, on_space) && s.inside & PENDING == 0)
        .min_by(|a, b| preferred(a, b))
        .filter(|best| best.pos() > i || best.inside > 0)
        .map(read);
    // Handed back emptied, so the next attempt on this thread pushes into a
    // buffer that is already there. Nothing read from it outlives this: `read`
    // takes a state by reference and returns a value of its own.
    results.clear();
    SCRATCH.with(|s| *s.borrow_mut() = results);
    answer
}

thread_local! {
    /// The state vector [`best_at`] lends to each attempt; see the note there.
    static SCRATCH: std::cell::RefCell<Vec<State>> =
        const { std::cell::RefCell::new(Vec::new()) };

    /// What the lent vector was worth, summed over the attempts this thread has
    /// made and reported once per leaf by [`count_starts`].
    ///
    /// Sampling the callers of a scan's allocations says the state vector
    /// growing is what is left to remove, and that its count rose as the
    /// attempts around it were made cheaper. Two capacities say why: the room
    /// the attempt was handed, and the room it gave back. A buffer that is
    /// carrying the work comes back with what the fan-out reached, so the
    /// second runs far ahead of the first and settles after a few attempts; one
    /// that is only riding along comes back the size of a result set while the
    /// vectors doing the work were grown and dropped inside.
    ///
    /// Summed rather than counted per borrow, because a lock per anchor over
    /// millions of anchors would price the watch above the thing it watches -
    /// the same reason the sweep's own counters are folded a leaf at a time.
    ///
    /// A borrow is not an attempt and the count must not be read as one.
    /// [`best_at`] is reached from the sweep and again from the capture pass
    /// that resolves each span's registers, the thread keeps its tally between
    /// leaves, and the capture pass runs outside any leaf - so a borrow made
    /// there lands in whichever leaf reports next, possibly of a later scan.
    /// What survives that is the ratio of the two capacities, which is a
    /// property of each borrow and not of how they were grouped.
    static LENT: std::cell::Cell<(u64, u64, u64)> = const { std::cell::Cell::new((0, 0, 0)) };

    /// How often the quantifier fixpoint goes round, and the slots of the
    /// vector each round hands to the body, summed the same way.
    ///
    /// Two vectors take turns as that one; see [`unroll`]. The slots show how
    /// far they grow.
    static UNROLLED: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };

    /// How often a preference path is extended, how often two are compared, and
    /// how long the extended ones are: the sum of their lengths, and how many
    /// have more than 4, 16 and 64 entries. A path of up to six entries is in
    /// the state itself, and a longer one takes an allocation for every seven.
    ///
    /// The trace adds up what each leaf reports, so the long paths are counted
    /// and their maximum is not: the sum of every leaf's maximum describes how
    /// the work was divided, and no path.
    static RANKED: std::cell::Cell<(u64, u64, u64, u64, u64, u64)> =
        const { std::cell::Cell::new((0, 0, 0, 0, 0, 0)) };
}

thread_local! {
    /// How many entries a quantifier fixpoint's seen-map had when it
    /// finished, and how often it had more than a few.
    ///
    /// The map is built once per call to [`unroll`] and a call is an anchor,
    /// so its size is what decides whether a map is the right structure there
    /// at all: a handful of entries is a linear scan's territory, and a scan
    /// over a slice already in hand allocates nothing.
    ///
    /// Counted in buckets rather than as a maximum, for the reason the
    /// preference paths are: the trace sums what it is handed, so a maximum
    /// through it becomes the sum of every leaf's maximum, which describes how
    /// the work was divided and not any one call.
    static FIXPOINT_MAP: std::cell::Cell<(u64, u64, u64, u64, u64, u64, u64)> =
        const { std::cell::Cell::new((0, 0, 0, 0, 0, 0, 0)) };
}

/// Record that a preference path was extended to `len` bytes.
fn note_extended(len: usize) {
    RANKED.with(|r| {
        let (extended, compared, sum, over4, over16, over64) = r.get();
        r.set((
            extended + 1,
            compared,
            sum + len as u64,
            over4 + u64::from(len > 4),
            over16 + u64::from(len > 16),
            over64 + u64::from(len > 64),
        ));
    });
}

/// Record that two preference paths were compared.
fn note_compared() {
    RANKED.with(|r| {
        let (extended, compared, sum, over4, over16, over64) = r.get();
        r.set((extended, compared + 1, sum, over4, over16, over64));
    });
}

/// Record that an attempt was handed `given` slots and gave `back` slots.
fn note_lent(given: usize, back: usize) {
    LENT.with(|l| {
        let (attempts, sum_given, sum_back) = l.get();
        l.set((attempts + 1, sum_given + given as u64, sum_back + back as u64));
    });
}

/// Record that a quantifier fixpoint finished with `entries` in its seen-map.
fn note_fixpoint_map(entries: usize) {
    FIXPOINT_MAP.with(|m| {
        let (calls, sum, over4, over16, over64, over256, over1024) = m.get();
        m.set((
            calls + 1,
            sum + entries as u64,
            over4 + u64::from(entries > 4),
            over16 + u64::from(entries > 16),
            over64 + u64::from(entries > 64),
            over256 + u64::from(entries > 256),
            over1024 + u64::from(entries > 1024),
        ));
    });
}

/// Record one iteration of a quantifier fixpoint, which handed a vector of
/// `slots` slots to the body.
fn note_unrolled(slots: usize) {
    UNROLLED.with(|u| {
        let (iterations, sum) = u.get();
        u.set((iterations + 1, sum + slots as u64));
    });
}

/// Hand this leaf's figures to the trace, each group that counted anything,
/// and zero them all for the next leaf.
fn report_lent() {
    let (attempts, given, back) = LENT.with(|l| l.replace((0, 0, 0)));
    if attempts > 0 {
        crate::trace::counted("the state vector: times it was borrowed", attempts);
        crate::trace::counted("the state vector: slots lent out", given);
        crate::trace::counted("the state vector: slots handed back", back);
    }

    let (iterations, slots) = UNROLLED.with(|u| u.replace((0, 0)));
    if iterations > 0 {
        crate::trace::counted("the quantifier fixpoint: iterations", iterations);
        crate::trace::counted("the quantifier fixpoint: slots handed to the body", slots);
    }

    let (calls, entries, over4, over16, over64, over256, over1024) =
        FIXPOINT_MAP.with(|m| m.replace((0, 0, 0, 0, 0, 0, 0)));
    if calls > 0 {
        crate::trace::counted("the fixpoint's seen-map: times one was built", calls);
        crate::trace::counted("the fixpoint's seen-map: entries they had", entries);
        crate::trace::counted("the fixpoint's seen-map: those past four entries", over4);
        crate::trace::counted("the fixpoint's seen-map: those past sixteen entries", over16);
        crate::trace::counted("the fixpoint's seen-map: those past sixty-four entries", over64);
        crate::trace::counted("the fixpoint's seen-map: those past two hundred and fifty-six", over256);
        crate::trace::counted("the fixpoint's seen-map: those past one thousand and twenty-four", over1024);
    }

    let (extended, compared, sum, over4, over16, over64) =
        RANKED.with(|r| r.replace((0, 0, 0, 0, 0, 0)));
    if extended == 0 && compared == 0 {
        return;
    }
    crate::trace::counted("the preference path: times one was extended", extended);
    crate::trace::counted("the preference path: times two were compared", compared);
    crate::trace::counted("the preference path: bytes those extensions produced", sum);
    crate::trace::counted("the preference path: extensions past four bytes", over4);
    crate::trace::counted("the preference path: extensions past sixteen bytes", over16);
    crate::trace::counted("the preference path: extensions past sixty-four bytes", over64);
}

/// Skip insignificant whitespace tokens, bounded by `end`.
fn skip_ws(toks: &[Token], mut pos: usize, end: usize) -> usize {
    while pos < end && toks[pos].kind == TokenKind::Whitespace {
        pos += 1;
    }
    pos
}

/// Advance the active state set by matching `pat`. `absent` carries the
/// guard literals a prefilter has proven are nowhere in the input, so a
/// guard requiring one fails with no positional scan.
#[allow(clippy::too_many_arguments)]
fn advance(
    pat: &Pattern,
    input: &[u8],
    toks: &[Token],
    end: usize,
    states: Vec<State>,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> Vec<State> {
    match pat {
        Pattern::Empty => states,
        // Every entry that takes a pattern answers a raw search with
        // `byte_search` before any token engine runs, and only a whole pattern
        // is one, so reaching it here is a routing fault.
        Pattern::Raw(_) => unreachable!("a raw search is answered by byte_search before the set engine runs"),
        // A pattern with a `(?bytes:...)` leaf reads the parts its edges cut
        // tokens into as well as whole tokens.
        Pattern::Atom(a) => match fields.cuts() {
            Some(cuts) => {
                let mut out = Vec::new();
                for s in &states {
                    match_atom_parts(a, input, toks, end, s, regs, fields, &cuts, &mut out);
                }
                dedup(out)
            }
            None => states
                .into_iter()
                .filter_map(|s| match_atom(a, input, toks, end, &s, regs, fields))
                .collect(),
        },
        Pattern::Concat(parts) => {
            // Every arm of this function maps the set it is given forward -
            // filtering it, walking it, or handing it on - so an empty set in
            // is an empty set out, whatever the pattern. A concatenation whose
            // set has emptied therefore has its answer already, and the parts
            // after it would each be dispatched to do nothing.
            //
            // It is worth the check because most anchors fail: 86% of the
            // attempts a scan makes die on the way in, and a pattern of several
            // parts dies at one of them rather than at the last.
            let mut acc = states;
            for p in parts {
                if acc.is_empty() {
                    break;
                }
                acc = advance(p, input, toks, end, acc, absent, regs, fields);
            }
            acc
        }
        Pattern::Alt(parts, mode) => {
            alt(parts, *mode, input, toks, end, states, absent, regs, fields)
        }
        // An optional is a repetition bounded at one, so it ranks the same way
        // rather than through a second rule.
        Pattern::Opt(p, g) => {
            repeat(p, (0, Some(1)), *g, input, toks, end, states, absent, regs, fields)
        }
        Pattern::Star(p, g) => star(p, *g, input, toks, end, states, absent, regs, fields),
        Pattern::Plus(p, g) => {
            let once = advance(p, input, toks, end, states, absent, regs, fields);
            star(p, *g, input, toks, end, once, absent, regs, fields)
        }
        Pattern::Repeat(p, m, n, g) => {
            repeat(p, (*m, *n), *g, input, toks, end, states, absent, regs, fields)
        }
        // Atomic keeps only the length the body itself preferred. Every
        // derivation is already ranked, so the cut is taking the best one and
        // dropping the rest - the alternatives never reach what follows, and
        // an atom that needed one of them finds nothing to take.
        //
        // Each start is cut on its own. Collapsing the whole set to one state
        // would instead pick a single winner across unrelated starting
        // positions, which is a different and wrong thing: a scan explores
        // several starts at once here.
        Pattern::Atomic(p) => {
            // A single start is its own cut: with no second start to keep
            // separate, cutting the set and cutting each start are one
            // operation, so the set goes through unchanged. A scan anchors one
            // state at a time, which is what makes this the usual arrival.
            if states.len() == 1 {
                let mut out = advance(p, input, toks, end, states, absent, regs, fields);
                // The cut keeps one derivation, and that derivation is already
                // in the vector the body returned: moving it to the front and
                // dropping the rest answers with the allocation the body made
                // rather than with a second one with a copy of it.
                match best_index(&out) {
                    Some(at) => {
                        out.swap(0, at);
                        out.truncate(1);
                    }
                    None => out.clear(),
                }
                return out;
            }
            let mut kept = Vec::with_capacity(states.len());
            for s in states {
                let out = advance(p, input, toks, end, vec![s], absent, regs, fields);
                kept.extend(out.into_iter().min_by(preferred));
            }
            dedup(kept)
        }
        Pattern::Bind(name, _, p) => bind(name, p, input, toks, end, states, absent, regs, fields),
        Pattern::Balanced(kind, p) => balanced(*kind, p, input, toks, end, on_token_edges(states, fields), absent, regs, fields),
        Pattern::Guard(lit, neg) => guard(lit, *neg, input, toks, end, states, absent),
        Pattern::Assert(inner, neg, look) => {
            assert_zero_width(inner, *neg, look.clone(), input, toks, end, states, absent, regs, fields)
        }
        Pattern::Field(k, inner) => field_match(*k, inner, input, toks, end, states, absent, regs, fields),
        Pattern::Anchor(kind) => anchor(kind, input, toks, end, states, fields),
        Pattern::Within(atoms, k) => {
            // `out` is the step's answer and leaves with it, so it is built
            // here where the scratch is carried: `dedup` hands the caller
            // either this vector or one it builds from it.
            let mut out = Vec::new();
            let mut scratch = EDITS.with(|e| std::mem::take(&mut *e.borrow_mut()));
            for s in on_token_edges(states, fields) {
                within_edits_of(
                    atoms,
                    *k,
                    input,
                    toks,
                    end,
                    &s,
                    regs,
                    fields,
                    &mut scratch,
                    &mut out,
                );
            }
            EDITS.with(|e| *e.borrow_mut() = scratch);
            dedup(out)
        }
        Pattern::ByteSpan(span) => {
            let mut out = Vec::new();
            for s in &states {
                span_ends(span, input, toks, end, s, regs, fields, &mut |r, _taken| out.push(r));
            }
            dedup(out)
        }
    }
}

/// Hands `offered` a state for every token edge a `\{bytes:...}` atom reaches
/// from `s`, with the bytes its reading took: first the readings that start on
/// the whitespace token at the state's position, if one is there, then those
/// that start on the next significant token, each start's in the order the
/// pattern prefers them. That order is the states' rank, so what follows the
/// atom chooses among them as it chooses among an alternation's branches.
///
/// An empty reading leaves the state where it was, taking no token. The span
/// reads no further than the token bounds stop, and its assertions read the
/// whole input.
#[allow(clippy::too_many_arguments)]
#[cold]
#[inline(never)]
fn span_ends(
    span: &crate::byte_search::ByteSpan,
    input: &[u8],
    toks: &[Token],
    end: usize,
    s: &State,
    regs: &[String],
    fields: &Fields<'_>,
    offered: &mut dyn FnMut(State, (usize, usize)),
) {
    // A `\{bytes:...}` reading starts at a token's first byte, so a state a
    // `(?bytes:...)` leaf left inside a token goes on only through another one.
    if s.inside != 0 && !span.any_byte() {
        return;
    }
    let limit = toks.get(end).map_or(input.len(), Token::start);
    let next = skip_ws(toks, s.pos(), end);
    let edges = fields.spans.map_or(&[][..], |spans| spans.ends.as_slice());
    let any_byte = span.any_byte();
    let mut place = 0;
    // A state a leaf left inside a token starts the next leaf at that byte,
    // where no whitespace token can come first.
    let firsts = if s.inside != 0 { [Some(s.pos()), None] } else { [Some(s.pos()), (next != s.pos()).then_some(next)] };
    for first in firsts.into_iter().flatten() {
        let from = match first < end {
            true if first == s.pos() => toks[first].start() + (s.inside & !PENDING) as usize,
            true => toks[first].start(),
            false => limit,
        };
        // A `(?bytes:...)` reading stops at any byte, at a token's edge or
        // inside a token; a `\{bytes:...}` reading at a token's edge.
        let mut seen = edges.partition_point(|&e| (e as usize) < from);
        let mut edge = |at: usize| {
            if any_byte {
                return true;
            }
            while seen < edges.len() && (edges[seen] as usize) < at {
                seen += 1;
            }
            at == from || edges.get(seen).is_some_and(|&e| e as usize == at)
        };
        let ends = span.ends_from(input, from, limit, &mut edge);
        if let (Some(spans), Some(above)) = (fields.spans, ends.open) {
            spans.mark_open(&s.rank.extended_by(&PlaceCode::of(place + above)), s, Some(first));
        }
        for reading in ends.reached {
            // A reading ends at the first byte of the first token starting at
            // or past its end, or inside the token before that one.
            // A leaf that starts at a cut a token atom left settles it, as an
            // empty reading too: the token is cut at the leaf's edge.
            let (pos, inside) = if reading.end == from {
                (s.pos(), s.inside & !PENDING)
            } else {
                let past = first + toks[first..end].partition_point(|t| t.start() < reading.end);
                match toks.get(past.wrapping_sub(1)) {
                    Some(t) if past > first && t.end() > reading.end => {
                        (past - 1, u32::try_from(reading.end - t.start()).expect("a token is under 4 GiB"))
                    }
                    Some(_at_its_edge) => (past, 0),
                    None => (past, 0),
                }
            };
            let rank = s.rank.extended_by(&PlaceCode::of(place));
            place += 1;
            let mut state = State { at: token_index(pos), inside, env: s.env.clone(), rank, hist: s.hist.clone() };
            for (name, taken) in span.bound_in(&reading) {
                write_register(&mut state, name, taken, regs, fields);
            }
            if fields.opening.is_some_and(|token| token as usize == first) && reading.end > from {
                Rc::make_mut(&mut state.env).insert(OPENED, (from, from));
            }
            offered(state, (from, reading.end));
        }
    }
}

/// Append every run of tokens from `s` within `k` token edits of `atoms` to
/// `out`, as one state per run length, preferring fewer edits and then the
/// longer run.
///
/// The walk is the Levenshtein table with the atoms down one side and the
/// tokens along the other: a cell is one atom tested against one token, a
/// step down is an atom the run lacks, a step right a token it has extra, and
/// a step diagonal a match or a substitution. Only the band `k` wide either
/// side of the diagonal can have a cost at or under `k`, so the work is the
/// atom count times `2k + 1` however long the input is.
///
/// Every alignment the last row admits is offered rather than one, because a
/// run that costs more can be the one the rest of the pattern needs - the
/// same reason an alternation offers every branch. The rank is the edit cost
/// then the run's shortfall, so a state that spent fewer edits, and among
/// those the one reaching furthest, is preferred.
///
/// Where two alignments cost the same the diagonal wins, so an atom that
/// could match the token beside it is recorded as having matched it. Several
/// minimum-cost alignments can exist and a register binds what the one taken
/// gave it.
#[allow(clippy::too_many_arguments)]
fn within_edits_of(
    atoms: &[crate::ast::EditAtom],
    k: u8,
    input: &[u8],
    toks: &[Token],
    end: usize,
    s: &State,
    regs: &[String],
    fields: &Fields<'_>,
    scratch: &mut EditScratch,
    out: &mut Vec<State>,
) {
    let k = usize::from(k);
    let m = atoms.len();
    if m == 0 {
        return;
    }
    // The significant tokens the run could reach, at most `m + k` of them.
    let run = &mut scratch.run;
    run.clear();
    let mut p = skip_ws(toks, s.pos(), end);
    while run.len() < m + k && p < end {
        run.push(p);
        p = skip_ws(toks, p + 1, end);
    }
    let n = run.len();
    if n < m + k {
        ran_off(fields.spans, toks, end, s, None);
    }
    // Cost, and the step that reached it, for every cell of the table. A cell
    // records where it came from rather than the alignment that reached it, so
    // the walk writes two words per cell where carrying the alignment forward
    // copied a vector of every atom's token into each one.
    let past = k + 1;
    let w = n + 1;
    let table = &mut scratch.table;
    table.clear();
    table.resize((m + 1) * w, (past, Step::Start));
    // The first row, where no atom has been consumed yet: reaching token `j`
    // costs the `j` tokens skipped to get there, and past `k` it is out of
    // budget.
    for (j, cell) in table.iter_mut().take(w).enumerate() {
        cell.0 = if j <= k { j } else { past };
    }
    for i in 1..=m {
        let lo = i.saturating_sub(k);
        let hi = (i + k).min(n);
        if lo == 0 {
            table[i * w] = (i, Step::AtomDeleted);
        }
        for j in lo.max(1)..=hi {
            let matched = atom_test(&atoms[i - 1].atom, input, toks, run[j - 1], s, regs, fields);
            let diagonal = table[(i - 1) * w + j - 1].0 + usize::from(!matched);
            let atom_deleted = table[(i - 1) * w + j].0 + 1;
            let token_extra = table[i * w + j - 1].0 + 1;
            let cost = diagonal.min(atom_deleted).min(token_extra);
            if cost > k {
                continue;
            }
            // The diagonal wins a tie, so an atom that matched its token is
            // recorded as having matched it rather than deleted beside an
            // equally cheap insertion.
            let step = if cost == diagonal {
                if matched { Step::Matched } else { Step::Substituted }
            } else if cost == atom_deleted {
                Step::AtomDeleted
            } else {
                Step::TokenExtra
            };
            table[i * w + j] = (cost, step);
        }
    }
    // The run must hold at least one token, so the empty alignment is never
    // offered even where every atom could be deleted.
    let taken = &mut scratch.taken;
    taken.clear();
    taken.resize(m, None);
    for j in 1..=n {
        let cost = table[m * w + j].0;
        if cost > k {
            continue;
        }
        // The path back to row zero is the alignment: each step says which cell
        // it came from, and a step that matched names the token its atom took.
        taken.iter_mut().for_each(|t| *t = None);
        let (mut i, mut col) = (m, j);
        while i > 0 {
            match table[i * w + col].1 {
                Step::Matched => {
                    taken[i - 1] = Some(run[col - 1]);
                    i -= 1;
                    col -= 1;
                }
                Step::Substituted => {
                    i -= 1;
                    col -= 1;
                }
                Step::AtomDeleted => i -= 1,
                Step::TokenExtra => col -= 1,
                // Row zero alone starts an alignment, and every cell a path
                // reaches was written with the step that reached it.
                Step::Start => {
                    debug_assert!(false, "an alignment stepped through an unreached cell");
                    break;
                }
            }
        }
        let mut env = s.env.clone();
        for (e, at) in atoms.iter().zip(taken.iter()) {
            if let (Some((name, _)), Some(at)) = (&e.bind, at)
                && let Some(id) = reg_id(regs, name)
            {
                let span = (toks[*at].start(), toks[*at].end());
                Rc::make_mut(&mut env).insert(id, span);
            }
        }
        // Fewer edits first, then the longer run.
        let rank = s.rank.extended_by(&PlaceCode::of(cost)).extended_by(&PlaceCode::of(n - j));
        let mut state = State { at: token_index(run[j - 1] + 1), inside: 0, env, rank, hist: s.hist.clone() };
        for (e, at) in atoms.iter().zip(taken.iter()) {
            if let (Atom::BoundBytes(bound), Some(at)) = (&e.atom, at) {
                bind_parts(bound, input, toks, *at, regs, fields, &mut state);
            }
        }
        out.push(state);
    }
}

/// Which cell an alignment stepped from, so the tokens an endpoint's atoms took
/// are walked back out of the cost table.
#[derive(Clone, Copy)]
enum Step {
    /// Row zero, where an alignment begins, and the state of a cell no
    /// alignment reached.
    Start,
    /// From the cell up and left, the atom matching its token.
    Matched,
    /// From the cell up and left, the atom standing in for its token.
    Substituted,
    /// From the cell above: an atom the run lacks.
    AtomDeleted,
    /// From the cell to the left: a token the run has spare.
    TokenExtra,
}

/// The buffers the edit-distance walk runs in: the run of tokens it reads, its
/// cost table, and the tokens one alignment took. The walk runs once per state,
/// so each of these is an allocation per state otherwise.
///
/// Each field is cleared where the walk reaches it, so a scratch carries no
/// meaning between uses and one arriving full is the same as one arriving
/// empty.
#[derive(Default)]
struct EditScratch {
    run: Vec<usize>,
    table: Vec<(usize, Step)>,
    taken: Vec<Option<usize>>,
}

impl EditScratch {
    /// An empty scratch, with no capacity until a walk asks for some.
    const fn new() -> Self {
        Self { run: Vec::new(), table: Vec::new(), taken: Vec::new() }
    }
}

thread_local! {
    /// The scratch an edit-distance walk runs in, kept past the call that
    /// filled it; see [`EditScratch`].
    ///
    /// A `Within` pattern builds one scratch per step, and a scan steps once
    /// per anchor, so its three vectors reached the heap once per anchor each -
    /// the largest single source of allocation a scan has. Kept here they
    /// reach a capacity the corpus needs and stop asking for more.
    ///
    /// Taking it out leaves an empty scratch behind, so a `Within` reached
    /// from inside another gets its own rather than the outer walk's table.
    static EDITS: std::cell::RefCell<EditScratch> =
        const { std::cell::RefCell::new(EditScratch::new()) };
}

/// Filter the reachable set to states whose next significant token is at a
/// boundary in a precomputed axis field. Zero-width: a surviving state keeps
/// its position (the anchor consumes no token), so a following atom matches
/// from the same position. `@seam` keeps a state whose token starts at a seam
/// cut - the predictive-segmentation boundary the set engine built once.
/// Is token `p` the first significant token of its line, or of the input?
///
/// Significance skips whitespace, so an indented token still leads its
/// line. Scans back from the token start over whitespace only: reaching
/// the start of input, or a newline, means nothing precedes it on this
/// line.
fn leads_its_line(input: &[u8], start: usize) -> bool {
    let mut i = start;
    while i > 0 {
        let b = input[i - 1];
        if b == b'\n' {
            return true;
        }
        if !b.is_ascii_whitespace() {
            return false;
        }
        i -= 1;
    }
    true
}

/// Is token `p` the last significant token of its line, or of the input?
/// The mirror of [`leads_its_line`], scanning forward from the token end.
fn ends_its_line(input: &[u8], end: usize) -> bool {
    let mut i = end;
    while i < input.len() {
        let b = input[i];
        if b == b'\n' {
            return true;
        }
        if !b.is_ascii_whitespace() {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether a positional anchor matches at token index `p`.
///
/// These four read the input either side of a token, so they are functions of
/// the tokens, the bytes and the position, with no precomputed field behind
/// them. Both engines call this, which is what keeps them from drifting: the
/// single-pass engine evaluates it as an epsilon instruction and the set
/// engine as a filter over the reachable set, and neither has its own copy of
/// the predicate.
///
/// The property anchors (`@seam` and the rest) are not here. Each reads a
/// field built once per scan, which only the set engine carries.
pub(crate) fn positional_anchor_matches(
    kind: &crate::ast::AnchorKind,
    input: &[u8],
    toks: &[Token],
    p: usize,
) -> bool {
    let t = &toks[p];
    anchor_matches_at(
        kind,
        input,
        t.start(),
        t.end(),
        !toks[..p].iter().any(Token::is_significant),
        !toks[p + 1..].iter().any(Token::is_significant),
    )
}

/// [`positional_anchor_matches`] of a token given by its byte span alone, with
/// whether it is the first significant token of the input and whether it is
/// the last: what a stream that has only the significant tokens can say.
pub(crate) fn anchor_matches_at(
    kind: &crate::ast::AnchorKind,
    input: &[u8],
    start: usize,
    end: usize,
    first: bool,
    last: bool,
) -> bool {
    use crate::ast::AnchorKind;
    match kind {
        AnchorKind::LineStart => leads_its_line(input, start),
        AnchorKind::LineEnd => ends_its_line(input, end),
        AnchorKind::InputStart => first,
        AnchorKind::InputEnd => last,
        // `\G` constrains which match a scan may keep, not which tokens a
        // match may take, so it is an epsilon here and the non-overlapping
        // selection applies it. A match attempt in isolation has no previous
        // match to abut.
        AnchorKind::Resume => true,
        // `\K` moves the reported start rather than testing the position, and
        // the parser refuses it on any pattern that reaches the set engine,
        // so it consumes nothing and asserts nothing wherever it is seen.
        AnchorKind::ResetStart => true,
        _ => false,
    }
}

/// Whether the pair field's `reading` at the token starting at byte `start`
/// satisfies `cmp` against `level`. Strain is read at the unit containing that
/// byte; the binding of the cut before a unit is read only where a unit starts
/// there. The first unit reads neither, so no reading matches there. A
/// percentile is of this input's readings at the grain.
fn gravity_matches(
    r: &crate::gravity::Readings,
    reading: crate::ast::GravityReading,
    cmp: crate::ast::Cmp,
    level: crate::ast::Level,
    start: usize,
) -> bool {
    use crate::ast::{GravityReading, Level};
    let unit = match reading {
        GravityReading::Strain => r.unit_at(start),
        GravityReading::Bound => r.unit_starting_at(start),
    };
    let Some(u) = unit else { return false };
    let value = match reading {
        GravityReading::Strain => r.strain[u],
        GravityReading::Bound => r.binding[u],
    };
    let Some(value) = value else { return false };
    let bar = match (level, reading) {
        (Level::Bits(v), _) => Some(v.get()),
        (Level::Percentile(q), GravityReading::Strain) => r.strain_percentile(q.get()).map(f64::from),
        (Level::Percentile(q), GravityReading::Bound) => r.binding_percentile(q.get()).map(f64::from),
    };
    bar.is_some_and(|b| cmp.holds(f64::from(value).total_cmp(&b)))
}

fn anchor(
    kind: &crate::ast::AnchorKind,
    input: &[u8],
    toks: &[Token],
    end: usize,
    states: Vec<State>,
    fields: &Fields<'_>,
) -> Vec<State> {
    use crate::ast::AnchorKind;
    states
        .into_iter()
        .filter(|s| {
            // Inside a token, where a `(?bytes:...)` leaf cut it, a line's start
            // or end is true only next to a line feed in the token.
            if s.inside & !PENDING != 0 {
                let at = toks[s.pos()].start() + (s.inside & !PENDING) as usize;
                return match kind {
                    AnchorKind::LineStart => input.get(at.wrapping_sub(1)) == Some(&b'\n'),
                    AnchorKind::LineEnd => input.get(at) == Some(&b'\n'),
                    _token_anchor => false,
                };
            }
            let p = skip_ws(toks, s.pos(), end);
            if p >= end {
                ran_off(fields.spans, toks, end, s, Some(s.pos()));
                return false;
            }
            match kind {
                // The positional four share one predicate with the
                // single-pass engine, so the two cannot drift.
                AnchorKind::LineStart
                | AnchorKind::LineEnd
                | AnchorKind::InputStart
                | AnchorKind::InputEnd
                | AnchorKind::Resume => positional_anchor_matches(kind, input, toks, p),
                // The cut offsets are ascending, so a binary search resolves
                // membership in O(log n).
                // Each grain and cut reads its own cut set, and only the grains
                // a pattern names are segmented at all. The cuts are ascending
                // byte offsets whatever stream produced them, so one lookup
                // shape serves all three.
                AnchorKind::Seam(grain, cut) => cuts_for(fields.seams, *grain, *cut)
                    .is_some_and(|c| c.binary_search(&toks[p].start()).is_ok()),
                // A reading of the pair field at the unit containing this
                // token's start, compared against the input's own percentile
                // or bits.
                AnchorKind::Gravity(reading, grain, cmp, level) => fields.gravity[grain_slot(*grain)]
                    .is_some_and(|r| gravity_matches(r, *reading, *cmp, *level, toks[p].start())),
                // The unit's type is the example's, or shares its placed class.
                AnchorKind::Kin(grain, example) => fields.gravity[grain_slot(*grain)].is_some_and(|r| {
                    let named = fields
                        .kin
                        .iter()
                        .find(|(g, x, _)| g == grain && x == example)
                        .and_then(|(_, _, t)| *t);
                    match (named, r.unit_at(toks[p].start())) {
                        (Some(want), Some(unit)) => r.kin(r.type_of(unit), want),
                        (None, _) | (_, None) => false,
                    }
                }),
                // The token is at least `min` brackets deep.
                AnchorKind::Nested(min) => fields.depths.is_some_and(|d| d[p] >= *min),
                // The token's span contains a contested (vantage-dependent)
                // point: the first contested offset at or after the token start
                // is still before the token end.
                AnchorKind::Ambiguous(grain, cut) => cuts_for(fields.contested, *grain, *cut).is_some_and(|c| {
                    let i = c.partition_point(|&x| x < toks[p].start());
                    c.get(i).is_some_and(|&x| x < toks[p].end())
                }),
                // Echo-axis anchors: the frames are index-aligned with the
                // token stream, so each is a rung lookup and an O(1) index.
                AnchorKind::Novel => echo_at(fields.echo, crate::orbit::OrbitGroup::Identity)
                    .is_some_and(|f| f.frames.get(p).is_some_and(crate::echo::EchoFrame::novel)),
                AnchorKind::Echoed => echo_at(fields.echo, crate::orbit::OrbitGroup::Identity)
                    .is_some_and(|f| f.frames.get(p).is_some_and(crate::echo::EchoFrame::echoed)),
                AnchorKind::Echo(pred, group) => echo_at(fields.echo, *group)
                    .and_then(|f| f.frames.get(p))
                    .is_some_and(|fr| echo_pred_matches(pred, fr)),
                // How this timestamp compares with the one before it,
                // read once per scan into a table the anchor indexes.
                AnchorKind::Order(want) => fields
                    .order
                    .and_then(|o| o.get(p).copied())
                    .flatten()
                    .is_some_and(|forward| forward == (*want == crate::ast::TimeOrder::Asc)),
                // Whether this token's line has a template rarer
                // than the cut, over templates mined once per scan.
                AnchorKind::Rare(cut) => {
                    fields.templates.is_some_and(|m| m.token_is_rare(p, *cut))
                }
                // Whether this token's content occurs in the second input,
                // from a table keyed once per scan at the anchor's rung; a
                // token the echo axis does not key is true for neither reading.
                AnchorKind::Joined { other, recurs, group } => fields
                    .joins
                    .iter()
                    .find(|j| std::sync::Arc::ptr_eq(&j.other, other) && j.group == *group)
                    .and_then(|j| j.recurs.get(p).copied().flatten())
                    .is_some_and(|in_other| in_other == *recurs),
                // The parser refuses `\K` on any pattern that reaches this
                // engine, since there is no match-start slot here to move.
                AnchorKind::ResetStart => true,
                // The upper-grain window: is this token where a construct
                // begins, and what is the construct it is in. Both are O(1)
                // lookups into a table built once for the scan.
                AnchorKind::SuperStart => fields.supers.is_some_and(|s| s.starts_any(p)),
                // The superpixel is a unit at every pixel; every other role
                // belongs to a unit of the partition or of a layer.
                AnchorKind::SuperRole(crate::supertoken::Role::Patch) => pixel_place(fields.layout, &toks[p]).is_some(),
                AnchorKind::SuperRole(want) => fields.supers.is_some_and(|s| s.holding(p).any(|h| h.unit.role == *want)),
                AnchorKind::SuperRun(crate::supertoken::Role::Patch, body) => {
                    pixel_place(fields.layout, &toks[p]).is_some_and(|(layout, place)| {
                        crate::pixels::patch(input, layout, place.x, place.y).is_some_and(|patch| patch_body_matches(body, &patch))
                    })
                }
                AnchorKind::SuperRun(want, body) => fields.supers.is_some_and(|s| {
                    s.holding(p).any(|h| h.unit.role == *want && unit_body_matches(body, h.unit, &h.fold, fields.layout, fields.rows))
                }),
                // The first sample of a frame of the stream's layout.
                AnchorKind::FrameStart => {
                    matches!(toks[p].kind, crate::token::TokenKind::Sample(_))
                        && fields.layout.and_then(|l| l.samples()).is_some_and(|l| l.place(toks[p].start()).channel == 0)
                }
                // The first pixel of a row of the image's layout, or the
                // first atom of a row of the bit cut's grid.
                AnchorKind::RowStart => pixel_place(fields.layout, &toks[p]).is_some_and(|(_, place)| place.x == 0) || crate::bits::row_start(fields.layout, &toks[p]),
                // The largest channel step from the pixel before this one in
                // its row; a row's first pixel is not an edge.
                AnchorKind::Edge(cmp, k) => pixel_place(fields.layout, &toks[p]).is_some_and(|(layout, place)| {
                    place.x > 0
                        && layout.pixel(input, place.x - 1, place.y).is_some_and(|before| {
                            layout.form.step(before, &input[toks[p].span()]).is_some_and(|step| cmp.holds(step.cmp(k)))
                        })
                }),
                // The token's phase of the dominant token-kind period, read
                // from the related context; a stream with no period has no
                // phase.
                AnchorKind::Phase(k) => {
                    fields.relation.is_some_and(|r| r.phase_of.get(p) == Some(k))
                }
                // The token's column of a named period, where it is live.
                AnchorKind::PhaseIn(k, period) => fields.bands.is_some_and(|b| b.at(p, *k, *period)),
            }
        })
        .collect()
}

fn match_atom(
    a: &Atom,
    input: &[u8],
    toks: &[Token],
    end: usize,
    s: &State,
    regs: &[String],
    fields: &Fields<'_>,
) -> Option<State> {
    // A token atom reads a token from its first byte, so a state a byte
    // span left inside a token goes on only through another byte span.
    if s.inside != 0 {
        return None;
    }
    let p = atom_token(a, toks, end, s);
    if p >= end {
        ran_off(fields.spans, toks, end, s, None);
        return None;
    }
    // A unit atom takes the whole supertoken opening at this token, of the
    // partition or of a layer, and lands on the first token past it. Where
    // units of the role nest and open at one token, as an array whose first
    // value is an array does, the outermost whose body matches is taken.
    if let Atom::Unit(role, pred) = a {
        let supers = fields.supers?;
        let outer = supers
            .holding(p)
            .filter(|h| h.opens && h.unit.role == *role)
            .filter(|h| pred.matches_unit(&h.fold, input, h.unit.start, h.unit.end, fields.rows, fields.layout))
            .max_by_key(|h| h.unit.end - h.unit.start)?;
        let next = toks.partition_point(|t| t.start() < outer.unit.end).max(p + 1).min(end);
        return Some(State { at: token_index(next), inside: 0, env: s.env.clone(), rank: s.rank.clone(), hist: s.hist.clone() });
    }
    // A text of several tokens takes all of them.
    if let Atom::Text(text, group) = a {
        return match text_at(text, *group, input, toks, (p, 0), end) {
            TextAt::Whole(next) => {
                Some(State { at: token_index(next), inside: 0, env: s.env.clone(), rank: s.rank.clone(), hist: s.hist.clone() })
            }
            TextAt::Start => {
                ran_off(fields.spans, toks, end, s, None);
                None
            }
            TextAt::Cut(..) | TextAt::Other => None,
        };
    }
    let ok = atom_test(a, input, toks, p, s, regs, fields);
    if ok {
        // Over a reading whose heads hold the words inside them, an atom that
        // takes a head takes the value whole, and the next atom reads the token
        // after the value rather than the first word inside it.
        let next = if fields.nests { past_contained(toks, p, end) } else { p + 1 };
        let mut state = State { at: token_index(next), inside: 0, env: s.env.clone(), rank: s.rank.clone(), hist: s.hist.clone() };
        if let Atom::BoundBytes(bound) = a {
            bind_parts(bound, input, toks, p, regs, fields, &mut state);
        }
        Some(state)
    } else {
        None
    }
}

/// The bit of [`State::inside`] that marks a cut a token atom made by taking
/// the first part of a token: only a `(?bytes:...)` leaf goes on from there,
/// so a token is cut only at a leaf's edge.
const PENDING: u32 = 1 << 31;

/// Appends to `out` every state token atom `a` reaches from `s` in a pattern
/// with a `(?bytes:...)` leaf, whose edges cut tokens into parts: the whole
/// token, and each first part of it that ends before a byte in `cuts`, which
/// only a leaf goes on from; at a cut a leaf made inside a token, the rest of
/// the token, and each part of it up to a byte in `cuts`.
///
/// A part keeps its token's kind, so a part of a version is never a number,
/// and the atom reads the part's own bytes for its text and value.
#[allow(clippy::too_many_arguments)]
fn match_atom_parts(
    a: &Atom,
    input: &[u8],
    toks: &[Token],
    end: usize,
    s: &State,
    regs: &[String],
    fields: &Fields<'_>,
    cuts: &[u64; 4],
    out: &mut Vec<State>,
) {
    if s.inside & PENDING != 0 {
        return;
    }
    let at = |pos: usize, inside: u32| State { at: token_index(pos), inside, env: s.env.clone(), rank: s.rank.clone(), hist: s.hist.clone() };
    // The tokens of a text can be cut before the first and inside the last.
    if let Atom::Text(text, group) = a {
        let first = if s.inside == 0 { atom_token(a, toks, end, s) } else { s.pos() };
        if first >= end {
            ran_off(fields.spans, toks, end, s, None);
            return;
        }
        match text_at(text, *group, input, toks, (first, s.inside), end) {
            TextAt::Whole(next) => out.push(at(next, 0)),
            TextAt::Cut(token, bytes) if holds_byte(cuts, input[(toks[token].start + bytes) as usize]) => out.push(at(token, bytes | PENDING)),
            TextAt::Start => ran_off(fields.spans, toks, end, s, None),
            TextAt::Cut(..) | TextAt::Other => {}
        }
        return;
    }
    if s.inside == 0 {
        if let Some(whole) = match_atom(a, input, toks, end, s, regs, fields) {
            out.push(whole);
        }
        let p = atom_token(a, toks, end, s);
        if p >= end || matches!(a, Atom::Unit(..)) {
            return;
        }
        let t = &toks[p];
        for k in 1..t.end - t.start {
            if holds_byte(cuts, input[(t.start + k) as usize]) && part_matches(a, input, toks, p, t.start, t.start + k, s, regs, fields) {
                out.push(at(p, k | PENDING));
            }
        }
        return;
    }
    if s.pos() >= end || matches!(a, Atom::Unit(..)) {
        return;
    }
    let t = &toks[s.pos()];
    let from = t.start + s.inside;
    if part_matches(a, input, toks, s.pos(), from, t.end, s, regs, fields) {
        out.push(at(s.pos() + 1, 0));
    }
    for k in s.inside + 1..t.end - t.start {
        if holds_byte(cuts, input[(t.start + k) as usize]) && part_matches(a, input, toks, s.pos(), from, t.start + k, s, regs, fields) {
            out.push(at(s.pos(), k | PENDING));
        }
    }
}

/// Whether atom `a` takes the bytes from `start` to `stop` of the token at
/// index `p`, read as a part of it: of the token's kind, with those bytes for
/// its text.
#[allow(clippy::too_many_arguments)]
fn part_matches(a: &Atom, input: &[u8], toks: &[Token], p: usize, start: u32, stop: u32, s: &State, regs: &[String], fields: &Fields<'_>) -> bool {
    let part = Token { kind: toks[p].kind, start, end: stop, mate_plus_one: None };
    atom_test_on(a, input, toks, p, &part, s, regs, fields)
}

/// The index of the token atom `a` reads from state `s`. Whitespace is
/// insignificant between atoms, so it is the first significant token at or
/// after the state's position, except for an atom that asks for whitespace
/// (`\S`, or the `\s` byte class), which must see the token the skip would
/// jump over.
fn atom_token(a: &Atom, toks: &[Token], end: usize, s: &State) -> usize {
    let wants_ws = matches!(a, Atom::Kind(TokenKind::Whitespace) | Atom::Byte(crate::ast::ByteClass::Space));
    if wants_ws { s.pos() } else { skip_ws(toks, s.pos(), end) }
}

/// The index of the first token at or after `toks[p]`'s end, bounded by `end`:
/// the token after `toks[p]` and after every token inside it. A token contains
/// the tokens that start inside it, as a string's head contains the words
/// inside it, and a token that contains none is followed by the next.
fn past_contained(toks: &[Token], p: usize, end: usize) -> usize {
    let close = toks[p].end;
    let mut next = p + 1;
    while next < end && toks[next].start < close {
        next += 1;
    }
    next
}

/// Whether the token at index `p` satisfies an atom, with no position
/// advance.
///
/// Separated from [`match_atom`] so a class can test its members against the
/// same token: membership recurses here, and every atom the language has is a
/// possible member for free.
fn atom_test(
    a: &Atom,
    input: &[u8],
    toks: &[Token],
    p: usize,
    s: &State,
    regs: &[String],
    fields: &Fields<'_>,
) -> bool {
    atom_test_on(a, input, toks, p, &toks[p], s, regs, fields)
}

/// Whether `t`, the token at index `p` or a part of it a `(?bytes:...)` leaf
/// cut, satisfies an atom: its kind is the token's, and its text and value
/// are its own bytes, while what the atom reads around the token (a relative
/// magnitude's window, a document's value for a whole head) is read at `p`.
#[allow(clippy::too_many_arguments)]
fn atom_test_on(
    a: &Atom,
    input: &[u8],
    toks: &[Token],
    p: usize,
    t: &Token,
    s: &State,
    regs: &[String],
    fields: &Fields<'_>,
) -> bool {
    let txt = text(input, t);
    match a {
        Atom::Kind(k) => t.kind == *k,
        Atom::Any => true,
        Atom::Literal(lit, group) => register_eq_matches(lit.as_bytes(), txt, *group),
        Atom::RegisterEq(name, group) => reg_id(regs, name)
            .and_then(|id| s.env.get(&id))
            .is_some_and(|&(a, b)| register_eq_matches(&input[a..b], txt, *group)),
        // The unit the bound value starts in and this token's unit, at the
        // atom's grain, share a type or a placed gravity class.
        Atom::RegisterKin(name, grain) => reg_id(regs, name).and_then(|id| s.env.get(&id)).is_some_and(|&(a, _)| {
            fields.gravity[grain_slot(*grain)].is_some_and(|r| match (r.unit_at(a), r.unit_at(t.start())) {
                (Some(bound), Some(here)) => r.kin(r.type_of(bound), r.type_of(here)),
                (None, _) | (_, None) => false,
            })
        }),
        Atom::RegisterRelated(name, relation) => reg_id(regs, name)
            .and_then(|id| s.env.get(&id))
            .is_some_and(|&(a, b)| relation.related(&input[a..b], txt)),
        Atom::LiteralWithin(lit, k, group) => within_edits(lit.as_bytes(), txt, *k, *group),
        Atom::RegisterWithin(name, k, group) => reg_id(regs, name)
            .and_then(|id| s.env.get(&id))
            .is_some_and(|&(a, b)| within_edits(&input[a..b], txt, *k, *group)),
        Atom::Byte(bc) => byte_class_matches(*bc, txt),
        Atom::BytePattern(bp) => bp.matches_whole(txt),
        Atom::BoundBytes(bound) => bound.matches_whole(txt),
        Atom::Spectral(pred) => match fields.pixel_axes {
            Some(axes) => pixel_spectral_matches(pred, axes, p),
            None => spectral_pred_matches(pred, fields.spectral, t.start(), t.end()),
        },
        Atom::Magnitude(pred) => magnitude_matches(pred, toks, p, txt, s, regs, fields),
        Atom::KindMag(k, pred) => {
            t.kind == *k && magnitude_matches(pred, toks, p, txt, s, regs, fields)
        }
        Atom::KindPred(k, pred) => {
            t.kind == *k && {
                // An XML or a YAML head's value is its document's: the
                // references replaced, or the lines folded and the escapes
                // undone, read back from the bytes.
                let whole = t.start == toks[p].start && t.end == toks[p].end;
                let value = match (fields.xml, fields.yaml) {
                    (Some(values), _) if whole => values.get(p, input),
                    (None, Some(values)) if whole => values.get(p, input),
                    (Some(_), _) | (None, Some(_)) | (None, None) => None,
                };
                let at = match value.as_deref() {
                    Some(value) => Some(crate::typed::TokenAt::Text(value)),
                    None => token_at(fields.layout, t, input),
                };
                pred.matches_at(t.kind, txt, || fields.clock, at)
            }
        }
        // A unit atom and a text of several tokens take their tokens in
        // `match_atom`; neither is a member of a class.
        Atom::Unit(..) | Atom::Text(..) => false,
        Atom::Since(op, signed, name) => {
            t.kind == crate::token::TokenKind::Timestamp
                && reg_id(regs, name).and_then(|id| s.env.get(&id)).is_some_and(|&(a, b)| {
                    crate::typed::since_holds(*op, signed, &input[a..b], txt, fields.clock)
                })
        }
        Atom::Class(c) => {
            let hit = c.any.iter().any(|m| atom_test_on(m, input, toks, p, t, s, regs, fields))
                && (c.all.is_empty()
                    || c.all.iter().any(|m| atom_test_on(m, input, toks, p, t, s, regs, fields)))
                && !c.none.iter().any(|m| atom_test_on(m, input, toks, p, t, s, regs, fields));
            hit != c.negated
        }
    }
}

/// The image's layout and the place of pixel token `t` in it; `None` for a
/// token that is not a pixel or a reading that is not an image.
fn pixel_place(layout: Option<&crate::lens::Layout>, t: &Token) -> Option<(crate::pixels::PixelLayout, crate::pixels::PixelPlace)> {
    match (t.kind, layout) {
        (crate::token::TokenKind::Pixel(_), Some(crate::lens::Layout::Pixels(l))) => Some((*l, l.place(t.start()))),
        _ => None,
    }
}

/// Whether every clause of `body` is true of `unit`, whose fold is `fold`,
/// under `layout`: a length in frames or pixels of the layout, in time or
/// frequency where the layout has a rate, and the fold's own fields.
fn unit_body_matches(
    body: &crate::ast::UnitPred,
    unit: &crate::supertoken::SuperToken,
    fold: &crate::supertoken::UnitFold<'_>,
    layout: Option<&crate::lens::Layout>,
    rows: Option<&crate::rows::Header>,
) -> bool {
    use crate::ast::{UnitField, UnitUnit};
    use crate::lens::Layout;
    use crate::supertoken::UnitFold;
    let span = unit.end - unit.start;
    // A length in the stream's own units: frames of a sample stream, pixels
    // of an image.
    let len = match layout {
        Some(Layout::Samples(l)) => Some((span / l.frame_bytes()) as f64),
        Some(Layout::Pixels(l)) => Some((span / l.form.bytes()) as f64),
        Some(Layout::Mesh(_)) => None,
        Some(Layout::Bits(_) | Layout::Instructions(_) | Layout::Rows(_) | Layout::Events(_) | Layout::Json(_) | Layout::Table(_) | Layout::Xml(_) | Layout::Yaml(_) | Layout::Dicom(_)) | None => None,
    };
    let indexes: &[String] = match rows {
        Some(header) => &header.indexes,
        None => &[],
    };
    let rate = match layout {
        Some(Layout::Samples(l)) => l.rate.map(f64::from),
        _ => None,
    };
    let samples = match layout {
        Some(Layout::Samples(l)) => Some(*l),
        _ => None,
    };
    // Frames as the unit's value asks: frames themselves, microseconds at
    // the rate, or hertz of a period.
    let frames_as = |frames: f64, unit: UnitUnit| -> Option<f64> {
        match unit {
            UnitUnit::None | UnitUnit::Frames | UnitUnit::Pixels => Some(frames),
            UnitUnit::Micros => rate.map(|r| frames / r * 1e6),
            UnitUnit::Hertz => rate.filter(|_| frames > 0.0).map(|r| r / frames),
            UnitUnit::Decibels | UnitUnit::FullScale => None,
        }
    };
    // An amplitude as the unit's value asks: raw, in decibels against full
    // scale at the stream's stored depth, or as a fraction of it.
    let level_as = |amplitude: f64, unit: UnitUnit| -> Option<f64> {
        match unit {
            UnitUnit::None => Some(amplitude),
            UnitUnit::Decibels => samples.map(|l| l.decibels(amplitude).unwrap_or(f64::NEG_INFINITY)),
            UnitUnit::FullScale => samples.map(|l| amplitude / l.full_scale()),
            _ => None,
        }
    };
    body.clauses.iter().all(|c| {
        let read = match (&c.field, fold) {
            // A code unit's fields are counts its fold carries, in no unit,
            // and a database unit's the same.
            (field, UnitFold::Code(code)) => code.field(field.clone()).filter(|_| c.unit == UnitUnit::None),
            (field, UnitFold::Rows(f)) => f.field(field, indexes).filter(|_| c.unit == UnitUnit::None),
            (field, UnitFold::Json(f)) => f.field(field).filter(|_| c.unit == UnitUnit::None),
            (field, UnitFold::Xml(f)) => f.field(field).filter(|_| c.unit == UnitUnit::None),
            (field, UnitFold::Yaml(f)) => match c.unit {
                UnitUnit::None => f.field(field),
                _ => None,
            },
            // A mesh unit's fields are the numbers its file writes, by their
            // names, and its length in bytes, each in no unit.
            (UnitField::Property(name), UnitFold::Mesh(f)) => f.named(name).filter(|_| c.unit == UnitUnit::None),
            (UnitField::Bytes, UnitFold::Mesh(_)) => (c.unit == UnitUnit::None).then_some(span as f64),
            // A DICOM unit's counts are its fold's, each in no unit.
            (field, UnitFold::Dicom(f)) => f.field(field).filter(|_| c.unit == UnitUnit::None),
            // A music unit's time fields are seconds, which a body may write
            // in seconds or milliseconds; the rest are counts in no unit.
            (field, UnitFold::Events(f)) => f.field(field).and_then(|v| match c.unit {
                UnitUnit::None => Some(v),
                UnitUnit::Micros if field.is_time() => Some(v * 1e6),
                _ => None,
            }),
            (UnitField::Len, _) => len.and_then(|frames| frames_as(frames, c.unit)),
            (UnitField::Period, UnitFold::Wave(w)) => frames_as(w.period as f64, c.unit),
            (UnitField::Peak, UnitFold::Wave(w)) => level_as(w.peak, c.unit),
            (UnitField::Rms, UnitFold::Wave(w)) => level_as(w.rms, c.unit),
            (UnitField::Fit, UnitFold::Wave(w)) => Some(w.fit),
            (UnitField::Flatness, UnitFold::Pixels(f)) => Some(f64::from(f.flatness())),
            (UnitField::Activity, UnitFold::Pixels(f)) => Some(f64::from(f.activity())),
            (UnitField::Current, UnitFold::Pixels(f)) => Some(f64::from(f.current())),
            _ => None,
        };
        read.is_some_and(|r| c.cmp.holds(r.total_cmp(&c.value.get())))
    })
}

/// Whether every clause of `body` is true of the superpixel `patch`.
fn patch_body_matches(body: &crate::ast::UnitPred, patch: &crate::pixels::Patch) -> bool {
    use crate::ast::UnitField;
    body.clauses.iter().all(|c| {
        let read = match c.field {
            UnitField::Mean => Some(patch.mean),
            UnitField::Min => Some(f64::from(patch.min)),
            UnitField::Max => Some(f64::from(patch.max)),
            UnitField::Range => Some(f64::from(patch.range)),
            UnitField::Grad => Some(patch.grad),
            UnitField::Dir => Some(f64::from(patch.dir)),
            UnitField::Flat => Some(f64::from(patch.flat)),
            _ => None,
        };
        read.is_some_and(|r| c.cmp.holds(r.total_cmp(&c.value.get())))
    })
}

/// Where a sample, a pixel or an instruction token is in its stream, for the
/// clauses that read a place and the values that need the layout: `None` for
/// a token of another kind or a reading whose layout is not the token's.
#[must_use]
pub fn token_at<'a>(layout: Option<&crate::lens::Layout>, t: &Token, input: &'a [u8]) -> Option<crate::typed::TokenAt<'a>> {
    use crate::lens::Layout;
    use crate::token::TokenKind;
    match (t.kind, layout) {
        (TokenKind::Sample(_), Some(Layout::Samples(l))) => {
            Some(crate::typed::TokenAt::Sample(crate::samples::SampleAt { layout: *l, place: l.place(t.start()) }))
        }
        (TokenKind::Pixel(_), Some(Layout::Pixels(l))) => {
            Some(crate::typed::TokenAt::Pixel(crate::pixels::PixelAt { layout: *l, place: l.place(t.start()), bytes: input }))
        }
        (TokenKind::Atom(_), Some(Layout::Bits(l))) => Some(crate::typed::TokenAt::Atom(crate::bits::AtomAt { layout: *l, place: l.place(t.start()) })),
        (TokenKind::Instruction(_), Some(Layout::Instructions(l))) => {
            Some(crate::typed::TokenAt::Instruction(crate::instructions::InstrAt { layout: *l, at: t.start() }))
        }
        (TokenKind::Cell(_) | TokenKind::Rowid, Some(Layout::Rows(_))) => Some(crate::typed::TokenAt::Cell(crate::rows::CellPlace { bytes: input, at: t.start() })),
        (TokenKind::Event(_), Some(Layout::Events(_))) => Some(crate::typed::TokenAt::Event(crate::events::EventPlace { bytes: input, at: t.start() })),
        // A table's name or string is a field, its doubled quotes to undo.
        (TokenKind::Json(_), Some(Layout::Table(_))) => Some(crate::typed::TokenAt::Field),
        _ => None,
    }
}

/// Whether the token at `p` satisfies a magnitude predicate, absolute or
/// relative to the context the predicate names.
fn magnitude_matches(
    pred: &crate::ast::MagPred,
    toks: &[Token],
    p: usize,
    txt: &[u8],
    s: &State,
    regs: &[String],
    fields: &Fields<'_>,
) -> bool {
    // Over an image a pixel's magnitude is the change around it, read from
    // the pixel axes rather than from the pixel's own bytes.
    let mag = match (fields.pixel_axes.and_then(|a| a.magnitude.get(p)), fields.layout) {
        (Some(&m), _) if matches!(toks[p].kind, crate::token::TokenKind::Pixel(_)) => f32::from(m),
        // An instruction's magnitude is its largest number, which its bytes
        // read only under the section's layout.
        (_, Some(crate::lens::Layout::Instructions(l))) if matches!(toks[p].kind, crate::token::TokenKind::Instruction(_)) => {
            l.decode_token(txt, toks[p].start()).magnitude() as f32
        }
        _ => crate::magnitude::token_magnitude(toks[p].kind, txt),
    };
    let context = pred.scope().and_then(|scope| magnitude_context(scope, toks, p, s, regs, fields));
    pred.matches(mag, context)
}

/// The magnitude fold a relative predicate at token `p` compares against:
/// the rolling window before the token, one of its relation-admitted
/// contexts, or the value history of the key a register binds. `None` when
/// the field was not built or the token has no such context.
fn magnitude_context<'a>(
    scope: &crate::ast::Scope,
    toks: &[Token],
    p: usize,
    s: &State,
    regs: &[String],
    fields: &Fields<'a>,
) -> Option<&'a crate::profile::MagnitudeReading> {
    use crate::ast::Scope;
    match scope {
        // The window before the token is the window's fold at the
        // significant token before it.
        Scope::Window => {
            let field = fields.context?;
            let prev = (0..p).rev().find(|&j| toks[j].is_significant())?;
            field.at_token.get(prev)
        }
        Scope::Phase => Some(&fields.relation?.at_token.get(p)?.phase),
        Scope::Regime => Some(&fields.relation?.at_token.get(p)?.regime),
        Scope::Echo => Some(&fields.relation?.at_token.get(p)?.echoing),
        Scope::Enclosing => Some(&fields.relation?.at_token.get(p)?.enclosing),
        // The register binds a span; the token starting there is the key
        // whose value history the predicate reads.
        Scope::Key(name) => {
            let field = fields.relation?;
            let id = reg_id(regs, name)?;
            let &(start, _) = s.env.get(&id)?;
            let key = toks.partition_point(|t| t.start() < start);
            field.value_history.get(key)
        }
    }
}

/// Evaluate a spectral predicate against the pooled field signature of the
/// token span `[start, end)`. A pattern carrying a spectral atom always
/// builds the field (see `scan_set_reachability`); the `None` guard simply
/// declines to match when no field was built.
/// A second input a join anchor reads, keyed at one grain: per token of the
/// scanned input, whether its key occurs anywhere in the other input, and
/// `None` for a token the echo axis does not key.
pub(crate) struct Join {
    other: std::sync::Arc<crate::ast::OtherInput>,
    group: crate::orbit::OrbitGroup,
    recurs: Vec<Option<bool>>,
}

impl Join {
    /// Key the other input's tokens at `group` once, then read every token
    /// of this input against them.
    fn build(
        other: std::sync::Arc<crate::ast::OtherInput>,
        group: crate::orbit::OrbitGroup,
        toks: &[Token],
        input: &[u8],
    ) -> Join {
        let keys: std::collections::HashSet<String> = other
            .tokens
            .iter()
            .filter(|t| crate::echo::keyed_kind(t.kind))
            .map(|t| crate::orbit::canonical(&other.bytes[t.span()], group))
            .collect();
        let recurs = toks
            .iter()
            .map(|t| {
                crate::echo::keyed_kind(t.kind)
                    .then(|| keys.contains(&crate::orbit::canonical(&input[t.span()], group)))
            })
            .collect();
        Join { other, group, recurs }
    }
}

/// How each timestamp token compares with the timestamp before it:
/// `Some(true)` at or after it, `Some(false)` before it, and `None` for a
/// token that is not a timestamp, one whose text does not read as one, and the
/// first timestamp of an input, which has nothing to compare with. A time
/// without a date is compared only where no timestamp of the input has a date,
/// since beside dated lines it is a part of a message.
pub(crate) fn timestamp_order(
    toks: &[Token],
    input: &[u8],
    clock: crate::typed::Clock,
) -> Vec<Option<bool>> {
    let mut stamps: Vec<(usize, crate::typed::Civil)> = toks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == crate::token::TokenKind::Timestamp)
        .filter_map(|(i, t)| Some((i, crate::typed::parse_civil(&String::from_utf8_lossy(&input[t.span()]))?)))
        .collect();
    if stamps.iter().any(|(_, civil)| civil.has_date) {
        stamps.retain(|(_, civil)| civil.epoch(clock).is_some());
    }
    let mut out = vec![None; toks.len()];
    for pair in stamps.windows(2) {
        let ((_, before), (at, here)) = (&pair[0], &pair[1]);
        out[*at] = here.nanos_since(before, clock).map(|step| step >= 0);
    }
    out
}

/// The recurrence field counted at `group`, or `None` where the pattern
/// names no anchor at that rung.
fn echo_at(
    fields: &[(crate::orbit::OrbitGroup, crate::echo::EchoField)],
    group: crate::orbit::OrbitGroup,
) -> Option<&crate::echo::EchoField> {
    fields.iter().find(|(g, _)| *g == group).map(|(_, f)| f)
}

/// Whether one token's echo frame satisfies a reading of the axis. An
/// unkeyed token carries no recurrence and satisfies none of them.
fn echo_pred_matches(pred: &crate::ast::EchoPred, fr: &crate::echo::EchoFrame) -> bool {
    use crate::ast::EchoPred;
    if !fr.keyed {
        return false;
    }
    match pred {
        EchoPred::Count(op, k) => op.holds(fr.count.cmp(k)),
        EchoPred::Nth(op, k) => {
            // A negative index counts back from the last occurrence, so -1 is
            // the last and -2 the one before it.
            let want = if *k < 0 {
                let from_end = k.unsigned_abs();
                if from_end > fr.count {
                    return false;
                }
                fr.count - from_end + 1
            } else {
                k.unsigned_abs()
            };
            op.holds(fr.nth.cmp(&want))
        }
        // A frame with no period carries zero, which no regular recurrence can
        // read as its own, so the test for having one is the test for it being
        // above zero.
        EchoPred::Period => fr.period > 0.0,
        EchoPred::PeriodAt(op, k) => {
            fr.period > 0.0 && op.holds((fr.period.round() as i64).cmp(&i64::from(*k)))
        }
    }
}

fn spectral_pred_matches(
    pred: &crate::ast::SpectralPred,
    field: Option<&SpectralField>,
    start: usize,
    end: usize,
) -> bool {
    use crate::ast::{SpecTexture, SpectralPred};
    use crate::spectral::Texture;
    let Some(f) = field else { return false };
    f.assert_carries(crate::spectral::Needs::of(pred), "a spectral atom");
    // Pooled inside the arms that read a frame rather than before the match.
    // Pooling sums a band per frame across the token's span, and the onset reads
    // the change-points instead, so taking it first hands one predicate a
    // frame it discards at every anchor it is asked about.
    match pred {
        SpectralPred::Onset => f.boundary_in(start, end),
        SpectralPred::EntropyGe(p) => f.signature(start, end).entropy * 100.0 >= f32::from(*p),
        SpectralPred::EntropyLe(p) => f.signature(start, end).entropy * 100.0 <= f32::from(*p),
        SpectralPred::PeriodEq(n) => f.signature(start, end).period == *n,
        SpectralPred::PeriodAny => f.signature(start, end).period != 0,
        SpectralPred::Texture(want) => matches!(
            (want, crate::spectral::texture_of(&f.signature(start, end))),
            (SpecTexture::Prose, Texture::Prose)
                | (SpecTexture::Code, Texture::Code)
                | (SpecTexture::Math, Texture::Math)
                | (SpecTexture::Data, Texture::Data)
        ),
    }
}

/// Whether a spectral predicate is true of the pixel at `p`, read from the
/// pixel axes: the entropy is the leaky level of the prediction error along
/// the scan as a share of its range, 22 being the level the largest error a
/// pixel can feed reaches; an onset is a pixel an edge runs through; a
/// period and a texture are readings of text and are true of no pixel.
fn pixel_spectral_matches(pred: &crate::ast::SpectralPred, axes: &crate::pixels::PixelAxes, p: usize) -> bool {
    use crate::ast::SpectralPred;
    const LEAKY_LEVELS: f32 = 22.0;
    let level = axes.leaky.get(p).map_or(0.0, |&l| (f32::from(l) / LEAKY_LEVELS).min(1.0));
    match pred {
        SpectralPred::EntropyGe(k) => level * 100.0 >= f32::from(*k),
        SpectralPred::EntropyLe(k) => level * 100.0 <= f32::from(*k),
        SpectralPred::Onset => axes.seam.get(p).is_some_and(|&c| c != 3),
        SpectralPred::PeriodEq(_) | SpectralPred::PeriodAny | SpectralPred::Texture(_) => false,
    }
}

/// Whether a token `txt` matches a register's bound span `bound` under an
/// orbit `group`. The Identity orbit is a byte-for-byte compare (the exact-
/// repeat backreference, kept bit-identical to the original behavior); any
/// other group compares the two spans' canonical orbit representatives, so
/// the reference matches every token in the bound token's orbit (a fuzzy
/// backreference). Under simple case folding, the case rung as `case` names
/// it, the two spans are compared character by character as they fold, which
/// is the comparison of their representatives with neither one built. Shared
/// by both engines so the compare lives in one function.
pub(crate) fn register_eq_matches(bound: &[u8], txt: &[u8], group: crate::orbit::OrbitGroup) -> bool {
    use crate::orbit::{CaseFold, OrbitGroup, canonical};
    match group {
        OrbitGroup::Identity => bound == txt,
        OrbitGroup::Case(CaseFold::Simple) => crate::casefold::simple_eq(bound, txt),
        g => canonical(bound, g) == canonical(txt, g),
    }
}

/// Whether `bound` and `txt` are within `k` edits of each other, over the
/// two as `group` canonicalizes them.
pub(crate) fn within_edits(bound: &[u8], txt: &[u8], k: u8, group: crate::orbit::OrbitGroup) -> bool {
    use crate::orbit::{OrbitGroup, canonical};
    match group {
        OrbitGroup::Identity => crate::edit::within(bound, txt, k),
        g => crate::edit::within(canonical(bound, g).as_bytes(), canonical(txt, g).as_bytes(), k),
    }
}

/// What the tokens from one place on are to a text of several tokens.
enum TextAt {
    /// The text, up to the token with this index.
    Whole(usize),
    /// The text, which ends inside the token with this index, after this many
    /// of its bytes.
    Cut(usize, u32),
    /// The start of the text: the tokens end before the text does.
    Start,
    /// Another text.
    Other,
}

/// What the tokens before `end` are to `text`, the text of an [`Atom::Text`]
/// that is compared under `group`. The comparison starts at the byte `from.1` of
/// the token `from.0`. Under a group that can make several characters of one,
/// the text is found only where a token ends.
fn text_at(text: &str, group: crate::orbit::OrbitGroup, input: &[u8], toks: &[Token], from: (usize, u32), end: usize) -> TextAt {
    use crate::orbit::{CaseFold, OrbitGroup, canonical};
    use std::cmp::Ordering;
    let first = from.0;
    let start = toks[first].start() + from.1 as usize;
    let here = &input[start..toks.get(end).map_or(input.len(), Token::start).max(start)];
    let bytes = text.as_bytes();
    let stop = match group {
        // These groups compare byte by byte.
        OrbitGroup::Identity | OrbitGroup::Case(CaseFold::Ascii) | OrbitGroup::Shape | OrbitGroup::Path => {
            let shared = bytes.len().min(here.len());
            if !register_eq_matches(&bytes[..shared], &here[..shared], group) {
                return TextAt::Other;
            }
            if shared < bytes.len() {
                return TextAt::Start;
            }
            start + shared
        }
        OrbitGroup::Case(CaseFold::Simple) => match crate::casefold::simple_prefix(here, bytes) {
            Some(taken) => start + taken,
            None if here.len() < 4 * bytes.len() && crate::casefold::simple_prefix(bytes, here).is_some() => return TextAt::Start,
            None => return TextAt::Other,
        },
        _of_several_characters_for_one => {
            let wanted = canonical(bytes, group);
            let (mut next, mut read, mut folded) = (first, start, 0);
            while folded < wanted.len() {
                if next >= end {
                    return TextAt::Start;
                }
                let stop = toks[next].end();
                let part = canonical(&input[read..stop], group);
                // The lowercase of a sigma depends on the letters after it, so
                // only the whole text is compared there.
                if group != OrbitGroup::Case(CaseFold::Lower) && !wanted[folded..].starts_with(part.as_str()) {
                    return TextAt::Other;
                }
                folded += part.len();
                (read, next) = (stop, past_contained(toks, next, end));
            }
            let equal = folded == wanted.len() && canonical(&input[start..read], group) == wanted;
            return if equal { TextAt::Whole(next) } else { TextAt::Other };
        }
    };
    let next = first + toks[first..end].partition_point(|t| t.start() < stop);
    let last = &toks[next - 1];
    match (match_end(toks, first, next) as usize).cmp(&stop) {
        Ordering::Equal => TextAt::Whole(next),
        Ordering::Less => TextAt::Start,
        Ordering::Greater if last.end() > stop => {
            TextAt::Cut(next - 1, u32::try_from(stop - last.start()).expect("a token is under 4 GiB"))
        }
        Ordering::Greater => TextAt::Other,
    }
}

pub(crate) fn byte_class_matches(bc: ByteClass, txt: &[u8]) -> bool {
    if txt.is_empty() {
        return false;
    }
    match bc {
        ByteClass::Digit => txt.iter().all(u8::is_ascii_digit),
        ByteClass::Word => txt.iter().all(|b| *b == b'_' || b.is_ascii_alphanumeric()),
        ByteClass::Space => txt.iter().all(u8::is_ascii_whitespace),
        ByteClass::Hex => txt.iter().all(u8::is_ascii_hexdigit),
        ByteClass::Alpha => txt.iter().all(u8::is_ascii_alphabetic),
        ByteClass::Upper => txt.iter().all(u8::is_ascii_uppercase),
        ByteClass::Lower => txt.iter().all(u8::is_ascii_lowercase),
    }
}

/// Alternation, per [`crate::ast::AltMode`].
///
/// `First` writes the number of the side into each path, so the earliest side
/// that what follows accepts is preferred. `Longest` writes the place of each
/// end among all the ends the sides have from one state, the furthest first, so
/// a shorter end is taken only where what follows accepts none of the longer
/// ones. `Committed` takes the first side that has an end, whatever follows.
#[allow(clippy::too_many_arguments)]
fn alt(
    parts: &[Pattern],
    mode: crate::ast::AltMode,
    input: &[u8],
    toks: &[Token],
    end: usize,
    states: Vec<State>,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> Vec<State> {
    use crate::ast::AltMode;
    use std::cmp::Reverse;
    use std::iter::repeat_n;
    let whole = fields.cuts().is_none();
    // Sides that each take the next token lead from one state to one other, so
    // the first side that matches answers for all of them, and there is no
    // choice to write.
    if whole && parts.iter().all(Pattern::takes_next_token) {
        return dedup(states.into_iter().filter_map(|s| take_next(parts, input, toks, end, &s, regs, fields)).collect());
    }
    // `repeat_n` gives the last side the states themselves. A copy of them
    // beside it would be a second reference to every register map, and the next
    // write to one would copy the map.
    let mut out = Vec::new();
    match mode {
        AltMode::First => {
            for ((i, p), states) in parts.iter().enumerate().zip(repeat_n(states, parts.len())) {
                let code = PlaceCode::of(i);
                let tagged = states.into_iter().map(|s| s.with_place(&code)).collect();
                out.extend(advance(p, input, toks, end, tagged, absent, regs, fields));
            }
        }
        AltMode::Longest => {
            let mut ends = ENDS.with(|kept| std::mem::take(&mut *kept.borrow_mut()));
            for s in states {
                let rank = s.rank.clone();
                in_group(fields, &rank, || {
                    for (p, from) in parts.iter().zip(repeat_n(s, parts.len())) {
                        let mut side = match first_atom(p).filter(|_| whole) {
                            // Most sides fail at their first atom, so it is
                            // tried before the side gets a list of states.
                            Some((first, rest)) => {
                                let Some(next) = match_atom(first, input, toks, end, &from, regs, fields) else { continue };
                                if rest.is_empty() {
                                    ends.push((Reverse(next.reach()), next));
                                    continue;
                                }
                                drop(from);
                                rest.iter().fold(vec![next], |set, p| advance(p, input, toks, end, set, absent, regs, fields))
                            }
                            None => advance(p, input, toks, end, vec![from], absent, regs, fields),
                        };
                        side.sort_by(preferred);
                        // An end of a side counts as reaching no further than
                        // the ends the side prefers to it, so sorting all the
                        // ends keeps each side's own order.
                        let mut reach = (u32::MAX, u32::MAX);
                        ends.extend(side.into_iter().map(|next| {
                            reach = reach.min(next.reach());
                            (Reverse(reach), next)
                        }));
                    }
                });
                // A single end is not preferred to anything. The parts of a
                // token have one path, so there each end gets its place.
                if whole && ends.len() == 1 {
                    out.extend(ends.drain(..).map(|(_reach, next)| next));
                    continue;
                }
                ends.sort_by_key(|&(reach, _)| reach);
                out.extend(ends.drain(..).enumerate().map(|(place, (_reach, next))| {
                    State { rank: rank.extended_by(&PlaceCode::of(place)), ..next }
                }));
            }
            ENDS.with(|kept| *kept.borrow_mut() = ends);
        }
        AltMode::Committed => {
            let mut ends = Vec::new();
            for s in states {
                let rank = s.rank.clone();
                in_group(fields, &rank, || {
                    for (p, from) in parts.iter().zip(repeat_n(s, parts.len())) {
                        ends.push(from);
                        ends = advance(p, input, toks, end, std::mem::take(&mut ends), absent, regs, fields);
                        if !ends.is_empty() {
                            break;
                        }
                    }
                });
                out.append(&mut ends);
            }
        }
    }
    dedup(out)
}

/// The state after the next token, where one of `sides` matches the token.
/// Each side is an atom that [`Pattern::takes_next_token`], so every side that
/// matches leads to the same state.
fn take_next(sides: &[Pattern], input: &[u8], toks: &[Token], end: usize, s: &State, regs: &[String], fields: &Fields<'_>) -> Option<State> {
    sides.iter().find_map(|p| match p {
        Pattern::Atom(a) => match_atom(a, input, toks, end, s, regs, fields),
        _ => None,
    })
}

/// The atom `p` starts with and the parts after it: `\N` and `\W` of `\N \W`.
fn first_atom(p: &Pattern) -> Option<(&Atom, &[Pattern])> {
    match p {
        Pattern::Atom(a) => Some((a, &[])),
        Pattern::Concat(parts) => match parts.split_first() {
            Some((Pattern::Atom(a), rest)) => Some((a, rest)),
            _ => None,
        },
        _ => None,
    }
}

/// An end of a `||` after the place it counts as reaching, which sorts the
/// furthest first; see [`alt`].
type End = (std::cmp::Reverse<(u32, u32)>, State);

thread_local! {
    /// The list a `||` collects its ends in, empty between two calls. A `||`
    /// inside a side of another finds none here and fills a list of its own.
    static ENDS: std::cell::RefCell<Vec<End>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[allow(clippy::too_many_arguments)]
fn star(
    p: &Pattern,
    g: Greed,
    input: &[u8],
    toks: &[Token],
    end: usize,
    states: Vec<State>,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> Vec<State> {
    unroll(p, g, None, input, toks, end, states, absent, regs, fields)
}

/// How many states a fixpoint's seen-set keeps in a slice before it becomes a
/// map.
///
/// Measured over the crate's own source: of the five shapes that reach a
/// fixpoint, four have at most sixty-four states in every call they make - zero
/// calls past it - and the fifth exceeds sixty-four in 5,352 of its 864,634
/// calls, two hundred and fifty-six in 1,467 and a thousand in 333. So a slice
/// answers almost every call and the map is there for the one shape that
/// reaches hundreds.
const SEEN_LINEAR: usize = 16;

/// The states a fixpoint has already reached, each with where its entry is in
/// the result and the rank it arrived by.
///
/// A slice beats a map at these sizes twice over. The allocation is the first:
/// a map asks the heap on its first insert and a fixpoint runs once per
/// anchor, where the slice is kept per thread and cleared. The comparison is
/// the second: [`State`] rejects on `pos` before it reads the register map,
/// and hashing must read both, so a short scan reads less of a state than one
/// hash does.
///
/// It is a slice only while it is short. Past [`SEEN_LINEAR`] the states move
/// into a map, which bounds what a scan costs on a shape that reaches hundreds
/// of them.
struct Seen {
    few: Vec<(State, usize, Rank)>,
    many: Option<std::collections::HashMap<State, (usize, Rank), crate::fxhash::FxBuild>>,
}

impl Seen {
    /// Where `s` is and the rank it arrived by, or `None` for a state this
    /// fixpoint has not reached.
    fn get(&self, s: &State) -> Option<(usize, Rank)> {
        match &self.many {
            Some(m) => m.get(s).map(|(at, rank)| (*at, rank.clone())),
            None => self
                .few
                .iter()
                .find(|(state, _, _)| state == s)
                .map(|(_, at, rank)| (*at, rank.clone())),
        }
    }

    /// Record that `s` is at `at` and arrived by `rank`, replacing whatever
    /// the set had for it.
    fn insert(&mut self, s: State, at: usize, rank: Rank) {
        if let Some(m) = &mut self.many {
            m.insert(s, (at, rank));
            return;
        }
        if let Some(slot) = self.few.iter_mut().find(|(state, _, _)| *state == s) {
            slot.1 = at;
            slot.2 = rank;
            return;
        }
        self.few.push((s, at, rank));
        if self.few.len() > SEEN_LINEAR {
            let mut m = std::collections::HashMap::with_capacity_and_hasher(
                self.few.len() * 2,
                crate::fxhash::FxBuild::process(),
            );
            for (state, at, rank) in self.few.drain(..) {
                m.insert(state, (at, rank));
            }
            self.many = Some(m);
        }
    }

    /// How many states are in the set.
    fn len(&self) -> usize {
        match &self.many {
            Some(m) => m.len(),
            None => self.few.len(),
        }
    }
}

thread_local! {
    /// The slice a fixpoint's seen-set scans, kept past the call that filled
    /// it; see [`Seen`].
    ///
    /// A vector clears in its length where a map clears in its capacity, which
    /// is what makes this one safe to keep where the map at [`dedup`] was
    /// measured worse for being kept.
    ///
    /// Taking it out leaves an empty vector behind, so a fixpoint reached from
    /// inside another gets its own rather than the outer one's states.
    static SEEN: std::cell::RefCell<Vec<(State, usize, Rank)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Closure under repetition, recording which way the quantifier leaned.
///
/// Adds states reachable by one more application of `p` until an iteration
/// reaches nothing it has not already reached as well or better, or until
/// `bound` iterations. Each state is kept once, at its preferred derivation,
/// in a `HashMap` keyed on the state's identity, so the fixpoint is linear in
/// the number of distinct states rather than quadratic.
///
/// Two judgments, made separately. What a state records is decided on the
/// entry, so a derivation arriving at a state it cannot improve still offers
/// the entry it would write. Whether that state iterates again is decided on
/// the arrival, and only a strictly preferred arrival goes round.
///
/// The second is what terminates the fixpoint: a preference path is only ever
/// extended, and an extension compares larger than the path it grew from, so a
/// body that matched empty hands its state back ranked below the one it
/// arrived with and is refused.
///
/// Every state that stops here records the choice, in one of two forms. A body
/// that makes no choice of its own is fully described by its iteration count,
/// so one entry carries it. A body that does make choices needs its per
/// iteration entries to line up against another derivation's, so each
/// iteration writes a continue marker and stopping writes a stop marker; the
/// two markers are ordered by `g`, which is the whole of what lazy means here.
#[allow(clippy::too_many_arguments)]
fn unroll(
    p: &Pattern,
    g: Greed,
    bound: Option<usize>,
    input: &[u8],
    toks: &[Token],
    end: usize,
    states: Vec<State>,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> Vec<State> {
    let whole = fields.cuts().is_none();
    let sides = match p {
        Pattern::Alt(sides, _) => sides.as_slice(),
        body => std::slice::from_ref(body),
    };
    // A body that takes the next token leads from one state to one other that
    // is further on. From a single start no two rounds end in the same state,
    // so no state is looked up or compared.
    if whole && states.len() == 1 && sides.iter().all(Pattern::takes_next_token) {
        let mut result: Vec<State> = Vec::new();
        let mut reached = states.into_iter().next();
        while let Some(state) = reached {
            let rounds = result.len();
            let again = bound.is_none_or(|most| rounds < most);
            reached = if again { take_next(sides, input, toks, end, &state, regs, fields) } else { None };
            result.push(state.with_place(&PlaceCode::of_rounds(g, rounds)));
        }
        return result;
    }
    let choiceful = p.has_choice_over(whole);
    let (cont, stop) = match g {
        Greed::Greedy => (PlaceCode::of(0), PlaceCode::of(1)),
        Greed::Lazy => (PlaceCode::of(1), PlaceCode::of(0)),
    };
    // The rank each state was last reached at, and where its entry is in
    // `result`, so a preferred arrival replaces the entry rather than adding a
    // second one for the same state. Looked up once per state per iteration,
    // which is what makes the shape of [`Seen`] worth its lines: a slice while
    // it is short and a map past that. `result` has the entries in first-seen
    // order, so neither how the set is kept nor where a state is inside it
    // can reach the answer.
    let mut best =
        Seen { few: SEEN.with(|s| std::mem::take(&mut *s.borrow_mut())), many: None };
    let mut result: Vec<State> = Vec::new();
    let mut frontier: Vec<State> = states;
    let mut iters: usize = 0;
    // The next round's frontier, built once and recycled rather than at each
    // iteration.
    //
    // Measured over the crate's own source, this loop goes round 3.1 million
    // times for `(?>\W*) "="` and 4.5 million for `\W \B`, and its frontier
    // reaches four states each time - a vector of 160 bytes, which is the size
    // bucket the sampled allocation sites kept naming. Building one per
    // iteration was the largest remaining allocation in a scan.
    //
    // The recycling is the swap below: draining the frontier leaves a vector
    // that is empty and still holds its capacity, and that is what next round
    // pushes into.
    let mut fresh: Vec<State> = Vec::new();
    loop {
        fresh.clear();
        let rounds = (!choiceful).then(|| PlaceCode::of_rounds(g, iters));
        let stops_here = rounds.as_ref().unwrap_or(&stop);
        for s in frontier.drain(..) {
            let entry = s.clone().with_place(stops_here);
            let Some((i, arrived)) = best.get(&s) else {
                best.insert(s.clone(), result.len(), s.rank.clone());
                result.push(entry);
                fresh.push(s);
                continue;
            };
            // What a derivation records is judged on the entry itself, so a
            // pass that ends where it began still offers the loop the single
            // empty iteration leftmost-first allows it before stopping.
            if cmp_rank(&entry.rank, &result[i].rank).is_lt() {
                result[i] = entry;
            }
            // Whether to go round again is judged on the arrival instead, and
            // an extended path never beats the one it grew from. That is what
            // separates the one empty iteration from a second.
            if cmp_rank(&s.rank, &arrived).is_lt() {
                best.insert(s.clone(), i, s.rank.clone());
                fresh.push(s);
            }
        }
        if fresh.is_empty() || bound.is_some_and(|nn| iters >= nn) {
            note_fixpoint_map(best.len());
            // The slice goes back whether or not the states moved into a map:
            // promotion drains it, so what returns is empty either way and
            // still holds the capacity the next call pushes into.
            let mut few = best.few;
            few.clear();
            SEEN.with(|s| *s.borrow_mut() = few);
            return result;
        }
        if choiceful {
            fresh.iter_mut().for_each(|s| s.add_place(&cont));
        }
        note_unrolled(fresh.capacity());
        // The drained frontier is empty and still holds its capacity, so it
        // becomes next round's buffer in place of the one handed to the body.
        std::mem::swap(&mut fresh, &mut frontier);
        frontier = advance(p, input, toks, end, frontier, absent, regs, fields);
        iters += 1;
    }
}

// Threads the scan context (input, tokens, end, state set, prefilter,
// register table) of a recursive descent; bundling it would not change the
// generated code.
#[allow(clippy::too_many_arguments)]
fn repeat(
    p: &Pattern,
    bounds: (usize, Option<usize>),
    g: Greed,
    input: &[u8],
    toks: &[Token],
    end: usize,
    states: Vec<State>,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> Vec<State> {
    let (m, n) = bounds;
    // The first `m` copies are mandatory, so they carry no choice and write
    // no rank entry. Only the optional tail leans.
    let mut cur = states;
    for _ in 0..m {
        cur = advance(p, input, toks, end, cur, absent, regs, fields);
        if cur.is_empty() {
            return cur;
        }
    }
    let optional = n.map(|nn| nn.saturating_sub(m));
    unroll(p, g, optional, input, toks, end, cur, absent, regs, fields)
}

#[allow(clippy::too_many_arguments)]
fn bind(
    name: &str,
    p: &Pattern,
    input: &[u8],
    toks: &[Token],
    end: usize,
    states: Vec<State>,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> Vec<State> {
    // The name is interned once here, not per produced state: every bound
    // register was collected into `regs` at scan setup.
    let id = reg_id(regs, name).expect("bind register is collected");
    // A register bound under a repetition keeps every binding: each is one
    // node on the state's list, shared with every fork after it.
    let listed = fields.lists.contains(&id);
    let record = |r: &mut State, span: (usize, usize)| {
        if listed {
            r.hist = Some(Rc::new(HistNode { id, span, prev: r.hist.take() }));
        }
    };

    // Fast path: binding a single atom. An atom takes one significant token,
    // so its bound span is that token and each input state maps to at most
    // one result. This skips the general path's per-state one-element vector
    // and `advance` dispatch, which the flame graph showed dominate a
    // register-binding scan. The token taken is the one before where the
    // state lands, except over a reading whose heads hold the words inside
    // them: an atom that takes a head lands past the words inside the head,
    // and the token it took is the head, whose span is the value whole. A unit
    // and a text of several tokens are bound from their first token to the end
    // of their last. In a pattern with a `(?bytes:...)` leaf an atom can take a
    // part of a token, which the general path below binds.
    if let Pattern::Atom(atom) = p
        && fields.cuts().is_none()
    {
        let several = matches!(atom, Atom::Unit(..) | Atom::Text(..));
        let out: Vec<State> = states
            .into_iter()
            .filter_map(|s| {
                let mut r = match_atom(atom, input, toks, end, &s, regs, fields)?;
                let first = if fields.nests || several { atom_token(atom, toks, end, &s) } else { r.pos() - 1 };
                let last_end = if several { match_end(toks, first, r.pos()) as usize } else { toks[first].end() };
                let span = (toks[first].start(), last_end);
                Rc::make_mut(&mut r.env).insert(id, span);
                record(&mut r, span);
                Some(r)
            })
            .collect();
        return dedup(out);
    }

    // A span atom knows where it started, which may be whitespace the group
    // would otherwise be read as stepping over.
    if let Pattern::ByteSpan(span) = p {
        let mut out = Vec::new();
        for s in &states {
            span_ends(span, input, toks, end, s, regs, fields, &mut |mut r, taken| {
                let bound = if taken.1 > taken.0 { taken } else { (0, 0) };
                Rc::make_mut(&mut r.env).insert(id, bound);
                record(&mut r, bound);
                out.push(r);
            });
        }
        return dedup(out);
    }

    // Asked once, before the walk over the states, and only of a pattern
    // with a span, so a binding in any other pattern does not look.
    let spanned = fields.spans.is_some() && p.opens_with_byte_span();
    let mut out = Vec::new();
    for s in states {
        let start_pos = skip_ws(toks, s.pos(), end);
        let from = s.pos();
        // Where a leaf cut the token at the state, the bound part begins at the
        // cut.
        let s_inside = s.inside & !PENDING;
        let cut_at = match s_inside {
            0 => None,
            inside => Some(toks[from].start() + inside as usize),
        };
        let watching = spanned && from < end && toks[from].kind == TokenKind::Whitespace;
        let before = if watching { s.env.get(&OPENED).copied() } else { None };
        // The state moves into the call rather than being copied beside it. A
        // copy kept here holds a second reference to the register map
        // the results share, which is what makes the `make_mut` below copy that
        // map where it could have written it in place.
        let results = if watching {
            advance(p, input, toks, end, vec![s], absent, regs, &Fields { opening: Some(from as u32), ..*fields })
        } else {
            advance(p, input, toks, end, vec![s], absent, regs, fields)
        };
        for mut r in results {
            let opened = watching && r.env.contains_key(&OPENED);
            // Where the bound part ends: at the last token it took, or over a
            // reading whose heads hold the words inside them, at the furthest
            // end among the tokens it took, since a head ends past the words
            // inside it.
            // A part a leaf's cut ends at that cut.
            let ends_at = |first: usize| match r.inside & !PENDING {
                0 if fields.nests => match_end(toks, first, r.pos()) as usize,
                0 => toks[r.pos() - 1].end(),
                inside => toks[r.pos()].start() + inside as usize,
            };
            let took = (r.pos(), r.inside & !PENDING) > (start_pos, 0);
            let span = match cut_at {
                Some(at) if (r.pos(), r.inside & !PENDING) > (from, s_inside) => (at, ends_at(from)),
                Some(_nothing_taken) => (0, 0),
                None if opened => (toks[from].start(), ends_at(from)),
                None if took => (toks[start_pos].start(), ends_at(start_pos)),
                None => (0, 0),
            };
            // Copy-on-write: clones the shared map only here, at the bind,
            // not on every carry-clone of a state. The value is the span,
            // resolved to text lazily, so no text is allocated here.
            let env = Rc::make_mut(&mut r.env);
            env.insert(id, span);
            // The mark was this bind's to read, unless an attempt or a bind
            // around it asked about the same token.
            if watching && fields.opening != Some(from as u32) {
                match before {
                    Some(mark) => env.insert(OPENED, mark),
                    None => env.remove(&OPENED),
                };
            }
            record(&mut r, span);
            out.push(r);
        }
    }
    dedup(out)
}

#[allow(clippy::too_many_arguments)]
fn balanced(
    kind: Option<crate::token::BracketKind>,
    p: &Pattern,
    input: &[u8],
    toks: &[Token],
    end: usize,
    states: Vec<State>,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> Vec<State> {
    // Registers bound with `::name` inside this group are scoped to it: their
    // values are restored to the pre-group state when the group closes, so a
    // reference cannot leak out. Computed once from the interior pattern.
    let mut scoped_ids: Vec<u16> = Vec::new();
    collect_scoped_ids(p, regs, &mut scoped_ids);

    let mut out = Vec::new();
    for s in states {
        let p0 = skip_ws(toks, s.pos(), end);
        if p0 >= end {
            ran_off(fields.spans, toks, end, &s, None);
            continue;
        }
        let TokenKind::Open(bk) = toks[p0].kind else {
            continue;
        };
        if let Some(want) = kind
            && want != bk
        {
            continue;
        }
        let Some(m) = toks[p0].mate() else {
            ran_off(fields.spans, toks, end, &s, None);
            continue;
        };
        if m >= end {
            ran_off(fields.spans, toks, end, &s, None);
            continue;
        }
        // The interior must consume exactly the enclosed span.
        let pre_env = s.env.clone();
        let inner_start =
            vec![State { at: token_index(p0 + 1), inside: 0, env: s.env.clone(), rank: s.rank.clone(), hist: s.hist.clone() }];
        for ist in advance(p, input, toks, m, inner_start, absent, regs, fields) {
            if skip_ws(toks, ist.pos(), m) == m {
                let rank = ist.rank.clone();
                let hist = ist.hist.clone();
                let env = restore_scoped(ist.env, &pre_env, &scoped_ids);
                out.push(State { at: token_index(m + 1), inside: 0, env, rank, hist });
            }
        }
    }
    dedup(out)
}

/// The register ids bound with a scoped `::name` anywhere in `pat`, deduplicated.
/// A balanced group uses this to know which bindings to drop when it closes.
fn collect_scoped_ids(pat: &Pattern, regs: &[String], out: &mut Vec<u16>) {
    match pat {
        Pattern::Bind(name, scoped, p) => {
            if *scoped
                && let Some(id) = reg_id(regs, name)
                && !out.contains(&id)
            {
                out.push(id);
            }
            collect_scoped_ids(p, regs, out);
        }
        Pattern::Within(v, _) => {
            for (name, scoped) in v.iter().filter_map(|e| e.bind.as_ref()) {
                if *scoped
                    && let Some(id) = reg_id(regs, name)
                    && !out.contains(&id)
                {
                    out.push(id);
                }
            }
        }
        // A group inside a byte-pattern takes no `::name`, so none is scoped.
        Pattern::Empty | Pattern::Atom(_) | Pattern::Guard(..) | Pattern::Anchor(_) | Pattern::Raw(_) | Pattern::ByteSpan(_) => {}
        Pattern::Assert(p, _, _) | Pattern::Atomic(p) => collect_scoped_ids(p, regs, out),
        Pattern::Star(p, _) | Pattern::Plus(p, _) | Pattern::Opt(p, _) => {
            collect_scoped_ids(p, regs, out);
        }
        Pattern::Repeat(p, _, _, _) | Pattern::Balanced(_, p) | Pattern::Field(_, p) => {
            collect_scoped_ids(p, regs, out);
        }
        Pattern::Concat(v) | Pattern::Alt(v, _) => {
            for c in v {
                collect_scoped_ids(c, regs, out);
            }
        }
    }
}

/// Restore each scoped register id in `env` to its value in `pre` (the state
/// before the group was entered), removing it when it was unbound there. This
/// drops any binding a `::name` made inside the group so it cannot leak out.
/// When nothing is scoped, `env` is returned untouched (no clone).
fn restore_scoped(env: Env, pre: &Env, scoped_ids: &[u16]) -> Env {
    if scoped_ids.is_empty() {
        return env;
    }
    let mut e = env;
    let map = Rc::make_mut(&mut e);
    for &id in scoped_ids {
        match pre.get(&id) {
            Some(&v) => {
                map.insert(id, v);
            }
            None => {
                map.remove(&id);
            }
        }
    }
    e
}

thread_local! {
    /// The vector an assertion's probe runs from; see [`probe_matches`].
    static PROBE: std::cell::RefCell<Vec<State>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether `inner` matches starting at token `at`, under `env`.
///
/// An assertion asks this once per state it filters, and at each position in a
/// window for the counting forms, so a scan runs it far more often than it runs
/// the assertion itself. Each run needs a vector with the one state it
/// starts from, and building one at each was among the sites a sampled scan
/// allocates from.
///
/// The vector is carried instead, on the same argument that lets `best_at`
/// carry its own: `advance` takes one by value and gives one back, and what
/// comes back is read for emptiness and dropped here rather than escaping.
/// Taking it out leaves an empty vector behind, so an assertion nested inside
/// another gets a fresh one rather than the outer probe's states.
#[allow(clippy::too_many_arguments)]
fn probe_matches(
    inner: &Pattern,
    at: usize,
    env: &Env,
    input: &[u8],
    toks: &[Token],
    end: usize,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> bool {
    let mut probe = PROBE.with(|p| std::mem::take(&mut *p.borrow_mut()));
    probe.clear();
    probe.push(State { at: token_index(at), inside: 0, env: env.clone(), rank: Rank::default(), hist: None });
    let mut out = advance(inner, input, toks, end, probe, absent, regs, fields);
    let hit = !out.is_empty();
    out.clear();
    PROBE.with(|p| *p.borrow_mut() = out);
    hit
}

/// The first token where a run of `steps` steps can start that ends before the
/// token `p`. A step is a token with the spaces before it, or a whole unit.
fn first_before(units: &crate::supertoken::SuperContext, toks: &[Token], p: usize, steps: usize) -> usize {
    let limit = match (toks.get(p), toks.last()) {
        (Some(next), _) => next.start(),
        (None, Some(last)) => last.end(),
        (None, None) => return 0,
    };
    let mut first = p;
    for _ in 0..steps {
        if first == 0 {
            break;
        }
        first = first.saturating_sub(2);
        // A unit that goes on past the position is not in the run.
        let opens = units.holding(first).filter(|h| h.unit.end <= limit).map(|h| h.unit.start).min();
        if let Some(start) = opens {
            first = first.min(toks.partition_point(|t| t.start() < start));
        }
    }
    first
}

/// A zero-width sub-pattern assertion: keep a state when `inner` matches at
/// the position, without advancing it.
///
/// Looking ahead runs `inner` from the position and asks only whether any
/// state survives. Looking behind asks a different question - whether `inner`
/// matches with its end at the position, not its start - so it tries each
/// start in a window and requires the run to land exactly there. The window is
/// bounded by the sub-pattern's longest match, which is why an unbounded one
/// is rejected at parse time rather than scanning the whole prefix.
///
/// The probe's own bindings are discarded: the surviving state keeps the
/// registers and position it arrived with, so an assertion is a filter and
/// never a capture.
#[allow(clippy::too_many_arguments)]
fn assert_zero_width(
    inner: &Pattern,
    neg: bool,
    look: crate::ast::Look,
    input: &[u8],
    toks: &[Token],
    end: usize,
    states: Vec<State>,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> Vec<State> {
    use crate::ast::Look;
    let steps = crate::nfa::bounded_steps(inner).unwrap_or(0);
    // The units that a run before a position can have.
    let units = fields.supers.filter(|_| inner.any_atom(&|a| matches!(a, Atom::Unit(..))));
    // A sub-pattern that can start with spaces is tried from the spaces before
    // a token, which tries it from the token too.
    let on_space = inner.opens_with_byte_span();
    let with_space = |j: usize, first: usize| {
        if on_space && j > first && toks[j - 1].kind == TokenKind::Whitespace { j - 1 } else { j }
    };
    states
        .into_iter()
        .filter(|s| {
            let p = skip_ws(toks, s.pos(), end);
            let hit = match look {
                Look::Ahead => {
                    let from = if on_space && s.inside == 0 { s.pos() } else { p };
                    probe_matches(inner, from, &s.env, input, toks, end, absent, regs, fields)
                }
                Look::Time(ref time) => crate::timeline::time_matches(time, inner, input, toks, p),
                Look::Within { window, at_least, at_most } => {
                    // The next `window` significant tokens, this one first.
                    // Each is a start position the sub-pattern is tried at, so
                    // the question is how many of them it matches at rather
                    // than whether it matches exactly here.
                    let mut tried = 0usize;
                    let mut found = 0usize;
                    let mut j = p;
                    // One past the top is already a failure, so counting stops
                    // there; with no top, the first hit that meets the bottom
                    // settles it.
                    let enough = at_most.map_or(at_least, |hi| hi + 1);
                    while j < end && tried < window && found < enough {
                        if toks[j].kind != TokenKind::Whitespace {
                            tried += 1;
                            let from = with_space(j, s.pos());
                            if probe_matches(
                                inner, from, &s.env, input, toks, end, absent, regs, fields,
                            ) {
                                found += 1;
                            }
                        }
                        j += 1;
                    }
                    found >= at_least && at_most.is_none_or(|hi| found <= hi)
                }
                Look::InGroup { at_least, at_most } => {
                    // The region is the group opening here, so the lexer's
                    // bracket pairing gives its extent and nothing in the
                    // pattern does. A position opening no group has an empty
                    // region, whose count is zero under either polarity.
                    let mut interior = p..p;
                    if p < end
                        && matches!(toks[p].kind, TokenKind::Open(_))
                        && let Some(m) = toks[p].mate()
                        && m < end
                    {
                        interior = p + 1..m;
                    }
                    let (open, close) = (interior.start, interior.end);
                    let mut found = 0usize;
                    // One past the top is already a failure, so counting stops
                    // there; with no top, the first hit that meets the bottom
                    // settles it.
                    let enough = at_most.map_or(at_least, |hi| hi + 1);
                    for j in interior {
                        if found >= enough {
                            break;
                        }
                        if toks[j].kind == TokenKind::Whitespace {
                            continue;
                        }
                        // The region's close is the sub-pattern's end, so a
                        // counted match cannot run past the bracket bounding
                        // the region it is counted in.
                        let from = with_space(j, open);
                        if probe_matches(
                            inner, from, &s.env, input, toks, close, absent, regs, fields,
                        ) {
                            found += 1;
                        }
                    }
                    found >= at_least && at_most.is_none_or(|hi| found <= hi)
                }
                Look::Behind => {
                    // Every token index that could start a match ending at p.
                    // `steps` counts significant tokens, and whitespace only
                    // widens the span, so scanning back twice that many token
                    // slots covers it. A whole unit is one step of any number of
                    // tokens.
                    let lo = match units {
                        None => p.saturating_sub(steps.saturating_mul(2)),
                        Some(units) => first_before(units, toks, p, steps),
                    };
                    (lo..p).any(|j| {
                        if toks[j].kind == TokenKind::Whitespace && !on_space {
                            return false;
                        }
                        // Carried like the other probes, but read rather than
                        // only tested: looking behind asks where the run ended
                        // and not merely whether it ran, so the states are
                        // needed and `probe_matches` cannot answer it.
                        let mut probe = PROBE.with(|b| std::mem::take(&mut *b.borrow_mut()));
                        probe.clear();
                        probe.push(State {
                            at: token_index(j),
                            inside: 0,
                            env: s.env.clone(),
                            rank: Rank::default(),
                            hist: None,
                        });
                        let mut out = advance(inner, input, toks, p, probe, absent, regs, fields);
                        let hit = out.iter().any(|r| skip_ws(toks, r.pos(), p) == p);
                        out.clear();
                        PROBE.with(|b| *b.borrow_mut() = out);
                        hit
                    })
                }
            };
            hit != neg
        })
        .collect()
}

fn guard(
    lit: &str,
    neg: bool,
    input: &[u8],
    toks: &[Token],
    end: usize,
    states: Vec<State>,
    absent: &HashSet<Vec<u8>>,
) -> Vec<State> {
    // A literal the prefilter proved is nowhere in the input resolves every
    // state at once with no positional scan: a positive guard fails (the
    // literal it requires cannot appear), a negative guard passes (the
    // literal it forbids is confirmed absent).
    if absent.contains(lit.as_bytes()) {
        return if neg { states } else { Vec::new() };
    }
    states
        .into_iter()
        .filter(|s| {
            let p = skip_ws(toks, s.pos(), end);
            let from = if p < toks.len() { toks[p].start() } else { input.len() };
            // Positive guard keeps a state where the literal is present ahead;
            // negative guard keeps it where the literal is absent.
            crate::byte_simd::contains(&input[from..], lit.as_bytes()) != neg
        })
        .collect()
}

/// Collapse states sharing a position and register environment, keeping the
/// preferred one.
///
/// Identity is `(pos, env)`, so two derivations that arrived the same way are
/// one state with one future; which of them is kept decides only the
/// preference carried forward, and [`cmp_rank`] picks it. Keeping whichever
/// arrived first instead would be right only while branches are walked in
/// order, and is wrong as soon as a greedy repetition reaches a position by
/// two paths of different length.
fn dedup(mut states: Vec<State>) -> Vec<State> {
    // A set of zero or one state has no duplicate to remove, so skip the
    // allocation. Bind and the atom-bind path produce one-state sets
    // constantly, so this removes a per-call allocation from the hot path of
    // every register-binding scan.
    if states.len() <= 1 {
        return states;
    }
    // A short set is compared state by state in its own vector, for the reasons
    // [`Seen`] gives. The states before `kept` differ, and those from `kept` to
    // `next` are dropped.
    if states.len() <= SEEN_LINEAR {
        let mut kept = 1;
        for next in 1..states.len() {
            match states[..kept].iter().position(|s| *s == states[next]) {
                Some(same) if cmp_rank(&states[next].rank, &states[same].rank).is_lt() => states.swap(same, next),
                Some(_less_preferred) => {}
                None => {
                    states.swap(kept, next);
                    kept += 1;
                }
            }
        }
        states.truncate(kept);
        return states;
    }
    // The crate's own hash rather than SipHash, for the reason the single-pass
    // engine's register-dedup set uses it: a state's key carries its whole
    // register map, and this runs on every arm of every step. The map is an
    // index only - `out` holds the states in first-seen order - so which
    // bucket a state lands in cannot reach the answer.
    //
    // The map is built here and sized to this call. Keeping one per thread and
    // clearing it instead was measurably worse: a hash map clears in the size
    // of its capacity rather than its length, so one pattern that briefly
    // reaches a wide set leaves every later two-state dedup clearing the whole
    // retained table.
    let mut at: std::collections::HashMap<State, usize, crate::fxhash::FxBuild> =
        std::collections::HashMap::with_capacity_and_hasher(
            states.len(),
            crate::fxhash::FxBuild::process(),
        );
    let mut out: Vec<State> = Vec::with_capacity(states.len());
    for s in states {
        match at.get(&s) {
            Some(&i) => {
                if cmp_rank(&s.rank, &out[i].rank).is_lt() {
                    out[i] = s;
                }
            }
            None => {
                at.insert(s.clone(), out.len());
                out.push(s);
            }
        }
    }
    out
}

/// Match the inner pattern only at the start of the k-th comma-
/// delimited field. `@k` anchors to the input's field structure, so a
/// state advances only when its position is that field's first token.
#[allow(clippy::too_many_arguments)]
fn field_match(
    k: usize,
    inner: &Pattern,
    input: &[u8],
    toks: &[Token],
    end: usize,
    states: Vec<State>,
    absent: &HashSet<Vec<u8>>,
    regs: &[String],
    fields: &Fields<'_>,
) -> Vec<State> {
    let mut out = Vec::new();
    for s in states {
        let p = skip_ws(toks, s.pos(), end);
        if is_field_start(end, p, k, fields) {
            let init = vec![State { at: token_index(p), inside: s.inside, env: s.env, rank: s.rank, hist: s.hist }];
            out.extend(advance(inner, input, toks, end, init, absent, regs, fields));
        }
    }
    dedup(out)
}

/// Whether token position `p` begins the k-th comma-delimited field. `@0` and
/// `@1` both name the first field.
fn is_field_start(end: usize, p: usize, k: usize, fields: &Fields<'_>) -> bool {
    if p >= end {
        return false;
    }
    fields.field_starts.is_some_and(|f| f.get(p).copied() == Some(k.max(1) as u32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    /// About `bytes` bytes of lines that contain `the` many times and two
    /// strings each, the first 96 KB of them at a line's start and the rest
    /// indented, so a cut across the cores cuts the rest after its indents;
    /// `narwhal` once, past the middle.
    fn dense_text(bytes: usize) -> Vec<u8> {
        let mut s = String::new();
        let mut i = 0usize;
        let mut surfaced = false;
        while s.len() < bytes {
            let indent = if s.len() < 96 << 10 { "" } else { "  " };
            s.push_str(&format!("{indent}the key_{i} = \"the value {i}\" and the \"x\" the end\n"));
            if !surfaced && s.len() > bytes * 2 / 3 {
                s.push_str("  a narwhal surfaced\n");
                surfaced = true;
            }
            i += 1;
        }
        s.into_bytes()
    }

    /// Whether a scan of `pattern` through `input`, which finds `expected`,
    /// took `rung` on the scan's ladder. The rungs are kept for the whole
    /// process and another test may take them, so the scan runs again, up to
    /// three times, until the rungs it kept are read.
    fn takes_rung(pattern: &Pattern, input: &crate::lattice::Input<'_>, expected: &[Span], rung: &str) -> bool {
        let _recording = crate::trace::Recording::start();
        for _attempt in 0..3 {
            assert_eq!(crate::scan_in(pattern, input), expected, "the scan through the lattice finds the bytes' matches");
            if crate::trace::take_recorded().iter().any(|kept| kept.ladder == "scan" && kept.rung == rung) {
                return true;
            }
        }
        false
    }

    /// A pattern whose every match needs a token or a supertoken that only
    /// another kind of file has is refused over text, and the message names
    /// the file. A pattern that can match in text is not.
    #[test]
    fn a_pattern_for_another_kind_of_file_is_refused_over_text_by_name() {
        for (pattern, file) in [
            (r"\{string}", "structured data, such as JSON"),
            (r"\{name} \N", "structured data, such as JSON"),
            (r#"@super:member "memory""#, "structured data, such as JSON"),
            (r"\{member}{name=memory}", "structured data, such as JSON"),
            (r"\{null}", "a database or structured data, such as JSON"),
            (r"\{rowid}", "a database"),
            (r"@super:row{rowid=1} \N", "a database"),
            (r"\{row}", "a picture or a database"),
            (r"\{pixel}", "a picture"),
            ("@edge>32", "a picture"),
            (r"\{sample}{>5}:v", "sound"),
            ("@super:silence", "sound"),
            (r"(\{note_on})+", "a MIDI file"),
            (r"(\{call}){2}", "machine code"),
            (r"\{atom}", "bit fields"),
            (r"\{vertex}", "a 3D model"),
            (r"\{value}", "a 3D model or a DICOM file"),
            (r"\{string} | \{note_on}", "a MIDI file or structured data, such as JSON"),
            (r#"("a" \{string} \{boolean})~1"#, "structured data, such as JSON"),
        ] {
            let parsed = parse(pattern).unwrap_or_else(|e| panic!("{pattern}: {e}"));
            let message = format!("the pattern is for {file}, and the input is read as text");
            assert_eq!(refusal_over_text(&parsed), Some(message), "{pattern}");
        }
        for pattern in [
            r"\W \N",
            r"@super:numeric \N",
            r"\{string} | \Q",
            r"[\{string} \Q]",
            r"\{string}? \N",
            r"\{string}* \N",
            r"\N !~(\{string})",
            r#"("a" \{string} "b")~1"#,
        ] {
            let parsed = parse(pattern).unwrap_or_else(|e| panic!("{pattern}: {e}"));
            assert_eq!(refusal_over_text(&parsed), None, "{pattern}");
        }
    }

    /// With the lex kept, a word on nearly every line costs the word-literal
    /// route more than the walk of the kept lex: the route reads its first
    /// stretch, stops, and the walk answers as the bytes do. A word the input
    /// contains once costs the route less, and it goes on and answers.
    #[test]
    fn a_dense_word_route_stops_for_the_kept_walk_and_a_rare_one_goes_on() {
        let bytes = dense_text(1 << 20);
        let input = crate::lattice::Input::new(&bytes);
        std::hint::black_box(crate::scan_in(&parse(r"\W").expect("parses"), &input));
        assert!(input.read().kept_parts().is_some(), "the lex is kept");
        let dense = parse("\"the\"").expect("parses");
        let expected = crate::scan(&dense, &bytes);
        assert!(expected.len() > 50_000, "the word is on nearly every line");
        assert!(takes_rung(&dense, &input, &expected, "a word literal route, stopped after its first stretch"), "the dense word's route stopped");
        let rare = parse("\"narwhal\"").expect("parses");
        let expected = crate::scan(&rare, &bytes);
        assert_eq!(expected.len(), 1, "the input contains the rare word once");
        assert!(takes_rung(&rare, &input, &expected, "a word literal route, no lex"), "the rare word's route went on and answered");
    }

    /// With readings kept and no lex, the word-literal route is not priced: the
    /// dense word's route, which the walk of a kept lex stops, reads the whole
    /// input and answers as the bytes do.
    #[test]
    fn a_dense_word_route_goes_on_with_only_readings_kept() {
        let bytes = dense_text(1 << 20);
        let input = crate::lattice::Input::new(&bytes);
        let read = input.read();
        std::hint::black_box(read.present());
        std::hint::black_box(read.restarts());
        std::hint::black_box(read.scan_tokens());
        drop(read);
        assert!(input.read().kept_parts().is_none(), "no lex is kept");
        let dense = parse("\"the\"").expect("parses");
        let expected = crate::scan(&dense, &bytes);
        assert!(takes_rung(&dense, &input, &expected, "a word literal route, no lex"), "the dense word's route went on and answered");
    }

    /// The answers a sweep keeps are counted by the memory limit, and readings
    /// that need the room they take get it: the limit gives the held answers
    /// back, as it gives back what was read least recently, and the next sweep
    /// finds none held and makes them anew.
    #[test]
    fn held_answers_are_counted_and_given_back_when_the_limit_needs_room() {
        use crate::lattice::memory::{Accountant, Keeper, Memory};
        static HERE: Accountant = Accountant::new(false);
        let line: &[u8] = b"alpha 12 beta, gamma 345 delta = epsilon 6.\n";
        let bytes: Vec<u8> = line.iter().copied().cycle().take(1 << 16).collect();
        let readings = crate::lattice::ByteCuts::of(&bytes).size() + std::mem::size_of::<crate::lattice::ContentKey>();
        let held = std::sync::Arc::new(HeldStarts::new_in(&HERE));
        let mut lent = held.lend();
        assert!(lent.answers.is_empty(), "nothing is held before a sweep");
        lent.answers.resize(readings / std::mem::size_of::<StartMatch>(), Some(7));
        let counted = lent.answers.capacity() * std::mem::size_of::<StartMatch>();
        HERE.set(Memory::Bytes((readings + counted / 2) as u64));
        held.keep(lent);
        assert!(held.keeps_any(), "the answers are held after the sweep");
        assert_eq!(HERE.kept(), counted as u64, "and counted by the limit");
        // The byte cuts and the key of an input need room the held answers take.
        let input = crate::lattice::Input::with(&bytes, std::sync::Arc::new(crate::lattice::Lattice::new_in(&HERE)));
        assert!(input.read().cuts().size() > 0);
        assert_eq!(input.lattice().size(), readings, "the cuts and the key are kept");
        assert!(!held.keeps_any(), "the held answers were given back to make room");
        assert_eq!(HERE.kept(), readings as u64, "the limit counts the lattice's readings alone");
        assert!(held.lend().answers.is_empty(), "the next sweep finds none held");
    }

    /// A thread lends out its answers and holds them again while another gives
    /// them back to the limit over and over, as the limit does when it needs
    /// room: each lend finds what the last keep left or nothing, and once both
    /// threads end the limit counts exactly what is held.
    #[test]
    fn held_answers_given_back_from_another_thread_while_sweeps_hold_them_stay_counted() {
        use crate::lattice::memory::{Accountant, Keeper, Memory};
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let held = std::sync::Arc::new(HeldStarts::new_in(&HERE));
        let sweeping = std::sync::atomic::AtomicBool::new(true);
        let given_back = std::thread::scope(|scope| {
            let giver = scope.spawn(|| {
                let mut given = 0_usize;
                while sweeping.load(std::sync::atomic::Ordering::SeqCst) {
                    given += usize::from(held.drop_all());
                }
                given
            });
            for k in 0..20_000_usize {
                let mut lent = held.lend();
                assert!(lent.answers.iter().all(|answer| *answer == Some(k.wrapping_sub(1))), "a lend finds the last keep's answers or none");
                lent.answers.clear();
                lent.answers.resize(1 + (k & 63), Some(k));
                held.keep(lent);
            }
            sweeping.store(false, std::sync::atomic::Ordering::SeqCst);
            giver.join().expect("the thread giving answers back does not panic")
        });
        let still = held.lend();
        assert_eq!(HERE.kept(), 0, "with the answers lent out the limit counts nothing: {given_back} given back");
        held.keep(still);
        let counted = if held.keeps_any() { HERE.kept() } else { 0 };
        assert_eq!(held.drop_all(), counted > 0, "what is held is what is counted");
        assert_eq!(HERE.kept(), 0, "and once given back nothing is counted");
    }

    /// A sweep writes every answer it reads, so what a longer sweep left held
    /// is never read by a shorter one: on one thread, sweeps of a long input, a
    /// shorter one across the cores, a short one on this thread and the long
    /// one again each find what the same sweep finds on a thread of its own,
    /// where nothing is held yet.
    #[test]
    fn a_sweep_over_held_answers_finds_what_a_sweep_made_anew_finds() {
        let line: &[u8] = b"alpha 12 beta, gamma 345 delta = epsilon 6.\n";
        let long: Vec<u8> = line.iter().copied().cycle().take(line.len() << 13).collect();
        let other: &[u8] = b"one 7 two, 88 three\n";
        let shorter: Vec<u8> = other.iter().copied().cycle().take(other.len() << 12).collect();
        let short: Vec<u8> = line.iter().copied().cycle().take(line.len() << 2).collect();
        let pattern = &parse(r"(\W \N \W)~1").expect("the pattern parses");
        let inputs: [&[u8]; 4] = [&long, &shorter, &short, &long];
        let made_anew: Vec<Vec<Span>> = std::thread::scope(|scope| {
            inputs
                .iter()
                .map(|&bytes| scope.spawn(move || scan_set_reachability(pattern, bytes)).join().expect("a sweep on a thread of its own"))
                .collect()
        });
        for (&bytes, want) in inputs.iter().zip(&made_anew) {
            assert!(!want.is_empty(), "the pattern matches in every input");
            assert_eq!(&scan_set_reachability(pattern, bytes), want, "{} bytes, swept over what the sweep before held", bytes.len());
        }
    }

    /// A raw search of one word reads its input's first [`WORD_PREFIX`] bytes by
    /// the raw search and goes on by the split's column where [`COLUMN_MATCHES`]
    /// matches start there and by the raw search where fewer do, and either way
    /// finds the spans the raw search finds: through an input with nothing
    /// kept, its readings kept, its lex kept and its lex and column kept, and in
    /// a scan of its bytes; at the cut and one match short of it, with a match
    /// crossing the prefix's end, one starting at its last byte and one at the
    /// byte past it; and over an input of the prefix's length, which the raw
    /// search reads whole. A run of two words as dense keeps to the raw search,
    /// and a word under `(?i)` to its column first.
    #[test]
    fn a_word_s_first_read_finds_the_spans_the_raw_search_finds() {
        type Keep = fn(&crate::lattice::Input<'_>);
        let kept: [(&str, Keep); 4] = [
            ("nothing kept", |_input| {}),
            ("the readings kept", |input| {
                std::hint::black_box(input.read().scan_tokens());
            }),
            ("the lex kept", |input| {
                std::hint::black_box(input.read().tokens());
            }),
            ("the lex and the column kept", |input| {
                let read = input.read();
                std::hint::black_box(read.tokens());
                std::hint::black_box(read.column());
            }),
        ];
        let parsed = |source: &str| match crate::parse_bytes(source) {
            Ok(pattern) => pattern,
            Err(why) => panic!("{source}: {}", why.msg),
        };
        let raw = |pattern: &Pattern, bytes: &[u8]| match raw_spans(pattern, bytes, 0) {
            Some(spans) => spans,
            None => panic!("a raw search"),
        };
        // `count` matches of the word at the start, then spaces to `len` bytes
        // with the word put at each of `at`.
        let built = |count: usize, len: usize, at: &[usize]| -> Vec<u8> {
            let mut bytes = b"TRACE ".repeat(count);
            bytes.resize(len, b' ');
            for &place in at {
                bytes[place..place + 5].copy_from_slice(b"TRACE");
            }
            bytes
        };
        let word = parsed(r"\bTRACE\b");
        let edge = WORD_PREFIX;
        // Each input and how its first read goes on: by the column, by the raw
        // search, or with no first read.
        let cases: [(&str, Vec<u8>, Option<bool>); 6] = [
            ("a match crossing the prefix's end", built(10, edge + 1000, &[edge - 2, edge + 500]), Some(false)),
            ("a match at the prefix's last byte", built(10, edge + 1000, &[edge - 1]), Some(false)),
            ("a match at the byte past the prefix", built(10, edge + 1000, &[edge]), Some(false)),
            ("the cut's matches", built(COLUMN_MATCHES, edge + 1000, &[edge - 2, edge + 500]), Some(true)),
            ("one match short of the cut", built(COLUMN_MATCHES - 1, edge + 1000, &[edge + 500]), Some(false)),
            ("an input of the prefix's length", built(COLUMN_MATCHES, edge, &[]), None),
        ];
        for (what, bytes, way) in &cases {
            let want = raw(&word, bytes);
            let went = match first_read(&word, bytes) {
                Some(FirstRead::ByColumn) => Some(true),
                Some(FirstRead::Spans(spans)) => {
                    assert_eq!(spans, want, "{what}: the raw search on from the prefix");
                    Some(false)
                }
                None => None,
            };
            assert_eq!(went, *way, "{what}: by the column, by the raw search, or no first read");
            for (state, keep) in kept {
                let input = crate::lattice::Input::new(bytes);
                keep(&input);
                assert_eq!(crate::scan_in(&word, &input), want, "{what}, {state}");
            }
            assert_eq!(crate::scan(&word, bytes), want, "{what}, a scan of the bytes");
        }
        let dense = b"TRACE x ".repeat((WORD_PREFIX >> 3) + 100);
        for source in [r"\bTRACE\s+x\b", r"(?i)\btrace\b"] {
            let pattern = parsed(source);
            assert!(first_read(&pattern, &dense).is_none(), "{source} has no first read");
            let want = raw(&pattern, &dense);
            assert_eq!(crate::scan_in(&pattern, &crate::lattice::Input::new(&dense)), want, "{source}");
            assert_eq!(crate::scan(&pattern, &dense), want, "{source}, a scan of the bytes");
        }
    }

    /// Keeping the registers inline must not widen a match, because every match
    /// of every pattern carries them and most patterns bind none. Two spans are
    /// sixteen bytes and the shared form's fat pointer is sixteen, so the two
    /// variants are the same width and the enum is the width of the `Vec` it
    /// replaced. On a 32-bit target a `Vec` is twelve bytes and the two spans
    /// sixteen, so the two are the same width only where a word is 64 bits.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn keeping_registers_inline_does_not_widen_a_match() {
        assert_eq!(
            size_of::<Regs>(),
            size_of::<Vec<Span>>(),
            "Regs is {} bytes against a Vec's {}",
            size_of::<Regs>(),
            size_of::<Vec<Span>>()
        );
        // The bindings under a repetition are one word, a null pointer for
        // every match of a pattern that binds none under one.
        assert_eq!(size_of::<Match>(), 64, "a match is {} bytes", size_of::<Match>());
    }

    /// A match moved past 4 GiB keeps every offset through every accessor; the
    /// same spans reached two ways, or given whole, compare equal; and moved
    /// back under 4 GiB it is the match it was, its registers its own again.
    /// Offsets past 4 GiB need a 64-bit `usize`.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_match_moved_past_four_gib_keeps_its_offsets() {
        let names: std::sync::Arc<[String]> = std::sync::Arc::from(vec!["a".to_string(), "b".to_string()]);
        let registers = |pairs: [(u32, u32); 2]| Regs::from_slice(&pairs.map(|(start, end)| Span { start, end }));
        let near = Match::bound(3, 9, registers([(3, 5), (6, 9)]), std::sync::Arc::clone(&names));
        let by = 4_500_000_000usize;
        let far = near.clone().shifted(by);
        let wide = |start: usize, end: usize| WideSpan { start: by + start, end: by + end };
        assert_eq!(far.span(), wide(3, 9));
        assert_eq!(far.captures(), vec![wide(3, 5), wide(6, 9)]);
        assert_eq!(far.capture(1), Some(wide(6, 9)));
        assert_eq!(far.capture_named("a"), Some(wide(3, 5)));
        assert_eq!(far.group_span("b"), Some(wide(6, 9)));
        let other = Match::bound(0, 6, registers([(0, 2), (3, 6)]), std::sync::Arc::clone(&names)).shifted(by + 3);
        assert_eq!(other, far, "the same spans reached by another shift");
        let given = Match::bound(by + 3, by + 9, registers([(7, 7), (1, 1)]), std::sync::Arc::clone(&names)).with_wide(far.captures());
        assert_eq!(given, far, "the same spans given whole, whatever the match's own registers were");
        assert_eq!(far.remapped(|start| start - by, |end| end - by), near, "moved back under 4 GiB");
    }

    /// A match whose registers end past 4 GiB has no narrow spans to write
    /// through, so asking for them is refused rather than handing out spans
    /// nothing reads. Offsets past 4 GiB need a 64-bit `usize`.
    #[test]
    #[cfg(target_pointer_width = "64")]
    #[should_panic(expected = "past 4 GiB")]
    fn the_narrow_registers_of_a_match_past_four_gib_are_refused() {
        let names: std::sync::Arc<[String]> = std::sync::Arc::from(vec!["a".to_string()]);
        let mut far = Match::bound(0, 2, Regs::from_slice(&[Span { start: 0, end: 2 }]), names).shifted(4_500_000_000);
        far.captures_mut();
    }

    /// A register that took no part in a match keeps its span when the match
    /// is moved, under 4 GiB and past it, so a match found over a window and
    /// moved to the input's offsets equals the one found over the whole input.
    #[test]
    fn a_register_that_took_no_part_is_not_moved_with_its_match() {
        let pattern = crate::parse("(\\W:a \"x\") | \\N:b").expect("the test's own pattern parses");
        let input = b"pad 42";
        let whole = captures(&pattern, input, &scan(&pattern, input));
        assert_eq!(whole.len(), 1, "the number is the one match");
        assert_eq!(whole[0].capture_named("a"), None, "the word's branch took no part");
        let window = &input[4..];
        let moved: Vec<Match> = captures(&pattern, window, &scan(&pattern, window)).into_iter().map(|m| m.shifted(4)).collect();
        assert_eq!(moved, whole, "found over the window and moved");
        // Offsets past 4 GiB need a 64-bit `usize`.
        #[cfg(target_pointer_width = "64")]
        {
            let by = 4_500_000_000usize;
            let far = whole[0].clone().shifted(by);
            assert_eq!(far.captures()[0], whole[0].captures()[0], "moved past 4 GiB");
            assert_eq!(far.remapped(|start| start - by, |end| end - by), whole[0], "moved back under 4 GiB");
        }
    }

    /// The two ways of keeping registers give the same answers, at every count
    /// either can keep, and a match compares by its registers and not by how
    /// it keeps them.
    #[test]
    fn registers_read_the_same_inline_and_shared() {
        let spans: Vec<Span> =
            (0..8u32).map(|i| Span { start: i * 10, end: i * 10 + 4 }).collect();
        for n in 0..=spans.len() {
            let regs = Regs::from_slice(&spans[..n]);
            assert_eq!(regs.as_slice(), &spans[..n], "{n} registers read back");
            assert_eq!(regs.len(), n, "{n} registers counted");
            let shared = Regs::Shared(spans[..n].into());
            assert_eq!(regs, shared, "{n} registers compare the same however kept");
            let as_counted = match n {
                0 => matches!(regs, Regs::None),
                1..=INLINE_REGS => matches!(regs, Regs::Inline(..)),
                _ => matches!(regs, Regs::Shared(_)),
            };
            assert!(as_counted, "{n} registers kept the way its count calls for");
            // No registers is the commonest match in the crate and is built by
            // a path that does nothing else, so it must cost a discriminant
            // and not a zeroed array.
            assert!(matches!(Regs::none(), Regs::None), "no registers carries nothing");
            // Writing through the shared form must not reach another owner of
            // the same spans.
            let mut mine = shared.clone();
            let theirs = Regs::Shared(spans[..n].into());
            for sp in mine.as_mut_slice() {
                sp.start += 1;
            }
            assert_eq!(theirs.as_slice(), &spans[..n], "{n} registers left alone");
            assert!(
                mine.iter().zip(&spans[..n]).all(|(a, b)| a.start == b.start + 1),
                "{n} registers written through"
            );
        }
    }

    /// A scan with its captures resolved, so a test reads a match the way a
    /// caller wanting the registers does.
    fn run(pattern: &str, input: &str) -> Vec<Match> {
        let p = parse(pattern).unwrap();
        let spans = scan(&p, input.as_bytes());
        captures(&p, input.as_bytes(), &spans)
    }

    /// A binding constrains nothing, so the anchored ladders answer a pattern
    /// that binds exactly as they answer its unbound twin, and both match the
    /// scan. The rung that makes them fast must not make them differ.
    #[test]
    fn the_anchored_ladders_answer_a_binding_pattern_as_they_answer_its_twin() {
        let mut text = String::new();
        for i in 0..300u32 {
            text.push_str(&format!("let value_{i} = {} ; call_{i}(alpha, beta) ;\n", i * 37));
        }
        let input = text.as_bytes();
        // The last pair matches nowhere - the corpus contains no `!` - so the
        // ladders are checked for a verdict of no match as well as for a span.
        for (bound, bare) in [
            ("\\W:name \"=\"", "\\W \"=\""),
            ("\"let\" \\W:v \"=\"", "\"let\" \\W \"=\""),
            ("\\W:w", "\\W"),
            ("\\N:n", "\\N"),
            ("\\W:w \"!\"", "\\W \"!\""),
        ] {
            let (b, u) = (parse(bound).expect(bound), parse(bare).expect(bare));
            let spans = scan(&u, input);
            assert_eq!(scan(&b, input), spans, "scan {bound}");
            assert_eq!(is_match(&b, input), !spans.is_empty(), "is_match {bound}");
            assert_eq!(is_match(&u, input), !spans.is_empty(), "is_match {bare}");
            let first = spans.first().copied();
            assert_eq!(routed_first(&b, input).flatten(), first, "first {bound}");
            assert_eq!(routed_first(&u, input).flatten(), first, "first {bare}");
            // From past the first match, so the ladder is answering about the
            // second rather than repeating the first.
            let at = first.map_or(0, |s| s.end());
            let next = spans.iter().find(|s| s.start() >= at).copied();
            assert_eq!(routed_first_at(&b, input, at).flatten(), next, "at {bound}");
            assert_eq!(routed_first_at(&u, input, at).flatten(), next, "at {bare}");
        }
    }

    /// The soonest-ending match of a flat shape is its leftmost, so the
    /// positional half of the ladder may take the windows - and must report
    /// what the whole scan's first match is when it does.
    #[test]
    fn the_positional_ladder_takes_the_windows_and_answers_what_the_scan_does() {
        let mut text = String::new();
        for i in 0..300u32 {
            text.push_str(&format!("call_{i}(alpha) ; let value_{i} = {i} ;\n"));
        }
        let input = text.as_bytes();
        // Each opens with a literal, so the windows answer them, and none has a
        // byte route of its own: this is the rung under test.
        for src in ["\"let\" \\W \"=\"", "\"let\" \\W:v \"=\"", "\"let\" \\W"] {
            let p = parse(src).expect(src);
            let first = scan(&p, input).first().copied();
            assert!(first.is_some(), "{src} matches the corpus");
            assert_eq!(routed_first_positional(&p, input).flatten(), first, "{src}");
            assert_eq!(crate::shortest_match(&p, input), first.map(|s| s.end()), "{src}");
        }
    }

    #[test]
    fn a_pattern_names_the_reading_its_empty_loops_take() {
        use crate::parser::parse_with_empty_loop;
        let spans = |ms: Vec<Span>| -> Vec<(usize, usize)> {
            ms.iter().map(|m| (m.start(), m.end())).collect()
        };
        let input = b"42 baz bar ";

        // The body's highest-priority branch is nullable and its sibling
        // consumes, which is the whole of where the two families differ. The
        // crate's reading drops the thread that matched empty, so the branch
        // that consumed wins and the loop runs on. The backtracking reading
        // takes that iteration and leaves the loop, so the match ends earlier
        // and a second one follows it.
        for src in [r"(\N? | \W)+ .", r"(\N? | \W)* ."] {
            let p = parse(src).expect("parses");
            assert_eq!(
                spans(scan_with_empty_loop(&p, input, EmptyLoop::Thompson)),
                vec![(0, 10)],
                "{src} under the crate's reading"
            );
            assert_eq!(
                spans(scan_with_empty_loop(&p, input, EmptyLoop::Perl)),
                vec![(0, 6), (7, 10)],
                "{src} under the backtracking reading"
            );
            // Naming no reading is naming the crate's.
            assert_eq!(spans(scan(&p, input)), vec![(0, 10)], "{src} unnamed");
        }

        // Two controls. Putting the consuming branch first leaves no choice
        // for a reading to make, and a body with no alternation offers no
        // branch to prefer; both read the same either way.
        for src in [r"(\W | \N?)+ .", r"(\N?)+ \W"] {
            let p = parse(src).expect("parses");
            assert_eq!(
                spans(scan_with_empty_loop(&p, input, EmptyLoop::Thompson)),
                spans(scan_with_empty_loop(&p, input, EmptyLoop::Perl)),
                "{src} reads the same either way"
            );
        }

        // A pattern with no nullable loop names a reading and keeps the
        // single-pass engine, because there is nothing on which the readings
        // could differ.
        let flat = parse(r"\W+ \N").expect("parses");
        assert!(!crate::nfa::empty_loop_needs_set_engine(&flat));

        // The directive is read off the front and does not enter the tree.
        let (p, mode) = parse_with_empty_loop(r"(?empty:perl)(\N? | \W)+ .").expect("parses");
        assert_eq!(mode, EmptyLoop::Perl);
        assert_eq!(p, parse(r"(\N? | \W)+ .").expect("parses"));
        assert_eq!(spans(scan_with_empty_loop(&p, input, mode)), vec![(0, 6), (7, 10)]);

        let (_, mode) = parse_with_empty_loop(r"\W+").expect("parses");
        assert_eq!(mode, EmptyLoop::Thompson, "the crate's reading is the default");

        let e = parse_with_empty_loop(r"(?empty:pcre)\W+").expect_err("names no reading");
        assert!(e.msg.contains("thompson"), "the error names the readings: {}", e.msg);
    }

    /// The matches of `src` over `input`, each with its longest end, as
    /// `(start, end, longest end)`, the one-match form checked against the other.
    fn with_longest_ends(src: &str, input: &[u8]) -> Vec<(usize, usize, usize)> {
        let p = parse(src).expect(src);
        let matches = captures(&p, input, &scan(&p, input));
        let ends = longest_ends(&p, input, &matches);
        for (m, &end) in matches.iter().zip(&ends) {
            assert_eq!(longest_end(&p, input, m), end, "{src} at {}", m.start);
        }
        matches.iter().zip(ends).map(|(m, end)| (m.start, m.end, end)).collect()
    }

    /// A match's longest end is the furthest end among the readings of the
    /// attempt that found it: past a shorter reading the pattern prefers, at
    /// its own end where no reading goes further, and under `\K` among the
    /// readings that report the match's start, however they meet a reading
    /// that reports another.
    #[test]
    fn a_longest_end_is_the_furthest_reading_of_the_matchs_attempt() {
        assert_eq!(with_longest_ends(r#""a" | "a" "b""#, b"a b"), [(0, 1, 3)]);
        assert_eq!(with_longest_ends(r"\W+?", b"foo bar"), [(0, 3, 7), (4, 7, 7)]);
        assert_eq!(with_longest_ends(r"\W \N??", b"foo 12 bar"), [(0, 3, 6), (7, 10, 10)]);
        assert_eq!(with_longest_ends(r"\N", b"1 22"), [(0, 1, 1), (2, 4, 4)]);
        assert_eq!(
            with_longest_ends(r"\W:x (=x)*?", b"the the the cat"),
            [(0, 3, 11), (4, 7, 11), (8, 11, 11), (12, 15, 15)],
            "a reading that reads a register back"
        );
        assert_eq!(with_longest_ends(r"\B(\W) | \B(\W) \N", b"(a) 12"), [(0, 3, 6)], "the set engine's readings");
        assert_eq!(with_longest_ends(r#""key" "=" \K \N+?"#, b"key = 42 43"), [(6, 8, 11)]);
        assert_eq!(with_longest_ends(r#""a" \K "b" | "a" "b" \K "c""#, b"a b c"), [(2, 3, 3)], "another start's reading does not count");
        assert_eq!(
            with_longest_ends(r#""a" \K "b" | ("a" "b" \K | "a" \K "b") "c" "d""#, b"a b c d"),
            [(2, 3, 7)],
            "a reading reporting the start is kept where it meets one reporting another"
        );
    }

    /// Some of a scan's matches, in the scan's order, read the ends they read
    /// among all of them, as a report's are once a flag has dropped the rest.
    #[test]
    fn a_longest_end_takes_any_of_the_scans_matches_in_order() {
        let input = b"k a b k c k d e f";
        for src in [r"\W+?", r#""k" \K \W+?"#, r"\B(\W) | \W"] {
            let p = parse(src).expect(src);
            let matches = captures(&p, input, &scan(&p, input));
            assert!(matches.len() > 2, "{src}");
            let all = longest_ends(&p, input, &matches);
            let some: Vec<Match> = matches.iter().skip(1).step_by(2).cloned().collect();
            let want: Vec<usize> = all.iter().skip(1).step_by(2).copied().collect();
            assert_eq!(longest_ends(&p, input, &some), want, "{src}");
        }
    }

    /// Both engines read the same longest ends where both take the pattern.
    #[test]
    fn the_two_engines_give_the_same_longest_end() {
        let input = b"foo 12 bar (x) 7 7 baz = 3 ; the the qux\n";
        for src in [r"\W", r"\W+?", r"\W \N??", r#""foo" | "foo" \N"#, r"(\W | \N)+?", r"\W:x (=x)*?", r"\N{1,2}?", r"\W \N? \W??"] {
            let p = parse(src).expect(src);
            let matches = captures(&p, input, &scan(&p, input));
            assert!(!matches.is_empty(), "{src}");
            crate::parallel_lex::lex_parallel_held(input, |toks| {
                let single_pass = crate::nfa::longest_ends_over(&p, input, toks, &matches).expect(src);
                let set = longest_ends_over(&p, input, toks, EmptyLoop::Thompson, &matches, Over::default(), false);
                assert_eq!(single_pass, set, "{src}");
            });
        }
    }

    /// A match found under the backtracking empty-loop reading gets its
    /// longest end under that reading.
    #[test]
    fn a_longest_end_takes_the_empty_loop_reading_its_match_was_found_under() {
        let input = b"42 baz bar ";
        let p = parse(r"(\N? | \W)+ .").expect("parses");
        let found = |empty: EmptyLoop| -> Vec<Match> { scan_with_empty_loop(&p, input, empty).into_iter().map(Match::from).collect() };
        assert_eq!(longest_ends_with_empty_loop(&p, input, EmptyLoop::Thompson, &found(EmptyLoop::Thompson)), [10]);
        let backtracking = found(EmptyLoop::Perl);
        assert_eq!(longest_ends_with_empty_loop(&p, input, EmptyLoop::Perl, &backtracking), [10, 10]);
        assert_eq!(longest_end_with_empty_loop(&p, input, EmptyLoop::Perl, &backtracking[0]), 10);
    }

    /// A longest end reads the lex its match was found on: under declared
    /// shapes, under a library kind, and over a lens's reading, on the engine
    /// that scan takes.
    #[test]
    fn a_longest_end_reads_the_lex_its_match_was_found_on() {
        let mut shapes = crate::custom::ShapeSet::new();
        shapes.declare("order = `[A-Z]{3}-[0-9]{4}`", crate::custom::Precedence::Before).expect("declare the shape");
        let p = crate::parser::parse_with_shapes(r"\{order} | \{order} \W", &shapes).expect("parses");
        let input = b"ABC-1234 x";
        let matches = captures_with_shapes(&p, input, &shapes, &scan_with_shapes(&p, input, &shapes));
        assert_eq!(matches.iter().map(|m| (m.start, m.end)).collect::<Vec<_>>(), [(0, 8)]);
        assert_eq!(longest_ends_with_shapes(&p, input, &shapes, &matches), [10]);
        assert_eq!(longest_end_with_shapes(&p, input, &shapes, &matches[0]), 10);
        assert_eq!(with_longest_ends(r"\{iban} | \{iban} \W", b"DE89370400440532013000 x"), [(0, 22, 24)], "a library kind's lex");

        let read = |lens: &str, bytes: &[u8]| crate::lens::read(bytes, &crate::lens::parse(lens).expect("a lens")).expect("reads");
        let p = parse(r"\W | \W \W").expect("parses");
        for (reading, want) in [(read("standard", b"foo bar"), [7, 7]), (read("json", br#"["foo bar"]"#), [9, 9])] {
            let spans = scan_reading(&p, &reading).expect("scans");
            let matches = captures_reading(&p, &reading, &spans).expect("resolves");
            assert_eq!(longest_ends_reading(&p, &reading, &matches).expect("reads"), want);
            assert_eq!(longest_end_reading(&p, &reading, &matches[0]).expect("reads"), want[0]);
        }
    }

    /// The registers and the longest end of a match over a structured reading
    /// are read at the token the scan took the match from, where an unquoted
    /// value's head starts at the byte its first word starts at: a YAML
    /// scalar, an XML element's text and a table's field, the smallest of each
    /// first, with a JSON string, whose head starts at its quote, beside them.
    #[test]
    fn a_capture_over_a_reading_is_read_at_the_token_the_scan_took() {
        let read = |lens: &str, bytes: &[u8]| crate::lens::read(bytes, &crate::lens::parse(lens).expect("a lens")).expect("reads");
        let p = parse(r"\{word}:w").expect("parses");
        // Each word of `bytes` read through `lens` is a match whose register is
        // the word and whose longest end is its end.
        let words_are_read = |lens: &str, bytes: &[u8], want: &[(usize, usize)]| {
            let reading = read(lens, bytes);
            let shown = String::from_utf8_lossy(bytes);
            let spans = scan_reading(&p, &reading).expect("scans");
            let matches = captures_reading(&p, &reading, &spans).expect("resolves");
            assert_eq!(matches.iter().map(|m| (m.start, m.end)).collect::<Vec<_>>(), want, "{lens} over {shown:?}");
            for m in &matches {
                assert_eq!(m.capture_named("w").map(|w| (w.start(), w.end())), Some((m.start, m.end)), "{lens} over {shown:?}");
            }
            let ends: Vec<usize> = want.iter().map(|&(_, end)| end).collect();
            assert_eq!(longest_ends_reading(&p, &reading, &matches).expect("reads"), ends, "{lens} over {shown:?}");
        };
        words_are_read("yaml", b"a: b", &[(3, 4)]);
        words_are_read("yaml", b"name: alice smith\nage: 30\n", &[(6, 11), (12, 17)]);
        words_are_read("xml", b"<a>b</a>", &[(3, 4)]);
        words_are_read("xml", b"<r n=\"x y\">alice smith</r>", &[(6, 7), (8, 9), (11, 16), (17, 22)]);
        words_are_read("csv", b"name,age\nbob,30\n", &[(9, 12)]);
        words_are_read("csv", b"name,age\nalice smith,30\n", &[(9, 14), (15, 20)]);
        words_are_read("json", br#"{"a": "b c"}"#, &[(7, 8), (9, 10)]);
        // A match that takes a value's head goes on past the words inside the
        // head, which the set engine the scan took reads and the single-pass
        // engine does not: the string "x" and the name after it. A register
        // over a head is the value whole, bound alone or with what comes
        // before it, though the match goes on past the words inside it.
        let bound = |m: &Match, name: &str| m.capture_named(name).map(|span| (span.start(), span.end()));
        let json = read("json", br#"{"a": "x", "b": "y"}"#);
        let p = parse(r"\{string}:s \{name}:n").expect("parses");
        let matches = captures_reading(&p, &json, &scan_reading(&p, &json).expect("scans")).expect("resolves");
        assert_eq!(
            matches.iter().map(|m| (m.start, m.end, bound(m, "s"), bound(m, "n"))).collect::<Vec<_>>(),
            [(6, 14, Some((6, 9)), Some((11, 14)))]
        );
        assert_eq!(longest_ends_reading(&p, &json, &matches).expect("reads"), [14]);
        let p = parse(r"(\{name} \{string}):x").expect("parses");
        let matches = captures_reading(&p, &json, &scan_reading(&p, &json).expect("scans")).expect("resolves");
        assert_eq!(matches.iter().map(|m| (m.start, m.end, bound(m, "x"))).collect::<Vec<_>>(), [(1, 9, Some((1, 9))), (11, 19, Some((11, 19)))]);
        let yaml = read("yaml", b"name: alice smith\nage: 30\n");
        let p = parse(r"\{string}:s").expect("parses");
        let matches = captures_reading(&p, &yaml, &scan_reading(&p, &yaml).expect("scans")).expect("resolves");
        assert_eq!(matches.iter().map(|m| (m.start, m.end, bound(m, "s"))).collect::<Vec<_>>(), [(6, 17, Some((6, 17)))]);
    }

    /// One round of what the registers of a pattern's matches over a reading
    /// cost, for a runner that calls it once per round: the file
    /// `TREX_READ_FIXTURE` names, or its member `TREX_READ_MEMBER` names where
    /// the file is a database, read through the lens `TREX_READ_LENS` names;
    /// the scan of the pattern `TREX_READ_PATTERN` names over that reading; the
    /// registers of its matches; and a copy of the bytes read as the control,
    /// in an order the round `TREX_ROUND` names rotates. Each arm prints its
    /// milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_READ_FIXTURE, TREX_READ_LENS, TREX_READ_PATTERN and TREX_ROUND"]
    fn what_the_registers_over_a_reading_cost() {
        let setting = |name: &str| match std::env::var(name) {
            Ok(value) => value,
            Err(e) => panic!("{name}: {e}"),
        };
        let round: usize = setting("TREX_ROUND").parse().expect("TREX_ROUND is a count");
        let file = std::fs::read(setting("TREX_READ_FIXTURE")).expect("the fixture reads");
        let data = match std::env::var("TREX_READ_MEMBER") {
            Ok(member) => {
                let opened = crate::sqlite::members(&file).expect("the database opens");
                opened.members.into_iter().find(|m| m.path == member).expect("TREX_READ_MEMBER names a member").bytes.to_vec()
            }
            Err(std::env::VarError::NotPresent) => file,
            Err(e) => panic!("TREX_READ_MEMBER: {e}"),
        };
        let lens = crate::lens::parse(&setting("TREX_READ_LENS")).expect("the lens parses");
        let pattern = parse(&setting("TREX_READ_PATTERN")).expect("the pattern parses");
        let reading = crate::lens::read(&data, &lens).expect("reads");
        let spans = scan_reading(&pattern, &reading).expect("scans");
        assert!(!spans.is_empty(), "the pattern matches over the reading");
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 3] = [
            ("scan", Box::new(|| drop(std::hint::black_box(scan_reading(&pattern, &reading).expect("scans"))))),
            ("registers", Box::new(|| drop(std::hint::black_box(captures_reading(&pattern, &reading, &spans).expect("captures"))))),
            ("copy", Box::new(|| drop(std::hint::black_box(data.clone())))),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// A span no match of the pattern opens at has no longest end.
    #[test]
    #[should_panic(expected = "a match of this pattern starts at a significant token of its lex")]
    fn a_span_that_is_not_a_match_has_no_longest_end() {
        assert!(longest_end(&parse(r"\W").expect("parses"), b"foo bar", &Match::plain(1, 2)) > 0);
    }

    /// Lines binding values to a few recurring keys: latencies near a
    /// hundred, sizes near a million, and one latency planted four orders
    /// above its kind.
    fn log_with_an_outlier() -> (String, usize) {
        let mut s = String::new();
        let mut planted = 0;
        for i in 0..240 {
            match i % 3 {
                0 => {
                    let v = if i == 150 { 5_000_000 } else { 90 + (i * 37) % 21 };
                    if i == 150 {
                        planted = s.len() + format!("svc_{} latency = ", i % 7).len();
                    }
                    // The value has no unit: a unit symbol one space
                    // after a number is that quantity's, and the number then
                    // belongs to a quantity token rather than to `\N`.
                    s.push_str(&format!("svc_{} latency = {v} ;\n", i % 7));
                }
                1 => s.push_str(&format!("svc_{} size = {} ;\n", i % 7, 1_000_000 + i)),
                _ => s.push_str(&format!("state: {} ;\n", if i % 2 == 0 { "ready" } else { "busy" })),
            }
        }
        (s, planted)
    }

    #[test]
    fn a_relative_magnitude_predicate_reads_its_threshold_from_the_window() {
        let (log, planted) = log_with_an_outlier();
        // Every size is six orders; every latency two; words one or two. A
        // window mean is between, so the planted latency at six and a
        // half orders clears it by two and the sizes do too - the window
        // knows neighborhoods, not keys.
        let m = run("\\N{>+2}", &log);
        assert!(m.iter().any(|m| m.start == planted), "the planted latency is found: {m:?}");
        assert!(m.iter().all(|m| log[m.start..m.end].len() >= 7), "only the large numbers: {m:?}");
        // Two standard deviations above the window, the same reading in the
        // window's own units.
        let m = run("\\N{>+2s}", &log);
        assert!(m.iter().any(|m| m.start == planted), "the planted latency clears two sigmas: {m:?}");
        // An absolute threshold still takes its route and compares the
        // magnitude itself.
        let m = run("\\N{mag>6}", &log);
        assert!(m.iter().all(|m| log[m.start..m.end].len() >= 7) && m.len() > 70, "{}", m.len());
    }

    #[test]
    fn a_keyed_relative_predicate_reads_the_history_of_that_keys_values() {
        let (log, planted) = log_with_an_outlier();
        // The baseline is the values bound to earlier `latency` keys, so the
        // sizes, which are large but bound to another key, are not outliers
        // and the planted latency is the one match.
        let m = run("\"latency\":k \"=\" \\N{>+1:k}", &log);
        assert_eq!(m.len(), 1, "{m:?}");
        assert!(log[m[0].start..m[0].end].starts_with("latency = 5000000"), "{m:?}");
        assert_eq!(m[0].end, planted + "5000000".len(), "the match ends at the planted value");
        // The first occurrence of a key has no history, so nothing at all is
        // an outlier against it.
        let m = run("\"size\":k \"=\" \\N{>+0:k}", &log);
        assert!(m.iter().all(|m| !log[..m.start].is_empty()), "the first size never matches: {m:?}");
        assert!(m.len() > 30, "later sizes are at the mean, so `>+0` is true where a value repeats: {}", m.len());
    }

    #[test]
    fn a_phase_anchor_selects_a_column_of_a_periodic_record() {
        // Six significant tokens per row, no header: word, comma, number,
        // comma, word, semicolon.
        let mut rows = String::new();
        for i in 0..200 {
            rows.push_str(&format!("r{i} , {} , x{} ;\n", i * 3, i % 4));
        }
        let toks = crate::lexer::lex(rows.as_bytes());
        assert_eq!(crate::context::record_period(&toks, rows.as_bytes()), Some(6), "the row is the period");
        let m = run("@phase:2 \\N", &rows);
        assert_eq!(m.len(), 200, "every row's number is at phase two: {}", m.len());
        assert!(run("@phase:0 \\N", &rows).is_empty(), "no number is at phase zero");
        assert_eq!(run("@phase:4 \\W", &rows).len(), 200, "the second word is at phase four");
    }

    #[test]
    fn a_declared_shape_becomes_a_token_the_default_lexer_would_split() {
        use crate::custom::{Precedence, ShapeSet};
        let input = b"ticket ABC-1234 done";
        // The default lexer splits this into a word, a hyphen and a number.
        let split = crate::lexer::lex(input);
        assert!(
            split.iter().filter(|t| t.is_significant()).count() > 3,
            "the default lexer splits ABC-1234"
        );

        let mut shapes = ShapeSet::new();
        shapes.declare("order = `[A-Z]{3}-[0-9]{4}`", Precedence::Before).expect("declares");
        let pat = crate::parser::parse_with_shapes("\\{order}", &shapes).expect("parses");
        let m = crate::engine::scan_with_shapes(&pat, input, &shapes);
        assert_eq!(m.len(), 1, "the shape matches once");
        assert_eq!(&input[m[0].range()], b"ABC-1234");
    }

    #[test]
    fn both_engines_read_custom_kinds_the_same() {
        use crate::custom::{Precedence, ShapeSet};
        let mut shapes = ShapeSet::new();
        shapes.declare("order = `[A-Z]{3}-[0-9]{4}`", Precedence::Before).expect("declares");
        shapes.declare("level = `(DEBUG|INFO|WARN|ERROR)`", Precedence::Before).expect("declares");

        let inputs: &[&str] = &[
            "",
            "ABC-1234",
            "ticket ABC-1234 done",
            "ERROR ABC-1234 and WARN XYZ-9999 here",
            "no shapes at all in this line",
            "ABC-1234 ABC-1234 ABC-1234",
            "INFO 12 ABC-1234 (nested DEF-5678) tail",
        ];
        let patterns: &[&str] = &[
            "\\{order}",
            "\\{level}",
            "\\{level} \\{order}",
            "\\{order}+",
            "\\{order} | \\{level}",
            "\\{level} .* \\{order}",
            "\\W \\{order}",
            "\\{order}:x =x",
        ];
        for pat_src in patterns {
            let pat = crate::parser::parse_with_shapes(pat_src, &shapes).expect("parses");
            for inp in inputs {
                let bytes = inp.as_bytes();
                // One lex, both engines, so the comparison is of matching and
                // not of two different token streams.
                let toks = crate::lexer::lex_with_shapes(bytes, &[], &shapes, 0);
                let set = scan_tokens_from(&pat, bytes, &toks, 0);
                if let Some(nfa) = crate::nfa::scan_nfa_over(&pat, bytes, &toks) {
                    assert_eq!(nfa, set, "engines differ on {pat_src:?} over {inp:?}");
                }
                // The public entry must match the set engine too.
                assert_eq!(
                    crate::engine::scan_with_shapes(&pat, bytes, &shapes),
                    set,
                    "scan_with_shapes differs on {pat_src:?} over {inp:?}"
                );
            }
        }
    }

    #[test]
    fn the_device_gate_declines_a_custom_kind() {
        use crate::custom::{Precedence, ShapeSet};
        let mut shapes = ShapeSet::new();
        shapes.declare("order = `[A-Z]{3}-[0-9]{4}`", Precedence::Before).expect("declares");
        let pat = crate::parser::parse_with_shapes("\\{order}", &shapes).expect("parses");
        // The device lexes for itself with no shape set, so its stream has no
        // such token; the gate must refuse rather than return empty.
        assert!(!crate::gpu::gpu_eligible(&pat));
        // A pattern of only built-in kinds is still eligible.
        assert!(crate::gpu::gpu_eligible(&parse("\\W \\N").expect("parses")));
    }

    #[test]
    fn a_shape_atom_is_unknown_without_its_set() {
        // The same pattern text with no shapes declared names nothing.
        assert!(parse("\\{order}").is_err());
    }

    /// The text of each span `pattern`, a token pattern, finds in `text`.
    fn texts_found<'t>(pattern: &str, text: &'t str) -> Vec<&'t str> {
        let p = parse(pattern).expect("the pattern parses");
        scan(&p, text.as_bytes()).iter().map(|s| &text[s.start as usize..s.end as usize]).collect()
    }

    /// Texts with words, versions, numbers, quoted strings, joints and line
    /// feeds, for the byte leaf's answers against the raw search's.
    const LEAF_TEXTS: [&str; 5] = [
        "walked jumped ed",
        "v 10.0.1 and 3 . 4 12px re turn return",
        "foo_bar(x) = \"quoted\" 0x1F foo.bar",
        "ab\ncd\n\n-1 - 2 aaa",
        "Thanks a lot, Mr. O'Neil: 15.0 items",
    ];

    #[test]
    fn a_bytes_group_reads_at_any_byte_where_a_braced_span_reads_at_token_edges() {
        assert_eq!(texts_found(r"(?bytes:ed\b)", "walked jumped ed"), ["ed", "ed", "ed"]);
        assert_eq!(texts_found(r"\{bytes:ed\b}", "walked jumped ed"), ["ed"]);
        // Two leaves meet inside one token.
        assert_eq!(texts_found(r"(?bytes:walk)(?bytes:ed)", "walked"), ["walked"]);
        // A match that ends inside a token is followed by one that begins there.
        assert_eq!(texts_found(r"(?bytes:a)(?bytes:a)", "aaaa"), ["aa", "aa"]);
    }

    #[test]
    fn a_lone_bytes_group_finds_what_its_raw_search_finds() {
        for src in [r"ed\b", r"\d+", r"[a-z]+_[a-z]+", r"\.\d", r"\s+-", r"(?i)FOO", r"\w+\(", r"o\w*", r"\n\n", r"a+"] {
            let leaf = parse(&format!("(?bytes:{src})")).expect("the leaf parses");
            let raw = crate::parser::parse_bytes(src).expect("the raw search parses");
            for text in LEAF_TEXTS {
                assert_eq!(scan(&leaf, text.as_bytes()), scan(&raw, text.as_bytes()), "{src} over {text:?}");
            }
        }
    }

    #[test]
    fn two_bytes_groups_find_what_the_raw_search_of_both_patterns_finds_where_no_whitespace_parts_them() {
        let pairs = [(r"wal", r"ked"), (r"\d+", r"px"), (r"[a-z]+", r"_[a-z]+"), (r"e", r"d\b"), (r"a|ab", r"c"), (r"\w", r"\."), (r"o", r"\w*")];
        let texts = ["walked", "12px3px", "foo_bar(x)=\"quoted\"0x1F;foo.bar", "abcxabcx", "Mr.O'Neil:15.0items", "aaa-1-2"];
        for (x, y) in pairs {
            let two = parse(&format!("(?bytes:{x})(?bytes:{y})")).expect("the leaves parse");
            let raw = crate::parser::parse_bytes(&format!("(?:{x})(?:{y})")).expect("the raw search parses");
            for text in texts {
                assert_eq!(scan(&two, text.as_bytes()), scan(&raw, text.as_bytes()), "{x} then {y} over {text:?}");
            }
        }
    }

    #[test]
    fn whitespace_between_two_items_is_skipped_at_a_token_edge_and_not_inside_a_token() {
        // As between any two items of a token pattern, the second leaf can start
        // past the whitespace token after the first, where the first ends at a
        // token's edge.
        assert_eq!(texts_found(r"(?bytes:a|ab)(?bytes:c)", "ab\nc"), ["ab\nc"]);
        // A leaf that ends inside a token is followed at that byte.
        assert!(texts_found(r"(?bytes:a\s)(?bytes:b)", "a  b").is_empty());
        assert_eq!(texts_found(r"(?bytes:a\s)(?bytes:b)", "a b"), ["a b"]);
    }

    #[test]
    fn a_token_atom_beside_a_bytes_group_takes_the_part_the_group_cuts_with_its_tokens_kind() {
        assert_eq!(texts_found(r"\W (?bytes:ed\b)", "walked jumped ed"), ["walked", "jumped ed"]);
        assert_eq!(texts_found(r"(?bytes:[A-Z]) \W", "Thanks a lot"), ["Thanks"]);
        assert_eq!(texts_found(r"\W (?bytes:_) \W", "foo_bar x"), ["foo_bar"]);
        assert_eq!(texts_found(r#""walk" (?bytes:ed)"#, "walked"), ["walked"]);
        assert_eq!(texts_found(r"(?bytes:wal) \W", "walked"), ["walked"]);
        // A part of the version 10.0.1 is part of a version, never a number,
        // and a part of the number 15.0 is part of a number.
        assert_eq!(texts_found(r"\N (?bytes:\.) \N", "v 10.0.1 and 3 . 4"), ["3 . 4"]);
        assert_eq!(texts_found(r"\N (?bytes:\.) \N", "15.0"), ["15.0"]);
        // A part's value is its own bytes.
        assert_eq!(texts_found(r"(?bytes:1) \N{>50}", "123 160"), ["160"]);
        // A leaf kept to word edges cuts no word, nor does a braced span.
        assert_eq!(texts_found(r"\W (?bytes:\bed\b)", "walked jumped ed"), ["jumped ed"]);
        assert_eq!(texts_found(r"\W \{bytes:ed\b}", "walked jumped ed"), ["jumped ed"]);
        // A token atom cuts no token by itself.
        assert!(texts_found(r"\W \W", "walked").is_empty());
    }

    #[test]
    fn a_bound_part_is_the_parts_own_bytes() {
        let p = parse(r"\W:stem (?bytes:ed\b)").expect("the pattern parses");
        let text = b"walked";
        let spans = scan(&p, text);
        let found = captures(&p, text, &spans);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].capture_named("stem").map(|s| (s.start, s.end)), Some((0, 4)));
    }

    /// An item of a mixed pattern as the reference walk reads it.
    enum RefItem<'p> {
        /// A token kind or a literal.
        Atom(&'p Atom),
        /// A `(?bytes:...)` leaf.
        Leaf(&'p crate::byte_search::ByteSpan),
    }

    /// The items of `pattern`, a sequence of kinds, literals and
    /// `(?bytes:...)` leaves.
    fn ref_items(pattern: &Pattern) -> Vec<RefItem<'_>> {
        let parts: Vec<&Pattern> = match pattern {
            Pattern::Concat(parts) => parts.iter().collect(),
            one => vec![one],
        };
        parts
            .into_iter()
            .map(|p| match p {
                Pattern::Atom(a @ (Atom::Kind(_) | Atom::Literal(..))) => RefItem::Atom(a),
                Pattern::ByteSpan(s) if s.any_byte() => RefItem::Leaf(s),
                other => panic!("the reference walk reads kinds, literals and (?bytes:...) leaves, not {other:?}"),
            })
            .collect()
    }

    /// Whether the kind or literal `a` takes the bytes from `start` to `end` of
    /// the token at index `t`: the token's kind, and those bytes for the text.
    fn ref_takes(a: &Atom, input: &[u8], toks: &[Token], t: usize, start: usize, end: usize) -> bool {
        match a {
            Atom::Kind(k) => toks[t].kind == *k,
            Atom::Literal(lit, _) => &input[start..end] == lit.as_bytes(),
            other => panic!("the reference walk reads kinds and literals, not {other:?}"),
        }
    }

    /// Every reading of `items` from byte `at`, each as its end and its rank,
    /// the order of the reading each leaf took: the rules of a mixed pattern
    /// stated plainly and walked by brute force. `pending` marks a cut a token
    /// atom made, which only a leaf goes on from. The first item begins at
    /// `at` itself; a later one at a token's edge skips the whitespace token
    /// there, as between any two items.
    #[allow(clippy::too_many_arguments)]
    fn ref_readings(items: &[RefItem<'_>], input: &[u8], toks: &[Token], at: usize, pending: bool, first: bool, rank: &[u32], out: &mut Vec<(usize, Vec<u32>)>) {
        let Some((item, rest)) = items.split_first() else {
            if !pending {
                out.push((at, rank.to_vec()));
            }
            return;
        };
        // The token the byte is in, and whether the byte is inside it.
        let t = toks.partition_point(|t| t.start() <= at).checked_sub(1).filter(|&t| toks[t].end() > at);
        let inside = t.is_some_and(|t| toks[t].start() < at);
        match item {
            RefItem::Atom(a) => {
                // A match begins inside a token only with a leaf.
                if pending || (first && inside) {
                    return;
                }
                let Some(t) = t else { return };
                if inside {
                    // The rest of the token, or a part of it up to a cut.
                    if ref_takes(a, input, toks, t, at, toks[t].end()) {
                        ref_readings(rest, input, toks, toks[t].end(), false, false, rank, out);
                    }
                    for cut in at + 1..toks[t].end() {
                        if ref_takes(a, input, toks, t, at, cut) {
                            ref_readings(rest, input, toks, cut, true, false, rank, out);
                        }
                    }
                    return;
                }
                let mut j = t;
                while toks[j].kind == TokenKind::Whitespace {
                    if first || j + 1 == toks.len() {
                        return;
                    }
                    j += 1;
                }
                // The whole token, or a first part of it.
                if ref_takes(a, input, toks, j, toks[j].start(), toks[j].end()) {
                    ref_readings(rest, input, toks, toks[j].end(), false, false, rank, out);
                }
                for cut in toks[j].start() + 1..toks[j].end() {
                    if ref_takes(a, input, toks, j, toks[j].start(), cut) {
                        ref_readings(rest, input, toks, cut, true, false, rank, out);
                    }
                }
            }
            RefItem::Leaf(span) => {
                let mut begins = vec![at];
                if !inside && !pending && !first && let Some(t) = t {
                    let mut j = t;
                    while j < toks.len() && toks[j].kind == TokenKind::Whitespace {
                        j += 1;
                    }
                    if j > t {
                        begins.push(if j < toks.len() { toks[j].start() } else { input.len() });
                    }
                }
                let mut order = 0u32;
                for begin in begins {
                    for reading in span.ends_from(input, begin, input.len(), &mut |_at| true).reached {
                        let mut next = rank.to_vec();
                        next.push(order);
                        order += 1;
                        ref_readings(rest, input, toks, reading.end, false, false, &next, out);
                    }
                }
            }
        }
    }

    /// The leftmost, non-overlapping matches of `pattern` over `text` by the
    /// reference walk: at each byte the best reading, the least rank and then
    /// the furthest end, a match where it takes a byte.
    fn ref_scan(pattern: &Pattern, text: &str) -> Vec<(usize, usize)> {
        let items = ref_items(pattern);
        let input = text.as_bytes();
        let toks = crate::lexer::lex(input);
        let mut found = Vec::new();
        let mut at = 0;
        while at < input.len() {
            let mut out = Vec::new();
            ref_readings(&items, input, &toks, at, false, true, &[], &mut out);
            match out.into_iter().min_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(&x.0))) {
                Some((end, _)) if end > at => {
                    found.push((at, end));
                    at = end;
                }
                Some(_empty) => at += 1,
                None => at += 1,
            }
        }
        found
    }

    #[test]
    fn a_mixed_pattern_finds_what_the_reference_walk_finds_at_every_start() {
        let patterns = [
            r"\W (?bytes:ed\b)",
            r"(?bytes:[A-Z]) \W",
            r"\W (?bytes:_) \W",
            r#""walk" (?bytes:ed)"#,
            r"(?bytes:wal) \W",
            r"\N (?bytes:\.) \N",
            r"(?bytes:\d+) \W",
            r"(?bytes:a|ab)(?bytes:c)",
            r"\W (?bytes:\bed\b)",
            r"(?bytes:o) \W (?bytes:e)",
            r"\W (?bytes:\.) \W",
            r"(?bytes:\s+-)",
        ];
        let texts = LEAF_TEXTS.into_iter().chain(["abc ab\nc xabcx", "walked jumped re turn return walk_ed", "foo.bar.baz 1.2.3 4.5 6 . 7"]);
        for src in patterns {
            let pattern = parse(src).expect("the pattern parses");
            for text in texts.clone() {
                let engine: Vec<(usize, usize)> = scan(&pattern, text.as_bytes()).iter().map(|s| (s.start as usize, s.end as usize)).collect();
                assert_eq!(engine, ref_scan(&pattern, text), "{src} over {text:?}");
            }
        }
    }

    /// The reference walk and the lone leaf's raw search against a scan over
    /// the first 64 KiB of lines of each `*_1mb_head.txt` in the folder
    /// `TREX_HEADS` names, where a scan takes the routes a larger input takes.
    #[test]
    #[ignore = "reads the campaign heads from the folder TREX_HEADS names; run with --ignored"]
    fn mixed_patterns_over_the_campaign_heads() {
        let dir = match std::env::var("TREX_HEADS") {
            Ok(dir) => dir,
            Err(unset) => panic!("TREX_HEADS names the folder of the campaign heads: {unset}"),
        };
        let mut heads: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .expect("the heads folder reads")
            .map(|entry| entry.expect("a folder entry reads").path())
            .filter(|path| path.to_string_lossy().ends_with("_1mb_head.txt"))
            .collect();
        heads.sort();
        assert!(!heads.is_empty(), "{dir} has no *_1mb_head.txt");
        let mixed = [r"\W (?bytes:ed\b)", r"(?bytes:[A-Z]) \W", r"\W (?bytes:_) \W", r"\N (?bytes:\.) \N", r"(?bytes:\d+) \W", r"\W (?bytes:\bed\b)", r"(?bytes:a|ab)(?bytes:c)"];
        let lone = [r"ed\b", r"\d+\.\d+", r"[A-Z][a-z]+", r"_\w"];
        for head in heads {
            let bytes = std::fs::read(&head).expect("a head reads");
            let cut = &bytes[..bytes.len().min(64 << 10)];
            let cut = &cut[..cut.iter().rposition(|&b| b == b'\n').map_or(0, |at| at + 1)];
            let text = String::from_utf8_lossy(cut).into_owned();
            for src in mixed {
                let pattern = parse(src).expect("the pattern parses");
                let engine: Vec<(usize, usize)> = scan(&pattern, text.as_bytes()).iter().map(|s| (s.start as usize, s.end as usize)).collect();
                assert_eq!(engine, ref_scan(&pattern, &text), "{src} over {}", head.display());
            }
            for src in lone {
                let leaf = parse(&format!("(?bytes:{src})")).expect("the leaf parses");
                let raw = crate::parser::parse_bytes(src).expect("the raw search parses");
                assert_eq!(scan(&leaf, text.as_bytes()), scan(&raw, text.as_bytes()), "{src} over {}", head.display());
            }
        }
    }

    #[test]
    fn a_bytes_group_ends_at_the_first_close_its_pattern_parses_up_to() {
        // A ) that closes a group the pattern opened, or is in a class, is the
        // pattern's own, and \) is a literal one.
        assert_eq!(texts_found(r"(?bytes:(a)b)", "xab"), ["ab"]);
        assert_eq!(texts_found(r"(?bytes:[)]x)", "a)x"), [")x"]);
        assert_eq!(texts_found(r"(?bytes:\)x)", "a)x"), [")x"]);
        assert!(parse("(?bytes:)").is_err());
        assert!(parse("(?bytes:(a)").is_err());
    }

    /// The width of a state on a 64-bit target.
    ///
    /// A scan keeps millions of states in vectors that grow with the set, and
    /// each growth copies them, so a wider state makes every scan slower. The
    /// parts are checked beside the whole, so a failure names the field that
    /// changed.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_state_is_the_width_the_sweep_was_tuned_for() {
        use std::mem::size_of;
        assert_eq!(size_of::<Rank>(), 16, "the preference path: its last entries in one word, and a pointer to the ones before them");
        assert_eq!(size_of::<Env>(), 8, "the register map, a thin pointer behind an Rc");
        assert_eq!(size_of::<Hist>(), 8, "the binding list, a thin pointer behind an Rc");
        assert_eq!(size_of::<State>(), 40, "a token index and the offset into its token, four bytes each, and those three");
    }

    /// Paths that grow from one another compare as the lists of their entries
    /// do, wherever two of them went apart.
    #[test]
    fn a_path_compares_as_the_list_of_its_entries() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as usize % n
        };
        let mut paths: Vec<(Rank, Vec<u8>)> = vec![(Rank::default(), Vec::new())];
        for step in 0..2500 {
            // The first 500 grow from one another, and each later one from any
            // path before it.
            let from = if step < 500 { step } else { below(paths.len()) };
            let (mut path, mut list) = paths[from].clone();
            for _entry in 0..=below(9) {
                let entry = below(2) as u8;
                path.push(entry);
                list.push(entry);
            }
            assert_eq!((path.len(), path.entries()), (list.len(), list.clone()));
            for _other in 0..20 {
                let (other, entries) = &paths[below(paths.len())];
                assert_eq!(cmp_rank(&path, other), list.cmp(entries), "{list:?} against {entries:?}");
                assert_eq!(cmp_rank(other, &path), entries.cmp(&list), "{entries:?} against {list:?}");
            }
            paths.push((path, list));
        }
    }

    /// Two paths built apart share no chunk, so their entries alone decide.
    #[test]
    fn paths_built_apart_compare_by_their_entries() {
        let built = |list: &[u8]| {
            let mut path = Rank::default();
            list.iter().for_each(|&entry| path.push(entry));
            path
        };
        let list: Vec<u8> = (0..300u32).map(|i| (i * 7 % 5) as u8).collect();
        for len in [0, 1, 6, 7, 8, 13, 14, 15, 49, 50, 150, 299, 300] {
            let whole = built(&list[..len]);
            assert!(cmp_rank(&whole, &built(&list[..len])).is_eq(), "{len} entries");
            for at in 0..len {
                let mut above = list[..len].to_vec();
                above[at] += 1;
                assert!(cmp_rank(&whole, &built(&above)).is_lt(), "{len} entries with the first difference at {at}");
                assert!(cmp_rank(&built(&above), &whole).is_gt(), "{len} entries with the first difference at {at}");
                assert!(cmp_rank(&built(&list[..at]), &whole).is_lt(), "the first {at} of {len} entries");
            }
        }
    }

    /// A path of a million entries is freed without using up the stack, and
    /// paths that differ after it compare by what comes after it.
    #[test]
    fn a_path_of_a_million_entries_is_compared_and_freed() {
        let mut path = Rank::default();
        for i in 0..1_000_000u32 {
            path.push((i % 251) as u8);
        }
        let (mut low, mut high) = (path.clone(), path.clone());
        low.push(1);
        high.push(2);
        assert_eq!(low.len(), 1_000_001);
        assert!(cmp_rank(&low, &high).is_lt() && cmp_rank(&path, &low).is_lt());
        drop(path);
        assert!(cmp_rank(&high, &low).is_gt());
    }

    /// The code of a lower number compares below the code of a higher one, a
    /// greedy loop's codes the other way round, and no code begins another.
    #[test]
    fn the_codes_of_numbers_are_in_the_order_of_the_numbers() {
        let mut numbers: Vec<usize> = (0..=600).collect();
        numbers.extend([65_535, 65_536, 16_777_215, 16_777_216, 1 << 31, usize::MAX - 1, usize::MAX]);
        for pair in numbers.windows(2) {
            let (few, many) = (pair[0], pair[1]);
            for (low, high) in [
                (PlaceCode::of(few), PlaceCode::of(many)),
                (PlaceCode::of_rounds(Greed::Lazy, few), PlaceCode::of_rounds(Greed::Lazy, many)),
                (PlaceCode::of_rounds(Greed::Greedy, many), PlaceCode::of_rounds(Greed::Greedy, few)),
            ] {
                let (low, high) = (low.entries(), high.entries());
                assert!(low < high && !high.starts_with(low), "{few} and {many}: {low:?} and {high:?}");
            }
        }
    }

    #[test]
    fn shape_precedence_decides_an_overlap_with_a_builtin() {
        use crate::custom::{Precedence, ShapeSet};
        let input = b"10.0.0.1";
        let mut before = ShapeSet::new();
        before.declare("quad = `[0-9.]{8}`", Precedence::Before).expect("declares");
        let toks = crate::lexer::lex_with_shapes(input, &[], &before, 0);
        assert_eq!(toks[0].kind, crate::token::TokenKind::Custom(0), "Before wins the overlap");

        let mut after = ShapeSet::new();
        after.declare("quad = `[0-9.]{8}`", Precedence::After).expect("declares");
        let toks = crate::lexer::lex_with_shapes(input, &[], &after, 0);
        assert_eq!(toks[0].kind, crate::token::TokenKind::Ip, "After leaves the IP reading");
    }

    #[test]
    fn an_orbit_scope_makes_literals_compare_under_a_symmetry() {
        // Identity is the default: byte equality.
        assert_eq!(run("\"Cat\"", "Cat cat CAT").len(), 1);
        // Case: the whole orbit of the literal matches.
        assert_eq!(run("(?orbit:case \"Cat\")", "Cat cat CAT").len(), 3);
        // The scope reaches every literal inside it, at any depth.
        assert_eq!(run("(?orbit:case (\"cat\" | \"dog\"))", "CAT Dog bird").len(), 2);
        // And leaves atoms that are not literals alone.
        assert_eq!(run("(?orbit:case \\N)", "12 ab").len(), 1);
    }

    #[test]
    fn an_orbit_scope_reaches_into_a_token_class() {
        assert_eq!(run("(?orbit:case [\"cat\" \"dog\"])", "CAT Dog bird").len(), 2);
    }

    #[test]
    fn a_bad_orbit_modifier_is_a_parse_error() {
        assert!(parse("(?bogus:case \"x\")").is_err());
        assert!(parse("(?orbit:nosuch \"x\")").is_err());
        assert!(parse("(?orbit \"x\")").is_err());
        // A plain group is untouched by the modifier syntax.
        assert!(parse("(\"x\" | \"y\")").is_ok());
    }

    #[test]
    fn lookahead_is_zero_width_and_both_polarities_work() {
        // `~(P)` consumes nothing: the following atom matches from the same
        // position, so the reported span is the word alone.
        let m = run("~(\\W) \\W", "cat 12 dog");
        assert_eq!(m.len(), 2);
        assert_eq!(&"cat 12 dog"[m[0].start..m[0].end], "cat");
        // A word that is followed by a number.
        let followed: Vec<_> = run("\\W ~(\\N)", "cat 12 dog 34 end")
            .iter()
            .map(|m| "cat 12 dog 34 end"[m.start..m.end].to_string())
            .collect();
        assert_eq!(followed, vec!["cat", "dog"]);
        // Negative: a word not followed by a number.
        let unfollowed: Vec<_> = run("\\W !~(\\N)", "cat 12 dog 34 end")
            .iter()
            .map(|m| "cat 12 dog 34 end"[m.start..m.end].to_string())
            .collect();
        assert_eq!(unfollowed, vec!["end"]);
    }

    #[test]
    fn lookbehind_reads_the_direction_the_matcher_never_exposed() {
        // A number preceded by a word.
        let after_word: Vec<_> = run("~<(\\W) \\N", "cat 12 34 dog 56")
            .iter()
            .map(|m| "cat 12 34 dog 56"[m.start..m.end].to_string())
            .collect();
        assert_eq!(after_word, vec!["12", "56"]);
        // A number not preceded by a word.
        let not_after_word: Vec<_> = run("!~<(\\W) \\N", "cat 12 34 dog 56")
            .iter()
            .map(|m| "cat 12 34 dog 56"[m.start..m.end].to_string())
            .collect();
        assert_eq!(not_after_word, vec!["34"]);
    }

    #[test]
    fn an_unbounded_backward_assertion_is_a_parse_error() {
        assert!(parse("~<(\\W*) \\N").is_err());
        assert!(parse("~<(\\W+) \\N").is_err());
        assert!(parse("~<(\\W{2,}) \\N").is_err());
        assert!(parse("~<(\\W{2,3}) \\N").is_ok());
    }

    #[test]
    fn the_literal_guard_still_works_and_stays_forward() {
        // The guard reads the window after the atom it follows, so `END`
        // itself does not match: nothing beyond it contains `END`.
        let present: Vec<_> = run(". ~\"END\"", "a b END c")
            .iter()
            .map(|m| "a b END c"[m.start..m.end].to_string())
            .collect();
        assert_eq!(present, vec!["a", "b"]);
        let absent: Vec<_> = run(". !~\"END\"", "a b END c")
            .iter()
            .map(|m| "a b END c"[m.start..m.end].to_string())
            .collect();
        assert_eq!(absent, vec!["END", "c"]);
        // The literal form has no backward reading.
        assert!(parse("~<\"END\"").is_err());
    }

    #[test]
    fn a_proximity_window_asks_within_how_many_tokens() {
        // Distance in tokens, which is the unit a token stream has. The
        // window counts significant tokens from the position outward, the
        // one under test counted first.
        // The window opens at the position at which the assertion is tested,
        // which is the token after the word the pattern consumed. So a word matches
        // when END is among the next k tokens, not counting itself.
        let hay = "alpha one two three END beta";
        let near: Vec<_> = run("\\W ~>2(\"END\")", hay)
            .iter()
            .map(|m| hay[m.start..m.end].to_string())
            .collect();
        assert_eq!(near, vec!["two", "three"], "END is within two tokens after each");

        let wider: Vec<_> = run("\\W ~>3(\"END\")", hay)
            .iter()
            .map(|m| hay[m.start..m.end].to_string())
            .collect();
        assert_eq!(wider, vec!["one", "two", "three"], "one more token of reach");
    }

    #[test]
    fn a_bounded_gap_between_two_tokens_spans_both_of_them() {
        // The subsequence question - these two in this order, anything
        // between, within so many tokens - asked by a bounded repeat of any
        // token. The match covers both ends and the gap, where a proximity
        // assertion consumes nothing and covers only the token it is on.
        let hay = "alpha p q beta gamma alpha r s t u beta";
        let near: Vec<_> = run("\"alpha\" .{0,2} \"beta\"", hay)
            .iter()
            .map(|m| hay[m.start..m.end].to_string())
            .collect();
        assert_eq!(near, vec!["alpha p q beta"], "the far pair has four tokens between");

        let wider: Vec<_> = run("\"alpha\" .{0,4} \"beta\"", hay)
            .iter()
            .map(|m| hay[m.start..m.end].to_string())
            .collect();
        assert_eq!(wider.len(), 2, "both pairs reach at four: {wider:?}");
    }

    #[test]
    fn a_proximity_window_and_its_negation_partition_the_matches() {
        // Every token either has the target in its window or does not, so the
        // two readings together are what the bare pattern matches, with no
        // token in both.
        let hay = "a b c END d e f";
        let all = run("\\W", hay).len();
        let inside = run("\\W ~>2(\"END\")", hay).len();
        let outside = run("\\W !~>2(\"END\")", hay).len();
        assert_eq!(inside + outside, all, "{inside} within and {outside} not, of {all}");
        assert!(inside > 0 && outside > 0, "the corpus must exercise both sides");
    }

    #[test]
    fn a_window_can_be_asked_how_many_and_not_only_whether() {
        // Counting occurrences nearby is not a regular property, so no
        // regular expression asks it. Six words, then three numbers.
        // Each window opens on the token after the word, so e sees f 1 2 3.
        let hay = "a b c d e f 1 2 3";
        let three: Vec<_> = run("\\W ~>4{3,}(\\N)", hay)
            .iter()
            .map(|m| hay[m.start..m.end].to_string())
            .collect();
        assert_eq!(three, vec!["e", "f"], "all three numbers are within four of each");

        let two: Vec<_> = run("\\W ~>4{2,}(\\N)", hay)
            .iter()
            .map(|m| hay[m.start..m.end].to_string())
            .collect();
        assert_eq!(two, vec!["d", "e", "f"], "d reaches two of them");

        // A top as well as a bottom: at most one number in the window.
        let sparse: Vec<_> = run("\\W ~>4{0,1}(\\N)", hay)
            .iter()
            .map(|m| hay[m.start..m.end].to_string())
            .collect();
        assert_eq!(sparse, vec!["a", "b", "c"], "d is the first to see two");
    }

    #[test]
    fn a_count_over_a_region_is_bounded_by_the_bracket_not_by_a_distance() {
        // "at least three numbers inside this group". The region is the group
        // opening at the position, so its extent is the input's and not a
        // number the pattern carries.
        let hay = "f(1, 2, 3) g(4, 5) h(6, 7, 8, 9)";
        let full: Vec<_> = run("\\W ~#{3,}(\\N) \\B", hay)
            .iter()
            .map(|m| hay[m.start..m.end].to_string())
            .collect();
        assert_eq!(full, vec!["f(1, 2, 3)", "h(6, 7, 8, 9)"], "g has two");

        // The same count over a window instead of a region, on an input where
        // the two differ: the group has two numbers and three more follow
        // it. A window reaches past the bracket and a region does not, which is
        // the whole of the difference between the two forms.
        let spill = "f(1, 2) 3 4 5";
        let by_region: Vec<_> = run("\\W ~#{3,}(\\N) \\B", spill)
            .iter()
            .map(|m| spill[m.start..m.end].to_string())
            .collect();
        assert!(by_region.is_empty(), "the region stops at `)`: {by_region:?}");

        let by_window: Vec<_> = run("\\W ~>9{3,}(\\N) \\B", spill)
            .iter()
            .map(|m| spill[m.start..m.end].to_string())
            .collect();
        assert_eq!(by_window, vec!["f(1, 2)"], "nine tokens of reach cross the bracket");
    }

    #[test]
    fn a_region_reaches_its_own_close_through_nesting() {
        // What puts this past a regular language: finding the region's end
        // means counting brackets. Stopping at the first `)` would read f's
        // region as `a(1, 2` and count two, so this input separates a matcher
        // that counts brackets from one that cannot.
        let hay = "f(a(1, 2), 3) g(b(1), 2)";
        let three: Vec<_> = run("\\W ~#{3,}(\\N) \\B", hay)
            .iter()
            .map(|m| hay[m.start..m.end].to_string())
            .collect();
        assert_eq!(three, vec!["f(a(1, 2), 3)"], "only f's region has three");

        // Nested tokens are inside the region, so the inner group's numbers
        // count toward the outer group's total.
        let two: Vec<_> = run("\\W ~#{2}(\\N) \\B", hay)
            .iter()
            .map(|m| hay[m.start..m.end].to_string())
            .collect();
        assert_eq!(two, vec!["a(1, 2)", "g(b(1), 2)"], "exactly two, counting through nesting");
    }

    #[test]
    fn a_region_count_and_its_negation_partition_every_position() {
        // A position opening no group has an empty region, so its count is
        // zero rather than undefined. That is what keeps the two polarities
        // complements everywhere instead of only where a bracket is.
        let hay = "f(1, 2) x y g(3)";
        let all = run("\\W", hay).len();
        let inside = run("\\W ~#{1,}(\\N)", hay).len();
        let outside = run("\\W !~#{1,}(\\N)", hay).len();
        assert_eq!(inside + outside, all, "{inside} over a region and {outside} not, of {all}");
        assert_eq!(inside, 2, "f and g open a group with a number");
        assert_eq!(outside, 2, "x and y open no group at all");
    }

    #[test]
    fn a_region_count_satisfied_by_absence_does_not_make_its_literal_required() {
        // The same shortcut the window form can be wrong about. A region
        // asking for at most one of something is satisfied by none of it, so
        // its literal is not required, and treating it as required would
        // refuse an input, unscanned, that matches.
        let hay = "f(alpha) g(beta)";
        let found: Vec<_> = run("\\W ~#{0,1}(\"zzzqqq\") \\B", hay)
            .iter()
            .map(|m| hay[m.start..m.end].to_string())
            .collect();
        assert_eq!(found, vec!["f(alpha)", "g(beta)"], "every region has at most one: none");
        assert!(run("\\W ~#{1,}(\"zzzqqq\") \\B", hay).is_empty(), "a floor above zero needs it");

        let none = parse("\\W ~#{0,1}(\"zzzqqq\")").expect("parses");
        let some = parse("\\W ~#{1,}(\"zzzqqq\")").expect("parses");
        assert!(!crate::prefilter::requires_absent(&none, hay.as_bytes()));
        assert!(crate::prefilter::requires_absent(&some, hay.as_bytes()));
    }

    #[test]
    fn a_region_count_keeps_the_pattern_off_the_prefix_path() {
        // A cut inside the group leaves the opening token with no mate, which
        // reads as an empty region and a count of zero - no match reported on
        // an input that has one. No token count describes the reach, so there
        // is no reserve to keep and the pattern declines the prefix instead.
        let region = parse("\\W ~#{1,}(\\N)").expect("parses");
        assert!(region.has_assert(), "the reach is the input's, not the pattern's");
        assert_eq!(region.widest_forward_window(), 0, "no token count describes it");
        assert!(!crate::prefilter::settles_from_a_prefix(&region));

        // Whatever route it takes, the answer is the scan's answer.
        let mut hay = String::new();
        for i in 0..40_000 {
            hay.push_str(&format!("key_{i} : {i} ;\n"));
        }
        hay.push_str("alpha ( 7 ) ;\n");
        assert_eq!(
            crate::find(&region, hay.as_bytes()),
            crate::scan(&region, hay.as_bytes()).first().copied()
        );
    }

    #[test]
    fn a_counting_selector_refuses_what_it_cannot_mean() {
        assert!(parse("\\W ~#{3,2}(\\N)").is_err(), "a top below its bottom");
        assert!(parse("\\W ~#{,2}(\\N)").is_err(), "the bottom is not optional");

        // A bare literal is the content guard, which asks whether the literal
        // is anywhere ahead - a wider question than either selector narrowed
        // to, so it is refused rather than silently answered.
        assert!(parse("\\W ~#{2,}\"END\"").is_err(), "the region form needs parentheses");
        assert!(parse("\\W ~>3\"END\"").is_err(), "the window form needs parentheses");
        assert!(parse("\\W ~\"END\"").is_ok(), "the plain guard is still the literal form");
    }

    #[test]
    fn a_prefix_does_not_settle_a_pattern_that_reads_past_its_match() {
        // A prefix truncates the input, so anything deciding a match from
        // outside the match's own span can be decided against a stream that
        // is not there. The reserve covers a bounded assertion's reach; an
        // unbounded one keeps the pattern off the prefix path entirely.
        let bounded = parse("\\W ~>3(\\N)").expect("parses");
        let unbounded = parse("\\W ~(\\N \\N)").expect("parses");
        let guarded = parse("\\W ~\"END\"").expect("parses");
        assert!(crate::prefilter::settles_from_a_prefix(&bounded));
        assert!(!crate::prefilter::settles_from_a_prefix(&unbounded));
        assert!(!crate::prefilter::settles_from_a_prefix(&guarded));

        // The reserve is the match's own length plus the assertion's reach,
        // so a cut cannot be inside what the assertion is reading.
        assert_eq!(bounded.widest_forward_window(), 4, "three positions and a one-token inner");
        assert_eq!(unbounded.widest_forward_window(), 0, "no bounded window to reserve for");

        // Whatever route it takes, the answer is the scan's answer.
        let mut hay = String::new();
        for i in 0..40_000 {
            hay.push_str(&format!("key_{i} : {i} ;\n"));
        }
        hay.push_str("alpha 7 ;\n");
        for p in [&bounded, &unbounded, &guarded] {
            assert_eq!(crate::find(p, hay.as_bytes()), crate::scan(p, hay.as_bytes()).first().copied());
        }
    }

    #[test]
    fn a_count_satisfied_by_absence_does_not_make_its_literal_required() {
        // The prefilter refuses an input that cannot contain a literal every
        // match needs. A window asking for at most one of something is
        // satisfied by none of it, so its literal is not one of those - and
        // treating it as one would refuse an input that matches, which is the
        // false negative the prefilter exists never to produce.
        let hay = "alpha beta gamma delta";
        let found = run("\\W ~>4{0,1}(\"zzzqqq\")", hay);
        assert_eq!(found.len(), 4, "every word has at most one zzzqqq nearby: none");

        // A floor above zero does require it, and the input does not contain it.
        assert!(run("\\W ~>4{1,}(\"zzzqqq\")", hay).is_empty());

        // The same question put to the prefilter directly, since that is
        // where the refusal would happen.
        let none = parse("\\W ~>4{0,1}(\"zzzqqq\")").expect("parses");
        let some = parse("\\W ~>4{1,}(\"zzzqqq\")").expect("parses");
        assert!(!crate::prefilter::requires_absent(&none, hay.as_bytes()));
        assert!(crate::prefilter::requires_absent(&some, hay.as_bytes()));
    }

    #[test]
    fn a_count_that_nothing_can_satisfy_is_refused() {
        assert!(parse("\\W ~>4{3,2}(\\N)").is_err(), "a top below its bottom");
        assert!(parse("\\W ~>2{5,}(\\N)").is_err(), "more occurrences than the window has");
        assert!(parse("\\W ~>4{,2}(\\N)").is_err(), "the bottom is not optional");
    }

    #[test]
    fn a_window_of_zero_tokens_is_refused_rather_than_matched() {
        // A window that can contain nothing is a pattern that can never be
        // satisfied, which is worth a parse error rather than silence.
        assert!(parse("\\W ~>0(\"END\")").is_err());
        assert!(parse("\\W ~>(\"END\")").is_err(), "the count is not optional");
    }

    #[test]
    fn a_bounded_assertion_does_not_depend_on_the_whole_input() {
        // The reach is part of the pattern, so a chunked scanner with that
        // many tokens past a match can finalize it. An unbounded one cannot.
        let bounded = parse("\\W ~>3(\"END\")").expect("parses");
        let unbounded = parse("\\W ~(\"END\")").expect("parses");
        assert!(!bounded.has_assert(), "a bounded assertion is not an unbounded one");
        assert!(unbounded.has_assert());
        assert!(!bounded.depends_on_whole_input(), "so it can be finalized from a chunk");
        assert!(unbounded.depends_on_whole_input());
    }

    #[test]
    fn an_assertion_binds_nothing_that_escapes_it() {
        // The probe's registers are discarded, so the template surface sees no
        // capture from inside an assertion.
        let p = parse("~(\\W:inner) \\W:outer").expect("parses");
        assert_eq!(p.capture_names(), vec!["outer".to_string()]);
    }

    #[test]
    fn token_classes_union_complement_intersect_and_subtract() {
        // Union: a number or a word, not the punctuation between them.
        assert_eq!(run("[\\N \\W]", "ab 12 , cd").len(), 3);
        // Complement: everything that is not a number.
        let not_num: Vec<_> = run("[^\\N]", "ab 12 cd")
            .iter()
            .map(|m| "ab 12 cd"[m.start..m.end].to_string())
            .collect();
        assert_eq!(not_num, vec!["ab", "cd"]);
        // Intersection: a word whose bytes are all hex.
        let hex: Vec<_> = run("[\\W && \\h]", "deadbeef zzz cafe")
            .iter()
            .map(|m| "deadbeef zzz cafe"[m.start..m.end].to_string())
            .collect();
        assert_eq!(hex, vec!["deadbeef", "cafe"]);
        // Difference: a word that is not all uppercase.
        let lower: Vec<_> = run("[\\W -- \\u]", "ABC def GHI jkl")
            .iter()
            .map(|m| "ABC def GHI jkl"[m.start..m.end].to_string())
            .collect();
        assert_eq!(lower, vec!["def", "jkl"]);
    }

    #[test]
    fn chained_class_operators_apply_left_to_right() {
        let texts = |pattern: &str, input: &str| -> Vec<String> {
            run(pattern, input).iter().map(|m| input[m.start..m.end].to_string()).collect()
        };
        // Each `&&` intersects: a hex word containing an f.
        let words = "deadbeef cafe dead fade xyz";
        assert_eq!(texts("[\\W && \\h && `.*f.*`]", words), ["deadbeef", "cafe", "fade"]);
        assert_eq!(texts("[[\\W && \\h] && `.*f.*`]", words), ["deadbeef", "cafe", "fade"]);
        // Union applies before either operator.
        assert_eq!(texts("[\\W && \\h `x.*`]", "cafe xyz dog"), ["cafe", "xyz"]);
        // A subtraction between two intersections applies where it is written.
        assert_eq!(
            texts("[\\W && \\h -- \"dead\" && `.*e`]", "deadbeef dead cafe fade face"),
            ["cafe", "fade", "face"]
        );
        // `^` complements the whole class.
        assert_eq!(texts("[^\\W && \\h && `.*f.*`]", "deadbeef dead xyz"), ["dead", "xyz"]);
    }

    #[test]
    fn a_class_composes_with_literals_and_byte_patterns() {
        assert_eq!(run("[\"cat\" \"dog\"]", "cat bird dog").len(), 2);
        assert_eq!(run("[`[a-z]+` \\N]", "abc DEF 12").len(), 2);
    }

    #[test]
    fn malformed_classes_are_parse_errors() {
        for bad in ["[", "[\\N", "[]", "[&& \\N]"] {
            assert!(parse(bad).is_err(), "should reject: {bad}");
        }
    }

    #[test]
    fn a_balanced_square_group_still_parses_after_classes() {
        // `\B[...]` consumes its own bracket, so a bare `[` becoming a class
        // opener must not disturb it.
        assert_eq!(run("\\B[.*]", "x [a b] y").len(), 1);
    }

    #[test]
    fn input_anchors_are_distinct_from_line_anchors() {
        // Every anchor here is a prefix: it constrains the token the following
        // atom consumes, so `\z \W` reads "a word that ends the input".
        let two_lines = "alpha beta\ngamma delta\n";
        // `^` heads every line; `\A` heads only the stream.
        assert_eq!(run("^ \\W", two_lines).len(), 2);
        let at_start = run("\\A \\W", two_lines);
        assert_eq!(at_start.len(), 1);
        assert_eq!(&two_lines[at_start[0].start..at_start[0].end], "alpha");
        // `$` ends every line; `\z` ends only the stream.
        assert_eq!(run("$ \\W", two_lines).len(), 2);
        let at_end = run("\\z \\W", two_lines);
        assert_eq!(at_end.len(), 1);
        assert_eq!(&two_lines[at_end[0].start..at_end[0].end], "delta");
        // On a single line the two readings coincide.
        assert_eq!(run("^ \\W", "only line\n").len(), run("\\A \\W", "only line\n").len());
        assert_eq!(run("$ \\W", "only line\n").len(), run("\\z \\W", "only line\n").len());
    }

    #[test]
    fn resume_anchor_takes_a_contiguous_run_instead_of_finding_occurrences() {
        // The difference between tokenizing and searching. Plain `\N` finds
        // every number anywhere; `\G \N` takes numbers only while
        // they keep coming and stops at the word.
        let input = "1 2 3 stop 4 5";
        assert_eq!(run("\\N", input).len(), 5, "a search finds all five");
        let contiguous = run("\\G \\N", input);
        assert_eq!(contiguous.len(), 3, "the run ends at the word");
        assert_eq!(&input[contiguous[2].start..contiguous[2].end], "3");

        // It has to start at the beginning, so a stream that opens with a
        // non-match yields nothing at all rather than skipping ahead.
        assert!(run("\\G \\N", "stop 1 2 3").is_empty(), "no run to take");
        assert_eq!(run("\\N", "stop 1 2 3").len(), 3, "and searching still finds them");
    }

    #[test]
    fn resume_anchor_is_refused_where_it_could_only_fail() {
        // Anywhere but the head it asks whether an interior token is where
        // the previous match ended, which a non-overlapping run never makes
        // true, so it is a parse error rather than a silent never-match.
        assert!(crate::parser::parse("\\G \\N").is_ok(), "the head is where it belongs");
        for bad in ["\\N \\G", "\\N (\\G \\W)", "(\\W | \\G \\N)", "\\G \\N \\G"] {
            let err = crate::parser::parse(bad).expect_err("refused: {bad}");
            assert!(format!("{err:?}").contains("\\\\G"), "names the construct: {err:?}");
        }
    }

    #[test]
    fn reset_start_reports_only_what_follows_it() {
        // A lookbehind with no width limit: the key and colon are required
        // and not reported.
        let input = "name: alice age: bob";
        let got = run("\\W \":\" \\K \\W", input);
        assert_eq!(got.len(), 2);
        assert_eq!(&input[got[0].start..got[0].end], "alice");
        assert_eq!(&input[got[1].start..got[1].end], "bob");
        // Without it the whole construct is reported.
        let whole = run("\\W \":\" \\W", input);
        assert_eq!(&input[whole[0].start..whole[0].end], "name: alice");

        // The scan still resumes past what was matched, not past what was
        // reported, so a run does not re-read the hidden part.
        assert_eq!(got.len(), whole.len(), "same matches, different spans");
    }

    #[test]
    fn reset_start_is_refused_where_the_engine_cannot_carry_it() {
        assert!(crate::parser::parse("\\W \":\" \\K \\W").is_ok());
        // Each of these routes to the set engine, whose match start is the
        // position the attempt was anchored at and cannot be moved.
        for bad in ["\\B( \\K \\W )", "@seam \\K \\W", "\\K \\S", "~(\\W) \\K \\W"] {
            assert!(crate::parser::parse(bad).is_err(), "refused: {bad}");
        }
    }

    #[test]
    fn an_atomic_group_keeps_only_the_length_its_body_preferred() {
        // The whole of what atomic means: the star takes every word, the cut
        // discards the shorter lengths, and the atom after it is offered
        // nothing. Without the cut the star hands one back.
        let input = "a b c";
        assert_eq!(run("\\W* \\W", input).len(), 1, "greedy hands one back");
        assert!(run("(?>\\W*) \\W", input).is_empty(), "atomic does not");
        assert!(run("\\W*+ \\W", input).is_empty(), "and the possessive form is the same");

        // With something the body cannot take, the cut leaves it there.
        assert_eq!(run("(?>\\N*) \\W", "1 2 end").len(), 1, "numbers stop at the word");
        // A cut over a body that had one length to give changes nothing.
        assert_eq!(run("(?>\\W) \\W", input).len(), 1);
    }

    #[test]
    fn possessive_quantifiers_read_as_the_atomic_form() {
        let atomic = crate::parser::parse("(?>\\W*)").expect("parses");
        let possessive = crate::parser::parse("\\W*+").expect("parses");
        assert_eq!(atomic, possessive, "the spellings match");
        for (poss, group) in
            [("\\N++", "(?>\\N+)"), ("\\N?+", "(?>\\N?)"), ("\\N{2,4}+", "(?>\\N{2,4})")]
        {
            assert_eq!(
                crate::parser::parse(poss).expect("parses"),
                crate::parser::parse(group).expect("parses"),
                "{poss} is {group}"
            );
        }
        // Nothing skips whitespace before the `+`, so a spaced one is still a
        // punctuation literal rather than a possessive marker.
        let spaced = crate::parser::parse("\\W+ \"+\"").expect("parses");
        assert_ne!(spaced, crate::parser::parse("\\W++").expect("parses"));
    }

    #[test]
    fn an_atom_can_be_conditioned_on_the_construct_containing_it() {
        // The reading regex has no way to state, because it has no container.
        // The same token kind means different things by where it is: a
        // number in an assignment is a value, a number in a call is an
        // argument, and nothing about the token itself separates them.
        // x = 41  lexes to one assign unit containing the number; f(42) to a
        // call unit for the name and a separate numeric unit, one bracket
        // deeper, containing the argument.
        let input = "x = 41\nf(42)\ny = 43\n";
        assert_eq!(run("\\N", input).len(), 3, "three numbers, taken plainly");

        let assigned = run("@super:assign \\N", input);
        assert_eq!(assigned.len(), 2, "two of them are values in a binding");
        assert_eq!(&input[assigned[0].start..assigned[0].end], "41");
        assert_eq!(&input[assigned[1].start..assigned[1].end], "43");

        let argument = run("@super:numeric \\N", input);
        assert_eq!(argument.len(), 1, "and one is an argument on its own");
        assert_eq!(&input[argument[0].start..argument[0].end], "42");

        // The name being called is reachable the same way.
        let callee = run("@super:call \\W", input);
        assert_eq!(callee.len(), 1);
        assert_eq!(&input[callee[0].start..callee[0].end], "f");
    }

    #[test]
    fn the_construct_boundary_is_an_anchor_of_its_own() {
        // The upper-grain counterpart of @seam: where one construct ends and
        // the next begins, which is a structural fact rather than a
        // statistical one.
        // A key-value entry and a list, each several words wide, so heads are
        // a strict subset of words rather than coinciding with them.
        let input = "k: v\na, b, c\n";
        let heads = run("@super \\W", input);
        assert_eq!(heads.len(), 2, "one head per construct");
        for (got, want) in heads.iter().zip(["k", "a"]) {
            assert_eq!(&input[got.start..got.end], want);
        }
        // Without the anchor every word matches, not only the heads.
        assert_eq!(run("\\W", input).len(), 5, "five words, two of them heads");
    }

    #[test]
    fn a_seam_names_which_stream_has_to_stop_predicting_itself() {
        // The same input, three sequences, three different questions. A
        // byte-grain cut is where the characters stop predicting each
        // other; a token-grain cut where the sequence of kinds does; a
        // supertoken-grain cut where the sequence of roles does.
        let input = "let x = 1 ; let y = 2 ; print x ; print y ;";
        let by_byte = run("@seam:byte \\W", input);
        let by_token = run("@seam:token \\W", input);
        let by_super = run("@seam:super \\W", input);
        // The unqualified spelling is one of the three rather than a fourth
        // reading, and it is the token grain.
        assert_eq!(
            run("@seam \\W", input).iter().map(|m| m.start).collect::<Vec<_>>(),
            by_token.iter().map(|m| m.start).collect::<Vec<_>>(),
            "an unqualified seam reads the token stream"
        );

        // Each grain finds something, and they are not the same set - a
        // qualified reading is a different reading, not a filter on one.
        assert!(!by_token.is_empty(), "the token stream is segmented");
        assert_ne!(
            by_byte.iter().map(|m| m.start).collect::<Vec<_>>(),
            by_token.iter().map(|m| m.start).collect::<Vec<_>>(),
            "byte and token grain differ on where the breaks are"
        );
        // A supertoken cut can only land where a construct begins.
        let units = crate::supertoken::supertokens_from(&crate::lexer::lex(input.as_bytes()), input.as_bytes());
        let heads: Vec<usize> = units.iter().map(|u| u.start).collect();
        assert!(
            by_super.iter().all(|m| heads.contains(&m.start)),
            "a construct-grain seam keys to construct starts"
        );
    }

    #[test]
    fn only_the_grains_a_pattern_names_are_segmented() {
        use crate::ast::Grain;
        let p = crate::parser::parse("@seam:token \\W").expect("parses");
        assert!(p.has_seam_at(Grain::Token));
        assert!(!p.has_seam_at(Grain::Byte), "the byte stream is not segmented for this");
        assert!(!p.has_seam_at(Grain::Super));
        // The unqualified spelling is the token grain, and the byte stream is
        // segmented only where `@seam:byte` asks for it.
        let plain = crate::parser::parse("@seam \\W").expect("parses");
        assert!(plain.has_seam_at(Grain::Token));
        assert!(!plain.has_seam_at(Grain::Byte), "the bytes are segmented only when named");
        let bytes = crate::parser::parse("@seam:byte \\W").expect("parses");
        assert!(bytes.has_seam_at(Grain::Byte));
        assert!(!bytes.has_seam_at(Grain::Token));
    }

    #[test]
    fn the_observation_axis_takes_a_grain_the_same_way() {
        use crate::ast::Grain;
        let p = crate::parser::parse("@ambiguous:token \\W").expect("parses");
        assert!(p.has_observation_at(Grain::Token));
        assert!(!p.has_observation_at(Grain::Byte), "only the named stream is read");
        let plain = crate::parser::parse("@ambiguous \\W").expect("parses");
        assert!(plain.has_observation_at(Grain::Byte));
        assert!(!plain.has_observation_at(Grain::Token));

        // Every grain scans, and a contested point is a subset of the words,
        // so the anchor is selective rather than a no-op at any of them.
        let input = "let x = 1 ; print x ; let yy = 22 ; print yy ;";
        let all = run("\\W", input).len();
        for pat in ["@ambiguous \\W", "@ambiguous:token \\W", "@ambiguous:super \\W"] {
            assert!(run(pat, input).len() <= all, "{pat} selects from the words");
        }
        assert!(crate::parser::parse("@ambiguous:nonesuch \\W").is_err());
    }

    #[test]
    fn an_unknown_grain_is_refused() {
        assert!(crate::parser::parse("@seam:token \\W").is_ok());
        assert!(crate::parser::parse("@seam:super \\W").is_ok());
        assert!(crate::parser::parse("@seam:byte \\W").is_ok());
        let err = crate::parser::parse("@seam:nonesuch \\W").expect_err("refused");
        assert!(format!("{err:?}").contains("nonesuch"), "names it: {err:?}");
    }

    #[test]
    fn an_unknown_supertoken_role_is_refused() {
        assert!(crate::parser::parse("@super:call \\N").is_ok());
        assert!(crate::parser::parse("@super").is_ok());
        let err = crate::parser::parse("@super:nonesuch \\N").expect_err("refused");
        assert!(format!("{err:?}").contains("nonesuch"), "names it: {err:?}");
    }

    #[test]
    fn uuid_is_spelled_out_and_g_is_the_anchor() {
        let id = "550e8400-e29b-41d4-a716-446655440000";
        assert_eq!(run("\\{uuid}", id).len(), 1, "the long spelling reads a uuid");
        // `\G` is the anchor now, so against a uuid it takes the run from the
        // start rather than naming the token kind.
        assert!(crate::parser::parse("\\G").is_ok());
    }

    #[test]
    fn lazy_quantifiers_prefer_the_shorter_match() {
        // Laziness shows only where several lengths match from one start. In
        // `\W*? \N` the start already fixes the length, so both leans give the
        // same match; a repeated terminator is what gives the quantifier a real
        // choice.
        let input = "a q b q";
        let greedy = run(".* \"q\"", input);
        let lazy = run(".*? \"q\"", input);
        assert_eq!(greedy.len(), 1, "greedy runs to the last terminator");
        assert_eq!(&input[greedy[0].start..greedy[0].end], "a q b q");
        assert_eq!(lazy.len(), 2, "lazy stops at the first, then resumes");
        assert_eq!(&input[lazy[0].start..lazy[0].end], "a q");
        assert_eq!(&input[lazy[1].start..lazy[1].end], "b q");

        // A lazy optional prefers to match nothing, which needs both lengths
        // to succeed from the same start: leftmost outranks either lean, so
        // `\W?? \N` over `x 1` still takes the word rather than failing.
        let opt_in = "a b";
        let g_opt = run("\\W? \\W", opt_in);
        let l_opt = run("\\W?? \\W", opt_in);
        assert_eq!(&opt_in[g_opt[0].start..g_opt[0].end], "a b");
        assert_eq!(&opt_in[l_opt[0].start..l_opt[0].end], "a");
    }

    #[test]
    fn a_lazy_quantifier_over_a_branching_body_still_prefers_shorter() {
        // The body makes a choice per iteration, so this quantifier takes the
        // per-iteration rank encoding rather than the single-count one.
        let input = "a 1 q b 2 q";
        let greedy = run("(\\W | \\N)* \"q\"", input);
        let lazy = run("(\\W | \\N)*? \"q\"", input);
        assert_eq!(greedy.len(), 1);
        assert_eq!(&input[greedy[0].start..greedy[0].end], "a 1 q b 2 q");
        assert_eq!(lazy.len(), 2);
        assert_eq!(&input[lazy[0].start..lazy[0].end], "a 1 q");
        assert_eq!(&input[lazy[1].start..lazy[1].end], "b 2 q");
    }

    #[test]
    fn lazy_and_greedy_accept_the_same_inputs() {
        // Laziness changes the span reported, never whether there is one.
        for input in ["a b c 1", "1", "a 1 b 2", "no number here", ""] {
            assert_eq!(
                run("\\W* \\N", input).is_empty(),
                run("\\W*? \\N", input).is_empty(),
                "greedy and lazy must give the same acceptance for {input:?}"
            );
        }
    }

    #[test]
    fn anchors_route_by_what_they_read() {
        // A positional anchor is a function of the tokens, the bytes and the
        // position, so the single-pass engine evaluates it as an epsilon.
        for src in ["\\A \\W", "\\z \\W", "^ \\W", "$ \\W", "^ $ \\W"] {
            let p = parse(src).expect("parses");
            assert!(
                crate::nfa::scan_nfa(&p, b"a b\nc d\n").is_some(),
                "the single-pass engine must handle {src:?}"
            );
        }
        // A property anchor reads a field built once per scan, which only the
        // set engine carries, so it still routes away.
        for src in ["@seam \\W", "@nested>1 \\W", "@novel \\W", "@echoed \\W"] {
            let p = parse(src).expect("parses");
            assert!(
                crate::nfa::scan_nfa(&p, b"a b\nc d\n").is_none(),
                "the single-pass engine must decline {src:?}"
            );
        }
    }

    #[test]
    fn both_engines_read_positional_anchors_the_same() {
        // Now that both run them, they can differ, so this checks they do
        // not. One lex, both engines, over inputs where line and input
        // readings differ.
        for src in ["\\A \\W", "\\z \\W", "^ \\W", "$ \\W", "^ $ \\W", "^ \\W | \\z \\N"] {
            let p = parse(src).expect("parses");
            for inp in [
                "",
                "a",
                "alpha beta\ngamma delta\n",
                "  indented\nplain\n",
                "solo\n",
                "a b c\n\n d e\n",
                "1\nx 2\n",
            ] {
                let bytes = inp.as_bytes();
                let nfa = crate::nfa::scan_nfa(&p, bytes).expect("the linear engine handles it");
                let set = scan_set_reachability(&p, bytes);
                assert_eq!(nfa, set, "engines differ on {src:?} over {inp:?}");
            }
        }
    }

    #[test]
    fn an_input_anchor_ignores_an_enclosing_group() {
        // `\A` asks about the stream, so it matches at a group that opens the
        // input and not at one further in.
        assert_eq!(run("\\A \\B(\\W)", "(a) x").len(), 1);
        assert!(run("\\A \\B(\\W)", "x (a)").is_empty());
        // Inside the group it still asks about the input, where the open
        // bracket is a significant token preceding the interior, so it cannot
        // match there at all. A group-scoped reading would have matched.
        assert!(run("\\B(\\A \\W)", "(a) x").is_empty());
    }

    #[test]
    fn mac_keeps_its_named_atom_after_a_lost_its_letter() {
        let m = run("\\{mac}", "nic 01:23:45:67:89:ab up");
        assert_eq!(m.len(), 1);
        assert_eq!(&"nic 01:23:45:67:89:ab up"[m[0].start..m[0].end], "01:23:45:67:89:ab");
    }

    #[test]
    fn the_three_alternation_modes_differ_as_documented() {
        // `|` leftmost-first: the short branch is preferred, but yields when
        // the continuation contradicts it.
        assert_eq!(run("(\"a\" | \"a\" \"b\") \"c\"", "a b c").len(), 1);
        assert_eq!(run("\\W | \\W \\W", "a b").len(), 2);
        // `||` longest: the side that reaches further is preferred.
        let longest = run("\\W || \\W \\W", "a b");
        assert_eq!(longest.len(), 1);
        assert_eq!(&"a b"[longest[0].start..longest[0].end], "a b");
        // `|>` committed: the first branch that matches wins outright, so the
        // contradicted continuation kills the match instead of falling back.
        assert!(run("(\"a\" |> \"a\" \"b\") \"c\"", "a b c").is_empty());
        assert_eq!(run("(\"a\" \"b\" |> \"a\") \"c\"", "a b c").len(), 1);
    }

    /// `||` prefers the side that reaches further, whatever choices the sides
    /// make inside, and takes a shorter one where what follows needs it.
    #[test]
    fn the_longer_side_is_preferred() {
        for (pattern, text, found) in [
            // A choice, an optional part or a loop inside one side.
            (r#""a" || "a" ("c" | "d")"#, "a c a d a", &["a c", "a d", "a"][..]),
            (r#""a" || "a" "c"?"#, "a c a", &["a c", "a"]),
            (r#""a" "c"? || "a""#, "a c a", &["a c", "a"]),
            (r#""a" || "a" ("c" "d")?"#, "a c d a c", &["a c d", "a"]),
            (r#"\N || \N ("minutes" | "seconds")"#, "5 minutes 7 8 seconds", &["5 minutes", "7", "8 seconds"]),
            (r#""a" || "a" "b"*"#, "a b b a", &["a b b", "a"]),
            // A lazy side offers its shortest end first.
            (r#""a" "b"*? || "a" "b""#, "a b b", &["a b"]),
            // What follows takes the shorter side where the longer one fails,
            // and an atomic group keeps the longer one.
            (r#"("a" "b" || "a") "b" "c""#, "a b c", &["a b c"]),
            (r#"(?>"a" "b" || "a") "b" "c""#, "a b c", &[]),
            (r#"(?>"a" || "a" "b") "c""#, "a b c", &["a b c"]),
            (r#"("a" || "a" "b") ("b" "c" "d")?"#, "a b c d", &["a b"]),
            // Each round of a loop prefers the longer side.
            (r#"("a" || "a" "b")+"#, "a b a a b b", &["a b a a b"]),
            (r"(\W || \W \W)+ \N", "x y z 5", &["x y z 5"]),
            // After a part with several ends.
            (r#"\W* ("b" || "b" "c")"#, "a b c", &["a b c"]),
        ] {
            assert_eq!(texts_found(pattern, text), found, "{pattern} over {text:?}");
        }
        let text = "a b c";
        let found = run(r#"("a":x || "a":x "b":y) "c""#, text);
        let bound: Vec<&str> = found[0].captures().iter().map(|s| &text[s.start..s.end]).collect();
        assert_eq!(bound, ["a", "b"], "the registers of the side taken");
    }

    /// `|>` takes the first side that matches from each place where the parts
    /// before it end, so one place does not decide for another.
    #[test]
    fn a_committed_choice_is_made_from_each_place() {
        for (pattern, text, found) in [
            (r#"\W* ("a" |> "b" "c")"#, "x a b c", &["x a b c"][..]),
            (r#"("x" "a" | "x") ("a" |> "b" "c")"#, "x a b c", &["x a b c"]),
            (r#"("a" "b"? |> "c") "b""#, "a b", &["a b"]),
            (r#"("a" |> "b")+"#, "a b b a", &["a b b a"]),
        ] {
            assert_eq!(texts_found(pattern, text), found, "{pattern} over {text:?}");
        }
    }

    /// An atom, and an alternation of atoms, finds what one finds that has an
    /// optional part besides, one that is nowhere in the text.
    #[test]
    fn an_alternation_of_atoms_finds_what_longer_sides_find() {
        let text = "a 1 b ; 2  c c 3 ;d 4 5";
        let around = [
            "SIDES",
            "(SIDES)+",
            "(SIDES)+?",
            r"(?>(SIDES)+) \P",
            r"(?>(SIDES)+?) \P",
            r"\W* (SIDES) \P",
            r"((SIDES) \P?)+",
            r"((SIDES) || \W \N)+ \P",
            r"((SIDES) | \W \N)+? \P",
            r"(?>\P (SIDES)*)",
            r"(?>\P (SIDES)?) \N",
            r"(?>(SIDES){2,3})",
            r"(?>(SIDES){1,3}?) \P",
            r"(?>(SIDES){2,}) \P",
            r"\W* ((SIDES) || (SIDES) \N) \P",
        ];
        for pattern in around {
            for atom in [r"\W", r"\N", r"\S", r#""c""#] {
                let (atoms, longer) = (pattern.replace("SIDES", atom), pattern.replace("SIDES", &format!(r#"{atom} "none"?"#)));
                assert_eq!(texts_found(&atoms, text), texts_found(&longer, text), "{atoms} and {longer}");
            }
            for (a, b) in [(r"\W", r"\N"), (r"\S", r"\W"), (r"\W", r"\S"), (r"\W", r#""c""#)] {
                for mode in ["|", "||", "|>"] {
                    let atoms = pattern.replace("SIDES", &format!("{a} {mode} {b}"));
                    let longer = pattern.replace("SIDES", &format!(r#"{a} "none"? {mode} {b} "none"?"#));
                    assert_eq!(texts_found(&atoms, text), texts_found(&longer, text), "{atoms} and {longer}");
                }
            }
        }
    }

    /// The earlier of two sides is preferred past the 255th one too.
    #[test]
    fn the_earlier_of_many_sides_is_preferred() {
        let words: Vec<String> = (0..300).map(|i| format!("\"w{i}\"")).collect();
        let words = words.join(" | ");
        assert_eq!(texts_found(&format!(r#"(?>{words} | "x" | "x" "y")"#), "x y"), ["x"]);
        assert_eq!(texts_found(&format!(r#"(?>{words} | "x" "y" | "x")"#), "x y"), ["x y"]);
    }

    /// A greedy loop takes every round and a lazy one stops at the first end,
    /// at any number of rounds.
    #[test]
    fn a_loop_keeps_its_preference_at_any_number_of_rounds() {
        for rounds in [2usize, 239, 240, 241, 255, 256, 300, 70_000] {
            let words: Vec<String> = (0..rounds).map(|i| format!("w{i}")).collect();
            let words = words.join(" ");
            for pattern in [r"(?>\W+)", r"(?>(\W | \N)+)", r"(?>(\W || \N)+)", r"(?>(\W |> \N)+)", r"(?>(\W:w)+)"] {
                assert_eq!(texts_found(pattern, &words), [words.as_str()], "{pattern} over {rounds} words");
            }
            let twice = format!("start {words} end w end");
            let once = format!("start {words} end");
            for (pattern, found) in [
                (r#"(?>"start") \W*? "end""#, &once),
                (r#"(?>"start") (\W | \N)*? "end""#, &once),
                (r#"(?>"start") \W* "end""#, &twice),
                (r#"(?>"start") (\W | \N)* "end""#, &twice),
            ] {
                assert_eq!(texts_found(pattern, &twice), [found.as_str()], "{pattern} over {rounds} words");
            }
        }
    }

    /// A lazy loop stops as soon as what follows matches, also where its body
    /// is an edit group or a bytes atom.
    #[test]
    fn a_lazy_loop_over_an_edit_group_or_a_bytes_atom_stops_early() {
        for (pattern, text, found) in [
            (r#"(?>((\W \N)~1)+? ["c" "d"])"#, "a 1 b 2 c 3 d 4", &["a 1 b 2 c", "3 d"][..]),
            (r#"(?>((\W \N)~1)+ ["c" "d"])"#, "a 1 b 2 c 3 d 4", &["a 1 b 2 c 3 d"]),
            (r#"(?>(\{bytes:[a-z][0-9]})+? ["c3" "d4"])"#, "a1 b2 c3 d4", &["a1 b2 c3"]),
            (r#"(?>(\{bytes:[a-z][0-9]})+ ["c3" "d4"])"#, "a1 b2 c3 d4", &["a1 b2 c3 d4"]),
        ] {
            assert_eq!(texts_found(pattern, text), found, "{pattern} over {text:?}");
        }
    }

    #[test]
    fn alternation_reads_the_same_across_the_router_inside_a_balanced_group() {
        // A balanced group forces the set engine and requires the interior to
        // consume exactly to the close, so a committed short branch leaves a
        // token over and fails having never tried the branch that fits.
        assert_eq!(run("\\B(\\W | \\W \\W)", "(a b)").len(), 1);
        assert_eq!(run("\\B((\"a\" | \"a\" \"b\") \"c\")", "(a b c)").len(), 1);
        assert!(run("\\B(\\W |> \\W \\W)", "(a b)").is_empty());
    }

    #[test]
    fn mixing_alternation_kinds_at_one_level_is_a_parse_error() {
        let e = parse("\\N | \\W || \\Q").unwrap_err();
        assert!(e.msg.contains("mixed alternation kinds"), "got {:?}", e.msg);
        // Parenthesizing says which binds tighter, and parses.
        assert!(parse("\\N | (\\W || \\Q)").is_ok());
        assert!(parse("(\\N | \\W) || \\Q").is_ok());
    }

    #[test]
    fn a_bare_slash_is_still_a_literal() {
        // `/` was considered for committed choice and rejected: the close-tag
        // pattern needs it as punctuation.
        let hay = "<div>hi</div>";
        let m = run("<\\W:t>.*</=t>", hay);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].group("t", hay.as_bytes()), Some(b"div" as &[u8]));
    }

    #[test]
    fn explicit_whitespace_atoms_match() {
        // \S (the whitespace token kind) and \s (the space byte class) must
        // see the whitespace token the inter-atom skip would jump over. They
        // cannot start a pattern (matches anchor at significant tokens).
        assert_eq!(run(r"\W \S \W", "a b").len(), 1, "\\S between atoms");
        assert_eq!(run(r"\W \s \W", "a  b").len(), 1, "\\s between atoms");
        // Constraining: no whitespace between the atoms = no match.
        assert_eq!(run(r"\W \S \W \S \W", "a b").len(), 0);
    }

    #[test]
    fn lowercase_byte_class_atoms() {
        // \h hex, \a alpha, \u upper, \l lower each match a whole token whose
        // bytes all satisfy the class, regardless of the token's kind.
        let hex: Vec<_> = run("\\h", "deadbeef 123 xyz").iter().map(|m| m.end - m.start).collect();
        assert_eq!(hex.len(), 2, "deadbeef and 123 are all-hex; xyz is not");
        assert_eq!(run("\\u", "ABC def GHI").len(), 2);
        assert_eq!(run("\\l", "ABC def GHI").len(), 1);
        assert_eq!(run("\\a", "abc d3f ghi").iter().map(|m| m.end - m.start).sum::<usize>(), 6);
    }

    #[test]
    fn spectral_atom_parses_every_predicate_form() {
        for ok in ["\\F{entropy>0.8}", "\\F{entropy<0.3}", "\\F{period=4}", "\\F{period:line}", "\\F{texture:code}", "\\F{texture:prose}", "\\F{onset}"] {
            assert!(parse(ok).is_ok(), "should parse: {ok}");
        }
        for bad in ["\\F{bogus}", "\\F{entropy}", "\\F{texture:nope}", "\\F{period=x}"] {
            assert!(parse(bad).is_err(), "should reject: {bad}");
        }
    }

    #[test]
    fn spectral_texture_atom_discriminates_code_from_prose() {
        // A spectral atom routes to the set engine, which builds the field
        // once and threads it to the matcher. Code carries many
        // code-textured tokens; prose carries essentially none.
        let code = "fn add(a,b){let c=a+b;return c*2;} impl P{fn n(&self){self.x*self.x+self.y*self.y}}";
        let prose = "the quick brown fox jumps over the lazy dog near the old stone bridge in the cool air";
        let code_hits = run("\\F{texture:code}", code).len();
        let prose_hits = run("\\F{texture:code}", prose).len();
        assert!(code_hits > prose_hits, "code {code_hits} should exceed prose {prose_hits}");
        assert!(code_hits > 0, "code texture should match in code");
    }

    #[test]
    fn matches_number_then_word() {
        // A unit symbol one space after a number belongs to that quantity, so
        // the word this reads is in no unit table.
        let m = run("\\N \\W", "weight 12 items here");
        assert_eq!(m.len(), 1);
        assert_eq!(&"weight 12 items here"[m[0].start..m[0].end], "12 items");
        assert!(run("\\N \\W", "weight 12 kg here").is_empty(), "`12 kg` is one quantity token");
    }

    #[test]
    fn matched_tag_binds_and_checks() {
        let hay = "<div>hi</div>";
        let ok = run("<\\W:t>.*</=t>", hay);
        assert_eq!(ok.len(), 1);
        assert_eq!(&hay[ok[0].start..ok[0].end], "<div>hi</div>");
        assert_eq!(ok[0].group("t", hay.as_bytes()), Some(b"div" as &[u8]));

        let bad = run("<\\W:t>.*</=t>", "<div>hi</span>");
        assert!(bad.is_empty(), "mismatched tag must not match");
    }

    #[test]
    fn atom_bind_through_set_engine_captures() {
        // A balanced group forces the set-reachability engine; the leading
        // `\W:t` is a single-atom bind, which takes the batched fast path
        // inside that engine. The capture must still be exact.
        let hay = "tag (5) rest";
        let m = run("\\W:t \\B(\\N)", hay);
        assert_eq!(m.len(), 1);
        assert_eq!(&hay[m[0].start..m[0].end], "tag (5)");
        assert_eq!(m[0].group("t", hay.as_bytes()), Some(b"tag" as &[u8]));

        // Two atom binds: the second register interns to a distinct id, so
        // this also covers the multi-register environment in the set engine.
        let hay2 = "alpha beta (7)";
        let m2 = run("\\W:t \\W:u \\B(\\N)", hay2);
        assert_eq!(m2.len(), 1);
        assert_eq!(m2[0].group("t", hay2.as_bytes()), Some(b"alpha" as &[u8]));
        assert_eq!(m2[0].group("u", hay2.as_bytes()), Some(b"beta" as &[u8]));
    }

    #[test]
    fn repeated_token_matches_only_a_repeat() {
        let ok = run("\\W:x =x", "the the cat");
        assert_eq!(ok.len(), 1);
        assert_eq!(&"the the cat"[ok[0].start..ok[0].end], "the the");

        let none = run("\\W:x =x", "the cat sat");
        assert!(none.is_empty());
    }

    #[test]
    fn scoped_binding_does_not_leak_out_of_its_group() {
        // A global `:x` bound inside a group leaks out, so a following `=x`
        // matches the repeat outside the group.
        let global = run("\\B(\\W:x) =x", "(cat) cat");
        assert_eq!(global.len(), 1);
        assert_eq!(&"(cat) cat"[global[0].start..global[0].end], "(cat) cat");
        // A scoped `::x` is dropped when the group closes, so the outside `=x`
        // has no binding and cannot match. A whole pattern of this form is a
        // parse error, so it is read as a part of one.
        let scoped = crate::parser::parse_part("\\B(\\W::x) =x", &crate::custom::ShapeSet::new()).expect("a part");
        assert!(scan(&scoped, b"(cat) cat").is_empty(), "a scoped bind must not leak out of its group");
        // Inside the group a scoped reference still resolves normally.
        assert_eq!(run("\\B(\\W::x =x)", "(the the)").len(), 1);
        assert!(run("\\B(\\W::x =x)", "(the cat)").is_empty());
    }

    #[test]
    fn balanced_group_handles_nesting() {
        let m = run("\\W\\B(.*)", "call f(g(x)) end");
        assert_eq!(m.len(), 1);
        assert_eq!(&"call f(g(x)) end"[m[0].start..m[0].end], "f(g(x))");

        let none = run("\\W\\B(.*)", "bare word");
        assert!(none.is_empty());
    }

    #[test]
    fn ordered_choice_matches_either() {
        let a = run("\\N | \\W", "12");
        assert_eq!(a.len(), 1);
        let b = run("\\N | \\W", "hi");
        assert_eq!(b.len(), 1);
    }

    #[test]
    fn ordered_choice_is_committed() {
        // The first alternative (a single word) wins, so the match
        // is "a", not the longer "a b" the second alternative would
        // produce. Union semantics would take the longer span.
        let m = run("\\W | \\W \\W", "a b");
        assert_eq!(m.len(), 2);
        assert_eq!(&"a b"[m[0].start..m[0].end], "a");
    }

    #[test]
    fn guard_requires_forward_literal() {
        let hit = run(". ~\"END\"", "begin END");
        assert!(!hit.is_empty());
        let miss = run(". ~\"END\"", "begin only");
        assert!(miss.is_empty());
    }

    #[test]
    fn parallel_scan_over_large_input_is_correct() {
        // 2000 word tokens exceed PARALLEL_SCAN_THRESHOLD, so the
        // per-start attempts run across cores. The repeated-token
        // pattern pairs them up: 2000 words yield 1000 non-overlapping
        // matches, and the parallel result must equal that exactly.
        let input = vec!["x"; 2000].join(" ");
        let m = run("\\W:p =p", &input);
        assert_eq!(m.len(), 1000);
        assert_eq!(&input[m[0].start..m[0].end], "x x");
    }

    #[test]
    fn ambiguous_anchor_fires_at_contested_points() {
        // `@ambiguous` fires on tokens overlapping a vantage-dependent point.
        // A garden-path sentence has such points, and the anchor is selective:
        // it matches some tokens but not every one, unlike a bare `.`.
        let src = "the old man the boats";
        let garden = run("@ambiguous .", src);
        assert!(!garden.is_empty(), "a garden-path sentence has contested points");
        let all = run(".", src).len();
        assert!(garden.len() < all, "@ambiguous is selective, not every token");
    }

    #[test]
    fn nested_anchor_matches_by_depth() {
        // `@nested>1` fires only on tokens more than one bracket deep. In
        // `f(g(x))`, `x` is two parens deep; nothing else is.
        let deep = run("@nested>1 .", "a f(g(x)) b");
        let got: Vec<&str> = deep.iter().map(|h| &"a f(g(x)) b"[h.start..h.end]).collect();
        assert_eq!(got, vec!["x"]);
        // `@nested>=1` fires on every token at least one bracket deep.
        let one = run("@nested>=1 .", "a (b c) d");
        let g1: Vec<&str> = one.iter().map(|h| &"a (b c) d"[h.start..h.end]).collect();
        assert_eq!(g1, vec!["b", "c"]);
    }

    #[test]
    fn seam_anchor_is_selective() {
        // `@seam` fires only at a cut of the token-kind reading, where the
        // sequence of kinds stops predicting itself, and never at the input's
        // first token, so it matches a strict, non-empty subset of the tokens
        // a bare `.` takes.
        let src = "let x = 1 ; let y = 2 ; print x ; print y ;";
        let all = run(".", src).len();
        let seams = run("@seam .", src);
        assert!(all >= 5, "the bare-dot baseline should match every token");
        assert!(
            !seams.is_empty() && seams.len() < all,
            "@seam should be selective: {} of {all} token(s), not none and not all",
            seams.len()
        );
        assert!(seams.iter().all(|m| m.start > 0), "no seam at the input's first token");
    }

    #[test]
    fn a_strain_anchor_takes_the_units_above_its_percentile() {
        // A stream that repeats one word, with a word of unseen bytes once in
        // the middle: its first byte is the most strained in the input.
        let src = format!("{}zqxj {}", "abcd ".repeat(400), "abcd ".repeat(400));
        let all = run(".", &src).len();
        let high = run("@strain:byte>99.5 .", &src);
        let got: Vec<&str> = high.iter().map(|m| &src[m.start..m.end]).collect();
        assert!(got.contains(&"zqxj"), "the unseen word is among the most strained: {got:?}");
        assert!(high.len() < all / 20, "a high percentile is selective: {} of {all}", high.len());
        assert!(run("@strain:byte>1000b .", &src).is_empty(), "no byte is strained a thousand bits");
    }

    #[test]
    fn a_bound_anchor_takes_the_weakest_cuts() {
        // Two runs of different bytes: the cut between them binds least.
        let src = format!("{}{}", "ab ab ".repeat(300), "xy xy ".repeat(300));
        let first_x = src.find('x').expect("the second run");
        let weakest = run("@bound:byte<=0.5 .", &src);
        assert!(
            weakest.iter().any(|m| m.start == first_x),
            "the seam between the runs is among the weakest cuts: {:?}",
            weakest.iter().map(|m| m.start).collect::<Vec<_>>()
        );
        let all = run(".", &src).len();
        assert!(weakest.len() < all / 10, "a low percentile is selective: {} of {all}", weakest.len());
    }

    #[test]
    fn the_gravity_anchors_match_nowhere_at_the_first_unit() {
        // The first unit has nothing before it and no cut before it, so it
        // reads neither strain nor binding at any grain.
        let src = "let x = f(a) ; let y = g(b) ; print x";
        for pat in ["@bound<10 .", "@strain>90 .", "@bound:byte<10 .", "@strain:super>=0 .", "@bound<=100b ."] {
            let found = run(pat, src);
            assert!(found.iter().all(|m| m.start > 0), "{pat} matches at the input's first unit: {found:?}");
        }
        assert!(!run("@bound<=100b .", src).is_empty(), "every later cut is read");
    }

    #[test]
    fn a_kin_anchor_takes_its_example_and_what_the_field_places_with_it() {
        let src = "alpha beta; gamma(delta)\n".repeat(200);
        let a_words = run("@kin:byte(\"a\") .", &src);
        let got: Vec<&str> = a_words.iter().map(|m| &src[m.start..m.end]).collect();
        assert!(got.contains(&"alpha"), "a token opening with the example's byte is kin to it: {got:?}");
        assert!(run("@kin:byte(\"~\") .", &src).is_empty(), "an example the input never contains matches nothing");
    }

    #[test]
    fn a_kin_reference_takes_a_token_the_field_places_with_the_bound_one() {
        use crate::ast::{Atom, Grain, Pattern};
        let part = |src: &str| crate::parser::parse_part(src, &crate::custom::ShapeSet::new()).expect(src);
        assert_eq!(part("=kin a"), Pattern::Atom(Atom::RegisterKin("a".into(), Grain::Token)));
        assert_eq!(part("=kin:super a"), Pattern::Atom(Atom::RegisterKin("a".into(), Grain::Super)));
        assert!(
            matches!(part("=kin"), Pattern::Atom(Atom::RegisterEq(name, _)) if name == "kin"),
            "with no register after it, kin is a register's name"
        );
        // Every word is one type at the token grain, so a word is kin to a word.
        assert_eq!(run("(\\W):a =kin a", "x y").len(), 1);
        // Too little input places no class, so only the same type is kin.
        assert!(run("(\\W):a =kin a", "x ;").is_empty(), "a word and a semicolon are not kin");
    }

    #[test]
    fn a_phase_anchor_names_a_period_by_length_or_by_rank() {
        use crate::ast::{AnchorKind, Pattern, PeriodRef};
        assert_eq!(crate::parse("@phase:2/6").expect("parses"), Pattern::Anchor(AnchorKind::PhaseIn(2, PeriodRef::Length(6))));
        assert_eq!(crate::parse("@phase:1#2").expect("parses"), Pattern::Anchor(AnchorKind::PhaseIn(1, PeriodRef::Rank(2))));
        assert!(crate::parse("@phase:6/6").is_err(), "a column is below its period");
        assert!(crate::parse("@phase:0/40").is_err(), "a period is within the lags searched");
        assert!(crate::parse("@phase:0#0").is_err(), "the strongest period is #1");
        assert!(crate::parse("@phase:40").is_err(), "no column is past the longest period");
        // Rows of two shapes, four tokens and six: both periods are live.
        let src = format!("{}{}", "k = 1 ;\n".repeat(150), "k = 1 , 2 ;\n".repeat(150));
        assert!(!run("@phase:0/4 .", &src).is_empty(), "column 0 of the 4-token period matches");
        assert!(!run("@phase:0/6 .", &src).is_empty(), "column 0 of the 6-token period matches");
        assert!(run("@phase:0/5 .", &src).is_empty(), "no 5-token period lives here");
        assert_eq!(
            run("@phase:0#1 .", &src).len(),
            run("@phase:0 .", &src).len(),
            "#1 is the strongest period, the one plain @phase counts in"
        );
    }

    #[test]
    fn the_gravity_anchors_parse_their_thresholds_and_refuse_what_names_nothing() {
        use crate::ast::{AnchorKind, Cmp, Grain, GravityReading, Level, Pattern, Real};
        let p = crate::parse("@strain>90").expect("a percentile");
        assert_eq!(
            p,
            Pattern::Anchor(AnchorKind::Gravity(
                GravityReading::Strain,
                Grain::Token,
                Cmp::Gt,
                Level::Percentile(Real::new(90.0))
            ))
        );
        let p = crate::parse("@bound:super<=-1.5b").expect("a negative value in bits");
        assert_eq!(
            p,
            Pattern::Anchor(AnchorKind::Gravity(GravityReading::Bound, Grain::Super, Cmp::Le, Level::Bits(Real::new(-1.5))))
        );
        assert!(crate::parse("@strain").is_err(), "a comparison is required");
        assert!(crate::parse("@strain>150").is_err(), "a percentile runs 0 to 100");
        assert!(crate::parse("@strain>150b").is_ok(), "bits are not a percentile");
        assert!(crate::parse("@strain:bytes>1").is_err(), "an unknown grain is refused");
        assert!(crate::parse("@kin:byte(\"ab\")").is_err(), "a byte-grain example is one byte");
        assert!(crate::parse("@kin(\"   \")").is_err(), "an example of whitespace names no token");
    }

    #[test]
    fn silhouette_matches_by_structural_form() {
        // `#"W(W,W)"` matches a two-argument call whatever the identifiers
        // are, and rejects a one-arg or three-arg call: structure, not content.
        let src = "foo(a,b) and bar(x,y) but baz(1) and qux(p,q,r)";
        let m = run("#\"W(W,W)\"", src);
        let got: Vec<&str> = m.iter().map(|h| &src[h.start..h.end]).collect();
        assert_eq!(got, vec!["foo(a,b)", "bar(x,y)"]);
    }

    #[test]
    fn negative_guard_requires_absence() {
        // `!~"lit"` keeps a match only when its forward window does not
        // contain the literal - negative lookahead that stays linear.
        let src = "run 7 fail 9 pass";
        let neg = run("\\N !~\"fail\"", src);
        let got: Vec<&str> = neg.iter().map(|h| &src[h.start..h.end]).collect();
        assert_eq!(got, vec!["9"], "only the number with no 'fail' after it");
        // The positive guard is unchanged: a number followed by 'fail'.
        let pos = run("\\N ~\"fail\"", src);
        let gotp: Vec<&str> = pos.iter().map(|h| &src[h.start..h.end]).collect();
        assert_eq!(gotp, vec!["7"]);
    }

    #[test]
    fn shape_backreference_is_a_fuzzy_repeat() {
        // `=shape x` matches any later token in the bound token's shape orbit,
        // not just an exact repeat: `cat dog` and `pin bad` are CVC CVC pairs.
        let src = "cat dog and pin bad the sky";
        let m = run("\\W:x =shape x", src);
        let got: Vec<&str> = m.iter().map(|h| &src[h.start..h.end]).collect();
        assert_eq!(got, vec!["cat dog", "pin bad"]);
        // The plain reference stays an exact repeat (no orbit widening).
        let exact = run("\\W:x =x", src);
        assert!(exact.is_empty(), "no adjacent exact word repeat in {src:?}");
    }

    #[test]
    fn case_backreference_matches_across_case() {
        let src = "Foo foo bar BAZ baz";
        let m = run("\\W:x =case x", src);
        let got: Vec<&str> = m.iter().map(|h| &src[h.start..h.end]).collect();
        assert_eq!(got, vec!["Foo foo", "BAZ baz"]);
    }

    #[test]
    fn magnitude_atom_parses_every_predicate_form() {
        for ok in ["\\M{>6}", "\\M{>=6}", "\\M{<3}", "\\M{<=3}", "\\M{mag>6}", "\\M{ mag >= 9 }"] {
            assert!(parse(ok).is_ok(), "should parse: {ok}");
        }
        for bad in ["\\M{}", "\\M{6}", "\\M{>x}", "\\M{bogus}"] {
            assert!(parse(bad).is_err(), "should reject: {bad}");
        }
    }

    #[test]
    fn magnitude_matches_numbers_by_scale() {
        // The scale substrate: `5` and `5000000000` are indistinguishable to
        // every other axis (both Number tokens), but the magnitude predicate
        // separates them - the capability regex structurally lacks.
        let src = "a 5 b 5000000000 c 42 d 999999999999";
        let m = run("\\M{>6}", src);
        let got: Vec<&str> = m.iter().map(|h| &src[h.start..h.end]).collect();
        assert_eq!(got, vec!["5000000000", "999999999999"]);
    }

    #[test]
    fn kind_magnitude_intersects_kind_and_scale() {
        // `\N{mag>6}` is a Number and magnitude > 6. The big number matches; a
        // word long enough to have magnitude > 6 (len > 64) does not, because
        // the kind must be Number - where kind-blind `\M{>6}` would take it.
        let longword = "a".repeat(70);
        let src = format!("5000000000 42 {longword}");
        let n: Vec<String> =
            run("\\N{mag>6}", &src).iter().map(|h| src[h.start..h.end].to_string()).collect();
        assert_eq!(n, vec!["5000000000".to_string()]);
        // `\M{>6}` is kind-blind, so it also takes the long word.
        let m: Vec<String> =
            run("\\M{>6}", &src).iter().map(|h| src[h.start..h.end].to_string()).collect();
        assert!(m.contains(&longword), "\\M{{>6}} is kind-blind and takes the long word");
        // The repeat form on a kind atom is unchanged: `\N{2}` is two numbers.
        let rep = run("\\N{2}", "a 1 2 3 b");
        assert_eq!(&"a 1 2 3 b"[rep[0].start..rep[0].end], "1 2");
    }

    #[test]
    fn magnitude_le_matches_small_tokens() {
        // A low-magnitude predicate keeps the small numbers and short words
        // and drops the huge value.
        let m = run("\\M{<3}", "tiny 5 huge 5000000000 mid 900");
        assert!(m.iter().all(|h| &"tiny 5 huge 5000000000 mid 900"[h.start..h.end] != "5000000000"));
        assert!(m.iter().any(|h| &"tiny 5 huge 5000000000 mid 900"[h.start..h.end] == "900"));
    }

    #[test]
    fn kv_lens_matches_both_separators() {
        // `@kv` generalizes assignment to `:` and `=`; a word with no
        // separator after it is not a key/value pair.
        let m = run("@kv", "name: value  x=5");
        let got: Vec<&str> = m.iter().map(|h| &"name: value  x=5"[h.start..h.end]).collect();
        assert_eq!(got, vec!["name:", "x="]);
    }

    #[test]
    fn flag_lens_matches_short_and_long() {
        // `-x` and `--verbose` are flags; `-5` is a dash then a number, not a
        // flag (the word requirement rejects it).
        let m = run("@flag", "run -x --verbose -5 end");
        let got: Vec<&str> = m.iter().map(|h| &"run -x --verbose -5 end"[h.start..h.end]).collect();
        assert_eq!(got, vec!["-x", "--verbose"]);
        // A name of several words is one flag, a value after `=` is no part of
        // it, and neither `a - b` nor `well-known` has one.
        let src = "git --no-pager log --color=never -n5 a - b well-known [-q] --a-b-c -";
        let got: Vec<&str> = run("@flag", src).iter().map(|h| &src[h.start..h.end]).collect();
        assert_eq!(got, vec!["--no-pager", "--color", "-n5", "-q", "--a-b-c"]);
        let src = "log --since=2026-01-01 -v";
        let got: Vec<&str> = run("@flag \"=\" .", src).iter().map(|h| &src[h.start..h.end]).collect();
        assert_eq!(got, vec!["--since=2026-01-01"]);
    }

    #[test]
    fn list_lens_requires_a_comma() {
        // A comma-separated run is a list; a bare word is not.
        let m = run("@list", "items a, b, c but lone words");
        assert_eq!(m.len(), 1);
        assert_eq!(&"items a, b, c but lone words"[m[0].start..m[0].end], "a, b, c");
    }

    #[test]
    fn range_lens_joins_numbers_not_clocks() {
        // `..`, `-`, and `:` all join two numbers; a `HH:MM` clock lexes as a
        // single timestamp token, so it is not a range.
        let src = "span 1..10 and 3-7 and 2:9 but 12:30 clock";
        let m = run("@range", src);
        let got: Vec<&str> = m.iter().map(|h| &src[h.start..h.end]).collect();
        assert_eq!(got, vec!["1..10", "3-7", "2:9"]);
    }

    #[test]
    fn field_addressing_anchors_to_csv_field() {
        let m = run("@3 \"ERROR\"", "a, b, ERROR");
        assert_eq!(m.len(), 1);
        assert_eq!(&"a, b, ERROR"[m[0].start..m[0].end], "ERROR");
        // Field 3 has OK, not ERROR, so nothing matches.
        assert!(run("@3 \"ERROR\"", "a, b, OK").is_empty());
        // @2 selects the second field's word.
        let m2 = run("@2 \\W", "a, hello, c");
        assert_eq!(m2.len(), 1);
        assert_eq!(&"a, hello, c"[m2[0].start..m2[0].end], "hello");
    }

    /// `^` selects the token that leads its line, which separates a word
    /// being used from the same word mentioned later in the line.
    #[test]
    fn line_start_anchor_selects_only_line_leading_tokens() {
        let input = "cat file\nrun cat\ncat again";
        let m = run(r#"^ "cat""#, input);
        assert_eq!(m.len(), 2, "two lines LEAD with cat, one merely mentions it");
        assert_eq!(m[0].start, 0);
        assert_eq!(&input[m[1].start..m[1].end], "cat");
        assert!(m[1].start > input.find("run").unwrap(), "the third line's cat");

        // Indentation does not stop a token leading its line.
        assert_eq!(run(r#"^ "cat""#, "   \n\t cat x").len(), 1);
        // Without the anchor every occurrence matches.
        assert_eq!(run(r#""cat""#, input).len(), 3);
        // A token that never leads a line is never selected.
        assert_eq!(run(r#"^ "cat""#, "run cat here").len(), 0);
    }

    /// `$` is the mirror: the token that ends its line.
    #[test]
    fn line_end_anchor_selects_only_line_trailing_tokens() {
        let input = "run cat\ncat file\nx cat";
        let m = run(r#"$ "cat""#, input);
        assert_eq!(m.len(), 2, "two lines END with cat");
        assert_eq!(run(r#"$ "cat""#, "cat trailing spaces   ").len(), 0);
        assert_eq!(run(r#"$ "cat""#, "ends with cat   ").len(), 1, "trailing space still ends the line");
    }

    /// Composed with alternation, the anchors express "at a position where
    /// a command may begin" for line-oriented input, without the pattern
    /// language needing to know any particular shell's syntax.
    #[test]
    fn anchors_compose_with_alternation_into_a_position_class() {
        let pat = r#"(^ | "|" | ";") "cat""#;
        assert_eq!(run(pat, "cat x").len(), 1, "start of input");
        assert_eq!(run(pat, "a | cat x").len(), 1, "after a pipe");
        assert_eq!(run(pat, "a ; cat x").len(), 1, "after a separator");
        assert_eq!(run(pat, "echo the cat sat").len(), 0, "mid-line mention");
    }

    /// Both anchors match at once for a token that is alone on its line.
    #[test]
    fn a_token_alone_on_its_line_both_leads_and_ends_it() {
        assert_eq!(run(r#"^ $ "cat""#, "x\ncat\ny").len(), 1);
        assert_eq!(run(r#"^ $ "cat""#, "x\ncat y\nz").len(), 0);
    }

    /// Byte spans of a match list, for comparing one engine against another
    /// without asserting on the registers each happened to bind.
    fn byte_spans(ms: &[Span]) -> Vec<(usize, usize)> {
        ms.iter().map(|m| (m.start(), m.end())).collect()
    }

    /// A greedy repetition over a lazily quantified body reaches a position
    /// twice: once inside a single long body match, and again as two short
    /// ones. The second is the derivation leftmost-first prefers, so the
    /// repetition must keep it rather than whichever iteration arrived first.
    #[test]
    fn a_greedy_loop_over_a_lazy_body_keeps_the_preferred_derivation() {
        let p = parse("(.+?)+").unwrap();
        let input = "956 116 bar";
        let set = scan(&p, input.as_bytes());
        let single = crate::nfa::scan_nfa(&p, input.as_bytes())
            .expect("the single-pass engine takes this pattern");
        assert_eq!(byte_spans(&set), byte_spans(&single), "the two engines rank this the same");
        assert_eq!(set.len(), 1, "one match spanning the input, not one per token");
    }

    /// Taking a greedy option and letting a nullable body match empty
    /// outranks declining the option, because continuing sorts below stopping
    /// where the two differ. Each match is then the single token the leading
    /// atom consumes.
    #[test]
    fn a_greedy_option_prefers_a_nullable_body_matching_empty() {
        let p = parse(". (.{0,2}?)?").unwrap();
        let input = "488 foo 786 qux ";
        let set = scan(&p, input.as_bytes());
        let single = crate::nfa::scan_nfa(&p, input.as_bytes())
            .expect("the single-pass engine takes this pattern");
        assert_eq!(byte_spans(&set), byte_spans(&single), "the two engines rank this the same");
        assert_eq!(set.len(), 4, "one match per token, not one per two");
    }

    /// The texts of the matches of `pattern` in `input`, which are the same for
    /// a stream that brings the input in pieces of any size.
    fn found_in_pieces(pattern: &str, input: &str) -> Vec<String> {
        let p = parse(pattern).expect(pattern);
        let spans = scan(&p, input.as_bytes());
        for size in [1, 2, 3, 5, 9] {
            let of_stream = crate::streaming::scan_chunked(&p, input.as_bytes().chunks(size));
            assert_eq!(of_stream, spans, "{pattern} over {input:?} in pieces of {size}");
        }
        spans.iter().map(|s| input[s.range()].to_string()).collect()
    }

    /// A text in quotes that is several tokens matches whole tokens that are
    /// that text. A run of spaces is a token too, so one space in the text is
    /// one space in the input, inside the text and at its ends.
    #[test]
    fn a_quoted_text_of_several_tokens_is_matched_as_written() {
        let cases: &[(&str, &str, &[&str])] = &[
            (r#""->""#, "a -> b --> c", &["->", "->"]),
            (r#""order=""#, "order=5 border=6 order =7", &["order="]),
            (r#""disk full""#, "disk full, disk  full, mydisk full, disk fuller", &["disk full"]),
            (r#""x = ""#, "x = 5; x =  6; x =7; max = 8", &["x = "]),
            (r#"" -> ""#, "a -> b->c  -> d", &[" -> "]),
            (r#"" ""#, "a b  c", &[" "]),
            (r#""a" " " "b""#, "a b, a  b", &["a b"]),
            (r#""x =" \N"#, "x = 5; x =  6", &["x = 5", "x =  6"]),
            (r#""'abc'""#, "x = 'abc'; b'abc'; 'abcd'", &["'abc'", "'abc'"]),
            (r#""\"a b\"""#, r#"say "a b" now"#, &[r#""a b""#]),
            (r#"["->" ";"]"#, "a -> b; c - d", &["->", ";"]),
            (r#"["-" "->"]"#, "a -> b - c", &["->", "-"]),
            (r#"("disk full" | "disk") \W"#, "disk full now, disk empty", &["disk full now", "disk empty"]),
            (r#""->"{2}"#, "a ->-> b -> c", &["->->"]),
            (r#"\B("a b")"#, "(a b) (a  b)", &["(a b)"]),
            (r#"\W "->" \W"#, "a->b, c - > d", &["a->b"]),
            ("\"a\nb\"", "x a\nb y a b", &["a\nb"]),
        ];
        for (pattern, input, found) in cases {
            assert_eq!(found_in_pieces(pattern, input), *found, "{pattern} over {input:?}");
        }
    }

    /// The same under a group: the whole text is compared as the group compares
    /// one token.
    #[test]
    fn a_quoted_text_of_several_tokens_compares_under_a_group() {
        let cases: &[(&str, &str, &[&str])] = &[
            ("(?orbit:case \"Disk Full\")", "DISK FULL, dis\u{212a} full, disk  full", &["DISK FULL", "dis\u{212a} full"]),
            ("(?orbit:case/ascii \"Disk Full\")", "DISK FULL, dis\u{212a} full", &["DISK FULL"]),
            ("(?orbit:case/full \"Stra\u{df}e 5\")", "STRASSE 5, stra\u{df}e 55", &["STRASSE 5"]),
            ("(?orbit:case/lower \"\u{3a3}\u{3a3} a\")", "\u{3c3}\u{3c2} A, \u{3c3}\u{3c3} a", &["\u{3c3}\u{3c2} A"]),
            ("(?orbit:fold \"caf\u{e9} noir\")", "Cafe NOIR, cafe\u{301} noir, cafes noir", &["Cafe NOIR", "cafe\u{301} noir"]),
            ("(?orbit:path \"b/c = d\")", "b\\c = d, b/c = d, b/c == d", &["b\\c = d", "b/c = d"]),
            ("(?orbit:shape \"cat 5\")", "dog 7, cat 55, eat 5", &["dog 7"]),
        ];
        for (pattern, input, found) in cases {
            assert_eq!(found_in_pieces(pattern, input), *found, "{pattern} over {input:?}");
        }
    }

    /// A saved name has all that its part of the pattern matched: every token of
    /// a quoted text, its spaces, and every token of a unit.
    #[test]
    fn a_saved_name_has_every_token_of_a_text_and_of_a_unit() {
        for (pattern, input, saved) in [
            (r#""disk full":s"#, "the disk full", "disk full"),
            (r#"" = ":s \N"#, "a = 5", " = "),
            (r#"["->" ";"]:s"#, "a -> b", "->"),
            (r#"\{assign}:s ";""#, "x = 5 * 3; y", "x = 5 * 3"),
        ] {
            let found = run(pattern, input);
            let name = found[0].capture_named("s").expect(pattern);
            assert_eq!(&input[name.start()..name.end()], saved, "{pattern}");
        }
    }

    /// A condition on the text before or after a position reads a quoted text
    /// with its spaces, and a whole unit.
    #[test]
    fn a_condition_around_a_position_reads_a_quoted_text_and_a_unit() {
        let cases: &[(&str, &str, &[&str])] = &[
            (r#"~<("x = ") \N"#, "x = 5, y = 6, x =  7", &["5"]),
            (r#"~<("x =") \N"#, "x = 5, y = 6, x =  7", &["5", "7"]),
            (r#"~<(" -> ") \W"#, "a -> b->c", &["b"]),
            (r#"\W ~(" =")"#, "x = 5 y=6", &["x"]),
            ("~<((?orbit:fold \"caf\u{e9} no\")) \\N", "cafe NO 5, no 6", &["5"]),
            (r#"~<(\{assign}) ";""#, "x = 5 * 3; y;", &[";"]),
            (r#"~<(\{assign} ";") \W"#, "x = 5 * 3; y", &["y"]),
            (r#"[\{assign} "y"]"#, "x = 5 * 3; y", &["x = 5 * 3", "y"]),
            (r"\{assign}", "x = f(a,\n b) * 3; y = 2\nz = [1,\n 2]\nw = 9\n", &["y = 2", "z =", "w = 9"]),
        ];
        for (pattern, input, found) in cases {
            assert_eq!(found_in_pieces(pattern, input), *found, "{pattern} over {input:?}");
        }
    }

    /// Where one token is compared, a text of several and a unit are refused.
    #[test]
    fn a_text_of_several_tokens_is_refused_where_one_token_is_compared() {
        for (pattern, why) in [
            (r#""""#, "needs a character"),
            (r#""a b"~1"#, "takes no ~ with a number"),
            (r#""a "~1"#, "takes no ~ with a number"),
            (r#"("a b" "c" "d")~1"#, "single-token atoms"),
            (r#"(\{assign} "c" "d")~1"#, "single-token atoms"),
            (r#"[^ "->"]"#, "can be more than one"),
            (r#"["->" && \W]"#, "can be more than one"),
            (r#"(?orbit:ip "a b")"#, "a text of several tokens is in it"),
        ] {
            let refused = parse(pattern).expect_err(pattern);
            assert!(refused.msg.contains(why), "{pattern}: {}", refused.msg);
        }
    }
}
