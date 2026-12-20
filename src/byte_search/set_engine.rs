//! The set engine: the raw searches the Pike VM in [`super`] does not run.
//!
//! A pattern with lookaround, a reference to a group or an atomic group runs
//! here, and so does one read under the backtracking empty-loop reading whose
//! loops can run empty. The search folds the program over the input as a set
//! of states, one position at a time, and never backtracks. A state is a step
//! of the program at a byte position with its register environment, the spans
//! the groups took. The states are kept in priority order, so the first one
//! found at a step and position is the preferred derivation, and a later
//! arrival with the same future is dropped: its future is the step, the
//! position and the spans a reference reads, since no other span changes what
//! a state can match. The order gives leftmost-first after the fact, as the
//! token set engine's preference paths give it there, and the states ranked
//! below a match go on running, marked, for the longest end from its start.
//!
//! Lookaround and an atomic group run their body by a search of its own,
//! anchored where the state is, in the same steps. That search keeps the
//! reading the body prefers, and any byte it reads ahead or behind is in the
//! input already, so what the assertion answers is known at once and the
//! state keeps its place in the order. A state that takes several bytes at
//! once, by an atomic group or a reference, waits in its place until the
//! position it reaches. A pattern's cost grows with the input by a power set
//! by how deep it nests and how many groups a reference reads: polynomial,
//! where a backtracking search's is exponential.
//!
//! What the two empty-loop readings differ on is what a loop does once a run
//! of its body takes no byte. By default a state returning to a step already
//! reached at that position is dropped, the Pike VM's rule. Under the
//! backtracking reading the program has a check after such a body: a state
//! whose run took nothing leaves the loop, so an empty run is taken once, as
//! Python's re takes it.
//!
//! The search also records how far it looked, so a stream can tell which
//! starts are settled by the bytes it has been given: see [`advance`].

use std::collections::{HashMap, HashSet};

use super::{Ends, Inst, Preference, RawMatch, RawRegex, Reached, StreamState, inside_char, placing_read_end, stray_at};
use crate::bytepat;
use crate::fxhash::FxBuild;

/// A state's spans: two slots for each group, the whole match's first, then
/// the position at which each group opened, where a run of a group not yet
/// closed is kept separately from the span a reference reads.
type Slots = Vec<Option<usize>>;

/// The most answers a search keeps at once. The answers only save work, so
/// past this they are dropped and found again.
const MEMO_MOST: usize = 1 << 16;

/// What the set engine has beside a program's steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Program {
    /// Each body an assertion or an atomic group runs.
    pub(super) bodies: Vec<Body>,
    /// The slots a reference reads, which a state's future turns on.
    pub(super) held: Vec<usize>,
    /// How many slots a state has.
    pub(super) width: usize,
    /// How far back of a position the pattern reads, by its lookbehinds.
    pub(super) reaches_back: usize,
}

/// A body an assertion or an atomic group runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Body {
    /// Its first step.
    pub(super) entry: usize,
    /// The slots whose values decide what it answers: those it reads, and
    /// those it sets, whose value stays where its reading does not touch them.
    pub(super) asks: Vec<usize>,
    /// The slots a reading of it can set.
    pub(super) sets: Vec<usize>,
}

/// One state of the search at a position.
#[derive(Clone, Debug)]
pub(super) struct Thread {
    /// The step it waits at, or takes up on waking.
    pc: usize,
    /// The position it wakes at, past the one it is at; `0` for one awake.
    wake: usize,
    /// Whether a match ranked above it was found, so it can only lengthen
    /// that match.
    demoted: bool,
    /// Whether it was cut.
    dead: bool,
    slots: Slots,
}

/// What makes two states one: the step, the position they wake at, the loops
/// whose runs have taken nothing so far, and the slots a reference reads.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    pc: usize,
    wake: usize,
    fresh: Vec<usize>,
    held: Vec<Option<usize>>,
}

/// The states reached at one position.
type Seen = HashSet<Key, FxBuild>;

