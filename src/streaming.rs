//! Streaming scan: feed the input in chunks and recover exactly the
//! matches a whole-input scan would produce.
//!
//! The contract is metamorphic: for any pattern and any way of cutting
//! the input into chunks, the streaming result equals
//! [`crate::scan`] on the concatenation. The scanner reaches that by
//! committing only what cannot change once committed.
//!
//! ## What can and cannot be committed early
//!
//! A match commits early only when no later byte can affect it. Two
//! things make a match depend on later bytes:
//!
//! - a quantifier or balanced group whose match could extend past the
//!   chunk seam (`.*`, `\B(...)`), and
//! - a content guard `~"lit"`, whose forward window can be satisfied by
//!   a literal that has not arrived yet.
//!
//! So the scanner commits a prefix only up to a boundary where no token
//! and no match straddles the cut, and it commits nothing early at all
//! while the pattern carries a guard (the guard's forward dependence is
//! unbounded). Whatever cannot be committed is retained and re-scanned
//! when the next chunk arrives; `finish` scans the final remainder. The
//! retained buffer is bounded by the longest unbroken run between safe
//! boundaries, not by the whole input, except for guarded or
//! boundary-spanning patterns, which retain until `finish` by
//! necessity, not by shortcut.
//!
//! ## A raw search
//!
//! A raw search reads bytes rather than tokens, and its own program shows
//! where no match crosses: [`crate::byte_search::RawRegex::advance`] runs
//! every thread at once and records the last point where no thread begun
//! before it is still alive, a thread on the set engine counting as alive at
//! every byte it looked at. Every match that starts before that point is
//! final, and the buffer keeps only the few bytes before it that a search
//! resuming there reads back, and for a lookbehind the bytes it reaches.
//!
//! ## A span of bytes in a token pattern
//!
//! A `\{bytes:...}` atom joins the two: its reading is a raw search from one
//! token's edge to another's, so no count of tokens bounds it and no thread list
//! over tokens sees it. Each attempt says for itself whether it is final: it is
//! open where a span's threads asked for a byte that has not arrived or a reading
//! asked for a token that has not. Every attempt before the first open one is
//! final, which `crate::engine::settled_matches` walks to.
//!
//! ## Members that settle apart
//!
//! A set holding a raw search or a span cannot commit under one window, since a
//! raw member has no token bound and a span's attempts answer for nothing but
//! themselves. So each member keeps its own selection, as a whole scan of the set
//! does, and says how far it is final; a match commits once every member has
//! settled past its start, so the matches leave in the order a whole scan gives.

use crate::ast::Pattern;
use crate::engine::Span;
use crate::pattern_set::PatternSet;
use crate::token::Token;

/// What a stream scans: one pattern, or a set whose every match carries
/// its member.
enum Source {
    One(Pattern),
    Set(Box<PatternSet>),
}

impl Source {
    /// The pattern a stream's member `i` runs.
    fn member(&self, i: usize) -> &Pattern {
        match self {
            Source::One(pattern) => pattern,
            Source::Set(set) => &set.patterns()[i],
        }
    }
}

/// What a stream over a raw search carries from one push to the next: the
/// search, how far its read for the last point no match crosses has reached,
/// and where the last committed match ended, in absolute offsets.
struct RawStream {
    regex: std::sync::Arc<crate::byte_search::RawRegex>,
    state: crate::byte_search::StreamState,
    last_end: Option<usize>,
}

/// How many bytes before a raw search's cut the buffer keeps for a search
/// that resumes there: the character that ends at the cut, which `\b` reads,
/// and the bytes that show whether the cut is inside a character. A pattern
/// with a lookbehind keeps its reach besides.
const RAW_CONTEXT: usize = 4;

/// How a member of a stream says how far its matches are final.
enum Settling {
    /// A raw search, whose own program shows where no match crosses.
    Raw(RawStream),
    /// A pattern holding a `\{bytes:...}` atom, each attempt of which says
    /// whether it is final.
    Attempts,
    /// A pattern whose match spans at most this many tokens: a match is final
    /// once the decided bytes hold that many from its start.
    Bounded(usize),
    /// A pattern whose match has no bounded length, where the walk's thread
    /// list shows the earliest attempt still running.
    Walked,
}

/// The lex a member of a set naming library kinds reads, which the lex the
/// other members share does not hold: under the set's shapes and those kinds.
struct OwnLex {
    /// The member it is for.
    member: usize,
    shapes: crate::custom::ShapeSet,
    /// Its tokens over the retained buffer, at the buffer's offsets, as the
    /// last push took them.
    toks: Vec<Token>,
}

/// One pattern of a stream whose members settle apart. Its selection is its own,
/// as it is in a whole scan of a set, so its matches and where it has reached
/// owe nothing to the other members.
struct Member {
    settling: Settling,
    /// How many bytes before a position it reads by a lookbehind.
    back: usize,
    /// The absolute offset its selection goes on from.
    resume: usize,
    /// The absolute offset before which it has found every match that starts.
    through: usize,
    /// Its matches no later byte can change, ascending, in absolute offsets,
    /// until every member has settled past their starts.
    found: Vec<Span>,
}

impl Member {
    /// `pattern` as a member of a stream, or `None` where no match of it is
    /// final before the stream ends.
    fn of(pattern: &Pattern) -> Option<Member> {
        let settling = if let Pattern::Raw(r) = pattern {
            Settling::Raw(RawStream { regex: r.shared(), state: crate::byte_search::StreamState::default(), last_end: None })
        } else if pattern.settles_by_its_attempts() {
            Settling::Attempts
        } else if pattern.depends_on_more_than_its_lines() {
            return None;
        } else if let Some(limit) = pattern.tokens_read() {
            Settling::Bounded(limit)
        } else if settles(pattern, None) {
            Settling::Walked
        } else {
            return None;
        };
        Some(Member { settling, back: pattern.reaches_back(), resume: 0, through: 0, found: Vec::new() })
    }

    /// Whether it reads tokens, and so moves only as the decided bytes do.
    fn reads_tokens(&self) -> bool {
        !matches!(self.settling, Settling::Raw(_))
    }

    /// Read a raw search on over `buf`, whose first byte is at `base`, as far
    /// as bytes still to come cannot change, and find every match that starts
    /// before the last point no match crosses, and every match past it the
    /// search shows settled.
    fn settle_raw(&mut self, buf: &[u8], base: usize) {
        let Settling::Raw(raw) = &mut self.settling else { return };
        loop {
            raw.regex.advance(buf, &mut raw.state);
            let cut = raw.state.cut();
            let from = self.resume.saturating_sub(base);
            // No match starts between the resume point and a cut at or before
            // it, so the search runs only once the cut has moved past it.
            if cut > from {
                let last_end = raw.last_end.and_then(|e| e.checked_sub(base));
                for m in raw.regex.matches_from(buf, from, last_end) {
                    if m.start >= cut {
                        break;
                    }
                    self.found.push(placed(m.start, m.end, base));
                    raw.last_end = Some(base + m.end);
                }
            }
            self.resume = self.resume.max(base + cut);
            // A thread that holds the cut back can be one ranked below a match
            // already found, as a lazy span's is once the span has ended. Each
            // match the search shows settled commits, and the reading begins
            // again once, at the last one's end, so the cut can pass it.
            let mut at = self.resume.saturating_sub(base);
            let mut last_end = raw.last_end.and_then(|e| e.checked_sub(base));
            let mut settled = false;
            while let Some(m) = raw.regex.next_settled_match(buf, &mut at, &mut last_end) {
                self.found.push(placed(m.start, m.end, base));
                raw.last_end = Some(base + m.end);
                self.resume = base + m.end;
                settled = true;
            }
            if !settled {
                break;
            }
            raw.state = crate::byte_search::StreamState::begun_at(self.resume - base);
        }
        self.through = self.resume;
    }

    /// Find the matches of `pattern` the decided bytes settle: `buf`, whose
    /// first byte is at `base`, up to `decided`, a boundary no token crosses,
    /// and `toks`, a lex of the whole of `buf`. `routed` says a route over the
    /// bytes reads them as this lex does.
    fn settle_tokens(&mut self, pattern: &Pattern, buf: &[u8], toks: &[Token], base: usize, decided: usize, routed: bool) {
        let from = self.resume.saturating_sub(base);
        let settled = &toks[..toks.partition_point(|t| t.end() <= decided)];
        let prefix = &buf[..decided];
        let (spans, through) = match self.settling {
            Settling::Raw(_) => return,
            Settling::Attempts => crate::engine::settled_matches(pattern, prefix, settled, from),
            Settling::Bounded(limit) => {
                let before = if limit == 0 {
                    decided
                } else {
                    settled.iter().rev().filter(|t| t.is_significant()).nth(limit - 1).map_or(from, |t| t.start() + 1)
                };
                final_among(matches_from(pattern, buf, toks, from, routed), before, decided)
            }
            Settling::Walked => {
                let before = crate::nfa::earliest_unsettled(pattern, prefix, settled).flatten().unwrap_or(decided);
                final_among(matches_from(pattern, prefix, settled, from, routed), before, decided)
            }
        };
        self.found.extend(spans.into_iter().map(|s| shifted(s, base)));
        self.resume = base + through.max(from);
        self.through = self.resume;
    }
}

/// A streaming scanner over one compiled pattern, or over a set.
pub struct StreamScanner {
    source: Source,
    /// The members of a stream that settle apart: a raw search, a pattern
    /// holding a `\{bytes:...}` atom, and every member of a set holding either.
    /// `None` for a stream that commits under one window.
    members: Option<Vec<Member>>,
    /// How far the members that read tokens have read, in absolute offsets.
    decided: usize,
    /// Unfinalized bytes: everything from `base` to the current end.
    buf: Vec<u8>,
    /// Absolute offset of `buf[0]` in the whole input.
    base: usize,
    /// Matches already committed, in absolute offsets, each with the set
    /// member that made it, `0` for a stream over one pattern.
    out: Vec<(usize, Span)>,
    /// Whether the pattern depends on input beyond the lines its match spans,
    /// which forbids any early commit and means the whole input must be
    /// buffered. Every cut is just after a newline or, where the stream reads
    /// the whole input's blob runs, at the end of a settled token where a line
    /// anchor reads over the buffer what it reads over the whole input
    /// ([`Self::lead`], [`Self::reads_line_end`]). See
    /// [`Pattern::depends_on_more_than_its_lines`].
    defers_commit: bool,
    /// The most bytes retained at once so far.
    peak: usize,
    /// Whether the buffer's end is a boundary when it ends a line. The only
    /// token that could span such a cut is a run of whitespace, so it is
    /// unless the pattern reads whitespace itself.
    tail: bool,
    /// The most tokens deciding a match can read, for a pattern whose length
    /// is bounded: such a match commits once the decided prefix holds that
    /// many tokens past its start, and only the last tokens of the prefix
    /// can still begin one that reaches past it.
    span_limit: Option<usize>,
    /// The absolute end of the last committed match, so a scan of the retained
    /// buffer that resumes there never finds a committed match twice where the
    /// buffer keeps its bytes for the lexer's sake; for members that settle
    /// apart, the offset every match that starts before has committed.
    committed_through: usize,
    /// The shapes the retained buffer is lexed under, which for one pattern
    /// are the shapes its own scan would build: holding them here is what
    /// lets a push lex once and hand the tokens to the scan rather than have
    /// it lex the same bytes again. For a set, the set's declared shapes,
    /// which the lex every member but one naming library kinds reads; those
    /// read their own ([`Self::own_lexes`]).
    shapes: crate::custom::ShapeSet,
    /// The lexes beside the shared one that the members of a set naming
    /// library kinds read, one each, taken with the shared one at every push
    /// so a match is counted in the lex its own member reads. Empty for one
    /// pattern.
    own_lexes: Vec<OwnLex>,
    /// The shapes a caller declared for one pattern, or a set whose members
    /// settle apart declares, without the library's, which the scan at the
    /// stream's end is handed as a whole-input scan under them would be.
    declared: crate::custom::ShapeSet,
    /// The lexer's buffers, held from one push to the next so their pages stay
    /// mapped and the token vector is not rebuilt per chunk.
    lex_ws: crate::parallel_lex::TokenWorkspace,
    /// Every offset in the retained buffer where a cut may be, ascending, from
    /// the one scan a push runs over it. Held rather than rebuilt for the same
    /// reason the token buffer is.
    bounds: Vec<usize>,
    /// The whole input's blob runs over the bytes pushed so far, in the
    /// input's offsets, where the input is whole before the stream reads it
    /// and its runs are handed over ahead of each push ([`BlobsAhead`]). With
    /// them the retained buffer lexes as the whole input's lex reads it from
    /// any token boundary, so a push can also cut inside a line, at the end of
    /// a token no later byte can change ([`crate::lexer::settled_count`]).
    /// `None` for a stream that reads its input only as it comes, which cuts
    /// after a newline alone.
    whole_blobs: Option<Vec<(usize, usize)>>,
    /// The input offset of this stream's offset zero, which a rebase moves.
    whole_origin: usize,
    /// How many of the buffer's first bytes come before its first token: the
    /// byte before a cut inside a line, kept where the pattern reads a line's
    /// start, so that a walk back from a token after the cut stops there as it
    /// does over the whole input rather than taking the buffer's start for a
    /// line's. The buffer is lexed from here on. Zero at the stream's start
    /// and after a cut at a line.
    lead: usize,
    /// Whether the pattern reads a line's start, which walks back from a
    /// token over whitespace: a cut inside a line is then taken only where the
    /// byte before it is not whitespace, and that byte is kept ([`Self::lead`]).
    reads_line_start: bool,
    /// Whether the pattern reads a line's end, which walks on from a token over
    /// whitespace: a cut inside a line is then taken only where a newline or a
    /// byte that is not whitespace follows it in the buffer, which ends that
    /// walk before the bytes still to come.
    reads_line_end: bool,
}

impl StreamScanner {
    /// Begin a streaming scan for `pattern`.
    #[must_use]
    pub fn new(pattern: Pattern) -> Self {
        Self::with_shapes(pattern, crate::custom::ShapeSet::new())
    }

    /// Begin a streaming scan for `pattern` under the shapes and kinds
    /// `shapes` declares, which decide token boundaries as they do for
    /// [`crate::scan_with_shapes`]: the stream finds the matches that scan
    /// finds over the whole input.
    #[must_use]
    pub fn with_shapes(pattern: Pattern, shapes: crate::custom::ShapeSet) -> Self {
        // A raw search and a pattern holding a span decide for themselves where
        // their matches are final.
        let members = if matches!(pattern, Pattern::Raw(_)) || pattern.settles_by_its_attempts() {
            Member::of(&pattern).map(|member| vec![member])
        } else {
            None
        };
        let span_limit = pattern.tokens_read();
        let defers_commit = members.is_none() && (pattern.depends_on_more_than_its_lines() || !settles(&pattern, span_limit));
        let tail = !pattern.reads_whitespace();
        let mut scanner = Self::over(Source::One(pattern), defers_commit, tail, span_limit);
        scanner.members = members;
        if !shapes.is_empty() {
            if let Source::One(pattern) = &scanner.source {
                scanner.shapes = shapes.with_library_shapes(&pattern.library_kinds());
            }
            scanner.declared = shapes;
        }
        scanner
    }

    /// Begin a streaming scan for every member of `set` at once, each match
    /// tagged with its member. The members settle apart, each under its own
    /// selection over the lex it reads, as a whole scan of the set selects
    /// each member's matches, and a match commits once every member has
    /// settled past its start, so the matches leave in the order a whole scan
    /// gives them however the members' matches overlap. A line's end is no
    /// boundary where any member reads whitespace.
    ///
    /// Where one member settles nothing before the end, as one depending on
    /// the whole input does, nothing commits before it.
    #[must_use]
    pub fn over_set(set: PatternSet) -> Self {
        let tail = !set.reads_whitespace();
        let members = (!set.patterns().is_empty())
            .then(|| set.patterns().iter().map(Member::of).collect::<Option<Vec<Member>>>())
            .flatten();
        if let Some(members) = members {
            let declared = set.shapes().clone();
            let mut scanner = Self::over(Source::Set(Box::new(set)), false, tail, None);
            scanner.members = Some(members);
            scanner.declared = declared;
            return scanner;
        }
        // One member that settles nothing before the end keeps every match
        // back until then, which one window over the set does by deferring;
        // an empty set has no member to settle, and one window over it lets
        // each push's bytes go.
        let span_limit = set.tokens_read();
        let defers_commit = set.depends_on_more_than_its_lines()
            || !set.patterns().iter().all(|p| settles(p, span_limit));
        Self::over(Source::Set(Box::new(set)), defers_commit, tail, span_limit)
    }

