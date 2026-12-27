//! Every derivation of a short text, found by trying every split, and the
//! parsers checked against them on drawn grammars.

use super::{Grammar, Lattice, Node, Quant, Rule, Sym, rules_of};
use crate::token::TokenKind;

/// One derivation of some tokens.
#[derive(Clone)]
struct Derivation {
    /// The choices from left to right: a rule and a group choose the number of
    /// an alternative, and a repetition chooses 0 for one more round and 1 for
    /// its end.
    choices: Vec<usize>,
    nodes: Vec<Node>,
    weight: f64,
}

impl Derivation {
    /// The derivation of no tokens by the choices `choices`.
    fn of(choices: &[usize]) -> Derivation {
        Derivation { choices: choices.to_vec(), nodes: Vec::new(), weight: 1.0 }
    }

    fn then(&self, next: &Derivation) -> Derivation {
        Derivation {
            choices: [&self.choices[..], &next.choices].concat(),
            nodes: [&self.nodes[..], &next.nodes].concat(),
            weight: self.weight * next.weight,
        }
    }
}

/// The derivations of a text by the rules of a grammar.
struct Reference<'a> {
    rules: &'a [Rule],
    toks: &'a [&'a str],
    /// The rules around the present symbol, each with the tokens it has.
    around: Vec<(usize, usize, usize)>,
    /// How many more steps the search has; at 0 its result is not complete.
    left: usize,
}

impl<'a> Reference<'a> {
    /// Every derivation of `toks` by the first of `rules`, or `None` where the
    /// search has more steps than a test waits for.
    fn all(rules: &'a [Rule], toks: &'a [&'a str]) -> Option<Vec<Derivation>> {
        let mut reference = Reference { rules, toks, around: Vec::new(), left: 4_000 };
        let found = reference.rule(0, 0, toks.len());
        (reference.left > 0).then_some(found)
    }

    fn symbol(&mut self, sym: &Sym, from: usize, to: usize) -> Vec<Derivation> {
        if self.left == 0 {
            return Vec::new();
        }
        self.left -= 1;
        match sym {
            Sym::Lit(text) => self.token(from, to, |tok| tok == text),
            Sym::Kind(TokenKind::Word) => self.token(from, to, |_| true),
            Sym::Kind(_) => Vec::new(),
            Sym::Ref(name) => match self.rules.iter().position(|rule| rule.name == *name) {
                Some(rule) => self.rule(rule, from, to),
                None => Vec::new(),
            },
            Sym::Group(alts) => self.alternatives(alts, from, to),
            Sym::Repeat(inner, quant) => self.repeat(inner, *quant, from, to),
        }
    }

    fn token(&self, from: usize, to: usize, matches: impl Fn(&str) -> bool) -> Vec<Derivation> {
        if to != from + 1 || !matches(self.toks[from]) {
            return Vec::new();
        }
        vec![Derivation { nodes: vec![Node::Terminal(self.toks[from].to_string())], ..Derivation::of(&[]) }]
    }

    fn rule(&mut self, rule: usize, from: usize, to: usize) -> Vec<Derivation> {
        if self.around.contains(&(rule, from, to)) {
            return Vec::new();
        }
        self.around.push((rule, from, to));
        let Rule { name, alts, weights } = &self.rules[rule];
        let found = self.alternatives(alts, from, to);
        self.around.pop();
        found
            .into_iter()
            .map(|one| Derivation {
                weight: one.weight * weights[one.choices[0]],
                nodes: vec![Node::Branch(name.clone(), one.nodes)],
                choices: one.choices,
            })
            .collect()
    }

    fn alternatives(&mut self, alts: &[Vec<Sym>], from: usize, to: usize) -> Vec<Derivation> {
        let mut found = Vec::new();
        for (number, alt) in alts.iter().enumerate() {
            let symbols = self.sequence(alt, from, to);
            self.join(&[Derivation::of(&[number])], &symbols, &mut found);
        }
        found
    }

    fn sequence(&mut self, syms: &[Sym], from: usize, to: usize) -> Vec<Derivation> {
        let Some((first, rest)) = syms.split_first() else {
            return if from == to { vec![Derivation::of(&[])] } else { Vec::new() };
        };
        let mut found = Vec::new();
        for split in from..=to {
            let heads = self.symbol(first, from, split);
            if !heads.is_empty() {
                let tails = self.sequence(rest, split, to);
                self.join(&heads, &tails, &mut found);
            }
        }
        found
    }

    /// A repetition of `inner`: `X+` is one round and then the rounds of `X*`.
    fn repeat(&mut self, inner: &Sym, quant: Quant, from: usize, to: usize) -> Vec<Derivation> {
        let mut found = Vec::new();
        match quant {
            Quant::Star | Quant::Opt if from == to => found.push(Derivation::of(&[1])),
            Quant::Star => {
                let more = [Derivation::of(&[0])];
                let rounds = self.repeat(inner, Quant::Plus, from, to);
                self.join(&more, &rounds, &mut found);
            }
            Quant::Opt => {
                let present = [Derivation::of(&[0])];
                let round = self.symbol(inner, from, to);
                self.join(&present, &round, &mut found);
            }
            Quant::Plus => {
                // Only a repetition over no tokens has a round over none.
                let first = if from == to { from } else { from + 1 };
                for split in first..=to {
                    let rounds = self.symbol(inner, from, split);
                    if !rounds.is_empty() {
                        let rest = self.repeat(inner, Quant::Star, split, to);
                        self.join(&rounds, &rest, &mut found);
                    }
                }
            }
        }
        found
    }

    /// Adds each of `heads` followed by each of `tails` to `found`.
    fn join(&mut self, heads: &[Derivation], tails: &[Derivation], found: &mut Vec<Derivation>) {
        for head in heads {
            for tail in tails {
                if self.left == 0 {
                    return;
                }
                self.left -= 1;
                found.push(head.then(tail));
            }
        }
    }
}

/// A generator of numbers that look random.
struct Draws(u64);

impl Draws {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }

