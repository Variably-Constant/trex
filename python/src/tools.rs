//! The tools beside the scan: token grammars over a text's tokens and over
//! the ways a run-together string tiles into words, byte-pair encoders, a
//! tree's index, and presence prefilters over a corpus.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pyo3::exceptions::{PyFileNotFoundError, PyOSError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyString};
use trex::detect::FieldValue;
use trex::encoding::{OffsetUnit, Offsets};

use crate::library::repr_of;
use crate::{Input, PathArg, Pattern};

/// How a function that takes a text or `path=` reads a binary file: the end
/// of the message that refuses the file's path.
pub(crate) const MAP_READS_IT: &str = "trex.Input.from_file(path, map=True) reads its bytes";

/// The text of the file at `path`, decoded as a scan reads it.
///
/// # Errors
///
/// A file that cannot be read, as `OSError`; a file that holds a NUL byte, as
/// `ValueError`, whose message ends in `way`.
pub(crate) fn text_at(py: Python<'_>, path: &Path, way: &str) -> PyResult<Vec<u8>> {
    let raw = crate::bytes_at(py, path)?;
    if trex::files::is_binary(&raw) {
        return Err(PyValueError::new_err(format!("{} holds a NUL byte and is binary; {way}", path.display())));
    }
    Ok(trex::encoding::decode(raw))
}

/// One input as the tools read it: `text`, a str or bytes, or the file at
/// `path`, as [`text_at`] reads it, with its name.
pub(crate) fn one_input(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
) -> PyResult<(Vec<u8>, Option<String>)> {
    match (text, path) {
        (Some(obj), None) => Ok((crate::input::Given::of(obj)?.held(py).into_vec(), None)),
        (None, Some(path)) => Ok((text_at(py, &path, MAP_READS_IT)?, Some(path.display().to_string()))),
        (Some(_), Some(_)) | (None, None) => {
            Err(PyTypeError::new_err("give the text, a str or bytes, or path=, a file's path; one of them"))
        }
    }
}

/// The one corpus `text`, a str or bytes, or the files `path` names hold:
/// a directory walked as `trex.files` walks one, each file decoded as a
/// scan reads it, a newline between two files. A file holding a NUL byte is
/// passed over, and refused where it was named alone.
fn corpus_of(py: Python<'_>, text: Option<&Bound<'_, PyAny>>, path: Option<PathArg>) -> PyResult<Vec<u8>> {
    match (text, path) {
        (Some(obj), None) => Ok(crate::input::Given::of(obj)?.held(py).into_vec()),
        (None, Some(paths)) => {
            let mut walked = crate::rules::walked(py, paths, &trex::files::WalkOptions::default())?;
            let mut errors = walked.errors_found();
            let mut corpus = Vec::new();
            while let Some((name, file)) = walked.next_file(py, &mut errors) {
                match py.detach(|| trex::files::read_source(&file)) {
                    Err(e) => errors.push(format!("{name}: {e}")),
                    Ok(raw) if trex::files::is_binary(&raw) => {
                        if walked.lone {
                            return Err(PyValueError::new_err(format!("{name} holds a NUL byte and is binary; {MAP_READS_IT}")));
                        }
                    }
                    Ok(raw) => {
                        if !corpus.is_empty() {
                            corpus.push(b'\n');
                        }
                        corpus.extend(trex::encoding::decode(raw));
                    }
                }
            }
            if !errors.is_empty() {
                return Err(PyOSError::new_err(errors.join("; ")));
            }
            Ok(corpus)
        }
        (Some(_), Some(_)) | (None, None) => Err(PyTypeError::new_err(
            "give the text, a str or bytes, or path=, a file or directory's path or a list of them; one of them",
        )),
    }
}

/// A parse tree, each of its nodes after the nodes under it. It can be as deep
/// as its text is long, so nothing here uses recursion over it.
struct ParseTree {
    nodes: Vec<TreeNode>,
    /// The file the text came from; `None` for a text.
    path: Option<String>,
}

/// A node of a [`ParseTree`].
struct TreeNode {
    /// The rule the node matched; `None` for a token.
    rule: Option<String>,
    /// The token's text; empty for a rule.
    text: String,
    /// The number of the first node under this one, or of this node where it
    /// has none.
    first: usize,
}

impl ParseTree {
    fn of(root: &trex::grammar::Node, path: Option<String>) -> ParseTree {
        let nodes = std::cell::RefCell::new(Vec::new());
        let add = |rule: Option<&str>, text: &str, first: Option<usize>| {
            let mut nodes = nodes.borrow_mut();
            let first = first.unwrap_or(nodes.len());
            nodes.push(TreeNode { rule: rule.map(str::to_string), text: text.to_string(), first });
            first
        };
        root.fold(|text| add(None, text, None), |rule, firsts: Vec<usize>| add(Some(rule), "", firsts.first().copied()));
        ParseTree { nodes: nodes.into_inner(), path }
    }

    /// The numbers of the nodes that the rule at `at` matched, in order.
    fn children(&self, at: usize) -> Vec<usize> {
        let mut children = Vec::new();
        let mut end = at;
        while end > self.nodes[at].first {
            children.push(end - 1);
            end = self.nodes[end - 1].first;
        }
        children.reverse();
        children
    }

