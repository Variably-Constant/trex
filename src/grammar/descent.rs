//! The ordered parse. A rule takes the first of its alternatives that matches
//! where the rule begins, and a repetition takes as many rounds as it can.
//! Neither is tried again with another choice when what comes after it does
//! not match (a parsing expression grammar, Ford 2004).
//!
//! The parse has a stack of its own, so only memory limits how deep a tree can
//! be. The answer of each rule at each position is kept (packrat parsing), so
//! the time grows with the number of tokens.
//!
//! A left-recursive rule grows. In its first attempt the rule fails where it
//! begins with itself, and in each later one it is there what the attempt
//! before it matched, until an attempt takes no more tokens than the last one.
//! The answer of a rule can depend on another rule that grows at the same
//! position only where each of the two can begin with the other, and in that
//! case it is not kept. A rule that grows at an earlier position cannot be
//! reached from a later one.

use std::collections::HashMap;

use super::Quant;
use super::compiled::{Compiled, Form, Steps, Symbol};
use super::trees::{Child, EMPTY, Trees};
use crate::fxhash::FxFinalBuild;

/// A node, and the position after its tokens.
type Found = (usize, usize);

/// What goes on when the answer of a nonterminal is known.
enum Frame {
    /// An alternative of a rule or a group that begins at `origin`. The
    /// nonterminal is the symbol after `slot`, and `children` come before it.
    Choice { slot: u32, origin: usize, children: usize, keep: bool },
    /// A repetition: the nonterminal is one more round, at the position `at`,
    /// after `rounds` of them.
    Repeat { quant: Quant, slot: u32, at: usize, rounds: usize, children: usize },
    /// A left-recursive rule that grows at `origin`.
    Grow { rule: u32, origin: usize, keep: bool },
}

/// A left-recursive rule, and the most it has matched so far at `origin`.
struct Growing {
    rule: u32,
    origin: usize,
    best: Option<Found>,
}

/// One step of the parse.
enum Next {
    /// Match a nonterminal at a position.
    Match(u32, usize),
    /// Give the answer to the nonterminal that waits for it.
    Answer(Option<Found>),
}

struct Descent<'a, 'g> {
    g: &'g Compiled,
    steps: &'a Steps,
    trees: &'a mut Trees<'g>,
    frames: Vec<Frame>,
    /// The rules that grow, those at later positions after the others.
    growing: Vec<Growing>,
    kept: HashMap<(u32, usize), Option<Found>, FxFinalBuild>,
}

/// The ordered parse of the rule `start` at the beginning of the tokens
/// `steps`, each of which goes to the next position: its node in `trees`, and
/// the position after its tokens.
pub(super) fn parse<'g>(g: &'g Compiled, steps: &Steps, trees: &mut Trees<'g>, start: u32) -> Option<Found> {
    let mut descent =
        Descent { g, steps, trees, frames: Vec::new(), growing: Vec::new(), kept: HashMap::default() };
    let mut next = Next::Match(start, 0);
    loop {
        next = match next {
            Next::Match(part, at) => descent.begin(part, at),
            Next::Answer(found) => match descent.frames.pop() {
                Some(frame) => descent.go_on(frame, found),
                None => return found,
            },
        };
    }
}

impl Descent<'_, '_> {
    /// Begins the nonterminal `part` at the position `at`.
    fn begin(&mut self, part: u32, at: usize) -> Next {
        let g = self.g;
        let from = g.first_slot(g.alts(part).start);
        let mut keep = true;
        match g.forms[part as usize] {
            Form::Repeat(quant) => return self.rounds(quant, from, at, 0, EMPTY),
            Form::Group => return self.alternative(from, at, at, EMPTY, false),
            Form::Rule => {}
        }
        let component = g.corners.of[part as usize];
        for growing in self.growing.iter().rev().take_while(|growing| growing.origin == at) {
            if growing.rule == part {
                return Next::Answer(growing.best);
            }
            keep &= g.corners.of[growing.rule as usize] != component;
        }
        if keep && let Some(&found) = self.kept.get(&(part, at)) {
            return Next::Answer(found);
        }
        if g.corners.cyclic[component as usize] {
            self.growing.push(Growing { rule: part, origin: at, best: None });
            self.frames.push(Frame::Grow { rule: part, origin: at, keep });
            keep = false;
        }
        self.alternative(from, at, at, EMPTY, keep)
    }