    fn over(source: Source, defers_commit: bool, tail: bool, span_limit: Option<usize>) -> Self {
        let (shapes, own_lexes) = match &source {
            Source::One(pattern) => {
                (crate::custom::ShapeSet::new().with_library_shapes(&pattern.library_kinds()), Vec::new())
            }
            Source::Set(set) => {
                let own = set
                    .patterns()
                    .iter()
                    .enumerate()
                    .filter_map(|(member, pattern)| {
                        let kinds = pattern.library_kinds();
                        (!kinds.is_empty()).then(|| OwnLex {
                            member,
                            shapes: set.shapes().with_library_shapes(&kinds),
                            toks: Vec::new(),
                        })
                    })
                    .collect();
                (set.shapes().clone(), own)
            }
        };
        Self {
            shapes,
            own_lexes,
            declared: crate::custom::ShapeSet::new(),
            lex_ws: crate::parallel_lex::TokenWorkspace::default(),
            bounds: Vec::new(),
            source,
            members: None,
            decided: 0,
            buf: Vec::new(),
            base: 0,
            out: Vec::new(),
            defers_commit,
            peak: 0,
            tail,
            span_limit,
            committed_through: 0,
            whole_blobs: None,
            whole_origin: 0,
            lead: 0,
            reads_line_start: false,
            reads_line_end: false,
        }
    }

    /// This stream reading the blob runs of the whole input it is pushed, which
    /// [`Self::add_whole_blobs`] hands it ahead of each push, in that input's
    /// offsets with the stream's offset zero at its start, so that it cuts
    /// inside a line as well as after a newline, where its members read
    /// tokens.
    #[must_use]
    pub(crate) fn reading_whole_blobs(mut self) -> Self {
        let holds = |kind: crate::ast::AnchorKind| match &self.source {
            Source::One(pattern) => pattern.holds_anchor(&kind),
            Source::Set(set) => set.patterns().iter().any(|pattern| pattern.holds_anchor(&kind)),
        };
        let (start, end) = (holds(crate::ast::AnchorKind::LineStart), holds(crate::ast::AnchorKind::LineEnd));
        self.reads_line_start = start;
        self.reads_line_end = end;
        self.whole_blobs = Some(Vec::new());
        self
    }

    /// Take `runs`, the whole input's blob runs through the bytes about to be
    /// pushed, in ascending order after the ones taken before. The runs that
    /// end before the retained buffer are let go. A stream not reading them
    /// keeps none.
    pub(crate) fn add_whole_blobs(&mut self, runs: &[(usize, usize)]) {
        let from = self.whole_origin + self.base;
        if let Some(table) = self.whole_blobs.as_mut() {
            table.retain(|&(_, end)| end > from);
            table.extend_from_slice(runs);
        }
    }

    /// The whole input's blob runs over the retained buffer from its first
    /// token on, in the offsets of the bytes lexed there, where the stream
    /// reads them.
    fn window_blobs(&self) -> Option<Vec<(usize, usize)>> {
        let blobs = self.whole_blobs.as_deref()?;
        let from = self.whole_origin + self.base + self.lead;
        let to = self.whole_origin + self.base + self.buf.len();
        let first = blobs.partition_point(|&(_, end)| end <= from);
        Some(
            blobs[first..]
                .iter()
                .take_while(|&&(start, _)| start < to)
                .map(|&(start, end)| (start.saturating_sub(from), end - from))
                .collect(),
        )
    }

    /// Whether a match can commit before the stream ends. A pattern that
    /// depends on the whole input retains everything until [`Self::finish`].
    #[must_use]
    pub fn commits_early(&self) -> bool {
        !self.defers_commit
    }

    /// The absolute offset of the first retained byte, where a character of
    /// the input begins: everything before it is committed, and no later byte
    /// can reach it.
    #[must_use]
    pub fn base(&self) -> usize {
        self.base
    }

    /// The absolute offset this stream is final up to: every match that
    /// starts before it has been committed, and no later byte can change
    /// anything before it. Members that settle apart keep a few bytes before
    /// this point for the searches that resume there, so it can be past
    /// [`Self::base`].
    #[must_use]
    pub fn settled(&self) -> usize {
        if self.members.is_some() { self.committed_through } else { self.base }
    }

    /// The bytes retained now.
    #[must_use]
    pub fn retained(&self) -> usize {
        self.buf.len()
    }

    /// Count this stream's offsets from its first retained byte rather than
    /// from where it began, and give how far they moved; a reader adds that
    /// to every offset reported after. A span's offsets reach four GiB, so a
    /// stream that runs longer, as a file followed for days can, is rebased
    /// as it goes. Every committed match must have been drained first, since
    /// those carry the offsets from before.
    ///
    /// # Panics
    ///
    /// A committed match has not been drained.
    pub fn rebase(&mut self) -> usize {
        assert!(self.out.is_empty(), "a stream is rebased only once its committed matches are drained");
        let by = self.base;
        self.base = 0;
        self.whole_origin += by;
        self.committed_through = self.committed_through.saturating_sub(by);
        self.decided = self.decided.saturating_sub(by);
        for member in self.members.iter_mut().flatten() {
            member.resume = member.resume.saturating_sub(by);
            member.through = member.through.saturating_sub(by);
            for span in &mut member.found {
                *span = placed(span.start() - by, span.end() - by, 0);
            }
            if let Settling::Raw(raw) = &mut member.settling {
                raw.last_end = raw.last_end.and_then(|e| e.checked_sub(by));
            }
        }
        by
    }

    /// The most bytes retained at once so far.
    #[must_use]
    pub fn peak_retained(&self) -> usize {
        self.peak
    }

    /// Feed the next chunk of input. Matches that can no longer change
    /// are committed; the rest is retained for the following chunk.
    ///
    /// # Panics
    ///
    /// Where a match committed ends past 4 GiB of input, past what a [`Span`]
    /// can address; a [`HeldStream`] gives offsets at any length.
    pub fn push(&mut self, chunk: &[u8]) {
        let taking = crate::trace::phase("streaming: taking the chunk in");
        self.buf.extend_from_slice(chunk);
        drop(taking);
        self.peak = self.peak.max(self.buf.len());
        if self.members.is_some() {
            self.commit_members();
            return;
        }
        if self.defers_commit {
            // A guard's forward window or a field's comma count reaches
            // outside the committable prefix, so no match is final until
            // `finish` sees the whole input.
            return;
        }
        match self.span_limit {
            Some(limit) => self.commit_bounded(limit),
            None => self.try_commit(),
        }
    }

    /// Commit for members that settle apart: each finds what it can, every
    /// match that starts before the least of what they have settled commits,
    /// and the bytes before that point go, except what a search resuming there
    /// reads back.
    ///
    /// Without the whole input's blob runs a cut is at a line, and a member
    /// reading tokens has nothing new to read until the decided bytes move,
    /// which is a line at a time, so a chunk short of a line costs it the scan
    /// for the boundary and no more. With them every push takes the lexes the
    /// members read, and the decided bytes run to the last cut, inside a line
    /// too, that every one of those lexes settles. A member keeps what it
    /// found and how far it settled for the push that moves the others past
    /// them.
    fn commit_members(&mut self) {
        let Some(members) = &self.members else { return };
        let _settling = crate::trace::phase("streaming: settling the members");
        let tokens = members.iter().any(Member::reads_tokens);
        let whole = tokens && self.whole_blobs.is_some();
        let end_held = tokens && scan_boundaries(&self.buf, &mut self.bounds);
        let counts = if whole { self.lex_retained() } else { Vec::new() };
        let decided = if !tokens {
            None
        } else if whole {
            let lexes = Self::lexes(&self.lex_ws.toks, &self.own_lexes);
            let settled: Vec<&[Token]> = lexes.iter().zip(&counts).map(|(toks, &n)| &toks[..n]).collect();
            cut_below(&self.buf, &self.bounds, end_held, &settled, self.buf.len(), self.tail, self.reads_line_start)
        } else {
            boundary_below(&self.buf, &self.bounds, end_held, self.buf.len(), self.tail)
        };
        let decided = decided.unwrap_or(0);
        let moved = self.base + decided > self.decided;
        if moved {
            self.decided = self.base + decided;
            if tokens && !whole {
                self.lex_retained();
            }
        }
        let Some(members) = &mut self.members else { return };
        for (i, member) in members.iter_mut().enumerate() {
            if !member.reads_tokens() {
                member.settle_raw(&self.buf, self.base);
            } else if moved {
                let own = self.own_lexes.iter().find(|own| own.member == i);
                let toks = own.map_or(self.lex_ws.toks.as_slice(), |own| own.toks.as_slice());
                // A route finds blobs in the buffer alone, so where the stream
                // reads the whole input's, the member walks its lex.
                let routed = !whole && own.is_none() && self.shapes.is_empty();
                member.settle_tokens(self.source.member(i), &self.buf, toks, self.base, decided, routed);
            }
        }
        let Some(least) = members.iter().map(|m| m.through).min() else { return };
        let mut ready: Vec<(usize, Span)> = Vec::new();
        for (i, member) in members.iter_mut().enumerate() {
            let settled = member.found.partition_point(|s| s.start() < least);
            ready.extend(member.found.drain(..settled).map(|s| (i, s)));
        }
        ready.sort_unstable_by_key(|&(i, s)| (s.start(), s.end(), i));
        self.out.append(&mut ready);
        self.committed_through = self.committed_through.max(least);
        let back = members.iter().map(|m| m.back).max().map_or(RAW_CONTEXT, |back| back.saturating_add(RAW_CONTEXT));
        let keep = least.saturating_sub(self.base).saturating_sub(back);
        // A lex from a boundary cuts as the whole input's does, and what `keep`
        // leaves means no position still to be read is the buffer's first byte,
        // which an assertion would take for the input's start.
        let cut = if !tokens {
            // The bytes kept begin with a whole character, so the characters
            // before them and those in them add up to the input's.
            Some(crate::encoding::char_start(&self.buf, keep))
        } else if whole {
            let lexes = Self::lexes(&self.lex_ws.toks, &self.own_lexes);
            let settled: Vec<&[Token]> = lexes.iter().zip(&counts).map(|(toks, &n)| &toks[..n]).collect();
            cut_below(&self.buf, &self.bounds, end_held, &settled, keep + 1, false, self.reads_line_start)
        } else {
            boundary_below(&self.buf, &self.bounds, end_held, keep + 1, false)
        };
        let drained = cut.map_or(0, |cut| self.drop_before(cut));
        for member in self.members.iter_mut().flatten() {
            if let Settling::Raw(raw) = &mut member.settling {
                raw.state.shift(drained);
            }
        }
    }

    /// The matches of the retained buffer from the last committed match on,
    /// each with its member.
    fn scan_retained(&self) -> Vec<(usize, Span)> {
        let from = self.committed_through.saturating_sub(self.base);
        match &self.source {
            Source::One(pattern) => {
                if let Some(blobs) = self.window_blobs() {
                    let toks = self.lex_window(&blobs, &self.shapes);
                    return crate::engine::scan_over_tokens_from(pattern, &self.buf, &toks, from)
                        .into_iter()
                        .map(|s| (0, s))
                        .collect();
                }
                crate::engine::scan_with_shapes_from(pattern, &self.buf, &self.declared, from)
                    .into_iter()
                    .map(|s| (0, s))
                    .collect()
            }
            Source::Set(set) => {
                let Some(blobs) = self.window_blobs() else {
                    return set.scan_from(&self.buf, from);
                };
                let shared = self.lex_window(&blobs, &self.shapes);
                let own_toks: Vec<Vec<Token>> = self.own_lexes.iter().map(|own| self.lex_window(&blobs, &own.shapes)).collect();
                let own: Vec<(usize, &[Token])> =
                    self.own_lexes.iter().zip(&own_toks).map(|(lex, toks)| (lex.member, toks.as_slice())).collect();
                set.scan_lent(&self.buf, from, crate::pattern_set::Lent::All { shared: &shared, own: &own, routes: false })
            }
        }
    }

    /// A lex of the retained buffer from its first token on under `shapes`,
    /// with `blobs`, the whole input's blob runs over those bytes, and its
    /// tokens at the buffer's offsets.
    fn lex_window(&self, blobs: &[(usize, usize)], shapes: &crate::custom::ShapeSet) -> Vec<Token> {
        let mut toks = Vec::new();
        crate::lexer::lex_into_with_blobs(&self.buf[self.lead..], blobs, shapes, &mut toks);
        moved_by(&mut toks, self.lead);
        toks
    }

    /// Lex `buf` under `shapes` into `ws`, which for one pattern is the lex its
    /// own scan would take, so the scan can be handed these rather than repeat
    /// them.
    ///
    /// Serial, into a buffer held from the last push, which is the pairing
    /// [`crate::lexer::lex_into`] documents: a held vector has its pages
    /// already and lexes in three quarters of the time, but holding one across
    /// dispatched work costs more than the fresh pages save, because writing it
    /// again invalidates its lines in every core's cache. A push lexes and then
    /// walks the buffer serially, so the held half applies and the dispatched
    /// half does not.
    ///
    /// A declared shape decides token boundaries `lex_into` does not read, so
    /// that case takes the shaped lexer and a fresh vector. Where the stream
    /// reads the whole input's blob runs, `blobs` holds them over the buffer
    /// and the lex reads them there.
    ///
    /// Takes the pieces rather than `self` so the buffer, the shapes and the
    /// workspace are borrowed apart.
    fn lex_retained_into(
        buf: &[u8],
        shapes: &crate::custom::ShapeSet,
        blobs: Option<&[(usize, usize)]>,
        ws: &mut crate::parallel_lex::TokenWorkspace,
    ) {
        if let Some(blobs) = blobs {
            crate::lexer::lex_into_with_blobs(buf, blobs, shapes, &mut ws.toks);
        } else if shapes.is_empty() {
            crate::lexer::lex_into(buf, &mut ws.toks);
        } else {
            let blobs = crate::lexer::blob_runs(buf);
            ws.toks = crate::lexer::lex_with_shapes(buf, &blobs, shapes, 0);
        }
    }

    /// Lex the retained buffer from its first token on: into the workspace
    /// under [`Self::shapes`], and into each of [`Self::own_lexes`] under its
    /// own, with the tokens at the buffer's offsets. Give, for each lex in
    /// that order, how many of its first tokens are settled: tokens no later
    /// byte can change, where the stream reads the whole input's blob runs,
    /// and none where it does not. Where the pattern reads a line's end, only
    /// those a newline or a byte that is not whitespace follows in the buffer,
    /// since a match ending at one of them reads its line's end from these
    /// bytes and not from those still to come.
    ///
    /// Both commit paths lex here, so the lex is timed under one name
    /// whichever of them ran it: a pattern whose match spans a bounded number
    /// of tokens never reaches [`Self::settled_through`], and an instrument on
    /// one path alone reports nothing for half the patterns.
    fn lex_retained(&mut self) -> Vec<usize> {
        let lexing = crate::trace::phase("streaming: lexing the retained buffer");
        let blobs = self.window_blobs();
        let lexed = &self.buf[self.lead..];
        Self::lex_retained_into(lexed, &self.shapes, blobs.as_deref(), &mut self.lex_ws);
        if !self.own_lexes.is_empty() {
            let own_runs = if blobs.is_none() { crate::lexer::blob_runs(lexed) } else { Vec::new() };
            for own in &mut self.own_lexes {
                match blobs.as_deref() {
                    Some(blobs) => crate::lexer::lex_into_with_blobs(lexed, blobs, &own.shapes, &mut own.toks),
                    None => own.toks = crate::lexer::lex_with_shapes(lexed, &own_runs, &own.shapes, 0),
                }
            }
        }
        drop(lexing);
        let Some(blobs) = blobs else { return vec![0; 1 + self.own_lexes.len()] };
        let mut settled = Vec::with_capacity(1 + self.own_lexes.len());
        settled.push(crate::lexer::settled_count(lexed, &self.lex_ws.toks, &blobs, &self.shapes));
        for own in &self.own_lexes {
            settled.push(crate::lexer::settled_count(lexed, &own.toks, &blobs, &own.shapes));
        }
        let lead = self.lead;
        moved_by(&mut self.lex_ws.toks, lead);
        for own in &mut self.own_lexes {
            moved_by(&mut own.toks, lead);
        }
        if self.reads_line_end {
            let open = open_tail(&self.buf);
            let ends = std::iter::once(&self.lex_ws.toks).chain(self.own_lexes.iter().map(|own| &own.toks));
            for (count, toks) in settled.iter_mut().zip(ends) {
                *count = (*count).min(toks.partition_point(|t| t.end() < open));
            }
        }
        settled
    }

