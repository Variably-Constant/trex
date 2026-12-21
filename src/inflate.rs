//! Inflate: a deflate stream (RFC 1951) decoded into the bytes it encodes,
//! under the gzip (RFC 1952) and zlib (RFC 1950) framings, with each
//! symbol's reach recorded so a byte made can be traced to the bits of the
//! literal or the match that made it. The readers in this crate that take a
//! stream's bytes alone, a ZIP member's or a TIFF strip's, run the same
//! decode compiled without that record.
//!
//! A stream is a sequence of blocks: stored, with its bytes as they are;
//! fixed, coded with the Huffman codes the standard fixes; or dynamic, coded
//! with the codes its header gives. A match copies bytes made earlier, from
//! up to 32 768 bytes back. gzip wraps one or more streams, each with a header
//! that may name the file and a trailer with the CRC-32 and the size of the
//! bytes; zlib wraps one with a two-byte header and an Adler-32 trailer. Both
//! checks are made, and a stream whose check fails is refused naming the
//! byte.
//!
//! The bytes are made in a [`Buffer`]. A stream whose first room is a
//! megabyte or more is made in address space reserved for all deflate can
//! make from its input and backed by memory as it is written: it holds what
//! it makes, whatever its container states, and its bytes are never moved to
//! make room. A smaller one is made in a vector. Where the system refuses
//! the memory for the bytes or their entries, the decode stops, and its
//! error says what the system refused and the byte the reading had reached.
//!
//! The bits are read through a 64-bit buffer refilled eight bytes at a time,
//! a code is decoded by one lookup in a table of the next ten bits where it is
//! that short and bit by bit where it is longer, a match is copied in runs,
//! and the CRC-32 takes eight bytes a step through sliced tables: 450 MB/s of
//! output on a 56 MB gzip of this crate's source, against the system zlib's
//! 466.
//!
//! ```
//! use trex::inflate::{gunzip, zlib};
//!
//! let packed = zlib(b"\x78\x9c\xcb\x48\xcd\xc9\xc9\x57\xc8\x40\x27\xb9\x00\x70\xbe\x08\xbb").expect("a zlib stream");
//! assert_eq!(packed.bytes, b"hello hello hello hello\n");
//! let member = gunzip(b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x02\xff\xcb\x48\xcd\xc9\xc9\x57\xc8\x40\x27\xb9\x00\x00\x88\x59\x0b\x18\x00\x00\x00").expect("a gzip stream");
//! assert_eq!(member.bytes, b"hello hello hello hello\n");
//! ```

use std::fmt;

use crate::ahead;
use crate::spill::{Buffer, REGION_STEP, Refused};

/// Why a stream could not be read, and the byte of the input the reading
/// was at: what is wrong with the stream there, or what the system refused
/// the reading where it refused the memory for the bytes it made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InflateError {
    /// The byte of the input.
    pub at: usize,
    /// What is wrong there.
    pub what: &'static str,
    /// What the system refused the reading, where it refused it; the stream
    /// may be sound.
    pub refused: Option<Refused>,
}

impl fmt::Display for InflateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.refused {
            Some(refused) => write!(f, "{refused} at byte {}", self.at),
            None => write!(f, "{} at byte {}", self.what, self.at),
        }
    }
}

impl std::error::Error for InflateError {}

/// The error of a reading the system refused `refused` at byte `at` of the
/// input.
#[cold]
#[inline(never)]
fn refusal_at(at: usize, refused: Refused) -> InflateError {
    InflateError { at, what: "memory the system refused", refused: Some(refused) }
}

impl InflateError {
    /// This error, of a stream that starts at byte `start` of the input,
    /// naming the byte of the input.
    #[cold]
    #[inline(never)]
    pub(crate) fn in_input(self, start: usize) -> InflateError {
        InflateError { at: start + self.at, ..self }
    }
}

/// The bytes a compressed stream decodes to, and how they were made: a deflate
/// stream's symbols, or the symbols, chunks or blocks of the other decoders,
/// which record what they read the same way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inflated {
    /// The bytes made, in the buffer the decoder made them in: it reads as
    /// a slice, [`Buffer::into_vec`] gives them as a vector, and
    /// [`crate::spill::Bytes`] takes it with no copy.
    pub bytes: Buffer,
    /// One entry a symbol, in order: how many bytes it made in the low
    /// sixteen bits, and how many bits of the input its code took in the
    /// high sixteen. A block's header and a stored block's bytes are entries
    /// too, so the entries' bits add up to the stream's.
    pub symbols: Vec<u32>,
    /// How many bytes of the input the stream took, its last block padded
    /// to a byte.
    pub consumed: usize,
}

impl Inflated {
    /// Records that `read_bits` bits of input made `made` bytes, in entries
    /// that fit.
    #[inline]
    pub(crate) fn advance(&mut self, mut made: usize, mut read_bits: usize) {
        loop {
            let m = made.min(0xFFFF);
            let r = read_bits.min(0xFFFF);
            self.symbols.push((r as u32) << 16 | m as u32);
            made -= m;
            read_bits -= r;
            if made == 0 && read_bits == 0 {
                return;
            }
        }
    }

    /// [`Inflated::advance`], or what the system refused the entries, with
    /// the entries made before it kept.
    ///
    /// # Errors
    ///
    /// [`Refused::Memory`] where the system refuses the memory for an entry.
    pub(crate) fn try_advance(&mut self, mut made: usize, mut read_bits: usize) -> Result<(), Refused> {
        loop {
            let m = made.min(0xFFFF);
            let r = read_bits.min(0xFFFF);
            crate::spill::grow(&mut self.symbols, 1, false)?;
            self.symbols.push((r as u32) << 16 | m as u32);
            made -= m;
            read_bits -= r;
            if made == 0 && read_bits == 0 {
                return Ok(());
            }
        }
    }
}

/// The bits of a stream, least significant first, through a 64-bit buffer.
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

    /// Whether eight bytes of the input are unread, for
    /// [`Bits::refill_word`] to read.
    #[inline(always)]
    fn has_word(&self) -> bool {
        self.fed + 8 <= self.data.len()
    }

    /// Fills the buffer to 56 bits or more from the next eight bytes of the
    /// input, which [`Bits::has_word`] has shown are there. The bits held
    /// keep their places. Fewer than 64 bits are held when eight bytes are
    /// unread: the buffer is full only after bytes fed one at a time, near
    /// the end.
    #[inline(always)]
    fn refill_word(&mut self) {
        let word = u64::from_le_bytes(self.data[self.fed..self.fed + 8].try_into().expect("eight bytes"));
        self.buffer |= word << self.count;
        let take = (63 - self.count) >> 3;
        self.fed += take as usize;
        self.count += take * 8;
    }

    /// Fills the buffer to at least 56 bits where the input has them: eight
    /// bytes at a time, and one at a time near the end.
    #[inline(always)]
    fn refill(&mut self) {
        if self.count <= 56 && self.has_word() {
            self.refill_word();
            return;
        }
        while self.count <= 56 && self.fed < self.data.len() {
            self.buffer |= u64::from(self.data[self.fed]) << self.count;
            self.fed += 1;
            self.count += 8;
        }
    }

    /// How many bits of the input have been read.
    #[inline(always)]
    fn pos(&self) -> usize {
        self.fed * 8 - self.count as usize
    }

    /// The byte after the last bit read.
    fn byte(&self) -> usize {
        self.pos().div_ceil(8)
    }

    #[inline(always)]
    fn bits(&mut self, n: u32) -> Result<u32, InflateError> {
        if n == 0 {
            return Ok(0);
        }
        if self.count < n {
            self.refill();
            if self.count < n {
                return Err(InflateError { at: self.data.len(), what: "the stream ends inside a code", refused: None });
            }
        }
        let value = (self.buffer & ((1u64 << n) - 1)) as u32;
        self.buffer >>= n;
        self.count -= n;
        Ok(value)
    }

    /// Reads to the next byte boundary, empties the buffer, and gives the
    /// byte position there, for reading bytes directly.
    fn drain(&mut self) -> usize {
        let extra = self.count & 7;
        self.buffer >>= extra;
        self.count -= extra;
        let unread = (self.count >> 3) as usize;
        let at = self.fed - unread;
        self.buffer = 0;
        self.count = 0;
        self.fed = at;
        at
    }
}

/// How many bits of a code one table lookup decodes.
const FAST_BITS: u32 = 10;

/// A canonical Huffman code: a lookup table over the next ten bits for the
/// codes that short, and the counts and symbols in code order for the longer
/// ones, with how many extra bits follow each symbol's code.
struct Huffman {
    /// Indexed by the next ten bits as read: the symbol in the high sixteen
    /// bits, the code's length in bits 5 to 8, and in the low five the code's
    /// length and its extra bits together; zero where the code is longer.
    fast: Box<[u32; 1 << FAST_BITS]>,
    count: [u16; 16],
    symbol: Vec<u16>,
    /// The first symbol whose code extra bits follow.
    extra_from: usize,
    /// How many extra bits follow the code of each symbol from `extra_from` on.
    extra: &'static [u8],
}

impl Huffman {
    /// The code whose symbols have `lengths`, zero for a symbol with no code,
    /// the code of each symbol from `extra_from` on followed by as many extra
    /// bits as `extra` gives it.
    fn build(lengths: &[u8], at: usize, extra_from: usize, extra: &'static [u8]) -> Result<Huffman, InflateError> {
        let mut count = [0u16; 16];
        for &len in lengths {
            count[usize::from(len)] += 1;
        }
        count[0] = 0;
        let mut left = 1i32;
        for &c in &count[1..] {
            left = (left << 1) - i32::from(c);
            if left < 0 {
                return Err(InflateError { at, what: "a Huffman code with more codes than its lengths allow", refused: None });
            }
        }
        let mut offsets = [0u16; 16];
        for len in 1..15 {
            offsets[len + 1] = offsets[len] + count[len];
        }
        let mut symbol = vec![0u16; lengths.len()];
        let mut next = offsets;
        for (sym, &len) in lengths.iter().enumerate() {
            if len != 0 {
                symbol[usize::from(next[usize::from(len)])] = sym as u16;
                next[usize::from(len)] += 1;
            }
        }
        // The codes in canonical order, each reversed into the table, since
        // a code's first bit comes first in the stream and the buffer's low
        // bit is the next bit read.
        let mut fast = Box::new([0u32; 1 << FAST_BITS]);
        let mut code = 0u32;
        for len in 1..=FAST_BITS {
            let first = usize::from(offsets[len as usize]);
            for i in 0..usize::from(count[len as usize]) {
                let sym = symbol[first + i];
                let total = len + Huffman::extra_of(extra_from, extra, sym);
                let entry = u32::from(sym) << 16 | len << 5 | total;
                let reversed = (code + i as u32).reverse_bits() >> (32 - len);
                let mut slot = reversed as usize;
                while slot < fast.len() {
                    fast[slot] = entry;
                    slot += 1 << len;
                }
            }
            code = (code + u32::from(count[len as usize])) << 1;
        }
        Ok(Huffman { fast, count, symbol, extra_from, extra })
    }

    /// How many extra bits follow the code of `sym`, where they follow the
    /// codes of the symbols from `extra_from` on, as many as `extra` gives.
    fn extra_of(extra_from: usize, extra: &[u8], sym: u16) -> u32 {
        match usize::from(sym).checked_sub(extra_from).and_then(|i| extra.get(i)) {
            Some(&n) => u32::from(n),
            None => 0,
        }
    }

    /// The next symbol of `bits`.
    #[inline(always)]
    fn decode(&self, bits: &mut Bits<'_>) -> Result<u16, InflateError> {
        if bits.count < 15 {
            bits.refill();
        }
        let entry = self.fast[(bits.buffer & ((1 << FAST_BITS) - 1)) as usize];
        let len = entry >> 5 & 15;
        if len != 0 && len <= bits.count {
            bits.buffer >>= len;
            bits.count -= len;
            return Ok((entry >> 16) as u16);
        }
        // decode_long reads a copy of the reader and the copy is taken back,
        // so the caller's reader is never handed to a call and its fields can
        // stay in registers.
        let mut copy = *bits;
        let symbol = self.decode_long(&mut copy);
        *bits = copy;
        symbol
    }

    /// The table's entry for the next code of `bits`, read after a refill
    /// where fewer than `most` bits are held: what [`Huffman::take`] reads the
    /// code from. `most` is the most bits a code in the table and its extra
    /// bits take together.
    #[inline(always)]
    fn peek(&self, bits: &mut Bits<'_>, most: u32) -> u32 {
        if bits.count < most {
            bits.refill();
        }
        self.fast[(bits.buffer & ((1 << FAST_BITS) - 1)) as usize]
    }

    /// The next symbol of `bits` and the value of the extra bits after its
    /// code, from `entry`, which [`Huffman::peek`] read with no bit read
    /// since. Where the table has the code and the buffer has the code and
    /// its extra bits, one shift takes both off and the value is read
    /// from the bits before the shift, off the buffer's path from one code to
    /// the next; otherwise the symbol is decoded and its extra bits read after
    /// it.
    #[inline(always)]
    fn take(&self, bits: &mut Bits<'_>, entry: u32) -> Result<(u16, u32), InflateError> {
        let total = entry & 31;
        if total != 0 && total <= bits.count {
            let value = ((bits.buffer & ((1 << total) - 1)) >> (entry >> 5 & 15)) as u32;
            bits.buffer >>= total;
            bits.count -= total;
            return Ok(((entry >> 16) as u16, value));
        }
        let sym = self.decode(bits)?;
        let value = bits.bits(Huffman::extra_of(self.extra_from, self.extra, sym))?;
        Ok((sym, value))
    }

    /// The next symbol of `bits` and the value of the extra bits after its
    /// code: [`Huffman::peek`], then [`Huffman::take`].
    #[inline(always)]
    fn decode_with_extra(&self, bits: &mut Bits<'_>, most: u32) -> Result<(u16, u32), InflateError> {
        let entry = self.peek(bits, most);
        self.take(bits, entry)
    }

