//! What the `text` lens costs over a UTF-16 input against the pieces it is
//! built from, by arms in one binary over each file given, the pieces' text
//! checked equal to the one-pass decode before anything is timed. The lens
//! decodes as a lattice reading, its chunks across the cores, and its cut
//! takes the parallel lexer; this is the harness that measured the serial
//! lens against a decode in pieces and a cut across the cores before either
//! was built, and it still times both sides.
//!
//! - "lens text": `trex::lens::read` with the `text` lens: the decode, the
//!   standard cut and the map back to the input, what every operation through
//!   the lens costs.
//! - "text_of": `trex::encoding::text_of`, the lens's decode alone, which
//!   recognizes the encoding and decodes the input.
//! - "read_as": `trex::encoding::read_as`, the recognition alone.
//! - "decode_units": `trex::encoding::decode_units`, one plain decode of the
//!   whole input on one thread, the floor a serial decode has.
//! - "cut": `trex::lexer::lex` of the decoded text, the serial cut.
//! - "cut across cores": `trex::lattice::whole_lex` of the decoded text, the
//!   same tokens from the parallel lexer, checked equal to the serial cut
//!   before anything is timed.
//! - "units": `trex::supertoken::supertokens_from` over the serial cut's
//!   tokens, one pass.
//! - "standard lens on the text": `trex::lens::read` with the `standard` lens
//!   over the decoded text, the lens's cut as the lens runs it.
//! - "cut proposed": the cut across the cores and one pass of units, the cut
//!   as it was proposed before the lens took it.
//! - "split decode": the input decoded in as many pieces as there are cores,
//!   each piece's edge moved off a surrogate pair, each piece decoded by
//!   `decode_units` on its own thread with its length in bytes and in text, its
//!   unpaired surrogates, its control characters and whether it holds a letter
//!   read as it goes, the pieces then placed end to end: the decode as it was
//!   proposed, in pieces a core rather than the lattice's chunks.
//! - "text lens proposed": the split decode, then the cut proposed: the whole
//!   `text` lens as it was proposed.
//! - "reads as text": `trex::measured::decoded_reads_as_text` over the decoded
//!   text, called once, since it remembers an answer by the text's hash.
//!
//! Each row gives each arm's median over the rounds in milliseconds, then the
//! sizes.
//!
//! Usage: `what_a_split_text_lens_saves <rounds> <file>...`

use std::hint::black_box;
use std::time::Instant;

use trex::encoding::{Encoding, decode_units, read_as, text_of};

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

/// What one piece's decode reads as it goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Piece {
    bytes: usize,
    text: usize,
    unpaired: usize,
    controls: usize,
    letter: bool,
}

/// Whether the UTF-16 unit `unit` is a high surrogate, the first of a pair.
fn is_high(unit: u16) -> bool {
    (0xD800..0xDC00).contains(&unit)
}

fn is_low(unit: u16) -> bool {
    (0xDC00..0xE000).contains(&unit)
}

