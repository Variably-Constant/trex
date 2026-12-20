//! A balanced clustering of a forest kept as the tree's pyramid, after the
//! dynamic membership algorithm of Amarilli, Barloy, Jachiet and Paperman
//! (MFCS 2025, arXiv 2504.17536).
//!
//! A cluster is a set of at most `k` nodes, connected by first-child and
//! next-sibling links, with at most one border node, a node with a child
//! outside the cluster: a small forest, or a small context whose hole is its
//! border node's last child. The clusters of a forest are the nodes of a
//! smaller one, a cluster the child of the cluster holding its roots'
//! parent, which is clustered in turn, level by level, to one node. One
//! depth-first pass, each node trying its first child's cluster and then its
//! next sibling's, makes a saturated clustering, where no two clusters can
//! merge, and a saturated clustering of n nodes has O(n/k) clusters.
//!
//! A path query reads a cluster as a forest or a context, and those readings
//! label the level above, so the top holds the whole forest's. The paper
//! keeps them under relabels by tabulating the small forests of a finite
//! algebra; here a cluster is read again, at most `k` nodes, one cluster a
//! level. A subtree reads one cluster a level for the state its root is
//! entered in and one for its children, so its cost does not grow with its
//! depth or its size. Leaves come and go with no new cluster: an inserted
//! leaf joins its previous sibling's cluster or its parent's, and a cluster a
//! deleted leaf empties leaves the level above with it.

use super::{Context, Forest, Label, STATES};
use crate::lattice::Monoid;

/// No node.
const NONE: u32 = u32::MAX;

/// A forest's shape: each node's parent, first and last child, and previous
/// and next sibling, [`NONE`] where it has none, and the forest's first and
/// last root.
#[derive(Clone, Debug)]
struct Shape {
    parent: Vec<u32>,
    first: Vec<u32>,
    last: Vec<u32>,
    prev: Vec<u32>,
    next: Vec<u32>,
    head: u32,
    tail: u32,
}

impl Shape {
    /// A shape of no nodes.
    fn new() -> Shape {
        Shape { parent: Vec::new(), first: Vec::new(), last: Vec::new(), prev: Vec::new(), next: Vec::new(), head: NONE, tail: NONE }
    }

    /// The shape of nodes in document order, each with its parent.
    fn of(parents: impl Iterator<Item = u32>) -> Shape {
        let mut shape = Shape::new();
        for parent in parents {
            let node = shape.push();
            let after = if parent == NONE { shape.tail } else { shape.last[parent as usize] };
            shape.attach(node, parent, after);
        }
        shape
    }

    /// How many nodes the shape has made, deleted ones among them.
    fn len(&self) -> usize {
        self.parent.len()
    }

    /// A new node, in no place yet.
    fn push(&mut self) -> u32 {
        for links in [&mut self.parent, &mut self.first, &mut self.last, &mut self.prev, &mut self.next] {
            links.push(NONE);
        }
        (self.parent.len() - 1) as u32
    }

    /// Places `node` under `parent`, or among the roots where `parent` is
    /// [`NONE`], right after `after`, or first where `after` is [`NONE`].
    fn attach(&mut self, node: u32, parent: u32, after: u32) {
        let before = if after != NONE {
            self.next[after as usize]
        } else if parent != NONE {
            self.first[parent as usize]
        } else {
            self.head
        };
        let at = node as usize;
        self.parent[at] = parent;
        self.prev[at] = after;
        self.next[at] = before;
        if after != NONE {
            self.next[after as usize] = node;
        } else if parent != NONE {
            self.first[parent as usize] = node;
        } else {
            self.head = node;
        }
        if before != NONE {
            self.prev[before as usize] = node;
        } else if parent != NONE {
            self.last[parent as usize] = node;
        } else {
            self.tail = node;
        }
    }

    /// Takes `node` out of its place.
    fn detach(&mut self, node: u32) {
        let at = node as usize;
        let (parent, prev, next) = (self.parent[at], self.prev[at], self.next[at]);
        if prev != NONE {
            self.next[prev as usize] = next;
        } else if parent != NONE {
            self.first[parent as usize] = next;
        } else {
            self.head = next;
        }
        if next != NONE {
            self.prev[next as usize] = prev;
        } else if parent != NONE {
            self.last[parent as usize] = prev;
        } else {
            self.tail = prev;
        }
        self.parent[at] = NONE;
        self.prev[at] = NONE;
        self.next[at] = NONE;
    }

    /// The nodes from `first` and its later siblings down, in document order.
    fn preorder_from(&self, first: u32) -> Vec<u32> {
        let mut order = Vec::new();
        let mut ahead = vec![first];
        while let Some(node) = ahead.pop() {
            if node == NONE {
                continue;
            }
            order.push(node);
            ahead.push(self.next[node as usize]);
            ahead.push(self.first[node as usize]);
        }
        order
    }

    /// The bytes the links take.
    fn bytes(&self) -> usize {
        5 * self.parent.capacity() * size_of::<u32>()
    }
}

/// How many nodes the query `labels` reads takes in `shape`, each node's
/// state read from its parent's, every node walked.
fn walk_shape(shape: &Shape, labels: &[Label]) -> u32 {
    let mut taken = 0;
    let mut ahead = vec![(shape.head, 0u8)];
    while let Some((node, entry)) = ahead.pop() {
        if node == NONE {
            continue;
        }
        let label = &labels[node as usize];
        taken += u32::from((label.taken >> entry) & 1);
        ahead.push((shape.next[node as usize], entry));
        ahead.push((shape.first[node as usize], label.next[usize::from(entry)]));
    }
    taken
}

/// A query's reading of a forest, or of a context, a forest with one hole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Val {
    Forest(Forest),
    Context(Context),
}

impl Val {
    /// The reading of no nodes.
    const NOTHING: Val = Val::Forest([0; STATES]);

    /// The reading of the hole alone.
    fn hole() -> Val {
        Val::Context(Context::identity())
    }

    /// This reading and `later`'s side by side. Siblings share their
    /// parent's state, so their counts add, and at most one of the two holds
    /// the hole.
    fn beside(self, later: Val) -> Val {
        match (self, later) {
            (Val::Forest(a), Val::Forest(b)) => Val::Forest(std::array::from_fn(|state| a[state] + b[state])),
            (Val::Forest(forest), Val::Context(context)) | (Val::Context(context), Val::Forest(forest)) => {
                Val::Context(Context { taken: std::array::from_fn(|state| context.taken[state] + forest[state]), hole: context.hole })
            }
            (Val::Context(_one), Val::Context(_other)) => unreachable!("a cluster holds one hole"),
        }
    }

