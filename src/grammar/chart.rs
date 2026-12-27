//! The chart parse: one pass over the tokens that computes a value over every
//! derivation of a text.
//!
//! An item is a slot of an alternative and the position at which the
//! alternative began. At each position the parse keeps the items that wait for
//! a nonterminal to begin there (Earley 1970). When the nonterminal has
//! matched up to a later position, the items that waited for it move behind it
//! at that position.
//!
//! The nonterminals that end at a position are completed in an order in which
//! each value is finished before another one uses it: first those that begin
//! last, and of those that begin at the same position the inner ones first
//! (Stolcke 1995).
//!
//! An item is made only where the next token can come after it. For a grammar
//! that can be read with one token of lookahead, a position then has a limited
//! number of items, and the time grows with the number of tokens. For a
//! grammar with many derivations of one text the time grows with the cube of
//! that number and the memory with its square.
//!
//! Two kinds of derivations are left out, which would otherwise have no end: a
//! rule never has itself inside over the same tokens, as in `a := <a> | "x"`,
//! and each round of a repetition takes at least one token. Only `X+` over no
//! tokens has one round that takes none.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap};

use super::compiled::{Compiled, Form, Steps, Symbol};
use super::{Quant, Semiring};
use crate::fxhash::FxFinalBuild;

/// What the chart computes.
pub(super) trait Algebra {
    /// The value of the first symbols of an alternative over the tokens they
    /// take.
    type Part: Clone;
    /// The value of a nonterminal over the tokens it takes.
    type Whole: Clone;
    /// The value of no symbols.
    fn empty(&mut self) -> Self::Part;
    /// `part`, and after it the token at the position `at`.
    fn token(&mut self, part: &Self::Part, at: usize) -> Self::Part;
    /// `part`, and after it a nonterminal.
    fn then(&mut self, part: &Self::Part, whole: &Self::Whole) -> Self::Part;
    /// The nonterminal of the alternative `alt`, whose symbols are `part`.
    fn close(&mut self, alt: u32, part: &Self::Part) -> Self::Whole;
    /// Two ways to read the same symbols over the same tokens, as one value.
    fn either_part(&mut self, a: Self::Part, b: Self::Part) -> Self::Part;
    /// Two ways to read one nonterminal over the same tokens, as one value.
    fn either_whole(&mut self, a: Self::Whole, b: Self::Whole) -> Self::Whole;
}

/// Whether a text has a derivation at all.
pub(super) struct Accept;

impl Algebra for Accept {
    type Part = ();
    type Whole = ();

    fn empty(&mut self) {}

    fn token(&mut self, (): &(), _at: usize) {}

    fn then(&mut self, (): &(), (): &()) {}

    fn close(&mut self, _alt: u32, (): &()) {}

    fn either_part(&mut self, (): (), (): ()) {}

    fn either_whole(&mut self, (): (), (): ()) {}
}

/// The value of a text in a semiring.
pub(super) struct Values<S> {
    /// The value of the weight of each alternative of the rules.
    weights: Vec<S>,
}

impl<S: Semiring> Values<S> {
    pub(super) fn new(g: &Compiled, weight_of: impl Fn(f64) -> S) -> Values<S> {
        Values { weights: g.weights.iter().map(|&weight| weight_of(weight)).collect() }
    }
}

impl<S: Semiring> Algebra for Values<S> {
    type Part = S;
    type Whole = S;

    fn empty(&mut self) -> S {
        S::one()
    }

    fn token(&mut self, part: &S, _at: usize) -> S {
        part.clone()
    }

    fn then(&mut self, part: &S, whole: &S) -> S {
        part.mul(whole)
    }

    fn close(&mut self, alt: u32, part: &S) -> S {
        match self.weights.get(alt as usize) {
            Some(weight) => weight.mul(part),
            None => part.clone(),
        }
    }

    fn either_part(&mut self, a: S, b: S) -> S {
        a.add(&b)
    }

    fn either_whole(&mut self, a: S, b: S) -> S {
        a.add(&b)
    }
}

/// A grammar and what to compute with it.
pub(super) struct Chart<'g, A: Algebra> {
    g: &'g Compiled,
    pub(super) algebra: A,
    /// The value of each nonterminal over no tokens, where it can take none.
    over_none: Vec<Option<A::Whole>>,
}

