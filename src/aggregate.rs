//! Matches grouped by a rendered key: how many each key holds, and the typed
//! aggregates of the registers asked for. `trex count-by`, `top` and `uniq`,
//! Group-TrexMatch and Python's `group_by` all read their tables from here.
//!
//! A column is checked against the pattern before any input is read: the
//! register must be one the pattern binds to a single typed kind, the kind
//! must admit the aggregate (a sum takes numeric kinds, an order takes those
//! and timestamps, versions and addresses), and a linear percentile takes
//! numeric kinds only. A match that does not bind a column's register adds no
//! value to it, which is not the same as adding a zero.

use std::collections::HashMap;

use crate::token::TokenKind;
use crate::typed::{Agg, Aggregable, Collected, Percentile, aggregable};

/// How many runs of matches [`Table::tally_in`] counts a core, at the most.
/// Swept with [`LEAST_RUN`] over 4,000 to 512,000 matches of prose, code and wiki
/// text at 16 MB (`examples/what_the_line_commands_save.rs --run-lengths`).
const RUNS_A_CORE: usize = 2;

/// The fewest matches a run of [`Table::tally_in`] holds.
const LEAST_RUN: usize = 256;

/// The count of matches below which [`Table::tally_in`] counts in order on any
/// host, and the count from which it counts in runs on any host. Between them the
/// host decides ([`TALLY_SITE`]): the saving a match is about the same from host to
/// host, and the fixed cost of starting the workers is what moves. Swept over 1,000
/// to 256,000 matches of `\W:k \W:v` keyed by `${k}` over prose and code at 16 MB and
/// wiki text at 4 MB (`examples/what_the_line_commands_save.rs --sweep`): 24 threads
/// of a Ryzen 9 7900X took 125.7 ns a match in order and 0.20 ms and 49.7 ns a match
/// in runs, which meet at 2,639 matches; 16 threads of a Ryzen 7 5700G in a virtual
/// machine took 146.3 ns, and 1.09 ms and 75.4 ns, which meet at 15,310. By the
/// median of three passes, both counted in order no slower at 1,000 but for one file
/// level, and in runs faster at every count from 24,000.
const TALLY_ALWAYS_IN_ORDER_BELOW: usize = 1_000;
const TALLY_ALWAYS_IN_RUNS_FROM: usize = 24_000;

/// About how many nanoseconds a match takes to count, by the rows of
/// [`TALLY_ALWAYS_IN_RUNS_FROM`], which only says how the runs are shared.
const MATCH_NS: usize = 120;

/// A 64-bit FNV-1a of `text`, in a const so a site's key is fixed at build time.
const fn key_of(text: &str) -> u64 {
    let bytes = text.as_bytes();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut at = 0;
    while at < bytes.len() {
        hash ^= bytes[at] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        at += 1;
    }
    hash
}

/// The call site whose stored times say whether this host counts a table faster in
/// order or in runs, by the size of the table. Times hold only for the code that
/// took them, so the key holds the engine's hash, and a test's times stay apart from
/// a build's.
const TALLY_SITE: u64 = key_of(if cfg!(test) { concat!("a count-by's test ", env!("TREX_ENGINE_HASH")) } else { concat!("a count-by ", env!("TREX_ENGINE_HASH")) });

/// How many races of [`Table::tally_in`] this process has run, whose count turns
/// which way goes first, so neither always runs on the other's warm caches.
static TALLY_RACES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How many matches each run of [`Table::tally_in`] counts, over `count` matches.
fn run_of(count: usize) -> usize {
    let cores = crate::cores::count();
    count.div_ceil(cores * RUNS_A_CORE).max(LEAST_RUN)
}

/// The nanoseconds since `clock` started.
fn ns_since(clock: std::time::Instant) -> u64 {
    u64::try_from(clock.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// One aggregate column: what it computes, the register it reads, and the
/// kind that register binds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub agg: Agg,
    pub register: String,
    pub kind: TokenKind,
}

/// Why a register whose kind differs between matches has no column, as every
/// surface says it after the name.
pub const SEVERAL_KINDS: &str = "it can have values of several kinds, as a run of tokens, an alternation, a class such \
                                 as \\{qty} and two patterns of a set do; save a token of one kind, as in \\{quantity}:q";

/// Why a column cannot be computed, found before any input is read. Each
/// surface words it in its own terms: a flag on the command line, a
/// parameter in PowerShell, a keyword in Python.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColumnError {
    /// The spec names more than one value or a slice of text, as `${a}/${b}`
    /// or `${u:host}`, rather than one register.
    NotOneRegister { agg: Agg, spec: String },
    /// The pattern binds no register of that name.
    NotBound { agg: Agg, register: String },
    /// The register can bind tokens of several kinds, which have no value in
    /// common: [`SEVERAL_KINDS`].
    NoSingleKind { agg: Agg, register: String },
    /// The kind cannot carry the aggregate: no arithmetic on it, or no order.
    NotAdmitted { agg: Agg, register: String, kind: TokenKind },
    /// A linear percentile over a kind that cannot be interpolated.
    LinearOnOrdered { register: String, kind: TokenKind },
}