    /// The counts of a reading with no hole.
    fn forest(self) -> Forest {
        match self {
            Val::Forest(forest) => forest,
            Val::Context(_context) => unreachable!("a reading with its hole filled is a forest"),
        }
    }
}

/// `context`'s reading with `inner` in its hole.
fn plug(context: &Context, inner: Val) -> Val {
    match inner {
        Val::Forest(forest) => Val::Forest(std::array::from_fn(|state| context.taken[state] + forest[usize::from(context.hole[state])])),
        Val::Context(below) => Val::Context(context.join(&below)),
    }
}

/// The context a node labeled `label` reads as: the node over its children,
/// its hole where they go.
fn context_of(label: &Label) -> Context {
    Context { taken: std::array::from_fn(|state| u32::from((label.taken >> state) & 1)), hole: label.next }
}

/// A level's labels: the first level's nodes' labels, or the readings of
/// the clusters of the level below.
#[derive(Clone, Copy)]
enum Labels<'a> {
    Nodes(&'a [Label]),
    Clusters(&'a [Val]),
}

impl Labels<'_> {
    /// The label of `node`.
    fn of(&self, node: u32) -> Val {
        match self {
            Labels::Nodes(labels) => Val::Context(context_of(&labels[node as usize])),
            Labels::Clusters(readings) => readings[node as usize],
        }
    }
}

/// One level's clustering: the level's forest, each node's cluster and its
/// place there, and each cluster's nodes in document order, the place after
/// each node's last descendant in the cluster, and its border node.
#[derive(Clone, Debug)]
struct Level {
    shape: Shape,
    cluster: Vec<u32>,
    slot: Vec<u32>,
    members: Vec<Vec<u32>>,
    ends: Vec<Vec<u32>>,
    border: Vec<u32>,
}

impl Level {
    /// A saturated clustering of `shape` in clusters of at most `k` nodes,
    /// and the forest of its clusters.
    fn of(shape: Shape, k: usize) -> (Level, Shape) {
        let count = shape.len();
        let order = shape.preorder_from(shape.head);
        let mut size = vec![1usize; count];
        let mut bordered: Vec<bool> = (0..count).map(|node| shape.first[node] != NONE).collect();
        let mut missing: Vec<bool> = (0..count).map(|node| shape.next[node] != NONE).collect();
        let (mut with_child, mut with_next) = (vec![false; count], vec![false; count]);
        for &node in order.iter().rev() {
            let at = node as usize;
            let child = shape.first[at];
            if child != NONE {
                let c = child as usize;
                // The node's cluster is the node alone here. It takes in its first child's
                // where that leaves one border node at most: the child's cluster has none,
                // or holds every child, which ends the node's own border.
                if size[c] < k && (!bordered[c] || !missing[c]) {
                    with_child[at] = true;
                    bordered[at] = bordered[c] || missing[c];
                    size[at] += size[c];
                }
            }
            let sibling = shape.next[at];
            if sibling != NONE {
                let s = sibling as usize;
                if size[at] + size[s] <= k && !(bordered[at] && bordered[s]) {
                    with_next[at] = true;
                    bordered[at] = bordered[at] || bordered[s];
                    missing[at] = missing[s];
                    size[at] += size[s];
                }
            }
        }
        let (mut cluster, mut slot) = (vec![NONE; count], vec![NONE; count]);
        let mut members: Vec<Vec<u32>> = Vec::new();
        for &node in &order {
            let at = node as usize;
            let (prev, parent) = (shape.prev[at], shape.parent[at]);
            let id = if prev != NONE && with_next[prev as usize] {
                cluster[prev as usize]
            } else if parent != NONE && shape.first[parent as usize] == node && with_child[parent as usize] {
                cluster[parent as usize]
            } else {
                members.push(Vec::new());
                (members.len() - 1) as u32
            };
            cluster[at] = id;
            slot[at] = members[id as usize].len() as u32;
            members[id as usize].push(node);
        }
        let mut level = Level { shape, cluster, slot, members, ends: Vec::new(), border: Vec::new() };
        level.ends = (0..level.members.len()).map(|c| level.ends_of(c)).collect();
        level.border = (0..level.members.len()).map(|c| level.border_of(c)).collect();
        let mut above = Shape::new();
        for c in 0..level.members.len() {
            let node = above.push();
            let parent = level.shape.parent[level.members[c][0] as usize];
            let parent = if parent == NONE { NONE } else { level.cluster[parent as usize] };
            let after = if parent == NONE { above.tail } else { above.last[parent as usize] };
            above.attach(node, parent, after);
        }
        (level, above)
    }

    /// For each place in cluster `c`, the place after the node's last
    /// descendant in the cluster: the cluster's nodes are in document order,
    /// so a node's descendants there follow it.
    fn ends_of(&self, c: usize) -> Vec<u32> {
        let members = &self.members[c];
        let mut ends = vec![members.len() as u32; members.len()];
        let mut open: Vec<usize> = Vec::new();
        for (place, &node) in members.iter().enumerate() {
            let parent = self.shape.parent[node as usize];
            while let Some(&top) = open.last() {
                if members[top] == parent {
                    break;
                }
                ends[top] = place as u32;
                open.pop();
            }
            open.push(place);
        }
        ends
    }

    /// The border node of cluster `c`, its node with a child outside it, or
    /// [`NONE`]. A node's children in its cluster come first, so a node with
    /// a child outside has its last child outside.
    fn border_of(&self, c: usize) -> u32 {
        for &node in &self.members[c] {
            let last = self.shape.last[node as usize];
            if last != NONE && self.cluster[last as usize] != c as u32 {
                return node;
            }
        }
        NONE
    }

