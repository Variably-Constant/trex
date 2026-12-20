//! Self-reference: decimal numbers whose value is the length, the offset or
//! the count of another part of the same input, which is how records written
//! with their lengths before them are read where no reader knows their format.
//!
//! Each run of decimal digits that is no part of a fraction or an exponent
//! reads as a whole number N and makes three claims:
//!
//! - its length claim names the byte N past the run's end and the delimiters
//!   right after it, so `5:hello`, `$5\r\nhello` and `Content-Length: 13` with
//!   its blank line before a body each name the byte after the text they
//!   measure. It matches where a token starts or ends there, or the input
//!   ends there;
//! - its offset claim names byte N of the input, as `startxref` and an xref
//!   table do. It matches where a token starts there;
//! - its count claim matches where the chain that starts right after the run
//!   holds exactly N records.
//!
//! A length claim links where the next run of digits starts at the byte it
//! names, after at most [`SEPARATORS_AT_MOST`] separator bytes, so records
//! written with their lengths make a chain, read from the bytes whether or not
//! the lexer cut a token there: `4:spam4:eggs` is two records though `spam4` is
//! one word.
//!
//! [`analyze`] reads every claim against the whole input once, a long input's
//! across the cores.
//! [`SelfRefProfile`] is the monoid over spans: how many claims were made,
//! matched and linked, exact counts that add, and the longest chain starting
//! in the span, a maximum. Chance alone matches a length claim about as often
//! as a token starts or ends at a byte, [`SelfRefField::boundary_share`], and
//! an offset claim as often as one starts there, [`SelfRefField::start_share`].

use crate::filled::{filled_in_runs_taking, filled_taking};
use crate::profile::{AxisCtx, AxisProfile};
use crate::token::Token;

/// The delimiter bytes between a length and the text it measures, at most
/// [`DELIMITERS_AT_MOST`] of them.
const DELIMITERS: &[u8] = b": \t\r\n";

/// The most delimiter bytes between a length and the text it measures: a
/// header's line end and the blank line after it.
const DELIMITERS_AT_MOST: usize = 4;

/// The bytes between one record's end and the next record's length: a comma,
/// a type mark such as RESP's `$` and `*`, a line end, a space.
const SEPARATORS: &[u8] = b",$*:; \t\r\n";

/// The most separator bytes between one record's end and the next record's
/// length.
pub const SEPARATORS_AT_MOST: usize = 4;

/// One run of digits read as a whole number, and its claims read against the
/// whole input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Claim {
    /// The byte the run starts at.
    pub start: usize,
    /// The number the run writes.
    pub value: u64,
    /// Whether a token starts or ends at the byte the length names, or the
    /// input ends there.
    pub length: bool,
    /// Whether the value names a byte inside the input.
    pub offset_made: bool,
    /// Whether a token starts at the byte the value names.
    pub offset: bool,
    /// The claim, by its place among the claims, of the record whose digits
    /// start where the length ends.
    pub next: Option<usize>,
    /// The records in the chain starting at this run, this one counted.
    pub chain: u64,
    /// Whether the chain right after the run holds exactly `value` records.
    pub count: bool,
}

/// Every run of digits's claims over one input, in the order of the runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelfRefField {
    /// The claims, by the byte their run starts at.
    pub claims: Vec<Claim>,
    /// How many of the input's bytes a token starts at.
    pub starts: u64,
    /// How many of the input's bytes a token starts or ends at.
    pub boundaries: u64,
    /// The input's length in bytes.
    pub len: u64,
}

impl SelfRefField {
    /// The share of the input's bytes a token starts at, which is how often
    /// an offset claim naming a byte at random matches: 0 for an empty input.
    #[must_use]
    pub fn start_share(&self) -> f64 {
        if self.len == 0 { 0.0 } else { self.starts as f64 / self.len as f64 }
    }

    /// The share of the input's bytes a token starts or ends at, which is how
    /// often a length claim naming a byte at random matches: 0 for an empty
    /// input.
    #[must_use]
    pub fn boundary_share(&self) -> f64 {
        if self.len == 0 { 0.0 } else { self.boundaries as f64 / self.len as f64 }
    }

    /// The claims of the runs that start inside `start..end`.
    #[must_use]
    pub fn claims_in(&self, start: usize, end: usize) -> &[Claim] {
        let lo = self.claims.partition_point(|c| c.start < start);
        let hi = self.claims.partition_point(|c| c.start < end);
        &self.claims[lo..hi]
    }

    /// The reading of the whole input: every claim's, joined.
    #[must_use]
    pub fn profile(&self) -> SelfRefProfile {
        self.claims.iter().fold(SelfRefProfile::default(), |joined, claim| joined.combine(&SelfRefProfile::of_claim(claim)))
    }

