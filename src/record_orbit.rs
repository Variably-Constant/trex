//! An orbit group folding a record by its fields in any order: records with
//! the same fields, each field compared under the group token by token, count
//! as one record whatever order the fields come in.
//!
//! [`FieldFold`] folds a record's fields one after another: how many, a hash
//! of them in order, and the sum of their hashes, which no order of the fields
//! changes. Two folds join as the fields of the first followed by those of the
//! second, so a record cut between any two fields and joined again gives the
//! same fold as the whole record. [`RecordOrbits`] counts a span's records by
//! their bytes as written, by their fields in order and by their fields in any
//! order; two spans join by adding their counts, so records cut anywhere and
//! joined again give the same counts as the whole.
//!
//! [`line_fields`] cuts a line into its fields: the spans between the
//! separator that appears most often outside brackets, of a comma, a
//! semicolon, a bar, an ampersand and a tab, or between runs of spaces where
//! the line has none of them, inside one bracket pair where the line starts
//! with a bracket and ends with its mate.
//!
//! [`RecordOrbits`] is an [`AxisProfile`]: a token of the input's lex reads
//! the records whose first byte other than a space is in it, through a
//! [`RecordField`] handed in on [`AxisCtx`], so a run of tokens, and a
//! supertoken's tile, read the records that start in them, and the tiles add
//! up to the whole input's counts.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use crate::lattice::Monoid;
use crate::orbit::{OrbitGroup, canonical};
use crate::profile::{AxisCtx, AxisProfile};
use crate::token::{Token, TokenKind};

/// The base of the ordered hash: odd, so no power of it is zero modulo 2^128.
const BASE: u128 = 0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835;

/// The separators a line's fields can be cut at, in the order that decides a
/// tie between their counts.
const SEPARATORS: [u8; 5] = *b",;|&\t";

/// Between the folded forms of a field's tokens.
const IN_FIELD: u8 = 0x1f;

/// A 128-bit hash of `value`, the same on every run: two 64-bit hashes under
/// different leading bytes.
fn hash128(value: &[u8]) -> u128 {
    let half = |lead: u8| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        lead.hash(&mut hasher);
        value.hash(&mut hasher);
        hasher.finish()
    };
    (u128::from(half(0x5a)) << 64) | u128::from(half(0xa5))
}

/// `h` with its bits mixed by splitmix64's finalizer on each half, so the
/// sums of related fields' hashes do not cancel.
fn mixed(h: u128) -> u128 {
    let mix = |mut z: u64| {
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    (u128::from(mix((h >> 64) as u64)) << 64) | u128::from(mix(h as u64 ^ 0x9E37_79B9_7F4A_7C15))
}

/// A record's fields folded one after another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldFold {
    /// How many fields.
    pub fields: u64,
    /// The fields' hashes in order, each weighed by the base to the power of
    /// the fields after it: the record's key as written.
    pub ordered: u128,
    /// The base to the power of the fields, which a join weighs the first
    /// fold's ordered hash by.
    power: u128,
    /// The sum of the fields' mixed hashes: the record's key in any order.
    pub any_order: u128,
}

impl FieldFold {
    /// One field whose text, read under a group, is `field`.
    #[must_use]
    pub fn of(field: &[u8]) -> FieldFold {
        let h = hash128(field);
        FieldFold { fields: 1, ordered: h, power: BASE, any_order: mixed(h) }
    }
}

impl Monoid for FieldFold {
    fn identity() -> Self {
        FieldFold { fields: 0, ordered: 0, power: 1, any_order: 0 }
    }

    /// The fields of `self` followed by those of `later`.
    fn join(&self, later: &Self) -> Self {
        FieldFold {
            fields: self.fields + later.fields,
            ordered: self.ordered.wrapping_mul(later.power).wrapping_add(later.ordered),
            power: self.power.wrapping_mul(later.power),
            any_order: self.any_order.wrapping_add(later.any_order),
        }
    }
}

