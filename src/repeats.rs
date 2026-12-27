//! A reading's records held as a grammar of what repeats, the straight-line
//! kind a decoder's own parse gives, not the parser of [`crate::grammar`].
//! Each part a decoder declares repeated, an entity's replacement, an LZ
//! back-reference's copy, a run, is one rule its uses refer to, so the
//! records it expands to are held once however often it is used. A flat
//! reading is one rule whose body is its records, and [`Grammar::as_flat`]
//! hands them out as a slice.
//!
//! A rule's body is runs of terminal records and uses of earlier rules. A use
//! carries a shift, added to every position inside the rule where it is
//! used: a record keeps its positions as offsets within its rule, and the
//! walk gives each record the base its uses add up to. A use names only a
//! rule built before it, so the rules are acyclic and in an order a fold
//! takes once a rule, bottom up.
//!
//! The records are a [`Store`]: in memory, or spilled to a mapped file past
//! the memory available, a slice either way.

use crate::spill::Store;

/// A rule of a grammar, by the order it was built in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RuleId(usize);

/// One part of a rule's body as it is built: records of its own, or a use of
/// an earlier rule with the shift its positions take there.
#[derive(Clone, Debug)]
pub enum Piece<T> {
    Run(Vec<T>),
    Use(RuleId, u64),
}

/// One part of a rule's body as it is held: a run of the terminals, or a use.
#[derive(Clone, Copy, Debug)]
enum Symbol {
    /// The terminals `start..end`.
    Run { start: usize, end: usize },
    /// A use of the rule at `rule`, its positions shifted by `shift`.
    Use { rule: usize, shift: u64 },
}

/// A rule: its body, how many records it expands to, and where each symbol's
/// records start among them.
#[derive(Clone, Debug)]
struct Rule {
    body: Vec<Symbol>,
    len: u64,
    /// The record each symbol's expansion starts at, within the rule.
    starts: Vec<u64>,
}

/// A grammar whose expansion is too large to count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overflow;

impl std::fmt::Display for Overflow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the grammar expands to more than 2^64 records, or shifts a position past 2^64")
    }
}

impl std::error::Error for Overflow {}

/// Records held as rules, one of them the start, which the grammar expands
/// to.
#[derive(Clone, Debug)]
pub struct Grammar<T> {
    terminals: Store<T>,
    rules: Vec<Rule>,
    start: usize,
}

/// A record as the grammar places it: the record, its index in the
/// expansion, and the base its uses' shifts add up to, which its own
/// positions are offsets from.
#[derive(Debug)]
pub struct Placed<'a, T> {
    pub record: &'a T,
    pub index: u64,
    pub base: u64,
}

impl<T> Clone for Placed<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Placed<'_, T> {}

/// A run of terminal records as the grammar places it: the records, the
/// index of the first in the expansion, and the base every one of them takes.
#[derive(Debug)]
pub struct PlacedRun<'a, T> {
    pub records: &'a [T],
    pub index: u64,
    pub base: u64,
}

impl<T> Grammar<T> {
    /// The grammar of one rule whose body is `records`, a `Vec` or a
    /// [`Store`].
    #[must_use]
    pub fn flat(records: impl Into<Store<T>>) -> Grammar<T> {
        let records = records.into();
        let len = records.len();
        let body = if len == 0 { Vec::new() } else { vec![Symbol::Run { start: 0, end: len }] };
        let starts = if len == 0 { Vec::new() } else { vec![0] };
        Grammar { terminals: records, rules: vec![Rule { body, len: len as u64, starts }], start: 0 }
    }

    /// Whether the records are spilled to a mapped file.
    #[must_use]
    pub fn is_spilled(&self) -> bool {
        self.terminals.is_spilled()
    }

    /// The records, where the grammar is one rule of records alone.
    #[must_use]
    pub fn as_flat(&self) -> Option<&[T]> {
        let rule = &self.rules[self.start];
        match rule.body.as_slice() {
            [] => Some(&[]),
            [Symbol::Run { start, end }] => Some(&self.terminals[*start..*end]),
            _ => None,
        }
    }

