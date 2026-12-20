//! The xz file format, as its specification lays it out: streams in a row
//! with padding between them, each a header of the magic and the stream
//! flags, blocks of a header, LZMA2 data behind the delta and BCJ x86 filters
//! where the header names them, padding and a check, then an index of every
//! block and a footer that gives the index's size and repeats the flags.
//! Every check is verified, CRC-32, CRC-64 or SHA-256, and the index is held
//! against the blocks it describes; bytes after the last stream that are
//! neither padding nor a stream are refused, as xz refuses them. Where the
//! system refuses the memory for the bytes or the records, a decode says so
//! as [`ReadError::Refused`]. `head` reads only a file's first bytes, and
//! `rest` reads the rest of the file from where `head` stopped.

use crate::inflate::Inflated;
use crate::lzma;
use crate::spill::ReadError;

const MAGIC: &[u8] = b"\xFD7zXZ\x00";
const FOOTER_MAGIC: &[u8] = b"YZ";

/// Whether `bytes` open an xz stream: the magic and stream flags xz defines.
#[must_use]
pub fn is_xz(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC) && bytes.get(6) == Some(&0) && bytes.get(7).is_some_and(|&f| f & 0xF0 == 0)
}

/// The CRC-64 of `data`, as xz writes it.
#[must_use]
pub fn crc64(data: &[u8]) -> u64 {
    crate::crc_simd::xz(data)
}

/// The CRC-64 table for the ECMA-182 polynomial, reflected, as xz uses it: it
/// moves the CRC one byte on.
#[cfg(test)]
const CRC64_TABLE: [u64; 256] = {
    let mut table = [0u64; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u64;
        let mut k = 0;
        while k < 8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xC96C_5795_D787_0F42 } else { crc >> 1 };
            k += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

/// The CRC-64 of `data` one byte a step, the reading [`crc64`] is held to.
#[cfg(test)]
pub(crate) fn crc64_a_byte_a_step(data: &[u8]) -> u64 {
    let mut crc = u64::MAX;
    for &b in data {
        crc = CRC64_TABLE[((crc ^ u64::from(b)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// `a` times `b` modulo the CRC-64 polynomial, each held reflected as the CRC
/// holds it, its bit 63 the coefficient of x^0.
const fn crc64_times(a: u64, mut b: u64) -> u64 {
    let mut product = 0u64;
    let mut bit = 1u64 << 63;
    while bit != 0 {
        if a & bit != 0 {
            product ^= b;
        }
        bit >>= 1;
        b = if b & 1 != 0 { (b >> 1) ^ 0xC96C_5795_D787_0F42 } else { b >> 1 };
    }
    product
}

/// x to the power 8·`n` modulo the CRC-64 polynomial, reflected: what the
/// CRC-64 of some bytes is multiplied by when `n` more bytes follow them.
fn crc64_shift(mut n: u64) -> u64 {
    let mut power = 1u64 << 63;
    let mut square = 1u64 << 55;
    while n != 0 {
        if n & 1 != 0 {
            power = crc64_times(square, power);
        }
        square = crc64_times(square, square);
        n >>= 1;
    }
    power
}

/// The CRC-64 of bytes `a` followed by bytes `b`, from the CRC-64 of each and
/// the length of `b`: `a`'s moved past `b`'s bytes, and `b`'s added.
fn crc64_join(crc_a: u64, crc_b: u64, len_b: u64) -> u64 {
    crc64_times(crc64_shift(len_b), crc_a) ^ crc_b
}

/// The CRC-64 of `data` read in pieces of `piece` bytes across the cores and
/// joined in order: the [`crc64`] of the whole.
pub(crate) fn crc64_in_pieces(data: &[u8], piece: usize) -> u64 {
    let pieces: Vec<&[u8]> = data.chunks(piece).collect();
    if pieces.len() < 2 {
        return crc64(data);
    }
    let crcs = crate::filled::made_taking(pieces.len(), crate::inflate::crc_ns(piece), |k| crc64(pieces[k]));
    let whole = crc64_shift(piece as u64);
    let mut crc = crcs[0];
    for (&next, part) in crcs.iter().zip(&pieces).skip(1) {
        crc = if part.len() == piece { crc64_times(whole, crc) ^ next } else { crc64_join(crc, next, part.len() as u64) };
    }
    crc
}

/// [`crc64_across_cores`] as a process that folds on `fold` reads it: in
/// pieces from the size [`crate::inflate::crc_split`] gives that width, else
/// on one thread.
fn crc64_split_as(data: &[u8], fold: crate::crc_simd::Fold) -> u64 {
    let (from, piece) = crate::inflate::crc_split(fold);
    if data.len() < from {
        return crc64(data);
    }
    crc64_in_pieces(data, piece)
}

/// The CRC-64 of `data`, as [`crc64`] gives it, read across the cores in
/// pieces and joined in order from the size [`crate::inflate::crc_split`]
/// gives the registers this process folds on, else on one thread, as a
/// block's check is read. The CRC-64 takes the CRC-32's sizes: over the same
/// prose on 24 threads one thread read a megabyte's in 445 microseconds
/// through the tables and in 84, 36 and 17 on registers of 16, 32 and 64
/// bytes, and from those sizes the pieces took 0.66, 0.50, 0.50 and 0.44 of
/// one thread's time, at half the size on the three registers 1.14, 1.18 and
/// 1.10 of it, and at 16 MB 0.13, 0.18, 0.23 and 0.23.
pub(crate) fn crc64_across_cores(data: &[u8]) -> u64 {
    crc64_split_as(data, crate::crc_simd::fold())
}

/// A filter of a block's chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Lzma2 { dictionary: u32 },
    Delta { distance: usize },
    X86 { start: u32 },
}

impl Filter {
    fn name(self) -> &'static str {
        match self {
            Filter::Lzma2 { .. } => "lzma2",
            Filter::Delta { .. } => "delta",
            Filter::X86 { .. } => "x86",
        }
    }
}

/// The check a stream's flags name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    None,
    Crc32,
    Crc64,
    Sha256,
}

impl Check {
    fn from_flags(flags: u8) -> Result<Check, String> {
        match flags & 0x0F {
            0 => Ok(Check::None),
            1 => Ok(Check::Crc32),
            4 => Ok(Check::Crc64),
            10 => Ok(Check::Sha256),
            id => Err(format!("a check of id {id}, which xz reserves")),
        }
    }

    fn size(self) -> usize {
        match self {
            Check::None => 0,
            Check::Crc32 => 4,
            Check::Crc64 => 8,
            Check::Sha256 => 32,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Check::None => "none",
            Check::Crc32 => "crc32",
            Check::Crc64 => "crc64",
            Check::Sha256 => "sha256",
        }
    }

    fn verify(self, data: &[u8], stored: &[u8]) -> bool {
        match self {
            Check::None => true,
            Check::Crc32 => stored == crate::inflate::crc32_across_cores(data).to_le_bytes(),
            Check::Crc64 => stored == crc64_across_cores(data).to_le_bytes(),
            Check::Sha256 => stored == crate::checksum::sha256(data),
        }
    }
}

/// One block as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// The byte the block header starts at.
    pub at: usize,
    /// How many bytes the header, the data, the padding and the check take.
    pub len: usize,
    pub filters: Vec<Filter>,
    /// How many bytes it made.
    pub made: usize,
}

/// An xz file as read: the bytes of every block of every stream, the streams
/// counted, the blocks, and the check the first stream names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decoded {
    pub out: Inflated,
    pub streams: usize,
    pub blocks: Vec<Block>,
    pub check: Option<Check>,
}

impl Decoded {
    /// The names of the first block's filters, in the order the header lists
    /// them, LZMA2 last.
    #[must_use]
    pub fn filter_names(&self) -> Vec<&'static str> {
        match self.blocks.first() {
            Some(block) => block.filters.iter().map(|f| f.name()).collect(),
            None => Vec::new(),
        }
    }

    /// The check's name, where a stream was read.
    #[must_use]
    pub fn check_name(&self) -> Option<&'static str> {
        self.check.map(Check::name)
    }
}

