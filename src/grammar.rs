//! A universal grammar engine: a parser generator over the typed-token
//! alphabet.
//!
//! TREX patterns are already grammar productions over tokens. This
//! module makes that explicit: a grammar is a set of named rules over
//! the universal token stream, and the engine parses any text against it
//! with no per-language parser. Because the token alphabet is universal,
//! one grammar reads the same construct across languages.
//!
//! ## Grammar syntax
//!
//! One rule per line, `name := alt | alt | ...`. A `#` outside a literal
//! starts a comment. Within an alternative, whitespace separates symbols:
//!
//! - `<name>` references another rule.
//! - `"lit"` is a literal token matched by its text (`"+"`, `"("`).
//! - a terminal keyword is a token kind: `number`, `ident`, `string`,
//!   `ip`, `url`, `email`, `time`, `punct`.
//! - any symbol takes an EBNF quantifier suffix: `<x>*` (zero or more),
//!   `<x>+` (one or more), `<x>?` (optional), so
//!   `call := ident "(" number* ")"` reads a call with a run of arguments
//!   without a recursive list rule.
//! - `( a b | c )` is a group: its own alternatives, with no rule name. A
//!   group composes with a quantifier to repeat a sequence or a choice, so
//!   `( ident number )+` and `( number | ident )*` both parse, and an
//!   internal `|` is local to the group rather than splitting the rule.
//! - an alternative with no symbols matches no tokens, as the second one of
//!   `sign := "-" |` does.
//! - `@p` after a top-level alternative weights it (default 1.0), making
//!   the grammar a PCFG the probability semirings score (see below).
//!
//! The first rule is the start symbol unless one is named explicitly.
//!
//! ## The tree of a text
//!
//! [`Grammar::parse_input`] gives one tree. Each rule takes the first of its
//! alternatives that matches, in the order they are written, and each
//! repetition takes as many rounds as it can. This ordered parse never goes
//! back to a choice, so it can end before a text that the grammar accepts
//! does: `pair := number | number "," number` reads only the `1` of `1 , 2`.
//! The tree is then the first one, in the order of the alternatives, that has
//! the whole text. So a text has a tree wherever [`Grammar::recognizes`]
//! accepts it.
//!
//! ## Left recursion and precedence
//!
//! A rule whose alternative begins with itself is left-recursive, the
//! form an operator grammar uses to encode precedence and
//! associativity:
//!
//! ```text
//! expr := <expr> "+" <term> | <expr> "-" <term> | <term>
//! term := <term> "*" <factor> | <term> "/" <factor> | <factor>
//! factor := number | ident | "(" <expr> ")"
//! ```
//!
//! The ordered parse grows each left-recursive rule from a seed: it parses
//! the non-recursive base, then re-parses the rule with the recursive
//! references at that position returning the current result, growing it
//! left-associatively until it stops consuming tokens. The precedence falls
//! out of the rule layering (`expr` defers to `term` defers to `factor`),
//! so `2 + 3 * 4` parses as `2 + (3 * 4)` with no precedence annotations.
//!
//! Left recursion is detected through the full left-corner relation, so it
//! is handled the same whether a rule begins with itself (`<expr> "+" ...`)
//! or returns to itself through other rules (`expr := <sum>`, `sum :=
//! <expr> "+" ...`). Both build the left-associative tree.
//!
//! ## Semiring parsing
//!
//! The same grammar also has a value over *every* derivation of a text,
//! computed by one chart parameterized by a [`Semiring`] (Goodman 1999): swap
//! the semiring to swap the answer. [`Grammar::recognizes`] asks whether there
//! is a derivation, [`Grammar::count_parses`] how many there are, which
//! quantifies ambiguity, and [`Grammar::value`] is the general entry for any
//! semiring.
//!
//! A rule alternative may carry a weight (`expr := <a> "+" <b> @0.7 | ...`,
//! default 1.0), making the grammar a PCFG. [`Grammar::best_parse_prob`] is
//! the Viterbi instance (the most probable derivation's probability, which
//! *resolves* ambiguity) and [`Grammar::total_prob`] the inside instance
//! (the summed probability). Groups and repetitions have no weight.
//!
//! A derivation in which a rule has itself inside over the same tokens is not
//! counted, since such a grammar has derivations without end: `a := <a> |
//! "x"` has one derivation of `x`. Each round of a repetition takes at least
//! one token.
//!
//! ## Time and memory
//!
//! The ordered parse matches each rule once at each position, and a
//! left-recursive rule once more for each step it grows, so its time grows
//! with the number of tokens. The chart keeps the places in the rules that the
//! tokens so far can have reached. Their number has a limit where one token of
//! lookahead is enough to read the grammar, and the time then grows with the
//! number of tokens too. For a grammar with many derivations of one text it
//! grows with the cube of that number. No part of a parse uses recursion over
//! the text, so the depth of a tree is limited by memory alone.
//!
//! The chart parses over a [`Lattice`] -- a DAG of candidate tokens -- not
//! just a linear token stream, so ambiguous tokenizations stay alive and
//! the grammar disambiguates them. [`Lattice::segment`] builds the lattice
//! of all ways a run-together string tiles into dictionary words,
//! [`Grammar::count_segmentations`] / [`Grammar::best_segmentation_prob`]
//! parse over it, and [`Grammar::segment`] lists each tiling the grammar
//! accepts. The linear token stream is the trivial lattice.

#[cfg(test)]
mod by_definition;
mod chart;
mod compiled;
mod descent;
mod node;
mod trees;

use std::collections::HashMap;

use self::chart::{Accept, Chart, Values};
use self::compiled::{Compiled, Steps};
pub use self::node::Node;
use self::trees::{FirstTree, Trees};
use crate::lexer::text;
use crate::token::{Token, TokenKind};

/// One symbol in an alternative.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Sym {
    /// `<name>`: a reference to another rule.
    Ref(String),
    /// `"lit"`: a literal token matched by its text.
    Lit(String),
    /// A terminal token kind keyword.
    Kind(TokenKind),
    /// A quantified symbol: `<x>*`, `<x>+`, or `<x>?`.
    Repeat(Box<Sym>, Quant),
    /// A parenthesized group `( a b | c )`: its own alternatives. Logical
    /// only -- no input bracket is consumed -- so it groups symbols for a
    /// quantifier or localizes an alternation without naming a rule.
    Group(Vec<Vec<Sym>>),
}

/// An EBNF repetition quantifier on a grammar symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quant {
    /// `*`: zero or more.
    Star,
    /// `+`: one or more.
    Plus,
    /// `?`: zero or one.
    Opt,
}

impl Quant {
    /// The inclusive `(min, max)` repetition count.
    fn bounds(self) -> (usize, usize) {
        match self {
            Quant::Star => (0, usize::MAX),
            Quant::Plus => (1, usize::MAX),
            Quant::Opt => (0, 1),
        }
    }

    /// The surface glyph, for diagnostics.
    fn glyph(self) -> char {
        match self {
            Quant::Star => '*',
            Quant::Plus => '+',
            Quant::Opt => '?',
        }
    }
}

