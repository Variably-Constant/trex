//! The first decode of a UTF-16 file read by its path, against the second.
//!
//! A file whose text opens with a UTF-16 mark is read the way every surface
//! reads a file by its path: its bytes read and `encoding::decode`d. The first
//! decode on a thread weighs whether the text behind the mark reads as text
//! (`measured::decoded_reads_as_text`); the second finds that answer kept on
//! the thread, so it times the read and the decode alone. A third read is the
//! control: the same work as the second, so the distance between them is the
//! box moving rather than the decode, and it bounds the smallest difference
//! this bench can report.
//!
//! The first read's multiple of the second is the row to watch. The weighing
//! reads the spectral entropy alone before any other reading, so the first
//! read of 32 MB takes a small multiple of the second; a weighing that read
//! every axis of the whole text would make it take seconds where the second
//! takes tens of milliseconds.
//!
//! The input is the text of the file named, written as UTF-16 LE behind a
//! mark into a file of its own beside the system's temporary files, or 16 MB
//! of generated prose, 32 MB as UTF-16. Each round reads that file three
//! times on a thread of its own, so the first read of each round finds
//! nothing kept, and each read's decode is checked against the text after its
//! clock stops. Each figure is the median of seven rounds.
//!
//!   cargo bench --bench first_utf16_decode -- [file]

use std::path::Path;
use std::time::Instant;

use trex::encoding::decode;

/// The rounds each figure is the median of.
const ROUNDS: usize = 7;

/// Prose of `bytes_wanted` bytes: sentences of words and numbers that read as
/// text.
fn corpus(bytes_wanted: usize) -> String {
    let mut s = String::new();
    let mut i = 0usize;
    while s.len() < bytes_wanted {
        match i % 4 {
            0 => s.push_str(&format!("The reader took {} pages from the shelf by the window.\n", i % 97)),
            1 => s.push_str(&format!("Each of them held a note that named item {i} and the day it came.\n")),
            2 => s.push_str("She wrote the list again, slower this time, and kept the copy.\n"),
            _ => s.push_str(&format!("By evening the count reached {}, which was more than the week before.\n", i * 7)),
        }
        i += 1;
    }
    s.truncate(bytes_wanted);
    s
}

/// `text` written as UTF-16 LE behind a byte order mark.
fn utf16_marked(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

/// The milliseconds of three reads of the file at `path`, each its bytes read
/// and decoded, one after another on a new thread, each decode checked against
/// `text` after its clock stops.
fn three_reads(path: &Path, text: &str) -> [f64; 3] {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let mut each = [0.0; 3];
                for ms in &mut each {
                    let clock = Instant::now();
                    let decoded = match std::fs::read(path) {
                        Ok(raw) => decode(raw),
                        Err(why) => panic!("cannot read {}: {why}", path.display()),
                    };
                    *ms = clock.elapsed().as_secs_f64() * 1e3;
                    assert!(decoded == text.as_bytes(), "the text behind the mark decodes as UTF-16");
                }
                each
            })
            .join()
            .expect("the reads' thread ends")
    })
}

fn main() {
    let named = std::env::args().skip(1).find(|a| !a.starts_with("--"));
    let text = match &named {
        None => corpus(16 << 20),
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(why) => {
                eprintln!("cannot read {path} as UTF-8 text: {why}");
                std::process::exit(1);
            }
        },
    };
    let bytes = utf16_marked(&text);
    let path = std::env::temp_dir().join(format!("trex-first-utf16-decode-{}.txt", std::process::id()));
    if let Err(why) = std::fs::write(&path, &bytes) {
        eprintln!("cannot write {}: {why}", path.display());
        std::process::exit(1);
    }
    let taken: Vec<[f64; 3]> = (0..ROUNDS).map(|_| three_reads(&path, &text)).collect();
    if let Err(why) = std::fs::remove_file(&path) {
        eprintln!("cannot remove {}: {why}", path.display());
    }
    let arm = |k: usize| median(&taken.iter().map(|t| t[k]).collect::<Vec<_>>());
    let (first, second, control) = (arm(0), arm(1), arm(2));
    let ratios: Vec<f64> = taken.iter().map(|t| t[2] / t[1]).collect();
    let (low, high) = ratios.iter().fold((f64::INFINITY, 0.0f64), |(low, high), &r| (low.min(r), high.max(r)));
    println!("{} bytes of UTF-16 behind a mark, {} rounds", bytes.len(), ROUNDS);
    println!("the control reads {control:.2} ms against the second at {second:.2}: {low:.3}x to {high:.3}x in one round");
    println!("first read {first:.2} ms, second read {second:.2} ms: the first is {:.2}x the second", first / second);
}
