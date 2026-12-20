//! A scan that lexes only the chunks a match can be in.
//!
//! Most patterns name something every match holds: a token of a kind, a token's
//! text, or a literal's bytes. A chunk's readings can rule that thing out. The
//! scan's token reading says which kinds and texts start in each chunk, and the
//! byte cuts say which byte values each chunk holds. A match needs the thing in a
//! chunk where the readings say it can be, so a scan lexes only the regions
//! around those chunks, each with enough tokens to hold every match that uses it.
//!
//! The route takes the readings' fewest such chunks and gathers them into
//! regions. Each region runs from one restart point ([`crate::lattice::Restarts`])
//! to another, with at least a match's reach of tokens before its first chunk and
//! after its last. A region lexed between restart points gives the tokens a lex
//! of the whole input gives there, so a scan of the region finds every match a
//! scan of the whole input finds that starts before the end of the region's last
//! chunk. Regions that overlap are joined into one. The regions are lexed in
//! pieces and scanned across the cores.
//!
//! Where the lattice keeps the whole lex, the route can instead read each region
//! out of the kept lex and lex nothing.
//!
//! The route takes a pattern only where a match is bounded in tokens and reads
//! no token outside its reach: no anchor, guard, lookbehind, field, axis reading
//! or declared shape.

use crate::ast::Pattern;
use crate::engine::Span;
use crate::lattice::input::Read;
use crate::lattice::restarts::Restarts;
use crate::lattice::tokens::RequiredTokens;
use crate::lattice::{CHUNK, Cut, Input, Monoid, Present};
use crate::lexer::Significant;
use crate::nfa::SigStream;
use crate::token::Token;

/// Bytes the first try at a region reaches past its chunks on each side, for
/// each token of a match's reach. A token and the space after it take two to
/// six bytes on the corpora measured, so the first try is generous, and a
/// region whose tokens fall short reaches twice as far again.
const FIRST_REACH_BYTES_PER_TOKEN: usize = 64;

/// The bytes one core lexes at a time: a region longer than this is lexed in
/// pieces cut at restart points, across the cores.
const PIECE_BYTES: usize = 64 * 1024;

/// Where the route takes the tokens of its regions from.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokensFrom {
    /// Lexed again, from restart points.
    Lexed,
    /// Read out of the lex the lattice keeps, where it keeps one.
    Kept,
}

/// What the route needs of a pattern.
struct Needs {
    engine: Engine,
    /// How many significant tokens a match, and the assertions inside it, read
    /// from the match's first token.
    reach: usize,
    /// The tokens every match holds, clause by clause.
    required: RequiredTokens,
    /// Byte strings every match holds inside one of its tokens.
    literals: Vec<Vec<u8>>,
}

/// The engine that scans a region.
enum Engine {
    /// The single-pass engine, over the significant tokens.
    Single(crate::nfa::Compiled),
    /// The set engine, over every token.
    Set,
}

impl Needs {
    /// What `pattern` needs, or `None` where the route does not take it: a raw
    /// search, a declared shape, a match unbounded in tokens or reading outside
    /// its reach, or one that can only be empty.
    fn of(pattern: &Pattern) -> Option<Needs> {
        if matches!(pattern, Pattern::Raw(_))
            || !pattern.library_kinds().is_empty()
            || pattern.depends_on_whole_input()
            || pattern.starts_with_resume()
            || pattern.mentions_reset_start()
            || pattern.mentions_stream_end_anchor()
        {
            return None;
        }
        let longest = crate::nfa::bounded_max_len(pattern)?;
        if longest == 0 {
            return None;
        }
        let reach = longest.checked_add(pattern.widest_forward_window())?;
        let engine = match crate::nfa::compile_pattern(pattern) {
            Some(compiled) => Engine::Single(compiled),
            None => Engine::Set,
        };
        let mut literals = Vec::new();
        crate::prefilter::collect_contained_literals(pattern, &mut literals);
        // An occurrence that starts in a chunk is inside it and the next one, which
        // the test below reads, where it is no longer than a chunk and a byte.
        literals.retain(|literal| !literal.is_empty() && literal.len() <= CHUNK + 1);
        literals.sort();
        literals.dedup();
        Some(Needs { engine, reach, required: RequiredTokens::of(pattern), literals })
    }
}

/// The literals every match of `pattern` holds inside one of its tokens, which
/// the byte values can rule a chunk out by: no longer than a chunk and a byte,
/// since an occurrence that starts in a chunk is inside it and the next one.
fn literals_of(pattern: &Pattern) -> Vec<Vec<u8>> {
    let mut literals = Vec::new();
    crate::prefilter::collect_contained_literals(pattern, &mut literals);
    literals.retain(|literal| !literal.is_empty() && literal.len() <= CHUNK + 1);
    literals.sort();
    literals.dedup();
    literals
}

/// Whether the readings `read` keeps show that no chunk can hold something
/// every match of `pattern` needs, so the pattern matches nowhere. Only kept
/// readings are asked, and none is made: the byte values, and the scan's token
/// reading. A pattern that needs nothing they read is never ruled out.
pub(crate) fn kept_readings_rule_out(pattern: &Pattern, read: &Read<'_, '_>) -> bool {
    let bytes = read.bytes();
    let chunks = bytes.len().div_ceil(CHUNK);
    // Each question stops at the first chunk that may hold what it asks about,
    // so a need found everywhere costs a few readings.
    if let Some(reading) = read.kept_scan_tokens()
        && reading.chunks() == chunks
        && RequiredTokens::of(pattern)
            .clauses()
            .iter()
            .any(|clause| reading.first_chunk_where(|read| clause.iter().any(|token| token.may_be_in(read)), |_chunk| true).is_none())
    {
        return true;
    }
    let Some(present) = read.kept_present() else {
        return false;
    };
    literals_of(pattern).iter().any(|literal| {
        let at = chunk_reading(bytes, present);
        let starts_at = |k: usize| at(k).join(&at(k + 1)).holds_all(literal);
        let whole = present.chunks();
        let in_whole = present.first_chunk_where(|reading| reading.holds(literal[0]), &starts_at).is_some();
        let in_tail = whole < chunks && at(whole).holds(literal[0]) && starts_at(whole);
        !in_whole && !in_tail
    })
}

