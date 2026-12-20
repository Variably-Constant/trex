//! lzip, as its format description lays it out: members in a row, each a
//! header of the magic, a version byte and a coded dictionary size, an LZMA
//! stream under lc 3, lp 0 and pb 2 that ends in its marker, and a trailer of
//! the CRC-32, the data size and, from version 1, the member size. The bytes
//! of every member, each checked against its trailer; bytes after the last
//! member that open no member are left for what they are, as lzip leaves
//! trailing data. Where the system refuses the memory for the bytes or the
//! records, a decode says so as [`ReadError::Refused`]. `head` reads only a
//! file's first bytes, and `rest` reads the rest of the file from where
//! `head` stopped.

use crate::inflate::Inflated;
use crate::lzma::{FirstByte, Lzma1, Properties, decode_lzma1};
use crate::spill::{Buffer, ReadError};

/// The properties every lzip member codes under.
const PROPERTIES: Properties = Properties { lc: 3, lp: 0, pb: 2 };

/// Whether `bytes` open a lzip member: the magic, a version of 0 or 1 and a
/// dictionary size byte that codes a size.
#[must_use]
pub fn is_lzip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"LZIP") && bytes.get(4).is_some_and(|&v| v <= 1) && bytes.get(5).is_some_and(|&c| dictionary(c).is_ok())
}

/// The dictionary size a member's sixth byte codes: two to the power of its
/// low five bits, less that power's sixteenth times its high three bits
/// where the power is over 4 KiB; a size under 4 KiB or over 512 MiB is
/// refused.
///
/// # Errors
///
/// A byte that codes a size outside 4 KiB to 512 MiB.
pub fn dictionary(byte: u8) -> Result<u32, String> {
    let bits = byte & 0x1F;
    if !(12..=29).contains(&bits) {
        return Err(format!("a dictionary size byte of {byte:#04x}, which codes a size outside 4 KiB to 512 MiB"));
    }
    let base = 1u32 << bits;
    Ok(if base > 4096 { base - (base / 16) * u32::from(byte >> 5) } else { base })
}

/// One member as read: where it is and what it made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The byte the member starts at.
    pub at: usize,
    /// How many bytes it takes, header and trailer included.
    pub len: usize,
    pub version: u8,
    pub dictionary: u32,
    /// How many bytes it made.
    pub made: usize,
}

/// A lzip file as read: the bytes of every member and the members.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decoded {
    pub out: Inflated,
    pub members: Vec<Member>,
}

/// The bytes the lzip members at the start of `data` decode to.
///
/// # Errors
///
/// [`ReadError::Invalid`] for no magic at the start, a version other than 0
/// or 1, a dictionary size the format does not allow, what the LZMA stream
/// refuses, a trailer cut short, or a CRC-32, a data size or a member size
/// the bytes do not match, each naming the member; [`ReadError::Refused`]
/// where the system refuses the memory for the bytes or the records.
pub fn decode(data: &[u8]) -> Result<Decoded, ReadError> {
    let mut decoded = Decoded::default();
    let mut at = 0usize;
    while data.get(at..at + 4) == Some(b"LZIP") || at == 0 {
        let ordinal = decoded.members.len() + 1;
        let (version, dictionary) = member_header(data, at, ordinal)?;
        let stream = decode_lzma1(&data[at + HEADER..], PROPERTIES, dictionary, None, FirstByte::Any)
            .map_err(|why| why.reworded(|words| format!("member {ordinal}: {words}")))?;
        let len = member_trailer(data, at, ordinal, version, stream.consumed, &stream.bytes)?;
        decoded.out.try_advance(0, HEADER * 8)?;
        crate::spill::grow(&mut decoded.out.symbols, stream.symbols.len(), false)?;
        decoded.out.symbols.extend_from_slice(&stream.symbols);
        decoded.out.try_advance(0, trailer_len(version) * 8)?;
        decoded.out.bytes.try_extend_from_slice(&stream.bytes)?;
        decoded.members.push(Member { at, len, version, dictionary, made: stream.bytes.len() });
        at += len;
    }
    decoded.out.consumed = at;
    Ok(decoded)
}

