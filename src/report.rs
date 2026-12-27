//! The text a scan's report is made of, for every surface that writes one:
//! a match as a JSON object, its registers as JSON with each typed value
//! beside its text, an explanation as JSON, a match as the one-input report
//! writes it, and a line of an input with the matches in it painted; and the
//! reports built from them, each line handed to a sink the surface supplies,
//! so the command line and every module write one report the same way.

use crate::ast::Pattern;
use crate::engine::{Match, WideSpan};
use crate::explain::{Explainer, Explanation};
use crate::files::LineIndex;
use crate::paint::{Painter, Role};
use crate::records::RecordUnit;
use crate::token::{Token, TokenKind};

/// Which member of a set made each match of a report, parallel to the
/// matches, and the set the names come from.
#[derive(Clone, Copy)]
pub struct Members<'a> {
    /// The set the scan ran.
    pub set: &'a crate::PatternSet,
    /// The member that made each match, in the report's order.
    pub of: &'a [usize],
}

impl Members<'_> {
    /// The name of the member that made match `k`.
    #[must_use]
    pub fn name(&self, k: usize) -> String {
        self.set.name(self.of[k])
    }
}

/// How a report explains its matches: an explainer for each pattern with a
/// match, and the route the scan took.
pub struct Explaining<'a> {
    explainers: Vec<Option<Explainer<'a>>>,
    route: &'a str,
}

impl<'a> Explaining<'a> {
    /// Explainers over `input` for the patterns whose matches the report
    /// writes: the first pattern where `members` is `None`, every member
    /// with a match otherwise. `count` is how many patterns the scan ran and
    /// `pattern` gives each by its place.
    #[must_use]
    pub fn over<'p>(
        count: usize,
        pattern: impl Fn(usize) -> &'p Pattern,
        input: &'a [u8],
        shapes: &crate::ShapeSet,
        members: Option<Members<'_>>,
        route: &'a str,
    ) -> Self {
        let mut explainers: Vec<Option<Explainer<'a>>> = (0..count).map(|_| None).collect();
        let mut present: Vec<usize> = members.map_or_else(|| vec![0], |ms| ms.of.to_vec());
        present.sort_unstable();
        present.dedup();
        for i in present {
            explainers[i] = Some(Explainer::new(pattern(i), input, shapes));
        }
        Explaining { explainers, route }
    }

    /// The explanation of match `k` of the report, under the pattern that
    /// made it.
    #[must_use]
    pub fn explain(&self, m: &Match, members: Option<Members<'_>>, k: usize) -> Explanation {
        let i = members.map_or(0, |ms| ms.of[k]);
        self.explainers[i].as_ref().expect("an explainer for every pattern with a match").explain(m, self.route)
    }
}

/// The members a match object carries beyond its span, text and captures:
/// `pattern`, the set member that made it, and `explain`, its explanation,
/// where the report has them.
#[must_use]
pub fn json_extras(
    m: &Match,
    members: Option<Members<'_>>,
    k: usize,
    explaining: Option<&Explaining<'_>>,
) -> Option<String> {
    json_extras_with(m, members, k, explaining, None)
}

/// [`json_extras`] with `longest_end` first among the members, the match's
/// longest end as the report counts its offsets, where the report asked for it.
#[must_use]
pub fn json_extras_with(
    m: &Match,
    members: Option<Members<'_>>,
    k: usize,
    explaining: Option<&Explaining<'_>>,
    longest_end: Option<usize>,
) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(end) = longest_end {
        parts.push(format!("\"longest_end\":{end}"));
    }
    if let Some(ms) = members {
        parts.push(format!("\"pattern\":\"{}\"", json_escape(&ms.name(k))));
    }
    if let Some(ex) = explaining {
        parts.push(explanation_json(&ex.explain(m, members, k)));
    }
    if parts.is_empty() { None } else { Some(parts.join(",")) }
}

/// The lines an explanation adds under a match in a text report: the kinds
/// it spans, the guard each guarded kind passed, each axis reading, and the
/// route.
#[must_use]
pub fn explanation_lines(e: &Explanation) -> Vec<String> {
    let tokens: Vec<String> = e.tokens.iter().map(|(kind, text)| format!("{kind} {text:?}")).collect();
    let mut out = vec![format!("  tokens: {}", tokens.join(", "))];
    for guard in &e.guards {
        out.push(format!("  guard: {guard}"));
    }
    for r in &e.readings {
        out.push(format!("  {}: {} {:?}", r.axis, r.value, r.text));
    }
    out.push(format!("  route: {}", e.route));
    out
}

/// The one-input text report, a line at a time into `out`: `[start..end]`
/// and the match's text, its captures and its member, each explanation under
/// its match; `no match` where there are none. The offsets are the ones
/// `index` gives, the whole input's where `input` is a window of it.
pub fn human_report(
    input: &[u8],
    matches: &[Match],
    index: &LineIndex,
    painter: &Painter,
    members: Option<Members<'_>>,
    explaining: Option<&Explaining<'_>>,
    out: &mut dyn FnMut(&str),
) {
    human_report_with(input, matches, index, painter, members, explaining, None, out);
}

/// [`human_report`] with each match's longest end after its text, where
/// `longest` holds them, byte offsets into `input` parallel to `matches`.
///
/// # Panics
///
/// `longest` is shorter than `matches`.
// The eight are `human_report`'s seven and the ends.
#[allow(clippy::too_many_arguments)]
pub fn human_report_with(
    input: &[u8],
    matches: &[Match],
    index: &LineIndex,
    painter: &Painter,
    members: Option<Members<'_>>,
    explaining: Option<&Explaining<'_>>,
    longest: Option<&[usize]>,
    out: &mut dyn FnMut(&str),
) {
    if matches.is_empty() {
        out("no match");
        return;
    }
    for (k, m) in matches.iter().enumerate() {
        let name = members.map(|ms| ms.name(k));
        let reach = longest.map(|ends| index.offset(ends[k]));
        out(&format!(
            "[{}..{}] {}",
            index.offset(m.start),
            index.offset(m.end),
            match_text_with(input, m, painter, name.as_deref(), reach)
        ));
        if let Some(ex) = explaining {
            for line in explanation_lines(&ex.explain(m, members, k)) {
                out(&line);
            }
        }
    }
}

/// The one-input JSON report: an array of match objects, each carrying its
/// member where the scan ran a set and its explanation where the report
/// explains, their offsets the ones `index` gives.
#[must_use]
pub fn json_report(
    input: &[u8],
    matches: &[Match],
    index: &LineIndex,
    members: Option<Members<'_>>,
    explaining: Option<&Explaining<'_>>,
    values: Option<&ValueView<'_>>,
) -> String {
    json_report_with(input, matches, index, members, explaining, values, None)
}