    /// The reading of the nodes at places `from..to` of cluster `c`: each node
    /// over the readings of its children among them, the hole beside the
    /// children of the cluster's border node, and the readings of the nodes
    /// whose parents are not among them side by side.
    fn read(&self, labels: Labels<'_>, c: usize, (from, to): (usize, usize), below: &mut Vec<Val>) -> Val {
        let members = &self.members[c];
        below.clear();
        below.resize(to - from, Val::NOTHING);
        let mut roots = Val::NOTHING;
        for place in (from..to).rev() {
            let node = members[place];
            let mut children = below[place - from];
            if node == self.border[c] {
                children = children.beside(Val::hole());
            }
            let reading = match labels.of(node) {
                Val::Forest(forest) => Val::Forest(forest),
                Val::Context(context) => plug(&context, children),
            };
            let parent = self.shape.parent[node as usize];
            if parent != NONE && self.cluster[parent as usize] == c as u32 && self.slot[parent as usize] as usize >= from {
                let at = self.slot[parent as usize] as usize - from;
                below[at] = below[at].beside(reading);
            } else {
                roots = roots.beside(reading);
            }
        }
        roots
    }

    /// Updates cluster `c`'s ends and border node after its nodes changed.
    fn mend(&mut self, c: usize) {
        for (place, &node) in self.members[c].iter().enumerate() {
            self.slot[node as usize] = place as u32;
        }
        self.ends[c] = self.ends_of(c);
        self.border[c] = self.border_of(c);
    }

    /// The bytes the level holds.
    fn bytes(&self) -> usize {
        let lists = |lists: &[Vec<u32>]| lists.iter().map(|list| size_of::<Vec<u32>>() + list.capacity() * size_of::<u32>()).sum::<usize>();
        self.shape.bytes() + (self.cluster.capacity() + self.slot.capacity() + self.border.capacity()) * size_of::<u32>() + lists(&self.members) + lists(&self.ends)
    }
}

/// The reading of `first` and its later siblings in `shape`, each over its
/// descendants, labeled by `labels`.
fn read_siblings(shape: &Shape, labels: Labels<'_>, first: u32) -> Val {
    if first == NONE {
        return Val::NOTHING;
    }
    let order = shape.preorder_from(first);
    let outer = shape.parent[first as usize];
    let mut below = vec![Val::NOTHING; shape.len()];
    let mut roots = Val::NOTHING;
    for &node in order.iter().rev() {
        let reading = match labels.of(node) {
            Val::Forest(forest) => Val::Forest(forest),
            Val::Context(context) => plug(&context, below[node as usize]),
        };
        let parent = shape.parent[node as usize];
        if parent == outer {
            roots = roots.beside(reading);
        } else {
            below[parent as usize] = below[parent as usize].beside(reading);
        }
    }
    roots
}

/// A forest's clustering, level by level, up to a forest of one node or one
/// no clustering makes smaller.
#[derive(Clone, Debug)]
pub(super) struct Clusters {
    levels: Vec<Level>,
    top: Shape,
}

/// A query's readings over a clustering: the first level's nodes' labels,
/// and each level's clusters' readings, which label the level above.
#[derive(Clone, Debug)]
pub(super) struct Readings {
    nodes: Vec<Label>,
    clusters: Vec<Vec<Val>>,
}

impl Readings {
    /// The labels of level `level`.
    fn labels(&self, level: usize) -> Labels<'_> {
        if level == 0 { Labels::Nodes(&self.nodes) } else { Labels::Clusters(&self.clusters[level - 1]) }
    }

    /// The bytes the readings take.
    pub(super) fn bytes(&self) -> usize {
        self.nodes.capacity() * size_of::<Label>() + self.clusters.iter().map(|level| level.capacity() * size_of::<Val>()).sum::<usize>()
    }
}

impl Clusters {
    /// The clustering of the forest of nodes in document order, each with
    /// its parent, in clusters of at most `k` nodes.
    pub(super) fn of(parents: &[Option<usize>], k: usize) -> Clusters {
        Clusters::of_shape(
            Shape::of(parents.iter().map(|parent| match parent {
                Some(parent) => *parent as u32,
                None => NONE,
            })),
            k,
        )
    }

    /// The clustering of `shape` in clusters of at most `k` nodes.
    fn of_shape(shape: Shape, k: usize) -> Clusters {
        let mut shape = shape;
        let mut levels = Vec::new();
        while shape.len() > 1 {
            let (level, above) = Level::of(shape, k);
            let shrank = above.len() < level.shape.len();
            levels.push(level);
            shape = above;
            if !shrank {
                break;
            }
        }
        Clusters { levels, top: shape }
    }

    /// The first level's forest.
    fn shape(&self) -> &Shape {
        match self.levels.first() {
            Some(level) => &level.shape,
            None => &self.top,
        }
    }

    /// How many nodes each level's forest has made, the top's last.
    pub(super) fn counts(&self) -> Vec<usize> {
        self.levels.iter().map(|level| level.shape.len()).chain([self.top.len()]).collect()
    }

    /// The bytes the clustering holds.
    pub(super) fn bytes(&self) -> usize {
        self.levels.iter().map(Level::bytes).sum::<usize>() + self.top.bytes()
    }

