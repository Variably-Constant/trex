//! Brotli, as RFC 7932 lays it out: a window size, then meta-blocks that are
//! metadata, uncompressed bytes, or commands of an insert-and-copy length, the
//! literals inserted and a distance; prefix codes that are simple or complex,
//! block types and counts for the three categories, context modes and context
//! maps picking the literal and distance codes, the ring of four last
//! distances with the sixteen short codes, and the static dictionary of
//! 122,784 bytes with its 121 transforms where a distance reaches past the
//! window. Each command is recorded with the bits it took and the bytes it
//! made, for a lens that maps the bytes back. The bytes are made in a
//! [`Buffer`] through a `Writer`, and memory the system refuses them is a
//! [`ReadError::Refused`].

use crate::ahead::{OVERRUN, Writer};
use crate::inflate::Inflated;
use crate::spill::{Buffer, Placement, ReadError, Refused, SpillError, room_ahead};

/// The static dictionary of RFC 7932 Appendix A, whose CRC-32 is 0x5136cb04.
static DICTIONARY: &[u8; 122_784] = include_bytes!("brotli_dictionary.bin");

/// The bits of word length for each word length, RFC 7932 section 8.
const NDBITS: [u32; 25] = [0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5];

/// Where each word length's words start in the dictionary.
const fn offsets() -> [usize; 25] {
    let mut out = [0usize; 25];
    let mut len = 0;
    while len < 24 {
        let words = if len < 4 { 0 } else { 1usize << NDBITS[len] };
        out[len + 1] = out[len] + len * words;
        len += 1;
    }
    out
}
const DOFFSET: [usize; 25] = offsets();

const IDENTITY: u8 = 0;
const FERMENT_FIRST: u8 = 1;
const FERMENT_ALL: u8 = 2;
const OMIT_FIRST: u8 = 3;
const OMIT_LAST: u8 = 12;

/// The 121 word transforms of RFC 7932 Appendix B: a prefix, an elementary
/// transform and a suffix.
const TRANSFORMS: [(&[u8], u8, &[u8]); 121] = [
    (b"", IDENTITY, b""),
    (b"", IDENTITY, b" "),
    (b" ", IDENTITY, b" "),
    (b"", OMIT_FIRST, b""),
    (b"", FERMENT_FIRST, b" "),
    (b"", IDENTITY, b" the "),
    (b" ", IDENTITY, b""),
    (b"s ", IDENTITY, b" "),
    (b"", IDENTITY, b" of "),
    (b"", FERMENT_FIRST, b""),
    (b"", IDENTITY, b" and "),
    (b"", OMIT_FIRST + 1, b""),
    (b"", OMIT_LAST, b""),
    (b", ", IDENTITY, b" "),
    (b"", IDENTITY, b", "),
    (b" ", FERMENT_FIRST, b" "),
    (b"", IDENTITY, b" in "),
    (b"", IDENTITY, b" to "),
    (b"e ", IDENTITY, b" "),
    (b"", IDENTITY, b"\""),
    (b"", IDENTITY, b"."),
    (b"", IDENTITY, b"\">"),
    (b"", IDENTITY, b"\n"),
    (b"", OMIT_LAST + 2, b""),
    (b"", IDENTITY, b"]"),
    (b"", IDENTITY, b" for "),
    (b"", OMIT_FIRST + 2, b""),
    (b"", OMIT_LAST + 1, b""),
    (b"", IDENTITY, b" a "),
    (b"", IDENTITY, b" that "),
    (b" ", FERMENT_FIRST, b""),
    (b"", IDENTITY, b". "),
    (b".", IDENTITY, b""),
    (b" ", IDENTITY, b", "),
    (b"", OMIT_FIRST + 3, b""),
    (b"", IDENTITY, b" with "),
    (b"", IDENTITY, b"'"),
    (b"", IDENTITY, b" from "),
    (b"", IDENTITY, b" by "),
    (b"", OMIT_FIRST + 4, b""),
    (b"", OMIT_FIRST + 5, b""),
    (b" the ", IDENTITY, b""),
    (b"", OMIT_LAST + 3, b""),
    (b"", IDENTITY, b". The "),
    (b"", FERMENT_ALL, b""),
    (b"", IDENTITY, b" on "),
    (b"", IDENTITY, b" as "),
    (b"", IDENTITY, b" is "),
    (b"", OMIT_LAST + 6, b""),
    (b"", OMIT_LAST, b"ing "),
    (b"", IDENTITY, b"\n\t"),
    (b"", IDENTITY, b":"),
    (b" ", IDENTITY, b". "),
    (b"", IDENTITY, b"ed "),
    (b"", OMIT_FIRST + 8, b""),
    (b"", OMIT_FIRST + 6, b""),
    (b"", OMIT_LAST + 5, b""),
    (b"", IDENTITY, b"("),
    (b"", FERMENT_FIRST, b", "),
    (b"", OMIT_LAST + 7, b""),
    (b"", IDENTITY, b" at "),
    (b"", IDENTITY, b"ly "),
    (b" the ", IDENTITY, b" of "),
    (b"", OMIT_LAST + 4, b""),
    (b"", OMIT_LAST + 8, b""),
    (b" ", FERMENT_FIRST, b", "),
    (b"", FERMENT_FIRST, b"\""),
    (b".", IDENTITY, b"("),
    (b"", FERMENT_ALL, b" "),
    (b"", FERMENT_FIRST, b"\">"),
    (b"", IDENTITY, b"=\""),
    (b" ", IDENTITY, b"."),
    (b".com/", IDENTITY, b""),
    (b" the ", IDENTITY, b" of the "),
    (b"", FERMENT_FIRST, b"'"),
    (b"", IDENTITY, b". This "),
    (b"", IDENTITY, b","),
    (b".", IDENTITY, b" "),
    (b"", FERMENT_FIRST, b"("),
    (b"", FERMENT_FIRST, b"."),
    (b"", IDENTITY, b" not "),
    (b" ", IDENTITY, b"=\""),
    (b"", IDENTITY, b"er "),
    (b" ", FERMENT_ALL, b" "),
    (b"", IDENTITY, b"al "),
    (b" ", FERMENT_ALL, b""),
    (b"", IDENTITY, b"='"),
    (b"", FERMENT_ALL, b"\""),
    (b"", FERMENT_FIRST, b". "),
    (b" ", IDENTITY, b"("),
    (b"", IDENTITY, b"ful "),
    (b" ", FERMENT_FIRST, b". "),
    (b"", IDENTITY, b"ive "),
    (b"", IDENTITY, b"less "),
    (b"", FERMENT_ALL, b"'"),
    (b"", IDENTITY, b"est "),
    (b" ", FERMENT_FIRST, b"."),
    (b"", FERMENT_ALL, b"\">"),
    (b" ", IDENTITY, b"='"),
    (b"", FERMENT_FIRST, b","),
    (b"", IDENTITY, b"ize "),
    (b"", FERMENT_ALL, b"."),
    (b"\xc2\xa0", IDENTITY, b""),
    (b" ", IDENTITY, b","),
    (b"", FERMENT_FIRST, b"=\""),
    (b"", FERMENT_ALL, b"=\""),
    (b"", IDENTITY, b"ous "),
    (b"", FERMENT_ALL, b", "),
    (b"", FERMENT_FIRST, b"='"),
    (b" ", FERMENT_FIRST, b","),
    (b" ", FERMENT_ALL, b"=\""),
    (b" ", FERMENT_ALL, b", "),
    (b"", FERMENT_ALL, b","),
    (b"", FERMENT_ALL, b"("),
    (b"", FERMENT_ALL, b". "),
    (b" ", FERMENT_ALL, b"."),
    (b"", FERMENT_ALL, b"='"),
    (b" ", FERMENT_ALL, b". "),
    (b" ", FERMENT_FIRST, b"=\""),
    (b" ", FERMENT_ALL, b"='"),
    (b" ", FERMENT_FIRST, b"='"),
];

/// The context lookup tables of RFC 7932 section 7.1.
const LUT0: [u8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 0, 0, 4, 0, 0, //
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    8, 12, 16, 12, 12, 20, 12, 16, 24, 28, 12, 12, 32, 12, 36, 12, //
    44, 44, 44, 44, 44, 44, 44, 44, 44, 44, 32, 32, 24, 40, 28, 12, //
    12, 48, 52, 52, 52, 48, 52, 52, 52, 48, 52, 52, 52, 52, 52, 48, //
    52, 52, 52, 52, 52, 48, 52, 52, 52, 52, 52, 24, 12, 28, 12, 12, //
    12, 56, 60, 60, 60, 56, 60, 60, 60, 56, 60, 60, 60, 60, 60, 56, //
    60, 60, 60, 60, 60, 56, 60, 60, 60, 60, 60, 24, 12, 28, 12, 0, //
    0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, //
    0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, //
    0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, //
    0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, //
    2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, //
    2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, //
    2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, //
    2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3,
];
const LUT1: [u8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, //
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, //
    1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, //
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, //
    1, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, //
    3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 1, 1, 1, 1, 0, //
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, //
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
];
const LUT2: [u8; 256] = [
    0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, //
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, //
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, //
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, //
    3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, //
    3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, //
    3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, //
    3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, //
    4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, //
    4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, //
    4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, //
    4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, //
    5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, //
    5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, //
    5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, //
    6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 7,
];

