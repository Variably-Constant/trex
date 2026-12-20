//! What reading the line commands through an input's lattice saves.
//!
//! Usage: `what_the_line_commands_save <file>... [--rounds N] [--sweep | --places
//! | --run-lengths]`
//!
//! With `--sweep`, it times only a count-by table of the first matches of
//! `\W:k \W:v`, keyed by `${k}`, at counts from a thousand up, counted in order
//! against counted in runs across the cores.
//!
//! With `--places`, it times only what placing those matches by line and column
//! costs a key that writes them: "line index" makes a `trex::files::LineIndex` of
//! the input, as `trex count-by` does for such a key, and looks each match up in
//! it. "line feeds" makes the pyramid of the input's line feeds and places each
//! match by `trex::lattice::Lines`. "feeds alone" makes that pyramid and places
//! nothing. The two ways of placing are checked against each other first. "table
//! in runs by index" and "table in runs by feeds" make the same index or pyramid
//! and count a table keyed by each match's line, in runs across the cores.
//!
//! With `--run-lengths`, it times only that table counted in order against
//! counted in runs of several lengths, at counts of matches from 4,000 up.
//!
//! For each file, a head, a tail, a tail with its lines numbered, and a range in
//! the middle are read several ways. "disk" is `trex::window::read_file`, which
//! reads the file from the end nearest the window, as `trex head` and `trex tail`
//! do today. "bytes" cuts the window from the file's bytes held in memory
//! (`trex::window::window_of`). "cold" reads the whole file, makes an input of it
//! and reads the window through its lattice, so the readings are made inside the
//! time (`trex::window::window_in`). "held" reads the window through a lattice
//! that keeps its readings already.
//!
//! Then a table of `\W:k \N:n` keyed by `k` with the sum of `n`, as `trex
//! count-by` builds it, over matches found once: "in order" adds each match in
//! turn, as `trex count-by` does today, and "tally_in" counts them through
//! `trex::aggregate::Table::tally_in`, which counts runs of matches across the
//! cores and joins their tables, adds each match in turn, or takes whichever of
//! those has been faster on this host, by how many matches there are.
//!
//! Every arm runs in this process, each timed alone over as many passes as
//! [`INNER_TARGET_MS`] needs, the order of the arms turning each round. Each
//! arm's window or table is checked against the first arm's. The report gives
//! the median time of the first arm and each other arm's median ratio to it,
//! round by round: under 1 is faster.

use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

use trex::aggregate::{Order, Table};
use trex::lattice::{Feeds, Input, Pyramid};
use trex::records::RecordUnit;
use trex::window::{Asked, Select, Window};

/// How long one arm is timed for, in milliseconds.
const INNER_TARGET_MS: f64 = 40.0;

/// Milliseconds one pass takes, read from as many passes as
/// [`INNER_TARGET_MS`] needs, with the first discarded.
fn timed_ms(run: &mut dyn FnMut() -> usize) -> f64 {
    black_box(run());
    let mut reps: u32 = 0;
    let t0 = Instant::now();
    let ms = loop {
        black_box(run());
        reps += 1;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if ms >= INNER_TARGET_MS {
            break ms;
        }
    };
    ms / f64::from(reps)
}

/// The middle of `values`, the mean of the two middle ones where they number
/// even.
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n % 2 == 1 { values[n / 2] } else { f64::midpoint(values[n / 2 - 1], values[n / 2]) }
}

/// Time `arms` against each other, each round in a turned order, and print the
/// first arm's median and each other's median ratio to it.
fn race(row: &str, rounds: usize, arms: &mut [(&str, &mut dyn FnMut() -> usize)]) {
    let mut ms: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); arms.len()];
    for round in 0..rounds {
        for k in 0..arms.len() {
            let arm = (k + round) % arms.len();
            ms[arm].push(timed_ms(&mut *arms[arm].1));
        }
    }
    let first = median(&mut ms[0].clone());
    let mut line = format!("{row:<44} {} {first:9.3} ms", arms[0].0);
    for (k, (name, _run)) in arms.iter().enumerate().skip(1) {
        let mut ratios: Vec<f64> = ms[k].iter().zip(&ms[0]).map(|(a, b)| a / b).collect();
        line.push_str(&format!("  {name} {:.3}", median(&mut ratios)));
    }
    println!("{line}");
}