/// The significant tokens of each field of `line`, by their place in `toks`,
/// its lex.
#[must_use]
pub fn line_fields(line: &[u8], toks: &[Token]) -> Vec<Vec<usize>> {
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

/// The text of a field of `line`, its tokens of `toks` by place, read under
/// `group`: each token's canonical form, a unit separator between them.
#[must_use]
pub fn folded_field(line: &[u8], toks: &[Token], field: &[usize], group: OrbitGroup) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, &i) in field.iter().enumerate() {
        if k > 0 {
            out.push(IN_FIELD);
        }
        out.extend_from_slice(canonical(&line[toks[i].start()..toks[i].end()], group).as_bytes());
    }
    out
}

/// The fields of `line`, its lex `toks`, folded under `group`.
#[must_use]
pub fn line_fold(line: &[u8], toks: &[Token], group: OrbitGroup) -> FieldFold {
    line_fields(line, toks).iter().map(|field| FieldFold::of(&folded_field(line, toks, field, group))).fold(FieldFold::identity(), |run, field| run.join(&field))
}

/// A span's records counted three ways: by their bytes as written, by their
/// fields in order and by their fields in any order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordOrbits {
    /// The records.
    pub records: u64,
    /// The records with two fields or more, the ones whose order can differ.
    pub multi_field: u64,
    written: HashMap<u128, u64>,
    in_order: HashMap<u128, u64>,
    any_order: HashMap<u128, u64>,
}

impl RecordOrbits {
    /// One record written as `bytes`, its fields folded as `fold`.
    #[must_use]
    pub fn of(bytes: &[u8], fold: &FieldFold) -> RecordOrbits {
        RecordOrbits {
            records: 1,
            multi_field: u64::from(fold.fields >= 2),
            written: HashMap::from([(hash128(bytes), 1)]),
            in_order: HashMap::from([(fold.ordered, 1)]),
            any_order: HashMap::from([(fold.any_order, 1)]),
        }
    }

    /// Counts one more record, written as `bytes`, its fields folded as
    /// `fold`, after the records already counted: the reading
    /// `self.combine(&RecordOrbits::of(bytes, fold))`, made in place, so a run of
    /// records costs one count each and copies no table.
    pub fn add(&mut self, bytes: &[u8], fold: &FieldFold) {
        self.records += 1;
        self.multi_field += u64::from(fold.fields >= 2);
        *self.written.entry(hash128(bytes)).or_insert(0) += 1;
        *self.in_order.entry(fold.ordered).or_insert(0) += 1;
        *self.any_order.entry(fold.any_order).or_insert(0) += 1;
    }

    /// The records distinct as written.
    #[must_use]
    pub fn distinct_written(&self) -> usize {
        self.written.len()
    }

    /// The records distinct by their folded fields in order.
    #[must_use]
    pub fn distinct_in_order(&self) -> usize {
        self.in_order.len()
    }

    /// The records distinct by their folded fields in any order.
    #[must_use]
    pub fn distinct_in_any_order(&self) -> usize {
        self.any_order.len()
    }

    /// The records that are the same as an earlier record except for the
    /// order of their fields: what the fold in any order adds to the group's
    /// own.
    #[must_use]
    pub fn order_only(&self) -> usize {
        self.in_order.len() - self.any_order.len()
    }

    /// How many bytes the counts take: each slot of the three tables, a key,
    /// its count and a byte of the table's own.
    #[must_use]
    pub fn size(&self) -> usize {
        let slot = std::mem::size_of::<(u128, u64)>() + 1;
        (self.written.capacity() + self.in_order.capacity() + self.any_order.capacity()) * slot
    }
}

/// The lines of an input read as records under one orbit group, as an input's
/// lattice keeps them.
#[derive(Clone, Debug)]
pub struct GroupedRecords {
    /// The group the fields were read under.
    pub group: OrbitGroup,
    /// The records counted three ways.
    pub orbits: RecordOrbits,
}

impl GroupedRecords {
    /// The lines of `bytes` read as records under `group`.
    #[must_use]
    pub fn read(bytes: &[u8], group: OrbitGroup) -> GroupedRecords {
        GroupedRecords { group, orbits: read_lines(bytes, group) }
    }

    /// How many bytes the reading takes.
    #[must_use]
    pub fn size(&self) -> usize {
        self.orbits.size()
    }
}