/// The byte values of chunk `k` of `bytes`, from `present` for a whole chunk,
/// read from the bytes past the last whole one, and none past the end.
fn chunk_reading<'p>(bytes: &'p [u8], present: &'p crate::lattice::Pyramid<Present>) -> impl Fn(usize) -> Present + 'p {
    let whole = present.chunks();
    // The bytes past the last whole chunk have no kept reading.
    let tail = (whole * CHUNK < bytes.len()).then(|| Present::of(&bytes[whole * CHUNK..]));
    move |k: usize| match present.chunk(k) {
        Some(reading) => *reading,
        None if k == whole => tail.unwrap_or_else(Present::identity),
        None => Present::identity(),
    }
}

/// The chunks of `bytes` where an occurrence of `literal` may start, by
/// `present`, the byte values of its whole chunks, ascending: at most `most`
/// of them, past which the count is all a caller reads.
fn literal_chunks(bytes: &[u8], present: &crate::lattice::Pyramid<Present>, literal: &[u8], most: usize) -> Vec<usize> {
    let whole = present.chunks();
    let at = chunk_reading(bytes, present);
    let mut kept = Vec::new();
    if most == 0 {
        return kept;
    }
    // An occurrence starting in a chunk has its first byte there, and the rest
    // in that chunk or the next. The chunks are gathered as the search takes
    // them; where it stopped is not needed.
    let _stopped_at = present.first_chunk_where(
        |reading| reading.holds(literal[0]),
        |k| {
            if at(k).join(&at(k + 1)).holds_all(literal) {
                kept.push(k);
            }
            kept.len() >= most
        },
    );
    if kept.len() < most && whole * CHUNK < bytes.len() && at(whole).holds_all(literal) {
        kept.push(whole);
    }
    kept
}

/// The chunks that may hold what every match needs, ascending: the fewest any
/// one clause of the kept token reading or any one literal's bytes give, and no
/// more than `most` of them. `None` where neither reading names anything, or
/// where every one keeps more than `most` chunks.
fn anchors(needs: &Needs, read: &Read<'_, '_>, most: usize) -> Option<Vec<usize>> {
    let bytes = read.bytes();
    let chunks = bytes.len().div_ceil(CHUNK);
    let mut fewest: Option<Vec<usize>> = None;
    // A search past the fewest so far, or past `most`, has lost already.
    let limit = |fewest: &Option<Vec<usize>>| fewest.as_ref().map_or(most.saturating_add(1), Vec::len);
    if let Some(reading) = read.kept_scan_tokens()
        && reading.chunks() == chunks
    {
        for clause in needs.required.clauses() {
            let least = limit(&fewest);
            let mut kept = Vec::new();
            if least > 0 {
                // The chunks are gathered as the search takes them; where it
                // stopped is not needed.
                let _stopped_at = reading.first_chunk_where(
                    |read| clause.iter().any(|token| token.may_be_in(read)),
                    |k| {
                        kept.push(k);
                        kept.len() >= least
                    },
                );
            }
            if kept.len() < least {
                fewest = Some(kept);
            }
        }
    }
    if !needs.literals.is_empty() {
        let present = read.present();
        for literal in &needs.literals {
            let least = limit(&fewest);
            let kept = literal_chunks(bytes, present, literal, least);
            if kept.len() < least {
                fewest = Some(kept);
            }
        }
    }
    fewest
}

/// A run of the input a region's scan reads, around the chunks `first` to
/// `last` that may hold what a match needs.
#[derive(Clone, Copy, Debug)]
struct Region {
    first: usize,
    last: usize,
    /// The restart points it runs between.
    lo: usize,
    hi: usize,
    /// How far past its chunks its last try reached, in bytes.
    pad: usize,
}

impl Region {
    /// Where the region's last chunk ends: a match the region finds that starts
    /// at or past this is not its to report.
    fn end(&self, len: usize) -> usize {
        ((self.last + 1) * CHUNK).min(len)
    }
}

/// The regions around `anchors`, ascending chunks, each reaching `pad` bytes
/// past its chunks to the restart points beyond, those that overlap joined.
fn regions(anchors: &[usize], restarts: &Restarts, len: usize, pad: usize) -> Vec<Region> {
    let mut out: Vec<Region> = Vec::new();
    for &k in anchors {
        let lo = restarts.at_or_before((k * CHUNK).saturating_sub(pad));
        let hi = restarts.at_or_after(((k + 1) * CHUNK).saturating_add(pad).min(len));
        match out.last_mut() {
            Some(last) if lo < last.hi => {
                last.last = k;
                last.hi = last.hi.max(hi);
            }
            _ => out.push(Region { first: k, last: k, lo, hi, pad }),
        }
    }
    out
}

/// `regions` with every run of overlapping regions joined into one, and whether
/// any was.
fn join_overlaps(regions: Vec<Region>) -> (Vec<Region>, bool) {
    let mut out: Vec<Region> = Vec::with_capacity(regions.len());
    let mut joined = false;
    for region in regions {
        match out.last_mut() {
            Some(last) if region.lo < last.hi => {
                last.last = region.last;
                last.hi = last.hi.max(region.hi);
                last.pad = last.pad.max(region.pad);
                joined = true;
            }
            _ => out.push(region),
        }
    }
    (out, joined)
}

/// The tokens a region's scan reads.
enum Lexed {
    /// The significant tokens, in pieces in order.
    Significant(Vec<Significant>),
    /// Every token.
    Every(Vec<Token>),
}

