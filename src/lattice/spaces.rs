//! Readings over index spaces that are not a line, measured against the
//! line they are written on.
//!
//! A JSON text or an XML document is read as a tree: its nodes in document
//! order, each with its parent and its depth. The tree's index space is the
//! free forest algebra: two forests side by side make a forest, and a
//! context, a forest with one hole in it, takes a forest into its hole. A
//! reading of a tree keeps the tree's law when it is a morphism of forest
//! algebras: the reading of two forests side by side is the join of their
//! readings, and the reading of a forest in a context's hole is the
//! context's reading applied to the forest's.
//!
//! A path query is such a reading: the nodes whose path from the root is a
//! list of steps, each a name or any step. Its reading of a forest counts
//! the nodes it takes for each state the forest's parent can be in, and its
//! reading of a context carries, for each such state, that count and the
//! state the context's hole is entered in.
//!
//! The timing here keeps a path query's reading two ways and measures each
//! against a walk of the nodes that keeps nothing:
//! - [`Span`] over the nodes' line: the nodes in document order cut into
//!   runs, each run's reading the forests between the opening and closing
//!   brackets it leaves unmatched, kept in a [`Pyramid`].
//! - [`Context`] over heavy paths: the child with the most nodes below it
//!   continues its parent's path, and each path is a line of contexts, kept
//!   in a [`Pyramid`] of its own where it is long.
//!
//! It also measures [`Nesting`], a reading of a JSON text's bytes: the
//! brackets a span leaves open and the ones it closes, for each state a
//! reader can enter the span in, a [`Cut`] kept over the chunk grid, which
//! finds where a container ends and how deep a byte is without a parse.
//!
//! [`clusters`] keeps a path query's reading over a balanced clustering of
//! the tree, the tree's pyramid, and routes each question to the way this
//! run measured fastest.
//!
//! [`voxels`] measures the readings of a volume's boxes, [`meshes`] the
//! readings of a mesh's faces glued along shared vertices, and [`bags`] the
//! readings of a bag of records, whatever their order.

mod bags;
mod clusters;
mod meshes;
mod voxels;

use std::collections::HashMap;
use std::time::Instant;

use crate::lattice::{CHUNK, Cut, Monoid, Pyramid};
use crate::spill::Placement;

/// How many times each timing here is taken, the least kept:
/// `TREX_T470_TRIES`, or three.
fn tries() -> usize {
    match std::env::var("TREX_T470_TRIES") {
        Ok(text) => text.parse().expect("TREX_T470_TRIES is a count"),
        Err(std::env::VarError::NotPresent) => 3,
        Err(other) => panic!("TREX_T470_TRIES does not read: {other}"),
    }
}

/// The least of [`tries`] timings of `f` in milliseconds, and what its last
/// run gave.
fn best<T>(mut f: impl FnMut() -> T) -> (f64, T) {
    let mut least = f64::MAX;
    let mut last = None;
    for _try in 0..tries() {
        let clock = Instant::now();
        let got = f();
        least = least.min(clock.elapsed().as_secs_f64() * 1e3);
        last = Some(got);
    }
    (least, last.expect("a timing is taken at least once"))
}

/// A reader of a JSON text between strings.
const OUTSIDE: usize = 0;
/// A reader inside a string.
const INSIDE: usize = 1;
/// A reader inside a string, right after a backslash.
const ESCAPED: usize = 2;

/// What each byte does to a reader of a JSON text in each state: the state
/// it leaves the reader in, and whether it opens a container (1), closes one
/// (-1) or neither (0).
const STEPS: [[(u8, i8); 256]; 3] = steps();

/// The table in [`STEPS`].
const fn steps() -> [[(u8, i8); 256]; 3] {
    let mut table = [[(0u8, 0i8); 256]; 3];
    let mut byte = 0;
    while byte < 256 {
        table[OUTSIDE][byte] = match byte as u8 {
            b'"' => (INSIDE as u8, 0),
            b'{' | b'[' => (OUTSIDE as u8, 1),
            b'}' | b']' => (OUTSIDE as u8, -1),
            _other => (OUTSIDE as u8, 0),
        };
        table[INSIDE][byte] = match byte as u8 {
            b'"' => (OUTSIDE as u8, 0),
            b'\\' => (ESCAPED as u8, 0),
            _other => (INSIDE as u8, 0),
        };
        table[ESCAPED][byte] = (INSIDE as u8, 0);
        byte += 1;
    }
    table
}

/// One reader of a span of a JSON text: the state it is in, the closing
/// brackets it has read with no opening one before them, and the opening
/// ones with no closing one after them.
#[derive(Clone, Copy, Debug)]
struct Reader {
    state: usize,
    closes: u32,
    opens: u32,
}

impl Reader {
    /// A reader in `state` before its first byte.
    fn new(state: usize) -> Reader {
        Reader { state, closes: 0, opens: 0 }
    }

    /// Reads `byte`.
    fn read(&mut self, byte: u8) {
        let (state, bracket) = STEPS[self.state][usize::from(byte)];
        self.state = usize::from(state);
        match bracket {
            1 => self.opens += 1,
            -1 if self.opens > 0 => self.opens -= 1,
            -1 => self.closes += 1,
            _neither => {}
        }
    }
}

/// What a span of a JSON text does to the containers around it: for each
/// state a reader can enter the span in, the state the span leaves it in,
/// how many closing brackets outside strings are in the span with no opening
/// one before them in the span, and how many opening ones with no closing
/// one after them. The two counts are the span's element of the bicyclic
/// monoid, the syntactic monoid of balanced brackets, so two spans placed end
/// to end join by matching the first one's open brackets against the second
/// one's closing ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Nesting {
    exit: [u8; 3],
    closes: [u32; 3],
    opens: [u32; 3],
}

impl Monoid for Nesting {
    fn identity() -> Self {
        Nesting { exit: [OUTSIDE as u8, INSIDE as u8, ESCAPED as u8], closes: [0; 3], opens: [0; 3] }
    }

    fn join(&self, later: &Self) -> Self {
        let between = |entry: usize| usize::from(self.exit[entry]);
        Nesting {
            exit: std::array::from_fn(|entry| later.exit[between(entry)]),
            closes: std::array::from_fn(|entry| self.closes[entry] + later.closes[between(entry)].saturating_sub(self.opens[entry])),
            opens: std::array::from_fn(|entry| later.opens[between(entry)] + self.opens[entry].saturating_sub(later.closes[between(entry)])),
        }
    }
}