/// The lines of `input` read as records under `group`, handed back to keep as
/// long as the caller likes. Through an [`Input`](crate::lattice::Input) it
/// is the reading the input's lattice keeps, made on the first ask, where it
/// was read under that group; over bytes, or under another group, it is made
/// for this call.
pub fn read_in(input: &(impl crate::lattice::AsInput + ?Sized), group: OrbitGroup) -> std::sync::Arc<GroupedRecords> {
    use crate::lattice::input::sealed::{Given, Token as Asked};
    match crate::lattice::AsInput::given(input, Asked(())) {
        Given::Bytes(bytes) => std::sync::Arc::new(GroupedRecords::read(bytes, group)),
        Given::Input(input) => input.read().record_orbits(group),
    }
}

/// The counts of `a` and `b` added key by key: the larger table copied once
/// and the smaller's counts added to the copy, which gives the same table in
/// either order, since the counts add.
fn merged(a: &HashMap<u128, u64>, b: &HashMap<u128, u64>) -> HashMap<u128, u64> {
    let (large, small) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut into = large.clone();
    for (&key, &count) in small {
        *into.entry(key).or_insert(0) += count;
    }
    into
}

/// `from`'s counts added to `into`'s key by key: the smaller table's to the
/// larger, which is copied only where it is `from`.
fn merge_in(into: &mut HashMap<u128, u64>, from: &HashMap<u128, u64>) {
    if from.len() > into.len() {
        *into = merged(into, from);
        return;
    }
    for (&key, &count) in from {
        *into.entry(key).or_insert(0) += count;
    }
}

impl AxisProfile for RecordOrbits {
    fn identity() -> Self {
        RecordOrbits::default()
    }

    /// The records of `self` and of `later`.
    fn combine(&self, later: &Self) -> Self {
        RecordOrbits {
            records: self.records + later.records,
            multi_field: self.multi_field + later.multi_field,
            written: merged(&self.written, &later.written),
            in_order: merged(&self.in_order, &later.in_order),
            any_order: merged(&self.any_order, &later.any_order),
        }
    }

    fn absorb(&mut self, later: &Self) {
        self.records += later.records;
        self.multi_field += later.multi_field;
        merge_in(&mut self.written, &later.written);
        merge_in(&mut self.in_order, &later.in_order);
        merge_in(&mut self.any_order, &later.any_order);
    }

    /// The records keyed at the token `tok` of the input's lex in the
    /// context's record field; none where the context has no field or no
    /// record is keyed there.
    fn of_token(_idx: usize, tok: &Token, ctx: &AxisCtx<'_>) -> Self {
        match ctx.records.and_then(|field| field.at(tok.start())) {
            Some(records) => records.clone(),
            None => RecordOrbits::default(),
        }
    }
}

/// The records of an input as the profile tower reads them: its lines read
/// as records, each record's reading keyed by the byte where the token of the
/// input's lex that holds the record's first byte other than a space starts.
#[derive(Clone, Debug, Default)]
pub struct RecordField {
    /// The keys in order, each with the reading of the records keyed there.
    keyed: Vec<(usize, RecordOrbits)>,
}

impl RecordField {
    /// The lines of `bytes` read as records under `group`, each lexed with
    /// the atoms `shapes` declares, keyed over `toks`, the lex of the whole
    /// input.
    #[must_use]
    pub fn new(bytes: &[u8], toks: &[Token], group: OrbitGroup, shapes: &crate::ShapeSet) -> RecordField {
        RecordField::in_runs(bytes, toks, group, shapes, run_for(bytes))
    }

