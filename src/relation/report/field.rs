//! [`analyze`](crate::relation::analyze)'s field written across the cores, from
//! the graph the report reads.

use super::{ACROSS_FROM, Graph, LEAF, NONE, ROOT, TOKEN_NS};
use crate::echo::partitions_for;
use crate::filled::{Slots, filled_by_lengths, filled_in_runs_taking, filled_taking};
use crate::relation::{Chord, Edge, RelationField, RelationFrame, RelationKind};
use crate::token::Token;

/// About how many nanoseconds a token's frame takes, and each head it keeps.
const FRAME_NS: usize = 30;
const HEAD_NS: usize = 1;

/// About how many nanoseconds an edge takes to write.
const EDGE_NS: usize = 2;

/// [`analyze`](crate::relation::analyze) across the cores: the same field. A
/// short stream is read in one walk.
#[must_use]
pub fn analyze_across_cores(toks: &[Token], bytes: &[u8]) -> RelationField {
    if toks.len() < ACROSS_FROM {
        crate::relation::analyze(toks, bytes)
    } else {
        in_runs(toks, bytes, LEAF, partitions_for(toks.len()))
    }
}

/// How many edges of each kind and how many reuses a run of tokens has.
#[derive(Clone, Copy)]
struct Counts {
    encloses: usize,
    operators: usize,
    adjacent: usize,
    chords: usize,
}

/// [`analyze_across_cores`] in runs of `leaf` tokens, the reuses found in
/// `partitions` partitions, a power of two.
pub(super) fn in_runs(toks: &[Token], bytes: &[u8], leaf: usize, partitions: usize) -> RelationField {
    let (graph, nesting) = Graph::of(toks, bytes, leaf, partitions);
    let _writing = crate::trace::phase("relation: the field");
    let spans = filled_taking(toks.len(), leaf, TOKEN_NS, |first, slots| {
        for t in &toks[first..first + slots.len()] {
            slots.push((t.start(), t.end()));
        }
    });
    // A token keeps a head for about every enclosure edge it has.
    let frame_ns = FRAME_NS + nesting.encloses.saturating_mul(HEAD_NS) / toks.len().max(1);
    let (frames, _ran) = filled_in_runs_taking(toks.len(), leaf, frame_ns, |first, slots| graph.write_frames(first, slots));

    // Each run writes its edges of a kind after the runs before it, the kinds
    // one after another.
    let significant = graph.what.len();
    let runs = significant.div_ceil(leaf);
    let run = |r: usize| r * leaf..significant.min((r + 1) * leaf);
    let each = leaf.saturating_mul(TOKEN_NS);
    let counts = filled_taking(runs, 1, each, |first, slots| {
        for r in first..first + slots.len() {
            slots.push(graph.counted(run(r)));
        }
    });
    let of_kinds: [fn(&Counts) -> usize; 3] = [|count| count.encloses, |count| count.operators, |count| count.adjacent];
    let lengths: Vec<usize> = of_kinds.iter().flat_map(|of_kind| counts.iter().map(of_kind)).collect();
    let written = lengths.iter().sum::<usize>().saturating_mul(EDGE_NS);
    let edges = filled_by_lengths(&lengths, each + written / lengths.len().max(1), |k, slots| match k / runs {
        0 => graph.write_enclosures(run(k % runs), slots),
        1 => graph.write_operators(run(k % runs), slots),
        _ => graph.write_adjacent(run(k % runs), slots),
    });
    let lengths: Vec<usize> = counts.iter().map(|count| count.chords).collect();
    let chords = filled_by_lengths(&lengths, each, |r, slots| graph.write_chords(run(r), slots));
    RelationField { n_tokens: toks.len(), spans, frames, edges, chords, nesting_load: nesting.nesting_load }
}