    /// The texts of the tokens at and under the node `at`, joined by single
    /// spaces.
    fn text(&self, at: usize) -> String {
        let tokens = self.nodes[self.nodes[at].first..=at].iter().filter(|node| node.rule.is_none());
        tokens.map(|token| token.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    /// The tree under the node `at`, as the library has it.
    fn node(&self, at: usize) -> trex::grammar::Node {
        let mut done = Vec::new();
        for number in self.nodes[at].first..=at {
            let next = &self.nodes[number];
            let node = match &next.rule {
                None => trex::grammar::Node::Terminal(next.text.clone()),
                Some(rule) => {
                    let children = done.split_off(done.len() - self.children(number).len());
                    trex::grammar::Node::Branch(rule.clone(), children)
                }
            };
            done.push(node);
        }
        done.pop().expect("the last node of the range is the node at `at`")
    }
}

/// One node of a parse tree: a rule with the nodes it matched, or a token. Two
/// nodes are equal where they are the same node of the same tree.
#[pyclass(frozen, eq, hash, module = "trex")]
pub(crate) struct ParseNode {
    tree: Arc<ParseTree>,
    /// The node's number in the tree.
    at: usize,
}

impl PartialEq for ParseNode {
    fn eq(&self, other: &ParseNode) -> bool {
        Arc::ptr_eq(&self.tree, &other.tree) && self.at == other.at
    }
}

impl std::hash::Hash for ParseNode {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.tree).hash(state);
        self.at.hash(state);
    }
}

impl ParseNode {
    /// The root of the tree `root`, parsed from the file at `path` where the
    /// text came from one.
    fn root(root: &trex::grammar::Node, path: Option<String>) -> ParseNode {
        let tree = ParseTree::of(root, path);
        ParseNode { at: tree.nodes.len() - 1, tree: Arc::new(tree) }
    }

    /// The node `at` of this node's tree.
    fn beside(&self, at: usize) -> ParseNode {
        ParseNode { tree: Arc::clone(&self.tree), at }
    }
}

#[pymethods]
impl ParseNode {
    /// The file the text came from, on the root of a tree parsed from one;
    /// `None` for a text and for every node under the root.
    #[getter]
    fn path(&self) -> Option<&str> {
        let is_root = self.at + 1 == self.tree.nodes.len();
        self.tree.path.as_deref().filter(|_path| is_root)
    }

    /// The rule the node matched; `None` for a token.
    #[getter]
    fn rule(&self) -> Option<&str> {
        self.tree.nodes[self.at].rule.as_deref()
    }

    /// The token's text, or for a rule the texts of the tokens under it
    /// joined by single spaces.
    #[getter]
    fn text(&self) -> String {
        self.tree.text(self.at)
    }

    /// The nodes the rule matched, in order; none for a token.
    #[getter]
    fn children(&self) -> Vec<ParseNode> {
        self.tree.children(self.at).into_iter().map(|at| self.beside(at)).collect()
    }

    /// The tree under this node as an S-expression: a token as its text, a
    /// rule as `(rule child ...)`, and a rule of one child as that child.
    #[getter]
    fn expression(&self) -> String {
        self.tree.node(self.at).sexpr()
    }

    /// The node as a plain dict of its fields, the children as dicts of
    /// their own.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let mut done: Vec<Bound<'py, PyDict>> = Vec::new();
        for at in self.tree.nodes[self.at].first..=self.at {
            let node = self.beside(at);
            let children = done.split_off(done.len() - self.tree.children(at).len());
            let d = PyDict::new(py);
            d.set_item("path", node.path())?;
            d.set_item("rule", node.rule())?;
            d.set_item("text", node.text())?;
            d.set_item("children", children)?;
            d.set_item("expression", node.expression())?;
            done.push(d);
        }
        Ok(done.pop().expect("the last node of the range is this one"))
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("ParseNode({})", repr_of(py, &self.expression())?))
    }
}

/// One way a run-together string tiles into dictionary words that a grammar
/// accepts.
#[pyclass(frozen, module = "trex")]
pub(crate) struct Tiling {
    /// The words, in order; joined, they are the string.
    #[pyo3(get)]
    words: Vec<String>,
    /// The probability of the words' most probable parse under the
    /// grammar's `@p` weights.
    #[pyo3(get)]
    probability: f64,
    /// How many parses of the words the grammar has.
    #[pyo3(get)]
    parses: u64,
}

#[pymethods]
impl Tiling {
    /// The tiling as a plain dict of its fields.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("words", &self.words)?;
        d.set_item("probability", self.probability)?;
        d.set_item("parses", self.parses)?;
        Ok(d)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let words = self.words.iter().map(|w| repr_of(py, w)).collect::<PyResult<Vec<_>>>()?;
        Ok(format!("Tiling(words=[{}], probability={}, parses={})", words.join(", "), self.probability, self.parses))
    }
}

/// A token grammar: named rules over TREX's typed tokens that parse any
/// text with no parser written for its language, one `name :=
/// alternatives` rule a line. Alternatives are separated by `|`: `<rule>`
/// another rule, `"lit"` a token by its text, `number`, `ident`, `string`,
/// `ip`, `url`, `email`, `time` or `punct` a token by its kind, `*`, `+` and
/// `?` a repetition, `( a | b )` a group, and `@p` after an alternative its
/// weight, 1 when absent. The first rule is the start unless `start=` names
/// another. A grammar that does not parse raises `ValueError` naming the
/// line.
///
/// Each method reads the text positionally, a str or bytes, or `path=`, a
/// file decoded as a scan reads one.
#[pyclass(frozen, module = "trex")]
pub(crate) struct Grammar {
    /// The rule a parse starts from.
    #[pyo3(get)]
    start: String,
    /// Every rule's name, in the order the grammar declares them.
    #[pyo3(get)]
    rules: Vec<String>,
    grammar: trex::Grammar,
}

