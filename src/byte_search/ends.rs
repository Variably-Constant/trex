//! Where a match that opens at a place ends.
//!
//! With a match's start in hand, grep's readings ask only for its longest end. No
//! reading is preferred over another and no group is read, so the threads of a
//! search collapse into a set of steps, as they do for
//! [`LineSearch`](super::LineSearch), but this search starts nowhere else, and it
//! goes on past a match, keeping the last end it passed, until no step is left.
//!
//! A transition carries whether a match ends just past the byte it takes, and a
//! caller can refuse an end: a `-w` search's closing edge asks about the character
//! after an end, which no state holds, so the edge reads as holding here and the
//! caller says which ends it allows, and the same for the edge at the start. A
//! line is an input of its own, so `^` and `\A` hold at its first byte alone and
//! `$` and `\z` at its end, which the line feed's class stands in for.

use std::collections::HashMap;
use std::sync::Arc;

use super::lines::{byte_classes, step_number};
use super::{Inst, RawRegex};
use crate::bytepat::Look;
use crate::fxhash::FxBuild;

/// A transition not built yet.
const UNBUILT: u32 = 0x7FFF_FFFF;
/// The transition out of a reading with no step left.
const DEAD: u32 = 0x7FFF_FFFE;
/// The bit of a transition that says a match ends past the byte it takes.
const ENDS: u32 = 0x8000_0000;
/// How many transitions a search holds before it starts over. The table only
/// saves work, so what is dropped is built again and no answer changes.
const MOST_TRANSITIONS: usize = 1 << 24;

/// A search for the longest end of a match from a given start, keeping what it
/// builds from one start to the next.
pub struct EndSearch {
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
    /// The state a search starts in at a line's first byte.
    first: u32,
    /// The state a search starts in anywhere else in a line.
    inside: u32,
    /// How many transitions to hold.
    room: usize,
    /// The steps a walk has still to follow.
    stack: Vec<usize>,
    /// The steps a walk has reached.
    seen: Vec<bool>,
}

impl EndSearch {
    /// The end search of `regex`, where its steps can be held in a state: a
    /// program on the set engine, one that asks about a word edge inside it or one
    /// that can take a stray byte holds steps a state cannot, and a match that can
    /// take no byte has no end to look for.
    #[must_use]
    pub fn new(regex: Arc<RawRegex>) -> Option<EndSearch> {
        EndSearch::with_room(regex, MOST_TRANSITIONS)
    }

    fn with_room(regex: Arc<RawRegex>, room: usize) -> Option<EndSearch> {
        let refused = |inst: &Inst| matches!(inst, Inst::Stray { .. } | Inst::Look { look: Look::WordBoundary | Look::NotWordBoundary, .. });
        if regex.set.is_some() || regex.insts.iter().any(refused) {
            return None;
        }
        let (classes, members) = byte_classes(&regex);
        let steps = regex.insts.len();
        let mut search = EndSearch {
            regex,
            classes,
            members,
            table: Vec::new(),
            states: Vec::new(),
            known: HashMap::default(),
            first: DEAD,
            inside: DEAD,
            room,
            stack: Vec::new(),
            seen: vec![false; steps],
        };
        search.stack.push(search.regex.start);
        if search.closure(true, true).1 {
            return None;
        }
        search.start_states();
        Some(search)
    }

    /// Makes the two states a search can start in.
    fn start_states(&mut self) {
        self.stack.push(self.regex.start);
        let (waiting, _no_match_takes_nothing) = self.closure(true, false);
        self.first = self.state_of(waiting);
        self.stack.push(self.regex.start);
        let (waiting, _no_match_takes_nothing) = self.closure(false, false);
        self.inside = self.state_of(waiting);
    }