impl<'g, A: Algebra> Chart<'g, A> {
    pub(super) fn new(g: &'g Compiled, algebra: A) -> Chart<'g, A> {
        let mut chart = Chart { g, algebra, over_none: vec![None; g.forms.len()] };
        let order = g.same.in_order();
        for component in order.chunk_by(|&a, &b| g.same.of[a as usize] == g.same.of[b as usize]) {
            // The values of a component are set together: while one of them is
            // computed, the others depend on the rules around them.
            let values: Vec<Option<A::Whole>> =
                component.iter().map(|&part| chart.whole_over_none(part, &mut Vec::new())).collect();
            for (&part, value) in component.iter().zip(values) {
                chart.over_none[part as usize] = value;
            }
        }
        chart
    }

    /// The value of `part` over no tokens, with none of the rules `around` it
    /// inside it.
    fn whole_over_none(&mut self, part: u32, around: &mut Vec<u32>) -> Option<A::Whole> {
        let g = self.g;
        if let Some(known) = &self.over_none[part as usize] {
            return Some(known.clone());
        }
        let is_rule = g.forms[part as usize] == Form::Rule;
        if !g.empty[part as usize] || is_rule && around.contains(&part) {
            return None;
        }
        if is_rule {
            around.push(part);
        }
        let mut whole = None;
        for alt in g.alts(part) {
            if let Some(symbols) = self.symbols_over_none(alt, around) {
                let one = self.algebra.close(alt, &symbols);
                whole = Some(self.with_other(whole, one));
            }
        }
        if is_rule {
            around.pop();
        }
        whole
    }

    /// The value of the symbols of `alt` over no tokens.
    fn symbols_over_none(&mut self, alt: u32, around: &mut Vec<u32>) -> Option<A::Part> {
        let g = self.g;
        let form = g.forms[g.part_of(alt) as usize];
        let mut value = self.algebra.empty();
        if matches!(form, Form::Repeat(Quant::Star | Quant::Opt)) {
            return Some(value);
        }
        for slot in g.first_slot(alt).. {
            let Some(next) = g.slots[slot as usize].next else { break };
            let Symbol::Part(inner) = next else { return None };
            let whole = self.whole_over_none(inner, around)?;
            value = self.algebra.then(&value, &whole);
            if form == Form::Repeat(Quant::Plus) {
                break;
            }
        }
        Some(value)
    }

    fn with_other(&mut self, known: Option<A::Whole>, whole: A::Whole) -> A::Whole {
        match known {
            Some(known) => self.algebra.either_whole(known, whole),
            None => whole,
        }
    }

    /// `part`, the value of the symbols before `slot`, with the symbol after
    /// `slot` over no tokens. The end of a repetition's rounds adds nothing.
    fn leave_out(&mut self, slot: u32, part: A::Part) -> A::Part {
        let here = &self.g.slots[slot as usize];
        if let Some(Symbol::Part(inner)) = here.next
            && !matches!(self.g.forms[self.g.part_of(here.alt) as usize], Form::Repeat(_))
            && let Some(whole) = &self.over_none[inner as usize]
        {
            return self.algebra.then(&part, whole);
        }
        part
    }

    /// The value of the symbols before `slot` over no tokens.
    fn lead(&mut self, slot: u32) -> A::Part {
        let mut part = self.algebra.empty();
        for before in self.g.first_slot(self.g.slots[slot as usize].alt)..slot {
            part = self.leave_out(before, part);
        }
        part
    }

    /// The value of the nonterminal around `inner`, which is the symbol after
    /// `slot` and takes all the tokens of its alternative.
    fn around(&mut self, slot: u32, inner: &A::Whole) -> A::Whole {
        let g = self.g;
        let before = self.lead(slot);
        let mut part = self.algebra.then(&before, inner);
        for behind in g.leading(g.slots[slot as usize].then) {
            part = self.leave_out(behind, part);
        }
        self.algebra.close(g.slots[slot as usize].alt, &part)
    }

    /// The value of the start rule over all of `steps`; `None` where it has no
    /// derivation of them.
    pub(super) fn run(&mut self, steps: &Steps) -> Option<A::Whole> {
        let start = self.g.start()?;
        if steps.end() == 0 {
            return self.over_none[start as usize].clone();
        }
        let expected = vec![0; self.g.forms.len()];
        let mut run = Run {
            chart: self,
            steps,
            at: 0,
            items: Vec::new(),
            index: HashMap::default(),
            matched: BinaryHeap::new(),
            closed: None,
            waiting: Vec::new(),
            waiting_from: vec![0],
            reached: BTreeMap::new(),
            expected,
            answer: None,
        };
        run.expect(start);
        run.sort_waiting();
        while let Some((at, reached)) = run.reached.pop_first() {
            run.move_to(at, reached);
        }
        run.answer
    }
}

/// An alternative that began at `origin` and has matched up to `slot` at the
/// present position.
struct Item<P> {
    slot: u32,
    origin: usize,
    value: Option<P>,
}

/// An item that waits for `part`, the nonterminal after its slot.
struct Waiting<P> {
    part: u32,
    slot: u32,
    origin: usize,
    value: P,
}

/// An item behind a token.
struct Reached<P> {
    slot: u32,
    origin: usize,
    value: P,
}

/// One pass over the tokens.
struct Run<'c, 'g, A: Algebra> {
    chart: &'c mut Chart<'g, A>,
    steps: &'c Steps,
    at: usize,
    /// The items at the present position that began at an earlier one.
    items: Vec<Item<A::Part>>,
    /// The index in `items` of each slot and origin.
    index: HashMap<(u32, usize), usize, FxFinalBuild>,
    /// The ends of alternatives that are reached: where they began, the
    /// component of their nonterminal, and their slot. The next one to
    /// complete is at the top.
    matched: BinaryHeap<(usize, Reverse<u32>, Reverse<u32>)>,
    /// The cycle that is being completed, whose items complete nothing more.
    closed: Option<(usize, u32)>,
    /// The waiting items of all positions so far, those of one position by the
    /// nonterminal they wait for.
    waiting: Vec<Waiting<A::Part>>,
    /// Where the waiting items of each position begin, up to this one.
    waiting_from: Vec<usize>,
    /// The items behind the tokens read so far, by position.
    reached: BTreeMap<usize, Vec<Reached<A::Part>>>,
    /// The last position at which each nonterminal was expected, plus one.
    expected: Vec<usize>,
    answer: Option<A::Whole>,
}

impl<A: Algebra> Run<'_, '_, A> {
    /// Goes on at the position `at`, where the tokens before it give the items
    /// `reached`.
    fn move_to(&mut self, at: usize, reached: Vec<Reached<A::Part>>) {
        self.at = at;
        self.items.clear();
        self.index.clear();
        self.waiting_from.resize(at + 1, self.waiting.len());
        for Reached { slot, origin, value } in reached {
            if let Some(item) = self.item(slot, origin) {
                self.add(item, value);
            }
        }
        self.complete_all();
        self.leave_symbols_out();
        for item in 0..self.items.len() {
            let Item { slot, origin, value } = &mut self.items[item];
            if let (slot, origin, Some(value)) = (*slot, *origin, value.take()) {
                self.go_on(slot, origin, value);
            }
        }
        self.sort_waiting();
    }