/// One entry of the walk over the steps that take no byte: a step to explore,
/// or a slot or a loop's mark to put back.
enum Frame {
    Explore(usize),
    Slot(usize, Option<usize>),
    Fresh(usize, bool),
}

/// A question put to a body: from where, ending where if anywhere in
/// particular, and with what in the slots it turns on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Asked {
    body: usize,
    from: usize,
    to: Option<usize>,
    held: Vec<Option<usize>>,
}

/// What a body answered: where its preferred reading ends and what that
/// reading leaves in the slots it can set, if it has one, and how far the
/// answer looked.
#[derive(Clone, Debug)]
struct Answer {
    found: Option<(usize, Slots)>,
    looked: usize,
}

/// The lists one search over a body steps in, kept for the next.
struct Lists {
    current: Vec<Thread>,
    following: Vec<Thread>,
    seen: Seen,
}

impl Lists {
    fn empty() -> Lists {
        Lists { current: Vec::new(), following: Vec::new(), seen: Seen::default() }
    }
}

/// One search over an input, its answers shared by the searches of the bodies
/// inside it.
struct Search<'a> {
    regex: &'a RawRegex,
    program: &'a Program,
    input: &'a [u8],
    memo: HashMap<Asked, Answer, FxBuild>,
    spare: Vec<Lists>,
    /// One past the furthest byte looked at; a question about the input's end
    /// looks at one past its last byte.
    looked: usize,
}

impl<'a> Search<'a> {
    fn new(regex: &'a RawRegex, program: &'a Program, input: &'a [u8]) -> Self {
        Search { regex, program, input, memo: HashMap::default(), spare: Vec::new(), looked: 0 }
    }

    /// Records that a reading looked at the bytes before `end`.
    fn look(&mut self, end: usize) {
        self.looked = self.looked.max(end);
    }

    /// Slots of no match yet.
    fn empty_slots(&self) -> Slots {
        vec![None; self.program.width]
    }

    /// The state at step `pc` in the slots `slots`, waking at `wake`, with the
    /// loops `fresh` having taken nothing.
    fn key(&self, pc: usize, wake: usize, fresh: &[usize], slots: &[Option<usize>]) -> Key {
        Key { pc, wake, fresh: fresh.to_vec(), held: self.program.held.iter().map(|&s| slots[s]).collect() }
    }

    /// Puts a state on `list` waking at the position `wake` at step `pc`,
    /// unless one with its future is there already.
    fn sleep(&self, list: &mut Vec<Thread>, seen: &mut Seen, pc: usize, wake: usize, demoted: bool, slots: Slots) {
        if seen.insert(self.key(pc, wake, &[], &slots)) {
            list.push(Thread { pc, wake, demoted, dead: false, slots });
        }
    }

