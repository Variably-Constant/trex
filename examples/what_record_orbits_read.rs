//! What folding a record by its fields in any order finds in real files, and
//! what it costs, measured before it was built into the lattice.
//!
//! A record is a line of any file, and an object at any depth of a `.json`
//! file. A line's fields are the spans between the separator that appears
//! most often outside brackets, of a comma, a semicolon, a bar, an ampersand
//! and a tab, or between runs of spaces where the line has none of them;
//! where the line starts with a bracket and ends with its mate, the fields are
//! the spans inside the pair. An object's fields are its members, and a member
//! whose value is an object has that object folded the same way. Each field
//! is compared under an orbit group token by token, as
//! [`trex::orbit::canonical`] folds a token. For each file, kind of record and
//! group:
//! - how many records, how many have two fields or more, and the average
//!   number of fields in a record;
//! - how many records are distinct as written, distinct as the list of their
//!   folded fields in order, and distinct as the multiset of them, which is
//!   the fold in any order;
//! - how many records are the same as an earlier record except for the order
//!   of their fields: what the fold in any order adds to the group's own fold;
//! - the milliseconds the fold took.
//!
//! Records are told apart by a 128-bit hash of each key. One tab-separated
//! `orbit` row a file, kind of record and group, under a header line. Each
//! file's end is noted on standard error.
//!
//!     cargo run --release --example what_record_orbits_read -- <file>...

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::time::Instant;

use trex::orbit::{CaseFold, OrbitGroup, canonical};
use trex::token::{BracketKind, Token, TokenKind};

/// The groups each record is folded under.
const GROUPS: [(&str, OrbitGroup); 5] = [
    ("identity", OrbitGroup::Identity),
    ("case", OrbitGroup::Case(CaseFold::Simple)),
    ("numeric", OrbitGroup::Numeric),
    ("time", OrbitGroup::Time),
    ("fold", OrbitGroup::Fold),
];

/// The separators a line's fields can be cut at, in the order that decides a
/// tie between their counts.
const SEPARATORS: [u8; 5] = *b",;|&\t";

/// Between the folded forms of a field's tokens.
const IN_FIELD: &str = "\u{1f}";

/// Between a record's fields.
const IN_RECORD: &str = "\u{1e}";

/// A 128-bit hash of `key`: two 64-bit hashes under different leading bytes.
fn hash128(key: &[u8]) -> u128 {
    let half = |lead: u8| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        lead.hash(&mut hasher);
        key.hash(&mut hasher);
        hasher.finish()
    };
    (u128::from(half(0x5a)) << 64) | u128::from(half(0xa5))
}

/// The counts of one kind of record under one group.
#[derive(Default)]
struct Counts {
    records: u64,
    multi: u64,
    fields: u64,
    written: HashSet<u128>,
    ordered: HashSet<u128>,
    any_order: HashSet<u128>,
    order_only: u64,
}

impl Counts {
    /// Count a record written as `bytes`, with `fields` fields, its key in
    /// order and its key in any order.
    fn add(&mut self, bytes: &[u8], fields: usize, ordered: u128, any_order: u128) {
        self.records += 1;
        self.fields += fields as u64;
        self.multi += u64::from(fields >= 2);
        self.written.insert(hash128(bytes));
        let new_ordered = self.ordered.insert(ordered);
        let new_any_order = self.any_order.insert(any_order);
        self.order_only += u64::from(new_ordered && !new_any_order);
    }

    fn row(&self, name: &str, record: &str, group: &str, ms: f64) {
        let mean = if self.records == 0 { 0.0 } else { self.fields as f64 / self.records as f64 };
        println!(
            "orbit\t{name}\t{record}\t{group}\t{}\t{}\t{mean:.3}\t{}\t{}\t{}\t{}\t{ms:.1}",
            self.records,
            self.multi,
            self.written.len(),
            self.ordered.len(),
            self.any_order.len(),
            self.order_only,
        );
    }
}