/// [`json_report`] with each match's `longest_end`, where `longest` holds them,
/// byte offsets into `input` parallel to `matches`.
///
/// # Panics
///
/// `longest` is shorter than `matches`.
#[must_use]
pub fn json_report_with(
    input: &[u8],
    matches: &[Match],
    index: &LineIndex,
    members: Option<Members<'_>>,
    explaining: Option<&Explaining<'_>>,
    values: Option<&ValueView<'_>>,
    longest: Option<&[usize]>,
) -> String {
    let mut out = String::from("[");
    for (k, m) in matches.iter().enumerate() {
        if k > 0 {
            out.push(',');
        }
        let extra = json_extras_with(m, members, k, explaining, longest.map(|ends| index.offset(ends[k])));
        out.push_str(&match_json(input, m, None, index.offset(0), extra.as_deref(), values));
    }
    out.push(']');
    out
}

/// The lines report, a line at a time into `out`: with `invert` the lines no
/// match touches, each selected, with the lines `context` carries around
/// each and a `--` between groups that do not touch; otherwise every line,
/// the touched ones selected with their matches painted and the rest carried
/// along. `max_count` caps the selected lines. Where `context` names records
/// that play the part of lines, a record is selected or carried whole and
/// `max_count` counts records.
///
/// # Errors
///
/// What the records of the unit `context` names report: see
/// [`RecordUnit::records`].
// The nine are one report: where it came from, the input and its line index,
// the matches, the two flags that choose the lines, the context, the painter
// and the sink.
#[allow(clippy::too_many_arguments)]
pub fn lines_report(
    prefix: Option<&str>,
    input: &[u8],
    matches: &[Match],
    index: &LineIndex,
    invert: bool,
    max_count: Option<usize>,
    context: &Context<'_>,
    painter: &Painter,
    out: &mut dyn FnMut(&str),
) -> Result<(), String> {
    let mut text = |line: &[u8]| out(&String::from_utf8_lossy(line));
    lines_report_bytes(prefix, input, matches, index, invert, max_count, context, painter, &mut text)
}

/// [`lines_report`] with each line handed over as bytes, the input's own kept
/// as they are, UTF-8 or not.
///
/// # Errors
///
/// As [`lines_report`].
// The nine are the same report as `lines_report`'s.
#[allow(clippy::too_many_arguments)]
pub fn lines_report_bytes(
    prefix: Option<&str>,
    input: &[u8],
    matches: &[Match],
    index: &LineIndex,
    invert: bool,
    max_count: Option<usize>,
    context: &Context<'_>,
    painter: &Painter,
    out: &mut dyn FnMut(&[u8]),
) -> Result<(), String> {
    // Lexed here rather than taken from the scan, because a scan that
    // answered on a byte route never lexed at all: the kinds are what the
    // report needs, and only a report that paints them needs the lex.
    let tokens = if painter.paints_kinds() { crate::lexer::lex(input) } else { Vec::new() };
    if invert {
        let mut last: Option<usize> = None;
        for g in grep_lines(input, matches, index, context, true, max_count)? {
            if context.any() && last.is_some_and(|l| g.line > l + 1) {
                out(b"--");
            }
            out(&painted_line_bytes(prefix, input, index, g.line, g.selected, &[], painter, &tokens));
            last = Some(g.line);
        }
        return Ok(());
    }
    let spans: Vec<(usize, usize)> = matches
        .iter()
        .map(|m| (index.line_of(m.start), index.line_of(m.end.saturating_sub(1).max(m.start))))
        .collect();
    // The matches touching each line, as a range of them.
    let mut here_of: Vec<std::ops::Range<usize>> = Vec::with_capacity(index.lines());
    let mut from = 0usize;
    for line in 0..index.lines() {
        while from < matches.len() && spans[from].1 < line {
            from += 1;
        }
        let mut to = from;
        while to < matches.len() && spans[to].0 <= line {
            to += 1;
        }
        here_of.push(from..to);
    }
    let groups = LineGroups::of(index, context.entries);
    let mut selected = vec![false; groups.spans.len()];
    let mut selected_so_far = 0usize;
    for (g, lines) in groups.spans.iter().enumerate() {
        if lines.clone().any(|l| !here_of[l].is_empty()) && !max_count.is_some_and(|n| selected_so_far >= n) {
            selected[g] = true;
            selected_so_far += 1;
        }
    }
    for (line, here) in here_of.iter().enumerate() {
        let picked = selected[groups.of_line[line]];
        out(&painted_line_bytes(prefix, input, index, line, picked, if picked { &matches[here.clone()] } else { &[] }, painter, &tokens));
    }
    Ok(())
}

/// The header `trex head`, `trex tail` and `trex lines` print above an
/// input's lines where they read several, as the coreutils head and tail
/// print it.
#[must_use]
pub fn listing_header(name: &str, painter: &Painter) -> String {
    format!("==> {} <==", painter.paint(Role::Path, name))
}

/// The lines of a window numbered as `trex head -n`, `trex tail -n` and
/// `trex lines -n` print them, a line at a time into `out`: `N:text`, the
/// number the one `index` gives, which is the input's own where the window is
/// part of one, painted as a context line is. An empty window prints nothing.
pub fn numbered_lines(input: &[u8], index: &LineIndex, painter: &Painter, out: &mut dyn FnMut(&str)) {
    if input.is_empty() {
        return;
    }
    // As in the lines report: lexed only where the painter paints kinds.
    let tokens = if painter.paints_kinds() { crate::lexer::lex(input) } else { Vec::new() };
    for line in 0..index.lines() {
        let (s, e) = index.line_span(line);
        out(&format!(
            "{}{}{}",
            painter.paint(Role::Line, &index.number(line).to_string()),
            painter.paint(Role::Separator, ":"),
            painter.paint_kinds(input, s..e, &tokens)
        ));
    }
}

/// What a text report prints around each match: on each side a count of
/// lines, or the rest of the record of a unit that holds the match.
pub struct Context<'a> {
    /// The lines printed ahead of each match's line.
    pub before: usize,
    /// The lines printed after it.
    pub after: usize,
    /// The unit whose record holding each match is printed, and whether its
    /// part ahead of the match and its part after are printed in place of
    /// that side's count.
    pub record: Option<(&'a RecordUnit, bool, bool)>,
    /// The records that play the part of lines, as a log's entries do under
    /// the entry default: a report selects such a record whole, every line
    /// of it, and counts `before` and `after` in records. `None` where each
    /// line plays its own part.
    pub entries: Option<&'a [(usize, usize)]>,
}

/// The lines of an input in the groups a report selects and counts its
/// context in: each line a group of its own, or where records play the part
/// of lines, each record's lines one group, a line no record holds a group
/// of its own.
struct LineGroups {
    /// Each group's lines, as a range of zero-based lines, in order.
    spans: Vec<std::ops::Range<usize>>,
    /// The group each line is in.
    of_line: Vec<usize>,
}

impl LineGroups {
    /// The groups of `index`'s lines that `entries` makes.
    fn of(index: &LineIndex, entries: Option<&[(usize, usize)]>) -> LineGroups {
        let lines = index.lines();
        let mut groups = LineGroups { spans: Vec::new(), of_line: Vec::with_capacity(lines) };
        for &(s, e) in entries.unwrap_or(&[]) {
            let first = index.line_of(s);
            let end = (index.line_of(e.saturating_sub(1).max(s)) + 1).min(lines);
            if first < groups.of_line.len() || first >= end {
                continue;
            }
            groups.alone_to(first);
            groups.of_line.extend(std::iter::repeat_n(groups.spans.len(), end - first));
            groups.spans.push(first..end);
        }
        groups.alone_to(lines);
        groups
    }

