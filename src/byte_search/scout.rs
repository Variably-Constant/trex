//! Where a match of a raw search can be.
//!
//! A pattern with no bytes that every match contains, a class of digits, an
//! alternation or a word in either case, still cannot match just anywhere. Every
//! way through a program takes one of the steps of a cut: a set of byte-taking
//! steps with no way around all of them. A step of a cut and the bytes that can
//! follow it make a print, and [`Prints`] finds prints across a buffer a vector at
//! a time, so a search only reads the lines in which a print occurs.
//!
//! The cut kept is the one whose prints occur least in ordinary text. Each step
//! weighs what its print weighs, every other way from one step to the next cannot
//! be cut, and the lightest cut is then a minimum cut of the program, which a
//! maximum flow finds, so the choice covers branches, loops and shared tails with
//! no pattern read by a rule of its own.
//!
//! A line never contains a line feed, so no class here does, and a step that takes
//! only a line feed can run in no line. What a print finds is a place to ask about
//! and no more: a match need not start there, and a place may not be in a match.

use std::collections::VecDeque;

use super::{Inst, RawRegex};
use crate::byte_nfa::ByteClass;
use crate::byte_simd::{PRINT_GROUPS, PRINT_WIDTH, Prints, byte_share};

/// The room of an arc no cut can take.
const UNCUT: u64 = u64::MAX >> 2;
/// The weight of a print that every place fits.
const WHOLE: f64 = (1u64 << 48) as f64;
/// The level of a node a flow cannot reach.
const UNREACHED: u32 = u32::MAX;
/// The share of ordinary text past which a scout of openings is no help.
const MOST_OPENINGS: f64 = 1.0 / 8.0;

/// A search for the places a match of a raw search can be.
#[derive(Clone, Debug)]
pub struct Scout {
    prints: Prints,
    /// The most bytes a match takes before its first place, `None` where a loop
    /// or a step no class says leaves that open.
    reach: Option<usize>,
}

impl Scout {
    /// The scout of `regex`, or `None` where a match need take no byte, so no
    /// place is more likely than another.
    #[must_use]
    pub fn of(regex: &RawRegex) -> Option<Scout> {
        let insts = &regex.insts;
        let levels = levels_of(insts);
        let shares = byte_shares();
        let sink = insts.len();
        let mut network = Network::new(sink + 1);
        for (pc, inst) in insts.iter().enumerate() {
            if let Some((class, next)) = takes(inst) {
                network.arc(pc, next, weight(&print_of(class, next, &levels), &shares));
            } else if matches!(inst, Inst::Match) {
                network.arc(pc, sink, UNCUT);
            } else {
                for step in free_steps(inst).into_iter().flatten() {
                    network.arc(pc, step, UNCUT);
                }
            }
        }
        let near = network.source_side(regex.start, sink)?;
        let prints = insts.iter().enumerate().filter_map(|(pc, inst)| {
            let (class, next) = takes(inst)?;
            (near[pc] && !near[next]).then(|| print_of(class, next, &levels))
        });
        Some(Scout { prints: Prints::new(&groups_of(prints.collect())), reach: reach_of(insts, regex.start, &near) })
    }

    /// A scout for the places a match of `regex` can open, each a place to try a
    /// match from, or `None` where a match need take no byte, opens with a step no
    /// class says, or could open at `MOST_OPENINGS` of ordinary text or more, past
    /// which trying each place costs more than reading the text once.
    #[must_use]
    pub fn opening(regex: &RawRegex) -> Option<Scout> {
        let insts = &regex.insts;
        let mut seen = vec![false; insts.len()];
        let mut stack = vec![regex.start];
        let mut first = Vec::new();
        while let Some(pc) = stack.pop() {
            if std::mem::replace(&mut seen[pc], true) {
                continue;
            }
            match &insts[pc] {
                Inst::Match | Inst::Done | Inst::Atomic { .. } | Inst::BackRef { .. } => return None,
                inst => match takes(inst) {
                    Some(taken) => first.push(taken),
                    None => stack.extend(free_steps(inst).into_iter().flatten()),
                },
            }
        }
        let levels = levels_of(insts);
        let shares = byte_shares();
        let prints: Vec<Vec<ByteClass>> = first.into_iter().map(|(class, next)| print_of(class, next, &levels)).collect();
        let weighed: f64 = prints.iter().map(|print| weight(print, &shares) as f64 / WHOLE).sum();
        (weighed < MOST_OPENINGS).then(|| Scout { prints: Prints::new(&groups_of(prints)), reach: Some(0) })
    }