    /// [`RecordField::new`] in runs of lines of about `run` bytes across the
    /// cores.
    fn in_runs(bytes: &[u8], toks: &[Token], group: OrbitGroup, shapes: &crate::ShapeSet, run: usize) -> RecordField {
        let mut runs = over_line_runs(bytes, run, |from, lines| {
            let mut keyed: Vec<(usize, RecordOrbits)> = Vec::new();
            for (start, line) in record_lines(lines) {
                let fold = folded_line(line, group, shapes);
                let first = from + start + line.iter().position(|b| !b.is_ascii_whitespace()).expect("a record line holds a byte other than a space");
                let k = toks.partition_point(|t| t.end() <= first);
                let key = match toks.get(k) {
                    Some(t) if t.start() <= first => t.start(),
                    Some(_) | None => first,
                };
                match keyed.last_mut() {
                    Some((at, records)) if *at == key => records.add(line, &fold),
                    Some(_) | None => keyed.push((key, RecordOrbits::of(line, &fold))),
                }
            }
            keyed
        });
        let mut keyed = if runs.is_empty() { Vec::new() } else { runs.remove(0) };
        keyed.reserve(runs.iter().map(Vec::len).sum());
        for (key, records) in runs.into_iter().flatten() {
            // A token over several lines keys the records of each.
            match keyed.last_mut() {
                Some((at, before)) if *at == key => before.absorb(&records),
                Some(_) | None => keyed.push((key, records)),
            }
        }
        RecordField { keyed }
    }

    /// The reading of the records keyed at byte `at`; none where none is.
    #[must_use]
    pub fn at(&self, at: usize) -> Option<&RecordOrbits> {
        let k = self.keyed.partition_point(|(key, _)| *key < at);
        match self.keyed.get(k) {
            Some((key, records)) if *key == at => Some(records),
            Some(_) | None => None,
        }
    }
}

/// The lines of `bytes` with a significant token, each with the byte it
/// starts at, without its line end.
fn record_lines(bytes: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    bytes
        .split(|&b| b == b'\n')
        .scan(0usize, |next, line| {
            let start = *next;
            *next += line.len() + 1;
            Some((start, line))
        })
        .map(|(start, line)| (start, if line.ends_with(b"\r") { &line[..line.len() - 1] } else { line }))
        .filter(|(_, line)| line.iter().any(|b| !b.is_ascii_whitespace()))
}

/// The bytes of one run of lines read across the cores.
pub(crate) const RUN_BYTES: usize = 1 << 16;

/// The bytes a run of the lines of `bytes` has: all of them where they are too
/// few to share.
pub(crate) fn run_for(bytes: &[u8]) -> usize {
    run_from(bytes, 4 * RUN_BYTES)
}

/// The bytes a run of the lines of `bytes` has where lines are shared across the
/// cores from `shared_from` bytes: all of them below that.
pub(crate) fn run_from(bytes: &[u8], shared_from: usize) -> usize {
    if bytes.len() < shared_from { bytes.len() } else { RUN_BYTES }
}

/// The heads the timing rounds of the readings in runs read, each with the name of
/// its file: every file `TREX_STAMP_FILES` names, separated by `;`, at every size
/// in bytes `TREX_STAMP_SIZES` names the same way, the file repeated to the size
/// and cut at the end of the last line within it.
#[cfg(test)]
pub(crate) fn timing_heads() -> Vec<(String, Vec<u8>)> {
    let files = std::env::var("TREX_STAMP_FILES").expect("TREX_STAMP_FILES names the files");
    let sizes = std::env::var("TREX_STAMP_SIZES").expect("TREX_STAMP_SIZES names the sizes");
    let mut heads = Vec::new();
    for path in files.split(';').filter(|path| !path.is_empty()) {
        let mut text = std::fs::read(path).expect("a file TREX_STAMP_FILES names reads");
        if !text.ends_with(b"\n") {
            text.push(b'\n');
        }
        let name = std::path::Path::new(path).file_name().expect("a file has a name").to_string_lossy().into_owned();
        for size in sizes.split(';').filter(|size| !size.is_empty()) {
            let size: usize = size.parse().expect("a size in TREX_STAMP_SIZES is a count of bytes");
            let mut head = Vec::with_capacity(size + text.len());
            while head.len() < size {
                head.extend_from_slice(&text);
            }
            let end = match head[..size].iter().rposition(|&b| b == b'\n') {
                Some(at) => at + 1,
                None => size,
            };
            head.truncate(end);
            heads.push((name.clone(), head));
        }
    }
    heads
}

