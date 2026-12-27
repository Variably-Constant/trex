//! A grammar with its names resolved to numbers, as both parsers read it.
//!
//! Each rule is a nonterminal, and so are each group in parentheses and each
//! repetition inside a rule. Each literal text and each kind of token that the
//! grammar names is a terminal. A slot is a place in an alternative: before
//! one of its symbols, or at its end.

use std::collections::HashMap;
use std::ops::Range;

use super::{Quant, Rule, Sym};
use crate::fxhash::FxFinalBuild;
use crate::token::TokenKind;

/// One symbol of an alternative.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Symbol {
    /// A token, by the number of its terminal.
    Token(u32),
    /// A nonterminal, by its number.
    Part(u32),
}

/// How a nonterminal matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Form {
    /// A named rule: one of its alternatives, as a node of the tree.
    Rule,
    /// A group in parentheses: one of its alternatives, whose nodes belong to
    /// the rule around it.
    Group,
    /// `X*`, `X+` or `X?`: rounds of `X`, each of at least one token, whose
    /// nodes belong to the rule around them.
    Repeat(Quant),
}

/// A place in an alternative.
#[derive(Clone, Copy, Debug)]
pub(super) struct Slot {
    /// The alternative, counted over the whole grammar.
    pub(super) alt: u32,
    /// The symbol after this place; `None` at the end of the alternative.
    pub(super) next: Option<Symbol>,
    /// The slot behind `next`. Between two rounds of `X*` or `X+` it is this
    /// slot again.
    pub(super) then: u32,
    /// The slot to go on from without `next`: where `next` can take no token,
    /// or where a repetition can end.
    pub(super) skip: Option<u32>,
}

/// The strongly connected components of a graph. A component has a lower
/// number than every other component that reaches it.
#[derive(Clone, Debug, Default)]
pub(super) struct Components {
    /// The component of each node.
    pub(super) of: Vec<u32>,
    /// Whether each component has a cycle.
    pub(super) cyclic: Vec<bool>,
}

impl Components {
    /// The components of the graph whose edges leave each node as `edges`
    /// lists them (Tarjan 1972).
    fn new(edges: &[Vec<u32>]) -> Components {
        const NEW: usize = usize::MAX;
        let mut found = Components { of: vec![0; edges.len()], cyclic: Vec::new() };
        let mut number = vec![NEW; edges.len()];
        let mut lowest = vec![0; edges.len()];
        let mut open = vec![false; edges.len()];
        let mut stack: Vec<usize> = Vec::new();
        // Each node on the way down, with the next of its edges to follow.
        let mut path: Vec<(usize, usize)> = Vec::new();
        let mut seen = 0;
        for root in 0..edges.len() {
            if number[root] == NEW {
                path.push((root, 0));
            }
            while let Some(&(node, next)) = path.last() {
                if next == 0 {
                    number[node] = seen;
                    lowest[node] = seen;
                    seen += 1;
                    stack.push(node);
                    open[node] = true;
                }
                if let Some(&to) = edges[node].get(next) {
                    let (at, to) = (path.len() - 1, to as usize);
                    path[at].1 += 1;
                    if number[to] == NEW {
                        path.push((to, 0));
                    } else if open[to] {
                        lowest[node] = lowest[node].min(number[to]);
                    }
                    continue;
                }
                path.pop();
                if let Some(&(parent, _)) = path.last() {
                    lowest[parent] = lowest[parent].min(lowest[node]);
                }
                if lowest[node] == number[node] {
                    let component = found.cyclic.len() as u32;
                    let mut size = 0;
                    while let Some(member) = stack.pop() {
                        open[member] = false;
                        found.of[member] = component;
                        size += 1;
                        if member == node {
                            break;
                        }
                    }
                    found.cyclic.push(size > 1 || edges[node].contains(&(node as u32)));
                }
            }
        }
        found
    }

    /// The nodes in the order of their components.
    pub(super) fn in_order(&self) -> Vec<u32> {
        let mut nodes: Vec<u32> = (0..self.of.len() as u32).collect();
        nodes.sort_by_key(|&node| self.of[node as usize]);
        nodes
    }
}

/// Sets of terminals, by number.
#[derive(Clone, Debug, Default)]
struct Sets {
    words: usize,
    bits: Vec<u64>,
}

impl Sets {
    /// `sets` empty sets that can have any of `terminals` terminals.
    fn new(sets: usize, terminals: u32) -> Sets {
        let words = (terminals as usize).div_ceil(64);
        Sets { words, bits: vec![0; sets * words] }
    }