impl Lexed {
    /// How many significant tokens end at or before byte `at`, and how many
    /// start at or after byte `from`.
    fn margins(&self, at: usize, from: usize) -> (usize, usize) {
        let (mut before, mut after) = (0, 0);
        let mut count = |spans: &mut dyn Iterator<Item = (usize, usize)>| {
            for (start, end) in spans {
                before += usize::from(end <= at);
                after += usize::from(start >= from);
            }
        };
        match self {
            Lexed::Significant(pieces) => {
                for piece in pieces {
                    count(&mut piece.spans.iter().map(|&(start, end)| (start as usize, end as usize)));
                }
            }
            Lexed::Every(tokens) => {
                count(&mut tokens.iter().filter(|token| token.is_significant()).map(|token| (token.start(), token.end())));
            }
        }
        (before, after)
    }
}

/// The pieces `lo..hi` is lexed in, cut at restart points.
fn pieces(restarts: &Restarts, lo: usize, hi: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = lo;
    while at < hi {
        let mut to = restarts.at_or_after(at.saturating_add(PIECE_BYTES)).min(hi);
        if to <= at {
            to = hi;
        }
        out.push((at, to));
        at = to;
    }
    out
}

/// About how many nanoseconds a byte takes to lex, which only says how the pieces
/// are shared.
const LEXED_BYTE_NS: usize = 5;

/// Run `each` over every item of `items` across the cores, each item reached
/// once, and a single one here. An item takes about `ns` nanoseconds, where that is
/// known.
fn across_the_cores<T: Send>(items: &mut [T], ns: Option<usize>, each: impl Fn(usize, &mut T) + Sync) {
    if let [only] = items {
        each(0, only);
        return;
    }
    // A plan counts its items in a u32, and past that the count only sizes how
    // the work is shared, so it stops there.
    let batch = items.len().min(u32::MAX as usize) as u32;
    let plan = match ns {
        Some(ns) => crate::filled::plan_taking(items.len(), ns),
        None => flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming),
    };
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, items, 1, |base, slots| {
        for (k, item) in slots.iter_mut().enumerate() {
            each(base + k, item);
        }
    });
}

/// Lex `regions` of `input` from their restart points, every region and piece
/// across the cores, as the engine reads them.
fn lex_regions(input: &[u8], restarts: &Restarts, regions: &[Region], significant: bool) -> Vec<Lexed> {
    let mut work: Vec<(usize, usize, usize, Lexed)> = Vec::new();
    for (index, region) in regions.iter().enumerate() {
        for (lo, hi) in pieces(restarts, region.lo, region.hi) {
            let empty = if significant { Lexed::Significant(Vec::new()) } else { Lexed::Every(Vec::new()) };
            work.push((index, lo, hi, empty));
        }
    }
    let bytes: usize = work.iter().map(|&(_index, lo, hi, _)| hi - lo).sum();
    let piece_ns = bytes / work.len().max(1) * LEXED_BYTE_NS;
    across_the_cores(&mut work, Some(piece_ns), |_k, (_index, lo, hi, lexed)| match lexed {
        Lexed::Significant(pieces) => {
            let mut piece = Significant::with_base(*lo, 0);
            crate::lattice::restarts::lex_significant_between(input, *lo, *hi, &mut piece);
            pieces.push(piece);
        }
        Lexed::Every(tokens) => *tokens = crate::lattice::restarts::lex_between(input, *lo, *hi),
    });
    let mut out: Vec<Lexed> = (0..regions.len())
        .map(|_index| if significant { Lexed::Significant(Vec::new()) } else { Lexed::Every(Vec::new()) })
        .collect();
    for (index, _lo, _hi, lexed) in work {
        match (&mut out[index], lexed) {
            (Lexed::Significant(into), Lexed::Significant(mut pieces)) => into.append(&mut pieces),
            (Lexed::Every(into), Lexed::Every(mut tokens)) => into.append(&mut tokens),
            _mixed => unreachable!("a region's pieces are lexed one way"),
        }
    }
    out
}

/// The matches of `pattern` in the regions around `anchors`, each region lexed
/// from restart points and widened until it holds a match's reach of tokens on
/// both sides.
fn scan_lexed(pattern: &Pattern, needs: &Needs, input: &[u8], restarts: &Restarts, anchors: &[usize]) -> Vec<Span> {
    let len = input.len();
    let significant = matches!(needs.engine, Engine::Single(_));
    let mut regions = regions(anchors, restarts, len, needs.reach.saturating_mul(FIRST_REACH_BYTES_PER_TOKEN));
    let mut lexed = lex_regions(input, restarts, &regions, significant);
    // Widen each region that holds too few tokens on a side, then join any that
    // now overlap, until every region holds enough.
    loop {
        let mut short = Vec::new();
        for (index, (region, tokens)) in regions.iter_mut().zip(&lexed).enumerate() {
            let (before, after) = tokens.margins(region.first * CHUNK, region.end(len));
            let head = before < needs.reach && region.lo > 0;
            let tail = after < needs.reach && region.hi < len;
            if head || tail {
                region.pad = region.pad.saturating_mul(2);
                if head {
                    region.lo = restarts.at_or_before((region.first * CHUNK).saturating_sub(region.pad));
                }
                if tail {
                    region.hi = restarts.at_or_after(region.end(len).saturating_add(region.pad).min(len));
                }
                short.push(index);
            }
        }
        if short.is_empty() {
            break;
        }
        let (joined, any) = join_overlaps(regions);
        regions = joined;
        // Lexed again whole, which is rare: the first reach is generous.
        lexed = if any {
            lex_regions(input, restarts, &regions, significant)
        } else {
            let again: Vec<Region> = short.iter().map(|&index| regions[index]).collect();
            let mut fresh = lex_regions(input, restarts, &again, significant).into_iter();
            let mut lexed = lexed;
            for &index in &short {
                lexed[index] = fresh.next().expect("a lex for every region widened");
            }
            lexed
        };
    }
    if let Engine::Single(compiled) = &needs.engine {
        compiled.read_the_clock();
    }
    let mut found: Vec<(Region, Lexed, Vec<Span>)> = regions.into_iter().zip(lexed).map(|(region, tokens)| (region, tokens, Vec::new())).collect();
    across_the_cores(&mut found, None, |_k, (region, tokens, spans)| {
        let mut all = match (&needs.engine, &*tokens) {
            (Engine::Single(compiled), Lexed::Significant(pieces)) => {
                let bases = crate::nfa::bases_of(pieces);
                let total = bases[bases.len() - 1];
                crate::nfa::scan_parts_window(compiled, pattern, input, pieces, &bases, 0, total)
            }
            (Engine::Set, Lexed::Every(tokens)) => crate::engine::scan_set_engine_over(pattern, input, tokens),
            _mixed => unreachable!("a region is lexed as its engine reads it"),
        };
        let end = region.end(len);
        all.retain(|span| span.start() < end);
        *spans = all;
    });
    found.into_iter().flat_map(|(_region, _tokens, spans)| spans).collect()
}

