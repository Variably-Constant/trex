//! The relation axis's numbers over a stream, read with no edge list made.
//!
//! The nodes of the relation graph are the stream's significant tokens, known
//! here by their number among them. Its edges are of four kinds, and each is
//! read from the tokens themselves:
//!
//! - *adjacent*: a token and the next one;
//! - *operator*: the tokens either side of an operator;
//! - *enclosure*: the word that heads a bracket group and each content token
//!   inside the group, a content token being any but a bracket;
//! - *reuse*: a token and the last one before it with the same text.
//!
//! A head's next token is the bracket that opens its group. An enclosure edge
//! ends at no bracket, so it is no adjacent edge; its head is followed by a
//! bracket and not by an operator, so it is no operator edge; and a word heads
//! one group, so no enclosure edge is made twice. The only edges that can be
//! the same are a reuse and one of another kind, which is a test on its two
//! tokens.
//!
//! A token's neighbors are then three sets with no token in common: the few
//! *near* it (the tokens either side, the other operand of an operator beside
//! it, and the reuses that are no other edge), the heads of the groups it is
//! in, and the content of the group it heads. Two tokens' common neighbors are
//! counted set by set: the near ones one at a time, the heads by how many the
//! two tokens' chains of groups share, and the contents by the groups' counts.
//! So an edge's triangles are counted with no adjacency made, and the curvature
//! of every edge is folded as it is read.
//!
//! The crossing count at a boundary is how many edges start before it less how
//! many end there, so the minimal cut and the peak are the least and the most
//! of a running sum over the tokens. Each reading folds over runs of tokens,
//! which a long stream reads across the cores.

use std::collections::HashMap;

use flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf;

use super::is_operator;
use crate::echo::{Repeats, RunKeys, partitions_for};
use crate::filled::{filled_by_lengths, filled_in_runs_taking, filled_taking, plan_taking};
use crate::fxhash::FxFinalBuild;
use crate::token::{BracketKind, Token, TokenKind};
use crate::topology::Topology;

mod field;

pub use field::analyze_across_cores;

/// From this many tokens the report and the field are read across the cores.
const ACROSS_FROM: usize = 1 << 15;

/// The tokens of one run of the reading across the cores.
const LEAF: usize = 1 << 14;

/// The tokens of one run of the edges at the least. A run sets out the heads
/// around its first token, which this many tokens share.
const EDGES_LEAF: usize = 1 << 9;

/// About how many nanoseconds a pass takes a token, which only says how the work
/// is shared: one that reads a token or copies what another read of it, one that
/// looks its text up, and the one that reads its edges, with what each enclosure
/// edge adds.
const TOKEN_NS: usize = 4;
const REUSE_NS: usize = 40;
const EDGES_NS: usize = 200;
const ENCLOSURE_NS: usize = 10;

/// No token.
const NONE: u32 = u32::MAX;

/// The group of the tokens inside no bracket group. No word heads it and
/// nothing is inside it.
const ROOT: u32 = 0;

/// The relation axis's numbers over a stream: what
/// [`analyze`](super::analyze)'s field and the graph readings over it come to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RelationReport {
    /// How many tokens the lexer read, whitespace included.
    pub tokens: usize,
    /// The deepest nesting of brackets.
    pub max_depth: u16,
    /// How many tokens are inside at least one bracket group.
    pub nesting_load: usize,
    /// The edges from a bracket group's head to the tokens inside it.
    pub encloses: usize,
    /// The edges between the operands of a binding punctuation.
    pub operators: usize,
    /// The edges from each significant token to the next.
    pub adjacencies: usize,
    /// The reuses: later occurrences of repeated content joined to the
    /// earlier. They are what the brackets alone do not determine, so the
    /// boundary reading's holographic defect is this count.
    pub reuse_chords: usize,
    /// The reuses whose two occurrences are at different depths.
    pub scope_crossing_chords: usize,
    /// The reuses' depth differences summed without sign: 0 for a tree, and
    /// positive once a reuse crosses a scope.
    pub holonomy: u32,
    /// The same sum with its sign: positive where reuse flows inward, negative
    /// outward, 0 where the two cancel.
    pub net_holonomy: i32,
    /// The brackets among the tokens, opens and closes, paired or not.
    pub boundary_events: usize,
    /// The balanced bracket groups.
    pub bulk_nodes: usize,
    /// Whether every bracket is balanced, so that the brackets alone determine
    /// the nesting.
    pub boundary_closed: bool,
    /// The enclosure edges rebuilt from the brackets alone.
    pub rebuilt_edges: usize,
    /// The most negative edge curvature: the sharpest bottleneck, 0 for a graph
    /// with no edges.
    pub min_ricci: i32,
    /// The mean edge curvature.
    pub mean_ricci: f32,
    /// The edges of negative curvature: the bottlenecks.
    pub bridges: usize,
    /// The graph's nodes, edges, components and independent loops.
    pub topology: Topology,
    /// The longest run of tokens a single reuse joins in one step; 0 where
    /// nothing is reused.
    pub max_shortcut: usize,
    /// The most relation edges crossing any boundary between two tokens.
    pub peak_entanglement: usize,
    /// The first boundary between two tokens that the fewest relation edges
    /// cross; `None` where the stream has no boundary inside it.
    pub minimal_cut: Option<MinimalCut>,
}

/// A boundary between two tokens, and the relation edges that cross it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MinimalCut {
    /// The index of the token after it.
    pub token: usize,
    /// The byte that token starts at.
    pub start: usize,
    /// How many relation edges cross it.
    pub crossings: usize,
}

/// The relation axis's numbers over an already-lexed stream: what the field
/// [`analyze`](super::analyze) makes and the readings of its graph come to,
/// with neither made. A long stream is read across the cores.
#[must_use]
pub fn report(toks: &[Token], bytes: &[u8]) -> RelationReport {
    if toks.len() < ACROSS_FROM {
        in_runs(toks, bytes, toks.len().max(1), 1)
    } else {
        in_runs(toks, bytes, LEAF, partitions_for(toks.len()))
    }
}

