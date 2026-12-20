//! How much memory storing the memory reading's pair counts would take, for
//! every 2 KB chunk of a real file and every run of chunks above them, against
//! counting the pairs again from the file each time a part of it is asked for.
//!
//! The memory reading counts, at each distance d = 1, 2, 4, ... up to a
//! quarter of the units, how often each pair of units d apart occurs. An
//! input's lattice that stored these counts would store, for each 2 KB chunk
//! (or each supertoken with the bytes before it) and for each run of chunks
//! its pyramid joins above them, the counts of the pairs inside it at every
//! distance shorter than it: as a list of the pairs found, 8 bytes a pair,
//! where it has at most `LIST_MOST` different pairs, and as a table of all
//! 256 x 256 counts, 8 bytes a count, where it has more. For each file named,
//! at 64 KB, 1 MB and 8 MB taken from the file's start and from its end, over
//! its bytes and over its significant tokens' kinds, a line gives:
//! - the units, the chunks, and the chunks and runs of chunks together;
//! - the bytes the counts would take, stored as lists and tables as above;
//! - the bytes they would take stored only for runs of `TABLES_FROM` bytes of
//!   input or more, as tables, every shorter part counted when asked for;
//! - the bytes a copy of the first and last d units of each chunk and run
//!   takes at every distance, which joining two counts needs;
//! - the bytes a fluctuation reading takes, stored for each chunk and run;
//! - the bytes the units themselves take stored: none for bytes, which are the
//!   file itself, and a byte for the kind and eight for the value of each
//!   significant token;
//! - the milliseconds this program took to find how many different pairs each
//!   chunk and run has;
//! - the milliseconds counting every distance's pairs over the whole part
//!   takes on one core, which is what reading a part's pair counts costs when
//!   nothing is stored, and that per megabyte;
//! - the milliseconds the fluctuation of the whole part takes in one pass,
//!   which is what reading a part's fluctuation costs when nothing is stored,
//!   and that per megabyte;
//! - the milliseconds the memory reading of the whole part takes today, its
//!   distances counted on all cores.
//!
//! Tab-separated lines under a header line; the end of each file is noted on
//! standard error.
//!
//!     cargo run --release --example what_storing_the_pair_counts_costs -- <file>...

use std::time::Instant;

use trex::dependence::{Fluctuation, information_at, token_units};
use trex::lattice::CHUNK;
use trex::token::Token;

/// The most different pairs a part's counts are stored as a list for; with
/// more, they are stored as a table.
const LIST_MOST: usize = 8192;

/// The bytes one pair takes in a list: its two values and its count.
const LIST_ENTRY: usize = 8;

/// The bytes a table of all 256 x 256 counts takes, 8 bytes a count.
const TABLE: usize = 256 * 256 * 8;

/// The fewest bytes of input a run of chunks covers to have its counts stored
/// in the second way.
const TABLES_FROM: usize = 1 << 20;

/// The sizes taken from each file's start and from its end.
const SIZES: [usize; 3] = [64 << 10, 1 << 20, 8 << 20];

/// The distances the memory reading counts over `units` units: 1, 2, 4, ...
/// up to a quarter of them.
fn distances(units: usize) -> Vec<usize> {
    std::iter::successors(Some(1usize), |&d| d.checked_mul(2)).take_while(|&d| d.saturating_mul(4) <= units).collect()
}

/// A chunk or a run of chunks: the units in it and the bytes of input it
/// covers.
#[derive(Clone, Copy)]
struct Part {
    from: usize,
    to: usize,
    bytes: usize,
}

/// The chunks and the runs of chunks above them, as a lattice's pyramid
/// joins them: each level joins the parts of the level below two by two, an
/// odd last part going up alone.
fn pyramid(chunks: Vec<Part>) -> Vec<Vec<Part>> {
    let mut levels = vec![chunks];
    while levels[levels.len() - 1].len() > 1 {
        let above: Vec<Part> = levels[levels.len() - 1]
            .chunks(2)
            .map(|pair| Part { from: pair[0].from, to: pair[pair.len() - 1].to, bytes: pair.iter().map(|part| part.bytes).sum() })
            .collect();
        levels.push(above);
    }
    levels
}

/// The bytes storing the counts would take at the distances the whole reading
/// counts.
#[derive(Default)]
struct Stored {
    parts: usize,
    lists: usize,
    tables_from: usize,
    copies: usize,
    ms: f64,
}

/// The bytes storing the counts of each part of `levels`, a pyramid over
/// `units`, would take in each of the two ways.
fn stored(units: &[u8], levels: &[Vec<Part>]) -> Stored {
    let all = distances(units.len());
    // Each pair's place has the number of the count it was last found in, so
    // no table is cleared between counts.
    let mut found = vec![0u32; 1 << 16];
    let mut count = 0u32;
    let mut out = Stored::default();
    let clock = Instant::now();
    for level in levels {
        for part in level {
            out.parts += 1;
            let span = &units[part.from..part.to];
            for &d in &all {
                out.copies += 2 * d.min(span.len());
                if span.len() <= d {
                    continue;
                }
                count += 1;
                let mut different = 0usize;
                for (&a, &b) in span.iter().zip(&span[d..]) {
                    let place = usize::from(a) << 8 | usize::from(b);
                    if found[place] != count {
                        found[place] = count;
                        different += 1;
                    }
                }
                out.lists += if different <= LIST_MOST { different * LIST_ENTRY } else { TABLE };
                if part.bytes >= TABLES_FROM {
                    out.tables_from += TABLE;
                }
            }
        }
    }
    out.ms = clock.elapsed().as_secs_f64() * 1e3;
    out
}