    /// Follows the state at step `pc` through every step that takes no byte
    /// at `at`, in priority order, adding a state to `list` at each step that
    /// takes one, or waits, and at the match. A state whose future a state
    /// added before already has is ranked lower, and is dropped.
    fn add(&mut self, list: &mut Vec<Thread>, seen: &mut Seen, pc: usize, demoted: bool, mut slots: Slots, at: usize) {
        let regex = self.regex;
        let program = self.program;
        let mut fresh: Vec<usize> = Vec::new();
        let mut stack = vec![Frame::Explore(pc)];
        while let Some(frame) = stack.pop() {
            let pc = match frame {
                Frame::Slot(slot, value) => {
                    slots[slot] = value;
                    continue;
                }
                Frame::Fresh(id, on) => {
                    set_fresh(&mut fresh, id, on);
                    continue;
                }
                Frame::Explore(pc) => pc,
            };
            if !seen.insert(self.key(pc, 0, &fresh, &slots)) {
                continue;
            }
            match &regex.insts[pc] {
                Inst::Split { first, second } => {
                    stack.push(Frame::Explore(*second));
                    stack.push(Frame::Explore(*first));
                }
                Inst::Save { slot, next } => {
                    stack.push(Frame::Slot(*slot, slots[*slot]));
                    slots[*slot] = Some(at);
                    stack.push(Frame::Explore(*next));
                }
                Inst::Close { group, open, next } => {
                    let (start, end) = (2 * group, 2 * group + 1);
                    stack.push(Frame::Slot(start, slots[start]));
                    stack.push(Frame::Slot(end, slots[end]));
                    slots[start] = slots[*open];
                    slots[end] = Some(at);
                    stack.push(Frame::Explore(*next));
                }
                Inst::Look { look, next } => {
                    self.look_at(*look, at);
                    if bytepat::look_holds(*look, self.input, at) {
                        stack.push(Frame::Explore(*next));
                    }
                }
                Inst::Ahead { body, negated, next } => match (self.answer(*body, at, None, &slots), *negated) {
                    (Some((_, values)), false) => {
                        take(&mut stack, &mut slots, &program.bodies[*body].sets, values);
                        stack.push(Frame::Explore(*next));
                    }
                    (None, true) => stack.push(Frame::Explore(*next)),
                    _ => {}
                },
                Inst::Behind { body, negated, least, most, next } => match (self.behind(*body, at, *least, *most, &slots), *negated) {
                    (Some(values), false) => {
                        take(&mut stack, &mut slots, &program.bodies[*body].sets, values);
                        stack.push(Frame::Explore(*next));
                    }
                    (None, true) => stack.push(Frame::Explore(*next)),
                    _ => {}
                },
                Inst::Atomic { body, next } => {
                    if let Some((end, values)) = self.answer(*body, at, None, &slots) {
                        let sets = &program.bodies[*body].sets;
                        if end == at {
                            take(&mut stack, &mut slots, sets, values);
                            stack.push(Frame::Explore(*next));
                        } else {
                            let mut woken = slots.clone();
                            for (&slot, value) in sets.iter().zip(values) {
                                woken[slot] = value;
                            }
                            self.sleep(list, seen, *next, end, demoted, woken);
                        }
                    }
                }
                Inst::BackRef { group, fold, next } => {
                    if let Some((start, end)) = span_of(&slots, *group)
                        && let Some(taken) = self.same_text(start, end, at, *fold)
                    {
                        if taken == 0 {
                            stack.push(Frame::Explore(*next));
                        } else {
                            self.sleep(list, seen, *next, at + taken, demoted, slots.clone());
                        }
                    }
                }
                Inst::Iterate { id, next } => {
                    stack.push(Frame::Fresh(*id, false));
                    set_fresh(&mut fresh, *id, true);
                    stack.push(Frame::Explore(*next));
                }
                Inst::Iterated { id, exit, again } => {
                    if fresh.binary_search(id).is_ok() {
                        stack.push(Frame::Fresh(*id, true));
                        set_fresh(&mut fresh, *id, false);
                        stack.push(Frame::Explore(*exit));
                    } else {
                        stack.push(Frame::Explore(*again));
                    }
                }
                Inst::Byte { .. } | Inst::Stray { .. } | Inst::Match | Inst::Done => {
                    list.push(Thread { pc, wake: 0, demoted, dead: false, slots: slots.clone() });
                }
            }
        }
    }

    /// Records what `look` reads to answer at `at`.
    fn look_at(&mut self, look: bytepat::Look, at: usize) {
        self.look(bytepat::look_read_end(look, self.input, at));
    }

    /// Moves `t`, at `at`, on to `at + 1`: one awake takes the byte its step
    /// asks for, one that wakes there takes up its step, and one that wakes
    /// later waits on.
    fn step(&mut self, t: &Thread, at: usize, list: &mut Vec<Thread>, seen: &mut Seen) {
        let regex = self.regex;
        if t.wake > at + 1 {
            self.sleep(list, seen, t.pc, t.wake, t.demoted, t.slots.clone());
            return;
        }
        let pc = if t.wake == at + 1 {
            t.pc
        } else {
            match &regex.insts[t.pc] {
                Inst::Byte { class, next } => {
                    self.look(at + 1);
                    if at >= self.input.len() || !class.has(self.input[at]) {
                        return;
                    }
                    *next
                }
                Inst::Stray { except, next } => {
                    self.look(placing_read_end(self.input, at));
                    if at >= self.input.len() || !stray_at(self.input, at) || except.has(self.input[at]) {
                        return;
                    }
                    *next
                }
                _ => return,
            }
        };
        self.add(list, seen, pc, t.demoted, t.slots.clone(), at + 1);
    }