/// The relation axis's numbers over `input`'s lex. Through an
/// [`Input`](crate::lattice::Input) they are the ones the input's lattice
/// keeps, read on the first ask over the lex the lattice keeps; over bytes they
/// are read for this call over a lex of them.
#[must_use]
pub fn report_in(input: &(impl crate::lattice::AsInput + ?Sized)) -> RelationReport {
    use crate::lattice::input::sealed::{Given, Token as Asked};
    match crate::lattice::AsInput::given(input, Asked(())) {
        Given::Bytes(bytes) => report(&crate::lattice::whole_lex(bytes), bytes),
        Given::Input(input) => *input.read().relation_report(),
    }
}

/// How the edges of `significant` tokens are cut into runs of at most `leaf`
/// tokens, `encloses` of the edges being enclosures: how many tokens a run has,
/// and about how many nanoseconds one takes.
///
/// A token has an edge from every head around it, so a run of a deep nesting has
/// fewer tokens, and one of a short stream is cut where its edges take as long as
/// those of a stream read across the cores for its length.
fn edge_runs(significant: usize, encloses: usize, leaf: usize) -> (usize, usize) {
    let ns = significant.saturating_mul(EDGES_NS).saturating_add(encloses.saturating_mul(ENCLOSURE_NS));
    let wanted = if ns < ACROSS_FROM * EDGES_NS { 1 } else { ns.div_ceil(LEAF * EDGES_NS) };
    let tokens = leaf.min(significant.div_ceil(wanted).max(EDGES_LEAF)).max(1);
    (tokens, ns / significant.div_ceil(tokens).max(1))
}

/// [`report`] in runs of `leaf` tokens, the reuses found in `partitions`
/// partitions, a power of two. A stream of one run is read by the caller alone,
/// but for its edges where [`edge_runs`] cuts them.
fn in_runs(toks: &[Token], bytes: &[u8], leaf: usize, partitions: usize) -> RelationReport {
    let (graph, nesting) = Graph::of(toks, bytes, leaf, partitions);
    let reading = crate::trace::phase("relation: the edges");
    let significant = graph.what.len();
    let (leaf, taking) = edge_runs(significant, nesting.encloses, leaf);
    let tallies = filled_taking(significant.div_ceil(leaf), 1, taking, |first, slots| {
        for r in first..first + slots.len() {
            slots.push(graph.tally(r * leaf, significant.min((r + 1) * leaf)));
        }
    });
    let all = tallies.iter().fold(Tally::none(), |all, run| all.then(run));
    drop(reading);

    // The adjacent edges join every significant token to every other, so the
    // graph is one component of them all once there are two.
    let nodes = if significant < 2 { 0 } else { significant };
    let components = usize::from(nodes > 0);
    let before = |token: usize, crossings: usize| MinimalCut { token, start: toks[token].start(), crossings };
    let minimal_cut = match graph.token.first() {
        _ if toks.len() < 2 => None,
        // No edge starts before the first significant token.
        None => Some(before(1, 0)),
        Some(&first) if first > 0 => Some(before(1, 0)),
        Some(_) => all.low.map(|(crossings, s)| before(graph.token[s as usize] as usize + 1, crossings as usize)),
    };
    RelationReport {
        tokens: toks.len(),
        max_depth: nesting.max_depth,
        nesting_load: nesting.nesting_load,
        encloses: nesting.encloses,
        operators: all.operators,
        adjacencies: significant.saturating_sub(1),
        reuse_chords: all.chords,
        scope_crossing_chords: all.scope_crossing,
        holonomy: all.holonomy,
        net_holonomy: all.net_holonomy,
        boundary_events: nesting.boundary_events,
        bulk_nodes: nesting.bulk_nodes,
        boundary_closed: nesting.boundary_closed,
        rebuilt_edges: nesting.rebuilt_edges,
        min_ricci: if all.edges == 0 { 0 } else { all.least },
        mean_ricci: if all.edges == 0 { 0.0 } else { all.sum as f32 / all.edges as f32 },
        bridges: all.bridges,
        topology: Topology { nodes, edges: all.edges, components, cycle_rank: (all.edges + components).saturating_sub(nodes) },
        max_shortcut: all.shortcut as usize,
        peak_entanglement: all.high.max(0) as usize,
        minimal_cut,
    }
}

/// An index or a count as the width the tokens are numbered in.
fn number(i: usize) -> u32 {
    u32::try_from(i).expect("a token index within the stored width")
}

/// What a significant token is, as far as the readings ask.
#[derive(Clone, Copy)]
struct What(u8);

impl What {
    /// An opening bracket.
    const OPEN: u8 = 1;
    /// A closing bracket.
    const CLOSE: u8 = 1 << 1;
    /// The lexer paired the bracket.
    const PAIRED: u8 = 1 << 2;
    const WORD: u8 = 1 << 3;
    const PUNCT: u8 = 1 << 4;
    /// A punctuation that binds its operands.
    const OPERATOR: u8 = 1 << 5;
    /// The bit a bracket's kind starts at.
    const KIND: u32 = 6;

    fn of(t: &Token, bytes: &[u8]) -> What {
        let paired = if t.mate().is_some() { Self::PAIRED } else { 0 };
        let kind_bits = |kind: BracketKind| (kind as u8) << Self::KIND;
        What(match t.kind {
            TokenKind::Open(kind) => Self::OPEN | paired | kind_bits(kind),
            TokenKind::Close(kind) => Self::CLOSE | paired | kind_bits(kind),
            TokenKind::Word => Self::WORD,
            TokenKind::Punct if is_operator(&bytes[t.span()]) => Self::PUNCT | Self::OPERATOR,
            TokenKind::Punct => Self::PUNCT,
            _ => 0,
        })
    }

    fn is_bracket(self) -> bool {
        self.0 & (Self::OPEN | Self::CLOSE) != 0
    }

    /// A content token: any but a bracket.
    fn is_content(self) -> bool {
        !self.is_bracket()
    }

    fn is_word(self) -> bool {
        self.0 & Self::WORD != 0
    }

    fn is_operator(self) -> bool {
        self.0 & Self::OPERATOR != 0
    }

    /// A token whose text can recur: any but a bracket or a punctuation.
    fn recurs(self) -> bool {
        self.0 & (Self::OPEN | Self::CLOSE | Self::PUNCT) == 0
    }

    fn opens(self) -> bool {
        self.0 & Self::OPEN != 0
    }

    /// An opening bracket the lexer paired.
    fn opens_group(self) -> bool {
        self.0 & (Self::OPEN | Self::PAIRED) == Self::OPEN | Self::PAIRED
    }