    /// Each chain of two records or more, from its first record, which no
    /// other record links to: the byte it starts at and its records, in the
    /// order of the input.
    #[must_use]
    pub fn chains(&self) -> Vec<(usize, u64)> {
        let mut linked = vec![false; self.claims.len()];
        for claim in &self.claims {
            if let Some(next) = claim.next {
                linked[next] = true;
            }
        }
        self.claims.iter().zip(&linked).filter(|&(claim, &linked)| claim.chain >= 2 && !linked).map(|(claim, _)| (claim.start, claim.chain)).collect()
    }
}

/// A run of decimal digits that writes a whole number: `start..end`, its value,
/// the delimiter bytes after it, and the byte its length names, where that is
/// inside the input or its end.
#[derive(Clone, Copy)]
struct Run {
    start: usize,
    end: usize,
    value: u64,
    delimiters: usize,
    target: Option<usize>,
}

/// The runs of decimal digits in `bytes` that write whole numbers: none that
/// is part of a fraction or an exponent, and none of more than nineteen digits,
/// which no input's length reaches.
fn runs(bytes: &[u8]) -> Vec<Run> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        out.extend(run_of(bytes, start, i));
    }
    out
}

/// The runs of [`runs`] that start in `lo..hi` of `bytes`.
fn runs_from(bytes: &[u8], lo: usize, hi: usize) -> Vec<Run> {
    let mut out = Vec::new();
    let mut i = lo;
    // Digits that go on from before the bytes are of a run that starts there.
    if lo > 0 && bytes[lo - 1].is_ascii_digit() {
        i += crate::byte_simd::digit_run(&bytes[lo..hi]);
    }
    while let Some(k) = crate::byte_simd::digit_find(&bytes[i.min(hi)..hi]) {
        let start = i + k;
        i = start + crate::byte_simd::digit_run(&bytes[start..]);
        out.extend(run_of(bytes, start, i));
    }
    out
}

/// The run of digits at `start..end` of `bytes`, where it writes a whole number.
fn run_of(bytes: &[u8], start: usize, end: usize) -> Option<Run> {
    let fraction_before = start > 0 && bytes[start - 1] == b'.';
    let fraction_after = bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit);
    let exponent_before = match &bytes[..start] {
        [.., d, b'e' | b'E'] | [.., d, b'e' | b'E', b'-' | b'+'] => d.is_ascii_digit() || *d == b'.',
        _ => false,
    };
    let exponent_after = matches!(bytes.get(end), Some(b'e' | b'E'))
        && bytes.get(end + 1).is_some_and(|b| b.is_ascii_digit() || *b == b'-' || *b == b'+');
    if fraction_before || fraction_after || exponent_before || exponent_after || end - start > 19 {
        return None;
    }
    let value = bytes[start..end].iter().fold(0u64, |v, &d| v * 10 + u64::from(d - b'0'));
    let delimiters = bytes[end..].iter().take(DELIMITERS_AT_MOST).take_while(|b| DELIMITERS.contains(b)).count();
    let target = ((end + delimiters) as u64).checked_add(value).filter(|&t| t <= bytes.len() as u64).map(|t| t as usize);
    Some(Run { start, end, value, delimiters, target })
}

/// How many separator bytes are at `at`, [`SEPARATORS_AT_MOST`] at the most;
/// `None` past the input's end.
fn gap_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(bytes.get(at..)?.iter().take(SEPARATORS_AT_MOST).take_while(|b| SEPARATORS.contains(b)).count())
}

/// The index in `runs` of the run that starts within [`SEPARATORS_AT_MOST`]
/// separator bytes of `at`, where one does.
fn run_after(bytes: &[u8], runs: &[Run], at: usize) -> Option<usize> {
    let gap = gap_at(bytes, at)?;
    let next = runs.partition_point(|r| r.start < at);
    runs.get(next).filter(|r| r.start <= at + gap).map(|_| next)
}

/// The bytes from which [`analyze`] reads across the cores.
const ACROSS_FROM: usize = 1 << 18;

/// How much a leaf of each part of a field read across the cores takes.
#[derive(Clone, Copy, Debug)]
struct Leaves {
    /// Bytes a leaf searches for the runs of digits that start in them.
    bytes: usize,
    /// Tokens a leaf counts.
    tokens: usize,
    /// Blocks of [`BLOCK`] bytes a leaf marks the tokens' starts and ends in, or
    /// finds the first run of.
    blocks: usize,
    /// Runs of digits a leaf reads the links or the claims of.
    runs: usize,
    /// How many times a part's time the scheduler is told: one, and more where
    /// every leaf is to be cut whatever the input's length.
    told: usize,
}

/// The leaves [`analyze`] reads with.
const LEAVES: Leaves = Leaves { bytes: 1 << 16, tokens: 1 << 13, blocks: 1 << 11, runs: 1 << 12, told: 1 };