    /// How many bytes from `at` repeat the bytes from `start` to `end`; under
    /// `fold` character by character as it folds them, a stray byte as that
    /// byte. `None` where they do not.
    fn same_text(&mut self, start: usize, end: usize, at: usize, fold: Option<bytepat::ByteFold>) -> Option<usize> {
        let input = self.input;
        let (mut from, mut to) = (start, at);
        while from < end {
            let decoded = fold.and_then(|fold| bytepat::next_char(&input[..end], from).map(|read| (read, fold)));
            match decoded {
                Some(((c, width), fold)) => {
                    self.look(bytepat::char_read_end(input, to));
                    let (d, taken) = bytepat::next_char(input, to)?;
                    if !bytepat::folds_with(c, d, fold) {
                        return None;
                    }
                    from += width;
                    to += taken;
                }
                None => {
                    self.look(to + 1);
                    if input.get(to) != Some(&input[from]) {
                        return None;
                    }
                    from += 1;
                    to += 1;
                }
            }
        }
        Some(to - at)
    }

    /// The reading of body `k` ending at `at`, from the start nearest it,
    /// `least` to `most` bytes back, as what that reading leaves in the slots
    /// the body sets.
    fn behind(&mut self, k: usize, at: usize, least: usize, most: Option<usize>, slots: &[Option<usize>]) -> Option<Slots> {
        if at < least {
            return None;
        }
        let furthest = most.map_or(0, |m| at.saturating_sub(m));
        (furthest..=at - least).rev().find_map(|from| self.answer(k, from, Some(at), slots).map(|(_, values)| values))
    }

    /// The reading body `k` prefers from `from`, ending at `to` where that is
    /// given: where it ends, and what it leaves in the slots the body sets.
    fn answer(&mut self, k: usize, from: usize, to: Option<usize>, slots: &[Option<usize>]) -> Option<(usize, Slots)> {
        let body = &self.program.bodies[k];
        let asked = Asked { body: k, from, to, held: body.asks.iter().map(|&s| slots[s]).collect() };
        if let Some(known) = self.memo.get(&asked) {
            let (found, looked) = (known.found.clone(), known.looked);
            self.look(looked);
            return found;
        }
        let outer = std::mem::take(&mut self.looked);
        let found = self.run(k, from, to, slots);
        let looked = self.looked;
        self.looked = outer.max(looked);
        if self.memo.len() >= MEMO_MOST {
            self.memo.clear();
        }
        self.memo.insert(asked, Answer { found: found.clone(), looked });
        found
    }

    /// Runs body `k` from `from`, its states in priority order: the first
    /// reading to end cuts those ranked below it, and one ranked above it
    /// that ends later replaces it. With `to`, a reading counts only where it
    /// ends there.
    fn run(&mut self, k: usize, from: usize, to: Option<usize>, slots: &[Option<usize>]) -> Option<(usize, Slots)> {
        let regex = self.regex;
        let body = &self.program.bodies[k];
        let mut lists = self.spare.pop().unwrap_or_else(Lists::empty);
        lists.seen.clear();
        self.add(&mut lists.current, &mut lists.seen, body.entry, false, slots.to_vec(), from);
        let mut best = None;
        let mut at = from;
        while !lists.current.is_empty() {
            lists.seen.clear();
            let mut i = 0;
            while i < lists.current.len() {
                let t = &lists.current[i];
                i += 1;
                if t.wake <= at && matches!(regex.insts[t.pc], Inst::Done) {
                    if to.is_none_or(|end| end == at) {
                        best = Some((at, body.sets.iter().map(|&s| t.slots[s]).collect()));
                        break;
                    }
                    continue;
                }
                if to != Some(at) {
                    self.step(t, at, &mut lists.following, &mut lists.seen);
                }
            }
            lists.current.clear();
            std::mem::swap(&mut lists.current, &mut lists.following);
            at += 1;
        }
        lists.following.clear();
        self.spare.push(lists);
        best
    }
}

