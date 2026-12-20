//! What a scan through a file reads, as a library process runs it.
//!
//! Usage: `what_a_library_scan_reads <file> <pattern> [--passes N] [--readings]`
//!
//! Opens the file with [`trex::lattice::Input::from_file`] and scans it several
//! times through the same input, printing how long each scan took, how many matches
//! it found and the steps it took, as the trace names them. The first scan goes by
//! the gates and keeps what it can of the lex. A later scan goes by a route a resident
//! of the same engine code timed for this file and pattern, where it has found one
//! faster in each of its last five rounds with the lattice keeping what it keeps now.
//! With `--readings`, the byte values, the restart points and the scan's token reading
//! are made first, as a resident holds them. Each scan's matches are checked against
//! a scan of the bytes.

use std::hint::black_box;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("usage: what_a_library_scan_reads <file> <pattern> [--passes N]");
    let source = args.next().expect("usage: what_a_library_scan_reads <file> <pattern> [--passes N]");
    let mut passes: usize = 3;
    let mut readings = false;
    while let Some(arg) = args.next() {
        if arg == "--readings" {
            readings = true;
            continue;
        }
        assert_eq!(arg, "--passes", "usage: what_a_library_scan_reads <file> <pattern> [--passes N] [--readings]");
        let given = args.next().expect("--passes takes a count");
        passes = given.parse().unwrap_or_else(|why| panic!("--passes takes a count, not {given:?}: {why}"));
    }
    let pattern = trex::parse(&source).unwrap_or_else(|why| panic!("{source:?} does not parse: {why:?}"));
    let input = trex::lattice::Input::from_file(&file).unwrap_or_else(|why| panic!("cannot open {file}: {why}"));
    let want = trex::scan(&pattern, input.bytes());
    println!("{file}, {} bytes, {source}, {} matches", input.bytes().len(), want.len());
    if readings {
        let read = input.read();
        black_box(read.present());
        black_box(read.restarts());
        black_box(read.scan_tokens());
    }
    for pass in 1..=passes {
        let recording = trex::trace::Recording::start();
        trex::trace::clear();
        let clock = Instant::now();
        let found = black_box(trex::scan_in(&pattern, &input));
        let ms = clock.elapsed().as_secs_f64() * 1000.0;
        let rungs = trex::trace::take_recorded();
        drop(recording);
        assert_eq!(found, want, "scan {pass} found other matches than a scan of the bytes");
        let steps: Vec<&str> = rungs.iter().filter(|rung| rung.ladder == "scan").map(|rung| rung.rung.as_str()).collect();
        println!("scan {pass}: {ms:.3} ms, {}", steps.join(" / "));
    }
}