/// The context a literal is read in, for each context mode of RFC 7932
/// section 7.1: 512 entries a mode, the first 256 indexed by the byte before
/// the literal and the last 256 by the byte before that, the two values
/// joined with `|`. The modes are the last byte's low six bits, its high six
/// bits, the lookups for UTF-8 text, and the lookups for signed values.
const CONTEXT: [[u8; 512]; 4] = contexts();

const fn contexts() -> [[u8; 512]; 4] {
    let mut out = [[0u8; 512]; 4];
    let mut byte = 0;
    while byte < 256 {
        out[0][byte] = (byte & 0x3F) as u8;
        out[1][byte] = (byte >> 2) as u8;
        out[2][byte] = LUT0[byte];
        out[2][256 + byte] = LUT1[byte];
        out[3][byte] = LUT2[byte] << 3;
        out[3][256 + byte] = LUT2[byte];
        byte += 1;
    }
    out
}

const INSERT_BASE: [u32; 24] = [0, 1, 2, 3, 4, 5, 6, 8, 10, 14, 18, 26, 34, 50, 66, 98, 130, 194, 322, 578, 1090, 2114, 6210, 22594];
const INSERT_BITS: [u32; 24] = [0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 12, 14, 24];
const COPY_BASE: [u32; 24] = [2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 18, 22, 30, 38, 54, 70, 102, 134, 198, 326, 582, 1094, 2118];
const COPY_BITS: [u32; 24] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 24];
const COUNT_BASE: [u32; 26] = [1, 5, 9, 13, 17, 25, 33, 41, 49, 65, 81, 97, 113, 145, 177, 209, 241, 305, 369, 497, 753, 1265, 2289, 4337, 8433, 16625];
const COUNT_BITS: [u32; 26] = [2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 7, 8, 9, 10, 11, 12, 13, 24];
/// The order the code length code's lengths come in.
const CODE_LENGTH_ORDER: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// The words of memory the system refused the writer, the refusal kept in
/// `refused` beside them.
#[cold]
#[inline(never)]
fn refusal(memory: Refused, refused: &mut Option<Refused>) -> String {
    let words = memory.to_string();
    *refused = Some(memory);
    words
}

/// Records in `out` that the bits from `marked` to `pos` made `made` bytes,
/// and marks `pos` as where the next record's bits start, written where it is
/// called so the command loop makes no call for it: counts that each fit
/// sixteen bits are the one entry [`Inflated::advance`] writes for them,
/// bits high and bytes low, pushed here; larger counts are its to split.
#[inline(always)]
fn record(out: &mut Inflated, marked: &mut usize, made: usize, pos: usize) {
    let bits = pos - *marked;
    *marked = pos;
    if made <= 0xFFFF && bits <= 0xFFFF {
        out.symbols.push(((bits as u32) << 16) | made as u32);
    } else {
        out.advance(made, bits);
    }
}

/// The last two bytes of `made`, the last first, and zero for each that is
/// not there: the context of the literal written next.
#[inline(always)]
fn last_two(made: &[u8]) -> (u8, u8) {
    match made {
        [.., p2, p1] => (*p1, *p2),
        [p1] => (*p1, 0),
        [] => (0, 0),
    }
}

#[cfg(test)]
thread_local! {
    /// Set by a test to have every room refused, as a system with no memory
    /// left refuses it.
    static REFUSE_ROOM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many rooms a test's decodes have made, and their bytes together.
    static ROOMS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// Makes room in `bytes` for `len` bytes, none of them written, where the
/// room may be made and the system grants it. It may be made where `place`
/// holds it, by [`Placement::holds`]: not where every structure spills, and
/// from 64 KiB up only where the physical memory free holds it, read then; a
/// smaller room takes no reading. Where the room is not made the writer
/// makes it as the bytes are written; a room the system refuses is said
/// through [`crate::trace::event`], with its bytes and the system's words.
///
/// # Errors
///
/// `TREX_SPILL` holds a value it does not take, or the system refuses the
/// spill store the placement reads, which is kept in `refused`.
fn make_room(bytes: &mut Buffer, len: usize, place: &Placement, refused: &mut Option<Refused>) -> Result<(), String> {
    #[cfg(test)]
    {
        if REFUSE_ROOM.get() {
            return Ok(());
        }
    }
    let more = len.saturating_sub(bytes.len());
    let holds = match place.holds(more as u64) {
        Ok(holds) => holds,
        Err(SpillError::Refused(store)) => {
            let words = store.to_string();
            *refused = Some(store);
            return Err(words);
        }
        Err(other) => return Err(other.to_string()),
    };
    if !holds {
        return Ok(());
    }
    #[cfg(test)]
    {
        let (rooms, made) = ROOMS.get();
        ROOMS.set((rooms + 1, made + more));
    }
    if let Err(memory) = bytes.try_reserve_exact(more) {
        crate::trace::event(format_args!("brotli: room of {len} bytes for a meta-block: {memory}; the writer makes it as the bytes are written"));
    }
    Ok(())
}

/// The bits of the stream, low bit of each byte first, through a 64-bit
/// buffer.
#[derive(Clone, Copy)]
struct Bits<'a> {
    data: &'a [u8],
    /// How many bytes of `data` have gone into the buffer.
    fed: usize,
    buffer: u64,
    /// How many bits of the buffer are unread.
    count: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Bits<'a> {
        Bits { data, fed: 0, buffer: 0, count: 0 }
    }

    /// Fills the buffer to at least 56 bits where the data has them: eight
    /// bytes at a time, and one at a time near the end.
    #[inline(always)]
    fn refill(&mut self) {
        if self.count <= 56 && self.fed + 8 <= self.data.len() {
            let word = u64::from_le_bytes(self.data[self.fed..self.fed + 8].try_into().expect("eight bytes"));
            self.buffer |= word << self.count;
            let take = (63 - self.count) >> 3;
            self.fed += take as usize;
            self.count += take * 8;
            return;
        }
        while self.count <= 56 && self.fed < self.data.len() {
            self.buffer |= u64::from(self.data[self.fed]) << self.count;
            self.fed += 1;
            self.count += 8;
        }
    }

    /// How many bits of the data have been read.
    #[inline(always)]
    fn pos(&self) -> usize {
        self.fed * 8 - self.count as usize
    }

    /// The error of a read past the end of the data, at bit `pos`. It takes
    /// the position and not the reader, so a reader that fails a read is
    /// never handed to a call.
    #[cold]
    #[inline(never)]
    fn ends(pos: usize) -> String {
        format!("the stream ends at bit {pos}")
    }

    /// The next `n` bits, 24 at most.
    #[inline(always)]
    fn bits(&mut self, n: u32) -> Result<u32, String> {
        if self.count < n {
            self.refill();
            if self.count < n {
                return Err(Bits::ends(self.pos()));
            }
        }
        let value = (self.buffer & ((1u64 << n) - 1)) as u32;
        self.buffer >>= n;
        self.count -= n;
        Ok(value)
    }

    fn bit(&mut self) -> Result<bool, String> {
        Ok(self.bits(1)? == 1)
    }

    /// To the next byte, the bits passed over having to be zero.
    fn align(&mut self, what: &str) -> Result<(), String> {
        let rest = ((8 - self.pos() % 8) % 8) as u32;
        if self.bits(rest)? != 0 {
            return Err(format!("the fill bits before {what} at bit {} are not zero", self.pos() - rest as usize));
        }
        Ok(())
    }

    fn byte_pos(&self) -> usize {
        self.pos() / 8
    }

    /// Passes over `bytes` whole bytes, from a byte's start.
    fn skip(&mut self, bytes: usize) {
        self.fed = self.byte_pos() + bytes;
        self.buffer = 0;
        self.count = 0;
    }
}

/// How many bits of a code one table lookup reads.
const FAST_BITS: u32 = 10;

/// The table entry of a code longer than the table reads.
const LONG: u16 = u16::MAX;

/// A prefix code: canonical over its symbols' lengths, or one symbol of no
/// bits.
#[derive(Clone, Debug)]
struct Code {
    /// Indexed by the stream's next ten bits: a symbol in the high twelve
    /// bits and its code's length in the low four, or `LONG` where the code
    /// is longer than ten bits. A code of one symbol has that symbol and a
    /// length of zero in every entry.
    fast: Box<[u16; 1 << FAST_BITS]>,
    /// How many codes have each length, 1 to 15.
    counts: [u16; 16],
    /// The symbols with a code, by length then by value.
    symbols: Vec<u16>,
}

impl Code {
    fn one(symbol: u16) -> Code {
        Code { fast: Box::new([symbol << 4; 1 << FAST_BITS]), counts: [0; 16], symbols: vec![symbol] }
    }

