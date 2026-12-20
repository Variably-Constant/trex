//! Which lines of a buffer hold a match of a raw search.
//!
//! Asking whether a line holds a match asks less than finding the match: no
//! reading is preferred over another and no group is read, so the threads of a
//! search collapse into a set of steps, and a pattern reaches few such sets.
//! [`LineSearch`] builds them and their transitions as it meets them and keeps
//! them, so a buffer costs one table read a byte however many lines it holds. A
//! line feed is a symbol like any other byte: it ends a line's reading and leads
//! to the state every line starts in, so nothing is set up per line.
//!
//! Each line is an input of its own. A step that asks about the input's ends or a
//! line's asks about that line, so `^` and `\A` hold at its first byte and `$` and
//! `\z` at its last, and a state keeps such a step until the line's end answers.
//! The state a line starts in is kept apart from every other, since only there
//! can an assertion at the line's end find the line empty.
//!
//! A step that takes a stray byte is left out, so a search answers for text that
//! is valid UTF-8, where no such step can run; [`LineSearch::reads_stray_bytes`]
//! says when that matters. A word edge asks about the characters either side of
//! it, which a state does not hold, and a program on the set engine holds steps a
//! state cannot, so neither has a line search, but for the edges of a `-w` search,
//! which only refuse: read as holding they leave a search that misses no line, and
//! [`LineSearch::is_exact`] says when a selected line is still to be answered for.

use std::collections::HashMap;
use std::sync::Arc;

use super::{Inst, RawRegex};
use crate::byte_nfa::ByteClass;
use crate::bytepat::Look;
use crate::fxhash::FxBuild;

/// A transition not built yet.
const UNBUILT: u32 = u32::MAX;
/// The transition of a thread that reached the match.
const MATCHED: u32 = u32::MAX - 1;
/// The transition on a carriage return in a text read, which the byte after it
/// decides: before a line feed it ends the line as the line feed does.
const CR_PENDING: u32 = u32::MAX - 2;
/// What marks the state a line starts in, among the steps it is kept under.
const LINE_START: u32 = u32::MAX;
/// How many transitions a search holds before it starts over. The table only
/// saves work, so what is dropped is built again and no answer changes.
const MOST_TRANSITIONS: usize = 1 << 24;

/// A search for the lines of a buffer that hold a match, keeping what it builds
/// from one buffer to the next.
pub struct LineSearch {
    regex: Arc<RawRegex>,
    /// The class of each byte, bytes no step tells apart sharing one.
    classes: [u8; 256],
    /// One byte of each class.
    members: Vec<u8>,
    /// One row of `members.len()` transitions a state, a state being named by
    /// where its row starts.
    table: Vec<u32>,
    /// The steps each state waits at, by its row's number.
    states: Vec<Box<[u32]>>,
    /// Each state by the steps it waits at.
    known: HashMap<Box<[u32]>, u32, FxBuild>,
    /// The state every line starts in, or [`MATCHED`] where every line matches.
    start: u32,
    /// The state past a line's start with no reading under way, or [`MATCHED`]
    /// where a match can start anywhere and take nothing.
    idle: u32,
    /// How many transitions to hold.
    room: usize,
    /// Whether the program holds a step that takes a stray byte.
    stray: bool,
    /// Whether a line selected holds a match, and not only a reading a word edge
    /// could still refuse.
    exact: bool,
    /// The class of a carriage return in a text read, which ends a line before a
    /// line feed after it, as if it were not there; `None` where every byte is
    /// read as it is.
    crlf: Option<u8>,
    /// Each state's transition on a carriage return no line feed follows, by the
    /// state's row number, where `crlf` names a class.
    cr_plain: Vec<u32>,
    /// The steps a walk has still to follow.
    stack: Vec<usize>,
    /// The steps a walk has reached.
    seen: Vec<bool>,
}