    /// A closing bracket the lexer paired.
    fn closes_group(self) -> bool {
        self.0 & (Self::CLOSE | Self::PAIRED) == Self::CLOSE | Self::PAIRED
    }

    /// A bracket's kind.
    fn kind(self) -> u8 {
        self.0 >> Self::KIND
    }
}

/// A bracket of the stream, paired or not.
#[derive(Clone, Copy)]
struct Bracket {
    /// Its number among the significant tokens.
    at: u32,
    /// Its index in the stream.
    token: u32,
    /// The group the tokens after it are in, up to the next bracket.
    after: u32,
}

/// A bracket group: a bracket the lexer paired, and the tokens after it up to
/// the close that ends it. Every number here is among the significant tokens.
#[derive(Clone, Copy)]
struct Group {
    /// The number of the bracket that opens it.
    open: u32,
    /// The number of the bracket that ends it, the count of tokens where none
    /// does.
    end: u32,
    /// The group it is inside.
    outer: u32,
    /// The innermost group a word heads, of this one and those it is inside;
    /// [`ROOT`] where a word heads none of them.
    within: u32,
    /// How many groups these are, itself counted.
    depth: u32,
    /// How many of them a word heads.
    heads: u32,
    /// The content tokens inside it.
    inside: u32,
}

impl Group {
    /// Whether the token numbered `s` is between its brackets.
    fn contains(&self, s: u32) -> bool {
        self.open < s && s < self.end
    }
}

/// What the walk over the brackets reads beside the groups.
struct Nesting {
    nesting_load: usize,
    max_depth: u16,
    encloses: usize,
    boundary_events: usize,
    bulk_nodes: usize,
    boundary_closed: bool,
    rebuilt_edges: usize,
}

/// How deep the tokens counted so far are.
struct Depths {
    nested: usize,
    deepest: u16,
}

impl Depths {
    /// `tokens` more tokens, each inside `depth` groups.
    fn add(&mut self, tokens: usize, depth: usize) {
        if tokens > 0 {
            let depth = depth as u16;
            self.deepest = self.deepest.max(depth);
            if depth > 0 {
                self.nested += tokens;
            }
        }
    }
}

/// The groups of `brackets`, [`ROOT`] first and the rest in the order they
/// open, each bracket's `after` set, and the numbers read on the way. `what`
/// is every significant token's, and `tokens` the length of the stream.
///
/// The groups are those of the brackets the lexer paired. The boundary reading
/// takes every bracket: a close matches the last open left, and is balanced
/// where the two are of one kind.
fn nest(brackets: &mut [Bracket], what: &[What], tokens: usize) -> (Vec<Group>, Nesting) {
    /// An open the boundary reading has not matched yet.
    struct Opened {
        kind: u8,
        /// Whether a word heads it.
        headed: bool,
        /// The content tokens before it.
        content_before: u32,
    }
    let significant = number(what.len());
    let root = Group { open: 0, end: 0, outer: ROOT, within: ROOT, depth: 0, heads: 0, inside: 0 };
    let mut groups = vec![root];
    // The groups not ended yet, innermost last.
    let mut inside: Vec<u32> = Vec::new();
    let mut opened: Vec<Opened> = Vec::new();
    let mut balanced = true;
    let (mut bulk_nodes, mut rebuilt_edges) = (0, 0);
    let mut depths = Depths { nested: 0, deepest: 0 };
    let mut read_to = 0;
    for (before, bracket) in brackets.iter_mut().enumerate() {
        let s = bracket.at as usize;
        let headed = s > 0 && what[s - 1].is_word();
        let content_before = bracket.at - number(before);
        depths.add(bracket.token as usize - read_to, inside.len());
        if what[s].opens() {
            opened.push(Opened { kind: what[s].kind(), headed, content_before });
        } else {
            match opened.pop() {
                Some(open) if open.kind == what[s].kind() => {
                    bulk_nodes += 1;
                    if open.headed {
                        rebuilt_edges += (content_before - open.content_before) as usize;
                    }
                }
                Some(_) | None => balanced = false,
            }
        }
        if what[s].closes_group()
            && let Some(ended) = inside.pop()
        {
            let group = &mut groups[ended as usize];
            group.end = bracket.at;
            group.inside = content_before - group.inside;
        }
        depths.add(1, inside.len());
        read_to = bracket.token as usize + 1;
        if what[s].opens_group() {
            let id = number(groups.len());
            let outer = inside.last().map_or(ROOT, |&group| group);
            let around = groups[outer as usize];
            groups.push(Group {
                open: bracket.at,
                end: significant,
                outer,
                within: if headed { id } else { around.within },
                depth: around.depth + 1,
                heads: around.heads + u32::from(headed),
                // The content before it, until what is inside it is known.
                inside: content_before,
            });
            inside.push(id);
        }
        bracket.after = inside.last().map_or(ROOT, |&group| group);
    }
    depths.add(tokens - read_to, inside.len());
    // A group no close ended runs to the end of the stream.
    let content = significant - number(brackets.len());
    for &group in &inside {
        let group = &mut groups[group as usize];
        group.inside = content - group.inside;
    }
    // A group a word heads is its own innermost such group, and its content has
    // an edge from the word each.
    let encloses = (0..).zip(&groups).skip(1).filter(|&(id, group)| group.within == id).map(|(_, group)| group.inside as usize).sum();
    let nesting = Nesting {
        nesting_load: depths.nested,
        max_depth: depths.deepest,
        encloses,
        boundary_events: brackets.len(),
        bulk_nodes,
        boundary_closed: balanced && opened.is_empty(),
        rebuilt_edges,
    };
    (groups, nesting)
}

/// The tokens with a token's text nearest before and after it, [`NONE`] where
/// there is none.
#[derive(Clone, Copy)]
struct Reuse {
    before: u32,
    after: u32,
}

impl Reuse {
    const NEITHER: Reuse = Reuse { before: NONE, after: NONE };
}

/// Each token's reuses, read in one walk. `text` is a token's text.
fn reuses_in_one_walk<'b>(what: &[What], text: impl Fn(usize) -> &'b [u8]) -> Vec<Reuse> {
    let mut reuses = vec![Reuse::NEITHER; what.len()];
    let mut last: HashMap<&[u8], usize, FxFinalBuild> = HashMap::default();
    for (s, what) in what.iter().enumerate() {
        if what.recurs()
            && let Some(before) = last.insert(text(s), s)
        {
            reuses[s].before = number(before);
            reuses[before].after = number(s);
        }
    }
    reuses
}