    /// How many records the grammar expands to.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.rules[self.start].len
    }

    /// Whether the grammar expands to no record.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many rules the grammar holds.
    #[must_use]
    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    /// How many records the grammar holds, its terminals.
    #[must_use]
    pub fn terminal_count(&self) -> usize {
        self.terminals.len()
    }

    /// Every record of the expansion in order, each placed.
    #[must_use]
    pub fn walk(&self) -> Walk<'_, T> {
        let mut walk = Walk { grammar: self, stack: Vec::new(), run: None, index: 0 };
        walk.enter(self.start, 0);
        walk
    }

    /// Every run of terminal records of the expansion in order, each placed
    /// as a whole: the walk a run at a time, so a reader goes through each
    /// run as a slice.
    #[must_use]
    pub fn walk_runs(&self) -> Runs<'_, T> {
        let mut runs = Runs { grammar: self, stack: Vec::new(), index: 0 };
        runs.enter(self.start, 0);
        runs
    }

    /// The record at `index` of the expansion, placed; `None` past its end.
    /// It descends one rule a step, finding the symbol by the rule's starts.
    #[must_use]
    pub fn get(&self, index: u64) -> Option<Placed<'_, T>> {
        if index >= self.len() {
            return None;
        }
        let (mut rule, mut within, mut base) = (self.start, index, 0u64);
        loop {
            let r = &self.rules[rule];
            let k = r.starts.partition_point(|&s| s <= within) - 1;
            within -= r.starts[k];
            match r.body[k] {
                Symbol::Run { start, .. } => {
                    let offset = usize::try_from(within).expect("a run's records fit in memory, so their count fits a usize");
                    return Some(Placed { record: &self.terminals[start + offset], index, base });
                }
                Symbol::Use { rule: used, shift } => {
                    rule = used;
                    base += shift;
                }
            }
        }
    }

    /// The fold of the expansion, computed once a rule: `run` folds a run of
    /// records, `shift` moves a rule's fold to where a use places it, and
    /// `combine` joins two folds in order, `empty` being its identity.
    pub fn fold_rules<M: Clone>(&self, run: impl Fn(&[T]) -> M, shift: impl Fn(&M, u64) -> M, combine: impl Fn(M, M) -> M, empty: M) -> M {
        let mut folded: Vec<M> = Vec::with_capacity(self.rules.len());
        for rule in &self.rules {
            let mut acc = empty.clone();
            for symbol in &rule.body {
                let part = match *symbol {
                    Symbol::Run { start, end } => run(&self.terminals[start..end]),
                    Symbol::Use { rule: used, shift: by } => shift(&folded[used], by),
                };
                acc = combine(acc, part);
            }
            folded.push(acc);
        }
        folded.swap_remove(self.start)
    }
}

/// Builds a grammar rule by rule, each use naming a rule already built.
#[derive(Debug)]
pub struct Builder<T> {
    terminals: Vec<T>,
    rules: Vec<Rule>,
}

impl<T> Default for Builder<T> {
    fn default() -> Self {
        Builder { terminals: Vec::new(), rules: Vec::new() }
    }
}

impl<T> Builder<T> {
    #[must_use]
    pub fn new() -> Builder<T> {
        Builder::default()
    }

    /// Builds a rule of `pieces`, in order; its id. An empty run, and a use
    /// of a rule that expands to nothing, are left out.
    ///
    /// # Errors
    ///
    /// The rule expands to more than 2^64 records.
    ///
    /// # Panics
    ///
    /// A use of a rule this builder has not built.
    pub fn rule(&mut self, pieces: Vec<Piece<T>>) -> Result<RuleId, Overflow> {
        let mut body = Vec::with_capacity(pieces.len());
        let mut starts = Vec::with_capacity(pieces.len());
        let mut len: u64 = 0;
        for piece in pieces {
            let (symbol, count) = match piece {
                Piece::Run(records) => {
                    if records.is_empty() {
                        continue;
                    }
                    let start = self.terminals.len();
                    self.terminals.extend(records);
                    (Symbol::Run { start, end: self.terminals.len() }, (self.terminals.len() - start) as u64)
                }
                Piece::Use(RuleId(rule), shift) => {
                    let used = self.rules.get(rule).expect("a use names a rule the builder has built");
                    if used.len == 0 {
                        continue;
                    }
                    (Symbol::Use { rule, shift }, used.len)
                }
            };
            starts.push(len);
            body.push(symbol);
            len = len.checked_add(count).ok_or(Overflow)?;
        }
        self.rules.push(Rule { body, len, starts });
        Ok(RuleId(self.rules.len() - 1))
    }

    /// The grammar that expands to `start`.
    ///
    /// # Errors
    ///
    /// Some path of uses down from a rule shifts positions past 2^64.
    ///
    /// # Panics
    ///
    /// A start this builder has not built.
    pub fn finish(self, start: RuleId) -> Result<Grammar<T>, Overflow> {
        assert!(start.0 < self.rules.len(), "the start names a rule the builder has built");
        // The largest base a record of each rule can take inside it, rules
        // in the order built, so each use's rule is measured before it.
        let mut deepest: Vec<u64> = Vec::with_capacity(self.rules.len());
        for rule in &self.rules {
            let mut most = 0u64;
            for symbol in &rule.body {
                if let Symbol::Use { rule: used, shift } = *symbol {
                    most = most.max(shift.checked_add(deepest[used]).ok_or(Overflow)?);
                }
            }
            deepest.push(most);
        }
        Ok(Grammar { terminals: Store::from(self.terminals), rules: self.rules, start: start.0 })
    }
}