    fn one_of<'t>(&mut self, all: &[&'t str]) -> &'t str {
        all[self.below(all.len())]
    }

    fn symbol(&mut self, in_group: bool) -> String {
        match self.below(if in_group { 8 } else { 12 }) {
            0..=3 => self.one_of(&["\"x\"", "\"x\"", "\"y\"", "\"y\"", "\"xy\"", "ident"]).to_string(),
            4..=7 => self.one_of(&["<a>", "<b>", "<c>"]).to_string(),
            8 => format!("( {} )", self.alternatives(true)),
            9 => format!("( {} ){}", self.alternatives(true), self.one_of(&["*", "+", "?"])),
            _ => format!("{}{}", self.symbol(true), self.one_of(&["*", "+", "?"])),
        }
    }

    fn alternatives(&mut self, in_group: bool) -> String {
        let alts: Vec<String> = (0..1 + self.below(3))
            .map(|_| {
                let mut symbols: Vec<String> = (0..self.below(4)).map(|_| self.symbol(in_group)).collect();
                if !in_group {
                    symbols.push(self.one_of(&["", "@0.5", "@0.25", "@0.75"]).to_string());
                }
                symbols.join(" ")
            })
            .collect();
        alts.join(" | ")
    }

    fn grammar(&mut self) -> String {
        ["a", "b", "c"].map(|name| format!("{name} := {}\n", self.alternatives(false))).concat()
    }
}

/// Every text of at most `most` words `x` and `y`.
fn texts(most: usize) -> Vec<Vec<&'static str>> {
    let mut all = vec![Vec::new()];
    let mut from = 0;
    for _ in 0..most {
        let end = all.len();
        for i in from..end {
            for word in ["x", "y"] {
                let mut longer = all[i].clone();
                longer.push(word);
                all.push(longer);
            }
        }
        from = end;
    }
    all
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * a.abs().max(b.abs())
}

/// The number of the derivations, the greatest of their weights, and the sum
/// of these.
fn summed(all: &[Derivation]) -> (u64, f64, f64) {
    let weights = all.iter().map(|one| one.weight);
    (all.len() as u64, weights.clone().fold(0.0, f64::max), weights.sum())
}

