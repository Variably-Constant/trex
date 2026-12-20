//! What pairing the units of sibling files by content costs and finds, over
//! real sets of files: their lines, their significant tokens and their
//! supertokens, each paired with the units of the set's first file.
//!
//! The one argument names a list of sets, one line a file: the set's name, a
//! tab, and the file's path. For each set, each other file against the first,
//! and each kind of unit:
//! - the units of each;
//! - the pairs, how many of them are the same text, digits and all, and how
//!   many units of the two pair with none;
//! - the work the pairing took, the steps of Myers' difference and the words of
//!   the bit-parallel readings, which are the same on every run;
//! - the milliseconds the keys took and the pairing took.
//!
//! One tab-separated `pair` row a file and kind of unit, under a header line,
//! and one `set` row a set and kind of unit, the whole set's comparison by
//! number and paired by content. Each set's end is noted on standard error.
//!
//!     cargo run --release --example what_pairing_by_content_costs -- <sets file>

use std::time::Instant;

use trex::siblings::{Agreement, SiblingField, Units};

/// The kinds of unit, in the order their rows are printed.
const KINDS: [&str; 3] = ["line", "token", "super"];

/// Each kind's units of `bytes`, and the milliseconds each took to read past
/// the lex.
fn units_of(bytes: &[u8]) -> [(Units, f64); 3] {
    let toks = trex::lexer::lex(bytes);
    let timed = |read: &dyn Fn() -> Units| {
        let started = Instant::now();
        let units = read();
        (units, started.elapsed().as_secs_f64() * 1e3)
    };
    [
        timed(&|| Units::lines(bytes)),
        timed(&|| Units::tokens(&toks, bytes)),
        timed(&|| Units::supertokens(&trex::supertoken::supertokens_from(&toks, bytes), bytes)),
    ]
}

/// The share of the positions in two files or more that match, in percent.
fn percent(counts: &Agreement) -> String {
    match counts.matching_share() {
        Some(share) => format!("{:.1}", share * 100.0),
        None => "-".to_string(),
    }
}

fn main() {
    let list = std::env::args().nth(1).expect("usage: what_pairing_by_content_costs <sets file>");
    let text = std::fs::read_to_string(&list).unwrap_or_else(|e| panic!("{list}: {e}"));
    let mut sets: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (set, path) = line.split_once('\t').unwrap_or_else(|| panic!("a line with no tab in {list}: {line}"));
        match sets.last_mut() {
            Some((name, paths)) if name == set => paths.push(path.to_string()),
            Some(_) | None => sets.push((set.to_string(), vec![path.to_string()])),
        }
    }
    println!("row\tset\tkind\tfile\tfirst_units\tother_units\tpairs\tsame_text\tfirst_alone\tother_alone\tsteps\twords\tkeys_ms\tpair_ms");
    println!("set_row\tset\tkind\tfiles\tby_number_positions\tby_number_in_two\tby_number_percent\tpaired_positions\tpaired_in_two\tpaired_percent\tpaired_from_start\tpaired_longest_run\tms");
    for (k, (set, paths)) in sets.iter().enumerate() {
        let files: Vec<Vec<u8>> = paths.iter().map(|path| trex::encoding::decode(std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}")))).collect();
        let read: Vec<[(Units, f64); 3]> = files.iter().map(|file| units_of(file)).collect();
        for (kind, name) in KINDS.iter().enumerate() {
            let (first, _) = &read[0][kind];
            for (f, other) in read.iter().enumerate().skip(1) {
                let (other, keys_ms) = &other[kind];
                let started = Instant::now();
                let (runs, work) = trex::pairing::runs_and_work(&first.keys, &other.keys);
                let pair_ms = started.elapsed().as_secs_f64() * 1e3;
                let pairs: usize = runs.iter().map(|run| run.len).sum();
                let same: usize = runs
                    .iter()
                    .map(|run| {
                        let (a, b) = (&first.values[run.first..run.first + run.len], &other.values[run.other..run.other + run.len]);
                        a.iter().zip(b).filter(|(x, y)| x == y).count()
                    })
                    .sum();
                println!(
                    "pair\t{set}\t{name}\t{f}\t{}\t{}\t{pairs}\t{same}\t{}\t{}\t{}\t{}\t{keys_ms:.3}\t{pair_ms:.3}",
                    first.keys.len(),
                    other.keys.len(),
                    first.keys.len() - pairs,
                    other.keys.len() - pairs,
                    work.steps,
                    work.words
                );
            }
            let units: Vec<Units> = read.iter().map(|file| file[kind].0.clone()).collect();
            let started = Instant::now();
            let paired = SiblingField::paired(&units).whole();
            let ms = started.elapsed().as_secs_f64() * 1e3;
            let values: Vec<Vec<Option<u64>>> = units.iter().map(|units| units.values.iter().map(|&value| Some(value)).collect()).collect();
            let by_number = trex::siblings::agreement(&values);
            println!(
                "set\t{set}\t{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{ms:.3}",
                files.len(),
                by_number.positions,
                by_number.in_two_or_more,
                percent(&by_number),
                paired.positions,
                paired.in_two_or_more,
                percent(&paired),
                paired.matching_from_start,
                paired.longest_run
            );
        }
        // The tokens paired within the supertokens paired, the supertokens'
        // pairing timed with them.
        let units = |kind: usize| -> Vec<Units> { read.iter().map(|file| file[kind].0.clone()).collect() };
        let (words, supers) = (units(1), units(2));
        let ends: Vec<usize> = files.iter().map(Vec::len).collect();
        let started = Instant::now();
        let (_, within) = trex::siblings::paired_within_supertokens(&supers, &words, &ends);
        let ms = started.elapsed().as_secs_f64() * 1e3;
        let paired = within.whole();
        println!(
            "set\t{set}\ttoken_within_super\t{}\t-\t-\t-\t{}\t{}\t{}\t{}\t{}\t{ms:.3}",
            files.len(),
            paired.positions,
            paired.in_two_or_more,
            percent(&paired),
            paired.matching_from_start,
            paired.longest_run
        );
        eprintln!("{set} read, {} files, {} of {}", files.len(), k + 1, sets.len());
    }
}