#[pymethods]
impl Grammar {
    #[new]
    #[pyo3(signature = (source, *, start = None))]
    fn new(source: &str, start: Option<&str>) -> PyResult<Self> {
        let mut grammar = trex::Grammar::parse(source).map_err(|e| PyValueError::new_err(e.to_string()))?;
        if let Some(rule) = start {
            if !grammar.rule_names().contains(&rule) {
                return Err(PyValueError::new_err(format!("the grammar declares no rule {rule:?}")));
            }
            grammar = grammar.with_start(rule);
        }
        Ok(Grammar {
            start: grammar.start().to_string(),
            rules: grammar.rule_names().into_iter().map(str::to_string).collect(),
            grammar,
        })
    }

    /// The parse tree of the text from the start rule, or `None` where the
    /// text does not parse in full. Each rule takes its first alternative
    /// that matches. Where the parse then ends before the text does, the tree
    /// is the first one, in the order of the alternatives, that has the whole
    /// text.
    #[pyo3(signature = (text = None, *, path = None))]
    fn parse(&self, py: Python<'_>, text: Option<&Bound<'_, PyAny>>, path: Option<PathBuf>) -> PyResult<Option<ParseNode>> {
        let (bytes, name) = one_input(py, text, path)?;
        Ok(py.detach(|| self.grammar.parse_input(&bytes).map(|root| ParseNode::root(&root, name))))
    }

    /// Whether the text parses in full under any derivation.
    #[pyo3(signature = (text = None, *, path = None))]
    fn accepts(&self, py: Python<'_>, text: Option<&Bound<'_, PyAny>>, path: Option<PathBuf>) -> PyResult<bool> {
        let (bytes, _) = one_input(py, text, path)?;
        Ok(py.detach(|| self.grammar.recognizes(&bytes)))
    }

    /// How many derivations of the text the grammar has: 0 where it does not
    /// parse, more than 1 where the grammar is ambiguous for it.
    #[pyo3(signature = (text = None, *, path = None))]
    fn count(&self, py: Python<'_>, text: Option<&Bound<'_, PyAny>>, path: Option<PathBuf>) -> PyResult<u64> {
        let (bytes, _) = one_input(py, text, path)?;
        Ok(py.detach(|| self.grammar.count_parses(&bytes)))
    }

    /// The probability of the text's most probable derivation under the
    /// grammar's `@p` weights; 0 where it does not parse.
    #[pyo3(signature = (text = None, *, path = None))]
    fn best(&self, py: Python<'_>, text: Option<&Bound<'_, PyAny>>, path: Option<PathBuf>) -> PyResult<f64> {
        let (bytes, _) = one_input(py, text, path)?;
        Ok(py.detach(|| self.grammar.best_parse_prob(&bytes)))
    }

    /// The probability of all of the text's derivations together.
    #[pyo3(signature = (text = None, *, path = None))]
    fn probability(&self, py: Python<'_>, text: Option<&Bound<'_, PyAny>>, path: Option<PathBuf>) -> PyResult<f64> {
        let (bytes, _) = one_input(py, text, path)?;
        Ok(py.detach(|| self.grammar.total_prob(&bytes)))
    }

    /// Every tiling of the run-together `text` into the words of
    /// `dictionary` that the grammar accepts, each with its most probable
    /// parse's probability and its parse count, most probable first, ties
    /// in the order the tilings read from the left. How many there are can
    /// grow exponentially with the text's length.
    fn segment(&self, py: Python<'_>, text: &str, dictionary: Vec<String>) -> Vec<Tiling> {
        py.detach(|| self.grammar.segment(text, &dictionary))
            .into_iter()
            .map(|t| Tiling { words: t.words, probability: t.probability, parses: t.parses })
            .collect()
    }

    /// How many ways the run-together `text` tiles into the words of
    /// `dictionary` with the grammar accepting the words, its parses of each
    /// tiling counted.
    fn count_segmentations(&self, py: Python<'_>, text: &str, dictionary: Vec<String>) -> u64 {
        py.detach(|| self.grammar.count_segmentations(text, &dictionary))
    }

    /// The probability of the most probable tiling of the run-together
    /// `text` into the words of `dictionary` that the grammar accepts.
    fn best_segmentation_probability(&self, py: Python<'_>, text: &str, dictionary: Vec<String>) -> f64 {
        py.detach(|| self.grammar.best_segmentation_prob(text, &dictionary))
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("Grammar(start={}, rules={})", repr_of(py, &self.start)?, self.rules.len()))
    }
}

/// A byte-pair encoder: the merges training learned from a corpus, in
/// order. Encoding splits each word into its characters and applies the
/// merges in order, so any word, one unseen in training too, splits into
/// subwords the model knows, the last of each word ending in `</w>`.
///
/// `Bpe(model)` reads a model's text, one merge a line with its two symbols
/// separated by a tab, as `save` writes it and `trex bpe train` does.
#[pyclass(frozen, module = "trex")]
pub(crate) struct Bpe {
    /// How many merges the model holds.
    #[pyo3(get)]
    merges: usize,
    /// The model as text, one merge a line with its two symbols separated
    /// by a tab.
    #[pyo3(get)]
    model: String,
    bpe: trex::bpe::Bpe,
}