    /// The lexes the last push took, `shared` first and then each of `own`,
    /// in the order [`Self::lex_retained`] counts them. Takes the two fields
    /// rather than `self`, so a caller adding to what the stream commits can
    /// hold them beside that.
    fn lexes<'a>(shared: &'a [Token], own: &'a [OwnLex]) -> Vec<&'a [Token]> {
        std::iter::once(shared).chain(own.iter().map(|own| own.toks.as_slice())).collect()
    }

    /// Which of [`Self::lexes`] the stream's member `member` reads: the
    /// shared one, at 0, unless it names library kinds and reads its own.
    fn lex_of(&self, member: usize) -> usize {
        self.own_lexes.iter().position(|own| own.member == member).map_or(0, |k| k + 1)
    }

    /// Drop the retained bytes before `cut`, which [`cut_below`] gave, and give
    /// how many went. Where the pattern reads a line's start and the cut is
    /// inside a line, the byte before the cut stays as the buffer's first
    /// ([`Self::lead`]).
    fn drop_before(&mut self, cut: usize) -> usize {
        if cut == 0 {
            return 0;
        }
        let lead = usize::from(self.reads_line_start && self.buf[cut - 1] != b'\n');
        self.buf.drain(..cut - lead);
        self.base += cut - lead;
        self.lead = lead;
        cut - lead
    }

    /// [`Self::scan_retained`] over the lexes of the buffer the last push took
    /// ([`Self::lexes`]), which are the ones the scan would have taken itself.
    ///
    /// [`Self::lex_retained`] lexes under the shapes one pattern's scan builds
    /// from its own library kinds, so the tokens agree for every such pattern.
    /// A set is lent every lex its members read and spends them a member at a
    /// time: the members sharing a lex under the set's shapes read the first,
    /// and each naming library kinds reads its own, since no single lex serves
    /// members that disagree.
    fn scan_retained_over(&self, lexes: &[&[Token]]) -> Vec<(usize, Span)> {
        let from = self.committed_through.saturating_sub(self.base);
        match &self.source {
            Source::One(pattern) => {
                // The routes over the retained buffer's own bytes, which answer
                // without walking its tokens where the pattern draws no shape.
                // The lex above runs whatever they say - the drain reads it
                // to size what the buffer keeps - so what a route saves here is
                // the walk and not the lex. A route finds blobs in the buffer
                // alone, so where the stream reads the whole input's, the walk
                // over the tokens lexed with them answers.
                if self.shapes.is_empty()
                    && self.whole_blobs.is_none()
                    && let Some(spans) = crate::engine::routed_spans_at(pattern, &self.buf, from)
                {
                    return spans.into_iter().map(|s| (0, s)).collect();
                }
                crate::engine::scan_over_tokens_from(pattern, &self.buf, lexes[0], from)
                    .into_iter()
                    .map(|s| (0, s))
                    .collect()
            }
            Source::Set(set) => {
                let own: Vec<(usize, &[Token])> =
                    self.own_lexes.iter().zip(&lexes[1..]).map(|(lex, &toks)| (lex.member, toks)).collect();
                // A route finds blobs in the buffer alone, so where the stream
                // reads the whole input's, every member walks its lex.
                let lent = crate::pattern_set::Lent::All { shared: lexes[0], own: &own, routes: self.whole_blobs.is_none() };
                set.scan_lent(&self.buf, from, lent)
            }
        }
    }

    /// Commit for a pattern whose match spans at most `limit` tokens. The
    /// decided prefix runs to the last cut: a line boundary, or the buffer's
    /// end when it ends a line, or where the stream reads the whole input's
    /// blob runs the end of a settled token past either; a match commits when
    /// the prefix holds `limit` tokens from its start in the lex its member
    /// reads, since every alternative at that start is then in view; and
    /// after the last commit only each lex's last `limit - 1` tokens of the
    /// prefix can still begin a match reaching past it, so the buffer keeps
    /// from the cut before the earliest of them.
    fn commit_bounded(&mut self, limit: usize) {
        // The four acts of a push are timed apart, because the three that are
        // not the lex were inside no phase at all and a chunk size that moved
        // the whole could not be attributed to any of them.
        let deciding = crate::trace::phase("streaming: deciding the prefix");
        let end_held = scan_boundaries(&self.buf, &mut self.bounds);
        let at_a_line = boundary_below(&self.buf, &self.bounds, end_held, self.buf.len(), self.tail);
        drop(deciding);
        // With no blob runs of the whole input a cut is at a line, and before
        // the first one there is nothing to decide.
        if at_a_line.is_none() && self.whole_blobs.is_none() {
            return;
        }
        let counts = self.lex_retained();
        let lexes = Self::lexes(&self.lex_ws.toks, &self.own_lexes);
        let settled: Vec<&[Token]> = lexes.iter().zip(&counts).map(|(toks, &n)| &toks[..n]).collect();
        let (buf, bounds, tail, line_start) = (&self.buf, &self.bounds, self.tail, self.reads_line_start);
        let cut_under = |limit: usize| cut_below(buf, bounds, end_held, &settled, limit, tail, line_start);
        let Some(decided) = cut_under(buf.len()) else {
            return;
        };
        // What a push walks and re-walks: the retained bytes and the tokens made
        // of them. Four of a push's acts are linear in one or the other, so
        // these two summed over the pushes, against the pushes, are the working
        // set a chunk size asks a core to hold - which is a count rather than a
        // reading of any cache.
        crate::trace::counted(
            "streaming: bytes the buffer holds",
            u64::try_from(self.buf.len()).expect("a buffer within the counter's width"),
        );
        crate::trace::counted(
            "streaming: bytes the tokens occupy",
            u64::try_from(lexes.iter().map(|toks| toks.len()).sum::<usize>() * std::mem::size_of::<Token>())
                .expect("a token vector within the counter's width"),
        );
        // Where each significant token of the decided prefix begins, in each
        // lex, which is all the drain below needs from them: how many start
        // before a byte, and where the k-th one starts. A token's end decides
        // only whether it is inside the prefix, so nothing past this filter
        // reads one and the lists carry starts alone.
        let gathering = crate::trace::phase("streaming: gathering the significant tokens");
        let sigs: Vec<Vec<usize>> = lexes
            .iter()
            .map(|toks| {
                toks.iter().filter(|t| t.is_significant() && t.end() <= decided).map(crate::token::Token::start).collect()
            })
            .collect();
        let index_at = |k: usize, byte: usize| sigs[k].partition_point(|&s| s < byte);
        let resumed = self.committed_through.saturating_sub(self.base);
        let mut after: Vec<usize> = (0..sigs.len()).map(|k| index_at(k, resumed)).collect();
        drop(gathering);
        let scanning = crate::trace::phase("streaming: scanning the retained buffer");
        // What the scan is over, so its cost can be divided by its bytes. A
        // scan resuming at `committed_through` covers the buffer from there,
        // and that offset does not advance while nothing commits - so this says
        // whether the phase is many small scans or a few large ones without
        // anyone having to reason about which.
        crate::trace::counted(
            "streaming: bytes the scans cover",
            u64::try_from(self.buf.len() - self.committed_through.saturating_sub(self.base))
                .expect("a buffer within the counter's width"),
        );
        let found = self.scan_retained_over(&lexes);
        drop(scanning);
        for (member, m) in found {
            let k = self.lex_of(member);
            if m.end() > decided || index_at(k, m.start()) + limit > sigs[k].len() {
                break;
            }
            self.out.push((member, shifted(m, self.base)));
            self.committed_through = self.base + m.end();
            for (j, at) in after.iter_mut().enumerate() {
                *at = index_at(j, m.end());
            }
        }
        let dropping = crate::trace::phase("streaming: dropping the settled bytes");
        let retain_byte = sigs
            .iter()
            .zip(&after)
            .map(|(sig, &at)| {
                let retain = at.max((sig.len() + 1).saturating_sub(limit));
                if retain < sig.len() { sig[retain] } else { decided }
            })
            .fold(decided, usize::min);
        // The second limit answered from the first scan's boundaries and the
        // settled tokens rather than from a second scan of the same bytes.
        let cut = if retain_byte >= self.buf.len() { self.buf.len() } else { cut_under(retain_byte + 1).unwrap_or(0) };
        self.drop_before(cut);
        // What the drain moved: the bytes it kept, which it shifted down to the
        // buffer's start. A cost that tracks this rather than the chunk is one
        // that depends on how much of a buffer survives a push, which is the
        // shape a curve non-monotonic in chunk size would have.
        crate::trace::counted(
            "streaming: bytes the drain moves",
            u64::try_from(self.buf.len()).expect("a buffer within the counter's width"),
        );
        drop(dropping);
    }

    /// The matches committed so far, handed over once: a later call returns
    /// only what was committed after it, and `finish` returns what it
    /// commits plus whatever was never drained.
    pub fn drain_committed(&mut self) -> Vec<Span> {
        self.drain_committed_with_members().into_iter().map(|(_, s)| s).collect()
    }

    /// [`Self::drain_committed`], each match with the set member that made
    /// it; `0` throughout for a stream over one pattern.
    pub fn drain_committed_with_members(&mut self) -> Vec<(usize, Span)> {
        std::mem::take(&mut self.out)
    }

    /// Finish the stream: scan the retained buffer and return every match
    /// not yet drained, in absolute offsets.
    #[must_use]
    pub fn finish(self) -> Vec<Span> {
        self.finish_with_members().into_iter().map(|(_, s)| s).collect()
    }

    /// [`Self::finish`], each match with the set member that made it.
    #[must_use]
    pub fn finish_with_members(mut self) -> Vec<(usize, Span)> {
        if let Some(members) = self.members.take() {
            let mut rest: Vec<(usize, Span)> = Vec::new();
            let blobs = self.window_blobs();
            for (i, member) in members.iter().enumerate() {
                rest.extend(member.found.iter().map(|&s| (i, s)));
                let from = member.resume.saturating_sub(self.base);
                if let Settling::Raw(raw) = &member.settling {
                    let last_end = raw.last_end.and_then(|e| e.checked_sub(self.base));
                    let found = raw.regex.matches_from(&self.buf, from, last_end);
                    rest.extend(found.map(|m| (i, placed(m.start, m.end, self.base))));
                } else {
                    let pattern = self.source.member(i);
                    let found = match blobs.as_deref() {
                        Some(blobs) => {
                            let own = self.own_lexes.iter().find(|own| own.member == i);
                            let toks = self.lex_window(blobs, own.map_or(&self.shapes, |own| &own.shapes));
                            crate::engine::scan_over_tokens_from(pattern, &self.buf, &toks, from)
                        }
                        None => crate::engine::scan_with_shapes_from(pattern, &self.buf, &self.declared, from),
                    };
                    rest.extend(found.into_iter().map(|s| (i, shifted(s, self.base))));
                }
            }
            rest.sort_unstable_by_key(|&(i, s)| (s.start(), s.end(), i));
            self.out.append(&mut rest);
            return self.out;
        }
        for (member, m) in self.scan_retained() {
            self.out.push((member, shifted(m, self.base)));
        }
        self.out
    }

    /// Commit every match that ends at or before the largest boundary no
    /// live attempt can still reach back across, then drop the committed
    /// bytes.
    ///
    /// This is the path for a pattern whose match has no bounded length, so
    /// there is no count of tokens that puts a limit on how far back a match
    /// arriving with the next chunk could begin. The matches found in the
    /// buffer as it is now do not answer that: `\W+ "END"` over `alpha\n`
    /// holds no match at all, and cutting on that basis drops `alpha` from a
    /// match the next chunk completes. What answers it is the walk's own
    /// thread list at the end of the buffer - every attempt a further token
    /// could carry forward - and the earliest byte any of those began at is
    /// the first byte this buffer must keep. The walk reads the tokens of the
    /// decided prefix alone: a token the buffer's end cuts is not yet the token
    /// it will be, so an attempt that died on it is not over.
    ///
    /// Where that cannot be computed, which is where the pattern needs the
    /// set-reachability engine, nothing is dropped: a stream that keeps too
    /// much is slow, and one that drops a live attempt is wrong.
    fn try_commit(&mut self) {
        // One lex of the retained buffer serves both the settling walk and the
        // scan that follows it, which read the same bytes under the same
        // shapes.
        let counts = self.lex_retained();
        let lexes = Self::lexes(&self.lex_ws.toks, &self.own_lexes);
        let deciding = crate::trace::phase("streaming: deciding the prefix");
        let end_held = scan_boundaries(&self.buf, &mut self.bounds);
        let final_lexes: Vec<&[Token]> = lexes.iter().zip(&counts).map(|(toks, &n)| &toks[..n]).collect();
        let (buf, bounds, line_start) = (&self.buf, &self.bounds, self.reads_line_start);
        let cut_under =
            |limit: usize, tail: bool| cut_below(buf, bounds, end_held, &final_lexes, limit, tail, line_start);
        let decided = cut_under(buf.len(), self.tail);
        drop(deciding);
        let Some(decided) = decided else {
            return;
        };
        let Some(settled) = self.settled_through(&lexes, decided) else {
            return;
        };
        let scanning = crate::trace::phase("streaming: scanning the retained buffer");
        crate::trace::counted(
            "streaming: bytes the scans cover",
            u64::try_from(self.buf.len() - self.committed_through.saturating_sub(self.base))
                .expect("a buffer within the counter's width"),
        );
        let matches = self.scan_retained_over(&lexes);
        drop(scanning);
        // The boundaries the scan above collected, which both the empty case
        // below and the straddle loop under it read: the loop asks for the next
        // boundary down once per match that crosses a cut, and without them each
        // of those requests would be a scan of the whole buffer.
        // Held to the end of the call rather than dropped at a point, because
        // every way out of this function from here drops the bytes it settled
        // or returns having settled none.
        let _dropping = crate::trace::phase("streaming: dropping the settled bytes");
        if matches.is_empty() {
            // No match yet, and no attempt reaching back past `settled`, so
            // the bytes before the last cut under it are dead weight.
            if let Some(cut) = cut_under(settled, false) {
                self.drop_before(cut);
            }
            return;
        }
        // The largest such cut that no match straddles either. A match
        // straddling the cut would be split, so such a cut is rejected.
        let spans: Vec<Span> = matches.iter().map(|&(_, s)| s).collect();
        let Some(cut) = largest_uncrossed_boundary(|limit| cut_under(limit, false), &spans, settled) else {
            return;
        };
        for &(member, m) in &matches {
            if m.end() <= cut {
                self.out.push((member, shifted(m, self.base)));
            }
        }
        self.drop_before(cut);
    }

    /// The byte of the retained buffer before which no attempt is still
    /// running over the tokens of the bytes up to `decided`, each member's in
    /// the one of `lexes` it reads ([`Self::lex_of`]), so nothing below it can
    /// be reached by a match the next chunk completes; `None` where the engine
    /// cannot say and the buffer must be kept whole.
    ///
    /// A set is settled only as far as its least settled member: one member
    /// with a live attempt holds the buffer for all of them, which is the
    /// same rule as the one window the set commits under.
    fn settled_through(&self, lexes: &[&[Token]], decided: usize) -> Option<usize> {
        // The walk consults the absent guard literals itself, so a
        // short-circuit above this one could save the lex and not the walk -
        // which is why the caller holds the lex and this phase times the walk
        // alone.
        let _walking = crate::trace::phase("streaming: the walk over the tokens");
        let of = |p: &Pattern, toks: &[Token]| {
            let toks = &toks[..toks.partition_point(|t| t.end() <= decided)];
            crate::nfa::earliest_unsettled(p, &self.buf[..decided], toks).map(|at| at.unwrap_or(decided))
        };
        match &self.source {
            Source::One(pattern) => of(pattern, lexes[0]),
            Source::Set(set) => {
                let mut least = decided;
                for (member, p) in set.patterns().iter().enumerate() {
                    least = least.min(of(p, lexes[self.lex_of(member)])?);
                }
                Some(least)
            }
        }
    }
}

