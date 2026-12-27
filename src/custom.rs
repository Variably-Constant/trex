//! The declarations a lex and a parse share: token shapes the lexer runs
//! alongside its built-in recognizers, token kinds declared from patterns
//! over the stream, and named sub-patterns a `\{name}` inlines.

use crate::ast::Pattern;
use crate::bytepat::{BytePat, parse as parse_bytepat};
use crate::token::TokenKind;

/// The ids below this belong to declared shapes and kinds; the ids from it
/// up belong to the shipped library, so a pattern naming both never sees
/// two kinds under one id.
pub const LIBRARY_ID_BASE: u8 = 128;

/// When a shape is tried relative to the built-in recognizers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precedence {
    /// Tried before every built-in, so the shape wins an overlap.
    Before,
    /// Tried where no built-in matches.
    After,
}

/// One declared token shape.
#[derive(Clone, Debug)]
pub struct TokenShape {
    /// The name the `\{name}` atom uses.
    pub name: String,
    /// The whole-anchored byte-pattern, bounded by construction.
    pub pat: BytePat,
    /// Longest byte length this shape can match, from [`BytePat::max_len`].
    pub window: usize,
    /// When it is tried against the built-in cascade.
    pub precedence: Precedence,
    /// The payload of the [`crate::token::TokenKind::Custom`] the lexer
    /// emits for it.
    pub id: u8,
    /// A check on the bytes the pattern accepted, where the shape's standard
    /// defines one: a token the check refuses is not this shape.
    pub guard: Option<fn(&[u8]) -> bool>,
    /// Whether the shape can be the start of a longer word. Without it, a
    /// token of the shape does not end between a letter or a digit and a
    /// following letter, digit or `_`.
    pub prefix: bool,
}

/// A check on the span a kind's pattern matched, where the kind's standard
/// defines one: the span is a number then one of these unit symbols,
/// attached or one separator apart, so a number and a symbol a line apart
/// are not fused.
#[derive(Clone, Copy, Debug)]
pub struct UnitGuard {
    /// The symbols the span may end in.
    pub symbols: &'static [&'static str],
}

impl UnitGuard {
    /// Whether the span's bytes are a number then one of the symbols.
    #[must_use]
    pub fn accepts(self, text: &[u8]) -> bool {
        crate::quantity::context_span(text, self.symbols)
    }
}

/// A token kind declared from a pattern over the stream: after the lex, the
/// tokens each match covers fuse into one token of this kind.
#[derive(Clone, Debug)]
pub struct PatternKind {
    /// The name the `\{name}` atom uses.
    pub name: String,
    /// The payload of the [`crate::token::TokenKind::Custom`] the fused
    /// token carries.
    pub id: u8,
    /// The pattern whose matches become tokens.
    pub pattern: Pattern,
    /// A check on the matched span, where the kind's standard defines one:
    /// a span the check refuses is not fused.
    pub guard: Option<UnitGuard>,
}

/// A rejected shape declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShapeError {
    /// The offending declaration text.
    pub decl: String,
    /// The reason it is not a valid shape.
    pub msg: String,
}

impl std::fmt::Display for ShapeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "token shape {:?}: {}", self.decl, self.msg)
    }
}

impl std::error::Error for ShapeError {}

/// How serious a rule's finding is: SARIF's own levels, which a GitHub
/// annotation carries as `error`, `warning` and `notice`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Note,
}

impl Severity {
    /// The severity `error`, `warning` or `note` names.
    #[must_use]
    pub fn parse(name: &str) -> Option<Severity> {
        match name {
            "error" => Some(Severity::Error),
            "warning" => Some(Severity::Warning),
            "note" => Some(Severity::Note),
            _ => None,
        }
    }

    /// The name, as a rule writes it and as SARIF's `level` carries it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        }
    }

    /// The level a GitHub workflow annotation carries: `notice` for a note.
    #[must_use]
    pub fn github(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "notice",
        }
    }
}

/// One `rule` of a pattern file: a named pattern with what a finding of it
/// says, how serious it is, the fix that replaces the match, the inputs it
/// reads, the record it fires on and the metadata a pipeline filters on. The
/// rule is also a sub-pattern under its name, so `\{name}` reads it and a
/// `test` line checks it.
#[derive(Clone, Debug)]
pub struct Rule {
    /// The pattern file the rule is in, where the set was declared from one.
    pub file: Option<std::path::PathBuf>,
    /// The line the rule opens on, from one.
    pub line: usize,
    /// The rule's name, the id a finding is reported under.
    pub name: String,
    /// What the rule matches.
    pub pattern: Pattern,
    /// The pattern as written.
    pub source: String,
    /// What a finding says: a report template rendered at each match, with
    /// the match's registers and their typed slices, its position, and
    /// `${rule}` and `${severity}`.
    pub message: String,
    /// How serious a finding is; a warning where the rule says nothing.
    pub severity: Severity,
    /// The rewrite template a fix renders in the match's place, where the
    /// rule has one.
    pub fix: Option<String>,
    /// The globs that keep (`*.py`) or drop (`!test_*`) the inputs the rule
    /// reads, as `-g` takes them; every input where there are none.
    pub files: Vec<String>,
    /// The patterns the record must not contain for the rule to fire.
    pub unless: Vec<Pattern>,
    /// What a record is, for a rule that fires on a record holding the
    /// pattern and none of `unless`: a line where a rule names `unless` and
    /// no record; nothing for a rule that fires on each match.
    pub record: Option<crate::records::RecordUnit>,
    /// The `meta.KEY = VALUE` lines, in order.
    pub meta: Vec<(String, String)>,
}

impl Rule {
    /// Whether the rule fires on a record rather than on each match: it
    /// names a record or a pattern the record must not contain.
    #[must_use]
    pub fn on_records(&self) -> bool {
        self.record.is_some() || !self.unless.is_empty()
    }

    /// What a record is for this rule: what it names, or a line where it
    /// names only what the record must not contain.
    #[must_use]
    pub fn record_unit(&self) -> crate::records::RecordUnit {
        self.record.clone().unwrap_or(crate::records::RecordUnit::Line)
    }

    /// The values `meta.tags` lists, comma-separated.
    #[must_use]
    pub fn tags(&self) -> Vec<String> {
        tags_of(&self.meta)
    }
}

/// The values the `tags` entries of a rule's metadata list, comma-separated.
#[must_use]
pub fn tags_of(meta: &[(String, String)]) -> Vec<String> {
    meta.iter()
        .filter(|(k, _)| k == "tags")
        .flat_map(|(_, v)| v.split(',').map(str::trim).filter(|t| !t.is_empty()).map(str::to_string))
        .collect()
}

/// One `test` line of a pattern file: the texts a name matches as a whole
/// and the texts it matches nowhere in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibTest {
    /// The pattern file the line is in, where the set was declared from one.
    pub file: Option<std::path::PathBuf>,
    /// The line's number in its text, from one.
    pub line: usize,
    /// The name under test: a declared shape, kind or sub-pattern, or a
    /// library entry.
    pub name: String,
    /// The texts the name matches as a whole, from the first significant
    /// token to the last.
    pub accepts: Vec<String>,
    /// The spans the name reads out of a larger text, as `(span, text)`.
    ///
    /// What `accepts` cannot say. A kind read from the tokens around it takes
    /// part of a line and leaves the rest, so the whole extent is the wrong
    /// expectation for it: the question is which bytes it took, and out of
    /// what.
    pub reads: Vec<(String, String)>,
    /// The texts the name matches nowhere in.
    pub rejects: Vec<String>,
}

/// One expectation of a `test` line that the name does not meet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestFailure {
    /// The pattern file the line is in, where the set was declared from one.
    pub file: Option<std::path::PathBuf>,
    /// The line's number in its text, from one.
    pub line: usize,
    /// The name under test.
    pub name: String,
    /// The expectation and what happened instead.
    pub msg: String,
}

impl std::fmt::Display for TestFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.file {
            Some(path) => write!(f, "{}:{}: {} {}", path.display(), self.line, self.name, self.msg),
            None => write!(f, "line {}: {} {}", self.line, self.name, self.msg),
        }
    }
}

/// One `test lens` line of a pattern file: the inputs a declared lens reads,
/// each with the bytes its cut reads where an `as` gives them, and the
/// inputs no way through it reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LensTest {
    /// The pattern file the line is in, where the set was declared from one.
    pub file: Option<std::path::PathBuf>,
    /// The line's number in its text, from one.
    pub line: usize,
    /// The declared lens under test.
    pub name: String,
    /// The inputs the lens reads, each with the bytes its cut reads where
    /// the line gives them.
    pub accepts: Vec<(Vec<u8>, Option<Vec<u8>>)>,
    /// The inputs no way through the lens reads.
    pub rejects: Vec<Vec<u8>>,
    /// How many atom `test` lines were declared before it.
    after: usize,
}

/// A lens a `lens NAME = EXPR` line declares.
#[derive(Clone, Debug)]
pub struct DeclaredLens {
    /// The name a lens expression reads it by.
    pub name: String,
    /// The expression as the line writes it.
    pub source: String,
    /// The expression, each declared lens it names written out as that
    /// lens's own expression.
    pub expr: crate::lens::Expr,
    /// Whether the expression's ways through end in a cut.
    pub kind: crate::lens::Kind,
    /// The pattern file the line is in, where the set was declared from one.
    pub file: Option<std::path::PathBuf>,
}

/// One `test` line, an atom's or a lens's, as [`ShapeSet::test_lines`]
/// gives them.
#[derive(Clone, Copy, Debug)]
pub enum TestLine<'a> {
    /// A line testing a shape, kind, sub-pattern or library entry.
    Atom(&'a LibTest),
    /// A `test lens` line.
    Lens(&'a LensTest),
}

/// `bytes` as a test text writes them between its double quotes: `\"`, `\\`,
/// `\n` and `\t`, and `\xNN` for a byte that is not printable ASCII.
#[must_use]
pub fn test_text(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7E => out.push(char::from(b)),
            _ => out.push_str(&format!("\\x{b:02X}")),
        }
    }
    out
}

/// `bytes` as a test text writes them, quotes included.
fn quoted_bytes(bytes: &[u8]) -> String {
    format!("\"{}\"", test_text(bytes))
}

