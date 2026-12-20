//! Test support: the corpus the detection tests read, the dumps the Python
//! oracles in tools/ write under the corpus's oracle directory, one a file,
//! read back as what the Python readers gave, and the case foldings of the
//! Unicode Consortium's CaseFolding.txt beside what Python folds to.

use std::path::{Path, PathBuf};

/// The corpus directory: the one TREX_CORPUS names, else target/corpus.
pub(crate) fn corpus_dir() -> PathBuf {
    match std::env::var_os("TREX_CORPUS") {
        Some(dir) => PathBuf::from(dir),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
    }
}

/// The directory of the corpus source `source`, as tools/corpus.tsv names
/// it in its `#dir` lines.
pub(crate) fn source_dir(source: &str) -> PathBuf {
    let dir = include_str!("../tools/corpus.tsv")
        .lines()
        .filter_map(|line| line.strip_prefix("#dir\t"))
        .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
        .unwrap_or_else(|| panic!("tools/corpus.tsv names the directory of {source}"));
    corpus_dir().join(dir)
}

/// The lines tools/raw_regex_oracle.py writes for the raw searches the set
/// engine runs.
pub(crate) fn raw_search_dump() -> String {
    let path = corpus_dir().join("oracle").join("raw_regex").join("python_re_backtracking.tsv");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/raw_regex_oracle.py --backtracking`", path.display()))
}

/// The bytes the hex digits `h` spell.
pub(crate) fn from_hex(h: &str) -> Vec<u8> {
    (0..h.len()).step_by(2).map(|k| u8::from_str_radix(&h[k..k + 2], 16).expect("two hex digits")).collect()
}

/// Each case of [`raw_search_dump`]: its pattern, its input and the empty-loop
/// reading it is built with.
pub(crate) fn raw_search_cases() -> Vec<(String, Vec<u8>, crate::EmptyLoop)> {
    raw_search_dump()
        .lines()
        .map(|line| {
            let mut fields = line.split('\t');
            let pattern = String::from_utf8(from_hex(fields.next().expect("a pattern"))).expect("a pattern in UTF-8");
            let input = from_hex(fields.next().expect("an input"));
            let reading = if fields.next() == Some("perl") { crate::EmptyLoop::Perl } else { crate::EmptyLoop::Thompson };
            (pattern, input, reading)
        })
        .collect()
}

/// One member line of a 7z or a container dump.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DumpMember {
    pub name: String,
    /// The byte count and the SHA-256 hex, or `None` for a directory.
    pub bytes: Option<(usize, String)>,
    /// Every field of the member line, as written; empty for a directory.
    pub fields: Vec<(String, String)>,
}

impl DumpMember {
    /// The field `key` of the member line, where the dump has it.
    pub fn field(&self, key: &str) -> Option<&str> {
        field(&self.fields, key)
    }
}

/// One dump: what the oracle read from one compressed file.
#[derive(Clone, Debug)]
pub(crate) struct Dump {
    /// The compressed file's name.
    pub name: String,
    /// The compressed file.
    pub file: PathBuf,
    pub format: String,
    /// Why the oracle refused the file, where it did.
    pub error: Option<String>,
    /// The decoded byte count and SHA-256 hex, where the oracle read it.
    pub bytes: Option<(usize, String)>,
    pub streams: usize,
    pub trailing: usize,
    pub methods: String,
    pub members: Vec<DumpMember>,
    /// Every field of the file line, as written.
    pub fields: Vec<(String, String)>,
    /// Every line after the file line, as written.
    pub lines: Vec<String>,
}

impl Dump {
    /// The compressed file's bytes.
    pub fn data(&self) -> Vec<u8> {
        std::fs::read(&self.file).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", self.file.display()))
    }

    /// The field `key` of the file line, where the dump has it.
    pub fn field(&self, key: &str) -> Option<&str> {
        field(&self.fields, key)
    }

    /// The field `key` as a count; a panic names the dump where it is not
    /// one.
    pub fn count(&self, key: &str) -> Option<usize> {
        count(&self.fields, key)
    }
}

fn fields(parts: &[&str]) -> Vec<(String, String)> {
    parts.iter().filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn field<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// The field `key` as a count, where the dump has it.
fn count(pairs: &[(String, String)], key: &str) -> Option<usize> {
    let value = field(pairs, key)?;
    match value.parse() {
        Ok(n) => Some(n),
        Err(not_a_count) => panic!("a dump field {key}={value} that is not a count: {not_a_count}"),
    }
}

/// Every dump of `source`: its files are the source's for a corpus source,
/// and the written variants beside the dumps for a `-written` one.
pub(crate) fn dumps(source: &str) -> Vec<Dump> {
    dumps_of(source, |_format| true)
}

/// The dumps of `source` whose format `wanted` takes, as [`dumps`] gives them.
/// Each dump's first line is read before the rest, so a dump another oracle
/// wrote, or one whose format `wanted` refuses, is passed over without reading
/// the rest of it.
pub(crate) fn dumps_of(source: &str, wanted: impl Fn(&str) -> bool) -> Vec<Dump> {
    use std::io::{BufRead as _, Read as _};
    let dir = corpus_dir().join("oracle").join(source);
    let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dir.display()));
    let mut out = Vec::new();
    // The oracle's dumps found, of every format.
    let mut found = 0;
    for entry in entries {
        let path = entry.expect("a directory entry").path();
        let Some(stem) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".dump")) else {
            continue;
        };
        let file = if source.ends_with("-written") { dir.join(stem) } else { source_dir(source).join(stem.replace("__", "/")) };
        let mut reader = std::io::BufReader::new(std::fs::File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())));
        let mut first = String::new();
        let taken = reader.read_line(&mut first).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(taken > 0, "{}: an empty dump", path.display());
        let head: Vec<&str> = first.trim_end_matches(['\n', '\r']).split('\t').collect();
        // The image oracles write their dumps beside these, named for their
        // own files; a dump of theirs has no format field.
        if head.first() != Some(&"file") || !head.iter().any(|p| p.starts_with("format=")) {
            continue;
        }
        found += 1;
        let pairs = fields(&head[1..]);
        if !wanted(field(&pairs, "format").unwrap_or("")) {
            continue;
        }
        let mut text = String::new();
        reader.read_to_string(&mut text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let rest: Vec<&str> = text.lines().collect();
        let bytes = match (field(&pairs, "sha256"), count(&pairs, "bytes")) {
            (Some(sha), Some(n)) => Some((n, sha.to_string())),
            _ => None,
        };
        let members = rest
            .iter()
            .filter_map(|line| {
                let parts: Vec<&str> = line.split('\t').collect();
                if parts.first() != Some(&"member") {
                    return None;
                }
                let name = parts.get(1).map_or("", |n| n).to_string();
                if parts.get(2) == Some(&"directory") {
                    return Some(DumpMember { name, bytes: None, fields: Vec::new() });
                }
                let member = fields(&parts[2..]);
                let bytes = match (field(&member, "sha256"), count(&member, "bytes")) {
                    (Some(sha), Some(n)) => Some((n, sha.to_string())),
                    _ => None,
                };
                Some(DumpMember { name, bytes, fields: member })
            })
            .collect();
        out.push(Dump {
            name: file.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()),
            file,
            format: field(&pairs, "format").unwrap_or("").to_string(),
            error: field(&pairs, "error").map(str::to_string),
            bytes,
            streams: count(&pairs, "streams").unwrap_or(1),
            trailing: count(&pairs, "trailing").unwrap_or(0),
            methods: field(&pairs, "methods").unwrap_or("").to_string(),
            members,
            fields: pairs,
            lines: rest.iter().map(|line| (*line).to_string()).collect(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    assert!(found > 0, "{}: no dumps; run `python tools/fetch_corpus.py`", dir.display());
    out
}

/// The SHA-256 of `bytes` as lowercase hex, as the dumps write it.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    crate::checksum::sha256(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// `text` as Python's json.dumps writes a string, as the dumps write their
/// paths and texts: quoted, the quote and the backslash escaped, and every
/// character outside printable ASCII written as its UTF-16 units.
pub(crate) fn py_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\x20'..='\x7e' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

/// The character the hexadecimal code point `hex` names, for a line of `from`.
fn character(hex: &str, from: &Path) -> char {
    match u32::from_str_radix(hex, 16).map(char::from_u32) {
        Ok(Some(c)) => c,
        Ok(None) => panic!("{}: {hex} is no character", from.display()),
        Err(why) => panic!("{}: {hex:?} is no code point: {why}", from.display()),
    }
}

/// The text whose characters are the code points of `hexes`, in hexadecimal
/// with spaces between, for a line of `from`.
fn characters(hexes: &str, from: &Path) -> String {
    hexes.split_whitespace().map(|hex| character(hex, from)).collect()
}

/// The foldings of the Unicode Consortium's CaseFolding.txt, the corpus
/// source unicode-casefolding.
pub(crate) struct CaseFoldings {
    /// The Unicode version the file's first line names.
    pub version: (u8, u8, u8),
    /// Simple case folding: each character with a C or an S line, with the
    /// character the line folds it to.
    pub simple: std::collections::BTreeMap<char, char>,
    /// Full case folding: each character with an F or a C line, with the
    /// characters the line folds it to.
    pub full: std::collections::BTreeMap<char, String>,
}

impl CaseFoldings {
    /// `text` with each character folded by simple case folding.
    pub fn simply(&self, text: &str) -> String {
        text.chars()
            .map(|c| match self.simple.get(&c) {
                Some(&folded) => folded,
                None => c,
            })
            .collect()
    }

    /// `text` with each character folded by full case folding.
    pub fn fully(&self, text: &str) -> String {
        let mut out = String::new();
        for c in text.chars() {
            match self.full.get(&c) {
                Some(folded) => out.push_str(folded),
                None => out.push(c),
            }
        }
        out
    }
}

/// What CaseFolding.txt of the corpus gives. A line is a character, a status
/// and what the character folds to, each ended by a semicolon, with a
/// comment after a `#`; the Turkic lines, status T, are left out.
pub(crate) fn case_foldings() -> CaseFoldings {
    let path = source_dir("unicode-casefolding").join("CaseFolding.txt");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(why) => panic!("{}: {why}; run `python tools/fetch_corpus.py unicode-casefolding`", path.display()),
    };
    let named = text.lines().next().and_then(|line| line.strip_prefix("# CaseFolding-")).and_then(|rest| rest.strip_suffix(".txt"));
    let parts: Vec<u8> = match named {
        Some(version) => version
            .split('.')
            .map(|part| match part.parse() {
                Ok(number) => number,
                Err(why) => panic!("{}: the version {version}: {why}", path.display()),
            })
            .collect(),
        None => panic!("{}: the first line names no version", path.display()),
    };
    let [major, minor, update] = parts[..] else {
        panic!("{}: a version of {} parts", path.display(), parts.len());
    };
    let mut foldings = CaseFoldings { version: (major, minor, update), simple: std::collections::BTreeMap::new(), full: std::collections::BTreeMap::new() };
    for line in text.lines() {
        let written = match line.split_once('#') {
            Some((before, _comment)) => before,
            None => line,
        };
        let fields: Vec<&str> = written.split(';').map(str::trim).collect();
        let [from, status, to, ..] = fields[..] else {
            continue;
        };
        let (c, folded) = (character(from, &path), characters(to, &path));
        let one = || {
            let mut each = folded.chars();
            match (each.next(), each.next()) {
                (Some(only), None) => only,
                _more_or_none => panic!("{}: U+{from} folds to {to:?}, not one character", path.display()),
            }
        };
        match status {
            "C" => {
                foldings.simple.insert(c, one());
                foldings.full.insert(c, folded);
            }
            "S" => {
                foldings.simple.insert(c, one());
            }
            "F" => {
                foldings.full.insert(c, folded);
            }
            "T" => {}
            other => panic!("{}: U+{from} has the status {other:?}", path.display()),
        }
    }
    foldings
}