impl std::fmt::Display for ColumnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let named = |agg: Agg| match agg {
            Agg::Sum => "a sum".to_string(),
            Agg::Avg => "an average".to_string(),
            Agg::Min => "a minimum".to_string(),
            Agg::Max => "a maximum".to_string(),
            Agg::Pct(p) => format!("the percentile {p}"),
        };
        match self {
            ColumnError::NotOneRegister { agg, spec } => {
                write!(f, "{} takes one saved name, as `size` or `${{size}}`, not '{spec}'", named(*agg))
            }
            ColumnError::NotBound { agg, register } => {
                write!(f, "{} of `{register}` is not possible: the pattern saves nothing as {register}", named(*agg))
            }
            ColumnError::NoSingleKind { agg, register } => write!(
                f,
                "{} of `{register}` is not possible: {SEVERAL_KINDS}",
                named(*agg)
            ),
            ColumnError::NotAdmitted { agg, register, kind } => write!(
                f,
                "{} of `{register}` is not possible: its kind is {}, and {}",
                named(*agg),
                kind.name(),
                kinds_admitted(*agg)
            ),
            ColumnError::LinearOnOrdered { register, kind } => write!(
                f,
                "a linear percentile of `{register}` is not possible: its kind is {}, and nothing between two of \
                 them can be computed; use nearest, lower or hybrid",
                kind.name()
            ),
        }
    }
}

impl std::error::Error for ColumnError {}

/// Why a kind that does not admit `agg` is refused, and which kinds admit it.
#[must_use]
pub fn kinds_admitted(agg: Agg) -> &'static str {
    if agg.needs_arithmetic() {
        "adding one is not defined. Numeric kinds are number, bytesize, duration, money, percent, quantity, and the \
         samples and values of other file formats"
    } else {
        "it has no value to order. Ordered kinds are the numeric ones plus timestamp, version and address"
    }
}

/// What a message says after the name of a column of `agg` that has no value
/// for some of the `shown` rows a table writes: how many rows, and the first of
/// them with the reason. `without` is those rows, each its key and the values
/// it collected, and `None` comes back where there are none. A row whose
/// matches bound no value has nothing to add or to order, and is not one of
/// them.
#[must_use]
pub fn no_value(agg: Agg, without: &[(&[u8], &Collected)], shown: usize) -> Option<String> {
    let (key, held) = without.first()?;
    let rows = if shown == 1 { String::new() } else { format!(" for {} of {shown} keys", without.len()) };
    Some(format!("has no value{rows}: '{}' {}", String::from_utf8_lossy(key), held.why_none(agg)))
}

/// The single register `spec` names, written as a report reference
/// (`${size}`) or bare (`size`), or `None` where it names anything else.
/// Spaces around the spec and inside the braces are not part of the name.
#[must_use]
pub fn one_register(spec: &str) -> Option<String> {
    let spec = spec.trim();
    let body = match spec.strip_prefix("${") {
        Some(rest) => rest.strip_suffix('}')?,
        None => spec,
    };
    let name = body.trim();
    if name.is_empty() || name.contains(['$', '{', '}', ':', '|']) {
        return None;
    }
    Some(name.to_string())
}