/// The matches of `pattern` in the regions around `anchors`, each region read
/// out of `parts`, the kept significant lex of the whole input, with a match's
/// reach of tokens on both sides.
fn scan_kept_parts(pattern: &Pattern, compiled: &crate::nfa::Compiled, reach: usize, input: &[u8], parts: &[Significant], anchors: &[usize]) -> Vec<Span> {
    let len = input.len();
    let bases = crate::nfa::bases_of(parts);
    let stream = crate::nfa::Parts::new(parts, &bases);
    let total = stream.len();
    // Each region in significant indices, with the byte where its last chunk
    // ends.
    let mut windows: Vec<(usize, usize, usize)> = Vec::new();
    for &k in anchors {
        let (from, end) = (k * CHUNK, ((k + 1) * CHUNK).min(len));
        // The first token that ends past the chunk's start.
        let starting = stream.first_at_or_after(from);
        let touching = if starting > 0 && stream.span(starting - 1).1 > from { starting - 1 } else { starting };
        let a = touching.saturating_sub(reach);
        let b = stream.first_at_or_after(end).saturating_add(reach).min(total);
        match windows.last_mut() {
            Some(last) if a < last.1 => {
                last.1 = last.1.max(b);
                last.2 = end;
            }
            _ => windows.push((a, b, end)),
        }
    }
    compiled.read_the_clock();
    let mut found: Vec<((usize, usize, usize), Vec<Span>)> = windows.into_iter().map(|window| (window, Vec::new())).collect();
    across_the_cores(&mut found, None, |_k, ((a, b, end), spans)| {
        let mut all = crate::nfa::scan_parts_window(compiled, pattern, input, parts, &bases, *a, *b);
        all.retain(|span| span.start() < *end);
        *spans = all;
    });
    found.into_iter().flat_map(|(_window, spans)| spans).collect()
}

/// The matches of `pattern` in the regions around `anchors`, each read out of
/// `tokens`, every token of the kept lex of the whole input, with a match's
/// reach of significant tokens on both sides.
fn scan_kept_tokens(pattern: &Pattern, reach: usize, input: &[u8], tokens: &[Token], anchors: &[usize]) -> Vec<Span> {
    let len = input.len();
    let mut windows: Vec<(usize, usize, usize)> = Vec::new();
    for &k in anchors {
        let (from, end) = (k * CHUNK, ((k + 1) * CHUNK).min(len));
        let mut a = tokens.partition_point(|token| token.end() <= from);
        let mut counted = 0;
        while a > 0 && counted < reach {
            a -= 1;
            counted += usize::from(tokens[a].is_significant());
        }
        let mut b = tokens.partition_point(|token| token.start() < end);
        let mut counted = 0;
        while b < tokens.len() && counted < reach {
            counted += usize::from(tokens[b].is_significant());
            b += 1;
        }
        match windows.last_mut() {
            Some(last) if a < last.1 => {
                last.1 = last.1.max(b);
                last.2 = end;
            }
            _ => windows.push((a, b, end)),
        }
    }
    let mut found: Vec<((usize, usize, usize), Vec<Span>)> = windows.into_iter().map(|window| (window, Vec::new())).collect();
    across_the_cores(&mut found, None, |_k, ((a, b, end), spans)| {
        let mut all = crate::engine::scan_set_engine_over(pattern, input, &tokens[*a..*b]);
        all.retain(|span| span.start() < *end);
        *spans = all;
    });
    found.into_iter().flat_map(|(_window, spans)| spans).collect()
}

/// The matches of `pattern` in the regions around `anchors`, read from the lex
/// `read` keeps where `kept` is set, else lexed from restart points.
fn scan_anchored(pattern: &Pattern, needs: &Needs, read: &Read<'_, '_>, anchors: &[usize], kept: bool) -> Option<Vec<Span>> {
    let input = read.bytes();
    if !kept {
        let restarts = read.restarts();
        crate::trace::rung("scan", "a lex of the chunks that may match", input.len());
        return Some(scan_lexed(pattern, needs, input, restarts, anchors));
    }
    match &needs.engine {
        Engine::Single(compiled) => {
            let parts = read.kept_parts()?;
            crate::trace::rung("scan", "the kept lex at the chunks that may match", input.len());
            Some(scan_kept_parts(pattern, compiled, needs.reach, input, parts, anchors))
        }
        Engine::Set => {
            let tokens = read.kept_tokens()?;
            crate::trace::rung("scan", "the kept tokens at the chunks that may match", input.len());
            Some(scan_kept_tokens(pattern, needs.reach, input, tokens, anchors))
        }
    }
}

/// The matches of `pattern` through `read`, from the regions around the chunks
/// its readings keep, with the regions' tokens from `from`; `None` where the
/// route does not take the pattern, the readings name nothing a match needs, the
/// regions would cover more than `most_per_mille` of the input, or `from` is
/// [`TokensFrom::Kept`] and no lex the engine reads is kept. Taken whatever its
/// prices say, for a measurement.
fn scan_forced(pattern: &Pattern, read: &Read<'_, '_>, from: TokensFrom, most_per_mille: usize) -> Option<Vec<Span>> {
    let needs = Needs::of(pattern)?;
    let input = read.bytes();
    let anchors = anchors(&needs, read, usize::MAX)?;
    if anchors.is_empty() {
        crate::trace::rung("scan", "the chunks' readings hold nothing every match needs", input.len());
        return Some(Vec::new());
    }
    // What the regions cover at the least, each chunk with no margin: a region
    // only grows from there.
    let len = input.len();
    let least: usize = anchors.iter().map(|&k| ((k + 1) * CHUNK).min(len) - k * CHUNK).sum();
    if least.saturating_mul(1000) > len.saturating_mul(most_per_mille) {
        return None;
    }
    scan_anchored(pattern, &needs, read, &anchors, from == TokensFrom::Kept)
}