    /// The first place in `haystack` at or after `at` a match can be near.
    #[must_use]
    pub fn find(&self, haystack: &[u8], at: usize) -> Option<usize> {
        self.prints.find(haystack, at)
    }

    /// The most bytes a match takes before the first place in it, where that
    /// is bounded: a match starts no further than this before any place found
    /// from where it starts on.
    #[must_use]
    pub fn reach(&self) -> Option<usize> {
        self.reach
    }

    /// The prints this finds, for a search that finds them elsewhere.
    #[must_use]
    pub fn prints(&self) -> &Prints {
        &self.prints
    }
}

/// How many passes [`reach_of`] takes before it calls a program's reach open.
const MOST_REACH_PASSES: usize = 64;

/// The most bytes a way from `start` takes among the steps in `near`, which are
/// the steps before a cut: every way stays among them up to its first step of the
/// cut, whatever it does after. A loop among them, or a step that takes bytes no
/// class says, leaves that open.
fn reach_of(insts: &[Inst], start: usize, near: &[bool]) -> Option<usize> {
    let mut longest: Vec<Option<usize>> = vec![None; insts.len()];
    longest[start] = Some(0);
    for _pass in 0..MOST_REACH_PASSES {
        let mut moved = false;
        for pc in (0..insts.len()).rev() {
            let Some(here) = longest[pc] else { continue };
            if matches!(insts[pc], Inst::BackRef { .. } | Inst::Atomic { .. }) {
                return None;
            }
            let (steps, took) = match takes(&insts[pc]) {
                Some((_class, next)) => ([Some(next), None], 1),
                None => (free_steps(&insts[pc]), 0),
            };
            for step in steps.into_iter().flatten().filter(|&step| near[step]) {
                if longest[step].is_none_or(|held| held < here + took) {
                    longest[step] = Some(here + took);
                    moved = true;
                }
            }
        }
        if !moved {
            return longest.into_iter().flatten().max();
        }
    }
    None
}

/// The bytes `inst` takes within a line and the step after it, where it takes one.
/// A stray byte is never part of a character, so never one below 0x80.
fn takes(inst: &Inst) -> Option<(ByteClass, usize)> {
    match inst {
        Inst::Byte { class, next } => Some((class.intersect(ByteClass::just(b'\n').negate()), *next)),
        Inst::Stray { except, next } => Some((ByteClass::range(0x80, 0xFF).intersect(except.negate()), *next)),
        _takes_no_byte => None,
    }
}

/// The steps `inst` goes on at having taken no byte the program says: a reference
/// or an atomic group takes bytes of its own, which no cut here reads, so a way
/// through one goes straight on.
fn free_steps(inst: &Inst) -> [Option<usize>; 2] {
    match inst {
        Inst::Split { first, second } => [Some(*first), Some(*second)],
        Inst::Iterated { exit, again, .. } => [Some(*exit), Some(*again)],
        Inst::Save { next, .. }
        | Inst::Look { next, .. }
        | Inst::Close { next, .. }
        | Inst::Ahead { next, .. }
        | Inst::Behind { next, .. }
        | Inst::Atomic { next, .. }
        | Inst::BackRef { next, .. }
        | Inst::Iterate { next, .. } => [Some(*next), None],
        Inst::Byte { .. } | Inst::Stray { .. } | Inst::Match | Inst::Done => [None, None],
    }
}

/// What a byte some way ahead of a step can be.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Upcoming {
    class: ByteClass,
    /// A way from the step ends before that byte, or takes bytes no class says.
    open: bool,
}