/// What `read` gives of each run of whole lines of `bytes`, in order, given the
/// byte the run starts at and its lines: a run is about `run` bytes, to the end
/// of the line it ends in, and the runs are read across the cores.
pub(crate) fn over_line_runs<R: Send>(bytes: &[u8], run: usize, read: impl Fn(usize, &[u8]) -> R + Sync) -> Vec<R> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut from = 0;
    while from < bytes.len() {
        let to = match bytes.get(from + run..).and_then(|rest| crate::byte_simd::find(rest, b"\n")) {
            Some(at) => from + run + at + 1,
            None => bytes.len(),
        };
        runs.push((from, to));
        from = to;
    }
    let read = |&(from, to): &(usize, usize)| read(from, &bytes[from..to]);
    if runs.len() < 2 {
        return runs.iter().map(read).collect();
    }
    // A byte of a line lexed and read takes about twenty nanoseconds.
    let plan = crate::filled::plan_taking(runs.len(), run.saturating_mul(20));
    flynnel::sched::par_iter::collect_indexed(&plan, runs.len(), 1, |r| read(&runs[r]))
}

/// The fields of `line`, lexed with the atoms `shapes` declares, folded under
/// `group`.
fn folded_line(line: &[u8], group: OrbitGroup, shapes: &crate::ShapeSet) -> FieldFold {
    let toks = if shapes.is_empty() { crate::lexer::lex(line) } else { crate::lexer::lex_with_shapes(line, &crate::lexer::blob_runs(line), shapes, 0) };
    line_fold(line, &toks, group)
}

/// The lines of `bytes` as records, each folded under `group`, read across the
/// cores.
#[must_use]
pub fn read_lines(bytes: &[u8], group: OrbitGroup) -> RecordOrbits {
    read_lines_with(bytes, group, &crate::ShapeSet::new())
}

/// The lines of `bytes` as records, each lexed with the atoms `shapes`
/// declares and folded under `group`, read across the cores; [`read_lines`]
/// where `shapes` declares none.
#[must_use]
pub fn read_lines_with(bytes: &[u8], group: OrbitGroup, shapes: &crate::ShapeSet) -> RecordOrbits {
    lines_in_runs(bytes, group, shapes, run_for(bytes))
}