    /// A code of more than ten bits, or one at the end of the input, bit by
    /// bit.
    fn decode_long(&self, bits: &mut Bits<'_>) -> Result<u16, InflateError> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for &c in &self.count[1..] {
            code |= bits.bits(1)? as i32;
            let count = i32::from(c);
            if code - count < first {
                return Ok(self.symbol[(index + (code - first)) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(InflateError { at: bits.byte(), what: "a code the block's Huffman code does not have", refused: None })
    }
}

const LENGTH_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LENGTH_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DISTANCE_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DISTANCE_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
/// The order in which the code length code's lengths are written.
const CODE_LENGTH_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// The bytes the deflate stream at the start of `data` decodes to.
///
/// # Errors
///
/// A stream that ends inside a code, a block of the reserved type, a stored
/// block whose length and its complement disagree or that is cut short, a
/// code the block's Huffman code does not have, or a match reaching before
/// the start, each naming the byte; or the memory for the bytes or their
/// entries the system refused, in [`InflateError::refused`], naming the
/// byte the reading had reached.
pub fn inflate(data: &[u8]) -> Result<Inflated, InflateError> {
    inflate_with::<true>(data, Room::ByRatio, false)
}

/// The bytes [`inflate`] makes and no record of how they were made, for a
/// reader that takes the bytes alone, as a vector: their first room is the
/// size the stream's container states, `size`, where deflate can make that
/// much from `data`, and no more than a stream of that input is given
/// ahead.
///
/// # Errors
///
/// What [`inflate`] refuses, naming the same byte.
pub(crate) fn inflate_stated_bytes(data: &[u8], size: usize) -> Result<Vec<u8>, InflateError> {
    Ok(inflate_with::<false>(data, Room::Stated(size), true)?.bytes.into_vec())
}

/// The bytes [`inflate`] makes and how many of `data` the stream took, with
/// no record of how they were made, for a reader that takes only those.
///
/// # Errors
///
/// What [`inflate`] refuses, naming the same byte.
pub(crate) fn inflate_bytes(data: &[u8]) -> Result<Inflated, InflateError> {
    inflate_with::<false>(data, Room::ByRatio, false)
}

/// [`inflate`], its first room by `room`. Where `MAP` is false the symbols
/// are not recorded: [`Inflated::symbols`] is left empty and no room is made
/// for it, and the bytes, the length read and every error are the same.
/// Where `as_vector`, the caller takes the bytes as a vector, so the first
/// room is made in one, which it then takes with no copy.
fn inflate_with<const MAP: bool>(data: &[u8], room: Room, as_vector: bool) -> Result<Inflated, InflateError> {
    let (first, ratio) = room.first(data.len());
    let mut symbols = Vec::new();
    if MAP {
        crate::spill::grow(&mut symbols, data.len(), true).map_err(|refused| refusal_at(0, refused))?;
    }
    let bytes = room_of(first, data.len(), as_vector).map_err(|refused| refusal_at(0, refused))?;
    let mut out = Inflated { bytes, symbols, consumed: 0 };
    out.consumed = inflate_into::<MAP>(data, &mut out, ratio)?;
    out.bytes.trim();
    Ok(out)
}

/// The most bytes deflate makes from one byte of input: a match of 258
/// bytes takes two bits at the least, its length code and its distance code
/// each one bit in a block whose codes give them so.
const MOST_PER_BYTE: usize = 1032;

/// Where a stream's first room for its bytes comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Room {
    /// Four bytes a byte of input, made larger at a block's end by the ratio
    /// the stream has shown.
    ByRatio,
    /// The stream's own size as its container states it. Believed where
    /// deflate can make that much from the input: the room is that and the
    /// [`ahead::OVERRUN`] bytes a copy's steps may write past its end, and
    /// the ratio is not read. A believed size past the room a stream of
    /// that input is given ahead is given that room, and the buffer makes
    /// more as it fills. A size past what the input can make is not
    /// believed, and the room is made by the ratio.
    Stated(usize),
}

impl Room {
    /// The first room for a stream of `input` bytes, no more than
    /// [`crate::spill::room_ahead`] gives that input, and whether the ratio
    /// is read at each block's end.
    fn first(self, input: usize) -> (usize, bool) {
        let (asked, ratio) = match self {
            Room::Stated(size) if size <= input.saturating_mul(MOST_PER_BYTE) => (size.saturating_add(ahead::OVERRUN), false),
            Room::Stated(_) | Room::ByRatio => (input.saturating_mul(4), true),
        };
        (crate::spill::room_ahead(asked, input), ratio)
    }
}

/// An empty buffer for the bytes of a stream of `input` bytes whose first
/// room is `first`. A first room of [`REGION_STEP`] or more is address space
/// reserved for all deflate can make from the input, backed by memory as it
/// is written, so the stream holds what it makes and its bytes never move.
/// A smaller one is a vector with room for `first` bytes, or for four bytes
/// a byte of `input` where the system refuses that much: under that size
/// the allocator's own memory is at hand, and address space is four calls
/// into the system to reserve, back and give back. The vector moves its
/// bytes into address space reserved the same way, once, when it would grow
/// to a step, so a stream whose first block outgrows a megabyte is not
/// copied again each time its room doubles. Where `vector` is set, for a
/// caller that takes the bytes as a vector, the room is a vector that stays
/// one, as it is where the system has no address space to reserve.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room for four bytes a
/// byte of `input` too.
fn room_of(first: usize, input: usize, vector: bool) -> Result<Buffer, Refused> {
    let most = input.saturating_mul(MOST_PER_BYTE).saturating_add(ahead::OVERRUN);
    if !vector
        && first >= REGION_STEP
        && let Some(reserved) = Buffer::reserved(most)
    {
        return Ok(reserved);
    }
    let mut bytes = Buffer::new();
    if bytes.try_reserve_exact(first).is_err() {
        bytes.try_reserve_exact(input.saturating_mul(4))?;
    }
    if !vector {
        bytes.move_at_a_step(most);
    }
    Ok(bytes)
}

/// The literal and length code and the distance code of a block whose kind
/// is `kind`: the codes the standard fixes for kind 1, and for kind 2 the
/// codes the block's header gives, which `bits` reads past.
///
/// # Errors
///
/// What [`inflate`] refuses of a block's header, naming the byte it does.
#[inline(always)]
fn block_tables(bits: &mut Bits<'_>, kind: u32) -> Result<(Huffman, Huffman), InflateError> {
    if kind == 1 {
        let mut lengths = [0u8; 288];
        lengths[..144].fill(8);
        lengths[144..256].fill(9);
        lengths[256..280].fill(7);
        lengths[280..].fill(8);
        let literals = Huffman::build(&lengths, bits.byte(), 257, &LENGTH_EXTRA)?;
        let distances = Huffman::build(&[5u8; 30], bits.byte(), 0, &DISTANCE_EXTRA)?;
        return Ok((literals, distances));
    }
    let at = bits.byte();
    let hlit = bits.bits(5)? as usize + 257;
    let hdist = bits.bits(5)? as usize + 1;
    let hclen = bits.bits(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        return Err(InflateError { at, what: "a dynamic block with more codes than deflate has", refused: None });
    }
    let mut code_lengths = [0u8; 19];
    for &i in &CODE_LENGTH_ORDER[..hclen] {
        code_lengths[i] = bits.bits(3)? as u8;
    }
    let code_length_code = Huffman::build(&code_lengths, at, 0, &[])?;
    let mut lengths = vec![0u8; hlit + hdist];
    let mut i = 0;
    while i < lengths.len() {
        let sym = code_length_code.decode(bits)?;
        let (value, n) = match sym {
            0..=15 => (sym as u8, 1),
            16 => {
                if i == 0 {
                    return Err(InflateError { at, what: "a repeat of a code length with none before it", refused: None });
                }
                (lengths[i - 1], 3 + bits.bits(2)? as usize)
            }
            17 => (0, 3 + bits.bits(3)? as usize),
            18 => (0, 11 + bits.bits(7)? as usize),
            _ => return Err(InflateError { at, what: "a code length code the block does not have", refused: None }),
        };
        if i + n > lengths.len() {
            return Err(InflateError { at, what: "a repeat of a code length past the last code", refused: None });
        }
        lengths[i..i + n].fill(value);
        i += n;
    }
    if lengths[256] == 0 {
        return Err(InflateError { at, what: "a block with no end-of-block code", refused: None });
    }
    let literals = Huffman::build(&lengths[..hlit], at, 257, &LENGTH_EXTRA)?;
    let distances = Huffman::build(&lengths[hlit..], at, 0, &DISTANCE_EXTRA)?;
    Ok((literals, distances))
}

/// Appends the bytes and the symbols of the deflate stream at the start of
/// `data` to `out`, a match reaching back no further than the bytes this
/// stream made; how many bytes of `data` the stream took, its last block
/// padded to a byte. Where `MAP` is false the bytes alone are appended and
/// `out.symbols` is left as it is.
///
/// # Errors
///
/// What [`inflate`] refuses.
fn inflate_into<const MAP: bool>(data: &[u8], out: &mut Inflated, ratio: bool) -> Result<usize, InflateError> {
    let base = out.bytes.len();
    blocks::<MAP>(data, Bits::new(data), out, base, ratio)
}

/// [`inflate_into`] from the block whose header `bits` reads next: the
/// blocks of the deflate stream `data` from that one on, their bytes and
/// symbols appended to `out`, which holds the stream's bytes from `base` on;
/// how many bytes of `data` the stream took, its last block padded to a byte.
///
/// # Errors
///
/// What [`inflate`] refuses.
#[inline(always)]
fn blocks<const MAP: bool>(data: &[u8], mut bits: Bits<'_>, out: &mut Inflated, base: usize, ratio: bool) -> Result<usize, InflateError> {
    loop {
        let opened = bits.pos();
        let last = bits.bits(1)? == 1;
        let kind = bits.bits(2)?;
        match kind {
            0 => {
                let at = bits.drain();
                let (Some(len), Some(nlen)) = (u16_le(data, at), u16_le(data, at + 2)) else {
                    return Err(InflateError { at, what: "a stored block cut short", refused: None });
                };
                if len != !nlen {
                    return Err(InflateError { at, what: "a stored block whose length and its complement disagree", refused: None });
                }
                let (start, len) = (at + 4, usize::from(len));
                let Some(block) = data.get(start..start + len) else {
                    return Err(InflateError { at: start, what: "a stored block cut short", refused: None });
                };
                if MAP {
                    out.try_advance(0, start * 8 - opened).map_err(|refused| refusal_at(start, refused))?;
                }
                let mut bytes = ahead::Writer::new(&mut out.bytes);
                bytes.try_extend_from_slice(block).map_err(|refused| refusal_at(start, refused))?;
                bytes.finish();
                if MAP {
                    out.try_advance(len, len * 8).map_err(|refused| refusal_at(start + len, refused))?;
                }
                bits.fed = start + len;
            }
            1 | 2 => {
                let (literals, distances) = block_tables(&mut bits, kind)?;
                if MAP {
                    out.try_advance(0, bits.pos() - opened).map_err(|refused| refusal_at(bits.byte(), refused))?;
                }
                codes::<MAP>(&mut bits, &literals, &distances, out, base)?;
            }
            _ => return Err(InflateError { at: bits.byte(), what: "a block of the reserved type", refused: None }),
        }
        // At a block's end, room for the rest by what the stream has shown,
        // where its room was not stated.
        if ratio {
            let (made, read) = (out.bytes.len() - base, bits.byte());
            room_by_ratio(&mut out.bytes, made, read, data.len() - read);
        }
        if last {
            break;
        }
    }
    let consumed = bits.byte();
    if MAP {
        out.try_advance(0, consumed * 8 - bits.pos()).map_err(|refused| refusal_at(consumed, refused))?;
    }
    Ok(consumed)
}

/// Where the head of a deflate stream ends: with the stream, or inside a
/// block, where the decode of the rest resumes.
enum HeadEnd<'a> {
    /// The stream ended, having taken this many bytes of its input, its last
    /// block padded to a byte.
    Ended(usize),
    /// Inside a stored block whose bytes start at byte `start` of the input:
    /// `left` of them, from byte `at` on, are yet to be copied; `last` says
    /// whether it is the stream's last block.
    Stored { start: usize, at: usize, left: usize, last: bool },
    /// Inside a block of codes: `bits` reads its next symbol through its
    /// literal and length code and its distance code, `tables`; `last` says
    /// whether it is the stream's last block.
    Codes { bits: Bits<'a>, tables: Box<(Huffman, Huffman)>, last: bool },
}

/// Appends to `out` the bytes the deflate stream at the start of `data`
/// makes, until `out` has `want` bytes or more or the stream ends, and
/// says where it stopped. The bytes are the ones [`inflate`] makes, each
/// symbol read with every check on the bits held, and a match reaches back
/// no further than the bytes this stream made. The match that makes the
/// `want`th byte may make up to 257 more, which `out` keeps, so the decode
/// of the rest resumes after that match. `out` is given room for `want`
/// bytes and 257 more, which no step makes it outgrow.
///
/// # Errors
///
/// What [`inflate`] refuses of the blocks and symbols read, naming the same
/// byte.
fn inflate_head<'a>(data: &'a [u8], out: &mut Vec<u8>, want: usize) -> Result<HeadEnd<'a>, InflateError> {
    let base = out.len();
    let mut bits = Bits::new(data);
    loop {
        let last = bits.bits(1)? == 1;
        let kind = bits.bits(2)?;
        match kind {
            0 => {
                let at = bits.drain();
                let (Some(len), Some(nlen)) = (u16_le(data, at), u16_le(data, at + 2)) else {
                    return Err(InflateError { at, what: "a stored block cut short", refused: None });
                };
                if len != !nlen {
                    return Err(InflateError { at, what: "a stored block whose length and its complement disagree", refused: None });
                }
                let (start, len) = (at + 4, usize::from(len));
                let Some(block) = data.get(start..start + len) else {
                    return Err(InflateError { at: start, what: "a stored block cut short", refused: None });
                };
                let room = want.saturating_sub(out.len());
                if block.len() >= room {
                    out.extend_from_slice(&block[..room]);
                    return Ok(HeadEnd::Stored { start, at: start + room, left: len - room, last });
                }
                out.extend_from_slice(block);
                bits.fed = start + len;
            }
            1 | 2 => {
                let (literals, distances) = block_tables(&mut bits, kind)?;
                loop {
                    let (sym, extra) = literals.decode_with_extra(&mut bits, 15)?;
                    match sym {
                        0..=255 => out.push(sym as u8),
                        256 => break,
                        257..=285 => {
                            let len = usize::from(LENGTH_BASE[usize::from(sym - 257)]) + extra as usize;
                            let (d, extra) = distances.decode_with_extra(&mut bits, 23)?;
                            let d = usize::from(d);
                            if d >= 30 {
                                return Err(InflateError { at: bits.byte(), what: "a distance code deflate does not have", refused: None });
                            }
                            let distance = usize::from(DISTANCE_BASE[d]) + extra as usize;
                            if distance > out.len() - base {
                                return Err(InflateError { at: bits.byte(), what: "a match reaching before the start of the bytes", refused: None });
                            }
                            for _ in 0..len {
                                out.push(out[out.len() - distance]);
                            }
                        }
                        _ => return Err(InflateError { at: bits.byte(), what: "a length code deflate does not have", refused: None }),
                    }
                    if out.len() >= want {
                        return Ok(HeadEnd::Codes { bits, tables: Box::new((literals, distances)), last });
                    }
                }
            }
            _ => return Err(InflateError { at: bits.byte(), what: "a block of the reserved type", refused: None }),
        }
        if last {
            return Ok(HeadEnd::Ended(bits.byte()));
        }
    }
}

/// The rest of the deflate stream `data` whose head [`inflate_head`] read,
/// its bytes appended to `out` after the head's, `out` holding the stream's
/// bytes from `base` on: the rest of the block the head stopped inside, a
/// block of codes through [`codes`] with the head's tables and reader, and
/// then every block after it as [`inflate_into`] reads them, no symbols
/// recorded. How many bytes of `data` the stream took, its last block padded
/// to a byte.
///
/// # Errors
///
/// What [`inflate`] refuses of the rest, naming the same byte.
fn inflate_rest(data: &[u8], stop: HeadEnd<'_>, out: &mut Inflated, base: usize, ratio: bool) -> Result<usize, InflateError> {
    let (bits, last) = match stop {
        HeadEnd::Ended(taken) => return Ok(taken),
        HeadEnd::Stored { start, at, left, last } => {
            // Memory refused for the block's bytes is named at the block's
            // first byte, as for any stored block.
            let mut bytes = ahead::Writer::new(&mut out.bytes);
            bytes.try_extend_from_slice(&data[at..at + left]).map_err(|refused| refusal_at(start, refused))?;
            bytes.finish();
            let mut bits = Bits::new(data);
            bits.fed = at + left;
            (bits, last)
        }
        HeadEnd::Codes { mut bits, tables, last } => {
            codes::<false>(&mut bits, &tables.0, &tables.1, out, base)?;
            (bits, last)
        }
    };
    // At the block's end, room for the rest as at any block's end.
    if ratio {
        let (made, read) = (out.bytes.len() - base, bits.byte());
        room_by_ratio(&mut out.bytes, made, read, data.len() - read);
    }
    if last {
        return Ok(bits.byte());
    }
    blocks::<false>(data, bits, out, base, ratio)
}

/// The codes of a block, to its end-of-block code: each literal a byte, each
/// length and distance pair a copy of bytes made earlier, no earlier than
/// `base`, where the stream's bytes begin. Each symbol's entry is recorded
/// where `MAP` is true. It is a function of its own for each `MAP`: made part
/// of [`inflate_into`], its loop shares registers with the code that reads a
/// block's header, and a decode that records its entries takes 5 to 9
/// percent longer.
#[inline(never)]
fn codes<const MAP: bool>(bits: &mut Bits<'_>, literals: &Huffman, distances: &Huffman, out: &mut Inflated, base: usize) -> Result<(), InflateError> {
    // The block is read through a local copy of the reader, whose address no
    // call takes, so that its buffer and counts stay in registers.
    let mut reader = *bits;
    let read = block_codes::<MAP>(&mut reader, literals, distances, out, base);
    *bits = reader;
    read
}