    /// The last end a match from `place` of `line`, which holds no line feed, runs
    /// to that `allowed` lets through. A try reads a byte of `budget` for each it
    /// takes, and gives up where that runs out, which it does without saying so:
    /// a caller holding an empty budget has no answer.
    pub fn longest_end(&mut self, line: &[u8], place: usize, budget: &mut usize, allowed: impl Fn(usize) -> bool) -> Option<usize> {
        let mut state = if place == 0 { self.first } else { self.inside };
        let mut last = None;
        let mut i = place;
        while i < line.len() {
            if *budget == 0 {
                return last;
            }
            *budget -= 1;
            let class = usize::from(self.classes[usize::from(line[i])]);
            let mut next = self.table[state as usize + class];
            if next == UNBUILT {
                next = self.build(state, class);
            }
            i += 1;
            if next & ENDS != 0 && allowed(i) {
                last = Some(i);
            }
            state = next & !ENDS;
            if state == DEAD {
                return last;
            }
        }
        let class = usize::from(self.classes[usize::from(b'\n')]);
        let mut next = self.table[state as usize + class];
        if next == UNBUILT {
            next = self.build(state, class);
        }
        if next & ENDS != 0 && allowed(line.len()) {
            last = Some(line.len());
        }
        last
    }

    /// Follows the steps on the stack through every step that takes no byte, at a
    /// line's start or end where `at_start` and `at_end` say. Gives the steps that
    /// wait, ascending, and whether a match ends here.
    fn closure(&mut self, at_start: bool, at_end: bool) -> (Vec<u32>, bool) {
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
                Inst::Save { next, .. } | Inst::Look { look: Look::NoWordBefore | Look::NoWordAfter, next } => self.stack.push(*next),
                Inst::Look { look: Look::LineStart | Look::Start, next } => {
                    if at_start {
                        self.stack.push(*next);
                    }
                }
                Inst::Look { next, .. } => {
                    if at_end {
                        self.stack.push(*next);
                    } else {
                        waiting.push(step_number(pc));
                    }
                }
                Inst::Byte { .. } => waiting.push(step_number(pc)),
                Inst::Match => matched = true,
                _a_program_new_refuses => {}
            }
        }
        waiting.sort_unstable();
        (waiting, matched)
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

    /// Where `state` goes on a byte of `class`, kept in the table. The line feed's
    /// class stands for a line's end.
    #[cold]
    #[inline(never)]
    fn build(&mut self, state: u32, class: usize) -> u32 {
        let regex = Arc::clone(&self.regex);
        let held = Box::clone(&self.states[state as usize / self.members.len()]);
        let byte = self.members[class];
        for &step in &*held {
            match &regex.insts[step as usize] {
                Inst::Byte { class, next } if byte != b'\n' && class.has(byte) => self.stack.push(*next),
                Inst::Look { look: Look::LineEnd | Look::End, next } if byte == b'\n' => self.stack.push(*next),
                _waits_for_another_byte => {}
            }
        }
        let (waiting, matched) = self.closure(false, byte == b'\n');
        let ends = if matched { ENDS } else { 0 };
        if byte == b'\n' || waiting.is_empty() {
            self.table[state as usize + class] = DEAD | ends;
            return DEAD | ends;
        }
        if self.table.len() >= self.room {
            self.table.clear();
            self.states.clear();
            self.known.clear();
            self.start_states();
            return self.state_of(waiting) | ends;
        }
        let next = self.state_of(waiting) | ends;
        self.table[state as usize + class] = next;
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where a run of `regex` from each place of `line` ends, by the search and
    /// by the program itself.
    fn agree(search: &mut EndSearch, regex: &RawRegex, line: &[u8], src: &str) -> usize {
        let mut held = 0;
        for place in 0..line.len() {
            let found = regex.find_starting(line, place, place).map(|found| found.longest_end.max(found.end));
            let mut budget = usize::MAX;
            let end = search.longest_end(line, place, &mut budget, |_end| true);
            assert_eq!(end, found, "{src} over {:?} from {place}", String::from_utf8_lossy(line));
            held += usize::from(found.is_some());
        }
        held
    }

    /// From every place of every line of the raw oracle's cases, a search by
    /// states ends where the program's longest reading from there ends.
    #[test]
    fn an_end_search_ends_where_the_programs_longest_reading_does() {
        let mut held = 0;
        for (src, input, reading) in crate::oracle::raw_search_cases() {
            let regex = Arc::new(RawRegex::compile_reading(&crate::bytepat::parse_raw(src.as_bytes()).expect(&src), reading));
            let Some(mut search) = EndSearch::new(Arc::clone(&regex)) else { continue };
            for line in input.split(|&byte| byte == b'\n') {
                held += agree(&mut search, &regex, line, &src);
            }
        }
        assert!(held > 1_000, "{held} matches held");
    }

    /// `^` and `$` hold at the line's edges, wherever a try starts.
    #[test]
    fn a_lines_edges_match_at_its_ends_alone() {
        for pattern in ["^a", "a$", "^a$", "(^a|b)c?", "a($|b)", "\\Aab?", "ab?\\z", "(a|^b)+$"] {
            let regex = Arc::new(RawRegex::new(pattern.as_bytes()).expect(pattern));
            let mut search = EndSearch::new(Arc::clone(&regex)).expect(pattern);
            for line in [b"a".as_slice(), b"aa", b"ab", b"ba", b"bab", b"xa", b"ax", b"abc", b"aab"] {
                agree(&mut search, &regex, line, pattern);
            }
        }
    }

    /// A caller refusing an end gets the longest one it allows.
    #[test]
    fn a_refused_end_leaves_the_longest_one_allowed() {
        let regex = Arc::new(RawRegex::new(b"a+").expect("parses"));
        let mut search = EndSearch::new(regex).expect("a search");
        let mut budget = usize::MAX;
        assert_eq!(search.longest_end(b"aaaa", 0, &mut budget, |end| end != 4), Some(3));
        assert_eq!(search.longest_end(b"aaaa", 0, &mut budget, |end| end % 2 == 1), Some(3));
        assert_eq!(search.longest_end(b"aaaa", 0, &mut budget, |_end| false), None);
    }

    /// A budget stops a try, with no answer a caller can take for one.
    #[test]
    fn a_try_stops_when_its_budget_runs_out() {
        let regex = Arc::new(RawRegex::new(b"a+b").expect("parses"));
        let mut search = EndSearch::new(regex).expect("a search");
        let mut budget = 3;
        assert_eq!(search.longest_end(b"aaaaaab", 0, &mut budget, |_end| true), None);
        assert_eq!(budget, 0);
    }

    /// A program a state cannot hold has no end search, nor one that matches
    /// taking nothing.
    #[test]
    fn a_program_states_cannot_carry_has_no_end_search() {
        for pattern in ["\\bword", "a\\Bb", "(?=a)a", "(a)\\1", "(?>a)b", ".", "[^a]", "a*", "", "^", "$", "(a|)"] {
            let regex = Arc::new(RawRegex::new(pattern.as_bytes()).expect(pattern));
            assert!(EndSearch::new(regex).is_none(), "{pattern}");
        }
    }

    /// A search that runs out of room starts over and gives the same answers.
    #[test]
    fn a_search_out_of_room_starts_over() {
        let regex = Arc::new(RawRegex::new(b"[ab]*a[ab]{9}c").expect("parses"));
        let text: Vec<u8> = (0..4_000u32)
            .map(|k| {
                if k % 997 == 996 {
                    b'c'
                } else if k.wrapping_mul(2_654_435_761) >> 31 == 0 {
                    b'a'
                } else {
                    b'b'
                }
            })
            .collect();
        let width = EndSearch::new(Arc::clone(&regex)).expect("a search").members.len();
        let mut tight = EndSearch::with_room(Arc::clone(&regex), 4 * width).expect("a search");
        agree(&mut tight, &regex, &text[..600], "out of room");
        assert!(tight.table.len() <= 6 * width, "held {} transitions", tight.table.len());
    }
}