impl Bpe {
    fn of(bpe: trex::bpe::Bpe) -> Bpe {
        Bpe { merges: bpe.len(), model: bpe.to_lines(), bpe }
    }
}

#[pymethods]
impl Bpe {
    #[new]
    fn new(model: &str) -> PyResult<Self> {
        trex::bpe::Bpe::parse(model).map(Bpe::of).map_err(PyValueError::new_err)
    }

    /// Learns an encoder from `text`, a str or bytes, or the files `path=`
    /// names, read as one corpus: each word its characters and an
    /// end-of-word mark, every round merging the most frequent adjacent pair,
    /// ties broken by the pair's text, so the same corpus always learns the
    /// same model. `max_bytes` trains on the start of a large corpus, cut
    /// back to a whole word.
    #[staticmethod]
    #[pyo3(signature = (text = None, *, path = None, merges = 1000, max_bytes = None))]
    fn train(
        py: Python<'_>,
        text: Option<&Bound<'_, PyAny>>,
        path: Option<PathArg>,
        merges: usize,
        max_bytes: Option<usize>,
    ) -> PyResult<Bpe> {
        let corpus = corpus_of(py, text, path)?;
        let sample = match max_bytes {
            Some(cap) => trex::bpe::sample(&corpus, cap),
            None => &corpus[..],
        };
        Ok(Bpe::of(py.detach(|| trex::bpe::Bpe::train(sample, merges))))
    }

    /// Reads an encoder from a model file, one `save` or `trex bpe train`
    /// wrote; a line that is not a merge raises `ValueError` naming it.
    #[staticmethod]
    fn load(py: Python<'_>, path: PathBuf) -> PyResult<Bpe> {
        let name = path.display().to_string();
        let model =
            py.detach(|| trex::encoding::read_text(&path)).map_err(|e| PyOSError::new_err(format!("{name}: {e}")))?;
        trex::bpe::Bpe::parse(&model).map(Bpe::of).map_err(|e| PyValueError::new_err(format!("{name}: {e}")))
    }

    /// Writes the model to the file at `path`, which `Bpe.load` and `trex bpe
    /// encode --model` read.
    fn save(&self, py: Python<'_>, path: PathBuf) -> PyResult<()> {
        let name = path.display().to_string();
        py.detach(|| std::fs::write(&path, &self.model)).map_err(|e| PyOSError::new_err(format!("{name}: {e}")))
    }

    /// The text, a str or bytes, or the file at `path=`, split into the
    /// model's subwords, word by word.
    #[pyo3(signature = (text = None, *, path = None))]
    fn encode(&self, py: Python<'_>, text: Option<&Bound<'_, PyAny>>, path: Option<PathBuf>) -> PyResult<Vec<String>> {
        let (bytes, _) = one_input(py, text, path)?;
        Ok(py.detach(|| self.bpe.encode(&bytes)))
    }

    fn __len__(&self) -> usize {
        self.merges
    }

    fn __repr__(&self) -> String {
        format!("Bpe(merges={})", self.merges)
    }
}

/// A tree's index: one small summary a file, written at the tree's root as
/// `.trex-index` so a later scan opens only the files that can match. It is
/// an optimization only: a file the index has not seen, or one that changed
/// since, is always a candidate.
#[pyclass(frozen, module = "trex")]
pub(crate) struct Index {
    /// The tree the index covers.
    #[pyo3(get)]
    root: String,
    /// The index file, at the tree's root.
    #[pyo3(get)]
    path: String,
    /// How many files it covers.
    #[pyo3(get)]
    files: usize,
    index: trex::index::Index,
}

impl Index {
    fn of(root: &Path, index: trex::index::Index) -> Index {
        Index {
            root: root.display().to_string(),
            path: root.join(trex::index::INDEX_FILE).display().to_string(),
            files: index.len(),
            index,
        }
    }
}

/// The walk `hidden`, `no_ignore`, `no_open` and `globs` ask for, refused
/// where a glob does not parse.
fn walk_of(hidden: bool, no_ignore: bool, no_open: bool, globs: Option<Vec<String>>) -> PyResult<trex::files::WalkOptions> {
    let walk = trex::files::WalkOptions {
        hidden,
        no_ignore,
        no_open,
        globs: globs.unwrap_or_default(),
        ..trex::files::WalkOptions::default()
    };
    walk.check().map_err(PyValueError::new_err)?;
    Ok(walk)
}

/// Refuses a path that is not a directory, since an index covers a tree.
fn tree(path: &Path) -> PyResult<()> {
    if path.is_dir() {
        return Ok(());
    }
    Err(PyValueError::new_err(format!("{} is not a directory; an index covers a tree", path.display())))
}