/// The milliseconds counting the pairs of `units` at every distance the
/// reading counts takes, one distance after another on this core.
fn recount_ms(units: &[u8]) -> f64 {
    let clock = Instant::now();
    let mut bits = 0.0;
    for d in distances(units.len()) {
        if let Some(read) = information_at(units, d) {
            bits += read;
        }
    }
    std::hint::black_box(bits);
    clock.elapsed().as_secs_f64() * 1e3
}

/// The milliseconds the one-pass fluctuation of `values` takes.
fn fluctuation_ms(values: &[i64]) -> f64 {
    let clock = Instant::now();
    let read = Fluctuation::of_values(0, values);
    std::hint::black_box(&read);
    clock.elapsed().as_secs_f64() * 1e3
}

/// The parts over a piece of `len` bytes for one kind of unit: `starts` has
/// where each unit starts, in order, and `spans` the byte spans of the parts.
fn parts(starts: &[usize], spans: impl Iterator<Item = (usize, usize)>) -> Vec<Part> {
    spans
        .map(|(start, end)| Part { from: starts.partition_point(|&s| s < start), to: starts.partition_point(|&s| s < end), bytes: end - start })
        .collect()
}

/// One kind of unit of a piece of a file: the units, their values, the bytes
/// the units take stored, and the milliseconds today's reading of the piece
/// took.
struct Units<'a> {
    unit: &'a str,
    units: &'a [u8],
    values: &'a [i64],
    stored: usize,
    read_ms: f64,
}

/// One line: the piece, what the parts are, the kind of unit, and what each
/// way of storing takes.
fn line(name: &str, from: &str, size: usize, per: &str, of: &Units<'_>, levels: &[Vec<Part>]) {
    let counts = stored(of.units, levels);
    let fluctuation = counts.parts * std::mem::size_of::<Fluctuation>();
    let recount = recount_ms(of.units);
    let fluctuation_read = fluctuation_ms(of.values);
    let per_byte = |bytes: usize| bytes as f64 / size as f64;
    let per_mb = |ms: f64| ms / (size as f64 / f64::from(1u32 << 20));
    println!(
        "{name}\t{from}\t{size}\t{per}\t{}\t{}\t{}\t{}\t{}\t{:.2}\t{}\t{:.2}\t{}\t{:.2}\t{}\t{:.2}\t{}\t{:.2}\t{:.1}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.1}",
        of.unit,
        of.units.len(),
        levels[0].len(),
        counts.parts,
        counts.lists,
        per_byte(counts.lists),
        counts.tables_from,
        per_byte(counts.tables_from),
        counts.copies,
        per_byte(counts.copies),
        fluctuation,
        per_byte(fluctuation),
        of.stored,
        per_byte(of.stored),
        counts.ms,
        recount,
        per_mb(recount),
        fluctuation_read,
        per_mb(fluctuation_read),
        of.read_ms,
    );
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    assert!(!files.is_empty(), "usage: what_storing_the_pair_counts_costs <file>...");
    println!(
        "file\tfrom\tbytes\tper\tunit\tunits\tchunks\tparts\tlists_bytes\tlists_per_byte\ttables_from_1mb_bytes\ttables_from_1mb_per_byte\tcopies_bytes\tcopies_per_byte\tfluctuation_bytes\tfluctuation_per_byte\tunits_bytes\tunits_per_byte\tcount_ms\trecount_ms\trecount_ms_per_mb\tfluctuation_ms\tfluctuation_ms_per_mb\tread_ms"
    );
    for path in &files {
        let whole = std::fs::read(path).unwrap_or_else(|err| panic!("{path}: {err}"));
        let name = std::path::Path::new(path).file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
        for size in SIZES.into_iter().filter(|&size| size <= whole.len()) {
            for (from, at) in [("start", 0), ("end", whole.len() - size)] {
                let bytes = &whole[at..at + size];
                let toks: Vec<Token> = trex::lexer::lex(bytes);
                let clock = Instant::now();
                let reading = trex::dependence::read(bytes, &toks);
                let read_ms = clock.elapsed().as_secs_f64() * 1e3;
                std::hint::black_box(&reading);
                let (kinds, values) = token_units(&toks, bytes);
                let byte_values = trex::dependence::byte_values(bytes);
                let byte_starts: Vec<usize> = (0..bytes.len()).collect();
                let token_starts: Vec<usize> = toks.iter().filter(|t| t.is_significant()).map(Token::start).collect();
                let chunks = || (0..bytes.len() / CHUNK).map(|k| (k * CHUNK, (k + 1) * CHUNK));
                let units = trex::supertoken::supertokens_from(&toks, bytes);
                let tiles = || trex::supertoken::tile_spans(&units, bytes.len());
                let of_bytes = Units { unit: "byte", units: bytes, values: &byte_values, stored: 0, read_ms };
                let token_bytes = kinds.len() * (1 + std::mem::size_of::<i64>());
                let of_tokens = Units { unit: "token", units: &kinds, values: &values, stored: token_bytes, read_ms };
                line(&name, from, size, "chunk", &of_bytes, &pyramid(parts(&byte_starts, chunks())));
                line(&name, from, size, "chunk", &of_tokens, &pyramid(parts(&token_starts, chunks())));
                line(&name, from, size, "supertoken", &of_bytes, &pyramid(parts(&byte_starts, tiles())));
                line(&name, from, size, "supertoken", &of_tokens, &pyramid(parts(&token_starts, tiles())));
            }
        }
        eprintln!("{name}: done");
    }
}