impl Cut for Nesting {
    fn of(bytes: &[u8]) -> Self {
        let mut outside = Reader::new(OUTSIDE);
        let mut inside = Reader::new(INSIDE);
        for &byte in bytes {
            outside.read(byte);
            inside.read(byte);
        }
        // A reader that enters right after a backslash is inside a string
        // from the second byte on, as one of the other two readers is unless
        // the first byte is a backslash, and the first byte opens and closes
        // nothing for any of the three.
        let escaped = match bytes.first() {
            None => Reader::new(ESCAPED),
            Some(b'"') => outside,
            Some(b'\\') => {
                let mut escaped = Reader::new(INSIDE);
                for &byte in &bytes[1..] {
                    escaped.read(byte);
                }
                escaped
            }
            Some(_other) => inside,
        };
        let readers = [outside, inside, escaped];
        Nesting { exit: readers.map(|reader| reader.state as u8), closes: readers.map(|reader| reader.closes), opens: readers.map(|reader| reader.opens) }
    }
}

/// How many containers are open before byte `at` of `bytes`, a JSON text
/// whose nestings `pyramid` keeps: the kept readings of the whole chunks
/// before `at` and the bytes of at most one chunk.
fn open_before(pyramid: &Pyramid<Nesting>, bytes: &[u8], at: usize) -> u32 {
    let whole = (at / CHUNK).min(pyramid.chunks());
    let read = pyramid.prefix(whole).join(&Nesting::of(&bytes[whole * CHUNK..at]));
    read.opens[OUTSIDE]
}

/// Where a reading of bytes for a container's close stopped.
enum Reached {
    /// Just past the closing bracket.
    Close(usize),
    /// The end of the bytes, with the reader's state and the containers
    /// still open.
    Open(usize, u32),
}

/// Reads `bytes` from `from` with a reader in `state` and `open` containers
/// open, until the last of them closes.
fn read_to_close(bytes: &[u8], from: usize, mut state: usize, mut open: u32) -> Reached {
    for (at, &byte) in bytes.iter().enumerate().skip(from) {
        let (next, bracket) = STEPS[state][usize::from(byte)];
        state = usize::from(next);
        match bracket {
            1 => open += 1,
            -1 => {
                open -= 1;
                if open == 0 {
                    return Reached::Close(at + 1);
                }
            }
            _neither => {}
        }
    }
    Reached::Open(state, open)
}

/// Where the container that opens at byte `open` of `bytes` ends, just past
/// its closing bracket, or `None` where it does not close. The rest of its
/// chunk is read; then each run of whole chunks the close cannot be in is
/// passed over by its kept reading, the longest such run first; and the
/// bytes of the chunk the close is in are read.
fn end_of(pyramid: &Pyramid<Nesting>, bytes: &[u8], open: usize) -> Option<usize> {
    let whole = pyramid.chunks();
    let mut chunk = open / CHUNK + 1;
    let first_end = (chunk * CHUNK).min(bytes.len());
    let (mut state, mut deeper) = match read_to_close(&bytes[..first_end], open + 1, OUTSIDE, 1) {
        Reached::Close(end) => return Some(end),
        Reached::Open(state, open) => (state, open),
    };
    if first_end == bytes.len() {
        return None;
    }
    // Every byte before chunk `chunk` is read or passed over, and the chunk
    // is a whole one.
    while chunk < whole {
        let passed = (0..pyramid.levels.len()).rev().find_map(|level| {
            if !chunk.is_multiple_of(1 << level) {
                return None;
            }
            let read = pyramid.levels[level].get(chunk >> level)?;
            (read.closes[state] < deeper).then_some((level, *read))
        });
        let Some((level, read)) = passed else {
            break;
        };
        deeper = deeper - read.closes[state] + read.opens[state];
        state = usize::from(read.exit[state]);
        chunk = ((chunk >> level) + 1) << level;
    }
    match read_to_close(bytes, chunk.min(whole) * CHUNK, state, deeper) {
        Reached::Close(end) => Some(end),
        Reached::Open(_state, _open) => None,
    }
}

/// The most states a path query's automaton has: one before each of up to
/// [`MOST_STEPS`] steps, one past the last, and the dead state.
const STATES: usize = 8;

/// The most steps a path query takes.
const MOST_STEPS: usize = STATES - 2;

/// A forest's reading under a path query: how many of its nodes the query
/// takes, for each state the forest's parent can be in.
type Forest = [u32; STATES];

/// A node as a path query reads it: for each state the node's parent can be
/// in, the node's own state, and which of those states the query takes the
/// node in, a bit each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Label {
    next: [u8; STATES],
    taken: u8,
}

impl Label {
    /// The node that takes no step, as a JSON text's root does: its state is
    /// its parent's, and the query never takes it.
    fn through() -> Label {
        Label { next: std::array::from_fn(|state| state as u8), taken: 0 }
    }

    /// A node of a query of `steps` steps whose name takes each step for which
    /// `takes` has a bit set.
    fn of(takes: u8, steps: usize) -> Label {
        let dead = (steps + 1) as u8;
        let next: [u8; STATES] = std::array::from_fn(|state| if state < steps && (takes >> state) & 1 == 1 { (state + 1) as u8 } else { dead });
        let taken = (0..STATES).filter(|&state| usize::from(next[state]) == steps).fold(0u8, |bits, state| bits | (1 << state));
        Label { next, taken }
    }

    /// The reading of the tree this node heads over `children`, the reading
    /// of the forest of its children.
    fn tree(&self, children: &Forest) -> Forest {
        std::array::from_fn(|state| u32::from((self.taken >> state) & 1) + children[usize::from(self.next[state])])
    }
}

/// A run of nodes in document order as a path query reads it: the forest at
/// the run's own level and the forest after each closing bracket in the run
/// with no opening one before it, and each node the run opens and does not
/// close, with the forest of its children in the run. Placed end to end, the
/// second run's closing brackets close the first one's open nodes, the
/// innermost first.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Span {
    /// The forest at the run's own level, then the forest after each
    /// closing bracket with no opening one in the run, each a level above
    /// the one before.
    levels: Vec<Forest>,
    /// Each node the run opens and does not close, the outermost first,
    /// with the forest of its children in the run.
    open: Vec<(Label, Forest)>,
}