/// Where a held stream's offsets are counted from once its retained window
/// has moved this far: a span's offsets reach four GiB, so a stream longer
/// than that, as a file followed for days can be, counts from its retained
/// window rather than from its start and adds the difference back.
const REBASE_AT: usize = 1 << 30;

/// A stream scanner and the bytes from its retained window on, with their
/// offset in the input: what a reader needs beside the scanner to read
/// each committed match's text and registers and to place it on its line.
///
/// The bytes a push settles are dropped at the next push, so the matches a
/// push commits are read against [`HeldStream::held`] until then.
pub struct HeldStream {
    scanner: StreamScanner,
    /// The input from the scanner's retained window on.
    held: Vec<u8>,
    /// Where `held` begins, in the scanner's offsets.
    held_base: usize,
    /// How far the input has been pushed to the scanner, in its offsets.
    pushed: usize,
    /// The input offset of the scanner's offset zero.
    origin: usize,
    /// The input's newlines before `held`, where the stream counts them.
    lines_before: Option<usize>,
    /// How many of the held bytes come before the first token the scanner
    /// lexes from them: the byte before a cut inside a line, which a pattern
    /// reading a line's start reads ([`StreamScanner::lead`]).
    held_lead: usize,
}

/// What a held stream comes to at its input's end: the matches the scanner
/// held until then, as spans over `held`, with each member, and the bytes
/// and their place, as [`HeldStream`] gives them.
pub struct Ended {
    pub matches: Vec<(usize, Span)>,
    pub held: Vec<u8>,
    /// Where `held` begins in the input.
    pub base: usize,
    /// How many of the input's lines come before `held`, where the stream
    /// counted them.
    pub lines_before: Option<usize>,
}

impl HeldStream {
    /// `scanner` over an input whose first byte is at `origin`, after
    /// `lines_before` of its lines; the lines are counted on as the stream
    /// moves where they were counted to its start, and left uncounted where
    /// they were not.
    #[must_use]
    pub fn new(mut scanner: StreamScanner, origin: usize, lines_before: Option<usize>) -> Self {
        scanner.whole_origin = origin;
        HeldStream { scanner, held: Vec::new(), held_base: 0, pushed: 0, origin, lines_before, held_lead: 0 }
    }

    /// Hand the scanner `runs`, the whole input's blob runs through the bytes
    /// about to be pushed, in the input's offsets: see
    /// [`StreamScanner::add_whole_blobs`].
    pub(crate) fn add_whole_blobs(&mut self, runs: &[(usize, usize)]) {
        self.scanner.add_whole_blobs(runs);
    }

    /// Whether the scanner reads the whole input's blob runs, and so cuts
    /// inside a line: see [`StreamScanner::reading_whole_blobs`].
    pub(crate) fn reads_whole_blobs(&self) -> bool {
        self.scanner.whole_blobs.is_some()
    }

    /// Whether a match can commit before the input ends.
    #[must_use]
    pub fn commits_early(&self) -> bool {
        self.scanner.commits_early()
    }

    /// The bytes held: the input from the scanner's retained window on.
    #[must_use]
    pub fn held(&self) -> &[u8] {
        &self.held
    }

    /// Where the held bytes begin in the input.
    #[must_use]
    pub fn base(&self) -> usize {
        self.origin + self.held_base
    }

    /// How many of the input's lines come before the held bytes, where the
    /// stream counts them.
    #[must_use]
    pub fn lines_before(&self) -> Option<usize> {
        self.lines_before
    }

    /// How many of the held bytes come before the first token the scanner
    /// lexed from them: one where the stream reads the whole input's blob
    /// runs, its pattern reads a line's start, and the held bytes begin at a
    /// cut inside a line; none otherwise. A lex of the held bytes that the
    /// scan agrees with starts after them.
    pub(crate) fn lead(&self) -> usize {
        self.held_lead
    }

    /// How much of the held bytes is final: no match can still begin before
    /// this offset into them, and every match that ends before it has been
    /// committed.
    #[must_use]
    pub fn settled(&self) -> usize {
        self.scanner.settled() - self.held_base
    }

    /// Push the input's next bytes: the matches they commit, each with the
    /// member that made it, as spans over the held bytes.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<(usize, Span)> {
        self.settle();
        self.held.extend_from_slice(bytes);
        let from = self.pushed - self.held_base;
        self.scanner.push(&self.held[from..]);
        self.pushed = self.held_base + self.held.len();
        let committed = self.scanner.drain_committed_with_members();
        local(committed, self.held_base)
    }

    /// End the input: the matches the scanner held until then, over the
    /// bytes still held.
    #[must_use]
    pub fn finish(self) -> Ended {
        self.finish_with_lead().0
    }

    /// [`Self::finish`], with how many of the held bytes come before the first
    /// token the scanner lexed from them ([`Self::lead`]).
    pub(crate) fn finish_with_lead(mut self) -> (Ended, usize) {
        self.settle();
        let HeldStream { scanner, held, held_base, origin, lines_before, held_lead, .. } = self;
        let matches = local(scanner.finish_with_members(), held_base);
        (Ended { matches, held, base: origin + held_base, lines_before }, held_lead)
    }

    /// Drop the bytes the last push settled, counting their newlines, and
    /// count the offsets from the retained window once it is far along.
    fn settle(&mut self) {
        let keep_from = self.scanner.base();
        if keep_from > self.held_base {
            let dropped = keep_from - self.held_base;
            if let Some(lines) = self.lines_before.as_mut() {
                *lines += crate::byte_simd::count_byte(&self.held[..dropped], b'\n');
            }
            self.held.drain(..dropped);
            self.held_base = keep_from;
        }
        // The held bytes now begin where the scanner's buffer does, which can
        // gain its byte before a cut inside a line without its base moving.
        self.held_lead = self.scanner.lead;
        if self.held_base >= REBASE_AT {
            let by = self.scanner.rebase();
            self.origin += by;
            self.held_base -= by;
            self.pushed -= by;
        }
    }
}

/// The bytes [`captures_streamed`] pushes at a time.
const STREAMED_PIECE: usize = 1 << 24;

/// The bytes a stretch of [`BlobsAhead`] reads before it ends at the next
/// whitespace byte.
const BLOBS_STRETCH: usize = 1 << 20;

/// How far an input has been read for its blob runs, a stretch at a time as a
/// stream over it reaches each stretch.
#[derive(Default)]
pub(crate) struct BlobsAhead {
    /// Where the next stretch starts: the input's start, a whitespace byte or
    /// its end.
    known: usize,
}

impl BlobsAhead {
    /// The blob runs of `input` in the stretches read so that it is read
    /// through `end` at least, in ascending order after the runs given
    /// before. A stretch reads about a megabyte and on to the next whitespace
    /// byte, which no run crosses, so its runs are the runs
    /// [`crate::lexer::blob_runs`] finds over the whole input there; an input
    /// with no whitespace is read to its end at once, since one run anywhere
    /// in a whitespace-free span makes all of it a blob.
    pub(crate) fn through(&mut self, input: &[u8], end: usize) -> Vec<(usize, usize)> {
        let n = input.len();
        let mut runs = Vec::new();
        while self.known < end.min(n) {
            let mut to = self.known.saturating_add(BLOBS_STRETCH).min(n);
            to += crate::byte_simd::nonspace_run(&input[to..]);
            runs.extend(crate::spectral::high_entropy_runs_within(
                input,
                self.known,
                to,
                crate::spectral::BLOB_ENTROPY_PCT,
                crate::spectral::BLOB_MIN_LEN,
            ));
            self.known = to;
        }
        runs
    }
}

/// What a [`WholeStream`] resolves the spans its stream commits with.
enum Resolving {
    /// One pattern, under the shapes and kinds a caller declared.
    One { pattern: Pattern, shapes: Box<crate::custom::ShapeSet> },
    /// A set, each match under the member that made it.
    Set(Box<PatternSet>),
}

/// A pattern's or a set's matches over an input held whole, read as a stream
/// a piece at a time: the input's blob runs found a stretch ahead of each
/// piece ([`BlobsAhead`]), so the stream cuts inside a line where its pattern
/// lets it, and each batch the stream commits resolved over the bytes it keeps
/// as the whole input's lex reads them, with every binding made under a
/// repetition where `lists` asks, and moved to the input's offsets.
pub(crate) struct WholeStream {
    resolving: Resolving,
    lists: bool,
    /// `None` once the input has ended.
    stream: Option<HeldStream>,
    ahead: BlobsAhead,
    /// The input's blob runs over the bytes the stream keeps and the stretch
    /// read ahead of them, in the input's offsets.
    table: Vec<(usize, usize)>,
    /// How much of the input has been pushed.
    pushed: usize,
}

impl WholeStream {
    /// A stream of `pattern`'s matches under the shapes and kinds `shapes`
    /// declares.
    pub(crate) fn new(pattern: &Pattern, shapes: &crate::custom::ShapeSet, lists: bool) -> Self {
        let scanner = StreamScanner::with_shapes(pattern.clone(), shapes.clone());
        let resolving = Resolving::One { pattern: pattern.clone(), shapes: Box::new(shapes.clone()) };
        Self::of(scanner, resolving, lists)
    }

    /// A stream of the matches of every member of `set`, each with its member.
    pub(crate) fn over_set(set: &PatternSet, lists: bool) -> Self {
        Self::of(StreamScanner::over_set(set.clone()), Resolving::Set(Box::new(set.clone())), lists)
    }

    fn of(scanner: StreamScanner, resolving: Resolving, lists: bool) -> Self {
        WholeStream {
            resolving,
            lists,
            stream: Some(HeldStream::new(scanner.reading_whole_blobs(), 0, None)),
            ahead: BlobsAhead::default(),
            table: Vec::new(),
            pushed: 0,
        }
    }

    /// Whether a match can commit before the input ends.
    pub(crate) fn commits_early(&self) -> bool {
        self.stream.as_ref().is_some_and(HeldStream::commits_early)
    }

    /// The matches the next `piece` bytes of `input` commit, resolved, each
    /// with the member that made it, `0` for one pattern, or the rest once all
    /// of it is pushed; `None` once every match has been given.
    pub(crate) fn next_batch(&mut self, input: &[u8], piece: usize) -> Option<Vec<(usize, crate::engine::Match)>> {
        let stream = self.stream.as_mut()?;
        let reads = stream.reads_whole_blobs();
        if self.pushed < input.len() {
            let end = self.pushed.saturating_add(piece).min(input.len());
            let runs = self.ahead.through(input, end);
            let kept_from = stream.base();
            self.table.retain(|&(_, run_end)| run_end > kept_from);
            self.table.extend_from_slice(&runs);
            stream.add_whole_blobs(&runs);
            let committed = stream.push(&input[self.pushed..end]);
            self.pushed = end;
            let table = reads.then_some(self.table.as_slice());
            let held = Held { bytes: stream.held(), base: stream.base(), lead: stream.lead() };
            return Some(Self::resolved(&self.resolving, self.lists, table, held, &committed));
        }
        let (ended, lead) = self.stream.take()?.finish_with_lead();
        let table = reads.then_some(self.table.as_slice());
        let held = Held { bytes: &ended.held, base: ended.base, lead };
        Some(Self::resolved(&self.resolving, self.lists, table, held, &ended.matches))
    }

    /// `committed` resolved as `resolving` says, with each match's member.
    fn resolved(
        resolving: &Resolving,
        lists: bool,
        table: Option<&[(usize, usize)]>,
        held: Held<'_>,
        committed: &[(usize, Span)],
    ) -> Vec<(usize, crate::engine::Match)> {
        match resolving {
            Resolving::One { pattern, shapes } => {
                resolved_over(pattern, shapes, lists, table, held, committed).into_iter().map(|m| (0, m)).collect()
            }
            Resolving::Set(set) => set.resolved_held(held, table, committed, lists),
        }
    }
}

/// The bytes a stream holds, where they begin in the input, and how many of
/// the first of them come before the first token the stream lexed from them.
#[derive(Clone, Copy)]
pub(crate) struct Held<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) base: usize,
    pub(crate) lead: usize,
}

/// A lex of the bytes `held` from their first token on under `shapes`, with
/// `table`, the input's blob runs, and its tokens at the held bytes' offsets:
/// the lex the stream took of those bytes.
pub(crate) fn lex_held(held: Held<'_>, table: &[(usize, usize)], shapes: &crate::custom::ShapeSet) -> Vec<Token> {
    let from = held.base + held.lead;
    let rel: Vec<(usize, usize)> =
        table.iter().filter(|&&(_, end)| end > from).map(|&(start, end)| (start.saturating_sub(from), end - from)).collect();
    let mut toks = Vec::new();
    crate::lexer::lex_into_with_blobs(&held.bytes[held.lead..], &rel, shapes, &mut toks);
    moved_by(&mut toks, held.lead);
    toks
}

/// `committed`, spans over the bytes `held`, as matches of the input: each
/// one's registers resolved over those bytes and every offset moved by where
/// they begin. Where `table` holds the input's blob runs, the registers are
/// read over a lex of the bytes from their first token on with them, which a
/// lex of the bytes alone, finding its own runs, can read otherwise where they
/// begin inside a line; otherwise as a scan under `shapes` resolves them.
/// Every binding made under a repetition is kept where `lists` asks.
fn resolved_over(
    pattern: &Pattern,
    shapes: &crate::custom::ShapeSet,
    lists: bool,
    table: Option<&[(usize, usize)]>,
    held: Held<'_>,
    committed: &[(usize, Span)],
) -> Vec<crate::engine::Match> {
    let spans: Vec<Span> = committed.iter().map(|&(_, span)| span).collect();
    if !pattern.binds() {
        return spans.into_iter().map(|s| crate::engine::Match::from(s).shifted(held.base)).collect();
    }
    let bytes = held.bytes;
    let matches = if let Some(table) = table {
        // The shapes the stream lexed under: those declared, and the library's
        // for the kinds the pattern names.
        let toks = lex_held(held, table, &shapes.with_library_shapes(&pattern.library_kinds()));
        if lists {
            crate::engine::captures_over_with_lists(pattern, bytes, &toks, &spans)
        } else {
            crate::engine::captures_over(pattern, bytes, &toks, &spans)
        }
    } else {
        let shaped = !shapes.is_empty() || !pattern.library_kinds().is_empty();
        match (shaped, lists) {
            (false, false) => crate::engine::captures(pattern, bytes, &spans),
            (false, true) => crate::engine::captures_with_lists(pattern, bytes, &spans),
            (true, false) => crate::engine::captures_with_shapes(pattern, bytes, shapes, &spans),
            (true, true) => crate::engine::captures_with_shapes_and_lists(pattern, bytes, shapes, &spans),
        }
    };
    matches.into_iter().map(|m| m.shifted(held.base)).collect()
}

/// Every match of `pattern` over `input`, or the first `limit` of them, with
/// its registers resolved as a scan of the whole input resolves them, at
/// offsets of any size: the input pushed through a [`HeldStream`] a piece at
/// a time under the shapes and kinds `shapes` declares, each batch the stream
/// commits resolved over the bytes it keeps, with every binding made under a
/// repetition where `lists` asks, and moved to the input's offsets. The lex
/// never covers more than a piece and the bytes the stream keeps, and no piece
/// is pushed once `limit` matches are in. The input's blob runs are read a
/// stretch ahead and the stream cuts inside a line too, so a line with no
/// break is not kept whole ([`WholeStream`]). A raw search reads the regex's
/// own offsets and takes no stream. The command line's scans and every
/// surface's rewrite read an input past 4 GiB through here.
///
/// # Panics
///
/// On an input past the 4 GiB a [`Span`] can address where no match of
/// `pattern` can settle before the input ends, since the stream then keeps
/// the whole input.
#[doc(hidden)]
#[must_use]
pub fn captures_streamed(
    pattern: &Pattern,
    input: &[u8],
    shapes: &crate::custom::ShapeSet,
    lists: bool,
    limit: Option<usize>,
) -> Vec<crate::engine::Match> {
    captures_streamed_in(pattern, input, shapes, lists, limit, STREAMED_PIECE)
}