impl Graph<'_> {
    /// The index in the stream of the token numbered `s`.
    fn index(&self, s: usize) -> usize {
        self.token[s] as usize
    }

    /// The heads of the groups a word heads that a token within `within` is in,
    /// outermost first, into `heads`.
    fn heads_into(&self, within: u32, heads: &mut Vec<usize>) {
        heads.clear();
        let mut group = within;
        while group != ROOT {
            let of = &self.groups[group as usize];
            heads.push(self.index(of.open as usize - 1));
            group = self.groups[of.outer as usize].within;
        }
        heads.reverse();
    }

    /// The frames of the tokens from the index `first` on, one for each slot.
    fn write_frames(&self, first: usize, slots: &mut Slots<'_, RelationFrame>) {
        let mut s = self.token.partition_point(|&index| (index as usize) < first);
        // The group a whitespace token is in: the one after the last bracket.
        let mut inside = match s.checked_sub(1) {
            Some(last) => self.group[last],
            None => ROOT,
        };
        let (mut within, mut heads) = (ROOT, Vec::new());
        for index in first..first + slots.len() {
            let mut group = inside;
            if self.token.get(s).is_some_and(|&next| next as usize == index) {
                inside = self.group[s];
                // A bracket that opens a group is in the group around it.
                group = if self.what[s].opens_group() { self.groups[inside as usize].outer } else { inside };
                s += 1;
            }
            let of = &self.groups[group as usize];
            if of.within != within {
                within = of.within;
                self.heads_into(within, &mut heads);
            }
            slots.push(RelationFrame { depth: of.depth as u16, enclosure: heads.clone() });
        }
    }

    /// The counts of the tokens of `run`.
    fn counted(&self, run: std::ops::Range<usize>) -> Counts {
        let mut counts = Counts { encloses: 0, operators: 0, adjacent: 0, chords: 0 };
        for s in run {
            if self.what[s].is_content() {
                counts.encloses += self.groups[self.group[s] as usize].heads as usize;
            }
            counts.operators += usize::from(self.binds(s));
            counts.adjacent += usize::from(s > 0);
            counts.chords += usize::from(self.reuses[s].before != NONE);
        }
        counts
    }

    /// Whether the token numbered `s` is an operator with an operand on each
    /// side.
    fn binds(&self, s: usize) -> bool {
        self.what[s].is_operator() && s > 0 && s + 1 < self.what.len()
    }

    /// The enclosure edges to the tokens of `run`.
    fn write_enclosures(&self, run: std::ops::Range<usize>, slots: &mut Slots<'_, Edge>) {
        let (mut within, mut heads) = (ROOT, Vec::new());
        for s in run {
            if !self.what[s].is_content() {
                continue;
            }
            let of = &self.groups[self.group[s] as usize];
            if of.within != within {
                within = of.within;
                self.heads_into(within, &mut heads);
            }
            for &head in &heads {
                slots.push(Edge { from: head, to: self.index(s), kind: RelationKind::Encloses });
            }
        }
    }

    /// The operator edges over the operators of `run`.
    fn write_operators(&self, run: std::ops::Range<usize>, slots: &mut Slots<'_, Edge>) {
        for s in run {
            if self.binds(s) {
                slots.push(Edge { from: self.index(s - 1), to: self.index(s + 1), kind: RelationKind::Operator });
            }
        }
    }

    /// The adjacent edges to the tokens of `run`.
    fn write_adjacent(&self, run: std::ops::Range<usize>, slots: &mut Slots<'_, Edge>) {
        for s in run {
            if s > 0 {
                slots.push(Edge { from: self.index(s - 1), to: self.index(s), kind: RelationKind::Adjacent });
            }
        }
    }

    /// The reuses whose later token is in `run`.
    fn write_chords(&self, run: std::ops::Range<usize>, slots: &mut Slots<'_, Chord>) {
        for s in run {
            let before = self.reuses[s].before;
            if before != NONE {
                let before = before as usize;
                slots.push(Chord { from: self.index(before), to: self.index(s), residual: self.depth(s) - self.depth(before) });
            }
        }
    }
}