/// For every step, what `taking` says about the byte-taking steps reached from it
/// with no byte between. `taking` is given a step's bytes and the step after it.
fn upcoming(insts: &[Inst], taking: impl Fn(ByteClass, usize) -> Upcoming) -> Vec<Upcoming> {
    let mut held = vec![Upcoming { class: ByteClass::none(), open: false }; insts.len()];
    loop {
        let mut moved = false;
        for (pc, inst) in insts.iter().enumerate() {
            let own = takes(inst).map(|(class, next)| taking(class, next));
            let ends = matches!(inst, Inst::Match | Inst::Done | Inst::Atomic { .. } | Inst::BackRef { .. });
            let mut here = own.unwrap_or(Upcoming { class: ByteClass::none(), open: ends });
            for step in free_steps(inst).into_iter().flatten() {
                here = Upcoming { class: here.class.union(held[step].class), open: here.open || held[step].open };
            }
            if here != held[pc] {
                held[pc] = here;
                moved = true;
            }
        }
        if !moved {
            return held;
        }
    }
}

/// What each step can take one byte on, then two bytes on, as far as a print reads
/// past its first byte.
fn levels_of(insts: &[Inst]) -> Vec<Vec<Upcoming>> {
    let mut levels: Vec<Vec<Upcoming>> = Vec::with_capacity(PRINT_WIDTH - 1);
    for depth in 0..PRINT_WIDTH - 1 {
        let level = upcoming(insts, |class, next| match depth.checked_sub(1) {
            Some(before) => levels[before][next],
            None => Upcoming { class, open: false },
        });
        levels.push(level);
    }
    levels
}

/// Each byte's share of ordinary text.
fn byte_shares() -> [f64; 256] {
    std::array::from_fn(|byte| byte_share(byte as u8))
}

/// The classes of the bytes a match taking a byte of `class` takes from there on,
/// `next` being the step after that byte, as far as they are certain.
fn print_of(class: ByteClass, next: usize, levels: &[Vec<Upcoming>]) -> Vec<ByteClass> {
    let mut print = Vec::with_capacity(PRINT_WIDTH);
    print.push(class);
    for level in levels {
        if level[next].open {
            break;
        }
        print.push(level[next].class);
    }
    print
}

/// What `print` weighs: about how often a place in ordinary text fits it, a step
/// that can run at all never weighing nothing.
fn weight(print: &[ByteClass], shares: &[f64; 256]) -> u64 {
    let share = |class: &ByteClass| (0..=255u8).filter(|&byte| class.has(byte)).map(|byte| shares[usize::from(byte)]).sum::<f64>();
    let fits: f64 = print.iter().map(|class| share(class).min(1.0)).product();
    ((fits * WHOLE) as u64).max(1)
}

/// The lowest byte of `class`, which sorts prints that start the same way
/// together.
fn lowest_byte(class: &ByteClass) -> u8 {
    (0..=255u8).find(|&byte| class.has(byte)).unwrap_or(u8::MAX)
}

/// `prints` in at most [`PRINT_GROUPS`] groups, those sorted next to each other
/// sharing one, which keeps what a shared group lets through close to what its
/// prints do.
fn groups_of(mut prints: Vec<Vec<ByteClass>>) -> Vec<Vec<ByteClass>> {
    prints.sort_by_key(|print| print.iter().map(lowest_byte).collect::<Vec<u8>>());
    prints.dedup();
    let each = prints.len().div_ceil(PRINT_GROUPS).max(1);
    prints.chunks(each).map(joined).collect()
}

/// One print every print of `group` fits, as long as the shortest of them.
fn joined(group: &[Vec<ByteClass>]) -> Vec<ByteClass> {
    let width = group.iter().map(Vec::len).min().unwrap_or(0);
    (0..width).map(|offset| group.iter().fold(ByteClass::none(), |all, print| all.union(print[offset]))).collect()
}

/// A flow network: each arc is stored next to the arc that gives its flow back, so
/// an arc's number with its low bit turned over is its partner.
struct Network {
    /// The arcs out of each node.
    out: Vec<Vec<usize>>,
    /// Where each arc goes.
    to: Vec<usize>,
    /// What each arc can still carry.
    room: Vec<u64>,
}