impl LineSearch {
    /// The line search of `regex`, where its steps can be held in a state.
    #[must_use]
    pub fn new(regex: Arc<RawRegex>) -> Option<LineSearch> {
        LineSearch::with_room(regex, MOST_TRANSITIONS, false)
    }

    /// The line search of `regex` for a text read, which reads a carriage return
    /// before a line feed as part of the line's end, as GNU grep reads a text
    /// file on Windows: `$` holds before the pair, and nothing in the line reads
    /// the carriage return. A lone carriage return is a byte as any other.
    #[must_use]
    pub fn text(regex: Arc<RawRegex>) -> Option<LineSearch> {
        LineSearch::with_room(regex, MOST_TRANSITIONS, true)
    }

    fn with_room(regex: Arc<RawRegex>, room: usize, crlf: bool) -> Option<LineSearch> {
        let edge = |inst: &Inst| matches!(inst, Inst::Look { look: Look::WordBoundary | Look::NotWordBoundary, .. });
        if regex.set.is_some() || regex.insts.iter().any(edge) {
            return None;
        }
        let (classes, members) = byte_classes_separating(&regex, if crlf { b"\n\r" } else { b"\n" });
        let crlf = crlf.then(|| classes[usize::from(b'\r')]);
        let steps = regex.insts.len();
        let stray = regex.insts.iter().any(|inst| matches!(inst, Inst::Stray { .. }));
        let exact = !regex.insts.iter().any(|inst| matches!(inst, Inst::Look { look: Look::NoWordBefore | Look::NoWordAfter, .. }));
        let mut search = LineSearch {
            regex,
            classes,
            members,
            table: Vec::new(),
            states: Vec::new(),
            known: HashMap::default(),
            start: MATCHED,
            idle: MATCHED,
            room,
            stray,
            exact,
            crlf,
            cr_plain: Vec::new(),
            stack: Vec::new(),
            seen: vec![false; steps],
        };
        search.start = search.start_state();
        search.idle = search.idle_state();
        Some(search)
    }

    /// Whether the program can take a stray byte, so the answers hold for valid
    /// UTF-8 alone.
    #[must_use]
    pub fn reads_stray_bytes(&self) -> bool {
        self.stray
    }

    /// Whether a line selected is sure to hold a match. A program kept to whole
    /// words has edges a state cannot answer for, so a search of it reads them as
    /// holding: it misses no line, and a line it selects is for the program itself
    /// to answer.
    #[must_use]
    pub fn is_exact(&self) -> bool {
        self.exact
    }

    /// The bounds of the first line that holds a match in `bytes` from `at`, a
    /// line's start, on, its line feed left out.
    pub fn next_line(&mut self, bytes: &[u8], at: usize) -> Option<(usize, usize)> {
        if at >= bytes.len() {
            return None;
        }
        if self.start == MATCHED {
            return Some(line_around(bytes, at, at));
        }
        let mut state = self.start;
        let mut i = at;
        while i < bytes.len() {
            let class = self.classes[usize::from(bytes[i])];
            let next = self.table[state as usize + usize::from(class)];
            state = if next >= CR_PENDING { self.special(state, class, next, bytes, &mut i) } else { next };
            if state == MATCHED {
                return Some(line_around(bytes, at, i));
            }
            i += 1;
        }
        self.last_line_matches(state, bytes).then(|| line_around(bytes, at, bytes.len()))
    }