/// The reuses of the tokens of one partition.
struct Partition {
    /// In stream order.
    reuses: Vec<Reuse>,
    /// Where each run's tokens start in `reuses`.
    from: Vec<u32>,
}

/// Each token's reuses, read in runs of `leaf` tokens across the cores: every
/// occurrence of a text is in one of `partitions` partitions, named by the
/// text's hash, and each partition is read in stream order.
fn reuses_in_partitions<'b>(what: &[What], text: impl Fn(usize) -> &'b [u8] + Sync, leaf: usize, partitions: usize) -> Vec<Reuse> {
    let (mut reuses, runs) = filled_in_runs_taking(what.len(), leaf, REUSE_NS, |first, slots| {
        let mut recurring: Vec<(u32, u32)> = Vec::with_capacity(slots.len());
        for (k, what) in what[first..first + slots.len()].iter().enumerate() {
            if what.recurs() {
                recurring.push((number(first + k), Repeats::index_of(&text(first + k))));
            }
            slots.push(Reuse::NEITHER);
        }
        RunKeys::split(&recurring, partitions)
    });

    let mut read: Vec<Option<Partition>> = (0..partitions).map(|_| None).collect();
    let plan = plan_taking(partitions, what.len() / partitions * REUSE_NS);
    for_each_chunk_indexed_min_leaf(&plan, &mut read, 1, |first, out| {
        for (k, slot) in out.iter_mut().enumerate() {
            *slot = Some(read_partition(&runs, first + k, &text));
        }
    });
    let read: Vec<Partition> = read.into_iter().map(|partition| partition.expect("every partition is read")).collect();

    let mut of_runs: Vec<&mut [Reuse]> = reuses.chunks_mut(leaf).collect();
    let plan = plan_taking(of_runs.len(), leaf.saturating_mul(TOKEN_NS));
    for_each_chunk_indexed_min_leaf(&plan, &mut of_runs, 1, |first, out| {
        for (k, of_run) in out.iter_mut().enumerate() {
            let r = first + k;
            for (p, partition) in read.iter().enumerate() {
                let members = runs[r].of(p);
                let found = &partition.reuses[partition.from[r] as usize..][..members.len()];
                for (&(s, _hash), reuse) in members.iter().zip(found) {
                    of_run[s as usize - r * leaf] = *reuse;
                }
            }
        }
    });
    reuses
}

/// The reuses of the tokens of partition `p` of `runs`.
fn read_partition<'b>(runs: &[RunKeys], p: usize, text: &(impl Fn(usize) -> &'b [u8] + Sync)) -> Partition {
    let mut from = Vec::with_capacity(runs.len());
    let mut members = 0;
    for run in runs {
        from.push(number(members));
        members += run.of(p).len();
    }
    // A text counted once is no other token's, so its token is read with no
    // lookup.
    let seen = Repeats::over(members, |table| {
        for run in runs {
            for &(_, hash) in run.of(p) {
                table.saw(hash);
            }
        }
    });
    // Each text's last token so far, and that token's index in the partition.
    let mut last: HashMap<&[u8], (u32, usize), FxFinalBuild> = HashMap::default();
    let mut reuses: Vec<Reuse> = Vec::with_capacity(members);
    for run in runs {
        for &(s, hash) in run.of(p) {
            let mut reuse = Reuse::NEITHER;
            if !seen.once(hash)
                && let Some((before, index)) = last.insert(text(s as usize), (s, reuses.len()))
            {
                reuse.before = before;
                reuses[index].after = s;
            }
            reuses.push(reuse);
        }
    }
    Partition { reuses, from }
}

/// The relation graph of a stream, its edges read as they are asked for.
struct Graph<'a> {
    toks: &'a [Token],
    /// Each significant token's index in the stream.
    token: Vec<u32>,
    /// What each one is.
    what: Vec<What>,
    /// The group each one is in; for a bracket that opens a group, that group.
    group: Vec<u32>,
    groups: Vec<Group>,
    reuses: Vec<Reuse>,
}

/// A few tokens, none twice.
#[derive(Clone, Copy)]
struct Near {
    /// The tokens, then [`NONE`].
    tokens: [u32; 6],
    count: usize,
}

impl Near {
    fn push(&mut self, s: u32) {
        self.tokens[self.count] = s;
        self.count += 1;
    }

    fn has(&self, s: u32) -> bool {
        self.tokens.contains(&s)
    }

    fn as_slice(&self) -> &[u32] {
        &self.tokens[..self.count]
    }
}

/// A token and its neighbors: those near it, the heads of the groups it is in,
/// and the content of the group it heads.
#[derive(Clone, Copy)]
struct Node {
    s: u32,
    /// The tokens either side of it, the other operand of an operator beside
    /// it, and its two reuses where no other edge joins them.
    near: Near,
    /// How many of `near` but its reuses are content tokens.
    beside: u32,
    /// Its reuse before it, where it is in `near`.
    before: u32,
    /// Its reuse after it, where it is in `near`.
    after: u32,
    /// Whether it is an operator's right operand.
    right: bool,
    /// Whether it is an operator's left operand.
    left: bool,
    /// The innermost group a word heads that it is in: [`ROOT`] where there is
    /// none, and for a bracket, which no head encloses.
    within: u32,
    /// How many heads enclose it.
    heads: u32,
    /// The group it heads, [`ROOT`] where it heads none.
    heading: u32,
    degree: i32,
}

/// A group a word heads that a token is in: where its brackets are, its head's
/// degree, and whether its head is an operator's right operand.
#[derive(Clone, Copy)]
struct Head {
    open: u32,
    end: u32,
    degree: i32,
    right: bool,
}