#[pymethods]
impl Index {
    /// Writes the index of the tree at `path` at its root, as `trex index`
    /// and New-TrexIndex write one, and gives it. The tree is walked as a
    /// scan walks it, hidden files and those an ignore rule excludes left
    /// out unless asked for, and `globs` keeping or dropping walked files.
    #[staticmethod]
    #[pyo3(signature = (path, *, hidden = false, no_ignore = false, globs = None))]
    fn build(
        py: Python<'_>,
        path: PathBuf,
        hidden: bool,
        no_ignore: bool,
        globs: Option<Vec<String>>,
    ) -> PyResult<Index> {
        tree(&path)?;
        // An index covers the files of a tree, so an archive stays one file.
        let walk = walk_of(hidden, no_ignore, true, globs)?;
        let root = path.to_string_lossy().into_owned();
        let (sources, errors) = py.detach(|| trex::files::collect(std::slice::from_ref(&root), &walk));
        if !errors.is_empty() {
            return Err(PyOSError::new_err(errors.join("; ")));
        }
        let files: Vec<PathBuf> = sources
            .into_iter()
            .filter_map(|s| match s {
                trex::files::Source::File(p) => Some(p),
                trex::files::Source::Stdin | trex::files::Source::Member { .. } => None,
            })
            .collect();
        let index = py.detach(|| trex::index::Index::build(&path, &files));
        let written = path.join(trex::index::INDEX_FILE);
        py.detach(|| index.save(&path))
            .map_err(|e| PyOSError::new_err(format!("{}: {e}", written.display())))?;
        Ok(Index::of(&path, index))
    }

    /// The index at the root of the tree at `path`: `FileNotFoundError`
    /// where there is none, `ValueError` where the file there is not one
    /// this TREX wrote.
    #[staticmethod]
    fn load(py: Python<'_>, path: PathBuf) -> PyResult<Index> {
        tree(&path)?;
        match py.detach(|| trex::index::Index::load(&path)) {
            Some(index) => Ok(Index::of(&path, index)),
            None => {
                let file = path.join(trex::index::INDEX_FILE);
                if file.exists() {
                    Err(PyValueError::new_err(format!("{} is not an index this trex wrote", file.display())))
                } else {
                    Err(PyFileNotFoundError::new_err(format!(
                        "{} holds no index; Index.build writes one",
                        path.display()
                    )))
                }
            }
        }
    }

    /// The files of the tree a scan of `pattern`, a `Pattern` or a pattern's
    /// source, must open: every file the walk finds that the index cannot
    /// rule out, one it has not seen or that changed since among them.
    #[pyo3(signature = (pattern, *, hidden = false, no_ignore = false, no_open = false, globs = None))]
    fn candidates(
        &self,
        py: Python<'_>,
        pattern: &Bound<'_, PyAny>,
        hidden: bool,
        no_ignore: bool,
        no_open: bool,
        globs: Option<Vec<String>>,
    ) -> PyResult<Vec<String>> {
        let compiled = if pattern.is_instance_of::<PyString>() {
            Pattern::new(pattern.extract::<&str>()?, None, false, false, false)?.inner
        } else {
            pattern
                .cast::<Pattern>()
                .map_err(|e| PyTypeError::new_err(format!("candidates() takes a trex.Pattern or a pattern's source: {e}")))?
                .get()
                .inner
                .clone()
        };
        let walk = walk_of(hidden, no_ignore, no_open, globs)?;
        let root = self.root.clone();
        // Each name is taken when the walk hands its file over, and a
        // container's members are dropped before the next container is
        // opened.
        let (names, errors) = py.detach(|| {
            let mut inputs = trex::files::Walk::new(std::slice::from_ref(&root), &walk);
            let mut errors = inputs.errors_found();
            let mut names = Vec::new();
            for found in inputs {
                match found {
                    Ok(s) => match &s {
                        trex::files::Source::File(p) if !self.index.refuses(&compiled, p) => names.push(s.name()),
                        // A member of an archive is read through its archive,
                        // and the index does not cover archives, so a scan
                        // must open it.
                        trex::files::Source::Member { .. } => names.push(s.name()),
                        trex::files::Source::File(_) | trex::files::Source::Stdin => {}
                    },
                    Err(e) => errors.push(e),
                }
            }
            (names, errors)
        });
        if !errors.is_empty() {
            return Err(PyOSError::new_err(errors.join("; ")));
        }
        Ok(names)
    }

    /// The index as a plain dict of its fields.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("root", &self.root)?;
        d.set_item("path", &self.path)?;
        d.set_item("files", self.files)?;
        Ok(d)
    }

    fn __len__(&self) -> usize {
        self.files
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("Index(root={}, files={})", repr_of(py, &self.root)?, self.files))
    }
}

/// A filter built over a corpus.
enum Built {
    Bloom(trex::prefilter::BloomFilter),
    Cuckoo(trex::prefilter::CuckooFilter),
    Xor(trex::prefilter::XorFilter),
}

impl Built {
    fn might_contain(&self, literal: &[u8]) -> bool {
        use trex::prefilter::Membership;
        match self {
            Built::Bloom(f) => f.might_contain(literal),
            Built::Cuckoo(f) => f.might_contain(literal),
            Built::Xor(f) => f.might_contain(literal),
        }
    }
}

/// The bytes of `literal`, a str or bytes.
fn literal_bytes(literal: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    Ok(Input::of(literal)?.bytes().to_vec())
}