    /// [`Self::next_line`] reading only around the places `next_place` gives from
    /// each position it is asked about, a place being none later than the first a
    /// [`Scout`](super::Scout) of this program would find from there. Where no
    /// reading is under way, nothing can match before the next place less `reach`,
    /// the most bytes a match takes before its first place, so the search goes
    /// there. `reach` is [`Scout::reach`](super::Scout::reach), which a scout has
    /// only where it is bounded.
    pub fn next_line_led(&mut self, bytes: &[u8], at: usize, mut next_place: impl FnMut(usize) -> Option<usize>, reach: usize) -> Option<(usize, usize)> {
        if at >= bytes.len() {
            return None;
        }
        if self.start == MATCHED {
            return Some(line_around(bytes, at, at));
        }
        let mut state = self.start;
        let mut i = at;
        let mut ask_from = at;
        while i < bytes.len() {
            if i >= ask_from && (state == self.idle || state == self.start) {
                let place = next_place(i)?;
                ask_from = place + 1;
                let from = place.saturating_sub(reach);
                if from > i {
                    i = from;
                    state = if bytes[i - 1] == b'\n' { self.start } else { self.idle };
                }
            }
            let class = self.classes[usize::from(bytes[i])];
            let next = self.table[state as usize + usize::from(class)];
            state = if next >= CR_PENDING { self.special(state, class, next, bytes, &mut i) } else { next };
            if state == MATCHED {
                return Some(line_around(bytes, at, i));
            }
            i += 1;
        }
        self.last_line_matches(state, bytes).then(|| line_around(bytes, at, bytes.len()))
    }

    /// Whether the last line of `bytes`, read up to `state`, contains a match
    /// its end decides, where no line feed ends it, nor in a text read a
    /// carriage return.
    fn last_line_matches(&mut self, state: u32, bytes: &[u8]) -> bool {
        if bytes.last() == Some(&b'\n') || (self.crlf.is_some() && bytes.last() == Some(&b'\r')) {
            return false;
        }
        let class = self.classes[usize::from(b'\n')];
        let next = self.table[state as usize + usize::from(class)];
        self.taken(state, class, next) == MATCHED
    }

    /// The transition `next` from `state` on `class`, built where it has not been.
    #[inline]
    fn taken(&mut self, state: u32, class: u8, next: u32) -> u32 {
        if next == UNBUILT { self.build(state, class) } else { next }
    }

    /// The transition `next` from `state` on `class`, the class of the byte at
    /// `*i` of `bytes`, built where it has not been. A carriage return in a text
    /// read is answered by the byte after it.
    #[inline]
    fn special(&mut self, state: u32, class: u8, next: u32, bytes: &[u8], i: &mut usize) -> u32 {
        let next = self.taken(state, class, next);
        if next == CR_PENDING { self.after_cr(state, bytes, i) } else { next }
    }

    /// Where a carriage return at `*i` of `bytes` leads from `state` in a text
    /// read: before a line feed, or as the last byte of `bytes`, the line ends
    /// there, read as a line feed ends it from the state before the carriage
    /// return, and `*i` moves on to the line feed; before any other byte it is a
    /// byte as any other is.
    #[cold]
    #[inline(never)]
    fn after_cr(&mut self, state: u32, bytes: &[u8], i: &mut usize) -> u32 {
        match bytes.get(*i + 1) {
            Some(&b'\n') => *i += 1,
            Some(_) => return self.plain_cr(state),
            None => {}
        }
        let feed = self.classes[usize::from(b'\n')];
        let next = self.table[state as usize + usize::from(feed)];
        self.taken(state, feed, next)
    }

    /// The state `state` goes to on a carriage return no line feed follows, kept
    /// by the state's row.
    fn plain_cr(&mut self, state: u32) -> u32 {
        let row = state as usize / self.members.len();
        if self.cr_plain.len() <= row {
            self.cr_plain.resize(self.states.len(), UNBUILT);
        }
        if self.cr_plain[row] != UNBUILT {
            return self.cr_plain[row];
        }
        let (next, kept) = self.on_byte(state, b'\r');
        if kept {
            self.cr_plain[row] = next;
        }
        next
    }