impl<'a> Graph<'a> {
    /// The graph of `toks`, read in runs of `leaf` tokens, and what its
    /// brackets come to.
    fn of(toks: &'a [Token], bytes: &'a [u8], leaf: usize, partitions: usize) -> (Graph<'a>, Nesting) {
        let reading = crate::trace::phase("relation: the significant tokens");
        let run = |r: usize| &toks[r * leaf..toks.len().min((r + 1) * leaf)];
        let counts = filled_taking(toks.len().div_ceil(leaf), 1, leaf, |first, slots| {
            for r in first..first + slots.len() {
                slots.push(run(r).iter().filter(|t| t.is_significant()).count());
            }
        });
        let token = filled_by_lengths(&counts, leaf.saturating_mul(TOKEN_NS), |r, slots| {
            for (k, t) in run(r).iter().enumerate() {
                if t.is_significant() {
                    slots.push(number(r * leaf + k));
                }
            }
        });
        let (what, of_runs) = filled_in_runs_taking(token.len(), leaf, TOKEN_NS, |first, slots| {
            let mut brackets = Vec::new();
            for (k, &token) in token[first..first + slots.len()].iter().enumerate() {
                let what = What::of(&toks[token as usize], bytes);
                if what.is_bracket() {
                    brackets.push(Bracket { at: number(first + k), token, after: ROOT });
                }
                slots.push(what);
            }
            brackets
        });
        drop(reading);

        let nesting = crate::trace::phase("relation: the bracket groups");
        let mut brackets = of_runs.concat();
        drop(of_runs);
        let (groups, read) = nest(&mut brackets, &what, toks.len());
        let (group, _ran) = filled_in_runs_taking(what.len(), leaf, 1, |first, slots| {
            let mut next = brackets.partition_point(|bracket| (bracket.at as usize) < first);
            let mut inside = match next.checked_sub(1) {
                Some(last) => brackets[last].after,
                None => ROOT,
            };
            for s in first..first + slots.len() {
                if brackets.get(next).is_some_and(|bracket| bracket.at as usize == s) {
                    inside = brackets[next].after;
                    next += 1;
                }
                slots.push(inside);
            }
        });
        drop((brackets, nesting));

        let _reusing = crate::trace::phase("relation: the reuses");
        let text = |s: usize| &bytes[toks[token[s] as usize].span()];
        let reuses = if what.len() <= leaf { reuses_in_one_walk(&what, text) } else { reuses_in_partitions(&what, text, leaf, partitions) };
        (Graph { toks, token, what, group, groups, reuses }, read)
    }

    /// The group the token numbered `s` heads: a word's next token opens it.
    /// [`ROOT`] where it heads none.
    fn heading(&self, s: usize) -> u32 {
        let next = s + 1;
        if self.what[s].is_word() && next < self.what.len() && self.what[next].opens_group() { self.group[next] } else { ROOT }
    }

    /// Whether the token numbered `head` heads a group the content token
    /// numbered `s` is in.
    fn encloses(&self, head: u32, s: u32) -> bool {
        self.contents(self.heading(head as usize), s)
    }

    /// Whether the token numbered `s` is a content token of `group`.
    fn contents(&self, group: u32, s: u32) -> bool {
        self.groups[group as usize].contains(s) && self.what[s as usize].is_content()
    }

    /// How deep the token numbered `s` is, as a frame of the field reads it.
    fn depth(&self, s: usize) -> i32 {
        i32::from(self.groups[self.group[s] as usize].depth as u16)
    }

    /// The token numbered `s` and its neighbors.
    fn node(&self, s: usize) -> Node {
        let end = self.what.len();
        let here = number(s);
        let right = s >= 2 && self.what[s - 1].is_operator();
        let left = s + 2 < end && self.what[s + 1].is_operator();
        let mut near = Near { tokens: [NONE; 6], count: 0 };
        if s > 0 {
            near.push(here - 1);
        }
        if s + 1 < end {
            near.push(here + 1);
        }
        if right {
            near.push(here - 2);
        }
        if left {
            near.push(here + 2);
        }
        let beside = near.as_slice().iter().filter(|&&x| self.what[x as usize].is_content()).count() as u32;
        let reuse = self.reuses[s];
        let (mut before, mut after) = (NONE, NONE);
        if reuse.before != NONE && !near.has(reuse.before) && !self.encloses(reuse.before, here) {
            before = reuse.before;
            near.push(before);
        }
        if reuse.after != NONE && !near.has(reuse.after) && !self.encloses(here, reuse.after) {
            after = reuse.after;
            near.push(after);
        }
        let (within, heads) = if self.what[s].is_content() {
            let group = &self.groups[self.group[s] as usize];
            (group.within, group.heads)
        } else {
            (ROOT, 0)
        };
        let heading = self.heading(s);
        let degree = (near.count + (heads + self.groups[heading as usize].inside) as usize) as i32;
        Node { s: here, near, beside, before, after, right, left, within, heads, heading, degree }
    }

    /// Whether the token numbered `x` is a neighbor of `node`.
    fn is_neighbor(&self, x: u32, node: &Node) -> bool {
        node.near.has(x) || (node.heads > 0 && self.encloses(x, node.s)) || self.contents(node.heading, x)
    }

    /// How many tokens are neighbors of both `u` and `v`, `u` before `v`. `chain`
    /// is the groups a word heads around `v`, outermost first.
    fn common(&self, u: &Node, v: &Node, chain: &[Head]) -> u32 {
        // Heads of both. The groups around `v` are each in the one before, so
        // the ones around `u` too are the first of them.
        let mut common = if u.heads > 0 && v.heads > 0 { chain.partition_point(|head| head.open < u.s && u.s < head.end) as u32 } else { 0 };
        // Those near `u`, and then those near `v` that are none near `u`. No
        // head of `u` is inside a group `v` heads, which opens after them all.
        common += u.near.as_slice().iter().filter(|&&x| self.is_neighbor(x, v)).count() as u32;
        common += v.near.as_slice().iter().filter(|&&x| (u.heads > 0 && self.encloses(x, u.s)) || self.contents(u.heading, x)).count() as u32;
        let group = &self.groups[u.heading as usize];
        if group.contains(v.s) {
            // `v` is in the group `u` heads: the heads of the groups inside it
            // that `v` is in, and the content of the group `v` heads.
            common += v.heads.saturating_sub(group.heads) + self.groups[v.heading as usize].inside;
        }
        common
    }