/// What [`codes`] reads, through the reader it is given. `MAP` is known where
/// this is compiled, so the decode that records no entries is this same loop
/// with its records left out.
#[inline(always)]
fn block_codes<const MAP: bool>(bits: &mut Bits<'_>, literals: &Huffman, distances: &Huffman, out: &mut Inflated, base: usize) -> Result<(), InflateError> {
    // The block's bytes and entries are appended through writers, whose
    // lengths and capacities stay in registers. The vectors take their
    // lengths at the block's end.
    let mut bytes = ahead::Writer::new(&mut out.bytes);
    let mut symbols = ahead::Writer::new(&mut out.symbols);
    // A code in the table and its extra bits take at most 15 bits for a
    // literal or a length, and at most 23 for a distance. The table's entry
    // for each literal or length code is read ahead, before the bytes and the
    // record of the symbol before it are written.
    let mut entry = literals.peek(bits, 15);
    loop {
        // While eight bytes of the input are unread, a symbol starts from a
        // buffer filled to 56 bits or more. That is room for a literal, or a match
        // whose two codes are in the tables (38 bits at most), and the ten
        // bits the next entry is read by, so this step checks no count of
        // bits. It takes a literal or a whole match. Anything else it leaves
        // to the step below with no bit taken: a code of more than ten bits,
        // the end-of-block code, and a length or a distance that is refused.
        while bits.has_word() {
            bits.refill_word();
            let total = entry & 31;
            if total == 0 {
                break;
            }
            let sym = entry >> 16;
            if sym < 256 {
                bits.buffer >>= total;
                bits.count -= total;
                entry = literals.fast[(bits.buffer & ((1 << FAST_BITS) - 1)) as usize];
                bytes.try_push(sym as u8).map_err(|refused| refusal_at(bits.byte(), refused))?;
                if MAP {
                    symbols.try_push(total << 16 | 1).map_err(|refused| refusal_at(bits.byte(), refused))?;
                }
                continue;
            }
            if !(257..=285).contains(&sym) {
                break;
            }
            let len = usize::from(LENGTH_BASE[(sym - 257) as usize]) + ((bits.buffer & ((1 << total) - 1)) >> (entry >> 5 & 15)) as usize;
            let rest = bits.buffer >> total;
            let far = distances.fast[(rest & ((1 << FAST_BITS) - 1)) as usize];
            let far_total = far & 31;
            let d = (far >> 16) as usize;
            if far_total == 0 || d >= 30 {
                break;
            }
            let distance = usize::from(DISTANCE_BASE[d]) + ((rest & ((1 << far_total) - 1)) >> (far >> 5 & 15)) as usize;
            if distance > bytes.len() - base {
                break;
            }
            bits.buffer = rest >> far_total;
            bits.count -= total + far_total;
            entry = literals.fast[(bits.buffer & ((1 << FAST_BITS) - 1)) as usize];
            bytes.try_copy_back(distance, len).map_err(|refused| refusal_at(bits.byte(), refused))?;
            // A match's entry fits one record: at most 258 bytes from at
            // most 38 bits.
            if MAP {
                symbols.try_push((total + far_total) << 16 | len as u32).map_err(|refused| refusal_at(bits.byte(), refused))?;
            }
        }
        // One symbol, read with every check on the bits held.
        let from = bits.pos();
        let (sym, extra) = literals.take(bits, entry)?;
        match sym {
            // A literal's entry fits one record: one byte from at most 15 bits.
            0..=255 => {
                let read = (bits.pos() - from) as u32;
                entry = literals.peek(bits, 15);
                bytes.try_push(sym as u8).map_err(|refused| refusal_at(bits.byte(), refused))?;
                if MAP {
                    symbols.try_push(read << 16 | 1).map_err(|refused| refusal_at(bits.byte(), refused))?;
                }
            }
            // The end-of-block code's entry fits one record: no byte from at
            // most 15 bits.
            256 => {
                if MAP {
                    symbols.try_push(((bits.pos() - from) as u32) << 16).map_err(|refused| refusal_at(bits.byte(), refused))?;
                }
                bytes.finish();
                symbols.finish();
                return Ok(());
            }
            257..=285 => {
                let len = usize::from(LENGTH_BASE[usize::from(sym - 257)]) + extra as usize;
                let (d, extra) = distances.decode_with_extra(bits, 23)?;
                let d = usize::from(d);
                if d >= 30 {
                    return Err(InflateError { at: bits.byte(), what: "a distance code deflate does not have", refused: None });
                }
                let distance = usize::from(DISTANCE_BASE[d]) + extra as usize;
                if distance > bytes.len() - base {
                    return Err(InflateError { at: bits.byte(), what: "a match reaching before the start of the bytes", refused: None });
                }
                let read = (bits.pos() - from) as u32;
                entry = literals.peek(bits, 15);
                bytes.try_copy_back(distance, len).map_err(|refused| refusal_at(bits.byte(), refused))?;
                // A match's entry fits one record: at most 258 bytes from at
                // most 48 bits.
                if MAP {
                    symbols.try_push(read << 16 | len as u32).map_err(|refused| refusal_at(bits.byte(), refused))?;
                }
            }
            _ => return Err(InflateError { at: bits.byte(), what: "a length code deflate does not have", refused: None }),
        }
    }
}

/// Makes room in `bytes` for what the rest of a stream is likely to make, by
/// the ratio the stream has shown: it has made `made` bytes from `read` bytes
/// of its input, and `left` bytes are to come. Where an eighth of the
/// room or less is filled and the room left is under the rest at that
/// ratio, the bytes move to new room for the rest and an eighth more, no
/// less than twice the room and no more than four times, and no more than
/// [`crate::spill::room_ahead`] gives the stream's input. New room of
/// [`REGION_STEP`] or more is address space reserved for the bytes held and
/// all deflate can make from the input to come, after which they move no
/// more. A buffer with that much room already, one in reserved address
/// space, or one the system refuses the room, is left as it is and makes
/// room as it fills.
#[cold]
#[inline(never)]
fn room_by_ratio(bytes: &mut Buffer, made: usize, read: usize, left: usize) {
    if bytes.is_reserved() {
        return;
    }
    let (len, capacity) = (bytes.len(), bytes.capacity());
    if read == 0 || len > capacity / 8 {
        return;
    }
    let rest = (made as u128 * left as u128 / read as u128).min(isize::MAX as u128) as usize;
    // The rest and the bytes a copy's steps may write past what it copies.
    if capacity - len >= rest.saturating_add(ahead::OVERRUN) {
        return;
    }
    let wanted = len.saturating_add(rest).saturating_add(rest / 8).saturating_add(ahead::OVERRUN);
    let asked = wanted.clamp(capacity.saturating_mul(2), capacity.saturating_mul(4));
    let room = crate::spill::room_ahead(asked, read.saturating_add(left));
    if room <= capacity {
        return;
    }
    let reserved = if room >= REGION_STEP {
        Buffer::reserved(len.saturating_add(left.saturating_mul(MOST_PER_BYTE)).saturating_add(ahead::OVERRUN))
    } else {
        None
    };
    let mut longer = match reserved {
        Some(reserved) => reserved,
        None => {
            let mut vector: Vec<u8> = Vec::new();
            if vector.try_reserve_exact(room).is_err() {
                return;
            }
            Buffer::from(vector)
        }
    };
    if longer.try_extend_from_slice(bytes).is_err() {
        return;
    }
    *bytes = longer;
}

/// The CRC-32 of `data`, as gzip and ZIP write it.
#[must_use]
pub fn crc32(data: &[u8]) -> u32 {
    crate::crc_simd::gzip(data)
}

/// `a` times `b` modulo the CRC-32 polynomial, each kept reflected as the CRC
/// keeps it, its bit 31 the coefficient of x^0.
const fn crc32_times(a: u32, mut b: u32) -> u32 {
    let mut product = 0u32;
    let mut bit = 1u32 << 31;
    while bit != 0 {
        if a & bit != 0 {
            product ^= b;
        }
        bit >>= 1;
        b = if b & 1 != 0 { (b >> 1) ^ 0xEDB8_8320 } else { b >> 1 };
    }
    product
}

/// x to the power 8·`n` modulo the CRC-32 polynomial, reflected: what the
/// CRC-32 of some bytes is multiplied by when `n` more bytes follow them.
fn crc32_shift(mut n: u64) -> u32 {
    let mut power = 1u32 << 31;
    let mut square = 1u32 << 23;
    while n != 0 {
        if n & 1 != 0 {
            power = crc32_times(square, power);
        }
        square = crc32_times(square, square);
        n >>= 1;
    }
    power
}

/// The CRC-32 of bytes `a` followed by bytes `b`, from the CRC-32 of each and
/// the length of `b`: `a`'s moved past `b`'s bytes, and `b`'s added.
fn crc32_join(crc_a: u32, crc_b: u32, len_b: u64) -> u32 {
    crc32_times(crc32_shift(len_b), crc_a) ^ crc_b
}

/// The fewest bytes from which a CRC is read in pieces across the cores, and the
/// bytes of a piece, by the registers one thread folds the CRC on. Pieces
/// read faster only once one thread's time passes about 60 microseconds,
/// which it does at a size that grows with the registers. Over prose on 24
/// threads, round by round against a copy of the bytes, one thread read a
/// megabyte's CRC-32 in 404 microseconds through the tables and in 83, 36 and
/// 17 on registers of 16, 32 and 64 bytes. From the sizes here the pieces
/// took 0.66, 0.47, 0.48 and 0.43 of one thread's time, and at half the size
/// on the three registers 1.10, 1.15 and 1.10 of it; at 16 MB they took 0.13,
/// 0.18, 0.21 and 0.21. At the sizes here a piece half as long took 0.59,
/// 0.55, 0.46 and 0.44, and one twice as long 1.02, 0.55, 0.56 and 0.48. A
/// second host, a Ryzen 7 5700G on 16 threads whose one thread took 51
/// microseconds a megabyte on 32-byte registers, gained from half each size
/// on its registers (0.73 at 1 MB) and read 0.46 from the size here: the
/// sizes are the ones at which neither host read slower than one thread.
pub(crate) const fn crc_split(fold: crate::crc_simd::Fold) -> (usize, usize) {
    use crate::crc_simd::Fold;
    const KB: usize = 1024;
    match fold {
        Fold::Tables => (256 * KB, 64 * KB),
        #[cfg(target_arch = "x86_64")]
        Fold::Bytes16 => (1024 * KB, 64 * KB),
        #[cfg(target_arch = "x86_64")]
        Fold::Bytes32 => (2048 * KB, 128 * KB),
        #[cfg(target_arch = "x86_64")]
        Fold::Bytes64 => (4096 * KB, 256 * KB),
    }
}

/// About how many nanoseconds one thread takes to read the CRC of `bytes` bytes on
/// the registers this process folds on, by the rows of [`crc_split`], which only says
/// how the pieces are shared.
pub(crate) fn crc_ns(bytes: usize) -> usize {
    use crate::crc_simd::Fold;
    match crate::crc_simd::fold() {
        Fold::Tables => bytes * 2 / 5,
        #[cfg(target_arch = "x86_64")]
        Fold::Bytes16 => bytes / 12,
        #[cfg(target_arch = "x86_64")]
        Fold::Bytes32 => bytes / 28,
        #[cfg(target_arch = "x86_64")]
        Fold::Bytes64 => bytes / 60,
    }
}

/// The CRC-32 of `data` read in pieces of `piece` bytes across the cores and
/// joined in order: the [`crc32`] of the whole.
pub(crate) fn crc32_in_pieces(data: &[u8], piece: usize) -> u32 {
    let pieces: Vec<&[u8]> = data.chunks(piece).collect();
    if pieces.len() < 2 {
        return crc32(data);
    }
    let crcs = crate::filled::made_taking(pieces.len(), crc_ns(piece), |k| crc32(pieces[k]));
    let whole = crc32_shift(piece as u64);
    let mut crc = crcs[0];
    for (&next, part) in crcs.iter().zip(&pieces).skip(1) {
        crc = if part.len() == piece { crc32_times(whole, crc) ^ next } else { crc32_join(crc, next, part.len() as u64) };
    }
    crc
}

/// [`crc32_across_cores`] as a process that folds on `fold` reads it: in
/// pieces from the size [`crc_split`] gives that width, else on one thread.
fn crc32_split_as(data: &[u8], fold: crate::crc_simd::Fold) -> u32 {
    let (from, piece) = crc_split(fold);
    if data.len() < from {
        return crc32(data);
    }
    crc32_in_pieces(data, piece)
}

/// The CRC-32 of `data`, as [`crc32`] gives it, read across the cores in
/// pieces and joined in order from the size [`crc_split`] gives the
/// registers this process folds on, else on one thread. The decoders check
/// what they decode with it: a gzip, ZIP or lzip member, a 7z stream and an
/// xz block.
pub(crate) fn crc32_across_cores(data: &[u8]) -> u32 {
    crc32_split_as(data, crate::crc_simd::fold())
}

/// The Adler-32 of `data`, as zlib writes it.
#[must_use]
pub fn adler32(data: &[u8]) -> u32 {
    crate::adler_simd::adler32(data)
}

/// One member of a gzip file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The name the header gives the file, where it gives one.
    pub name: Option<String>,
    /// Where the member starts and ends among the bytes read.
    pub start: usize,
    pub end: usize,
    /// Where its bytes start and end among the bytes made.
    pub made_start: usize,
    pub made_end: usize,
}

/// The bytes a gzip file's members decode to, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gunzipped {
    /// The bytes made, every member's in order, in the buffer the decoder
    /// made them in, as [`Inflated::bytes`] are.
    pub bytes: Buffer,
    /// The members.
    pub members: Vec<Member>,
    /// The symbols of every member as [`Inflated::symbols`] records them,
    /// with each header and trailer an entry making no bytes.
    pub symbols: Vec<u32>,
    /// How many bytes of the input the members took.
    pub consumed: usize,
}

/// The offset past the NUL-ended field at `p`.
fn past_nul(data: &[u8], p: usize, what: &'static str) -> Result<usize, InflateError> {
    match data.get(p..).and_then(|rest| rest.iter().position(|&b| b == 0)) {
        Some(end) => Ok(p + end + 1),
        None => Err(InflateError { at: p, what, refused: None }),
    }
}

fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

/// Where the deflate stream of the gzip member at `at` begins, past its
/// header, and the file name the header gives where it gives one.
///
/// # Errors
///
/// No gzip header at `at`, a method other than deflate, or a header field
/// cut short, each naming the byte.
fn member_header(data: &[u8], at: usize) -> Result<(usize, Option<String>), InflateError> {
    let (Some(&0x1F), Some(&0x8B)) = (data.get(at), data.get(at + 1)) else {
        return Err(InflateError { at, what: "no gzip header", refused: None });
    };
    if data.get(at + 2) != Some(&8) {
        return Err(InflateError { at: at + 2, what: "a compression method other than deflate", refused: None });
    }
    let Some(&flags) = data.get(at + 3) else {
        return Err(InflateError { at: at + 3, what: "a header cut short", refused: None });
    };
    let mut p = at + 10;
    if flags & 0x04 != 0 {
        let Some(len) = u16_le(data, p) else {
            return Err(InflateError { at: p, what: "an extra field cut short", refused: None });
        };
        p += 2 + usize::from(len);
    }
    let mut name = None;
    if flags & 0x08 != 0 {
        let end = past_nul(data, p, "a file name with no end")?;
        name = Some(String::from_utf8_lossy(&data[p..end - 1]).into_owned());
        p = end;
    }
    if flags & 0x10 != 0 {
        p = past_nul(data, p, "a comment with no end")?;
    }
    if flags & 0x02 != 0 {
        p += 2;
    }
    Ok((p, name))
}

/// The bytes the gzip file `data` decodes to: every member from the start, each
/// checked against the CRC-32 and the size its trailer gives, up to the
/// first byte that opens no member.
///
/// # Errors
///
/// No gzip header at the start, a method other than deflate, a header field
/// cut short, what [`inflate`] refuses, a trailer missing, or a CRC-32 or
/// a size the bytes do not match, each naming the byte; or the memory the
/// system refused, as [`inflate`] says it.
pub fn gunzip(data: &[u8]) -> Result<Gunzipped, InflateError> {
    gunzip_with::<true>(data)
}

/// The bytes [`gunzip`] makes and no record of how they were made, in one
/// decode from the start: the decode a head [`gunzip_head`] reads and the
/// rest [`gunzip_rest`] reads on from it are held to.
///
/// # Errors
///
/// What [`gunzip`] refuses, naming the same byte.
#[cfg(test)]
pub(crate) fn gunzip_bytes(data: &[u8]) -> Result<Buffer, InflateError> {
    Ok(gunzip_with::<false>(data)?.bytes)
}

/// The head of a gzip file as [`gunzip_head`] reads it, and where the decode
/// of the rest resumes.
pub(crate) struct GunzipHead<'a> {
    /// How many bytes the head was asked for.
    want: usize,
    /// The bytes made: the head, and up to 257 more, the rest of the match
    /// that made its last byte.
    bytes: Vec<u8>,
    /// The members read to their end.
    members: Vec<Member>,
    /// The member the head stopped inside, where it did.
    inside: Option<Inside<'a>>,
}

/// The gzip member a head stopped inside: the byte at which it starts, the
/// file name its header gives, the byte at which its deflate stream starts,
/// the byte of the bytes made at which its own bytes start, and where its
/// stream stopped.
struct Inside<'a> {
    start: usize,
    name: Option<String>,
    body: usize,
    made_start: usize,
    stop: HeadEnd<'a>,
}

impl GunzipHead<'_> {
    /// The first bytes the file decodes to, as many as the head was asked for
    /// or all of them where the file decodes to fewer.
    pub(crate) fn head(&self) -> &[u8] {
        &self.bytes[..self.bytes.len().min(self.want)]
    }
}

impl fmt::Debug for GunzipHead<'_> {
    /// The count asked, the bytes made, the members read to their end, and
    /// whether the head stopped inside a member.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GunzipHead")
            .field("want", &self.want)
            .field("made", &self.bytes.len())
            .field("members", &self.members.len())
            .field("inside", &self.inside.is_some())
            .finish()
    }
}

/// The first `want` bytes of what the gzip file `data` decodes to, or all of
/// it where that is fewer, and where the decode of the rest resumes: the
/// members from the start as [`gunzip`] reads them, each member read to its
/// end checked against its trailer, and the last one read no further than
/// the symbol that makes the `want`th byte.
///
/// # Errors
///
/// What [`gunzip`] refuses of the members and the bytes read, naming the
/// same byte; or the memory for the bytes, which the system refused.
pub(crate) fn gunzip_head(data: &[u8], want: usize) -> Result<GunzipHead<'_>, InflateError> {
    let mut bytes = Vec::new();
    crate::spill::grow(&mut bytes, want.saturating_add(257), true).map_err(|refused| refusal_at(0, refused))?;
    let mut members = Vec::new();
    let mut at = 0;
    while members.is_empty() || data.get(at..at + 2) == Some(&[0x1F, 0x8B]) {
        let (p, name) = member_header(data, at)?;
        let Some(body) = data.get(p..) else {
            return Err(InflateError { at: p, what: "a header past the end", refused: None });
        };
        let made_start = bytes.len();
        let taken = match inflate_head(body, &mut bytes, want).map_err(|e| e.in_input(p))? {
            HeadEnd::Ended(taken) => taken,
            stop => {
                let inside = Inside { start: at, name, body: p, made_start, stop };
                return Ok(GunzipHead { want, bytes, members, inside: Some(inside) });
            }
        };
        let trailer = p + taken;
        member_trailer(data, trailer, &bytes[made_start..])?;
        members.push(Member { name, start: at, end: trailer + 8, made_start, made_end: bytes.len() });
        at = trailer + 8;
    }
    Ok(GunzipHead { want, bytes, members, inside: None })
}