    /// Follows the steps on the stack through every step that takes no byte, at
    /// a line's start or end where `at_start` and `at_end` say. Gives the steps
    /// that wait, ascending, or `None` where one reached the match.
    fn closure(&mut self, at_start: bool, at_end: bool) -> Option<Vec<u32>> {
        let regex = Arc::clone(&self.regex);
        self.seen.fill(false);
        let mut waiting = Vec::new();
        let mut matched = false;
        while let Some(pc) = self.stack.pop() {
            if std::mem::replace(&mut self.seen[pc], true) {
                continue;
            }
            match &regex.insts[pc] {
                Inst::Split { first, second } => {
                    self.stack.push(*second);
                    self.stack.push(*first);
                }
                Inst::Save { next, .. } => self.stack.push(*next),
                Inst::Look { look: Look::LineStart | Look::Start, next } => {
                    if at_start {
                        self.stack.push(*next);
                    }
                }
                Inst::Look { look: Look::NoWordBefore | Look::NoWordAfter, next } => self.stack.push(*next),
                Inst::Look { next, .. } => {
                    if at_end {
                        self.stack.push(*next);
                    } else {
                        waiting.push(step_number(pc));
                    }
                }
                Inst::Byte { .. } => waiting.push(step_number(pc)),
                Inst::Match => matched = true,
                _no_valid_text_runs_it => {}
            }
        }
        waiting.sort_unstable();
        (!matched).then_some(waiting)
    }

    /// The state every line starts in.
    fn start_state(&mut self) -> u32 {
        self.stack.push(self.regex.start);
        match self.closure(true, false) {
            Some(mut waiting) => {
                waiting.push(LINE_START);
                self.state_of(waiting)
            }
            None => MATCHED,
        }
    }

    /// The state past a line's start with no reading under way.
    fn idle_state(&mut self) -> u32 {
        self.stack.push(self.regex.start);
        match self.closure(false, false) {
            Some(waiting) => self.state_of(waiting),
            None => MATCHED,
        }
    }

    /// The state waiting at `waiting`, made where there is none.
    fn state_of(&mut self, waiting: Vec<u32>) -> u32 {
        if let Some(&state) = self.known.get(waiting.as_slice()) {
            return state;
        }
        let state = u32::try_from(self.table.len()).expect("a table within its room");
        self.table.resize(self.table.len() + self.members.len(), UNBUILT);
        let waiting: Box<[u32]> = waiting.into();
        self.states.push(waiting.clone());
        self.known.insert(waiting, state);
        state
    }

    /// The state `state` goes to on a byte of `class`, kept in the table.
    #[cold]
    #[inline(never)]
    fn build(&mut self, state: u32, class: u8) -> u32 {
        if self.crlf == Some(class) {
            self.table[state as usize + usize::from(class)] = CR_PENDING;
            return CR_PENDING;
        }
        let byte = self.members[usize::from(class)];
        if byte != b'\n' {
            let (next, kept) = self.on_byte(state, byte);
            if kept {
                self.table[state as usize + usize::from(class)] = next;
            }
            return next;
        }
        let regex = Arc::clone(&self.regex);
        let held = Box::clone(&self.states[state as usize / self.members.len()]);
        for step in held.iter().filter(|&&step| step != LINE_START).map(|&step| &regex.insts[step as usize]) {
            if let Inst::Look { look: Look::LineEnd | Look::End, next } = step {
                self.stack.push(*next);
            }
        }
        let next = match self.closure(held.last() == Some(&LINE_START), true) {
            Some(_line_over) => self.start,
            None => MATCHED,
        };
        self.table[state as usize + usize::from(class)] = next;
        next
    }