/// The significant tokens of each field of `line`, by their index in `toks`.
fn line_cut(line: &[u8], toks: &[Token]) -> Vec<Vec<usize>> {
    let significant: Vec<usize> = (0..toks.len()).filter(|&i| toks[i].is_significant()).collect();
    let (Some(&first), Some(&last)) = (significant.first(), significant.last()) else { return Vec::new() };
    let wrapped = first != last && matches!(toks[first].kind, TokenKind::Open(_)) && toks[first].mate() == Some(last);
    let (from, to) = if wrapped { (first + 1, last) } else { (first, last + 1) };
    let text = |t: &Token| &line[t.start()..t.end()];
    let mut counts = [0usize; SEPARATORS.len()];
    let mut depth = 0usize;
    for t in &toks[from..to] {
        match t.kind {
            TokenKind::Open(_) => depth += 1,
            TokenKind::Close(_) => depth = depth.saturating_sub(1),
            TokenKind::Punct | TokenKind::Whitespace if depth == 0 => {
                for (n, &sep) in SEPARATORS.iter().enumerate() {
                    counts[n] += text(t).iter().filter(|&&b| b == sep).count();
                }
            }
            _ => {}
        }
    }
    let chosen = (0..SEPARATORS.len()).filter(|&n| counts[n] > 0).max_by_key(|&n| (counts[n], std::cmp::Reverse(n)));
    let mut fields: Vec<Vec<usize>> = vec![Vec::new()];
    depth = 0;
    for (i, t) in toks.iter().enumerate().take(to).skip(from) {
        let cuts = depth == 0
            && match chosen {
                Some(n) => matches!(t.kind, TokenKind::Punct | TokenKind::Whitespace) && text(t).contains(&SEPARATORS[n]),
                None => t.kind == TokenKind::Whitespace,
            };
        match t.kind {
            TokenKind::Open(_) => depth += 1,
            TokenKind::Close(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        if cuts {
            fields.push(Vec::new());
        } else if t.is_significant() {
            fields.last_mut().expect("one field at least").push(i);
        }
    }
    fields.retain(|field| !field.is_empty());
    fields
}

/// The fields of a line cut as `cut` cuts it, each its tokens folded under
/// `group`.
fn folded_fields(line: &[u8], toks: &[Token], cut: &[Vec<usize>], group: OrbitGroup) -> Vec<String> {
    cut.iter().map(|field| field.iter().map(|&i| canonical(&line[toks[i].start()..toks[i].end()], group)).collect::<Vec<String>>().join(IN_FIELD)).collect()
}

/// Each object of `bytes` with its members folded under `group`, as the
/// indexes of its brace and its mate, its members' count and its key: the
/// members in the order written where `sort` is false and sorted where it is
/// true, at every depth. An object is folded after every object inside it,
/// and the member whose value is that inner object takes the inner object's
/// key.
fn objects(bytes: &[u8], toks: &[Token], group: OrbitGroup, sort: bool) -> Vec<(usize, usize, usize, u128)> {
    let mut found: Vec<(usize, usize)> = toks
        .iter()
        .enumerate()
        .filter_map(|(i, t)| match (t.kind, t.mate()) {
            (TokenKind::Open(BracketKind::Brace), Some(m)) if m > i => Some((i, m)),
            _ => None,
        })
        .collect();
    found.sort_unstable_by_key(|&(_open, close)| close);
    let mut keys: HashMap<usize, u128> = HashMap::with_capacity(found.len());
    let mut out = Vec::with_capacity(found.len());
    for &(open, close) in &found {
        let mut members: Vec<String> = Vec::new();
        let mut member: Vec<String> = Vec::new();
        let mut depth = 0usize;
        let mut k = open + 1;
        while k < close {
            let t = &toks[k];
            if let (TokenKind::Open(BracketKind::Brace), Some(m)) = (t.kind, t.mate())
                && m > k
                && m < close
            {
                member.push(format!("{:032x}", keys[&k]));
                k = m + 1;
                continue;
            }
            match t.kind {
                TokenKind::Open(_) => depth += 1,
                TokenKind::Close(_) => depth = depth.saturating_sub(1),
                TokenKind::Punct if depth == 0 && &bytes[t.start()..t.end()] == b"," => {
                    members.push(member.join(IN_FIELD));
                    member.clear();
                    k += 1;
                    continue;
                }
                _ => {}
            }
            if t.is_significant() {
                member.push(canonical(&bytes[t.start()..t.end()], group));
            }
            k += 1;
        }
        if !member.is_empty() {
            members.push(member.join(IN_FIELD));
        }
        if sort {
            members.sort_unstable();
        }
        let key = hash128(members.join(IN_RECORD).as_bytes());
        keys.insert(open, key);
        out.push((open, close, members.len(), key));
    }
    out
}

/// A line read once for every group: its bytes, its tokens, and the
/// significant tokens of each of its fields by their index in those tokens.
type ReadLine<'a> = (&'a [u8], Vec<Token>, Vec<Vec<usize>>);

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    assert!(!paths.is_empty(), "usage: what_record_orbits_read <file>...");
    println!("row\tfile\trecord\tgroup\trecords\tmulti_field\tfields_mean\tdistinct_written\tdistinct_ordered\tdistinct_any_order\torder_only_repeats\tms");
    for (k, path) in paths.iter().enumerate() {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let name = std::path::Path::new(path).file_name().and_then(std::ffi::OsStr::to_str).expect("a file name");
        // Each line, its own tokens and its cut, read once for every group.
        let lines: Vec<ReadLine<'_>> = bytes
            .split(|&b| b == b'\n')
            .map(|line| if line.ends_with(b"\r") { &line[..line.len() - 1] } else { line })
            .filter(|line| line.iter().any(|b| !b.is_ascii_whitespace()))
            .map(|line| {
                let toks = trex::lexer::lex(line);
                let cut = line_cut(line, &toks);
                (line, toks, cut)
            })
            .collect();
        for (group_name, group) in GROUPS {
            let started = Instant::now();
            let mut counts = Counts::default();
            for (line, toks, cut) in &lines {
                let fields = folded_fields(line, toks, cut, group);
                let ordered = hash128(fields.join(IN_RECORD).as_bytes());
                let mut sorted = fields.clone();
                sorted.sort_unstable();
                let any_order = hash128(sorted.join(IN_RECORD).as_bytes());
                counts.add(line, fields.len(), ordered, any_order);
            }
            counts.row(name, "line", group_name, started.elapsed().as_secs_f64() * 1e3);
        }
        if path.ends_with(".json") {
            let toks = trex::lexer::lex(&bytes);
            for (group_name, group) in GROUPS {
                let started = Instant::now();
                let in_order = objects(&bytes, &toks, group, false);
                let any_order = objects(&bytes, &toks, group, true);
                let mut counts = Counts::default();
                for (&(open, close, members, ordered), &(_open, _close, _members, sorted)) in in_order.iter().zip(&any_order) {
                    counts.add(&bytes[toks[open].start()..toks[close].end()], members, ordered, sorted);
                }
                counts.row(name, "object", group_name, started.elapsed().as_secs_f64() * 1e3);
            }
        }
        eprintln!("{name} read, {} of {}", k + 1, paths.len());
    }
}