/// How many bytes a member's header takes: the magic, the version and the
/// dictionary size.
const HEADER: usize = 6;

/// How many bytes the trailer of a member of `version` takes: the CRC-32 and
/// the data size, and from version 1 the member size.
fn trailer_len(version: u8) -> usize {
    if version == 1 { 20 } else { 12 }
}

/// The version and the dictionary size the header of the `ordinal`th member,
/// at byte `at` of `data`, gives.
///
/// # Errors
///
/// [`ReadError::Invalid`] for a header cut short, no magic, a version other
/// than 0 or 1, or a dictionary size the format does not allow, as [`decode`]
/// says each.
fn member_header(data: &[u8], at: usize, ordinal: usize) -> Result<(u8, u32), ReadError> {
    let Some(header) = data.get(at..at + HEADER) else {
        return Err(ReadError::Invalid(format!("member {ordinal} at byte {at} is cut short in its header")));
    };
    if &header[..4] != b"LZIP" {
        return Err(ReadError::Invalid("no lzip magic at byte 0".to_string()));
    }
    let version = header[4];
    if version > 1 {
        return Err(ReadError::Invalid(format!("member {ordinal} has a version of {version}, where lzip defines 0 and 1")));
    }
    let dictionary = dictionary(header[5]).map_err(|why| ReadError::Invalid(format!("member {ordinal} has {why}")))?;
    Ok((version, dictionary))
}

/// How many bytes the `ordinal`th member, at byte `at` of `data`, of
/// `version`, takes, its stream having taken `taken` bytes and made `bytes`:
/// its trailer read and checked against them.
///
/// # Errors
///
/// [`ReadError::Invalid`] for a trailer cut short, or a CRC-32, a data size
/// or a member size the bytes do not match, as [`decode`] says each.
fn member_trailer(data: &[u8], at: usize, ordinal: usize, version: u8, taken: usize, bytes: &[u8]) -> Result<usize, ReadError> {
    let trailer_at = at + HEADER + taken;
    let Some(trailer) = data.get(trailer_at..trailer_at + trailer_len(version)) else {
        return Err(ReadError::Invalid(format!("member {ordinal} is cut short in its trailer at byte {trailer_at}")));
    };
    let crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    if crc != crate::inflate::crc32_across_cores(bytes) {
        return Err(ReadError::Invalid(format!("member {ordinal} has a CRC-32 its bytes do not match")));
    }
    let size = u64::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7], trailer[8], trailer[9], trailer[10], trailer[11]]);
    if size != bytes.len() as u64 {
        return Err(ReadError::Invalid(format!("member {ordinal} states a data size of {size} and decodes to {} bytes", bytes.len())));
    }
    let len = HEADER + taken + trailer_len(version);
    if version == 1 {
        let member_size = u64::from_le_bytes([trailer[12], trailer[13], trailer[14], trailer[15], trailer[16], trailer[17], trailer[18], trailer[19]]);
        if member_size != len as u64 {
            return Err(ReadError::Invalid(format!("member {ordinal} states a member size of {member_size} and takes {len} bytes")));
        }
    }
    Ok(len)
}

/// How many bytes past the one asked for a head may make: the rest of the
/// match that makes that byte, an LZMA match being at most 273 bytes.
const PAST_THE_HEAD: usize = 272;

/// The head of a lzip file as [`head`] reads it, and where the decode of the
/// rest resumes.
pub(crate) struct Head<'a> {
    /// How many bytes the head was asked for.
    want: usize,
    /// The bytes made: the head, and up to [`PAST_THE_HEAD`] more.
    out: Inflated,
    /// How many members were read to their end.
    members: usize,
    /// The member the head stopped inside, where it did, boxed, so a head
    /// that reads to the end of the file allocates no room for its stream's
    /// model.
    inside: Option<Box<Inside<'a>>>,
}

/// The member a head stopped inside: the byte at which it starts, its
/// version, the byte of the bytes made at which its own bytes start, and its
/// stream where the next symbol starts.
struct Inside<'a> {
    at: usize,
    version: u8,
    made_start: usize,
    stream: Lzma1<'a>,
}