    /// The state `state` goes to on `byte`, which is no line feed, and whether
    /// the table kept its rows: past its room the table starts over, and the
    /// state given is then one of the new table's, kept nowhere.
    #[cold]
    #[inline(never)]
    fn on_byte(&mut self, state: u32, byte: u8) -> (u32, bool) {
        let regex = Arc::clone(&self.regex);
        let held = Box::clone(&self.states[state as usize / self.members.len()]);
        for step in held.iter().filter(|&&step| step != LINE_START).map(|&step| &regex.insts[step as usize]) {
            if let Inst::Byte { class, next } = step
                && class.has(byte)
            {
                self.stack.push(*next);
            }
        }
        self.stack.push(regex.start);
        match self.closure(false, false) {
            Some(waiting) if self.table.len() >= self.room => {
                self.table.clear();
                self.states.clear();
                self.known.clear();
                self.cr_plain.clear();
                self.start = self.start_state();
                self.idle = self.idle_state();
                (self.state_of(waiting), false)
            }
            Some(waiting) => (self.state_of(waiting), true),
            None => (MATCHED, true),
        }
    }
}

/// A step's number as a state holds it.
pub(super) fn step_number(pc: usize) -> u32 {
    u32::try_from(pc).expect("a program of fewer than four billion steps")
}

/// The bounds of the line holding the byte at `i`, in the lines of `bytes` from
/// `at` on.
fn line_around(bytes: &[u8], at: usize, i: usize) -> (usize, usize) {
    let start = crate::byte_simd::nth_byte_back(&bytes[at..i], b'\n', 1).map_or(at, |k| at + k + 1);
    let end = crate::byte_simd::find(&bytes[i..], b"\n").map_or(bytes.len(), |k| i + k);
    (start, end)
}

/// The class of each byte and one byte of each class: two bytes share a class
/// where every step takes both or neither, and a line feed has one of its own.
pub(super) fn byte_classes(regex: &RawRegex) -> ([u8; 256], Vec<u8>) {
    byte_classes_separating(regex, b"\n")
}

/// [`byte_classes`] with each byte of `separate` in a class of its own.
fn byte_classes_separating(regex: &RawRegex, separate: &[u8]) -> ([u8; 256], Vec<u8>) {
    let mut sets: Vec<ByteClass> = separate.iter().map(|&byte| ByteClass::just(byte)).collect();
    for inst in &regex.insts {
        if let Inst::Byte { class, .. } = inst
            && !sets.contains(class)
        {
            sets.push(*class);
        }
    }
    let mut classes = [0u8; 256];
    let mut count = 1usize;
    for set in &sets {
        let mut split: HashMap<(u8, bool), u8, FxBuild> = HashMap::default();
        let mut made = 0usize;
        for byte in 0..=255u8 {
            let key = (classes[usize::from(byte)], set.has(byte));
            classes[usize::from(byte)] = *split.entry(key).or_insert_with(|| {
                made += 1;
                u8::try_from(made - 1).expect("at most 256 classes of 256 bytes")
            });
        }
        count = made;
    }
    let mut members = vec![0u8; count];
    for byte in (0..=255u8).rev() {
        members[usize::from(classes[usize::from(byte)])] = byte;
    }
    (classes, members)
}

#[cfg(test)]
mod tests {
    use super::super::Scout;
    use super::*;

    /// The lines of `input` the search selects, each with its bounds.
    fn selected(search: &mut LineSearch, input: &[u8]) -> Vec<(usize, usize)> {
        let mut lines = Vec::new();
        let mut at = 0;
        while let Some((start, end)) = search.next_line(input, at) {
            lines.push((start, end));
            at = end + 1;
        }
        lines
    }

    /// The lines of `input` a search of each alone finds a match in.
    fn found(regex: &RawRegex, input: &[u8]) -> Vec<(usize, usize)> {
        let mut lines = Vec::new();
        let mut at = 0;
        while at < input.len() {
            let end = input[at..].iter().position(|&b| b == b'\n').map_or(input.len(), |k| at + k);
            if regex.find_at(&input[at..end], 0).is_some() {
                lines.push((at, end));
            }
            at = end + 1;
        }
        lines
    }