/// [`captures_streamed`], pushing `piece` bytes at a time.
fn captures_streamed_in(
    pattern: &Pattern,
    input: &[u8],
    shapes: &crate::custom::ShapeSet,
    lists: bool,
    limit: Option<usize>,
    piece: usize,
) -> Vec<crate::engine::Match> {
    if matches!(pattern, Pattern::Raw(_)) {
        let found = crate::cursor::captures_iter(pattern, input);
        return match limit {
            Some(n) => found.take(n).collect(),
            None => found.collect(),
        };
    }
    let mut stream = WholeStream::new(pattern, shapes, lists);
    assert!(
        input.len() <= u32::MAX as usize || stream.commits_early(),
        "trex: the input is {} bytes, past 4 GiB, and this pattern's matches settle only at its end, so all of it would be read at once, past what a Span can address",
        input.len()
    );
    let mut found: Vec<crate::engine::Match> = Vec::new();
    while let Some(batch) = stream.next_batch(input, piece) {
        found.extend(batch.into_iter().map(|(_, m)| m));
        if let Some(n) = limit
            && found.len() >= n
        {
            found.truncate(n);
            return found;
        }
    }
    found
}

/// The edits a streamed edit makes at a batch of committed matches: from the
/// bytes held, where they begin in the input, and the matches' spans over
/// them, to edits of those bytes, or the error that stops the stream.
pub type EditsAt<'a, E> = dyn FnMut(&[u8], usize, &[Span]) -> Result<Vec<crate::files::Edit>, E> + 'a;

/// The edits a streamed redaction makes at a batch of matches: from the bytes
/// held and the matches in them, with the names they saved, to edits of those
/// bytes, or the error that stops the stream.
pub type MatchEdits<'a, E> = dyn FnMut(&[u8], &[crate::engine::Match]) -> Result<Vec<crate::files::Edit>, E> + 'a;

/// An input edited as it arrives: the bytes before each committed match as
/// they are, the match's edit in its place, and every byte the scanner has
/// settled given back once nothing later can reach it. What a followed
/// rewrite or redaction writes, on every surface.
pub struct EditStream {
    stream: HeldStream,
    /// How far the output has been made, as an offset of the input.
    made: usize,
    /// How many matches have been edited, which a limit given to a push caps.
    edited: usize,
    /// How far the quoted strings have been read, as an offset of the input, for
    /// a redaction, which reads them.
    strings_read: usize,
}

impl EditStream {
    /// `scanner` over an input whose first byte is at `origin`, the
    /// matches edited counted on from `edited`.
    #[must_use]
    pub fn new(scanner: StreamScanner, origin: usize, edited: usize) -> Self {
        // An edit places nothing on a line, so the stream counts none.
        EditStream { stream: HeldStream::new(scanner, origin, None), made: origin, edited, strings_read: origin }
    }

    /// Whether a match can be edited before the input ends.
    #[must_use]
    pub fn commits_early(&self) -> bool {
        self.stream.commits_early()
    }

    /// How many matches have been edited.
    #[must_use]
    pub fn edited(&self) -> usize {
        self.edited
    }

    /// Push the input's next bytes: the output they settle, each committed
    /// match edited by `edits` until `limit` matches in all have been, and
    /// every later one left as it is.
    ///
    /// # Errors
    ///
    /// Whatever `edits` returns.
    pub fn push<E>(&mut self, bytes: &[u8], limit: Option<usize>, edits: &mut EditsAt<'_, E>) -> Result<Vec<u8>, E> {
        let mut committed: Vec<Span> = self.stream.push(bytes).into_iter().map(|(_, s)| s).collect();
        capped(&mut committed, limit, &mut self.edited);
        let base = self.stream.base();
        let upto = base + self.stream.settled();
        made_through(self.stream.held(), base, &mut self.made, &committed, upto, edits)
    }

    /// End the input: the rest of the output, the matches the scanner held
    /// until the end edited as a push edits them, and how many matches were
    /// edited in all.
    ///
    /// # Errors
    ///
    /// Whatever `edits` returns.
    pub fn finish<E>(self, limit: Option<usize>, edits: &mut EditsAt<'_, E>) -> Result<(Vec<u8>, usize), E> {
        let EditStream { stream, mut made, mut edited, .. } = self;
        let ended = stream.finish();
        let mut rest: Vec<Span> = ended.matches.into_iter().map(|(_, s)| s).collect();
        capped(&mut rest, limit, &mut edited);
        let upto = ended.base + ended.held.len();
        let out = made_through(&ended.held, ended.base, &mut made, &rest, upto, edits)?;
        Ok((out, edited))
    }

    /// Push the input's next bytes for a redaction: the output they settle, with
    /// the matches of the stream's one pattern and those inside the quoted
    /// strings, as [`crate::quoted::with_matches_in_strings`] gives them, edited
    /// by `edits`.
    ///
    /// # Errors
    ///
    /// Whatever `edits` returns.
    pub fn push_with_strings<E>(&mut self, bytes: &[u8], edits: &mut MatchEdits<'_, E>) -> Result<Vec<u8>, E> {
        let committed: Vec<Span> = self.stream.push(bytes).into_iter().map(|(_, s)| s).collect();
        let (base, held) = (self.stream.base(), self.stream.held());
        let from = self.strings_read.saturating_sub(base);
        // A string is read as a whole, so what comes before its end waits.
        let upto = crate::quoted::token_edge(held, from, self.stream.settled());
        let scanner = &self.stream.scanner;
        let found = matches_held(scanner.source.member(0), &scanner.declared, held, &committed, from..upto, self.made - base);
        let made = if found.is_empty() { Vec::new() } else { edits(held, &found)? };
        self.edited += found.len();
        self.strings_read = base + upto;
        Ok(written(held, base, &mut self.made, made, base + upto))
    }

    /// End the input of a redaction: the rest of the output, edited as
    /// [`Self::push_with_strings`] edits it.
    ///
    /// # Errors
    ///
    /// Whatever `edits` returns.
    pub fn finish_with_strings<E>(self, edits: &mut MatchEdits<'_, E>) -> Result<Vec<u8>, E> {
        let EditStream { stream, mut made, strings_read, .. } = self;
        let (pattern, shapes) = (stream.scanner.source.member(0).clone(), stream.scanner.declared.clone());
        let ended = stream.finish();
        let (base, held) = (ended.base, ended.held.as_slice());
        let committed: Vec<Span> = ended.matches.into_iter().map(|(_, s)| s).collect();
        let found = matches_held(&pattern, &shapes, held, &committed, strings_read.saturating_sub(base)..held.len(), made - base);
        let edits = if found.is_empty() { Vec::new() } else { edits(held, &found)? };
        Ok(written(held, base, &mut made, edits, base + held.len()))
    }
}

/// The matches of `pattern` at `committed`, spans over `held`, together with
/// those inside the quoted strings of `held[stretch]`, where they start at byte
/// `made` or after it.
fn matches_held(
    pattern: &Pattern,
    shapes: &crate::custom::ShapeSet,
    held: &[u8],
    committed: &[Span],
    stretch: std::ops::Range<usize>,
    made: usize,
) -> Vec<crate::engine::Match> {
    let outside = if committed.is_empty() {
        Vec::new()
    } else if pattern.has_list_registers() {
        crate::engine::captures_with_shapes_and_lists(pattern, held, shapes, committed)
    } else {
        crate::engine::captures_with_shapes(pattern, held, shapes, committed)
    };
    let mut inside = crate::quoted::matches_in_strings(pattern, held, shapes, stretch);
    inside.retain(|m| m.start >= made);
    crate::quoted::joined(outside, inside)
}

/// Keep of `committed` no more than `limit` less the `edited` already made
/// allows, counting what it keeps into `edited`.
fn capped(committed: &mut Vec<Span>, limit: Option<usize>, edited: &mut usize) {
    if let Some(n) = limit {
        committed.truncate(n.saturating_sub(*edited));
    }
    *edited += committed.len();
}

/// The output from offset `made` of the input up to offset `upto`: the edits
/// `edits` makes at `committed`, spans over `held`, the input's bytes from
/// offset `base` on, with the bytes between them as they are. `made` moves to
/// `upto`, or to the end of the last edit where that is further.
fn made_through<E>(
    held: &[u8],
    base: usize,
    made: &mut usize,
    committed: &[Span],
    upto: usize,
    edits: &mut EditsAt<'_, E>,
) -> Result<Vec<u8>, E> {
    let edits = if committed.is_empty() { Vec::new() } else { edits(held, base, committed)? };
    Ok(written(held, base, made, edits, upto))
}

/// The output from offset `made` of the input up to offset `upto`, where `held`
/// is the input's bytes from offset `base` on: each of `edits` in its place, with
/// the bytes between them as they are. `made` moves as [`made_through`] says.
fn written(held: &[u8], base: usize, made: &mut usize, edits: Vec<crate::files::Edit>, upto: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for e in edits {
        out.extend_from_slice(&held[*made - base..e.start]);
        out.extend_from_slice(&e.replacement);
        *made = base + e.end;
    }
    if upto > *made {
        out.extend_from_slice(&held[*made - base..upto - base]);
        *made = upto;
    }
    out
}

/// `committed`, spans in a scanner's offsets, as spans over the bytes held
/// from `held_base`.
fn local(committed: Vec<(usize, Span)>, held_base: usize) -> Vec<(usize, Span)> {
    let at = |offset: usize| {
        u32::try_from(offset - held_base).expect("a retained window is narrower than a span's width")
    };
    committed.into_iter().map(|(member, s)| (member, Span { start: at(s.start()), end: at(s.end()) })).collect()
}

/// Whether a stream over `pattern` can ever drop a byte before its end.
///
/// A bounded match settles by its own token count, whatever engine walks
/// it. An unbounded one settles only where the walk's thread list can be
/// read, which is where the pattern compiles to the single-pass program; a
/// pattern the set-reachability engine owns - a balanced group, a field
/// node - offers no such list, so nothing about it is ever settled and the
/// stream must keep every byte until it ends. Deciding that here rather
/// than per push is what lets the scanner report it: a caller asking
/// [`Self::commits_early`] is told before the bytes pile up, and the
/// command line says how much it retained when the stream closes.
fn settles(pattern: &Pattern, span_limit: Option<usize>) -> bool {
    span_limit.is_some() || crate::nfa::earliest_unsettled(pattern, b"", &[]).is_some()
}

/// Why a stream gives no match of `patterns` before its input ends, as in
/// "@novel needs the whole input": a message names the part of the first pattern
/// that waits. `None` where every pattern can have a final match earlier, as a
/// search of a followed file needs.
///
/// ```
/// use trex::streaming::waits_for_the_end;
///
/// let novel = trex::parse(r"@novel \I").expect("a pattern");
/// assert_eq!(waits_for_the_end([&novel]).as_deref(), Some("@novel needs the whole input"));
/// assert_eq!(waits_for_the_end([&trex::parse(r"\I").expect("a pattern")]), None);
/// ```
#[must_use]
pub fn waits_for_the_end<'p>(patterns: impl IntoIterator<Item = &'p Pattern>) -> Option<String> {
    let waits = |pattern: &&Pattern| !StreamScanner::new((*pattern).clone()).commits_early();
    let pattern = patterns.into_iter().find(waits)?;
    Some(format!("{} needs the whole input", pattern.waiting_part()))
}

/// The matches of `pattern` over `input` and its tokens `toks` from byte `from`
/// on, by a route over the bytes where `routed` says one reads them as the
/// tokens do and one answers.
fn matches_from(pattern: &Pattern, input: &[u8], toks: &[Token], from: usize, routed: bool) -> Vec<Span> {
    if routed && let Some(spans) = crate::engine::routed_spans_at(pattern, input, from) {
        return spans;
    }
    crate::engine::scan_over_tokens_from(pattern, input, toks, from)
}

/// Those of `matches`, in order, that start before `before` and end by
/// `decided`, and the byte before which every match that starts is among them.
/// A match reaching past the byte is the last, since no match starts inside it.
fn final_among(matches: Vec<Span>, before: usize, decided: usize) -> (Vec<Span>, usize) {
    let mut through = before;
    let mut reached = 0;
    let mut kept = Vec::new();
    for m in matches {
        if m.start() >= before {
            break;
        }
        if m.end() > decided {
            through = m.start();
            break;
        }
        reached = m.end();
        kept.push(m);
    }
    (kept, through.max(reached))
}

/// The span at the whole input's offsets: the buffer's offsets plus `base`.
fn shifted(span: Span, base: usize) -> Span {
    placed(span.start(), span.end(), base)
}

/// The buffer's bytes from `start` to `end` as a span at the whole input's
/// offsets.
fn placed(start: usize, end: usize, base: usize) -> Span {
    let at = |offset: usize| {
        u32::try_from(offset + base).expect(
            "a StreamScanner's offset passed the 4 GiB a Span can address; a HeldStream gives each match over its retained bytes with the usize offset where they begin",
        )
    };
    Span { start: at(start), end: at(end) }
}

/// Scan `chunks` as a stream and return the whole-input matches. A
/// convenience over [`StreamScanner`] for callers that already hold an
/// iterator of byte slices.
///
/// # Panics
///
/// Where a match ends past 4 GiB of input, past what a [`Span`] can address;
/// a [`HeldStream`] gives offsets at any length.
#[must_use]
pub fn scan_chunked<'a>(pattern: &Pattern, chunks: impl IntoIterator<Item = &'a [u8]>) -> Vec<Span> {
    let mut s = StreamScanner::new(pattern.clone());
    for c in chunks {
        s.push(c);
    }
    s.finish()
}

/// The largest cut below `limit` that `below` gives and no match straddles,
/// or `None` when none qualifies (so nothing can be committed yet).
/// Each rejected cut sends this back for the next one down, and `below`
/// answering that from the cuts already collected makes the retry a search
/// rather than another scan of the buffer.
fn largest_uncrossed_boundary(below: impl Fn(usize) -> Option<usize>, matches: &[Span], limit: usize) -> Option<usize> {
    let mut cut = below(limit)?;
    loop {
        // A match straddles `cut` when it starts before and ends after.
        if matches.iter().any(|m| m.start() < cut && m.end() > cut) {
            cut = below(cut)?;
            continue;
        }
        return Some(cut);
    }
}

/// The largest cut in `buf` below `limit`: after a newline no token spans, as
/// [`boundary_below`] reads it from `bounds` and `end_held`, or at the end of a
/// token every lex in `settled` ends one at, each lex's tokens being the
/// buffer's first ones under its shapes, none of which a later byte can
/// change, where the token after it reads no byte before it
/// ([`crate::lexer::reads_back`]). With `line_start`, a token's end is a cut
/// only where the byte before it is not whitespace, which a walk back to a
/// line's start stops at.
fn cut_below(
    buf: &[u8],
    bounds: &[usize],
    end_held: bool,
    settled: &[&[Token]],
    limit: usize,
    tail: bool,
    line_start: bool,
) -> Option<usize> {
    let at_a_line = boundary_below(buf, bounds, end_held, limit, tail);
    let at_a_token = settled.split_first().and_then(|(first, others)| {
        let mut k = first.partition_point(|t| t.end() < limit);
        loop {
            let before = k.checked_sub(1)?;
            let end = first[before].end();
            if end > 0
                && end < buf.len()
                && !crate::lexer::reads_back(buf, end)
                && !(line_start && buf[end - 1].is_ascii_whitespace())
                && others.iter().all(|toks| toks.binary_search_by_key(&end, |t| t.end()).is_ok())
            {
                return Some(end);
            }
            k = before;
        }
    });
    at_a_line.max(at_a_token)
}

/// `toks`, a lex of the bytes from offset `lead` on, moved to count from the
/// bytes' start.
fn moved_by(toks: &mut [Token], lead: usize) {
    if lead == 0 {
        return;
    }
    let shift = u32::try_from(lead).expect("a lead of one byte");
    for t in toks {
        t.start += shift;
        t.end += shift;
    }
}

/// Where the whitespace other than a newline at `buf`'s end begins: a walk to a
/// line's end from there reaches the buffer's end, and the bytes still to come
/// decide it.
fn open_tail(buf: &[u8]) -> usize {
    buf.len() - buf.iter().rev().take_while(|&&b| b != b'\n' && b.is_ascii_whitespace()).count()
}

/// Whether a token of the lexer's may span the newline at `nl`, so that no cut
/// may come after it: a string, of either quote, carried over the line by a
/// backslash before the newline or before its CR, or a char literal holding
/// the newline itself, a quote on each side. Every other newline is a token
/// boundary - a string closes on its own line - and a cut after it needs no
/// quote state carried from the buffer's start.
///
/// A quote before the newline and none after it yet, at the buffer's end, may
/// be the first half of such a char literal, so it holds the newline too.
fn newline_held(buf: &[u8], nl: usize) -> bool {
    if nl == 0 {
        return false;
    }
    match buf[nl - 1] {
        b'\'' => nl + 1 >= buf.len() || crate::lexer::char_literal_end(buf, nl - 1) == Some(nl + 2),
        _ => crate::lexer::backslash_before_newline(buf, nl),
    }
}

