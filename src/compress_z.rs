//! compress, the .Z format as ncompress writes it: a two-byte magic, a flags
//! byte with the largest code width and the block mode bit, then LZW codes
//! to the end of the data, read through [`crate::lzw::decode_compress`]; or
//! read as far as the first bytes they make, a head, and read on from there,
//! none of them twice, where the rest is wanted.

use crate::inflate::Inflated;
use crate::spill::ReadError;

const MAGIC: [u8; 2] = [0x1F, 0x9D];

/// Whether `bytes` open a compress stream: the magic and a flags byte with a
/// width from 9 to 16 and no reserved bit set.
#[must_use]
pub fn is_compress(bytes: &[u8]) -> bool {
    bytes.starts_with(&MAGIC) && bytes.get(2).is_some_and(|&f| (9..=16).contains(&(f & 0x1F)) && f & 0x60 == 0)
}

/// A compress stream as read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decoded {
    pub out: Inflated,
    /// The largest code width, 9 to 16.
    pub max_bits: u32,
    /// Whether a code of 256 clears the table.
    pub block_mode: bool,
    /// How many codes the stream held.
    pub codes: usize,
}

/// The bytes the compress stream `data` holds, which runs to the end of the
/// data.
///
/// # Errors
///
/// [`ReadError::Refused`] where the system refuses memory for the bytes or
/// the entries. [`ReadError::Invalid`] for no magic at the start, a flags
/// byte with a width outside 9 to 16 or a reserved bit set, and what the
/// codes refuse.
pub fn decode(data: &[u8]) -> Result<Decoded, ReadError> {
    let (max_bits, block_mode, entries) = header(data)?;
    let before = entries.len();
    let codes = crate::lzw::decode_compress_after(&data[3..], max_bits, block_mode, entries)?;
    Ok(decoded(data, codes, before, max_bits, block_mode))
}

/// The largest code width and the block mode the header of the compress
/// stream `data` gives, and the entries the codes' go after: the header's
/// one, its three bytes making none.
///
/// # Errors
///
/// [`ReadError::Invalid`] for no magic at the start and a flags byte with a
/// reserved bit set.
fn header(data: &[u8]) -> Result<(u32, bool, Vec<u32>), ReadError> {
    let Some(&[a, b, flags]) = data.get(..3).and_then(|h| h.first_chunk::<3>()) else {
        return Err(ReadError::Invalid(format!("a compress header of {} bytes, under 3", data.len())));
    };
    if [a, b] != MAGIC {
        return Err(ReadError::Invalid("no compress magic at byte 0".to_string()));
    }
    if flags & 0x60 != 0 {
        return Err(ReadError::Invalid(format!("a flags byte of {flags:#04x} with a reserved bit set")));
    }
    // The header's entry goes first and the codes' entries are written
    // after it into the same vector.
    let mut header = Inflated::default();
    header.advance(0, 24);
    Ok((u32::from(flags & 0x1F), flags & 0x80 != 0, header.symbols))
}

/// The stream `data` as read, from what its codes made after the `before`
/// entries the header gave: the bits the codes left at the end recorded as an
/// entry that makes no bytes.
fn decoded(data: &[u8], codes: crate::lzw::Decoded, before: usize, max_bits: u32, block_mode: bool) -> Decoded {
    let count = codes.codes.len() - before;
    let mut out = Inflated { bytes: codes.bytes, symbols: codes.codes, consumed: data.len() };
    out.advance(0, (data.len() - 3) * 8 - codes.bits);
    Decoded { out, max_bits, block_mode, codes: count }
}

/// The head of a compress stream as [`decode_head`] reads it, and where the
/// decode of the rest resumes.
#[derive(Debug)]
pub(crate) struct Head {
    /// How many bytes the head was asked for.
    want: usize,
    max_bits: u32,
    block_mode: bool,
    codes: crate::lzw::CompressHead,
}

impl Head {
    /// The first bytes the stream holds, as many as the head was asked for or
    /// all of them where it holds fewer.
    pub(crate) fn head(&self) -> &[u8] {
        let bytes = self.codes.bytes();
        &bytes[..bytes.len().min(self.want)]
    }
}