    fn insert(&mut self, set: u32, terminal: u32) {
        self.bits[set as usize * self.words + terminal as usize / 64] |= 1 << (terminal % 64);
    }

    fn has(&self, set: u32, terminal: u32) -> bool {
        self.bits[set as usize * self.words + terminal as usize / 64] >> (terminal % 64) & 1 == 1
    }

    /// Adds the terminals of `from` to `set`.
    fn join(&mut self, set: u32, from: u32) {
        for word in 0..self.words {
            let more = self.bits[from as usize * self.words + word];
            self.bits[set as usize * self.words + word] |= more;
        }
    }

    /// Adds the terminals of the set `from` of `other` to `set`.
    fn join_other(&mut self, set: u32, other: &Sets, from: u32) {
        for word in 0..self.words {
            self.bits[set as usize * self.words + word] |= other.bits[from as usize * self.words + word];
        }
    }
}

/// The tokens that can be read at each position of an input, as the terminals
/// they match.
pub(super) struct Steps {
    /// Where the steps of each position begin, and after them their number.
    from: Vec<usize>,
    /// A terminal, and the position after its token.
    steps: Vec<(u32, usize)>,
}

impl Steps {
    /// The steps of an input that has the tokens of the `i`th item of
    /// `positions` at the position `i`, each with its kind, its text and the
    /// position after it.
    pub(super) fn new<'t, P>(g: &Compiled, positions: P) -> Steps
    where
        P: Iterator<Item: Iterator<Item = (TokenKind, &'t [u8], usize)>>,
    {
        let mut found = Steps { from: Vec::new(), steps: Vec::new() };
        for tokens in positions {
            let from = found.steps.len();
            found.from.push(from);
            for (kind, text, to) in tokens {
                for terminal in g.terminals_of(kind, text) {
                    // Two tokens of one text over one span are one step.
                    if !found.steps[from..].contains(&(terminal, to)) {
                        found.steps.push((terminal, to));
                    }
                }
            }
        }
        // The end of the input is a terminal that no slot has before it.
        let end = found.from.len();
        found.from.push(found.steps.len());
        found.steps.push((g.end, end));
        found.from.push(found.steps.len());
        found
    }

    /// The position at the end of the input.
    pub(super) fn end(&self) -> usize {
        self.from.len() - 2
    }

    /// The steps that leave the position `at`.
    pub(super) fn at(&self, at: usize) -> &[(u32, usize)] {
        &self.steps[self.from[at]..self.from[at + 1]]
    }

    /// Whether a token at `at` matches `terminal`.
    pub(super) fn matches(&self, at: usize, terminal: u32) -> bool {
        self.at(at).iter().any(|&(found, _)| found == terminal)
    }
}

/// A grammar's nonterminals, alternatives and slots, each by its number.
#[derive(Clone, Debug)]
pub(super) struct Compiled {
    /// How each nonterminal matches: the rules first, in the order in which
    /// the grammar declares them.
    pub(super) forms: Vec<Form>,
    /// The first alternative of each nonterminal, and after them the number
    /// of all alternatives.
    first_alt: Vec<u32>,
    /// The nonterminal of each alternative.
    part_of: Vec<u32>,
    /// The weight of each alternative of the rules. The alternatives of
    /// groups and repetitions come after those of the rules and have none.
    pub(super) weights: Vec<f64>,
    /// The first slot of each alternative.
    first_slot: Vec<u32>,
    pub(super) slots: Vec<Slot>,
    /// The terminal of each literal text.
    texts: HashMap<Box<[u8]>, u32, FxFinalBuild>,
    /// The terminal of each kind of token.
    kinds: Vec<(TokenKind, u32)>,
    /// The terminal at the end of the input, the last one.
    end: u32,
    /// Whether each nonterminal can take no token.
    pub(super) empty: Vec<bool>,
    /// The components of the left-corner relation, which leads from a
    /// nonterminal to each one that can take its first token.
    pub(super) corners: Components,
    /// The terminals with which each component of `corners` can begin.
    first: Sets,
    /// The components of the relation that leads from a nonterminal to each
    /// one that can take all of its tokens.
    pub(super) same: Components,
    /// The steps inside the cycles of `same`: the component, the nonterminal,
    /// and the slot before the one that takes all of its tokens.
    cycles: Vec<(u32, u32, u32)>,
    /// The slots at which each nonterminal can take its first token: the
    /// nonterminal, the terminal and the slot.
    token_starts: Vec<(u32, u32, u32)>,
    /// The slots at which another nonterminal can take the first token of
    /// each: the nonterminal and the slot.
    part_starts: Vec<(u32, u32)>,
    /// The rule a parse starts from; `None` for a name that is no rule.
    start: Option<u32>,
    /// The components of the relation that leads from a nonterminal to each
    /// one that can end where it ends.
    ends: Components,
    /// The terminals that can come after each component of `ends`.
    follow: Sets,
}

/// The nonterminals and terminals of a grammar while its rules are read.
struct Numbers<'r> {
    names: HashMap<&'r str, u32>,
    forms: Vec<Form>,
    alts: Vec<Vec<Vec<Symbol>>>,
    texts: HashMap<Box<[u8]>, u32, FxFinalBuild>,
    kinds: Vec<(TokenKind, u32)>,
    terminals: u32,
}

