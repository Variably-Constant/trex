//! Declarations a pattern reads by name, held in a `Library`, the shipped
//! atoms every pattern reads without one, the rules a library declares, and
//! the tokens an input is read as under a library.

use std::path::PathBuf;
use std::sync::Arc;

use pyo3::exceptions::{PyMemoryError, PyOSError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyString};
use trex::declarations::{AtomDecl, DeclareError, Form, Kept};
use trex::spill::{ReadError, ReadErrorKind};

use crate::{Input, Match, units_of};

/// A declaration refused, as the Python error that says why: a pattern file
/// or a directory that cannot be read is an `OSError`, the rest a
/// `ValueError`.
pub(crate) fn declare_error(e: &DeclareError) -> PyErr {
    match e {
        DeclareError::Exists { name } => PyValueError::new_err(format!(
            "an atom named {name} is already declared here; replace=True replaces it"
        )),
        DeclareError::Read { .. } | DeclareError::ReadDir { .. } => PyOSError::new_err(e.to_string()),
        DeclareError::LineBreak { .. }
        | DeclareError::Backtick
        | DeclareError::NoKeyword { .. }
        | DeclareError::NoPatternFile { .. }
        | DeclareError::Refused(_) => PyValueError::new_err(e.to_string()),
    }
}

/// A reading stopped, as the Python error of its kind that says why: bytes
/// that break the format, or a setting not taken, are a `ValueError`; memory
/// the system refused is a `MemoryError`; a spill store it refused is an
/// `OSError`.
pub(crate) fn read_error(e: &ReadError) -> PyErr {
    read_error_saying(e, e.to_string())
}

/// [`read_error`] that says `words` in place of the error's own.
pub(crate) fn read_error_saying(e: &ReadError, words: String) -> PyErr {
    match e.kind() {
        ReadErrorKind::Invalid => PyValueError::new_err(words),
        ReadErrorKind::Memory => PyMemoryError::new_err(words),
        ReadErrorKind::Store => PyOSError::new_err(words),
    }
}

/// `s` as Python's `repr` writes a str.
pub(crate) fn repr_of(py: Python<'_>, s: &str) -> PyResult<String> {
    Ok(PyString::new(py, s).repr()?.to_string())
}

/// `path` as an absolute path, so a library built again after the working
/// directory changes reads the same file.
fn absolute(path: &std::path::Path) -> PyResult<PathBuf> {
    std::path::absolute(path).map_err(|e| PyOSError::new_err(format!("{}: {e}", path.display())))
}

/// One declared atom.
#[pyclass(frozen, module = "trex")]
pub(crate) struct Atom {
    /// The name a pattern reads it by, as `\{name}`.
    #[pyo3(get)]
    name: String,
    /// What it declares: `"shape"`, `"shape-after"`, `"kind"`, `"let"` or
    /// `"rule"`.
    #[pyo3(get)]
    form: &'static str,
    /// The byte-pattern or pattern the declaration gives.
    #[pyo3(get)]
    definition: String,
    /// Where it was declared: `"library"`, the pattern file's path, or
    /// `"shipped"`.
    #[pyo3(get)]
    source: String,
    /// What a shipped atom matches; empty for any other.
    #[pyo3(get)]
    description: String,
}

#[pymethods]
impl Atom {
    /// The atom as a plain dict of its fields.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("name", &self.name)?;
        d.set_item("form", self.form)?;
        d.set_item("definition", &self.definition)?;
        d.set_item("source", &self.source)?;
        d.set_item("description", &self.description)?;
        Ok(d)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Atom(name={}, form={}, source={})",
            repr_of(py, &self.name)?,
            repr_of(py, self.form)?,
            repr_of(py, &self.source)?
        ))
    }
}

/// The outcome of one `test` line: an atom's expectations, run against what
/// the library finally declares.
#[pyclass(frozen, module = "trex")]
pub(crate) struct AtomTest {
    /// The atom the line tests.
    #[pyo3(get)]
    name: String,
    /// Whether every expectation on the line held.
    #[pyo3(get)]
    passed: bool,
    /// Texts the atom must match whole.
    #[pyo3(get)]
    accepts: Vec<String>,
    /// Texts the atom must match nowhere.
    #[pyo3(get)]
    rejects: Vec<String>,
    /// What TREX reported for each expectation that failed.
    #[pyo3(get)]
    failures: Vec<String>,
    /// The pattern file the line is in; `None` for one declared here.
    #[pyo3(get)]
    file: Option<String>,
}

#[pymethods]
impl AtomTest {
    /// The outcome as a plain dict of its fields.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("name", &self.name)?;
        d.set_item("passed", self.passed)?;
        d.set_item("accepts", &self.accepts)?;
        d.set_item("rejects", &self.rejects)?;
        d.set_item("failures", &self.failures)?;
        d.set_item("file", &self.file)?;
        Ok(d)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("AtomTest(name={}, passed={})", repr_of(py, &self.name)?, if self.passed { "True" } else { "False" }))
    }
}

/// The outcome of one `test lens` line: a declared lens's expectations, run
/// against what the library finally declares.
#[pyclass(frozen, module = "trex")]
pub(crate) struct LensTest {
    /// The lens the line tests.
    #[pyo3(get)]
    name: String,
    /// Whether every expectation on the line held.
    #[pyo3(get)]
    passed: bool,
    accepts: Vec<Vec<u8>>,
    rejects: Vec<Vec<u8>>,
    /// What TREX reported for each expectation that failed.
    #[pyo3(get)]
    failures: Vec<String>,
    /// The pattern file the line is in; `None` for one declared here.
    #[pyo3(get)]
    file: Option<String>,
}

#[pymethods]
impl LensTest {
    /// Inputs the lens must read.
    #[getter]
    fn accepts<'py>(&self, py: Python<'py>) -> Vec<Bound<'py, PyBytes>> {
        self.accepts.iter().map(|input| PyBytes::new(py, input)).collect()
    }

    /// Inputs no way through the lens may read.
    #[getter]
    fn rejects<'py>(&self, py: Python<'py>) -> Vec<Bound<'py, PyBytes>> {
        self.rejects.iter().map(|input| PyBytes::new(py, input)).collect()
    }

    /// The outcome as a plain dict of its fields.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("name", &self.name)?;
        d.set_item("passed", self.passed)?;
        d.set_item("accepts", self.accepts(py))?;
        d.set_item("rejects", self.rejects(py))?;
        d.set_item("failures", &self.failures)?;
        d.set_item("file", &self.file)?;
        Ok(d)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("LensTest(name={}, passed={})", repr_of(py, &self.name)?, if self.passed { "True" } else { "False" }))
    }
}

/// A lens a lens expression can name, as `trex.lenses()` lists it.
#[pyclass(frozen, module = "trex")]
pub(crate) struct Lens {
    /// The name an expression reads it by.
    #[pyo3(get)]
    name: String,
    /// `"cut"`, `"unwrap"` or `"mixed"`: whether its ways through end in a
    /// cut.
    #[pyo3(get)]
    kind: String,
    /// Where it comes from: `"shipped"`, `"library"`, or the pattern file
    /// declaring it.
    #[pyo3(get)]
    source: String,
    /// What it reads: a shipped lens's description, or a declared lens's
    /// expression as written.
    #[pyo3(get)]
    what: String,
}