    /// Each line from the first no group holds up to `upto` a group of its
    /// own.
    fn alone_to(&mut self, upto: usize) {
        while self.of_line.len() < upto {
            let line = self.of_line.len();
            self.of_line.push(self.spans.len());
            self.spans.push(line..line + 1);
        }
    }

    /// The lines from the group `before` groups ahead of line `line`'s to
    /// the one `after` groups past it, as zero-based lines from and to.
    fn around(&self, line: usize, before: usize, after: usize) -> (usize, usize) {
        match self.of_line.get(line) {
            Some(&g) => (self.spans[g.saturating_sub(before)].start, self.spans[(g + after).min(self.spans.len() - 1)].end),
            None => (line.saturating_sub(before), (line + 1 + after).min(self.of_line.len().max(line + 1))),
        }
    }
}

impl Context<'_> {
    /// Whether anything is printed around a match.
    #[must_use]
    pub fn any(&self) -> bool {
        self.before > 0 || self.after > 0 || self.record.is_some()
    }

    /// The zero-based lines from `from` up to `to` that a match on line
    /// `line` spanning `span` is shown among: each side its count of lines,
    /// or where the side names the unit, the rest of the innermost record of
    /// `records` holding the match, the record's own lines. A match inside no
    /// record of the unit adds nothing on that side.
    #[must_use]
    pub fn lines(
        &self,
        index: &LineIndex,
        records: Option<&[(usize, usize)]>,
        line: usize,
        span: (usize, usize),
    ) -> (usize, usize) {
        let mut from = line.saturating_sub(self.before);
        let mut to = (line + 1 + self.after).min(index.lines().max(line + 1));
        if let (Some((_, ahead, behind)), Some(records)) = (self.record, records) {
            // The innermost record holding the match is the last one to open
            // at or before it among those that close after it.
            let holding = records
                .iter()
                .filter(|&&(s, e)| s <= span.0 && span.1 <= e)
                .max_by_key(|&&(s, e)| (s, std::cmp::Reverse(e)));
            let (first, last) = match holding {
                Some(&(s, e)) => {
                    (index.line_of(s), (index.line_of(e.saturating_sub(1).max(s)) + 1).min(index.lines()))
                }
                None => (line, line + 1),
            };
            if ahead {
                from = first.min(line);
            }
            if behind {
                to = last.max(line + 1);
            }
        }
        (from, to)
    }
}

/// The lines a report shows around each match of one input: on each side
/// the count `context` gives, taken in the groups its records make where
/// records play the part of lines, and where a side names a unit, the rest
/// of the record of that unit holding the match. Read once for the input,
/// since every match asks the same groups and records.
pub struct LinesAround<'c> {
    context: &'c Context<'c>,
    groups: LineGroups,
    records: Option<Vec<(usize, usize)>>,
}

impl<'c> LinesAround<'c> {
    /// The groups and the records `context` reads over `input`.
    ///
    /// # Errors
    ///
    /// What the records of the unit `context` names report: see
    /// [`RecordUnit::records`].
    pub fn of(input: &[u8], index: &LineIndex, context: &'c Context<'c>) -> Result<LinesAround<'c>, String> {
        let records = match context.record {
            Some((unit, _, _)) => Some(unit.records(input)?),
            None => None,
        };
        Ok(LinesAround { context, groups: LineGroups::of(index, context.entries), records })
    }

    /// The zero-based lines from `from` up to `to` that a match on line
    /// `line` spanning `span` is shown among: from the group the context's
    /// count reaches ahead of the match's to the one it reaches past it,
    /// and the record of the unit a side names that holds the match.
    #[must_use]
    pub fn of_match(&self, index: &LineIndex, line: usize, span: (usize, usize)) -> (usize, usize) {
        let (count_from, count_to) = self.groups.around(line, self.context.before, self.context.after);
        let alone = Context { before: 0, after: 0, record: self.context.record, entries: None };
        let (record_from, record_to) = alone.lines(index, self.records.as_deref(), line, span);
        (count_from.min(record_from), count_to.max(record_to))
    }
}

/// A line's significant extent, as offsets within it: from its first
/// non-whitespace byte to just past its last, and empty at its end where it
/// holds nothing else.
fn significant_span(line: &[u8]) -> (usize, usize) {
    match std::str::from_utf8(line) {
        Ok(text) => {
            let start = text.len() - text.trim_start().len();
            (start, start + text.trim().len())
        }
        Err(_not_utf8) => {
            let start = line.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(line.len());
            let end = line.iter().rposition(|b| !b.is_ascii_whitespace()).map_or(start, |p| p + 1);
            (start, end)
        }
    }
}

/// Whether `m` covers its line's significant extent, from the line's first
/// non-whitespace byte to just past its last: what `-x`, `-WholeLine` and
/// `whole_line=` keep.
#[must_use]
pub fn covers_its_line(input: &[u8], index: &LineIndex, m: &Match) -> bool {
    let (s, e) = index.line_span(index.line_of(m.start));
    let (from, to) = significant_span(&input[s..e]);
    m.start == s + from && m.end == s + to
}

/// The zero-based lines no match of `matches` touches, in order: a match
/// touches every line from the one it starts on to the one holding its last
/// byte.
#[must_use]
pub fn untouched_lines<'m>(matches: impl IntoIterator<Item = &'m Match>, index: &LineIndex) -> Vec<usize> {
    let mut touched = vec![false; index.lines()];
    for m in matches {
        let last = index.line_of(m.end.saturating_sub(1).max(m.start));
        for slot in touched.iter_mut().take(last + 1).skip(index.line_of(m.start)) {
            *slot = true;
        }
    }
    touched.iter().enumerate().filter(|(_, t)| !**t).map(|(line, _)| line).collect()
}

/// One line of a grep: its zero-based number, whether the grep selected it
/// or carries it as context, and the matches that start on it, as a range of
/// the matches the grep read; empty for a context line and for a line
/// selected because no match touches it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrepLine {
    pub line: usize,
    pub selected: bool,
    pub matches: std::ops::Range<usize>,
}