/// The file tools/case_folding_oracle.py writes under the corpus's oracle
/// directory by `name`.
fn case_folding_oracle(name: &str) -> (PathBuf, String) {
    let path = corpus_dir().join("oracle").join("case_folding").join(name);
    match std::fs::read_to_string(&path) {
        Ok(text) => (path, text),
        Err(why) => panic!("{}: {why}; run `python tools/case_folding_oracle.py`", path.display()),
    }
}

/// What Python's `str.casefold` folds each character to, as
/// tools/case_folding_oracle.py wrote it in python_casefold.tsv.
pub(crate) struct PythonCasefold {
    /// The Unicode version of the interpreter's tables.
    pub unicode: String,
    /// The runs of code points that version assigns, first and last.
    pub assigned: Vec<(u32, u32)>,
    /// Each character `str.casefold` changes, with what it gives.
    pub folds: std::collections::BTreeMap<char, String>,
}

/// The lines of python_casefold.tsv.
pub(crate) fn python_casefold() -> PythonCasefold {
    let (path, text) = case_folding_oracle("python_casefold.tsv");
    let mut python = PythonCasefold { unicode: String::new(), assigned: Vec::new(), folds: std::collections::BTreeMap::new() };
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[..] {
            ["unicode", version] => python.unicode = version.to_string(),
            ["assigned", first, last] => python.assigned.push((u32::from(character(first, &path)), u32::from(character(last, &path)))),
            ["fold", from, to] => {
                python.folds.insert(character(from, &path), characters(to, &path));
            }
            _ => panic!("{}: the line {line:?} is none of unicode, assigned and fold", path.display()),
        }
    }
    python
}

