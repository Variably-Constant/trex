//! What keeping a lens's reading would save the next operation through the
//! same lens over the same input, and what it would cost to keep: the numbers
//! that decide how the lattice keeps a decoded stream.
//!
//! For each file and lens expression given, "read" is `trex::lens::read`, the
//! unwrap lenses' decoding and the cut's tokens, which every operation through
//! the lens over plain bytes costs; "lex" is the plain lex of the file's own
//! bytes, for scale; "kept" is handing out a kept reading again, an `Arc`
//! clone, since a reading's bytes, tokens and supertokens are shared slices;
//! "in first" is `trex::lens::read_in` through a fresh `Input`, which makes the
//! reading and keeps it; "in again" is the same call again over that input,
//! which reads the kept one. Each row gives the medians over the rounds in
//! milliseconds, then what the reading holds: the bytes the cut read (the
//! file's, or what the unwrap lenses made), its tokens and supertokens with the
//! bytes they take, whether any part is spilled to a file, and the lenses the
//! expression applied.
//!
//! Usage: `what_a_kept_lens_reading_saves <rounds> <file>=<lens>...`

use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn timed(rounds: usize, mut call: impl FnMut()) -> f64 {
    let mut times = Vec::with_capacity(rounds);
    for _round in 0..rounds {
        let clock = Instant::now();
        call();
        times.push(clock.elapsed().as_secs_f64() * 1e3);
    }
    median(times)
}

fn main() {
    let usage = "usage: what_a_kept_lens_reading_saves <rounds> <file>=<lens>...";
    let mut args = std::env::args().skip(1);
    let given = args.next().expect(usage);
    let rounds: usize = given.parse().unwrap_or_else(|why| panic!("rounds is a count, not {given:?}: {why}"));
    let pairs: Vec<String> = args.collect();
    assert!(!pairs.is_empty() && rounds > 0, "{usage}");
    for pair in &pairs {
        let (file, lens) = pair.rsplit_once('=').unwrap_or_else(|| panic!("{pair:?} is not <file>=<lens>"));
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let expr = trex::lens::parse(lens).unwrap_or_else(|why| panic!("{lens:?} does not parse: {why}"));
        let reading = match trex::lens::read(&bytes, &expr) {
            Ok(reading) => Arc::new(reading),
            Err(why) => {
                println!("{file}\t{lens}\tdoes not read: {why}");
                continue;
            }
        };
        let read_ms = timed(rounds, || {
            black_box(trex::lens::read(&bytes, &expr).expect("it read once"));
        });
        let lex_ms = timed(rounds, || {
            black_box(trex::lexer::lex(&bytes));
        });
        let kept_ms = timed(rounds, || {
            black_box(Arc::clone(&reading));
        });
        let shapes = trex::custom::ShapeSet::new();
        let first_ms = timed(rounds, || {
            let input = trex::lattice::Input::new(&bytes);
            black_box(trex::lens::read_in(&input, &expr, &shapes, &[]).expect("it reads through an input"));
        });
        let input = trex::lattice::Input::new(&bytes);
        black_box(trex::lens::read_in(&input, &expr, &shapes, &[]).expect("it reads through an input"));
        let again_ms = timed(rounds, || {
            black_box(trex::lens::read_in(&input, &expr, &shapes, &[]).expect("it reads again"));
        });
        let tokens = reading.flat_tokens();
        let supertokens = reading.supertokens.as_slice();
        let held = reading.bytes.len() + std::mem::size_of_val(tokens) + std::mem::size_of_val(supertokens);
        println!(
            "{file}\t{lens}\tread {read_ms:.3} ms\tlex {lex_ms:.3} ms\tkept {:.4} ms\tin first {first_ms:.3} ms\tin again {again_ms:.4} ms\tsource {} B\tbytes read {} B{}\ttokens {} ({} B)\tsupertokens {} ({} B{})\theld {} B ({:.2} of the source)\tpath {}",
            kept_ms,
            bytes.len(),
            reading.bytes.len(),
            if reading.bytes.is_spilled() { ", spilled" } else { "" },
            tokens.len(),
            std::mem::size_of_val(tokens),
            supertokens.len(),
            std::mem::size_of_val(supertokens),
            if reading.supertokens.is_spilled() { ", spilled" } else { "" },
            held,
            held as f64 / bytes.len().max(1) as f64,
            reading.path.join(" > "),
        );
    }
}