/// A variable-length integer at `pos`: seven bits a byte, low first, up to
/// nine bytes, with no byte spent on a zero that a shorter form would not
/// need.
fn vli(data: &[u8], pos: &mut usize, what: &str) -> Result<u64, String> {
    let mut value = 0u64;
    for i in 0..9 {
        let Some(&byte) = data.get(*pos) else {
            return Err(format!("{what} cut short at byte {}", *pos));
        };
        *pos += 1;
        value |= u64::from(byte & 0x7F) << (7 * i);
        if byte & 0x80 == 0 {
            if byte == 0 && i > 0 {
                return Err(format!("{what} at byte {} written in more bytes than it needs", *pos - i - 1));
            }
            return Ok(value);
        }
    }
    Err(format!("{what} at byte {} of over nine bytes", *pos - 9))
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

/// The filter a block header's filter flags name.
fn filter(id: u64, props: &[u8], at: usize) -> Result<Filter, String> {
    match id {
        0x21 => {
            let [byte] = props else {
                return Err(format!("LZMA2 filter properties of {} bytes at byte {at}, not 1", props.len()));
            };
            Ok(Filter::Lzma2 { dictionary: lzma::dictionary_size(*byte)? })
        }
        0x03 => {
            let [byte] = props else {
                return Err(format!("delta filter properties of {} bytes at byte {at}, not 1", props.len()));
            };
            Ok(Filter::Delta { distance: usize::from(*byte) + 1 })
        }
        0x04 => match props {
            [] => Ok(Filter::X86 { start: 0 }),
            [a, b, c, d] => Ok(Filter::X86 { start: u32::from_le_bytes([*a, *b, *c, *d]) }),
            _ => Err(format!("x86 filter properties of {} bytes at byte {at}, not 0 or 4", props.len())),
        },
        0x05 => Err("the PowerPC filter, which is not read".to_string()),
        0x06 => Err("the IA-64 filter, which is not read".to_string()),
        0x07 => Err("the ARM filter, which is not read".to_string()),
        0x08 => Err("the ARM-Thumb filter, which is not read".to_string()),
        0x09 => Err("the SPARC filter, which is not read".to_string()),
        0x0A => Err("the ARM64 filter, which is not read".to_string()),
        0x0B => Err("the RISC-V filter, which is not read".to_string()),
        other => Err(format!("a filter of id {other:#x}, which xz does not define")),
    }
}

/// The header of a block: its filters and its stated sizes, and how many
/// bytes it takes.
struct Header {
    len: usize,
    filters: Vec<Filter>,
    compressed: Option<u64>,
    uncompressed: Option<u64>,
}

/// The block header at `at`, whose first byte is not zero.
fn block_header(data: &[u8], at: usize) -> Result<Header, String> {
    let len = (usize::from(data[at]) + 1) * 4;
    let Some(header) = data.get(at..at + len) else {
        return Err(format!("a block header of {len} bytes cut short at byte {at}"));
    };
    let Some(stored) = u32_le(header, len - 4) else {
        return Err(format!("a block header cut short at byte {at}"));
    };
    if stored != crate::inflate::crc32(&header[..len - 4]) {
        return Err(format!("a block header at byte {at} whose CRC-32 its bytes do not match"));
    }
    let flags = header[1];
    if flags & 0x3C != 0 {
        return Err(format!("a block header at byte {at} with reserved flag bits set, which xz does not define"));
    }
    let count = usize::from(flags & 3) + 1;
    // The fields end before the CRC-32; a field that runs into it is cut
    // short.
    let body = &header[..len - 4];
    let mut pos = 2;
    let compressed = if flags & 0x40 != 0 { Some(vli(body, &mut pos, "the compressed size")?) } else { None };
    let uncompressed = if flags & 0x80 != 0 { Some(vli(body, &mut pos, "the uncompressed size")?) } else { None };
    if compressed == Some(0) {
        return Err(format!("a block header at byte {at} that states a compressed size of 0"));
    }
    if compressed.is_some_and(|c| c >= 1 << 63) || uncompressed.is_some_and(|u| u >= 1 << 63) {
        return Err(format!("a block header at byte {at} that states a size of 2^63 or over"));
    }
    let mut filters = Vec::with_capacity(count);
    for k in 0..count {
        let id = vli(body, &mut pos, "a filter id")?;
        let props_len = vli(body, &mut pos, "a filter's properties size")? as usize;
        let Some(props) = body.get(pos..pos.saturating_add(props_len)) else {
            return Err(format!("filter properties cut short at byte {}", at + pos));
        };
        let f = filter(id, props, at + pos)?;
        pos += props_len;
        let last = k + 1 == count;
        match (f, last) {
            (Filter::Lzma2 { .. }, false) => {
                return Err(format!("a block header at byte {at} with LZMA2 before the last filter, where xz allows it last alone"));
            }
            (Filter::Delta { .. } | Filter::X86 { .. }, true) => {
                return Err(format!("a block header at byte {at} whose last filter is {}, where xz needs LZMA2 last", f.name()));
            }
            _ => {}
        }
        filters.push(f);
    }
    if body[pos..].iter().any(|&b| b != 0) {
        return Err(format!("a block header at byte {at} with padding that is not zero, which may be a field this reader does not know"));
    }
    Ok(Header { len, filters, compressed, uncompressed })
}

/// Where a block's compressed data ends: at the stated size where the header
/// gives one and the data holds it, else at the end of the data.
fn block_end(data: &[u8], pos: usize, stated: Option<u64>, block_at: usize) -> Result<usize, String> {
    let Some(size) = stated else {
        return Ok(data.len());
    };
    let end = match usize::try_from(size) {
        Ok(size) => pos.checked_add(size).filter(|&end| end <= data.len()),
        Err(_too_wide) => None,
    };
    match end {
        Some(end) => Ok(end),
        None => Err(format!("a block at byte {block_at} that states {size} compressed bytes, past the end of the data")),
    }
}

/// What reading one block made: its bytes and the symbols the map back
/// records, the padding after its data, and the byte its check ends at.
struct BlockRead {
    block: Inflated,
    padding: usize,
    end: usize,
}

/// The block at `block_at` under `header`, the `ordinal`th of the file,
/// read whole: its data decoded and its filters undone, its stated sizes,
/// padding and check held against what it made, as [`decode`] reads it.
///
/// # Errors
///
/// What [`decode`] refuses of a block.
fn read_block(data: &[u8], block_at: usize, header: &Header, check: Check, ordinal: usize) -> Result<BlockRead, ReadError> {
    let BlockData { at, end, dictionary, sizes } = block_data(data, block_at, header)?;
    let block = lzma::decode_lzma2_making(&data[at..end], dictionary, sizes).map_err(|why| why.reworded(|words| format!("block {ordinal} at byte {block_at}: {words}")))?;
    finish_block(data, block_at, header, check, at, block)
}

/// Where a block's LZMA2 data is, the dictionary it decodes under, and what
/// its chunk headers state it makes and takes.
struct BlockData {
    at: usize,
    end: usize,
    dictionary: u32,
    sizes: Option<(u64, usize)>,
}

/// Where the data of the block at `block_at` under `header` is, read before
/// any of it is decoded: the chunk headers state what the block makes and
/// takes, so a header stating other sizes is refused at once, as it is once
/// the block has decoded, and the bytes they state are made room for.
///
/// # Errors
///
/// [`ReadError::Invalid`] for a header with no filter, a compressed size past
/// the end of the data, or sizes the chunk headers do not state.
fn block_data(data: &[u8], block_at: usize, header: &Header) -> Result<BlockData, ReadError> {
    let at = block_at + header.len;
    let Some(Filter::Lzma2 { dictionary }) = header.filters.last().copied() else {
        return Err(ReadError::Invalid(format!("a block header at byte {block_at} with no filter")));
    };
    let end = block_end(data, at, header.compressed, block_at)?;
    let sizes = lzma::lzma2_sizes(&data[at..end]);
    if let Some((made, took)) = sizes {
        if let Some(stated) = header.compressed
            && stated != took as u64
        {
            return Err(ReadError::Invalid(format!("a block at byte {block_at} that states {stated} compressed bytes and holds {took}")));
        }
        if let Some(stated) = header.uncompressed
            && stated != made
        {
            return Err(ReadError::Invalid(format!("a block at byte {block_at} that states {stated} uncompressed bytes and makes {made}")));
        }
    }
    Ok(BlockData { at, end, dictionary, sizes })
}

/// The block at `block_at` under `header`, its data at `at` decoded to
/// `block`, held against what it states: its sizes against what it made and
/// took, its filters undone, its padding and its check read.
///
/// # Errors
///
/// What [`decode`] refuses of a block once its data has decoded.
fn finish_block(data: &[u8], block_at: usize, header: &Header, check: Check, at: usize, mut block: Inflated) -> Result<BlockRead, ReadError> {
    let mut pos = at;
    if let Some(stated) = header.compressed
        && stated != block.consumed as u64
    {
        return Err(ReadError::Invalid(format!("a block at byte {block_at} that states {stated} compressed bytes and holds {}", block.consumed)));
    }
    if let Some(stated) = header.uncompressed
        && stated != block.bytes.len() as u64
    {
        return Err(ReadError::Invalid(format!("a block at byte {block_at} that states {stated} uncompressed bytes and makes {}", block.bytes.len())));
    }
    for f in header.filters.iter().rev().skip(1) {
        match *f {
            Filter::Delta { distance } => lzma::undo_delta(&mut block.bytes, distance),
            Filter::X86 { start } => lzma::undo_x86(&mut block.bytes, start),
            Filter::Lzma2 { .. } => {}
        }
    }
    pos += block.consumed;
    let padding = (4 - block.consumed % 4) % 4;
    let Some(pad) = data.get(pos..pos + padding) else {
        return Err(ReadError::Invalid(format!("a block's padding cut short at byte {pos}")));
    };
    if pad.iter().any(|&b| b != 0) {
        return Err(ReadError::Invalid(format!("a block's padding at byte {pos} that is not zero")));
    }
    pos += padding;
    let Some(stored) = data.get(pos..pos + check.size()) else {
        return Err(ReadError::Invalid(format!("a block's check cut short at byte {pos}")));
    };
    if !check.verify(&block.bytes, stored) {
        return Err(ReadError::Invalid(format!("a block at byte {block_at} whose {} check its bytes do not match", check.name())));
    }
    Ok(BlockRead { block, padding, end: pos + check.size() })
}

/// `value` as a count of bytes of `data`: None past its length.
fn within(data: &[u8], value: u64) -> Option<usize> {
    match usize::try_from(value) {
        Ok(count) if count <= data.len() => Some(count),
        Ok(_past_the_data) => None,
        Err(_wider_than_an_address) => None,
    }
}

/// The variable-length integer at `pos` of an index that ends at byte `end`,
/// `pos` moved past it: None where it does not read or runs past the index.
fn index_field(data: &[u8], pos: &mut usize, end: usize) -> Option<u64> {
    match vli(data, pos, "an index field") {
        Ok(value) if *pos <= end => Some(value),
        Ok(_past_the_index) => None,
        Err(_read_in_its_turn) => None,
    }
}

/// Where the index of the stream that ends at byte `end` of `data` starts,
/// and where its footer starts, past the stream padding before `end`: None
/// where no footer reads there or its index would start before byte 0.
fn index_before(data: &[u8], mut end: usize) -> Option<(usize, usize)> {
    while end >= 4 && data[end - 4..end] == [0; 4] {
        end -= 4;
    }
    let footer_at = end.checked_sub(12)?;
    let footer = &data[footer_at..end];
    if &footer[10..12] != FOOTER_MAGIC {
        return None;
    }
    let index_at = footer_at.checked_sub(within(data, (u64::from(u32_le(footer, 4)?) + 1) * 4)?)?;
    Some((index_at, footer_at))
}

/// Where every block of `data` starts and the check its stream's header
/// names, in order, read without decoding a block: from the end back, each
/// stream's footer gives its index, the index gives its blocks' unpadded
/// sizes, and their padded sum gives the stream header. None where the walk
/// does not reach byte 0 through stream padding, footers, indexes and stream
/// headers that read, whatever the headers of the blocks state.
fn blocks_from_the_index(data: &[u8]) -> Option<Vec<(usize, Check)>> {
    let mut streams: Vec<Vec<(usize, Check)>> = Vec::new();
    let mut end = data.len();
    while end > 0 {
        let (index_at, footer_at) = index_before(data, end)?;
        if data.get(index_at) != Some(&0) {
            return None;
        }
        let mut pos = index_at + 1;
        let count = index_field(data, &mut pos, footer_at)?;
        let mut offsets = Vec::new();
        let mut size = 0usize;
        for _record in 0..count {
            let unpadded = within(data, index_field(data, &mut pos, footer_at)?)?;
            index_field(data, &mut pos, footer_at)?;
            offsets.push(size);
            size = size.checked_add(unpadded.next_multiple_of(4))?;
        }
        let first_block = index_at.checked_sub(size)?;
        let stream_at = first_block.checked_sub(12)?;
        if !data[stream_at..].starts_with(MAGIC) {
            return None;
        }
        let check = match Check::from_flags(data[stream_at + 7]) {
            Ok(check) => check,
            Err(_refused_in_its_turn) => return None,
        };
        streams.push(offsets.into_iter().map(|offset| (first_block + offset, check)).collect());
        end = stream_at;
    }
    Some(streams.into_iter().rev().flatten().collect())
}

/// A block read ahead: the check it was read under, and its header and its
/// read, or why it did not read.
type ReadAhead = (Check, Result<(Header, BlockRead), ReadError>);

/// A block's place among the reads ahead: to be read, the first block a head
/// read part way, to be read on from where it stopped, or read.
enum Slot<'a> {
    Waiting,
    Begun(Box<First<'a>>),
    Read(ReadAhead),
}

/// The blocks of a file read ahead across the cores, from where its indexes
/// place them, before [`decode`] reads the file in order: the byte each block
/// starts at, and the block read there.
struct Ahead {
    at: Vec<usize>,
    reads: Vec<Option<ReadAhead>>,
}

impl Ahead {
    /// Nothing read ahead.
    fn none() -> Ahead {
        Ahead { at: Vec::new(), reads: Vec::new() }
    }

    /// Every block the indexes of `data` place, read ahead across the cores,
    /// or nothing where they place fewer than two. The first block, where
    /// `first` holds it read part way by a head, is read on from where the
    /// head stopped, as one of the reads, and `first` is left empty.
    fn of<'a>(data: &'a [u8], first: &mut Option<Box<First<'a>>>) -> Ahead {
        /// About how many nanoseconds a compressed byte takes to decode, at the
        /// least, which only says how the blocks are shared.
        const COMPRESSED_BYTE_NS: usize = 20;
        let Some(blocks) = blocks_from_the_index(data).filter(|blocks| blocks.len() >= 2) else {
            return Ahead::none();
        };
        let mut slots: Vec<Slot<'a>> = (0..blocks.len()).map(|_| Slot::Waiting).collect();
        if let Some(begun) = first.take() {
            if blocks[0].0 == begun.block_at && blocks[0].1 == begun.check {
                slots[0] = Slot::Begun(begun);
            } else {
                *first = Some(begun);
            }
        }
        let plan = crate::filled::plan_taking(blocks.len(), data.len() / blocks.len() * COMPRESSED_BYTE_NS);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut slots, 1, |base, slots| {
            for (k, slot) in slots.iter_mut().enumerate() {
                let (block_at, check) = blocks[base + k];
                let read = match std::mem::replace(slot, Slot::Waiting) {
                    Slot::Begun(begun) => begun.finish(data),
                    Slot::Waiting | Slot::Read(_) => block_header(data, block_at)
                        .map_err(ReadError::Invalid)
                        .and_then(|header| read_block(data, block_at, &header, check, 0).map(|read| (header, read))),
                };
                *slot = Slot::Read((check, read));
            }
        });
        let reads = slots
            .into_iter()
            .map(|slot| match slot {
                Slot::Read(read) => Some(read),
                Slot::Waiting | Slot::Begun(_) => None,
            })
            .collect();
        Ahead { at: blocks.into_iter().map(|(block_at, _)| block_at).collect(), reads }
    }

    /// The header and read of the block at byte `at`, once, where it was read
    /// under `check` and read whole.
    fn take(&mut self, at: usize, check: Check) -> Option<(Header, BlockRead)> {
        let k = match self.at.binary_search(&at) {
            Ok(k) => k,
            Err(_no_block_placed_there) => return None,
        };
        match self.reads[k].take() {
            Some((read_under, Ok(read))) if read_under == check => Some(read),
            Some((_read_under_another_check, Ok(_read_again_in_its_turn))) => None,
            Some((_check, Err(_refused_again_in_its_turn))) => None,
            None => None,
        }
    }
}