/// A rule: a name, its ordered alternatives, and a weight per alternative
/// (the probability semirings use the weights; default 1.0).
#[derive(Clone, Debug)]
struct Rule {
    name: String,
    alts: Vec<Vec<Sym>>,
    weights: Vec<f64>,
}

/// A parsed grammar.
#[derive(Clone, Debug)]
pub struct Grammar {
    /// The rules' names, in the order the grammar declares them.
    names: Vec<String>,
    start: String,
    compiled: Compiled,
}

/// A grammar parse failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarError {
    /// 1-based line number in the grammar text; 0 for a text with no rules.
    pub line: usize,
    /// Human-readable reason.
    pub msg: String,
}

impl std::fmt::Display for GrammarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.line {
            0 => write!(f, "grammar error: {}", self.msg),
            line => write!(f, "grammar error at line {line}: {}", self.msg),
        }
    }
}

impl std::error::Error for GrammarError {}

/// An input as the parsers read it: its tokens other than whitespace.
struct Text<'i> {
    input: &'i [u8],
    toks: Vec<Token>,
    steps: Steps,
}

impl Text<'_> {
    /// The text of the token at `at`.
    fn token(&self, at: usize) -> String {
        String::from_utf8_lossy(text(self.input, &self.toks[at])).into_owned()
    }
}

impl Grammar {
    /// Parse grammar text into a [`Grammar`].
    ///
    /// # Errors
    ///
    /// Returns a [`GrammarError`] for a malformed rule, an unknown
    /// terminal keyword, a rule declared twice, a reference to a rule that is
    /// not declared, or an empty grammar.
    pub fn parse(src: &str) -> Result<Grammar, GrammarError> {
        let (rules, lines) = rules_of(src)?;
        let compiled = Compiled::new(&rules).map_err(|(rule, name)| {
            let near = rules.iter().map(|rule| &rule.name).find(|known| crate::parser::one_slip(name.as_bytes(), known.as_bytes()));
            let msg = match near {
                Some(near) => format!("<{name}> names no rule; did you mean <{near}>?"),
                None => format!("<{name}> names no rule of this grammar"),
            };
            GrammarError { line: lines[rule], msg }
        })?;
        let names: Vec<String> = rules.into_iter().map(|rule| rule.name).collect();
        Ok(Grammar { start: names[0].clone(), names, compiled })
    }

    /// Set the start rule by name. With a name that is not in
    /// [`Self::rule_names`] the grammar parses no text.
    #[must_use]
    pub fn with_start(mut self, start: &str) -> Self {
        let rule = self.names.iter().position(|name| name == start);
        self.compiled.start_from(rule.map(|rule| rule as u32));
        self.start = start.to_string();
        self
    }

    /// The rule a parse starts from: the first one declared unless
    /// [`Self::with_start`] named another.
    #[must_use]
    pub fn start(&self) -> &str {
        &self.start
    }

    /// Every rule's name, in the order the grammar declares them.
    #[must_use]
    pub fn rule_names(&self) -> Vec<&str> {
        self.names.iter().map(String::as_str).collect()
    }

    fn read<'i>(&self, input: &'i [u8]) -> Text<'i> {
        let mut toks = crate::parallel_lex::lex_parallel(input);
        toks.retain(|t| t.kind != TokenKind::Whitespace);
        let positions = toks.iter().zip(1..).map(|(t, next)| std::iter::once((t.kind, text(input, t), next)));
        let steps = Steps::new(&self.compiled, positions);
        Text { input, toks, steps }
    }

    /// Parse `input` against the grammar's start rule, returning the
    /// parse tree, or `None` when the grammar has no derivation of the
    /// whole input.
    ///
    /// Each rule takes its first alternative that matches. Where the parse
    /// then ends before the input does, the tree is the first one, in the
    /// order of the alternatives, that has the whole input.
    ///
    /// ```
    /// let pair = trex::Grammar::parse("pair := number | number \",\" number").unwrap();
    /// assert_eq!(pair.parse_input(b"1, 2").unwrap().sexpr(), "(pair 1 , 2)");
    /// assert!(pair.parse_input(b"1,").is_none());
    /// ```
    #[must_use]
    pub fn parse_input(&self, input: &[u8]) -> Option<Node> {
        let text = self.read(input);
        self.ordered_tree(&text).or_else(|| self.first_tree(&text))
    }

    /// The tree of the ordered parse, where it takes the whole text.
    fn ordered_tree(&self, text: &Text<'_>) -> Option<Node> {
        let mut trees = Trees::new(&self.compiled);
        let (node, end) = descent::parse(&self.compiled, &text.steps, &mut trees, self.compiled.start()?)?;
        (end == text.steps.end()).then(|| trees.tree(node, &self.names, |at| text.token(at)))
    }

    /// The first tree of the whole text in the order of the alternatives.
    fn first_tree(&self, text: &Text<'_>) -> Option<Node> {
        let mut chart = Chart::new(&self.compiled, FirstTree::new(&self.compiled));
        let node = chart.run(&text.steps)?;
        Some(chart.algebra.trees.tree(node, &self.names, |at| text.token(at)))
    }
}

/// `line` up to its comment, which begins at the first `#` outside a literal.
fn strip_comment(line: &str) -> &str {
    let mut in_literal = false;
    for (at, c) in line.char_indices() {
        match c {
            '"' => in_literal = !in_literal,
            '#' if !in_literal => return &line[..at],
            _ => {}
        }
    }
    line
}

/// The rules of a grammar's text, and the line of each.
fn rules_of(src: &str) -> Result<(Vec<Rule>, Vec<usize>), GrammarError> {
    let mut rules: Vec<Rule> = Vec::new();
    let mut lines: Vec<usize> = Vec::new();
    let mut declared: HashMap<&str, usize> = HashMap::new();
    for (idx, raw) in src.lines().enumerate() {
        let line_no = idx + 1;
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let Some((name, rhs)) = line.split_once(":=") else {
            return Err(GrammarError { line: line_no, msg: "expected `name := ...`".into() });
        };
        let name = name.trim();
        if name.is_empty() {
            return Err(GrammarError { line: line_no, msg: "empty rule name".into() });
        }
        if let Some(first) = declared.insert(name, line_no) {
            let msg = format!("the rule {name} is already declared at line {first}; write all of its alternatives on one line, separated by |");
            return Err(GrammarError { line: line_no, msg });
        }
        let (alts, weights) = parse_rhs(rhs, line_no)?;
        rules.push(Rule { name: name.to_string(), alts, weights });
        lines.push(line_no);
    }
    if rules.is_empty() {
        return Err(GrammarError { line: 0, msg: "grammar has no rules".into() });
    }
    Ok((rules, lines))
}

/// A lexical token of a rule body: the building blocks the recursive
/// descent in [`parse_rhs`] assembles into symbols and alternatives.
#[derive(Clone, Debug, PartialEq)]
enum RhsTok {
    /// `<name>`.
    Ref(String),
    /// `"lit"`.
    Lit(String),
    /// A bare word, resolved to a terminal kind.
    Word(String),
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `|`
    Pipe,
    /// `*` / `+` / `?`
    Quant(Quant),
    /// `@p`: the weight of the alternative just parsed.
    Weight(f64),
}