/// Every offset in `buf` where a cut may be, ascending, written to `out`, and
/// whether a token may run on past the buffer's end across its last newline.
///
/// A scan per limit would find the same newlines once per limit. This finds
/// them once and [`boundary_below`] answers each limit from what it wrote.
/// Whether a byte is a boundary depends on the bytes around its newline alone,
/// so a boundary below some limit is the same boundary a scan stopping at that
/// limit would have found, and the tests hold the two to that.
fn scan_boundaries(buf: &[u8], out: &mut Vec<usize>) -> bool {
    out.clear();
    let mut from = 0;
    while let Some(rel) = crate::byte_simd::find(&buf[from..], b"\n") {
        let nl = from + rel;
        from = nl + 1;
        if from < buf.len() && !buf[from].is_ascii_whitespace() && !newline_held(buf, nl) {
            out.push(from);
        }
    }
    buf.last() == Some(&b'\n') && newline_held(buf, buf.len() - 1)
}

/// The largest safe split boundary below `limit`, read from the boundaries
/// [`scan_boundaries`] wrote and whether a token may run past the buffer's
/// last newline.
///
/// `end_held` answers for the buffer's end, which only a limit reaching the end
/// reads - so the two agree wherever it is consulted.
fn boundary_below(
    buf: &[u8],
    bounds: &[usize],
    end_held: bool,
    limit: usize,
    tail: bool,
) -> Option<usize> {
    if tail && limit >= buf.len() && !end_held && buf.last() == Some(&b'\n') {
        return Some(buf.len());
    }
    let above = bounds.partition_point(|&b| b < limit);
    (above > 0).then(|| bounds[above - 1])
}