/// The parts of a window two ways of reading it must agree on.
fn same(a: &Window, b: &Window) -> bool {
    a.bytes == b.bytes && a.byte_base == b.byte_base && (a.line_base.is_none() || b.line_base.is_none() || a.line_base == b.line_base)
}

/// The count-by table of the first `counts` matches of `\W:k \W:v` over each
/// file, keyed by `${k}` as `trex count-by` renders a key: counted in order
/// against counted in runs across the cores, at every count, so the count from
/// which the runs win can be fitted.
fn sweep(files: &[String], rounds: usize) {
    let src = r"\W:k \W:v";
    let pattern = trex::parse(src).unwrap_or_else(|why| panic!("{src:?} does not parse: {why:?}"));
    let bound: Vec<String> = pattern.capture_kinds().into_iter().map(|(name, _kind)| name).collect();
    let template = trex::Template::parse_report("${k}", &bound).unwrap_or_else(|why| panic!("the key does not parse: {why:?}"));
    for file in files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let held = Input::new(&bytes);
        let all = trex::captures(&pattern, &bytes, &trex::scan(&pattern, &bytes));
        let key = |_k: usize, m: &trex::Match| {
            let at = trex::ReportAt { path: "", line: 0, col: 0, offsets: Some((m.start, m.end)), longest_end: None, pattern: None, rule: None };
            template.render_report_bytes(m, &bytes, &at)
        };
        for count in [1_000, 2_000, 3_000, 4_000, 5_000, 6_000, 7_000, 8_000, 10_000, 12_000, 16_000, 24_000, 32_000, 48_000, 64_000, 96_000, 128_000, 256_000] {
            if count > all.len() {
                break;
            }
            let matches = &all[..count];
            let mut ordered = || {
                let mut table = Table::new(Vec::new());
                for (k, m) in matches.iter().enumerate() {
                    table.add(key(k, m), m, &bytes);
                }
                table.keys()
            };
            let mut running = || {
                let mut table = Table::new(Vec::new());
                table.tally_in_runs(&held, matches, key);
                table.keys()
            };
            let name = Path::new(file).file_name().map_or(file.clone(), |n| n.to_string_lossy().into_owned());
            race(&format!("{name}  {count} matches"), rounds, &mut [("in order", &mut ordered), ("in runs", &mut running)]);
        }
    }
}

/// What placing the first matches of `\W:k \W:v` by line and column costs a key
/// that writes them, by a line index and by the input's line feeds, against making
/// the pyramid of line feeds alone.
fn places(files: &[String], rounds: usize) {
    let src = r"\W:k \W:v";
    let pattern = trex::parse(src).unwrap_or_else(|why| panic!("{src:?} does not parse: {why:?}"));
    for file in files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let all = trex::captures(&pattern, &bytes, &trex::scan(&pattern, &bytes));
        let name = Path::new(file).file_name().map_or(file.clone(), |n| n.to_string_lossy().into_owned());
        let held = Input::new(&bytes);
        let index = trex::files::LineIndex::new(&bytes);
        let pyramid = Pyramid::<Feeds>::of(&bytes);
        let lines = trex::lattice::Lines::new(&bytes, &pyramid);
        if let Some(m) = all.iter().find(|m| index.line_col(&bytes, m.start) != lines.line_col(m.start)) {
            println!("{name}  VOID: at byte {} the index gives {:?} and the line feeds {:?}", m.start, index.line_col(&bytes, m.start), lines.line_col(m.start));
            continue;
        }
        let counts = [1_000, 16_000, 64_000, 256_000, 1_000_000].into_iter().filter(|&count| count <= all.len()).chain((all.len() < 1_000).then_some(all.len()));
        for count in counts {
            let matches = &all[..count];
            let mut by_index = || {
                let index = trex::files::LineIndex::new(&bytes);
                matches.iter().map(|m| index.line_col(&bytes, m.start).0).sum::<usize>()
            };
            let mut by_feeds = || {
                let pyramid = Pyramid::<Feeds>::of(&bytes);
                let lines = trex::lattice::Lines::new(&bytes, &pyramid);
                matches.iter().map(|m| lines.line_col(m.start).0).sum::<usize>()
            };
            let mut feeds_alone = || Pyramid::<Feeds>::of(&bytes).chunks();
            let line_key = |line: usize| line.to_string().into_bytes();
            let mut table_by_index = || {
                let index = trex::files::LineIndex::new(&bytes);
                let mut table = Table::new(Vec::new());
                table.tally_in_runs(&held, matches, |_k, m| line_key(index.line_col(&bytes, m.start).0));
                table.keys()
            };
            let mut table_by_feeds = || {
                let pyramid = Pyramid::<Feeds>::of(&bytes);
                let lines = trex::lattice::Lines::new(&bytes, &pyramid);
                let mut table = Table::new(Vec::new());
                table.tally_in_runs(&held, matches, |_k, m| line_key(lines.line_col(m.start).0));
                table.keys()
            };
            race(
                &format!("{name}  {count} matches"),
                rounds,
                &mut [
                    ("line index", &mut by_index),
                    ("line feeds", &mut by_feeds),
                    ("feeds alone", &mut feeds_alone),
                    ("table in runs by index", &mut table_by_index),
                    ("table in runs by feeds", &mut table_by_feeds),
                ],
            );
        }
    }
}