impl Span {
    /// Adds `forest` to the forest that contains the run's last position.
    fn add(&mut self, forest: &Forest) {
        let into = match self.open.last_mut() {
            Some((_label, children)) => children,
            None => self.levels.last_mut().expect("a span keeps its own level"),
        };
        for (count, more) in into.iter_mut().zip(forest) {
            *count += more;
        }
    }

    /// Opens a node labeled `label`.
    fn open(&mut self, label: Label) {
        self.open.push((label, [0; STATES]));
    }

    /// Closes the innermost node open in the run, or goes a level above the
    /// run's own where no node is open in the run.
    fn close(&mut self) {
        match self.open.pop() {
            Some((label, children)) => {
                let tree = label.tree(&children);
                self.add(&tree);
            }
            None => self.levels.push([0; STATES]),
        }
    }

    /// The bytes the reading takes in memory, its lists' room included.
    fn size(&self) -> usize {
        size_of::<Span>() + self.levels.capacity() * size_of::<Forest>() + self.open.capacity() * size_of::<(Label, Forest)>()
    }
}

impl Monoid for Span {
    fn identity() -> Self {
        Span { levels: vec![[0; STATES]], open: Vec::new() }
    }

    fn join(&self, later: &Self) -> Self {
        let mut joined = self.clone();
        joined.add(&later.levels[0]);
        for forest in &later.levels[1..] {
            joined.close();
            joined.add(forest);
        }
        joined.open.extend_from_slice(&later.open);
        joined
    }
}

/// A context's reading under a path query: for each state its root's parent
/// can be in, how many of its nodes the query takes and the state its hole's
/// parent is in. The join takes the second context into the first one's
/// hole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Context {
    taken: [u32; STATES],
    hole: [u8; STATES],
}

impl Monoid for Context {
    fn identity() -> Self {
        Context { taken: [0; STATES], hole: std::array::from_fn(|state| state as u8) }
    }

    fn join(&self, inner: &Self) -> Self {
        Context {
            taken: std::array::from_fn(|state| self.taken[state] + inner.taken[usize::from(self.hole[state])]),
            hole: std::array::from_fn(|state| inner.hole[usize::from(self.hole[state])]),
        }
    }
}

/// What a node's name is to a path query.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Name {
    /// A JSON text's root, which takes no step.
    Through,
    /// A member's name, or an element's local name.
    Named(String),
    /// An item of an array, which only any step takes.
    Unnamed,
    /// A node no step takes: an XML attribute, text, comment, instruction or
    /// reference.
    Other,
}

/// The labels of `names` under the query of `steps`, each a name or `None`
/// for any step.
fn labels(names: &[Name], steps: &[Option<String>]) -> Vec<Label> {
    let any = steps.iter().enumerate().filter(|(_place, step)| step.is_none()).fold(0u8, |bits, (place, _step)| bits | (1 << place));
    names
        .iter()
        .map(|name| match name {
            Name::Through => Label::through(),
            Name::Other => Label::of(0, steps.len()),
            Name::Unnamed => Label::of(any, steps.len()),
            Name::Named(text) => {
                let named = steps.iter().enumerate().filter(|(_place, step)| step.as_deref() == Some(text.as_str())).fold(0u8, |bits, (place, _step)| bits | (1 << place));
                Label::of(any | named, steps.len())
            }
        })
        .collect()
}

/// Each node's name as a small number, one number for each different name,
/// and the names by their numbers: a reading of the tree's own a query can
/// read its labels from with no text compared.
struct NameIds {
    ids: Vec<u32>,
    names: Vec<Name>,
}

impl NameIds {
    /// The numbers of `names`, each name numbered where it first occurs.
    fn of(names: &[Name]) -> NameIds {
        let mut seen: HashMap<&Name, u32> = HashMap::new();
        let mut distinct = Vec::new();
        let ids = names
            .iter()
            .map(|name| {
                *seen.entry(name).or_insert_with(|| {
                    distinct.push(name.clone());
                    (distinct.len() - 1) as u32
                })
            })
            .collect();
        NameIds { ids, names: distinct }
    }

    /// The labels a query of `steps` gives the nodes: each different name's
    /// label read once, then each node's taken by its number.
    fn labels(&self, steps: &[Option<String>]) -> Vec<Label> {
        let table = labels(&self.names, steps);
        self.ids.iter().map(|&id| table[id as usize]).collect()
    }

    /// The bytes the numbers and the names take in memory.
    fn size(&self) -> usize {
        self.ids.capacity() * size_of::<u32>()
            + self.names.iter().map(|name| size_of::<Name>() + if let Name::Named(text) = name { text.capacity() } else { 0 }).sum::<usize>()
    }
}

/// A tree's shape: each node's depth and parent in document order, and where
/// each node's subtree ends, the first node after it that is not below it.
struct Tree {
    depth: Vec<u32>,
    parent: Vec<Option<usize>>,
    ends: Vec<usize>,
}

impl Tree {
    /// The tree of nodes of `depth` and `parent`, in document order.
    ///
    /// # Panics
    ///
    /// A node's parent is not the innermost node open before it, or its
    /// depth is not the count of nodes open before it.
    fn of(depth: Vec<u32>, parent: Vec<Option<usize>>) -> Tree {
        let count = depth.len();
        let mut ends = vec![count; count];
        let mut open: Vec<usize> = Vec::new();
        for node in 0..count {
            while let Some(&top) = open.last()
                && depth[top] >= depth[node]
            {
                ends[top] = node;
                open.pop();
            }
            assert_eq!(parent[node], open.last().copied(), "node {node}'s parent is the innermost node open before it");
            assert_eq!(depth[node] as usize, open.len(), "node {node}'s depth counts the nodes open before it");
            open.push(node);
        }
        Tree { depth, parent, ends }
    }

    /// How many nodes the tree has.
    fn len(&self) -> usize {
        self.depth.len()
    }
}

/// The tree of the JSON text `bytes`, each node's name, and each
/// container's bytes and depth.
fn json_tree(bytes: &[u8]) -> (Tree, Vec<Name>, Vec<(usize, usize, u32)>) {
    let doc = crate::json::parse_with(bytes, false, &Placement::Measured).expect("the fixture is a JSON text");
    let (mut depth, mut parent, mut names, mut containers) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for node in doc.nodes(bytes) {
        depth.push(node.depth());
        parent.push(node.parent());
        names.push(match (node.parent(), node.name()) {
            (None, _root) => Name::Through,
            (Some(_container), Some(name)) => Name::Named(name.into_owned()),
            (Some(_container), None) => Name::Unnamed,
        });
        if matches!(node.kind(), crate::json::Kind::Object | crate::json::Kind::Array) {
            containers.push((node.start(), node.end(), node.depth()));
        }
    }
    (Tree::of(depth, parent), names, containers)
}

