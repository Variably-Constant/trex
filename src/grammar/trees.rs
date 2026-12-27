//! Parse trees while they are built. A node is made once and can be part of
//! several candidates for the tree, and so can the beginning of a list of
//! children.

use std::collections::HashMap;

use super::Node;
use super::chart::Algebra;
use super::compiled::{Compiled, Form};
use crate::fxhash::FxFinalBuild;

/// One child of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Child {
    /// The token at a position.
    Token(usize),
    /// A node, by its number.
    Node(usize),
}

/// A list of children: another list, by its number, and one child after it.
#[derive(Clone, Copy, Debug)]
struct List {
    before: usize,
    last: Child,
    len: usize,
}

/// The number of the empty list.
pub(super) const EMPTY: usize = 0;

/// The nodes and the lists of children made so far, each by its number.
pub(super) struct Trees<'g> {
    g: &'g Compiled,
    lists: Vec<List>,
    /// The alternative of each node, and the list of its children.
    nodes: Vec<(u32, usize)>,
}

/// A rule's node while its children are made.
struct Open {
    rule: u32,
    children: Vec<Node>,
    /// The children still to make, the next one last.
    rest: Vec<Child>,
}

impl<'g> Trees<'g> {
    pub(super) fn new(g: &'g Compiled) -> Trees<'g> {
        // Nothing reads the child of the empty list.
        Trees { g, lists: vec![List { before: EMPTY, last: Child::Token(0), len: 0 }], nodes: Vec::new() }
    }

    /// The list `list` with `child` after it.
    pub(super) fn after(&mut self, list: usize, child: Child) -> usize {
        let len = self.lists[list].len + 1;
        self.lists.push(List { before: list, last: child, len });
        self.lists.len() - 1
    }

    /// The node of the alternative `alt` with the children `list`.
    pub(super) fn node(&mut self, alt: u32, list: usize) -> usize {
        self.nodes.push((alt, list));
        self.nodes.len() - 1
    }

    /// Adds the children in `list` to `rest`, the first one last.
    fn push_children(&self, mut list: usize, rest: &mut Vec<Child>) {
        while list != EMPTY {
            let List { before, last, .. } = self.lists[list];
            rest.push(last);
            list = before;
        }
    }

    fn open(&self, node: usize) -> Open {
        let (alt, list) = self.nodes[node];
        let mut rest = Vec::with_capacity(self.lists[list].len);
        self.push_children(list, &mut rest);
        Open { rule: self.g.part_of(alt), children: Vec::new(), rest }
    }

    /// The tree under the node `root`, which is a rule's: `names` has the
    /// rules' names, and `text` gives the text of the token at a position.
    pub(super) fn tree(&self, root: usize, names: &[String], text: impl Fn(usize) -> String) -> Node {
        let mut around: Vec<Open> = Vec::new();
        let mut open = self.open(root);
        loop {
            match open.rest.pop() {
                Some(Child::Token(at)) => open.children.push(Node::Terminal(text(at))),
                Some(Child::Node(node)) => {
                    let (alt, list) = self.nodes[node];
                    if self.g.forms[self.g.part_of(alt) as usize] == Form::Rule {
                        around.push(std::mem::replace(&mut open, self.open(node)));
                    } else {
                        self.push_children(list, &mut open.rest);
                    }
                }
                None => {
                    let node = Node::Branch(names[open.rule as usize].clone(), open.children);
                    let Some(outer) = around.pop() else { return node };
                    open = outer;
                    open.children.push(node);
                }
            }
        }
    }
}

/// The first tree in the order of the grammar: of two ways to read the same
/// tokens, the one that takes the alternative written first at the first place
/// where the two differ.
///
/// Equal lists have one number, and so have equal nodes.
pub(super) struct FirstTree<'g> {
    pub(super) trees: Trees<'g>,
    lists: HashMap<(usize, Child), usize, FxFinalBuild>,
    nodes: HashMap<(u32, usize), usize, FxFinalBuild>,
}

impl<'g> FirstTree<'g> {
    pub(super) fn new(g: &'g Compiled) -> FirstTree<'g> {
        FirstTree { trees: Trees::new(g), lists: HashMap::default(), nodes: HashMap::default() }
    }

    fn after(&mut self, list: usize, child: Child) -> usize {
        *self.lists.entry((list, child)).or_insert_with(|| self.trees.after(list, child))
    }

    /// The first children at which the lists `a` and `b` differ; `None` for a
    /// list that ends there.
    fn difference(&self, mut a: usize, mut b: usize) -> (Option<Child>, Option<Child>) {
        let mut differ = (None, None);
        while a != b {
            let (of_a, of_b) = (self.trees.lists[a], self.trees.lists[b]);
            if of_a.len >= of_b.len {
                differ.0 = Some(of_a.last);
                a = of_a.before;
            }
            if of_b.len >= of_a.len {
                differ.1 = Some(of_b.last);
                b = of_b.before;
            }
        }
        differ
    }

    /// Whether the children `a` come before the children `b`, both of one
    /// alternative and from one token on. The first child that differs
    /// decides: the alternative that is written first comes first, and one
    /// more round of a repetition comes before its end.
    fn precedes(&self, mut a: usize, mut b: usize) -> bool {
        loop {
            match self.difference(a, b) {
                (Some(Child::Node(in_a)), Some(Child::Node(in_b))) => {
                    let ((alt_a, list_a), (alt_b, list_b)) = (self.trees.nodes[in_a], self.trees.nodes[in_b]);
                    if alt_a != alt_b {
                        return alt_a < alt_b;
                    }
                    (a, b) = (list_a, list_b);
                }
                (Some(_), None) => return true,
                _ => return false,
            }
        }
    }
}

impl Algebra for FirstTree<'_> {
    /// A list of children.
    type Part = usize;
    /// A node.
    type Whole = usize;

    fn empty(&mut self) -> usize {
        EMPTY
    }

    fn token(&mut self, part: &usize, at: usize) -> usize {
        self.after(*part, Child::Token(at))
    }

    fn then(&mut self, part: &usize, whole: &usize) -> usize {
        self.after(*part, Child::Node(*whole))
    }

    fn close(&mut self, alt: u32, part: &usize) -> usize {
        *self.nodes.entry((alt, *part)).or_insert_with(|| self.trees.node(alt, *part))
    }

    fn either_part(&mut self, a: usize, b: usize) -> usize {
        if self.precedes(b, a) { b } else { a }
    }

    fn either_whole(&mut self, a: usize, b: usize) -> usize {
        let ((alt_a, list_a), (alt_b, list_b)) = (self.trees.nodes[a], self.trees.nodes[b]);
        let b_first = if alt_a == alt_b { self.precedes(list_b, list_a) } else { alt_b < alt_a };
        if b_first { b } else { a }
    }
}