/// Tokenize a rule body. `<ref>` and `"lit"` are single tokens (their
/// delimiters keep their contents together through whitespace); `(`, `)`,
/// `|`, and the quantifiers are punctuation; everything else is a bare word.
fn tokenize_rhs(rhs: &str, line: usize) -> Result<Vec<RhsTok>, GrammarError> {
    let bytes = rhs.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'<' {
            let start = i + 1;
            let end = rhs[start..]
                .find('>')
                .map(|o| start + o)
                .ok_or_else(|| GrammarError { line, msg: "unterminated `<reference>`".into() })?;
            if start == end {
                return Err(GrammarError { line, msg: "empty `<reference>`".into() });
            }
            out.push(RhsTok::Ref(rhs[start..end].to_string()));
            i = end + 1;
        } else if c == b'"' {
            let start = i + 1;
            let end = rhs[start..]
                .find('"')
                .map(|o| start + o)
                .ok_or_else(|| GrammarError { line, msg: "unterminated `\"literal\"`".into() })?;
            if start == end {
                let msg = "empty `\"literal\"`; an alternative that matches no tokens has no symbols, as in `sign := \"-\" |`";
                return Err(GrammarError { line, msg: msg.into() });
            }
            out.push(RhsTok::Lit(rhs[start..end].to_string()));
            i = end + 1;
        } else if c == b'(' {
            out.push(RhsTok::LParen);
            i += 1;
        } else if c == b')' {
            out.push(RhsTok::RParen);
            i += 1;
        } else if c == b'|' {
            out.push(RhsTok::Pipe);
            i += 1;
        } else if let Some(q) = quant_of(c) {
            out.push(RhsTok::Quant(q));
            i += 1;
        } else if c == b'@' {
            // `@p` weights the alternative just parsed; read the number.
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'.') {
                j += 1;
            }
            let num = &rhs[start..j];
            let w: f64 = num
                .parse()
                .map_err(|why: std::num::ParseFloatError| GrammarError { line, msg: format!("`@{num}` is not a weight: {why}") })?;
            out.push(RhsTok::Weight(w));
            i = j;
        } else {
            // A bare word runs until whitespace or a punctuation byte. Those
            // stops are all ASCII, so the slice ends on a char boundary even
            // when the word contains multibyte text.
            let start = i;
            while i < bytes.len() {
                let d = bytes[i];
                if d.is_ascii_whitespace()
                    || matches!(d, b'<' | b'"' | b'(' | b')' | b'|' | b'*' | b'+' | b'?' | b'@')
                {
                    break;
                }
                i += 1;
            }
            out.push(RhsTok::Word(rhs[start..i].to_string()));
        }
    }
    Ok(out)
}

/// The quantifier a punctuation byte denotes, if any.
fn quant_of(c: u8) -> Option<Quant> {
    match c {
        b'*' => Some(Quant::Star),
        b'+' => Some(Quant::Plus),
        b'?' => Some(Quant::Opt),
        _ => None,
    }
}

/// Parse a rule body into its ordered alternatives and their weights. The
/// grammar is a small EBNF: `alts := walt ('|' walt)*`, `walt := seq
/// ('@' weight)?`, `seq := item*`, `item := primary quant*`, `primary :=
/// <ref> | "lit" | kind | '(' alts ')'`. A top-level alternative may carry
/// a weight (`@p`, default 1.0); a group is its own nested alternatives,
/// unweighted, so `( <a> | <b> )*` and an internal `|` both parse.
fn parse_rhs(rhs: &str, line: usize) -> Result<(Vec<Vec<Sym>>, Vec<f64>), GrammarError> {
    let toks = tokenize_rhs(rhs, line)?;
    let mut pos = 0;
    let mut alts = Vec::new();
    let mut weights = Vec::new();
    loop {
        alts.push(parse_seq(&toks, &mut pos, line)?);
        let w = if let Some(RhsTok::Weight(w)) = toks.get(pos) {
            pos += 1;
            *w
        } else {
            1.0
        };
        weights.push(w);
        if matches!(toks.get(pos), Some(RhsTok::Pipe)) {
            pos += 1;
        } else {
            break;
        }
    }
    if pos != toks.len() {
        return Err(GrammarError { line, msg: "unexpected `)` in rule body".into() });
    }
    Ok((alts, weights))
}

fn parse_alts(toks: &[RhsTok], pos: &mut usize, line: usize) -> Result<Vec<Vec<Sym>>, GrammarError> {
    let mut alts = vec![parse_seq(toks, pos, line)?];
    while matches!(toks.get(*pos), Some(RhsTok::Pipe)) {
        *pos += 1;
        alts.push(parse_seq(toks, pos, line)?);
    }
    Ok(alts)
}

fn parse_seq(toks: &[RhsTok], pos: &mut usize, line: usize) -> Result<Vec<Sym>, GrammarError> {
    let mut seq = Vec::new();
    while let Some(t) = toks.get(*pos) {
        if matches!(t, RhsTok::Pipe | RhsTok::RParen | RhsTok::Weight(_)) {
            break;
        }
        seq.push(parse_item(toks, pos, line)?);
    }
    Ok(seq)
}

fn parse_item(toks: &[RhsTok], pos: &mut usize, line: usize) -> Result<Sym, GrammarError> {
    let mut sym = parse_primary(toks, pos, line)?;
    while let Some(RhsTok::Quant(q)) = toks.get(*pos) {
        sym = Sym::Repeat(Box::new(sym), *q);
        *pos += 1;
    }
    Ok(sym)
}

fn parse_primary(toks: &[RhsTok], pos: &mut usize, line: usize) -> Result<Sym, GrammarError> {
    let tok = toks
        .get(*pos)
        .ok_or_else(|| GrammarError { line, msg: "unexpected end of rule body".into() })?;
    match tok {
        RhsTok::Ref(r) => {
            *pos += 1;
            Ok(Sym::Ref(r.clone()))
        }
        RhsTok::Lit(l) => {
            *pos += 1;
            Ok(Sym::Lit(l.clone()))
        }
        RhsTok::Word(w) => {
            let sym = kind_from_word(w, line)?;
            *pos += 1;
            Ok(sym)
        }
        RhsTok::LParen => {
            *pos += 1;
            let alts = parse_alts(toks, pos, line)?;
            if !matches!(toks.get(*pos), Some(RhsTok::RParen)) {
                return Err(GrammarError { line, msg: "unterminated `(` group".into() });
            }
            *pos += 1;
            Ok(Sym::Group(alts))
        }
        RhsTok::Quant(q) => {
            Err(GrammarError { line, msg: format!("`{}` has no symbol to repeat", q.glyph()) })
        }
        RhsTok::RParen | RhsTok::Pipe | RhsTok::Weight(_) => {
            Err(GrammarError { line, msg: "expected a symbol".into() })
        }
    }
}