#[pymethods]
impl Lens {
    /// The lens as a plain dict of its fields.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("name", &self.name)?;
        d.set_item("kind", &self.kind)?;
        d.set_item("source", &self.source)?;
        d.set_item("what", &self.what)?;
        Ok(d)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("Lens(name={}, kind={})", repr_of(py, &self.name)?, repr_of(py, &self.kind)?))
    }
}

/// The lenses a lens expression can name: the ones TREX ships, then the
/// ones `lib=` declares, each with its kind, its source and what it reads.
#[pyfunction]
#[pyo3(signature = (lib = None))]
pub(crate) fn lenses(lib: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<Lens>> {
    let shapes = crate::shapes_of(lib)?;
    Ok(trex::lens::listing(&shapes)
        .into_iter()
        .map(|l| Lens {
            name: l.name.to_string(),
            kind: l.kind.label().to_string(),
            source: match l.origin {
                trex::lens::Origin::Shipped => "shipped".to_string(),
                trex::lens::Origin::Declared(Some(path)) => path.display().to_string(),
                trex::lens::Origin::Declared(None) => "library".to_string(),
            },
            what: l.what.to_string(),
        })
        .collect())
}

/// How serious a rule's finding is, as Python names it.
pub(crate) fn severity_name(s: trex::Severity) -> &'static str {
    match s {
        trex::Severity::Error => "error",
        trex::Severity::Warning => "warning",
        trex::Severity::Note => "note",
    }
}

/// One rule as its declaration makes it.
#[pyclass(frozen, module = "trex")]
pub(crate) struct Rule {
    /// The rule's name, the id a finding is reported under.
    #[pyo3(get)]
    name: String,
    /// How serious a finding is: `"error"`, `"warning"` or `"note"`.
    #[pyo3(get)]
    severity: &'static str,
    /// What a finding says: a report template rendered at each match.
    #[pyo3(get)]
    message: String,
    /// What the rule matches, as written.
    #[pyo3(get)]
    pattern: String,
    /// The template a fix renders in the match's place; `None` where the
    /// rule has none.
    #[pyo3(get)]
    fix: Option<String>,
    /// The globs the inputs the rule reads are kept or dropped by; every
    /// input where there are none.
    #[pyo3(get)]
    files: Vec<String>,
    /// The rule's `meta.KEY = VALUE` lines.
    #[pyo3(get)]
    meta: Py<PyDict>,
    /// The values `meta.tags` lists.
    #[pyo3(get)]
    tags: Vec<String>,
    /// The pattern file the rule is in; `None` for one declared here.
    #[pyo3(get)]
    file: Option<String>,
    /// The line the rule opens on, counting from 1.
    #[pyo3(get)]
    line: usize,
}

impl Rule {
    pub(crate) fn of(py: Python<'_>, rule: &trex::Rule) -> PyResult<Rule> {
        let meta = PyDict::new(py);
        for (k, v) in &rule.meta {
            meta.set_item(k, v)?;
        }
        Ok(Rule {
            name: rule.name.clone(),
            severity: severity_name(rule.severity),
            message: rule.message.clone(),
            pattern: rule.source.clone(),
            fix: rule.fix.clone(),
            files: rule.files.clone(),
            meta: meta.unbind(),
            tags: rule.tags(),
            file: rule.file.as_ref().map(|p| p.display().to_string()),
            line: rule.line,
        })
    }
}

#[pymethods]
impl Rule {
    /// The rule as a plain dict of its fields, `meta` a copy.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("name", &self.name)?;
        d.set_item("severity", self.severity)?;
        d.set_item("message", &self.message)?;
        d.set_item("pattern", &self.pattern)?;
        d.set_item("fix", &self.fix)?;
        d.set_item("files", &self.files)?;
        d.set_item("meta", self.meta.bind(py).copy()?)?;
        d.set_item("tags", &self.tags)?;
        d.set_item("file", &self.file)?;
        d.set_item("line", self.line)?;
        Ok(d)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("Rule(name={}, severity={})", repr_of(py, &self.name)?, repr_of(py, self.severity)?))
    }
}

/// A set of declarations: shapes the lexer tries, kinds fused from patterns,
/// named sub-patterns and rules, which a pattern reads by name as `\{name}`.
/// A pattern given `lib=` this library reads what it declares.
///
/// `Library.shipped()` is the shipped atoms, which every pattern reads with
/// no library: a listing to iterate and `test()`, refusing declarations.
#[pyclass(module = "trex")]
pub(crate) struct Library {
    decls: trex::Declarations,
    /// Whether this is the read-only listing of the shipped atoms.
    shipped: bool,
    /// How this library's rules read a file where they are raw searches,
    /// `None` for token patterns.
    raw_read: Option<trex::files::ReadAs>,
}

impl Library {
    /// The set a pattern given this library reads.
    pub(crate) fn shapes(&self) -> trex::ShapeSet {
        self.decls.set().clone()
    }

    /// A library whose every pattern reads as `bytes=` and `decode=` say.
    fn reading(bytes: bool, decode: bool) -> PyResult<Library> {
        let raw_read = crate::raw_read_of(bytes, decode, false)?;
        let decls = if raw_read.is_some() { trex::Declarations::raw() } else { trex::Declarations::new() };
        Ok(Library { decls, shipped: false, raw_read })
    }

    /// Refuses a change to the shipped listing.
    fn writable(&self) -> PyResult<()> {
        if self.shipped {
            return Err(PyTypeError::new_err(
                "the shipped library is read-only; trex.Library() makes one to declare into",
            ));
        }
        Ok(())
    }

    fn add(&mut self, atom: &AtomDecl<'_>, replace: bool) -> PyResult<()> {
        self.writable()?;
        let here = std::env::current_dir().map_err(|e| PyOSError::new_err(format!("the working directory: {e}")))?;
        self.decls.add(atom, Some(here), replace).map_err(|e| declare_error(&e))
    }

    fn atom_list(&self) -> PyResult<Vec<Atom>> {
        if self.shipped {
            return Ok(trex::library::entries()
                .iter()
                .map(|e| Atom {
                    name: e.name.to_string(),
                    form: if e.is_kind() { "kind" } else { "let" },
                    definition: String::new(),
                    source: "shipped".to_string(),
                    description: e.what.to_string(),
                })
                .collect());
        }
        Ok(self
            .decls
            .atoms()
            .map_err(|e| declare_error(&e))?
            .into_iter()
            .map(|a| Atom {
                name: a.name,
                form: a.form.keyword(),
                definition: a.definition,
                source: match &a.file {
                    Some(file) => file.display().to_string(),
                    None => "library".to_string(),
                },
                description: String::new(),
            })
            .collect())
    }
}

#[pymethods]
impl Library {
    /// An empty library. `bytes=True` reads every pattern declared here as a
    /// regular expression, as `Pattern(source, bytes=True)` does: a `let` line
    /// and a rule's patterns alike, and a shape, a kind or a lens is refused
    /// naming why. Its rules read a file as such a pattern does, and
    /// `decode=True` reads the file decoded, as a scan does.
    #[new]
    #[pyo3(signature = (*, bytes = false, decode = false))]
    fn new(bytes: bool, decode: bool) -> PyResult<Self> {
        Library::reading(bytes, decode)
    }