/// The flags and the check the stream header at byte `pos` of `data` gives.
///
/// # Errors
///
/// [`ReadError::Invalid`] for a header cut short, no magic, flags or a check
/// xz reserves, or a CRC-32 its flags do not match.
fn stream_header(data: &[u8], pos: usize) -> Result<([u8; 2], Check), ReadError> {
    let Some(header) = data.get(pos..pos + 12) else {
        return Err(ReadError::Invalid(format!("a stream header cut short at byte {pos}")));
    };
    if &header[..6] != MAGIC {
        return Err(ReadError::Invalid(format!("no xz magic at byte {pos}")));
    }
    if header[6] != 0 || header[7] & 0xF0 != 0 {
        return Err(ReadError::Invalid(format!("stream flags of {:02x} {:02x} at byte {}, which xz reserves", header[6], header[7], pos + 6)));
    }
    let flags = [header[6], header[7]];
    if u32_le(header, 8) != Some(crate::inflate::crc32(&flags)) {
        return Err(ReadError::Invalid(format!("a stream header at byte {pos} whose CRC-32 its flags do not match")));
    }
    Ok((flags, Check::from_flags(flags[1])?))
}

/// How many bytes past a byte the BCJ x86 filter reads to undo it: a call's
/// or a jump's four-byte target.
const X86_READS_PAST: usize = 4;