/// The bytes the gzip file `data` decodes to, as [`gunzip`] makes them, from the
/// head [`gunzip_head`] read of it, with no record of how they were made:
/// the head's bytes kept, the member it stopped inside read on from where it
/// stopped, and every member after it read as [`gunzip`] reads them, each
/// checked against its trailer. The bytes are made in the room [`gunzip`]
/// gives them.
///
/// # Errors
///
/// What [`gunzip`] refuses of the rest, naming the same byte; or the memory
/// the system refused, as [`inflate`] says it.
pub(crate) fn gunzip_rest(data: &[u8], head: GunzipHead<'_>) -> Result<Buffer, InflateError> {
    let GunzipHead { bytes, mut members, inside, .. } = head;
    let Some(inside) = inside else {
        return Ok(Buffer::from(bytes));
    };
    let stated = stated_size(data);
    let (p, _) = member_header(data, 0)?;
    let first_body = data.len() - p;
    let (first, first_ratio) = first_room(first_body, stated);
    let mut made = Inflated { bytes: room_of(first, first_body, false).map_err(|refused| refusal_at(p, refused))?, symbols: Vec::new(), consumed: 0 };
    made.bytes.try_extend_from_slice(&bytes).map_err(|refused| refusal_at(inside.body, refused))?;
    let ratio = if members.is_empty() { first_ratio } else { true };
    let taken = inflate_rest(&data[inside.body..], inside.stop, &mut made, inside.made_start, ratio).map_err(|e| e.in_input(inside.body))?;
    let trailer = inside.body + taken;
    member_trailer(data, trailer, &made.bytes[inside.made_start..])?;
    members.push(Member { name: inside.name, start: inside.start, end: trailer + 8, made_start: inside.made_start, made_end: made.bytes.len() });
    members_from::<false>(data, &mut made, trailer + 8, members)?;
    made.bytes.trim();
    Ok(made.bytes)
}

/// The size a gzip file's last four bytes state: its last member's, all a
/// file of one member makes and a part of what more members make.
fn stated_size(data: &[u8]) -> Option<u32> {
    data.len().checked_sub(4).and_then(|at| u32_le(data, at))
}

/// The room a gzip file's first member is given, its deflate stream `body`
/// bytes long, and whether its decode reads the ratio: four bytes for each
/// byte of the file from its body on, or the room the `stated` size is
/// given where that size is believed and its room is more, which reads no
/// ratio.
fn first_room(body: usize, stated: Option<u32>) -> (usize, bool) {
    let by_ratio = Room::ByRatio.first(body).0;
    match stated.map(|size| Room::Stated(size as usize).first(body)) {
        Some((exact, false)) if exact > by_ratio => (exact, false),
        _by_ratio => (by_ratio, true),
    }
}

/// Checks a gzip member's trailer at byte `trailer` of `data` against the
/// `bytes` the member made: their CRC-32 and their size.
///
/// # Errors
///
/// No trailer, or a CRC-32 or a size the bytes do not match, each naming the
/// byte.
fn member_trailer(data: &[u8], trailer: usize, bytes: &[u8]) -> Result<(), InflateError> {
    let (Some(crc), Some(size)) = (u32_le(data, trailer), u32_le(data, trailer + 4)) else {
        return Err(InflateError { at: trailer, what: "no trailer", refused: None });
    };
    if crc32_across_cores(bytes) != crc {
        return Err(InflateError { at: trailer, what: "a CRC-32 the bytes do not match", refused: None });
    }
    if bytes.len() as u32 != size {
        return Err(InflateError { at: trailer + 4, what: "a size the bytes do not match", refused: None });
    }
    Ok(())
}

/// [`gunzip`]. Where `MAP` is false the symbols are not recorded:
/// [`Gunzipped::symbols`] is left empty and no room is made for it, and the
/// bytes, the members, the length read and every error are the same.
fn gunzip_with<const MAP: bool>(data: &[u8]) -> Result<Gunzipped, InflateError> {
    // Every member's bytes and symbols are made into one buffer, each
    // member's after the last, so none is copied after it is made.
    let mut made = Inflated::default();
    let (members, consumed) = gunzip_into::<MAP>(data, &mut made)?;
    made.bytes.trim();
    Ok(Gunzipped { bytes: made.bytes, members, symbols: made.symbols, consumed })
}

/// The members of the gzip file `data` and the byte the last of them ends
/// at, their bytes and symbols made into `made`, which is given empty. Where
/// `MAP` is false the bytes alone are made and `made.symbols` is left empty.
///
/// # Errors
///
/// What [`gunzip`] refuses.
fn gunzip_into<const MAP: bool>(data: &[u8], made: &mut Inflated) -> Result<(Vec<Member>, usize), InflateError> {
    members_from::<MAP>(data, made, 0, Vec::new())
}

/// [`gunzip_into`] from the member at `at` on, after `members`, whose bytes
/// are in `made`: the members of the gzip file `data` from that one, and the
/// byte at which the last of them ends. Where `members` is empty, the member at
/// `at` is the file's first and `made` is given empty.
///
/// # Errors
///
/// What [`gunzip`] refuses.
#[inline(always)]
fn members_from<const MAP: bool>(data: &[u8], made: &mut Inflated, mut at: usize, mut members: Vec<Member>) -> Result<(Vec<Member>, usize), InflateError> {
    let stated = stated_size(data);
    while members.is_empty() || data.get(at..at + 2) == Some(&[0x1F, 0x8B]) {
        let (p, name) = member_header(data, at)?;
        let Some(body) = data.get(p..) else {
            return Err(InflateError { at: p, what: "a header past the end", refused: None });
        };
        if MAP {
            made.try_advance(0, (p - at) * 8).map_err(|refused| refusal_at(p, refused))?;
        }
        // The first member's room is one entry for each byte of the file
        // from its body on, where the entries are recorded, and four bytes
        // for each, or the room a stated size is given where that size is
        // believed and its room is more; a first member given that room
        // reads no ratio. A later member starts in the room the members
        // before it left, and reads the ratio.
        let mut ratio = true;
        if members.is_empty() {
            let first;
            (first, ratio) = first_room(body.len(), stated);
            made.bytes = room_of(first, body.len(), false).map_err(|refused| refusal_at(p, refused))?;
            if MAP {
                crate::spill::grow(&mut made.symbols, body.len(), false).map_err(|refused| refusal_at(p, refused))?;
            }
        }
        let made_start = made.bytes.len();
        let trailer = p + inflate_into::<MAP>(body, made, ratio).map_err(|e| e.in_input(p))?;
        member_trailer(data, trailer, &made.bytes[made_start..])?;
        if MAP {
            made.try_advance(0, 64).map_err(|refused| refusal_at(trailer + 8, refused))?;
        }
        members.push(Member { name, start: at, end: trailer + 8, made_start, made_end: made.bytes.len() });
        at = trailer + 8;
    }
    Ok((members, at))
}

/// The bytes the zlib stream at the start of `data` decodes to, checked against
/// its Adler-32. The symbols count the two-byte header and the four-byte
/// trailer as entries making no bytes.
///
/// # Errors
///
/// No zlib header, a header naming another method or a window deflate does
/// not have, a header whose check fails, a preset dictionary, what
/// [`inflate`] refuses, or an Adler-32 missing or not matching the bytes,
/// each naming the byte; or the memory the system refused, as [`inflate`]
/// says it.
pub fn zlib(data: &[u8]) -> Result<Inflated, InflateError> {
    zlib_with::<true>(data, Room::ByRatio, false)
}

/// [`zlib`], its first room the size its container states, `size`, where
/// deflate can make that much from `data`, and no more than a stream of that
/// input is given ahead.
pub(crate) fn zlib_stated(data: &[u8], size: usize) -> Result<Inflated, InflateError> {
    zlib_with::<true>(data, Room::Stated(size), false)
}

/// The bytes [`zlib_stated`] makes and no record of how they were made, for
/// a reader that takes the bytes alone, as a vector.
///
/// # Errors
///
/// What [`zlib`] refuses, naming the same byte.
pub(crate) fn zlib_stated_bytes(data: &[u8], size: usize) -> Result<Vec<u8>, InflateError> {
    Ok(zlib_with::<false>(data, Room::Stated(size), true)?.bytes.into_vec())
}

/// [`zlib`], its first room by `room`. Where `MAP` is false the symbols are
/// not recorded: [`Inflated::symbols`] is left empty, and the bytes, the
/// length read and every error are the same. `as_vector` is
/// [`inflate_with`]'s.
fn zlib_with<const MAP: bool>(data: &[u8], room: Room, as_vector: bool) -> Result<Inflated, InflateError> {
    let (Some(&cmf), Some(&flg)) = (data.first(), data.get(1)) else {
        return Err(InflateError { at: 0, what: "no zlib header", refused: None });
    };
    if cmf & 0x0F != 8 || cmf >> 4 > 7 {
        return Err(InflateError { at: 0, what: "a zlib header naming no deflate stream", refused: None });
    }
    if (u32::from(cmf) * 256 + u32::from(flg)) % 31 != 0 {
        return Err(InflateError { at: 1, what: "a zlib header whose check fails", refused: None });
    }
    if flg & 0x20 != 0 {
        return Err(InflateError { at: 1, what: "a preset dictionary", refused: None });
    }
    let inflated = inflate_with::<MAP>(&data[2..], room, as_vector).map_err(|e| e.in_input(2))?;
    let trailer = 2 + inflated.consumed;
    let Some(tail) = data.get(trailer..trailer + 4) else {
        return Err(InflateError { at: trailer, what: "no Adler-32", refused: None });
    };
    if adler32(&inflated.bytes) != u32::from_be_bytes([tail[0], tail[1], tail[2], tail[3]]) {
        return Err(InflateError { at: trailer, what: "an Adler-32 the bytes do not match", refused: None });
    }
    let mut out = Inflated::default();
    if MAP {
        // Room for the stream's entries and the header's and the trailer's,
        // made once.
        crate::spill::grow(&mut out.symbols, inflated.symbols.len() + 2, true).map_err(|refused| refusal_at(trailer + 4, refused))?;
        out.advance(0, 16);
        out.symbols.extend(inflated.symbols);
        out.advance(0, 32);
    }
    out.bytes = inflated.bytes;
    out.consumed = trailer + 4;
    Ok(out)
}

/// Streams the tests of this module, the lens layer and detection read: some
/// as Python's gzip and zlib modules wrote them, and stored blocks of any
/// bytes.
#[cfg(test)]
pub(crate) mod vectors {
    /// A raw deflate stream of stored blocks of 65,535 bytes, the last one
    /// shorter, holding `made`: each block a byte that says whether it is
    /// the last, its length, the length's complement and its bytes.
    pub fn stored_blocks(made: &[u8]) -> Vec<u8> {
        let mut stream = Vec::with_capacity(made.len() + made.len() / 65535 * 5 + 5);
        let blocks = made.chunks(65535).count();
        for (k, block) in made.chunks(65535).enumerate() {
            let len = u16::try_from(block.len()).expect("a block of at most 65,535 bytes");
            stream.push(u8::from(k + 1 == blocks));
            stream.extend_from_slice(&len.to_le_bytes());
            stream.extend_from_slice(&(!len).to_le_bytes());
            stream.extend_from_slice(block);
        }
        stream
    }

    /// A gzip file of `count` bytes that repeat `unit`, which is 1 to 32,768
    /// bytes long, in one block of the fixed codes: `unit` as literals, then
    /// matches of up to 258 bytes from `unit`'s length back, and a literal
    /// for each byte too few for a match. A match takes 13 to 31 bits, so a
    /// gigabyte of zeros takes 6.8 MB. Its trailer is the bytes' CRC-32, made
    /// by joining the CRC-32 of repeats of `unit` that double and of the part
    /// of `unit` left at the end, and their count.
    pub fn gzip_of_repeats(unit: &[u8], count: usize) -> Vec<u8> {
        /// Bits appended least significant first, as deflate packs them.
        struct Packed {
            bytes: Vec<u8>,
            held: u64,
            count: u32,
        }
        impl Packed {
            fn put(&mut self, value: u32, bits: u32) {
                self.held |= u64::from(value) << self.count;
                self.count += bits;
                while self.count >= 8 {
                    self.bytes.push(self.held as u8);
                    self.held >>= 8;
                    self.count -= 8;
                }
            }

            /// A Huffman code of `len` bits, its first bit its most
            /// significant.
            fn code(&mut self, code: u32, len: u32) {
                self.put(code.reverse_bits() >> (32 - len), len);
            }

            /// The fixed code of the literal `byte`.
            fn literal(&mut self, byte: u8) {
                if byte <= 143 {
                    self.code(0x30 + u32::from(byte), 8);
                } else {
                    self.code(0x190 + u32::from(byte) - 144, 9);
                }
            }
        }
        let mut packed = Packed { bytes: vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 255], held: 0, count: 0 };
        // The last block, of the fixed codes.
        packed.put(1, 1);
        packed.put(1, 2);
        for &byte in unit.iter().take(count) {
            packed.literal(byte);
        }
        let distance = unit.len();
        let d = super::DISTANCE_BASE.iter().rposition(|&base| usize::from(base) <= distance).expect("a distance of 1 or more has a code");
        let mut left = count.saturating_sub(distance);
        while left >= 3 {
            let len = left.min(258);
            let s = super::LENGTH_BASE.iter().rposition(|&base| usize::from(base) <= len).expect("a length of 3 or more has a code");
            let symbol = 257 + s as u32;
            if symbol <= 279 {
                packed.code(symbol - 256, 7);
            } else {
                packed.code(0xC0 + symbol - 280, 8);
            }
            packed.put((len - usize::from(super::LENGTH_BASE[s])) as u32, u32::from(super::LENGTH_EXTRA[s]));
            packed.code(d as u32, 5);
            packed.put((distance - usize::from(super::DISTANCE_BASE[d])) as u32, u32::from(super::DISTANCE_EXTRA[d]));
            left -= len;
        }
        // The bytes too few for a match go on from where the unit is.
        let made = count - left;
        for k in 0..left {
            packed.literal(unit[(made + k) % distance]);
        }
        // The end-of-block code, and the last byte's bits.
        packed.code(0, 7);
        if packed.count > 0 {
            packed.bytes.push(packed.held as u8);
        }
        let (mut crc, mut run_crc, mut run, mut more) = (0u32, super::crc32(unit), distance as u64, (count / distance) as u64);
        while more > 0 {
            if more & 1 == 1 {
                crc = super::crc32_join(crc, run_crc, run);
            }
            run_crc = super::crc32_join(run_crc, run_crc, run);
            run *= 2;
            more >>= 1;
        }
        let tail = &unit[..count % distance];
        crc = super::crc32_join(crc, super::crc32(tail), tail.len() as u64);
        packed.bytes.extend_from_slice(&crc.to_le_bytes());
        packed.bytes.extend_from_slice(&(count as u32).to_le_bytes());
        packed.bytes
    }

    pub const TEXT: &[u8] = b"hello hello hello hello\n";
    /// gzip of TEXT, named notes.txt, with no time and the system unknown.
    pub const GZIP: &[u8] = b"\x1f\x8b\x08\x08\x00\x00\x00\x00\x02\xff\x6e\x6f\x74\x65\x73\x2e\x74\x78\x74\x00\xcb\x48\xcd\xc9\xc9\x57\xc8\x40\x27\xb9\x00\x00\x88\x59\x0b\x18\x00\x00\x00";
    /// zlib of TEXT at level 6, a fixed-code block.
    pub const ZLIB: &[u8] = b"\x78\x9c\xcb\x48\xcd\xc9\xc9\x57\xc8\x40\x27\xb9\x00\x70\xbe\x08\xbb";
    /// zlib of TEXT at level 0, a stored block.
    pub const STORED: &[u8] = b"\x78\x01\x01\x18\x00\xe7\xff\x68\x65\x6c\x6c\x6f\x20\x68\x65\x6c\x6c\x6f\x20\x68\x65\x6c\x6c\x6f\x20\x68\x65\x6c\x6c\x6f\x0a\x70\xbe\x08\xbb";
    /// zlib at level 9 of forty lines `line N: the quick brown fox N*N`, a
    /// dynamic block.
    pub const DYNAMIC: &[u8] = b"\x78\xda\x75\xd3\x41\x0e\xc2\x30\x0c\x04\xc0\x3b\xaf\xc8\x13\x62\x3b\x49\x13\x9e\x03\x2a\x02\x81\x5a\x81\x40\xf0\x7c\x40\xf1\xf6\x94\x3d\x2f\xb8\xf6\xc4\xbe\x5d\x96\x39\xc4\x7d\x78\x9e\xe7\x70\x7f\x5d\x8e\xd7\x70\x78\xac\xef\x25\x9c\xd6\x4f\x88\xbb\xdb\x3f\x95\x71\x2a\x3d\xd5\x71\x9a\x7a\x6a\xe3\xb4\xf5\x34\x91\xca\xa5\xc7\x79\x1c\x6b\xee\x71\x19\xc7\xe6\xff\x9e\x48\x63\xfe\xed\x3a\x8e\x8b\x37\xde\xc6\x71\xf5\xa9\x85\x90\x49\x04\x1a\x53\x53\x54\x20\x70\x92\xbc\x03\x31\xa6\xe3\x13\x08\xe3\x6b\x2e\x20\x0c\x10\x82\x52\x98\x30\x2a\x10\x44\xad\xe8\x81\x30\x9a\x62\x8a\xc6\x5e\x09\xfb\x43\x24\x13\x24\x95\x48\xa6\x84\x0a\x6c\x05\xab\xf7\xa0\x44\x32\xab\x4f\xa1\x44\x32\x4f\xee\xa0\x44\xb2\x40\x52\x89\x64\xd9\x2a\x10\xc9\x69\xeb\x81\x48\x4e\xdb\x14\x6c\x25\xe1\x60\x44\xb2\x41\xd2\x88\x64\xc3\x5b\x18\xdb\xc9\x88\xe7\x34\xb6\x94\x11\x1b\x61\x6c\x2b\x05\x4b\x65\x99\x9d\x06\x34\xad\xb0\x5f\x60\xb5\x8d\x70\x8a\xe1\x3a\xac\xd2\xfb\xc2\x2c\x04\x54\xf2\xef\x46\xbf\xae\xfb\xa1\x1c";
}