    /// A line search selects the lines a search of each alone finds a match in,
    /// however the patterns anchor, loop and fold and whatever the lines hold.
    #[test]
    fn a_line_search_selects_the_lines_in_which_a_search_of_each_finds_a_match() {
        let patterns = [
            "a", "abc", "ab|cd", "^a", "a$", "^a$", "^$", "$^", "^", "$", "\\A", "\\z", "\\Aa", "a\\z", "x*", "x+", "x?y", "a.c", ".",
            ".*", ".+", "(?-s).+", "[0-9]{2}", "[0-9]{2,3}x", "(?i)straSSe", "(?i)\u{e9}", "\\d+ \\w", "caf\u{e9}", "[^a]", "[^a\\n]+b",
            "(a|b)*c", "a$|b", "^a|b$", "(^a)|(b$)", "(^|x)a", "a($|x)", "^^a", "a$$", "\\xC3", "\\xA9", "[\\x80-\\xFF]+", "\\n", "a\\nb",
        ];
        let inputs: [&[u8]; 12] = [
            b"",
            b"\n",
            b"\n\n",
            b"a",
            b"a\n",
            b"\na\n\n",
            b"abc\ncd\n\nxyz",
            b"xa\nax\na\nb\nx\n",
            b"12 w\n1234x\n123x\n\n a c abc\n",
            "caf\u{e9} STRASSE \u{c9}\nstrasse\n\u{e9}\n".as_bytes(),
            b"(a b c)\nbbbbc\nxy\ny\n",
            b"\r\na\r\n\r\n",
        ];
        for pattern in patterns {
            let regex = Arc::new(RawRegex::new(pattern.as_bytes()).expect(pattern));
            let mut search = LineSearch::new(Arc::clone(&regex)).expect(pattern);
            for input in inputs {
                let shown = String::from_utf8_lossy(input);
                assert_eq!(selected(&mut search, input), found(&regex, input), "{pattern} over {shown:?}");
            }
        }
    }

    /// The lines of `input` a search of each alone finds a match in, each line
    /// read as a text read reads it: a carriage return that ends it left out.
    fn found_in_text(regex: &RawRegex, input: &[u8]) -> Vec<(usize, usize)> {
        let mut lines = Vec::new();
        let mut at = 0;
        while at < input.len() {
            let end = input[at..].iter().position(|&b| b == b'\n').map_or(input.len(), |k| at + k);
            let text_end = if end > at && input[end - 1] == b'\r' { end - 1 } else { end };
            if regex.find_at(&input[at..text_end], 0).is_some() {
                lines.push((at, end));
            }
            at = end + 1;
        }
        lines
    }

    /// A text read's line search selects the lines whose text, a carriage return
    /// that ends it left out, a search of each alone finds a match in: one before
    /// a line feed or at the input's end. A carriage return before any other
    /// byte is read as a byte.
    #[test]
    fn a_text_read_selects_the_lines_their_text_without_the_carriage_return_matches() {
        let patterns = [
            "a", "a$", "^a$", "^$", "$", "a\\s$", "a.$", "a[^x]$", "\\s$", "\\s*$", "\\r", "\\r$", "a\\r", "^\\r$", "a.", "a[^x]",
            "[^x]*$", ".*", "x*$", "^", "b$|^c", "(?-s).+$",
        ];
        let inputs: [&[u8]; 12] = [
            b"",
            b"\r",
            b"\r\n",
            b"a\r\n",
            b"a\r",
            b"a\rb\r\n",
            b"\r\n\r\n",
            b"a\r\r\n",
            b"ab\r\nc\r\nb",
            b"a\r\nb\n",
            b"x\ra\r\nc\r\n\r",
            b"a \r\nb\r\r\n",
        ];
        for pattern in patterns {
            let regex = Arc::new(RawRegex::new(pattern.as_bytes()).expect(pattern));
            let Some(mut search) = LineSearch::text(Arc::clone(&regex)) else { continue };
            for input in inputs {
                let shown = String::from_utf8_lossy(input);
                assert_eq!(selected(&mut search, input), found_in_text(&regex, input), "{pattern} over {shown:?}");
            }
        }
    }