    /// The item at `slot` from `origin`, made where the next token can come
    /// after it. The items behind symbols that can be left out are made with
    /// it.
    fn item(&mut self, slot: u32, origin: usize) -> Option<usize> {
        if let Some(&item) = self.index.get(&(slot, origin)) {
            return Some(item);
        }
        let g = self.chart.g;
        let made = self.items.len();
        for slot in g.leading(slot) {
            if self.index.contains_key(&(slot, origin)) || !g.fits(slot, self.steps, self.at) {
                break;
            }
            self.index.insert((slot, origin), self.items.len());
            self.items.push(Item { slot, origin, value: None });
            let here = &g.slots[slot as usize];
            if here.next.is_none() {
                let component = g.same.of[g.part_of(here.alt) as usize];
                if self.closed != Some((origin, component)) {
                    self.matched.push((origin, Reverse(component), Reverse(slot)));
                }
            }
        }
        (self.items.len() > made).then_some(made)
    }

    /// Adds one more way to reach an item.
    fn add(&mut self, item: usize, value: A::Part) {
        let item = &mut self.items[item];
        item.value = Some(match item.value.take() {
            Some(known) => self.chart.algebra.either_part(known, value),
            None => value,
        });
    }

    /// Completes each nonterminal that has matched up to this position.
    fn complete_all(&mut self) {
        let g = self.chart.g;
        let mut ends: Vec<u32> = Vec::new();
        while let Some(&(origin, Reverse(component), _)) = self.matched.peek() {
            ends.clear();
            while let Some(&(from, Reverse(of), Reverse(end))) = self.matched.peek()
                && (from, of) == (origin, component)
            {
                self.matched.pop();
                ends.push(end);
            }
            if g.same.cyclic[component as usize] {
                self.complete_cycle(component, origin, &ends);
            } else if let Some(whole) = self.whole(&ends, origin) {
                self.complete(g.part_of(g.slots[ends[0] as usize].alt), origin, &whole);
            }
        }
    }