/// The lines a grep over `input` gives, in order and each once: the lines
/// a match of `matches` starts on, its first `max_count` matches where one is
/// given, or under `invert` the lines no match touches, the first
/// `max_count` of them; and the lines `context` carries around each, a line
/// that is selected never coming back as context. A match over several lines
/// belongs to the one it starts on. `matches` are in position order. Where
/// `context` names records that play the part of lines, each line plays its
/// record's part: a match selects every line of its record, `invert` selects
/// the records no match touches, and the context is counted in records.
///
/// # Errors
///
/// What the records of the unit `context` names report: see
/// [`RecordUnit::records`].
pub fn grep_lines(
    input: &[u8],
    matches: &[Match],
    index: &LineIndex,
    context: &Context<'_>,
    invert: bool,
    max_count: Option<usize>,
) -> Result<Vec<GrepLine>, String> {
    let lines = index.lines();
    let groups = LineGroups::of(index, context.entries);
    // The lines a kept match starts on, each with its matches, and the groups
    // the grep selects.
    let mut match_lines: Vec<(usize, std::ops::Range<usize>)> = Vec::new();
    let mut chosen: Vec<usize> = Vec::new();
    if invert {
        let cap = max_count.unwrap_or(usize::MAX);
        let mut touched = vec![false; lines];
        for m in matches {
            let last = index.line_of(m.end.saturating_sub(1).max(m.start));
            for slot in touched.iter_mut().take(last + 1).skip(index.line_of(m.start)) {
                *slot = true;
            }
        }
        chosen.extend((0..groups.spans.len()).filter(|&g| groups.spans[g].clone().all(|l| !touched[l])).take(cap));
    } else {
        let kept = max_count.map_or(matches.len(), |n| n.min(matches.len()));
        let mut k = 0;
        while k < kept {
            let line = index.line_of(matches[k].start);
            let from = k;
            while k < kept && index.line_of(matches[k].start) == line {
                k += 1;
            }
            match_lines.push((line, from..k));
            if let Some(&g) = groups.of_line.get(line)
                && chosen.last() != Some(&g)
            {
                chosen.push(g);
            }
        }
    }
    // Each line's part in the grep: none, context, or selected.
    let mut part = vec![0u8; lines];
    for &g in &chosen {
        for slot in &mut part[groups.spans[g].clone()] {
            *slot = 2;
        }
    }
    if context.any() {
        let mut carry = |from: usize, to: usize| {
            for slot in part.iter_mut().take(to).skip(from) {
                if *slot == 0 {
                    *slot = 1;
                }
            }
        };
        let starts: Vec<usize> = if invert {
            chosen.iter().map(|&g| groups.spans[g].start).collect()
        } else {
            match_lines.iter().map(|(line, _)| *line).collect()
        };
        for line in starts {
            let (from, to) = groups.around(line, context.before, context.after);
            carry(from, to);
        }
        if let Some((unit, _, _)) = context.record {
            let records = unit.records(input)?;
            let alone = Context { before: 0, after: 0, record: context.record, entries: None };
            // Around each match, or around each selected group where no match
            // made it.
            let spans: Vec<(usize, usize)> = if invert {
                chosen
                    .iter()
                    .map(|&g| {
                        let r = &groups.spans[g];
                        (index.line_span(r.start).0, index.line_span(r.end - 1).1)
                    })
                    .collect()
            } else {
                match_lines.iter().flat_map(|(_, range)| matches[range.clone()].iter().map(|m| (m.start, m.end))).collect()
            };
            for span in spans {
                let (from, to) = alone.lines(index, Some(&records), index.line_of(span.0), span);
                carry(from, to);
            }
        }
    }
    let mut out = Vec::new();
    let mut next = match_lines.iter().peekable();
    for (line, &p) in part.iter().enumerate() {
        match p {
            0 => {}
            1 => out.push(GrepLine { line, selected: false, matches: 0..0 }),
            _ => {
                while next.peek().is_some_and(|(l, _)| *l < line) {
                    next.next();
                }
                let matches = match next.peek() {
                    Some((l, range)) if *l == line => range.clone(),
                    _ => 0..0,
                };
                out.push(GrepLine { line, selected: true, matches });
            }
        }
    }
    Ok(out)
}

/// The text report with context, a line at a time into `out`: each match as
/// `line:col: text`, with the context's lines above its first line and below
/// it as `line-text`, a `--` between groups of lines that do not touch, and
/// no context line printed twice or where a match line will be. A prefix
/// names the input ahead of each line, an explainer puts the match's
/// explanation under its line, and the painter colors the path, the numbers,
/// the separators and the match. Where `context` names records that play the
/// part of lines, every other line of a match's record prints as selected,
/// `line:text`, and the context is counted in records.
///
/// # Errors
///
/// What the records of the unit `context` names report: see
/// [`RecordUnit::records`].
// The nine are one report: where it came from, the input and its line index,
// the matches, what surrounds them, the painter, the members and the
// explainer that annotate them, and the sink.
#[allow(clippy::too_many_arguments)]
pub fn context_report(
    prefix: Option<&str>,
    input: &[u8],
    matches: &[Match],
    index: &LineIndex,
    context: &Context<'_>,
    painter: &Painter,
    members: Option<Members<'_>>,
    explaining: Option<&Explaining<'_>>,
    out: &mut dyn FnMut(&str),
) -> Result<(), String> {
    let mut text = |line: &[u8]| out(&String::from_utf8_lossy(line));
    context_report_bytes(prefix, input, matches, index, context, painter, members, explaining, None, &mut text)
}

/// [`context_report`] with each line handed over as bytes, a context line's
/// own kept as they are, UTF-8 or not, and each match's longest end after its
/// text, where `longest` holds them, byte offsets into `input` parallel to
/// `matches`.
///
/// # Errors
///
/// As [`context_report`].
///
/// # Panics
///
/// `longest` is shorter than `matches`.
// The ten are the same report as `context_report`'s and the ends.
#[allow(clippy::too_many_arguments)]
pub fn context_report_bytes(
    prefix: Option<&str>,
    input: &[u8],
    matches: &[Match],
    index: &LineIndex,
    context: &Context<'_>,
    painter: &Painter,
    members: Option<Members<'_>>,
    explaining: Option<&Explaining<'_>>,
    longest: Option<&[usize]>,
    out: &mut dyn FnMut(&[u8]),
) -> Result<(), String> {
    let match_lines: Vec<usize> = matches.iter().map(|m| index.line_of(m.start)).collect();
    let around = LinesAround::of(input, index, context)?;
    // Every line of a group holding a match prints as selected.
    let mut picked = vec![false; index.lines()];
    for &line in &match_lines {
        if let Some(&g) = around.groups.of_line.get(line) {
            for slot in &mut picked[around.groups.spans[g].clone()] {
                *slot = true;
            }
        }
    }
    // As in the lines report: lexed here because a scan that answered on a
    // byte route never lexed, and only a report that paints kinds needs the lex.
    let tokens = if painter.paints_kinds() { crate::lexer::lex(input) } else { Vec::new() };
    let mut last_printed: Option<usize> = None;
    let sep = |s: &str| painter.paint(Role::Separator, s);
    let context_line = |line: usize, out: &mut dyn FnMut(&[u8])| {
        let (s, e) = index.line_span(line);
        let number = painter.paint(Role::Line, &index.number(line).to_string());
        let mark = if picked.get(line).copied().unwrap_or(false) { sep(":") } else { sep("-") };
        let mut written = match prefix {
            Some(p) => format!("{}{mark}{number}{mark}", painter.paint(Role::Path, p)),
            None => format!("{number}{mark}"),
        }
        .into_bytes();
        written.extend(painter.paint_kinds_bytes(input, s..e, &tokens));
        out(&written);
    };
    for (k, (m, &line)) in matches.iter().zip(&match_lines).enumerate() {
        let (line1, col) = index.line_col(input, m.start);
        let (from, to) = around.of_match(index, line, (m.start, m.end));
        if context.any()
            && let Some(last) = last_printed
            && from > last + 1
        {
            out(b"--");
        }
        for l in from..line {
            if last_printed.is_some_and(|last| l <= last) || match_lines.binary_search(&l).is_ok() {
                continue;
            }
            context_line(l, &mut *out);
            last_printed = Some(l);
        }
        let place = format!(
            "{}{}{}{} ",
            painter.paint(Role::Line, &line1.to_string()),
            sep(":"),
            painter.paint(Role::Column, &col.to_string()),
            sep(":")
        );
        let name = members.map(|ms| ms.name(k));
        let reach = longest.map(|ends| index.offset(ends[k]));
        let text = match_text_with(input, m, painter, name.as_deref(), reach);
        match prefix {
            Some(p) => out(format!("{}{}{place}{text}", painter.paint(Role::Path, p), sep(":")).as_bytes()),
            None => out(format!("{place}{text}").as_bytes()),
        }
        if let Some(ex) = explaining {
            for said in explanation_lines(&ex.explain(m, members, k)) {
                out(said.as_bytes());
            }
        }
        last_printed = Some(line);
        for l in line + 1..to {
            if match_lines.binary_search(&l).is_ok() {
                continue;
            }
            context_line(l, &mut *out);
            last_printed = Some(l);
        }
    }
    Ok(())
}

