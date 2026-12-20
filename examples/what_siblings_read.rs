//! What comparing a set of files position by position finds in real sets of
//! files, and what it costs, measured before it was built into the lattice.
//!
//! The one argument names a list of sets, one line a file: the set's name, a
//! tab, and the file's path. At each position, the fold across a set's files
//! has no value yet, one value with how many files have it, or values that
//! differ with how many files have one; a position matches where two files or
//! more have it and every one of them has the same value. The kinds of
//! position:
//! - `byte`: the byte at each offset;
//! - `line`: each line by its number;
//! - `token`: each significant token by its number;
//! - `kind`: the kind of each significant token by its number;
//! - `paired`: each line of the set's first file, against the line of each
//!   other file that a longest common run of lines pairs it with, the lines
//!   compared with each run of digits read as one digit.
//!
//! For each set and each kind of position, the row gives the positions, the
//! positions in two files or more, how many of those match and how many
//! differ, the share that match, how many positions from the start match in
//! every file, the longest run of matching positions, and the milliseconds
//! the fold took. The fold at each position is also taken over the set's two
//! halves and joined, which must equal the fold taken file after file: the
//! check that the fold across files is a monoid on real sets.
//!
//! One tab-separated `sibling` row a set and kind of position, under a header
//! line. Each set's end is noted on standard error.
//!
//!     cargo run --release --example what_siblings_read -- <sets file>

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Instant;

/// What the files of a set have at one position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seen {
    /// No file has the position.
    None,
    /// Every file with the position has this value; how many files have it.
    One(u64, u32),
    /// The files with the position have different values; how many files
    /// have it.
    Many(u32),
}

impl Seen {
    /// `self` with `other`'s files after its own.
    fn then(self, other: Seen) -> Seen {
        match (self, other) {
            (Seen::None, x) | (x, Seen::None) => x,
            (Seen::One(a, n), Seen::One(b, m)) if a == b => Seen::One(a, n + m),
            (Seen::One(_, n) | Seen::Many(n), Seen::One(_, m) | Seen::Many(m)) => Seen::Many(n + m),
        }
    }

    /// How many files have the position.
    fn count(self) -> u32 {
        match self {
            Seen::None => 0,
            Seen::One(_, n) | Seen::Many(n) => n,
        }
    }
}