    /// The canonical code over `lengths`, one a symbol, zero for none.
    fn from_lengths(lengths: &[u8]) -> Result<Code, String> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[usize::from(l)] += 1;
        }
        counts[0] = 0;
        let used: usize = counts.iter().map(|&c| usize::from(c)).sum();
        if used == 1 {
            let symbol = lengths.iter().position(|&l| l != 0).map_or(0, |p| p as u16);
            return Ok(Code::one(symbol));
        }
        let mut space = 1i32;
        for &c in &counts[1..] {
            space = (space << 1) - i32::from(c);
            if space < 0 {
                return Err("a prefix code with more codes than its lengths allow".to_string());
            }
        }
        if space != 0 {
            return Err("a prefix code whose lengths do not fill its tree".to_string());
        }
        let mut offsets = [0usize; 17];
        for len in 1..16 {
            offsets[len + 1] = offsets[len] + usize::from(counts[len]);
        }
        let mut symbols = vec![0u16; used];
        for (symbol, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[offsets[usize::from(l)]] = symbol as u16;
                offsets[usize::from(l)] += 1;
            }
        }
        // The codes in canonical order, each reversed into the table, since
        // a code's first bit comes first in the stream and the buffer's low
        // bit is the next bit read. Where no code is longer than the table
        // reads, the codes fill its first entries, two to the longest length
        // of them, and those entries repeat to the table's end.
        let top = match counts.iter().rposition(|&c| c != 0) {
            Some(longest) => (longest as u32).min(FAST_BITS),
            None => FAST_BITS,
        };
        let filled = 1usize << top;
        let mut fast = Box::new([LONG; 1 << FAST_BITS]);
        let mut code = 0u32;
        let mut index = 0usize;
        for len in 1..=top {
            for _ in 0..counts[len as usize] {
                let entry = (symbols[index] << 4) | len as u16;
                let mut slot = (code.reverse_bits() >> (32 - len)) as usize;
                while slot < filled {
                    fast[slot] = entry;
                    slot += 1 << len;
                }
                code += 1;
                index += 1;
            }
            code <<= 1;
        }
        let mut have = filled;
        while have < fast.len() {
            fast.copy_within(..have, have);
            have *= 2;
        }
        Ok(Code { fast, counts, symbols })
    }

    /// The next symbol of `bits`.
    #[inline(always)]
    fn decode(&self, bits: &mut Bits<'_>) -> Result<u16, String> {
        if bits.count < 15 {
            bits.refill();
        }
        let entry = self.fast[(bits.buffer & ((1 << FAST_BITS) - 1)) as usize];
        let len = u32::from(entry & 15);
        if entry != LONG && len <= bits.count {
            bits.buffer >>= len;
            bits.count -= len;
            return Ok(entry >> 4);
        }
        // The walk reads a copy of the reader and the copy is taken back, so
        // the caller's reader is never handed to a call and its fields can
        // stay in registers.
        let mut copy = *bits;
        let symbol = self.walk(&mut copy);
        *bits = copy;
        symbol
    }

    /// A code of more than ten bits, or one at the end of the data, bit by
    /// bit.
    fn walk(&self, bits: &mut Bits<'_>) -> Result<u16, String> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0usize;
        for len in 1..16 {
            code |= bits.bits(1)? as i32;
            let count = i32::from(self.counts[len]);
            if code - first < count {
                return Ok(self.symbols[index + (code - first) as usize]);
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(format!("a code the prefix code does not have at bit {}", bits.pos()))
    }
}

/// The smallest number of bits that holds every symbol of an alphabet.
fn alphabet_bits(size: usize) -> u32 {
    if size <= 1 { 0 } else { 32 - (size as u32 - 1).leading_zeros() }
}

/// One code length code's length, under the fixed code of section 3.5.
fn code_length_code_length(bits: &mut Bits<'_>) -> Result<u8, String> {
    Ok(match bits.bits(2)? {
        0 => 0,
        1 => 4,
        2 => 3,
        _ => {
            if !bits.bit()? {
                2
            } else if bits.bit()? {
                5
            } else {
                1
            }
        }
    })
}

/// A prefix code over an alphabet of `size` symbols, as the meta-block header
/// writes it: simple or complex.
fn read_code(bits: &mut Bits<'_>, size: usize) -> Result<Code, String> {
    let hskip = bits.bits(2)? as usize;
    if hskip == 1 {
        let nsym = bits.bits(2)? as usize + 1;
        let width = alphabet_bits(size);
        let mut symbols = Vec::with_capacity(nsym);
        for _ in 0..nsym {
            let s = bits.bits(width)? as usize;
            if s >= size {
                return Err(format!("a simple prefix code naming symbol {s} of an alphabet of {size}"));
            }
            if symbols.contains(&s) {
                return Err(format!("a simple prefix code naming symbol {s} twice"));
            }
            symbols.push(s);
        }
        let lengths: &[u8] = match nsym {
            1 => return Ok(Code::one(symbols[0] as u16)),
            2 => &[1, 1],
            3 => &[1, 2, 2],
            _ => {
                if bits.bit()? {
                    &[1, 2, 3, 3]
                } else {
                    &[2, 2, 2, 2]
                }
            }
        };
        let mut all = vec![0u8; size];
        for (&s, &l) in symbols.iter().zip(lengths) {
            all[s] = l;
        }
        return Code::from_lengths(&all);
    }
    let mut code_lengths = [0u8; 18];
    let mut space = 0u32;
    let mut nonzero = 0usize;
    for &symbol in &CODE_LENGTH_ORDER[hskip..] {
        let l = code_length_code_length(bits)?;
        code_lengths[symbol] = l;
        if l != 0 {
            space += 32 >> l;
            nonzero += 1;
            if space >= 32 {
                break;
            }
        }
    }
    if nonzero >= 2 && space != 32 {
        return Err("a code length code whose lengths do not fill its tree".to_string());
    }
    if nonzero == 0 {
        return Err("a code length code with no lengths".to_string());
    }
    let length_code = Code::from_lengths(&code_lengths)?;
    let mut lengths = vec![0u8; size];
    let mut filled = 0usize;
    let mut space = 0u32;
    let mut previous = 8u8;
    let mut repeat = 0u32;
    let mut repeat_code = 0u16;
    while filled < size && space < 32768 {
        let symbol = length_code.decode(bits)?;
        match symbol {
            0..=15 => {
                lengths[filled] = symbol as u8;
                filled += 1;
                repeat = 0;
                if symbol != 0 {
                    previous = symbol as u8;
                    space += 32768 >> symbol;
                }
            }
            16 | 17 => {
                let (extra, base) = if symbol == 16 { (2, 3) } else { (3, 3) };
                let new = base + bits.bits(extra)?;
                let count = if repeat_code == symbol && repeat > 0 { ((repeat - 2) << extra) + new } else { new };
                let added = count - if repeat_code == symbol { repeat } else { 0 };
                repeat = count;
                repeat_code = symbol;
                if filled + added as usize > size {
                    return Err(format!("a prefix code whose repeats run past its alphabet of {size}"));
                }
                let value = if symbol == 16 { previous } else { 0 };
                for _ in 0..added {
                    lengths[filled] = value;
                    filled += 1;
                }
                if symbol == 16 {
                    space += added * (32768 >> value);
                }
                continue;
            }
            _ => return Err(format!("a code length symbol of {symbol}")),
        }
        repeat_code = 0;
    }
    if space != 32768 {
        return Err("a prefix code whose lengths do not fill its tree".to_string());
    }
    Code::from_lengths(&lengths)
}

/// A count such as NBLTYPES or NTREES, under the variable-length code of
/// section 9.2.
fn read_count(bits: &mut Bits<'_>) -> Result<usize, String> {
    if !bits.bit()? {
        return Ok(1);
    }
    let n = bits.bits(3)?;
    if n == 0 {
        return Ok(2);
    }
    Ok((1usize << n) + bits.bits(n)? as usize + 1)
}

/// A block count from its code and extra bits.
fn read_block_count(bits: &mut Bits<'_>, code: &Code) -> Result<u32, String> {
    let symbol = usize::from(code.decode(bits)?);
    if symbol >= 26 {
        return Err(format!("a block count code of {symbol}"));
    }
    Ok(COUNT_BASE[symbol] + bits.bits(COUNT_BITS[symbol])?)
}

/// A context map of `size` entries over `trees` prefix codes, section 7.3.
fn read_context_map(bits: &mut Bits<'_>, size: usize, trees: usize) -> Result<Vec<u8>, String> {
    let rle_max = if bits.bit()? { bits.bits(4)? as usize + 1 } else { 0 };
    let code = read_code(bits, trees + rle_max)?;
    let mut map = Vec::with_capacity(size);
    while map.len() < size {
        let symbol = usize::from(code.decode(bits)?);
        if symbol == 0 {
            map.push(0);
        } else if symbol <= rle_max {
            let run = (1usize << symbol) + bits.bits(symbol as u32)? as usize;
            if map.len() + run > size {
                return Err("a context map whose zero run runs past its size".to_string());
            }
            map.extend(std::iter::repeat_n(0u8, run));
        } else {
            map.push((symbol - rle_max) as u8);
        }
    }
    if bits.bit()? {
        let mut mtf: Vec<u8> = (0..=255).collect();
        for v in &mut map {
            let index = usize::from(*v);
            let value = mtf[index];
            mtf.copy_within(0..index, 1);
            mtf[0] = value;
            *v = value;
        }
    }
    Ok(map)
}

/// One block category: how many types its blocks have, and the codes a new
/// block's type and count are read with where it has more than one type.
struct Category {
    types: usize,
    type_code: Option<Code>,
    count_code: Option<Code>,
}

/// Where a category's symbols are in its blocks: the type of the block being
/// read, the type of the one before it, and how many symbols the block has
/// left.
#[derive(Clone, Copy)]
struct Block {
    current: usize,
    previous: usize,
    remaining: u32,
}

impl Category {
    fn read(bits: &mut Bits<'_>) -> Result<(Category, Block), String> {
        let types = read_count(bits)?;
        let mut category = Category { types, type_code: None, count_code: None };
        let mut block = Block { current: 0, previous: 1, remaining: 1 << 24 };
        if types >= 2 {
            let type_code = read_code(bits, types + 2)?;
            let count_code = read_code(bits, 26)?;
            block.remaining = read_block_count(bits, &count_code)?;
            category.type_code = Some(type_code);
            category.count_code = Some(count_code);
        }
        Ok((category, block))
    }

    /// The block after `block`, its type and count read from `bits`, and the
    /// reader after them; a category of one type has no block to read, and
    /// gives both back as they are. The block and the reader are taken and
    /// given back by value, so the caller's are never handed to a call and
    /// their fields can stay in registers.
    #[cold]
    #[inline(never)]
    fn switch<'a>(&self, mut block: Block, mut bits: Bits<'a>) -> Result<(Block, Bits<'a>), String> {
        if let (Some(type_code), Some(count_code)) = (&self.type_code, &self.count_code) {
            let symbol = usize::from(type_code.decode(&mut bits)?);
            let new = match symbol {
                0 => block.previous,
                1 => (block.current + 1) % self.types,
                _ => symbol - 2,
            };
            if new >= self.types {
                return Err(format!("a block type of {new} among {}", self.types));
            }
            block.previous = block.current;
            block.current = new;
            block.remaining = read_block_count(&mut bits, count_code)?;
        }
        Ok((block, bits))
    }

    /// The block type for the next symbol, a new block read where the count
    /// is spent. A category of one type reads no block, so its count only
    /// runs down, past zero too.
    #[inline(always)]
    fn next(&self, block: &mut Block, bits: &mut Bits<'_>) -> Result<usize, String> {
        if block.remaining == 0 {
            (*block, *bits) = self.switch(*block, *bits)?;
        }
        block.remaining = block.remaining.wrapping_sub(1);
        Ok(block.current)
    }
}