    /// A query's readings, `labels` its labels of the first level's nodes,
    /// each level's clusters read in turn, across the cores.
    pub(super) fn readings(&self, labels: &[Label]) -> Readings {
        let mut readings = Readings { nodes: labels.to_vec(), clusters: Vec::with_capacity(self.levels.len()) };
        for (place, level) in self.levels.iter().enumerate() {
            let mut read = vec![Val::NOTHING; level.members.len()];
            {
                let labels = readings.labels(place);
                // A plan counts its items in a u32, and past that the count only sizes
                // how the work is shared, so it stops there.
                let batch = read.len().min(u32::MAX as usize) as u32;
                let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
                flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut read, 1, |base, readings| {
                    let mut scratch = Vec::new();
                    for (k, reading) in readings.iter_mut().enumerate() {
                        let c = base + k;
                        *reading = level.read(labels, c, (0, level.members[c].len()), &mut scratch);
                    }
                });
            }
            readings.clusters.push(read);
        }
        readings
    }

    /// How many nodes the query takes: the reading of the top's forest.
    pub(super) fn whole(&self, readings: &Readings) -> u32 {
        read_siblings(&self.top, readings.labels(self.levels.len()), self.top.head).forest()[0]
    }

    /// How many nodes of the subtree `node` heads the query takes: the state
    /// its root is entered in, read one cluster a level up, and the reading of
    /// its children, read one cluster a level up and back.
    pub(super) fn subtree(&self, readings: &Readings, node: u32) -> u32 {
        let entry = self.entry(readings, 0, node);
        let children = Val::Forest(self.children(readings, 0, node));
        let reading = match readings.labels(0).of(node) {
            Val::Forest(forest) => Val::Forest(forest),
            Val::Context(context) => plug(&context, children),
        };
        reading.forest()[entry]
    }

    /// The state the parent of node `node` of level `level` holds its
    /// children in: the state its cluster is entered in, a level up, through
    /// the node's ancestors in its cluster.
    fn entry(&self, readings: &Readings, level: usize, node: u32) -> usize {
        let labels = readings.labels(level);
        let through = |state: usize, ancestor: &u32| match labels.of(*ancestor) {
            Val::Context(context) => usize::from(context.hole[state]),
            Val::Forest(_forest) => unreachable!("an ancestor holds children"),
        };
        let mut chain = Vec::new();
        if level == self.levels.len() {
            let mut up = self.top.parent[node as usize];
            while up != NONE {
                chain.push(up);
                up = self.top.parent[up as usize];
            }
            return chain.iter().rev().fold(0, through);
        }
        let at = &self.levels[level];
        let c = at.cluster[node as usize];
        let mut up = at.shape.parent[node as usize];
        while up != NONE && at.cluster[up as usize] == c {
            chain.push(up);
            up = at.shape.parent[up as usize];
        }
        chain.iter().rev().fold(self.entry(readings, level + 1, c), through)
    }

    /// The reading of the children of node `node` of level `level`, each over
    /// its descendants: the node's descendants in its cluster read, and where
    /// the cluster's border node is the node or among them, the reading of the
    /// cluster's children a level up in the hole.
    fn children(&self, readings: &Readings, level: usize, node: u32) -> Forest {
        let labels = readings.labels(level);
        if level == self.levels.len() {
            return read_siblings(&self.top, labels, self.top.first[node as usize]).forest();
        }
        let at = &self.levels[level];
        let c = at.cluster[node as usize] as usize;
        let place = at.slot[node as usize] as usize;
        let mut scratch = Vec::new();
        let mut part = at.read(labels, c, (place + 1, at.ends[c][place] as usize), &mut scratch);
        if at.border[c] == node {
            part = part.beside(Val::hole());
        }
        match part {
            Val::Forest(forest) => forest,
            Val::Context(context) => plug(&context, Val::Forest(self.children(readings, level + 1, c as u32))).forest(),
        }
    }

    /// Reads again the cluster holding node `node` of level `level`, and on
    /// up while a cluster's reading changes.
    fn reread(&self, readings: &mut Readings, level: usize, node: u32) {
        let mut scratch = Vec::new();
        let (mut level, mut node) = (level, node);
        while level < self.levels.len() {
            let at = &self.levels[level];
            let c = at.cluster[node as usize];
            let read = at.read(readings.labels(level), c as usize, (0, at.members[c as usize].len()), &mut scratch);
            if readings.clusters[level][c as usize] == read {
                return;
            }
            readings.clusters[level][c as usize] = read;
            level += 1;
            node = c;
        }
    }

    /// Gives node `node` the label `label`, and reads again the cluster
    /// holding it on each level as far as the readings change.
    pub(super) fn relabel(&self, readings: &mut Readings, node: u32, label: Label) {
        readings.nodes[node as usize] = label;
        self.reread(readings, 0, node);
    }

    /// Inserts a leaf labeled `label` under `parent`, or among the roots
    /// where `parent` is [`NONE`], right after `after`, or first where `after`
    /// is [`NONE`]: the cluster of `after`, or of `parent`, or of the first
    /// root, takes it in, so no cluster is made. Returns the new node.
    pub(super) fn insert_leaf(&mut self, readings: &mut Readings, parent: u32, after: u32, label: Label) -> u32 {
        let at = &mut self.levels[0];
        let head = at.shape.head;
        let node = at.shape.push();
        at.shape.attach(node, parent, after);
        let (c, place) = if after != NONE {
            let c = at.cluster[after as usize];
            (c, at.ends[c as usize][at.slot[after as usize] as usize])
        } else if parent != NONE {
            (at.cluster[parent as usize], at.slot[parent as usize] + 1)
        } else {
            (at.cluster[head as usize], 0)
        };
        at.cluster.push(c);
        at.slot.push(NONE);
        at.members[c as usize].insert(place as usize, node);
        at.mend(c as usize);
        readings.nodes.push(label);
        self.reread(readings, 0, node);
        node
    }

    /// Deletes the leaf `node`: its cluster loses it, a cluster it empties is
    /// deleted a level up in turn, and the clusters that changed, its parent's
    /// among them, are read again.
    pub(super) fn delete_leaf(&mut self, readings: &mut Readings, node: u32) {
        let mut again: Vec<(usize, u32)> = Vec::new();
        let (mut level, mut node) = (0, node);
        loop {
            if level == self.levels.len() {
                self.top.detach(node);
                break;
            }
            let at = &mut self.levels[level];
            let parent = at.shape.parent[node as usize];
            let c = at.cluster[node as usize] as usize;
            at.shape.detach(node);
            at.members[c].retain(|&member| member != node);
            at.cluster[node as usize] = NONE;
            at.mend(c);
            if parent != NONE && at.cluster[parent as usize] as usize != c {
                let theirs = at.cluster[parent as usize] as usize;
                at.mend(theirs);
                again.push((level, parent));
            }
            if at.members[c].is_empty() {
                level += 1;
                node = c as u32;
                continue;
            }
            again.push((level, at.members[c][0]));
            break;
        }
        again.sort_unstable();
        for (level, node) in again {
            self.reread(readings, level, node);
        }
    }

    /// How many nodes the query takes, every node of the first level walked:
    /// what the readings are held to.
    pub(super) fn walk(&self, readings: &Readings) -> u32 {
        walk_shape(self.shape(), &readings.nodes)
    }

    /// The first level's parent of `node`, [`NONE`] for a root.
    pub(super) fn parent(&self, node: u32) -> u32 {
        self.shape().parent[node as usize]
    }

    /// The first level's first child of `node`.
    pub(super) fn first_child(&self, node: u32) -> u32 {
        self.shape().first[node as usize]
    }

    /// The first level's next sibling of `node`.
    pub(super) fn next_sibling(&self, node: u32) -> u32 {
        self.shape().next[node as usize]
    }
}