/// The first `want` bytes of what the compress stream `data` holds, or all of
/// them where it holds fewer, and where the decode of the rest resumes: its
/// codes read as [`decode`] reads them, and no further than the code that
/// makes the byte at `want`.
///
/// # Errors
///
/// What [`decode`] refuses of the header and of the codes the head reads,
/// naming the same bit; or the memory for the bytes, which the system
/// refused.
pub(crate) fn decode_head(data: &[u8], want: usize) -> Result<Head, ReadError> {
    let (max_bits, block_mode, entries) = header(data)?;
    let codes = crate::lzw::decode_compress_head(&data[3..], max_bits, block_mode, entries, want)?;
    Ok(Head { want, max_bits, block_mode, codes })
}

/// What [`decode`] gives for the compress stream `data`, from the `head`
/// [`decode_head`] read of it: its codes read on from where the head stopped,
/// none of them twice, the bytes and the entries the head made kept.
///
/// # Errors
///
/// What [`decode`] refuses of the codes after the head, naming the same bit;
/// or the memory the system refused, as [`decode`] says it.
pub(crate) fn decode_rest(data: &[u8], head: Head) -> Result<Decoded, ReadError> {
    let Head { max_bits, block_mode, codes, .. } = head;
    let before = codes.before();
    let codes = crate::lzw::decode_compress_rest(&data[3..], max_bits, block_mode, codes)?;
    Ok(decoded(data, codes, before, max_bits, block_mode))
}

#[cfg(test)]
pub(crate) mod build {
    //! A compress coder for tests, the mirror of the decoder: codes written
    //! low bit first, padded to groups of eight codes where the width grows
    //! and where the table is cleared, as ncompress writes them.

    use std::collections::HashMap;