/// The columns `asked` names, each an aggregate and the spec of the register
/// it reads, checked against `capture_kinds`, the kind each register of the
/// pattern binds, under the percentile method `pct`.
///
/// # Errors
///
/// The first column that cannot be computed, with why.
pub fn columns(
    asked: &[(Agg, String)],
    capture_kinds: &[(String, Option<TokenKind>)],
    pct: Percentile,
) -> Result<Vec<Column>, ColumnError> {
    let mut out = Vec::with_capacity(asked.len());
    for (agg, spec) in asked {
        let agg = *agg;
        let Some(register) = one_register(spec) else {
            return Err(ColumnError::NotOneRegister { agg, spec: spec.clone() });
        };
        let Some((_, bound)) = capture_kinds.iter().find(|(n, _)| *n == register) else {
            return Err(ColumnError::NotBound { agg, register });
        };
        let Some(kind) = *bound else {
            return Err(ColumnError::NoSingleKind { agg, register });
        };
        if !agg.admits(kind) {
            return Err(ColumnError::NotAdmitted { agg, register, kind });
        }
        if pct == Percentile::Linear && matches!(agg, Agg::Pct(_)) && aggregable(kind) != Aggregable::Numeric {
            return Err(ColumnError::LinearOnOrdered { register, kind });
        }
        out.push(Column { agg, register, kind });
    }
    Ok(out)
}

/// How a table's rows are ordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// Most frequent first, and by key among equal counts, so the order is
    /// the same on every run.
    Count,
    /// By key.
    Key,
}

/// One row of a table: a key, how many matches it holds, and for each
/// column the values its matches bound, `None` where the key's matches
/// bound none of them.
#[derive(Debug)]
pub struct Row<'a> {
    /// The key's bytes, UTF-8 or not, so two keys that differ only in bytes
    /// that are no characters stay two rows.
    pub key: &'a [u8],
    pub count: u64,
    pub values: Vec<Option<&'a Collected>>,
}

/// Matches gathered under their keys, with the values each column reads.
#[derive(Debug, Default)]
pub struct Table {
    columns: Vec<Column>,
    counts: HashMap<Vec<u8>, u64>,
    gathered: HashMap<Vec<u8>, Vec<Collected>>,
    matched: u64,
}

impl Table {
    /// An empty table computing `columns`.
    #[must_use]
    pub fn new(columns: Vec<Column>) -> Self {
        Table { columns, ..Table::default() }
    }

    /// The columns this table computes.
    #[must_use]
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Count `m`, found in `input`, under `key`, text or bytes, and keep each
    /// column's value where the match binds its register.
    pub fn add(&mut self, key: impl Into<Vec<u8>>, m: &crate::Match, input: &[u8]) {
        let key = key.into();
        self.matched += 1;
        *self.counts.entry(key.clone()).or_insert(0) += 1;
        if self.columns.is_empty() {
            return;
        }
        let slot = self.gathered.entry(key).or_insert_with(|| vec![Collected::default(); self.columns.len()]);
        for (c, col) in self.columns.iter().enumerate() {
            let Some(text) = m.group(&col.register, input) else { continue };
            let Some(v) = crate::typed::value_of_bytes(col.kind, text) else { continue };
            slot[c].push(v);
        }
    }

    /// Count in `later`, a table of the same columns over matches that come
    /// after this one's: each key's count adds, and its values follow these in
    /// their order, so a table joined from the tables of runs of matches is the
    /// table counting the matches one at a time in order makes.
    ///
    /// # Panics
    ///
    /// The two tables compute different columns.
    pub fn join(&mut self, later: Table) {
        assert_eq!(self.columns, later.columns, "tables join only where they compute the same columns");
        self.matched += later.matched;
        for (key, count) in later.counts {
            *self.counts.entry(key).or_insert(0) += count;
        }
        for (key, values) in later.gathered {
            match self.gathered.entry(key) {
                std::collections::hash_map::Entry::Occupied(mut held) => {
                    for (mine, theirs) in held.get_mut().iter_mut().zip(values) {
                        mine.append(theirs);
                    }
                }
                std::collections::hash_map::Entry::Vacant(free) => {
                    free.insert(values);
                }
            }
        }
    }