#[cfg(test)]
mod tests {
    use super::vectors::{DYNAMIC, GZIP, STORED, TEXT, ZLIB};
    use super::{
        InflateError, Inflated, MOST_PER_BYTE, Room, adler32, crc_split, crc32, crc32_across_cores, crc32_in_pieces, crc32_join, crc32_split_as, gunzip,
        gunzip_bytes, gunzip_head, gunzip_into, gunzip_rest, gunzip_with, inflate, inflate_head, inflate_rest, inflate_stated_bytes, inflate_with,
        member_header, zlib, zlib_stated, zlib_stated_bytes, zlib_with,
    };
    use crate::spill::{Buffer, Ceiling, REGION_STEP, ROOM_MULTIPLE, Refused};

    /// [`inflate`] with its entries recorded, its first room the size its
    /// container states, `size`: what [`zlib_stated`] runs past a zlib header.
    fn inflate_stated(data: &[u8], size: usize) -> Result<Inflated, InflateError> {
        inflate_with::<true>(data, Room::Stated(size), false)
    }

    /// 70,000 bytes with no run or repeat a CRC could pass over.
    fn varied() -> Vec<u8> {
        (0..70_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect()
    }

    /// A gzip member of the raw deflate `stream`, which makes `made`, with
    /// no name, no time and the system unknown.
    fn member_of(stream: &[u8], made: &[u8]) -> Vec<u8> {
        [b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\xff".as_slice(), stream, &crc32(made).to_le_bytes(), &(made.len() as u32).to_le_bytes()].concat()
    }

    /// A gzip file's head is the first bytes it decodes to, for every count
    /// asked: inside a stored, a fixed and a dynamic block, from a member
    /// shorter than the count on into the next, and all of a file that
    /// decodes to fewer. The decode resumed from each head makes the bytes the whole
    /// decode makes. An error inside the head is the whole decode's, at the
    /// same byte.
    #[test]
    fn a_gzip_files_head_is_its_first_bytes_and_the_rest_resumes_from_it() {
        let lines = zlib(DYNAMIC).expect("a zlib stream").bytes.into_vec();
        let dynamic = member_of(&DYNAMIC[2..DYNAMIC.len() - 4], &lines);
        let varied = varied();
        let stored = member_of(&super::vectors::stored_blocks(&varied), &varied);
        let repeats = super::vectors::gzip_of_repeats(b"twenty-one bytes each", 3000);
        for file in [GZIP.to_vec(), dynamic.clone(), stored.clone(), repeats, [GZIP, &dynamic].concat(), [GZIP, GZIP, &stored].concat()] {
            let whole = gunzip(&file).expect("decodes").bytes.into_vec();
            for want in [0, 1, 7, 23, 24, 25, 48, 49, 512, whole.len() - 1, whole.len(), whole.len() + 1, 100_000] {
                let head = gunzip_head(&file, want).expect("the head decodes");
                assert_eq!(head.head(), &whole[..want.min(whole.len())], "{want} bytes of a file of {}", whole.len());
                let rest = gunzip_rest(&file, head).expect("the rest decodes");
                assert_eq!(rest.as_slice(), &whole[..], "the rest after {want} bytes of a file of {}", whole.len());
            }
        }
        let mut early = stored.clone();
        early[10 + 3] ^= 0xFF;
        let error = gunzip(&early).expect_err("a stored block whose complement is wrong");
        assert_eq!(gunzip_head(&early, 512).expect_err("broken inside the head"), error);
        assert_eq!((error.at, error.what), (11, "a stored block whose length and its complement disagree"));
    }

    /// The rest of a gzip file read on from its head breaks where the whole
    /// decode breaks, with the same error at the same byte: a stored block
    /// past the head whose complement is wrong, a trailer the bytes do not
    /// match, and a member after the head's whose data breaks.
    #[test]
    fn the_rest_resumed_from_a_head_breaks_where_the_whole_decode_breaks() {
        let varied = varied();
        let stored = member_of(&super::vectors::stored_blocks(&varied), &varied);
        let lines = zlib(DYNAMIC).expect("a zlib stream").bytes.into_vec();
        let mut broken = stored.clone();
        broken[10 + 5 + 65_535 + 3] ^= 0xFF;
        let mut wrong = member_of(&DYNAMIC[2..DYNAMIC.len() - 4], &lines);
        let at = wrong.len() - 8;
        wrong[at] ^= 1;
        let mut after = stored.clone();
        after[10 + 3] ^= 0xFF;
        let second = [stored.clone(), after].concat();
        for file in [broken, wrong, second] {
            let error = gunzip_bytes(&file).expect_err("the file breaks");
            let head = gunzip_head(&file, 512).expect("the head is before the break");
            assert_eq!(gunzip_rest(&file, head).expect_err("the rest breaks"), error);
        }
    }

    /// With no CRC-32 computed, so on the calling thread alone and with no
    /// probe of the processor: a fixed and a dynamic block inflate through
    /// the tables `block_tables` makes; a gzip file's head stops inside its
    /// first member; and a deflate stream's rest, resumed from its head
    /// inside a stored, a fixed and a dynamic block and at its end, makes
    /// the bytes the whole decode makes and takes as much of the input.
    #[test]
    fn a_blocks_tables_a_head_and_its_rest_read_on_the_thread_that_asks() {
        let fixed = &ZLIB[2..ZLIB.len() - 4];
        let dynamic = &DYNAMIC[2..DYNAMIC.len() - 4];
        let stored = super::vectors::stored_blocks(TEXT);
        assert_eq!(inflate(fixed).expect("a fixed block").bytes.into_vec(), TEXT);
        let lines = inflate(dynamic).expect("a dynamic block").bytes.into_vec();
        assert!(lines.len() > 512 && lines.ends_with(b"\n"), "{} bytes", lines.len());
        assert_eq!(gunzip_head(GZIP, 10).expect("the head of the first member").head(), &TEXT[..10]);
        for (raw, want) in [(fixed, 0), (fixed, 10), (fixed, 24), (fixed, 30), (dynamic, 1), (dynamic, 512), (&stored[..], 5), (&stored[..], 24)] {
            let mut head = Vec::new();
            let stop = inflate_head(raw, &mut head, want).expect("the head decodes");
            let mut rest = Inflated { bytes: Buffer::from(head), symbols: Vec::new(), consumed: 0 };
            let taken = inflate_rest(raw, stop, &mut rest, 0, false).expect("the rest decodes");
            let whole = inflate(raw).expect("decodes");
            assert_eq!((rest.bytes.into_vec(), taken), (whole.bytes.into_vec(), whole.consumed), "{want} bytes of the head");
        }
    }

    /// A head reads no further than the symbol that makes its last byte:
    /// data broken past it, a trailer the bytes do not match, and a member
    /// after it are never read.
    #[test]
    fn a_gzip_files_head_reads_no_further_than_its_last_byte() {
        let varied = varied();
        let mut broken = member_of(&super::vectors::stored_blocks(&varied), &varied);
        // The second stored block's complement, past the first block's
        // 65,535 bytes.
        broken[10 + 5 + 65_535 + 3] ^= 0xFF;
        assert!(gunzip(&broken).is_err());
        assert_eq!(gunzip_head(&broken, 512).expect("the head ends before the break").head(), &varied[..512]);
        let lines = zlib(DYNAMIC).expect("a zlib stream").bytes.into_vec();
        let mut wrong = member_of(&DYNAMIC[2..DYNAMIC.len() - 4], &lines);
        let at = wrong.len() - 8;
        wrong[at] ^= 1;
        assert_eq!(gunzip(&wrong).expect_err("a CRC-32 the bytes do not match").at, at);
        assert_eq!(gunzip_head(&wrong, 512).expect("the head ends before the trailer").head(), &lines[..512]);
        let followed = [GZIP, b"\x1f\x8b no member"].concat();
        assert!(gunzip(&followed).is_err());
        assert_eq!(gunzip_head(&followed, 10).expect("the head ends in the first member").head(), &TEXT[..10]);
    }

    /// The CRC-32 of two runs of bytes joined is the CRC-32 of the bytes in a
    /// row, and bytes read in pieces across the cores give the CRC-32 the
    /// whole gives, over lengths either side of a piece and of its multiples.
    #[test]
    fn a_crc_read_in_pieces_and_joined_is_the_crc_of_the_whole() {
        let data = varied();
        for split in [0, 1, 7, 8, 9, 4_095, 4_096, 69_999, 70_000] {
            let (a, b) = data.split_at(split);
            assert_eq!(crc32_join(crc32(a), crc32(b), b.len() as u64), crc32(&data), "split at {split}");
        }
        for piece in [1, 3, 8, 4_096] {
            for len in [0, 1, piece - 1, piece, piece + 1, 2 * piece, 2 * piece + 1, 7 * piece + 5] {
                let part = &data[..len];
                assert_eq!(crc32_in_pieces(part, piece), crc32(part), "{len} bytes in pieces of {piece}");
            }
        }
        assert_eq!(crc32_in_pieces(&data, 4_096), crc32(&data), "the whole in pieces of 4,096");
    }

    /// Each width's rule for the split gives the CRC-32 one thread gives, at
    /// lengths either side of the size it starts at and of a piece past it.
    #[test]
    fn each_widths_split_gives_the_crc_one_thread_gives() {
        use crate::crc_simd::Fold;
        let most = Fold::ALL.iter().map(|&fold| crc_split(fold).0 + crc_split(fold).1).max().expect("four widths");
        let data: Vec<u8> = (0..most as u32 + 2).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for fold in Fold::ALL {
            let (from, piece) = crc_split(fold);
            for len in [from - piece, from - 1, from, from + 1, from + piece - 1, from + piece, from + piece + 1] {
                let part = &data[..len];
                assert_eq!(crc32_split_as(part, fold), crc32(part), "{len} bytes as {fold:?} reads them");
            }
        }
    }

    /// One round of where a CRC spends its time over the file
    /// `TREX_CRC_FIXTURE` names, for a runner that calls it once a round and
    /// reads the box's load around each call: CRC-32 and CRC-64 on one thread
    /// and in pieces across the cores, over the whole file and its first 512
    /// KB and 1 MB, and a copy of the file as the control, in an order the
    /// round `TREX_ROUND` names rotates. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_CRC_FIXTURE and TREX_ROUND"]
    fn where_a_crc_spends_its_time() {
        let path = std::env::var("TREX_CRC_FIXTURE").expect("TREX_CRC_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let all = std::fs::read(&path).expect("the fixture reads");
        assert_eq!(crc32_in_pieces(&all, 256 * 1024), crc32(&all), "the pieces join to the whole");
        let (half, one) = (&all[..512 * 1024], &all[..1024 * 1024]);
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 16] = [
            ("crc64 whole a byte a step", Box::new(|| {
                std::hint::black_box(crate::xz::crc64_a_byte_a_step(&all));
            })),
            ("bzip2 crc32 whole", Box::new(|| {
                std::hint::black_box(crate::bzip2::crc32(&all));
            })),
            ("bzip2 crc32 whole a byte a step", Box::new(|| {
                std::hint::black_box(crate::bzip2::crc32_a_byte_a_step(&all));
            })),
            ("crc32 whole", Box::new(|| {
                std::hint::black_box(crc32(&all));
            })),
            ("crc32 whole in 64 KB", Box::new(|| {
                std::hint::black_box(crc32_in_pieces(&all, 64 * 1024));
            })),
            ("crc32 whole in 256 KB", Box::new(|| {
                std::hint::black_box(crc32_in_pieces(&all, 256 * 1024));
            })),
            ("crc32 whole in 1 MB", Box::new(|| {
                std::hint::black_box(crc32_in_pieces(&all, 1024 * 1024));
            })),
            ("crc32 512 KB", Box::new(|| {
                std::hint::black_box(crc32(half));
            })),
            ("crc32 512 KB in 256 KB", Box::new(|| {
                std::hint::black_box(crc32_in_pieces(half, 256 * 1024));
            })),
            ("crc32 1 MB", Box::new(|| {
                std::hint::black_box(crc32(one));
            })),
            ("crc32 1 MB in 256 KB", Box::new(|| {
                std::hint::black_box(crc32_in_pieces(one, 256 * 1024));
            })),
            ("crc64 whole", Box::new(|| {
                std::hint::black_box(crate::xz::crc64(&all));
            })),
            ("crc64 whole in 256 KB", Box::new(|| {
                std::hint::black_box(crate::xz::crc64_in_pieces(&all, 256 * 1024));
            })),
            ("crc64 512 KB", Box::new(|| {
                std::hint::black_box(crate::xz::crc64(half));
            })),
            ("crc64 512 KB in 256 KB", Box::new(|| {
                std::hint::black_box(crate::xz::crc64_in_pieces(half, 256 * 1024));
            })),
            ("copy", Box::new(|| drop(std::hint::black_box(all.clone())))),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// One round of where a gzip decode spends its time over the file
    /// `TREX_GZIP_FIXTURE` names, for a runner that calls it once a round and
    /// reads the box's load around each call: the whole gunzip (every member
    /// inflated, its CRC-32 checked and its bytes gathered), each member's
    /// deflate stream read as a zlib stream (its header, its inflate and its
    /// Adler-32 checked), the members' deflate streams inflated alone, the
    /// same given the size each member's
    /// trailer states, the CRC-32 of the bytes they make, and a copy of those
    /// bytes as the control, in an order the round
    /// `TREX_ROUND` names rotates. Each arm prints its milliseconds. With
    /// `TREX_PROFILE_ARM` naming an arm, that arm alone runs
    /// `TREX_PROFILE_TIMES` times (20 when unset), for a profiler to sample.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_GZIP_FIXTURE and TREX_ROUND"]
    fn where_a_decode_spends_its_time() {
        let path = std::env::var("TREX_GZIP_FIXTURE").expect("TREX_GZIP_FIXTURE names the file to time");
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
        let made = gunzip(&data).expect("decodes");
        // Each member's deflate stream, from past its header to its trailer.
        let streams: Vec<&[u8]> = made
            .members
            .iter()
            .map(|m| member_header(&data, m.start).map(|(p, _)| &data[p..m.end - 8]))
            .collect::<Result<_, _>>()
            .expect("each member's header reads");
        for (stream, member) in streams.iter().zip(&made.members) {
            assert_eq!(inflate(stream).expect("inflates").bytes, made.bytes[member.made_start..member.made_end], "a member's stream inflates to its bytes");
        }
        // Each member's deflate stream as a zlib stream: a header and the
        // Adler-32 of its bytes.
        let wrapped: Vec<Vec<u8>> = streams
            .iter()
            .zip(&made.members)
            .map(|(stream, member)| [b"\x78\x9c".as_slice(), stream, &adler32(&made.bytes[member.made_start..member.made_end]).to_be_bytes()].concat())
            .collect();
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 6] = [
            ("gunzip", Box::new(|| drop(std::hint::black_box(gunzip(&data).expect("decodes"))))),
            ("zlib", Box::new(|| {
                for stream in &wrapped {
                    drop(std::hint::black_box(zlib(stream).expect("a zlib stream")));
                }
            })),
            ("inflate", Box::new(|| {
                for stream in &streams {
                    drop(std::hint::black_box(inflate(stream).expect("inflates")));
                }
            })),
            ("inflate stated", Box::new(|| {
                for (stream, member) in streams.iter().zip(&made.members) {
                    drop(std::hint::black_box(inflate_stated(stream, member.made_end - member.made_start).expect("inflates")));
                }
            })),
            ("crc", Box::new(|| {
                std::hint::black_box(crc32_across_cores(&made.bytes));
            })),
            ("copy", Box::new(|| drop(std::hint::black_box(made.bytes.clone())))),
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

    /// One round of what reading a container's deflate streams costs over the
    /// file `TREX_CONTAINER_FIXTURE` names, for a runner that calls it once a
    /// round: a ZIP archive read as [`crate::archive::zip`] reads it, its
    /// members across the cores, or a TIFF file decoded as
    /// [`crate::tiff::decode`] decodes it, one strip after another. The file
    /// is read `TREX_CONTAINER_TIMES` times (20 when unset), and the arm
    /// prints the milliseconds the reads took together.
    #[test]
    #[ignore = "a timing round over a container named by TREX_CONTAINER_FIXTURE"]
    fn where_a_container_spends_its_time() {
        let path = std::env::var("TREX_CONTAINER_FIXTURE").expect("TREX_CONTAINER_FIXTURE names the file to time");
        let times: usize = match std::env::var("TREX_CONTAINER_TIMES") {
            Ok(t) => t.parse().expect("TREX_CONTAINER_TIMES is a count"),
            Err(std::env::VarError::NotPresent) => 20,
            Err(e) => panic!("TREX_CONTAINER_TIMES: {e}"),
        };
        let data = std::fs::read(&path).expect("the fixture reads");
        // The arm's label, and one read of the file: how many bytes it made.
        let (label, read): (&str, Box<dyn Fn() -> usize + '_>) = if crate::archive::is_zip(&data) {
            ("zip", Box::new(|| crate::archive::zip(&data).expect("the archive opens").members.iter().map(|m| m.bytes.len()).sum::<usize>()))
        } else {
            ("tiff", Box::new(|| crate::tiff::decode(&data).expect("the image decodes").pixels.len()))
        };
        let made = read();
        let clock = std::time::Instant::now();
        for _ in 0..times {
            assert_eq!(std::hint::black_box(read()), made, "every read makes the same bytes");
        }
        println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
    }

    /// One round of what recording its entries costs a decode over the file
    /// `TREX_GZIP_FIXTURE` names, for a runner that calls it once a round:
    /// the whole gunzip with its entries and with the bytes alone, and the
    /// members' deflate streams, each given the size its member's trailer
    /// states, with their entries and with the bytes alone, in an order the
    /// round `TREX_ROUND` names rotates. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_GZIP_FIXTURE and TREX_ROUND"]
    fn what_recording_its_entries_costs_a_decode() {
        let path = std::env::var("TREX_GZIP_FIXTURE").expect("TREX_GZIP_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let data = std::fs::read(&path).expect("the fixture reads");
        let made = gunzip(&data).expect("decodes");
        assert_eq!(gunzip_bytes(&data).expect("decodes"), made.bytes, "the bytes alone are the file's bytes");
        // Each member's deflate stream, from past its header to its trailer.
        let streams: Vec<&[u8]> = made
            .members
            .iter()
            .map(|m| member_header(&data, m.start).map(|(p, _)| &data[p..m.end - 8]))
            .collect::<Result<_, _>>()
            .expect("each member's header reads");
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 4] = [
            ("gunzip", Box::new(|| drop(std::hint::black_box(gunzip(&data).expect("decodes"))))),
            ("gunzip bytes", Box::new(|| drop(std::hint::black_box(gunzip_bytes(&data).expect("decodes"))))),
            ("inflate stated", Box::new(|| {
                for (stream, member) in streams.iter().zip(&made.members) {
                    drop(std::hint::black_box(inflate_stated(stream, member.made_end - member.made_start).expect("inflates")));
                }
            })),
            ("inflate stated bytes", Box::new(|| {
                for (stream, member) in streams.iter().zip(&made.members) {
                    drop(std::hint::black_box(inflate_stated_bytes(stream, member.made_end - member.made_start).expect("inflates")));
                }
            })),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// A decode that records no entries gives the bytes, the members, the
    /// length read and the error of the decode that records them: a deflate
    /// stream, a zlib stream and a gzip file, each under every first room,
    /// over streams of a fixed block, of a dynamic block and of a stored
    /// block and a gzip file, each whole, cut short at every byte, and with
    /// each of its bits flipped in turn.
    #[test]
    fn a_decode_of_the_bytes_alone_gives_what_the_decode_with_its_entries_gives() {
        let rooms = [Room::ByRatio, Room::Stated(0), Room::Stated(TEXT.len()), Room::Stated(usize::MAX)];
        let alike = |data: &[u8]| {
            for room in rooms {
                let with = inflate_with::<true>(data, room, false).map(|made| (made.bytes, made.consumed));
                let zlib_with_entries = zlib_with::<true>(data, room, false).map(|made| (made.bytes, made.consumed));
                // The bytes alone, for a caller that takes them where they
                // were made and for one that takes them as a vector.
                for as_vector in [false, true] {
                    let alone = inflate_with::<false>(data, room, as_vector).map(|made| {
                        assert!(made.symbols.is_empty(), "a decode of the bytes alone records no entry");
                        (made.bytes, made.consumed)
                    });
                    assert_eq!(alone, with, "a deflate stream of {} bytes, its room {room:?}", data.len());
                    let alone = zlib_with::<false>(data, room, as_vector).map(|made| {
                        assert!(made.symbols.is_empty(), "a decode of the bytes alone records no entry");
                        (made.bytes, made.consumed)
                    });
                    assert_eq!(alone, zlib_with_entries, "a zlib stream of {} bytes, its room {room:?}", data.len());
                }
            }
            let with = gunzip_with::<true>(data).map(|made| (made.bytes, made.members, made.consumed));
            let alone = gunzip_with::<false>(data).map(|made| {
                assert!(made.symbols.is_empty(), "a decode of the bytes alone records no entry");
                (made.bytes, made.members, made.consumed)
            });
            assert_eq!(alone, with, "a gzip file of {} bytes", data.len());
            // The entries the readers call give the bytes of the ones that
            // record.
            let (size, len) = (TEXT.len(), data.len());
            assert_eq!(gunzip_bytes(data), gunzip(data).map(|made| made.bytes), "gunzip_bytes over {len} bytes");
            assert_eq!(inflate_stated_bytes(data, size), inflate_stated(data, size).map(|made| made.bytes.into_vec()), "inflate_stated_bytes over {len} bytes");
            assert_eq!(zlib_stated_bytes(data, size), zlib_stated(data, size).map(|made| made.bytes.into_vec()), "zlib_stated_bytes over {len} bytes");
        };
        // Each stream as its framing carries it, and its deflate stream alone
        // with the bytes that follow it.
        let gzip_body = member_header(GZIP, 0).expect("the header reads").0;
        for stream in [GZIP, ZLIB, STORED, DYNAMIC, &GZIP[gzip_body..], &ZLIB[2..], &STORED[2..], &DYNAMIC[2..]] {
            alike(stream);
            for cut in 0..stream.len() {
                alike(&stream[..cut]);
            }
            let mut flipped = stream.to_vec();
            for bit in 0..stream.len() * 8 {
                flipped[bit / 8] ^= 1 << (bit % 8);
                alike(&flipped);
                flipped[bit / 8] ^= 1 << (bit % 8);
            }
        }
    }

    /// What the file `TREX_GZIP_FIXTURE` names decodes to when it is cut short
    /// and when one of its bits is flipped, a line each, for a runner that
    /// compares the lines two builds print. gunzip reads the cuts:
    /// `TREX_GZIP_CUTS` evenly spaced positions (256 when unset), every
    /// position from the start to 64 bytes past the first member's header,
    /// every position in the last 64 bytes, and the whole file. One bit is
    /// flipped at each evenly spaced position. A line gives the error, or the
    /// bytes read and the count and CRC-32 of the bytes and of the entries
    /// made. At each position
    /// the decode of the bytes alone is held to the same bytes or the same
    /// error.
    #[test]
    #[ignore = "a listing over a fixture named by TREX_GZIP_FIXTURE"]
    fn gunzip_over_a_file_cut_short_and_with_a_bit_flipped() {
        let path = std::env::var("TREX_GZIP_FIXTURE").expect("TREX_GZIP_FIXTURE names the file to cut");
        let spaced: usize = match std::env::var("TREX_GZIP_CUTS") {
            Ok(n) => n.parse().expect("TREX_GZIP_CUTS is a count"),
            Err(std::env::VarError::NotPresent) => 256,
            Err(e) => panic!("TREX_GZIP_CUTS: {e}"),
        };
        let mut data = std::fs::read(&path).expect("the fixture reads");
        let len = data.len();
        // Each member's deflate stream, from past its header to its trailer.
        let streams: Vec<(usize, usize)> = gunzip(&data)
            .expect("decodes")
            .members
            .iter()
            .map(|m| member_header(&data, m.start).map(|(p, _)| (p, m.end - 8)))
            .collect::<Result<_, _>>()
            .expect("each member's header reads");
        let body = streams[0].0;
        let made = |bytes: &[u8], symbols: &[u32]| {
            let entries: Vec<u8> = symbols.iter().flat_map(|s| s.to_le_bytes()).collect();
            format!("{} bytes, CRC-32 {:08x}, {} entries, CRC-32 {:08x}", bytes.len(), crc32(bytes), symbols.len(), crc32(&entries))
        };
        // A line gives what the decode that records its entries makes. The
        // decode of the bytes alone is held, at every position, to the same
        // bytes or the same error.
        let file = |data: &[u8]| {
            let read = gunzip(data);
            let alone = gunzip_bytes(data);
            assert_eq!(alone.as_deref(), read.as_ref().map(|read| read.bytes.as_slice()), "the bytes alone of a file of {} bytes", data.len());
            match read {
                Ok(read) => format!("{} members from {} bytes: {}", read.members.len(), read.consumed, made(&read.bytes, &read.symbols)),
                Err(e) => format!("error: {e}"),
            }
        };
        let places: Vec<usize> = (1..=spaced).map(|k| (len as u128 * k as u128 / (spaced as u128 + 1)) as usize).collect();
        let mut cuts = places.clone();
        cuts.extend(0..=(body + 64).min(len));
        cuts.extend(len.saturating_sub(64)..=len);
        cuts.sort_unstable();
        cuts.dedup();
        for cut in cuts {
            println!("cut\t{cut}\t{}", file(&data[..cut]));
        }
        // A flip inside a member's stream is read by inflating that stream
        // alone, which checks no CRC-32, so the line gives what the flipped
        // stream makes. A flip in a header or a trailer is read by gunzip.
        for (k, &place) in places.iter().enumerate() {
            let bit = 1u8 << (k % 8);
            data[place] ^= bit;
            let read = match streams.iter().find(|&&(from, to)| from <= place && place < to) {
                Some(&(from, to)) => {
                    let read = inflate(&data[from..to]);
                    let alone = inflate_with::<false>(&data[from..to], Room::ByRatio, false);
                    assert_eq!(
                        alone.as_ref().map(|alone| (alone.bytes.as_slice(), alone.consumed)),
                        read.as_ref().map(|read| (read.bytes.as_slice(), read.consumed)),
                        "the bytes alone of the stream at {from} with a bit flipped at {place}"
                    );
                    match read {
                        Ok(read) => format!("stream from {} bytes: {}", read.consumed, made(&read.bytes, &read.symbols)),
                        Err(e) => format!("stream error: {e}"),
                    }
                }
                None => file(&data),
            };
            println!("flip\t{place}\tbit {}\t{read}", k % 8);
            data[place] ^= bit;
        }
    }

    /// What one run of the room rule over a stream's entries comes to.
    struct Replay {
        /// How many bytes have room at the end.
        room: usize,
        /// How many times room was made between symbols: at an entry that
        /// makes no byte, or before a member.
        made_room: usize,
        /// How many times a symbol found no room, and the room doubled.
        ran_out: usize,
        /// How many bytes the two copied.
        copied: usize,
        /// The least and the most of the bytes the rest of the input made over
        /// the bytes the ratio so far gave for it, over the entries that make
        /// no byte with a sixteenth of the input or more left.
        rest_over_given: (f64, f64),
    }

    impl Replay {
        fn from_room(room: usize) -> Replay {
            Replay { room, made_room: 0, ran_out: 0, copied: 0, rest_over_given: (f64::INFINITY, 0.0) }
        }
    }

    /// The room rule run over `symbols`, the entries of `input` bytes: a bare
    /// stream where `members` is empty, else a gzip file whose members start at
    /// those bytes. With a margin, the first room is four bytes a byte of the
    /// input past the first header, and at each entry that makes no byte,
    /// while an eighth of the room or less is made and the room left is under
    /// what the input left would make at the member's ratio so far, room is
    /// made for that and `margin.0 / margin.1` of it more, no less than twice
    /// the room and no more than four times. With none, the room is four
    /// bytes a byte of the input left before each member, doubled where that
    /// is more. Either way a symbol that finds no room doubles it.
    fn replay(symbols: &[u32], members: &[usize], input: usize, entries: bool, margin: Option<(usize, usize)>) -> Replay {
        let total = if entries { symbols.len() } else { made_of(symbols) };
        // The first room for each byte of input: four bytes, or one entry.
        let first = if entries { 1 } else { 4 };
        let mut run = Replay::from_room(if members.is_empty() { input * first } else { 0 });
        // The bits read, the bytes made, and where the member being read has
        // its body and its first byte made.
        let (mut bits, mut made, mut body, mut base) = (0usize, 0usize, 0usize, 0usize);
        let mut next = 0;
        for &s in symbols {
            let (m, b) = ((s & 0xFFFF) as usize, (s >> 16) as usize);
            let opens = members.get(next).is_some_and(|&start| bits == start * 8);
            bits += b;
            if opens {
                next += 1;
                (body, base) = (bits / 8, made);
                let ahead = (input - body) * first;
                if (margin.is_none() || next == 1) && run.room - made < ahead {
                    if run.room != 0 {
                        run.made_room += 1;
                        run.copied += run.room;
                    }
                    run.room = (run.room * 2).max(made + ahead);
                }
                continue;
            }
            // An entry needs room. Of the bytes, a literal needs one and a
            // copy its bytes and its overrun.
            let add = if entries { 1 } else { m };
            let need = if add == 1 { 1 } else { add + super::ahead::OVERRUN };
            if add != 0 && run.room - made < need {
                run.ran_out += 1;
                run.copied += made;
                run.room = (run.room * 2).max(made + need);
            }
            made += add;
            let Some((over, under)) = margin else { continue };
            let at = bits.div_ceil(8);
            if m != 0 || at == body {
                continue;
            }
            let left = input - at;
            let given = ((made - base) as u128 * left as u128 / (at - body) as u128) as usize;
            if left >= input / 16 && given != 0 {
                let ratio = (total - made) as f64 / given as f64;
                run.rest_over_given = (run.rest_over_given.0.min(ratio), run.rest_over_given.1.max(ratio));
            }
            if made <= run.room / 8 && run.room - made < given + super::ahead::OVERRUN {
                run.made_room += 1;
                run.copied += made;
                run.room = (made + given + given * over / under + super::ahead::OVERRUN).clamp(run.room * 2, run.room * 4);
            }
        }
        run
    }

    /// The room rule replayed over the gzip file `TREX_GZIP_FIXTURE` names, for
    /// a doubling room and for a few margins: once over the file as gunzip
    /// reads it and once over every member's stream inflated alone, those
    /// added up. Prints a line each: how many times room was made, how many
    /// times a symbol found none, the bytes copied, the room at the end over
    /// the bytes made, and how far the rest ran from what the ratio gave.
    #[test]
    #[ignore = "a replay over a fixture named by TREX_GZIP_FIXTURE"]
    fn what_room_the_ratio_so_far_makes() {
        let path = std::env::var("TREX_GZIP_FIXTURE").expect("TREX_GZIP_FIXTURE names the file to replay");
        let data = std::fs::read(&path).expect("the fixture reads");
        let file = gunzip(&data).expect("decodes");
        let starts: Vec<usize> = file.members.iter().map(|m| m.start).collect();
        let streams: Vec<(Inflated, usize)> = file
            .members
            .iter()
            .map(|m| {
                let (p, _) = member_header(&data, m.start).expect("each member's header reads");
                let stream = &data[p..m.end - 8];
                (inflate(stream).expect("inflates"), stream.len())
            })
            .collect();
        let made = file.bytes.len();
        println!("\nreplay\tfile\t{made} bytes from {}, {} members", data.len(), file.members.len());
        let line = |arm: &str, label: &str, run: &Replay| {
            println!(
                "replay\t{arm}\t{label}\tmade room {}\tran out {}\tcopied {:.2} MB\troom over made {:.3}\trest over given {:.3} to {:.3}",
                run.made_room,
                run.ran_out,
                run.copied as f64 / 1_048_576.0,
                run.room as f64 / made as f64,
                run.rest_over_given.0,
                run.rest_over_given.1
            );
        };
        let margins: [(&str, Option<(usize, usize)>); 6] =
            [("doubling", None), ("no margin", Some((0, 1))), ("a sixteenth", Some((1, 16))), ("an eighth", Some((1, 8))), ("a quarter", Some((1, 4))), ("a half", Some((1, 2)))];
        println!("replay\tfile\t{} entries", file.symbols.len());
        for (label, margin) in margins {
            line("gunzip", label, &replay(&file.symbols, &starts, data.len(), false, margin));
            line("gunzip entries", label, &replay(&file.symbols, &starts, data.len(), true, margin));
            let mut alone = Replay::from_room(0);
            for (stream, len) in &streams {
                let one = replay(&stream.symbols, &[], *len, false, margin);
                alone.room += one.room;
                alone.made_room += one.made_room;
                alone.ran_out += one.ran_out;
                alone.copied += one.copied;
                alone.rest_over_given = (alone.rest_over_given.0.min(one.rest_over_given.0), alone.rest_over_given.1.max(one.rest_over_given.1));
            }
            line("inflate", label, &alone);
        }
    }

    /// Room follows the ratio a stream has shown: none is made for a buffer
    /// with room for the rest, with no input read, or with more than an
    /// eighth of its room filled; else the rest and an eighth more, no less
    /// than twice the room and no more than four times, and no more than
    /// the room the stream's input is given ahead, which a buffer that has
    /// it already keeps. New room of a megabyte or more is reserved address
    /// space, backed for the bytes moved into it, and is left as it is from
    /// then on. The bytes are kept.
    #[test]
    fn room_follows_the_ratio_a_stream_has_shown() {
        // Each row: the length and the capacity, what the stream made and read
        // and the input left, and the capacity after.
        let rows: [(usize, usize, usize, usize, usize, usize); 9] = [
            // Room for the rest: 100 made from 50 gives 100 for the 50 left.
            (100, 1000, 100, 50, 50, 1000),
            // No input read.
            (100, 1000, 100, 0, 50, 1000),
            // More than an eighth filled.
            (126, 1000, 126, 10, 1000, 1000),
            // The rest and an eighth more: 2,000 for the 200 left, so
            // 100 + 2,000 + 250 and the bytes a copy's steps may write past it.
            (100, 1000, 100, 10, 200, 100 + 2_000 + 250 + super::ahead::OVERRUN),
            // Under twice the capacity: 950 for the 95 left.
            (100, 1000, 100, 10, 95, 2000),
            // Over four times the capacity.
            (100, 1000, 100, 10, 1000, 4000),
            // A rest past every count.
            (100, 1000, usize::MAX, 1, usize::MAX, 4000),
            // The room eight bytes of input are given ahead, where the rest
            // and an eighth more is past it: twelve times the multiple for
            // the 6 left.
            (ROOM_MULTIPLE / 4, 4 * ROOM_MULTIPLE, 4 * ROOM_MULTIPLE, 2, 6, 8 * ROOM_MULTIPLE),
            // More room already than three bytes of input are given ahead.
            (ROOM_MULTIPLE / 4, 4 * ROOM_MULTIPLE, 4 * ROOM_MULTIPLE, 1, 2, 4 * ROOM_MULTIPLE),
        ];
        for (len, capacity, made, read, left, after) in rows {
            let mut bytes = Buffer::with_capacity(capacity);
            bytes.extend((0..len).map(|k| k as u8));
            let held = bytes.clone();
            super::room_by_ratio(&mut bytes, made, read, left);
            assert_eq!(bytes.capacity(), after, "{len} of {capacity}, {made} made from {read} with {left} left");
            assert!(!bytes.is_reserved(), "room under a megabyte is a vector's");
            assert_eq!(bytes, held);
        }
        // Half a megabyte of room with 1,000 bytes made from 10 and 100,000
        // to come: the rest is past four times the room, so the new room is
        // two megabytes, which is reserved address space.
        let mut bytes = Buffer::with_capacity(REGION_STEP / 2);
        bytes.extend((0..1000).map(|k| k as u8));
        let held = bytes.clone();
        super::room_by_ratio(&mut bytes, 1000, 10, 100_000);
        assert!(bytes.is_reserved(), "new room of two megabytes is reserved address space");
        assert_eq!(bytes.capacity(), REGION_STEP, "backed for the bytes moved in, to the megabyte");
        assert_eq!(bytes, held);
        super::room_by_ratio(&mut bytes, 1000, 10, 100_000);
        assert!(bytes.is_reserved() && bytes.capacity() == REGION_STEP && bytes == held, "reserved address space is left as it is");
    }

    /// A decode whose first room is a megabyte or more makes its bytes in
    /// reserved address space and keeps its room to the page; one under that, or
    /// one whose caller takes the bytes as a vector, makes them in a vector.
    /// The bytes, the entries and the length read are the same wherever they
    /// are made.
    #[test]
    fn a_first_room_of_a_megabyte_or_more_is_reserved_address_space() {
        let page = crate::host::page_size().expect("the host reports its page size");
        // Two megabytes from thirteen kilobytes, and under half a megabyte.
        let (stream, made) = fixed_blocks(8, 4, 1000);
        let (small_stream, small) = fixed_blocks(200, 250, 8);
        assert!(made.len() > REGION_STEP && small.len() < REGION_STEP);
        let plain = inflate(&stream).expect("fixed blocks");
        assert!(plain.bytes == made);
        let stated = inflate_stated(&stream, made.len()).expect("fixed blocks");
        assert!(stated.bytes.is_reserved(), "a stated room of two megabytes");
        assert!(stated.bytes == made && stated.symbols == plain.symbols && stated.consumed == plain.consumed);
        assert!(stated.bytes.capacity() >= made.len() && stated.bytes.capacity() < made.len() + page, "held to the page past the bytes: {}", stated.bytes.capacity());
        let taken = inflate_stated_bytes(&stream, made.len()).expect("fixed blocks");
        assert_eq!(taken.capacity(), made.len() + super::ahead::OVERRUN, "a caller that takes a vector is given the one the bytes were made in");
        assert!(taken == made);
        let wrapped = [b"\x78\x9c".as_slice(), &stream, &adler32(&made).to_be_bytes()].concat();
        assert!(zlib_stated(&wrapped, made.len()).expect("a zlib stream").bytes.is_reserved());
        assert_eq!(zlib_stated_bytes(&wrapped, made.len()).expect("a zlib stream").capacity(), made.len() + super::ahead::OVERRUN);
        let file = gzip_member(&stream, &made);
        let one = gunzip(&file).expect("one member");
        assert!(one.bytes.is_reserved() && one.bytes == made, "a gzip file that states two megabytes");
        assert!(gunzip_bytes(&file).expect("one member").is_reserved());
        let head = gunzip_head(&file, 512).expect("the head of one member");
        assert!(gunzip_rest(&file, head).expect("one member").is_reserved(), "the rest after a head is made in the room the file states");
        // Under a megabyte the room is a vector's, as it was.
        assert!(!inflate_stated(&small_stream, small.len()).expect("fixed blocks").bytes.is_reserved());
        assert!(!gunzip(&gzip_member(&small_stream, &small)).expect("one member").bytes.is_reserved());
        // A stream of over 300 kilobytes with no size stated starts in four
        // times that, which is past a megabyte.
        let (long_stream, long) = fixed_blocks(1200, 250, 8);
        assert!(long_stream.len() * 4 >= REGION_STEP);
        let unstated = inflate(&long_stream).expect("fixed blocks");
        assert!(unstated.bytes.is_reserved() && unstated.bytes == long);
    }

    /// A stream with no size stated whose first block outgrows a megabyte
    /// moves its bytes into reserved address space once, when its vector
    /// would grow to a megabyte, and not at the block's end; the bytes, the
    /// entries and the length read are those the stream makes, and a caller
    /// that takes a vector is given one.
    #[test]
    fn a_first_block_that_outgrows_a_megabyte_moves_into_reserved_address_space() {
        // One block: 1,290,004 bytes from about eight kilobytes.
        let (stream, made) = fixed_blocks(1, 4, 5000);
        assert!(made.len() > REGION_STEP && stream.len() * 4 < REGION_STEP);
        let inflated = inflate(&stream).expect("one fixed block");
        assert!(inflated.bytes.is_reserved(), "the vector moved when it would grow to a megabyte");
        assert!(inflated.bytes == made);
        assert_eq!(made_of(&inflated.symbols), made.len());
        assert_eq!(inflated.consumed, stream.len());
        let wrapped = [b"\x78\x9c".as_slice(), &stream, &adler32(&made).to_be_bytes()].concat();
        let wrapped_made = zlib(&wrapped).expect("a zlib stream");
        assert!(wrapped_made.bytes.is_reserved() && wrapped_made.bytes == made);
        let taken = inflate_stated_bytes(&stream, usize::MAX).expect("one fixed block");
        assert!(taken == made, "a size past what the input can make is not believed, and the bytes come as a vector");
    }

    /// A stream whose bytes the system will not back past their first
    /// megabyte is refused, saying what the system refused and the byte the
    /// reading had reached, bare, in a zlib stream and in a gzip member, its
    /// entries recorded or not, and a gzip member read on from its head at
    /// the byte the decode from its start reached; once the system backs
    /// them it inflates to its bytes.
    #[test]
    fn a_stream_the_system_refuses_memory_says_so_at_the_byte_it_reached() {
        // One block: 1,290,004 bytes from about eight kilobytes.
        let (stream, made) = fixed_blocks(1, 4, 5000);
        let wrapped = [b"\x78\x9c".as_slice(), &stream, &adler32(&made).to_be_bytes()].concat();
        let member = gzip_member(&stream, &made);
        let refused = |what: &str, read: Result<usize, InflateError>| {
            let e = read.expect_err(what);
            assert_eq!(e.refused, Some(Refused::Memory { bytes: REGION_STEP }), "{what}: the step past the first megabyte");
            assert!(e.at > 0 && e.at <= stream.len(), "{what}: a byte of the stream, {}", e.at);
            assert_eq!(e.to_string(), format!("the system refused {REGION_STEP} bytes of memory at byte {}", e.at), "{what}");
        };
        let ceiling = Ceiling::at(REGION_STEP);
        refused("inflate", inflate(&stream).map(|i| i.bytes.len()));
        refused("zlib", zlib(&wrapped).map(|i| i.bytes.len()));
        refused("gunzip", gunzip(&member).map(|g| g.bytes.len()));
        refused("gunzip with no entries", gunzip_bytes(&member).map(|b| b.len()));
        let rest = gunzip_head(&member, 512).and_then(|head| gunzip_rest(&member, head));
        assert_eq!(rest.map(|b| b.len()), gunzip_bytes(&member).map(|b| b.len()), "the rest after a head is refused where the whole decode is");
        drop(ceiling);
        assert!(inflate(&stream).expect("one fixed block").bytes == made);
        assert!(zlib(&wrapped).expect("a zlib stream").bytes == made);
        assert!(gunzip(&member).expect("a gzip member").bytes == made);
    }

    /// Stored blocks whose bytes the system will not back past their first
    /// megabyte are refused at the first byte of the block it would not
    /// back, saying what the system refused. The refusal is of address space
    /// reserved ahead, which a 32-bit target cannot reserve for an input this
    /// size, so there the bytes grow in a vector and nothing is refused.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn stored_blocks_the_system_refuses_memory_say_so_at_the_block() {
        let made: Vec<u8> = (0..2 * REGION_STEP).map(|k| (k % 251) as u8).collect();
        let stream = super::vectors::stored_blocks(&made);
        let ceiling = Ceiling::at(REGION_STEP);
        let e = inflate(&stream).expect_err("past the first megabyte");
        // Sixteen whole blocks fit the megabyte, and the seventeenth's bytes
        // start five bytes into it.
        assert_eq!((e.at, e.refused), (16 * (5 + 65535) + 5, Some(Refused::Memory { bytes: REGION_STEP })));
        drop(ceiling);
        assert!(inflate(&stream).expect("stored blocks").bytes == made);
    }

    /// An error inside a stream's deflate data names the byte of the input
    /// it is at: a zlib stream's past its two-byte header, and a gzip
    /// member's past the members before it and its own header, where the
    /// data breaks and where the system refuses the memory for its bytes,
    /// read bare and through the zlib and gzip lenses.
    #[test]
    fn an_error_inside_the_deflate_data_names_the_byte_of_the_input() {
        use crate::spill::ReadError;
        let lens = |name: &str, input: &[u8]| crate::lens::read(input, &crate::lens::parse(name).expect("a lens"));
        // A stored block whose length and its complement disagree, named at
        // the byte after the block's first: byte 1 of the deflate data.
        let disagree = "a stored block whose length and its complement disagree";
        let broken: &[u8] = &[0x01, 0x05, 0x00, 0x00, 0x00];
        let bare = inflate(broken).expect_err("a broken block");
        assert_eq!((bare.at, bare.what), (1, disagree));
        let zlib_broken = [b"\x78\x01".as_slice(), broken].concat();
        assert_eq!(zlib(&zlib_broken).expect_err("a broken block").at, 3);
        // Two whole members of 27 bytes, then one whose data breaks: its data
        // starts at byte 64, past its own header of 10.
        let one = gzip_member(&super::vectors::stored_blocks(b"one\n"), b"one\n");
        let two = gzip_member(&super::vectors::stored_blocks(b"two\n"), b"two\n");
        assert_eq!((one.len(), two.len()), (27, 27));
        let gzip_broken = [one.as_slice(), &two, &gzip_member(broken, b"")].concat();
        assert_eq!(gunzip(&gzip_broken).expect_err("a broken third member").at, 65);
        assert_eq!(gunzip_bytes(&gzip_broken).expect_err("a broken third member").at, 65);
        for (name, input, at) in [("zlib", &zlib_broken, 3), ("gzip", &gzip_broken, 65)] {
            match lens(name, input) {
                Ok(reading) => panic!("{name}: read through {:?}", reading.path),
                Err(ReadError::Invalid(words)) => assert!(words.ends_with(&format!("{name}: {disagree} at byte {at}")), "{words}"),
                Err(other) => panic!("{name}: not refused as broken: {other}"),
            }
        }
        // Stored blocks past a megabyte, refused where the seventeenth
        // block's bytes start: byte 16 * (5 + 65535) + 5 of the deflate data.
        // The refusal is of address space reserved ahead, which a 32-bit
        // target cannot reserve for an input this size.
        #[cfg(target_pointer_width = "64")]
        {
            let made: Vec<u8> = b"the quick brown fox jumps over the lazy dog\n".iter().copied().cycle().take(2 * REGION_STEP).collect();
            let stream = super::vectors::stored_blocks(&made);
            let refused_at = 16 * (5 + 65535) + 5;
            let zlib_long = [b"\x78\x01".as_slice(), &stream, &adler32(&made).to_be_bytes()].concat();
            // Two empty members of 23 bytes, then the long one, whose data
            // starts at byte 56.
            let empty: &[u8] = &[0x01, 0x00, 0x00, 0xFF, 0xFF];
            let gzip_long = [gzip_member(empty, b""), gzip_member(empty, b""), gzip_member(&stream, &made)].concat();
            let memory = Some(Refused::Memory { bytes: REGION_STEP });
            let ceiling = Ceiling::at(REGION_STEP);
            let e = inflate(&stream).expect_err("past the first megabyte");
            assert_eq!((e.at, &e.refused), (refused_at, &memory));
            let e = zlib(&zlib_long).expect_err("past the first megabyte");
            assert_eq!((e.at, &e.refused), (2 + refused_at, &memory));
            let e = gunzip(&gzip_long).expect_err("past the first megabyte");
            assert_eq!((e.at, &e.refused), (56 + refused_at, &memory));
            let e = gunzip_bytes(&gzip_long).expect_err("past the first megabyte");
            assert_eq!((e.at, &e.refused), (56 + refused_at, &memory));
            let read = [("zlib", lens("zlib", &zlib_long), 2 + refused_at), ("gzip", lens("gzip", &gzip_long), 56 + refused_at)];
            drop(ceiling);
            for (name, found, at) in read {
                match found {
                    Ok(reading) => panic!("{name}: read through {:?} where the system refused the memory", reading.path),
                    Err(ReadError::Refused { refused: Refused::Memory { bytes }, words }) => {
                        assert_eq!(bytes, REGION_STEP, "{name}");
                        assert!(words.ends_with(&format!("{name}: the system refused {REGION_STEP} bytes of memory at byte {at}")), "{words}");
                    }
                    Err(other) => panic!("{name}: not refused the memory: {other}"),
                }
            }
            assert!(zlib(&zlib_long).expect("a zlib stream").bytes == made);
            assert!(gunzip(&gzip_long).expect("three members").bytes == made);
        }
    }

    /// With no CRC-32 read, so on one thread and with no probe of the
    /// processor: `in_input` adds a stream's start to the byte the stream
    /// names and keeps the rest of the error, and a zlib stream's and a gzip
    /// member's broken data name their bytes in the input, past the zlib
    /// header's two bytes and the gzip header's ten.
    #[test]
    fn an_errors_byte_in_the_input_is_its_streams_start_past_its_own() {
        let moved = InflateError { at: 5, what: "a word", refused: Some(Refused::Memory { bytes: 7 }) }.in_input(56);
        assert_eq!((moved.at, moved.what, &moved.refused), (61, "a word", &Some(Refused::Memory { bytes: 7 })));
        let broken: &[u8] = &[0x01, 0x05, 0x00, 0x00, 0x00];
        assert_eq!(zlib(&[b"\x78\x01".as_slice(), broken].concat()).expect_err("a broken block").at, 3);
        let member = gzip_member(broken, b"");
        assert_eq!(gunzip(&member).expect_err("a broken member").at, 11);
        assert_eq!(gunzip_bytes(&member).expect_err("a broken member").at, 11);
    }

    /// A gzip file whose trailer states more than its member makes, where
    /// the room it is given ahead is megabytes, is refused with the megabyte
    /// it wrote into and not that room.
    #[test]
    fn a_gzip_that_states_more_than_it_makes_is_refused_naming_the_megabyte_it_wrote() {
        let (stream, made) = fixed_blocks(64, 250, 8);
        let body = stream.len() + 8;
        let stated = (body * MOST_PER_BYTE) as u32;
        assert!(body * ROOM_MULTIPLE > 4 * REGION_STEP && made.len() < REGION_STEP, "room ahead of megabytes for bytes under one");
        let mut file = gzip_member(&stream, &made);
        let size_at = file.len() - 4;
        file[size_at..].copy_from_slice(&stated.to_le_bytes());
        let mut held = Inflated::default();
        let refused = gunzip_into::<true>(&file, &mut held).expect_err("a size the member does not make");
        assert_eq!(refused.what, "a size the bytes do not match");
        assert!(held.bytes.is_reserved() && held.bytes == made);
        assert_eq!(held.bytes.capacity(), REGION_STEP, "the megabyte the member was written into");
    }

    /// Bits packed as deflate packs them, the first into a byte's lowest bit.
    #[derive(Default)]
    struct Packed {
        bytes: Vec<u8>,
        count: usize,
    }

    impl Packed {
        fn bit(&mut self, bit: u32) {
            if self.count.is_multiple_of(8) {
                self.bytes.push(0);
            }
            *self.bytes.last_mut().expect("a byte to set the bit in") |= (bit as u8) << (self.count % 8);
            self.count += 1;
        }

        /// The low `n` bits of `value`, the lowest first.
        fn bits(&mut self, value: u32, n: u32) {
            for k in 0..n {
                self.bit((value >> k) & 1);
            }
        }

        /// A Huffman code of `n` bits, its highest bit first.
        fn code(&mut self, code: u32, n: u32) {
            for k in (0..n).rev() {
                self.bit((code >> k) & 1);
            }
        }
    }

    /// A deflate stream of `blocks` fixed blocks, each `literals` literals and
    /// then `runs` copies of 258 bytes from four bytes back, and the bytes it
    /// inflates to.
    fn fixed_blocks(blocks: usize, literals: usize, runs: usize) -> (Vec<u8>, Vec<u8>) {
        let mut packed = Packed::default();
        let mut made: Vec<u8> = Vec::new();
        for block in 0..blocks {
            packed.bits(u32::from(block + 1 == blocks), 1);
            packed.bits(1, 2);
            for k in 0..literals {
                // A literal under 144 has the eight-bit code 0x30 and itself.
                let byte = ((block + k) * 7 % 128) as u8;
                packed.code(0x30 + u32::from(byte), 8);
                made.push(byte);
            }
            for _ in 0..runs {
                // Length 258 is symbol 285, the eight-bit code 0xC5, and
                // distance 4 the five-bit code 3. Neither takes extra bits.
                packed.code(0xC5, 8);
                packed.code(3, 5);
                for _ in 0..258 {
                    let b = made[made.len() - 4];
                    made.push(b);
                }
            }
            // The end of the block is seven zero bits.
            packed.code(0, 7);
        }
        (packed.bytes, made)
    }

    /// A stream that packs far better than four to one inflates to its bytes
    /// whether its room is made at a block's end or runs out inside a block,
    /// and its symbols account for every bit and byte.
    #[test]
    fn a_stream_that_outgrows_its_room_inflates_to_its_bytes() {
        for (blocks, literals, runs) in [(8, 4, 1000), (200, 250, 8)] {
            let (stream, made) = fixed_blocks(blocks, literals, runs);
            assert!(made.len() > stream.len() * 8, "{blocks} blocks of {literals} literals and {runs} copies pack past eight to one");
            let inflated = inflate(&stream).expect("fixed blocks");
            assert_eq!(inflated.consumed, stream.len());
            assert!(inflated.bytes == made, "{blocks} blocks of {literals} literals and {runs} copies");
            assert_eq!(bits_of(&inflated.symbols), stream.len() * 8);
            assert_eq!(made_of(&inflated.symbols), made.len());
        }
    }

    /// Members that pack far better than four to one gunzip to their bytes,
    /// each from where the one before it ended.
    #[test]
    fn members_that_outgrow_their_room_gunzip_to_their_bytes() {
        let (stream, made) = fixed_blocks(40, 250, 8);
        let mut file = Vec::new();
        for _ in 0..5 {
            file.extend_from_slice(b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\xff");
            file.extend_from_slice(&stream);
            file.extend_from_slice(&crc32(&made).to_le_bytes());
            file.extend_from_slice(&(made.len() as u32).to_le_bytes());
        }
        let read = gunzip(&file).expect("five members");
        assert_eq!(read.consumed, file.len());
        assert_eq!(read.members.len(), 5);
        for (k, member) in read.members.iter().enumerate() {
            assert_eq!((member.made_start, member.made_end), (k * made.len(), (k + 1) * made.len()));
            assert!(read.bytes[member.made_start..member.made_end] == made[..], "member {k}");
        }
        assert_eq!(bits_of(&read.symbols), file.len() * 8);
    }

    /// A stream's first room is a stated size and a copy's overrun, with no
    /// ratio read, where deflate can make that size from the input, limited
    /// to the room that input is given ahead; and four bytes a byte, with the
    /// ratio read, where deflate cannot make it or none is stated.
    #[test]
    fn a_stated_size_is_the_first_room_where_the_input_can_make_it() {
        let overrun = super::ahead::OVERRUN;
        assert_eq!(Room::ByRatio.first(100), (400, true));
        assert_eq!(Room::Stated(0).first(100), (overrun, false));
        assert_eq!(Room::Stated(5000).first(100), (5000 + overrun, false));
        assert_eq!(Room::Stated(100 * ROOM_MULTIPLE - overrun).first(100), (100 * ROOM_MULTIPLE, false));
        assert_eq!(Room::Stated(100 * ROOM_MULTIPLE - overrun + 1).first(100), (100 * ROOM_MULTIPLE, false));
        assert_eq!(Room::Stated(100 * MOST_PER_BYTE).first(100), (100 * ROOM_MULTIPLE, false));
        assert_eq!(Room::Stated(100 * MOST_PER_BYTE + 1).first(100), (400, true));
        assert_eq!(Room::Stated(usize::MAX).first(100), (400, true));
    }

    /// A stream stated to make more than its input is given room for ahead,
    /// as a ZIP entry, a PNG or a TIFF strip can state, starts in the room
    /// that input is given and inflates to its bytes, bare and in a zlib
    /// stream.
    #[test]
    fn a_stream_stated_to_make_more_than_its_room_ahead_starts_in_that_room() {
        let (stream, made) = fixed_blocks(2, 250, 8);
        let stated = stream.len() * MOST_PER_BYTE;
        let bare = inflate_stated(&stream, stated).expect("fixed blocks");
        assert!(bare.bytes == made);
        assert_eq!(bare.bytes.capacity(), stream.len() * ROOM_MULTIPLE, "the room a bare stream is given ahead");
        // The stream between a zlib header and the Adler-32 of its bytes.
        let wrapped = [b"\x78\x9c".as_slice(), &stream, &adler32(&made).to_be_bytes()].concat();
        let inside = zlib_stated(&wrapped, stated).expect("a zlib stream");
        assert!(inside.bytes == made);
        assert_eq!(inside.bytes.capacity(), (wrapped.len() - 2) * ROOM_MULTIPLE, "the room a zlib stream's bytes past its header are given ahead");
    }

    /// A stream makes the same bytes and map whatever size it is given: its
    /// own, half of it, twice it, more than its input can make, and none.
    /// Given its own it makes them in that room and never makes room again.
    #[test]
    fn a_stream_inflates_the_same_whatever_size_it_is_given() {
        let (stream, made) = fixed_blocks(200, 250, 8);
        let plain = inflate(&stream).expect("fixed blocks");
        for size in [made.len(), made.len() / 2, made.len() * 2, stream.len() * MOST_PER_BYTE + 1, 0] {
            let given = inflate_stated(&stream, size).expect("fixed blocks");
            assert!(given.bytes == plain.bytes && given.symbols == plain.symbols, "given {size}");
            assert_eq!(given.consumed, plain.consumed, "given {size}");
        }
        let exact = inflate_stated(&stream, made.len()).expect("fixed blocks");
        assert_eq!(exact.bytes.capacity(), made.len() + super::ahead::OVERRUN, "the stated room held the stream");
    }

    /// A stream inflates to the same bytes and entries alone, where its last
    /// symbols are read from a buffer filled a byte at a time, and with other
    /// bytes after it, where every symbol is read from a buffer filled eight
    /// bytes at a time.
    #[test]
    fn a_stream_inflates_the_same_with_bytes_after_it() {
        let (fixed, _) = fixed_blocks(8, 250, 8);
        for stream in [&fixed[..], &DYNAMIC[2..DYNAMIC.len() - 4], &ZLIB[2..ZLIB.len() - 4]] {
            let alone = inflate(stream).expect("inflates");
            for after in [1, 7, 8, 9, 64] {
                let mut followed = stream.to_vec();
                followed.resize(stream.len() + after, 0xFF);
                let read = inflate(&followed).expect("inflates");
                assert!(read.bytes == alone.bytes && read.symbols == alone.symbols, "{after} bytes after");
                assert_eq!(read.consumed, alone.consumed, "{after} bytes after");
            }
        }
    }

    /// A gzip member of `stream`, which inflates to `made`.
    fn gzip_member(stream: &[u8], made: &[u8]) -> Vec<u8> {
        let mut member = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\xff".to_vec();
        member.extend_from_slice(stream);
        member.extend_from_slice(&crc32(made).to_le_bytes());
        member.extend_from_slice(&(made.len() as u32).to_le_bytes());
        member
    }

    /// gunzip makes a file of one member in the room its last four bytes
    /// state, where that is more than four bytes a byte. A file whose last
    /// member is the smallest, and one ending in an empty member as a BGZF
    /// file does, gunzip to their bytes.
    #[test]
    fn gunzip_takes_a_files_stated_size_as_its_first_room() {
        let (stream, made) = fixed_blocks(40, 250, 8);
        let one = gunzip(&gzip_member(&stream, &made)).expect("one member");
        assert!(one.bytes == made);
        assert_eq!(one.bytes.capacity(), made.len() + super::ahead::OVERRUN, "the stated room held the member");
        let (small_stream, small) = fixed_blocks(2, 250, 8);
        let file = [gzip_member(&stream, &made), gzip_member(&stream, &made), gzip_member(&small_stream, &small)].concat();
        let three = gunzip(&file).expect("three members");
        assert!(three.bytes == [made.clone(), made.clone(), small].concat());
        assert_eq!(three.consumed, file.len());
        // An empty stream is one fixed block holding its end-of-block code.
        let file = [gzip_member(&stream, &made), gzip_member(b"\x03\x00", b"")].concat();
        let two = gunzip(&file).expect("a member and an empty one");
        assert!(two.bytes == made);
        assert_eq!(two.members.len(), 2);
    }

    /// A gzip file whose trailer states more than its member makes, and more
    /// than the room the file is given ahead, is refused with that room and
    /// no more. The same figure in four bytes after a member whose
    /// trailer is true leaves the member made in the room it is given ahead.
    #[test]
    fn a_gzip_whose_trailer_states_more_than_it_makes_takes_no_more_than_its_room_ahead() {
        let (stream, made) = fixed_blocks(2, 250, 8);
        // What gunzip reads the first member from: the stream and its trailer.
        let body = stream.len() + 8;
        // The most that many bytes are believed to make.
        let stated = (body * MOST_PER_BYTE) as u32;
        assert!(stated as usize > body * ROOM_MULTIPLE, "the stated size is past the room ahead");
        let mut file = gzip_member(&stream, &made);
        let size_at = file.len() - 4;
        file[size_at..].copy_from_slice(&stated.to_le_bytes());
        let mut held = Inflated::default();
        let refused = gunzip_into::<true>(&file, &mut held).expect_err("a size the member does not make");
        assert_eq!(refused.what, "a size the bytes do not match");
        assert_eq!(held.bytes.capacity(), body * ROOM_MULTIPLE, "the room the refused file had");
        let trailed = [gzip_member(&stream, &made), stated.to_le_bytes().to_vec()].concat();
        let read = gunzip(&trailed).expect("a member and four bytes more");
        assert!(read.bytes == made);
        assert_eq!(read.consumed, trailed.len() - 4);
        assert_eq!(read.bytes.capacity(), (body + 4) * ROOM_MULTIPLE, "the room the member was made in");
    }

    fn forty_lines() -> Vec<u8> {
        (0..40u32).flat_map(|i| format!("line {i}: the quick brown fox {}\n", i * i).into_bytes()).collect()
    }

    /// The bits every symbol took, which add up to the stream's.
    fn bits_of(symbols: &[u32]) -> usize {
        symbols.iter().map(|&s| (s >> 16) as usize).sum()
    }

    fn made_of(symbols: &[u32]) -> usize {
        symbols.iter().map(|&s| (s & 0xFFFF) as usize).sum()
    }

    #[test]
    fn each_kind_of_block_inflates_to_its_bytes() {
        let fixed = zlib(ZLIB).expect("a fixed block");
        assert_eq!(fixed.bytes, TEXT);
        assert_eq!(fixed.consumed, ZLIB.len());
        let stored = zlib(STORED).expect("a stored block");
        assert_eq!(stored.bytes, TEXT);
        let dynamic = zlib(DYNAMIC).expect("a dynamic block");
        assert_eq!(dynamic.bytes, forty_lines());
        for packed in [&fixed, &stored, &dynamic] {
            assert_eq!(bits_of(&packed.symbols), packed.consumed * 8, "the symbols account for every bit");
            assert_eq!(made_of(&packed.symbols), packed.bytes.len(), "the symbols account for every byte made");
        }
        // A literal is one byte from one code; a match makes its length from
        // the bits of its two codes.
        let symbols: Vec<(u32, u32)> = fixed.symbols.iter().map(|&s| (s & 0xFFFF, s >> 16)).collect();
        assert_eq!(symbols[0], (0, 16), "the zlib header");
        assert_eq!(symbols[1], (0, 3), "the block header");
        assert_eq!(symbols[2], (1, 8), "h");
        assert!(symbols.iter().any(|&(made, _)| made > 1), "a match: {symbols:?}");
    }

    #[test]
    fn gunzip_reads_every_member_and_checks_the_trailer() {
        let one = gunzip(GZIP).expect("a gzip file");
        assert_eq!(one.bytes, TEXT);
        assert_eq!(one.members.len(), 1);
        assert_eq!(one.members[0].name.as_deref(), Some("notes.txt"));
        assert_eq!((one.members[0].start, one.members[0].end, one.consumed), (0, GZIP.len(), GZIP.len()));
        assert_eq!(bits_of(&one.symbols), GZIP.len() * 8);
        let two = gunzip(&[GZIP, GZIP].concat()).expect("two members");
        assert_eq!(two.bytes, [TEXT, TEXT].concat());
        assert_eq!(two.members[1].start, GZIP.len());
        assert_eq!((two.members[1].made_start, two.members[1].made_end), (TEXT.len(), 2 * TEXT.len()));
        let mut trailed = GZIP.to_vec();
        trailed.extend_from_slice(b"after");
        assert_eq!(gunzip(&trailed).expect("a member then other bytes").consumed, GZIP.len());
    }

    #[test]
    fn a_stream_that_does_not_check_is_refused_naming_the_byte() {
        let mut bad = GZIP.to_vec();
        bad[31] ^= 1;
        assert_eq!(gunzip(&bad).expect_err("a wrong CRC").to_string(), "a CRC-32 the bytes do not match at byte 31");
        let mut short = GZIP.to_vec();
        short.truncate(30);
        assert_eq!(gunzip(&short).expect_err("a stream cut short").what, "the stream ends inside a code");
        let mut adler = ZLIB.to_vec();
        adler[16] ^= 1;
        assert_eq!(zlib(&adler).expect_err("a wrong Adler-32").to_string(), "an Adler-32 the bytes do not match at byte 13");
        assert_eq!(zlib(b"\x78\x9d\x00").expect_err("a header whose check fails").at, 1);
        assert_eq!(zlib(b"\x78\xbb\x00\x00\x00\x00").expect_err("a dictionary").what, "a preset dictionary");
        assert_eq!(inflate(b"\x07").expect_err("the reserved type").what, "a block of the reserved type");
        assert_eq!(gunzip(b"plain").expect_err("no header").what, "no gzip header");
    }

    #[test]
    fn the_checks_are_the_ones_gzip_and_zlib_write() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(crc32(b""), 0);
        assert_eq!(adler32(b""), 1);
        let mut long = Inflated::default();
        long.advance(70_000, 600_000);
        assert_eq!((made_of(&long.symbols), bits_of(&long.symbols)), (70_000, 600_000), "an advance too wide for one entry takes several");
    }
}