/// About how many nanoseconds each part takes an item, which only says how the
/// work is shared: a byte searched for runs of digits, a token counted, a block
/// marked, a run copied, a block's first run found, a run's link read, its chain
/// begun and its claims read.
const SEARCH_NS: usize = 1;
const COUNT_NS: usize = 3;
const MARK_NS: usize = 80;
const COPY_NS: usize = 3;
const FIRST_NS: usize = 4;
const LINK_NS: usize = 30;
const CHAIN_NS: usize = 1;
const CLAIM_NS: usize = 60;

/// The bytes of one block of the marks and of the first runs, a bit of a word
/// each.
const BLOCK: usize = 64;

/// The bytes a claim can match at: a bit for each byte of a block where a token
/// starts, and a bit where one starts or ends.
struct Marks(Vec<[u64; 2]>);

impl Marks {
    /// The marks of `tokens`, a lex of an input of `len` bytes, in `leaves` of
    /// blocks across the cores. A token starts at a byte where the first token
    /// there is significant, and one ends at a byte where the last token that
    /// starts before it is significant and ends there.
    fn of(tokens: &[Token], len: usize, leaves: Leaves) -> Marks {
        Marks(filled_taking(len / BLOCK + 1, leaves.blocks, leaves.told * MARK_NS, |first, slots| {
            let count = slots.len();
            let (lo, hi) = (first * BLOCK, (first + count) * BLOCK);
            let mut marks = vec![[0u64; 2]; count];
            let mut mark = |at: usize, starts: bool| {
                let bit = 1u64 << (at % BLOCK);
                let block = &mut marks[(at - lo) / BLOCK];
                block[0] |= if starts { bit } else { 0 };
                block[1] |= bit;
            };
            let from = tokens.partition_point(|t| t.start() < lo);
            let to = tokens.partition_point(|t| t.start() < hi);
            for k in from..to {
                let at = tokens[k].start();
                if tokens[k].is_significant() && (k == 0 || tokens[k - 1].start() != at) {
                    mark(at, true);
                }
            }
            // A token that ends in the blocks with none starting before its end is
            // the last to start before them or starts in them.
            for k in from.saturating_sub(1)..to {
                let (t, end) = (&tokens[k], tokens[k].end());
                let last = tokens.get(k + 1).is_none_or(|next| next.start() >= end);
                if t.is_significant() && t.start() < end && last && lo <= end && end < hi {
                    mark(end, false);
                }
            }
            for block in marks {
                slots.push(block);
            }
        }))
    }

    /// Whether a token starts at `at`.
    fn starts(&self, at: usize) -> bool {
        self.0[at / BLOCK][0] >> (at % BLOCK) & 1 == 1
    }

    /// Whether a token starts or ends at `at`.
    fn bounds(&self, at: usize) -> bool {
        self.0[at / BLOCK][1] >> (at % BLOCK) & 1 == 1
    }
}

/// The runs of digits of an input, with the first of them that starts in each
/// block or after it.
struct Runs {
    runs: Vec<Run>,
    first: Vec<u32>,
}

impl Runs {
    /// The runs of `bytes`, found in leaves across the cores.
    fn of(bytes: &[u8], leaves: Leaves) -> Runs {
        let n = bytes.len();
        let parts: Vec<Vec<Run>> =
            collected(n.div_ceil(leaves.bytes), leaves.told * leaves.bytes * SEARCH_NS, |r| runs_from(bytes, r * leaves.bytes, ((r + 1) * leaves.bytes).min(n)));
        // Where each part's runs start among them all.
        let mut starts = Vec::with_capacity(parts.len());
        let mut count = 0usize;
        for part in &parts {
            starts.push(count);
            count += part.len();
        }
        assert!(u32::try_from(count).is_ok_and(|count| count < NONE), "an input's runs of digits are counted in 32 bits");
        let runs = if count == 0 {
            Vec::new()
        } else {
            filled_taking(count, leaves.runs, leaves.told * COPY_NS, |first, slots| {
                let mut p = starts.partition_point(|&start| start <= first) - 1;
                let mut k = first - starts[p];
                for _ in 0..slots.len() {
                    while k == parts[p].len() {
                        (p, k) = (p + 1, 0);
                    }
                    slots.push(parts[p][k]);
                    k += 1;
                }
            })
        };
        let first = filled_taking(n / BLOCK + 1, leaves.blocks, leaves.told * FIRST_NS, |from, slots| {
            let mut k = runs.partition_point(|run| run.start < from * BLOCK);
            for block in from..from + slots.len() {
                while runs.get(k).is_some_and(|run| run.start < block * BLOCK) {
                    k += 1;
                }
                slots.push(k as u32);
            }
        });
        Runs { runs, first }
    }