/// The count-by table of the first matches of `\W:k \W:v`, keyed by `${k}`, counted
/// in order against counted in runs of several lengths.
fn run_lengths(files: &[String], rounds: usize) {
    let src = r"\W:k \W:v";
    let pattern = trex::parse(src).unwrap_or_else(|why| panic!("{src:?} does not parse: {why:?}"));
    let bound: Vec<String> = pattern.capture_kinds().into_iter().map(|(name, _kind)| name).collect();
    let template = trex::Template::parse_report("${k}", &bound).unwrap_or_else(|why| panic!("the key does not parse: {why:?}"));
    let lengths = [256, 512, 1_024, 2_048, 4_096, 8_192, 16_384];
    let names: Vec<String> = lengths.iter().map(|length| format!("runs of {length}")).collect();
    for file in files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let held = Input::new(&bytes);
        let all = trex::captures(&pattern, &bytes, &trex::scan(&pattern, &bytes));
        let key = |_k: usize, m: &trex::Match| {
            let at = trex::ReportAt { path: "", line: 0, col: 0, offsets: Some((m.start, m.end)), longest_end: None, pattern: None, rule: None };
            template.render_report_bytes(m, &bytes, &at)
        };
        let name = Path::new(file).file_name().map_or(file.clone(), |n| n.to_string_lossy().into_owned());
        for count in [4_000, 8_000, 12_000, 16_000, 24_000, 64_000, 256_000, 512_000, 1_000_000] {
            if count > all.len() {
                break;
            }
            let matches = &all[..count];
            let mut ordered = || {
                let mut table = Table::new(Vec::new());
                for (k, m) in matches.iter().enumerate() {
                    table.add(key(k, m), m, &bytes);
                }
                table.keys()
            };
            let mut by_length: Vec<Box<dyn FnMut() -> usize + '_>> = lengths
                .iter()
                .map(|&length| {
                    let (held, key) = (&held, &key);
                    Box::new(move || {
                        let mut table = Table::new(Vec::new());
                        table.tally_in_runs_of(held, matches, key, length);
                        table.keys()
                    }) as Box<dyn FnMut() -> usize + '_>
                })
                .collect();
            let mut arms: Vec<(&str, &mut dyn FnMut() -> usize)> = vec![("in order", &mut ordered)];
            for (arm, run) in names.iter().zip(by_length.iter_mut()) {
                arms.push((arm.as_str(), run.as_mut()));
            }
            race(&format!("{name}  {count} matches"), rounds, &mut arms);
        }
    }
}