/// The tree of the XML document `bytes`, and each node's name: an element's
/// local name, and no name a step takes for any other node.
fn xml_tree(bytes: &[u8]) -> (Tree, Vec<Name>) {
    let doc = crate::xml::parse_with(bytes, &Placement::Measured).expect("the fixture is an XML document");
    let (mut depth, mut parent, mut names) = (Vec::new(), Vec::new(), Vec::new());
    for node in doc.nodes(bytes) {
        depth.push(u32::try_from(node.depth()).expect("a fixture nests fewer than 2^32 levels"));
        parent.push(node.parent());
        names.push(match (node.kind(), node.name()) {
            (crate::xml::Kind::Element, Some(name)) => Name::Named(name.rsplit(':').next().expect("a split has a part").to_string()),
            (_kind, _name) => Name::Other,
        });
    }
    (Tree::of(depth, parent), names)
}

/// How many nodes of `tree` the query takes, read through `labels`: each
/// node's state read from its parent's, in document order.
fn walk(tree: &Tree, labels: &[Label], states: &mut Vec<u8>) -> u32 {
    states.clear();
    let mut taken = 0;
    for (parent, label) in tree.parent.iter().zip(labels) {
        let entry = parent.map_or(0, |parent| usize::from(states[parent]));
        states.push(label.next[entry]);
        taken += u32::from((label.taken >> entry) & 1);
    }
    taken
}

/// How many nodes of the subtree `node` heads the query takes, its parent in
/// state `entry`: each node's state read from its parent's.
fn walk_subtree(tree: &Tree, labels: &[Label], node: usize, entry: usize, states: &mut Vec<u8>) -> u32 {
    states.clear();
    let mut taken = 0;
    for below in node..tree.ends[node] {
        let at = if below == node { entry } else { usize::from(states[tree.parent[below].expect("a node below another has a parent") - node]) };
        let label = &labels[below];
        states.push(label.next[at]);
        taken += u32::from((label.taken >> at) & 1);
    }
    taken
}

/// The state the parent of `node` is in: the labels of its ancestors read
/// from the root down.
fn parent_state(tree: &Tree, labels: &[Label], node: usize, chain: &mut Vec<usize>) -> usize {
    chain.clear();
    let mut at = tree.parent[node];
    while let Some(parent) = at {
        chain.push(parent);
        at = tree.parent[parent];
    }
    chain.iter().rev().fold(0, |state, &ancestor| usize::from(labels[ancestor].next[state]))
}

/// The reading of nodes `from..to` of `tree`: before each node the closing
/// brackets of the nodes that end there, then the node's opening bracket.
fn events(tree: &Tree, labels: &[Label], from: usize, to: usize) -> Span {
    let mut span = Span::identity();
    for (node, &label) in (from..to).zip(&labels[from..to]) {
        if node > 0 {
            for _closed in 0..(tree.depth[node - 1] + 1 - tree.depth[node]) {
                span.close();
            }
        }
        span.open(label);
    }
    span
}

/// The pyramid of the readings of runs of `run` nodes of `tree`, the runs
/// read across the cores.
fn node_pyramid(tree: &Tree, labels: &[Label], run: usize) -> Pyramid<Span> {
    let mut first = vec![Span::identity(); tree.len().div_ceil(run)];
    // A plan counts its items in a u32, and past that the count only sizes how
    // the work is shared, so it stops there.
    let batch = first.len().min(u32::MAX as usize) as u32;
    let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut first, 1, |base, readings| {
        for (k, reading) in readings.iter_mut().enumerate() {
            let from = (base + k) * run;
            *reading = events(tree, labels, from, (from + run).min(tree.len()));
        }
    });
    Pyramid::over(first)
}

/// [`node_pyramid`] read on one core.
fn node_pyramid_one_core(tree: &Tree, labels: &[Label], run: usize) -> Pyramid<Span> {
    Pyramid::over((0..tree.len().div_ceil(run)).map(|k| events(tree, labels, k * run, ((k + 1) * run).min(tree.len()))).collect())
}

/// How many nodes the query takes, from the pyramid of its runs' readings:
/// the reading of every run, with the brackets that close the nodes still
/// open after the last node.
fn whole_by_span(tree: &Tree, pyramid: &Pyramid<Span>) -> u32 {
    let mut span = pyramid.run(0, pyramid.chunks());
    for _closed in 0..=tree.depth[tree.len() - 1] {
        span.close();
    }
    assert!(span.levels.len() == 1 && span.open.is_empty(), "a whole tree's reading is a forest");
    span.levels[0][0]
}

/// How many nodes of the subtree `node` heads the query takes, its parent in
/// state `entry`, from the pyramid of the readings of runs of `run` nodes:
/// the nodes before the first whole run inside the subtree and after the
/// last are read, and the whole runs between are joined from the pyramid.
fn subtree_by_span(tree: &Tree, labels: &[Label], pyramid: &Pyramid<Span>, run: usize, node: usize, entry: usize) -> u32 {
    let end = tree.ends[node];
    let mut span = Span::identity();
    span.open(labels[node]);
    let (lo, hi) = ((node + 1).div_ceil(run), end / run);
    span = if lo < hi {
        span.join(&events(tree, labels, node + 1, lo * run)).join(&pyramid.run(lo, hi)).join(&events(tree, labels, hi * run, end))
    } else {
        span.join(&events(tree, labels, node + 1, end))
    };
    for _closed in 0..(tree.depth[end - 1] + 1 - tree.depth[node]) {
        span.close();
    }
    span.levels[0][entry]
}

/// The bytes a pyramid of spans takes in memory, every reading's lists
/// included.
fn span_pyramid_size(pyramid: &Pyramid<Span>) -> usize {
    pyramid
        .levels
        .iter()
        .map(|level| size_of::<Vec<Span>>() + (level.capacity() - level.len()) * size_of::<Span>() + level.iter().map(Span::size).sum::<usize>())
        .sum()
}

/// The longest heavy path kept without a pyramid: its contexts are joined
/// when read.
const SHORT_PATH: usize = 16;