    /// Count each of `matches`, found in `input`, under the key `key` renders
    /// for it, and keep each column's value, as [`Table::add`] for each match in
    /// order does. `input` is bytes or a [`crate::lattice::Input`]. Few matches are
    /// counted in order. Many are counted in runs across the cores, each run into
    /// a table of its own, and the tables join in order. Between the two, the
    /// matches are counted whichever way has been faster on this host at about
    /// this many: a size not yet timed here is counted both ways, one after the
    /// other, and the times are stored between runs. `key` may run twice for a
    /// match, and the table is the same whichever way it was counted. `key` is
    /// handed each match's place in `matches` and the match. A key that writes a
    /// line or a column finds it by a [`crate::lattice::Lines`] its caller makes:
    /// through an `Input`, over the line feeds its lattice keeps.
    pub fn tally_in(
        &mut self,
        input: &(impl crate::lattice::AsInput + ?Sized),
        matches: &[crate::Match],
        key: impl Fn(usize, &crate::Match) -> Vec<u8> + Sync,
    ) {
        use flynnel::sched::call_site::{Placement, site_for_key};
        let count = matches.len();
        if count < TALLY_ALWAYS_IN_ORDER_BELOW {
            self.tally(input, matches, key, None);
            return;
        }
        if count >= TALLY_ALWAYS_IN_RUNS_FROM {
            self.tally(input, matches, key, Some(run_of(count)));
            return;
        }
        let site = site_for_key(TALLY_SITE).get();
        // Under TALLY_ALWAYS_IN_RUNS_FROM, so a u32 holds it.
        let size = count as u32;
        match site.choose_placement(size) {
            Placement::Cpu => {
                let clock = std::time::Instant::now();
                self.tally(input, matches, key, None);
                site.record_placement(size, Some(ns_since(clock)), None);
            }
            Placement::Backend => {
                let clock = std::time::Instant::now();
                self.tally(input, matches, key, Some(run_of(count)));
                site.record_placement(size, None, Some(ns_since(clock)));
            }
            Placement::Race => {
                let runs_first = TALLY_RACES.fetch_add(1, std::sync::atomic::Ordering::Relaxed).is_multiple_of(2);
                let (counted, in_order_ns, in_runs_ns) = self.counted_both_ways(input, matches, &key, runs_first);
                site.record_placement(size, Some(in_order_ns), Some(in_runs_ns));
                self.join(counted);
            }
        }
    }

    /// The table `matches` make counted in order, and how long that took and how
    /// long counting them in runs took, in ns, one after the other, the runs first
    /// where `runs_first` says.
    fn counted_both_ways(
        &self,
        input: &(impl crate::lattice::AsInput + ?Sized),
        matches: &[crate::Match],
        key: &(impl Fn(usize, &crate::Match) -> Vec<u8> + Sync),
        runs_first: bool,
    ) -> (Table, u64, u64) {
        let mut in_order = Table::new(self.columns.clone());
        let mut order_way = || {
            let clock = std::time::Instant::now();
            in_order.tally(input, matches, key, None);
            ns_since(clock)
        };
        let runs_way = || {
            let mut in_runs = Table::new(self.columns.clone());
            let clock = std::time::Instant::now();
            in_runs.tally(input, matches, key, Some(run_of(matches.len())));
            ns_since(clock)
        };
        let (in_order_ns, in_runs_ns) = if runs_first {
            let in_runs_ns = runs_way();
            (order_way(), in_runs_ns)
        } else {
            let in_order_ns = order_way();
            (in_order_ns, runs_way())
        };
        (in_order, in_order_ns, in_runs_ns)
    }

    /// [`Table::tally_in`] in runs across the cores whatever the count of
    /// matches, for a measurement that times the runs against counting in order.
    #[doc(hidden)]
    pub fn tally_in_runs(
        &mut self,
        input: &(impl crate::lattice::AsInput + ?Sized),
        matches: &[crate::Match],
        key: impl Fn(usize, &crate::Match) -> Vec<u8> + Sync,
    ) {
        self.tally(input, matches, key, Some(run_of(matches.len())));
    }

    /// [`Table::tally_in`] in runs of `run` matches across the cores, for a
    /// measurement that times how the matches are cut into runs.
    #[doc(hidden)]
    pub fn tally_in_runs_of(
        &mut self,
        input: &(impl crate::lattice::AsInput + ?Sized),
        matches: &[crate::Match],
        key: impl Fn(usize, &crate::Match) -> Vec<u8> + Sync,
        run: usize,
    ) {
        self.tally(input, matches, key, Some(run.max(1)));
    }