/// The extent of the significant tokens of `input`, lexed under `shapes`: the
/// start of the first and the end of the last, or none where every token is
/// whitespace.
fn significant_extent(input: &[u8], shapes: &ShapeSet) -> Option<(usize, usize)> {
    let blobs = crate::lexer::blob_runs(input);
    let toks = crate::lexer::lex_with_shapes(input, &blobs, shapes, 0);
    let first = toks.iter().find(|t| t.is_significant())?.start();
    let last = toks.iter().rev().find(|t| t.is_significant())?.end();
    Some((first, last))
}

/// The double-quoted text opening at byte `open` of a `test` line, with
/// `\"`, `\\`, `\n` and `\t` read, and the byte after its closing quote.
fn read_test_text(line: &str, open: usize) -> Result<(String, usize), String> {
    let mut out = String::new();
    let body = open + 1;
    let mut chars = line[body..].char_indices();
    while let Some((k, c)) = chars.next() {
        match c {
            '"' => return Ok((out, body + k + 1)),
            '\\' => match chars.next() {
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, other)) => {
                    return Err(format!(
                        "unknown escape \\{other} in a test text; it reads \\\", \\\\, \\n and \\t"
                    ));
                }
                None => return Err("a backslash ends the test text".to_string()),
            },
            other => out.push(other),
        }
    }
    Err("unterminated test text; it closes with a double quote".to_string())
}

/// The double-quoted bytes opening at byte `open` of a `test lens` line, with
/// `\"`, `\\`, `\n`, `\t` and `\xNN` read, and the byte after its closing
/// quote.
fn read_test_bytes(line: &str, open: usize) -> Result<(Vec<u8>, usize), String> {
    let mut out = Vec::new();
    let body = open + 1;
    let mut chars = line[body..].char_indices();
    while let Some((k, c)) = chars.next() {
        match c {
            '"' => return Ok((out, body + k + 1)),
            '\\' => match chars.next() {
                Some((_, '"')) => out.push(b'"'),
                Some((_, '\\')) => out.push(b'\\'),
                Some((_, 'n')) => out.push(b'\n'),
                Some((_, 't')) => out.push(b'\t'),
                Some((_, 'x')) => {
                    let mut digit = || chars.next().and_then(|(_, h)| h.to_digit(16));
                    let (Some(hi), Some(lo)) = (digit(), digit()) else {
                        return Err("\\x in a test text takes two hex digits".to_string());
                    };
                    out.push(((hi << 4) | lo) as u8);
                }
                Some((_, other)) => {
                    return Err(format!(
                        "unknown escape \\{other} in a test text; it reads \\\", \\\\, \\n, \\t and \\xNN"
                    ));
                }
                None => return Err("a backslash ends the test text".to_string()),
            },
            other => out.extend_from_slice(other.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    Err("unterminated test text; it closes with a double quote".to_string())
}

/// The declarations a lex and a parse share.
#[derive(Clone, Debug, Default)]
pub struct ShapeSet {
    shapes: Vec<TokenShape>,
    kinds: Vec<PatternKind>,
    /// Named sub-patterns, in declaration order; a later one shadows an
    /// earlier one of the same name.
    lets: Vec<(String, Pattern)>,
    /// The `test` lines declared, in declaration order.
    tests: Vec<LibTest>,
    /// The lenses declared, in declaration order.
    lenses: Vec<DeclaredLens>,
    /// The `test lens` lines declared, in declaration order.
    lens_tests: Vec<LensTest>,
    /// The `rule` declarations, in declaration order.
    rules: Vec<Rule>,
    /// The fields a `fields` line gives a named sub-pattern, by its name:
    /// what the marks a pattern was built from said of each field beyond
    /// the pattern, in the order the fields are written.
    fields: Vec<(String, Vec<crate::infer::marks::FieldMark>)>,
    /// The ids handed to declared shapes and kinds so far; the shipped
    /// library's start at [`LIBRARY_ID_BASE`] and are placed by their entry.
    next_id: u8,
    /// Whether a parse against this set falls back to the shipped library
    /// for a name it does not declare. Off only for the set the library is
    /// itself parsed into.
    library_off: bool,
    /// The directory a relative `@file` set in a declaration is read from:
    /// the pattern file's own while one is being declared, else the one
    /// [`Self::set_base_dir`] gave, or none, which reads from the current
    /// directory.
    base: Option<std::path::PathBuf>,
    /// Whether every pattern parsed against this set is a raw search.
    raw: bool,
}

/// The text of the pattern file at `path`, decoded by its byte-order mark.
fn text_of_pattern_file(path: &std::path::Path) -> Result<String, ShapeError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&crate::encoding::decode(bytes)).into_owned()),
        Err(e) => {
            let file = path.display().to_string();
            Err(ShapeError { msg: format!("cannot read the pattern file {file}: {e}"), decl: file })
        }
    }
}

impl ShapeSet {
    /// An empty set.
    #[must_use]
    pub fn new() -> Self {
        ShapeSet::default()
    }

    /// An empty set against which every pattern is a raw search, as
    /// [`crate::parser::parse_bytes`] reads one: a pattern handed to a parse,
    /// a `let` line, a rule's patterns and a pattern file's bare lines alike.
    /// A shape, a kind or a lens declared here is refused, since a raw search
    /// reads bytes, not tokens.
    #[must_use]
    pub fn raw() -> Self {
        ShapeSet { raw: true, ..ShapeSet::default() }
    }

    /// Whether every pattern parsed against this set is a raw search.
    #[must_use]
    pub fn is_raw(&self) -> bool {
        self.raw
    }

    /// Refuse `what`, a declaration only a token pattern reads, where this
    /// set's patterns are raw searches.
    fn takes_tokens(&self, decl: &str, what: &str) -> Result<(), ShapeError> {
        if self.raw {
            return Err(ShapeError {
                decl: decl.to_string(),
                msg: format!("a regular expression reads bytes, not tokens, so it cannot use {what}"),
            });
        }
        Ok(())
    }

    /// An empty set whose parses never consult the shipped library: the
    /// one the library is built into.
    pub(crate) fn without_library() -> Self {
        ShapeSet { library_off: true, ..ShapeSet::default() }
    }

    /// Whether a parse against this set resolves a name it does not declare
    /// from the shipped library.
    #[must_use]
    pub fn consults_library(&self) -> bool {
        !self.library_off
    }

    /// The directory a relative `@file` set is read from during a parse
    /// against this set, or none for the current directory.
    #[must_use]
    pub fn base_dir(&self) -> Option<&std::path::Path> {
        self.base.as_deref()
    }

    /// Read a relative `@file` in a pattern parsed against this set, or in a
    /// line declared into it, from `dir`, or from the current directory where
    /// it is `None`. A pattern file declared into the set reads its own from
    /// beside the file whatever this says.
    pub fn set_base_dir(&mut self, dir: Option<std::path::PathBuf>) {
        self.base = dir;
    }

    /// Declare everything the pattern file at `path` says, as
    /// [`Self::declare_text`] does, with a relative `@file` set in it read
    /// from beside the file. A file whose byte-order mark declares UTF-8,
    /// UTF-16 or UTF-32 is read as its text, as an input to a scan is.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or a line of it is refused.
    pub fn declare_file(&mut self, path: &std::path::Path) -> Result<(), ShapeError> {
        let text = text_of_pattern_file(path)?;
        let before = self.base.take();
        self.base = path.parent().map(std::path::Path::to_path_buf);
        let tests_before = self.tests.len();
        let lens_tests_before = self.lens_tests.len();
        let lenses_before = self.lenses.len();
        let rules_before = self.rules.len();
        let declared = self.declare_text(&text);
        self.base = before;
        for test in &mut self.tests[tests_before..] {
            test.file = Some(path.to_path_buf());
        }
        for test in &mut self.lens_tests[lens_tests_before..] {
            test.file = Some(path.to_path_buf());
        }
        for lens in &mut self.lenses[lenses_before..] {
            lens.file = Some(path.to_path_buf());
        }
        for rule in &mut self.rules[rules_before..] {
            rule.file = Some(path.to_path_buf());
        }
        declared.map_err(|mut e| {
            e.msg = format!("{}: {}", path.display(), e.msg);
            e
        })
    }

    /// The pattern file at `path` declared as [`Self::declare_file`]
    /// declares it, and the named patterns of a set built from it, in order:
    /// each `let` and `rule` under its name, and each line that is not a
    /// declaration under its line number.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or a line of it is refused.
    pub fn declare_file_members(&mut self, path: &std::path::Path) -> Result<Vec<(String, Pattern)>, ShapeError> {
        let text = text_of_pattern_file(path)?;
        let before = self.base.take();
        self.base = path.parent().map(std::path::Path::to_path_buf);
        let tests_before = self.tests.len();
        let lens_tests_before = self.lens_tests.len();
        let lenses_before = self.lenses.len();
        let rules_before = self.rules.len();
        let mut members = Vec::new();
        let declared = self.declare_lines(&text, Some(&mut members));
        self.base = before;
        for test in &mut self.tests[tests_before..] {
            test.file = Some(path.to_path_buf());
        }
        for test in &mut self.lens_tests[lens_tests_before..] {
            test.file = Some(path.to_path_buf());
        }
        for lens in &mut self.lenses[lenses_before..] {
            lens.file = Some(path.to_path_buf());
        }
        for rule in &mut self.rules[rules_before..] {
            rule.file = Some(path.to_path_buf());
        }
        match declared {
            Ok(()) => Ok(members),
            Err(mut e) => {
                e.msg = format!("{}: {}", path.display(), e.msg);
                Err(e)
            }
        }
    }