/// What a report needs to write a typed register's value: which kind each
/// register binds, how a value is spelled, and the clock that places a
/// timestamp carrying no zone or no year.
///
/// The kinds come from the pattern and the values from each match, so this
/// is built once a scan and read once a register.
pub struct ValueView<'a> {
    /// Each register's name and the one kind it binds, or `None` where it
    /// binds no single kind.
    pub kinds: &'a [(String, Option<TokenKind>)],
    /// How a value is spelled.
    pub style: crate::typed::ValueStyle,
    /// The clock a timestamp with no zone or no year is placed by.
    pub clock: crate::Clock,
}

impl ValueView<'_> {
    /// The kind `name` binds, or `None` where it binds no single kind and so
    /// has no one value to report.
    fn kind_of(&self, name: &str) -> Option<TokenKind> {
        self.kinds.iter().find(|(n, _)| n == name).and_then(|(_, k)| *k)
    }
}

/// `s` escaped to go between the quotes of a JSON string.
#[must_use]
pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    push_json_escaped(&mut out, s);
    out
}

/// Writes `s`, escaped as [`json_escape`] escapes it, to the end of `out`.
#[doc(hidden)]
pub fn push_json_escaped(out: &mut String, s: &str) {
    // The bytes escaped are characters of one byte each, so the runs between them
    // are whole characters.
    let mut run = 0;
    for (at, byte) in s.bytes().enumerate() {
        let escape = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\t' => "\\t",
            0x00..=0x1F => "\\u",
            _ => continue,
        };
        out.push_str(&s[run..at]);
        out.push_str(escape);
        if escape == "\\u" {
            std::fmt::Write::write_fmt(out, format_args!("{byte:04x}")).expect("a String takes every write");
        }
        run = at + 1;
    }
    out.push_str(&s[run..]);
}

/// The JSON members `bytes`, a part of an input, is written as: under `name`
/// as text, each ill-formed part U+FFFD, and where they are not UTF-8, `bytes`
/// beside it, the bytes themselves in base64.
#[must_use]
pub fn text_members(name: &str, bytes: &[u8]) -> String {
    let text = format!("\"{name}\":\"{}\"", json_escape(&String::from_utf8_lossy(bytes)));
    if crate::utf8_simd::is_utf8(bytes) {
        return text;
    }
    format!("{text},\"bytes\":\"{}\"", crate::decoded::base64_text(bytes))
}

/// The match object every JSON report writes: its place where the scan ran
/// over named inputs, its span at `base` plus its own offsets for a match
/// found over a window of a longer input, its text, as [`text_members`]
/// writes it, its captures, and `extra` as further members when a report has
/// them.
#[must_use]
pub fn match_json(
    input: &[u8],
    m: &Match,
    at: Option<(&str, usize, usize)>,
    base: usize,
    extra: Option<&str>,
    values: Option<&ValueView<'_>>,
) -> String {
    let mut out = String::from("{");
    if let Some((path, line, col)) = at {
        out.push_str(&format!("\"path\":\"{}\",\"line\":{line},\"col\":{col},", json_escape(path)));
    }
    out.push_str(&format!(
        "\"start\":{},\"end\":{},{},\"captures\":{}",
        m.start + base,
        m.end + base,
        text_members("text", &input[m.start..m.end]),
        captures_json(input, m, "", None, values)
    ));
    if let Some(members) = extra {
        out.push(',');
        out.push_str(members);
    }
    out.push('}');
    out
}

/// The registers of `m` under `prefix` as a JSON object: a register maps to
/// its text; one with registers nested under it (`pair.k`) to a match-shaped
/// object, its text and its children under `captures`; one holding bytes that
/// are not UTF-8 to such an object with `bytes` beside its text, as
/// [`text_members`] writes them; one bound under a repetition to an array of
/// its bindings, each a text or such an object; and one that took no part in
/// the match to `null`, where one that matched nothing maps to `""`.
/// Under `within`, one binding of a repetition is being shown and only what
/// is inside it is shown: a child bound once in that turn is its text, one bound
/// more than once the array of them, so each turn pairs with its own.
#[must_use]
pub fn captures_json(
    input: &[u8],
    m: &Match,
    prefix: &str,
    within: Option<WideSpan>,
    values: Option<&ValueView<'_>>,
) -> String {
    let names = m.names();
    let inside = |s: &WideSpan| within.is_none_or(|w| s.start() >= w.start() && s.end() <= w.end());
    let text = |s: &WideSpan| text_members("text", &input[s.range()]);
    let mut members: Vec<String> = Vec::new();
    for (i, (name, span)) in names.iter().zip(m.captures()).enumerate() {
        let Some(short) = name.strip_prefix(prefix) else { continue };
        if short.is_empty() || short.contains('.') || (!prefix.is_empty() && !name.starts_with(prefix)) {
            continue;
        }
        let nested = format!("{name}.");
        let has_children = names.iter().any(|n| n.starts_with(&nested));
        // A typed register carries its parsed value beside its text. An
        // untyped one stays the bare string, so a report over patterns that
        // bind no typed kind is the one it would be with no values at all.
        let valued = |s: &WideSpan| {
            let v = values?;
            let kind = v.kind_of(name)?;
            let txt = String::from_utf8_lossy(&input[s.range()]);
            let read = crate::typed::value_of(kind, &txt)?;
            Some(read.json(kind, v.style, v.clock))
        };
        let one = |s: &WideSpan| match (has_children, valued(s)) {
            (true, Some(v)) => {
                format!("{{{},\"value\":{v},\"captures\":{}}}", text(s), captures_json(input, m, &nested, Some(*s), values))
            }
            (true, None) => format!("{{{},\"captures\":{}}}", text(s), captures_json(input, m, &nested, Some(*s), values)),
            (false, Some(v)) => format!("{{{},\"value\":{v}}}", text(s)),
            (false, None) if std::str::from_utf8(&input[s.range()]).is_ok() => {
                format!("\"{}\"", json_escape(&String::from_utf8_lossy(&input[s.range()])))
            }
            (false, None) => format!("{{{}}}", text(s)),
        };
        let value = match m.list(name) {
            Some(all) => {
                let mut items: Vec<String> = all.iter().filter(|s| inside(s)).map(one).collect();
                match (within, items.len()) {
                    (Some(_), 0) => "\"\"".to_string(),
                    (Some(_), 1) => items.remove(0),
                    _ => format!("[{}]", items.join(",")),
                }
            }
            None if m.capture(i).is_none() => "null".to_string(),
            None if inside(&span) => one(&span),
            None => "\"\"".to_string(),
        };
        members.push(format!("\"{}\":{value}", json_escape(short)));
    }
    format!("{{{}}}", members.join(","))
}

