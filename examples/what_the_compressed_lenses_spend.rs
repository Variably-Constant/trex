//! Where a compressed lens spends its time over one file, one round a call, for
//! a runner that calls it once a round and reads the box's load around each
//! call: the numbers that decide whether a decoder is sped up on one thread,
//! across the cores at blocks the format makes independent, or both. The
//! decoded bytes are checked equal to the lens's before anything is timed.
//!
//! The format is read from the file's extension: `.gz` through the `gzip` lens,
//! `.bz2` through `bzip2`, `.xz` through `xz`.
//!
//! - "lens": `trex::lens::read` with the format's lens: the decode, the map
//!   back and the standard cut of the decoded bytes, as every operation through
//!   the lens costs.
//! - "decode": the format's decoder alone (`trex::inflate::gunzip`,
//!   `trex::bzip2::decode`, `trex::xz::decode`), which checks every block's
//!   CRC and keeps one entry a symbol for the map back.
//! - "crc": the format's checksum over the decoded bytes, the share of the
//!   decode that only checks.
//! - "copy": the decoded bytes copied once, the control: no decoder change
//!   reaches it, so its time across the rounds is the noise the box adds.
//! - "cut": `trex::lattice::whole_lex` of the decoded bytes, the cut's tokens
//!   across the cores, for scale.
//!
//! The arms run in an order the round `TREX_ROUND` names rotates, and each
//! prints a line `arm<TAB>label<TAB>milliseconds`. A last line gives the sizes
//! and how many members, streams or blocks the file holds: the pieces a decode
//! across the cores starts from without reading what comes before.
//!
//! Usage: `TREX_ROUND=<round> what_the_compressed_lenses_spend <file>`

use std::hint::black_box;
use std::time::Instant;

use trex::spill::Buffer;

/// A format the harness reads: its lens's name, its decoder, its checksum
/// over the decoded bytes, and how many independent pieces a file holds.
struct Format {
    lens: &'static str,
    decode: fn(&[u8]) -> Buffer,
    check: fn(&[u8]) -> u64,
    pieces: fn(&[u8]) -> String,
}

fn gunzip(bytes: &[u8]) -> Buffer {
    trex::inflate::gunzip(bytes).expect("the file inflates").bytes
}

fn bunzip(bytes: &[u8]) -> Buffer {
    trex::bzip2::decode(bytes).expect("the file decodes").out.bytes
}

fn unxz(bytes: &[u8]) -> Buffer {
    trex::xz::decode(bytes).expect("the file decodes").out.bytes
}

fn format_of(file: &str) -> Format {
    if file.ends_with(".gz") {
        Format {
            lens: "gzip",
            decode: gunzip,
            check: |made| u64::from(trex::inflate::crc32(made)),
            pieces: |bytes| format!("{} members", trex::inflate::gunzip(bytes).expect("the file inflates").members.len()),
        }
    } else if file.ends_with(".bz2") {
        Format {
            lens: "bzip2",
            decode: bunzip,
            check: |made| u64::from(trex::bzip2::crc32(made)),
            pieces: |bytes| {
                let decoded = trex::bzip2::decode(bytes).expect("the file decodes");
                format!("{} streams, {} blocks of {} bytes at most", decoded.streams, decoded.blocks.len(), decoded.block_size)
            },
        }
    } else if file.ends_with(".xz") {
        Format {
            lens: "xz",
            decode: unxz,
            check: |made| trex::xz::crc64(made),
            pieces: |bytes| {
                let decoded = trex::xz::decode(bytes).expect("the file decodes");
                format!("{} streams, {} blocks", decoded.streams, decoded.blocks.len())
            },
        }
    } else {
        panic!("{file}: no .gz, .bz2 or .xz extension to read the format from")
    }
}

/// An arm: its label, and what it runs.
type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);

fn main() {
    let usage = "usage: TREX_ROUND=<round> what_the_compressed_lenses_spend <file>";
    let file = std::env::args().nth(1).expect(usage);
    let given = std::env::var("TREX_ROUND").expect(usage);
    let round: usize = given.parse().unwrap_or_else(|why| panic!("TREX_ROUND is a count, not {given:?}: {why}"));
    let bytes = std::fs::read(&file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
    let format = format_of(&file);
    let lens = trex::lens::parse(format.lens).expect("the lens parses");
    let made = (format.decode)(&bytes);
    let reading = trex::lens::read(&bytes, &lens).expect("the lens reads");
    assert_eq!(&*reading.bytes, &made[..], "{file}: the lens's bytes are the decoder's");
    let arms: [Arm<'_>; 5] = [
        ("lens", Box::new(|| drop(black_box(trex::lens::read(&bytes, &lens).expect("the lens reads"))))),
        ("decode", Box::new(|| drop(black_box((format.decode)(&bytes))))),
        ("crc", Box::new(|| {
            black_box((format.check)(&made));
        })),
        ("copy", Box::new(|| drop(black_box(made.clone())))),
        ("cut", Box::new(|| drop(black_box(trex::lattice::whole_lex(&made))))),
    ];
    for k in 0..arms.len() {
        let (label, arm) = &arms[(round + k) % arms.len()];
        let clock = Instant::now();
        arm();
        println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
    }
    println!("{file}\t{}\tsource {} B\tmade {} B\t{}", format.lens, bytes.len(), made.len(), (format.pieces)(&bytes));
}