impl Numbers<'_> {
    /// The number of `sym`, with a new nonterminal for a group or a
    /// repetition. The error is a name that no rule has.
    fn symbol(&mut self, sym: &Sym) -> Result<Symbol, String> {
        Ok(match sym {
            Sym::Ref(name) => match self.names.get(name.as_str()) {
                Some(&rule) => Symbol::Part(rule),
                None => return Err(name.clone()),
            },
            Sym::Lit(text) => {
                let terminals = &mut self.terminals;
                Symbol::Token(*self.texts.entry(text.as_bytes().into()).or_insert_with(|| {
                    *terminals += 1;
                    *terminals - 1
                }))
            }
            Sym::Kind(kind) => match self.kinds.iter().find(|(known, _)| known == kind) {
                Some(&(_, terminal)) => Symbol::Token(terminal),
                None => {
                    self.kinds.push((*kind, self.terminals));
                    self.terminals += 1;
                    Symbol::Token(self.terminals - 1)
                }
            },
            Sym::Repeat(inner, quant) => {
                let round = self.symbol(inner)?;
                self.part(Form::Repeat(*quant), vec![vec![round]])
            }
            Sym::Group(alts) => {
                let alts = alts.iter().map(|alt| self.sequence(alt)).collect::<Result<_, _>>()?;
                self.part(Form::Group, alts)
            }
        })
    }

    fn sequence(&mut self, alt: &[Sym]) -> Result<Vec<Symbol>, String> {
        alt.iter().map(|sym| self.symbol(sym)).collect()
    }

    fn part(&mut self, form: Form, alts: Vec<Vec<Symbol>>) -> Symbol {
        self.forms.push(form);
        self.alts.push(alts);
        Symbol::Part(self.forms.len() as u32 - 1)
    }

    /// Whether each nonterminal can take no token.
    fn empty(&self) -> Vec<bool> {
        let mut empty: Vec<bool> =
            self.forms.iter().map(|form| matches!(form, Form::Repeat(Quant::Star | Quant::Opt))).collect();
        loop {
            let mut grew = false;
            for (part, alts) in self.alts.iter().enumerate() {
                let takes_none = |sym: &Symbol| matches!(sym, Symbol::Part(n) if empty[*n as usize]);
                if !empty[part] && alts.iter().any(|alt| alt.iter().all(takes_none)) {
                    empty[part] = true;
                    grew = true;
                }
            }
            if !grew {
                return empty;
            }
        }
    }
}

impl Compiled {
    /// The grammar of `rules`, which starts from the first one. No two of them
    /// have the same name.
    ///
    /// # Errors
    ///
    /// The index of a rule and a name in it that no rule has.
    pub(super) fn new(rules: &[Rule]) -> Result<Compiled, (usize, String)> {
        let mut numbers = Numbers {
            names: rules.iter().zip(0..).map(|(rule, number)| (rule.name.as_str(), number)).collect(),
            forms: vec![Form::Rule; rules.len()],
            alts: vec![Vec::new(); rules.len()],
            texts: HashMap::default(),
            kinds: Vec::new(),
            terminals: 0,
        };
        for (i, rule) in rules.iter().enumerate() {
            for alt in &rule.alts {
                let alt = numbers.sequence(alt).map_err(|name| (i, name))?;
                numbers.alts[i].push(alt);
            }
        }
        let empty = numbers.empty();
        let mut g = Compiled {
            forms: numbers.forms,
            first_alt: Vec::new(),
            part_of: Vec::new(),
            weights: rules.iter().flat_map(|rule| rule.weights.iter().copied()).collect(),
            first_slot: Vec::new(),
            slots: Vec::new(),
            texts: numbers.texts,
            kinds: numbers.kinds,
            end: numbers.terminals,
            empty,
            corners: Components::default(),
            first: Sets::default(),
            same: Components::default(),
            cycles: Vec::new(),
            token_starts: Vec::new(),
            part_starts: Vec::new(),
            start: None,
            ends: Components::default(),
            follow: Sets::default(),
        };
        for (part, alts) in (0..).zip(&numbers.alts) {
            g.first_alt.push(g.part_of.len() as u32);
            for alt in alts {
                g.add_alternative(part, alt);
            }
        }
        g.first_alt.push(g.part_of.len() as u32);
        g.find_starts();
        g.start_from(Some(0));
        Ok(g)
    }