    /// [`Table::tally_in`], in runs of `run` matches across the cores where one
    /// is given and in order otherwise.
    fn tally(
        &mut self,
        input: &(impl crate::lattice::AsInput + ?Sized),
        matches: &[crate::Match],
        key: impl Fn(usize, &crate::Match) -> Vec<u8> + Sync,
        run: Option<usize>,
    ) {
        use crate::lattice::input::sealed::{Given, Token};
        let bytes = match crate::lattice::AsInput::given(input, Token(())) {
            Given::Bytes(bytes) => bytes,
            Given::Input(input) => input.bytes(),
        };
        let Some(run) = run else {
            for (k, m) in matches.iter().enumerate() {
                self.add(key(k, m), m, bytes);
            }
            return;
        };
        let mut runs: Vec<Table> = (0..matches.len().div_ceil(run)).map(|_run| Table::new(self.columns.clone())).collect();
        let plan = crate::filled::plan_taking(runs.len(), run.saturating_mul(MATCH_NS));
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut runs, 1, |base, tables| {
            for (at, table) in tables.iter_mut().enumerate() {
                let from = (base + at) * run;
                for (k, m) in matches.iter().enumerate().take(from + run).skip(from) {
                    table.add(key(k, m), m, bytes);
                }
            }
        });
        for table in runs {
            self.join(table);
        }
    }

    /// How many matches were counted.
    #[must_use]
    pub fn matched(&self) -> u64 {
        self.matched
    }

    /// How many distinct keys there are.
    #[must_use]
    pub fn keys(&self) -> usize {
        self.counts.len()
    }

    /// Every row, in `order`.
    #[must_use]
    pub fn rows(&self, order: Order) -> Vec<Row<'_>> {
        let mut keyed: Vec<(&[u8], u64)> = self.counts.iter().map(|(k, n)| (k.as_slice(), *n)).collect();
        match order {
            Order::Count => keyed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0))),
            Order::Key => keyed.sort_by(|a, b| a.0.cmp(b.0)),
        }
        keyed
            .into_iter()
            .map(|(key, count)| {
                let held = self.gathered.get(key);
                let values = (0..self.columns.len())
                    .map(|c| held.map(|v| &v[c]).filter(|v| !v.is_empty()))
                    .collect();
                Row { key, count, values }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typed::{QuotientForm, ValueStyle};

    fn kinds(src: &str) -> Vec<(String, Option<TokenKind>)> {
        crate::parse(src).expect("the test pattern parses").capture_kinds()
    }

    /// Every match of `src` in `input`, with its registers resolved.
    fn found(src: &str, input: &[u8]) -> Vec<crate::Match> {
        let p = crate::parse(src).expect("the test pattern parses");
        crate::captures(&p, input, &crate::scan(&p, input))
    }

    fn column(agg: Agg, register: &str, kind: TokenKind) -> Column {
        Column { agg, register: register.to_string(), kind }
    }

    #[test]
    fn a_spec_names_one_register_written_bare_or_as_a_reference() {
        for spec in ["size", "${size}", " ${size} ", "${ size }", " size "] {
            assert_eq!(one_register(spec).as_deref(), Some("size"), "{spec:?}");
        }
        for spec in ["", "${}", "${size", "$size", "${a}/${b}", "${u:host}", "a|b"] {
            assert_eq!(one_register(spec), None, "{spec:?}");
        }
    }

    #[test]
    fn a_column_is_checked_against_the_kind_its_register_binds() {
        let k = kinds(r"\W:host \N:n \T:at \V:ver (\W \W):pair");
        let ask = |agg: Agg, spec: &str, pct: Percentile| columns(&[(agg, spec.to_string())], &k, pct);
        let near = Percentile::Nearest;
        assert_eq!(ask(Agg::Sum, "${n}", near), Ok(vec![column(Agg::Sum, "n", TokenKind::Number)]));
        assert_eq!(ask(Agg::Max, "at", near), Ok(vec![column(Agg::Max, "at", TokenKind::Timestamp)]));
        assert_eq!(ask(Agg::Pct(50), "ver", near), Ok(vec![column(Agg::Pct(50), "ver", TokenKind::Version)]));
        assert_eq!(
            ask(Agg::Pct(50), "n", Percentile::Linear),
            Ok(vec![column(Agg::Pct(50), "n", TokenKind::Number)])
        );
        assert_eq!(
            ask(Agg::Sum, "${n}/${n}", near),
            Err(ColumnError::NotOneRegister { agg: Agg::Sum, spec: "${n}/${n}".to_string() })
        );
        assert_eq!(
            ask(Agg::Sum, "size", near),
            Err(ColumnError::NotBound { agg: Agg::Sum, register: "size".to_string() })
        );
        assert_eq!(
            ask(Agg::Min, "pair", near),
            Err(ColumnError::NoSingleKind { agg: Agg::Min, register: "pair".to_string() })
        );
        assert_eq!(
            ask(Agg::Sum, "at", near),
            Err(ColumnError::NotAdmitted { agg: Agg::Sum, register: "at".to_string(), kind: TokenKind::Timestamp })
        );
        assert_eq!(
            ask(Agg::Max, "host", near),
            Err(ColumnError::NotAdmitted { agg: Agg::Max, register: "host".to_string(), kind: TokenKind::Word })
        );
        assert_eq!(
            ask(Agg::Pct(50), "ver", Percentile::Linear),
            Err(ColumnError::LinearOnOrdered { register: "ver".to_string(), kind: TokenKind::Version })
        );
    }

    #[test]
    fn a_refused_column_names_its_register_and_the_reason() {
        let k = kinds(r"\W:host \N:n \T:at \V:ver (\W \W):pair \{qty}:size");
        for (agg, spec, message) in [
            (Agg::Sum, "${n}/${n}", "a sum takes one saved name, as `size` or `${size}`, not '${n}/${n}'"),
            (Agg::Avg, "sizes", "an average of `sizes` is not possible: the pattern saves nothing as sizes"),
            (Agg::Min, "pair", "a minimum of `pair` is not possible: it can have values of several kinds, as a run of tokens"),
            (Agg::Sum, "size", "a sum of `size` is not possible: it can have values of several kinds, as a run of tokens, an alternation, a class such as \\{qty}"),
            (Agg::Sum, "at", "a sum of `at` is not possible: its kind is timestamp, and adding one is not defined"),
            (Agg::Max, "host", "a maximum of `host` is not possible: its kind is word, and it has no value to order"),
            (Agg::Pct(95), "ver", "a linear percentile of `ver` is not possible: its kind is version, and nothing between"),
        ] {
            let refused = columns(&[(agg, spec.to_string())], &k, Percentile::Linear).expect_err("the column is refused");
            assert!(refused.to_string().starts_with(message), "{refused}");
        }
    }

    #[test]
    fn a_table_counts_each_key_and_keeps_only_the_values_bound() {
        let input = b"a 3 b 5 a 4 c - a 2";
        let src = r"\W:k (\N:n)?";
        let sum_n = columns(&[(Agg::Sum, "n".to_string())], &kinds(src), Percentile::Nearest).expect("n sums");
        let mut table = Table::new(sum_n);
        for m in found(src, input) {
            let key = String::from_utf8_lossy(m.group("k", input).expect("every match binds k")).into_owned();
            table.add(key, &m, input);
        }
        assert_eq!(table.matched(), 5);
        assert_eq!(table.keys(), 3);

        let by_count: Vec<(&[u8], u64)> = table.rows(Order::Count).iter().map(|r| (r.key, r.count)).collect();
        assert_eq!(by_count, [(&b"a"[..], 3), (b"b", 1), (b"c", 1)]);
        let by_key: Vec<&[u8]> = table.rows(Order::Key).iter().map(|r| r.key).collect();
        assert_eq!(by_key, [b"a", b"b", b"c"]);

        let rows = table.rows(Order::Key);
        let sum = |row: &Row<'_>| {
            let held = row.values[0]?;
            held.report(
                Agg::Sum,
                TokenKind::Number,
                ValueStyle::new(),
                QuotientForm::Repetend,
                Percentile::Nearest,
                crate::Clock::current(),
            )
        };
        assert_eq!(sum(&rows[0]).as_deref(), Some("9"));
        assert_eq!(sum(&rows[1]).as_deref(), Some("5"));
        assert!(rows[2].values[0].is_none(), "c's match bound no n, which is not a zero");
    }

    #[test]
    fn a_column_without_a_value_has_a_reason() {
        let why = |src: &str, agg: Agg, input: &[u8]| {
            let of_v = columns(&[(agg, "v".to_string())], &kinds(src), Percentile::Linear).expect("the kind of v admits it");
            let kind = of_v[0].kind;
            let mut table = Table::new(of_v);
            for m in found(src, input) {
                table.add(m.group("k", input).expect("every match binds k"), &m, input);
            }
            let rows = table.rows(Order::Key);
            let without: Vec<(&[u8], &Collected)> = rows
                .iter()
                .filter_map(|row| {
                    let (style, form) = (ValueStyle::new(), QuotientForm::Repetend);
                    let held = row.values[0]?;
                    let value = held.report(agg, kind, style, form, Percentile::Linear, crate::Clock::current());
                    value.is_none().then_some((row.key, held))
                })
                .collect();
            no_value(agg, &without, rows.len())
        };
        let number = r"\W:k \N:v";
        let long = b"a 1234567890123456789012345678901234567890 a 2";
        for (src, agg, input, reason) in [
            (
                r"\W:k \{quantity}:v",
                Agg::Sum,
                &b"a 5 kg a 3 GHz b 2 kg"[..],
                "has no value for 1 of 2 keys: 'a' has quantities of different families, as mass and frequency; add \
                 {family:mass} to the pattern to use one family",
            ),
            (
                r"\W:k \T:v",
                Agg::Max,
                b"a 10:00:01 a 11:30:05",
                "has no value: 'a' has times without a date, which have no order",
            ),
            (
                number,
                Agg::Sum,
                b"a 1e999999999 a 1 b 2",
                "has no value for 1 of 2 keys: 'a' has values so far apart that their exact sum needs more than a \
                 million digits",
            ),
            (number, Agg::Avg, long, "has no value: 'a' has a sum with too many digits for an exact average"),
            (
                number,
                Agg::Pct(50),
                long,
                "has no value: 'a' has values with too many digits for an exact value between two of them",
            ),
        ] {
            assert_eq!(why(src, agg, input).as_deref(), Some(reason), "{agg:?} of {src}");
        }
        assert_eq!(why(number, Agg::Sum, b"a 1 b 2"), None);
    }

    #[test]
    fn a_table_without_columns_only_counts() {
        let input = b"x 1 y 2 x 3";
        let mut table = Table::new(Vec::new());
        for m in found(r"\W:k \N", input) {
            let key = String::from_utf8_lossy(m.group("k", input).expect("every match binds k")).into_owned();
            table.add(key, &m, input);
        }
        let rows = table.rows(Order::Count);
        let counted: Vec<(&[u8], u64)> = rows.iter().map(|r| (r.key, r.count)).collect();
        assert_eq!(counted, [(&b"x"[..], 2), (b"y", 1)]);
        assert!(rows.iter().all(|r| r.values.is_empty()));
    }

    /// Everything a table holds, rows by key, as text two tables are compared by.
    fn held(table: &Table) -> String {
        format!("{} matches, {:?}", table.matched(), table.rows(Order::Key))
    }

    /// Lines of words, sizes and numbers, `lines` of them, so a key reads a
    /// register and a column sums a number.
    fn records(lines: usize) -> Vec<u8> {
        let mut out = String::new();
        for k in 0..lines {
            out.push_str(&format!("host{} {} took {}.{}\n", k % 37, k % 1000, k % 7, k % 3));
        }
        out.into_bytes()
    }

    /// Counting in runs across the cores, through bytes or an input's lattice,
    /// makes the table counting each match in order makes, its values in the
    /// same order, with keys that read a register and the line a match is on.
    #[test]
    fn a_table_counted_in_runs_is_the_table_counted_in_order() {
        let src = r"\W:k \N:n \W \N:t";
        let sum = columns(&[(Agg::Sum, "n".to_string()), (Agg::Pct(50), "t".to_string())], &kinds(src), Percentile::Nearest).expect("sums");
        for lines in [0, 10, 9_000, 40_000] {
            let input = records(lines);
            let matches = found(src, &input);
            let index = crate::files::LineIndex::new(&input);
            let mut want = Table::new(sum.clone());
            for m in &matches {
                let (line, _col) = index.line_col(&input, m.start);
                let key = format!("{}:{}", String::from_utf8_lossy(m.group("k", &input).expect("k")), line % 5);
                want.add(key, m, &input);
            }
            let feeds = crate::lattice::Pyramid::<crate::lattice::Feeds>::of(&input);
            let places = crate::lattice::Lines::new(&input, &feeds);
            let key = |k: usize, m: &crate::Match| {
                assert!(std::ptr::eq(m, &matches[k]), "a key is handed its match's place");
                format!("{}:{}", String::from_utf8_lossy(m.group("k", &input).expect("k")), places.line_col(m.start).0 % 5).into_bytes()
            };
            let mut of_bytes = Table::new(sum.clone());
            of_bytes.tally_in(input.as_slice(), &matches, key);
            assert_eq!(held(&of_bytes), held(&want), "{lines} lines, bytes");
            let lattice = crate::lattice::Input::new(&input);
            let mut through = Table::new(sum.clone());
            through.tally_in(&lattice, &matches, key);
            assert_eq!(held(&through), held(&want), "{lines} lines, through the lattice");
            let mut runs = Table::new(sum.clone());
            runs.tally_in_runs(&lattice, &matches, key);
            assert_eq!(held(&runs), held(&want), "{lines} lines, in runs whatever the count");
            for runs_first in [false, true] {
                let mut both = Table::new(sum.clone());
                let (counted, _in_order_ns, _in_runs_ns) = both.counted_both_ways(&lattice, &matches, &key, runs_first);
                both.join(counted);
                assert_eq!(held(&both), held(&want), "{lines} lines, counted both ways, the runs first: {runs_first}");
            }
        }
    }

    /// Every count of matches reads the table counting them in order makes,
    /// whichever way this host's stored times send it: at the two ends of the
    /// range the host decides, and on repeated calls, which measure and then choose.
    #[test]
    fn a_table_is_the_same_on_either_side_of_the_counts_the_host_decides_between() {
        let src = r"\W:k \N:n";
        let sum = columns(&[(Agg::Sum, "n".to_string())], &kinds(src), Percentile::Nearest).expect("sums");
        let input = records(TALLY_ALWAYS_IN_RUNS_FROM + 10);
        let every = found(src, &input);
        assert!(every.len() > TALLY_ALWAYS_IN_RUNS_FROM, "the records hold more matches than the sizes tried");
        for count in [TALLY_ALWAYS_IN_ORDER_BELOW - 1, TALLY_ALWAYS_IN_ORDER_BELOW, TALLY_ALWAYS_IN_RUNS_FROM - 1, TALLY_ALWAYS_IN_RUNS_FROM] {
            let matches = &every[..count];
            let key = |_k: usize, m: &crate::Match| m.group("k", &input).expect("k").to_vec();
            let mut want = Table::new(sum.clone());
            for (k, m) in matches.iter().enumerate() {
                want.add(key(k, m), m, &input);
            }
            for call in 0..4 {
                let mut table = Table::new(sum.clone());
                table.tally_in(input.as_slice(), matches, key);
                assert_eq!(held(&table), held(&want), "{count} matches, call {call}");
            }
        }
    }

    /// The tables of the chunks, each counting the matches that start in it,
    /// joined in order in any grouping, are the table of the whole input.
    #[test]
    fn the_tables_of_the_chunks_join_to_the_whole_in_any_grouping() {
        let src = r"\W:k \N:n";
        let sum = columns(&[(Agg::Sum, "n".to_string())], &kinds(src), Percentile::Nearest).expect("sums");
        let input = records(3_000);
        let matches = found(src, &input);
        let key = |m: &crate::Match| m.group("k", &input).expect("k").to_vec();
        let mut whole = Table::new(sum.clone());
        for m in &matches {
            whole.add(key(m), m, &input);
        }
        let chunks = input.len().div_ceil(crate::lattice::CHUNK);
        let of_chunk = |k: usize| {
            let mut table = Table::new(sum.clone());
            for m in matches.iter().filter(|m| m.start / crate::lattice::CHUNK == k) {
                table.add(key(m), m, &input);
            }
            table
        };
        for group in [1, 2, 3, 7, chunks] {
            let mut joined = Table::new(sum.clone());
            let mut k = 0;
            while k < chunks {
                // A group's chunks join among themselves first, then onto the rest.
                let mut part = Table::new(sum.clone());
                for chunk in k..(k + group).min(chunks) {
                    part.join(of_chunk(chunk));
                }
                joined.join(part);
                k += group;
            }
            assert_eq!(held(&joined), held(&whole), "groups of {group} chunks");
        }
    }

    /// Two keys that read as the same text keep their own rows: a table of
    /// the bytes past ASCII folds none of them into U+FFFD.
    #[test]
    fn keys_that_differ_only_in_stray_bytes_stay_two_rows() {
        let m = crate::Match::plain(0, 1);
        let mut table = Table::new(Vec::new());
        table.add(vec![0xFF], &m, b"x");
        table.add(vec![0xFE], &m, b"x");
        table.add(vec![0xFF], &m, b"x");
        let rows = table.rows(Order::Count);
        let counted: Vec<(&[u8], u64)> = rows.iter().map(|r| (r.key, r.count)).collect();
        assert_eq!(counted, [(&[0xFFu8][..], 2), (&[0xFE][..], 1)]);
    }
}