/// Resolve a bare word to its terminal token kind.
fn kind_from_word(word: &str, line: usize) -> Result<Sym, GrammarError> {
    let kind = match word {
        "number" => TokenKind::Number,
        "ident" => TokenKind::Word,
        "string" => TokenKind::Quoted,
        "ip" => TokenKind::Ip,
        "url" => TokenKind::Url,
        "email" => TokenKind::Email,
        "time" => TokenKind::Timestamp,
        "punct" => TokenKind::Punct,
        other => {
            return Err(GrammarError {
                line,
                msg: format!("unknown symbol `{other}` (use <ref>, \"lit\", a group `(...)`, or a terminal: number/ident/string/ip/url/email/time/punct)"),
            });
        }
    };
    Ok(Sym::Kind(kind))
}

/// A semiring `(A, add, mul, zero, one)`: `add` is associative and
/// commutative with identity `zero`; `mul` is associative, distributes over
/// `add`, has identity `one`, and annihilates (`x.mul(zero) == zero`).
/// Recognition, derivation counting, and best-derivation scoring are the
/// boolean, counting, and Viterbi instances of this one structure.
pub trait Semiring: Clone + PartialEq {
    /// The additive identity (no derivation).
    fn zero() -> Self;
    /// The multiplicative identity (the empty derivation).
    fn one() -> Self;
    /// Combine alternative derivations of the same item.
    fn add(&self, other: &Self) -> Self;
    /// Combine the parts of one derivation in sequence.
    fn mul(&self, other: &Self) -> Self;
}

/// The boolean semiring: whether any derivation exists (recognition).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recognize(pub bool);

impl Semiring for Recognize {
    fn zero() -> Self {
        Recognize(false)
    }
    fn one() -> Self {
        Recognize(true)
    }
    fn add(&self, other: &Self) -> Self {
        Recognize(self.0 || other.0)
    }
    fn mul(&self, other: &Self) -> Self {
        Recognize(self.0 && other.0)
    }
}

/// The counting semiring: the number of distinct derivations. Saturating: a
/// text with more derivations than a `u64` can count has the greatest `u64`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Count(pub u64);

impl Semiring for Count {
    fn zero() -> Self {
        Count(0)
    }
    fn one() -> Self {
        Count(1)
    }
    fn add(&self, other: &Self) -> Self {
        Count(self.0.saturating_add(other.0))
    }
    fn mul(&self, other: &Self) -> Self {
        Count(self.0.saturating_mul(other.0))
    }
}

/// The Viterbi semiring: the probability of the single most probable
/// derivation. `add` keeps the better derivation (max), `mul` is the
/// product of a derivation's rule probabilities. Resolves ambiguity by
/// scoring each parse under a weighted grammar and taking the best.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viterbi(pub f64);

impl Semiring for Viterbi {
    fn zero() -> Self {
        Viterbi(0.0)
    }
    fn one() -> Self {
        Viterbi(1.0)
    }
    fn add(&self, other: &Self) -> Self {
        Viterbi(self.0.max(other.0))
    }
    fn mul(&self, other: &Self) -> Self {
        Viterbi(self.0 * other.0)
    }
}

/// The inside (probability) semiring: the total probability of the input,
/// summed over every derivation. `add` sums, `mul` is the product of a
/// derivation's rule probabilities.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prob(pub f64);

impl Semiring for Prob {
    fn zero() -> Self {
        Prob(0.0)
    }
    fn one() -> Self {
        Prob(1.0)
    }
    fn add(&self, other: &Self) -> Self {
        Prob(self.0 + other.0)
    }
    fn mul(&self, other: &Self) -> Self {
        Prob(self.0 * other.0)
    }
}

/// An edge in a [`Lattice`]: a candidate token spanning to a later
/// position, with its text and kind.
struct LatEdge {
    to: usize,
    text: String,
    kind: TokenKind,
}

/// A lattice over input positions: a directed acyclic graph whose edges are
/// candidate tokens, so several edges leaving one position are competing
/// segmentations of the same span. The linear token stream is the trivial
/// lattice (one edge `i -> i+1` per token); an ambiguous tokenization has
/// several, and the chart sums or maximizes over every path through
/// it (Mohri et al. 2002) -- the grammar disambiguates the segmentation
/// rather than the lexer committing to one.
pub struct Lattice {
    /// The edges that leave each position before the end.
    edges: Vec<Vec<LatEdge>>,
}

impl Lattice {
    /// The segmentation lattice of a run-together string under a dictionary:
    /// from each character position, an edge for every dictionary word that
    /// matches there, so every path from 0 to the end is one way to tile the
    /// input with dictionary words. Entries match by text and carry kind
    /// [`TokenKind::Word`], so a grammar `ident` or a `"word"` literal
    /// matches them.
    #[must_use]
    pub fn segment(input: &str, dict: &[String]) -> Lattice {
        let chars: Vec<char> = input.chars().collect();
        let n = chars.len();
        let mut edges: Vec<Vec<LatEdge>> = (0..n).map(|_| Vec::new()).collect();
        for i in 0..n {
            for w in dict {
                let wlen = w.chars().count();
                if wlen > 0 && i + wlen <= n && chars[i..i + wlen].iter().copied().eq(w.chars()) {
                    edges[i].push(LatEdge { to: i + wlen, text: w.clone(), kind: TokenKind::Word });
                }
            }
        }
        Lattice { edges }
    }

    fn steps(&self, g: &Compiled) -> Steps {
        Steps::new(g, self.edges.iter().map(|edges| edges.iter().map(|e| (e.kind, e.text.as_bytes(), e.to))))
    }
}

/// One way a run-together string tiles into dictionary words that a grammar
/// accepts: the words in order, the probability of their most probable parse
/// under the grammar's weights, and how many parses they have.
#[derive(Clone, Debug, PartialEq)]
pub struct Tiling {
    /// The words, in order; joined, they are the string.
    pub words: Vec<String>,
    /// The probability of the words' most probable parse.
    pub probability: f64,
    /// How many parses of the words the grammar has.
    pub parses: u64,
}

impl Grammar {
    /// The semiring value of `input` against the start rule, over every
    /// derivation, computed by one chart. `weight_of` maps a rule
    /// alternative's weight to its value in the semiring -- ignoring it
    /// (returning `one`) recovers recognition or a derivation count, and
    /// passing the weight through gives a probability. A group and a
    /// repetition have no weight. `None` only when [`Self::with_start`] named
    /// a rule that the grammar does not declare.
    #[must_use]
    pub fn value<S, W>(&self, input: &[u8], weight_of: W) -> Option<S>
    where
        S: Semiring,
        W: Fn(f64) -> S,
    {
        self.value_of(&self.read(input).steps, weight_of)
    }

    /// The semiring value of an input lattice against the start rule, over
    /// every path through the lattice and every derivation. A lexed token
    /// stream is the trivial linear lattice; a segmentation lattice
    /// ([`Lattice::segment`]) makes the grammar parse over all tokenizations
    /// at once -- the WFST composition of the grammar with the input.
    #[must_use]
    pub fn value_over_lattice<S, W>(&self, lattice: &Lattice, weight_of: W) -> Option<S>
    where
        S: Semiring,
        W: Fn(f64) -> S,
    {
        self.value_of(&lattice.steps(&self.compiled), weight_of)
    }