    /// [`Graph::common`] of the head of the group `head` and `v`, a content token
    /// of that group.
    fn common_inside(&self, head: &Head, v: &Node) -> u32 {
        let h = head.open - 1;
        let reused = v.before != NONE;
        // The other heads of `v`: those around the group are around its head
        // too, and those inside it are content of it.
        let others = v.heads - 1;
        // Near `v` and content of the group. The tokens beside a content token
        // are in its group or are brackets.
        let beside = v.beside + u32::from(reused && v.before > head.open) + u32::from(v.after != NONE && v.after < head.end);
        // Near both: the bracket that opens the group, and the tokens before
        // the head, which `v` reaches only by its reuse.
        let bracket = u32::from(head.open + 1 == v.s || (v.right && head.open + 2 == v.s));
        let ahead = u32::from(reused && (v.before + 1 == h || (head.right && v.before + 2 == h)));
        others + beside + bracket + ahead + self.groups[v.heading as usize].inside
    }

    /// Set `chain` to the groups a word heads that a token within `within` is
    /// in, outermost first, keeping the ones it starts with that are the same.
    /// `missing` is room for the ones it lacks.
    fn follow(&self, chain: &mut Vec<Head>, missing: &mut Vec<u32>, within: u32) {
        let mut group = within;
        while group != ROOT {
            let of = &self.groups[group as usize];
            if chain.get(of.heads as usize - 1).is_some_and(|head| head.open == of.open) {
                break;
            }
            missing.push(group);
            group = self.groups[of.outer as usize].within;
        }
        chain.truncate(self.groups[group as usize].heads as usize);
        while let Some(group) = missing.pop() {
            let of = &self.groups[group as usize];
            let head = self.node(of.open as usize - 1);
            chain.push(Head { open: of.open, end: of.end, degree: head.degree, right: head.right });
        }
    }

    /// What the tokens numbered from `first` to `last` add to the report. An
    /// edge is added by its later token.
    fn tally(&self, first: usize, last: usize) -> Tally {
        let curvature = |degrees: i32, common: u32| 4 - degrees + 3 * common as i32;
        let mut tally = Tally::none();
        let mut previous = first.checked_sub(1).map(|s| self.node(s));
        let mut operand = first.checked_sub(2).map(|s| self.node(s));
        let (mut chain, mut missing): (Vec<Head>, Vec<u32>) = (Vec::new(), Vec::new());
        for s in first..last {
            let node = self.node(s);
            if node.heads > 0 {
                self.follow(&mut chain, &mut missing, node.within);
                for head in &chain {
                    tally.edge(curvature(head.degree + node.degree, self.common_inside(head, &node)));
                }
            }
            if let Some(previous) = &previous {
                tally.edge(curvature(previous.degree + node.degree, self.common(previous, &node, &chain)));
            }
            if let Some(operand) = operand.as_ref().filter(|_| node.right) {
                tally.operators += 1;
                tally.edge(curvature(operand.degree + node.degree, self.common(operand, &node, &chain)));
            }
            let reuse = self.reuses[s];
            if reuse.before != NONE {
                let before = reuse.before as usize;
                tally.chord(self.depth(s) - self.depth(before), self.token[s] - self.token[before]);
            }
            if node.before != NONE {
                let before = self.node(node.before as usize);
                tally.edge(curvature(before.degree + node.degree, self.common(&before, &node, &chain)));
            }
            let starts = self.groups[node.heading as usize].inside + u32::from(node.left) + u32::from(reuse.after != NONE);
            let ends = node.heads + u32::from(node.right) + u32::from(reuse.before != NONE);
            let cut = self.token[s] as usize + 1 < self.toks.len();
            tally.cross(i64::from(starts) - i64::from(ends), cut.then(|| number(s)));
            operand = previous;
            previous = Some(node);
        }
        tally
    }
}

/// What a run of tokens adds to the report: the edges that end in it, and how
/// the crossing count moves over it.
#[derive(Clone, Copy)]
struct Tally {
    /// The graph's edges, each once.
    edges: usize,
    /// Their least curvature, their sum and how many are negative.
    least: i32,
    sum: i64,
    bridges: usize,
    operators: usize,
    chords: usize,
    scope_crossing: usize,
    holonomy: u32,
    net_holonomy: i32,
    shortcut: u32,
    /// How many more structural edges start in the run than end in it.
    rise: i64,
    /// The fewest edges crossing the boundary after a token of the run, above
    /// those crossing its start, and the first such token.
    low: Option<(i64, u32)>,
    /// The most edges crossing one, above those crossing its start.
    high: i64,
}

impl Tally {
    /// What no token adds.
    fn none() -> Tally {
        Tally {
            edges: 0,
            least: i32::MAX,
            sum: 0,
            bridges: 0,
            operators: 0,
            chords: 0,
            scope_crossing: 0,
            holonomy: 0,
            net_holonomy: 0,
            shortcut: 0,
            rise: 0,
            low: None,
            high: i64::MIN,
        }
    }

    /// One more edge of the graph, of curvature `ricci`.
    fn edge(&mut self, ricci: i32) {
        self.edges += 1;
        self.least = self.least.min(ricci);
        self.sum += i64::from(ricci);
        self.bridges += usize::from(ricci < 0);
    }

    /// One more reuse, over `span` tokens, its later token deeper by
    /// `residual`.
    fn chord(&mut self, residual: i32, span: u32) {
        self.chords += 1;
        self.scope_crossing += usize::from(residual != 0);
        self.holonomy = self.holonomy.wrapping_add(residual.unsigned_abs());
        self.net_holonomy = self.net_holonomy.wrapping_add(residual);
        self.shortcut = self.shortcut.max(span);
    }

    /// The next token, at which `rise` more structural edges start than end.
    /// `after` is the token where a token follows it.
    fn cross(&mut self, rise: i64, after: Option<u32>) {
        self.rise += rise;
        self.high = self.high.max(self.rise);
        if let Some(s) = after
            && self.low.is_none_or(|(low, _)| self.rise < low)
        {
            self.low = Some((self.rise, s));
        }
    }