/// `units`, the input's bytes past its mark, decoded as `encoding` in `pieces`
/// pieces across threads, each piece's edge moved past a surrogate pair that
/// would be cut, with what each piece read.
fn split_decode(units: &[u8], encoding: Encoding, pieces: usize) -> (Vec<u8>, Vec<Piece>) {
    let unit_of = |at: usize| -> u16 {
        let pair = [units[at], units[at + 1]];
        if encoding == Encoding::Utf16Le { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) }
    };
    let whole_units = units.len() / 2;
    let mut edges = Vec::with_capacity(pieces + 1);
    edges.push(0usize);
    for k in 1..pieces {
        let mut edge = whole_units * k / pieces;
        // An edge between the two halves of a pair moves past the pair.
        if edge > 0 && edge < whole_units && is_high(unit_of((edge - 1) * 2)) && is_low(unit_of(edge * 2)) {
            edge += 1;
        }
        if edge > *edges.last().expect("an edge") {
            edges.push(edge);
        }
    }
    edges.push(whole_units);
    let ranges: Vec<(usize, usize)> = edges.windows(2).map(|w| (w[0] * 2, w[1] * 2)).collect();
    let decoded: Vec<(Vec<u8>, Piece)> = std::thread::scope(|scope| {
        let handles: Vec<_> = ranges
            .iter()
            .map(|&(lo, hi)| {
                scope.spawn(move || {
                    let raw = &units[lo..hi];
                    let text = decode_units(raw, encoding);
                    let mut unpaired = 0usize;
                    let mut k = 0;
                    while k + 1 < raw.len() {
                        let unit = unit_of(lo + k);
                        if is_high(unit) {
                            if k + 3 < raw.len() && is_low(unit_of(lo + k + 2)) {
                                k += 4;
                                continue;
                            }
                            unpaired += 1;
                        } else if is_low(unit) {
                            unpaired += 1;
                        }
                        k += 2;
                    }
                    let controls = text.iter().filter(|&&b| b < 0x20 && b != b'\t' && b != b'\n' && b != b'\r').count();
                    let letter = text.iter().any(u8::is_ascii_alphabetic);
                    let piece = Piece { bytes: raw.len(), text: text.len(), unpaired, controls, letter };
                    (text, piece)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("a piece decodes")).collect()
    });
    let total: usize = decoded.iter().map(|(text, _)| text.len()).sum();
    let mut out = Vec::with_capacity(total + units.len() % 2);
    let mut read = Vec::with_capacity(decoded.len());
    for (text, piece) in decoded {
        out.extend_from_slice(&text);
        read.push(piece);
    }
    (out, read)
}

fn main() {
    let usage = "usage: what_a_split_text_lens_saves <rounds> <file>...";
    let mut args = std::env::args().skip(1);
    let given = args.next().expect(usage);
    let rounds: usize = given.parse().unwrap_or_else(|why| panic!("rounds is a count, not {given:?}: {why}"));
    let files: Vec<String> = args.collect();
    assert!(!files.is_empty() && rounds > 0, "{usage}");
    let cores = std::thread::available_parallelism().map_or(8, std::num::NonZero::get);
    let text_lens = trex::lens::parse("text").expect("the text lens parses");
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let (encoding, mark) = read_as(&bytes);
        assert!(matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be), "{file}: read as {encoding:?}, not UTF-16");
        let units = &bytes[mark..];
        let plain = decode_units(units, encoding);
        let (split, pieces) = split_decode(units, encoding, cores);
        assert_eq!(split, plain, "{file}: the pieces placed end to end are the one-pass decode");
        assert_eq!(&*text_of(&bytes), &plain[..], "{file}: text_of decodes the same");
        let summed: usize = pieces.iter().map(|p| p.text).sum();
        assert_eq!(summed, plain.len(), "the pieces' text lengths sum to the text");
        let reading = trex::lens::read(&bytes, &text_lens).expect("the text lens reads");
        assert_eq!(&*reading.bytes, &plain[..], "{file}: the lens's bytes are the decode");
        let lens_ms = timed(rounds, || {
            black_box(trex::lens::read(&bytes, &text_lens).expect("the text lens reads"));
        });
        let text_of_ms = timed(rounds, || {
            black_box(text_of(&bytes));
        });
        let read_as_ms = timed(rounds, || {
            black_box(read_as(&bytes));
        });
        let decode_ms = timed(rounds, || {
            black_box(decode_units(units, encoding));
        });
        let cut_ms = timed(rounds, || {
            black_box(trex::lexer::lex(&plain));
        });
        let serial_cut = trex::lexer::lex(&plain);
        assert_eq!(trex::lattice::whole_lex(&plain), serial_cut, "{file}: the cut across the cores is the serial cut");
        let cores_cut_ms = timed(rounds, || {
            black_box(trex::lattice::whole_lex(&plain));
        });
        let units_ms = timed(rounds, || {
            black_box(trex::supertoken::supertokens_from(&serial_cut, &plain));
        });
        let standard_lens = trex::lens::parse("standard").expect("the standard lens parses");
        let standard_ms = timed(rounds, || {
            black_box(trex::lens::read(&plain, &standard_lens).expect("the standard lens reads"));
        });
        let proposed_cut_ms = timed(rounds, || {
            let tokens = trex::lattice::whole_lex(&plain);
            black_box(trex::supertoken::supertokens_from(&tokens, &plain));
        });
        let proposed_lens_ms = timed(rounds, || {
            let (text, read) = split_decode(units, encoding, cores);
            let tokens = trex::lattice::whole_lex(&text);
            black_box((trex::supertoken::supertokens_from(&tokens, &text), read));
        });
        let split_ms = timed(rounds, || {
            black_box(split_decode(units, encoding, cores));
        });
        let clock = Instant::now();
        let reads_as_text = trex::measured::decoded_reads_as_text(&plain);
        let detector_ms = clock.elapsed().as_secs_f64() * 1e3;
        let unpaired: usize = pieces.iter().map(|p| p.unpaired).sum();
        let controls: usize = pieces.iter().map(|p| p.controls).sum();
        println!(
            "{file}\t{encoding:?}, mark {mark}\tlens text {lens_ms:.3} ms\ttext_of {text_of_ms:.3} ms\tread_as {read_as_ms:.3} ms\tdecode_units {decode_ms:.3} ms\tcut {cut_ms:.3} ms\tcut across cores {cores_cut_ms:.3} ms\tunits {units_ms:.3} ms\tstandard lens on the text {standard_ms:.3} ms\tcut proposed {proposed_cut_ms:.3} ms\tsplit decode {split_ms:.3} ms over {} pieces\ttext lens proposed {proposed_lens_ms:.3} ms\treads as text {detector_ms:.3} ms once ({reads_as_text})\tsource {} B\ttext {} B\ttokens {}\tunpaired {unpaired}\tcontrols {controls}",
            pieces.len(),
            bytes.len(),
            plain.len(),
            serial_cut.len(),
        );
    }
}