    /// Goes on with the alternative of `slot` at the position `at`, `children`
    /// matched since `origin`, and where it does not match with the ones after
    /// it. `keep` is whether the answer is kept.
    fn alternative(&mut self, mut slot: u32, origin: usize, mut at: usize, mut children: usize, keep: bool) -> Next {
        loop {
            let here = self.g.slots[slot as usize];
            match here.next {
                Some(Symbol::Part(part)) => {
                    self.frames.push(Frame::Choice { slot, origin, children, keep });
                    return Next::Match(part, at);
                }
                Some(Symbol::Token(terminal)) if self.steps.matches(at, terminal) => {
                    children = self.trees.after(children, Child::Token(at));
                    at += 1;
                    slot = here.then;
                }
                Some(Symbol::Token(_)) => match self.after(here.alt) {
                    Some(from) => (slot, at, children) = (from, origin, EMPTY),
                    None => return self.answer(here.alt, origin, None, keep),
                },
                None => {
                    let node = self.trees.node(here.alt, children);
                    return self.answer(here.alt, origin, Some((node, at)), keep);
                }
            }
        }
    }

    /// The first slot of the alternative after `alt`, of the same nonterminal.
    fn after(&self, alt: u32) -> Option<u32> {
        let alts = self.g.alts(self.g.part_of(alt));
        (alt + 1 < alts.end).then(|| self.g.first_slot(alt + 1))
    }

    /// The answer of the nonterminal of `alt` at `origin`.
    fn answer(&mut self, alt: u32, origin: usize, found: Option<Found>, keep: bool) -> Next {
        if keep {
            self.kept.insert((self.g.part_of(alt), origin), found);
        }
        Next::Answer(found)
    }

    /// Goes on with a repetition at `slot` and the position `at`, `children`
    /// matched in `rounds` rounds.
    fn rounds(&mut self, quant: Quant, slot: u32, mut at: usize, mut rounds: usize, mut children: usize) -> Next {
        while rounds < quant.bounds().1 {
            match self.g.slots[slot as usize].next {
                Some(Symbol::Part(part)) => {
                    self.frames.push(Frame::Repeat { quant, slot, at, rounds, children });
                    return Next::Match(part, at);
                }
                Some(Symbol::Token(terminal)) if self.steps.matches(at, terminal) => {
                    children = self.trees.after(children, Child::Token(at));
                    at += 1;
                    rounds += 1;
                }
                _ => break,
            }
        }
        self.end_rounds(quant, slot, at, rounds, children)
    }

    /// The answer of a repetition that takes no more rounds.
    fn end_rounds(&mut self, quant: Quant, slot: u32, at: usize, rounds: usize, children: usize) -> Next {
        if rounds < quant.bounds().0 {
            return Next::Answer(None);
        }
        let node = self.trees.node(self.g.slots[slot as usize].alt, children);
        Next::Answer(Some((node, at)))
    }

    /// Goes on with `frame`, whose nonterminal has the answer `found`.
    fn go_on(&mut self, frame: Frame, found: Option<Found>) -> Next {
        match (frame, found) {
            (Frame::Choice { slot, origin, children, keep }, Some((node, end))) => {
                let children = self.trees.after(children, Child::Node(node));
                self.alternative(self.g.slots[slot as usize].then, origin, end, children, keep)
            }
            (Frame::Choice { slot, origin, keep, .. }, None) => {
                let alt = self.g.slots[slot as usize].alt;
                match self.after(alt) {
                    Some(from) => self.alternative(from, origin, origin, EMPTY, keep),
                    None => self.answer(alt, origin, None, keep),
                }
            }
            (Frame::Repeat { quant, slot, at, rounds, children }, Some((node, end))) if end > at => {
                let children = self.trees.after(children, Child::Node(node));
                self.rounds(quant, slot, end, rounds + 1, children)
            }
            (Frame::Repeat { quant, slot, at, rounds, children }, _) => {
                self.end_rounds(quant, slot, at, rounds, children)
            }
            (Frame::Grow { rule, origin, keep }, found) => {
                let from = self.g.alts(rule).start;
                let Some(growing) = self.growing.last_mut() else { return Next::Answer(found) };
                let grew = match (found, growing.best) {
                    (Some((_, end)), Some((_, before))) => end > before,
                    (found, _) => found.is_some(),
                };
                if grew {
                    growing.best = found;
                    self.frames.push(Frame::Grow { rule, origin, keep });
                    return self.alternative(self.g.first_slot(from), origin, origin, EMPTY, false);
                }
                let best = growing.best;
                self.growing.pop();
                self.answer(from, origin, best, keep)
            }
        }
    }
}