/// What a filter answers for one literal, beside what an exact search of
/// the corpus finds.
#[pyclass(frozen, module = "trex")]
pub(crate) struct LiteralTest {
    /// The literal asked about, as it was given.
    #[pyo3(get)]
    literal: Py<PyAny>,
    /// The filter that answered: `"bloom"`, `"cuckoo"` or `"xor"`.
    #[pyo3(get)]
    filter: &'static str,
    /// Whether the filter says the literal might occur; `False` is exact.
    #[pyo3(get)]
    might_occur: bool,
    /// Whether an exact search finds the literal in the corpus. A literal
    /// the filter says might occur that does not is a false positive.
    #[pyo3(get)]
    occurs: bool,
}

#[pymethods]
impl LiteralTest {
    /// The test as a plain dict of its fields.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("literal", self.literal.bind(py))?;
        d.set_item("filter", self.filter)?;
        d.set_item("might_occur", self.might_occur)?;
        d.set_item("occurs", self.occurs)?;
        Ok(d)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "LiteralTest(literal={}, filter={}, might_occur={}, occurs={})",
            self.literal.bind(py).repr()?,
            repr_of(py, self.filter)?,
            if self.might_occur { "True" } else { "False" },
            if self.occurs { "True" } else { "False" }
        ))
    }
}

/// How one filter kept its contract over a corpus.
#[pyclass(frozen, module = "trex")]
pub(crate) struct FilterCheck {
    /// The filter probed: `"bloom"`, `"cuckoo"` or `"xor"`.
    #[pyo3(get)]
    filter: &'static str,
    /// The substrings of the corpus probed, each present by construction.
    #[pyo3(get)]
    present_probes: usize,
    /// The present probes the filter reported absent, which its contract
    /// forbids.
    #[pyo3(get)]
    false_negatives: usize,
    /// The byte strings probed that an exact search finds nowhere in the
    /// corpus.
    #[pyo3(get)]
    absent_probes: usize,
    /// The absent probes the filter rejected, each a scan it saves.
    #[pyo3(get)]
    absent_rejected: usize,
}

#[pymethods]
impl FilterCheck {
    /// The check as a plain dict of its fields.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("filter", self.filter)?;
        d.set_item("present_probes", self.present_probes)?;
        d.set_item("false_negatives", self.false_negatives)?;
        d.set_item("absent_probes", self.absent_probes)?;
        d.set_item("absent_rejected", self.absent_rejected)?;
        Ok(d)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "FilterCheck(filter={}, false_negatives={}, absent_rejected={} of {})",
            repr_of(py, self.filter)?,
            self.false_negatives,
            self.absent_rejected,
            self.absent_probes
        ))
    }
}

/// A presence filter built over a corpus's four-byte n-grams, which answers
/// whether a literal might occur in it: a `False` is exact, since a filter
/// never reports a literal that occurs as absent, and a `True` can be a
/// false positive, which `test` settles with an exact search. A literal
/// shorter than one n-gram is never rejected.
///
/// The corpus is `text`, a str or bytes, or the files `path=` names, read as
/// one; `kind` is `"bloom"`, `"cuckoo"` or `"xor"`.
#[pyclass(frozen, module = "trex")]
pub(crate) struct Prefilter {
    /// Which filter it is: `"bloom"`, `"cuckoo"` or `"xor"`.
    #[pyo3(get)]
    filter: &'static str,
    /// The size of the corpus it was built over, in bytes as UTF-8.
    #[pyo3(get)]
    bytes: usize,
    built: Built,
    corpus: Vec<u8>,
}

#[pymethods]
impl Prefilter {
    #[new]
    #[pyo3(signature = (text = None, *, path = None, kind = "bloom"))]
    fn new(py: Python<'_>, text: Option<&Bound<'_, PyAny>>, path: Option<PathArg>, kind: &str) -> PyResult<Self> {
        let corpus = corpus_of(py, text, path)?;
        let (filter, built) = match kind {
            "bloom" => ("bloom", py.detach(|| Built::Bloom(trex::prefilter::BloomFilter::build(&corpus)))),
            "cuckoo" => ("cuckoo", py.detach(|| Built::Cuckoo(trex::prefilter::CuckooFilter::build(&corpus)))),
            "xor" => ("xor", py.detach(|| Built::Xor(trex::prefilter::XorFilter::build(&corpus)))),
            other => {
                return Err(PyValueError::new_err(format!("kind takes 'bloom', 'cuckoo' or 'xor', not {other:?}")));
            }
        };
        Ok(Prefilter { filter, bytes: corpus.len(), built, corpus })
    }

    /// Whether `literal`, a str or bytes, might occur in the corpus: `False`
    /// is exact, `True` can be a false positive.
    fn might_contain(&self, literal: &Bound<'_, PyAny>) -> PyResult<bool> {
        Ok(self.built.might_contain(&literal_bytes(literal)?))
    }

    /// Each of `literals` tested against the filter, beside what an exact
    /// search of the corpus finds, so a false positive reads as one.
    #[pyo3(signature = (*literals))]
    fn test(&self, py: Python<'_>, literals: Vec<Bound<'_, PyAny>>) -> PyResult<Vec<LiteralTest>> {
        let mut out = Vec::with_capacity(literals.len());
        for literal in &literals {
            let bytes = literal_bytes(literal)?;
            let might_occur = self.built.might_contain(&bytes);
            let occurs = might_occur && py.detach(|| trex::byte_simd::contains(&self.corpus, &bytes));
            out.push(LiteralTest { literal: literal.clone().unbind(), filter: self.filter, might_occur, occurs });
        }
        Ok(out)
    }