/// [`scan_forced`] over an input, for a measurement that times the route alone.
#[doc(hidden)]
#[must_use]
pub fn scan_chunks(pattern: &Pattern, input: &Input<'_>, from: TokensFrom, most_per_mille: usize) -> Option<Vec<Span>> {
    scan_forced(pattern, &input.read(), from, most_per_mille)
}

/// What the lattice holds for a scan, as the chunk route's prices
/// ([`crate::engine`]) read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    /// The whole lex the pattern's engine reads.
    Lex = 0,
    /// A reading the route reads, the byte values or the scan's token reading,
    /// and no lex.
    Readings = 1,
    /// Nothing the route reads: a first scan.
    Nothing = 2,
}

/// The route a scan takes where the chunk route does not, as its prices read
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Walk {
    /// The kind route, over a fixed run of token kinds.
    Kind = 0,
    /// The single-pass engine over a pattern that holds a literal, which it
    /// rules most tokens out by at once, or the windows around that literal.
    Literal = 1,
    /// The single-pass engine over any other pattern.
    Single = 2,
    /// The set engine.
    Set = 3,
}

/// The kinds of token `pattern` names in an atom, wherever.
fn kinds_in(pattern: &Pattern, out: &mut Vec<crate::token::TokenKind>) {
    use crate::ast::Atom;
    match pattern {
        Pattern::Atom(Atom::Kind(kind)) => out.push(*kind),
        Pattern::Within(atoms, _) => out.extend(atoms.iter().filter_map(|edit| match edit.atom {
            Atom::Kind(kind) => Some(kind),
            _ => None,
        })),
        Pattern::Bind(_, _, inner)
        | Pattern::Balanced(_, inner)
        | Pattern::Assert(inner, _, _)
        | Pattern::Field(_, inner)
        | Pattern::Star(inner, _)
        | Pattern::Plus(inner, _)
        | Pattern::Opt(inner, _)
        | Pattern::Repeat(inner, _, _, _)
        | Pattern::Atomic(inner) => kinds_in(inner, out),
        Pattern::Concat(parts) | Pattern::Alt(parts, _) => parts.iter().for_each(|part| kinds_in(part, out)),
        Pattern::Empty | Pattern::Atom(_) | Pattern::Guard(..) | Pattern::Anchor(_) | Pattern::Raw(_) | Pattern::ByteSpan(_) => {}
    }
}

/// The walk `pattern` takes where the chunk route does not.
fn walk_of(pattern: &Pattern, needs: &Needs) -> Walk {
    if crate::kind_route::kind_sequence(pattern).is_some() || crate::kind_route::kind_run(pattern).is_some() {
        return Walk::Kind;
    }
    let Engine::Single(_) = needs.engine else {
        return Walk::Set;
    };
    // A literal of its own, as against the byte a kind's tokens all hold.
    let mut kinds = Vec::new();
    kinds_in(pattern, &mut kinds);
    let of_kinds: Vec<&[u8]> = kinds.into_iter().filter_map(crate::prefilter::kind_required_literal).collect();
    if needs.literals.iter().any(|literal| !of_kinds.contains(&literal.as_slice())) { Walk::Literal } else { Walk::Single }
}

/// The matches of `pattern` through `read` by the chunk route, where its prices
/// say it costs less than the route the scan would take in its place; `None`
/// where they do not, or the route does not take the pattern. `windows` is
/// whether the windows around a literal would run after it.
///
/// With the lex kept, the regions are read out of it. With the lex kept and no
/// token reading, the reading is first made out of the kept lex, where its price
/// and the route's can come in under the walk. Otherwise the regions are lexed
/// from restart points, which a first scan does only for a costly engine.
pub(crate) fn scan_priced(pattern: &Pattern, read: &Read<'_, '_>, windows: bool) -> Option<Vec<Span>> {
    let needs = Needs::of(pattern)?;
    let input = read.bytes();
    let walk = walk_of(pattern, &needs);
    let kept_tokens = match &needs.engine {
        Engine::Single(_) => read.kept_parts().map(|parts| parts.iter().map(|part| part.kinds.len()).sum::<usize>()),
        Engine::Set => read.kept_significant_tokens(),
    };
    let held = match kept_tokens {
        Some(_) => Held::Lex,
        None if read.kept_present().is_some() || read.kept_scan_tokens().is_some() => Held::Readings,
        None => Held::Nothing,
    };
    if held == Held::Nothing && matches!(walk, Walk::Kind | Walk::Literal) {
        return None;
    }
    let tokens = kept_tokens.unwrap_or(0);
    if held == Held::Lex
        && read.kept_scan_tokens().is_none()
        && !needs.required.is_empty()
        && crate::engine::token_reading_costs_less(walk, input.len(), tokens, windows)
    {
        let reading = match (read.kept_parts(), read.kept_tokens()) {
            (Some(parts), _) => crate::lattice::tokens::scan_reading_of_parts(input, parts),
            (None, Some(every)) => crate::lattice::tokens::scan_reading_of_tokens(input, every),
            (None, None) => unreachable!("a lex is kept here"),
        };
        read.keep_scan_tokens(reading);
        crate::trace::rung("scan", "the scan's token reading, read out of the kept lex", input.len());
    }
    // The most chunks the route can lex or read around and still cost less: the
    // search for them stops past that many, and the route declines.
    let most = crate::engine::chunk_route_most_chunks(held, walk, input.len(), tokens, windows)?;
    let most = most.min(input.len().div_ceil(CHUNK) as u64) as usize;
    let anchors = anchors(&needs, read, most)?;
    if anchors.is_empty() {
        crate::trace::rung("scan", "the chunks' readings hold nothing every match needs", input.len());
        return Some(Vec::new());
    }
    scan_anchored(pattern, &needs, read, &anchors, held == Held::Lex)
}