/// How many bytes past those asked for a head may make: the bytes the x86
/// filter reads past the last one, and the rest of the LZMA match that makes
/// the last of those, a match being at most 273 bytes.
const PAST_THE_HEAD: usize = X86_READS_PAST + 272;

/// The most bytes the only block of a file may state for [`head`] to decode
/// the file whole: a container of one block that small opens faster decoded
/// whole than through a head and its rest.
const WHOLE_UP_TO: u64 = 32 << 10;

/// Whether the block whose data ends at byte `data_end` of `data`, under its
/// stream's check `check`, is the file's only block: the index the last
/// footer gives starts right after the block's padding and check, so the
/// file is one stream of that one block.
fn is_the_only_block(data: &[u8], data_end: usize, check: Check) -> bool {
    index_before(data, data.len()).is_some_and(|(index_at, _footer_at)| index_at == data_end.next_multiple_of(4) + check.size())
}

/// The first block of a file read part way by [`head`]: the byte it starts
/// at, its header, the check its stream names, where its LZMA2 data starts,
/// what its chunk headers state it makes and takes, its chunks where the next
/// symbol starts, and the bytes they made, its filters not yet undone.
struct First<'a> {
    block_at: usize,
    header: Header,
    check: Check,
    at: usize,
    sizes: (u64, usize),
    chunks: lzma::Lzma2<'a>,
    made: Inflated,
}

impl First<'_> {
    /// The block read on from where the head stopped to its end and held as
    /// [`read_block`] holds it, with no record of how its bytes were made:
    /// its bytes given the room [`decode`] gives them first, then made.
    ///
    /// # Errors
    ///
    /// What [`decode`] refuses of the first block, in the same words.
    fn finish(self: Box<Self>, data: &[u8]) -> Result<(Header, BlockRead), ReadError> {
        let First { block_at, header, check, at, sizes, chunks, mut made } = *self;
        lzma::lzma2_room_for(&mut made, Some(sizes), false)?;
        made.consumed = chunks.rest(&mut made).map_err(|why| why.reworded(|words| format!("block 1 at byte {block_at}: {words}")))?;
        let read = finish_block(data, block_at, &header, check, at, made)?;
        Ok((header, read))
    }
}

/// The head of an xz file as [`head`] reads it, and where the decode of the
/// rest resumes.
pub(crate) struct Head<'a> {
    /// The first bytes the file holds, its filters undone: as many as asked,
    /// or all of them where it holds fewer.
    first: Vec<u8>,
    rest: Rest<'a>,
}

/// Where the rest of an xz file resumes: its first block read part way, or
/// nothing, every byte made already.
enum Rest<'a> {
    Begun(Box<First<'a>>),
    Made(crate::spill::Buffer),
}

impl Head<'_> {
    /// The first bytes the file holds, as many as the head was asked for or
    /// all of them where the file holds fewer.
    pub(crate) fn head(&self) -> &[u8] {
        &self.first
    }
}

impl std::fmt::Debug for Head<'_> {
    /// The bytes of the head, and whether the rest resumes inside the first
    /// block.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Head").field("first", &self.first.len()).field("begun", &matches!(self.rest, Rest::Begun(_))).finish()
    }
}

/// The first `want` bytes of what the xz file `data` holds, or all of it
/// where it holds fewer, and where the decode of the rest resumes. The first
/// stream's header, its first block's header and the sizes its chunks state
/// are read as [`decode`] reads them, and the block's chunks are decoded only
/// as far as the symbol that makes the `want`th byte and the bytes the x86
/// filter reads past it; the filters are undone on a copy of those bytes, so
/// the rest undoes them once over the whole block. A file whose first block
/// makes no more than those bytes, or holds none, or whose chunk headers do
/// not read, is decoded whole. So is a file whose only block states no more
/// than [`WHOLE_UP_TO`] bytes, block after block, since the footer that says
/// it is the only block places none to read ahead. No record of how the
/// bytes were made is kept.
///
/// # Errors
///
/// What [`decode`] refuses of the headers and the symbols read, in the same
/// words and of the same kind.
pub(crate) fn head(data: &[u8], want: usize) -> Result<Head<'_>, ReadError> {
    head_with(data, want, WHOLE_UP_TO)
}

/// [`head`], a file whose only block states no more than `whole_up_to`
/// bytes decoded whole.
///
/// # Errors
///
/// As [`head`].
fn head_with(data: &[u8], want: usize, whole_up_to: u64) -> Result<Head<'_>, ReadError> {
    let (_flags, check) = stream_header(data, 0)?;
    let block_at = 12;
    if data.get(block_at).is_none_or(|&first| first == 0) {
        return whole(data, want, true);
    }
    let header = block_header(data, block_at)?;
    let BlockData { at, end, dictionary, sizes } = block_data(data, block_at, &header)?;
    let asked = want.saturating_add(X86_READS_PAST);
    let Some(sizes) = sizes.filter(|&(made, _took)| made > asked as u64) else {
        return whole(data, want, true);
    };
    if sizes.0 <= whole_up_to && is_the_only_block(data, at + sizes.1, check) {
        return whole(data, want, false);
    }
    let mut chunks = lzma::Lzma2::new(&data[at..end], dictionary);
    let mut made = Inflated::default();
    made.bytes.try_reserve_exact(want.saturating_add(PAST_THE_HEAD + crate::ahead::OVERRUN))?;
    if chunks.head(&mut made, asked).map_err(|why| why.reworded(|words| format!("block 1 at byte {block_at}: {words}")))? {
        return whole(data, want, true);
    }
    let mut first = made.bytes[..asked].to_vec();
    for f in header.filters.iter().rev().skip(1) {
        match *f {
            Filter::Delta { distance } => lzma::undo_delta(&mut first, distance),
            Filter::X86 { start } => lzma::undo_x86(&mut first, start),
            Filter::Lzma2 { .. } => {}
        }
    }
    first.truncate(want);
    Ok(Head { first, rest: Rest::Begun(Box::new(First { block_at, header, check, at, sizes, chunks, made })) })
}