    /// [`run_after`] of the runs, read from the block `at` is in: a block holds at
    /// most half as many runs as it has bytes.
    fn after(&self, bytes: &[u8], at: usize) -> Option<usize> {
        let gap = gap_at(bytes, at)?;
        let mut k = self.first[at / BLOCK] as usize;
        while self.runs.get(k).is_some_and(|run| run.start < at) {
            k += 1;
        }
        self.runs.get(k).filter(|run| run.start <= at + gap).map(|_| k)
    }
}

/// `read` of each of `0..n`, across the cores, in order, each taking about `ns`
/// nanoseconds.
fn collected<R: Send>(n: usize, ns: usize, read: impl Fn(usize) -> R + Sync) -> Vec<R> {
    flynnel::sched::par_iter::collect_indexed(&crate::filled::plan_taking(n, ns), n, 1, read)
}

/// What a run of tokens counts of the bytes a claim can match at: the significant
/// tokens, their ends that are no next one's start, and where the first starts and
/// the last ends, which join it to the runs beside it.
#[derive(Clone, Copy, Default)]
struct Counted {
    starts: usize,
    ends_apart: usize,
    first: Option<usize>,
    last_end: Option<usize>,
}

impl Counted {
    /// What `tokens` count.
    fn of(tokens: &[Token]) -> Counted {
        tokens.iter().filter(|t| t.is_significant()).fold(Counted::default(), |counted, t| {
            counted.join(&Counted { starts: 1, ends_apart: 0, first: Some(t.start()), last_end: Some(t.end()) })
        })
    }

    /// These tokens followed by `later`'s.
    fn join(&self, later: &Counted) -> Counted {
        let apart = match (self.last_end, later.first) {
            (Some(end), Some(start)) => usize::from(end != start),
            (_, None) | (None, _) => 0,
        };
        Counted {
            starts: self.starts + later.starts,
            ends_apart: self.ends_apart + apart + later.ends_apart,
            first: self.first.or(later.first),
            last_end: later.last_end.or(self.last_end),
        }
    }
}

/// The place among the runs a run that links to none links to.
const NONE: u32 = u32::MAX;

/// [`analyze`] in leaves across the cores. The runs of digits are found in leaves
/// of the bytes, the bytes a claim can match at are marked in leaves of blocks, and
/// each run's link is read from the runs and each claim from those. The chains
/// alone are read one after another, from the last link back, over the runs that
/// link.
fn analyze_in_leaves(tokens: &[Token], bytes: &[u8], leaves: Leaves) -> SelfRefField {
    let n = bytes.len();
    let counted = collected(tokens.len().div_ceil(leaves.tokens), leaves.told * leaves.tokens * COUNT_NS, |r| {
        Counted::of(&tokens[r * leaves.tokens..((r + 1) * leaves.tokens).min(tokens.len())])
    })
    .iter()
    .fold(Counted::default(), |counted, run| counted.join(run));
    let boundaries = counted.starts + counted.ends_apart + usize::from(counted.last_end.is_some());
    let runs = Runs::of(bytes, leaves);
    let marks = if runs.runs.is_empty() { Marks(Vec::new()) } else { Marks::of(tokens, n, leaves) };
    let (next, links) = filled_in_runs_taking(runs.runs.len(), leaves.runs, leaves.told * LINK_NS, |first, slots| {
        let mut links = Vec::new();
        for k in first..first + slots.len() {
            let linked = runs.runs[k].target.and_then(|target| runs.after(bytes, target)).filter(|&j| j > k);
            slots.push(match linked {
                Some(j) => {
                    links.push(k as u32);
                    j as u32
                }
                None => NONE,
            });
        }
        links
    });
    let mut chain = filled_taking(runs.runs.len(), leaves.runs, leaves.told * CHAIN_NS, |first, slots| {
        for run in &runs.runs[first..first + slots.len()] {
            slots.push(u64::from(run.target.is_some()));
        }
    });
    // A chain is read from its end: the run a record links to starts after it,
    // so its chain is known when the record's is read.
    for &k in links.iter().rev().flat_map(|links| links.iter().rev()) {
        chain[k as usize] = 1 + chain[next[k as usize] as usize];
    }
    let claims = filled_taking(runs.runs.len(), leaves.runs, leaves.told * CLAIM_NS, |first, slots| {
        for k in first..first + slots.len() {
            let run = &runs.runs[k];
            let offset_made = run.value < n as u64;
            let after = runs.after(bytes, run.end + run.delimiters).filter(|&j| j > k);
            slots.push(Claim {
                start: run.start,
                value: run.value,
                length: run.target.is_some_and(|t| t == n || marks.bounds(t)),
                offset_made,
                offset: offset_made && marks.starts(run.value as usize),
                next: (next[k] != NONE).then_some(next[k] as usize),
                chain: chain[k],
                count: run.value > 0 && after.is_some_and(|j| chain[j] == run.value),
            });
        }
    });
    SelfRefField { claims, starts: counted.starts as u64, boundaries: boundaries as u64, len: n as u64 }
}