    /// Adds the slots of `alt`, an alternative of `part`.
    fn add_alternative(&mut self, part: u32, alt: &[Symbol]) {
        let number = self.part_of.len() as u32;
        let from = self.slots.len() as u32;
        self.part_of.push(part);
        self.first_slot.push(from);
        match (self.forms[part as usize], alt) {
            (Form::Repeat(quant), &[round]) => {
                let next = Some(round);
                self.slots.push(Slot { alt: number, next, then: from + 1, skip: None });
                if quant != Quant::Opt {
                    self.slots.push(Slot { alt: number, next, then: from + 1, skip: Some(from + 2) });
                }
            }
            _ => {
                for (then, &sym) in (from + 1..).zip(alt) {
                    let can_be_empty = matches!(sym, Symbol::Part(n) if self.empty[n as usize]);
                    self.slots.push(Slot { alt: number, next: Some(sym), then, skip: can_be_empty.then_some(then) });
                }
            }
        }
        let end = self.slots.len() as u32;
        self.slots.push(Slot { alt: number, next: None, then: end, skip: None });
    }

    /// Fills in what depends on how the nonterminals begin.
    fn find_starts(&mut self) {
        let parts = self.forms.len();
        let mut corners = vec![Vec::new(); parts];
        let mut same = vec![Vec::new(); parts];
        let mut token_starts = Vec::new();
        let mut part_starts = Vec::new();
        let mut takes_all = Vec::new();
        for part in 0..parts as u32 {
            for alt in self.alts(part) {
                for slot in self.leading(self.first_slot(alt)) {
                    match self.slots[slot as usize].next {
                        Some(Symbol::Token(terminal)) => token_starts.push((part, terminal, slot)),
                        Some(Symbol::Part(inner)) => {
                            part_starts.push((part, slot));
                            corners[part as usize].push(inner);
                            if self.can_end(self.slots[slot as usize].then) {
                                same[part as usize].push(inner);
                                takes_all.push((part, inner, slot));
                            }
                        }
                        None => {}
                    }
                }
            }
        }
        token_starts.sort_unstable();
        self.token_starts = token_starts;
        self.part_starts = part_starts;
        self.corners = Components::new(&corners);
        self.same = Components::new(&same);
        let component = |part: u32| self.same.of[part as usize];
        let mut cycles: Vec<(u32, u32, u32)> = takes_all
            .into_iter()
            .filter(|&(part, inner, _)| component(part) == component(inner))
            .map(|(part, _, slot)| (component(part), part, slot))
            .collect();
        cycles.sort_unstable();
        self.cycles = cycles;

        let mut first = Sets::new(self.corners.cyclic.len(), self.end + 1);
        for part in self.corners.in_order() {
            let set = self.corners.of[part as usize];
            for alt in self.alts(part) {
                for next in self.coming(self.first_slot(alt)) {
                    match next {
                        Some(Symbol::Token(terminal)) => first.insert(set, terminal),
                        Some(Symbol::Part(inner)) => first.join(set, self.corners.of[inner as usize]),
                        None => {}
                    }
                }
            }
        }
        self.first = first;
    }

    /// Makes `start` the rule a parse starts from.
    pub(super) fn start_from(&mut self, start: Option<u32>) {
        self.start = start;
        // For each nonterminal, the ones that can end where it ends.
        let mut around = vec![Vec::new(); self.forms.len()];
        for slot in &self.slots {
            if let Some(Symbol::Part(inner)) = slot.next
                && self.can_end(slot.then)
            {
                around[inner as usize].push(self.part_of(slot.alt));
            }
        }
        let ends = Components::new(&around);
        let mut follow = Sets::new(ends.cyclic.len(), self.end + 1);
        if let Some(start) = start {
            follow.insert(ends.of[start as usize], self.end);
        }
        for slot in &self.slots {
            let Some(Symbol::Part(inner)) = slot.next else { continue };
            let set = ends.of[inner as usize];
            for next in self.coming(slot.then) {
                match next {
                    Some(Symbol::Token(terminal)) => follow.insert(set, terminal),
                    Some(Symbol::Part(n)) => follow.join_other(set, &self.first, self.corners.of[n as usize]),
                    None => {}
                }
            }
        }
        for part in ends.in_order() {
            for &outer in &around[part as usize] {
                follow.join(ends.of[part as usize], ends.of[outer as usize]);
            }
        }
        self.ends = ends;
        self.follow = follow;
    }