/// The explanation as the JSON member a match object carries it under,
/// `explain`: the kinds the match spans, the guard each guarded kind passed,
/// each axis reading, and the route that answered.
#[must_use]
pub fn explanation_json(e: &Explanation) -> String {
    let tokens: Vec<String> = e
        .tokens
        .iter()
        .map(|(kind, text)| format!("{{\"kind\":\"{}\",\"text\":\"{}\"}}", json_escape(kind), json_escape(text)))
        .collect();
    let guards: Vec<String> = e.guards.iter().map(|g| format!("\"{}\"", json_escape(g))).collect();
    let readings: Vec<String> = e
        .readings
        .iter()
        .map(|r| {
            format!(
                "{{\"axis\":\"{}\",\"text\":\"{}\",\"value\":\"{}\"}}",
                r.axis,
                json_escape(&r.text),
                json_escape(&r.value)
            )
        })
        .collect();
    format!(
        "\"explain\":{{\"tokens\":[{}],\"guards\":[{}],\"readings\":[{}],\"route\":\"{}\"}}",
        tokens.join(","),
        guards.join(","),
        readings.join(","),
        json_escape(&e.route)
    )
}

/// `bytes` quoted as the one-input report writes them: as Rust writes a
/// string, with each byte that is no part of a character written `\xFF`.
#[must_use]
pub fn quoted(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() + 2);
    out.push('"');
    for chunk in bytes.utf8_chunks() {
        let text = format!("{:?}", chunk.valid());
        out.push_str(&text[1..text.len() - 1]);
        for byte in chunk.invalid() {
            out.push_str(&format!("\\x{byte:02X}"));
        }
    }
    out.push('"');
    out
}

/// The match's text, painted as a match, its captures, and the set member
/// that made it where the scan ran a set, as the one-input report writes
/// them after the span.
#[must_use]
pub fn match_text(input: &[u8], m: &Match, painter: &Painter, pattern: Option<&str>) -> String {
    match_text_with(input, m, painter, pattern, None)
}

/// [`match_text`] with `longest_end=N` after the text, `N` being `longest_end`,
/// the match's longest end as the report counts its offsets, where the report
/// asked for it.
#[must_use]
pub fn match_text_with(
    input: &[u8],
    m: &Match,
    painter: &Painter,
    pattern: Option<&str>,
    longest_end: Option<usize>,
) -> String {
    let mut out = painter.paint(Role::Match, &quoted(&input[m.start..m.end]));
    if let Some(end) = longest_end {
        out.push_str(&format!(" longest_end={end}"));
    }
    // Only the registers that took part in the match are listed, so one that
    // took no part is told from one that matched nothing, which prints "".
    let caps: Vec<String> = m
        .names()
        .iter()
        .enumerate()
        .filter_map(|(i, k)| m.capture(i).map(|s| format!("{k}={}", quoted(&input[s.range()]))))
        .collect();
    if !caps.is_empty() {
        out.push_str("  captures: ");
        out.push_str(&caps.join(", "));
    }
    if let Some(name) = pattern {
        out.push_str("  pattern: ");
        out.push_str(name);
    }
    out
}

/// One line as the `-v` and `--passthru` reports write it: its text with
/// the matches in it painted, and where the report names its inputs, the
/// path and line number ahead of it, joined by `:` for a line the report
/// selects and by `-` for one it carries along.
///
/// The kinds paint what the matches do not, from `tokens`, which is empty
/// where the painter paints no kinds.
// The eight are one line and everything needed to paint it: where it came
// from, the input and its line index, which line, whether the report selected
// it or is carrying it along, the matches in it, the painter, and the tokens.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn painted_line(
    prefix: Option<&str>,
    input: &[u8],
    index: &LineIndex,
    line: usize,
    selected: bool,
    matches: &[Match],
    painter: &Painter,
    tokens: &[Token],
) -> String {
    String::from_utf8_lossy(&painted_line_bytes(prefix, input, index, line, selected, matches, painter, tokens)).into_owned()
}

/// [`painted_line`] as bytes, the line's own kept as they are, UTF-8 or not.
// The eight are the same line as `painted_line`'s.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn painted_line_bytes(
    prefix: Option<&str>,
    input: &[u8],
    index: &LineIndex,
    line: usize,
    selected: bool,
    matches: &[Match],
    painter: &Painter,
    tokens: &[Token],
) -> Vec<u8> {
    painted_part_bytes(prefix, input, index, line, index.line_span(line), selected, matches, painter, tokens)
}