/// The ring of the four last distances.
struct Distances {
    ring: [u32; 4],
    pos: usize,
}

impl Distances {
    fn last(&self, back: usize) -> u32 {
        self.ring[(self.pos + 4 - back) & 3]
    }

    fn push(&mut self, d: u32) {
        self.ring[self.pos & 3] = d;
        self.pos += 1;
    }
}

/// Ferments the letter at `pos` of `word`, RFC 7932 section 8; how many
/// bytes the letter took.
fn ferment(word: &mut [u8], pos: usize) -> usize {
    let b = word[pos];
    if b < 192 {
        if b.is_ascii_lowercase() {
            word[pos] ^= 32;
        }
        1
    } else if b < 224 {
        if pos + 1 < word.len() {
            word[pos + 1] ^= 32;
        }
        2
    } else {
        if pos + 2 < word.len() {
            word[pos + 2] ^= 5;
        }
        3
    }
}

/// The dictionary word `index` of `length` under transform `id`.
fn dictionary_word(length: usize, index: usize, id: usize) -> Result<Vec<u8>, String> {
    let Some(&(prefix, kind, suffix)) = TRANSFORMS.get(id) else {
        return Err(format!("a dictionary transform of {id}, over 120"));
    };
    let start = DOFFSET[length] + index * length;
    let mut word = DICTIONARY[start..start + length].to_vec();
    match kind {
        IDENTITY => {}
        FERMENT_FIRST => {
            if !word.is_empty() {
                ferment(&mut word, 0);
            }
        }
        FERMENT_ALL => {
            let mut i = 0;
            while i < word.len() {
                i += ferment(&mut word, i);
            }
        }
        OMIT_FIRST..OMIT_LAST => {
            let k = usize::from(kind - OMIT_FIRST + 1);
            word = if k < word.len() { word[k..].to_vec() } else { Vec::new() };
        }
        _ => {
            let k = usize::from(kind - OMIT_LAST + 1);
            word.truncate(word.len().saturating_sub(k));
        }
    }
    let mut out = Vec::with_capacity(prefix.len() + word.len() + suffix.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(&word);
    out.extend_from_slice(suffix);
    Ok(out)
}

/// A brotli stream as read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decoded {
    pub out: Inflated,
    /// WBITS, the window's size as a power of two, less 16 bytes.
    pub window_bits: u32,
    /// How many meta-blocks the stream has, metadata ones among them.
    pub meta_blocks: usize,
}

/// The window size the stream header codes.
fn window_bits(bits: &mut Bits<'_>) -> Result<u32, String> {
    if !bits.bit()? {
        return Ok(16);
    }
    let n = bits.bits(3)?;
    if n != 0 {
        return Ok(17 + n);
    }
    let m = bits.bits(3)?;
    match m {
        0 => Ok(17),
        1 => Err("a window size pattern brotli does not define".to_string()),
        _ => Ok(8 + m),
    }
}

/// The bytes the brotli stream at the start of `data` holds.
///
/// # Errors
///
/// A window size pattern or any field the format does not define, a prefix
/// code that does not fill its tree, a distance of zero or a dictionary word
/// out of range, fill bits that are not zero, more bytes than a meta-block
/// states, or a stream that ends inside a meta-block, each naming the bit;
/// `TREX_SPILL` holding a value it does not take: each
/// [`ReadError::Invalid`]. Memory for the bytes, or a spill store, that the
/// system refuses: [`ReadError::Refused`].
pub fn decode(data: &[u8]) -> Result<Decoded, ReadError> {
    decode_placed(data, &Placement::Measured)
}

/// [`decode`], with `place` saying whether a meta-block's room is made
/// before its bytes are.
fn decode_placed(data: &[u8], place: &Placement) -> Result<Decoded, ReadError> {
    // The meta-blocks are read with their faults in words, which keeps the
    // loop as it is; what the system refused, where it refused something,
    // is kept beside them.
    let mut refused = None;
    meta_blocks(data, place, &mut refused).map_err(|words| match refused {
        Some(refused) => ReadError::Refused { refused, words },
        None => ReadError::Invalid(words),
    })
}