impl Head<'_> {
    /// The first bytes the file decodes to, as many as the head was asked for
    /// or all of them where the file decodes to fewer.
    pub(crate) fn head(&self) -> &[u8] {
        &self.out.bytes[..self.out.bytes.len().min(self.want)]
    }
}

impl std::fmt::Debug for Head<'_> {
    /// The count asked, the bytes made, the members read to their end, and
    /// whether the head stopped inside a member.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Head")
            .field("want", &self.want)
            .field("made", &self.out.bytes.len())
            .field("members", &self.members)
            .field("inside", &self.inside.is_some())
            .finish()
    }
}

/// The first `want` bytes of what the lzip file `data` decodes to, or all of
/// it where that is fewer, and where the decode of the rest resumes: the
/// members from the start as [`decode`] reads them, each member read to its
/// end checked against its trailer, and the last one read no further than the
/// symbol that makes the `want`th byte. No record of how the bytes were made
/// is kept. The bytes are made into room for those asked, the match past
/// them, and the [`OVERRUN`](crate::ahead::OVERRUN) bytes its copy's steps
/// may write past that, so the head makes no more room as it reads. The
/// members are read on one model, reset in place for each, so a member
/// makes no room of its own, and the model is boxed only where the head
/// stops inside a member and keeps it for the rest.
///
/// # Errors
///
/// What [`decode`] refuses of the members and the symbols read, in the same
/// words and of the same kind.
pub(crate) fn head(data: &[u8], want: usize) -> Result<Head<'_>, ReadError> {
    let mut out = Inflated::default();
    out.bytes.try_reserve_exact(want.saturating_add(PAST_THE_HEAD + crate::ahead::OVERRUN))?;
    let (mut version, dictionary) = member_header(data, 0, 1)?;
    let mut stream = Lzma1::open(&data[HEADER..], PROPERTIES, dictionary, FirstByte::Any).map_err(|why| in_member(why, 1))?;
    let mut members = 0;
    let mut at = 0usize;
    loop {
        let ordinal = members + 1;
        let made_start = out.bytes.len();
        if !stream.head(&mut out, made_start, want).map_err(|why| in_member(why, ordinal))? {
            return Ok(Head { want, out, members, inside: Some(Box::new(Inside { at, version, made_start, stream })) });
        }
        at += member_trailer(data, at, ordinal, version, stream.taken(), &out.bytes[made_start..])?;
        members += 1;
        if data.get(at..at + 4) != Some(b"LZIP") {
            return Ok(Head { want, out, members, inside: None });
        }
        let (next_version, dictionary) = member_header(data, at, members + 1)?;
        version = next_version;
        stream.reopen(&data[at + HEADER..], dictionary, FirstByte::Any).map_err(|why| in_member(why, members + 1))?;
    }
}

/// `why`, an LZMA stream's refusal, said of the `ordinal`th member, as
/// [`decode`] says it.
fn in_member(why: ReadError, ordinal: usize) -> ReadError {
    why.reworded(|words| format!("member {ordinal}: {words}"))
}