    /// A library declaring what the pattern files `paths` say, each a str
    /// or an `os.PathLike`, in order, a directory as every `.trex` file
    /// under it in path order. `bytes=` and `decode=` read as they do for
    /// `Library()`.
    #[staticmethod]
    #[pyo3(signature = (*paths, bytes = false, decode = false))]
    fn load(paths: Vec<PathBuf>, bytes: bool, decode: bool) -> PyResult<Library> {
        let mut lib = Library::reading(bytes, decode)?;
        lib.include(paths)?;
        Ok(lib)
    }

    /// The atoms TREX ships, which every pattern reads with no library: to
    /// iterate, each with what it matches, and to `test()`. It takes no
    /// declarations.
    #[staticmethod]
    fn shipped() -> Library {
        Library { decls: trex::Declarations::new(), shipped: true, raw_read: None }
    }

    /// Declares a shape: a bounded byte-pattern the lexer tries at each
    /// position before its built-in recognizers, or with `after=True` only
    /// where none of them matched, as `[A-Z]{2,4}-\d{1,4}`. The byte-pattern
    /// takes escapes such as `\d`, `\a` and `\h`, and classes such as
    /// `[\a\d]` and `[[:alnum:]]`. It matches whole words only, unless
    /// `prefix=True` lets it be the start of a longer word. `accepts` and
    /// `rejects` are texts it must match whole and match nowhere, which
    /// `test()` checks. A name declared here already raises `ValueError`
    /// unless `replace=True`.
    #[pyo3(signature = (name, bytepat, *, after = false, prefix = false, accepts = Vec::new(), rejects = Vec::new(), replace = false))]
    // The seven are the call's own arguments, each read once here.
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    fn shape(
        &mut self,
        name: &str,
        bytepat: &str,
        after: bool,
        prefix: bool,
        accepts: Vec<String>,
        rejects: Vec<String>,
        replace: bool,
    ) -> PyResult<()> {
        let form = if after { Form::ShapeAfter } else { Form::Shape };
        self.add(&AtomDecl { name, form, definition: bytepat, prefix, accepts: &accepts, rejects: &rejects }, replace)
    }

    /// Declares a kind: a pattern whose every match, after the lex, becomes
    /// one token of this kind. The keywords are `shape`'s.
    #[pyo3(signature = (name, pattern, *, accepts = Vec::new(), rejects = Vec::new(), replace = false))]
    fn kind(
        &mut self,
        name: &str,
        pattern: &str,
        accepts: Vec<String>,
        rejects: Vec<String>,
        replace: bool,
    ) -> PyResult<()> {
        self.add(&AtomDecl { name, form: Form::Kind, definition: pattern, prefix: false, accepts: &accepts, rejects: &rejects }, replace)
    }

    /// Declares a named sub-pattern, read in place wherever `\{name}`
    /// appears. The keywords are `shape`'s.
    #[pyo3(name = "let", signature = (name, pattern, *, accepts = Vec::new(), rejects = Vec::new(), replace = false))]
    fn let_(
        &mut self,
        name: &str,
        pattern: &str,
        accepts: Vec<String>,
        rejects: Vec<String>,
        replace: bool,
    ) -> PyResult<()> {
        self.add(&AtomDecl { name, form: Form::Let, definition: pattern, prefix: false, accepts: &accepts, rejects: &rejects }, replace)
    }

    /// Declares one line as a pattern file writes it: `shape`,
    /// `shape-after`, `kind`, `let` or `rule`, or a line adding to one, a
    /// `test` or `fields` line or a rule's `fix`, `meta`, `files`, `unless`,
    /// `record`, `record-start` or `record-span` line. A relative `@file`
    /// in it is read from the working directory as it is now. A refused
    /// line raises `ValueError` and leaves the library as it was.
    fn declare(&mut self, line: &str) -> PyResult<()> {
        self.writable()?;
        let here = std::env::current_dir().map_err(|e| PyOSError::new_err(format!("the working directory: {e}")))?;
        self.decls.declare(line, Some(here)).map_err(|e| declare_error(&e))
    }

    /// Declares a lens: a lens expression a later expression reads by
    /// `name`, over the lenses TREX ships and the ones declared before it,
    /// as a `lens NAME = EXPR` line does. A lens declared here under `name`
    /// already raises `ValueError` unless `replace=True`.
    #[pyo3(signature = (name, expr, *, replace = false))]
    fn lens(&mut self, name: &str, expr: &str, replace: bool) -> PyResult<()> {
        self.writable()?;
        self.decls.add_lens(name, expr, replace).map_err(|e| declare_error(&e))
    }

    /// Declares what the pattern files `paths` say, in order, a directory as
    /// every `.trex` file under it in path order, each in place of an
    /// earlier import of the same file, so including one again reads its
    /// current text. A directory with no `.trex` file under it raises
    /// `ValueError`.
    #[pyo3(signature = (*paths))]
    fn include(&mut self, paths: Vec<PathBuf>) -> PyResult<()> {
        self.writable()?;
        let paths = paths.iter().map(|p| absolute(p)).collect::<PyResult<Vec<_>>>()?;
        self.decls.include(&paths).map_err(|e| declare_error(&e))
    }

    /// Takes atoms out by name, each with the lines declared here that add
    /// to it (its `test` lines, a rule's `fix` and `meta`), and the atoms of
    /// included pattern files by path, as one change, so atoms that read one
    /// another go together. A
    /// path takes out the file it is, or every file included from under a
    /// directory. An `os.PathLike` is a path, and so is a str naming an
    /// included file or a directory one was included from under; any other
    /// str is a name. Where one cannot be taken out, or an atom that would
    /// stay reads one taken out, `ValueError` says why and nothing is taken
    /// out.
    #[pyo3(signature = (*items))]
    fn remove(&mut self, items: Vec<Bound<'_, PyAny>>) -> PyResult<()> {
        self.writable()?;
        let included = self.decls.files();
        let mut names = Vec::new();
        let mut files = Vec::new();
        for item in &items {
            if item.is_instance_of::<PyString>() {
                let given: String = item.extract()?;
                let path = absolute(std::path::Path::new(&given))?;
                if included.iter().any(|f| f.starts_with(&path)) { files.push(path) } else { names.push(given) }
            } else {
                let path: PathBuf = item.extract().map_err(|e: PyErr| {
                    PyTypeError::new_err(format!("remove() takes atom names and pattern file paths: {e}"))
                })?;
                files.push(absolute(&path)?);
            }
        }
        let mut next = self.decls.clone();
        let kept = next.remove(&names, &files).map_err(|e| declare_error(&e))?;
        if !kept.is_empty() {
            let why: Vec<String> = kept
                .iter()
                .map(|k| match k {
                    Kept::InFile { name, file } => {
                        format!("{name} is declared by {}; removing that file takes it out", file.display())
                    }
                    Kept::NoName { name } => format!("no atom named {name} is declared here"),
                    Kept::NoFile { file } => format!("nothing included here is {} or under it", file.display()),
                })
                .collect();
            return Err(PyValueError::new_err(why.join("; ")));
        }
        self.decls = next;
        Ok(())
    }

    /// Takes every declaration and every included file out.
    fn clear(&mut self) -> PyResult<()> {
        self.writable()?;
        self.decls.clear();
        Ok(())
    }