    /// Over the raw oracle's cases, each input written three times, a line
    /// search agrees with the search of each line wherever it has an answer.
    #[test]
    fn a_line_search_matches_the_search_over_the_oracles_cases() {
        let mut held = 0;
        for (src, input, reading) in crate::oracle::raw_search_cases() {
            let regex = Arc::new(RawRegex::compile_reading(&crate::bytepat::parse_raw(src.as_bytes()).expect(&src), reading));
            let Some(mut search) = LineSearch::new(Arc::clone(&regex)) else { continue };
            let long = [input.as_slice(), input.as_slice(), input.as_slice()].join(&b'\n');
            if search.reads_stray_bytes() && std::str::from_utf8(&long).is_err() {
                continue;
            }
            assert_eq!(selected(&mut search, &long), found(&regex, &long), "{src} over {:?}", String::from_utf8_lossy(&long));
            held += 1;
        }
        assert!(held > 1_000, "{held} cases held");
    }

    /// Reading only around a scout's places selects the lines reading every byte
    /// does, over the raw oracle's cases joined into lines.
    #[test]
    fn a_led_search_selects_what_reading_every_byte_selects() {
        let mut held = 0;
        for (src, input, reading) in crate::oracle::raw_search_cases() {
            let regex = Arc::new(RawRegex::compile_reading(&crate::bytepat::parse_raw(src.as_bytes()).expect(&src), reading));
            let Some(mut search) = LineSearch::new(Arc::clone(&regex)) else { continue };
            let Some(scout) = Scout::of(&regex) else { continue };
            let Some(reach) = scout.reach() else { continue };
            let long = [input.as_slice(), b"between", input.as_slice(), input.as_slice()].join(&b'\n');
            if search.reads_stray_bytes() {
                continue;
            }
            let mut led = Vec::new();
            let mut at = 0;
            while let Some((start, end)) = search.next_line_led(&long, at, |from| scout.find(&long, from), reach) {
                led.push((start, end));
                at = end + 1;
            }
            assert_eq!(led, selected(&mut search, &long), "{src} over {:?}", String::from_utf8_lossy(&long));
            held += 1;
        }
        assert!(held > 1_000, "{held} cases held");
    }

    /// A match that opens with a line's start is found though the search comes to
    /// it from far ahead, and one that needs a line's end from past its last place.
    #[test]
    fn a_led_search_reads_a_lines_edges_where_it_lands() {
        let lines = |pattern: &str, input: &[u8]| {
            let regex = Arc::new(RawRegex::new(pattern.as_bytes()).expect(pattern));
            let scout = Scout::of(&regex).expect("takes bytes");
            let reach = scout.reach().expect("bounded");
            let mut search = LineSearch::new(Arc::clone(&regex)).expect("a line search");
            let mut found = Vec::new();
            let mut at = 0;
            while let Some((start, end)) = search.next_line_led(input, at, |from| scout.find(input, from), reach) {
                found.push((start, end));
                at = end + 1;
            }
            found
        };
        let filler = "x".repeat(300);
        let text = format!("{filler}\nabc\nxabc\n{filler}abc\nabc");
        let start = filler.len() + 1;
        assert_eq!(lines("^abc", text.as_bytes()), [(start, start + 3), (text.len() - 3, text.len())]);
        assert_eq!(lines("abc$", text.as_bytes()).len(), 4);
        assert_eq!(lines("^abc$", text.as_bytes()).len(), 2);
    }