#[test]
fn drawn_grammars_have_the_derivations_that_the_definition_gives() {
    let mut draws = Draws(1);
    let texts = texts(4);
    let (mut compared, mut ambiguous, mut only_the_chart) = (0, 0, 0);
    for _ in 0..1500 {
        let src = draws.grammar();
        let g = Grammar::parse(&src).expect(&src);
        let (rules, _) = rules_of(&src).expect(&src);
        for toks in &texts {
            let Some(all) = Reference::all(&rules, toks) else { continue };
            let input = toks.join(" ");
            let case = format!("{src}over {input:?}");
            let (count, best, total) = summed(&all);
            assert_eq!(g.count_parses(input.as_bytes()), count, "{case}");
            assert_eq!(g.recognizes(input.as_bytes()), count > 0, "{case}");
            assert!(close(g.best_parse_prob(input.as_bytes()), best), "{case}");
            assert!(close(g.total_prob(input.as_bytes()), total), "{case}");

            let first = all.iter().min_by(|a, b| a.choices.cmp(&b.choices)).map(|one| &one.nodes[0]);
            let read = g.read(input.as_bytes());
            assert_eq!(g.first_tree(&read).as_ref(), first, "{case}");
            let tree = g.parse_input(input.as_bytes());
            assert_eq!(tree.is_some(), count > 0, "{case}");
            if let Some(tree) = tree {
                assert!(all.iter().any(|one| one.nodes[0] == tree), "{case} has the tree {tree:?}");
            }
            compared += 1;
            ambiguous += usize::from(count > 1);
            only_the_chart += usize::from(count > 0 && g.ordered_tree(&read).is_none());
        }
    }
    assert!(
        compared > 30_000 && ambiguous > 3000 && only_the_chart > 3000,
        "{compared} texts are compared, {ambiguous} have several derivations, {only_the_chart} have a tree from the chart alone"
    );
}

#[test]
fn drawn_grammars_accept_the_tilings_that_the_definition_gives() {
    let dict: Vec<String> = ["x", "y", "xy", "yx", "xx"].map(String::from).to_vec();
    let mut draws = Draws(2);
    let texts = texts(4);
    let (mut compared, mut accepted) = (0, 0);
    for _ in 0..500 {
        let src = draws.grammar();
        let g = Grammar::parse(&src).expect(&src);
        let (rules, _) = rules_of(&src).expect(&src);
        for letters in &texts {
            let input = letters.concat();
            // Each way to cut the text into words, from its cuts.
            let cuts = letters.len().saturating_sub(1);
            let mut expected: Vec<(String, u64, f64)> = Vec::new();
            let mut complete = true;
            for cut in 0..1usize << cuts {
                let mut words = vec![String::new()];
                for (at, letter) in letters.iter().enumerate() {
                    if at > 0 && cut >> (at - 1) & 1 == 1 {
                        words.push(String::new());
                    }
                    if let Some(word) = words.last_mut() {
                        word.push_str(letter);
                    }
                }
                words.retain(|word| !word.is_empty());
                if !words.iter().all(|word| dict.contains(word)) {
                    continue;
                }
                let toks: Vec<&str> = words.iter().map(String::as_str).collect();
                match Reference::all(&rules, &toks) {
                    Some(all) if all.is_empty() => {}
                    Some(all) => {
                        let (count, best, _) = summed(&all);
                        expected.push((words.join("-"), count, best));
                    }
                    None => complete = false,
                }
            }
            if !complete {
                continue;
            }
            let case = format!("{src}over {input:?}");
            let mut found: Vec<(String, u64, f64)> =
                g.segment(&input, &dict).into_iter().map(|t| (t.words.join("-"), t.parses, t.probability)).collect();
            assert!(found.is_sorted_by(|a, b| a.2 >= b.2), "{case}");
            found.sort_by(|a, b| a.0.cmp(&b.0));
            expected.sort_by(|a, b| a.0.cmp(&b.0));
            assert_eq!(found.len(), expected.len(), "{case}");
            for (found, expected) in found.iter().zip(&expected) {
                assert_eq!((&found.0, found.1), (&expected.0, expected.1), "{case}");
                assert!(close(found.2, expected.2), "{case}");
            }
            assert_eq!(g.count_segmentations(&input, &dict), expected.iter().map(|one| one.1).sum::<u64>(), "{case}");
            assert!(close(g.best_segmentation_prob(&input, &dict), expected.iter().map(|one| one.2).fold(0.0, f64::max)), "{case}");
            let lattice = Lattice::segment(&input, &dict);
            assert_eq!(g.value_over_lattice(&lattice, |_| super::Recognize(true)), Some(super::Recognize(!expected.is_empty())), "{case}");
            compared += 1;
            accepted += expected.len();
        }
    }
    assert!(compared > 10_000 && accepted > 2000, "{compared} texts are compared, with {accepted} tilings");
}