impl Network {
    fn new(nodes: usize) -> Network {
        Network { out: vec![Vec::new(); nodes], to: Vec::new(), room: Vec::new() }
    }

    /// An arc from `from` to `to` carrying up to `room`.
    fn arc(&mut self, from: usize, to: usize, room: u64) {
        self.out[from].push(self.to.len());
        self.to.push(to);
        self.room.push(room);
        self.out[to].push(self.to.len());
        self.to.push(from);
        self.room.push(0);
    }

    /// Each node's level, its count of arcs from `source` along arcs with room.
    fn levels(&self, source: usize) -> Vec<u32> {
        let mut level = vec![UNREACHED; self.out.len()];
        level[source] = 0;
        let mut queue = VecDeque::from([source]);
        while let Some(node) = queue.pop_front() {
            for &arc in &self.out[node] {
                if self.room[arc] > 0 && level[self.to[arc]] == UNREACHED {
                    level[self.to[arc]] = level[node] + 1;
                    queue.push_back(self.to[arc]);
                }
            }
        }
        level
    }

    /// Runs the most flow from `source` to `sink`, by Dinic's method, and gives the
    /// nodes it leaves on `source`'s side of the lightest cut, or `None` where an
    /// arc no cut can take runs the whole way. A flow's paths are walked with a
    /// stack of their own, since a long pattern's are as long as it is.
    fn source_side(mut self, source: usize, sink: usize) -> Option<Vec<bool>> {
        let mut flowed = 0u64;
        loop {
            let level = self.levels(source);
            if level[sink] == UNREACHED {
                return Some(level.iter().map(|&reached| reached != UNREACHED).collect());
            }
            let mut tried = vec![0usize; self.out.len()];
            let mut path: Vec<usize> = Vec::new();
            let mut node = source;
            loop {
                if node == sink {
                    let least = path.iter().map(|&arc| self.room[arc]).min().expect("a path to the sink has an arc");
                    flowed = flowed.saturating_add(least);
                    if flowed >= UNCUT {
                        return None;
                    }
                    for &arc in &path {
                        self.room[arc] -= least;
                        self.room[arc ^ 1] += least;
                    }
                    let full = path.iter().position(|&arc| self.room[arc] == 0).expect("the least arc is full");
                    node = self.to[path[full] ^ 1];
                    path.truncate(full);
                    continue;
                }
                let onward = self.out[node][tried[node]..]
                    .iter()
                    .position(|&arc| self.room[arc] > 0 && level[self.to[arc]] == level[node] + 1);
                match onward {
                    Some(skipped) => {
                        tried[node] += skipped;
                        let arc = self.out[node][tried[node]];
                        path.push(arc);
                        node = self.to[arc];
                    }
                    None => {
                        let Some(arc) = path.pop() else { break };
                        node = self.to[arc ^ 1];
                        tried[node] += 1;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scout(pattern: &str) -> Option<Scout> {
        Scout::of(&RawRegex::new(pattern.as_bytes()).expect(pattern))
    }

    /// A pattern whose match need take no byte has no place to look.
    #[test]
    fn a_match_that_can_take_no_byte_has_no_scout() {
        for pattern in ["", "a*", "a?", "(a|)", "^", "$", "\\b", "(?=a)", "(a)\\1|", "[0-9]*x?"] {
            assert!(scout(pattern).is_none(), "{pattern}");
        }
    }

    /// Bytes in a row narrow the places a class alone would give.
    #[test]
    fn a_scout_finds_a_run_of_a_class() {
        let digits = scout("[0-9]{4}").expect("takes bytes");
        assert_eq!(digits.find(b"a 1 22 333 4444", 0), Some(7));
        assert_eq!(digits.find(b"a 1 22 no more", 0), None);
    }

    /// Each branch of an alternation is looked for at once.
    #[test]
    fn a_scout_finds_every_branch() {
        let any = scout("whale|ship|ocean").expect("takes bytes");
        for (text, holds) in [("a whale", true), ("a ship", true), ("an ocean", true), ("a whole", false), ("a shop", false), ("an oven", false)] {
            assert_eq!(any.find(text.as_bytes(), 0).is_some(), holds, "{text}");
        }
    }

    /// A word in either case is a run of two-byte classes.
    #[test]
    fn a_scout_finds_a_word_in_either_case() {
        let word = scout("(?i)whale").expect("takes bytes");
        for (text, holds) in [("a whale", true), ("A WHALE", true), ("a wHaLe", true), ("a whole", false)] {
            assert_eq!(word.find(text.as_bytes(), 0).is_some(), holds, "{text}");
        }
    }

    /// A step that takes only a line feed runs in no line, so a pattern that has to
    /// take one is nowhere.
    #[test]
    fn a_pattern_that_takes_a_line_feed_is_in_no_line() {
        let across = scout("a\\nb").expect("takes bytes");
        assert_eq!(across.find(b"a b a ", 0), None);
    }

    /// Branches past the number the tables keep separate share groups, and each
    /// is found.
    #[test]
    fn more_groups_than_the_tables_fit_still_find_every_branch() {
        let words = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet", "kilo", "lima"];
        let any = scout(&words.join("|")).expect("takes bytes");
        for word in words {
            assert!(any.find(word.as_bytes(), 0).is_some(), "{word}");
        }
    }

    /// A reach counts the bytes before a cut, and a loop before one leaves it open.
    #[test]
    fn a_reach_is_the_most_a_match_takes_before_its_first_place() {
        assert_eq!(scout("zqx").expect("takes bytes").reach(), Some(0));
        assert!(scout("abcdefgh").expect("takes bytes").reach().is_some_and(|reach| reach <= 5));
        assert_eq!(scout("[a-z]+ [a-z]+ [0-9]+").expect("takes bytes").reach(), None);
        assert_eq!(scout("x+zqy").expect("takes bytes").reach(), None);
        assert_eq!(scout("zqy+x*").expect("takes bytes").reach(), Some(0));
    }

    /// Whatever a pattern contains, a line with a match in it has a place to look,
    /// over the raw oracle's cases.
    #[test]
    fn every_line_of_the_oracles_cases_with_a_match_has_a_place_to_look() {
        let mut held = 0;
        for (src, input, reading) in crate::oracle::raw_search_cases() {
            let regex = RawRegex::compile_reading(&crate::bytepat::parse_raw(src.as_bytes()).expect(&src), reading);
            let Some(scout) = Scout::of(&regex) else { continue };
            for line in input.split(|&byte| byte == b'\n') {
                if regex.find_at(line, 0).is_some() {
                    assert!(scout.find(line, 0).is_some(), "{src} over {:?}", String::from_utf8_lossy(line));
                    held += 1;
                }
            }
        }
        assert!(held > 1_000, "{held} lines held");
    }

    /// A search that tries only the places a match can open finds, over the raw
    /// oracle's cases, every match a search of every position finds.
    #[test]
    fn matches_found_from_their_openings_are_the_matches_of_every_position() {
        let mut held = 0;
        for (src, input, reading) in crate::oracle::raw_search_cases() {
            let regex = RawRegex::compile_reading(&crate::bytepat::parse_raw(src.as_bytes()).expect(&src), reading);
            let Some(opening) = Scout::opening(&regex) else { continue };
            for line in input.split(|&byte| byte == b'\n') {
                let mut at = 0;
                let mut walked = Vec::new();
                while let Some(place) = opening.find(line, at) {
                    match regex.find_starting(line, place, place) {
                        Some(found) => {
                            at = found.end.max(found.start + 1);
                            walked.push((found.start, found.end));
                        }
                        None => at = place + 1,
                    }
                }
                let mut every = Vec::new();
                let mut at = 0;
                while let Some(found) = regex.find_at(line, at) {
                    at = found.end.max(found.start + 1);
                    every.push((found.start, found.end));
                }
                assert_eq!(walked, every, "{src} over {:?}", String::from_utf8_lossy(line));
                held += every.len();
            }
        }
        assert!(held > 1_000, "{held} matches held");
    }
}