/// A tree's heavy paths: each node's child with the most nodes below it
/// continues the node's path, and its other children head paths of their
/// own, so a path from the root to any node crosses at most log2 of the
/// tree's size paths. It reads the shape only.
struct Layout {
    /// The nodes path by path, each path's top node first.
    order: Vec<u32>,
    /// Where each path starts in `order`, and the end of the last.
    starts: Vec<u32>,
    /// Each node's path.
    path_of: Vec<u32>,
    /// Each node's position in `order`.
    at: Vec<u32>,
}

impl Layout {
    /// The heavy paths of `tree`.
    fn of(tree: &Tree) -> Layout {
        let count = tree.len();
        let mut size = vec![1u32; count];
        for (node, parent) in tree.parent.iter().enumerate().rev() {
            if let Some(parent) = *parent {
                size[parent] += size[node];
            }
        }
        let mut heavy: Vec<Option<usize>> = vec![None; count];
        for (node, parent) in tree.parent.iter().enumerate() {
            if let Some(parent) = *parent
                && heavy[parent].is_none_or(|heaviest| size[node] > size[heaviest])
            {
                heavy[parent] = Some(node);
            }
        }
        let (mut order, mut starts, mut path_of, mut at) = (Vec::with_capacity(count), Vec::new(), vec![0u32; count], vec![0u32; count]);
        for head in (0..count).filter(|&node| tree.parent[node].is_none_or(|parent| heavy[parent] != Some(node))) {
            let path = starts.len() as u32;
            starts.push(order.len() as u32);
            let mut next = Some(head);
            while let Some(node) = next {
                path_of[node] = path;
                at[node] = order.len() as u32;
                order.push(node as u32);
                next = heavy[node];
            }
        }
        starts.push(order.len() as u32);
        Layout { order, starts, path_of, at }
    }

    /// How many paths there are.
    fn paths(&self) -> usize {
        self.starts.len() - 1
    }

    /// The bytes the layout takes in memory.
    fn size(&self) -> usize {
        (self.order.capacity() + self.starts.capacity() + self.path_of.capacity() + self.at.capacity()) * size_of::<u32>()
    }
}

/// A path query's reading kept over a tree's heavy paths: each node's
/// context, the node over the readings of its children that head paths of
/// their own with the hole where its path goes on, and a pyramid of each
/// long path's contexts.
struct HeavyPaths {
    /// Each node's context, in the layout's order.
    contexts: Vec<Context>,
    /// Each long path's pyramid, by the path's position in `long`.
    long: Vec<Pyramid<Context>>,
    /// For each path, its position in `long`, or `u32::MAX` for a short one.
    pyramid_of: Vec<u32>,
    /// The forest of the tree's roots.
    forest: Forest,
}

impl HeavyPaths {
    /// The reading `labels` gives over `layout`, the heavy paths of `tree`.
    /// The paths are read the last first, so each path's children that head
    /// paths of their own are read before it.
    fn over(tree: &Tree, layout: &Layout, labels: &[Label]) -> HeavyPaths {
        let mut lights = vec![[0u32; STATES]; tree.len()];
        let mut contexts = vec![Context::identity(); tree.len()];
        let mut pyramid_of = vec![u32::MAX; layout.paths()];
        let mut long = Vec::new();
        let mut forest = [0u32; STATES];
        for path in (0..layout.paths()).rev() {
            let (from, to) = (layout.starts[path] as usize, layout.starts[path + 1] as usize);
            for (context, &node) in contexts[from..to].iter_mut().zip(&layout.order[from..to]) {
                let (label, below) = (labels[node as usize], &lights[node as usize]);
                *context = Context { taken: std::array::from_fn(|state| u32::from((label.taken >> state) & 1) + below[usize::from(label.next[state])]), hole: label.next };
            }
            let reading = if to - from > SHORT_PATH {
                let pyramid = Pyramid::over(contexts[from..to].to_vec());
                let whole = pyramid.run(0, pyramid.chunks()).taken;
                pyramid_of[path] = long.len() as u32;
                long.push(pyramid);
                whole
            } else {
                contexts[from..to].iter().fold(Context::identity(), |joined, context| joined.join(context)).taken
            };
            let into = match tree.parent[layout.order[from] as usize] {
                Some(parent) => &mut lights[parent],
                None => &mut forest,
            };
            for (sum, more) in into.iter_mut().zip(reading) {
                *sum += more;
            }
        }
        HeavyPaths { contexts, long, pyramid_of, forest }
    }

    /// How many nodes the query takes.
    fn whole(&self) -> u32 {
        self.forest[0]
    }

    /// How many nodes of the subtree `node` heads the query takes, its parent
    /// in state `entry`: the join of the contexts from `node` to its path's
    /// end, from the path's pyramid where it has one.
    fn subtree(&self, layout: &Layout, node: usize, entry: usize) -> u32 {
        let path = layout.path_of[node] as usize;
        let (from, at, to) = (layout.starts[path] as usize, layout.at[node] as usize, layout.starts[path + 1] as usize);
        let joined = match self.pyramid_of[path] {
            u32::MAX => self.contexts[at..to].iter().fold(Context::identity(), |joined, context| joined.join(context)),
            long => self.long[long as usize].run(at - from, to - from),
        };
        joined.taken[entry]
    }