    /// `bytes` as compress writes them under `max_bits` and `block_mode`:
    /// the groups of eight codes counted from the last padding, and a width
    /// of nine growing to ten as compress's did.
    pub(crate) fn compress(bytes: &[u8], max_bits: u32, block_mode: bool) -> Vec<u8> {
        let mut out = vec![0x1F, 0x9D, max_bits as u8 | if block_mode { 0x80 } else { 0 }];
        let mut bits: Vec<bool> = Vec::new();
        let max_bits = max_bits.max(10);
        let max_max = 1usize << max_bits;
        let (mut width, mut free) = (9u32, if block_mode { 257 } else { 256 });
        let mut mark = 0usize;
        let mut dict: HashMap<(usize, u8), usize> = HashMap::new();
        let put = |bits: &mut Vec<bool>, code: usize, width: u32| {
            for i in 0..width {
                bits.push((code >> i) & 1 == 1);
            }
        };
        let pad = |bits: &mut Vec<bool>, mark: &mut usize, width: u32| {
            let group = width as usize * 8;
            let rem = (bits.len() - *mark) % group;
            if rem != 0 {
                bits.resize(bits.len() + group - rem, false);
            }
            *mark = bits.len();
        };
        let mut current: Option<usize> = None;
        for &b in bytes {
            let Some(c) = current else {
                current = Some(usize::from(b));
                continue;
            };
            if let Some(&code) = dict.get(&(c, b)) {
                current = Some(code);
                continue;
            }
            put(&mut bits, c, width);
            if free < max_max {
                dict.insert((c, b), free);
                free += 1;
                if free > (1usize << width) && width < max_bits {
                    pad(&mut bits, &mut mark, width);
                    width += 1;
                }
            } else if block_mode {
                put(&mut bits, 256, width);
                pad(&mut bits, &mut mark, width);
                dict.clear();
                free = 257;
                width = 9;
            }
            current = Some(usize::from(b));
        }
        if let Some(c) = current {
            put(&mut bits, c, width);
        }
        for chunk in bits.chunks(8) {
            out.push(chunk.iter().enumerate().fold(0u8, |acc, (i, &bit)| acc | (u8::from(bit) << i)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::build::compress;
    use super::*;

    /// What a decode made, on one line: the bytes and the entries, each
    /// counted and with its SHA-256, the bytes read, the largest width, the
    /// mode and the codes.
    fn what_was_made(made: &Decoded) -> String {
        let entries: Vec<u8> = made.out.symbols.iter().flat_map(|s| s.to_le_bytes()).collect();
        format!(
            "{} bytes {}\t{} entries {}\tread {}\twidth {}\tblock mode {}\tcodes {}",
            made.out.bytes.len(),
            crate::oracle::sha256_hex(&made.out.bytes),
            made.out.symbols.len(),
            crate::oracle::sha256_hex(&entries),
            made.out.consumed,
            made.max_bits,
            made.block_mode,
            made.codes
        )
    }

    #[test]
    fn streams_round_trip_through_every_width_and_both_modes() {
        let text: Vec<u8> = (0..60_000u32).map(|i| b"the quick brown fox jumps over the lazy dog "[(i * 7 % 44) as usize] ^ ((i / 997) as u8 & 3)).collect();
        for (max_bits, block_mode) in [(9, true), (9, false), (10, true), (12, true), (12, false), (13, true), (16, true), (16, false)] {
            let coded = compress(&text, max_bits, block_mode);
            assert!(is_compress(&coded));
            let decoded = decode(&coded).unwrap_or_else(|e| panic!("{max_bits} bits, block {block_mode}: {e}"));
            assert_eq!(decoded.out.bytes, text, "{max_bits} bits, block {block_mode}");
            assert_eq!((decoded.max_bits, decoded.block_mode, decoded.out.consumed), (max_bits, block_mode, coded.len()));
            assert_eq!(decoded.out.symbols.iter().map(|s| (s >> 16) as usize).sum::<usize>(), coded.len() * 8, "the bits add up");
            assert_eq!(decoded.out.symbols.iter().map(|s| (s & 0xFFFF) as usize).sum::<usize>(), text.len(), "the bytes add up");
        }
        let short = decode(&compress(b"abc", 12, true)).expect("decodes");
        assert_eq!((short.out.bytes.as_slice(), short.codes), (&b"abc"[..], 3));
        assert_eq!(decode(&compress(b"", 12, true)).expect("decodes").out.bytes, b"");
    }

    /// Every compress file the corpus holds, and every variant the oracle
    /// writes, decodes to what unlzw3 gives.
    #[test]
    fn every_corpus_compress_stream_decodes_as_the_oracle_decodes_it() {
        let mut checked = 0;
        for source in ["compress-written", "file-type"] {
            for dump in crate::oracle::dumps_of(source, |format| format == "compress") {
                let data = dump.data();
                let name = format!("{source}/{}", dump.name);
                match decode(&data) {
                    Ok(decoded) => {
                        let Some((n, sha)) = &dump.bytes else {
                            panic!("{name}: read to {} bytes where the oracle refuses it: {:?}", decoded.out.bytes.len(), dump.error);
                        };
                        assert_eq!((decoded.out.bytes.len(), &crate::oracle::sha256_hex(&decoded.out.bytes)), (*n, sha), "{name}");
                    }
                    Err(why) => assert!(dump.bytes.is_none(), "{name}: {why}"),
                }
                checked += 1;
            }
        }
        assert!(checked >= 20, "{checked} files checked");
    }

    #[test]
    fn the_header_and_the_codes_are_checked() {
        // The words of a refusal for what the bytes are, which no memory
        // refused is taken for.
        let words = |error: ReadError| match error {
            ReadError::Invalid(words) => words,
            refused => panic!("refused for memory where the bytes' words were due: {refused}"),
        };
        assert_eq!(words(decode(b"\x1f\x9d").expect_err("short")), "a compress header of 2 bytes, under 3");
        assert_eq!(words(decode(b"plain").expect_err("magic")), "no compress magic at byte 0");
        assert_eq!(words(decode(b"\x1f\x9d\xb0\x00").expect_err("reserved")), "a flags byte of 0xb0 with a reserved bit set");
        assert_eq!(words(decode(b"\x1f\x9d\x88\x00\x00").expect_err("width")), "a largest code width of 8, outside 9 to 16");
        assert!(!is_compress(b"\x1f\x9d\x88"));
        // A first code of 300 in nine bits, then a code the table lacks, then
        // one byte, which is not a whole code.
        assert!(words(decode(&[0x1F, 0x9D, 0x8C, 0x2C, 0x01]).expect_err("first")).contains("a first code of 300"));
        let mut bad = compress(b"ab", 12, true);
        bad.truncate(3);
        bad.extend_from_slice(&[b'a', 0x80, 0x0F]);
        assert!(words(decode(&bad).expect_err("table")).contains("where the table has"));
        assert_eq!(words(decode(&[0x1F, 0x9D, 0x8C, 0x61]).expect_err("partial")), "the data ends in the middle of a code at bit 0");
    }

    #[test]
    fn bytes_the_system_refuses_memory_for_are_refused_for_memory() {
        // A megabyte of prose-like bytes, whose decode makes room for three
        // times the data and grows as the codes make more. Under a ceiling
        // over vectors of eight bytes past the data, the bytes' room is the
        // first vector to ask past it, and the decode is refused for memory
        // in the system's words; without the ceiling, the bytes decode.
        let made: Vec<u8> = (0..1u32 << 20).map(|k| b"the quick brown fox "[(k % 20) as usize]).collect();
        let coded = compress(&made, 16, true);
        let ceiling = crate::spill::Ceiling::vectors(coded.len() + 8);
        let refused = decode(&coded);
        drop(ceiling);
        match refused {
            Ok(decoded) => panic!("{} bytes made past the ceiling", decoded.out.bytes.len()),
            Err(why) => {
                assert_eq!(why.kind(), crate::spill::ReadErrorKind::Memory, "{why}");
                let words = why.to_string();
                assert!(words.starts_with("the system refused ") && words.ends_with(" bytes of memory"), "{words}");
            }
        }
        match decode(&coded) {
            Ok(decoded) => assert!(decoded.out.bytes == made, "the bytes decode once the ceiling is gone"),
            Err(why) => panic!("{why}"),
        }
    }

    /// A stream's head is its first bytes for every count asked, and the rest
    /// read on from each head gives what the whole decode gives: the bytes,
    /// the entries, the bytes read and the codes, under widths that grow and
    /// tables that fill and clear, in both modes, and where a stream makes
    /// fewer bytes than its head asks.
    #[test]
    fn a_stream_s_head_is_its_first_bytes_and_its_rest_the_whole_decode() {
        let text: Vec<u8> = (0..60_000u32).map(|i| b"the quick brown fox jumps over the lazy dog "[(i * 7 % 44) as usize] ^ ((i / 997) as u8 & 3)).collect();
        for (max_bits, block_mode) in [(9, true), (9, false), (12, true), (16, true), (16, false)] {
            let coded = compress(&text, max_bits, block_mode);
            let whole = decode(&coded).expect("decodes");
            let wants = (0..=600).chain((601..text.len()).step_by(997)).chain([text.len() - 1, text.len(), text.len() + 1, usize::MAX]);
            for want in wants {
                let head = decode_head(&coded, want).unwrap_or_else(|e| panic!("{max_bits} bits, block {block_mode}, a head of {want}: {e}"));
                assert!(head.head() == &text[..want.min(text.len())], "{max_bits} bits, block {block_mode}: the head of {want}");
                let rest = decode_rest(&coded, head).unwrap_or_else(|e| panic!("{max_bits} bits, block {block_mode}, the rest after {want}: {e}"));
                assert!(rest == whole, "{max_bits} bits, block {block_mode}: the rest after a head of {want}");
            }
        }
        let empty = compress(b"", 12, true);
        let head = decode_head(&empty, 512).expect("a head of nothing");
        assert!(head.head().is_empty());
        assert_eq!(decode_rest(&empty, head).expect("nothing more"), decode(&empty).expect("decodes"));
    }

    /// A stream read on from its heads makes what its whole decode makes, a
    /// short one Miri runs: a head of no bytes, of one, of some inside a
    /// string, of the whole and past it.
    #[test]
    fn a_short_stream_read_on_from_its_heads_is_the_whole_decode() {
        let text: Vec<u8> = (0..700u32).map(|i| b"abracadabra, a cadaver "[(i * 5 % 23) as usize]).collect();
        let coded = compress(&text, 9, true);
        let whole = decode(&coded).expect("decodes");
        for want in [0, 1, 2, 33, 512, text.len(), text.len() + 1] {
            let head = decode_head(&coded, want).expect("a head");
            assert_eq!(head.head(), &text[..want.min(text.len())], "a head of {want}");
            assert_eq!(decode_rest(&coded, head).expect("the rest"), whole, "the rest after a head of {want}");
        }
    }

    /// An error inside a stream's head is the whole decode's, met in the head
    /// and naming the same bit; one past it is met in the rest, naming the bit
    /// the whole decode names, and the head, which reads no further than the
    /// code that makes its last byte, reads without it.
    #[test]
    fn a_head_meets_the_errors_inside_it_and_its_rest_those_past_it() {
        const HEAD: usize = 512;
        let text: Vec<u8> = (0..20_000u32).map(|i| b"plain words, then a few more of them\n"[(i % 37) as usize] ^ ((i / 1999) as u8 & 1)).collect();
        let coded = compress(&text, 12, true);
        // Three bytes of ones from `at` on: the first place from `from` on
        // where they make a code the stream refuses.
        let broken_from = |from: usize| {
            (from..coded.len() - 3)
                .map(|at| {
                    let mut broken = coded.clone();
                    broken[at..at + 3].fill(0xFF);
                    broken
                })
                .find(|broken| decode(broken).is_err())
                .expect("a code the stream refuses")
        };
        let early = broken_from(4);
        let whole = decode(&early).expect_err("refused");
        assert_eq!(decode_head(&early, HEAD).expect_err("refused in the head"), whole);
        let late = broken_from(coded.len() / 2);
        let whole = decode(&late).expect_err("refused");
        let head = decode_head(&late, HEAD).expect("a head before the break");
        assert_eq!(head.head(), &text[..HEAD]);
        assert_eq!(decode_rest(&late, head).expect_err("refused in the rest"), whole);
        // Cut inside a code past the head: the rest ends where the whole
        // decode ends.
        let cut = &coded[..coded.len() / 2 + 1];
        let head = decode_head(cut, HEAD).expect("a head before the cut");
        assert_eq!(decode_rest(cut, head), decode(cut));
    }

    /// One round of where a compress decode spends its time over the file
    /// `TREX_COMPRESS_FIXTURE` names, for a runner that calls it once a round
    /// and reads the box's load around each call: the decode, and a copy of
    /// the bytes it makes as the control, in an order the round `TREX_ROUND`
    /// names rotates. Each arm prints its milliseconds. In round 0 a line
    /// before them gives what the decode made, which a second decode has to
    /// make again. With `TREX_PROFILE_ARM` naming an arm, that arm alone runs
    /// `TREX_PROFILE_TIMES` times (20 when unset), for a profiler to sample.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_COMPRESS_FIXTURE and TREX_ROUND"]
    fn where_a_decode_spends_its_time() {
        let path = std::env::var("TREX_COMPRESS_FIXTURE").expect("TREX_COMPRESS_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let profile = match std::env::var("TREX_PROFILE_ARM") {
            Ok(label) => Some(label),
            Err(std::env::VarError::NotPresent) => None,
            Err(e) => panic!("TREX_PROFILE_ARM: {e}"),
        };
        let times: usize = match std::env::var("TREX_PROFILE_TIMES") {
            Ok(t) => t.parse().expect("TREX_PROFILE_TIMES is a count"),
            Err(std::env::VarError::NotPresent) => 20,
            Err(e) => panic!("TREX_PROFILE_TIMES: {e}"),
        };
        let data = std::fs::read(&path).expect("the fixture reads");
        let made = decode(&data).expect("decodes");
        if round == 0 {
            assert_eq!(decode(&data).expect("decodes"), made, "a second decode makes the same");
            println!("made\t{}", what_was_made(&made));
        }
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 2] = [
            ("decode", Box::new(|| drop(std::hint::black_box(decode(&data).expect("decodes"))))),
            ("copy", Box::new(|| drop(std::hint::black_box(made.out.bytes.clone())))),
        ];
        if let Some(label) = profile {
            let (_, arm) = arms.iter().find(|(l, _)| *l == label).expect("TREX_PROFILE_ARM names an arm");
            for _ in 0..times {
                arm();
            }
            return;
        }
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// One round of what a walk costs over the compress file
    /// `TREX_WALK_FIXTURE` names, for a runner that calls it once a round:
    /// [`crate::archive::open`], as a walk asks whether the file is a
    /// container and opens it where it is; the file read through the
    /// `compress` lens, as the reading of a file the walk hands on reads it;
    /// the two one after the other, the read where the file opens as no
    /// container, as a walk and its reading take them; and a copy of the
    /// file's bytes as the control, in an order the round `TREX_ROUND` names
    /// rotates. Each arm prints its milliseconds. In round 0 a line before
    /// them gives what the walk found, which every arm has to find alike.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_WALK_FIXTURE and TREX_ROUND"]
    fn where_a_walk_spends_its_time() {
        let path = std::env::var("TREX_WALK_FIXTURE").expect("TREX_WALK_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let data = std::fs::read(&path).expect("the fixture reads");
        let lens = crate::lens::parse("compress").expect("a lens");
        let opened = crate::archive::open(&data);
        if round == 0 {
            let found = match &opened {
                None => "no container".to_string(),
                Some(Ok(container)) => {
                    let members: Vec<String> = container.members.iter().map(|m| format!("{} {}", m.path, crate::oracle::sha256_hex(&m.bytes))).collect();
                    format!("{} of {} members: {}", container.kind, members.len(), members.join(", "))
                }
                Some(Err(why)) => format!("refused: {why}"),
            };
            let read = crate::lens::read(&data, &lens).expect("reads");
            println!("made\t{found}\tthe lens's bytes {}", crate::oracle::sha256_hex(&read.bytes[..]));
        }
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 4] = [
            ("open", Box::new(|| drop(std::hint::black_box(crate::archive::open(&data))))),
            ("lens", Box::new(|| drop(std::hint::black_box(crate::lens::read(&data, &lens).expect("reads"))))),
            ("open and lens", Box::new(|| {
                if std::hint::black_box(crate::archive::open(&data)).is_none() {
                    drop(std::hint::black_box(crate::lens::read(&data, &lens).expect("reads")));
                }
            })),
            ("copy", Box::new(|| drop(std::hint::black_box(data.clone())))),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// What a decode gives for the file `TREX_COMPRESS_FIXTURE` names where
    /// the file is cut short and where one of its bytes is changed, both in
    /// memory, at `TREX_CUTS` evenly spaced places (30 when unset) and at the
    /// file's first and last bytes. One line a place and kind: the error, or
    /// what the decode made where it reads. Two builds that print the same
    /// lines refuse the same streams with the same words.
    #[test]
    #[ignore = "the errors of a fixture named by TREX_COMPRESS_FIXTURE, cut short and changed"]
    fn what_a_cut_stream_is_refused_with() {
        let path = std::env::var("TREX_COMPRESS_FIXTURE").expect("TREX_COMPRESS_FIXTURE names the file to cut");
        let cuts: usize = match std::env::var("TREX_CUTS") {
            Ok(n) => n.parse().expect("TREX_CUTS is a count"),
            Err(std::env::VarError::NotPresent) => 30,
            Err(e) => panic!("TREX_CUTS: {e}"),
        };
        let mut data = std::fs::read(&path).expect("the fixture reads");
        let len = data.len();
        let mut places: Vec<usize> = (1..=cuts).map(|k| len * k / (cuts + 1)).collect();
        places.extend([0, 1, 2, 3, 4, len.saturating_sub(2), len.saturating_sub(1)]);
        places.retain(|&p| p < len);
        places.sort_unstable();
        places.dedup();
        let line = |kind: &str, place: usize, read: Result<Decoded, ReadError>| match read {
            Ok(made) => println!("{kind}\t{place}\tmade\t{}", what_was_made(&made)),
            Err(why) => println!("{kind}\t{place}\trefused\t{why}"),
        };
        for &place in &places {
            line("cut", place, decode(&data[..place]));
        }
        for &place in &places {
            data[place] ^= 0x55;
            line("changed", place, decode(&data));
            data[place] ^= 0x55;
        }
    }
}