    /// The value of a nonterminal from `origin` to this position, where `ends`
    /// are the ends of its alternatives that are reached.
    fn whole(&mut self, ends: &[u32], origin: usize) -> Option<A::Whole> {
        let mut whole = None;
        for &end in ends {
            if let Some(symbols) = self.symbols(end, origin) {
                let one = self.chart.algebra.close(self.chart.g.slots[end as usize].alt, &symbols);
                whole = Some(self.chart.with_other(whole, one));
            }
        }
        whole
    }

    /// The value of all symbols of the alternative that ends at the slot
    /// `end`, from `origin` to this position.
    fn symbols(&mut self, end: u32, origin: usize) -> Option<A::Part> {
        let g = self.chart.g;
        let first = g.first_slot(g.slots[end as usize].alt);
        let mut slot = end;
        while slot > first && g.slots[slot as usize - 1].skip == Some(slot) {
            slot -= 1;
        }
        // The last tokens can end at each of these slots, with the symbols
        // after it left out.
        let mut value: Option<A::Part> = None;
        loop {
            if let Some(&item) = self.index.get(&(slot, origin))
                && let Some(here) = self.items[item].value.clone()
            {
                value = Some(match value {
                    Some(value) => self.chart.algebra.either_part(value, here),
                    None => here,
                });
            }
            if slot == end {
                return value;
            }
            value = value.map(|value| self.chart.leave_out(slot, value));
            slot += 1;
        }
    }

    /// Moves the items that wait at `origin` for `part` behind it, now that it
    /// has matched up to this position with the value `whole`.
    fn complete(&mut self, part: u32, origin: usize, whole: &A::Whole) {
        let g = self.chart.g;
        if origin == 0 && self.at == self.steps.end() && Some(part) == g.start() {
            self.answer = Some(whole.clone());
        }
        let end = self.waiting_from[origin + 1];
        let mut next = self.waiting_from[origin];
        next += self.waiting[next..end].partition_point(|waiting| waiting.part < part);
        while next < end && self.waiting[next].part == part {
            let Waiting { slot, origin, .. } = self.waiting[next];
            if let Some(item) = self.item(g.slots[slot as usize].then, origin) {
                let value = self.chart.algebra.then(&self.waiting[next].value, whole);
                self.add(item, value);
            }
            next += 1;
        }
    }

    /// Completes the nonterminals of a cycle, each of which can take all the
    /// tokens of another one, from `origin` to this position. `ends` are the
    /// ends of their alternatives that are reached.
    fn complete_cycle(&mut self, component: u32, origin: usize, ends: &[u32]) {
        let g = self.chart.g;
        let part_at = |slot: u32| g.part_of(g.slots[slot as usize].alt);
        // Each nonterminal of the cycle that has matched, with its value where
        // no other one of them takes all its tokens.
        let mut own: Vec<(u32, Option<A::Whole>)> = Vec::new();
        for ends in ends.chunk_by(|&a, &b| part_at(a) == part_at(b)) {
            own.push((part_at(ends[0]), self.whole(ends, origin)));
        }
        // One around a matched one has matched too, where the next token can
        // come after it.
        let steps = g.cycle(component);
        let mut seen = 0;
        while let Some(&(inner, _)) = own.get(seen) {
            for &(_, outer, slot) in steps {
                if g.slots[slot as usize].next == Some(Symbol::Part(inner))
                    && own.iter().all(|(known, _)| *known != outer)
                    && g.can_follow(outer, self.steps, self.at)
                {
                    own.push((outer, None));
                }
            }
            seen += 1;
        }
        let mut wholes = Vec::with_capacity(own.len());
        for &(part, _) in &own {
            if let Some(whole) = self.whole_in_cycle(part, &own, steps) {
                wholes.push((part, whole));
            }
        }
        self.closed = Some((origin, component));
        for (part, whole) in &wholes {
            self.complete(*part, origin, whole);
        }
        self.closed = None;
    }