    /// The bytes the reading takes in memory.
    fn size(&self) -> usize {
        self.contexts.capacity() * size_of::<Context>() + self.long.iter().map(Pyramid::size).sum::<usize>() + self.pyramid_of.capacity() * size_of::<u32>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JSON text whose strings hold brackets, quotes and backslashes,
    /// escaped and not, about `len` bytes long.
    fn tricky_json(len: usize) -> Vec<u8> {
        let parts: [&str; 6] = [
            r#"{"a": "x[{\"}]\\", "b": [1, {"c": "]\\\\"}, [[]], "\\"], "d": {}}"#,
            r#"[[["deep", {"e": ["\"[", "}\\"]}]], {"f": {"g": {"h": null}}}]"#,
            r#"{"\\": "\"", "[": "]", "k": [true, false, null, -1.5e3]}"#,
            r#"[]"#,
            r#"{"s": "a long string with no brackets in it at all, only words and spaces"}"#,
            r#"[{"x": [{"y": [{"z": "\\\\\\\""}]}]}]"#,
        ];
        let mut text = String::from("[");
        let mut k = 0;
        while text.len() < len {
            if k > 0 {
                text.push(',');
            }
            text.push_str(parts[k % parts.len()]);
            k += 1;
        }
        text.push(']');
        text.into_bytes()
    }

    /// The reading of a JSON text split anywhere joins back to the reading of
    /// the whole, from every state a reader can enter in, and the identity
    /// and associativity laws are true.
    #[test]
    fn a_nesting_keeps_the_cut_law() {
        let bytes = tricky_json(3 * CHUNK);
        for a in (0..bytes.len()).step_by(7) {
            for b in [a, a + 1, a + 2, a + 13, a + 500, bytes.len()] {
                let b = b.min(bytes.len());
                assert_eq!(Nesting::of(&bytes[..b]), Nesting::of(&bytes[..a]).join(&Nesting::of(&bytes[a..b])), "{a}..{b}");
            }
        }
        let (x, y, z) = (Nesting::of(&bytes[..100]), Nesting::of(&bytes[100..3000]), Nesting::of(&bytes[3000..]));
        assert_eq!(Nesting::identity().join(&x), x);
        assert_eq!(x.join(&Nesting::identity()), x);
        assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)));
        for byte in 0..=255u8 {
            assert_eq!(Nesting::of(&[byte]).join(&Nesting::of(b"\\\"")), Nesting::of(&[byte, b'\\', b'"']), "{byte}");
        }
    }

    /// Where every container ends and how many are open before it, found
    /// from the pyramid of nestings, are what the JSON reader gives, in a
    /// text of many chunks whose containers cross chunk edges.
    #[test]
    fn containers_found_from_the_nesting_pyramid_are_the_readers() {
        for len in [10, 3000, 5 * CHUNK + 77, 40 * CHUNK] {
            let bytes = tricky_json(len);
            let (_tree, _names, containers) = json_tree(&bytes);
            let pyramid = Pyramid::<Nesting>::of(&bytes);
            for &(start, end, depth) in &containers {
                assert_eq!(end_of(&pyramid, &bytes, start), Some(end), "{len}: the container at {start}");
                assert_eq!(open_before(&pyramid, &bytes, start), depth, "{len}: the depth at {start}");
            }
        }
        let deep: Vec<u8> = [vec![b'['; 3 * CHUNK], vec![b']'; 3 * CHUNK]].concat();
        let pyramid = Pyramid::<Nesting>::of(&deep);
        for start in [0, 1, CHUNK - 1, CHUNK, 2 * CHUNK + 5, 3 * CHUNK - 1] {
            assert_eq!(end_of(&pyramid, &deep, start), Some(6 * CHUNK - start), "the array at {start}");
            assert_eq!(open_before(&pyramid, &deep, start) as usize, start);
        }
        assert_eq!(end_of(&Pyramid::<Nesting>::of(b"[[]"), b"[[]", 0), None, "an array that does not close");
    }

    /// A tree of `count` nodes from `seed`: depths by a walk that goes down
    /// one level or up any number, and labels of every kind.
    fn random_tree(count: usize, seed: u64) -> (Tree, Vec<Label>) {
        let mut state = seed;
        let mut next = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            state >> 33
        };
        let (mut depth, mut parent, mut open): (Vec<u32>, Vec<Option<usize>>, Vec<usize>) = (Vec::new(), Vec::new(), Vec::new());
        for node in 0..count {
            let up = if open.is_empty() { 0 } else { (next() % 3) as usize % (open.len() + 1) };
            if node > 0 && next().is_multiple_of(2) {
                open.truncate(open.len().saturating_sub(up.max(1)));
            }
            depth.push(open.len() as u32);
            parent.push(open.last().copied());
            open.push(node);
        }
        let tree = Tree::of(depth, parent);
        let labels = (0..count).map(|_node| Label::of((next() & 0x3f) as u8, 4)).collect();
        (tree, labels)
    }

    /// A run's reading split anywhere joins back to the reading of the whole
    /// run, and the identity and associativity laws are true, for spans and
    /// for contexts.
    #[test]
    fn spans_and_contexts_keep_the_monoid_laws() {
        let (tree, labels) = random_tree(400, 5);
        let whole = events(&tree, &labels, 0, tree.len());
        for a in 0..=tree.len() {
            assert_eq!(events(&tree, &labels, 0, a).join(&events(&tree, &labels, a, tree.len())), whole, "split at {a}");
        }
        let (x, y, z) = (events(&tree, &labels, 0, 77), events(&tree, &labels, 77, 300), events(&tree, &labels, 300, 400));
        assert_eq!(Span::identity().join(&x), x);
        assert_eq!(x.join(&Span::identity()), x);
        assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)));
        let contexts: Vec<Context> = labels.iter().zip(1..).map(|(label, k)| Context { taken: std::array::from_fn(|state| (k * (state as u32 + 1)) % 5), hole: label.next }).collect();
        for window in contexts.windows(3) {
            let (a, b, c) = (window[0], window[1], window[2]);
            assert_eq!(a.join(&b).join(&c), a.join(&b.join(&c)));
            assert_eq!(Context::identity().join(&a), a);
            assert_eq!(a.join(&Context::identity()), a);
        }
    }

    /// The query `steps` written as text, as a timing list writes it.
    fn steps(text: &str) -> Vec<Option<String>> {
        text.trim_start_matches('/').split('/').map(|step| (step != "*").then(|| step.to_string())).collect()
    }

    /// Every way of keeping a path query's reading gives the nodes the query
    /// takes as counted by hand, over a JSON text and an XML document, and the
    /// three take the same nodes under every node.
    #[test]
    fn every_reading_of_a_path_query_takes_the_nodes_counted_by_hand() {
        let json = br#"{"artists": [{"name": "A", "albums": [{"title": "x"}, {"title": "y"}]}, {"name": "B", "albums": []}], "name": "top"}"#;
        let xml = br#"<r><a><b/><b>t</b></a><a x="1"><b/></a><!-- c --></r>"#;
        let (json_tree, json_names, _containers) = json_tree(json);
        let (xml_tree, xml_names) = xml_tree(xml);
        let cases: [(&Tree, &[Name], &str, u32); 9] = [
            (&json_tree, &json_names, "/artists/*/albums/*/title", 2),
            (&json_tree, &json_names, "/*/*/name", 2),
            (&json_tree, &json_names, "/name", 1),
            (&json_tree, &json_names, "/*", 2),
            (&json_tree, &json_names, "/artists/*/albums", 2),
            (&xml_tree, &xml_names, "/r/a/b", 3),
            (&xml_tree, &xml_names, "/r/*", 2),
            (&xml_tree, &xml_names, "/*/a", 2),
            (&xml_tree, &xml_names, "/r/a/b/c", 0),
        ];
        let (mut states, mut chain) = (Vec::new(), Vec::new());
        for (tree, names, query, want) in cases {
            let labels = labels(names, &steps(query));
            assert_eq!(walk(tree, &labels, &mut states), want, "{query}: the walk");
            let layout = Layout::of(tree);
            let heavy = HeavyPaths::over(tree, &layout, &labels);
            assert_eq!(heavy.whole(), want, "{query}: the heavy paths");
            for run in [1, 2, 3, 64] {
                let pyramid = node_pyramid(tree, &labels, run);
                assert_eq!(whole_by_span(tree, &pyramid), want, "{query}: runs of {run}");
                assert_eq!(node_pyramid_one_core(tree, &labels, run).levels, pyramid.levels, "{query}: runs of {run} on one core");
                for node in 0..tree.len() {
                    let entry = parent_state(tree, &labels, node, &mut chain);
                    let walked = walk_subtree(tree, &labels, node, entry, &mut states);
                    assert_eq!(subtree_by_span(tree, &labels, &pyramid, run, node, entry), walked, "{query}: under node {node}, runs of {run}");
                    assert_eq!(heavy.subtree(&layout, node, entry), walked, "{query}: under node {node}, heavy paths");
                }
            }
        }
    }

    /// Over random trees with long heavy paths and short ones, the kept
    /// readings give the walk's count under every node.
    #[test]
    fn kept_readings_of_random_trees_count_as_the_walk_does() {
        for seed in 0..6 {
            let (tree, labels) = random_tree(3000, seed);
            let (mut states, mut chain) = (Vec::new(), Vec::new());
            let want = walk(&tree, &labels, &mut states);
            let layout = Layout::of(&tree);
            let heavy = HeavyPaths::over(&tree, &layout, &labels);
            assert_eq!(heavy.whole(), want);
            let pyramid = node_pyramid(&tree, &labels, 37);
            assert_eq!(whole_by_span(&tree, &pyramid), want);
            for node in (0..tree.len()).step_by(7) {
                let entry = parent_state(&tree, &labels, node, &mut chain);
                let walked = walk_subtree(&tree, &labels, node, entry, &mut states);
                assert_eq!(subtree_by_span(&tree, &labels, &pyramid, 37, node, entry), walked, "seed {seed}, node {node}");
                assert_eq!(heavy.subtree(&layout, node, entry), walked, "seed {seed}, node {node}");
            }
        }
    }

    /// The round a timing runner is in, which turns the order the ways are
    /// timed in; 0 outside a runner.
    fn round() -> usize {
        match std::env::var("TREX_ROUND") {
            Ok(text) => text.parse().expect("TREX_ROUND is a count"),
            Err(std::env::VarError::NotPresent) => 0,
            Err(other) => panic!("TREX_ROUND does not read: {other}"),
        }
    }

    /// The ways a path query's reading is timed, in the order a round turns.
    #[derive(Clone, Copy)]
    enum Way {
        Walk,
        Runs,
        RunsOneCore,
        Heavy,
    }

    /// Where each way of keeping a path query's reading spends its time over
    /// the fixtures and queries the list `TREX_T470_TREES` names, one per line
    /// (fixture, `json` or `xml`, steps from the root with `*` for any step),
    /// and what each keeps: the parse; the labels; a walk of the nodes; the
    /// pyramid of runs of nodes, across the cores and on one core, at three
    /// run lengths; the heavy paths' layout and readings; and a thousand
    /// subtrees read each way. For a JSON text it also times the nesting
    /// pyramid of its bytes and every container's end and depth read from
    /// it. It prints the answers for tools/json_oracle.py and
    /// tools/xml_oracle.py to check, and asserts that every way gives the same
    /// answer.
    #[test]
    #[ignore = "a timing over the fixtures TREX_T470_TREES lists"]
    fn where_tree_readings_spend_their_time() {
        let list = std::env::var("TREX_T470_TREES").expect("TREX_T470_TREES names the list of fixtures and queries");
        let text = std::fs::read_to_string(&list).expect("the list reads");
        let lines: Vec<(&str, &str, &str)> = text
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
            .map(|line| {
                let parts: Vec<&str> = line.split('\t').collect();
                assert_eq!(parts.len(), 3, "a fixture, a format and a query: {line}");
                (parts[0], parts[1], parts[2])
            })
            .collect();
        let turn = round();
        let mut fixtures: Vec<&str> = lines.iter().map(|&(fixture, _format, _query)| fixture).collect();
        fixtures.dedup();
        for fixture in fixtures {
            let name = std::path::Path::new(fixture).file_stem().expect("a fixture has a name").to_string_lossy().to_string();
            let bytes = std::fs::read(fixture).expect("the fixture reads");
            let format = lines.iter().find(|&&(at, _format, _query)| at == fixture).map(|&(_at, format, _query)| format).expect("the fixture is listed");
            let (parse_ms, (tree, names, containers)) = match format {
                "json" => best(|| json_tree(&bytes)),
                "xml" => best(|| {
                    let (tree, names) = xml_tree(&bytes);
                    (tree, names, Vec::new())
                }),
                other => panic!("no format {other}"),
            };
            let deepest = tree.depth.iter().copied().fold(0, u32::max);
            println!("fixture\t{name}\t{} bytes\t{} nodes\tdeepest {deepest}\t{} containers", bytes.len(), tree.len(), containers.len());
            println!("arm\t{name}|parse\t{parse_ms:.3}");
            // The id an oracle knows a node by: its position among the values of
            // a JSON text, or among the elements of an XML document.
            let ids: Vec<Option<usize>> = if format == "xml" {
                let mut elements = 0..;
                names.iter().map(|name| matches!(name, Name::Named(_text)).then(|| elements.next().expect("an endless count"))).collect()
            } else {
                (0..tree.len()).map(Some).collect()
            };
            if format == "json" {
                let (nesting_ms, nesting) = best(|| Pyramid::<Nesting>::of(&bytes));
                let (feeds_ms, _feeds) = best(|| Pyramid::<crate::lattice::Feeds>::of(&bytes));
                let (present_ms, _present) = best(|| Pyramid::<crate::lattice::Present>::of(&bytes));
                let (ends_ms, ends) = best(|| containers.iter().map(|&(start, _end, _depth)| end_of(&nesting, &bytes, start)).collect::<Vec<_>>());
                let (depths_ms, depths) = best(|| containers.iter().map(|&(start, _end, _depth)| open_before(&nesting, &bytes, start)).collect::<Vec<_>>());
                for ((&(start, end, depth), found), open) in containers.iter().zip(&ends).zip(&depths) {
                    assert_eq!((*found, *open), (Some(end), depth), "{name}: the container at {start}");
                }
                println!("arm\t{name}|nesting\t{nesting_ms:.3}");
                println!("arm\t{name}|feeds\t{feeds_ms:.3}");
                println!("arm\t{name}|present\t{present_ms:.3}");
                println!("arm\t{name}|container_ends\t{ends_ms:.3}");
                println!("arm\t{name}|container_depths\t{depths_ms:.3}");
                println!("size\t{name}|nesting_bytes\t{}", nesting.size());
                let stride = containers.len().div_ceil(2000).max(1);
                for &(start, end, depth) in containers.iter().step_by(stride) {
                    println!("container\t{fixture}\t{start}\t{end}\t{depth}");
                }
            }
            let (layout_ms, layout) = best(|| Layout::of(&tree));
            println!("arm\t{name}|heavy_layout\t{layout_ms:.3}");
            println!("size\t{name}|heavy_layout_bytes\t{}\t{} paths", layout.size(), layout.paths());
            let (numbers_ms, numbers) = best(|| NameIds::of(&names));
            println!("arm\t{name}|name_numbers\t{numbers_ms:.3}");
            println!("size\t{name}|name_numbers_bytes\t{}\t{} names", numbers.size(), numbers.names.len());
            let sample: Vec<usize> = {
                let wide: Vec<usize> = (0..tree.len()).filter(|&node| tree.ends[node] - node >= 8).collect();
                let stride = wide.len().div_ceil(1000).max(1);
                wide.into_iter().step_by(stride).collect()
            };
            for (place, &(_at, _format, query)) in lines.iter().enumerate().filter(|(_place, line)| line.0 == fixture) {
                let label = format!("{name}|q{place}");
                let steps = {
                    let steps: Vec<Option<String>> = query.trim_start_matches('/').split('/').map(|step| (step != "*").then(|| step.to_string())).collect();
                    assert!(steps.len() <= MOST_STEPS, "{query} takes more than {MOST_STEPS} steps");
                    steps
                };
                let (labels_ms, labels) = best(|| labels(&names, &steps));
                println!("arm\t{label}|labels\t{labels_ms:.3}");
                let (by_numbers_ms, by_numbers) = best(|| numbers.labels(&steps));
                assert_eq!(by_numbers, labels, "{label}: the labels read by the names' numbers");
                println!("arm\t{label}|labels_by_numbers\t{by_numbers_ms:.3}");
                let mut states = Vec::with_capacity(tree.len());
                let mut chain = Vec::new();
                let mut ways = [Way::Walk, Way::Runs, Way::RunsOneCore, Way::Heavy];
                let ahead = turn % ways.len();
                ways.rotate_left(ahead);
                let mut answers = Vec::new();
                for way in ways {
                    match way {
                        Way::Walk => {
                            let (ms, taken) = best(|| walk(&tree, &labels, &mut states));
                            println!("arm\t{label}|walk\t{ms:.3}");
                            answers.push(taken);
                        }
                        Way::Runs => {
                            for run in [64, 256, 1024] {
                                let (ms, pyramid) = best(|| node_pyramid(&tree, &labels, run));
                                println!("arm\t{label}|runs_{run}\t{ms:.3}");
                                println!("size\t{label}|runs_{run}_bytes\t{}", span_pyramid_size(&pyramid));
                                answers.push(whole_by_span(&tree, &pyramid));
                            }
                        }
                        Way::RunsOneCore => {
                            let (ms, pyramid) = best(|| node_pyramid_one_core(&tree, &labels, 256));
                            println!("arm\t{label}|runs_256_one_core\t{ms:.3}");
                            answers.push(whole_by_span(&tree, &pyramid));
                        }
                        Way::Heavy => {
                            let (ms, heavy) = best(|| HeavyPaths::over(&tree, &layout, &labels));
                            println!("arm\t{label}|heavy\t{ms:.3}");
                            println!("size\t{label}|heavy_bytes\t{}", heavy.size());
                            answers.push(heavy.whole());
                        }
                    }
                }
                assert!(answers.windows(2).all(|pair| pair[0] == pair[1]), "{label}: every way takes the same nodes: {answers:?}");
                println!("answer\t{fixture}\t{query}\t{}", answers[0]);
                let entries: Vec<usize> = sample.iter().map(|&node| parent_state(&tree, &labels, node, &mut chain)).collect();
                let pyramid = node_pyramid(&tree, &labels, 256);
                let heavy = HeavyPaths::over(&tree, &layout, &labels);
                let (walk_ms, walked) = best(|| sample.iter().zip(&entries).map(|(&node, &entry)| walk_subtree(&tree, &labels, node, entry, &mut states)).collect::<Vec<_>>());
                let (runs_ms, by_runs) = best(|| sample.iter().zip(&entries).map(|(&node, &entry)| subtree_by_span(&tree, &labels, &pyramid, 256, node, entry)).collect::<Vec<_>>());
                let (heavy_ms, by_heavy) = best(|| sample.iter().zip(&entries).map(|(&node, &entry)| heavy.subtree(&layout, node, entry)).collect::<Vec<_>>());
                assert_eq!(by_runs, walked, "{label}: the subtrees by runs");
                assert_eq!(by_heavy, walked, "{label}: the subtrees by heavy paths");
                println!("arm\t{label}|subtrees_walk\t{walk_ms:.3}");
                println!("arm\t{label}|subtrees_runs\t{runs_ms:.3}");
                println!("arm\t{label}|subtrees_heavy\t{heavy_ms:.3}");
                println!("subtrees\t{label}\t{} subtrees\t{} nodes under them", sample.len(), sample.iter().map(|&node| tree.ends[node] - node).sum::<usize>());
                for (&node, count) in sample.iter().zip(&walked) {
                    if let Some(id) = ids[node] {
                        println!("subtree\t{fixture}\t{query}\t{id}\t{count}");
                    }
                }
            }
        }
    }
}