    /// The rule a parse starts from.
    pub(super) fn start(&self) -> Option<u32> {
        self.start
    }

    /// The numbers of a nonterminal's alternatives.
    pub(super) fn alts(&self, part: u32) -> Range<u32> {
        self.first_alt[part as usize]..self.first_alt[part as usize + 1]
    }

    /// The first slot of an alternative.
    pub(super) fn first_slot(&self, alt: u32) -> u32 {
        self.first_slot[alt as usize]
    }

    /// The nonterminal of an alternative.
    pub(super) fn part_of(&self, alt: u32) -> u32 {
        self.part_of[alt as usize]
    }

    /// `slot`, and after it the slots behind symbols that can be left out.
    pub(super) fn leading(&self, slot: u32) -> impl Iterator<Item = u32> {
        std::iter::successors(Some(slot), move |&slot| self.slots[slot as usize].skip)
    }

    /// The symbols that can come at `slot`; `None` where the alternative can
    /// end there.
    fn coming(&self, slot: u32) -> impl Iterator<Item = Option<Symbol>> {
        self.leading(slot).map(move |slot| self.slots[slot as usize].next)
    }

    /// Whether the alternative can end at `slot`.
    fn can_end(&self, slot: u32) -> bool {
        self.coming(slot).any(|next| next.is_none())
    }

    /// The slots at which `part` takes `terminal` as its first token.
    pub(super) fn starting_with(&self, part: u32, terminal: u32) -> &[(u32, u32, u32)] {
        let from = self.token_starts.partition_point(|&(p, t, _)| (p, t) < (part, terminal));
        let found = self.token_starts[from..].partition_point(|&(p, t, _)| (p, t) == (part, terminal));
        &self.token_starts[from..from + found]
    }

    /// The slots at which another nonterminal takes the first token of `part`.
    pub(super) fn starting_inside(&self, part: u32) -> &[(u32, u32)] {
        let from = self.part_starts.partition_point(|&(p, _)| p < part);
        let found = self.part_starts[from..].partition_point(|&(p, _)| p == part);
        &self.part_starts[from..from + found]
    }

    /// The steps inside the cycle that is the component `component` of
    /// `same`.
    pub(super) fn cycle(&self, component: u32) -> &[(u32, u32, u32)] {
        let from = self.cycles.partition_point(|&(c, _, _)| c < component);
        let found = self.cycles[from..].partition_point(|&(c, _, _)| c == component);
        &self.cycles[from..from + found]
    }

    /// The terminals that a token of the kind `kind` with the text `text`
    /// matches.
    fn terminals_of(&self, kind: TokenKind, text: &[u8]) -> impl Iterator<Item = u32> {
        let of_kind = self.kinds.iter().find(|&&(known, _)| known == kind).map(|&(_, terminal)| terminal);
        self.texts.get(text).copied().into_iter().chain(of_kind)
    }

    /// Whether `part` can begin with a token at `at`.
    pub(super) fn can_begin(&self, part: u32, steps: &Steps, at: usize) -> bool {
        let set = self.corners.of[part as usize];
        steps.at(at).iter().any(|&(terminal, _)| self.first.has(set, terminal))
    }

    /// Whether a token at `at`, or the end of the input there, can come after
    /// `part`.
    pub(super) fn can_follow(&self, part: u32, steps: &Steps, at: usize) -> bool {
        let set = self.ends.of[part as usize];
        steps.at(at).iter().any(|&(terminal, _)| self.follow.has(set, terminal))
    }

    /// Whether a token at `at`, or the end of the input there, can come next
    /// at `slot`.
    pub(super) fn fits(&self, slot: u32, steps: &Steps, at: usize) -> bool {
        self.coming(slot).any(|next| match next {
            Some(Symbol::Token(terminal)) => steps.matches(at, terminal),
            Some(Symbol::Part(part)) => self.can_begin(part, steps, at),
            None => self.can_follow(self.part_of(self.slots[slot as usize].alt), steps, at),
        })
    }
}