/// One row of python_texts.tsv: two texts, and whether Python finds them
/// equal under each reading.
pub(crate) struct TextPair {
    pub a: String,
    pub b: String,
    /// As written.
    pub equal: bool,
    /// With A to Z written as a to z.
    pub ascii: bool,
    /// Under `str.lower`.
    pub lower: bool,
    /// Under `str.casefold`.
    pub casefold: bool,
    /// Decomposed to NFKD, with marks dropped, under `str.casefold`.
    pub folded: bool,
}

/// The rows of python_texts.tsv, written by tools/case_folding_oracle.py.
pub(crate) fn python_text_pairs() -> Vec<TextPair> {
    let (path, text) = case_folding_oracle("python_texts.tsv");
    let answer = |field: &str| match field {
        "1" => true,
        "0" => false,
        other => panic!("{}: {other:?} is neither 1 nor 0", path.display()),
    };
    text.lines()
        .map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            let [a, b, equal, ascii, lower, casefold, folded] = fields[..] else {
                panic!("{}: the line {line:?} has {} fields, not 7", path.display(), fields.len());
            };
            TextPair {
                a: characters(a, &path),
                b: characters(b, &path),
                equal: answer(equal),
                ascii: answer(ascii),
                lower: answer(lower),
                casefold: answer(casefold),
                folded: answer(folded),
            }
        })
        .collect()
}
