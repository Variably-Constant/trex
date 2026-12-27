//! The parse tree.
//!
//! A list that a rule reads by having itself as a part gives a tree as deep as
//! the list is long, so nothing here uses recursion over the tree.

use std::fmt;

/// A node in the parse tree of an input against a grammar.
///
/// A tree can be as deep as its text is long: `list := <list> "," number |
/// number` gives one more level for each element. Cloning, comparing, printing
/// and dropping a tree of any depth use no recursion, and [`Node::fold`] reads
/// one without it.
pub enum Node {
    /// A matched terminal: the token's text.
    Terminal(String),
    /// A rule match with its children, in order.
    Branch(String, Vec<Node>),
}

/// One step of a walk over a tree.
#[derive(PartialEq)]
enum Step<'t> {
    /// A token, by its text.
    Token(&'t str),
    /// The beginning of a rule's node: its name and the number of its
    /// children.
    Open(&'t str, usize),
    /// The end of the rule's node that began last and is not yet ended.
    Close,
}

/// The nodes of a tree from left to right, each rule before its children.
struct Walk<'t> {
    root: Option<&'t Node>,
    /// The children still to come of each rule that has begun.
    open: Vec<std::slice::Iter<'t, Node>>,
}

impl<'t> Iterator for Walk<'t> {
    type Item = Step<'t>;

    fn next(&mut self) -> Option<Step<'t>> {
        let node = match self.root.take() {
            Some(root) => root,
            None => match self.open.last_mut()?.next() {
                Some(node) => node,
                None => {
                    self.open.pop();
                    return Some(Step::Close);
                }
            },
        };
        Some(match node {
            Node::Terminal(text) => Step::Token(text),
            Node::Branch(name, children) => {
                self.open.push(children.iter());
                Step::Open(name, children.len())
            }
        })
    }
}

impl Node {
    fn walk(&self) -> Walk<'_> {
        Walk { root: Some(self), open: Vec::new() }
    }

    /// Render the parse tree as a compact S-expression: a terminal is
    /// its text, a branch is `(rule child ...)`, with single-child
    /// branches collapsed so the operator structure is the visible
    /// shape.
    #[must_use]
    pub fn sexpr(&self) -> String {
        let mut out = String::new();
        // Whether each rule that has begun is written; a rule with one child
        // is not.
        let mut written: Vec<bool> = Vec::new();
        for step in self.walk() {
            // What is written after the root is inside it, behind a space.
            let space = if out.is_empty() { "" } else { " " };
            match step {
                Step::Token(text) => {
                    out.push_str(space);
                    out.push_str(text);
                }
                Step::Open(_, 1) => written.push(false),
                Step::Open(name, children) => {
                    out.push_str(space);
                    out.push('(');
                    out.push_str(name);
                    if children == 0 {
                        out.push(' ');
                    }
                    written.push(true);
                }
                Step::Close => {
                    if written.pop() == Some(true) {
                        out.push(')');
                    }
                }
            }
        }
        out
    }

    /// Builds a value from the tree: `token` makes one from a token's text,
    /// and `rule` one from a rule's name and the values of its children. The
    /// nodes are read from left to right, the children before the rule they
    /// belong to.
    ///
    /// ```
    /// let list = trex::Grammar::parse("list := <list> \",\" number | number").unwrap();
    /// let tree = list.parse_input(b"1, 2, 3").unwrap();
    /// let tokens = tree.fold(|_text| 1, |_rule, parts: Vec<usize>| parts.iter().sum());
    /// assert_eq!(tokens, 5);
    /// ```
    pub fn fold<T>(&self, mut token: impl FnMut(&str) -> T, mut rule: impl FnMut(&str, Vec<T>) -> T) -> T {
        let mut open: Vec<(&str, Vec<T>)> = Vec::new();
        for step in self.walk() {
            let value = match step {
                Step::Token(text) => token(text),
                Step::Open(name, children) => {
                    open.push((name, Vec::with_capacity(children)));
                    continue;
                }
                Step::Close => match open.pop() {
                    Some((name, children)) => rule(name, children),
                    None => break,
                },
            };
            match open.last_mut() {
                Some((_, children)) => children.push(value),
                None => return value,
            }
        }
        unreachable!("the last step of a walk ends the root")
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let Node::Branch(_, children) = self else { return };
        let mut rest = std::mem::take(children);
        while let Some(mut node) = rest.pop() {
            if let Node::Branch(_, children) = &mut node {
                rest.append(children);
            }
        }
    }
}

impl Clone for Node {
    fn clone(&self) -> Node {
        self.fold(|text| Node::Terminal(text.to_string()), |name, children| Node::Branch(name.to_string(), children))
    }
}

impl PartialEq for Node {
    fn eq(&self, other: &Node) -> bool {
        self.walk().eq(other.walk())
    }
}

impl Eq for Node {}

/// The tree on one line, as `Branch("sum", [Terminal("1"), ...])`.
impl fmt::Debug for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut is_first = true;
        for step in self.walk() {
            if !is_first && step != Step::Close {
                f.write_str(", ")?;
            }
            is_first = matches!(step, Step::Open(..));
            match step {
                Step::Token(text) => write!(f, "Terminal({text:?})")?,
                Step::Open(name, _) => write!(f, "Branch({name:?}, [")?,
                Step::Close => f.write_str("])")?,
            }
        }
        Ok(())
    }
}