    /// Every filter's contract probed over the corpus: substrings of it,
    /// which each must report as present, and byte strings found nowhere in
    /// it, the share of which a filter rejects being the scanning it saves.
    fn verify(&self, py: Python<'_>) -> Vec<FilterCheck> {
        py.detach(|| trex::prefilter::verify(&self.corpus))
            .into_iter()
            .map(|check| FilterCheck {
                filter: check.name,
                present_probes: check.present,
                false_negatives: check.false_negatives,
                absent_probes: check.absent,
                absent_rejected: check.rejected,
            })
            .collect()
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("Prefilter(filter={}, bytes={})", repr_of(py, self.filter)?, self.bytes))
    }
}

/// One type the bytes read as, with the evidence for it.
#[pyclass(frozen, module = "trex")]
pub(crate) struct DetectedType {
    /// The type's name: `"png"`, `"json"`, `"text"` and the rest.
    #[pyo3(get)]
    name: String,
    /// What the type is, in a few words.
    #[pyo3(get)]
    what: String,
    /// The category of data it is: `"text"`, `"audio"`, `"music"`,
    /// `"image"`, `"video"`, `"model"`, `"code"`, `"executable"`, `"document"`,
    /// `"database"`, `"archive"`, `"compressed"`, `"encoded"`, `"random"`,
    /// `"font"` or `"data"`.
    #[pyo3(get)]
    category: String,
    /// How strongly the evidence holds it, strongest first: `"read"`,
    /// `"confirmed"`, `"signature"`, `"measured"` or `"structure"`.
    #[pyo3(get)]
    strength: String,
    /// What its header or its structure says of the bytes, under the names
    /// its category documents: each an `int`, a `float`, a `str` or a
    /// `bool`.
    fields: Py<PyDict>,
    /// The readings that point to it, each a short phrase whose offsets count
    /// bytes from the start of the bytes the type was read in.
    #[pyo3(get)]
    evidence: Vec<String>,
    /// The lens that reads the type, `None` where TREX has none.
    #[pyo3(get)]
    lens: Option<String>,
    /// What the lens unwraps the bytes into, detected in turn and counted in
    /// bytes; `None` where the lens unwraps nothing.
    #[pyo3(get)]
    inner: Option<Py<Detection>>,
}

#[pymethods]
impl DetectedType {
    /// The type as a plain dict of its fields, `inner` as a dict too.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("name", &self.name)?;
        d.set_item("what", &self.what)?;
        d.set_item("category", &self.category)?;
        d.set_item("strength", &self.strength)?;
        d.set_item("fields", self.fields.bind(py).copy()?)?;
        d.set_item("evidence", &self.evidence)?;
        d.set_item("lens", &self.lens)?;
        match &self.inner {
            Some(inner) => d.set_item("inner", inner.get().to_dict(py)?)?,
            None => d.set_item("inner", py.None())?,
        }
        Ok(d)
    }

    /// What its header or its structure says of the bytes, under the names
    /// its category documents, as a dict of its own: each value an `int`, a
    /// `float`, a `str` or a `bool`.
    #[getter]
    fn fields<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        self.fields.bind(py).copy()
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "DetectedType(name={}, category={}, strength={})",
            repr_of(py, &self.name)?,
            repr_of(py, &self.category)?,
            repr_of(py, &self.strength)?
        ))
    }
}

/// A region of an input that reads as a type of its own.
#[pyclass(frozen, module = "trex")]
pub(crate) struct DetectedRegion {
    /// Where it starts, in the input's units.
    #[pyo3(get)]
    start: usize,
    /// Where it ends, exclusive, in the input's units.
    #[pyo3(get)]
    end: usize,
    /// The types it reads as, strongest first.
    #[pyo3(get)]
    types: Vec<Py<DetectedType>>,
    /// The regions found inside it that read as a type of their own, in the
    /// order they start.
    #[pyo3(get)]
    regions: Vec<Py<DetectedRegion>>,
}

#[pymethods]
impl DetectedRegion {
    /// The region as a plain dict of its fields, its types and the regions
    /// inside it as dicts.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("start", self.start)?;
        d.set_item("end", self.end)?;
        let types = self.types.iter().map(|t| t.get().to_dict(py)).collect::<PyResult<Vec<_>>>()?;
        d.set_item("types", types)?;
        let regions = self.regions.iter().map(|r| r.get().to_dict(py)).collect::<PyResult<Vec<_>>>()?;
        d.set_item("regions", regions)?;
        Ok(d)
    }

    fn __repr__(&self) -> String {
        let names: Vec<&str> = self.types.iter().map(|t| t.get().name.as_str()).collect();
        format!("DetectedRegion(start={}, end={}, types={names:?})", self.start, self.end)
    }
}

/// What an input is: the types the whole of it reads as and the regions
/// inside it that read as a type of their own.
#[pyclass(frozen, module = "trex")]
pub(crate) struct Detection {
    /// How long the input is, in its units.
    #[pyo3(get)]
    len: usize,
    /// The types the whole input reads as, strongest first; the last says
    /// whether it is text or binary data.
    #[pyo3(get)]
    types: Vec<Py<DetectedType>>,
    /// The regions of the input in order, every unit in one; empty where
    /// the whole input is one region holding no other.
    #[pyo3(get)]
    regions: Vec<Py<DetectedRegion>>,
    report: Vec<String>,
}