/// Every run of digits's claims, read against the whole input: `tokens` is a
/// lex of the input sorted by start, its whitespace in it or not, whose
/// significant tokens say where a token starts and where one ends, so either
/// lex gives the same claims. A long input is read across the cores.
#[must_use]
pub fn analyze(tokens: &[Token], bytes: &[u8]) -> SelfRefField {
    if bytes.len() < ACROSS_FROM { analyze_walked(tokens, bytes) } else { analyze_in_leaves(tokens, bytes, LEAVES) }
}

/// [`analyze`] in one walk.
fn analyze_walked(tokens: &[Token], bytes: &[u8]) -> SelfRefField {
    let runs = runs(bytes);
    let start_at = |at: usize| {
        let k = tokens.partition_point(|t| t.start() < at);
        tokens.get(k).is_some_and(|t| t.start() == at && t.is_significant())
    };
    let boundary_at = |at: usize| {
        let k = tokens.partition_point(|t| t.start() < at);
        start_at(at) || (k > 0 && tokens[k - 1].is_significant() && tokens[k - 1].end() == at)
    };
    // The significant tokens' starts, and their ends that are no next token's
    // start: the bytes a claim can match at.
    let (mut starts, mut ends_apart, mut last_end) = (0usize, 0usize, None);
    for t in tokens.iter().filter(|t| t.is_significant()) {
        starts += 1;
        if let Some(end) = last_end
            && end != t.start()
        {
            ends_apart += 1;
        }
        last_end = Some(t.end());
    }
    ends_apart += usize::from(last_end.is_some());
    // A chain is read from its end: the run a record links to starts after it,
    // so its chain is known when the record's is read.
    let mut chain = vec![0u64; runs.len()];
    let mut next = vec![None; runs.len()];
    for k in (0..runs.len()).rev() {
        let Some(target) = runs[k].target else { continue };
        next[k] = run_after(bytes, &runs, target).filter(|&j| j > k);
        chain[k] = 1 + next[k].map_or(0, |j| chain[j]);
    }
    let claims = runs
        .iter()
        .enumerate()
        .map(|(k, run)| {
            let offset_made = run.value < bytes.len() as u64;
            let after = run_after(bytes, &runs, run.end + run.delimiters).filter(|&j| j > k);
            Claim {
                start: run.start,
                value: run.value,
                length: run.target.is_some_and(|t| t == bytes.len() || boundary_at(t)),
                offset_made,
                offset: offset_made && start_at(run.value as usize),
                next: next[k],
                chain: chain[k],
                count: run.value > 0 && after.is_some_and(|j| chain[j] == run.value),
            }
        })
        .collect();
    SelfRefField { claims, starts: starts as u64, boundaries: (starts + ends_apart) as u64, len: bytes.len() as u64 }
}

/// What the numbers of a span say of the rest of the input: how many claims
/// they made, matched and linked, and the longest chain one of them starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelfRefProfile {
    /// Runs of digits read as whole numbers: the length claims made.
    pub numbers: u64,
    /// Length claims matched.
    pub lengths: u64,
    /// Offset claims made: values that name a byte inside the input.
    pub offsets_made: u64,
    /// Offset claims matched.
    pub offsets: u64,
    /// Length claims whose end is where the next record's digits start.
    pub links: u64,
    /// Count claims matched.
    pub counts: u64,
    /// The records of the longest chain a run in the span starts.
    pub longest: u64,
}

impl SelfRefProfile {
    /// The reading of one claim.
    #[must_use]
    pub fn of_claim(claim: &Claim) -> SelfRefProfile {
        SelfRefProfile {
            numbers: 1,
            lengths: u64::from(claim.length),
            offsets_made: u64::from(claim.offset_made),
            offsets: u64::from(claim.offset),
            links: u64::from(claim.next.is_some()),
            counts: u64::from(claim.count),
            longest: claim.chain,
        }
    }
}

impl AxisProfile for SelfRefProfile {
    fn identity() -> Self {
        SelfRefProfile::default()
    }

    fn combine(&self, other: &Self) -> Self {
        SelfRefProfile {
            numbers: self.numbers + other.numbers,
            lengths: self.lengths + other.lengths,
            offsets_made: self.offsets_made + other.offsets_made,
            offsets: self.offsets + other.offsets,
            links: self.links + other.links,
            counts: self.counts + other.counts,
            longest: self.longest.max(other.longest),
        }
    }