    /// This run and then `next`.
    fn then(self, next: &Tally) -> Tally {
        let of_next = next.low.map(|(low, s)| (self.rise + low, s));
        Tally {
            edges: self.edges + next.edges,
            least: self.least.min(next.least),
            sum: self.sum + next.sum,
            bridges: self.bridges + next.bridges,
            operators: self.operators + next.operators,
            chords: self.chords + next.chords,
            scope_crossing: self.scope_crossing + next.scope_crossing,
            holonomy: self.holonomy.wrapping_add(next.holonomy),
            net_holonomy: self.net_holonomy.wrapping_add(next.net_holonomy),
            shortcut: self.shortcut.max(next.shortcut),
            rise: self.rise + next.rise,
            low: match (self.low, of_next) {
                (Some(low), Some(later)) => Some(if later.0 < low.0 { later } else { low }),
                (Some(low), None) => Some(low),
                (None, later) => later,
            },
            high: self.high.max(self.rise.saturating_add(next.high)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;
    use crate::relation::RelationKind;

    /// The report's numbers read from the field and the graph readings over it.
    fn from_the_field(toks: &[Token], bytes: &[u8]) -> RelationReport {
        let field = crate::relation::analyze(toks, bytes);
        let boundary = crate::holography::of_field(toks, &field);
        let curvature = crate::curvature::of_field(&field);
        let entanglement = crate::entanglement::of_field(&field);
        let count = |kind: RelationKind| field.edges_of(kind).count();
        RelationReport {
            tokens: field.n_tokens,
            max_depth: field.max_depth(),
            nesting_load: field.nesting_load,
            encloses: count(RelationKind::Encloses),
            operators: count(RelationKind::Operator),
            adjacencies: count(RelationKind::Adjacent),
            reuse_chords: field.chords.len(),
            scope_crossing_chords: field.twisted_chords(),
            holonomy: field.holonomy(),
            net_holonomy: field.net_holonomy(),
            boundary_events: boundary.boundary.len(),
            bulk_nodes: boundary.bulk_nodes,
            boundary_closed: boundary.boundary_closed,
            rebuilt_edges: boundary.reconstruct_bulk(toks).len(),
            min_ricci: curvature.min_ricci(),
            mean_ricci: curvature.mean_ricci(),
            bridges: curvature.bridges(),
            topology: crate::topology::of_field(&field),
            max_shortcut: crate::geodesic::max_shortcut(&field),
            peak_entanglement: entanglement.max_entanglement(),
            minimal_cut: entanglement.min_cut().map(|(token, crossings)| MinimalCut { token, start: field.spans[token].0, crossings }),
        }
    }

    #[track_caller]
    fn assert_reports_are_the_same(got: &RelationReport, want: &RelationReport, what: &str) {
        assert!(got.mean_ricci.total_cmp(&want.mean_ricci).is_eq(), "{what}: the mean {} against {}", got.mean_ricci, want.mean_ricci);
        assert_eq!(RelationReport { mean_ricci: 0.0, ..*got }, RelationReport { mean_ricci: 0.0, ..*want }, "{what}");
    }

    #[track_caller]
    fn assert_fields_are_the_same(got: &crate::relation::RelationField, want: &crate::relation::RelationField, what: &str) {
        assert_eq!((got.n_tokens, got.nesting_load), (want.n_tokens, want.nesting_load), "{what}");
        assert_eq!(got.spans, want.spans, "{what}");
        assert_eq!(got.edges, want.edges, "{what}");
        assert_eq!(got.chords, want.chords, "{what}");
        let frames = |field: &crate::relation::RelationField| field.frames.iter().map(|frame| (frame.depth, frame.enclosure.clone())).collect::<Vec<_>>();
        assert_eq!(frames(got), frames(want), "{what}");
    }

    /// The report and the field of `text` in one run and in runs of a few
    /// tokens, each the one the field read in one walk gives.
    #[track_caller]
    fn the_report_is_the_fields(text: &str) {
        let bytes = text.as_bytes();
        let toks = lex(bytes);
        let want = from_the_field(&toks, bytes);
        let field = crate::relation::analyze(&toks, bytes);
        assert_reports_are_the_same(&report(&toks, bytes), &want, &format!("{text:?}"));
        for (leaf, partitions) in [(1, 1), (2, 2), (3, 16), (7, 4), (64, 1)] {
            let what = format!("{text:?} in runs of {leaf}, {partitions} partitions");
            assert_reports_are_the_same(&in_runs(&toks, bytes, leaf, partitions), &want, &what);
            assert_fields_are_the_same(&field::in_runs(&toks, bytes, leaf, partitions), &field, &what);
        }
    }

    #[test]
    fn the_report_of_small_streams_is_the_fields() {
        for text in [
            "",
            " ",
            "a",
            " a",
            "a ",
            "a b",
            "a a",
            "a = a",
            "a : b : a",
            "= a =",
            "a(a)",
            "f(g(x))",
            "f(f(f(x)))",
            "a(b)a",
            "x = f(x)",
            "x = f(x) = x",
            "f(x, f(x, f(x)))",
            "f (a) f (a) g (f)",
            "f{a b[c d(e) f] g} f",
            "alpha [BETA;GAMMA, delta",
            "alpha BETA] gamma [a]",
            "f(a b] c) d",
            "f([a) b] c",
            "((((a))))",
            "f(((a)))g(a)",
            "f(=a) f(a=) f(a=b) f(a:b=a)",
            "a(b(c(a b c) a b c) a b c) a b c",
            "[ q ( q ) ]",
            "[ q ( b ) ] ( ( q ) )",
            "the cat sat on the mat and the cat sat on the mat",
            "let total = sum(price, tax);\nlet net = round(total);\nprint(net, total);\n",
            "server {\n  host: a.com\n  port: 80\n}\nclient {\n  host: a.com\n  port: 90\n}\n",
            "\"a\" \"a\" 12 12 a:12 a:\"a\"",
        ] {
            the_report_is_the_fields(text);
        }
    }

    /// `count` pieces drawn from `pieces`, one after another.
    fn drawn(seed: u64, count: usize, pieces: &[&str]) -> String {
        let mut state = seed;
        let mut text = String::new();
        for _ in 0..count {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            text.push_str(pieces[(state >> 33) as usize % pieces.len()]);
        }
        text
    }

    /// Pieces that make heads, nesting, operators and reuses, with brackets
    /// that pair and brackets that do not.
    const PIECES: [&[&str]; 4] = [
        &["a ", "b ", "f(", "g(", "a(", ")", ")", ")", " = ", " : ", "x ", "a", "\n"],
        &["a ", "f(", "f{", "f[", ")", "}", "]", "(", "[", "{", "a=", "=a ", "12 ", ", "],
        &["f(", "f(", "f (", "f ", ")", ") ", "= ", "f=f ", "f f "],
        &["a ", "b ", "c ", "d1 ", "e = ", "; ", "\"s\" ", "(", ") ", "a:a ", "a a ", ". "],
    ];

    #[test]
    fn the_report_of_drawn_streams_is_the_fields() {
        for seed in 0..120u64 {
            for (k, pieces) in PIECES.iter().enumerate() {
                let count = (seed as usize * 7 + k) % 90;
                the_report_is_the_fields(&drawn(seed * 4 + k as u64, count, pieces));
            }
        }
    }

    /// A long stream is read across the cores, to the report one run reads and
    /// the field gives.
    #[test]
    fn the_report_of_a_long_stream_is_the_fields() {
        for (k, pieces) in PIECES.iter().enumerate() {
            let mut text = String::new();
            for part in 0..110u64 {
                // Every group of a part is closed in it, so that the field's
                // enclosure edges stay few enough to make.
                text.push_str("part {\n");
                text.push_str(&drawn(part * 9 + k as u64, 300, pieces));
                text.push_str(&"])}".repeat(120));
                text.push('\n');
            }
            let bytes = text.as_bytes();
            let toks = lex(bytes);
            assert!(toks.len() >= ACROSS_FROM, "{} tokens are read across the cores", toks.len());
            let want = from_the_field(&toks, bytes);
            assert_reports_are_the_same(&report(&toks, bytes), &want, &format!("pieces {k}"));
            assert_reports_are_the_same(&in_runs(&toks, bytes, toks.len(), 1), &want, &format!("pieces {k} in one run"));
            assert_fields_are_the_same(&analyze_across_cores(&toks, bytes), &crate::relation::analyze(&toks, bytes), &format!("pieces {k}"));
        }
    }

    /// The edges of a short stream that nests deep are read in runs, each from the
    /// heads around its first token, to the report the field gives.
    #[test]
    fn the_report_of_a_short_deep_stream_is_the_fields() {
        let depth = 120;
        let mut text = "f(".repeat(depth);
        text.push_str(&drawn(7, 4000, &["a ", "b ", "x = ", "a:b ", "g(a b) ", "12 ", "\n"]));
        text.push_str(&")".repeat(depth));
        let bytes = text.as_bytes();
        let toks = lex(bytes);
        assert!(toks.len() < ACROSS_FROM, "{} tokens are read by the caller alone", toks.len());
        let significant = toks.iter().filter(|t| t.is_significant()).count();
        let want = from_the_field(&toks, bytes);
        let (leaf, _ns) = edge_runs(significant, want.encloses, toks.len());
        assert!(significant.div_ceil(leaf) >= 2, "{significant} tokens are one run of {leaf}");
        assert_reports_are_the_same(&report(&toks, bytes), &want, "the deep stream");
    }

    /// A run of the edges has fewer tokens the deeper they nest, down to the
    /// least a run has, and a stream whose edges are quick is one run.
    #[test]
    fn a_run_of_the_edges_has_as_much_work_as_the_next() {
        let leaf = LEAF;
        // No heads: a run is as many tokens as it may have.
        assert_eq!(edge_runs(ACROSS_FROM, 0, leaf), (leaf, leaf * EDGES_NS));
        // As much time again in the enclosures halves it.
        let encloses = ACROSS_FROM * EDGES_NS / ENCLOSURE_NS;
        assert_eq!(edge_runs(ACROSS_FROM, encloses, leaf), (leaf / 2, leaf * EDGES_NS));
        // The deepest nesting still has the least. Its count of enclosures,
        // 2^37, needs a 64-bit `usize`.
        #[cfg(target_pointer_width = "64")]
        {
            let (tokens, ns) = edge_runs(1 << 20, (1 << 20) * (1 << 17), leaf);
            assert_eq!(tokens, EDGES_LEAF);
            assert_eq!(ns, EDGES_LEAF * EDGES_NS + (EDGES_LEAF << 17) * ENCLOSURE_NS);
        }
        // A short stream is one run until its edges take as long as a long one's.
        let short = ACROSS_FROM / 8;
        let until = (ACROSS_FROM - short) * EDGES_NS / ENCLOSURE_NS;
        assert_eq!(edge_runs(short, until - 1, short).0, short);
        assert_eq!(edge_runs(short, until, short).0, short / 2);
        assert_eq!(edge_runs(0, 0, 1), (1, 0));
    }

    /// The count of a head's and an enclosed token's common neighbors is the
    /// count of any two tokens'.
    #[test]
    fn a_heads_common_neighbors_are_any_two_tokens() {
        let mut edges = 0;
        for seed in 0..60u64 {
            for pieces in PIECES {
                let text = drawn(seed, 80, pieces);
                let bytes = text.as_bytes();
                let toks = lex(bytes);
                let (graph, _nesting) = Graph::of(&toks, bytes, toks.len().max(1), 1);
                let (mut chain, mut missing) = (Vec::new(), Vec::new());
                for s in 0..graph.what.len() {
                    let node = graph.node(s);
                    if node.heads == 0 {
                        continue;
                    }
                    graph.follow(&mut chain, &mut missing, node.within);
                    assert_eq!(chain.len(), node.heads as usize, "{text:?}: the chain of token {s}");
                    for head in &chain {
                        edges += 1;
                        let h = graph.node(head.open as usize - 1);
                        assert_eq!(graph.common_inside(head, &node), graph.common(&h, &node, &chain), "{text:?}: {} and {s}", h.s);
                    }
                }
            }
        }
        assert!(edges > 1000, "{edges} enclosure edges were read");
    }

    /// A sum of curvatures past 32 bits is summed whole, by the report and by
    /// the reading over the field.
    #[test]
    fn a_mean_curvature_past_32_bits_is_the_mean() {
        let mut text = String::from("x {");
        for i in 0..60_000 {
            text.push_str(&format!(" w{i}"));
        }
        text.push_str(" }");
        let bytes = text.as_bytes();
        let toks = lex(bytes);
        let curvature = crate::curvature::analyze(&toks, bytes);
        let sum: i64 = curvature.edges.iter().map(|edge| i64::from(edge.ricci)).sum();
        assert!(sum < i64::from(i32::MIN), "{sum} is past 32 bits");
        let mean = sum as f32 / curvature.edges.len() as f32;
        assert!(curvature.mean_ricci().total_cmp(&mean).is_eq(), "the field's mean {} against {mean}", curvature.mean_ricci());
        let report = report(&toks, bytes);
        assert!(report.mean_ricci.total_cmp(&mean).is_eq(), "the report's mean {} against {mean}", report.mean_ricci);
    }
}