    /// The value of `part`, a nonterminal of the cycle with the steps `steps`:
    /// its own value in `own`, and those of the others that it can have inside
    /// over the same tokens. No rule is inside itself.
    fn whole_in_cycle(&mut self, part: u32, own: &[(u32, Option<A::Whole>)], steps: &[(u32, u32, u32)]) -> Option<A::Whole> {
        let g = self.chart.g;
        let own_value = |part: u32| own.iter().find(|(known, _)| *known == part).map(|(_, value)| value);
        let mut whole = own_value(part).cloned().flatten();
        // The way in from `part`: each nonterminal, the slot before it in the
        // one around it, and the next step to try.
        let mut way: Vec<(u32, u32, usize)> = vec![(part, 0, 0)];
        while let Some(&(from, _, next)) = way.last() {
            let Some(&(_, outer, slot)) = steps.get(next) else {
                way.pop();
                continue;
            };
            let last = way.len() - 1;
            way[last].2 += 1;
            let Some(Symbol::Part(inner)) = g.slots[slot as usize].next else { continue };
            let is_around = g.forms[inner as usize] == Form::Rule && way.iter().any(|&(known, _, _)| known == inner);
            if outer != from || is_around {
                continue;
            }
            let Some(value) = own_value(inner) else { continue };
            way.push((inner, slot, 0));
            if let Some(value) = value {
                let mut found = value.clone();
                for &(_, slot, _) in way[1..].iter().rev() {
                    found = self.chart.around(slot, &found);
                }
                whole = Some(self.chart.with_other(whole, found));
            }
        }
        whole
    }

    /// Gives each item behind a symbol that can be left out its value without
    /// that symbol.
    fn leave_symbols_out(&mut self) {
        let g = self.chart.g;
        let goes_on = |slot: u32| g.slots[slot as usize].skip.filter(|&behind| g.slots[behind as usize].next.is_some());
        let mut from: Vec<usize> = (0..self.items.len()).filter(|&item| goes_on(self.items[item].slot).is_some()).collect();
        // In the order of the slots, each value is finished before the next
        // slot takes it.
        from.sort_unstable_by_key(|&item| self.items[item].slot);
        for item in from {
            let Item { slot, origin, ref value } = self.items[item];
            if let Some(value) = value.clone()
                && let Some(behind) = goes_on(slot)
                && let Some(&behind) = self.index.get(&(behind, origin))
            {
                let value = self.chart.leave_out(slot, value);
                self.add(behind, value);
            }
        }
    }

    /// Goes on with an item: over the next token, or by waiting for the
    /// nonterminal after its slot.
    fn go_on(&mut self, slot: u32, origin: usize, value: A::Part) {
        let g = self.chart.g;
        let here = &g.slots[slot as usize];
        match here.next {
            Some(Symbol::Token(terminal)) => {
                for &(found, to) in self.steps.at(self.at) {
                    if found == terminal {
                        self.reach(to, here.then, origin, &value);
                    }
                }
            }
            Some(Symbol::Part(part)) if g.can_begin(part, self.steps, self.at) => {
                self.waiting.push(Waiting { part, slot, origin, value });
                self.expect(part);
            }
            _ => {}
        }
    }

    /// Makes the item at `slot` behind the token at this position, which ends
    /// at `to`.
    fn reach(&mut self, to: usize, slot: u32, origin: usize, before: &A::Part) {
        let value = self.chart.algebra.token(before, self.at);
        self.reached.entry(to).or_default().push(Reached { slot, origin, value });
    }

    /// Begins `part` at this position, and each nonterminal that can take its
    /// first token.
    fn expect(&mut self, part: u32) {
        let g = self.chart.g;
        let mut asked = vec![part];
        while let Some(part) = asked.pop() {
            if std::mem::replace(&mut self.expected[part as usize], self.at + 1) == self.at + 1 {
                continue;
            }
            for &(terminal, to) in self.steps.at(self.at) {
                for &(_, _, slot) in g.starting_with(part, terminal) {
                    let before = self.chart.lead(slot);
                    self.reach(to, g.slots[slot as usize].then, self.at, &before);
                }
            }
            for &(_, slot) in g.starting_inside(part) {
                if let Some(Symbol::Part(inner)) = g.slots[slot as usize].next
                    && g.can_begin(inner, self.steps, self.at)
                {
                    let value = self.chart.lead(slot);
                    self.waiting.push(Waiting { part: inner, slot, origin: self.at, value });
                    asked.push(inner);
                }
            }
        }
    }

    /// Puts the waiting items of this position in the order in which
    /// [`Self::complete`] finds them.
    fn sort_waiting(&mut self) {
        let from = self.waiting_from[self.at];
        self.waiting[from..].sort_by_key(|waiting| waiting.part);
    }
}