/// [`read_lines_with`] in runs of lines of about `run` bytes.
fn lines_in_runs(bytes: &[u8], group: OrbitGroup, shapes: &crate::ShapeSet, run: usize) -> RecordOrbits {
    let mut runs = over_line_runs(bytes, run, |_, lines| {
        let mut read = RecordOrbits::default();
        for (_, line) in record_lines(lines) {
            read.add(line, &folded_line(line, group, shapes));
        }
        read
    });
    // The counts add in any order, so the run with the most distinct records
    // takes the others' counts.
    let Some(most) = (0..runs.len()).max_by_key(|&r| runs[r].in_order.len()) else {
        return RecordOrbits::default();
    };
    let mut read = runs.swap_remove(most);
    for run in &runs {
        read.absorb(run);
    }
    read
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orbit::CaseFold;

    fn fields(line: &str) -> Vec<String> {
        let toks = crate::lexer::lex(line.as_bytes());
        line_fields(line.as_bytes(), &toks)
            .iter()
            .map(|field| String::from_utf8(folded_field(line.as_bytes(), &toks, field, OrbitGroup::Identity)).expect("UTF-8").replace('\u{1f}', ""))
            .collect()
    }

    #[test]
    fn a_line_is_cut_at_the_separator_it_holds_most_of() {
        assert_eq!(fields("level=info msg=done"), ["level=info", "msg=done"]);
        assert_eq!(fields(r#"{"x": 1, "y": [2, 3]}"#), [r#""x":1"#, r#""y":[2,3]"#], "inside the braces, commas in brackets kept");
        assert_eq!(fields("a;b,c;d"), ["a", "b,c", "d"], "two semicolons beat one comma");
        assert!(fields("   ").is_empty());
    }

    #[test]
    fn fields_in_any_order_fold_to_one_key() {
        let fold = |line: &str| line_fold(line.as_bytes(), &crate::lexer::lex(line.as_bytes()), OrbitGroup::Identity);
        let (ab, ba) = (fold("a=1 b=2 c=3"), fold("c=3 a=1 b=2"));
        assert_eq!(ab.any_order, ba.any_order);
        assert_ne!(ab.ordered, ba.ordered);
        assert_ne!(fold("a=1 b=2").any_order, fold("a=1 b=3").any_order);
        assert_ne!(fold("a=1 a=1").any_order, fold("a=1").any_order, "a field written twice counts twice");
    }

    #[test]
    fn a_record_cut_between_any_two_fields_joins_as_the_whole() {
        let parts: Vec<FieldFold> = ["user=ann", "id=7", "role=admin", "x", "y=[1,2]", "z"].iter().map(|f| FieldFold::of(f.as_bytes())).collect();
        let fold = |run: &[FieldFold]| run.iter().fold(FieldFold::identity(), |acc, f| acc.join(f));
        let whole = fold(&parts);
        for cut in 0..=parts.len() {
            assert_eq!(fold(&parts[..cut]).join(&fold(&parts[cut..])), whole, "cut at {cut}");
        }
        let (x, y, z) = (fold(&parts[..2]), fold(&parts[2..3]), fold(&parts[3..]));
        assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)));
    }

    #[test]
    fn records_count_by_bytes_by_order_and_in_any_order() {
        let text = b"a=1 b=2\nb=2 a=1\na=1 b=2\nc=3\nA=1 B=2\n";
        let identity = read_lines(text, OrbitGroup::Identity);
        assert_eq!((identity.records, identity.multi_field), (5, 4));
        assert_eq!((identity.distinct_written(), identity.distinct_in_order(), identity.distinct_in_any_order()), (4, 4, 3));
        assert_eq!(identity.order_only(), 1, "b=2 a=1 repeats a=1 b=2 in another order");
        let case = read_lines(text, OrbitGroup::Case(CaseFold::Simple));
        assert_eq!((case.distinct_written(), case.distinct_in_order(), case.distinct_in_any_order()), (4, 3, 2));
        let lines: Vec<&[u8]> = record_lines(text).map(|(_, line)| line).collect();
        let one = |line: &[u8]| RecordOrbits::of(line, &line_fold(line, &crate::lexer::lex(line), OrbitGroup::Identity));
        for cut in 0..=lines.len() {
            let left = lines[..cut].iter().fold(RecordOrbits::default(), |run, line| run.combine(&one(line)));
            let right = lines[cut..].iter().fold(RecordOrbits::default(), |run, line| run.combine(&one(line)));
            assert_eq!(left.combine(&right), identity, "lines cut at {cut}");
            let mut grown = left;
            grown.absorb(&right);
            assert_eq!(grown, identity, "combined in place, lines cut at {cut}");
        }
    }

    /// The records read in runs of lines are the ones read in one, at any length
    /// of a run and whatever the lines are: none, blank, ended by CRLF, the last
    /// with no end, one line over and over, every line its own, and strings a
    /// backslash carries over lines, whose token keys the records of each.
    #[test]
    fn records_read_in_runs_are_the_ones_read_in_one() {
        let rows: String = (0..500).map(|i| format!("id={i} name=n{} ok={}\r\n{}", i % 7, i % 2, if i % 50 == 0 { "\n  \n" } else { "" })).collect();
        let again = "b=2 a=1\na=1 b=2\n".repeat(40);
        let carried = "x = \"one \\\ntwo \\\nthree\" y\n".repeat(30);
        for text in ["", "\n\n \n", "a=1", "a=1\nb=2", rows.as_str(), again.as_str(), carried.as_str()] {
            let bytes = text.as_bytes();
            let toks = crate::lexer::lex(bytes);
            for group in [OrbitGroup::Identity, OrbitGroup::Case(CaseFold::Simple)] {
                let shapes = crate::ShapeSet::new();
                let one = lines_in_runs(bytes, group, &shapes, bytes.len());
                let field = RecordField::in_runs(bytes, &toks, group, &shapes, bytes.len());
                for run in [1, 3, 40, 1000, RUN_BYTES] {
                    assert_eq!(lines_in_runs(bytes, group, &shapes, run), one, "{} bytes in runs of {run}", bytes.len());
                    assert_eq!(RecordField::in_runs(bytes, &toks, group, &shapes, run).keyed, field.keyed, "{} bytes in runs of {run}", bytes.len());
                }
                assert_eq!(read_lines(bytes, group), one, "{} bytes", bytes.len());
                assert_eq!(field.keyed.iter().map(|(_, records)| records.records).sum::<u64>(), one.records, "{} bytes", bytes.len());
            }
        }
        let long = rows.repeat(40);
        assert!(long.len() > 4 * RUN_BYTES, "{} bytes are shared", long.len());
        let shapes = crate::ShapeSet::new();
        assert_eq!(read_lines(long.as_bytes(), OrbitGroup::Identity), lines_in_runs(long.as_bytes(), OrbitGroup::Identity, &shapes, long.len()));
    }

    #[test]
    fn the_tiles_read_the_records_that_start_in_them_and_a_split_at_every_token_is_the_whole() {
        let text = b"a=1; b=2\nc=3\n  d=4; e=5\n";
        let toks = crate::lexer::lex(text);
        let field = RecordField::new(text, &toks, OrbitGroup::Identity, &crate::ShapeSet::new());
        let ctx = AxisCtx { records: Some(&field), ..AxisCtx::new(text) };
        let whole = read_lines(text, OrbitGroup::Identity);
        assert_eq!(crate::profile::fold_tokens::<RecordOrbits>(0, &toks, &ctx), whole);
        for cut in 0..=toks.len() {
            let left = crate::profile::fold_tokens::<RecordOrbits>(0, &toks[..cut], &ctx);
            let right = crate::profile::fold_tokens::<RecordOrbits>(cut, &toks[cut..], &ctx);
            assert_eq!(left.combine(&right), whole, "tokens cut at {cut}");
        }
        let units = crate::supertoken::supertokens_from(&toks, text);
        let tiles: Vec<RecordOrbits> = crate::profile::fold_tiles(&units, &toks, text.len(), &ctx);
        let records: Vec<u64> = tiles.iter().map(|t| t.records).collect();
        assert_eq!(records, [1, 0, 1, 1, 0], "a semicolon cuts a line into supertokens, and each line's record is read by the first");
        assert_eq!(tiles.iter().fold(RecordOrbits::default(), |run, t| run.combine(t)), whole);
    }

    /// The lines of the heads [`super::timing_heads`] gives, read as records on the
    /// calling thread as one run and in runs of [`RUN_BYTES`] across the cores
    /// with the pool up, each the median of five readings, and the first head
    /// longer than two runs read once in runs as the pool starts, printed as
    /// `arm<TAB>label<TAB>ms` for the rounds runner: the other reader of the runs
    /// the stamps are read in.
    #[test]
    #[ignore = "a timing round over the files TREX_STAMP_FILES lists"]
    fn where_the_records_reading_spends_its_time() {
        let heads = super::timing_heads();
        let shapes = crate::ShapeSet::new();
        let read = |bytes: &[u8], run: usize| lines_in_runs(bytes, OrbitGroup::Identity, &shapes, run);
        match heads.iter().find(|(_, bytes)| bytes.len() > 2 * RUN_BYTES) {
            Some((name, bytes)) => {
                std::hint::black_box(read(bytes, bytes.len()));
                let clock = std::time::Instant::now();
                std::hint::black_box(read(bytes, RUN_BYTES));
                let ms = clock.elapsed().as_secs_f64() * 1e3;
                println!("arm\trecords in runs starting the pool {name} {}\t{ms:.4}", bytes.len());
            }
            None => {
                flynnel::sched::arena::global_local_arena();
            }
        }
        let median = |run: &dyn Fn() -> RecordOrbits| {
            let mut times = [0.0f64; 5];
            for time in &mut times {
                let clock = std::time::Instant::now();
                std::hint::black_box(run());
                *time = clock.elapsed().as_secs_f64() * 1e3;
            }
            times.sort_by(f64::total_cmp);
            times[2]
        };
        for (name, bytes) in &heads {
            let whole = median(&|| read(bytes, bytes.len().max(1)));
            let runs = median(&|| read(bytes, RUN_BYTES));
            println!("arm\trecords whole {name} {}\t{whole:.4}", bytes.len());
            println!("arm\trecords in runs {name} {}\t{runs:.4}", bytes.len());
        }
    }
}