    /// Runs every `test` line, in declaration order, and gives one outcome
    /// per line: an AtomTest for an atom's line and a LensTest for a lens's;
    /// the shipped listing runs the shipped atoms' own.
    fn test(&self, py: Python<'_>) -> PyResult<Vec<Py<PyAny>>> {
        let set = if self.shipped {
            let mut shipped = trex::ShapeSet::new();
            for (n, line) in trex::library::TESTS.iter().enumerate() {
                shipped.declare_test(line, n + 1).map_err(|e| PyValueError::new_err(e.msg))?;
            }
            shipped
        } else {
            self.decls.set().clone()
        };
        let failures = set.run_tests();
        let failed = |file: &Option<PathBuf>, line: usize, name: &str| -> Vec<String> {
            failures.iter().filter(|f| f.line == line && f.file == *file && f.name == name).map(|f| f.msg.clone()).collect()
        };
        set.test_lines()
            .iter()
            .map(|line| match line {
                trex::TestLine::Atom(test) => {
                    let failed = failed(&test.file, test.line, &test.name);
                    let outcome = AtomTest {
                        name: test.name.clone(),
                        passed: failed.is_empty(),
                        accepts: test.accepts.clone(),
                        rejects: test.rejects.clone(),
                        failures: failed,
                        file: test.file.as_ref().map(|p| p.display().to_string()),
                    };
                    Ok(Py::new(py, outcome)?.into_any())
                }
                trex::TestLine::Lens(test) => {
                    let failed = failed(&test.file, test.line, &format!("lens {}", test.name));
                    let outcome = LensTest {
                        name: test.name.clone(),
                        passed: failed.is_empty(),
                        accepts: test.accepts.iter().map(|(input, _)| input.clone()).collect(),
                        rejects: test.rejects.clone(),
                        failures: failed,
                        file: test.file.as_ref().map(|p| p.display().to_string()),
                    };
                    Ok(Py::new(py, outcome)?.into_any())
                }
            })
            .collect()
    }

    /// The rules declared, in declaration order.
    #[getter]
    fn rules(&self, py: Python<'_>) -> PyResult<Vec<Rule>> {
        self.decls.set().rules().iter().map(|r| Rule::of(py, r)).collect()
    }

    /// The findings of the rules declared here over `text`, a str or bytes,
    /// or over the files `path=` names, one path or a list of them, a
    /// directory walked as `trex.files` walks one, as `trex scan --rules`
    /// finds them: in position order within each input, then by rule.
    ///
    /// `max_count` keeps the first findings of each input. `head`, `tail`
    /// or `lines` scan only that part of each input, counted in records of
    /// `record`, each finding still placed at the input's own line and
    /// offset. A file holding a NUL byte is passed over unless
    /// `binary=True`; named alone, it raises `ValueError`.
    ///
    /// `longest_end=True` fills each finding's `longest_end`, as
    /// `Pattern.scan` fills a match's. A rule whose message or fix writes
    /// `${longest_end}` or `${0:longest}` asks for its own findings' by itself.
    #[pyo3(signature = (text = None, *, path = None, max_count = None, head = None, tail = None, lines = None, record = "line", hidden = false, no_ignore = false, no_open = false, globs = None, binary = false, longest_end = false))]
    // Each keyword is the call's own, read once here.
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    fn check(
        &self,
        py: Python<'_>,
        text: Option<&Bound<'_, PyAny>>,
        path: Option<crate::PathArg>,
        max_count: Option<usize>,
        head: Option<usize>,
        tail: Option<usize>,
        lines: Option<&str>,
        record: &str,
        hidden: bool,
        no_ignore: bool,
        no_open: bool,
        globs: Option<Vec<String>>,
        binary: bool,
        longest_end: bool,
    ) -> PyResult<Vec<crate::rules::Finding>> {
        let reading =
            crate::rules::Reading::of(head, tail, lines, record, hidden, no_ignore, no_open, globs, binary)?.under(self.raw_read);
        crate::rules::check(py, self, text, path, max_count, longest_end, &reading)
    }

    /// Writes the fixes of the rules declared here into the files `path`
    /// names, as `trex scan --rules --fix` writes them, and gives how many
    /// it wrote. A fix overlapping an earlier one is skipped with a
    /// `TrexWarning`.
    ///
    /// `dry_run=True` writes nothing and gives the unified diff the fixes
    /// would make, with `context` lines around each change. `review=` takes
    /// a callable handed each fix as a `Change`, which answers `True` to
    /// apply it, `False` to skip it, a str to put in its place,
    /// `"template"` or `"skip template"` to apply or skip it and every later
    /// fix of its template, `"all"` to apply it and every fix after it, or
    /// `"quit"` to write nothing; nothing is written until it has answered
    /// for the last. How many fixes a template answer skipped is told as a
    /// `TrexWarning`, and with `show_skipped=True` the position of each.
    /// `head`, `tail` or `lines` fix only that part of each file.
    #[pyo3(signature = (path, *, dry_run = false, context = 3, review = None, show_skipped = false, head = None, tail = None, lines = None, record = "line", hidden = false, no_ignore = false, no_open = false, globs = None, binary = false))]
    // Each keyword is the call's own, read once here.
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    fn fix(
        &self,
        py: Python<'_>,
        path: crate::PathArg,
        dry_run: bool,
        context: usize,
        review: Option<&Bound<'_, PyAny>>,
        show_skipped: bool,
        head: Option<usize>,
        tail: Option<usize>,
        lines: Option<&str>,
        record: &str,
        hidden: bool,
        no_ignore: bool,
        no_open: bool,
        globs: Option<Vec<String>>,
        binary: bool,
    ) -> PyResult<Py<PyAny>> {
        let reading =
            crate::rules::Reading::of(head, tail, lines, record, hidden, no_ignore, no_open, globs, binary)?.under(self.raw_read);
        // A rule's own message says what its finding means, so its review
        // explains nothing under a fix, as the command line's does not.
        let fixing = crate::rules::Fixing { dry_run, context, review, show_skipped, explain: None, reading: &reading };
        crate::rules::fix(py, self, path, &fixing)
    }

    /// Follows the files `path` names as they grow, after each one's
    /// `tail`, its open `lines="A.."` range or the whole of it, and yields
    /// each finding of the rules declared here once nothing that arrives
    /// later can change it. Iterating waits for the files to grow and ends
    /// once `max_count` findings have come from every file; a file
    /// truncated, replaced or removed is told as a `TrexWarning` and read
    /// again from its start, as a new input whose count starts again unless
    /// `keep_count=True` keeps it.
    #[pyo3(signature = (path, *, max_count = None, keep_count = false, tail = None, lines = None, record = "line", hidden = false, no_ignore = false, no_open = false, globs = None, binary = false))]
    // Each keyword is the call's own, read once here.
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    fn follow(
        &self,
        py: Python<'_>,
        path: crate::PathArg,
        max_count: Option<usize>,
        keep_count: bool,
        tail: Option<usize>,
        lines: Option<&str>,
        record: &str,
        hidden: bool,
        no_ignore: bool,
        no_open: bool,
        globs: Option<Vec<String>>,
        binary: bool,
    ) -> PyResult<crate::rules::Follow> {
        let reading =
            crate::rules::Reading::of(None, tail, lines, record, hidden, no_ignore, no_open, globs, binary)?.under(self.raw_read);
        crate::rules::follow(py, self, path, max_count, keep_count, &reading.followed())
    }