/// The records of a grammar's expansion in order, each placed. Each use it
/// enters leads to at least one record, so a record costs a constant number
/// of steps on average however deep the rules nest.
#[derive(Debug)]
pub struct Walk<'a, T> {
    grammar: &'a Grammar<T>,
    /// The rules entered: each with the symbol to read next and its base.
    stack: Vec<(usize, usize, u64)>,
    /// The run being read: the next terminal, its end, and its base.
    run: Option<(usize, usize, u64)>,
    index: u64,
}

impl<T> Walk<'_, T> {
    fn enter(&mut self, rule: usize, base: u64) {
        if self.grammar.rules[rule].len > 0 {
            self.stack.push((rule, 0, base));
        }
    }
}

impl<'a, T> Iterator for Walk<'a, T> {
    type Item = Placed<'a, T>;

    fn next(&mut self) -> Option<Placed<'a, T>> {
        loop {
            if let Some((at, end, base)) = self.run {
                if at < end {
                    self.run = Some((at + 1, end, base));
                    let placed = Placed { record: &self.grammar.terminals[at], index: self.index, base };
                    self.index += 1;
                    return Some(placed);
                }
                self.run = None;
            }
            let (rule, next, base) = self.stack.last_mut()?;
            let body = &self.grammar.rules[*rule].body;
            if *next == body.len() {
                self.stack.pop();
                continue;
            }
            let symbol = body[*next];
            *next += 1;
            let base = *base;
            match symbol {
                Symbol::Run { start, end } => self.run = Some((start, end, base)),
                Symbol::Use { rule: used, shift } => self.enter(used, base + shift),
            }
        }
    }
}

/// The runs of terminal records of a grammar's expansion in order, each
/// placed as a whole.
#[derive(Debug)]
pub struct Runs<'a, T> {
    grammar: &'a Grammar<T>,
    /// The rules entered: each with the symbol to read next and its base.
    stack: Vec<(usize, usize, u64)>,
    index: u64,
}

impl<T> Runs<'_, T> {
    fn enter(&mut self, rule: usize, base: u64) {
        if self.grammar.rules[rule].len > 0 {
            self.stack.push((rule, 0, base));
        }
    }
}

impl<'a, T> Iterator for Runs<'a, T> {
    type Item = PlacedRun<'a, T>;