/// The meta-blocks of [`decode_placed`], each fault in words, with what the
/// system refused, where it refused something, kept in `refused`.
fn meta_blocks(data: &[u8], place: &Placement, refused: &mut Option<Refused>) -> Result<Decoded, String> {
    let mut bits = Bits::new(data);
    let mut decoded = Decoded { window_bits: window_bits(&mut bits)?, ..Decoded::default() };
    let window = (1u64 << decoded.window_bits) - 16;
    let mut distances = Distances { ring: [16, 15, 11, 4], pos: 4 };
    let out = &mut decoded.out;
    // The bytes made, moved into the output at the stream's end. A
    // meta-block's room is made for its own bytes alone, so the bytes move
    // into address space reserved for the most a stream of `data`'s length is
    // given room for once they reach a step: from there each meta-block's
    // room is backed in place, and none copies the bytes made before it.
    let mut bytes = Buffer::new();
    bytes.move_at_a_step(data.len().saturating_mul(crate::spill::ROOM_MULTIPLE));
    // The bit the next record's bits start at.
    let mut marked = 0usize;
    loop {
        decoded.meta_blocks += 1;
        let is_last = bits.bit()?;
        if is_last && bits.bit()? {
            bits.align("the end of the stream")?;
            record(out, &mut marked, 0, bits.pos());
            break;
        }
        let nibbles = match bits.bits(2)? {
            3 => 0,
            n => n + 4,
        };
        if nibbles == 0 {
            if bits.bit()? {
                return Err(format!("a metadata block with its reserved bit set at bit {}", bits.pos() - 1));
            }
            let skip_bytes = bits.bits(2)?;
            let mut skip = 0usize;
            for i in 0..skip_bytes {
                let byte = bits.bits(8)?;
                if i + 1 == skip_bytes && skip_bytes > 1 && byte == 0 {
                    return Err("a metadata length whose last byte is zero".to_string());
                }
                skip |= (byte as usize) << (8 * i);
            }
            if skip_bytes > 0 {
                skip += 1;
            }
            bits.align("metadata")?;
            if bits.byte_pos() + skip > data.len() {
                return Err(format!("metadata of {skip} bytes at byte {}, past the end", bits.byte_pos()));
            }
            bits.skip(skip);
            record(out, &mut marked, 0, bits.pos());
            if is_last {
                break;
            }
            continue;
        }
        let mut mlen = 0usize;
        for i in 0..nibbles {
            let nibble = bits.bits(4)?;
            if i + 1 == nibbles && nibbles > 4 && nibble == 0 {
                return Err("a meta-block length whose last nibble is zero".to_string());
            }
            mlen |= (nibble as usize) << (4 * i);
        }
        mlen += 1;
        if !is_last && bits.bit()? {
            bits.align("uncompressed bytes")?;
            let at = bits.byte_pos();
            let Some(raw) = data.get(at..at + mlen) else {
                return Err(format!("an uncompressed meta-block of {mlen} bytes at byte {at}, past the end"));
            };
            if let Err(memory) = bytes.try_extend_from_slice(raw) {
                let words = format!("room for an uncompressed meta-block of {mlen} bytes at byte {at}: {memory}");
                *refused = Some(memory);
                return Err(words);
            }
            bits.skip(mlen);
            record(out, &mut marked, mlen, bits.pos());
            continue;
        }
        let (literals, mut literal_block) = Category::read(&mut bits)?;
        let (commands, mut command_block) = Category::read(&mut bits)?;
        let (dists, mut distance_block) = Category::read(&mut bits)?;
        let npostfix = bits.bits(2)?;
        let ndirect = bits.bits(4)? << npostfix;
        let modes: Vec<u32> = (0..literals.types).map(|_| bits.bits(2)).collect::<Result<_, _>>()?;
        let ntrees_l = read_count(&mut bits)?;
        let literal_map = if ntrees_l >= 2 { read_context_map(&mut bits, 64 * literals.types, ntrees_l)? } else { vec![0u8; 64 * literals.types] };
        // Each literal block type's 64 entries of the context map, and the
        // one code the block type reads under all 64 contexts, where its
        // entries name one.
        let literal_maps = literal_map.as_chunks::<64>().0;
        let one_code: Vec<Option<u8>> = literal_maps.iter().map(|map| map.iter().all(|&tree| tree == map[0]).then_some(map[0])).collect();
        let ntrees_d = read_count(&mut bits)?;
        let distance_map = if ntrees_d >= 2 { read_context_map(&mut bits, 4 * dists.types, ntrees_d)? } else { vec![0u8; 4 * dists.types] };
        let literal_codes: Vec<Code> = (0..ntrees_l).map(|_| read_code(&mut bits, 256)).collect::<Result<_, _>>()?;
        let command_codes: Vec<Code> = (0..commands.types).map(|_| read_code(&mut bits, 704)).collect::<Result<_, _>>()?;
        let distance_alphabet = 16 + ndirect as usize + (48 << npostfix);
        let distance_codes: Vec<Code> = (0..ntrees_d).map(|_| read_code(&mut bits, distance_alphabet)).collect::<Result<_, _>>()?;
        record(out, &mut marked, 0, bits.pos());
        // The commands are read through a copy of the reader that no call
        // takes, so its fields can stay in registers; the copy is taken back
        // at the meta-block's end.
        let mut reader = bits;
        // The meta-block's bytes are written through a writer into room made
        // for them here, once its header has read: `end` is past the
        // meta-block's last byte. The room runs `OVERRUN` bytes further, for
        // what a copy's last step writes past its match, and no further than
        // [`room_ahead`] gives the bytes handed to this decode, since a
        // meta-block states its length whatever its stream holds. Where the
        // room is short of the meta-block, or the system refuses it, the
        // writer makes it as the bytes are written. `p1` and `p2` are the two
        // bytes before the next literal, the context it is read in.
        let end = bytes.len() + mlen;
        make_room(&mut bytes, room_ahead(end + OVERRUN, data.len()), place, refused)?;
        // Room for the meta-block's records, made ahead of them: a third as
        // many as its bytes and a few, more than any stream timed recorded
        // (hex at quality 5 the most, 0.30 for each byte), and no more than
        // one for each byte of the stream left, since a meta-block states its
        // length whatever its stream holds. A meta-block that records more
        // grows them as a vector grows; room the system refuses is said
        // through [`crate::trace::event`], and the records grow as they are
        // made.
        let more = (mlen / 3 + 4).min(data.len() - reader.byte_pos());
        if let Err(memory) = crate::spill::grow(&mut out.symbols, more, false) {
            crate::trace::event(format_args!("brotli: room for {more} records of a meta-block: {memory}; they grow as they are made"));
        }
        let (mut p1, mut p2) = last_two(&bytes);
        let mut made = Writer::new(&mut bytes);
        while made.len() < end {
            let at = made.len();
            let command_type = commands.next(&mut command_block, &mut reader)?;
            let code = usize::from(command_codes[command_type].decode(&mut reader)?);
            let cell = code >> 6;
            let (insert_base, copy_base) = match cell {
                0 | 2 => (0, 0),
                1 | 3 => (0, 8),
                4 => (8, 0),
                5 => (8, 8),
                6 => (0, 16),
                7 => (16, 0),
                8 => (8, 16),
                9 => (16, 8),
                _ => (16, 16),
            };
            let implicit_zero = code < 128;
            let insert_code = insert_base + ((code >> 3) & 7);
            let copy_code = copy_base + (code & 7);
            let insert_len = (INSERT_BASE[insert_code] + reader.bits(INSERT_BITS[insert_code])?) as usize;
            let copy_len = (COPY_BASE[copy_code] + reader.bits(COPY_BITS[copy_code])?) as usize;
            if insert_len > end - at {
                return Err(format!("a command inserting {insert_len} literals past the meta-block's {mlen} bytes"));
            }
            let mut left = insert_len;
            while left > 0 {
                let literal_type = literals.next(&mut literal_block, &mut reader)?;
                // This literal and as many after it as its block and the
                // command both hold are read as one run, written by the
                // writer into room made for the whole run: under one code
                // where every context of the block type reads the same one,
                // so no literal waits for the bytes before it and the two
                // bytes before the next literal are read once the run is
                // written, and otherwise under one context mode and one block
                // type's part of the context map, the two bytes before each
                // kept as they are written.
                let run = 1 + (left - 1).min(literal_block.remaining as usize);
                literal_block.remaining -= (run - 1) as u32;
                if let Some(tree) = one_code[literal_type] {
                    let code = &literal_codes[usize::from(tree)];
                    made.try_extend_with(run, |memory| refusal(memory, refused), || Ok(code.decode(&mut reader)? as u8))?;
                    (p1, p2) = last_two(made.as_slice());
                } else {
                    let lookup = &CONTEXT[(modes[literal_type] & 3) as usize];
                    let map = &literal_maps[literal_type];
                    made.try_extend_with(
                        run,
                        |memory| refusal(memory, refused),
                        || {
                            let context = usize::from(lookup[usize::from(p1)] | lookup[256 + usize::from(p2)]);
                            let tree = usize::from(map[context & 63]);
                            let byte = literal_codes[tree].decode(&mut reader)? as u8;
                            p2 = p1;
                            p1 = byte;
                            Ok(byte)
                        },
                    )?;
                }
                left -= run;
            }
            record(out, &mut marked, insert_len, reader.pos());
            let at = made.len();
            if at == end {
                break;
            }
            let distance = if implicit_zero {
                u64::from(distances.last(1))
            } else {
                let distance_type = dists.next(&mut distance_block, &mut reader)?;
                let context = copy_len.clamp(2, 5) - 2;
                let tree = usize::from(distance_map[4 * distance_type + context]);
                let dcode = u32::from(distance_codes[tree].decode(&mut reader)?);
                let d = if dcode < 16 {
                    let (back, delta): (usize, i64) = match dcode {
                        0..=3 => (dcode as usize + 1, 0),
                        4 => (1, -1),
                        5 => (1, 1),
                        6 => (1, -2),
                        7 => (1, 2),
                        8 => (1, -3),
                        9 => (1, 3),
                        10 => (2, -1),
                        11 => (2, 1),
                        12 => (2, -2),
                        13 => (2, 2),
                        14 => (2, -3),
                        _ => (2, 3),
                    };
                    let d = i64::from(distances.last(back)) + delta;
                    if d <= 0 {
                        return Err(format!("a short distance code of {dcode} giving a distance of {d}"));
                    }
                    d as u64
                } else if dcode < 16 + ndirect {
                    u64::from(dcode - 15)
                } else {
                    let ndistbits = 1 + ((dcode - ndirect - 16) >> (npostfix + 1));
                    let hcode = (dcode - ndirect - 16) >> npostfix;
                    let lcode = (dcode - ndirect - 16) & ((1 << npostfix) - 1);
                    let offset = ((2 + u64::from(hcode & 1)) << ndistbits) - 4;
                    let extra = u64::from(reader.bits(ndistbits)?);
                    ((offset + extra) << npostfix) + u64::from(lcode) + u64::from(ndirect) + 1
                };
                let max_distance = window.min(at as u64);
                if dcode != 0 && d <= max_distance {
                    distances.push(d as u32);
                }
                d
            };
            let max_distance = window.min(at as u64);
            if distance <= max_distance {
                if copy_len > end - at {
                    return Err(format!("a command copying {copy_len} bytes past the meta-block's {mlen} bytes"));
                }
                made.try_copy_back(distance as usize, copy_len).map_err(|memory| refusal(memory, refused))?;
                (p1, p2) = last_two(made.as_slice());
                record(out, &mut marked, copy_len, reader.pos());
            } else {
                if !(4..=24).contains(&copy_len) {
                    return Err(format!("a dictionary reference of {copy_len} bytes, outside 4 to 24"));
                }
                let word_id = distance - max_distance - 1;
                let of_its_length = 1u64 << NDBITS[copy_len];
                let index = (word_id % of_its_length) as usize;
                let transform = (word_id >> NDBITS[copy_len]) as usize;
                let word = dictionary_word(copy_len, index, transform)?;
                if word.len() > end - at {
                    return Err(format!("a dictionary word of {} bytes past the meta-block's {mlen} bytes", word.len()));
                }
                made.try_extend_from_slice(&word).map_err(|memory| refusal(memory, refused))?;
                (p1, p2) = last_two(made.as_slice());
                record(out, &mut marked, word.len(), reader.pos());
            }
        }
        made.finish();
        bits = reader;
        if is_last {
            bits.align("the end of the stream")?;
            record(out, &mut marked, 0, bits.pos());
            break;
        }
    }
    decoded.out.bytes = bytes;
    decoded.out.consumed = bits.byte_pos();
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes_of(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex")).collect()
    }

    /// A brotli stream of one uncompressed meta-block holding `made`, of 1 to
    /// 65,536 bytes, then the last meta-block, empty: a window of 16 bits,
    /// the block's length less one in four nibbles, its uncompressed bit and
    /// the fill to the byte, then its bytes, then the last block's two bits.
    fn uncompressed_stream(made: &[u8]) -> Vec<u8> {
        let header = ((made.len() as u32 - 1) << 4) | (1 << 20);
        let mut out = header.to_le_bytes()[..3].to_vec();
        out.extend_from_slice(made);
        out.push(0x03);
        out
    }

    /// The brotli streams `data` holds, one after another to its end.
    fn streams(data: &[u8]) -> Vec<Decoded> {
        let mut all = Vec::new();
        let mut at = 0;
        while at < data.len() {
            let one = decode(&data[at..]).expect("decodes");
            at += one.out.consumed;
            all.push(one);
        }
        all
    }

    /// What decodes made, on one line: the streams counted, their bytes and
    /// their entries, each counted and with its SHA-256, the bytes read, the
    /// first stream's window and the meta-blocks.
    fn what_was_made(made: &[Decoded]) -> String {
        let bytes: Vec<u8> = made.iter().flat_map(|d| d.out.bytes.iter().copied()).collect();
        let entries: Vec<u8> = made.iter().flat_map(|d| d.out.symbols.iter().flat_map(|s| s.to_le_bytes())).collect();
        format!(
            "{} streams\t{} bytes {}\t{} entries {}\tread {}\twindow {}\tmeta-blocks {}",
            made.len(),
            bytes.len(),
            crate::oracle::sha256_hex(&bytes),
            entries.len() / 4,
            crate::oracle::sha256_hex(&entries),
            made.iter().map(|d| d.out.consumed).sum::<usize>(),
            made.first().map_or(0, |d| d.window_bits),
            made.iter().map(|d| d.meta_blocks).sum::<usize>()
        )
    }

    #[test]
    fn the_dictionary_and_its_tables_are_the_rfcs() {
        assert_eq!(crate::inflate::crc32(DICTIONARY), 0x5136_CB04);
        assert_eq!(DOFFSET[24] + 24 * (1 << NDBITS[24]), DICTIONARY.len());
        assert_eq!(crate::inflate::crc32(&LUT0), 0x8E91_EFB7);
        assert_eq!(crate::inflate::crc32(&LUT1), 0xD01A_32F4);
        assert_eq!(crate::inflate::crc32(&LUT2), 0x0DD7_A0D6);
        let mut listed = Vec::new();
        for (prefix, kind, suffix) in TRANSFORMS {
            listed.extend_from_slice(prefix);
            listed.push(0);
            listed.push(kind);
            listed.extend_from_slice(suffix);
            listed.push(0);
        }
        assert_eq!((listed.len(), crate::inflate::crc32(&listed)), (648, 0x3D96_5F81));
        // Each mode's table gives the context section 7.1 defines for the
        // two bytes before a literal.
        for p1 in 0..256usize {
            for p2 in 0..256usize {
                let defined = [p1 & 0x3F, p1 >> 2, usize::from(LUT0[p1] | LUT1[p2]), (usize::from(LUT2[p1]) << 3) | usize::from(LUT2[p2])];
                for (mode, want) in defined.into_iter().enumerate() {
                    assert_eq!(usize::from(CONTEXT[mode][p1] | CONTEXT[mode][256 + p2]), want, "mode {mode} after {p2} and {p1}");
                }
            }
        }
        // The first word of length four, and a fermented form of it.
        assert_eq!(dictionary_word(4, 0, 0).expect("word"), b"time");
        assert_eq!(dictionary_word(4, 0, 9).expect("word"), b"Time");
        assert_eq!(dictionary_word(4, 0, 44).expect("word"), b"TIME");
        assert_eq!(dictionary_word(4, 0, 12).expect("word"), b"tim");
        assert_eq!(dictionary_word(4, 0, 5).expect("word"), b"time the ");
        assert!(dictionary_word(4, 0, 121).is_err());
    }

    #[test]
    fn the_canonical_code_follows_the_rfcs_example() {
        let code = Code::from_lengths(&[3, 3, 3, 3, 3, 2, 4, 4]).expect("builds");
        // F has the two-bit code 00, A 010, H 1111, each packed from its
        // most significant bit into a stream read low bit first.
        let mut bits = Bits::new(&[0b1110_1000, 0b0000_0001]);
        assert_eq!(code.decode(&mut bits).expect("F"), 5);
        assert_eq!(code.decode(&mut bits).expect("A"), 0);
        assert_eq!(code.decode(&mut bits).expect("H"), 7);
        assert!(Code::from_lengths(&[1, 1, 1]).is_err());
        assert!(Code::from_lengths(&[1, 2]).is_err());
        assert_eq!(alphabet_bits(256), 8);
        assert_eq!(alphabet_bits(704), 10);
        assert_eq!(alphabet_bits(26), 5);
    }

    #[test]
    fn a_literal_s_context_is_the_two_bytes_before_it_and_zero_before_the_first() {
        assert_eq!(last_two(b""), (0, 0));
        assert_eq!(last_two(b"a"), (b'a', 0));
        assert_eq!(last_two(b"ab"), (b'b', b'a'));
        assert_eq!(last_two(b"abc"), (b'c', b'b'));
    }

    #[test]
    fn a_stream_the_writer_is_refused_memory_for_is_refused_for_memory() {
        // The stream of 13 bytes that makes "abc" twelve times over, in one
        // compressed meta-block whose room of 51 bytes is a vector. Under a
        // ceiling over vectors of 16 bytes the room is refused, the writer
        // asks for room as it writes, past the ceiling too, and the decode is
        // refused for memory in the system's words, the refusal kept beside
        // them; without the ceiling, the bytes decode.
        let data = bytes_of("1b23000024c3c4c6a29b20a601");
        let ceiling = crate::spill::Ceiling::vectors(16);
        let refused = decode(&data);
        drop(ceiling);
        match refused {
            Ok(decoded) => panic!("{} bytes made past the ceiling", decoded.out.bytes.len()),
            Err(why) => {
                assert_eq!(why.kind(), crate::spill::ReadErrorKind::Memory, "{why}");
                let words = why.to_string();
                assert!(words.starts_with("the system refused ") && words.ends_with(" bytes of memory"), "{words}");
            }
        }
        match decode(&data) {
            Ok(decoded) => assert_eq!(decoded.out.bytes.len(), 36, "abc twelve times over"),
            Err(why) => panic!("{why}"),
        }
    }

    #[test]
    fn a_stream_whose_bytes_the_system_refuses_memory_for_is_refused_for_memory() {
        // An uncompressed meta-block of 300 bytes, then the last meta-block,
        // empty: under a ceiling over vectors of 100 bytes, the bytes' room
        // is the first vector to ask past it, and the decode is refused for
        // memory with the meta-block's words; without the ceiling, the bytes
        // decode.
        let made: Vec<u8> = (0..300u32).map(|k| (k * 7 + 1) as u8).collect();
        let data = uncompressed_stream(&made);
        let ceiling = crate::spill::Ceiling::vectors(100);
        let refused = decode(&data);
        drop(ceiling);
        match refused {
            Ok(decoded) => panic!("{} bytes made past the ceiling", decoded.out.bytes.len()),
            Err(why) => {
                assert_eq!(why.kind(), crate::spill::ReadErrorKind::Memory, "{why}");
                let words = why.to_string();
                assert!(words.starts_with("room for an uncompressed meta-block of 300 bytes at byte ") && words.ends_with(" bytes of memory"), "{words}");
            }
        }
        match decode(&data) {
            Ok(decoded) => assert!(decoded.out.bytes == made, "the bytes decode once the ceiling is gone"),
            Err(why) => panic!("{why}"),
        }
    }

    #[test]
    fn the_reader_gives_the_bits_in_order_through_every_refill() {
        // Each bit taken from its byte, and the reader's reads of every
        // width checked against them.
        let data: Vec<u8> = (0..40u32).map(|i| (i * 151 + 43) as u8).collect();
        let bit = |at: usize| u32::from(data[at / 8] >> (at % 8)) & 1;
        for step in [1u32, 2, 3, 5, 7, 8, 11, 13, 16, 17, 24] {
            let mut bits = Bits::new(&data);
            let mut at = 0usize;
            while at + step as usize <= data.len() * 8 {
                let want = (0..step).fold(0u32, |v, i| v | bit(at + i as usize) << i);
                assert_eq!(bits.bits(step).expect("inside the data"), want, "{step} bits at bit {at}");
                at += step as usize;
                assert_eq!(bits.pos(), at);
            }
            assert_eq!(bits.bits(0).expect("no bits"), 0);
            assert_eq!(bits.bits(24).expect_err("past the end"), format!("the stream ends at bit {at}"));
            assert_eq!(bits.pos(), at, "a refused read takes no bits");
        }
        // Whole bytes passed over from a byte's start.
        let mut bits = Bits::new(&data);
        assert_eq!(bits.bits(8).expect("a byte"), u32::from(data[0]));
        bits.skip(30);
        assert_eq!((bits.pos(), bits.byte_pos()), (31 * 8, 31));
        assert_eq!(bits.bits(16).expect("two bytes"), u32::from(data[31]) | u32::from(data[32]) << 8);
        // The fill bits to a byte's end have to be zero.
        let mut bits = Bits::new(&[0b0000_0101, 0xFF]);
        assert_eq!(bits.bits(3).expect("three bits"), 5);
        bits.align("a test").expect("zero fill bits");
        assert_eq!(bits.pos(), 8);
        let mut bits = Bits::new(&[0b0100_0101]);
        assert_eq!(bits.bits(3).expect("three bits"), 5);
        assert_eq!(bits.align("a test").expect_err("a set fill bit"), "the fill bits before a test at bit 3 are not zero");
    }

    #[test]
    fn a_code_longer_than_the_table_and_a_stream_cut_inside_a_code_read_bit_by_bit() {
        // Sixteen symbols with codes of 1 to 15 bits: symbol n is n ones and
        // a zero, and symbol 15 is fifteen ones.
        let code = Code::from_lengths(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 15]).expect("builds");
        // Symbols 10, 0, 15 and 2, then two fill bits, each read as symbol 0.
        let mut bits = Bits::new(&[0xFF, 0xF3, 0xFF, 0x1F]);
        let read: Vec<u16> = (0..6).map(|_| code.decode(&mut bits).expect("a symbol")).collect();
        assert_eq!(read, [10, 0, 15, 2, 0, 0]);
        assert_eq!(code.decode(&mut bits).expect_err("no bits left"), "the stream ends at bit 32");
        // Eight ones are no whole code: the read fails where the data ends.
        let mut bits = Bits::new(&[0xFF]);
        assert_eq!(code.decode(&mut bits).expect_err("cut"), "the stream ends at bit 8");
        // Ten ones and a zero, in two bytes.
        let mut bits = Bits::new(&[0xFF, 0x03]);
        assert_eq!((code.decode(&mut bits).expect("eleven bits"), bits.pos()), (10, 11));
        // A code of one symbol takes no bits, where the data has none too.
        let one = Code::from_lengths(&[0, 0, 7]).expect("builds");
        let mut bits = Bits::new(&[]);
        assert_eq!((one.decode(&mut bits).expect("the symbol"), bits.pos()), (2, 0));
    }

    /// Every brotli stream of google/brotli's test data, and every variant the
    /// oracle writes, decodes to what the brotli package gives; one the
    /// package refuses is refused here or ends before the data does.
    #[test]
    fn every_corpus_brotli_stream_decodes_as_the_oracle_decodes_it() {
        let mut checked = 0;
        for source in ["brotli", "brotli-written"] {
            for dump in crate::oracle::dumps(source) {
                let data = dump.data();
                let name = format!("{source}/{}", dump.name);
                match decode(&data) {
                    Ok(decoded) => match &dump.bytes {
                        Some((n, sha)) => {
                            assert_eq!((decoded.out.bytes.len(), &crate::oracle::sha256_hex(&decoded.out.bytes)), (*n, sha), "{name}");
                            assert_eq!(decoded.out.consumed, data.len(), "{name}: the bytes read");
                        }
                        None => assert!(decoded.out.consumed < data.len(), "{name}: read every byte where the oracle refuses it: {:?}", dump.error),
                    },
                    Err(why) => assert!(dump.bytes.is_none(), "{name}: {why}"),
                }
                checked += 1;
            }
        }
        assert!(checked >= 60, "{checked} files checked");
    }

    #[test]
    fn streams_decode_and_the_stream_ends_where_the_last_block_does() {
        // The brotli test suite's smallest streams: the empty stream in two
        // framings, one x, and the quick fox sentence.
        let empty = decode(&[0x06]).expect("decodes");
        assert_eq!((empty.out.bytes.len(), empty.out.consumed, empty.meta_blocks), (0, 1, 1));
        let empty_window = decode(&[0x81, 0x01]).expect("decodes");
        assert_eq!((empty_window.out.bytes.len(), empty_window.out.consumed), (0, 2));
        let x = decode(&bytes_of("0b00805803")).expect("decodes");
        assert_eq!((x.out.bytes.as_slice(), x.out.consumed), (&b"X"[..], 5));
        let x_stored = decode(&bytes_of("0000105803")).expect("decodes");
        assert_eq!(x_stored.out.bytes, b"X");
        let text = b"The quick brown fox jumps over the lazy dog";
        let fox = decode(&bytes_of("0b158054686520717569636b2062726f776e20666f78206a756d7073206f76657220746865206c617a7920646f6703")).expect("decodes");
        assert_eq!(fox.out.bytes, text);
        assert_eq!(fox.out.consumed, 47);
        assert_eq!(fox.out.symbols.iter().map(|s| (s >> 16) as usize).sum::<usize>(), 47 * 8);
        // Trailing bytes are left; a stream cut short is refused.
        let mut trailed = bytes_of("0b00805803");
        trailed.extend_from_slice(b"after");
        assert_eq!(decode(&trailed).expect("decodes").out.consumed, 5);
        let cut = decode(&bytes_of("0b0080")).expect_err("cut").to_string();
        assert!(cut.contains("past the end") || cut.contains("the stream ends"), "{cut}");
        assert!(decode(&[0x11]).is_err());
    }

    /// One round of where a brotli decode spends its time over the file
    /// `TREX_BROTLI_FIXTURE` names, one stream or several end to end, for a
    /// runner that calls it once a round and reads the box's load around each
    /// call: the decode of every stream, and a copy of the bytes they make as
    /// the control, in an order the round `TREX_ROUND` names rotates. Each arm
    /// prints its milliseconds. In round 0 a line before them gives what the
    /// decodes made, which a second pass has to make again. With
    /// `TREX_PROFILE_ARM` naming an arm, that arm alone runs
    /// `TREX_PROFILE_TIMES` times (20 when unset), for a profiler to sample.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_BROTLI_FIXTURE and TREX_ROUND"]
    fn where_a_decode_spends_its_time() {
        let path = std::env::var("TREX_BROTLI_FIXTURE").expect("TREX_BROTLI_FIXTURE names the file to time");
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
        let made = streams(&data);
        if round == 0 {
            assert_eq!(streams(&data), made, "a second pass makes the same");
            println!("made\t{}", what_was_made(&made));
        }
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 2] = [
            ("decode", Box::new(|| drop(std::hint::black_box(streams(&data))))),
            ("copy", Box::new(|| {
                for one in &made {
                    drop(std::hint::black_box(one.out.bytes.clone()));
                }
            })),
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

    /// Where the room for a meta-block's bytes is refused, every corpus
    /// stream decodes to the same bytes and entries, or is refused with the
    /// same words, as where the room is made.
    #[test]
    fn a_stream_decodes_alike_where_its_room_is_refused() {
        let mut checked = 0;
        for source in ["brotli", "brotli-written"] {
            for dump in crate::oracle::dumps(source) {
                let data = dump.data();
                let with_room = decode(&data);
                REFUSE_ROOM.set(true);
                let without = decode(&data);
                REFUSE_ROOM.set(false);
                assert_eq!(without, with_room, "{source}/{}", dump.name);
                checked += 1;
            }
        }
        assert!(checked >= 60, "{checked} files checked");
    }

    /// Where every structure spills no room is made, and every corpus stream
    /// decodes to the same bytes and entries, or is refused with the same
    /// words, as where the memory free is read.
    #[test]
    fn a_stream_decodes_alike_where_every_structure_spills() {
        let spill = Placement::Spill(std::env::temp_dir());
        let mut checked = 0;
        for source in ["brotli", "brotli-written"] {
            for dump in crate::oracle::dumps(source) {
                let data = dump.data();
                assert_eq!(decode_placed(&data, &spill), decode(&data), "{source}/{}", dump.name);
                checked += 1;
            }
        }
        assert!(checked >= 60, "{checked} files checked");
    }

    /// The room for a meta-block's bytes is made once its header has read,
    /// where the system gives it; a room the system refuses leaves the output
    /// as it was, with no room, and is no refusal of the stream: the writer
    /// makes room as the bytes are written, and the stream decodes to the
    /// same bytes as where its room is made. Under a ceiling over vectors of
    /// 16 bytes, the room of 51 bytes for the stream of 13 that makes "abc"
    /// twelve times over is refused.
    #[test]
    fn an_output_whose_room_the_system_refuses_is_lengthened_as_it_is_written() {
        let data = bytes_of("1b23000024c3c4c6a29b20a601");
        let with_room = decode(&data);
        let ceiling = crate::spill::Ceiling::vectors(16);
        let mut bytes = Buffer::new();
        let mut refused = None;
        let room = make_room(&mut bytes, 51, &Placement::Measured, &mut refused);
        drop(ceiling);
        room.expect("TREX_SPILL holds a value it takes");
        assert_eq!(bytes.capacity(), 0, "no room made past the ceiling");
        assert_eq!(refused, None, "a room refused is no refusal of the stream");
        REFUSE_ROOM.set(true);
        let without = decode(&data);
        REFUSE_ROOM.set(false);
        match &with_room {
            Ok(decoded) => assert_eq!(decoded.out.bytes.len(), 36, "abc twelve times over"),
            Err(why) => panic!("{why}"),
        }
        assert_eq!(without, with_room);
    }

    /// A meta-block states the bytes it makes ahead of them, whatever its
    /// stream holds. The room made for it is no more than
    /// [`ROOM_MULTIPLE`](crate::spill::ROOM_MULTIPLE) times the bytes handed
    /// to the decode: a stream of 13 bytes whose meta-block states 65,536 is
    /// refused where its bytes end, with a room of 13 times that multiple at
    /// most made first.
    #[test]
    fn a_meta_block_stating_more_than_its_stream_holds_is_given_room_by_the_bytes_handed_over() {
        // The stream of 13 bytes that makes "abc" twelve times over, with
        // its meta-block's length of 36 less one, in the second and third
        // bytes, set to 65,536 less one.
        let stating = bytes_of("1bffff0024c3c4c6a29b20a601");
        let before = ROOMS.get();
        let refused = decode(&stating).expect_err("the stream ends inside its meta-block");
        let room = ROOMS.get().1 - before.1;
        let most = crate::spill::ROOM_MULTIPLE * stating.len();
        assert!(room <= most, "{room} bytes of room for a stream of {} bytes, where {most} is the most: {refused}", stating.len());
    }

    /// Many small streams end to end in one file, each decoded from its first
    /// byte to the file's end and every output kept, as a timing round keeps
    /// them: the outputs together hold little more room than the bytes and
    /// entries they made. A vector that grows as it is pushed onto holds
    /// under twice its length, and a meta-block's room is its length and the
    /// copy's overrun. A decoder that asks room by the data left asks it
    /// again for every stream that follows, and this file of 6,656 bytes
    /// shows it with a few megabytes.
    #[test]
    fn many_small_streams_hold_little_room_past_what_they_made() {
        // What the reference coder at quality 5 makes of "abc" twelve times
        // over, one compressed meta-block in 13 bytes, 512 times end to end.
        let one = bytes_of("1b23000024c3c4c6a29b20a601");
        let data: Vec<u8> = one.iter().copied().cycle().take(one.len() * 512).collect();
        let made = streams(&data);
        assert_eq!(made.len(), 512);
        assert!(made.iter().all(|d| d.out.bytes == b"abc".repeat(12)), "each stream makes abc twelve times over");
        let lengths: usize = made.iter().map(|d| d.out.bytes.len() + 4 * d.out.symbols.len()).sum();
        let rooms: usize = made.iter().map(|d| d.out.bytes.capacity() + 4 * d.out.symbols.capacity()).sum();
        assert!(rooms <= 2 * lengths + 64 * made.len(), "{rooms} bytes of room held for the {lengths} bytes {} streams made", made.len());
    }

    /// Each corpus stream's records cover it: the bits they took add up to the
    /// bits its bytes hold and the bytes they made to the bytes made, so the
    /// map a lens draws from them runs over every bit and every byte.
    #[test]
    fn every_corpus_stream_s_records_add_up_to_its_bits_and_its_bytes() {
        let mut checked = 0;
        for source in ["brotli", "brotli-written"] {
            // The streams the oracle makes bytes of; those it refuses make
            // none to record.
            for dump in crate::oracle::dumps(source).into_iter().filter(|d| d.bytes.is_some()) {
                let decoded = decode(&dump.data()).unwrap_or_else(|why| panic!("{source}/{}: {why}", dump.name));
                let bits: usize = decoded.out.symbols.iter().map(|s| (s >> 16) as usize).sum();
                let made: usize = decoded.out.symbols.iter().map(|s| (s & 0xFFFF) as usize).sum();
                assert_eq!((made, bits), (decoded.out.bytes.len(), decoded.out.consumed * 8), "{source}/{}", dump.name);
                checked += 1;
            }
        }
        assert!(checked >= 40, "{checked} streams checked");
    }

    /// A stream that makes megabytes has its bytes in address space reserved
    /// for them, which each meta-block's room backs in place, so no
    /// meta-block copies the bytes made before it; one that makes a fraction
    /// of a megabyte keeps them in a vector. Each makes the bytes the oracle
    /// gives, which the corpus's own test holds.
    #[test]
    fn bytes_past_a_megabyte_are_made_in_reserved_address_space() {
        use crate::spill::REGION_STEP;
        let (mut over, mut under) = (0, 0);
        // The streams the oracle makes bytes of; those it refuses make none to
        // hold.
        for dump in crate::oracle::dumps("brotli-written").into_iter().filter(|d| d.bytes.is_some()) {
            let data = dump.data();
            let decoded = decode(&data).unwrap_or_else(|why| panic!("{}: {why}", dump.name));
            let made = decoded.out.bytes.len();
            if made >= 2 * REGION_STEP {
                assert!(decoded.out.bytes.is_reserved(), "{}: {made} bytes in a vector", dump.name);
                over += 1;
            } else if made < REGION_STEP / 2 {
                assert!(!decoded.out.bytes.is_reserved(), "{}: {made} bytes in reserved address space", dump.name);
                under += 1;
            }
        }
        assert!(over >= 1 && under >= 1, "{over} streams over two megabytes and {under} under half of one");
    }

    /// One round of what the room for a decode's bytes costs alone, over the
    /// file `TREX_BROTLI_FIXTURE` names: the room each stream's bytes are
    /// written into, made as the decode makes it; a room of the same length
    /// with every byte written; the decode; and the decode with every room
    /// refused, in an order the round `TREX_ROUND` names rotates. Each arm
    /// prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_BROTLI_FIXTURE and TREX_ROUND"]
    fn what_the_room_alone_costs() {
        let path = std::env::var("TREX_BROTLI_FIXTURE").expect("TREX_BROTLI_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let data = std::fs::read(&path).expect("the fixture reads");
        let sizes: Vec<usize> = streams(&data).iter().map(|d| d.out.bytes.len() + OVERRUN).collect();
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 4] = [
            ("room", Box::new(|| {
                for &size in &sizes {
                    let mut bytes = Buffer::new();
                    make_room(&mut bytes, size, &Placement::Measured, &mut None).expect("TREX_SPILL holds a value it takes");
                    drop(std::hint::black_box(bytes));
                }
            })),
            ("room filled", Box::new(|| {
                for &size in &sizes {
                    drop(std::hint::black_box(vec![1u8; size]));
                }
            })),
            ("decode", Box::new(|| drop(std::hint::black_box(streams(&data))))),
            ("decode, room refused", Box::new(|| {
                REFUSE_ROOM.set(true);
                let made = streams(&data);
                REFUSE_ROOM.set(false);
                drop(std::hint::black_box(made));
            })),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// One round of what a decode spends on the files of the corpus that are
    /// not brotli streams, which detection runs it over: every file under
    /// `TREX_CORPUS` is read and its decode timed, and the times of the
    /// refused files are added up, once as the decode is and once with every
    /// room refused, in an order the round `TREX_ROUND` names rotates. Each
    /// arm prints its milliseconds. Round 0 also prints how many files were
    /// refused, how many of them had a room made first, and the rooms' bytes.
    #[test]
    #[ignore = "a timing round over the corpus TREX_CORPUS names, by TREX_ROUND"]
    fn where_refused_files_spend_their_time() {
        let root = std::env::var("TREX_CORPUS").expect("TREX_CORPUS names the corpus");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let mut files = Vec::new();
        let mut folders = vec![std::path::PathBuf::from(root)];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("a folder of the corpus lists") {
                let path = entry.expect("an entry of the folder reads").path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        files.sort();
        // One pass over the files: the milliseconds the refused ones took,
        // how many were refused, how many of those had a room made, the
        // rooms' bytes together and the largest room.
        let pass = |refuse: bool| {
            let (mut ms, mut refused, mut roomed, mut room_bytes, mut largest) = (0.0f64, 0usize, 0usize, 0usize, 0usize);
            for path in &files {
                let data = std::fs::read(path).expect("a corpus file reads");
                let before = ROOMS.get();
                REFUSE_ROOM.set(refuse);
                let clock = std::time::Instant::now();
                let read = decode(&data);
                let took = clock.elapsed().as_secs_f64() * 1e3;
                REFUSE_ROOM.set(false);
                let after = ROOMS.get();
                if read.is_err() {
                    ms += took;
                    refused += 1;
                    if after.0 != before.0 {
                        roomed += 1;
                        room_bytes += after.1 - before.1;
                        largest = largest.max(after.1 - before.1);
                    }
                }
            }
            (ms, refused, roomed, room_bytes, largest)
        };
        if round == 0 {
            let (ms, refused, roomed, room_bytes, largest) = pass(false);
            println!("refused\t{refused} of {} files in {ms:.3} ms\t{roomed} had a room made\t{room_bytes} bytes of room\tthe largest {largest}", files.len());
        }
        for k in 0..2 {
            let refuse = (round + k) % 2 == 1;
            let (ms, ..) = pass(refuse);
            println!("arm\trefused files{}\t{ms:.3}", if refuse { ", room refused" } else { "" });
        }
    }

    /// What a decode gives for the file `TREX_BROTLI_FIXTURE` names where the
    /// file is cut short and where one of its bytes is changed, both in
    /// memory, at `TREX_CUTS` evenly spaced places (30 when unset) and at the
    /// file's first and last bytes. One line a place and kind: the error, or
    /// what the decode of the first stream made where it reads. Two builds
    /// that print the same lines refuse the same streams with the same words.
    #[test]
    #[ignore = "the errors of a fixture named by TREX_BROTLI_FIXTURE, cut short and changed"]
    fn what_a_cut_stream_is_refused_with() {
        let path = std::env::var("TREX_BROTLI_FIXTURE").expect("TREX_BROTLI_FIXTURE names the file to cut");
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
            Ok(made) => println!("{kind}\t{place}\tmade\t{}", what_was_made(std::slice::from_ref(&made))),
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