    /// A text read led by a scout ends a line before the carriage return of its
    /// line feed though the search comes to it from far ahead, and before a
    /// carriage return the input ends on.
    #[test]
    fn a_led_text_read_ends_a_line_before_its_carriage_return() {
        let lines = |pattern: &str, input: &[u8]| {
            let regex = Arc::new(RawRegex::new(pattern.as_bytes()).expect(pattern));
            let scout = Scout::of(&regex).expect("takes bytes");
            let reach = scout.reach().expect("bounded");
            let mut search = LineSearch::text(Arc::clone(&regex)).expect("a line search");
            let mut found = Vec::new();
            let mut at = 0;
            while let Some((start, end)) = search.next_line_led(input, at, |from| scout.find(input, from), reach) {
                found.push((start, end));
                at = end + 1;
            }
            found
        };
        let filler = "x".repeat(300);
        let text = format!("{filler}\r\nabc\r\nxabc\r\n{filler}abc\r\nabc\r");
        let start = filler.len() + 2;
        assert_eq!(lines("^abc$", text.as_bytes()), [(start, start + 4), (text.len() - 4, text.len())]);
        assert_eq!(lines("abc$", text.as_bytes()).len(), 4);
        assert_eq!(lines("^abc", text.as_bytes()).len(), 2);
    }

    /// A search that runs out of room starts over and gives the same answers.
    #[test]
    fn a_search_out_of_room_starts_over() {
        let regex = Arc::new(RawRegex::new(b"[ab]*a[ab]{9}c").expect("parses"));
        let mut text = Vec::new();
        for k in 0..20_000u32 {
            text.push(if k.wrapping_mul(2_654_435_761) >> 31 == 0 { b'a' } else { b'b' });
            if k % 997 == 0 {
                text.push(b'c');
            }
            if k % 4_001 == 0 {
                text.push(b'\n');
            }
        }
        let width = LineSearch::new(Arc::clone(&regex)).expect("a line search").members.len();
        let mut tight = LineSearch::with_room(Arc::clone(&regex), 4 * width, false).expect("a line search");
        assert_eq!(selected(&mut tight, &text), found(&regex, &text));
        assert!(tight.table.len() <= 5 * width, "held {} transitions", tight.table.len());
    }

    /// A text read that runs out of room starts over and gives the same answers,
    /// over lines that end in a carriage return and a line feed and hold lone
    /// carriage returns.
    #[test]
    fn a_text_read_out_of_room_starts_over() {
        let regex = Arc::new(RawRegex::new(b"[ab]*a[ab]{9}c$").expect("parses"));
        let mut text = Vec::new();
        for k in 0..20_000u32 {
            text.push(if k.wrapping_mul(2_654_435_761) >> 31 == 0 { b'a' } else { b'b' });
            if k % 997 == 0 {
                text.extend_from_slice(b"c\r\n");
            }
            if k % 1_301 == 0 {
                text.push(b'\r');
            }
        }
        let width = LineSearch::text(Arc::clone(&regex)).expect("a line search").members.len();
        let mut tight = LineSearch::with_room(Arc::clone(&regex), 4 * width, true).expect("a line search");
        assert_eq!(selected(&mut tight, &text), found_in_text(&regex, &text));
        assert!(tight.table.len() <= 5 * width, "held {} transitions", tight.table.len());
    }

    /// A word edge and the set engine's steps have no state to be held in.
    #[test]
    fn a_program_states_cannot_carry_has_no_line_search() {
        for pattern in ["\\bword\\b", "a\\Bb", "(?=a)a", "(a)\\1", "(?>a)b"] {
            let regex = Arc::new(RawRegex::new(pattern.as_bytes()).expect(pattern));
            assert!(LineSearch::new(regex).is_none(), "{pattern}");
        }
    }

    /// Stray-byte steps are reported, since a search leaves them out.
    #[test]
    fn a_program_says_when_it_reads_stray_bytes() {
        let reads = |pattern: &str| LineSearch::new(Arc::new(RawRegex::new(pattern.as_bytes()).expect(pattern))).expect(pattern).reads_stray_bytes();
        assert!(reads("."));
        assert!(reads("[^a]"));
        assert!(!reads("a"));
        assert!(!reads("[a-z]+"));
    }
}