    /// The names declared, in declaration order.
    #[getter]
    fn names(&self) -> PyResult<Vec<String>> {
        Ok(self.atom_list()?.into_iter().map(|a| a.name).collect())
    }

    /// The pattern files included, in order, as absolute paths.
    #[getter]
    fn files(&self) -> Vec<String> {
        self.decls.files().iter().map(|f| f.display().to_string()).collect()
    }

    fn __iter__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        Ok(PyList::new(py, self.atom_list()?)?.as_any().try_iter()?.into_any())
    }

    fn __len__(&self) -> PyResult<usize> {
        Ok(self.atom_list()?.len())
    }

    fn __contains__(&self, name: &str) -> PyResult<bool> {
        Ok(self.atom_list()?.iter().any(|a| a.name == name))
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        if self.shipped {
            return Ok("Library.shipped()".to_string());
        }
        Ok(format!("Library(names={})", PyList::new(py, self.names()?)?.repr()?))
    }
}

/// One token as the lexer read it.
#[pyclass(frozen, module = "trex")]
pub(crate) struct Token {
    /// The token's kind: `"number"`, `"word"`, `"quoted"`, `"ip"` and the
    /// rest, `"open"` and `"close"` for a bracket, or the name a declared
    /// shape or kind gave it.
    #[pyo3(get)]
    kind: String,
    /// Where it starts, in the input's units.
    #[pyo3(get)]
    start: usize,
    /// Where it ends, exclusive, in the input's units.
    #[pyo3(get)]
    end: usize,
    /// Where it starts in the input itself, past every lens that unwrapped
    /// it: characters of a str, bytes of bytes and of a file.
    #[pyo3(get)]
    source_start: usize,
    /// Where it ends in the input itself, exclusive, in the same units.
    #[pyo3(get)]
    source_end: usize,
    /// Its text, in the input's type.
    #[pyo3(get)]
    text: Py<PyAny>,
    /// Its text parsed as its kind, as `Match.value` gives a saved value;
    /// `None` where the kind has no value.
    #[pyo3(get)]
    value: Py<PyAny>,
    /// The member of a container the token was read from, `.text` for the
    /// code section of an executable, `dir/file` for a member of an archive;
    /// `None` for a token of the input or the file itself.
    #[pyo3(get)]
    member: Option<String>,
    /// The row the token is in, as a number written out when read.
    row: Option<i64>,
    /// The name of the column of the cell the token is in, one text shared
    /// by the column's tokens.
    column: Option<Arc<str>>,
    /// The token's path, held as the reading's steps and written out when
    /// read.
    path: Option<trex::paths::Path>,
    /// Over a MIDI event stream, the token's place and an event's own
    /// fields: `track`, `tick` and `time` in seconds for every token, and
    /// for an event its `channel`, `pitch`, `velocity`, `controller`,
    /// `tempo`, `len` and the rest by its class; over the bits cut and the
    /// pixels cut, an atom's or a pixel's place `x` and `y`, its first `bit`
    /// and its `width`, with the `color` beside a palette index or inks;
    /// empty elsewhere.
    #[pyo3(get)]
    fields: Py<PyDict>,
}

#[pymethods]
impl Token {
    /// Over a JSON text, the token's path as a JSON Pointer, a JSON Lines
    /// record's led by its line; over a table, `/row/column`; over an XML
    /// document, its XPath as lxml writes one; over a YAML stream, a JSON
    /// Pointer whose first step is its document's number; over a DICOM data
    /// set, its element's PS3.6 keywords and item numbers, a tag the registry
    /// has no keyword for as its eight hex digits; `None` elsewhere.
    #[getter]
    fn path(&self) -> Option<String> {
        self.path.as_ref().map(trex::paths::Path::text)
    }

    /// Over a database member, the row the token is in: its rowid, or its
    /// number from 1 where the row has none; `None` elsewhere.
    #[getter]
    fn row(&self) -> Option<String> {
        self.row.map(|row| row.to_string())
    }

    /// Over a database member, the column of the cell the token is in;
    /// `None` for a rowid and elsewhere.
    #[getter]
    fn column(&self) -> Option<String> {
        self.column.as_deref().map(str::to_string)
    }

    /// The token as a plain dict of its fields.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("kind", &self.kind)?;
        d.set_item("start", self.start)?;
        d.set_item("end", self.end)?;
        d.set_item("source_start", self.source_start)?;
        d.set_item("source_end", self.source_end)?;
        d.set_item("text", self.text.bind(py))?;
        d.set_item("value", self.value.bind(py))?;
        d.set_item("member", self.member.as_deref())?;
        d.set_item("row", self.row())?;
        d.set_item("column", self.column())?;
        d.set_item("path", self.path.as_ref().map(trex::paths::Path::text))?;
        d.set_item("fields", self.fields.bind(py))?;
        Ok(d)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!(
            "Token(kind={}, start={}, end={}, text={})",
            repr_of(py, &self.kind)?,
            self.start,
            self.end,
            self.text.bind(py).repr()?
        ))
    }
}

/// One supertoken of a reading: a unit of the cut's partition or of one of
/// its layers, with what its fold says.
#[pyclass(module = "trex", frozen)]
#[derive(Debug)]
pub struct Unit {
    /// The layer the unit is in: `supertokens` for the partition, else the
    /// layer's name, `cells`, `text`, `pages`, `subtrees`, `keys`, `rows`,
    /// `waves`, `functions`, `prologues`; with `layer=`, the layer it names,
    /// `role`, `line`, `sentence`, `clause`, `paragraph` or `document`.
    #[pyo3(get)]
    layer: String,
    /// The unit's role: `row`, `cell`, `page`, `wave`, `function` and the
    /// rest.
    #[pyo3(get)]
    role: String,
    /// Where it starts, in the input's units.
    #[pyo3(get)]
    start: usize,
    /// Where it ends, exclusive, in the input's units.
    #[pyo3(get)]
    end: usize,
    /// What its fold says, each value as its text: a cell's `column`, `type`
    /// and `value`, a row's `rowid`, `cells`, `bytes`, `page`, `origin` and
    /// each `rank.INDEX`, a page's and a subtree's counts; `tokens` for a
    /// unit of another cut.
    #[pyo3(get)]
    fields: Py<PyDict>,
    /// The member of a container the unit was read from; `None` for a unit
    /// of the input or the file itself.
    #[pyo3(get)]
    member: Option<String>,
}

#[pymethods]
impl Unit {
    /// The unit as a plain dict of its fields.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("layer", &self.layer)?;
        d.set_item("role", &self.role)?;
        d.set_item("start", self.start)?;
        d.set_item("end", self.end)?;
        d.set_item("fields", self.fields.bind(py))?;
        d.set_item("member", self.member.as_deref())?;
        Ok(d)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("Unit(layer={}, role={}, start={}, end={})", repr_of(py, &self.layer)?, repr_of(py, &self.role)?, self.start, self.end))
    }
}