/// Puts `values` in the slots `sets`, each put back by a frame on `stack`.
fn take(stack: &mut Vec<Frame>, slots: &mut Slots, sets: &[usize], values: Slots) {
    for (&slot, value) in sets.iter().zip(values) {
        stack.push(Frame::Slot(slot, slots[slot]));
        slots[slot] = value;
    }
}

/// Marks loop `id` in the sorted list `fresh`, or takes it off.
fn set_fresh(fresh: &mut Vec<usize>, id: usize, on: bool) {
    match (fresh.binary_search(&id), on) {
        (Err(at), true) => fresh.insert(at, id),
        (Ok(at), false) => {
            fresh.remove(at);
        }
        _ => {}
    }
}

/// The span group `k` last took, where it has taken one.
fn span_of(slots: &[Option<usize>], k: usize) -> Option<(usize, usize)> {
    match (slots.get(2 * k), slots.get(2 * k + 1)) {
        (Some(&Some(start)), Some(&Some(end))) => Some((start, end)),
        _ => None,
    }
}

/// [`RawRegex::find_at`] for a pattern this engine runs, `from` within
/// `input`, jumping by the runs `jump` names; and under `STREAM` whether the
/// match is settled where `input` is the start of a stream with more to
/// come: every state ranked above it ended before the input did, and no
/// state looked past the input's end. Where `LONGEST` does not ask for the
/// match's longest end, as a stream never does, the states ranked below the
/// match end with it.
pub(super) fn find_at<const STREAM: bool, const LONGEST: bool>(regex: &RawRegex, program: &Program, input: &[u8], from: usize, jump: super::Jump) -> Option<(RawMatch, bool)> {
    let mut search = Search::new(regex, program, input);
    let (mut current, mut following): (Vec<Thread>, Vec<Thread>) = (Vec::new(), Vec::new());
    let mut seen = Seen::default();
    // The slots of the leftmost-first match so far, and the longest end from
    // its start.
    let mut best: Option<Slots> = None;
    let mut longest = 0;
    let mut at = from;
    // The start the states now ended were begun at.
    let mut began = from;
    let (mut near, mut far) = ([super::Sighting::default(); super::NEAR_RUNS], Vec::new());
    let sightings = super::sightings_of(&mut near, &mut far, regex.runs.len());
    loop {
        // In a stream, what the states begun here look at on their way to
        // their first steps, with the first of them: they rank below every
        // state alive, so where one of those ends a match here, what they
        // look at cannot change it.
        let mut begun: Option<(usize, usize)> = None;
        if best.is_none() {
            // With no state alive the next match opens at the next position
            // one can start at, and no step is reached there yet. The last state
            // ended on the byte before `at`, so the states read the bytes
            // from where they began up to that one.
            if current.is_empty() {
                seen.clear();
                match regex.next_start(input, at, input.len(), at.saturating_sub(began + 1), jump, sightings) {
                    Some(start) => (at, began) = (start, start),
                    None => break,
                }
            }
            let slots = search.empty_slots();
            let (first, looked) = (current.len(), search.looked);
            search.add(&mut current, &mut seen, regex.start, false, slots, at);
            if STREAM {
                begun = Some((first, std::mem::replace(&mut search.looked, looked)));
            }
        }
        if current.is_empty() {
            if let Some((_, looked)) = begun {
                search.look(looked);
            }
            // A match was found and every state after it ended, or the input
            // is read to its end; else no state began here, and the next
            // position is tried.
            if best.is_some() || at >= input.len() {
                break;
            }
            at += 1;
            continue;
        }
        seen.clear();
        let mut above_begun = false;
        let mut i = 0;
        while i < current.len() {
            let t = &current[i];
            if t.dead {
                i += 1;
                continue;
            }
            if t.wake > at || !matches!(regex.insts[t.pc], Inst::Match) {
                search.step(t, at, &mut following, &mut seen);
                i += 1;
                continue;
            }
            let began = t.slots[0].expect("a state records where it began");
            let demoted = t.demoted;
            if STREAM && began == at {
                search.look(super::placing_read_end(input, at));
            }
            if began == at && inside_char(input, at) {
                i += 1;
                continue;
            }
            if demoted {
                longest = longest.max(at);
                i += 1;
                continue;
            }
            let same_start = best.as_ref().is_some_and(|b| b[0] == Some(began));
            longest = if same_start { longest.max(at) } else { at };
            let mut found = t.slots.clone();
            found[1] = Some(at);
            best = Some(found);
            above_begun |= begun.is_some_and(|(first, _)| i < first);
            // A state ranked below this one ends no earlier leftmost-first
            // match: from the same start it can only lengthen the longest
            // end, and from a later start it can do neither. Where the
            // longest end is not asked for, it ends either.
            for later in &mut current[i + 1..] {
                if LONGEST && later.slots[0] == Some(began) {
                    later.demoted = true;
                } else {
                    later.dead = true;
                }
            }
            i += 1;
        }
        if let Some((_, looked)) = begun
            && !above_begun
        {
            search.look(looked);
        }
        if at >= input.len() {
            break;
        }
        // The steps reached are now those of the states at the next position,
        // where a state starting there is ranked below them.
        at += 1;
        std::mem::swap(&mut current, &mut following);
        following.clear();
    }
    let found = best?;
    let span = |k: usize| match (found[2 * k], found[2 * k + 1]) {
        (Some(s), Some(e)) => Some((s, e)),
        _ => None,
    };
    let (start, end) = span(0).expect("a match has its start and its end");
    // The loop ends with states still alive only at the input's end; one
    // asleep, or awake at a step that takes a byte, waits for one.
    let settled = !STREAM
        || (search.looked <= input.len()
            && !current.iter().any(|t| !t.dead && !t.demoted && (t.wake > at || !matches!(regex.insts[t.pc], Inst::Match))));
    Some((RawMatch { start, end, longest_end: longest, groups: (1..=regex.groups).map(span).collect() }, settled))
}