/// The head of the xz file `data` decoded whole: its first `want` bytes, or
/// all of them where it holds fewer, and every byte, nothing left to read;
/// its blocks read ahead across the cores where `across_cores`, as
/// [`decode`] reads them, else block after block.
///
/// # Errors
///
/// What [`decode`] refuses.
fn whole(data: &[u8], want: usize, across_cores: bool) -> Result<Head<'_>, ReadError> {
    let bytes = decode_with(data, across_cores)?.out.bytes;
    Ok(Head { first: bytes[..want.min(bytes.len())].to_vec(), rest: Rest::Made(bytes) })
}

/// The bytes the xz file `data` holds, as [`decode`] makes them, from the
/// head [`head`] read of it, with no record of the first block's symbols:
/// the first block read on from where the head stopped, beside the blocks
/// after it, which are read ahead across the cores as [`decode`] reads them,
/// and every block, index and footer held as [`decode`] holds them.
///
/// # Errors
///
/// What [`decode`] refuses of the rest, in the same words and of the same
/// kind.
pub(crate) fn rest<'a>(data: &'a [u8], head: Head<'a>) -> Result<crate::spill::Buffer, ReadError> {
    match head.rest {
        Rest::Made(bytes) => Ok(bytes),
        Rest::Begun(first) => Ok(decode_from(data, true, Some(first))?.out.bytes),
    }
}

/// The bytes the xz streams at the start of `data` hold.
///
/// Where the streams' indexes place two blocks or more, every block is read
/// ahead across the cores, each on its own, since an LZMA2 block starts with
/// its dictionary reset and holds its own check. The streams are then read in
/// order, each block taken from those reads where it starts at the byte the
/// block before it ended, so the bytes, the map back and the first error in
/// block order are the ones a read block after block gives.
///
/// # Errors
///
/// [`ReadError::Invalid`] for no magic at the start, stream flags or a check
/// xz reserves, a block header that is wrong in any field, a filter not
/// read, what LZMA2 refuses, sizes the data does not match, a check the bytes
/// do not match, an index that does not match the blocks, a footer that does
/// not match the header, or stream padding of other than a multiple of four
/// zero bytes, each naming the byte; [`ReadError::Refused`] where the system
/// refuses the memory for the bytes or the records.
pub fn decode(data: &[u8]) -> Result<Decoded, ReadError> {
    decode_with(data, true)
}

/// [`decode`], the blocks read ahead across the cores where `across_cores`,
/// else each block read in its turn.
fn decode_with(data: &[u8], across_cores: bool) -> Result<Decoded, ReadError> {
    decode_from(data, across_cores, None)
}