/// A field a listing shows beside an event token, as a Python value: an int,
/// a str, or seconds as a float.
fn shown_py(py: Python<'_>, shown: &trex::events::Shown) -> PyResult<Py<PyAny>> {
    Ok(match shown {
        trex::events::Shown::Int(i) => i.into_pyobject(py)?.into_any().unbind(),
        trex::events::Shown::Text(s) => s.into_pyobject(py)?.into_any().unbind(),
        trex::events::Shown::Seconds(ns) => (*ns as f64 / 1e9).into_pyobject(py)?.into_any().unbind(),
    })
}

/// The positions of a reading of atoms as tokens, one a position, `start`
/// and `end` counting positions, with the keys `trex tokens` lists them by:
/// the value, and in the fields the place `x` and `y`, the first `bit`, the
/// `width` and, beside a palette index or inks, the `color`; the text is
/// empty, in `view`'s type, and the source span is in `origin`'s units.
fn atom_tokens(
    py: Python<'_>,
    atoms: &trex::bits::Atoms<'_>,
    shapes: &trex::ShapeSet,
    origin: &Input<'_>,
    view: &Input<'_>,
    member: Option<&str>,
) -> PyResult<Vec<Token>> {
    let mut source_units = units_of(origin);
    let mut out = Vec::new();
    for atom in atoms.listing() {
        let fields = PyDict::new(py);
        fields.set_item("x", atom.place.x)?;
        fields.set_item("y", atom.place.y)?;
        fields.set_item("bit", atom.bit)?;
        fields.set_item("width", atom.width)?;
        if let Some(color) = &atom.color {
            fields.set_item("color", color)?;
        }
        let (from, to) = atom.input;
        let index = atom.index as usize;
        out.push(Token {
            kind: shapes.kind_name(atom.kind),
            start: index,
            end: index + 1,
            source_start: source_units.at(from),
            source_end: source_units.at(to),
            text: view.slice(py, 0, 0),
            value: Match::py_value(py, atom.kind, &atom.value, trex::typed::DurationUnit::Nanoseconds)?,
            member: member.map(str::to_string),
            row: None,
            column: None,
            path: None,
            fields: fields.unbind(),
        });
    }
    Ok(out)
}

/// The units `layer` reads over `reading`'s bytes, as `Unit`s in `view`'s
/// units, each with its length in tokens: cut and counted over the lex an
/// axis reads, the declarations in `shapes` lexing them, so the units are
/// the ones an axis at the supertoken grain reads.
fn layer_units_of_reading(
    py: Python<'_>,
    reading: &trex::lens::Reading,
    view: &Input<'_>,
    member: Option<&str>,
    layer: &trex::supertoken::UnitLayer,
    shapes: &trex::ShapeSet,
) -> PyResult<Vec<Unit>> {
    let lexed = crate::axes::lexed(&reading.bytes, shapes, false);
    let toks = lexed.as_slice();
    let items = layer.units(toks, &reading.bytes);
    let counter = trex::supertoken::TokenCounter::new(toks);
    let mut counts = counter.counts(&items, &trex::spill::Placement::Measured).map_err(PyOSError::new_err)?;
    let mut units = units_of(view);
    let mut out = Vec::with_capacity(items.len());
    for (k, unit) in items.iter().enumerate() {
        let fields = PyDict::new(py);
        fields.set_item("tokens", counts.count(k).to_string())?;
        out.push(Unit {
            layer: layer.name().to_string(),
            role: unit.role.label().to_string(),
            start: units.at(unit.start),
            end: units.at(unit.end),
            fields: fields.unbind(),
            member: member.map(str::to_string),
        });
    }
    Ok(out)
}

/// The supertokens of `reading`, the partition's then each layer's, as
/// `Unit`s in `view`'s units.
fn units_of_reading(py: Python<'_>, reading: &trex::lens::Reading, view: &Input<'_>, member: Option<&str>) -> PyResult<Vec<Unit>> {
    let header = match reading.rows() {
        Some(_) => Some(trex::rows::RowsLayout::header(&reading.bytes).map_err(|e| read_error(&e))?),
        None => None,
    };
    let mut units = units_of(view);
    let mut out = Vec::new();
    let counter = trex::supertoken::TokenCounter::new(reading.flat_tokens());
    let place = trex::spill::Placement::Measured;
    let partition = ("supertokens", reading.supertokens.as_slice(), &reading.folds);
    let layers = reading.layers.iter().map(|l| (l.name.as_ref(), l.units.as_slice(), &l.folds));
    for (layer, items, folds) in std::iter::once(partition).chain(layers) {
        // A layer's counts are made when the first of its units listed by
        // its length in tokens is reached.
        let mut counts = None;
        for (k, unit) in items.iter().enumerate() {
            let fields = PyDict::new(py);
            match (folds.get(k, &reading.bytes), header.as_ref()) {
                (Some(trex::supertoken::UnitFold::Rows(fold)), Some(header)) => {
                    for (name, value) in trex::rows::fold_pairs(&fold, header, &reading.bytes, unit.start) {
                        fields.set_item(name, value)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Events(fold)), _) => {
                    for (name, value) in trex::events::fold_pairs(&fold) {
                        fields.set_item(name, value)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Json(fold)), _) => {
                    for (name, value) in trex::json::fold_pairs(&fold) {
                        fields.set_item(name, value)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Xml(fold)), _) => {
                    for (name, value) in trex::xml::fold_pairs(&fold) {
                        fields.set_item(name, value)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Yaml(fold)), _) => {
                    for (name, value) in trex::yaml::fold_pairs(&fold) {
                        fields.set_item(name, value)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Mesh(fold)), _) => {
                    for (name, value) in trex::mesh::fold_pairs(&fold) {
                        fields.set_item(name, value)?;
                    }
                }
                (Some(trex::supertoken::UnitFold::Dicom(fold)), _) => {
                    for (name, value) in trex::dicom::fold_pairs(&fold) {
                        fields.set_item(name, value)?;
                    }
                }
                _ => {
                    if counts.is_none() {
                        counts = Some(counter.counts(items, &place).map_err(PyOSError::new_err)?);
                    }
                    let tokens = counts.as_mut().expect("the layer's counts are made above").count(k);
                    fields.set_item("tokens", tokens.to_string())?;
                }
            }
            out.push(Unit {
                layer: layer.to_string(),
                role: unit.role.label().to_string(),
                start: units.at(unit.start),
                end: units.at(unit.end),
                fields: fields.unbind(),
                member: member.map(str::to_string),
            });
        }
    }
    Ok(out)
}