    /// The claims of the runs of digits that start inside the token, read from
    /// the field in `ctx`; a token read with no field makes none.
    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        match ctx.selfref {
            Some(field) => field
                .claims_in(tok.start(), tok.end())
                .iter()
                .fold(SelfRefProfile::default(), |joined, claim| joined.combine(&SelfRefProfile::of_claim(claim))),
            None => SelfRefProfile::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::fold_tokens;

    fn read(text: &str) -> (SelfRefField, SelfRefProfile) {
        let bytes = text.as_bytes();
        let toks = crate::lexer::lex(bytes);
        let field = analyze(&toks, bytes);
        let ctx = AxisCtx { selfref: Some(&field), ..AxisCtx::new(bytes) };
        let profile = fold_tokens(0, &toks, &ctx);
        (field, profile)
    }

    #[test]
    fn netstrings_match_their_lengths_and_link_into_a_chain() {
        let (field, p) = read("5:hello,5:world,");
        assert_eq!((p.numbers, p.lengths, p.links, p.longest), (2, 2, 1, 2));
        assert_eq!(field.profile(), p);
        assert_eq!(field.chains(), [(0, 2)]);
    }

    #[test]
    fn a_record_glued_to_a_word_still_links() {
        // `spam4` is one word, and the second record's length is read from its
        // bytes.
        let (field, p) = read("4:spam4:eggs");
        assert_eq!((p.numbers, p.links, p.longest), (2, 1, 2));
        assert_eq!(field.claims[0].chain, 2);
    }

    #[test]
    fn a_count_names_the_records_of_the_chain_after_it() {
        let (field, p) = read("*2\r\n$3\r\nfoo\r\n$3\r\nbar\r\n");
        assert_eq!(field.claims.iter().map(|c| c.value).collect::<Vec<_>>(), [2, 3, 3]);
        assert!(field.claims[0].count, "{:?}", field.claims[0]);
        assert_eq!((p.counts, p.links, p.longest), (1, 1, 2));
    }

    #[test]
    fn a_body_after_its_content_length_matches() {
        let text = "Content-Length: 13\r\n\r\nhello, world!";
        let (field, p) = read(text);
        assert_eq!(field.claims.len(), 1);
        assert!(field.claims[0].length, "the body ends the input");
        assert_eq!(p.lengths, 1);
    }

    #[test]
    fn an_offset_matches_where_a_token_starts() {
        let text = "xref 0 1\nstartxref\n0\n";
        let (field, _) = read(text);
        let last = field.claims.last().expect("a claim");
        assert_eq!(last.value, 0);
        assert!(last.offset_made && last.offset, "byte 0 starts a token");
    }

    #[test]
    fn fractions_and_exponents_make_no_claims() {
        let (field, _) = read("1.5 2e10 0.25 3");
        assert_eq!(field.claims.iter().map(|c| c.value).collect::<Vec<_>>(), [3]);
    }

    #[test]
    fn prose_numbers_match_about_as_often_as_chance() {
        let text = "the 3 cats and 12 dogs walked 40 miles over 6 days in 2024 with 5 friends\n".repeat(40);
        let (field, p) = read(&text);
        // A length links where its end is within the separators' reach of a run
        // of digits, so chance alone links as often as such places are.
        let bytes = text.as_bytes();
        let every = runs(bytes);
        let reachable = (0..=bytes.len()).filter(|&at| run_after(bytes, &every, at).is_some()).count();
        let links_by_chance = p.numbers as f64 * reachable as f64 / bytes.len() as f64;
        assert!((p.links as f64) < 2.0 * links_by_chance + 5.0, "{} links, {links_by_chance:.1} by chance", p.links);
        let expected = p.numbers as f64 * field.boundary_share();
        assert!((p.lengths as f64) < 2.0 * expected + 5.0, "{} matched, {expected:.1} by chance", p.lengths);
    }

    #[test]
    fn a_lex_with_its_whitespace_and_one_without_give_the_same_claims() {
        let text = " *2\r\n$3\r\nfoo\r\n$3\r\nbar\r\n 5:hello,5:world, startxref 0 and 12 more\n";
        let bytes = text.as_bytes();
        let every = analyze(&crate::lexer::lex(bytes), bytes);
        let significant = analyze(&crate::lattice::significant_lex(bytes), bytes);
        assert_eq!(every, significant);
        assert!(every.claims.iter().any(|c| c.length && c.next.is_some()), "{every:?}");
    }

    /// A time the scheduler cuts every leaf for, however few the items are.
    const LONG: usize = 1 << 20;

    /// Leaves of every size that cuts a run of digits, a token and a chain
    /// somewhere else, each cut, and the leaves an input is read with.
    const EVERY_LEAVES: [Leaves; 6] = [
        Leaves { bytes: 1, tokens: 1, blocks: 1, runs: 1, told: LONG },
        Leaves { bytes: 2, tokens: 3, blocks: 1, runs: 2, told: LONG },
        Leaves { bytes: 7, tokens: 5, blocks: 2, runs: 3, told: LONG },
        Leaves { bytes: 61, tokens: 64, blocks: 3, runs: 16, told: LONG },
        Leaves { bytes: 1 << 10, tokens: 1 << 8, blocks: 16, runs: 1 << 7, told: LONG },
        LEAVES,
    ];

    /// The claims read in leaves across the cores are the walk's, in order, with
    /// its counts: over records that chain, numbers of every place, long runs of
    /// digits, offsets, and bytes at random, of a lex with its whitespace and of
    /// one without.
    #[test]
    fn the_claims_read_in_leaves_are_the_walks() {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize
        };
        const PIECES: [&str; 20] = [
            "5:hello,", "4:spam4:eggs", "*2\r\n$3\r\nfoo\r\n$3\r\nbar\r\n", "Content-Length: 13\r\n\r\nhello, world!", "0", "1", "12 ", "1.5 ", "2e10 ", "7 cats ",
            "x", " ", "\n", ",", "$", "00000000000000000000000", "0000000000000000001", "a9b8", "\"3 in quotes\" ", "\u{e9}4\u{e9}",
        ];
        let mut inputs: Vec<Vec<u8>> = ["", "7", "12", ".5", "5:hello,5:world,", "xref 0 1\nstartxref\n0\n"].iter().map(|text| text.as_bytes().to_vec()).collect();
        for _ in 0..60 {
            let mut input = Vec::new();
            for _ in 0..next() % 300 {
                input.extend_from_slice(PIECES[next() % PIECES.len()].as_bytes());
            }
            inputs.push(input);
        }
        for _ in 0..20 {
            inputs.push((0..next() % 3_000).map(|_| b"0123456789,:$ .e\n-x"[next() % 19]).collect());
            inputs.push((0..next() % 3_000).map(|_| next() as u8).collect());
        }
        // One chain through the whole input, and digits alone.
        inputs.push("3:abc,".repeat(500).into_bytes());
        inputs.push(b"12345678".repeat(40));
        for input in &inputs {
            for tokens in [crate::lexer::lex(input), crate::lattice::significant_lex(input)] {
                let walked = analyze_walked(&tokens, input);
                for leaves in EVERY_LEAVES {
                    assert_eq!(analyze_in_leaves(&tokens, input, leaves), walked, "{leaves:?} over {:?}", String::from_utf8_lossy(input));
                }
                assert_eq!(analyze(&tokens, input), walked);
            }
        }
    }