/// [`RawRegex::ends_from`] for a pattern this engine runs, `from` within
/// `input`: no state is cut when another matches, a state that takes several
/// bytes at once keeps its link while it waits, and one that ends keeps its
/// link among those still running.
pub(super) fn ends_from(regex: &RawRegex, program: &Program, input: &[u8], from: usize, limit: usize, groups: bool, edge: &mut dyn FnMut(usize) -> bool) -> Ends {
    let mut search = Search::new(regex, program, input);
    let (mut current, mut following): (Vec<Thread>, Vec<Thread>) = (Vec::new(), Vec::new());
    let (mut places, mut next_places) = (Vec::new(), Vec::new());
    let mut seen = Seen::default();
    let mut order = Preference::new();
    let mut reached = Vec::new();
    let slots = search.empty_slots();
    search.add(&mut current, &mut seen, regex.start, false, slots, from);
    let first = order.link_after(0);
    if search.looked > input.len() {
        order.mark_open(first);
    }
    order.replace(first, current.len(), &mut places);
    let mut at = from;
    loop {
        seen.clear();
        for (t, &place) in current.iter().zip(&places) {
            if t.wake > at || !matches!(regex.insts[t.pc], Inst::Match) {
                let taken = following.len();
                if at < limit {
                    search.looked = 0;
                    search.step(t, at, &mut following, &mut seen);
                    if search.looked > input.len() {
                        order.mark_open(place);
                    }
                } else if at >= input.len() {
                    order.mark_open(place);
                }
                order.replace(place, following.len() - taken, &mut next_places);
            } else if edge(at) {
                order.hold(place, reached.len());
                let spans = if groups { (1..=regex.groups).map(|k| span_of(&t.slots, k)).collect() } else { Vec::new() };
                reached.push(Reached { end: at, groups: spans });
            } else {
                order.remove(place);
            }
        }
        if following.is_empty() {
            let (reached, open) = order.in_order(reached);
            return Ends { reached, open };
        }
        at += 1;
        std::mem::swap(&mut current, &mut following);
        following.clear();
        std::mem::swap(&mut places, &mut next_places);
        next_places.clear();
    }
}