    fn next(&mut self) -> Option<PlacedRun<'a, T>> {
        loop {
            let (rule, next, base) = self.stack.last_mut()?;
            let body = &self.grammar.rules[*rule].body;
            if *next == body.len() {
                self.stack.pop();
                continue;
            }
            let symbol = body[*next];
            *next += 1;
            let base = *base;
            match symbol {
                Symbol::Run { start, end } => {
                    let run = PlacedRun { records: &self.grammar.terminals[start..end], index: self.index, base };
                    self.index += (end - start) as u64;
                    return Some(run);
                }
                Symbol::Use { rule: used, shift } => self.enter(used, base + shift),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record with a position of its own, to follow the bases.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct At(u32);

    fn expanded(g: &Grammar<At>) -> Vec<(u64, u64)> {
        g.walk().map(|p| (p.index, p.base + u64::from(p.record.0))).collect()
    }

    #[test]
    fn a_flat_grammar_is_its_records_as_a_slice() {
        let g = Grammar::flat(vec![At(3), At(5), At(9)]);
        assert_eq!((g.as_flat(), g.len(), g.rule_count()), (Some(&[At(3), At(5), At(9)][..]), 3, 1));
        assert_eq!(expanded(&g), [(0, 3), (1, 5), (2, 9)]);
        assert_eq!(g.get(1).map(|p| (p.record.0, p.index, p.base)), Some((5, 1, 0)));
        assert!(g.get(3).is_none());
        let empty: Grammar<At> = Grammar::flat(Vec::new());
        assert!(empty.is_empty() && empty.as_flat() == Some(&[][..]) && empty.walk().next().is_none());
    }

    #[test]
    fn uses_expand_in_order_with_their_shifts_added() {
        let mut b = Builder::new();
        let word = b.rule(vec![Piece::Run(vec![At(0), At(2)])]).expect("fits");
        let pair = b.rule(vec![Piece::Use(word, 10), Piece::Run(vec![At(5)]), Piece::Use(word, 20)]).expect("fits");
        let none = b.rule(Vec::new()).expect("fits");
        let top = b.rule(vec![Piece::Run(vec![At(1)]), Piece::Use(none, 7), Piece::Use(pair, 100), Piece::Run(Vec::new())]).expect("fits");
        let g = b.finish(top).expect("fits");
        assert!(g.as_flat().is_none());
        let walked = expanded(&g);
        assert_eq!(walked, [(0, 1), (1, 110), (2, 112), (3, 105), (4, 120), (5, 122)]);
        assert_eq!(g.len(), 6);
        // The walk a run at a time places the same records at the same
        // indices and positions, a run as a whole.
        let by_runs: Vec<(u64, u64)> = g
            .walk_runs()
            .flat_map(|run| {
                let (index, base) = (run.index, run.base);
                run.records.iter().enumerate().map(move |(k, a)| (index + k as u64, base + u64::from(a.0)))
            })
            .collect();
        assert_eq!(by_runs, walked);
        assert_eq!(g.walk_runs().map(|run| run.records.len()).collect::<Vec<_>>(), [1, 2, 1, 2]);
        // Random access agrees with the walk at every index.
        for &(index, position) in &walked {
            let p = g.get(index).expect("inside the expansion");
            assert_eq!((p.index, p.base + u64::from(p.record.0)), (index, position));
        }
        // A fold once a rule: the sum of the positions, a use shifting its
        // rule's sum by its shift for each record.
        let sum = g.fold_rules(|run| (run.iter().map(|a| u64::from(a.0)).sum::<u64>(), run.len() as u64), |&(s, n), by| (s + by * n, n), |(s1, n1), (s2, n2)| (s1 + s2, n1 + n2), (0, 0));
        assert_eq!(sum, (walked.iter().map(|&(_, p)| p).sum::<u64>(), 6));
    }

    #[test]
    fn a_chain_of_any_depth_walks_and_reads_without_recursion() {
        let mut b = Builder::new();
        let mut rule = b.rule(vec![Piece::Run(vec![At(7)])]).expect("fits");
        for _ in 0..100_000 {
            rule = b.rule(vec![Piece::Use(rule, 1)]).expect("fits");
        }
        let g = b.finish(rule).expect("fits");
        assert_eq!((g.len(), g.rule_count(), g.terminal_count()), (1, 100_001, 1));
        assert_eq!(expanded(&g), [(0, 100_007)]);
        assert_eq!(g.get(0).map(|p| p.base), Some(100_000));
    }

    #[test]
    fn billion_laughs_is_ten_rules_and_reads_without_expanding() {
        // lol0 is one record; each lolN is ten uses of the one before.
        let mut b = Builder::new();
        let mut lol = b.rule(vec![Piece::Run(vec![At(0)])]).expect("fits");
        for _ in 1..10 {
            lol = b.rule((0..10).map(|k| Piece::Use(lol, k)).collect()).expect("fits");
        }
        let g = b.finish(lol).expect("fits");
        assert_eq!((g.len(), g.rule_count(), g.terminal_count()), (1_000_000_000, 10, 1));
        assert_eq!(g.walk().take(3).map(|p| p.index).collect::<Vec<_>>(), [0, 1, 2]);
        let last = g.get(999_999_999).expect("the last record");
        assert_eq!((last.index, last.base), (999_999_999, 81), "nine uses of the ninth copy shift it by 9 each");
        let count = g.fold_rules(|run| run.len() as u64, |&n, _| n, |a, c| a + c, 0);
        assert_eq!(count, 1_000_000_000);
    }

    #[test]
    fn an_expansion_past_two_to_the_sixty_four_is_refused() {
        let mut b = Builder::new();
        let mut rule = b.rule(vec![Piece::Run(vec![At(0), At(0)])]).expect("fits");
        for _ in 0..62 {
            rule = b.rule(vec![Piece::Use(rule, 0), Piece::Use(rule, 0)]).expect("fits");
        }
        assert_eq!(b.rule(vec![Piece::Use(rule, 0), Piece::Use(rule, 0)]).map(|_| ()), Err(Overflow));
        let mut b = Builder::new();
        let low = b.rule(vec![Piece::Run(vec![At(0)])]).expect("fits");
        let high = b.rule(vec![Piece::Use(low, u64::MAX)]).expect("fits");
        let top = b.rule(vec![Piece::Use(high, 1)]).expect("fits");
        assert_eq!(b.finish(top).map(|g| g.len()), Err(Overflow));
    }
}