/// The matches of `pattern` through `read` by the chunk route, ahead of the search
/// of the whole input for what the pattern requires, where readings are kept and
/// the route's prices say it costs less than that search; `None` where they do not,
/// the pattern requires no literal that a search would look for, or the route does
/// not take the pattern. It makes no reading, since a whole-input pass to make one
/// costs more than the search it would save.
pub(crate) fn scan_ahead_of_the_search(pattern: &Pattern, read: &Read<'_, '_>) -> Option<Vec<Span>> {
    read.kept_present()?;
    if crate::prefilter::required_literal_count(pattern) == 0 {
        return None;
    }
    let needs = Needs::of(pattern)?;
    let held = match &needs.engine {
        Engine::Single(_) if read.kept_parts().is_some() => Held::Lex,
        Engine::Set if read.kept_tokens().is_some() => Held::Lex,
        Engine::Single(_) | Engine::Set => {
            read.kept_restarts()?;
            Held::Readings
        }
    };
    let input = read.bytes();
    let most = crate::engine::chunks_ahead_of_the_search(held, walk_of(pattern, &needs), input.len())?;
    let most = most.min(input.len().div_ceil(CHUNK) as u64) as usize;
    let anchors = anchors(&needs, read, most)?;
    if anchors.is_empty() {
        crate::trace::rung("scan", "the chunks' readings hold nothing every match needs", input.len());
        return Some(Vec::new());
    }
    scan_anchored(pattern, &needs, read, &anchors, held == Held::Lex)
}

/// What `read`'s lattice keeps that a scan by `pattern` reads, as the route table
/// keeps its times apart by: the lex the pattern's engine reads, else a reading the
/// chunks read. `None` where it keeps neither, which is a first scan.
#[doc(hidden)]
#[must_use]
pub fn scan_held(pattern: &Pattern, read: &Read<'_, '_>) -> Option<crate::route_table::ScanHeld> {
    use crate::route_table::ScanHeld;
    let lex = match (read.kept_parts().is_some(), read.kept_tokens().is_some()) {
        (true, true) => true,
        (false, false) => false,
        (parts, _tokens) => crate::nfa::compile_pattern(pattern).is_some() == parts,
    };
    if lex {
        return Some(ScanHeld::Lex);
    }
    (read.kept_present().is_some() || read.kept_scan_tokens().is_some()).then_some(ScanHeld::Readings)
}