/// [`RawRegex::shortest_end`] for a pattern this engine runs, `from` within
/// `input`: every state runs, whatever its rank, and the first position at
/// which any of them reaches the match is the answer, an empty match counting only
/// at a character's edge.
pub(super) fn shortest_end(regex: &RawRegex, program: &Program, input: &[u8], from: usize) -> Option<usize> {
    let mut search = Search::new(regex, program, input);
    let (mut alive, mut started, mut following): (Vec<Thread>, Vec<Thread>, Vec<Thread>) = (Vec::new(), Vec::new(), Vec::new());
    let mut seen = Seen::default();
    let matched = |list: &[Thread], at: usize| list.iter().any(|t| t.wake <= at && matches!(regex.insts[t.pc], Inst::Match));
    for at in from..=input.len() {
        if matched(&alive, at) {
            return Some(at);
        }
        let slots = search.empty_slots();
        started.clear();
        search.add(&mut started, &mut seen, regex.start, false, slots, at);
        if matched(&started, at) && !inside_char(input, at) {
            return Some(at);
        }
        if at == input.len() {
            break;
        }
        seen.clear();
        following.clear();
        for t in alive.iter().chain(&started) {
            search.step(t, at, &mut following, &mut seen);
        }
        std::mem::swap(&mut alive, &mut following);
    }
    None
}

/// [`RawRegex::advance`] for a pattern this engine runs: every state runs,
/// whatever its rank, each position decided only once every byte its states
/// look at has arrived, so nothing kept turns on a byte to come. The cut moves
/// to each position where every state begun before it has ended and no byte
/// at or past it was looked at by the states that were. The ended states go
/// there, since a position they keep can be before the cut.
pub(super) fn advance(regex: &RawRegex, program: &Program, input: &[u8], state: &mut StreamState) {
    let mut search = Search::new(regex, program, input);
    let mut started: Vec<Thread> = Vec::new();
    let mut following: Vec<Thread> = Vec::new();
    let mut seen = Seen::default();
    loop {
        let at = state.at;
        if state.looked <= at && state.threads.iter().all(|t| t.wake <= at && matches!(regex.insts[t.pc], Inst::Match)) {
            state.threads.clear();
            state.cut = at;
        }
        if at >= input.len() {
            return;
        }
        search.looked = state.looked;
        seen.clear();
        started.clear();
        for t in &state.threads {
            seen.insert(search.key(t.pc, t.wake, &[], &t.slots));
        }
        let slots = search.empty_slots();
        search.add(&mut started, &mut seen, regex.start, false, slots, at);
        // An empty match asks whether its position is inside a character, and
        // the iteration after one steps a character on.
        if started.iter().any(|t| t.wake <= at && matches!(regex.insts[t.pc], Inst::Match)) {
            search.look(placing_read_end(input, at));
        }
        seen.clear();
        following.clear();
        for t in state.threads.iter().chain(&started) {
            search.step(t, at, &mut following, &mut seen);
        }
        if search.looked > input.len() {
            return;
        }
        state.looked = search.looked;
        std::mem::swap(&mut state.threads, &mut following);
        state.at += 1;
    }
}

/// `threads`, kept across a stream's pushes, once the first `by` bytes of the
/// stream's bytes are dropped. Every position a state keeps is `by` or past
/// it, since no state began before the cut and the bytes kept before the cut
/// contain what a lookbehind's groups took.
pub(super) fn shift(threads: &mut [Thread], by: usize) {
    for t in threads {
        if t.wake > 0 {
            t.wake -= by;
        }
        for slot in t.slots.iter_mut().flatten() {
            *slot -= by;
        }
    }
}