/// [`painted_line_bytes`] for a part of the line: the input from the first
/// offset of `part` up to the second, both in the line.
// The nine are the line of `painted_line_bytes` and the part of it.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn painted_part_bytes(
    prefix: Option<&str>,
    input: &[u8],
    index: &LineIndex,
    line: usize,
    part: (usize, usize),
    selected: bool,
    matches: &[Match],
    painter: &Painter,
    tokens: &[Token],
) -> Vec<u8> {
    let (s, e) = part;
    let mut text: Vec<u8> = Vec::new();
    let mut at = s;
    for m in matches {
        let (ms, me) = (m.start.max(s), m.end.min(e));
        if me <= ms || ms < at {
            continue;
        }
        // A match is the thing the reader asked for, so its own role paints
        // over whatever kinds its tokens carry rather than under them - and a
        // register painted by name paints over the match for the same
        // reason, being the narrower thing the reader named.
        text.extend(painter.paint_kinds_bytes(input, at..ms, tokens));
        let mut within = ms;
        if painter.palette().paints_captures() {
            for (name, span) in m.names().iter().zip(m.captures()) {
                let Some(style) = painter.palette().capture(name) else { continue };
                let sgr = style.sgr(painter.depth());
                let (cs, ce) = (span.start().max(within), span.end().min(me));
                if sgr.is_empty() || ce <= cs {
                    continue;
                }
                // An empty run is not painted: a register at the very start
                // of its match would otherwise emit an escape pair with
                // nothing between it, which is bytes that render as nothing
                // and read as a mistake to anything counting them.
                if within < cs {
                    text.extend(painter.paint_bytes(Role::Match, &input[within..cs]));
                }
                text.extend_from_slice(format!("\x1b[{sgr}m").as_bytes());
                text.extend_from_slice(&input[cs..ce]);
                text.extend_from_slice(b"\x1b[0m");
                within = ce;
            }
        }
        if within < me {
            text.extend(painter.paint_bytes(Role::Match, &input[within..me]));
        }
        at = me;
    }
    text.extend(painter.paint_kinds_bytes(input, at..e, tokens));
    let Some(p) = prefix else {
        return text;
    };
    let sep = if selected { ":" } else { "-" };
    let mut out = format!(
        "{}{}{}{}",
        painter.paint(Role::Path, p),
        painter.paint(Role::Separator, sep),
        painter.paint(Role::Line, &index.number(line).to_string()),
        painter.paint(Role::Separator, sep)
    )
    .into_bytes();
    out.extend(text);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(pattern: &str, input: &[u8]) -> Vec<Match> {
        let pat = crate::parse(pattern).expect("valid pattern");
        crate::captures(&pat, input, &crate::scan(&pat, input))
    }

    /// Text quotes as Rust writes a string, and a byte that is no part of a
    /// character shows its value.
    #[test]
    fn a_stray_byte_is_quoted_by_its_value() {
        assert_eq!(quoted(b"ab"), format!("{:?}", "ab"));
        assert_eq!(quoted(b"a\"b\n\0\xC3\xA9"), format!("{:?}", "a\"b\n\0\u{e9}"));
        assert_eq!(quoted(b"a\xFFb"), r#""a\xFFb""#);
        assert_eq!(quoted(b"\xC3"), r#""\xC3""#, "half a character");
        assert_eq!(quoted(b"\xFF\xFE"), r#""\xFF\xFE""#);
        assert_eq!(quoted(b""), r#""""#);
    }

    /// Text that is UTF-8 is written as it was; bytes that are not carry
    /// their base64 beside it, for a match and for a capture.
    #[test]
    fn json_gives_the_bytes_of_what_is_not_utf8() {
        assert_eq!(text_members("text", b"ab"), r#""text":"ab""#);
        assert_eq!(text_members("key", b"\xFF"), "\"key\":\"\u{fffd}\",\"bytes\":\"/w==\"");
        let p = crate::parse_bytes(r"(?<s>\xFF)b(?<t>c)").expect("parses");
        let input = b"a\xFFbc";
        let m = crate::captures(&p, input, &crate::scan(&p, input)).remove(0);
        let json = match_json(input, &m, None, 0, None, None);
        assert_eq!(
            json,
            "{\"start\":1,\"end\":4,\"text\":\"\u{fffd}bc\",\"bytes\":\"/2Jj\",\"captures\":{\"s\":{\"text\":\"\u{fffd}\",\"bytes\":\"/w==\"},\"t\":\"c\"}}"
        );
    }

    /// The text form of a report is the byte form read as text, so a surface
    /// holding strings reads what it always did.
    #[test]
    fn a_report_s_text_is_its_bytes_read_as_text() {
        let input = b"a\xFFb\nc\n";
        let matches = found(r#""c""#, input);
        let index = LineIndex::new(input);
        let painter = Painter::off();
        let context = Context { before: 1, after: 0, record: None, entries: None };
        let (mut text, mut bytes): (Vec<String>, Vec<Vec<u8>>) = (Vec::new(), Vec::new());
        context_report(None, input, &matches, &index, &context, &painter, None, None, &mut |l| text.push(l.to_string()))
            .expect("no record unit");
        context_report_bytes(None, input, &matches, &index, &context, &painter, None, None, None, &mut |l| bytes.push(l.to_vec()))
            .expect("no record unit");
        assert_eq!(bytes[0], b"1-a\xFFb");
        let read: Vec<String> = bytes.iter().map(|l| String::from_utf8_lossy(l).into_owned()).collect();
        assert_eq!(text, read);
    }

    /// A report given the longest ends writes each after its match's text and
    /// ahead of its captures, in the offsets it writes the span in, and one
    /// given none reads as it always did.
    #[test]
    fn a_report_writes_the_longest_ends_it_was_given_in_its_own_offsets() {
        let input = b"key a b\n";
        let matches = found(r#""key" \W:v"#, input);
        let (whole, window) = (LineIndex::new(input), LineIndex::new(input).within(Some(100), Some(0)));
        let painter = Painter::off();
        let ends = [7];
        let human = |index: &LineIndex, longest: Option<&[usize]>| {
            let mut lines = Vec::new();
            human_report_with(input, &matches, index, &painter, None, None, longest, &mut |l| lines.push(l.to_string()));
            lines
        };
        assert_eq!(human(&whole, Some(&ends)), [r#"[0..5] "key a" longest_end=7  captures: v="a""#]);
        assert_eq!(human(&window, Some(&ends)), [r#"[100..105] "key a" longest_end=107  captures: v="a""#]);
        assert_eq!(human(&whole, None), [r#"[0..5] "key a"  captures: v="a""#]);
        let json = json_report_with(input, &matches, &window, None, None, None, Some(&ends));
        assert_eq!(json, r#"[{"start":100,"end":105,"text":"key a","captures":{"v":"a"},"longest_end":107}]"#);
        assert_eq!(json_report(input, &matches, &whole, None, None, None), json_report_with(input, &matches, &whole, None, None, None, None));
        let context = Context { before: 0, after: 0, record: None, entries: None };
        let mut printed = Vec::new();
        context_report_bytes(Some("f"), input, &matches, &window, &context, &painter, None, None, Some(&ends), &mut |l| printed.push(l.to_vec()))
            .expect("no record unit");
        assert_eq!(printed, [br#"f:1:1: "key a" longest_end=107  captures: v="a""#]);
    }

    /// Each line a grep gives as (line, selected, matches starting on it).
    fn picked(lines: Result<Vec<GrepLine>, String>) -> Vec<(usize, bool, usize)> {
        lines.expect("the grep's records read").iter().map(|g| (g.line, g.selected, g.matches.len())).collect()
    }

    const NUMBERED: &[u8] = b"a 1\nb\nc 2 3\nd\ne\nf 4\n";

    #[test]
    fn a_grep_selects_the_lines_matches_start_on_with_their_context() {
        let ms = found(r"\N", NUMBERED);
        let index = LineIndex::new(NUMBERED);
        let none = Context { before: 0, after: 0, record: None, entries: None };
        assert_eq!(picked(grep_lines(NUMBERED, &ms, &index, &none, false, None)), [
            (0, true, 1),
            (2, true, 2),
            (5, true, 1)
        ]);
        let one = Context { before: 1, after: 1, record: None, entries: None };
        assert_eq!(picked(grep_lines(NUMBERED, &ms, &index, &one, false, None)), [
            (0, true, 1),
            (1, false, 0),
            (2, true, 2),
            (3, false, 0),
            (4, false, 0),
            (5, true, 1)
        ]);
        // The cap counts matches, so the second line keeps one of its two.
        assert_eq!(picked(grep_lines(NUMBERED, &ms, &index, &none, false, Some(2))), [(0, true, 1), (2, true, 1)]);
    }

    #[test]
    fn an_inverted_grep_selects_the_lines_no_match_touches() {
        let ms = found(r"\N", NUMBERED);
        let index = LineIndex::new(NUMBERED);
        let none = Context { before: 0, after: 0, record: None, entries: None };
        assert_eq!(picked(grep_lines(NUMBERED, &ms, &index, &none, true, None)), [
            (1, true, 0),
            (3, true, 0),
            (4, true, 0)
        ]);
        let after = Context { before: 0, after: 1, record: None, entries: None };
        assert_eq!(picked(grep_lines(NUMBERED, &ms, &index, &after, true, Some(1))), [(1, true, 0), (2, false, 0)]);
    }

    #[test]
    fn a_side_naming_a_unit_and_a_side_counting_lines_each_hold() {
        let input = b"header line\nfn outer(a) {\n  let v = inner(a, 42);\n  return 99;\n}\ntrailer line\n";
        let ms = found(r"\N{99..99}", input);
        let index = LineIndex::new(input);
        let block = RecordUnit::parse("block").expect("a record unit");
        let mixed = Context { before: 0, after: 1, record: Some((&block, true, false)), entries: None };
        assert_eq!(picked(grep_lines(input, &ms, &index, &mixed, false, None)), [
            (1, false, 0),
            (2, false, 0),
            (3, true, 1),
            (4, false, 0)
        ]);
        let counted = Context { before: 1, after: 0, record: Some((&block, false, true)), entries: None };
        assert_eq!(picked(grep_lines(input, &ms, &index, &counted, false, None)), [
            (2, false, 0),
            (3, true, 1),
            (4, false, 0)
        ]);
    }

    #[test]
    fn a_match_over_several_lines_belongs_to_its_first() {
        let input = b"call(a,\n b)\nnext\n";
        let ms = found(r"\W\B(.*)", input);
        let index = LineIndex::new(input);
        let none = Context { before: 0, after: 0, record: None, entries: None };
        assert_eq!(picked(grep_lines(input, &ms, &index, &none, false, None)), [(0, true, 1)]);
        assert_eq!(picked(grep_lines(input, &ms, &index, &none, true, None)), [(2, true, 0)]);
    }

    /// Three entries of a log: lines 0 to 2, line 3, and lines 4 and 5.
    const ENTRIES_LOG: &[u8] = b"T1 start\n  at a\n  at b\nT2 ok\nT3 fail\n  at c\n";
    const ENTRIES: &[(usize, usize)] = &[(0, 22), (23, 28), (29, 43)];

    /// Where records play the part of lines, a grep selects a record whole,
    /// every line of it, inverts over records, counts its context and its
    /// cap in records, and the lines report and the context report print
    /// a record's lines as they print a line.
    #[test]
    fn records_playing_the_part_of_lines_are_selected_and_counted_whole() {
        let index = LineIndex::new(ENTRIES_LOG);
        let entries = Context { before: 0, after: 0, record: None, entries: Some(ENTRIES) };
        let fail = found(r#""fail""#, ENTRIES_LOG);
        assert_eq!(picked(grep_lines(ENTRIES_LOG, &fail, &index, &entries, false, None)), [(4, true, 1), (5, true, 0)]);
        let ahead = Context { before: 1, ..entries };
        assert_eq!(picked(grep_lines(ENTRIES_LOG, &fail, &index, &ahead, false, None)), [
            (3, false, 0),
            (4, true, 1),
            (5, true, 0)
        ]);
        assert_eq!(picked(grep_lines(ENTRIES_LOG, &fail, &index, &entries, true, None)), [
            (0, true, 0),
            (1, true, 0),
            (2, true, 0),
            (3, true, 0)
        ]);
        assert_eq!(picked(grep_lines(ENTRIES_LOG, &fail, &index, &entries, true, Some(1))), [
            (0, true, 0),
            (1, true, 0),
            (2, true, 0)
        ]);
        let at = found(r#""at""#, ENTRIES_LOG);
        assert_eq!(picked(grep_lines(ENTRIES_LOG, &at, &index, &entries, false, None)), [
            (0, true, 0),
            (1, true, 1),
            (2, true, 1),
            (4, true, 0),
            (5, true, 1)
        ]);
        let painter = Painter::off();
        let mut printed = Vec::new();
        lines_report(Some("log"), ENTRIES_LOG, &at, &index, false, Some(1), &entries, &painter, &mut |l| printed.push(l.to_string()))
            .expect("no unit's records are read");
        assert_eq!(printed, ["log:1:T1 start", "log:2:  at a", "log:3:  at b", "log-4-T2 ok", "log-5-T3 fail", "log-6-  at c"]);
        printed.clear();
        context_report(None, ENTRIES_LOG, &fail, &index, &ahead, &painter, None, None, &mut |l| printed.push(l.to_string()))
            .expect("no unit's records are read");
        assert_eq!(printed, ["4-T2 ok", "5:4: \"fail\"", "6:  at c"]);
    }

    /// A match is shown among the records its context counts where records
    /// play the part of lines, its own record whole, with the record of a
    /// unit a side names; where each line plays its own part, among the
    /// lines `Context::lines` gives.
    #[test]
    fn the_lines_around_a_match_are_counted_in_the_records_that_play_lines() {
        let index = LineIndex::new(ENTRIES_LOG);
        let ahead = Context { before: 1, after: 0, record: None, entries: Some(ENTRIES) };
        let around = LinesAround::of(ENTRIES_LOG, &index, &ahead).expect("no unit's records are read");
        assert_eq!(around.of_match(&index, 4, (32, 36)), (3, 6));
        let behind = Context { before: 0, after: 1, ..ahead };
        let around = LinesAround::of(ENTRIES_LOG, &index, &behind).expect("no unit's records are read");
        assert_eq!(around.of_match(&index, 1, (11, 13)), (0, 4));
        let paragraph = RecordUnit::Paragraph;
        let whole = Context { before: 0, after: 0, record: Some((&paragraph, true, true)), entries: Some(ENTRIES) };
        let around = LinesAround::of(ENTRIES_LOG, &index, &whole).expect("the paragraphs read");
        assert_eq!(around.of_match(&index, 4, (32, 36)), (0, 6));
        let lines = Context { before: 1, after: 1, record: None, entries: None };
        let around = LinesAround::of(ENTRIES_LOG, &index, &lines).expect("no unit's records are read");
        for line in 0..index.lines() {
            let span = index.line_span(line);
            assert_eq!(around.of_match(&index, line, span), lines.lines(&index, None, line, span));
        }
    }
}
