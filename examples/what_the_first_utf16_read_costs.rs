//! What the first decode of a UTF-16 file costs against the second: each
//! file given, UTF-8 text, is written in memory as UTF-16 LE behind a byte
//! order mark, and each round decodes it three times, as a file's bytes are
//! decoded (`encoding::decode`), on a thread of its own. The first decode
//! weighs whether the text behind the mark reads as text
//! (`measured::decoded_reads_as_text`); the second finds that answer kept on
//! the thread, so it times the decode alone, and the third does the same
//! again, the copy arm: what two runs of one decode differ by. A first decode
//! many times the second is the weighing's cost.
//!
//! Each row gives the file, the bytes of the UTF-16 form, the median over
//! the rounds of each decode in milliseconds, the first's multiple of the
//! second, and the lowest and highest of the third over the second in one
//! round.
//!
//! Usage: `what_the_first_utf16_read_costs <rounds> <file>...`

use std::time::Instant;

use trex::encoding::decode;

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

/// The file's text written as UTF-16 LE behind a byte order mark.
fn utf16_marked(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// The milliseconds of three decodes of `bytes`, `text` in UTF-16 behind a
/// mark, one after another on one new thread, each of a copy made before its
/// clock starts and checked against `text` after it stops.
fn three_decodes(bytes: &[u8], text: &str) -> [f64; 3] {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let mut each = [0.0; 3];
                for ms in &mut each {
                    let owned = bytes.to_vec();
                    let clock = Instant::now();
                    let decoded = decode(owned);
                    *ms = clock.elapsed().as_secs_f64() * 1e3;
                    assert!(decoded == text.as_bytes(), "the text behind the mark decodes as UTF-16");
                }
                each
            })
            .join()
            .expect("the decodes' thread ends")
    })
}

fn main() {
    let usage = "usage: what_the_first_utf16_read_costs <rounds> <file>...";
    let mut args = std::env::args().skip(1);
    let given = args.next().expect(usage);
    let rounds: usize = match given.parse() {
        Ok(rounds) => rounds,
        Err(why) => panic!("rounds is a count, not {given:?}: {why}"),
    };
    let files: Vec<String> = args.collect();
    assert!(!files.is_empty() && rounds > 0, "{usage}");
    for file in &files {
        let text = match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(why) => panic!("cannot read {file} as UTF-8 text: {why}"),
        };
        let bytes = utf16_marked(&text);
        let taken: Vec<[f64; 3]> = (0..rounds).map(|_| three_decodes(&bytes, &text)).collect();
        let arm = |k: usize| median(&taken.iter().map(|t| t[k]).collect::<Vec<_>>());
        let (first, second, third) = (arm(0), arm(1), arm(2));
        let copy: Vec<f64> = taken.iter().map(|t| t[2] / t[1]).collect();
        let (low, high) = copy.iter().fold((f64::INFINITY, 0.0f64), |(low, high), &r| (low.min(r), high.max(r)));
        println!(
            "{file}\t{} B\tfirst {first:.3} ms\tsecond {second:.3} ms\tthird {third:.3} ms\t{:.1}x\tcopy {low:.3}-{high:.3}",
            bytes.len(),
            first / second
        );
    }
}