    /// A long input, whose claims are read across the cores, reads as the walk
    /// reads it.
    #[test]
    fn a_long_inputs_claims_are_the_walks() {
        let mut text = String::new();
        let mut k = 0u64;
        while text.len() < 2 * ACROSS_FROM {
            k += 1;
            text.push_str(&format!("{k},{:x},\"row {k}\",{}.{}\r\n{}:{},", k * 7_919, k % 97, k % 10, (k % 9) + 1, "y".repeat((k % 9) as usize + 1)));
        }
        let tokens = crate::lattice::whole_lex(text.as_bytes());
        let walked = analyze_walked(&tokens, text.as_bytes());
        assert!(walked.claims.iter().any(|claim| claim.chain > 1) && walked.claims.iter().any(|claim| claim.offset), "chains and offsets");
        assert_eq!(analyze(&tokens, text.as_bytes()), walked);
    }

    /// How long the claims take read in leaves across the cores beside one walk,
    /// over the files `TREX_SELFREF_FILES` names separated by `;`, whole and to each
    /// of the lengths `TREX_SELFREF_HEADS` names: the walk, the walk again as its
    /// copy, and leaves a quarter, one and four times as large as [`LEAVES`], each the
    /// least of `TREX_ROUND` times taken in turn with the others from a place that
    /// moves with the round.
    ///
    /// With `TREX_WALK_MARKS` set each reading is between two marks, each a line
    /// written and a line waited for, so a runner that holds the process reads
    /// what it has used at each: `mark`, then `begin`, or `end` with the round, the
    /// reading's place in it, its name, what it reads and its milliseconds.
    #[test]
    #[ignore = "a measurement over the files TREX_SELFREF_FILES names, separated by ;"]
    fn how_long_the_claims_take_over_files() {
        let files = std::env::var("TREX_SELFREF_FILES").expect("TREX_SELFREF_FILES names the files");
        let rounds: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND says how many rounds").parse().expect("TREX_ROUND is a count");
        let heads: Vec<usize> = match std::env::var("TREX_SELFREF_HEADS") {
            Ok(list) => list.split(';').filter(|count| !count.is_empty()).map(|count| count.parse().expect("a count of bytes")).collect(),
            Err(std::env::VarError::NotPresent) => Vec::new(),
            Err(why) => panic!("TREX_SELFREF_HEADS: {why}"),
        };
        let marked = std::env::var_os("TREX_WALK_MARKS").is_some();
        let mark = |what: std::fmt::Arguments<'_>| {
            if marked {
                println!("mark\t{what}");
                let mut back = String::new();
                std::io::stdin().read_line(&mut back).expect("a line is read back");
                assert!(!back.is_empty(), "the runner writes a line back at each mark");
            }
        };
        let scaled = |by: usize, over: usize| Leaves {
            bytes: LEAVES.bytes * by / over,
            tokens: LEAVES.tokens * by / over,
            blocks: LEAVES.blocks * by / over,
            runs: LEAVES.runs * by / over,
            ..LEAVES
        };
        let arms: [(&str, Option<Leaves>); 5] =
            [("the walk", None), ("copy", None), ("leaves a quarter", Some(scaled(1, 4))), ("leaves", Some(LEAVES)), ("leaves four times", Some(scaled(4, 1)))];
        for path in files.split(';') {
            let whole = std::fs::read(path).expect("the file reads");
            let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).expect("a file name").to_string();
            let sizes: Vec<usize> = heads.iter().copied().filter(|&head| head < whole.len()).chain([whole.len()]).collect();
            for size in sizes {
                let input = &whole[..size];
                let tokens = crate::lattice::whole_lex(input);
                let want = analyze_walked(&tokens, input);
                let mut took = [f64::INFINITY; 5];
                for round in 0..rounds {
                    for place in 0..arms.len() {
                        let arm = (round + place) % arms.len();
                        mark(format_args!("begin"));
                        let began = std::time::Instant::now();
                        let made = match arms[arm].1 {
                            None => analyze_walked(&tokens, input),
                            Some(leaves) => analyze_in_leaves(&tokens, input, leaves),
                        };
                        let ms = began.elapsed().as_secs_f64() * 1e3;
                        mark(format_args!("end\t{round}\t{place}\t{}\t{name} {size}\t{ms:.4}", arms[arm].0));
                        assert!(made == want, "{name}, {}", arms[arm].0);
                        took[arm] = took[arm].min(ms);
                    }
                }
                for ((arm, _), least) in arms.iter().zip(took) {
                    println!("claims\t{name}\t{size}\t{} claims\t{arm}\t{least:.4}\t{:.3}", want.claims.len(), least / took[0]);
                }
            }
        }
    }

    /// A byte a token starts or ends at is told from the marks as from the
    /// tokens, whatever tokens there are in order of their starts: some starting
    /// where others do, some holding others, some empty.
    #[test]
    fn the_marks_are_the_tokens_starts_and_ends() {
        use crate::token::TokenKind;
        let mut x = 0xD129_0BD3_2CF3_7C15u64;
        let mut next = move || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize
        };
        for _ in 0..200 {
            let len = 1 + next() % 700;
            let mut tokens: Vec<Token> = (0..next() % 120)
                .map(|_| {
                    let start = next() % len;
                    let end = (start + next() % 9).min(len);
                    Token::new(if next() % 3 == 0 { TokenKind::Whitespace } else { TokenKind::Word }, start, end)
                })
                .collect();
            tokens.sort_by_key(Token::start);
            let start_at = |at: usize| tokens.iter().find(|t| t.start() >= at).is_some_and(|t| t.start() == at && t.is_significant());
            let end_at = |at: usize| tokens.iter().rev().find(|t| t.start() < at).is_some_and(|t| t.is_significant() && t.end() == at);
            for blocks in [1, 2, 5, 100] {
                let marks = Marks::of(&tokens, len, Leaves { blocks, told: LONG, ..LEAVES });
                for at in 0..=len {
                    assert_eq!(marks.starts(at), start_at(at), "{at} of {len}");
                    assert_eq!(marks.bounds(at), start_at(at) || end_at(at), "{at} of {len}");
                }
            }
        }
    }

    #[test]
    fn a_fold_split_at_every_point_equals_the_whole_fold() {
        let text = "5:hello,5:world, *2\r\n$3\r\nfoo\r\n$3\r\nbar\r\n 4:spam4:eggs the 3 cats 1.5 at 0\n";
        let bytes = text.as_bytes();
        let toks = crate::lexer::lex(bytes);
        let field = analyze(&toks, bytes);
        let ctx = AxisCtx { selfref: Some(&field), ..AxisCtx::new(bytes) };
        let whole: SelfRefProfile = fold_tokens(0, &toks, &ctx);
        assert_eq!((whole.numbers, whole.links), (9, 5), "{whole:?}");
        for cut in 0..=toks.len() {
            let left: SelfRefProfile = fold_tokens(0, &toks[..cut], &ctx);
            let right: SelfRefProfile = fold_tokens(cut, &toks[cut..], &ctx);
            assert_eq!(left.combine(&right), whole, "split at token {cut}");
        }
    }
}