/// How many chunks of `input` the route would lex around and how many it has,
/// for a measurement that reports what a row covered. `None` where the route
/// does not take the pattern or the readings name nothing.
#[doc(hidden)]
#[must_use]
pub fn chunks_kept(pattern: &Pattern, input: &Input<'_>) -> Option<(usize, usize)> {
    let needs = Needs::of(pattern)?;
    let read = input.read();
    let kept = anchors(&needs, &read, usize::MAX)?;
    Some((kept.len(), read.bytes().len().div_ceil(CHUNK)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lattice::memory::{Accountant, Memory};
    use std::sync::Arc;

    /// Lines of prose with a few lines of mail, numbers, code and a rare word
    /// among them, `lines` of them from `seed`, so most chunks hold none of the
    /// rare tokens and a few hold several, some across a chunk's edge.
    fn text(lines: usize, seed: u64) -> Vec<u8> {
        let words = ["the", "whale", "ship", "sea", "Ahab", "white", "and", "of", "a", "to"];
        let mut state = seed;
        let mut next = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            state >> 33
        };
        let mut out = String::new();
        for line in 0..lines {
            let kind = next() % 97;
            match kind {
                0 => out.push_str(&format!("write to amy{line}@example.com or bob@x.org now\n")),
                1 => out.push_str(&format!("let x_{line} = \"a string, with (brackets) and 42\" ; [{line}]\n")),
                2 => out.push_str(&format!("costs {} and {}.{} at 10.0.{}.1 today\n", line % 1000, line % 7, line % 3, line % 250)),
                3 => out.push_str("the narwhal surfaced\n"),
                _ => {
                    let count = 3 + next() % 12;
                    for k in 0..count {
                        if k > 0 {
                            out.push(' ');
                        }
                        out.push_str(words[(next() % words.len() as u64) as usize]);
                    }
                    out.push('\n');
                }
            }
        }
        out.into_bytes()
    }

    /// The patterns the route is asked: kinds, literals, a case-folded literal,
    /// a run, an alternation, a lookahead over a window, a balanced group,
    /// captures read back, and edit-distance groups, one with nothing every
    /// match needs and one beside a literal.
    const PATTERNS: [&str; 18] = [
        r"\E",
        r"\E \W",
        r"\W \E",
        "\"narwhal\" \\W",
        "\\W \"narwhal\"",
        "(?orbit:case \"AHAB\") \\W",
        "(?orbit:case \"narwhal\")",
        r"\N \W",
        r"\N{2,3}",
        "(\"narwhal\")|(\\E)",
        r"\I",
        "\\E ~>3(\\W)",
        r"\B(\W+)",
        r"\E:a \W:b \W:c \W:d =b",
        r"\W:a \W:b \W:c \W:d =a",
        r"(\W \E \W)~1",
        "\"narwhal\" (\\W \\W \\W)~1",
        r"\W{2,4} \E",
    ];

    /// A fresh input under a large memory limit of its own.
    fn input<'b>(bytes: &'b [u8], here: &'static Accountant) -> Input<'b> {
        Input::with(bytes, Arc::new(crate::lattice::Lattice::new_in(here)))
    }

    /// Every pattern the route takes, over inputs of several sizes, finds what a
    /// scan of the bytes finds: its regions lexed from restart points, read out of
    /// the kept lex, and with the scan's token reading kept or not.
    #[test]
    fn the_route_finds_what_a_scan_of_the_bytes_finds() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 32));
        let mut taken = 0;
        for (lines, seed) in [(40, 1), (900, 2), (6_000, 3), (30_000, 4)] {
            let bytes = text(lines, seed);
            for source in PATTERNS {
                let pattern = crate::parse(source).expect(source);
                let want = crate::scan(&pattern, &bytes);
                let fresh = input(&bytes, &HERE);
                if let Some(found) = scan_chunks(&pattern, &fresh, TokensFrom::Lexed, 1000) {
                    assert_eq!(found, want, "{source} over {lines} lines: lexed, from the byte cuts");
                    taken += 1;
                }
                let read = fresh.read();
                let _made = read.scan_tokens();
                drop(read);
                if let Some(found) = scan_chunks(&pattern, &fresh, TokensFrom::Lexed, 1000) {
                    assert_eq!(found, want, "{source} over {lines} lines: lexed, with the token reading");
                    taken += 1;
                }
                assert_eq!(crate::scan_in(&pattern, &fresh), want, "{source} over {lines} lines: a scan of the input");
                if let Some(found) = scan_chunks(&pattern, &fresh, TokensFrom::Kept, 1000) {
                    assert_eq!(found, want, "{source} over {lines} lines: read out of the kept lex");
                    taken += 1;
                }
            }
        }
        assert!(taken > 100, "the route took only {taken} of the cases, so it tested little");
    }

    /// Through `scan_in`, the chunk route runs where its prices say, with the
    /// lex kept and with only readings kept, and every scan finds what a scan of
    /// the bytes finds. With the lex kept and no token reading, a costly scan
    /// makes the reading out of the kept lex. With only readings kept, a scan that
    /// takes the route lexes its regions from restart points.
    #[test]
    fn a_scan_through_an_input_takes_the_chunk_route_where_its_prices_say() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 32));
        let bytes = text(40_000, 21);
        let parse = |source: &str| crate::parse(source).expect(source);
        let lexed = input(&bytes, &HERE);
        let word = parse(r"\W");
        assert_eq!(crate::scan_in(&word, &lexed), crate::scan(&word, &bytes));
        assert!(lexed.read().kept_parts().is_some(), "the first scan kept its lex");
        assert!(lexed.lattice().kept().scan_tokens().is_none());
        let costly = parse("(?orbit:case \"narwhal\") \\W");
        assert_eq!(crate::scan_in(&costly, &lexed), crate::scan(&costly, &bytes));
        assert!(lexed.lattice().kept().scan_tokens().is_some(), "made out of the kept lex on its first need");
        for source in PATTERNS.into_iter().chain([r"\U", r"\U \W"]) {
            let pattern = parse(source);
            assert_eq!(crate::scan_in(&pattern, &lexed), crate::scan(&pattern, &bytes), "{source}, the lex kept");
        }
        // A limit that holds the readings and not the lex.
        static SMALL: Accountant = Accountant::new(false);
        SMALL.set(Memory::Bytes(bytes.len() as u64));
        let readings = input(&bytes, &SMALL);
        let read = readings.read();
        assert!(read.present().chunks() > 0 && read.scan_tokens().chunks() > 0);
        drop(read);
        for source in PATTERNS.into_iter().chain([r"\U", r"\U \W"]) {
            let pattern = parse(source);
            assert_eq!(crate::scan_in(&pattern, &readings), crate::scan(&pattern, &bytes), "{source}, readings kept");
        }
        assert!(readings.read().kept_parts().is_none(), "the lex does not fit the limit");
        assert!(readings.lattice().kept().restarts().is_some(), "a scan lexed its regions from restart points");
    }

    /// With readings kept and a file large enough, the chunk route answers ahead
    /// of the search of the whole input for a literal, and finds what a scan of the
    /// bytes finds. On a first scan or a small file the search keeps its turn.
    #[test]
    fn the_chunk_route_goes_ahead_of_the_search_only_where_its_price_is_lower() {
        use crate::engine::chunks_ahead_of_the_search;
        const MEGABYTE: usize = 1 << 20;
        assert_eq!(chunks_ahead_of_the_search(Held::Nothing, Walk::Literal, 16 * MEGABYTE), None, "a first scan");
        assert_eq!(chunks_ahead_of_the_search(Held::Lex, Walk::Literal, MEGABYTE), None, "the search costs less on a small file");
        let large = chunks_ahead_of_the_search(Held::Lex, Walk::Literal, 16 * MEGABYTE).expect("the route can cost less on a large file");
        assert!(large > 100, "room for {large} chunks at 16 MB");
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 34));
        // The only `q`s are in the last line, which holds the letters of the literal
        // apart, so the byte values keep one chunk or two and rule out no fewer, and
        // the literal is absent, so a search would read every byte.
        let mut bytes = text(450_000, 31);
        assert!(bytes.len() > 8 * MEGABYTE, "{} bytes", bytes.len());
        assert!(!bytes.contains(&b'q'), "the words hold no q");
        bytes.extend_from_slice(b"quiz vow zap\n");
        let parse = |source: &str| crate::parse(source).expect(source);
        let held = input(&bytes, &HERE);
        let read = held.read();
        assert!(read.present().chunks() > 0 && read.restarts().chunks() > 0);
        drop(read);
        let word = parse(r"\W");
        assert_eq!(crate::scan_in(&word, &held), crate::scan(&word, &bytes));
        assert!(held.read().kept_parts().is_some(), "the lex is kept");
        let absent = parse("\"qzv\" \\W");
        let read = held.read();
        assert!(!kept_readings_rule_out(&absent, &read), "the readings alone do not settle it");
        let ahead = scan_ahead_of_the_search(&absent, &read).expect("the route answers ahead of the search");
        assert_eq!(ahead, crate::scan(&absent, &bytes), "ahead of the search");
        assert!(ahead.is_empty(), "the literal is absent");
        drop(read);
        for source in ["\"narwhal\" \\W", "\"the\" \\W", "\"whale\" \\W", r"\E", r"\E \W", "\"narwhal\" (\\W \\W \\W)~1"] {
            let pattern = parse(source);
            assert_eq!(crate::scan_in(&pattern, &held), crate::scan(&pattern, &bytes), "{source}, through the input");
        }
        // Nothing kept: no reading is made for this turn.
        let fresh = input(&bytes, &HERE);
        assert_eq!(scan_ahead_of_the_search(&absent, &fresh.read()), None, "no readings kept");
        assert!(fresh.lattice().kept().present().is_none(), "and none was made");
        // A pattern that requires no literal has no search to go ahead of.
        assert_eq!(scan_ahead_of_the_search(&parse(r"\W \N"), &held.read()), None);
    }

    /// The kept readings rule a pattern out only where nothing it needs can be in
    /// any chunk, an unbounded one too, and with nothing kept they rule nothing
    /// out.
    #[test]
    fn the_kept_readings_rule_a_pattern_out_only_where_nothing_it_needs_can_be() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 32));
        let bytes = text(5_000, 3);
        let parse = |source: &str| crate::parse(source).expect(source);
        let fresh = input(&bytes, &HERE);
        let read = fresh.read();
        assert!(!kept_readings_rule_out(&parse(r"\U"), &read), "nothing kept, nothing ruled out");
        assert!(read.present().chunks() > 0 && read.scan_tokens().chunks() > 0);
        for (source, absent) in [
            (r"\U", true),
            (r"\U \W", true),
            (r"\W+ \U", true),
            ("\"zqxjv\" \\W", true),
            (r"\E", false),
            ("(?orbit:case \"NARWHAL\")", false),
            (r"\W \W", false),
            (r"\W+", false),
        ] {
            let pattern = parse(source);
            assert_eq!(kept_readings_rule_out(&pattern, &read), absent, "{source}");
            assert_eq!(crate::scan(&pattern, &bytes).is_empty(), absent, "{source} over the bytes");
        }
    }

    /// A pattern the route cannot read a bound or a need from is handed back
    /// rather than answered wrongly.
    #[test]
    fn the_route_hands_back_what_it_cannot_bound() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 32));
        let bytes = text(2_000, 9);
        let fresh = input(&bytes, &HERE);
        for source in [r"\W+ \N", r"\B(\W+)", r"^ \W", "\\W ~\"narwhal\"", r"\W", r"@seam \W"] {
            let pattern = crate::parse(source).expect(source);
            let route = scan_chunks(&pattern, &fresh, TokensFrom::Lexed, 1000);
            assert!(route.is_none() || route == Some(crate::scan(&pattern, &bytes)), "{source}");
        }
        let unbounded = crate::parse(r"\W+ \E").expect("parses");
        assert!(scan_chunks(&unbounded, &fresh, TokensFrom::Lexed, 1000).is_none(), "an unbounded match is handed back");
        let everywhere = crate::parse(r"\W \W").expect("parses");
        assert!(scan_chunks(&everywhere, &fresh, TokensFrom::Lexed, 1000).is_none(), "nothing to rule a chunk out by");
    }

    /// Matches on both sides of chunk edges, from a token that starts in one
    /// chunk and ends in the next, at every offset of the edge, are found.
    #[test]
    fn matches_across_chunk_edges_are_found() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 32));
        let filler = "and the sea of the ship to a white whale\n";
        for shift in 0..48 {
            let mut text = String::new();
            for edge in 1..6 {
                while text.len() + shift + 20 < edge * CHUNK {
                    text.push_str(filler);
                }
                text.push_str(&" ".repeat(shift % 7));
                text.push_str("see amy@example.com x narwhal y x and narwhal z bob@x.org\n");
            }
            text.push_str(filler);
            let bytes = text.into_bytes();
            for source in [r"\E", r"\W \E", r"\E \W", r"\W{2,3} \E \W", "\"narwhal\" \\W \\E", r"\E (\W \W)~1", r"\E:a \W:b \W:c \W:d =b"] {
                let pattern = crate::parse(source).expect(source);
                let want = crate::scan(&pattern, &bytes);
                assert!(!want.is_empty(), "{source} matches");
                let fresh = input(&bytes, &HERE);
                let found = scan_chunks(&pattern, &fresh, TokensFrom::Lexed, 1000).expect(source);
                assert_eq!(found, want, "{source} at shift {shift}");
            }
        }
    }

    /// A literal cut by a chunk's edge, whose last bytes the chunk before the
    /// edge does not hold, is found at every place the edge cuts it.
    #[test]
    fn a_literal_cut_by_a_chunk_edge_is_found() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 32));
        // No `q`, `x`, `z` or `j` in the words around the literal.
        let filler = "and the sea of the ship to a white whale\n";
        for cut in 1..4 {
            let mut text = String::new();
            // Edges far enough apart that no region around one reaches another.
            for edge in [2, 5, 8, 11] {
                while text.len() + filler.len() < edge * CHUNK - cut {
                    text.push_str(filler);
                }
                text.push_str(&" ".repeat(edge * CHUNK - cut - text.len()));
                text.push_str("zqxj sea\n");
            }
            text.push_str(filler);
            let bytes = text.into_bytes();
            let pattern = crate::parse("\"zqxj\" \\W").expect("parses");
            let want = crate::scan(&pattern, &bytes);
            assert_eq!(want.len(), 4, "the literal before each of four edges, cut {cut} bytes in");
            let fresh = input(&bytes, &HERE);
            assert_eq!(scan_chunks(&pattern, &fresh, TokensFrom::Lexed, 1000), Some(want), "cut {cut} bytes in");
        }
    }

    /// Where the readings show that nothing a match needs is anywhere, the route
    /// answers with no match and lexes nothing.
    #[test]
    fn nothing_needed_anywhere_is_no_match() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 32));
        let bytes = b"plain words only\n".repeat(5_000);
        let fresh = input(&bytes, &HERE);
        let pattern = crate::parse(r"\E \W").expect("parses");
        assert_eq!(scan_chunks(&pattern, &fresh, TokensFrom::Lexed, 1000), Some(Vec::new()));
        assert!(fresh.lattice().kept().restarts().is_none(), "no region, so no restart point was needed");
    }
}