#[pymethods]
impl Detection {
    /// The lines `trex detect` prints for the input, its offsets counting
    /// bytes.
    fn lines(&self) -> Vec<String> {
        self.report.clone()
    }

    /// The detection as a plain dict of its fields, its types and regions as
    /// dicts.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("len", self.len)?;
        let types = self.types.iter().map(|t| t.get().to_dict(py)).collect::<PyResult<Vec<_>>>()?;
        d.set_item("types", types)?;
        let regions = self.regions.iter().map(|r| r.get().to_dict(py)).collect::<PyResult<Vec<_>>>()?;
        d.set_item("regions", regions)?;
        Ok(d)
    }

    fn __repr__(&self) -> String {
        let names: Vec<&str> = self.types.iter().map(|t| t.get().name.as_str()).collect();
        format!("Detection(len={}, types={names:?}, regions={})", self.len, self.regions.len())
    }
}

/// `t` as Python objects; what its lens unwraps is counted in bytes.
fn detected_type(py: Python<'_>, t: &trex::detect::DetectedType) -> PyResult<Py<DetectedType>> {
    let inner = match &t.inner {
        Some(found) => Some(Py::new(py, detection_of(py, found, &mut Offsets::new(&[], OffsetUnit::Bytes))?)?),
        None => None,
    };
    let fields = PyDict::new(py);
    for f in &t.fields {
        match &f.value {
            FieldValue::Integer(n) => fields.set_item(f.name, *n)?,
            FieldValue::Number(v) => fields.set_item(f.name, *v)?,
            FieldValue::Text(s) => fields.set_item(f.name, s.as_str())?,
            FieldValue::Flag(b) => fields.set_item(f.name, *b)?,
        }
    }
    Py::new(
        py,
        DetectedType {
            name: t.name.to_string(),
            what: t.what.to_string(),
            category: t.category.label().to_string(),
            strength: t.strength.label().to_string(),
            fields: fields.unbind(),
            evidence: t.evidence.clone(),
            lens: t.lens.map(str::to_string),
            inner,
        },
    )
}

/// `r` as Python objects, its span and the spans of the regions inside it
/// read through `units`.
fn region_of(py: Python<'_>, r: &trex::detect::DetectedRegion, units: &mut Offsets<'_>) -> PyResult<Py<DetectedRegion>> {
    let types = r.types.iter().map(|t| detected_type(py, t)).collect::<PyResult<Vec<_>>>()?;
    let (start, end) = (units.at(r.start), units.at(r.end));
    let regions = r.regions.iter().map(|inner| region_of(py, inner, units)).collect::<PyResult<Vec<_>>>()?;
    Py::new(py, DetectedRegion { start, end, types, regions })
}

/// `found` as Python objects, the length and each region's span read through
/// `units`.
fn detection_of(py: Python<'_>, found: &trex::detect::Detection, units: &mut Offsets<'_>) -> PyResult<Detection> {
    let types = found.types.iter().map(|t| detected_type(py, t)).collect::<PyResult<Vec<_>>>()?;
    let regions = found.regions.iter().map(|r| region_of(py, r, units)).collect::<PyResult<Vec<_>>>()?;
    Ok(Detection { len: units.at(found.len), types, regions, report: found.lines() })
}

/// What `text`, a str or bytes, or the file at `path=` is: the types its
/// bytes read as, strongest first, each with its evidence and the lens that
/// reads it, and the regions inside it that read as a type of their own. A
/// file is read as its bytes are, binary included, kept in memory where they
/// fit, else copied once into a spill file. The path can also name a file
/// inside an archive or a section of a program, as `trex.files` lists it. The
/// length and a region's span count characters of a str and bytes otherwise;
/// the evidence, and what a lens unwraps, count bytes.
#[pyfunction]
#[pyo3(signature = (text = None, *, path = None))]
pub(crate) fn detect(py: Python<'_>, text: Option<&Bound<'_, PyAny>>, path: Option<PathBuf>) -> PyResult<Detection> {
    match (text, &path) {
        (Some(obj), None) => {
            let given = crate::input::Given::of(obj)?;
            // A buffer or a map is read from one copy of its bytes, which
            // the detection reads in many passes.
            let held = given.held(py);
            let input = held.input();
            let bytes = input.bytes();
            // Through a `trex.Input` the detection reads the readings kept of
            // the input, and keeps the ones it makes.
            let found = py.detach(|| match given.kept() {
                Some(kept) => trex::detect::detect_in(&kept.whole(bytes, held.copied())),
                None => trex::detect::detect(bytes),
            });
            detection_of(py, &found, &mut Offsets::new(bytes, input.unit()))
        }
        (None, Some(p)) => {
            let source = crate::source_at(py, p, trex::files::Contents::Stored)?;
            let read = py
                .detach(|| trex::files::read_bytes(&source))
                .map_err(|e| PyOSError::new_err(format!("{}: {e}", p.display())))?;
            let found = py.detach(|| match &source {
                trex::files::Source::Member { fields, .. } => trex::detect::detect_member(&read, fields),
                trex::files::Source::File(_) | trex::files::Source::Stdin => trex::detect::detect(&read),
            });
            detection_of(py, &found, &mut Offsets::new(&read, OffsetUnit::Bytes))
        }
        (Some(_), Some(_)) | (None, None) => {
            Err(PyTypeError::new_err("give the text, a str or bytes, or path=, a file's path; one of them"))
        }
    }
}