/// An edit of a tree's first level: a node given the name another node has,
/// a leaf with another node's name inserted under a parent after a sibling
/// or first, or a leaf deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edit {
    Rename { node: u32, like: u32 },
    Insert { parent: u32, after: u32, like: u32 },
    Delete { node: u32 },
}

impl Edit {
    /// Makes the edit through `clusters`, keeping `readings` the query's
    /// readings over it.
    pub(super) fn apply(self, clusters: &mut Clusters, readings: &mut Readings) {
        match self {
            Edit::Rename { node, like } => {
                let label = readings.nodes[like as usize];
                clusters.relabel(readings, node, label);
            }
            Edit::Insert { parent, after, like } => {
                let label = readings.nodes[like as usize];
                clusters.insert_leaf(readings, parent, after, label);
            }
            Edit::Delete { node } => clusters.delete_leaf(readings, node),
        }
    }

    /// Makes the edit on `shape` and `labels` alone, keeping no clustering:
    /// the way a walk after each edit sees the tree.
    fn apply_plain(self, shape: &mut Shape, labels: &mut Vec<Label>) {
        match self {
            Edit::Rename { node, like } => labels[node as usize] = labels[like as usize],
            Edit::Insert { parent, after, like } => {
                let node = shape.push();
                shape.attach(node, parent, after);
                labels.push(labels[like as usize]);
            }
            Edit::Delete { node } => shape.detach(node),
        }
    }
}

/// Up to a thousand nodes drawn by `next` from the first `count`, the first
/// that `want` takes, or `None` where none of them is.
fn pick(want: impl Fn(u32) -> bool, next: &mut impl FnMut(usize) -> usize, count: usize) -> Option<u32> {
    (0..1000).map(|_draw| next(count) as u32).find(|&node| want(node))
}