    /// Whether nothing here changes a lex: no shape and no kind from a
    /// pattern. Named sub-patterns bear on the parse alone.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty() && self.kinds.is_empty()
    }

    /// The declared shapes, in declaration order.
    #[must_use]
    pub fn shapes(&self) -> &[TokenShape] {
        &self.shapes
    }

    /// The kinds declared from patterns, in declaration order.
    #[must_use]
    pub fn pattern_kinds(&self) -> &[PatternKind] {
        &self.kinds
    }

    /// The named sub-patterns, in declaration order.
    #[must_use]
    pub fn lets(&self) -> &[(String, Pattern)] {
        &self.lets
    }

    /// The `test` lines declared, in declaration order.
    #[must_use]
    pub fn tests(&self) -> &[LibTest] {
        &self.tests
    }

    /// The `test lens` lines declared, in declaration order.
    #[must_use]
    pub fn lens_tests(&self) -> &[LensTest] {
        &self.lens_tests
    }

    /// Every `test` line declared, an atom's or a lens's, in declaration
    /// order.
    #[must_use]
    pub fn test_lines(&self) -> Vec<TestLine<'_>> {
        let mut lenses = self.lens_tests.iter().peekable();
        let mut out = Vec::with_capacity(self.tests.len() + self.lens_tests.len());
        for (i, test) in self.tests.iter().enumerate() {
            while let Some(lens) = lenses.next_if(|l| l.after <= i) {
                out.push(TestLine::Lens(lens));
            }
            out.push(TestLine::Atom(test));
        }
        out.extend(lenses.map(TestLine::Lens));
        out
    }

    /// The lenses declared, in declaration order.
    #[must_use]
    pub fn lenses(&self) -> &[DeclaredLens] {
        &self.lenses
    }

    /// The expression of the lens declared under `name`.
    #[must_use]
    pub fn lens_of(&self, name: &str) -> Option<&crate::lens::Expr> {
        self.lenses.iter().find(|l| l.name == name).map(|l| &l.expr)
    }

    /// The rules declared, in declaration order.
    #[must_use]
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// The rule declared under `name`.
    #[must_use]
    pub fn rule_of(&self, name: &str) -> Option<&Rule> {
        self.rules.iter().find(|r| r.name == name)
    }

    /// The id of the shape or kind called `name`: the payload of its
    /// [`crate::token::TokenKind::Custom`].
    #[must_use]
    pub fn id_of(&self, name: &str) -> Option<u8> {
        self.shapes
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.id)
            .or_else(|| self.kinds.iter().find(|k| k.name == name).map(|k| k.id))
    }

    /// The name of the shape or kind `id`, here or in the shipped library.
    #[must_use]
    pub fn name_of(&self, id: u8) -> Option<&str> {
        self.shapes
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.name.as_str())
            .or_else(|| self.kinds.iter().find(|k| k.id == id).map(|k| k.name.as_str()))
            .or_else(|| crate::library::name_of(id))
    }

    /// The name `kind` is written under: a declared shape or kind, here or in
    /// the shipped library, by the name its declaration gave it, and any
    /// other kind by its own.
    #[must_use]
    pub fn kind_name(&self, kind: TokenKind) -> String {
        self.kind_str(kind).to_string()
    }

    /// The name [`ShapeSet::kind_name`] gives `kind`, borrowed from this set,
    /// the shipped library or the kind itself, with no string made: for a
    /// caller that names every token of a long listing.
    #[must_use]
    pub fn kind_str(&self, kind: TokenKind) -> &str {
        match kind {
            TokenKind::Custom(id) => match self.name_of(id) {
                Some(name) => name,
                None => kind.name(),
            },
            other => other.name(),
        }
    }

    /// The sub-pattern declared under `name`, the last so declared.
    #[must_use]
    pub fn let_of(&self, name: &str) -> Option<&Pattern> {
        self.lets.iter().rev().find(|(n, _)| n == name).map(|(_, p)| p)
    }

    /// The fields a `fields` line gives the sub-pattern `name`, in order.
    #[must_use]
    pub fn fields_of(&self, name: &str) -> Option<&[crate::infer::marks::FieldMark]> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, f)| f.as_slice())
    }

    /// Record a `fields` line, `NAME {mark}...`: the fields of the
    /// sub-pattern declared as `NAME` before it, in order, each a mark with
    /// the example text left out, as [`crate::infer::marks::field_marks`]
    /// reads them.
    ///
    /// # Errors
    ///
    /// A name no sub-pattern is declared under, a second `fields` line for
    /// one, a line naming no field, a mark that does not read, a field named
    /// twice, and a field the sub-pattern binds no register under or reads
    /// through an accessor that is not one.
    pub fn declare_fields(&mut self, decl: &str) -> Result<(), ShapeError> {
        let err = |msg: String| ShapeError { decl: decl.to_string(), msg };
        let (name, rest) = decl.split_once(char::is_whitespace).unwrap_or((decl, ""));
        let pattern = self
            .let_of(name)
            .ok_or_else(|| err(format!("no sub-pattern is declared as {name} above; a fields line follows its let")))?;
        if self.fields_of(name).is_some() {
            return Err(err(format!("{name} has a fields line already")));
        }
        let marks = crate::infer::marks::field_marks(rest).map_err(|e| err(e.to_string()))?;
        if marks.is_empty() {
            return Err(err("a fields line names at least one field".to_string()));
        }
        let bound = pattern.capture_names();
        for (k, mark) in marks.iter().enumerate() {
            if marks[..k].iter().any(|m| m.name == mark.name) {
                return Err(err(format!("{} is named twice", mark.written())));
            }
            let body = match &mark.accessor {
                Some(accessor) => format!("{}:{accessor}", mark.name),
                None => mark.name.clone(),
            };
            crate::rewrite::Reference::parse(&body, &bound).map_err(|e| err(format!("{}: {}", mark.written(), e.msg)))?;
        }
        self.fields.push((name.to_string(), marks));
        Ok(())
    }

    /// Whether a declaration here can take `name` without shadowing any
    /// other: alphanumerics and underscores, not a built-in atom's, not a
    /// shape, kind or sub-pattern declared here, and not an entry of the
    /// shipped library.
    #[must_use]
    pub fn is_free(&self, name: &str) -> bool {
        !name.is_empty()
            && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
            && !crate::parser::is_built_in_name(name)
            && self.id_of(name).is_none()
            && self.let_of(name).is_none()
            && crate::library::id_of(name).is_none()
            && crate::library::let_of(name).is_none()
    }

    /// `name` checked as a declaration name: alphanumerics and underscores,
    /// not a built-in atom's, and not already a shape or kind here.
    fn check_name(&self, decl: &str, name: &str) -> Result<(), ShapeError> {
        let err = |msg: String| ShapeError { decl: decl.to_string(), msg };
        if name.is_empty() || !name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric()) {
            return Err(err(format!("'{name}' is no name; a name has only letters, digits and underscores")));
        }
        if crate::parser::is_built_in_name(name) {
            return Err(err(format!("TREX has a kind with the name {name}; choose another name")));
        }
        if self.id_of(name).is_some() {
            return Err(err(format!("a shape or kind with the name {name} is declared already")));
        }
        Ok(())
    }

    /// The next id for a declared shape or kind.
    fn take_id(&mut self, decl: &str) -> Result<u8, ShapeError> {
        if self.next_id >= LIBRARY_ID_BASE {
            return Err(ShapeError {
                decl: decl.to_string(),
                msg: format!("at most {LIBRARY_ID_BASE} shapes and kinds may be declared"),
            });
        }
        let id = self.next_id;
        self.next_id += 1;
        Ok(id)
    }

    /// Declare a shape from `name = ` followed by a backtick byte-pattern, and
    /// by the word `prefix` where the shape can be the start of a longer word.
    ///
    /// # Errors
    ///
    /// Rejects a malformed declaration, an unparseable byte-pattern, an
    /// unbounded one, a duplicate name, a name held by a built-in atom, or
    /// more shapes and kinds than the ids below [`LIBRARY_ID_BASE`] hold; and
    /// any shape in a [`Self::raw`] set.
    pub fn declare(&mut self, decl: &str, precedence: Precedence) -> Result<u8, ShapeError> {
        self.takes_tokens(decl, "a shape")?;
        let err = |msg: &str| ShapeError { decl: decl.to_string(), msg: msg.to_string() };
        let form = "a shape is a name, = and a regular expression between backticks, as in ticket = `OPS-\\d{1,6}`";
        let (name, rest) = decl.split_once('=').ok_or_else(|| err(form))?;
        let name = name.trim();
        self.check_name(decl, name)?;
        let body = rest.trim();
        let (body, prefix) = match body.strip_suffix("prefix").map(str::trim_end) {
            Some(before) if before.ends_with('`') => (before, true),
            Some(_) | None => (body, false),
        };
        let inner = body.strip_prefix('`').and_then(|b| b.strip_suffix('`')).ok_or_else(|| match body.strip_prefix('`') {
            Some(open) if open.contains('`') => {
                err("only the word prefix can follow the regular expression of a shape; it lets the shape be the start of a longer word")
            }
            Some(_) | None => err(form),
        })?;
        let pat = parse_bytepat(inner.as_bytes()).map_err(|m| err(&m))?;
        if pat.binds() {
            return Err(err("a shape names a whole token and no part of it, so its regular expression takes no named group and no :name after a group; write \\: for a colon"));
        }
        let window = pat.max_len().ok_or_else(|| {
            err("the pattern must be bounded; `*`, `+` and `{m,}` have no fixed length")
        })?;
        if window == 0 {
            return Err(err("the pattern matches nothing, so it would never end a token"));
        }
        let id = self.take_id(decl)?;
        self.shapes.push(TokenShape { name: name.to_string(), pat, window, precedence, id, guard: None, prefix });
        Ok(id)
    }

    /// Add a shape the shipped library defines, under the id its entry
    /// fixes and with its guard.
    pub(crate) fn push_library_shape(&mut self, shape: TokenShape) {
        self.shapes.push(shape);
    }

    /// Declare a kind from `name = ` followed by a pattern over the stream,
    /// parsed against the declarations so far.
    ///
    /// # Errors
    ///
    /// Rejects a malformed declaration, a pattern that does not parse, a
    /// duplicate name, a name held by a built-in atom, or more shapes and
    /// kinds than the ids below [`LIBRARY_ID_BASE`] hold; and any kind in a
    /// [`Self::raw`] set.
    pub fn declare_kind(&mut self, decl: &str) -> Result<u8, ShapeError> {
        self.takes_tokens(decl, "a kind")?;
        let err = |msg: &str| ShapeError { decl: decl.to_string(), msg: msg.to_string() };
        let (name, rest) =
            decl.split_once('=').ok_or_else(|| err("a kind is a name, = and a pattern, as in pair = \\W \\N"))?;
        let name = name.trim();
        self.check_name(decl, name)?;
        let pattern = crate::parser::parse_with_shapes(rest.trim(), self)
            .map_err(|e| err(&format!("pattern error at byte {}: {}", e.pos, e.msg)))?;
        let id = self.take_id(decl)?;
        self.kinds.push(PatternKind { name: name.to_string(), id, pattern, guard: None });
        Ok(id)
    }

    /// Add a kind the shipped library defines from a pattern, under the id
    /// its entry fixes and with its guard.
    pub(crate) fn push_library_kind(&mut self, kind: PatternKind) {
        self.kinds.push(kind);
    }

    /// Declare a named sub-pattern from `name = ` followed by a pattern,
    /// parsed against the declarations so far; a later declaration of the
    /// same name shadows this one. The sub-pattern can read a name that only
    /// the pattern around it saves.
    ///
    /// # Errors
    ///
    /// Rejects a malformed declaration, a pattern that does not parse, or a
    /// name held by a built-in atom or by a shape or kind here.
    pub fn declare_let(&mut self, decl: &str) -> Result<(), ShapeError> {
        let err = |msg: &str| ShapeError { decl: decl.to_string(), msg: msg.to_string() };
        let (name, rest) =
            decl.split_once('=').ok_or_else(|| err("a let is a name, = and a pattern, as in pair = \\W \\N"))?;
        let name = name.trim();
        self.check_name(decl, name)?;
        let pattern = crate::parser::parse_part(rest.trim(), self)
            .map_err(|e| err(&format!("pattern error at byte {}: {}", e.pos, e.msg)))?;
        self.lets.push((name.to_string(), pattern));
        Ok(())
    }

    /// Record a `test` line from `NAME accepts "text"... reads "span" in
    /// "text"... rejects "text"...`: the name, then any number of clauses,
    /// `accepts` and `rejects` each followed by the double-quoted texts it
    /// covers and `reads` by one span and the one text it is read out of, at
    /// least one text in all. A text reads `\"`, `\\`, `\n` and `\t`. A line
    /// opening `lens NAME` tests a declared lens, as `declare_lens_test`
    /// reads it.
    ///
    /// # Errors
    ///
    /// Rejects a malformed line: a name that is not alphanumerics and
    /// underscores, a word that is not a keyword, a text before any keyword, a
    /// `reads` whose span has no `in` or no text after it,
    /// an unterminated text or an unknown escape, or no text at all.
    pub fn declare_test(&mut self, decl: &str, line: usize) -> Result<(), ShapeError> {
        // `test lens accepts ...` tests an atom named `lens`, since no lens
        // takes a clause's keyword as its name.
        if let Some(("lens", rest)) = decl.split_once(char::is_whitespace)
            && !matches!(rest.split_whitespace().next(), None | Some("accepts" | "rejects" | "reads"))
        {
            return self.declare_lens_test(rest.trim_start(), line);
        }
        let err = |msg: &str| ShapeError { decl: decl.to_string(), msg: msg.to_string() };
        let (name, rest) = decl.split_once(char::is_whitespace).unwrap_or((decl, ""));
        if name.is_empty() || !name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric()) {
            return Err(err("expected `test NAME accepts \"text\"... rejects \"text\"...`"));
        }
        /// Which clause the texts that follow belong to.
        enum Side {
            Accepts,
            Rejects,
            /// `reads`, waiting on the span it names.
            Reads,
            /// `reads "span"`, waiting on the `in` that introduces the text.
            ReadsSpan(String),
            /// `reads "span" in`, waiting on the text the span is read from.
            ReadsIn(String),
        }
        let mut accepts = Vec::new();
        let mut rejects = Vec::new();
        let mut reads: Vec<(String, String)> = Vec::new();
        let mut side: Option<Side> = None;
        let mut i = 0;
        while i < rest.len() {
            let c = rest.as_bytes()[i];
            if c.is_ascii_whitespace() {
                i += 1;
            } else if c == b'"' {
                let (text, next) = read_test_text(rest, i).map_err(|m| err(&m))?;
                side = match side.take() {
                    Some(Side::Accepts) => {
                        accepts.push(text);
                        Some(Side::Accepts)
                    }
                    Some(Side::Rejects) => {
                        rejects.push(text);
                        Some(Side::Rejects)
                    }
                    // The span, waiting on the `in "text"` that says where it
                    // is read from.
                    Some(Side::Reads) => Some(Side::ReadsSpan(text)),
                    Some(Side::ReadsSpan(span)) => {
                        return Err(err(&format!(
                            "`in` goes between the span {span:?} and the text it is read from"
                        )));
                    }
                    Some(Side::ReadsIn(span)) => {
                        reads.push((span, text));
                        // A second `reads` repeats the keyword, so that
                        // `reads "a" in "b" "c" in "d"` is a mistake rather
                        // than a second pair read by position.
                        None
                    }
                    None => return Err(err("a text follows accepts, reads or rejects")),
                };
                i = next;
            } else {
                let end = rest[i..].find(char::is_whitespace).map_or(rest.len(), |n| i + n);
                let word = &rest[i..end];
                // `in` goes between a span and its text and takes no texts of
                // its own, so it leaves the side as it is.
                if word == "in" {
                    let Some(Side::ReadsSpan(span)) = side.take() else {
                        return Err(err("`in` follows the span a `reads` names"));
                    };
                    side = Some(Side::ReadsIn(span));
                    i = end;
                    continue;
                }
                side = Some(match word {
                    "accepts" => Side::Accepts,
                    "rejects" => Side::Rejects,
                    "reads" => Side::Reads,
                    other => {
                        return Err(err(&format!(
                            "expected accepts, reads, rejects or a quoted text, found `{other}`"
                        )));
                    }
                });
                i = end;
            }
        }
        if let Some(Side::ReadsSpan(span) | Side::ReadsIn(span)) = side {
            return Err(err(&format!("reads {span:?} names no text to read it from")));
        }
        if accepts.is_empty() && rejects.is_empty() && reads.is_empty() {
            return Err(err("a test names at least one text it accepts, reads or rejects"));
        }
        self.tests.push(LibTest {
            file: None,
            line,
            name: name.to_string(),
            accepts,
            reads,
            rejects,
        });
        Ok(())
    }

    /// Record a `test lens` line from `NAME accepts "input" as "bytes"...
    /// rejects "input"...`: the lens's name, then `accepts` and `rejects`,
    /// each followed by the double-quoted inputs it covers, an input
    /// `accepts` covers followed by `as` and the bytes the lens's cut reads
    /// where the line gives them, and at least one input in all. A text
    /// reads `\"`, `\\`, `\n`, `\t` and `\xNN`.
    fn declare_lens_test(&mut self, decl: &str, line: usize) -> Result<(), ShapeError> {
        let err = |msg: &str| ShapeError { decl: format!("lens {decl}"), msg: msg.to_string() };
        let (name, rest) = decl.split_once(char::is_whitespace).unwrap_or((decl, ""));
        if name.is_empty() || !name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric()) {
            return Err(err("expected `test lens NAME accepts \"input\" as \"bytes\"... rejects \"input\"...`"));
        }
        /// Which clause the texts that follow belong to.
        #[derive(Clone, Copy)]
        enum Side {
            Accepts,
            /// `as`, waiting on the bytes the last accepted input reads as.
            As,
            Rejects,
        }
        let mut accepts: Vec<(Vec<u8>, Option<Vec<u8>>)> = Vec::new();
        let mut rejects = Vec::new();
        let mut side: Option<Side> = None;
        let mut i = 0;
        while i < rest.len() {
            let c = rest.as_bytes()[i];
            if c.is_ascii_whitespace() {
                i += 1;
            } else if c == b'"' {
                let (text, next) = read_test_bytes(rest, i).map_err(|m| err(&m))?;
                match side {
                    Some(Side::Accepts) => accepts.push((text, None)),
                    Some(Side::As) => {
                        let Some((_, read_as)) = accepts.last_mut() else {
                            return Err(err("`as` follows an input that accepts covers"));
                        };
                        *read_as = Some(text);
                        side = Some(Side::Accepts);
                    }
                    Some(Side::Rejects) => rejects.push(text),
                    None => return Err(err("an input follows accepts or rejects")),
                }
                i = next;
            } else {
                let end = rest[i..].find(char::is_whitespace).map_or(rest.len(), |n| i + n);
                side = Some(match (&rest[i..end], side) {
                    ("accepts", _) => Side::Accepts,
                    ("rejects", _) => Side::Rejects,
                    ("as", Some(Side::Accepts)) if accepts.last().is_some_and(|(_, read_as)| read_as.is_none()) => {
                        Side::As
                    }
                    ("as", _) => return Err(err("`as` follows an input that accepts covers, once for each")),
                    (other, _) => {
                        return Err(err(&format!("expected accepts, rejects, as or a quoted input, found `{other}`")));
                    }
                });
                i = end;
            }
        }
        if matches!(side, Some(Side::As)) {
            return Err(err("`as` names no bytes"));
        }
        if accepts.is_empty() && rejects.is_empty() {
            return Err(err("a test names at least one input it accepts or rejects"));
        }
        self.lens_tests.push(LensTest {
            file: None,
            line,
            name: name.to_string(),
            accepts,
            rejects,
            after: self.tests.len(),
        });
        Ok(())
    }

    /// Declare a lens from `NAME = EXPR`: a lens expression over the lenses
    /// TREX ships and the ones declared before it, each declared one written
    /// out as its own expression.
    ///
    /// # Errors
    ///
    /// A name that is not alphanumerics and underscores, that opens a test
    /// line's clause, or that a lens TREX ships or a lens declared here has
    /// already; an expression that does not parse; one no input can be read
    /// through, since each way through it puts a lens after a cut; or any
    /// lens in a [`Self::raw`] set.
    pub fn declare_lens(&mut self, decl: &str) -> Result<(), ShapeError> {
        self.takes_tokens(decl, "a lens")?;
        let err = |msg: String| ShapeError { decl: decl.to_string(), msg };
        let Some((name, expr)) = decl.split_once('=') else {
            return Err(err("expected `lens NAME = EXPR`".to_string()));
        };
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric()) {
            return Err(err(format!("'{name}' is no name for a lens; a name has only letters, digits and underscores")));
        }
        if matches!(name, "accepts" | "rejects" | "reads") {
            return Err(err(format!("{name} opens a test line's clause, so no lens takes it as its name")));
        }
        if crate::lens::lens(name).is_some() {
            return Err(err(format!("TREX ships a lens named {name}; give this one another name")));
        }
        if self.lens_of(name).is_some() {
            return Err(err(format!("a lens named {name} is declared here already")));
        }
        let source = expr.trim();
        let expr = crate::lens::parse_with(source, self).map_err(err)?;
        let Some(kind) = crate::lens::kind(&expr) else {
            return Err(err(format!(
                "no way through {source} reads an input: each way through it puts a lens after a cut"
            )));
        };
        self.lenses.push(DeclaredLens { name: name.to_string(), source: source.to_string(), expr, kind, file: None });
        Ok(())
    }

    /// Run every `test` line declared here against what the set finally
    /// declares, so a test may be anywhere in its file. A name accepts a
    /// text when its match in the text is the whole of it, from the first
    /// significant token to the last, and rejects a text when it matches
    /// nowhere in it. A lens accepts an input a way through it reads, as the
    /// bytes an `as` gives where it gives them, and rejects one no way
    /// through it reads. The expectations not met, in line order; a failing
    /// `accepts` carries the lex of its text on a second line of its message.
    #[must_use]
    pub fn run_tests(&self) -> Vec<TestFailure> {
        let mut failures = Vec::new();
        for line in self.test_lines() {
            let test = match line {
                TestLine::Atom(test) => test,
                TestLine::Lens(test) => {
                    self.run_lens_test(test, &mut failures);
                    continue;
                }
            };
            let fail = |msg: String| TestFailure {
                file: test.file.clone(),
                line: test.line,
                name: test.name.clone(),
                msg,
            };
            let pattern = match crate::parser::parse_with_shapes(&format!("\\{{{}}}", test.name), self) {
                Ok(pattern) => pattern,
                Err(e) => {
                    failures.push(fail(format!("cannot be tested: {}", e.msg)));
                    continue;
                }
            };
            let lexed_under = self.with_library_shapes(&pattern.library_kinds());
            for text in &test.accepts {
                let input = text.as_bytes();
                let found = crate::engine::scan_with_shapes(&pattern, input, self);
                let whole = significant_extent(input, &lexed_under);
                // The lex of the text is shown under the failure, because a text
                // that will not be taken whole usually lexed into something
                // other than what the writer of the line had in mind, and the
                // kinds say so where the bytes do not.
                let lexing = || {
                    let explainer = crate::explain::Explainer::new(&pattern, input, self);
                    let toks: Vec<String> = explainer
                        .tokens(0..input.len())
                        .iter()
                        .map(|(kind, text)| format!("{kind} {text:?}"))
                        .collect();
                    format!("\n  tokens: {}", toks.join(", "))
                };
                match (found.first(), whole) {
                    (Some(m), Some((first, last))) if m.start() == first && m.end() == last => {}
                    (Some(m), _) => failures.push(fail(format!(
                        "accepts {text:?}: matched only {:?} at {}..{}{}",
                        String::from_utf8_lossy(&input[m.range()]),
                        m.start,
                        m.end,
                        lexing()
                    ))),
                    (None, _) => failures.push(fail(format!("accepts {text:?}: no match{}", lexing()))),
                }
            }
            // A span read out of a larger text: the match must be exactly
            // those bytes, at the place the text puts them. A kind read from
            // the tokens around it takes part of a line and leaves the rest,
            // so `accepts` - which asks for the whole extent - is the wrong
            // question and this is the right one.
            for (span, text) in &test.reads {
                let input = text.as_bytes();
                let Some(at) = text.find(span.as_str()) else {
                    failures.push(fail(format!("reads {span:?}: {text:?} does not hold it")));
                    continue;
                };
                let want = at..at + span.len();
                match crate::engine::scan_with_shapes(&pattern, input, self).first() {
                    Some(m) if m.range() == want => {}
                    Some(m) => failures.push(fail(format!(
                        "reads {span:?} in {text:?}: read {:?} at {}..{}",
                        String::from_utf8_lossy(&input[m.range()]),
                        m.start,
                        m.end
                    ))),
                    None => failures.push(fail(format!("reads {span:?} in {text:?}: no match"))),
                }
            }
            for text in &test.rejects {
                let input = text.as_bytes();
                if let Some(m) = crate::engine::scan_with_shapes(&pattern, input, self).first() {
                    failures.push(fail(format!(
                        "rejects {text:?}: matched {:?} at {}..{}",
                        String::from_utf8_lossy(&input[m.range()]),
                        m.start,
                        m.end
                    )));
                }
            }
        }
        failures
    }

    /// Add to `failures` the expectations of the `test lens` line `test` that
    /// are not met.
    fn run_lens_test(&self, test: &LensTest, failures: &mut Vec<TestFailure>) {
        let fail = |msg: String| TestFailure {
            file: test.file.clone(),
            line: test.line,
            name: format!("lens {}", test.name),
            msg,
        };
        let Some(expr) = self.lens_of(&test.name) else {
            failures.push(fail(format!("cannot be tested: no lens named {} is declared here", test.name)));
            return;
        };
        for (input, read_as) in &test.accepts {
            let quoted = quoted_bytes(input);
            match crate::lens::first_reading(input, expr, self) {
                Err(why) => failures.push(fail(format!("accepts {quoted}: {why}"))),
                Ok(reading) => {
                    if let Some(want) = read_as
                        && reading.bytes != *want
                    {
                        failures.push(fail(format!(
                            "accepts {quoted} as {}: read through {} as {}",
                            quoted_bytes(want),
                            reading.path.join(" "),
                            quoted_bytes(&reading.bytes)
                        )));
                    }
                }
            }
        }
        for input in &test.rejects {
            match crate::lens::first_reading(input, expr, self) {
                Ok(reading) => failures.push(fail(format!(
                    "rejects {}: read through {} as {}",
                    quoted_bytes(input),
                    reading.path.join(" "),
                    quoted_bytes(&reading.bytes)
                ))),
                // What the system refused says nothing of whether the lens
                // rejects the input, so the line is not met.
                Err(crate::spill::ReadError::Refused { words, .. }) => failures.push(fail(format!("rejects {}: cannot be told: {words}", quoted_bytes(input)))),
                // The lens rejecting the input is what the line asks for, so
                // its reason is not a failure to report.
                Err(crate::spill::ReadError::Invalid(_rejected_as_the_line_asks)) => {}
            }
        }
    }

    /// Declare everything a pattern file says: `let NAME = PATTERN`, `kind
    /// NAME = PATTERN`, `shape NAME = `BYTES``, `shape-after NAME = `BYTES``
    /// and `test NAME accepts "text"... rejects "text"...` one a line, and a
    /// rule as a block, `rule NAME` over indented `field = value` lines, or
    /// as one line, `rule NAME [severity] "message" = PATTERN`, its other
    /// fields as `fix NAME = TEMPLATE`, `meta NAME KEY = VALUE`, `files NAME
    /// = GLOBS`, `unless NAME = PATTERN`, `record NAME = UNIT`, `record-start
    /// NAME = PATTERN` and `record-span NAME = PATTERN` lines below it. Blank
    /// lines and lines opening with `#` are skipped. A `fields` line gives a
    /// sub-pattern's fields, as [`Self::declare_fields`] reads it. The word
    /// `prefix` after a shape lets it be the start of a longer word, as
    /// [`Self::declare`] reads it.
    ///
    /// # Errors
    ///
    /// The first line that is not a declaration, or whose declaration is
    /// refused, with its line number in the message.
    pub fn declare_text(&mut self, text: &str) -> Result<(), ShapeError> {
        self.declare_lines(text, None)
    }

    /// [`Self::declare_text`], collecting into `members` the named patterns
    /// of a set built from the file, in order: each `let` and `rule` under
    /// its name, and each line that is not a declaration, parsed as a pattern
    /// against the declarations so far, under its line number. A line that is
    /// not a declaration is refused where no members are collected.
    ///
    /// # Errors
    ///
    /// As [`Self::declare_text`].
    pub fn declare_lines(
        &mut self,
        text: &str,
        mut members: Option<&mut Vec<(String, Pattern)>>,
    ) -> Result<(), ShapeError> {
        let lines: Vec<&str> = text.lines().collect();
        let mut i = 0;
        while i < lines.len() {
            let n = i + 1;
            let line = lines[i].trim();
            i += 1;
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let at = |mut e: ShapeError| {
                e.msg = format!("line {n}: {}", e.msg);
                e
            };
            let (keyword, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let rest = rest.trim();
            match keyword {
                "let" => {
                    self.declare_let(rest).map_err(at)?;
                    if let Some(members) = members.as_mut() {
                        let name = rest.split_once('=').map_or(rest, |(name, _)| name).trim();
                        let pattern = self.let_of(name).cloned().ok_or_else(|| {
                            at(ShapeError { decl: line.to_string(), msg: "the let declared nothing".to_string() })
                        })?;
                        members.push((name.to_string(), pattern));
                    }
                }
                "kind" => {
                    self.declare_kind(rest).map_err(at)?;
                }
                "shape" => {
                    self.declare(rest, Precedence::Before).map_err(at)?;
                }
                "shape-after" => {
                    self.declare(rest, Precedence::After).map_err(at)?;
                }
                "test" => self.declare_test(rest, n).map_err(at)?,
                "fields" => self.declare_fields(rest).map_err(at)?,
                "lens" => self.declare_lens(rest).map_err(at)?,
                "rule" => {
                    let is_block = !rest.is_empty() && rest.chars().all(|c| c == '_' || c.is_ascii_alphanumeric());
                    let rule = if is_block {
                        // The block's field lines: every indented line that
                        // follows, blank lines and comments among them skipped,
                        // up to the next line that opens at the margin.
                        let mut fields: Vec<(usize, &str)> = Vec::new();
                        while i < lines.len() {
                            let raw = lines[i];
                            let body = raw.trim();
                            if body.is_empty() || body.starts_with('#') {
                                i += 1;
                                continue;
                            }
                            if !raw.starts_with([' ', '\t']) {
                                break;
                            }
                            fields.push((i + 1, body));
                            i += 1;
                        }
                        self.rule_block(rest, n, &fields)?
                    } else {
                        self.rule_line(rest, n).map_err(at)?
                    };
                    let name = rule.name.clone();
                    let pattern = rule.pattern.clone();
                    self.add_rule(rule, line).map_err(at)?;
                    if let Some(members) = members.as_mut() {
                        members.push((name, pattern));
                    }
                }
                "fix" | "meta" | "files" | "unless" | "record" | "record-start" | "record-span" => {
                    self.rule_field_line(keyword, rest).map_err(at)?;
                }
                other => match members.as_mut() {
                    Some(members) => {
                        let pattern = crate::parser::parse_with_shapes(line, self).map_err(|e| {
                            at(ShapeError {
                                decl: line.to_string(),
                                msg: format!("pattern error at byte {}: {}", e.pos, e.msg),
                            })
                        })?;
                        members.push((n.to_string(), pattern));
                    }
                    None => {
                        return Err(at(ShapeError {
                            decl: line.to_string(),
                            msg: format!(
                                "unknown declaration `{other}`; a line opens with let, kind, shape, shape-after, test, fields, rule or lens, or one of a rule's fix, meta, files, unless, record, record-start or record-span"
                            ),
                        }));
                    }
                },
            }
        }
        Ok(())
    }

    /// A rule from its block: the name on the `rule NAME` line and the
    /// `field = value` lines under it, each with its line number. The
    /// pattern is read first, whichever line holds it, since the other
    /// fields are checked against its registers.
    fn rule_block(&self, name: &str, line: usize, fields: &[(usize, &str)]) -> Result<Rule, ShapeError> {
        let mut split: Vec<(usize, &str, &str)> = Vec::with_capacity(fields.len());
        for &(n, field_line) in fields {
            let (field, value) = field_line.split_once('=').ok_or_else(|| ShapeError {
                decl: field_line.to_string(),
                msg: format!("line {n}: a rule's field line is `field = value`"),
            })?;
            split.push((n, field.trim(), value.trim()));
        }
        let Some(&(n, _, source)) = split.iter().find(|(_, field, _)| *field == "pattern") else {
            return Err(ShapeError {
                decl: format!("rule {name}"),
                msg: format!("line {line}: rule {name} has no `pattern = PATTERN` line"),
            });
        };
        let pattern = self.rule_pattern(source).map_err(|mut e| {
            e.msg = format!("line {n}: {}", e.msg);
            e
        })?;
        let mut rule = Rule {
            file: None,
            line,
            name: name.to_string(),
            pattern,
            source: source.to_string(),
            message: String::new(),
            severity: Severity::Warning,
            fix: None,
            files: Vec::new(),
            unless: Vec::new(),
            record: None,
            meta: Vec::new(),
        };
        for &(n, field, value) in &split {
            let at = |mut e: ShapeError| {
                e.msg = format!("line {n}: {}", e.msg);
                e
            };
            match field {
                "pattern" => {}
                "message" => rule.message = value.to_string(),
                "severity" => {
                    rule.severity = Severity::parse(value).ok_or_else(|| {
                        at(ShapeError {
                            decl: format!("{field} = {value}"),
                            msg: format!("{value:?} is not a severity; write error, warning or note"),
                        })
                    })?;
                }
                _ => self.rule_field(&mut rule, field, value).map_err(at)?,
            }
        }
        if rule.message.is_empty() {
            return Err(ShapeError {
                decl: format!("rule {name}"),
                msg: format!("line {line}: rule {name} has no `message = TEXT` line"),
            });
        }
        Ok(rule)
    }

    /// A rule from one line: `NAME [severity] "message" = PATTERN`.
    fn rule_line(&self, decl: &str, line: usize) -> Result<Rule, ShapeError> {
        let err = |msg: &str| ShapeError { decl: decl.to_string(), msg: msg.to_string() };
        let form = "expected `rule NAME [error|warning|note] \"message\" = PATTERN`, or `rule NAME` over indented `field = value` lines";
        let (name, rest) = decl.split_once(char::is_whitespace).ok_or_else(|| err(form))?;
        let rest = rest.trim_start();
        let (severity, rest) = match rest.split_once(char::is_whitespace) {
            Some((word, after)) if !word.starts_with('"') => {
                let severity = Severity::parse(word)
                    .ok_or_else(|| err(&format!("{word:?} is not a severity; write error, warning or note")))?;
                (severity, after.trim_start())
            }
            _ => (Severity::Warning, rest),
        };
        if !rest.starts_with('"') {
            return Err(err(form));
        }
        let (message, next) = read_test_text(rest, 0).map_err(|m| err(&m))?;
        let rest = rest[next..].trim_start();
        let source = rest.strip_prefix('=').ok_or_else(|| err(form))?.trim();
        if source.is_empty() {
            return Err(err("the rule has no pattern after `=`"));
        }
        let pattern = self.rule_pattern(source)?;
        Ok(Rule {
            file: None,
            line,
            name: name.to_string(),
            pattern,
            source: source.to_string(),
            message,
            severity,
            fix: None,
            files: Vec::new(),
            unless: Vec::new(),
            record: None,
            meta: Vec::new(),
        })
    }

    /// A rule's pattern, parsed against the declarations so far.
    fn rule_pattern(&self, source: &str) -> Result<Pattern, ShapeError> {
        crate::parser::parse_with_shapes(source, self).map_err(|e| ShapeError {
            decl: source.to_string(),
            msg: format!("pattern error at byte {}: {}", e.pos, e.msg),
        })
    }

    /// A field of a rule beyond its pattern, message and severity, from a
    /// block line or a `FIELD NAME = VALUE` line: `fix`, `files`, `unless`,
    /// `record`, `record-start`, `record-span` or `meta.KEY`.
    fn rule_field(&self, rule: &mut Rule, field: &str, value: &str) -> Result<(), ShapeError> {
        let err = |msg: String| ShapeError { decl: format!("{field} = {value}"), msg };
        match field {
            "fix" => rule.fix = Some(value.to_string()),
            "files" => {
                rule.files = value.split(',').map(str::trim).filter(|g| !g.is_empty()).map(str::to_string).collect();
                if rule.files.is_empty() {
                    return Err(err("files names at least one glob, as -g takes them".to_string()));
                }
            }
            "unless" => rule.unless.push(self.rule_pattern(value)?),
            "record" => {
                rule.record = Some(crate::records::RecordUnit::parse(value).map_err(err)?);
            }
            "record-start" => rule.record = Some(crate::records::RecordUnit::Start(self.rule_pattern(value)?)),
            "record-span" => rule.record = Some(crate::records::RecordUnit::Span(self.rule_pattern(value)?)),
            _ => match field.strip_prefix("meta.") {
                Some(key) if !key.is_empty() && key.chars().all(|c| c == '_' || c == '-' || c.is_ascii_alphanumeric()) => {
                    rule.meta.push((key.to_string(), value.to_string()));
                }
                Some(key) => return Err(err(format!("{key:?} is not a metadata key; a key is alphanumerics, underscores and hyphens"))),
                None => {
                    return Err(err(format!(
                        "{field:?} is not a rule field; a rule takes pattern, message, severity, fix, files, unless, record, record-start, record-span and meta.KEY"
                    )));
                }
            },
        }
        Ok(())
    }

    /// A `FIELD NAME ... = VALUE` line below a one-line rule: the field set
    /// on the rule declared under NAME above it; `meta NAME KEY = VALUE`
    /// carries the key before the `=`.
    fn rule_field_line(&mut self, field: &str, rest: &str) -> Result<(), ShapeError> {
        let err = |msg: String| ShapeError { decl: format!("{field} {rest}"), msg };
        let (name, rest) = rest
            .split_once(char::is_whitespace)
            .ok_or_else(|| err(format!("expected `{field} NAME = VALUE`")))?;
        let rest = rest.trim_start();
        let (key, value) = match field {
            "meta" => {
                let (key, value) = rest.split_once('=').ok_or_else(|| err("expected `meta NAME KEY = VALUE`".to_string()))?;
                (format!("meta.{}", key.trim()), value.trim())
            }
            _ => {
                let value = rest.strip_prefix('=').ok_or_else(|| err(format!("expected `{field} NAME = VALUE`")))?;
                (field.to_string(), value.trim())
            }
        };
        let position = self
            .rules
            .iter()
            .position(|r| r.name == name)
            .ok_or_else(|| err(format!("no rule named {name} is declared above this line")))?;
        let mut rule = self.rules[position].clone();
        self.rule_field(&mut rule, &key, value)?;
        if let Some(fix) = &rule.fix {
            crate::rewrite::Template::parse_of_kinds(fix, &rule.pattern.capture_kinds()).map_err(|e| {
                err(format!("fix error at byte {}: {}", e.pos, e.msg))
            })?;
        }
        self.rules[position] = rule;
        Ok(())
    }

    /// Register `rule`: its name checked as a declaration's and against the
    /// rules so far, its message and fix checked as templates over its
    /// registers, and the rule made a sub-pattern under its name.
    fn add_rule(&mut self, rule: Rule, decl: &str) -> Result<(), ShapeError> {
        let err = |msg: String| ShapeError { decl: decl.to_string(), msg };
        self.check_name(decl, &rule.name)?;
        if self.rules.iter().any(|r| r.name == rule.name) {
            return Err(err(format!("rule {} is declared twice", rule.name)));
        }
        let kinds = rule.pattern.capture_kinds();
        crate::rewrite::Template::parse_report_of_kinds(&rule.message, &kinds)
            .map_err(|e| err(format!("message error at byte {}: {}", e.pos, e.msg)))?;
        if let Some(fix) = &rule.fix {
            crate::rewrite::Template::parse_of_kinds(fix, &kinds)
                .map_err(|e| err(format!("fix error at byte {}: {}", e.pos, e.msg)))?;
        }
        self.lets.push((rule.name.clone(), rule.pattern.clone()));
        self.rules.push(rule);
        Ok(())
    }

    /// This set with the library shapes and kinds `ids` name added, for a
    /// lex that has to produce the tokens a pattern naming them reads.
    #[must_use]
    pub(crate) fn with_library_shapes(&self, ids: &[u8]) -> ShapeSet {
        let mut set = self.clone();
        for &id in ids {
            if set.shapes.iter().any(|s| s.id == id) || set.kinds.iter().any(|k| k.id == id) {
                continue;
            }
            if let Some(shape) = crate::library::shape_of(id) {
                set.shapes.push(shape.clone());
            } else if let Some(kind) = crate::library::kind_of(id) {
                set.kinds.push(kind.clone());
            }
        }
        set
    }

    /// The shapes of this set without its kinds, for a lex that asks where a
    /// token can be cut: a kind joins whole tokens and cuts none.
    #[must_use]
    pub(crate) fn without_kinds(&self) -> ShapeSet {
        ShapeSet { shapes: self.shapes.clone(), ..ShapeSet::default() }
    }

    /// The longest shape matching at `i`, as `(id, end)`, among those with the
    /// given precedence whose guard accepts the bytes. A shape that is no
    /// `prefix` does not cut a word. A longer span wins; equal spans go to the
    /// earlier declaration.
    #[must_use]
    pub fn longest_at(&self, input: &[u8], i: usize, when: Precedence) -> Option<(u8, usize)> {
        let mut best: Option<(u8, usize)> = None;
        for s in &self.shapes {
            if s.precedence != when {
                continue;
            }
            // The window is the shape's own maximum match length, bounding the
            // slice each position reads. The longest the pattern reaches may
            // run into what follows, and a shorter end can still be the token.
            let hi = (i + s.window).min(input.len());
            let accepts = |len: usize| {
                len > 0 && (s.prefix || !crate::lexer::cuts_a_word(input, i + len)) && s.guard.is_none_or(|guard| guard(&input[i..i + len]))
            };
            let Some(len) = s.pat.longest_inside(input, i, hi, accepts) else {
                continue;
            };
            if best.is_none_or(|(_, e)| i + len > e) {
                best = Some((s.id, i + len));
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name the parser reads before it looks for a declaration is
    /// refused in each form of declaration, and a name read after it is not.
    #[test]
    fn a_name_that_a_declaration_could_never_give_is_refused() {
        for name in ["number", "qty", "hash", "name", "string", "boolean", "tag", "comment", "value", "event", "sample"] {
            let mut set = ShapeSet::new();
            let refused = [
                set.declare(&format!("{name} = `A\\d{{3}}`"), Precedence::Before).err(),
                set.declare(&format!("{name} = `A\\d{{3}}`"), Precedence::After).err(),
                set.declare_kind(&format!("{name} = \"a\" \\N")).err(),
                set.declare_let(&format!("{name} = \"a\" \\N")).err(),
            ];
            for why in refused {
                let why = why.unwrap_or_else(|| panic!("{name} is accepted"));
                assert_eq!(why.msg, format!("TREX has a kind with the name {name}; choose another name"));
            }
            assert!(!set.is_free(name), "{name}");
        }
        for name in ["title", "row", "text", "null", "call"] {
            let mut set = ShapeSet::new();
            set.declare_let(&format!("{name} = \"a\" \\N")).unwrap_or_else(|why| panic!("{name}: {}", why.msg));
            let pattern = crate::parser::parse_with_shapes(&format!("\\{{{name}}}"), &set).expect("a declared name");
            assert_eq!(crate::scan_with_shapes(&pattern, b"a 5", &set).len(), 1, "{name}");
        }
    }

    #[test]
    fn declares_and_matches_a_bounded_shape() {
        let mut set = ShapeSet::new();
        let id = set.declare("order = `[A-Z]{3}-[0-9]{4}`", Precedence::Before).expect("declares");
        assert_eq!(id, 0);
        assert_eq!(set.id_of("order"), Some(0));
        assert_eq!(set.name_of(0), Some("order"));
        let input = b"ABC-1234 rest";
        assert_eq!(set.longest_at(input, 0, Precedence::Before), Some((0, 8)));
        assert_eq!(set.longest_at(input, 9, Precedence::Before), None);
    }

    /// The name a kind is borrowed under is the name `kind_name` makes for
    /// it: a declared shape's, that of an id this set does not declare, and
    /// a built-in kind's.
    #[test]
    fn a_kinds_borrowed_name_is_the_name_kind_name_makes() {
        let mut set = ShapeSet::new();
        let id = set.declare("order = `[A-Z]{3}-[0-9]{4}`", Precedence::Before).expect("declares");
        assert_eq!(set.kind_str(TokenKind::Custom(id)), "order");
        for kind in [TokenKind::Custom(id), TokenKind::Custom(250), TokenKind::Word, TokenKind::Number] {
            assert_eq!(set.kind_str(kind), set.kind_name(kind), "{kind:?}");
        }
    }

    #[test]
    fn an_unbounded_shape_is_rejected_at_declaration() {
        let mut set = ShapeSet::new();
        let e = set.declare("wild = `[A-Z]+`", Precedence::Before).unwrap_err();
        assert!(e.msg.contains("bounded"), "got {:?}", e.msg);
        assert!(set.is_empty(), "a rejected shape is not stored");
    }

    #[test]
    fn malformed_declarations_are_rejected() {
        let mut set = ShapeSet::new();
        for bad in [
            "no equals sign",
            "name = missing backticks",
            "= `[A-Z]`",
            "bad name = `[A-Z]`",
            "x = ``",
        ] {
            assert!(set.declare(bad, Precedence::Before).is_err(), "should reject: {bad}");
        }
    }

    #[test]
    fn a_name_may_not_shadow_a_builtin_atom_or_repeat() {
        let mut set = ShapeSet::new();
        assert!(set.declare("ip = `[0-9]{3}`", Precedence::Before).is_err());
        set.declare("area = `[A-Z]{2}`", Precedence::Before).expect("declares");
        assert!(set.declare("area = `[a-z]{2}`", Precedence::Before).is_err());
    }

    #[test]
    fn the_longest_shape_wins_and_ties_go_to_declaration_order() {
        let mut set = ShapeSet::new();
        set.declare("short = `[A-Z]{2}`", Precedence::Before).expect("declares");
        set.declare("long = `[A-Z]{4}`", Precedence::Before).expect("declares");
        assert_eq!(set.longest_at(b"ABCD", 0, Precedence::Before), Some((1, 4)));
        assert_eq!(set.longest_at(b"AB c", 0, Precedence::Before), Some((0, 2)));
    }

    #[test]
    fn a_pattern_file_declares_sub_patterns_kinds_and_shapes() {
        let mut set = ShapeSet::new();
        set.declare_text(
            "# a file\nlet kv = \\W \"=\" \\N\nkind pair = \\{kv}\nshape area = `[A-Z]{3}`\n\nshape-after code = `[0-9]{2}`\n",
        )
        .expect("declares");
        assert!(set.let_of("kv").is_some());
        assert_eq!(set.id_of("pair"), Some(0));
        assert_eq!(set.id_of("area"), Some(1));
        assert_eq!(set.id_of("code"), Some(2));
        assert_eq!(set.name_of(0), Some("pair"));
        assert_eq!(set.pattern_kinds().len(), 1);
        assert!(!set.is_empty());
        let e = set.declare_text("shrug x = `a`").unwrap_err();
        assert!(e.msg.contains("line 1"), "{e}");
        let e = set.declare_text("let area = \\W").unwrap_err();
        assert_eq!(e.msg, "line 1: a shape or kind with the name area is declared already");
        set.declare_text("let kv = \\N").expect("a later let is accepted");
        assert!(matches!(set.let_of("kv"), Some(Pattern::Atom(_))), "a later let shadows an earlier one");
    }

    #[test]
    fn test_lines_state_what_a_name_matches_and_name_their_line_when_it_does_not() {
        let mut set = ShapeSet::new();
        set.declare_text(
            "let rhs = \\N | \\Q\ntest assign accepts \"x = 1\" \"y = \\\"bob\\\"\" rejects \"x == 1\"\nkind assign = \\W \"=\" \\{rhs}\ntest rhs accepts \"42\" rejects \"forty\"\n",
        )
        .expect("declares");
        assert_eq!(set.tests().len(), 2);
        assert_eq!(set.tests()[0].line, 2);
        assert_eq!(set.tests()[0].accepts, vec!["x = 1".to_string(), "y = \"bob\"".to_string()]);
        assert_eq!(set.tests()[0].rejects, vec!["x == 1".to_string()]);
        assert!(set.run_tests().is_empty(), "{:?}", set.run_tests());

        let mut set = ShapeSet::new();
        set.declare_text(
            "let rhs = \\N\ntest rhs accepts \"42\" \"\\\"bob\\\"\" rejects \"4 2\"\ntest nosuch accepts \"x\"\ntest iban accepts \"GB82 WEST 1234 5698 7654 32\" rejects \"GB82WEST12345698765433\"\n",
        )
        .expect("declares");
        let failures: Vec<String> = set.run_tests().iter().map(ToString::to_string).collect();
        assert_eq!(
            failures,
            vec![
                "line 2: rhs accepts \"\\\"bob\\\"\": no match\n  tokens: quoted \"\\\"bob\\\"\"".to_string(),
                "line 2: rhs rejects \"4 2\": matched \"4\" at 0..1".to_string(),
                "line 3: nosuch cannot be tested: unknown name \\{nosuch}; TREX has no kind or unit of this name, and nothing declares one".to_string(),
            ]
        );

        let e = ShapeSet::new().declare_text("test rhs \"42\"").expect_err("a text before a keyword");
        assert!(e.msg.contains("follows accepts, reads or rejects"), "{e}");
        let e = ShapeSet::new().declare_text("test rhs accepts").expect_err("no text");
        assert!(e.msg.contains("at least one text"), "{e}");
        let e = ShapeSet::new().declare_text("test rhs accepts \"4").expect_err("unterminated");
        assert!(e.msg.contains("unterminated"), "{e}");
        let e = ShapeSet::new().declare_text("test rhs accepts \"\\q\"").expect_err("unknown escape");
        assert!(e.msg.contains("unknown escape \\q"), "{e}");
        let e = ShapeSet::new().declare_text("test rhs matches \"4\"").expect_err("unknown word");
        assert!(e.msg.contains("found `matches`"), "{e}");

        // A `reads` names one span and the one text it is read out of, and
        // both the keyword between them and the text after it are required:
        // a pair read by position would take `reads "a" "b" "c" "d"` for two
        // pairs, which is the reading the writer of such a line least meant.
        let mut set = ShapeSet::new();
        set.declare_text("test kelvin reads \"4.2K\" in \"cooled to 4.2K overnight\"\n").expect("declares");
        assert_eq!(set.tests()[0].reads, vec![("4.2K".to_string(), "cooled to 4.2K overnight".to_string())]);
        assert!(set.run_tests().is_empty(), "{:?}", set.run_tests());
        let e = ShapeSet::new().declare_text("test rhs reads \"4\"").expect_err("no text to read from");
        assert!(e.msg.contains("names no text to read it from"), "{e}");
        let e = ShapeSet::new().declare_text("test rhs reads \"4\" in").expect_err("no text after in");
        assert!(e.msg.contains("names no text to read it from"), "{e}");
        let e = ShapeSet::new().declare_text("test rhs reads \"4\" \"a 4 b\"").expect_err("no in");
        assert!(e.msg.contains("`in` goes between the span \"4\""), "{e}");
        let e = ShapeSet::new().declare_text("test rhs accepts \"4\" in \"a\"").expect_err("in alone");
        assert!(e.msg.contains("`in` follows the span a `reads` names"), "{e}");
    }

    #[test]
    fn a_declared_lens_reads_through_its_expression_and_its_tests_say_what_it_reads_as() {
        // "//5oAGkA" is base64 for "hi" in UTF-16 behind a byte order mark, and
        // `either` names `b64text`, declared above it.
        let mut set = ShapeSet::new();
        set.declare_text(concat!(
            "lens b64text = base64 text\n",
            "test lens b64text accepts \"//5oAGkA\" as \"hi\" rejects \"a-b c\"\n",
            "test rhs accepts \"42\"\n",
            "let rhs = \\N\n",
            "lens utf16 = text\n",
            "test lens utf16 accepts \"\\xFF\\xFEh\\x00i\\x00\" as \"hi\"\n",
            "lens either = (b64text | base64) compress\n",
            "test lens either accepts \"aGk=\" as \"hi\"\n",
        ))
        .expect("declares");
        assert_eq!(set.lenses().iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["b64text", "utf16", "either"]);
        assert_eq!(set.lenses()[2].source, "(b64text | base64) compress");
        assert_eq!(set.lens_tests()[0].accepts, [(b"//5oAGkA".to_vec(), Some(b"hi".to_vec()))]);
        assert_eq!(set.lens_tests()[1].accepts[0].0, [0xFF, 0xFE, b'h', 0, b'i', 0]);
        let lines: Vec<usize> = set
            .test_lines()
            .iter()
            .map(|line| match line {
                TestLine::Atom(test) => test.line,
                TestLine::Lens(test) => test.line,
            })
            .collect();
        assert_eq!(lines, [2, 3, 6, 8], "atom and lens tests in declaration order");
        assert!(set.run_tests().is_empty(), "{:?}", set.run_tests());
        let either = crate::lens::parse_with("either", &set).expect("a declared lens");
        let reading = crate::lens::read_with(b"aGk=", &either, &set).expect("reads");
        assert_eq!((reading.bytes.to_vec(), reading.path), (b"hi".to_vec(), vec!["base64", "compress"]));

        let mut set = ShapeSet::new();
        set.declare_text("lens b64 = base64\ntest lens b64 accepts \"aGk=\" as \"ho\" \"a-b c\" rejects \"aGk=\"\ntest lens nosuch accepts \"x\"\n")
            .expect("declares");
        let failures: Vec<String> = set.run_tests().iter().map(ToString::to_string).collect();
        assert_eq!(
            failures,
            [
                "line 2: lens b64 accepts \"aGk=\" as \"ho\": read through base64 standard as \"hi\"",
                "line 2: lens b64 accepts \"a-b c\": no way through the lens expression reads this input: base64: not a base64 payload: a character outside the alphabet, or a length no payload has",
                "line 2: lens b64 rejects \"aGk=\": read through base64 standard as \"hi\"",
                "line 3: lens nosuch cannot be tested: no lens named nosuch is declared here",
            ]
        );

        for (text, says) in [
            ("lens text = base64", "TREX ships a lens named text"),
            ("lens b = base64\nlens b = text", "a lens named b is declared here already"),
            ("lens c = gzipped", "there is no lens named gzipped"),
            ("lens never = compress base64", "no way through compress base64 reads an input"),
            ("lens later = sooner\nlens sooner = base64", "there is no lens named sooner"),
            ("lens accepts = base64", "accepts opens a test line's clause"),
            ("lens b-c = base64", "'b-c' is no name for a lens; a name has only letters, digits and underscores"),
            ("lens b64", "expected `lens NAME = EXPR`"),
            ("test lens b64 accepts \"aGk=\" as", "`as` names no bytes"),
            ("test lens b64 as \"x\"", "`as` follows an input that accepts covers"),
            ("test lens b64 accepts \"a\" as \"b\" as \"c\"", "once for each"),
            ("test lens b64 accepts \"\\x4\"", "\\x in a test text takes two hex digits"),
            ("test lens b64 \"x\"", "an input follows accepts or rejects"),
        ] {
            let e = ShapeSet::new().declare_text(text).expect_err(text);
            assert!(e.msg.contains(says), "{text:?}: {e}");
        }

        // `test lens accepts ...` tests an atom named `lens`.
        let mut set = ShapeSet::new();
        set.declare_text("let lens = \\W\ntest lens accepts \"word\"\n").expect("declares");
        assert_eq!((set.tests().len(), set.lens_tests().len()), (1, 0));
        assert!(set.run_tests().is_empty(), "{:?}", set.run_tests());

        // A lens line and its test line declared one at a time, as a library
        // declares them, and a lens is not an atom.
        let mut decls = crate::declarations::Declarations::new();
        decls.declare("lens b64 = base64", None).expect("a lens line");
        decls.declare("test lens b64 accepts \"aGk=\" as \"hi\"", None).expect("a lens test line");
        assert!(decls.set().run_tests().is_empty(), "{:?}", decls.set().run_tests());
        assert!(decls.atoms().expect("atoms").is_empty());
    }

    #[test]
    fn a_guarded_shape_takes_the_longest_end_its_check_accepts() {
        let mut set = ShapeSet::new();
        set.declare("digits = `[0-9]{4}( [0-9]{2}){0,2}`", Precedence::Before).expect("declares");
        set.shapes[0].guard = Some(|text: &[u8]| text.len() % 2 == 1);
        assert_eq!(set.longest_at(b"1234 56 78 x", 0, Precedence::Before), Some((0, 7)));
        assert_eq!(set.longest_at(b"1234 x", 0, Precedence::Before), None);
    }

    /// A shape ends at the end of a word, unless its declaration says that it
    /// can be the start of a longer one.
    #[test]
    fn a_shape_does_not_cut_a_word() {
        let end = |decl: &str, text: &str| {
            let mut set = ShapeSet::new();
            set.declare(decl, Precedence::Before).unwrap_or_else(|e| panic!("{decl}: {e}"));
            set.longest_at(text.as_bytes(), 0, Precedence::Before).map(|(_, end)| end)
        };
        let customer = r"customer = `C\d{5}`";
        for whole in ["C00042", "C00042 paid", "C00042-7", "C00042.", "C00042\u{5df2}\u{53d1}\u{8d27}"] {
            assert_eq!(end(customer, whole), Some(6), "{whole:?}");
        }
        for longer in ["C0004217", "C00042x", "C00042_a", "C00042\u{e9}", "C00042\u{44f}"] {
            assert_eq!(end(customer, longer), None, "{longer:?}");
            assert_eq!(end(&format!("{customer} prefix"), longer), Some(6), "{longer:?}");
        }
        // A shorter end that cuts nothing is taken.
        assert_eq!(end(r"pair = `\d{2}(-\d{2})?`", "12-345"), Some(2));
        // The last letter can have two bytes.
        assert_eq!(end("short = `[a-z\u{e9}]{2}`", "f\u{e9}s"), None);
        assert_eq!(end("short = `[a-z\u{e9}]{2}`", "f\u{e9} s"), Some(3));
        // A shape that ends with a sign or with `_` cuts no word.
        assert_eq!(end("key = `sk_`", "sk_live"), Some(3));
        assert_eq!(end("arrow = `=>`", "=>x"), Some(2));
        assert_eq!(end("order = `\u{8ba2}\u{5355}`", "\u{8ba2}\u{5355}\u{53f7}42"), Some(6), "a text without spaces");
        // An edge that the shape itself names is read from the input.
        assert_eq!(end(r"stem = `[a-z]{3}\B` prefix", "running"), Some(3));
        assert_eq!(end(r"stem = `[a-z]{3}\B` prefix", "run fast"), None);
        let mut set = ShapeSet::new();
        let refused = set.declare(r"customer = `C\d{5}` anywhere", Precedence::Before).expect_err("another word");
        assert_eq!(refused.msg, "only the word prefix can follow the regular expression of a shape; it lets the shape be the start of a longer word");
    }

    #[test]
    fn precedence_partitions_the_set() {
        let mut set = ShapeSet::new();
        set.declare("early = `[A-Z]{2}`", Precedence::Before).expect("declares");
        set.declare("late = `[0-9]{2}`", Precedence::After).expect("declares");
        assert_eq!(set.longest_at(b"AB", 0, Precedence::Before), Some((0, 2)));
        assert_eq!(set.longest_at(b"AB", 0, Precedence::After), None);
        assert_eq!(set.longest_at(b"12", 0, Precedence::After), Some((1, 2)));
        assert_eq!(set.longest_at(b"12", 0, Precedence::Before), None);
    }
}