/// The bytes the lzip file `data` decodes to, as [`decode`] makes them, from the
/// head [`head`] read of it, with no record of how they were made: the head's
/// bytes kept, the member it stopped inside read on from its next symbol, and
/// every member after it read as [`decode`] reads them, on the head's model,
/// reset in place for each, each checked against its trailer.
///
/// # Errors
///
/// What [`decode`] refuses of the rest, in the same words and of the same
/// kind.
pub(crate) fn rest(data: &[u8], head: Head<'_>) -> Result<Buffer, ReadError> {
    let Head { mut out, mut members, inside, .. } = head;
    let Some(mut inside) = inside else {
        return Ok(out.bytes);
    };
    let Inside { at, version, made_start, stream } = &mut *inside;
    loop {
        let ordinal = members + 1;
        let taken = stream.rest(&mut out, *made_start).map_err(|why| in_member(why, ordinal))?;
        *at += member_trailer(data, *at, ordinal, *version, taken, &out.bytes[*made_start..])?;
        members += 1;
        if data.get(*at..*at + 4) != Some(b"LZIP") {
            return Ok(out.bytes);
        }
        let (next_version, dictionary) = member_header(data, *at, members + 1)?;
        *version = next_version;
        stream.reopen(&data[*at + HEADER..], dictionary, FirstByte::Any).map_err(|why| in_member(why, members + 1))?;
        *made_start = out.bytes.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fox sentence as lzip 1.24's test suite writes it.
    const FOX: &[u8] = &[
        0x4c, 0x5a, 0x49, 0x50, 0x01, 0x0c, 0x00, 0x2a, 0x1a, 0x08, 0xa2, 0x03, 0x25, 0x66, 0xf1, 0x4b, 0x78, 0xc5, 0xa2, 0x05, 0xff, 0x2e, 0xe6,
        0xd9, 0xd2, 0x20, 0x1a, 0xad, 0x34, 0xf8, 0xe2, 0x1d, 0xe8, 0x41, 0x36, 0xfa, 0xdc, 0x06, 0x69, 0xbb, 0x3c, 0xe4, 0x10, 0x34, 0x27, 0x09,
        0xeb, 0xb3, 0x66, 0xe3, 0xec, 0x97, 0xea, 0xae, 0x23, 0xff, 0xfe, 0x8e, 0xa0, 0x00, 0x6a, 0xcc, 0x50, 0xeb, 0x2d, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x50, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];

    #[test]
    fn the_dictionary_byte_codes_sizes_from_4_kib_to_512_mib() {
        assert_eq!(dictionary(0x0C).expect("codes"), 4096);
        assert_eq!(dictionary(0x6C).expect("codes"), 4096, "the fraction does not apply at 4 KiB");
        assert_eq!(dictionary(0x0D).expect("codes"), 8192);
        assert_eq!(dictionary(0x6D).expect("codes"), 8192 - 3 * 512);
        assert_eq!(dictionary(0x1D).expect("codes"), 1 << 29);
        assert!(dictionary(0x0B).is_err());
        assert!(dictionary(0x1E).is_err());
        assert!(is_lzip(FOX));
        assert!(!is_lzip(b"LZIP\x02\x0c"));
    }

    /// Every file of lzip's own test suite reads as its check.sh treats it:
    /// fox.lz, fox6.lz, test.txt.lz and test_em.txt.lz decode to what the
    /// `lzma` module gives, fox6_mark.lz to what fox6.lz gives through the
    /// mark in each member's first coder byte, which liblzma refuses and lzip
    /// reads, and the files with a wrong CRC, size, dictionary or version are
    /// refused.
    #[test]
    fn every_file_of_the_lzip_suite_reads_as_its_test_script_treats_it() {
        let dumps = crate::oracle::dumps("lzip");
        let fox6 = dumps.iter().find(|d| d.name == "fox6.lz").expect("fox6.lz");
        let fox6_bytes = decode(&fox6.data()).expect("fox6.lz decodes").out.bytes;
        let mut checked = 0;
        for dump in &dumps {
            let data = dump.data();
            let name = dump.name.as_str();
            match decode(&data) {
                Ok(decoded) if name == "fox6_mark.lz" => assert_eq!(decoded.out.bytes, fox6_bytes, "{name}"),
                Ok(decoded) => {
                    let Some((n, sha)) = &dump.bytes else {
                        panic!("{name}: read to {} bytes where the oracle refuses it: {:?}", decoded.out.bytes.len(), dump.error);
                    };
                    assert_eq!((decoded.out.bytes.len(), &crate::oracle::sha256_hex(&decoded.out.bytes)), (*n, sha), "{name}");
                    assert_eq!((decoded.members.len(), decoded.out.consumed), (dump.streams, data.len() - dump.trailing), "{name}: the members and the bytes read");
                }
                Err(why) => assert!(dump.bytes.is_none() && name != "fox6_mark.lz", "{name}: {why}"),
            }
            checked += 1;
        }
        assert_eq!(checked, 12);
    }

    #[test]
    fn members_decode_and_check_their_trailers_and_trailing_data_is_left() {
        let one = decode(FOX).expect("decodes");
        assert_eq!(one.out.bytes, b"The quick brown fox jumps over the lazy dog.\n");
        assert_eq!((one.out.consumed, one.members.len()), (FOX.len(), 1));
        assert_eq!(one.members[0], Member { at: 0, len: 80, version: 1, dictionary: 4096, made: 45 });
        assert_eq!(one.out.symbols.iter().map(|s| (s >> 16) as usize).sum::<usize>(), FOX.len() * 8);
        // Two members, the second marked in its first coder byte, then trailing
        // data that opens no member.
        let mut two = FOX.to_vec();
        two.extend_from_slice(FOX);
        two[80 + 6] = 0x6d;
        two.extend_from_slice(b"LZI trailing");
        let both = decode(&two).expect("decodes");
        assert_eq!(both.out.bytes.len(), 90);
        assert_eq!((both.out.consumed, both.members.len()), (160, 2));
        // A trailer the bytes do not match, by one bit of the CRC.
        let mut bad = FOX.to_vec();
        bad[60] ^= 1;
        let invalid = |words: &str| ReadError::Invalid(words.to_string());
        assert_eq!(decode(&bad).expect_err("crc"), invalid("member 1 has a CRC-32 its bytes do not match"));
        let mut wrong_size = FOX.to_vec();
        wrong_size[64] = 46;
        assert_eq!(decode(&wrong_size).expect_err("size"), invalid("member 1 states a data size of 46 and decodes to 45 bytes"));
        let mut wrong_member = FOX.to_vec();
        wrong_member[72] = 81;
        assert_eq!(decode(&wrong_member).expect_err("member size"), invalid("member 1 states a member size of 81 and takes 80 bytes"));
        // Versions and the magic.
        let mut v2 = FOX.to_vec();
        v2[4] = 2;
        assert_eq!(decode(&v2).expect_err("version"), invalid("member 1 has a version of 2, where lzip defines 0 and 1"));
        assert_eq!(decode(b"plain text").expect_err("magic"), invalid("no lzip magic at byte 0"));
        // Four magic bytes as trailing data are a member cut short.
        let mut cut = FOX.to_vec();
        cut.extend_from_slice(b"LZIP");
        assert_eq!(decode(&cut).expect_err("cut"), invalid("member 2 at byte 80 is cut short in its header"));
    }

    /// A member whose bytes or records the system will not give room past a
    /// megabyte is refused, naming the member and what the system refused:
    /// one member of 64 KiB of zeros, which a range coder reads as a literal
    /// zero a symbol, about forty to a byte. Given the room, its data runs
    /// out.
    #[test]
    fn a_member_the_system_refuses_memory_says_what_it_refused() {
        use crate::spill::{Ceiling, ReadErrorKind};
        let mut member = b"LZIP\x01\x17".to_vec();
        member.extend_from_slice(&[0u8; 1 << 16]);
        let ceiling = Ceiling::vectors(1 << 20);
        let refused = decode(&member).expect_err("refused");
        drop(ceiling);
        assert_eq!(refused.kind(), ReadErrorKind::Memory, "{refused}");
        let words = refused.to_string();
        assert!(words.starts_with("member 1: the system refused ") && words.ends_with(" bytes of memory"), "{words}");
        let ran_out = decode(&member).expect_err("the data runs out");
        assert_eq!(ran_out, ReadError::Invalid("member 1: the range coder runs past the end of its data at byte 65536".to_string()));
    }

    /// Two members, the second marked in its first coder byte, then trailing
    /// data that opens no member.
    fn two_members() -> Vec<u8> {
        let mut two = [FOX, FOX].concat();
        two[80 + 6] = 0x6d;
        two.extend_from_slice(b"LZI trailing");
        two
    }

    /// A lzip file's head is the first bytes it decodes to, for every count
    /// asked: inside a member, at its end, from a member shorter than the
    /// count on into the next, and all of a file that decodes to fewer; over the fox, two
    /// members, and every file of lzip's suite that decodes. The rest read on
    /// from each head makes the bytes the whole decode makes.
    #[test]
    fn a_lzip_files_head_is_its_first_bytes_and_the_rest_reads_on_from_it() {
        let mut files = vec![("fox".to_string(), FOX.to_vec()), ("two members".to_string(), two_members())];
        files.extend(crate::oracle::dumps("lzip").into_iter().map(|dump| (dump.name.clone(), dump.data())).filter(|(_, data)| decode(data).is_ok()));
        assert!(files.len() >= 7, "{} files", files.len());
        for (name, file) in &files {
            let whole = decode(file).expect("decodes").out.bytes;
            for want in [0, 1, 10, 44, 45, 46, 89, 90, 91, 512, whole.len().saturating_sub(1), whole.len(), whole.len() + 1, 100_000] {
                let first = head(file, want).expect("the head decodes");
                assert_eq!(first.head(), &whole[..want.min(whole.len())], "{name}: {want} bytes of {}", whole.len());
                assert!(first.out.bytes.len() <= want + PAST_THE_HEAD, "{name}: {} bytes made for {want}", first.out.bytes.len());
                let made = rest(file, first).expect("the rest decodes");
                assert_eq!(made.as_slice(), whole.as_slice(), "{name}: the rest after {want} bytes");
            }
        }
    }

    /// The rest read on from a head breaks where the whole decode breaks, in
    /// the same words and of the same kind: a trailer whose CRC-32, data size
    /// or member size the bytes do not match, a second member whose stream is
    /// damaged, and a second member cut short in its header. A header the
    /// head reads that is wrong is refused as the whole decode refuses it.
    #[test]
    fn the_rest_read_on_from_a_head_breaks_where_the_whole_decode_breaks() {
        let damaged = |at: usize, value: u8| {
            let mut file = [FOX, FOX].concat();
            file[at] = value;
            file
        };
        let mut cut = FOX.to_vec();
        cut.extend_from_slice(b"LZIP");
        let mut second = [FOX, FOX].concat();
        second[80 + 20] ^= 0x40;
        for (what, file) in [("crc", damaged(60, FOX[60] ^ 1)), ("size", damaged(64, 46)), ("member size", damaged(72, 81)), ("second stream", second), ("cut", cut)] {
            let error = decode(&file).expect_err(what);
            let first = head(&file, 10).expect("the head is before the break");
            assert!(first.inside.is_some(), "{what}: the head stops inside the first member");
            assert_eq!(rest(&file, first).expect_err(what), error, "{what}");
        }
        let mut v2 = FOX.to_vec();
        v2[4] = 2;
        assert_eq!(head(&v2, 10).expect_err("version"), decode(&v2).expect_err("version"));
        assert_eq!(head(&damaged(80 + 4, 2), 100).expect_err("second version"), decode(&damaged(80 + 4, 2)).expect_err("second version"));
    }

    /// A head reads no further than the symbol that makes its last byte: the
    /// head of the suite's test.txt.lz, asked for 512 of the bytes it decodes
    /// to, stops inside its one member with no more than one match past them.
    #[test]
    fn a_heads_read_stops_inside_the_member_at_the_bytes_asked() {
        let dumps = crate::oracle::dumps("lzip");
        let text = dumps.iter().find(|d| d.name == "test.txt.lz").expect("test.txt.lz").data();
        let whole = decode(&text).expect("decodes").out.bytes;
        assert!(whole.len() > 512 + PAST_THE_HEAD, "{} bytes", whole.len());
        let first = head(&text, 512).expect("the head decodes");
        assert_eq!((first.members, first.inside.is_some()), (0, true));
        assert!((512..=512 + PAST_THE_HEAD).contains(&first.out.bytes.len()), "{} bytes made", first.out.bytes.len());
        assert!(first.out.symbols.is_empty(), "no entry recorded");
    }

    /// One round of where a decode spends its time over the file
    /// `TREX_LZIP_FIXTURE` names, for a runner that calls it once a round: the
    /// decode, and a copy of the bytes it makes as the control, in an order
    /// the round `TREX_ROUND` names rotates. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_LZIP_FIXTURE and TREX_ROUND"]
    fn where_a_decode_spends_its_time() {
        let path = std::env::var("TREX_LZIP_FIXTURE").expect("TREX_LZIP_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let data = std::fs::read(&path).expect("the fixture reads");
        let made = decode(&data).expect("decodes");
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 2] = [
            ("decode", Box::new(|| drop(std::hint::black_box(decode(&data).expect("decodes"))))),
            ("copy", Box::new(|| drop(std::hint::black_box(made.out.bytes.clone())))),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }
}