/// The tokens TREX reads `text`, a str or bytes, or the file at `path=` as,
/// each with its kind, its span in the input's units, its text and the
/// value it parses to; with `super=True`, the supertokens in their place,
/// each unit of the cut's partition and of its layers as a `Unit` with what
/// its fold says, or with `layer=` each unit of the layer it names, `"role"`,
/// `"line"`, `"sentence"`, `"clause"`, `"paragraph"` or `"document"`, read by
/// the rules `sentence_marks=`, `line_ends=` and `clause_marks=` name, with
/// its length in tokens. Over a database member each token names the row
/// and the column it is in. The input's bytes are read through detection, or
/// through the lens expression `lens=` gives, such as `"compress"` or
/// `"base64? compress"`, and the spans are in the bytes the reading's cut
/// read: characters where the input is text and those bytes are UTF-8,
/// bytes otherwise. A lens that cannot read the input gives a
/// `TrexWarning`, and the input is read through detection; an XML entity
/// whose references the cut keeps as written gives one too. `verbose=True`
/// writes a line to `sys.stderr` naming the lenses detection applied.
/// Whitespace is left out unless `whitespace=True`, since a pattern never
/// matches it. `lib=` lexes under a library's declarations, a pattern
/// file's path, a directory's, read as its `.trex` files, or a list of
/// them. A file whose bytes, as the cut reads them, hold a NUL byte raises
/// `ValueError` unless `binary=True`. A reading the system refused memory
/// raises `MemoryError`, one it refused a spill store raises `OSError`, and
/// a `TREX_SPILL` value the reading does not take raises `ValueError`, each
/// with the reading's words.
#[pyfunction]
#[pyo3(
    signature = (text = None, *, path = None, whitespace = false, lib = None, binary = false, lens = None, verbose = false, layer = None, sentence_marks = None, line_ends = None, clause_marks = None, **kwargs),
    text_signature = "(text=None, *, path=None, whitespace=False, lib=None, binary=False, lens=None, verbose=False, super=False, layer=None, sentence_marks=None, line_ends=None, clause_marks=None)"
)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn tokens(
    py: Python<'_>,
    text: Option<&Bound<'_, PyAny>>,
    path: Option<PathBuf>,
    whitespace: bool,
    lib: Option<&Bound<'_, PyAny>>,
    binary: bool,
    lens: Option<&str>,
    verbose: bool,
    layer: Option<&str>,
    sentence_marks: Option<&str>,
    line_ends: Option<&str>,
    clause_marks: Option<&str>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    // `super` is the one keyword the signature cannot spell, Rust keeping the
    // word, so it is read here and every other name is refused as Python
    // refuses one.
    let mut supers = false;
    if let Some(kwargs) = kwargs {
        for (key, value) in kwargs.iter() {
            let key: String = key.extract()?;
            if key == "super" {
                supers = value.extract::<bool>()?;
            } else {
                return Err(PyTypeError::new_err(format!("tokens() got an unexpected keyword argument '{key}'")));
            }
        }
    }
    let layered = if layer.is_some() || sentence_marks.is_some() || line_ends.is_some() || clause_marks.is_some() {
        if !supers {
            return Err(PyValueError::new_err("layer= and the layers' rules name the units super=True lists: give super=True"));
        }
        if layer == Some("record") {
            return Err(PyValueError::new_err(
                "super=True with no layer= lists the records of the reading's cut, its partition; layer= names a layer in their place",
            ));
        }
        Some(trex::supertoken::UnitLayer::named(layer, sentence_marks, line_ends, clause_marks).map_err(PyValueError::new_err)?)
    } else {
        None
    };
    let shapes = crate::shapes_of(lib)?;
    let given =
        lens.map(|src| trex::lens::parse_with(src, &shapes).map(|expr| (src, expr))).transpose().map_err(PyValueError::new_err)?;
    /// Where an input's bytes come from: given, or read from a source when
    /// the input is listed.
    enum Held {
        Given(trex::spill::Bytes),
        Read(trex::files::Source),
    }
    /// One input to list: where its bytes come from, whether they are text,
    /// its name, the member of a container it is, and what the container's
    /// header says of it.
    struct Listed {
        held: Held,
        as_text: bool,
        shown: String,
        member: Option<String>,
        fields: Vec<trex::detect::Field>,
    }
    /// Where the inputs to list come from: the one input given, or a walk
    /// over the path. Each file and member is read when it is listed, and a
    /// container's members are dropped before the next container is opened.
    enum Inputs {
        Given(Option<Listed>),
        Walked(trex::files::Walk),
    }
    // A str is text, and so is a file; bytes are bytes. A file's own spans
    // count its bytes. A path naming a container lists every member's
    // tokens, each naming its member; `app.exe/.text` names one member.
    let (mut inputs, several) = match (text, &path) {
        (Some(obj), None) => {
            let given = crate::input::Given::of(obj)?;
            let one = Listed {
                held: Held::Given(given.held(py).into_vec().into()),
                as_text: given.is_text(),
                shown: "the input".to_string(),
                member: None,
                fields: Vec::new(),
            };
            (Inputs::Given(Some(one)), false)
        }
        (None, Some(p)) => {
            let named = p.display().to_string();
            let stored = trex::files::WalkOptions { contents: trex::files::Contents::Stored, ..trex::files::WalkOptions::default() };
            let mut walk = py.detach(|| trex::files::Walk::new(std::slice::from_ref(&named), &stored));
            if let Some(e) = walk.errors_found().into_iter().next() {
                return Err(PyOSError::new_err(e));
            }
            let several = py.detach(|| walk.several());
            (Inputs::Walked(walk), several)
        }
        (Some(_), Some(_)) | (None, None) => {
            return Err(PyTypeError::new_err("give the text, a str or bytes, or path=, a file's path; one of them"));
        }
    };
    let mut out = Vec::new();
    let mut listed_units: Vec<Unit> = Vec::new();
    loop {
        let listed = match &mut inputs {
            Inputs::Given(one) => match one.take() {
                Some(one) => one,
                None => break,
            },
            Inputs::Walked(walk) => match py.detach(|| walk.next()) {
                None => break,
                // A container's own error, met when the walk opens it.
                Some(Err(e)) => return Err(PyOSError::new_err(e)),
                Some(Ok(source)) => {
                    let (member, fields) = match &source {
                        trex::files::Source::Member { path, fields, .. } => (Some(path.clone()), fields.clone()),
                        trex::files::Source::File(_) | trex::files::Source::Stdin => (None, Vec::new()),
                    };
                    Listed { shown: source.name(), held: Held::Read(source), as_text: true, member, fields }
                }
            },
        };
        let Listed { held, as_text, shown, member, fields } = &listed;
        let raw = match held {
            Held::Given(bytes) => bytes.clone(),
            Held::Read(source) => {
                py.detach(|| trex::files::read_bytes(source)).map_err(|e| PyOSError::new_err(format!("{shown}: {e}")))?
            }
        };
        // A str's spans count its characters; a file's and a member's count
        // bytes.
        let origin = if path.is_none() && *as_text {
            match std::str::from_utf8(&raw) {
                Ok(text) => Input::Text(text),
                Err(_bytes_a_str_never_holds) => Input::Bytes(&raw),
            }
        } else {
            Input::Bytes(&raw)
        };
        let read = |expr: &trex::lens::Expr| trex::lens::read_bytes(&raw, expr, &shapes, fields);
        let reading = match &given {
            Some((src, expr)) => match py.detach(|| read(expr)) {
                Ok(reading) => Some(reading),
                Err(e) => {
                    crate::rules::warn(py, &format!("lens={src:?}: {e}, so {shown} is read through detection"))?;
                    None
                }
            },
            None => None,
        };
        let reading = match reading {
            Some(reading) => reading,
            None => {
                let detect = trex::lens::parse("detect").map_err(PyValueError::new_err)?;
                py.detach(|| read(&detect)).map_err(|e| read_error(&e))?
            }
        };
        if verbose && !reading.detected.is_empty() {
            let line = format!("trex.tokens: detection read {shown} through {}\n", reading.detected.join(", then "));
            py.import("sys")?.getattr("stderr")?.call_method1("write", (line,))?;
        }
        // A file named outright that holds a NUL byte is refused aloud; a
        // member a walk found is passed over, as a scan passes over one.
        if path.is_some() && !binary && !reading.binary && trex::files::is_binary(&reading.bytes) {
            if several {
                continue;
            }
            let what = trex::detect::detect(&reading.bytes).types[0].what;
            return Err(PyValueError::new_err(format!("{shown} reads as {what}, which holds a NUL byte; binary=True reads it")));
        }
        // What the cut read past without reading: an XML entity whose
        // references are kept as written.
        for note in &reading.notes {
            crate::rules::warn(py, &format!("{shown}: {note}"))?;
        }
        let view = if *as_text {
            match std::str::from_utf8(&reading.bytes) {
                Ok(text) => Input::Text(text),
                Err(_bytes_no_lens_left_as_text) => Input::Bytes(&reading.bytes),
            }
        } else {
            Input::Bytes(&reading.bytes)
        };
        // A reading of atoms, the bits cut's or the pixels cut's, keeps no
        // token: a position counts atoms or pixels, each listed with its
        // value, and its units are those of the view a scan of every
        // position reads, each spanning the positions it holds.
        if let Some(atoms) = reading.atoms() {
            if supers {
                let whole = atoms.whole().map_err(PyValueError::new_err)?;
                let per = atoms.per_atom();
                let view = Input::Bytes(&whole.bytes);
                let listed = match &layered {
                    Some(layered) => layer_units_of_reading(py, whole, &view, member.as_deref(), layered, &shapes)?,
                    None => units_of_reading(py, whole, &view, member.as_deref())?,
                };
                for mut unit in listed {
                    (unit.start, unit.end) = (unit.start / per, unit.end.div_ceil(per));
                    listed_units.push(unit);
                }
            } else {
                out.extend(atom_tokens(py, &atoms, &shapes, &origin, &view, member.as_deref())?);
            }
            continue;
        }
        if supers {
            listed_units.extend(match &layered {
                Some(layered) => layer_units_of_reading(py, &reading, &view, member.as_deref(), layered, &shapes)?,
                None => units_of_reading(py, &reading, &view, member.as_deref())?,
            });
            continue;
        }
        let toks = reading.flat_tokens();
        let bytes = view.bytes();
        let mut units = units_of(&view);
        let mut source_units = units_of(&origin);
        // Over a database member, the row and the column each token is in,
        // with the columns' names, each shared by its column's tokens.
        let places = match reading.rows() {
            Some(_) => {
                let header = trex::rows::RowsLayout::header(bytes).map_err(|e| read_error(&e))?;
                let names: Vec<Arc<str>> = header.columns.iter().map(|c| Arc::from(c.name.as_str())).collect();
                Some((trex::rows::places(toks, &reading.supertokens, &reading.folds, &reading.layers, &reading.bytes, &header).map_err(|e| read_error(&e))?, names))
            }
            None => None,
        };
        // Over an event stream, the track, tick and time each token is at.
        let event_places = match reading.events() {
            Some(_) => Some(trex::events::places(toks, bytes).map_err(|e| read_error(&e))?),
            None => None,
        };
        // Over a JSON text, a table, an XML document, a YAML stream or a
        // DICOM data set, the path each token is at.
        let json_places = match (reading.json(), reading.table(), reading.xml(), reading.yaml(), reading.dicom()) {
            (Some(layout), _, _, _, _) => Some(trex::json::places(toks, bytes, layout.lines).map_err(|e| read_error(&e))?),
            (None, Some(layout), _, _, _) => Some(trex::csv::places(toks, bytes, layout).map_err(|e| read_error(&e))?),
            (None, None, Some(_), _, _) => Some(trex::xml::places(toks, bytes).map_err(|e| read_error(&e))?),
            (None, None, None, Some(_), _) => Some(trex::yaml::places(toks, bytes).map_err(|e| read_error(&e))?),
            (None, None, None, None, Some(_)) => Some(trex::dicom::places(toks, bytes).map_err(|e| read_error(&e))?),
            (None, None, None, None, None) => None,
        };
        // Over an XML document, the value its document gives each head, its
        // references replaced.
        let xml_values = match reading.xml() {
            Some(_) => Some(trex::xml::values(toks, bytes).map_err(|e| read_error(&e))?),
            None => None,
        };
        // Over a YAML stream, the value its stream gives each head, its lines
        // folded and its escapes undone.
        let yaml_values = match reading.yaml() {
            Some(_) => Some(trex::yaml::values(toks, bytes).map_err(|e| read_error(&e))?),
            None => None,
        };
        for (i, t) in toks.iter().enumerate() {
            if !whitespace && !t.is_significant() {
                continue;
            }
            let (s, e) = (t.start(), t.end());
            let (from, to) = reading.source_span(s, e);
            let value = match t.kind {
                trex::token::TokenKind::Custom(_) => None,
                kind => {
                    let head = match (xml_values.as_ref(), yaml_values.as_ref()) {
                        (Some(values), _) => values.get(i, bytes),
                        (None, Some(values)) => values.get(i, bytes),
                        (None, None) => None,
                    };
                    let at = match head.as_deref() {
                        Some(text) => Some(trex::typed::TokenAt::Text(text)),
                        None => trex::engine::token_at(reading.layout.as_ref(), t, bytes),
                    };
                    trex::typed::value_of_token(kind, &bytes[s..e], at)
                }
            };
            let value = match value {
                Some(v) => Match::py_value(py, t.kind, &v, trex::typed::DurationUnit::Nanoseconds)?,
                None => py.None(),
            };
            let (row, column) = match places.as_ref().and_then(|(p, names)| p.get(i).map(|place| (place, names))) {
                Some((place, names)) => (place.row, place.column.and_then(|c| names.get(c as usize)).cloned()),
                None => (None, None),
            };
            let path = json_places.as_ref().and_then(|p| p.get(i)).map(|p| p.path);
            let fields = PyDict::new(py);
            match (t.kind, event_places.as_ref().and_then(|p| p.get(i))) {
                (trex::token::TokenKind::Event(_), Some(_)) => {
                    if let Some(event) = trex::events::event_at(bytes, s) {
                        for (name, shown) in trex::events::token_pairs(&event, bytes) {
                            fields.set_item(name, shown_py(py, &shown)?)?;
                        }
                    }
                }
                (_, Some(at)) => {
                    fields.set_item("track", at.track)?;
                    fields.set_item("tick", at.tick)?;
                    fields.set_item("time", at.time_ns as f64 / 1e9)?;
                }
                (_, None) => {}
            }
            out.push(Token {
                kind: shapes.kind_name(t.kind),
                start: units.at(s),
                end: units.at(e),
                source_start: source_units.at(from),
                source_end: source_units.at(to),
                text: view.slice(py, s, e),
                value,
                member: member.clone(),
                row,
                column,
                path,
                fields: fields.unbind(),
            });
        }
    }
    let list = pyo3::types::PyList::empty(py);
    if supers {
        for unit in listed_units {
            list.append(Py::new(py, unit)?)?;
        }
    } else {
        for token in out {
            list.append(Py::new(py, token)?)?;
        }
    }
    Ok(list.into_any().unbind())
}