/// The edits of a tree for its timing, from `seed`: `each` renames of nodes
/// `named` says hold names, then `each` leaves inserted beside such nodes,
/// then `each` leaves deleted, every one made on a clustering of the tree so
/// later edits see the earlier ones. An edit no node fits is left out.
pub(super) fn edits(parents: &[Option<usize>], named: &[bool], each: usize, seed: u64) -> Vec<Edit> {
    let mut clusters = Clusters::of(parents, 16);
    let mut readings = clusters.readings(&vec![Label::through(); parents.len()]);
    let mut named = named.to_vec();
    let mut alive = vec![true; parents.len()];
    let mut state = seed;
    let mut next = |n: usize| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % n
    };
    let mut made = Vec::with_capacity(3 * each);
    for _rename in 0..each {
        let count = alive.len();
        let held = |node: u32| alive[node as usize] && named[node as usize];
        if let (Some(node), Some(like)) = (pick(held, &mut next, count), pick(held, &mut next, count)) {
            let edit = Edit::Rename { node, like };
            edit.apply(&mut clusters, &mut readings);
            made.push(edit);
        }
    }
    for _insert in 0..each {
        let count = alive.len();
        let beside = |node: u32| alive[node as usize] && named[node as usize] && clusters.parent(node) != NONE;
        let held = |node: u32| alive[node as usize] && named[node as usize];
        if let (Some(sibling), Some(like)) = (pick(beside, &mut next, count), pick(held, &mut next, count)) {
            let after = if next(4) == 0 { NONE } else { sibling };
            let edit = Edit::Insert { parent: clusters.parent(sibling), after, like };
            edit.apply(&mut clusters, &mut readings);
            alive.push(true);
            named.push(true);
            made.push(edit);
        }
    }
    for _delete in 0..each {
        let count = alive.len();
        let leaf = |node: u32| alive[node as usize] && clusters.parent(node) != NONE && clusters.first_child(node) == NONE;
        if let Some(node) = pick(leaf, &mut next, count) {
            let edit = Edit::Delete { node };
            edit.apply(&mut clusters, &mut readings);
            alive[node as usize] = false;
            made.push(edit);
        }
    }
    made
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::{HeavyPaths, Layout, MOST_STEPS, Name, NameIds, json_tree, parent_state, walk, walk_subtree, xml_tree};
    use super::*;
    use crate::lattice::spaces::best;

    /// A random forest of `count` nodes in document order, each node's parent
    /// one of the nodes open before it, from `seed`, and random labels of a
    /// query of `steps` steps over a few names.
    fn forest(count: usize, seed: u64, steps: usize) -> (Vec<Option<usize>>, Vec<Label>) {
        let mut state = seed;
        let mut next = |n: u64| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % n
        };
        let mut open: Vec<usize> = Vec::new();
        let mut parents = Vec::with_capacity(count);
        for node in 0..count {
            let keep = next(open.len() as u64 + 2) as usize;
            open.truncate(keep.min(open.len()));
            parents.push(open.last().copied());
            open.push(node);
        }
        let labels = (0..count).map(|_node| Label::of(next(1 << steps) as u8, steps)).collect();
        (parents, labels)
    }

    /// How many nodes of the subtree `node` heads in the clustering's first
    /// level the query takes, every node walked: its root's entry from the
    /// root down, then its nodes.
    fn walk_below(clusters: &Clusters, readings: &Readings, node: u32) -> u32 {
        let mut chain = Vec::new();
        let mut up = clusters.parent(node);
        while up != NONE {
            chain.push(up);
            up = clusters.parent(up);
        }
        let entry = chain.iter().rev().fold(0u8, |state, &ancestor| readings.nodes[ancestor as usize].next[usize::from(state)]);
        let mut taken = 0;
        let mut ahead = vec![(node, entry, true)];
        while let Some((at, state, root)) = ahead.pop() {
            if at == NONE {
                continue;
            }
            let label = &readings.nodes[at as usize];
            taken += u32::from((label.taken >> state) & 1);
            if !root {
                ahead.push((clusters.next_sibling(at), state, false));
            }
            ahead.push((clusters.first_child(at), label.next[usize::from(state)], false));
        }
        taken
    }

    /// Every cluster of every level holds at most `k` nodes, joined by
    /// first-child and next-sibling links, with one border node at most, and
    /// every level is smaller than the one below it.
    #[test]
    fn a_clustering_keeps_its_shape() {
        for (count, seed) in [(1, 1), (2, 2), (17, 3), (500, 4), (5000, 5)] {
            for k in [2, 3, 4, 16, 64] {
                let (parents, _labels) = forest(count, seed, 3);
                let clusters = Clusters::of(&parents, k);
                for level in &clusters.levels {
                    for (c, members) in level.members.iter().enumerate() {
                        assert!(!members.is_empty() && members.len() <= k, "{count} nodes, k {k}: a cluster of {}", members.len());
                        let borders = members.iter().filter(|&&node| {
                            let last = level.shape.last[node as usize];
                            last != NONE && level.cluster[last as usize] != c as u32
                        });
                        assert!(borders.count() <= 1, "{count} nodes, k {k}: cluster {c} has one border node at most");
                        for &node in &members[1..] {
                            let prev = level.shape.prev[node as usize];
                            let parent = level.shape.parent[node as usize];
                            let joined = (prev != NONE && level.cluster[prev as usize] == c as u32)
                                || (parent != NONE && level.shape.first[parent as usize] == node && level.cluster[parent as usize] == c as u32);
                            assert!(joined, "{count} nodes, k {k}: node {node} joins its cluster by a link");
                        }
                    }
                }
                let counts = clusters.counts();
                assert!(counts.windows(2).all(|pair| pair[1] <= pair[0]), "{count} nodes, k {k}: no level grows: {counts:?}");
                assert!(counts[counts.len() - 1] <= 1 || counts.len() > 1, "{count} nodes, k {k}: a forest of more than one node is clustered");
            }
        }
    }

    /// A query's reading of the whole forest and of every subtree through
    /// the clustering is what walking the nodes counts, at every cluster
    /// size, and stays so through renames, inserted leaves and deleted ones.
    #[test]
    fn readings_through_the_clusters_count_as_the_walk_does() {
        for (count, seed) in [(1, 7), (40, 8), (900, 9), (6000, 10)] {
            for k in [2, 4, 16, 64] {
                let (parents, labels) = forest(count, seed, 3);
                let mut clusters = Clusters::of(&parents, k);
                let mut readings = clusters.readings(&labels);
                assert_eq!(clusters.whole(&readings), clusters.walk(&readings), "{count} nodes, k {k}: the whole");
                for node in (0..count as u32).step_by(7) {
                    assert_eq!(clusters.subtree(&readings, node), walk_below(&clusters, &readings, node), "{count} nodes, k {k}: node {node}");
                }
                let named = vec![true; count];
                for (done, edit) in edits(&parents, &named, count.min(60), seed).into_iter().enumerate() {
                    edit.apply(&mut clusters, &mut readings);
                    assert_eq!(clusters.whole(&readings), clusters.walk(&readings), "{count} nodes, k {k}: after edit {done}, {edit:?}");
                    let alive: Vec<u32> = (0..readings.nodes.len() as u32).filter(|&node| node == clusters.shape().head || clusters.parent(node) != NONE).collect();
                    for &node in alive.iter().step_by(13) {
                        assert_eq!(clusters.subtree(&readings, node), walk_below(&clusters, &readings, node), "{count} nodes, k {k}: node {node} after edit {done}");
                    }
                }
            }
        }
    }

    /// How many times the tree hybrid's timing asks its sample of subtrees
    /// over.
    const PASSES: usize = 30;

    /// How many nodes of the subtree `node` heads the query takes, read by
    /// walking: its root's entry from the root down, then its nodes.
    fn walk_route(tree: &super::super::Tree, labels: &[Label], node: usize, chain: &mut Vec<usize>, states: &mut Vec<u8>) -> u32 {
        let entry = parent_state(tree, labels, node, chain);
        walk_subtree(tree, labels, node, entry, states)
    }

    /// Where the tree hybrid spends its time over the fixtures and queries
    /// the list `TREX_T470_TREES` names, a line each (fixture, `json` or
    /// `xml`, steps from the root with `*` for any step): the clustering at
    /// two cluster sizes; for each query the walk, the heavy paths and the
    /// clustering's readings; a thousand subtrees read by walking, by the
    /// heavy paths and through the clustering, each with its root's entry
    /// state, and routed by this run's measured costs; the thousand asked
    /// [`PASSES`] times over, walked, by the heavy paths made first, through
    /// the clustering made first, and routed: walked until the walks have
    /// cost what making the kept form that answers a pass faster costs, then
    /// by that form; and 900 edits,
    /// renames, inserted leaves and deleted ones, the query asked again after
    /// each, through the clustering and routed: a walk after each until the walks have cost
    /// what the clustering and its readings cost, then the clustering. It
    /// prints the answers, and for a JSON text every edit and the answer after
    /// every hundredth, for the oracles to check, and asserts that every way
    /// agrees.
    #[test]
    #[ignore = "a timing over the fixtures TREX_T470_TREES lists"]
    fn where_the_tree_hybrid_spends_its_time() {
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
        let mut fixtures: Vec<&str> = lines.iter().map(|&(fixture, _format, _query)| fixture).collect();
        fixtures.dedup();
        for fixture in fixtures {
            let name = std::path::Path::new(fixture).file_stem().expect("a fixture has a name").to_string_lossy().to_string();
            let bytes = std::fs::read(fixture).expect("the fixture reads");
            let format = lines.iter().find(|&&(at, _format, _query)| at == fixture).map(|&(_at, format, _query)| format).expect("the fixture is listed");
            let (tree, names) = match format {
                "json" => {
                    let (tree, names, _containers) = json_tree(&bytes);
                    (tree, names)
                }
                "xml" => xml_tree(&bytes),
                other => panic!("no format {other}"),
            };
            let numbers = NameIds::of(&names);
            let layout = Layout::of(&tree);
            // The id an oracle knows a node by: its place among the values of a
            // JSON text, or among the elements of an XML document.
            let ids: Vec<Option<usize>> = if format == "xml" {
                let mut elements = 0..;
                names.iter().map(|name| matches!(name, Name::Named(_text)).then(|| elements.next().expect("an endless count"))).collect()
            } else {
                (0..tree.len()).map(Some).collect()
            };
            let sample: Vec<usize> = {
                let wide: Vec<usize> = (0..tree.len()).filter(|&node| tree.ends[node] - node >= 8).collect();
                let stride = wide.len().div_ceil(1000).max(1);
                wide.into_iter().step_by(stride).collect()
            };
            let named: Vec<bool> = names.iter().map(|name| matches!(name, Name::Named(_text))).collect();
            let changes = edits(&tree.parent, &named, 300, tree.len() as u64);
            let kinds = [
                changes.iter().filter(|change| matches!(change, Edit::Rename { .. })).count(),
                changes.iter().filter(|change| matches!(change, Edit::Insert { .. })).count(),
                changes.iter().filter(|change| matches!(change, Edit::Delete { .. })).count(),
            ];
            println!("tree\t{name}\t{} nodes\t{} renames\t{} inserts\t{} deletes", tree.len(), kinds[0], kinds[1], kinds[2]);
            if format == "json" {
                for change in &changes {
                    match *change {
                        Edit::Rename { node, like } => println!("edit\t{fixture}\trename\t{node}\t{like}"),
                        Edit::Insert { parent, after, like } => {
                            let after = if after == NONE { -1 } else { i64::from(after) };
                            println!("edit\t{fixture}\tinsert\t{parent}\t{after}\t{like}");
                        }
                        Edit::Delete { node } => println!("edit\t{fixture}\tdelete\t{node}"),
                    }
                }
            }
            let mut kept = Vec::new();
            for k in [16, 64] {
                let (ms, clusters) = best(|| Clusters::of(&tree.parent, k));
                println!("arm\t{name}|clusters_{k}\t{ms:.3}");
                println!("size\t{name}|clusters_{k}_bytes\t{}\t{:?} nodes a level", clusters.bytes(), clusters.counts());
                kept.push((k, ms, clusters));
            }
            for (place, &(_at, _format, query)) in lines.iter().enumerate().filter(|(_place, line)| line.0 == fixture) {
                let label = format!("{name}|q{place}");
                let steps: Vec<Option<String>> = query.trim_start_matches('/').split('/').map(|step| (step != "*").then(|| step.to_string())).collect();
                assert!(steps.len() <= MOST_STEPS, "{query} takes more than {MOST_STEPS} steps");
                let labels = numbers.labels(&steps);
                let (mut states, mut chain) = (Vec::with_capacity(tree.len()), Vec::new());
                let (walk_ms, taken) = best(|| walk(&tree, &labels, &mut states));
                println!("arm\t{label}|walk\t{walk_ms:.3}");
                println!("answer\t{fixture}\t{query}\t{taken}");
                let (heavy_ms, heavy) = best(|| HeavyPaths::over(&tree, &layout, &labels));
                println!("arm\t{label}|heavy\t{heavy_ms:.3}");
                let (walked_ms, walked) = best(|| sample.iter().map(|&node| walk_route(&tree, &labels, node, &mut chain, &mut states)).collect::<Vec<_>>());
                let (by_heavy_ms, by_heavy) =
                    best(|| sample.iter().map(|&node| heavy.subtree(&layout, node, parent_state(&tree, &labels, node, &mut chain))).collect::<Vec<_>>());
                assert_eq!(by_heavy, walked, "{label}: the subtrees by the heavy paths");
                println!("arm\t{label}|subtrees_walk\t{walked_ms:.3}");
                println!("arm\t{label}|subtrees_heavy\t{by_heavy_ms:.3}");
                for (&node, count) in sample.iter().zip(&walked) {
                    if let Some(id) = ids[node] {
                        println!("subtree\t{fixture}\t{query}\t{id}\t{count}");
                    }
                }
                // Each clustering's making, its readings and a pass of the subtrees
                // through it, for the subtrees asked over below.
                let mut timed = Vec::with_capacity(kept.len());
                for (k, clusters_ms, clusters) in &kept {
                    let (readings_ms, readings) = best(|| clusters.readings(&labels));
                    assert_eq!(clusters.whole(&readings), taken, "{label}: the whole through clusters of {k}");
                    println!("arm\t{label}|readings_{k}\t{readings_ms:.3}");
                    println!("size\t{label}|readings_{k}_bytes\t{}", readings.bytes());
                    let (by_clusters_ms, by_clusters) = best(|| sample.iter().map(|&node| clusters.subtree(&readings, node as u32)).collect::<Vec<_>>());
                    assert_eq!(by_clusters, walked, "{label}: the subtrees through clusters of {k}");
                    println!("arm\t{label}|subtrees_clusters_{k}\t{by_clusters_ms:.3}");
                    timed.push((*k, *clusters_ms, readings_ms, by_clusters_ms));
                    // Each route's cost from this run's measured times: a node walked, and a
                    // node of a cluster read; a subtree walks its nodes and its depth, and
                    // reads two clusters a level.
                    let walk_node = walk_ms / tree.len() as f64;
                    let read_node = readings_ms / clusters.counts().iter().sum::<usize>() as f64;
                    let by_cluster = 2.0 * *k as f64 * clusters.counts().len() as f64 * read_node;
                    let by_walk: Vec<f64> = sample.iter().map(|&node| (tree.ends[node] - node + tree.depth[node] as usize) as f64 * walk_node).collect();
                    let walk_all: f64 = by_walk.iter().sum();
                    let through: f64 = readings_ms + by_walk.iter().map(|&cost| cost.min(by_cluster)).sum::<f64>();
                    let route = if walk_all <= through { "walk" } else { "clusters" };
                    let (hybrid_ms, by_hybrid) = best(|| {
                        if walk_all <= through {
                            sample.iter().map(|&node| walk_route(&tree, &labels, node, &mut chain, &mut states)).collect::<Vec<_>>()
                        } else {
                            let readings = clusters.readings(&labels);
                            sample
                                .iter()
                                .zip(&by_walk)
                                .map(|(&node, &cost)| if cost <= by_cluster { walk_route(&tree, &labels, node, &mut chain, &mut states) } else { clusters.subtree(&readings, node as u32) })
                                .collect::<Vec<_>>()
                        }
                    });
                    assert_eq!(by_hybrid, walked, "{label}: the subtrees routed, clusters of {k}");
                    println!("arm\t{label}|subtrees_hybrid_{k}\t{hybrid_ms:.3}");
                    println!("route\t{label}|subtrees_hybrid_{k}\t{route}");
                    // Edits, the query asked again after each, through the clustering: each
                    // edit timed with the answer after it, and a walk timed at every hundredth.
                    let (mut working, mut held) = (clusters.clone(), readings.clone());
                    let (mut spent, mut walks, mut answers) = ([0f64; 3], Vec::new(), Vec::with_capacity(changes.len()));
                    for (done, change) in changes.iter().enumerate() {
                        let clock = Instant::now();
                        change.apply(&mut working, &mut held);
                        let whole = working.whole(&held);
                        let kind = match change {
                            Edit::Rename { .. } => 0,
                            Edit::Insert { .. } => 1,
                            Edit::Delete { .. } => 2,
                        };
                        spent[kind] += clock.elapsed().as_secs_f64() * 1e3;
                        answers.push(whole);
                        if (done + 1).is_multiple_of(100) || done + 1 == changes.len() {
                            let clock = Instant::now();
                            let walked_whole = working.walk(&held);
                            walks.push(clock.elapsed().as_secs_f64() * 1e3);
                            assert_eq!(whole, walked_whole, "{label}: after {} edits through clusters of {k}", done + 1);
                            if format == "json" {
                                println!("edited\t{fixture}\t{query}\t{k}\t{}\t{whole}", done + 1);
                            }
                        }
                    }
                    walks.sort_by(f64::total_cmp);
                    println!("arm\t{label}|renames_{k}\t{:.3}", spent[0]);
                    println!("arm\t{label}|inserts_{k}\t{:.3}", spent[1]);
                    println!("arm\t{label}|deletes_{k}\t{:.3}", spent[2]);
                    if let Some(middle) = walks.get(walks.len() / 2) {
                        println!("arm\t{label}|walk_after_edit_{k}\t{middle:.3}");
                    }
                    // The edits routed: a walk after each until the walks have cost what
                    // the clustering and its readings cost, then the clustering.
                    let budget = clusters_ms + readings_ms;
                    let clock = Instant::now();
                    let (mut shape, mut plain) = (clusters.shape().clone(), labels.clone());
                    let (mut routed, mut walked_cost, mut walked_edits): (Option<(Clusters, Readings)>, f64, usize) = (None, 0.0, 0);
                    let mut routed_answers = Vec::with_capacity(changes.len());
                    for change in &changes {
                        if let Some((clustering, readings)) = routed.as_mut() {
                            change.apply(clustering, readings);
                            routed_answers.push(clustering.whole(readings));
                            continue;
                        }
                        let started = Instant::now();
                        change.apply_plain(&mut shape, &mut plain);
                        routed_answers.push(walk_shape(&shape, &plain));
                        walked_cost += started.elapsed().as_secs_f64() * 1e3;
                        walked_edits += 1;
                        if walked_cost >= budget {
                            let clustering = Clusters::of_shape(shape.clone(), *k);
                            let readings = clustering.readings(&plain);
                            routed = Some((clustering, readings));
                        }
                    }
                    let routed_ms = clock.elapsed().as_secs_f64() * 1e3;
                    assert_eq!(routed_answers, answers, "{label}: the edits routed, clusters of {k}");
                    println!("arm\t{label}|edits_hybrid_{k}\t{routed_ms:.3}");
                    println!("route\t{label}|edits_hybrid_{k}\t{walked_edits} edits walked, then the clustering");
                }
                // The subtrees asked over: walked each time; by the heavy paths, made
                // first; through the clustering whose making and readings cost least
                // here, made first; and routed, walked a pass at a time until the walks
                // have cost what making the kept form that answers a pass faster costs,
                // then by that form.
                let &(k, making_ms, reading_ms, pass_ms) =
                    timed.iter().min_by(|a: &&(usize, f64, f64, f64), b| (a.1 + a.2).total_cmp(&(b.1 + b.2))).expect("a clustering is timed");
                let (walks_ms, walks) =
                    best(|| (0..PASSES).flat_map(|_pass| sample.iter().copied()).map(|node| walk_route(&tree, &labels, node, &mut chain, &mut states)).collect::<Vec<_>>());
                let (heavies_ms, heavies) = best(|| {
                    let made = HeavyPaths::over(&tree, &layout, &labels);
                    (0..PASSES)
                        .flat_map(|_pass| sample.iter().copied())
                        .map(|node| made.subtree(&layout, node, parent_state(&tree, &labels, node, &mut chain)))
                        .collect::<Vec<_>>()
                });
                assert_eq!(heavies, walks, "{label}: the subtrees asked over, by the heavy paths");
                let (clustered_ms, clustered) = best(|| {
                    let made = Clusters::of(&tree.parent, k);
                    let read = made.readings(&labels);
                    (0..PASSES).flat_map(|_pass| sample.iter().copied()).map(|node| made.subtree(&read, node as u32)).collect::<Vec<_>>()
                });
                assert_eq!(clustered, walks, "{label}: the subtrees asked over, through clusters of {k}");
                let heavy_faster = by_heavy_ms <= pass_ms;
                let price = if heavy_faster { heavy_ms } else { making_ms + reading_ms };
                let mut walked_passes = PASSES;
                let (routed_ms, routed) = best(|| {
                    let (mut spent, mut pass, mut answers) = (0.0, 0, Vec::with_capacity(PASSES * sample.len()));
                    while pass < PASSES && spent < price {
                        let clock = Instant::now();
                        answers.extend(sample.iter().map(|&node| walk_route(&tree, &labels, node, &mut chain, &mut states)));
                        spent += clock.elapsed().as_secs_f64() * 1e3;
                        pass += 1;
                    }
                    walked_passes = pass;
                    if pass < PASSES {
                        let left = (pass..PASSES).flat_map(|_pass| sample.iter().copied());
                        if heavy_faster {
                            let made = HeavyPaths::over(&tree, &layout, &labels);
                            answers.extend(left.map(|node| made.subtree(&layout, node, parent_state(&tree, &labels, node, &mut chain))));
                        } else {
                            let made = Clusters::of(&tree.parent, k);
                            let read = made.readings(&labels);
                            answers.extend(left.map(|node| made.subtree(&read, node as u32)));
                        }
                    }
                    answers
                });
                assert_eq!(routed, walks, "{label}: the subtrees asked over, routed");
                println!("arm\t{label}|asked_over_walk\t{walks_ms:.3}");
                println!("arm\t{label}|asked_over_heavy\t{heavies_ms:.3}");
                println!("arm\t{label}|asked_over_clusters_{k}\t{clustered_ms:.3}");
                println!("arm\t{label}|asked_over_routed\t{routed_ms:.3}");
                let form = if heavy_faster { "the heavy paths".to_string() } else { format!("clusters of {k}") };
                let route = if walked_passes == PASSES { "every pass walked".to_string() } else { format!("{walked_passes} passes walked, then {form}") };
                println!("route\t{label}|asked_over_routed\t{} subtrees in {PASSES} passes\t{route}", PASSES * sample.len());
            }
        }
    }
}