fn main() {
    let mut files = Vec::new();
    let mut rounds: usize = 7;
    let mut mode = "";
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--rounds" {
            let given = args.next().expect("--rounds takes a count");
            rounds = given.parse().unwrap_or_else(|why| panic!("--rounds takes a count, not {given:?}: {why}"));
        } else if arg == "--sweep" {
            mode = "sweep";
        } else if arg == "--places" {
            mode = "places";
        } else if arg == "--run-lengths" {
            mode = "run-lengths";
        } else {
            files.push(arg);
        }
    }
    assert!(!files.is_empty(), "usage: what_the_line_commands_save <file>... [--rounds N] [--sweep | --places | --run-lengths]");
    match mode {
        "sweep" => return sweep(&files, rounds),
        "places" => return places(&files, rounds),
        "run-lengths" => return run_lengths(&files, rounds),
        _whole_report => {}
    }
    println!("{rounds} rounds a row; the first arm's median, then each other arm's median ratio to it");
    for file in &files {
        let path = Path::new(file);
        let bytes = std::fs::read(path).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let lines = trex::byte_simd::count_byte(&bytes, b'\n');
        let held = Input::new(&bytes);
        let line = RecordUnit::Line;
        let middle = Select::Range { from: Some(lines / 2 + 1), to: Some(lines / 2 + 10) };
        for (name, select, numbers) in [
            ("head 10", Select::Head(10), false),
            ("tail 10", Select::Tail(10), false),
            ("tail 10, numbered", Select::Tail(10), true),
            ("10 lines in the middle", middle, false),
        ] {
            let asked = Asked { numbers, ..Asked::default() };
            let want = trex::window::read_file(path, select, &line, asked).expect("the file reads");
            let checks = [
                ("bytes", trex::window::window_of(&bytes, select, &line).expect("a window")),
                ("held", trex::window::window_in(&held, select, &line).expect("a window")),
            ];
            let disagreeing: Vec<&str> = checks.iter().filter(|(_arm, got)| !same(got, &want)).map(|(arm, _got)| *arm).collect();
            if !disagreeing.is_empty() {
                println!("{file}  {name}  VOID: {} read another window than the disk", disagreeing.join(", "));
                continue;
            }
            let mut disk = || trex::window::read_file(path, select, &line, asked).map_or(0, |w| w.bytes.len());
            let mut in_memory = || trex::window::window_of(&bytes, select, &line).map_or(0, |w| w.bytes.len());
            let mut cold = || {
                let whole = std::fs::read(path).expect("the file reads");
                let input = Input::new(&whole);
                trex::window::window_in(&input, select, &line).map_or(0, |w| w.bytes.len())
            };
            let mut warm = || trex::window::window_in(&held, select, &line).map_or(0, |w| w.bytes.len());
            race(
                &format!("{}  {name}", path.file_name().map_or(file.clone(), |n| n.to_string_lossy().into_owned())),
                rounds,
                &mut [("disk", &mut disk), ("bytes", &mut in_memory), ("cold", &mut cold), ("held", &mut warm)],
            );
        }
        let src = r"\W:k \N:n";
        let pattern = trex::parse(src).unwrap_or_else(|why| panic!("{src:?} does not parse: {why:?}"));
        let matches = trex::captures(&pattern, &bytes, &trex::scan(&pattern, &bytes));
        let columns = trex::aggregate::columns(&[(trex::typed::Agg::Sum, "n".to_string())], &pattern.capture_kinds(), trex::typed::Percentile::Nearest)
            .expect("n sums");
        let key = |m: &trex::Match| m.group("k", &bytes).map_or_else(Vec::new, <[u8]>::to_vec);
        let in_order = || {
            let mut table = Table::new(columns.clone());
            for m in &matches {
                table.add(key(m), m, &bytes);
            }
            table
        };
        let in_runs = || {
            let mut table = Table::new(columns.clone());
            table.tally_in(&held, &matches, |_k, m| key(m));
            table
        };
        let rows = |table: &Table| format!("{:?}", table.rows(Order::Key));
        if rows(&in_order()) != rows(&in_runs()) {
            println!("{file}  count-by  VOID: the tables differ");
            continue;
        }
        let mut ordered = || in_order().keys();
        let mut running = || in_runs().keys();
        race(
            &format!("{}  count-by of {} matches", path.file_name().map_or(file.clone(), |n| n.to_string_lossy().into_owned()), matches.len()),
            rounds,
            &mut [("in order", &mut ordered), ("tally_in", &mut running)],
        );
    }
}