/// [`decode_with`], the first block, where `begun` holds it read part way by
/// a head, read on from where the head stopped: beside the blocks read ahead,
/// where there are, else in its turn.
fn decode_from<'a>(data: &'a [u8], across_cores: bool, mut begun: Option<Box<First<'a>>>) -> Result<Decoded, ReadError> {
    let mut decoded = Decoded::default();
    let mut pos = 0usize;
    let mut ahead = Ahead::none();
    loop {
        if decoded.streams > 0 {
            let padding = data[pos..].iter().take_while(|&&b| b == 0).count();
            if padding % 4 != 0 {
                return Err(ReadError::Invalid(format!("stream padding of {padding} bytes at byte {pos}, not a multiple of four")));
            }
            decoded.out.try_advance(0, padding * 8)?;
            pos += padding;
            if pos == data.len() {
                break;
            }
            if !data[pos..].starts_with(MAGIC) {
                return Err(ReadError::Invalid(format!("{} bytes at byte {pos} after the last stream that are neither stream padding nor a stream", data.len() - pos)));
            }
        }
        let (flags, check) = stream_header(data, pos)?;
        decoded.check.get_or_insert(check);
        if decoded.streams == 0 && across_cores {
            ahead = Ahead::of(data, &mut begun);
        }
        decoded.out.try_advance(0, 12 * 8)?;
        pos += 12;
        let first_block = decoded.blocks.len();
        let mut records: Vec<(u64, u64)> = Vec::new();
        // Places one block's read in the file's: the header, the bytes and
        // symbols, the padding and the check, the index's record and the
        // block, in the order a read block after block keeps them.
        let mut place = |decoded: &mut Decoded, block_at: usize, header: Header, read: BlockRead| -> Result<usize, ReadError> {
            let BlockRead { block, padding, end } = read;
            decoded.out.try_advance(0, header.len * 8)?;
            let made = block.bytes.len();
            decoded.out.bytes.try_extend_from_slice(&block.bytes)?;
            crate::spill::grow(&mut decoded.out.symbols, block.symbols.len(), false)?;
            decoded.out.symbols.extend_from_slice(&block.symbols);
            decoded.out.try_advance(0, (padding + check.size()) * 8)?;
            records.push(((header.len + block.consumed + check.size()) as u64, made as u64));
            decoded.blocks.push(Block { at: block_at, len: end - block_at, filters: header.filters, made });
            Ok(end)
        };
        loop {
            let Some(&first) = data.get(pos) else {
                return Err(ReadError::Invalid(format!("a stream cut short at byte {pos}, before its index")));
            };
            if first == 0 {
                break;
            }
            let block_at = pos;
            // A block read ahead under this stream's check is taken as read;
            // the first block a head began, where it is not, is read on from
            // where the head stopped; any other block is read in its turn,
            // which refuses it with its place in the file.
            let (header, read) = match ahead.take(block_at, check) {
                Some(taken) => taken,
                None => match begun.take() {
                    Some(part) if part.block_at == block_at => part.finish(data)?,
                    _ => {
                        let header = block_header(data, pos)?;
                        let read = read_block(data, block_at, &header, check, decoded.blocks.len() + 1)?;
                        (header, read)
                    }
                },
            };
            pos = place(&mut decoded, block_at, header, read)?;
        }
        let index_at = pos;
        pos += 1;
        let count = vli(data, &mut pos, "the index's record count")?;
        if count != records.len() as u64 {
            return Err(ReadError::Invalid(format!("an index at byte {index_at} of {count} records for {} blocks", records.len())));
        }
        let mut total = 0u64;
        for (k, &(unpadded, made)) in records.iter().enumerate() {
            let stated_unpadded = vli(data, &mut pos, "an index record's unpadded size")?;
            let stated_made = vli(data, &mut pos, "an index record's uncompressed size")?;
            if stated_unpadded != unpadded || stated_made != made {
                return Err(ReadError::Invalid(format!(
                    "the index record for block {} states {stated_unpadded} unpadded and {stated_made} uncompressed bytes where the block has {unpadded} and {made}",
                    first_block + k + 1
                )));
            }
            total = match total.checked_add(stated_made).filter(|&t| t < 1 << 63) {
                Some(t) => t,
                None => return Err(ReadError::Invalid(format!("the index at byte {index_at} adds its uncompressed sizes past 2^63"))),
            };
        }
        let padding = (4 - (pos - index_at) % 4) % 4;
        let Some(pad) = data.get(pos..pos + padding) else {
            return Err(ReadError::Invalid(format!("the index's padding cut short at byte {pos}")));
        };
        if pad.iter().any(|&b| b != 0) {
            return Err(ReadError::Invalid(format!("the index's padding at byte {pos} that is not zero")));
        }
        pos += padding;
        if u32_le(data, pos) != Some(crate::inflate::crc32(&data[index_at..pos])) {
            return Err(ReadError::Invalid(format!("an index at byte {index_at} whose CRC-32 its bytes do not match")));
        }
        pos += 4;
        let index_len = pos - index_at;
        let Some(footer) = data.get(pos..pos + 12) else {
            return Err(ReadError::Invalid(format!("a stream footer cut short at byte {pos}")));
        };
        if u32_le(footer, 0) != Some(crate::inflate::crc32(&footer[4..10])) {
            return Err(ReadError::Invalid(format!("a stream footer at byte {pos} whose CRC-32 its fields do not match")));
        }
        let backward = (u64::from(u32::from_le_bytes([footer[4], footer[5], footer[6], footer[7]])) + 1) * 4;
        if backward != index_len as u64 {
            return Err(ReadError::Invalid(format!("a stream footer at byte {pos} that states an index of {backward} bytes where it takes {index_len}")));
        }
        if footer[8..10] != flags {
            return Err(ReadError::Invalid(format!("a stream footer at byte {pos} whose flags differ from the header's")));
        }
        if &footer[10..12] != FOOTER_MAGIC {
            return Err(ReadError::Invalid(format!("no footer magic at byte {}", pos + 10)));
        }
        decoded.out.try_advance(0, (index_len + 12) * 8)?;
        pos += 12;
        decoded.streams += 1;
    }
    decoded.out.consumed = pos;
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes_of(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex")).collect()
    }

    const TEXT: &[u8] = b"hello hello hello hello, the quick brown fox jumps over the lazy dog; the quick brown fox jumps over the lazy dog.";
    /// The text under one LZMA2 block with a CRC-64 check, as Python's `lzma`
    /// module writes it.
    const HELLO: &str = "fd377a585a000004e6d6b4460200210116000000742fe5a3e00071003a5d00341949ee8de9560ae7799c6ab71eb2a53457c95ba299e747de91b4b434283e95e509b926438d8ffa317681b03cc69be1bcc97b38d8bda4085b260000006bf0902eb208cf3b00015672e95f6c721fb6f37d010000000004595a";

    /// The text in three blocks of 40 bytes or fewer, each header stating its
    /// sizes, with a CRC-64 check, as `xz -T2 --block-size=40 -6` writes it.
    const BLOCKS: &str = "fd377a585a000004e6d6b44602c025282101160064a01e48e00027001d5d00341949ee8de9560ae7799c6ab71eb2a53457c95ba299e747de910e32630000000017385f65bb16a00502c02c2821011600acf1116f01002720666f78206a756d7073206f76657220746865206c617a7920646f673b2074686520717569636b20009ec1f508152d4ad902c02622210116006bca3a8401002162726f776e20666f78206a756d7073206f76657220746865206c617a7920646f672e0000007145cc62c37d18910003392840283a22ac278ddbb1c467fb020000000004595a";

    /// The text in three blocks of 40 bytes or fewer whose headers state no
    /// sizes, with a CRC-64 check, as `xz -T1 --block-size=40 -6` writes it.
    const NO_SIZES: &str = "fd377a585a000004e6d6b4460200210116000000742fe5a3e00027001d5d00341949ee8de9560ae7799c6ab71eb2a53457c95ba299e747de910e32630000000017385f65bb16a0050200210116000000742fe5a301002720666f78206a756d7073206f76657220746865206c617a7920646f673b2074686520717569636b20009ec1f508152d4ad90200210116000000742fe5a301002162726f776e20666f78206a756d7073206f76657220746865206c617a7920646f672e0000007145cc62c37d18910003392840283a22ac278ddbb1c467fb020000000004595a";

    /// A block whose header states sizes its chunk headers do not is refused
    /// before its data is decoded, in the words used once a block has: the
    /// first block of `BLOCKS` (its header at byte 12, its sizes at 14 and 15,
    /// its range coder's first byte, which must be 0, at 30) stating one byte
    /// more of either size, its data spoiled too, so a decode would have
    /// refused the data first.
    #[test]
    fn a_block_stating_other_sizes_than_its_chunks_is_refused_before_its_data_is_decoded() {
        let coded = bytes_of(BLOCKS);
        let stating_one_more = |at: usize| {
            let mut file = coded.clone();
            file[at] += 1;
            let crc = crate::inflate::crc32(&file[12..20]);
            file[20..24].copy_from_slice(&crc.to_le_bytes());
            file[30] = 0x01;
            file
        };
        assert_eq!(decode(&stating_one_more(15)).expect_err("refused"), ReadError::Invalid("a block at byte 12 that states 41 uncompressed bytes and makes 40".to_string()));
        assert_eq!(decode(&stating_one_more(14)).expect_err("refused"), ReadError::Invalid("a block at byte 12 that states 38 compressed bytes and holds 37".to_string()));
    }

    /// Blocks read ahead across the cores from where the index places them
    /// read as they read block after block, whether their headers state their
    /// sizes or not: the same bytes, map and blocks, and over a byte spoiled
    /// anywhere, in a block, its check, its header, an index, a footer or a
    /// stream header, the same refusal, the first block's in order.
    #[test]
    fn blocks_read_across_the_cores_read_as_block_after_block() {
        for (name, hex) in [("sizes stated", BLOCKS), ("no sizes", NO_SIZES)] {
            let whole = bytes_of(hex);
            let ahead = Ahead::of(&whole, &mut None);
            assert_eq!(ahead.at.len(), 3, "{name}: the index places each block");
            assert!(ahead.reads.iter().all(|read| matches!(read, Some((Check::Crc64, Ok(_))))), "{name}: each block read ahead");
            let across = decode_with(&whole, true).expect("the blocks decode");
            assert_eq!(across.out.bytes, TEXT);
            assert_eq!(across.blocks.len(), 3);
            assert_eq!(across, decode_with(&whole, false).expect("the blocks decode"), "{name}: across the cores as block after block");
            for at in 12..whole.len() {
                let mut spoiled = whole.clone();
                spoiled[at] ^= 0x5A;
                assert_eq!(decode_with(&spoiled, true), decode_with(&spoiled, false), "{name}: the byte at {at} spoiled");
            }
        }
        // Two streams with padding between and after, each stream's blocks
        // placed by its own index.
        let mut two = bytes_of(BLOCKS);
        two.extend_from_slice(&[0; 4]);
        two.extend_from_slice(&bytes_of(NO_SIZES));
        two.extend_from_slice(&[0; 8]);
        assert_eq!(Ahead::of(&two, &mut None).at.len(), 6, "both indexes place their blocks");
        let both = decode_with(&two, true).expect("both streams decode");
        assert_eq!((both.streams, both.blocks.len(), both.out.consumed), (2, 6, two.len()));
        assert_eq!(both, decode_with(&two, false).expect("both streams decode"), "two streams across the cores as block after block");
        for at in 0..two.len() {
            let mut spoiled = two.clone();
            spoiled[at] ^= 0x5A;
            assert_eq!(decode_with(&spoiled, true), decode_with(&spoiled, false), "two streams: the byte at {at} spoiled");
        }
    }

    /// An xz file's head is its first bytes, its filters undone, for every
    /// count asked, and the rest read on from each head makes the bytes the
    /// whole decode makes: one block, three blocks whose headers state their
    /// sizes or not, two streams, and every file of xz's suite and every file
    /// written for the oracle that decodes, the delta and x86 filters among
    /// them; each as [`head`] reads it, and with no file decoded whole for the
    /// size of its only block, so a small file's first block is read part way.
    #[test]
    fn an_xz_files_head_is_its_first_bytes_and_the_rest_reads_on_from_it() {
        let mut two = bytes_of(BLOCKS);
        two.extend_from_slice(&[0; 4]);
        two.extend_from_slice(&bytes_of(NO_SIZES));
        let mut files = vec![("one block".to_string(), bytes_of(HELLO)), ("blocks".to_string(), bytes_of(BLOCKS)), ("no sizes".to_string(), bytes_of(NO_SIZES)), ("two streams".to_string(), two)];
        for source in ["xz", "xz-written"] {
            files.extend(crate::oracle::dumps(source).into_iter().map(|dump| (dump.name.clone(), dump.data())).filter(|(_, data)| is_xz(data) && decode(data).is_ok()));
        }
        assert!(files.iter().any(|(name, _)| name.contains("x86")) && files.iter().any(|(name, _)| name.contains("delta")), "{} files", files.len());
        for (name, file) in &files {
            let whole = decode(file).expect("decodes").out.bytes;
            for whole_up_to in [WHOLE_UP_TO, 0] {
                for want in [0, 1, 10, 39, 40, 41, 113, 114, 115, 512, whole.len().saturating_sub(1), whole.len(), whole.len() + 1, 100_000] {
                    let first = head_with(file, want, whole_up_to).expect("the head decodes");
                    assert_eq!(first.head(), &whole[..want.min(whole.len())], "{name}: {want} bytes of {}, whole up to {whole_up_to}", whole.len());
                    let made = rest(file, first).expect("the rest decodes");
                    assert_eq!(made.as_slice(), whole.as_slice(), "{name}: the rest after {want} bytes, whole up to {whole_up_to}");
                }
            }
        }
    }

    /// A head and the rest read on from it refuse a file where the whole
    /// decode refuses it, in the same words and of the same kind: every byte
    /// of one block, of three blocks whose headers state their sizes and of
    /// three that do not, spoiled in turn, the head asked for ten bytes; each
    /// as [`head`] reads it, and with no file decoded whole for the size of
    /// its only block.
    #[test]
    fn a_head_and_its_rest_break_where_the_whole_decode_breaks() {
        for (name, hex) in [("one block", HELLO), ("blocks", BLOCKS), ("no sizes", NO_SIZES)] {
            let whole = bytes_of(hex);
            for whole_up_to in [WHOLE_UP_TO, 0] {
                for at in 0..whole.len() {
                    let mut spoiled = whole.clone();
                    spoiled[at] ^= 0x5A;
                    let read = head_with(&spoiled, 10, whole_up_to).and_then(|first| rest(&spoiled, first)).map(|bytes| bytes.as_slice().to_vec());
                    assert_eq!(read, decode(&spoiled).map(|decoded| decoded.out.bytes.as_slice().to_vec()), "{name}: the byte at {at} spoiled, whole up to {whole_up_to}");
                }
            }
        }
    }

    /// A head decodes a file whole where its only block states no more than
    /// the most it decodes whole, and reads the first block part way where
    /// the block states more, or another block or stream follows it: `HELLO`,
    /// one block of 114 bytes, at that most, a byte under it and at
    /// [`WHOLE_UP_TO`]; three blocks of 40 bytes or fewer, and two streams of
    /// `HELLO`, at [`WHOLE_UP_TO`].
    #[test]
    fn a_head_decodes_a_file_whole_where_its_only_block_states_no_more_than_the_most() {
        let one = bytes_of(HELLO);
        let made = decode(&one).expect("decodes").out.bytes.len() as u64;
        assert_eq!(made, 114);
        let begun = |file: &[u8], whole_up_to: u64| matches!(head_with(file, 10, whole_up_to).expect("the head decodes").rest, Rest::Begun(_));
        assert!(!begun(&one, made), "one block that states the most");
        assert!(begun(&one, made - 1), "one block that states a byte past the most");
        assert!(!begun(&one, WHOLE_UP_TO), "one block of 114 bytes");
        assert!(begun(&bytes_of(BLOCKS), WHOLE_UP_TO), "three blocks");
        assert!(begun(&[one.as_slice(), &one].concat(), WHOLE_UP_TO), "two streams of one block each");
    }

    /// Many small streams end to end hold little room past what they make.
    /// Every block is read ahead and its output kept until the file is read
    /// in order, so the room of every block is held at once: `HELLO` 512
    /// times over, whose block header states no sizes, so the data handed to
    /// each block's decode runs to the end of the file.
    #[test]
    fn many_small_streams_read_ahead_hold_little_room_past_what_they_made() {
        let one = bytes_of(HELLO);
        let data: Vec<u8> = one.iter().copied().cycle().take(one.len() * 512).collect();
        let ahead = Ahead::of(&data, &mut None);
        assert_eq!(ahead.reads.len(), 512, "the indexes place each stream's block");
        let (mut lengths, mut rooms) = (0usize, 0usize);
        for (k, slot) in ahead.reads.iter().enumerate() {
            let Some((check, read)) = slot else {
                panic!("block {k} was not read ahead");
            };
            assert_eq!(*check, Check::Crc64, "the check block {k} was read under");
            let (header, read) = match read {
                Ok(read) => read,
                Err(why) => panic!("block {k} does not read ahead: {why}"),
            };
            assert_eq!((header.compressed, header.uncompressed), (None, None), "block {k}'s header states no sizes");
            assert_eq!(read.block.bytes, TEXT, "block {k}");
            lengths += read.block.bytes.len() + 4 * read.block.symbols.len();
            rooms += read.block.bytes.capacity() + 4 * read.block.symbols.capacity();
        }
        assert!(rooms <= 2 * lengths + 64 * ahead.reads.len(), "{rooms} bytes of room held for the {lengths} bytes {} blocks made", ahead.reads.len());
        assert_eq!(decode(&data).expect("the streams decode").out.bytes, TEXT.repeat(512));
    }

    /// One round of where a decode spends its time over the file
    /// `TREX_XZ_FIXTURE` names, for a runner that calls it once a round and
    /// reads the box's load around each call: the decode read block after block
    /// and read ahead across the cores, and a copy of the bytes it makes as the
    /// control, in an order the round `TREX_ROUND` names rotates. Each arm
    /// prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_XZ_FIXTURE and TREX_ROUND"]
    fn where_a_decode_spends_its_time() {
        let path = std::env::var("TREX_XZ_FIXTURE").expect("TREX_XZ_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let data = std::fs::read(&path).expect("the fixture reads");
        let made = decode_with(&data, false).expect("decodes");
        assert_eq!(decode(&data).as_ref(), Ok(&made), "both reads agree");
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 3] = [
            ("block after block", Box::new(|| drop(std::hint::black_box(decode_with(&data, false).expect("decodes"))))),
            ("read ahead", Box::new(|| drop(std::hint::black_box(decode_with(&data, true).expect("decodes"))))),
            ("copy", Box::new(|| drop(std::hint::black_box(made.out.bytes.clone())))),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    #[test]
    fn crc64_matches_the_check_value_the_polynomial_publishes() {
        assert_eq!(crc64(b""), 0);
        assert_eq!(crc64(b"123456789"), 0x995D_C9BB_DF19_39FA);
    }

    /// The CRC-64 of two runs of bytes joined is the CRC-64 of the bytes in a
    /// row, and bytes read in pieces across the cores give the CRC-64 the
    /// whole gives, over lengths either side of a piece and of its multiples.
    #[test]
    fn a_crc64_read_in_pieces_and_joined_is_the_crc64_of_the_whole() {
        let data: Vec<u8> = (0..70_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for split in [0, 1, 7, 8, 9, 4_095, 4_096, 69_999, 70_000] {
            let (a, b) = data.split_at(split);
            assert_eq!(crc64_join(crc64(a), crc64(b), b.len() as u64), crc64(&data), "split at {split}");
        }
        for piece in [1, 3, 8, 4_096] {
            for len in [0, 1, piece - 1, piece, piece + 1, 2 * piece, 2 * piece + 1, 7 * piece + 5] {
                let part = &data[..len];
                assert_eq!(crc64_in_pieces(part, piece), crc64(part), "{len} bytes in pieces of {piece}");
            }
        }
        assert_eq!(crc64_in_pieces(&data, 4_096), crc64(&data), "the whole in pieces of 4,096");
    }

    /// Each width's rule for the split gives the CRC-64 one thread gives, at
    /// lengths either side of the size it starts at and of a piece past it.
    #[test]
    fn each_widths_split_gives_the_crc_one_thread_gives() {
        use crate::crc_simd::Fold;
        use crate::inflate::crc_split;
        let most = Fold::ALL.iter().map(|&fold| crc_split(fold).0 + crc_split(fold).1).max().expect("four widths");
        let data: Vec<u8> = (0..most as u32 + 2).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for fold in Fold::ALL {
            let (from, piece) = crc_split(fold);
            for len in [from - piece, from - 1, from, from + 1, from + piece - 1, from + piece, from + piece + 1] {
                let part = &data[..len];
                assert_eq!(crc64_split_as(part, fold), crc64(part), "{len} bytes as {fold:?} reads them");
            }
        }
    }

    /// The CRC-64 read eight bytes a step is the one read a byte a step, over
    /// every length to 64 and from every start to 8, so each tail and each
    /// alignment is met.
    #[test]
    fn a_crc64_read_eight_bytes_a_step_is_the_one_read_a_byte_a_step() {
        let data: Vec<u8> = (0..4_096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for start in 0..8 {
            for len in 0..=64 {
                let part = &data[start..start + len];
                assert_eq!(crc64(part), crc64_a_byte_a_step(part), "{len} bytes from {start}");
            }
        }
        assert_eq!(crc64(&data), crc64_a_byte_a_step(&data), "4,096 bytes");
    }

    #[test]
    fn a_stream_decodes_and_every_field_is_held_against_the_bytes() {
        let coded = bytes_of(HELLO);
        let decoded = decode(&coded).expect("decodes");
        assert_eq!(decoded.out.bytes, TEXT);
        assert_eq!((decoded.streams, decoded.blocks.len(), decoded.check), (1, 1, Some(Check::Crc64)));
        assert_eq!(decoded.out.consumed, coded.len());
        assert_eq!(decoded.out.symbols.iter().map(|s| (s >> 16) as usize).sum::<usize>(), coded.len() * 8);
        assert_eq!(decoded.filter_names(), ["lzma2"]);
        // Two streams with padding between and after; bytes after them that
        // are neither are refused, as xz refuses them.
        let mut two = coded.clone();
        two.extend_from_slice(&[0; 4]);
        two.extend_from_slice(&coded);
        two.extend_from_slice(&[0; 8]);
        let both = decode(&two).expect("decodes");
        assert_eq!((both.streams, both.out.bytes.len(), both.out.consumed), (2, 2 * TEXT.len(), 2 * coded.len() + 12));
        two.extend_from_slice(b"after");
        assert_eq!(
            decode(&two).expect_err("trailing"),
            ReadError::Invalid(format!("5 bytes at byte {} after the last stream that are neither stream padding nor a stream", 2 * coded.len() + 12))
        );
        let mut five = coded.clone();
        five.extend_from_slice(&[0; 5]);
        assert_eq!(decode(&five).expect_err("padding"), ReadError::Invalid(format!("stream padding of 5 bytes at byte {}, not a multiple of four", coded.len())));
        // One bit wrong in the data turns the check or the symbols.
        let mut flipped = coded.clone();
        flipped[40] ^= 0x10;
        let why = decode(&flipped).expect_err("check").to_string();
        assert!(why.contains("check its bytes do not match") || why.starts_with("block 1"), "{why}");
        // The footer's fields are under its CRC-32.
        let mut footer = coded.clone();
        let n = footer.len();
        footer[n - 3] = 0x01;
        assert!(decode(&footer).expect_err("footer").to_string().contains("CRC-32 its fields do not match"));
        // A reserved check id.
        let mut reserved = coded.clone();
        reserved[7] = 0x02;
        reserved[8..12].copy_from_slice(&crate::inflate::crc32(&[0, 2]).to_le_bytes());
        assert_eq!(decode(&reserved).expect_err("check id"), ReadError::Invalid("a check of id 2, which xz reserves".to_string()));
        assert_eq!(decode(b"plain").expect_err("short"), ReadError::Invalid("a stream header cut short at byte 0".to_string()));
    }

    /// Every xz, lzip and LZMA-alone file of XZ Utils' own test suite reads
    /// as its name says: a good file decodes to what Python's `lzma` module
    /// gives, a bad or an unsupported one is refused; the three good files
    /// under the ARM64 and PowerPC filters are refused by the filter's name,
    /// since only the x86 and delta filters are read.
    #[test]
    fn every_file_of_the_xz_suite_reads_as_its_name_says() {
        let dumps = crate::oracle::dumps("xz");
        let mut checked = 0;
        let mut filters_refused = Vec::new();
        for dump in &dumps {
            let data = dump.data();
            let name = dump.name.as_str();
            let result: Result<(crate::spill::Buffer, usize), ReadError> = match dump.format.as_str() {
                "xz" => decode(&data).map(|d| (d.out.bytes, d.out.consumed)),
                "lzip" => crate::lzip::decode(&data).map(|d| (d.out.bytes, d.out.consumed)),
                "lzma" => crate::lzma::decode_alone(&data).map(|d| (d.bytes, d.consumed)),
                other => panic!("{name}: a dump of format {other}"),
            };
            let good = name.starts_with("good-");
            assert!(good || name.starts_with("bad-") || name.starts_with("unsupported-"), "{name}");
            match result {
                Ok((bytes, consumed)) => {
                    assert!(good, "{name}: read to {} bytes where the suite says it is {}", bytes.len(), name.split('-').next().unwrap_or(""));
                    match &dump.bytes {
                        Some((n, sha)) => {
                            assert_eq!((bytes.len(), &crate::oracle::sha256_hex(&bytes)), (*n, sha), "{name}");
                            assert_eq!(consumed, data.len() - dump.trailing, "{name}: the bytes read");
                        }
                        None => {
                            // The module's liblzma refuses a known size with an end marker
                            // after it, as XZ Utils 5.2.5 and older did; the suite's README
                            // says the file is good, and its bytes are the sibling's.
                            assert_eq!(name, "good-known_size-with_eopm.lzma", "{name}: the oracle refuses a good file: {:?}", dump.error);
                            let sibling = dumps.iter().find(|d| d.name == "good-known_size-without_eopm.lzma").expect("the sibling");
                            let other = crate::lzma::decode_alone(&sibling.data()).expect("the sibling decodes");
                            assert_eq!(bytes, other.bytes, "{name}");
                        }
                    }
                }
                Err(why) if good && why.to_string().contains("filter, which is not read") => filters_refused.push(name.to_string()),
                Err(why) => assert!(!good, "{name}: {why}"),
            }
            checked += 1;
        }
        assert!(checked >= 95, "{checked} files checked");
        assert_eq!(filters_refused, ["good-1-arm64-lzma2-1.xz", "good-1-arm64-lzma2-2.xz", "good-1-empty-bcj-lzma2.xz"]);
    }

    #[test]
    fn variable_length_integers_refuse_the_forms_xz_forbids() {
        let mut pos = 0;
        assert_eq!(vli(&[0x7F], &mut pos, "x").expect("one byte"), 127);
        pos = 0;
        assert_eq!(vli(&[0x80, 0x01], &mut pos, "x").expect("two bytes"), 128);
        pos = 0;
        assert_eq!(vli(&[0x80, 0x00], &mut pos, "x").expect_err("over-long"), "x at byte 0 written in more bytes than it needs");
        pos = 0;
        assert_eq!(vli(&[0xFF; 10], &mut pos, "x").expect_err("too long"), "x at byte 0 of over nine bytes");
    }
}