    fn value_of<S: Semiring>(&self, steps: &Steps, weight_of: impl Fn(f64) -> S) -> Option<S> {
        self.compiled.start()?;
        let mut chart = Chart::new(&self.compiled, Values::new(&self.compiled, weight_of));
        Some(chart.run(steps).unwrap_or_else(S::zero))
    }

    /// Whether `input` has any derivation against the start rule, and so a
    /// tree from [`Self::parse_input`].
    #[must_use]
    pub fn recognizes(&self, input: &[u8]) -> bool {
        Chart::new(&self.compiled, Accept).run(&self.read(input).steps).is_some()
    }

    /// The number of distinct derivations of `input` against the start rule,
    /// saturating. Zero means it does not parse; greater than one means the
    /// grammar is ambiguous for this input.
    #[must_use]
    pub fn count_parses(&self, input: &[u8]) -> u64 {
        self.value::<Count, _>(input, |_| Count::one()).map_or(0, |c| c.0)
    }

    /// The probability of the most probable derivation of `input` under the
    /// grammar's rule weights (the Viterbi value). Zero when it does not
    /// parse. Resolves ambiguity: of the several parses an ambiguous
    /// sentence admits, this scores the best one.
    #[must_use]
    pub fn best_parse_prob(&self, input: &[u8]) -> f64 {
        self.value::<Viterbi, _>(input, Viterbi).map_or(0.0, |v| v.0)
    }

    /// The total probability of `input`: the sum over every derivation of
    /// the product of the rule weights along it (the inside value).
    #[must_use]
    pub fn total_prob(&self, input: &[u8]) -> f64 {
        self.value::<Prob, _>(input, Prob).map_or(0.0, |p| p.0)
    }

    /// The number of ways the run-together `input` segments into dictionary
    /// words such that the start rule parses the result -- the grammar
    /// parsing over the segmentation lattice, so tokenization ambiguity and
    /// parse ambiguity are counted together.
    #[must_use]
    pub fn count_segmentations(&self, input: &str, dict: &[String]) -> u64 {
        let lattice = Lattice::segment(input, dict);
        self.value_over_lattice::<Count, _>(&lattice, |_| Count::one()).map_or(0, |c| c.0)
    }

    /// The probability of the most probable (segmentation, parse) of the
    /// run-together `input` over the dictionary, under the grammar's rule
    /// weights -- the grammar disambiguating the tokenization.
    #[must_use]
    pub fn best_segmentation_prob(&self, input: &str, dict: &[String]) -> f64 {
        let lattice = Lattice::segment(input, dict);
        self.value_over_lattice::<Viterbi, _>(&lattice, Viterbi).map_or(0.0, |v| v.0)
    }