/// The largest safe split boundary in `buf` strictly below `limit`: a
/// significant byte directly after a newline no token spans. At such a point
/// the prefix lexes exactly as it would in the whole input. With `tail`, and
/// `limit` reaching the buffer's end, the end is a boundary too when the buffer
/// ends in a newline no token may span: the only token that could span that cut
/// is a run of whitespace, which the pattern then never reads, so a line's
/// match commits as soon as the line ends. Returns `None` when none exists
/// below `limit`.
///
/// Walks for one limit and answers it. Held as the reference the collected
/// form is checked against, a limit at a time over inputs that quote, escape
/// and leave a quote open: a stream reads the collected form, so the two
/// agreeing is what says the collected form cuts where this would.
#[cfg(test)]
fn last_safe_boundary(buf: &[u8], limit: usize, tail: bool) -> Option<usize> {
    let mut best: Option<usize> = None;
    for i in 1..limit.min(buf.len()) {
        if buf[i - 1] == b'\n' && !buf[i].is_ascii_whitespace() && !newline_held(buf, i - 1) {
            best = Some(i);
        }
    }
    if tail && limit >= buf.len() && buf.last() == Some(&b'\n') && !newline_held(buf, buf.len() - 1) {
        return Some(buf.len());
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::scan;
    use crate::parser::parse;

    #[test]
    fn one_scan_of_the_boundaries_answers_what_a_scan_per_limit_answers() {
        // `commit_bounded` reads the collected boundaries where it used to scan
        // the buffer again, and a disagreement between the two is a buffer cut
        // in the wrong place - which is the failure both reverted attempts on
        // this path made. Every limit, past the buffer's end as well, and both
        // tail flags, over inputs that put a newline after a quote its line
        // does not close, carry a string over a line by a backslash, hold a
        // newline in a char literal, end on a quote before the last newline,
        // and escape a quote inside a string.
        let cases: [&[u8]; 10] = [
            b"alpha\nbeta\ngamma\n",
            b"a \"quoted\nline\" b\nc\n",
            b"\"unclosed\nstill open\n",
            b"esc \"a\\\"b\nc\" d\ne\n",
            b"a \"carried \\\nover\" b\nc\n",
            b"c = '\n' ;\nnext\n",
            b"ends on a quote '\n",
            b"\n\n\n  \nx\n",
            b"no newline at all",
            b"",
        ];
        for buf in cases {
            let mut bounds = Vec::new();
            let in_quote = scan_boundaries(buf, &mut bounds);
            for limit in 0..=buf.len() + 2 {
                for tail in [false, true] {
                    assert_eq!(
                        boundary_below(buf, &bounds, in_quote, limit, tail),
                        last_safe_boundary(buf, limit, tail),
                        "{:?} at limit {limit}, tail {tail}",
                        String::from_utf8_lossy(buf)
                    );
                }
            }
        }
    }

    #[test]
    fn spectral_pattern_streams_equivalently() {
        // A spectral atom reads a field built over the whole buffer, so
        // draining a committed prefix moves the reading. The scanner must
        // defer every commit for such a pattern.
        let mut input = String::new();
        for i in 0..200 {
            input.push_str(&format!("fn f{i}(a,b){{let c=a+b;return c*2;}}\n"));
            input.push_str("the quick brown fox jumps over the lazy dog again and again\n");
        }
        for chunk in [64usize, 512, 4096] {
            assert_stream_equiv("\\F{texture:code}", &input, chunk);
        }
    }

    /// Each match of `\N` replaced by `#`, as an edit stream's edits.
    fn hashes(_held: &[u8], _base: usize, spans: &[Span]) -> Result<Vec<crate::files::Edit>, ()> {
        Ok(spans.iter().map(|s| crate::files::Edit { start: s.start(), end: s.end(), replacement: b"#".to_vec() }).collect())
    }

    #[test]
    fn an_edit_stream_writes_what_a_whole_edit_writes_however_it_is_cut() {
        let input = b"a 1 b 22\nc 333\nd e\nf 4444 g 5\n";
        let pat = parse("\\N").expect("pattern parses");
        for chunk in 1..=input.len() {
            let mut stream = EditStream::new(StreamScanner::new(pat.clone()), 0, 0);
            let mut out = Vec::new();
            for piece in input.chunks(chunk) {
                out.extend(stream.push(piece, None, &mut hashes).expect("edits"));
            }
            let (rest, edited) = stream.finish(None, &mut hashes).expect("edits");
            out.extend(rest);
            assert_eq!(String::from_utf8_lossy(&out), "a # b #\nc #\nd e\nf # g #\n", "chunk {chunk}");
            assert_eq!(edited, 5, "chunk {chunk}");
        }
    }

    #[test]
    fn an_edit_stream_edits_no_more_than_its_limit_counting_on_from_where_it_began() {
        let input = b"a 1 b 22\nc 333\nf 4444 g 5\n";
        let pat = parse("\\N").expect("pattern parses");
        let mut stream = EditStream::new(StreamScanner::new(pat.clone()), 0, 0);
        let mut out = stream.push(input, Some(2), &mut hashes).expect("edits");
        let (rest, edited) = stream.finish(Some(2), &mut hashes).expect("edits");
        out.extend(rest);
        assert_eq!(String::from_utf8_lossy(&out), "a # b #\nc 333\nf 4444 g 5\n");
        assert_eq!(edited, 2);
        // A stream begun with one edit already counted makes one more.
        let mut stream = EditStream::new(StreamScanner::new(pat), 0, 1);
        let mut out = stream.push(input, Some(2), &mut hashes).expect("edits");
        out.extend(stream.finish(Some(2), &mut hashes).expect("edits").0);
        assert_eq!(String::from_utf8_lossy(&out), "a # b 22\nc 333\nf 4444 g 5\n");
    }

    /// The stream of a redaction edits the matches inside quoted strings too,
    /// however the input is cut, for a pattern that settles line by line and for
    /// one with spaces of its own.
    #[test]
    fn an_edit_stream_reads_the_quoted_strings_for_a_redaction() {
        let input = "a 1 \"b 2 '3'\" c\nd \"4 e\" 5\nx = \"y = 6\" 7";
        let mut edits = |_held: &[u8], found: &[crate::engine::Match]| -> Result<Vec<crate::files::Edit>, ()> {
            Ok(found.iter().map(|m| crate::files::Edit { start: m.start, end: m.end, replacement: b"#".to_vec() }).collect())
        };
        for (pattern, want) in [
            ("\\N", "a # \"b # '#'\" c\nd \"# e\" #\nx = \"y = #\" #"),
            ("\" = \" \\N", "a 1 \"b 2 '3'\" c\nd \"4 e\" 5\nx = \"y#\" 7"),
        ] {
            for chunk in 1..=input.len() {
                let mut stream = EditStream::new(StreamScanner::new(parse(pattern).expect("pattern parses")), 0, 0);
                let mut out = Vec::new();
                for piece in input.as_bytes().chunks(chunk) {
                    out.extend(stream.push_with_strings(piece, &mut edits).expect("edits"));
                }
                out.extend(stream.finish_with_strings(&mut edits).expect("edits"));
                assert_eq!(String::from_utf8_lossy(&out), want, "{pattern} in pieces of {chunk}");
            }
        }
    }

    /// Feed `input` in fixed-size chunks and assert the streaming match
    /// set equals the whole-input scan, byte for byte.
    fn assert_stream_equiv(pattern_src: &str, input: &str, chunk: usize) {
        let pat = parse(pattern_src).expect("pattern parses");
        let whole = scan(&pat, input.as_bytes());
        let bytes = input.as_bytes();
        let chunks: Vec<&[u8]> = bytes.chunks(chunk.max(1)).collect();
        let streamed = scan_chunked(&pat, chunks);
        assert_eq!(
            streamed, whole,
            "pattern {pattern_src:?} chunk={chunk} differs from whole-input scan"
        );
    }

    #[test]
    fn committed_matches_drain_once_and_finish_returns_the_rest() {
        let pat = parse("\\N").expect("pattern parses");
        let whole = b"one 1 two 2\nthree 3 four 4\n";
        let mut s = StreamScanner::new(pat.clone());
        s.push(b"one 1 two 2\nthree 3 fo");
        let early = s.drain_committed();
        assert!(!early.is_empty(), "the line boundary settles the matches before it");
        assert!(s.drain_committed().is_empty(), "a drain hands each match over once");
        s.push(b"ur 4\n");
        let mut all = early;
        all.extend(s.drain_committed());
        all.extend(s.finish());
        assert_eq!(all, scan(&pat, whole));
    }

    /// A stream rebased between pushes reports its later matches from the new
    /// zero, and those plus the distance it moved are the whole input's.
    #[test]
    fn a_rebased_stream_finds_the_matches_the_whole_input_holds() {
        let pat = parse("\\N").expect("pattern parses");
        let whole = b"one 1 two 2\nthree 3 four 4\nfive 5\n";
        let mut s = StreamScanner::new(pat.clone());
        let mut all: Vec<(usize, usize)> = Vec::new();
        let mut origin = 0usize;
        for piece in whole.chunks(5) {
            s.push(piece);
            all.extend(s.drain_committed().into_iter().map(|m| (origin + m.start(), origin + m.end())));
            origin += s.rebase();
        }
        all.extend(s.finish().into_iter().map(|m| (origin + m.start(), origin + m.end())));
        let expected: Vec<(usize, usize)> = scan(&pat, whole).iter().map(|m| (m.start(), m.end())).collect();
        assert_eq!(all, expected);
    }

    /// Under a declared shape, a stream finds what a whole-input scan under
    /// the same shape finds, at every chunk size.
    #[test]
    fn a_stream_under_declared_shapes_finds_what_the_whole_scan_does() {
        let mut shapes = crate::custom::ShapeSet::new();
        shapes.declare("order = `[A-Z]{3}-[0-9]{4}`", crate::custom::Precedence::Before).expect("declare the shape");
        let pat = crate::parser::parse_with_shapes("\\{order}", &shapes).expect("pattern parses");
        let input = b"a ABC-1234 b\nXYZ-0007 c DEF-9000\nnone here\nQRS-0001\n";
        let expected = crate::engine::scan_with_shapes(&pat, input, &shapes);
        assert!(!expected.is_empty());
        for chunk in [1usize, 2, 3, 7, 64] {
            let mut s = StreamScanner::with_shapes(pat.clone(), shapes.clone());
            let mut got = Vec::new();
            for piece in input.chunks(chunk) {
                s.push(piece);
                got.extend(s.drain_committed());
            }
            got.extend(s.finish());
            assert_eq!(got, expected, "chunk {chunk}");
        }
    }

    /// The matches a stream resolves are the ones a scan of the whole input
    /// resolves, registers and bindings under a repetition included, under a
    /// declared shape and with none, at every piece size and every limit.
    #[test]
    fn streamed_captures_are_what_the_whole_input_gives() {
        let mut declared = crate::custom::ShapeSet::new();
        declared.declare("order = `[A-Z]{3}-[0-9]{4}`", crate::custom::Precedence::Before).expect("declare the shape");
        let none = crate::custom::ShapeSet::new();
        let mut text = String::new();
        for i in 0..40 {
            text.push_str(&format!("let v{i} = ABC-{:04} alpha beta;\nthe quick fox {i} XYZ-{:04}\n", i * 7, i * 3));
        }
        let input = text.as_bytes();
        let shaped = |source: &str| crate::parser::parse_with_shapes(source, &declared).expect("the test's own patterns parse");
        let plain = |source: &str| crate::parse(source).expect("the test's own patterns parse");
        let cases = [
            ("\\{order}:o", shaped("\\{order}:o"), &declared),
            ("\"let\" \\W:v \"=\" \\{order}:o", shaped("\"let\" \\W:v \"=\" \\{order}:o"), &declared),
            ("(\\W:w)+ \";\"", plain("(\\W:w)+ \";\""), &none),
            ("\"quick\" \\W:w \\N:n", plain("\"quick\" \\W:w \\N:n"), &none),
            ("raw fox ([0-9]+)", crate::parse_bytes("fox ([0-9]+)").expect("a raw search parses"), &none),
        ];
        for (source, pattern, shapes) in &cases {
            for lists in [false, true] {
                let spans = crate::engine::scan_with_shapes(pattern, input, shapes);
                let whole = if lists {
                    crate::engine::captures_with_shapes_and_lists(pattern, input, shapes, &spans)
                } else {
                    crate::engine::captures_with_shapes(pattern, input, shapes, &spans)
                };
                assert!(whole.len() > 5, "{source} matches the test's input more than five times");
                for piece in [1, 7, 64, 4096] {
                    for limit in [None, Some(1), Some(5)] {
                        let want = &whole[..limit.map_or(whole.len(), |n| n.min(whole.len()))];
                        let got = super::captures_streamed_in(pattern, input, shapes, lists, limit, piece);
                        assert_eq!(got, want, "{source}, lists {lists}, pieces of {piece}, limit {limit:?}");
                    }
                }
            }
        }
    }

    /// Input with no line break: NULs, control bytes and random bytes around
    /// words, numbers and a URL that runs on through NULs to a space.
    fn a_line_with_no_break() -> Vec<u8> {
        let mut input = vec![0u8; 3000];
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        for byte in &mut input[1800..2400] {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = state.to_le_bytes()[3];
        }
        let placed: [(usize, &[u8]); 7] = [
            (100, b"needle"),
            (400, b"\x01\x02word 42 needle\x1b"),
            (900, b"http://x.y/"),
            (1200, b" after (it] {x} <a> word2 needle 7 "),
            (2500, b"word 99 needle"),
            (2700, "caf\u{e9} \u{1F600} needle".as_bytes()),
            (2990, b"needle"),
        ];
        for (at, bytes) in placed {
            input[at..at + bytes.len()].copy_from_slice(bytes);
        }
        input
    }

    /// Over a line with no break the stream cuts inside the line, and its
    /// matches are the whole input's, registers included, at every piece
    /// size.
    #[test]
    fn streamed_captures_over_a_line_with_no_break_are_the_whole_inputs() {
        let input = a_line_with_no_break();
        let none = crate::custom::ShapeSet::new();
        for source in ["\"needle\"", "\\W:w", "\\N:n", "\"word\" \\N:n \"needle\"", "(\\W:w)+ \"needle\""] {
            let pattern = crate::parse(source).expect("the test's own patterns parse");
            let whole = crate::engine::captures(&pattern, &input, &scan(&pattern, &input));
            assert!(!whole.is_empty(), "{source} matches the test's input");
            for piece in [7, 64, 4096] {
                assert_eq!(captures_streamed_in(&pattern, &input, &none, false, None, piece), whole, "{source} in pieces of {piece}");
            }
        }
        // Under a declared shape, which the lex tries at every start.
        let mut declared = crate::custom::ShapeSet::new();
        declared.declare("order = `[A-Z]{3}-[0-9]{4}`", crate::custom::Precedence::Before).expect("declare the shape");
        let mut shaped = input.clone();
        shaped[600..608].copy_from_slice(b"ABC-1234");
        shaped[2950..2958].copy_from_slice(b"XYZ-0007");
        for source in ["\\{order}:o", "\"word\" \\N:n"] {
            let pattern = crate::parser::parse_with_shapes(source, &declared).expect("the test's own patterns parse");
            let spans = crate::engine::scan_with_shapes(&pattern, &shaped, &declared);
            let whole = crate::engine::captures_with_shapes(&pattern, &shaped, &declared, &spans);
            assert!(!whole.is_empty(), "{source} matches the shaped input");
            for piece in [7, 64, 4096] {
                assert_eq!(
                    captures_streamed_in(&pattern, &shaped, &declared, false, None, piece),
                    whole,
                    "{source} under the shape in pieces of {piece}"
                );
            }
        }
        // Under a kind declared from a pattern, which fuses tokens after the lex.
        let mut kinded = crate::custom::ShapeSet::new();
        kinded.declare_kind("pair = \\W \"=\" \\N").expect("declare the kind");
        shaped[640..648].copy_from_slice(b"key = 42");
        let pattern = crate::parser::parse_with_shapes("\\{pair}:p", &kinded).expect("the test's own pattern parses");
        let spans = crate::engine::scan_with_shapes(&pattern, &shaped, &kinded);
        let whole = crate::engine::captures_with_shapes(&pattern, &shaped, &kinded, &spans);
        assert!(!whole.is_empty(), "the kind matches the input");
        for piece in [7, 64, 4096] {
            assert_eq!(captures_streamed_in(&pattern, &shaped, &kinded, false, None, piece), whole, "the kind in pieces of {piece}");
        }
    }

    /// A pattern anchored to a line's start or end streams to the whole
    /// input's matches, registers included, at every piece size, over a line
    /// with no break and over lines that open and close on whitespace: a cut
    /// inside a line keeps the byte before it, so the token after the cut is
    /// not taken for its line's first, and a match whose walk to its line's
    /// end reaches the buffer's end through whitespace waits for the byte that
    /// decides it.
    #[test]
    fn line_anchored_patterns_stream_to_the_whole_inputs_matches() {
        let mut no_break = a_line_with_no_break();
        let placed: [(usize, &[u8]); 3] = [(0, b"  first word"), (1500, b"needle    x"), (1600, b"\x00   needle")];
        for (at, bytes) in placed {
            no_break[at..at + bytes.len()].copy_from_slice(bytes);
        }
        no_break.extend_from_slice(b" last   ");
        let lines = b"  alpha beta\ngamma   delta  \n\tepsilon\n zeta eta theta   iota\nomega".to_vec();
        let none = crate::custom::ShapeSet::new();
        let sources = ["^ \\W:w", "\\W:w $", "^ \\W:a \\W:b", "\"needle\" $", "^ \"needle\"", "^ \\W:w $", "(^ \\W:a) | \\W:b"];
        for (name, input) in [("a line with no break", &no_break), ("lines", &lines)] {
            for source in sources {
                let pattern = crate::parse(source).expect("the test's own patterns parse");
                let whole = crate::engine::captures(&pattern, input, &scan(&pattern, input));
                for piece in [1, 2, 7, 64, 4096] {
                    assert_eq!(
                        captures_streamed_in(&pattern, input, &none, false, None, piece),
                        whole,
                        "{source} over {name} in pieces of {piece}"
                    );
                }
            }
        }
        let first = crate::parse("^ \\W:w").expect("the test's own pattern parses");
        assert_eq!(scan(&first, &no_break).len(), 1, "the line's first word leads it, and no other word does");
        let last = crate::parse("\\W:w $").expect("the test's own pattern parses");
        assert_eq!(scan(&last, &no_break).len(), 1, "the line's last word ends it, and no other word does");
    }

    /// A stream reading the whole input's blob runs never keeps a megabyte of
    /// NULs with no line break whole: it cuts after each settled NUL, keeps
    /// no more than a few pieces, and finds what the whole input's scan finds.
    #[test]
    fn a_line_with_no_break_streams_without_being_kept_whole() {
        let mut input = vec![0u8; 1 << 20];
        input.extend_from_slice(b"needle");
        input.extend(std::iter::repeat_n(0u8, 4096));
        input.extend_from_slice(b"x needle\n");
        for source in ["\"needle\"", "\\W+ \"needle\"", "^ \\W", "\"needle\" $"] {
            let pattern = crate::parse(source).expect("the test's own patterns parse");
            let mut scanner = StreamScanner::new(pattern.clone()).reading_whole_blobs();
            let mut ahead = BlobsAhead::default();
            let mut got: Vec<Span> = Vec::new();
            let mut pushed = 0;
            for piece in input.chunks(4096) {
                pushed += piece.len();
                scanner.add_whole_blobs(&ahead.through(&input, pushed));
                scanner.push(piece);
                got.extend(scanner.drain_committed());
            }
            let peak = scanner.peak_retained();
            got.extend(scanner.finish());
            assert_eq!(got, scan(&pattern, &input), "{source}");
            assert!(peak < 64 * 1024, "{source}: the stream kept {peak} bytes of a line with no break");
        }
        // A set, with a member reading its own lex under a library kind and
        // one anchored to a line's start.
        let set = PatternSet::new(
            ["\"needle\"", "^ \\W", "\\{isbn} \\N?"].iter().map(|s| parse(s).expect("the test's own patterns parse")).collect(),
        );
        let mut scanner = StreamScanner::over_set(set.clone()).reading_whole_blobs();
        let mut ahead = BlobsAhead::default();
        let mut got: Vec<(usize, Span)> = Vec::new();
        let mut pushed = 0;
        for piece in input.chunks(4096) {
            pushed += piece.len();
            scanner.add_whole_blobs(&ahead.through(&input, pushed));
            scanner.push(piece);
            got.extend(scanner.drain_committed_with_members());
        }
        let peak = scanner.peak_retained();
        got.extend(scanner.finish_with_members());
        assert_eq!(got, set.scan(&input), "the set");
        assert!(peak < 64 * 1024, "the set's stream kept {peak} bytes of a line with no break");
    }

    #[test]
    fn metamorphic_equivalence_across_patterns_and_chunk_sizes() {
        let cases: &[(&str, &str)] = &[
            ("\\N \\W", "weight 12 kg\nlen 5 m\nmass 9 g\n"),
            ("\\W:x =x", "the the cat\ndog dog ran\nfoo bar baz\n"),
            ("<\\W:t>.*</=t>", "<a>x</a>\n<b>yy</b>\n<c>z</c>\n"),
            (". ~\"END\"", "begin here END\nmore lines END now\nlast END\n"),
            ("\\W\\B(.*)", "call f(g(x))\nrun h(k(y))\ntail\n"),
            (".*", "anything at all\ngoes here\n"),
            ("@2 \\W", "a, hello, c\nd, world, f\n"),
            ("\\I", "10.0.0.1 host\n192.168.1.1 ok\nfe80::1 v6\n"),
        ];
        for (pat, input) in cases {
            for chunk in [1usize, 2, 3, 5, 7, 13, 64, 1000] {
                assert_stream_equiv(pat, input, chunk);
            }
        }
    }

    /// Strings and char literals at every chunk size stream to the whole
    /// input's matches, with LF and with CRLF line endings: a quote its line
    /// does not close, a string carried over a line by a backslash, a char
    /// literal holding the quote the other kind would open with and one holding
    /// a newline, and a line ending on a quote.
    #[test]
    fn quoted_tokens_stream_as_the_whole_input_reads_them() {
        let input = concat!(
            "say \"no close on this line\n",
            "and \"a string\" here\n",
            "let s = \"carried \\\nover\" ;\n",
            "c = '\"' ; d = \"x\"\n",
            "e = '\n' ; f = \"y\"\n",
            "ends on a quote '\n",
            "'last' \"line\"\n",
        );
        let crlf = input.replace('\n', "\r\n");
        for text in [input, crlf.as_str()] {
            for pattern in ["\\Q", "\\W", "\\Q \\W"] {
                for chunk in [1usize, 2, 3, 5, 7, 11, 16, 64] {
                    assert_stream_equiv(pattern, text, chunk);
                }
            }
        }
    }

    #[test]
    fn guarded_pattern_with_forward_literal_across_a_seam() {
        // The guard literal lands in a later chunk than the match start;
        // a scanner that committed early would wrongly reject the match.
        let input = "alpha\nbeta\nthe needle is END\n";
        for chunk in [1usize, 3, 6, 9, 20] {
            assert_stream_equiv(". ~\"END\"", input, chunk);
        }
    }

    #[test]
    fn a_required_literal_arriving_late_still_finds_its_match() {
        // While a byte string every match must contain is absent, the scanner
        // skips the lex and keeps every byte. A match must contain that string
        // but need not begin at it, so one can start among the retained bytes
        // and reach a literal that arrives chunks later - and a scanner that
        // dropped bytes on the literal's own length would lose exactly those.
        // Small chunks put the literal's own bytes across a join as well.
        let input = "aaa bbb ccc\nddd eee fff\nneedle tail\nggg needle more\n";
        for chunk in [1usize, 2, 3, 7, 16, 64] {
            assert_stream_equiv("\"needle\" \\W", input, chunk);
        }
        // And where it never arrives, the stream must agree that there is
        // nothing: the skip must not invent a match any more than lose one.
        for chunk in [1usize, 3, 16] {
            assert_stream_equiv("\"needle\" \\W", "aaa bbb\nccc ddd\neee fff\n", chunk);
        }
    }

    #[test]
    fn match_spanning_many_chunks_is_not_split() {
        // A single `.*` match runs the length of a line that is far
        // longer than the chunk size; it must not be cut into pieces.
        let line = "x ".repeat(200);
        let input = format!("{line}\n{line}\n");
        for chunk in [1usize, 4, 16, 64] {
            assert_stream_equiv(".*", &input, chunk);
        }
    }

    /// The matches of a stream over `p` fed `input` in chunks of `chunk`, the
    /// committed ones drained and the stream rebased after every push, at the
    /// whole input's offsets.
    fn streamed_with_rebase(p: &Pattern, input: &[u8], chunk: usize) -> Vec<(usize, usize)> {
        let mut s = StreamScanner::new(p.clone());
        let mut all = Vec::new();
        let mut origin = 0usize;
        for piece in input.chunks(chunk) {
            s.push(piece);
            all.extend(s.drain_committed().into_iter().map(|m| (origin + m.start(), origin + m.end())));
            origin += s.rebase();
        }
        all.extend(s.finish().into_iter().map(|m| (origin + m.start(), origin + m.end())));
        all
    }

    /// A raw search streams to the whole input's matches at every chunk size,
    /// rebased after each push or not: empty matches, anchors at the input's
    /// ends and at lines, word edges, characters and stray bytes cut across a
    /// join, and matches a later chunk extends.
    #[test]
    fn a_raw_search_streams_to_the_whole_inputs_matches_at_every_chunk_size() {
        let patterns = [
            "x*", "\\b\\w+\\b", "\\B", "(?-m)^a", "a$", "(?-m)a$", "\\Aa", "a\\z", "^\\w+", ".", "\\xFF+", "caf\u{e9}", "[^a ]+",
            "(a|ab)(c|bcd)", "a.*?b", "\\s+", "\\d{2,}", "(?-s).+", "", "a(?=b)", "a(?!b)", "(?<=a)b", "(?<!a)b", "(?<=caf\u{e9})t",
            "(?<=.)x", "(?<=\\d\\d)\\d", "(\\w)\\1", "(?i)(\u{e9})\\1?", "(a|b)\\1", "(?>a|ab)c?", "a++b", "\\w++\\s", "\\w+(?=\\s)",
            "(?=(\\w+))\\1", "(?!a)\\w", "(?=.*z)a", "(?!.*z)a", "(?<!\\w)\\w+", "(?<=(.))\\s\\1", "(?:(a)|\\1b)+", "(?=)", "(?<=\\n)",
            "a.+?b", "(a.*?)b", "a.*?b|c+", "(?>a).*?b", "a.*?(?=b)", "\\s.*?\\s", "a.*?b\\b", "x.*?\\d\\d",
        ];
        let mut input = Vec::new();
        for _ in 0..3 {
            input.extend_from_slice("a b\ncaf\u{e9}t\u{e9} ".as_bytes());
            input.extend_from_slice(b"\xff\xfe x1234 ab abcd aab\n\xe2\x82 a");
        }
        for src in patterns {
            let p = crate::parse_bytes(src).expect(src);
            let whole = scan(&p, &input);
            let pairs: Vec<(usize, usize)> = whole.iter().map(|m| (m.start(), m.end())).collect();
            for chunk in [1usize, 2, 3, 4, 5, 6, 7, 9, 13, 64, 1000] {
                assert_eq!(scan_chunked(&p, input.chunks(chunk)), whole, "{src} in chunks of {chunk}");
                assert_eq!(streamed_with_rebase(&p, &input, chunk), pairs, "{src} in chunks of {chunk}, rebased");
            }
        }
    }

    /// Every raw search of the oracle's file streams to what a whole-input
    /// search finds, over its input written three times and cut at several
    /// chunk sizes: the drawn patterns put lookaround, references and atomic
    /// groups where a cut has to be safe around them.
    #[test]
    fn the_oracles_raw_searches_stream_to_the_whole_inputs_matches() {
        for (src, input, reading) in crate::oracle::raw_search_cases() {
            let p = crate::PatternBuilder::new(&src).bytes(true).empty_loop(reading).build().expect(&src);
            let long = input.repeat(3);
            let whole = scan(&p, &long);
            let pairs: Vec<(usize, usize)> = whole.iter().map(|m| (m.start(), m.end())).collect();
            for chunk in [1usize, 2, 3, 7] {
                let shown = String::from_utf8_lossy(&long);
                assert_eq!(scan_chunked(&p, long.chunks(chunk)), whole, "{src} over {shown:?} in chunks of {chunk}");
                assert_eq!(streamed_with_rebase(&p, &long, chunk), pairs, "{src} over {shown:?} in chunks of {chunk}, rebased");
            }
        }
    }

    /// A stream over a raw search drops the bytes no match can still reach, so
    /// an input of short matches is held about a chunk at a time, and one whose
    /// match stays open is held whole until it closes.
    #[test]
    fn a_raw_stream_holds_only_what_a_match_can_still_reach() {
        let input = "aab x ".repeat(20_000);
        let p = crate::parse_bytes("a+b").expect("parses");
        let mut s = StreamScanner::new(p.clone());
        let mut got = Vec::new();
        for piece in input.as_bytes().chunks(64) {
            s.push(piece);
            got.extend(s.drain_committed());
        }
        assert!(s.peak_retained() < 128, "held {} bytes at once", s.peak_retained());
        got.extend(s.finish());
        assert_eq!(got, scan(&p, input.as_bytes()));
        let open = format!("a{}z", "x".repeat(10_000));
        let p = crate::parse_bytes("a.*z").expect("parses");
        let mut s = StreamScanner::new(p.clone());
        for piece in open.as_bytes().chunks(64) {
            s.push(piece);
            assert!(s.drain_committed().is_empty(), "nothing commits while the match is open");
        }
        assert_eq!(s.peak_retained(), open.len());
        assert_eq!(s.finish(), scan(&p, open.as_bytes()));
    }

    /// The bytes a stream keeps begin with a whole character, also where a
    /// byte search goes on from inside one, so the characters before them and
    /// those in them add up to the input's.
    #[test]
    fn the_bytes_a_stream_keeps_begin_with_a_whole_character() {
        let input = "a\u{1F600}\u{e9}\u{e9}\n\u{20ac}b \u{1F600}\u{1F600} b\n".repeat(3);
        for src in ["b", "(?<=b)\\n", "[ab]", "\\w", "\\x9F"] {
            let p = crate::parse_bytes(src).expect(src);
            for chunk in [1usize, 2, 3, 5, 8, 13] {
                let mut s = StreamScanner::new(p.clone());
                for piece in input.as_bytes().chunks(chunk) {
                    s.push(piece);
                    assert!(input.is_char_boundary(s.base()), "{src} in chunks of {chunk}: byte {}", s.base());
                }
                assert!(s.base() > 0, "{src} in chunks of {chunk} lets go of what it has read");
            }
        }
    }

    /// Matches by where each starts and ends.
    type Pairs = Vec<(usize, usize)>;

    /// What a stream over the raw search `src` commits from one push of
    /// `input`, and what its end then adds.
    fn committed_then_finished(src: &str, input: &[u8]) -> (Pairs, Pairs) {
        let pairs = |found: Vec<Span>| -> Pairs { found.iter().map(|m| (m.start(), m.end())).collect() };
        let mut s = StreamScanner::new(crate::parse_bytes(src).expect(src));
        s.push(input);
        let committed = pairs(s.drain_committed());
        (committed, pairs(s.finish()))
    }

    /// A raw stream commits a match as soon as the bytes that decide it have
    /// arrived, so the last line of a followed file reports at once on both
    /// engines. A match that can still go on, and a question only the next
    /// byte answers, wait for that byte, and the stream's end settles them.
    #[test]
    fn a_raw_stream_commits_a_match_once_the_bytes_deciding_it_arrive() {
        let whole: [(&str, &[u8]); 4] = [("ERR", b"ERR"), ("\\xFF", b"\xFF"), ("caf\u{e9}", "caf\u{e9}".as_bytes()), ("(?>ERR)", b"ERR")];
        for (src, input) in whole {
            assert_eq!(committed_then_finished(src, input), (vec![(0, input.len())], vec![]), "nothing follows {src}");
        }
        for src in ["\\bERR\\b", "ERR$", "^ERR$", "(E)RR\\b", "(?=E)ERR\\b", "ERR(?=\\n)", "ERR(?!x)", "(?<=^)ERR$", "(?>ERR)\\b"] {
            assert_eq!(committed_then_finished(src, b"ERR\n"), (vec![(0, 3)], vec![]), "a line feed answers {src}");
        }
        for src in ["ER+", "ERR\\b", "ERR$", "ERR\\z", "(E)RR$", "ERR(?=$)", "ERR(?!x)", "(?>ERR)\\b"] {
            assert_eq!(committed_then_finished(src, b"ERR"), (vec![], vec![(0, 3)]), "the next byte decides {src}");
        }
        for src in ["ERR\\n\\z", "ERR\\n?$", "ERR\\s*"] {
            assert_eq!(committed_then_finished(src, b"ERR\n"), (vec![], vec![(0, 4)]), "the next byte decides {src}");
        }
        assert_eq!(committed_then_finished("ERR\\z", b"ERR\n"), (vec![], vec![]), "a byte after the match answers \\z");
        assert_eq!(committed_then_finished(".", b"\xC3"), (vec![], vec![(0, 1)]), "the next byte may finish the character");
        assert_eq!(committed_then_finished(".", b"\xC3\xA9"), (vec![(0, 2)], vec![]));
        assert_eq!(committed_then_finished("\\bcaf\\b", b"caf\xC3"), (vec![], vec![(0, 3)]), "the next byte may finish the word");
        assert_eq!(committed_then_finished("\\bcaf\\b", b"caf\xC3\xA9"), (vec![], vec![]));
    }

    /// A match that ends a lazy span commits once its last byte arrives,
    /// though the span's own reading, ranked below the match, goes on past it;
    /// on both engines, and where an assertion after it reads one byte more,
    /// once that byte arrives. A greedy span waits, since a later byte can
    /// carry it further. A stream of lazy matches holds about a chunk at a
    /// time, where it held the whole input.
    #[test]
    fn a_lazy_span_commits_at_its_first_end() {
        for src in ["a.*?b", "(a.*?)b", "(?>a).*?b", "a.+?b(?!x)"] {
            assert_eq!(committed_then_finished(src, b"xa1\n2b yy"), (vec![(1, 6)], vec![]), "{src} ends its first match at b");
        }
        let pairs = |found: Vec<Span>| -> Pairs { found.iter().map(|m| (m.start(), m.end())).collect() };
        // The last byte of the match decides it, or the byte after it, which a
        // lookahead reads.
        for (src, at_its_end) in [("a.*?b", true), ("(a.*?)b", true), ("a.+?b(?!x)", false)] {
            let mut s = StreamScanner::new(crate::parse_bytes(src).expect(src));
            s.push(b"xa1");
            s.push(b"\n2");
            assert!(s.drain_committed().is_empty(), "{src}: the span has not ended");
            s.push(b"b");
            let with_b = pairs(s.drain_committed());
            s.push(b" ");
            let after = pairs(s.drain_committed());
            let expected: (Pairs, Pairs) = if at_its_end { (vec![(1, 6)], vec![]) } else { (vec![], vec![(1, 6)]) };
            assert_eq!((with_b, after), expected, "{src}");
            s.push(b"yy a3");
            assert!(s.drain_committed().is_empty(), "{src}: a3 has not ended");
            assert!(s.finish().is_empty(), "{src}: a3 never ends");
        }
        assert_eq!(committed_then_finished("a.*b", b"xa1\n2b yy"), (vec![], vec![(1, 6)]), "a greedy span waits for the stream's end");
        for src in ["a.*?b", "(?>a).*?b"] {
            let p = crate::parse_bytes(src).expect(src);
            let input = "a1b ".repeat(1_000);
            let mut s = StreamScanner::new(p.clone());
            let mut got = Vec::new();
            for piece in input.as_bytes().chunks(64) {
                s.push(piece);
                got.extend(s.drain_committed());
            }
            assert!(s.peak_retained() < 128, "{src} held {} bytes at once", s.peak_retained());
            got.extend(s.finish());
            assert_eq!(got, scan(&p, input.as_bytes()), "{src}");
        }
    }

    /// Token patterns with a `(?bytes:...)` leaf: matches that begin and end
    /// inside tokens, a leaf beside token atoms on either side, two leaves in a
    /// row, a leaf alone, and leaves in the sides of a `||` and of a `|>`.
    const LEAF_PATTERNS: [&str; 15] = [
        "(?bytes:[a-z]+) || (?bytes:[a-z]+_[a-z]+)",
        "\\W (?bytes:_) || \\W (?bytes:_) \\W",
        "(?bytes:walk) |> (?bytes:walked)",
        "((?bytes:[a-z]+_) |> \\W) (?bytes:[a-z])",
        "(?bytes:[A-Z]) \\W",
        "\\W (?bytes:_) \\W",
        "\\W (?bytes:ed\\b)",
        "\\N (?bytes:\\.) \\N",
        "\\W (?bytes:\\bed\\b)",
        "(?bytes:\\d+) \\W",
        "(?bytes:o) \\W (?bytes:e)",
        "(?bytes:walk)(?bytes:ed)",
        "(?bytes:a|ab)(?bytes:c)",
        "(?bytes:\\s+-)",
        "(?bytes:ed\\b)",
    ];

    /// A pattern with a `(?bytes:...)` leaf streams to the whole input's
    /// matches at every chunk size, rebased after each push or not, and
    /// commits a match before the stream ends once the bytes deciding it have
    /// arrived.
    #[test]
    fn a_leaf_pattern_streams_to_the_whole_inputs_matches_at_every_chunk_size() {
        let mut input = Vec::new();
        for _ in 0..3 {
            input.extend_from_slice(b"Walked the snake_case_name past v10.0.1 and 3 . 4; 12abc talked -- bed abcd ac  - wOrd ");
            input.extend_from_slice("fooBar caf\u{e9}d walk ed walked home one\n".as_bytes());
        }
        for src in LEAF_PATTERNS {
            let p = parse(src).expect(src);
            assert!(p.settles_by_its_attempts(), "{src} settles by its attempts");
            let whole = scan(&p, &input);
            assert!(!whole.is_empty(), "{src} matches the input");
            let pairs: Pairs = whole.iter().map(|m| (m.start(), m.end())).collect();
            for chunk in [1usize, 2, 3, 5, 7, 13, 64, 1000] {
                assert_eq!(scan_chunked(&p, input.chunks(chunk)), whole, "{src} in chunks of {chunk}");
                assert_eq!(streamed_with_rebase(&p, &input, chunk), pairs, "{src} in chunks of {chunk}, rebased");
            }
            let mut s = StreamScanner::new(p.clone());
            let mut early = 0;
            for piece in input.chunks(16) {
                s.push(piece);
                early += s.drain_committed().len();
            }
            assert!(early > 0, "{src} commits a match before the stream ends");
        }
    }

    /// The leaf patterns stream to the whole scan's matches over each file
    /// `TREX_STREAM_FILES` names, the paths separated by commas.
    #[test]
    #[ignore = "reads the files TREX_STREAM_FILES names, run by name"]
    fn leaf_patterns_stream_to_the_whole_scan_over_the_files_named() {
        let named = std::env::var("TREX_STREAM_FILES").expect("TREX_STREAM_FILES names the files");
        for path in named.split(',') {
            let input = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
            for src in LEAF_PATTERNS {
                let p = parse(src).expect(src);
                let whole = scan(&p, &input);
                for chunk in [13usize, 257, 4096] {
                    assert_eq!(scan_chunked(&p, input.chunks(chunk)), whole, "{src} over {path} in chunks of {chunk}");
                }
                println!("{src} over {path}: {} matches, equal at 13, 257 and 4096", whole.len());
            }
        }
    }

    /// A character cut across two pushes stays undecided until its last byte
    /// arrives, and what follows it then settles at once.
    #[test]
    fn a_raw_stream_waits_for_the_rest_of_a_character() {
        let mut s = StreamScanner::new(crate::parse_bytes("\\bcaf\\b").expect("parses"));
        s.push(b"caf\xC3");
        assert!(s.drain_committed().is_empty());
        s.push(b"\xA9 caf\n");
        let found: Vec<(usize, usize)> = s.drain_committed().iter().map(|m| (m.start(), m.end())).collect();
        assert_eq!(found, [(6, 9)]);
        assert!(s.finish().is_empty());
    }

    /// The bytes of a stream fed `input` in chunks of 64, with what it
    /// committed before its end checked against a whole-input scan.
    fn peak_of_a_stream(src: &str, input: &[u8]) -> usize {
        let p = crate::parse_bytes(src).expect(src);
        let mut s = StreamScanner::new(p.clone());
        let mut got = Vec::new();
        for piece in input.chunks(64) {
            s.push(piece);
            got.extend(s.drain_committed());
        }
        let peak = s.peak_retained();
        got.extend(s.finish());
        assert_eq!(got, scan(&p, input), "{src}");
        peak
    }

    /// A stream over a pattern on the set engine holds what a match can still
    /// reach and what a lookbehind reads back, and no more: an input of short
    /// matches is held about a chunk at a time, whichever construct a pattern
    /// holds; a reading still open when the bytes run out, by a match or by a
    /// lookahead, holds the stream from where it began; and a lookbehind's
    /// reach is kept before the cut.
    #[test]
    fn a_stream_over_the_set_engine_holds_only_what_a_reading_can_still_reach() {
        let short = "aab x ".repeat(20_000);
        for src in ["a+(?=b)", "(?<=aa)b", "(?<!x)a+b", "(a)\\1b", "(?>a+)b", "a++b"] {
            let peak = peak_of_a_stream(src, short.as_bytes());
            assert!(peak < 128, "{src} held {peak} bytes at once");
        }
        let open = format!("a{}z", "x".repeat(10_000));
        assert_eq!(peak_of_a_stream("a(?=.*z)", open.as_bytes()), open.len(), "the lookahead is open until the z");
        assert_eq!(peak_of_a_stream("a(?!.*z)", open.as_bytes()), open.len());
        assert_eq!(peak_of_a_stream("(a)x*\\1?z", open.as_bytes()), open.len(), "the match is open until the z");
        let far = "y".repeat(1000);
        let behind = format!("(?<={far})z");
        let input = format!("{}z{far}z", "x".repeat(5000));
        let peak = peak_of_a_stream(&behind, input.as_bytes());
        assert!(peak > far.len() && peak < far.len() + 128, "held {peak} bytes at once");
    }

    /// A stream over a set holding raw searches beside token patterns finds
    /// what the set finds over the whole input.
    #[test]
    fn a_stream_over_a_set_with_raw_members_finds_what_the_set_does() {
        let set = PatternSet::new(vec![
            crate::parse_bytes("a+b").expect("parses"),
            parse("\\W").expect("parses"),
            crate::parse_bytes("\\d+|\\xFF").expect("parses"),
        ]);
        let input = b"aab ab x12 \xff 345\nab done";
        let whole = set.scan(input);
        for chunk in [1usize, 3, 7, 64] {
            let mut s = StreamScanner::over_set(set.clone());
            let mut got = Vec::new();
            for piece in input.chunks(chunk) {
                s.push(piece);
                got.extend(s.drain_committed_with_members());
            }
            got.extend(s.finish_with_members());
            assert_eq!(got, whole, "chunks of {chunk}");
        }
    }

    /// A stream over a set lexed under declared shapes counts the tokens a
    /// match can still take in the lex its members read: a shape that makes
    /// one token of three plain ones leaves a member's optional token on the
    /// next line in reach, as the whole input's scan finds it.
    #[test]
    fn a_shaped_sets_stream_counts_tokens_in_its_members_lex() {
        let mut shapes = crate::custom::ShapeSet::new();
        shapes.declare("order = `[A-Z]{3}-[0-9]{4}`", crate::custom::Precedence::Before).expect("declare the shape");
        let member = crate::parser::parse_with_shapes("\\{order} \\N?", &shapes).expect("the test's own pattern parses");
        let set = PatternSet::new(vec![member]).under(shapes);
        let input = b"ABC-1234\n42\n";
        let whole = set.scan(input);
        assert_eq!(whole, [(0, Span { start: 0, end: 11 })], "the number on the next line is the match's");
        for chunk in [1usize, 2, 5, 9, 10, 64] {
            let mut s = StreamScanner::over_set(set.clone());
            let mut got = Vec::new();
            for piece in input.chunks(chunk) {
                s.push(piece);
                got.extend(s.drain_committed_with_members());
            }
            got.extend(s.finish_with_members());
            assert_eq!(got, whole, "chunks of {chunk}");
        }
    }

    /// A stream over a set keeps a member's match inside another member's
    /// committed one: each member resumes after its own last match, as a
    /// whole scan of the set selects each member's matches apart.
    #[test]
    fn a_sets_stream_keeps_a_members_match_inside_anothers() {
        let set = PatternSet::new(vec![
            parse("\"let\" \\W \"=\"").expect("the test's own pattern parses"),
            parse("\\W \"=\"").expect("the test's own pattern parses"),
        ]);
        let input = b"let x =\nfoo\n";
        let whole = set.scan(input);
        assert_eq!(whole, [(0, Span { start: 0, end: 7 }), (1, Span { start: 4, end: 7 })], "both members match");
        for chunk in [1usize, 2, 3, 5, 8, 64] {
            let mut s = StreamScanner::over_set(set.clone());
            let mut got = Vec::new();
            for piece in input.chunks(chunk) {
                s.push(piece);
                got.extend(s.drain_committed_with_members());
            }
            got.extend(s.finish_with_members());
            assert_eq!(got, whole, "chunks of {chunk}");
        }
    }

    /// A stream over a set counts the tokens a match of a member naming a
    /// library kind can still take in that member's own lex: the kind makes
    /// one token of an ISBN the lex the other members share reads as several,
    /// so the number on the next line is still in reach, as the whole input's
    /// scan finds it.
    #[test]
    fn a_sets_stream_counts_a_library_kind_members_tokens_in_its_own_lex() {
        let word = parse("\"word\"").expect("the test's own pattern parses");
        let member = parse("\\{isbn} \\N?").expect("the test's own pattern parses");
        let set = PatternSet::new(vec![word, member]);
        let input = b"978-0-306-40615-7\n42\n";
        let whole = set.scan(input);
        assert_eq!(whole, [(1, Span { start: 0, end: 20 })], "the number on the next line is the match's");
        for chunk in [1usize, 2, 5, 18, 19, 64] {
            let mut s = StreamScanner::over_set(set.clone());
            let mut got = Vec::new();
            for piece in input.chunks(chunk) {
                s.push(piece);
                got.extend(s.drain_committed_with_members());
            }
            got.extend(s.finish_with_members());
            assert_eq!(got, whole, "chunks of {chunk}");
        }
    }

    #[test]
    fn no_newline_input_still_equivalent() {
        // No safe boundary exists, so everything retains until finish;
        // the result must still match the whole-input scan.
        assert_stream_equiv("\\W:x =x", "the the cat dog dog", 3);
    }
}