/// A 64-bit hash of `value`.
fn hash(value: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// `line` with each run of digits read as one zero.
fn masked(line: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    for &b in line {
        if b.is_ascii_digit() {
            if out.last() != Some(&b'0') {
                out.push(b'0');
            }
        } else {
            out.push(b);
        }
    }
    out
}

/// For each of `first`'s lines, the line of `other` that a longest common run
/// of lines pairs it with, compared by `masked` lines' hashes.
fn paired(first: &[u64], other: &[u64]) -> Vec<Option<usize>> {
    let (n, m) = (first.len(), other.len());
    // The longest common run of the lines from (i, j) on, row by row.
    let mut table = vec![0u32; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[at(i, j)] = if first[i] == other[j] { table[at(i + 1, j + 1)] + 1 } else { table[at(i + 1, j)].max(table[at(i, j + 1)]) };
        }
    }
    let mut pairs = vec![None; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if first[i] == other[j] {
            pairs[i] = Some(j);
            i += 1;
            j += 1;
        } else if table[at(i + 1, j)] >= table[at(i, j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// The row of one set and kind of position, from each file's values at each
/// position, `None` where the file does not have it.
fn row(set: &str, kind: &str, values: &[Vec<Option<u64>>], ms_before: f64) {
    let started = Instant::now();
    let positions = values.iter().map(Vec::len).fold(0, usize::max);
    let seen_at = |p: usize, files: &[Vec<Option<u64>>]| -> Seen {
        files.iter().fold(Seen::None, |seen, file| match file.get(p).copied().flatten() {
            Some(v) => seen.then(Seen::One(v, 1)),
            None => seen,
        })
    };
    let half = values.len() / 2;
    let (mut in_two_or_more, mut matching, mut differing, mut from_start, mut run, mut longest) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    let mut at_start = true;
    let mut halves_join = true;
    for p in 0..positions {
        let seen = seen_at(p, values);
        halves_join &= seen_at(p, &values[..half]).then(seen_at(p, &values[half..])) == seen;
        let matches = matches!(seen, Seen::One(_, n) if n >= 2);
        if seen.count() >= 2 {
            in_two_or_more += 1;
            if matches {
                matching += 1;
            } else {
                differing += 1;
            }
        }
        at_start &= matches && seen.count() as usize == values.len();
        from_start += u64::from(at_start);
        run = if matches { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let share = if in_two_or_more == 0 { f64::NAN } else { matching as f64 / in_two_or_more as f64 };
    let ms = ms_before + started.elapsed().as_secs_f64() * 1e3;
    println!(
        "sibling\t{set}\t{kind}\t{}\t{positions}\t{in_two_or_more}\t{matching}\t{differing}\t{share:.4}\t{from_start}\t{longest}\t{halves_join}\t{ms:.2}",
        values.len()
    );
}

/// The lines of `bytes`, without their line ends.
fn lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut out: Vec<&[u8]> = bytes.split(|&b| b == b'\n').map(|line| if line.ends_with(b"\r") { &line[..line.len() - 1] } else { line }).collect();
    if bytes.ends_with(b"\n") {
        out.pop();
    }
    out
}

fn main() {
    let list = std::env::args().nth(1).expect("usage: what_siblings_read <sets file>");
    let text = std::fs::read_to_string(&list).unwrap_or_else(|e| panic!("{list}: {e}"));
    let mut sets: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (set, path) = line.split_once('\t').unwrap_or_else(|| panic!("a line with no tab in {list}: {line}"));
        match sets.last_mut() {
            Some((name, paths)) if name == set => paths.push(path.to_string()),
            _ => sets.push((set.to_string(), vec![path.to_string()])),
        }
    }
    println!("row\tset\tposition\tfiles\tpositions\tin_two_or_more\tmatching\tdiffering\tmatching_share\tmatching_from_start\tlongest_run\thalves_join\tms");
    for (k, (set, paths)) in sets.iter().enumerate() {
        let files: Vec<Vec<u8>> = paths.iter().map(|path| std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"))).collect();
        let started = Instant::now();
        let bytes: Vec<Vec<Option<u64>>> = files.iter().map(|file| file.iter().map(|&b| Some(u64::from(b))).collect()).collect();
        row(set, "byte", &bytes, started.elapsed().as_secs_f64() * 1e3);
        let started = Instant::now();
        let by_line: Vec<Vec<&[u8]>> = files.iter().map(|file| lines(file)).collect();
        let line_values: Vec<Vec<Option<u64>>> = by_line.iter().map(|file| file.iter().map(|line| Some(hash(line))).collect()).collect();
        row(set, "line", &line_values, started.elapsed().as_secs_f64() * 1e3);
        let started = Instant::now();
        let toks: Vec<Vec<trex::token::Token>> = files.iter().map(|file| trex::lexer::lex(file).into_iter().filter(trex::token::Token::is_significant).collect()).collect();
        let lex_ms = started.elapsed().as_secs_f64() * 1e3;
        let started = Instant::now();
        let token_values: Vec<Vec<Option<u64>>> = toks.iter().zip(&files).map(|(file_toks, file)| file_toks.iter().map(|t| Some(hash(&file[t.start()..t.end()]))).collect()).collect();
        row(set, "token", &token_values, lex_ms + started.elapsed().as_secs_f64() * 1e3);
        let started = Instant::now();
        let kind_values: Vec<Vec<Option<u64>>> = toks.iter().map(|file_toks| file_toks.iter().map(|t| Some(u64::from(t.kind.code()))).collect()).collect();
        row(set, "kind", &kind_values, lex_ms + started.elapsed().as_secs_f64() * 1e3);
        let started = Instant::now();
        let shapes: Vec<Vec<u64>> = by_line.iter().map(|file| file.iter().map(|line| hash(&masked(line))).collect()).collect();
        let paired_values: Vec<Vec<Option<u64>>> = by_line
            .iter()
            .zip(&shapes)
            .map(|(file, shape)| paired(&shapes[0], shape).into_iter().map(|pair| pair.map(|j| hash(file[j]))).collect())
            .collect();
        row(set, "paired", &paired_values, started.elapsed().as_secs_f64() * 1e3);
        eprintln!("{set} read, {} files, {} of {}", files.len(), k + 1, sets.len());
    }
}