    /// Every tiling of the run-together `input` into the words of `dict`
    /// that the grammar accepts, each with its most probable parse's
    /// probability and its parse count: most probable first, ties in the
    /// order the tilings read from the left, the dictionary's order deciding
    /// between the words that open at one place. The parse counts sum to
    /// [`Self::count_segmentations`] and the first probability is
    /// [`Self::best_segmentation_prob`]. Every tiling is found before the
    /// list is ordered, and how many there are can grow exponentially with
    /// the string's length.
    #[must_use]
    pub fn segment(&self, input: &str, dict: &[String]) -> Vec<Tiling> {
        let lattice = Lattice::segment(input, dict);
        let mut counts = Chart::new(&self.compiled, Values::new(&self.compiled, |_| Count::one()));
        let mut best = Chart::new(&self.compiled, Values::new(&self.compiled, Viterbi));
        let mut out = Vec::new();
        let mut path: Vec<&LatEdge> = Vec::new();
        // Each place a tiling has reached, with the next of its edges to try;
        // a place past the root was reached by the last edge on `path`.
        let mut places: Vec<(usize, usize)> = vec![(0, 0)];
        while let Some(place) = places.last_mut() {
            let (at, next) = *place;
            let Some(edges) = lattice.edges.get(at) else {
                let words = path.iter().zip(1..).map(|(e, to)| std::iter::once((e.kind, e.text.as_bytes(), to)));
                let steps = Steps::new(&self.compiled, words);
                if let Some(Count(parses)) = counts.run(&steps) {
                    let probability = best.run(&steps).map_or(0.0, |v| v.0);
                    out.push(Tiling { words: path.iter().map(|e| e.text.clone()).collect(), probability, parses });
                }
                places.pop();
                path.pop();
                continue;
            };
            let Some(edge) = edges.get(next) else {
                places.pop();
                path.pop();
                continue;
            };
            place.1 += 1;
            // A word the dictionary lists twice is one edge, as the
            // segmentation count reads it.
            if edges[..next].iter().any(|e| e.to == edge.to && e.text == edge.text) {
                continue;
            }
            path.push(edge);
            places.push((edge.to, 0));
        }
        out.sort_by(|a, b| b.probability.total_cmp(&a.probability));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_non_left_recursive_grammar_parses_in_bounded_time() {
        // Each level is re-derived once per alternative on failure, so an
        // unmemoized descent costs 2^depth. None of these rules is
        // left-recursive.
        let depth = 22;
        let mut src = String::new();
        for i in 0..depth {
            src.push_str(&format!("r{i} := <r{}> \"a\" | <r{}> \"b\"\n", i + 1, i + 1));
        }
        src.push_str(&format!("r{depth} := \"x\"\n"));
        let g = Grammar::parse(&src).expect("grammar parses");
        let start = std::time::Instant::now();
        assert!(g.parse_input(b"x").is_none(), "no alternative can complete");
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        assert!(ms < 1000.0, "depth-{depth} descent took {ms:.1} ms; memoization is not engaged");
    }

    #[test]
    fn left_recursion_still_grows_under_the_packrat_memo() {
        // The seed and the packrat memo answer different questions; a
        // left-recursive rule must keep growing left-associatively and must
        // not be served a stale cached result.
        let g = Grammar::parse(
            "expr := <expr> \"+\" <term> | <term>\nterm := number\n",
        )
        .expect("grammar parses");
        let node = g.parse_input(b"1 + 2 + 3").expect("parses");
        assert_eq!(node.sexpr(), "(expr (expr 1 + 2) + 3)");
    }

    const ARITH: &str = r#"
        expr   := <expr> "+" <term> | <expr> "-" <term> | <term>
        term   := <term> "*" <factor> | <term> "/" <factor> | <factor>
        factor := number | ident | "(" <expr> ")"
    "#;

    fn parse(grammar: &str, input: &str) -> Option<String> {
        Grammar::parse(grammar).unwrap().parse_input(input.as_bytes()).map(|n| n.sexpr())
    }

    #[test]
    fn precedence_is_respected() {
        // Multiplication binds tighter than addition.
        assert_eq!(parse(ARITH, "2 + 3 * 4").unwrap(), "(expr 2 + (term 3 * 4))");
    }

    #[test]
    fn left_associativity() {
        // `2 - 3 - 4` is `(2 - 3) - 4`, not `2 - (3 - 4)`.
        assert_eq!(parse(ARITH, "2 - 3 - 4").unwrap(), "(expr (expr 2 - 3) - 4)");
    }

    #[test]
    fn parenthesized_grouping_overrides_precedence() {
        // The grouping parens are kept as terminals in the factor, so the
        // sum nests under the product where the parentheses put it.
        assert_eq!(parse(ARITH, "(2 + 3) * 4").unwrap(), "(term (factor ( (expr 2 + 3) )) * 4)");
    }

    #[test]
    fn nested_parentheses_parse_in_bounded_time() {
        // `factor` begins with no other rule, so what it matches inside the
        // parentheses is kept while `expr` and `term` grow around it.
        let g = Grammar::parse(ARITH).unwrap();
        let depth = 5000;
        let text = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
        let start = std::time::Instant::now();
        let tree = g.parse_input(text.as_bytes()).expect("parses");
        assert_eq!(tree.fold(|_| 1, |_, parts: Vec<usize>| parts.iter().sum()), 2 * depth + 1);
        assert_eq!(g.count_parses(text.as_bytes()), 1);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        assert!(ms < 5000.0, "{depth} parentheses took {ms:.1} ms");
    }

    #[test]
    fn the_same_grammar_parses_identifiers_any_language() {
        // The token grammar does not care which language the identifiers
        // come from; `width * 2 + height` parses the same everywhere.
        assert_eq!(
            parse(ARITH, "width * 2 + height").unwrap(),
            "(expr (term width * 2) + height)"
        );
    }

    #[test]
    fn recursive_call_grammar() {
        let g = r#"
            call := ident "(" <args> ")"
            args := <arg> "," <args> | <arg>
            arg  := <call> | ident | number
        "#;
        // Nested calls parse recursively, language-agnostically.
        let tree = parse(g, "f(g(x), 3)").unwrap();
        assert!(tree.contains("call"), "expected a call node, got {tree}");
        assert!(tree.contains("g"), "expected the nested call, got {tree}");
    }

    #[test]
    fn a_text_the_grammar_accepts_has_a_tree_in_any_order_of_the_alternatives() {
        let pair = r#"pair := number | number "," number"#;
        assert_eq!(parse(pair, "1 , 2").unwrap(), "(pair 1 , 2)");
        assert_eq!(parse(pair, "1").unwrap(), "1");
        assert!(parse(pair, "1 ,").is_none());

        // The shorter alternative first in a left-recursive rule.
        let sum = "sum := <item> | <sum> \"+\" <item>\nitem := number";
        assert_eq!(parse(sum, "1 + 2").unwrap(), "(sum 1 + 2)");
        assert_eq!(parse(sum, "1 + 2 + 3").unwrap(), "(sum (sum 1 + 2) + 3)");

        // `a` keeps its first alternative, with which the rest can match.
        let two = "s := <a> <b> \"end\"\na := \"x\" | \"x\" \"x\"\nb := \"x\" | \"x\" \"x\"";
        assert_eq!(parse(two, "x x x end").unwrap(), "(s x (b x x) end)");
        assert_eq!(parse(two, "x x x x end").unwrap(), "(s (a x x) (b x x) end)");

        // A repetition gives back a round that the symbol after it needs.
        assert_eq!(parse("s := number* number", "1 2 3").unwrap(), "(s 1 2 3)");
        // One round that takes no tokens is enough for `+`.
        assert_eq!(parse("s := ( \"x\"? )+", "").unwrap(), "(s )");
    }

    #[test]
    fn a_list_of_any_length_has_a_tree_and_one_derivation() {
        const ELEMENTS: usize = 50_000;
        let text = vec!["7"; ELEMENTS].join(", ");
        for (grammar, depth) in [
            ("list := number \",\" <list> | number", ELEMENTS),
            ("list := <list> \",\" number | number", ELEMENTS),
            ("list := number ( \",\" number )*", 1),
            // The ordered parse of these ends after the first element.
            ("list := number | number \",\" <list>", ELEMENTS),
            ("list := number | <list> \",\" number", ELEMENTS),
        ] {
            let g = Grammar::parse(grammar).unwrap();
            let tree = g.parse_input(text.as_bytes()).expect(grammar);
            let (tokens, levels) = tree.fold(
                |_| (1, 0),
                |_, parts: Vec<(usize, usize)>| {
                    (parts.iter().map(|part| part.0).sum(), 1 + parts.iter().map(|part| part.1).max().unwrap_or(0))
                },
            );
            assert_eq!((tokens, levels), (2 * ELEMENTS - 1, depth), "{grammar}");
            assert!(tree.clone() == tree, "{grammar}");
            assert_eq!(tree.sexpr().matches('7').count(), ELEMENTS, "{grammar}");
            assert_eq!(format!("{tree:?}").matches("Terminal(\"7\")").count(), ELEMENTS, "{grammar}");
            assert_eq!(g.count_parses(text.as_bytes()), 1, "{grammar}");
            assert!(!g.recognizes(format!("{text},").as_bytes()), "{grammar}");
        }
    }

    #[test]
    fn a_tree_prints_and_compares_by_its_nodes() {
        let g = Grammar::parse(ARITH).unwrap();
        let tree = g.parse_input(b"1 + 2").unwrap();
        let token = |text: &str| Node::Terminal(text.to_string());
        let rule = |name: &str, children: Vec<Node>| Node::Branch(name.to_string(), children);
        let factor = |text: &str| rule("term", vec![rule("factor", vec![token(text)])]);
        let expected = rule("expr", vec![rule("expr", vec![factor("1")]), token("+"), factor("2")]);
        assert_eq!(tree, expected);
        assert_eq!(
            format!("{tree:?}"),
            "Branch(\"expr\", [Branch(\"expr\", [Branch(\"term\", [Branch(\"factor\", [Terminal(\"1\")])])]), \
             Terminal(\"+\"), Branch(\"term\", [Branch(\"factor\", [Terminal(\"2\")])])])"
        );
        assert_ne!(tree, g.parse_input(b"1 + 3").unwrap());
        assert_ne!(rule("s", vec![]), rule("s", vec![token("x")]));
        assert_eq!(rule("s", vec![]).sexpr(), "(s )");
        // From left to right, the children before their rule.
        let seen = std::cell::RefCell::new(Vec::new());
        tree.fold(|text| seen.borrow_mut().push(text.to_string()), |name, _| seen.borrow_mut().push(name.to_string()));
        assert_eq!(seen.into_inner().join(" "), "1 factor term expr + 2 factor term expr");
    }

    #[test]
    fn indirect_left_recursion_left_associates() {
        // `expr` is left-recursive only through `sum` (expr -> sum -> expr).
        // Seed-growing must terminate and build a left-associative
        // tree, the same shape direct left recursion produces.
        let g = r#"
            expr := <sum>
            sum  := <expr> "+" number | number
        "#;
        assert_eq!(parse(g, "1 + 2 + 3").unwrap(), "(sum (sum 1 + 2) + 3)");
        assert_eq!(parse(g, "7").unwrap(), "7");
        assert!(parse(g, "1 +").is_none());
    }

    #[test]
    fn indirect_left_recursion_through_a_three_rule_cycle() {
        // a -> b -> c -> a: the leftmost reference returns to `a` only after
        // two hops, so the cycle detection must close the full left-corner
        // relation, not just the immediate reference.
        let g = r#"
            a := <b>
            b := <c>
            c := <a> "-" number | number
        "#;
        assert_eq!(parse(g, "9 - 4 - 1").unwrap(), "(c (c 9 - 4) - 1)");
    }

    #[test]
    fn quantifiers_star_plus_opt() {
        // `*`: zero or more.
        assert_eq!(parse("items := number*", "1 2 3").unwrap(), "(items 1 2 3)");
        assert!(parse("items := number*", "x").is_none()); // leftover word unconsumed

        // `+`: one or more.
        assert_eq!(parse("nums := number+", "7 8").unwrap(), "(nums 7 8)");
        assert!(parse("nums := number+", "x").is_none()); // zero matches fails `+`

        // `?`: zero or one.
        assert_eq!(parse("signed := \"-\"? number", "-5").unwrap(), "(signed - 5)");
        assert_eq!(parse("signed := \"-\"? number", "5").unwrap(), "5");
        assert!(parse("signed := \"-\"? number", "5 6").is_none()); // trailing token unconsumed

        // A realistic universal-grammar rule: a call with a run of arguments,
        // expressed directly with `*` instead of a recursive list rule.
        let call = "call := ident \"(\" number* \")\"";
        assert_eq!(parse(call, "f(1 2 3)").unwrap(), "(call f ( 1 2 3 ))");
    }

    #[test]
    fn bare_quantifier_is_a_grammar_error() {
        let e = Grammar::parse("r := *").unwrap_err();
        assert!(e.msg.contains("no symbol to repeat"), "got {}", e.msg);
    }

    #[test]
    fn group_alternation_and_repetition() {
        // Group-internal alternation: `( "a" | "b" )`.
        assert_eq!(parse("x := ( \"a\" | \"b\" )", "a").unwrap(), "a");
        assert_eq!(parse("x := ( \"a\" | \"b\" )", "b").unwrap(), "b");
        assert!(parse("x := ( \"a\" | \"b\" )", "c").is_none());

        // Quantified group: a run of arguments that are numbers or idents.
        let call = "call := ident \"(\" ( number | ident )* \")\"";
        assert_eq!(parse(call, "f(1 x 2)").unwrap(), "(call f ( 1 x 2 ))");
        assert_eq!(parse(call, "g()").unwrap(), "(call g ( ))");

        // A multi-symbol sequence inside a group, repeated with `+`.
        let pairs = "pairs := ( ident number )+";
        assert_eq!(parse(pairs, "a 1 b 2").unwrap(), "(pairs a 1 b 2)");
        assert!(parse(pairs, "a 1 b").is_none()); // dangling ident without its number
    }

    #[test]
    fn left_recursion_behind_a_nullable_prefix_terminates() {
        // `expr` is left-recursive only through a nullable prefix `<pre>`
        // (pre := "neg"? matches empty), which a check of the first symbol
        // alone misses. Nullability-aware detection routes it to
        // seed-growing, so it terminates and parses in full.
        let g = "expr := <pre> <expr> \"+\" number | number\npre := \"neg\"?";
        let tree = parse(g, "1 + 2 + 3").expect("must parse without stack overflow");
        assert!(tree.contains('+'), "got {tree}");
    }

    #[test]
    fn unterminated_or_stray_group_is_a_grammar_error() {
        assert!(Grammar::parse("r := ( <r>").is_err());
        assert!(Grammar::parse("r := <r> )").is_err());
    }

    #[test]
    fn a_rule_that_is_missing_or_declared_twice_is_a_grammar_error() {
        let refused = |src: &str| Grammar::parse(src).unwrap_err().to_string();
        assert_eq!(
            refused("s := <itme>+\nitem := number"),
            "grammar error at line 1: <itme> names no rule; did you mean <item>?"
        );
        assert_eq!(
            refused("s := number\n\nt := ident ( <u> | <s> )?"),
            "grammar error at line 3: <u> names no rule of this grammar"
        );
        assert_eq!(
            refused("s := number\ns := ident"),
            "grammar error at line 2: the rule s is already declared at line 1; write all of its alternatives on one line, separated by |"
        );
        assert_eq!(refused("# no rule"), "grammar error: grammar has no rules");
        assert!(refused("s := \"\" | number").starts_with("grammar error at line 1: empty `\"literal\"`"));
    }

    #[test]
    fn a_number_sign_in_a_literal_starts_no_comment() {
        let g = "tag := \"#\" ident # the name after a number sign";
        assert_eq!(parse(g, "# trex").unwrap(), "(tag # trex)");
    }

    #[test]
    fn a_start_that_no_rule_has_parses_nothing() {
        let g = Grammar::parse("s := number\nt := ident").unwrap();
        assert_eq!(g.clone().with_start("t").parse_input(b"x").unwrap().sexpr(), "x");
        let none = g.with_start("u");
        assert!(none.parse_input(b"1").is_none());
        assert!(!none.recognizes(b"1"));
        assert_eq!(none.value(b"1", |_| Count::one()), None);
    }

    #[test]
    fn input_that_does_not_parse_returns_none() {
        // A trailing operator leaves the input unconsumed.
        assert!(parse(ARITH, "2 +").is_none());
    }

    #[test]
    fn unknown_symbol_is_a_grammar_error() {
        let e = Grammar::parse("r := frobnicate").unwrap_err();
        assert!(e.msg.contains("unknown symbol"));
    }

    #[test]
    fn semiring_recognition_matches_the_parser() {
        // The boolean semiring (recognition over all derivations) agrees
        // with parse_input on whether the input parses, across the
        // precedence-layered arithmetic grammar.
        let g = Grammar::parse(ARITH).unwrap();
        for input in ["2 + 3 * 4", "(2 + 3) * 4", "width * 2 + height"] {
            assert!(g.recognizes(input.as_bytes()), "{input} should recognize");
            assert!(g.parse_input(input.as_bytes()).is_some());
        }
        for input in ["2 +", "+ 3", ""] {
            assert!(!g.recognizes(input.as_bytes()), "{input} should not recognize");
        }
    }

    #[test]
    fn semiring_counts_ambiguous_derivations() {
        // The classic ambiguous grammar: `+` with no precedence layer. The
        // number of binary parse trees over k operands is the Catalan number
        // C(k-1) -- a quantity the single ordered-choice parse cannot see.
        let g = Grammar::parse("expr := <expr> \"+\" <expr> | number").unwrap();
        assert_eq!(g.count_parses(b"1"), 1);
        assert_eq!(g.count_parses(b"1 + 2"), 1);
        assert_eq!(g.count_parses(b"1 + 2 + 3"), 2); // (1+2)+3 and 1+(2+3)
        assert_eq!(g.count_parses(b"1 + 2 + 3 + 4"), 5); // Catalan(3)
        assert_eq!(g.count_parses(b"1 + 2 + 3 + 4 + 5"), 14); // Catalan(4)
        assert_eq!(g.count_parses(b"1 +"), 0); // does not parse
        // Recognition is exactly "count is nonzero".
        assert_eq!(g.recognizes(b"1 + 2 + 3"), g.count_parses(b"1 + 2 + 3") > 0);
        assert_eq!(g.recognizes(b"1 +"), g.count_parses(b"1 +") > 0);
        // The count stops at the greatest number it can be.
        let long = vec!["1"; 40].join(" + ");
        assert_eq!(g.count_parses(long.as_bytes()), u64::MAX);
    }

    #[test]
    fn semiring_counts_through_quantifiers_and_groups() {
        // `( ident )*` over k idents has exactly one derivation.
        let g = Grammar::parse("seq := ( ident )*").unwrap();
        assert_eq!(g.count_parses(b"a b c"), 1);
        assert_eq!(g.count_parses(b""), 1); // the empty derivation
        assert_eq!(g.count_parses(b"1"), 0); // a number is not an ident
    }

    #[test]
    fn a_rule_is_not_inside_itself_over_the_same_tokens() {
        let count = |grammar: &str, input: &str| Grammar::parse(grammar).unwrap().count_parses(input.as_bytes());
        assert_eq!(count("a := <a> | \"x\"", "x"), 1);
        // `a` is read with `b` around it in the second alternative of `s`,
        // and without it in the first.
        let two = "s := <a> \"!\" | <b> \"?\"\na := <b> | \"x\"\nb := <a> | \"y\"";
        for input in ["x !", "x ?", "y !", "y ?"] {
            assert_eq!(count(two, input), 1, "{input}");
        }
        assert_eq!(parse(two, "x ?").unwrap(), "(s x ?)");
    }

    #[test]
    fn a_group_and_a_repetition_have_no_weight() {
        /// The number of rules in the smallest tree.
        #[derive(Clone, Copy, Debug, PartialEq)]
        struct Rules(Option<u32>);
        impl Semiring for Rules {
            fn zero() -> Self {
                Rules(None)
            }
            fn one() -> Self {
                Rules(Some(0))
            }
            fn add(&self, other: &Self) -> Self {
                Rules(self.0.into_iter().chain(other.0).min())
            }
            fn mul(&self, other: &Self) -> Self {
                Rules(self.0.zip(other.0).map(|(a, b)| a + b))
            }
        }
        let g = Grammar::parse("s := <w>+\nw := ( ident | number )").unwrap();
        assert_eq!(g.value(b"a 1 b", |_| Rules(Some(1))), Some(Rules(Some(4))));
        assert_eq!(g.value(b"a + b", |_| Rules(Some(1))), Some(Rules(None)));
    }

    #[test]
    fn weighted_grammar_scores_parses() {
        // A symmetric PCFG: the binary rule and the number leaf both weigh
        // 0.5. A derivation's probability is the product of its rule weights.
        let g = Grammar::parse("expr := <expr> \"+\" <expr> @0.5 | number @0.5").unwrap();
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        // "1": one number leaf.
        assert!(close(g.total_prob(b"1"), 0.5));
        assert!(close(g.best_parse_prob(b"1"), 0.5));
        // "1 + 2": one parse, binary * number * number = 0.5^3.
        assert!(close(g.total_prob(b"1 + 2"), 0.125));
        // "1 + 2 + 3": two parses, each 0.5^5; total sums them, best is max.
        assert!(close(g.best_parse_prob(b"1 + 2 + 3"), 0.031_25));
        assert!(close(g.total_prob(b"1 + 2 + 3"), 0.062_5));
        // No parse: zero probability.
        assert!(close(g.total_prob(b"1 +"), 0.0));
    }

    #[test]
    fn weighted_grammar_picks_the_more_probable_parse() {
        // Two structurally distinct rules cover the same tokens; the heavier
        // top alternative wins under Viterbi. Total sums both, best takes the
        // larger, count sees two derivations -- one ambiguity, three answers.
        let g = Grammar::parse(
            "s := <add> @0.8 | <mul> @0.2\nadd := number \"x\" number\nmul := number \"x\" number",
        )
        .unwrap();
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(close(g.total_prob(b"1 x 2"), 1.0));
        assert!(close(g.best_parse_prob(b"1 x 2"), 0.8));
        assert_eq!(g.count_parses(b"1 x 2"), 2);
    }

    #[test]
    fn bare_weight_with_no_number_is_a_grammar_error() {
        let e = Grammar::parse("r := number @x").unwrap_err();
        assert!(e.msg.starts_with("`@` is not a weight: "), "got {}", e.msg);
    }

    #[test]
    fn grammar_parses_over_a_segmentation_lattice() {
        let dict: Vec<String> = ["a", "b", "ab"].iter().map(|s| (*s).to_string()).collect();
        // A run of words: every tiling of the run-together string into
        // dictionary words is a path the grammar accepts. "abab" tiles four
        // ways with {a, b, ab}: a-b-a-b, ab-a-b, a-b-ab, ab-ab.
        let words = Grammar::parse("s := <s> ident | ident").unwrap();
        assert_eq!(words.count_segmentations("abab", &dict), 4);
        assert_eq!(words.count_segmentations("aa", &dict), 1); // only a-a
        assert_eq!(words.count_segmentations("abc", &dict), 0); // "c" uncoverable

        // The grammar disambiguates the tokenization: one that accepts only
        // "ab" tokens picks the single all-"ab" tiling out of the four.
        let only_ab = Grammar::parse("s := \"ab\" <s> | \"ab\"").unwrap();
        assert_eq!(only_ab.count_segmentations("abab", &dict), 1);
        assert!(only_ab.best_segmentation_prob("abab", &dict) > 0.0);
    }

    #[test]
    fn the_tilings_a_grammar_accepts_are_listed_most_probable_first() {
        // "a" listed twice is one word; the weights are exact in binary, so
        // the tilings of equal probability tie exactly.
        let dict: Vec<String> = ["a", "b", "ab", "a"].iter().map(|s| (*s).to_string()).collect();
        // Words joined in any bracketing: n words have Catalan(n - 1) parses.
        let g = Grammar::parse("s := <s> <s> | <w>\nw := \"ab\" @0.5 | \"a\" @0.25 | \"b\" @0.25").unwrap();
        let tilings = g.segment("abab", &dict);
        let words: Vec<String> = tilings.iter().map(|t| t.words.join("-")).collect();
        assert_eq!(words, ["ab-ab", "a-b-ab", "ab-a-b", "a-b-a-b"]);
        assert_eq!(tilings.iter().map(|t| t.parses).collect::<Vec<_>>(), [1, 2, 2, 5]);
        assert_eq!(tilings.iter().map(|t| t.probability).collect::<Vec<_>>(), [0.25, 0.03125, 0.03125, 0.00390625]);
        // The listing agrees with the count and the best probability, which
        // read the same lattice without walking its paths.
        assert_eq!(tilings.iter().map(|t| t.parses).sum::<u64>(), g.count_segmentations("abab", &dict));
        assert_eq!(tilings[0].probability, g.best_segmentation_prob("abab", &dict));
        assert!(g.segment("abc", &dict).is_empty());
    }
}
