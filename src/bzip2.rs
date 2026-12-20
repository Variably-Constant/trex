//! bzip2, as bzip2 1.0 writes it: streams in a row, each a header naming
//! the block size and blocks of a magic, a CRC-32 and the block's symbols,
//! which are Huffman codes over move-to-front indexes with the zero runs
//! coded in two symbols, undone through the inverse Burrows-Wheeler transform
//! and the run-length stage before it; every block's bytes checked against
//! its CRC-32 and the stream's against the combined one. Each block is
//! recorded with the bits it took and the bytes it made, for a lens that maps
//! the bytes back to their block.

use crate::inflate::Inflated;

const BLOCK_MAGIC: u64 = 0x3141_5926_5359;
const END_MAGIC: u64 = 0x1772_4538_5090;
const MAX_CODE_LEN: usize = 20;
const GROUP_SIZE: usize = 50;
const MAX_SELECTORS: usize = 18002;

/// The CRC-32 of `data` as bzip2 computes it, high bit first.
#[must_use]
pub fn crc32(data: &[u8]) -> u32 {
    crate::crc_simd::bzip2(data)
}

/// The CRC-32 table for bzip2's polynomial, 0x04C11DB7, high bit first: it
/// moves the CRC one byte on.
#[cfg(test)]
const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u32) << 24;
        let mut k = 0;
        while k < 8 {
            crc = if crc & 0x8000_0000 != 0 { (crc << 1) ^ 0x04C1_1DB7 } else { crc << 1 };
            k += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

/// The CRC-32 of `data` as bzip2 computes it one byte a step, the reading
/// [`crc32`] is held to.
#[cfg(test)]
pub(crate) fn crc32_a_byte_a_step(data: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &b in data {
        crc = (crc << 8) ^ CRC_TABLE[((crc >> 24) as u8 ^ b) as usize];
    }
    !crc
}

/// Whether `bytes` open a bzip2 stream: the magic, a level digit and a block
/// or end-of-stream magic after them.
#[must_use]
pub fn is_bzip2(bytes: &[u8]) -> bool {
    bytes.starts_with(b"BZh")
        && bytes.get(3).is_some_and(|c| (b'1'..=b'9').contains(c))
        && matches!(bytes.get(4..10), Some([0x31, 0x41, 0x59, 0x26, 0x53, 0x59] | [0x17, 0x72, 0x45, 0x38, 0x50, 0x90]))
}

/// The bits of the stream, high bit of each byte first.
struct Bits<'a> {
    data: &'a [u8],
    /// The next bit to read, counted from the start.
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Result<u32, String> {
        let Some(&byte) = self.data.get(self.pos / 8) else {
            return Err(format!("the data ends at bit {}", self.pos));
        };
        let bit = u32::from(byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Ok(bit)
    }

    fn bits(&mut self, n: u32) -> Result<u32, String> {
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | self.bit()?;
        }
        Ok(v)
    }

    fn bits48(&mut self) -> Result<u64, String> {
        Ok((u64::from(self.bits(24)?) << 24) | u64::from(self.bits(24)?))
    }

    /// The 32 bits from the next one, high bit first, the next in the word's
    /// top bit and zeros past the end of the data, and how many of them the
    /// data holds; none is read.
    fn peek32(&self) -> (u32, usize) {
        let at = self.pos / 8;
        let held_bits = (self.data.len() * 8).saturating_sub(self.pos).min(32);
        // Eight bytes from the next bit's byte hold its 32 bits wherever it
        // starts in that byte; near the end, the bytes left and zeros.
        let value = match self.data.get(at..at + 8) {
            Some(&[b0, b1, b2, b3, b4, b5, b6, b7]) => (u64::from_be_bytes([b0, b1, b2, b3, b4, b5, b6, b7]) << (self.pos % 8)) >> 32,
            _near_the_end => {
                let end = self.data.len().min(at + 5);
                let held = if at < end { &self.data[at..end] } else { &[][..] };
                let mut word = 0u64;
                for &byte in held {
                    word = (word << 8) | u64::from(byte);
                }
                word <<= 8 * (5 - held.len());
                (word << (24 + self.pos % 8)) >> 32
            }
        };
        (value as u32, held_bits)
    }

    /// The next byte boundary.
    fn align(&mut self) {
        self.pos = self.pos.div_ceil(8) * 8;
    }
}

/// The bits a code's first look reads at once: a code this long or shorter,
/// or a length with no symbol, is found by one look-up.
const FAST_BITS: usize = 10;

/// One group's Huffman code, in the tables bzip2 decodes with.
struct Code {
    min_len: usize,
    limit: [i32; MAX_CODE_LEN + 3],
    base: [i32; MAX_CODE_LEN + 3],
    perm: Vec<u16>,
    /// For each value of the next [`FAST_BITS`] bits, what the walk over the
    /// lengths from the shortest finds within them: the length in the low 5
    /// bits, then whether the code has a symbol there, then the symbol; 0
    /// where no length up to [`FAST_BITS`] matches.
    fast: Vec<u32>,
}

impl Code {
    fn new(lengths: &[u8]) -> Code {
        let min_len = usize::from(*lengths.iter().min().unwrap_or(&1));
        let max_len = usize::from(*lengths.iter().max().unwrap_or(&1));
        let mut perm = Vec::with_capacity(lengths.len());
        for len in min_len..=max_len {
            for (symbol, &l) in lengths.iter().enumerate() {
                if usize::from(l) == len {
                    perm.push(symbol as u16);
                }
            }
        }
        let mut base = [0i32; MAX_CODE_LEN + 3];
        for &l in lengths {
            base[usize::from(l) + 1] += 1;
        }
        for i in 1..base.len() {
            base[i] += base[i - 1];
        }
        let mut limit = [0i32; MAX_CODE_LEN + 3];
        let mut vec = 0i32;
        for i in min_len..=max_len {
            vec += base[i + 1] - base[i];
            limit[i] = vec - 1;
            vec <<= 1;
        }
        for i in min_len + 1..=max_len {
            base[i] = ((limit[i - 1] + 1) << 1) - base[i];
        }
        let mut fast = vec![0u32; 1 << FAST_BITS];
        for (prefix, entry) in fast.iter_mut().enumerate() {
            for zn in min_len..=FAST_BITS {
                let zvec = (prefix >> (FAST_BITS - zn)) as i32;
                if zvec <= limit[zn] {
                    *entry = match usize::try_from(zvec - base[zn]) {
                        Ok(index) if index < perm.len() => (u32::from(perm[index]) << 6) | (1 << 5) | zn as u32,
                        Ok(_past_the_symbols) => zn as u32,
                        Err(_before_the_symbols) => zn as u32,
                    };
                    break;
                }
            }
        }
        Code { min_len, limit, base, perm, fast }
    }

    /// The symbol whose code starts at the next bit, read from one look at the
    /// next 32 bits: a code of [`FAST_BITS`] or fewer is looked up, a longer
    /// one walked on from there, the lengths tried from the shortest up as a
    /// read of one bit at a time tries them, and a refusal names the bit that
    /// read stops at.
    fn decode(&self, bits: &mut Bits<'_>) -> Result<usize, String> {
        let start = bits.pos;
        let (window, held) = bits.peek32();
        let entry = self.fast[(window >> (32 - FAST_BITS)) as usize];
        let found = (entry & 31) as usize;
        if found != 0 {
            if found > held {
                return Err(format!("the data ends at bit {}", start + held));
            }
            bits.pos = start + found;
            if entry & (1 << 5) == 0 {
                return Err(format!("a code the block's Huffman code does not have at bit {}", bits.pos));
            }
            return Ok((entry >> 6) as usize);
        }
        let mut zn = self.min_len.max(FAST_BITS + 1);
        if zn > held {
            return Err(format!("the data ends at bit {}", start + held));
        }
        let mut zvec = (window >> (32 - zn)) as i32;
        loop {
            if zn > MAX_CODE_LEN {
                return Err(format!("a code of over {MAX_CODE_LEN} bits at bit {}", start + zn));
            }
            if zvec <= self.limit[zn] {
                break;
            }
            zn += 1;
            if zn > held {
                return Err(format!("the data ends at bit {}", start + held));
            }
            zvec = (zvec << 1) | ((window >> (32 - zn)) & 1) as i32;
        }
        bits.pos = start + zn;
        let index = zvec - self.base[zn];
        match usize::try_from(index) {
            Ok(index) if index < self.perm.len() => Ok(usize::from(self.perm[index])),
            _ => Err(format!("a code the block's Huffman code does not have at bit {}", bits.pos)),
        }
    }

    /// The symbol whose code starts at the next bit, read one bit a call: the
    /// reading [`Code::decode`] is held to.
    #[cfg(test)]
    fn decode_a_bit_a_step(&self, bits: &mut Bits<'_>) -> Result<usize, String> {
        let mut zn = self.min_len;
        let mut zvec = bits.bits(zn as u32)? as i32;
        loop {
            if zn > MAX_CODE_LEN {
                return Err(format!("a code of over {MAX_CODE_LEN} bits at bit {}", bits.pos));
            }
            if zvec <= self.limit[zn] {
                break;
            }
            zn += 1;
            zvec = (zvec << 1) | bits.bit()? as i32;
        }
        let index = zvec - self.base[zn];
        match usize::try_from(index) {
            Ok(index) if index < self.perm.len() => Ok(usize::from(self.perm[index])),
            _ => Err(format!("a code the block's Huffman code does not have at bit {}", bits.pos)),
        }
    }
}

/// One block as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// The bit the block's magic starts at.
    pub at_bit: usize,
    /// How many bits the block takes.
    pub bits: usize,
    /// How many bytes it made.
    pub made: usize,
}

/// A bzip2 file as read: the bytes of every block of every stream.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decoded {
    pub out: Inflated,
    pub streams: usize,
    pub blocks: Vec<Block>,
    /// The block size the first stream's header names, in bytes.
    pub block_size: usize,
}

/// The bytes of one block, from after its magic and CRC to its end-of-block
/// symbol, run-length and transform undone by `undo`, and how many symbols
/// the transform undid: the count `limit` bounds, and the only thing it
/// decides.
fn block(bits: &mut Bits<'_>, limit: usize, ordinal: usize, undo: fn(Symbols) -> Vec<u8>) -> Result<(Vec<u8>, usize), String> {
    let read = symbols(bits, limit, ordinal)?;
    let n = read.tt.len();
    Ok((undo(read), n))
}

/// A block's symbols read and the move-to-front list undone: the byte each
/// symbol stands for, in the low 8 bits of its entry, how many times each byte
/// value appears, and the row the transform's origin is in.
#[derive(Clone)]
struct Symbols {
    tt: Vec<u32>,
    counts: [u32; 256],
    origin: usize,
}

/// A block's tables and symbols, from after its magic and CRC to its
/// end-of-block symbol, read through its Huffman codes and the move-to-front
/// list, with the zero runs spelled out.
fn symbols(bits: &mut Bits<'_>, limit: usize, ordinal: usize) -> Result<Symbols, String> {
    if bits.bit()? != 0 {
        return Err(format!("block {ordinal} is randomized, which bzip2 since 0.9.5 does not write"));
    }
    let orig_ptr = bits.bits(24)? as usize;
    let in_use16 = bits.bits(16)?;
    let mut seq_to_unseq: Vec<u8> = Vec::with_capacity(256);
    for i in 0..16 {
        if in_use16 & (0x8000 >> i) != 0 {
            let word = bits.bits(16)?;
            for j in 0..16 {
                if word & (0x8000 >> j) != 0 {
                    seq_to_unseq.push((i * 16 + j) as u8);
                }
            }
        }
    }
    if seq_to_unseq.is_empty() {
        return Err(format!("block {ordinal} uses no byte"));
    }
    let alpha_size = seq_to_unseq.len() + 2;
    let groups = bits.bits(3)? as usize;
    if !(2..=6).contains(&groups) {
        return Err(format!("block {ordinal} has {groups} Huffman groups, where bzip2 writes 2 to 6"));
    }
    let selectors_count = bits.bits(15)? as usize;
    if selectors_count < 1 {
        return Err(format!("block {ordinal} has no selectors"));
    }
    let mut selectors_mtf: Vec<u8> = Vec::with_capacity(selectors_count.min(MAX_SELECTORS));
    for _ in 0..selectors_count {
        let mut j = 0usize;
        while bits.bit()? == 1 {
            j += 1;
            if j >= groups {
                return Err(format!("block {ordinal} selects a Huffman group it does not have"));
            }
        }
        if selectors_mtf.len() < MAX_SELECTORS {
            selectors_mtf.push(j as u8);
        }
    }
    let mut order: Vec<u8> = (0..groups as u8).collect();
    let selectors: Vec<u8> = selectors_mtf
        .iter()
        .map(|&v| {
            let v = usize::from(v);
            let picked = order[v];
            order.copy_within(0..v, 1);
            order[0] = picked;
            picked
        })
        .collect();
    let mut codes = Vec::with_capacity(groups);
    for _ in 0..groups {
        let mut lengths = vec![0u8; alpha_size];
        let mut curr = bits.bits(5)? as i32;
        for len in &mut lengths {
            loop {
                if !(1..=MAX_CODE_LEN as i32).contains(&curr) {
                    return Err(format!("block {ordinal} has a code length of {curr}, outside 1 to {MAX_CODE_LEN}"));
                }
                if bits.bit()? == 0 {
                    break;
                }
                curr += if bits.bit()? == 0 { 1 } else { -1 };
            }
            *len = curr as u8;
        }
        codes.push(Code::new(&lengths));
    }
    let eob = alpha_size - 1;
    // The move-to-front list, in a whole 256 so its first 16 places read as
    // one word; a symbol names a place below the bytes in use.
    let mut mtf = [0u8; 256];
    for (k, place) in mtf.iter_mut().enumerate() {
        *place = k as u8;
    }
    let mut tt: Vec<u32> = Vec::with_capacity(limit.min(1 << 20));
    let mut counts = [0u32; 256];
    let mut group_no = 0usize;
    let mut group_pos = 0usize;
    let next = |bits: &mut Bits<'_>, group_no: &mut usize, group_pos: &mut usize| -> Result<usize, String> {
        if *group_pos == 0 {
            if *group_no >= selectors.len() {
                return Err(format!("block {ordinal} runs past its {} selectors", selectors.len()));
            }
            *group_pos = GROUP_SIZE;
            *group_no += 1;
        }
        *group_pos -= 1;
        codes[usize::from(selectors[*group_no - 1])].decode(bits)
    };
    let mut symbol = next(bits, &mut group_no, &mut group_pos)?;
    loop {
        if symbol == eob {
            break;
        }
        if symbol <= 1 {
            let mut run = 0usize;
            let mut weight = 1usize;
            loop {
                if weight > (1 << 21) {
                    return Err(format!("block {ordinal} has a zero run past any block"));
                }
                run += weight * (symbol + 1);
                weight <<= 1;
                symbol = next(bits, &mut group_no, &mut group_pos)?;
                if symbol > 1 {
                    break;
                }
            }
            let byte = seq_to_unseq[usize::from(mtf[0])];
            if tt.len() + run > limit {
                return Err(format!("block {ordinal} makes more than its {limit} bytes"));
            }
            counts[usize::from(byte)] += run as u32;
            tt.extend(std::iter::repeat_n(u32::from(byte), run));
            continue;
        }
        if tt.len() >= limit {
            return Err(format!("block {ordinal} makes more than its {limit} bytes"));
        }
        let index = symbol - 1;
        let picked = mtf[index];
        if index < 16 {
            // One of the first 16 places moves to the front by shifting the
            // places before it up one, as one 16-byte word.
            let head = u128::from_le_bytes(*mtf.first_chunk::<16>().expect("a list of 256"));
            let below = (1u128 << (8 * index)) - 1;
            let above = if index == 15 { 0 } else { !((1u128 << (8 * (index + 1))) - 1) };
            let moved = (head & above) | ((head & below) << 8) | u128::from(picked);
            mtf[..16].copy_from_slice(&moved.to_le_bytes());
        } else {
            mtf.copy_within(0..index, 1);
            mtf[0] = picked;
        }
        let byte = seq_to_unseq[usize::from(picked)];
        counts[usize::from(byte)] += 1;
        tt.push(u32::from(byte));
        symbol = next(bits, &mut group_no, &mut group_pos)?;
    }
    if orig_ptr >= tt.len() {
        return Err(format!("block {ordinal} points its origin at {orig_ptr} in {} bytes", tt.len()));
    }
    Ok(Symbols { tt, counts, origin: orig_ptr })
}

/// The bytes a block's symbols make, as a block read ahead across the cores
/// undoes them: the inverse transform, each byte's position in the sorted
/// order and then the chain from the origin, and the run lengths written out
/// as the chain walks.
fn undone(read: Symbols) -> Vec<u8> {
    let Symbols { mut tt, counts, origin: orig_ptr } = read;
    let mut cftab = [0u32; 257];
    for i in 0..256 {
        cftab[i + 1] = cftab[i] + counts[i];
    }
    let n = tt.len();
    for i in 0..n {
        let byte = (tt[i] & 0xFF) as usize;
        let slot = cftab[byte] as usize;
        tt[slot] |= (i as u32) << 8;
        cftab[byte] += 1;
    }
    let mut out = Vec::with_capacity(n);
    let mut t_pos = tt[orig_ptr] >> 8;
    let mut run = 0u32;
    let mut last = 0u8;
    for _ in 0..n {
        t_pos = tt[t_pos as usize];
        let ch = (t_pos & 0xFF) as u8;
        t_pos >>= 8;
        if run == 4 {
            out.extend(std::iter::repeat_n(last, usize::from(ch)));
            run = 0;
            continue;
        }
        if run > 0 && ch == last {
            run += 1;
        } else {
            run = 1;
            last = ch;
        }
        out.push(ch);
    }
    out
}

thread_local! {
    /// The buffers of the last block this thread undid alone, its LF and the
    /// bytes before their run lengths, kept so the next block finds their
    /// pages mapped.
    static ALONE: std::cell::Cell<(Vec<u32>, Vec<u8>)> = const { std::cell::Cell::new((Vec::new(), Vec::new())) };
}

/// The bytes a block's symbols make, as a block read in its turn undoes them:
/// the inverse transform, each byte's position in the sorted order, two chains
/// from the origin that make the bytes the run lengths are written out from,
/// and then the run lengths written out.
///
/// `tt[p]` holds the byte at `p` with the position after `p` (T) above it,
/// and `lf[p]` the same byte with the position before `p` (LF) above it. The
/// forward chain follows T from the origin and makes the first half; the
/// backward chain follows LF from the origin and makes the second half from
/// its end. Each chain's load waits on that chain's last load and not on the
/// other chain's, so a step's two loads are in flight at once.
///
/// A block's bytes come round to the origin after all of them, `T^n(origin)
/// = origin`, and then the chains meet: the position the forward chain reads
/// next is the one the backward chain read last, and every byte is the one a
/// single chain makes. Symbols that do not come round, which only a damaged
/// block's do, are walked by the single chain, so every block makes the bytes
/// [`undone`] makes.
///
/// The second chain doubles the tables a block reads at random. A block read
/// alone has the cache to itself; blocks read ahead across the cores share it,
/// so they undo theirs with [`undone`]'s single chain.
fn undone_alone(read: Symbols) -> Vec<u8> {
    let mut lent = crate::pool::Lent::take(&ALONE);
    let (lf, runs) = &mut lent.held;
    let Symbols { mut tt, counts, origin } = read;
    let mut cftab = [0u32; 257];
    for i in 0..256 {
        cftab[i + 1] = cftab[i] + counts[i];
    }
    let n = tt.len();
    lf.clear();
    lf.reserve(n);
    for i in 0..n {
        let byte = tt[i] & 0xFF;
        let slot = cftab[byte as usize];
        tt[slot as usize] |= (i as u32) << 8;
        lf.push((slot << 8) | byte);
        cftab[byte as usize] = slot + 1;
    }
    runs.clear();
    runs.resize(n, 0);
    let half = n / 2;
    let mut forward = tt[origin] >> 8;
    let mut backward = origin as u32;
    for k in 0..half {
        let ahead = tt[forward as usize];
        let behind = lf[backward as usize];
        runs[k] = (ahead & 0xFF) as u8;
        runs[n - 1 - k] = (behind & 0xFF) as u8;
        forward = ahead >> 8;
        backward = behind >> 8;
    }
    if n % 2 == 1 {
        let middle = tt[forward as usize];
        runs[half] = (middle & 0xFF) as u8;
        forward = middle >> 8;
    }
    if (tt[backward as usize] >> 8) != forward {
        let mut at = tt[origin] >> 8;
        for byte in runs.iter_mut() {
            let next = tt[at as usize];
            *byte = (next & 0xFF) as u8;
            at = next >> 8;
        }
    }
    run_lengths_written_out(runs)
}

/// `runs` with its run lengths written out: after four equal bytes, the next
/// byte counts how many more of that byte follow, and a run starts afresh
/// after it.
///
/// Each run of four is found eight places at a time: a word XORed with the
/// words one, two and three bytes on has a zero byte exactly where four
/// equal bytes start, and its lowest zero byte is the first such place. The
/// bytes between runs, nearly all of prose, are copied whole.
fn run_lengths_written_out(runs: &[u8]) -> Vec<u8> {
    let n = runs.len();
    let word = |k: usize| u64::from_le_bytes(runs[k..k + 8].try_into().expect("eight bytes"));
    let mut out = Vec::with_capacity(n);
    let mut start = 0;
    loop {
        let mut found = None;
        let mut j = start;
        while j + 11 <= n {
            let w = word(j);
            let x = (w ^ word(j + 1)) | (w ^ word(j + 2)) | (w ^ word(j + 3));
            let zero = x.wrapping_sub(0x0101_0101_0101_0101) & !x & 0x8080_8080_8080_8080;
            if zero != 0 {
                found = Some(j + (zero.trailing_zeros() / 8) as usize);
                break;
            }
            j += 8;
        }
        if found.is_none() {
            while j + 4 <= n {
                if runs[j] == runs[j + 1] && runs[j] == runs[j + 2] && runs[j] == runs[j + 3] {
                    found = Some(j);
                    break;
                }
                j += 1;
            }
        }
        let Some(j) = found else { break };
        if j + 4 == n {
            break;
        }
        out.extend_from_slice(&runs[start..j + 4]);
        out.extend(std::iter::repeat_n(runs[j], usize::from(runs[j + 4])));
        start = j + 5;
    }
    out.extend_from_slice(&runs[start..]);
    out
}

/// The largest block size a stream header names, in bytes.
const MAX_BLOCK_SIZE: usize = 9 * 100_000;

/// The bit each 48-bit block magic in `data` starts at, in order. The bytes
/// are read across the cores in pieces, each piece's magics those that start
/// inside it.
fn block_magics(data: &[u8]) -> Vec<usize> {
    /// Bytes one piece of the search reads, at the most.
    const PIECE: usize = 64 * 1024;
    /// About how many nanoseconds a byte takes to search, at the least, which only
    /// says how the pieces are shared.
    const BYTE_NS: usize = 1;
    let pieces = data.len().div_ceil(PIECE);
    let found = crate::filled::made_taking(pieces, data.len() / pieces.max(1) * BYTE_NS, |piece| {
        let start = piece * PIECE;
        let mut found = Vec::new();
        for i in start..(start + PIECE).min(data.len()) {
            // The 64 bits from byte `i`, high bit first, zero past the end: a
            // magic that starts at bit `s` of byte `i` is the 48 bits from there.
            let word = match data.get(i..i + 8) {
                Some(&[b0, b1, b2, b3, b4, b5, b6, b7]) => u64::from_be_bytes([b0, b1, b2, b3, b4, b5, b6, b7]),
                _near_the_end => {
                    let mut window = [0u8; 8];
                    window[..data.len() - i].copy_from_slice(&data[i..]);
                    u64::from_be_bytes(window)
                }
            };
            for s in 0..8 {
                if (word << s) >> 16 == BLOCK_MAGIC && i * 8 + s + 48 <= data.len() * 8 {
                    found.push(i * 8 + s);
                }
            }
        }
        found
    });
    found.concat()
}

/// A block read ahead from its magic: its bytes, how many symbols its
/// transform undid, which is the count a stream's block size bounds, and the
/// bit after it.
struct Speculated {
    bytes: Vec<u8>,
    symbols: usize,
    end: usize,
}

/// The block whose magic starts at bit `at`, read as [`decode`] reads it under
/// the largest block size, and held against the CRC-32 it states.
fn speculated(data: &[u8], at: usize) -> Result<Speculated, String> {
    let mut bits = Bits { data, pos: at + 48 };
    let stored = bits.bits(32)?;
    let (bytes, symbols) = block(&mut bits, MAX_BLOCK_SIZE, 0, undone)?;
    if crc32(&bytes) != stored {
        return Err(format!("the block at bit {at}'s CRC-32 is not what its bytes give"));
    }
    Ok(Speculated { bytes, symbols, end: bits.pos })
}

/// The blocks of a file read ahead across the cores, one from each block magic
/// found in it, before [`decode`] reads the file in order: the bit each magic
/// starts at, and the read of the block there. A magic that is only bits inside
/// a block's data is read too, and never asked for.
struct Ahead {
    at: Vec<usize>,
    reads: Vec<Option<Result<Speculated, String>>>,
}

impl Ahead {
    /// Nothing read ahead.
    fn none() -> Ahead {
        Ahead { at: Vec::new(), reads: Vec::new() }
    }

    /// Every block in `data` read ahead across the cores, or nothing where
    /// `data` has fewer than two block magics in it.
    fn of(data: &[u8]) -> Ahead {
        /// About how many nanoseconds a block of 100 KB takes to read, the least size
        /// a header names, which only says how the blocks are shared. A block's
        /// compressed bytes do not say what it takes: one byte over and over is a
        /// few dozen of them.
        const BLOCK_NS: usize = 2_000_000;
        let at = block_magics(data);
        if at.len() < 2 {
            return Ahead::none();
        }
        let mut reads: Vec<Option<Result<Speculated, String>>> = (0..at.len()).map(|_| None).collect();
        let plan = crate::filled::plan_taking(at.len(), BLOCK_NS);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut reads, 1, |base, slots| {
            for (k, slot) in slots.iter_mut().enumerate() {
                *slot = Some(speculated(data, at[base + k]));
            }
        });
        Ahead { at, reads }
    }

    /// The read of the block whose magic starts at bit `at`, once.
    fn take(&mut self, at: usize) -> Option<Result<Speculated, String>> {
        match self.at.binary_search(&at) {
            Ok(k) => self.reads[k].take(),
            Err(_no_magic_found_there) => None,
        }
    }
}

/// The bytes the bzip2 streams at the start of `data` hold.
///
/// Where `data` holds two block magics or more, every block is read ahead
/// across the cores from the magic that opens it, since a block carries its
/// own tables and its own CRC-32. The streams are then read in order, each
/// block taken from those reads where it starts at the bit the block before it
/// ended, so the bytes, the map back and the first error in block order are
/// the ones a read block after block gives.
///
/// # Errors
///
/// No stream header at the start, a block or stream magic that is neither, a
/// randomized block, a block whose tables or symbols are wrong, a block's
/// CRC-32 or a stream's combined CRC-32 the bytes do not match, or data that
/// ends inside a block, each naming the block.
pub fn decode(data: &[u8]) -> Result<Decoded, String> {
    decode_with(data, true)
}

/// [`decode`], the blocks read ahead across the cores where `across_cores`,
/// else each block read in its turn.
fn decode_with(data: &[u8], across_cores: bool) -> Result<Decoded, String> {
    let mut decoded = Decoded::default();
    let mut bits = Bits { data, pos: 0 };
    let mut ahead = Ahead::none();
    loop {
        let Some(head) = data.get(bits.pos / 8..bits.pos / 8 + 4) else {
            if decoded.streams > 0 {
                break;
            }
            return Err("no bzip2 header at byte 0".to_string());
        };
        if &head[..3] != b"BZh" || !(b'1'..=b'9').contains(&head[3]) {
            if decoded.streams > 0 {
                break;
            }
            return Err("no bzip2 header at byte 0".to_string());
        }
        let block_size = usize::from(head[3] - b'0') * 100_000;
        if decoded.streams == 0 {
            decoded.block_size = block_size;
            if across_cores {
                ahead = Ahead::of(data);
            }
        }
        bits.pos += 32;
        decoded.out.advance(0, 32);
        let mut combined = 0u32;
        loop {
            let at_bit = bits.pos;
            let magic = bits.bits48()?;
            let stored = bits.bits(32)?;
            if magic == END_MAGIC {
                if stored != combined {
                    return Err(format!("stream {}'s combined CRC-32 is not what its blocks give", decoded.streams + 1));
                }
                bits.align();
                decoded.out.advance(0, bits.pos - at_bit);
                break;
            }
            if magic != BLOCK_MAGIC {
                return Err(format!("no block magic at bit {at_bit}"));
            }
            let ordinal = decoded.blocks.len() + 1;
            // A block read ahead is taken where its transform fits this
            // stream's block size, the one bound the read under the largest
            // size did not hold it to. Any other block is read in its turn,
            // which refuses it with its place in the file.
            let read_ahead = match ahead.take(at_bit) {
                Some(Ok(read)) if read.symbols <= block_size => Some(read),
                Some(Ok(_past_this_streams_block_size)) => None,
                Some(Err(_refused_again_in_its_turn)) => None,
                None => None,
            };
            let bytes = if let Some(read) = read_ahead {
                bits.pos = read.end;
                read.bytes
            } else {
                let (bytes, _symbols) = block(&mut bits, block_size, ordinal, undone_alone)?;
                if crc32(&bytes) != stored {
                    return Err(format!("block {ordinal}'s CRC-32 is not what its bytes give"));
                }
                bytes
            };
            combined = combined.rotate_left(1) ^ stored;
            let taken = bits.pos - at_bit;
            decoded.out.advance(bytes.len(), taken);
            decoded.blocks.push(Block { at_bit, bits: taken, made: bytes.len() });
            decoded.out.bytes.extend_from_slice(&bytes);
        }
        decoded.streams += 1;
    }
    decoded.out.consumed = bits.pos / 8;
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `hello hello hello hello, the quick brown fox jumps over the lazy dog; the quick brown fox jumps over the lazy dog.` as the bz2 module writes it at level 9.
    const HELLO: &[u8] = &[
        0x42, 0x5a, 0x68, 0x39, 0x31, 0x41, 0x59, 0x26, 0x53, 0x59, 0xe6, 0x76, 0xcb, 0xe6, 0x00, 0x00, 0x19, 0x19, 0x80, 0x40, 0x05, 0x00, 0x08, 0x3f, 0xff, 0xff,
        0xf0, 0x20, 0x00, 0x72, 0x28, 0x00, 0x00, 0x00, 0x00, 0x55, 0x44, 0xd4, 0x68, 0x68, 0xc9, 0x91, 0x91, 0xea, 0x6d, 0xa9, 0x32, 0x43, 0xd3, 0xdc, 0xa1,
        0x8a, 0xa9, 0xaa, 0xef, 0x85, 0xfa, 0x36, 0x78, 0x6a, 0x9b, 0x51, 0x65, 0xcb, 0xdb, 0x9a, 0x52, 0x56, 0x4d, 0xb2, 0x6c, 0x8c, 0x0e, 0x48, 0x5c, 0x7d,
        0x73, 0x66, 0xab, 0x75, 0x1d, 0x5f, 0x96, 0x50, 0x84, 0x33, 0x4b, 0x87, 0x0f, 0x8b, 0xb9, 0x22, 0x9c, 0x28, 0x48, 0x73, 0x3b, 0x65, 0xf3, 0x00,
    ];
    const TEXT: &[u8] = b"hello hello hello hello, the quick brown fox jumps over the lazy dog; the quick brown fox jumps over the lazy dog.";

    #[test]
    fn the_crc_matches_bzip2s_table() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xFC89_1918);
    }

    /// The CRC-32 read eight bytes a step is the one read a byte a step, over
    /// every length to 64 and from every start to 8, so each tail and each
    /// alignment is met.
    #[test]
    fn the_crc_read_eight_bytes_a_step_is_the_one_read_a_byte_a_step() {
        let data: Vec<u8> = (0..4_096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for start in 0..8 {
            for len in 0..=64 {
                let part = &data[start..start + len];
                assert_eq!(crc32(part), crc32_a_byte_a_step(part), "{len} bytes from {start}");
            }
        }
        assert_eq!(crc32(&data), crc32_a_byte_a_step(&data), "4,096 bytes");
    }

    /// A code read from one look at 32 bits gives the symbol, the next bit and
    /// the refusal a read of one bit a call gives, over random code lengths,
    /// prefix codes and broken ones, and random bits that end anywhere, inside
    /// a code among them.
    #[test]
    fn a_code_read_from_32_bits_reads_as_one_bit_a_call_does() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for table in 0..400 {
            let alpha = 3 + (next() % 256) as usize;
            let top = 1 + (next() % MAX_CODE_LEN as u64) as u8;
            let lengths: Vec<u8> = (0..alpha).map(|_| 1 + (next() % u64::from(top)) as u8).collect();
            let code = Code::new(&lengths);
            for _stream in 0..8 {
                let len = (next() % 64) as usize;
                let data: Vec<u8> = (0..len).map(|_| next() as u8).collect();
                let (mut fast, mut slow) = (Bits { data: &data, pos: 0 }, Bits { data: &data, pos: 0 });
                loop {
                    let (read, reference) = (code.decode(&mut fast), code.decode_a_bit_a_step(&mut slow));
                    assert_eq!(read, reference, "table {table}: lengths {lengths:?} over {data:02x?}");
                    if read.is_err() {
                        break;
                    }
                    assert_eq!(fast.pos, slow.pos, "table {table}: the bit after the code");
                }
            }
        }
    }


    /// `runs` with its run lengths written out a byte at a time, counting each
    /// run as it goes: the reading `run_lengths_written_out`'s eight places at
    /// a time is held to.
    fn run_lengths_a_byte_at_a_time(runs: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(runs.len());
        let mut run = 0u32;
        let mut last = 0u8;
        for &byte in runs {
            if run == 4 {
                out.extend(std::iter::repeat_n(last, usize::from(byte)));
                run = 0;
                continue;
            }
            if run > 0 && byte == last {
                run += 1;
            } else {
                run = 1;
                last = byte;
            }
            out.push(byte);
        }
        out
    }

    /// Run lengths found eight places at a time are written out as a byte at
    /// a time writes them: over random bytes of one to three values and of all
    /// 256, at every length to 200, so runs at every place in a word and at
    /// every distance from the end are met.
    #[test]
    fn run_lengths_found_by_words_are_written_out_as_a_byte_at_a_time() {
        let mut state = 0x1234_5678_9ABC_DEF1u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for len in 0..=200usize {
            for values in [1u64, 2, 3, 256] {
                for _ in 0..8 {
                    let runs: Vec<u8> = (0..len).map(|_| (next() % values) as u8).collect();
                    assert_eq!(run_lengths_written_out(&runs), run_lengths_a_byte_at_a_time(&runs), "{runs:?}");
                }
            }
        }
    }

    /// Symbols for `bytes` as the transform's last column, with the origin at
    /// `origin`, and their byte counts.
    fn symbols_of(bytes: &[u8], origin: usize) -> Symbols {
        let mut counts = [0u32; 256];
        for &b in bytes {
            counts[usize::from(b)] += 1;
        }
        Symbols { tt: bytes.iter().map(|&b| u32::from(b)).collect(), counts, origin }
    }

    /// The transform of `text`: its rotations sorted, the last byte of each,
    /// and where the text itself sorts among them.
    fn transform_of(text: &[u8]) -> (Vec<u8>, usize) {
        let n = text.len();
        let mut starts: Vec<usize> = (0..n).collect();
        starts.sort_by(|&a, &b| (0..n).map(|k| text[(a + k) % n]).cmp((0..n).map(|k| text[(b + k) % n])));
        let last = starts.iter().map(|&s| text[(s + n - 1) % n]).collect();
        let origin = starts.iter().position(|&s| s == 0).expect("the text is one of its rotations");
        (last, origin)
    }

    /// A block undone alone, by two chains, makes the bytes a block read ahead
    /// makes by one: over the transform of random text, whose bytes come round
    /// to the origin and meet, and over random bytes with a random origin,
    /// which mostly do not and are walked by one chain; at every length to 64
    /// and four longer, odd and even, and over one to four byte values as well
    /// as all 256, so runs of four and the counts after them are met. The
    /// thread's kept buffers serve block after block, longer and shorter.
    #[test]
    fn two_chains_make_the_bytes_one_chain_makes() {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for len in (1..=64usize).chain([255, 256, 1_000, 1_001]) {
            for values in [1u64, 2, 3, 4, 256] {
                let text: Vec<u8> = (0..len).map(|_| (next() % values) as u8).collect();
                let (last, origin) = transform_of(&text);
                assert_eq!(
                    undone_alone(symbols_of(&last, origin)),
                    undone(symbols_of(&last, origin)),
                    "the transform of {len} bytes of {values} values"
                );
                let origin = (next() % len as u64) as usize;
                assert_eq!(
                    undone_alone(symbols_of(&text, origin)),
                    undone(symbols_of(&text, origin)),
                    "{len} random bytes of {values} values, the origin at {origin}"
                );
            }
        }
    }

    /// Every bzip2 file the corpus holds, and every variant the oracle writes,
    /// decodes to what the bz2 module gives, or is refused where it is.
    #[test]
    fn every_corpus_bzip2_decodes_as_the_oracle_decodes_it() {
        let mut checked = 0;
        for source in ["bzip2", "bzip2-written", "file-type", "small"] {
            for dump in crate::oracle::dumps_of(source, |format| format == "bzip2") {
                let data = dump.data();
                let name = format!("{source}/{}", dump.name);
                match decode(&data) {
                    Ok(decoded) => {
                        let Some((n, sha)) = &dump.bytes else {
                            panic!("{name}: read to {} bytes where the oracle refuses it: {:?}", decoded.out.bytes.len(), dump.error);
                        };
                        assert_eq!((decoded.out.bytes.len(), &crate::oracle::sha256_hex(&decoded.out.bytes)), (*n, sha), "{name}");
                        assert_eq!((decoded.streams, decoded.out.consumed), (dump.streams, data.len() - dump.trailing), "{name}: the streams and the bytes read");
                    }
                    Err(why) => assert!(dump.bytes.is_none(), "{name}: {why}"),
                }
                checked += 1;
            }
        }
        assert!(checked >= 20, "{checked} files checked");
    }

    #[test]
    fn a_stream_decodes_and_its_checks_are_held() {
        let decoded = decode(HELLO).expect("decodes");
        assert_eq!(decoded.out.bytes, TEXT);
        assert_eq!((decoded.streams, decoded.blocks.len(), decoded.block_size, decoded.out.consumed), (1, 1, 900_000, HELLO.len()));
        assert_eq!(decoded.out.symbols.iter().map(|s| (s >> 16) as usize).sum::<usize>(), HELLO.len() * 8);
        assert!(is_bzip2(HELLO));
        // Two streams in a row, then trailing bytes.
        let mut two = HELLO.to_vec();
        two.extend_from_slice(HELLO);
        two.extend_from_slice(b"after");
        let both = decode(&two).expect("decodes");
        assert_eq!((both.streams, both.out.bytes.len(), both.out.consumed), (2, 2 * TEXT.len(), 2 * HELLO.len()));
        // The empty stream: a header and the end magic with a zero CRC.
        let empty = [0x42, 0x5a, 0x68, 0x39, 0x17, 0x72, 0x45, 0x38, 0x50, 0x90, 0x00, 0x00, 0x00, 0x00];
        let none = decode(&empty).expect("decodes");
        assert_eq!((none.out.bytes.len(), none.blocks.len(), none.out.consumed), (0, 0, 14));
        // One bit wrong in the symbols turns the block's CRC.
        let mut flipped = HELLO.to_vec();
        flipped[60] ^= 0x04;
        let why = decode(&flipped).expect_err("crc");
        assert!(why.starts_with("block 1") || why.contains("at bit"), "{why}");
        let mut randomized = HELLO.to_vec();
        randomized[14] |= 0x80;
        assert_eq!(decode(&randomized).expect_err("randomized"), "block 1 is randomized, which bzip2 since 0.9.5 does not write");
        assert!(decode(&HELLO[..40]).expect_err("cut").contains("the data ends at bit"));
        assert_eq!(decode(b"plain").expect_err("header"), "no bzip2 header at byte 0");
    }

    /// 296,000 bytes of the 37-byte cycle `0-9a-z!` as the bz2 module writes
    /// them at level 1: three blocks of up to 100,000 bytes, each starting at
    /// its own phase of the cycle.
    const LEVEL_1: &[u8] = &[
        0x42, 0x5a, 0x68, 0x31, 0x31, 0x41, 0x59, 0x26, 0x53, 0x59, 0x83, 0x9f, 0xdc, 0x94, 0x00, 0x0a, 0x8e, 0x19, 0x80, 0x20, 0x00, 0x7f, 0xe0, 0x3f, 0xff, 0xff,
        0xf0, 0x30, 0x01, 0x33, 0x00, 0x61, 0x91, 0x81, 0x34, 0xc0, 0x99, 0x0c, 0x4d, 0x18, 0x09, 0xaa, 0xaa, 0x30, 0x26, 0x98, 0x8c, 0x4c, 0x4c, 0x01, 0x18, 0x14,
        0xaa, 0xa3, 0x26, 0x04, 0xc0, 0x02, 0x31, 0x18, 0x47, 0x98, 0x54, 0x97, 0xb4, 0x2a, 0x4b, 0x2e, 0x00, 0xa9, 0x2c, 0x21, 0x52, 0x58, 0x82, 0xa4, 0xb1, 0x85,
        0x49, 0x64, 0x0a, 0x92, 0xca, 0x15, 0x25, 0x8e, 0x50, 0x93, 0x2a, 0xa1, 0x26, 0x65, 0x42, 0x4c, 0xea, 0x84, 0x9f, 0x2a, 0x84, 0x9a, 0x15, 0x09, 0x34, 0xaa,
        0x12, 0x6a, 0x54, 0x24, 0xd6, 0xa8, 0x49, 0xb1, 0x50, 0x93, 0x6a, 0xa1, 0x26, 0xe5, 0x42, 0x4d, 0xea, 0x84, 0x9c, 0x15, 0x09, 0x38, 0xaa, 0x12, 0x72, 0x54,
        0x24, 0xe6, 0xa8, 0x49, 0xf4, 0xa8, 0x49, 0xf6, 0xa8, 0x49, 0xd1, 0x50, 0x93, 0xaa, 0xa1, 0x27, 0x65, 0x42, 0x4f, 0xc5, 0x42, 0x4f, 0xd5, 0x42, 0x4e, 0xea,
        0x84, 0x9e, 0x15, 0x09, 0x3c, 0xaa, 0x12, 0x7a, 0x54, 0x24, 0xfe, 0x54, 0x24, 0xff, 0x31, 0x41, 0x59, 0x26, 0x53, 0x59, 0xea, 0x48, 0xe8, 0x9b, 0x00, 0x2f,
        0x7f, 0x19, 0x80, 0x20, 0x00, 0x7f, 0xe0, 0x3f, 0xff, 0xff, 0xf0, 0x30, 0x01, 0x38, 0x00, 0xc3, 0x23, 0x02, 0x69, 0x81, 0x32, 0x18, 0x9a, 0x30, 0x30, 0xc8,
        0xc0, 0x9a, 0x60, 0x4c, 0x86, 0x26, 0x8c, 0x02, 0x95, 0x54, 0x64, 0xc9, 0x93, 0x02, 0x60, 0x02, 0x18, 0x4f, 0x4a, 0x84, 0x9e, 0xca, 0x84, 0x9e, 0xea, 0x84,
        0x98, 0x15, 0x09, 0x30, 0xaa, 0x12, 0x7c, 0x2a, 0x12, 0x62, 0x54, 0x24, 0xc6, 0xa8, 0x49, 0xf2, 0xa8, 0x49, 0xa7, 0x2d, 0x50, 0x93, 0xea, 0xa8, 0x49, 0x9a,
        0xa8, 0x49, 0x9e, 0xa8, 0x49, 0xa2, 0xa8, 0x49, 0xa6, 0xa8, 0x49, 0x89, 0x50, 0x93, 0x52, 0xa1, 0x26, 0xb5, 0x42, 0x4f, 0xb5, 0x42, 0x4d, 0x8a, 0x84, 0x9b,
        0x55, 0x09, 0x37, 0x2a, 0x12, 0x6f, 0x54, 0x24, 0xe0, 0xa8, 0x49, 0xc5, 0x50, 0x93, 0x92, 0xa1, 0x27, 0x35, 0x42, 0x4e, 0x8a, 0x84, 0x9d, 0x55, 0x09, 0x3b,
        0x2a, 0x12, 0x7e, 0x2a, 0x12, 0x7e, 0xaa, 0x12, 0x7f, 0x2a, 0x12, 0x77, 0x54, 0x24, 0xf0, 0xa8, 0x49, 0xe5, 0x50, 0x93, 0xd2, 0xa1, 0x27, 0xf9, 0x8a, 0x0a,
        0xc9, 0x32, 0x9a, 0xca, 0x02, 0x5e, 0xae, 0x28, 0x02, 0x60, 0x38, 0xcc, 0x01, 0x00, 0x03, 0xff, 0x01, 0xff, 0xff, 0xff, 0x81, 0x80, 0x09, 0xc0, 0x06, 0x19,
        0x18, 0x13, 0x4c, 0x09, 0x90, 0xc4, 0xd1, 0x81, 0x86, 0x46, 0x04, 0xd3, 0x02, 0x64, 0x31, 0x34, 0x60, 0x14, 0xaa, 0xa3, 0x09, 0xa6, 0x98, 0x4c, 0x4c, 0x4c,
        0x04, 0xc9, 0x9e, 0x48, 0x84, 0xf6, 0xa1, 0x09, 0xef, 0x42, 0x13, 0x05, 0x08, 0x4c, 0x34, 0x21, 0x31, 0x50, 0x84, 0xc7, 0x42, 0x13, 0xe2, 0x84, 0x26, 0x4a,
        0x10, 0x9f, 0x34, 0x21, 0x32, 0xd0, 0x84, 0xfa, 0xa1, 0x09, 0x9a, 0x84, 0x26, 0x7a, 0x10, 0x9a, 0x28, 0x42, 0x67, 0xd3, 0x42, 0x13, 0xec, 0x88, 0x4d, 0x44,
        0x42, 0x6b, 0x22, 0x13, 0x61, 0x10, 0x9f, 0x84, 0x42, 0x6d, 0x22, 0x13, 0x71, 0x10, 0x9b, 0xc8, 0x84, 0xfd, 0x22, 0x13, 0x81, 0x10, 0x9c, 0x48, 0x84, 0xe4,
        0x44, 0x27, 0x32, 0x21, 0x3a, 0x11, 0x09, 0xd4, 0x88, 0x4e, 0xc4, 0x42, 0x7f, 0x11, 0x09, 0xdc, 0x88, 0x4f, 0x04, 0x42, 0x7f, 0x91, 0x09, 0xe4, 0x88, 0x4f,
        0x42, 0xee, 0x48, 0xa7, 0x0a, 0x12, 0x13, 0x54, 0xae, 0xd4, 0x00,
    ];

    /// The same bytes at level 2: two blocks of up to 200,000 bytes.
    const LEVEL_2: &[u8] = &[
        0x42, 0x5a, 0x68, 0x32, 0x31, 0x41, 0x59, 0x26, 0x53, 0x59, 0x67, 0xbc, 0xef, 0x1a, 0x00, 0x15, 0x1c, 0x19, 0x80, 0x20, 0x00, 0x7f, 0xe0, 0x3f, 0xff, 0xff,
        0xf0, 0x30, 0x01, 0x5b, 0x2a, 0xaa, 0x30, 0xc8, 0xc0, 0x9a, 0x60, 0x4c, 0x86, 0x26, 0x8c, 0x04, 0xd5, 0x55, 0x18, 0x02, 0x34, 0xc1, 0x30, 0x26, 0x8c, 0x4c,
        0x0a, 0x55, 0x51, 0x89, 0x82, 0x18, 0x13, 0x02, 0x62, 0x64, 0xcf, 0x25, 0x42, 0x4f, 0x62, 0xa1, 0x27, 0x8c, 0x12, 0xa1, 0x26, 0x19, 0x50, 0xa5, 0x89, 0x0a,
        0x92, 0xc6, 0x85, 0x49, 0x64, 0x42, 0xa4, 0xb2, 0xa1, 0x52, 0x59, 0x90, 0xa9, 0x2c, 0xe8, 0x54, 0x96, 0x84, 0x2a, 0x4b, 0xe1, 0x01, 0x27, 0xd4, 0xa8, 0x49,
        0xf7, 0x2a, 0x12, 0x68, 0x95, 0x09, 0x34, 0xc8, 0xa9, 0x2d, 0x68, 0x54, 0x96, 0xc4, 0x2a, 0x4b, 0x6a, 0x15, 0x25, 0xb8, 0xa8, 0x49, 0xf9, 0x2a, 0x12, 0x6e,
        0x95, 0x09, 0x37, 0xca, 0x84, 0x9c, 0x50, 0xa9, 0x2e, 0x48, 0x54, 0x97, 0x34, 0x2a, 0x4b, 0xa2, 0x15, 0x29, 0xfb, 0x2a, 0x12, 0x74, 0x95, 0x09, 0x3a, 0xca,
        0x84, 0x9d, 0xa5, 0x41, 0x2e, 0xc8, 0x54, 0x97, 0x74, 0x2a, 0x4b, 0xc2, 0x15, 0x25, 0xda, 0x84, 0x49, 0xfe, 0x54, 0x24, 0xf2, 0x54, 0x24, 0xf4, 0x62, 0x82,
        0xb2, 0x4c, 0xa6, 0xb2, 0x4e, 0x4b, 0x34, 0x92, 0x01, 0x58, 0xa7, 0x33, 0x00, 0x40, 0x00, 0xff, 0xc0, 0x7f, 0xff, 0xff, 0xe0, 0x60, 0x02, 0x70, 0x01, 0x86,
        0x46, 0x04, 0xd3, 0x02, 0x64, 0x31, 0x34, 0x60, 0x61, 0x91, 0x81, 0x34, 0xc0, 0x99, 0x0c, 0x4d, 0x18, 0x05, 0x2a, 0xa8, 0xc2, 0x69, 0xa6, 0x01, 0x31, 0x30,
        0x46, 0x4c, 0x79, 0x22, 0x13, 0xda, 0x84, 0x27, 0xbd, 0x08, 0x4c, 0x14, 0x21, 0x30, 0xd0, 0x84, 0xc5, 0x42, 0x13, 0x1d, 0x08, 0x4f, 0x8a, 0x10, 0x99, 0x28,
        0x42, 0x7c, 0xd0, 0x84, 0xcb, 0x42, 0x13, 0xea, 0x84, 0x26, 0x6a, 0x10, 0x99, 0xe8, 0x42, 0x68, 0xa1, 0x09, 0xa6, 0x84, 0x26, 0xaa, 0x10, 0x9a, 0xe8, 0x42,
        0x6c, 0xa1, 0x09, 0xb6, 0x84, 0x27, 0xdd, 0x08, 0x4d, 0xd4, 0x21, 0x37, 0xd0, 0x84, 0xe1, 0x42, 0x13, 0xf2, 0x84, 0x27, 0x1a, 0x10, 0x9c, 0xa8, 0x42, 0x73,
        0xa1, 0x09, 0xd2, 0x84, 0x27, 0x5a, 0x10, 0x9f, 0xb4, 0x21, 0x3f, 0xa8, 0x42, 0x76, 0xa1, 0x09, 0xde, 0x84, 0x27, 0x6f, 0xfa, 0x10, 0x9e, 0x08, 0x84, 0xf2,
        0x44, 0x27, 0xa1, 0x77, 0x24, 0x53, 0x85, 0x09, 0x0e, 0x85, 0xc4, 0x47, 0xd0,
    ];

    /// The blocks read ahead across the cores read as block after block does:
    /// the bytes, the blocks and the map back where the file reads, and the
    /// same first error where it does not, over streams of three block sizes in
    /// a row, a stream whose header names a smaller block size than its blocks
    /// take, and every third or fifth byte past the header spoiled in turn.
    #[test]
    fn blocks_read_ahead_across_the_cores_read_as_block_after_block() {
        let ahead = Ahead::of(LEVEL_1);
        assert_eq!(ahead.at.len(), 3, "a magic for each block");
        assert!(ahead.reads.iter().all(|read| matches!(read, Some(Ok(_)))), "each block read ahead");
        let decoded = decode(LEVEL_1).expect("decodes");
        assert_eq!(decoded.out.bytes, b"0123456789abcdefghijklmnopqrstuvwxyz!".repeat(8000));
        assert_eq!((decoded.streams, decoded.blocks.len(), decoded.out.consumed), (1, 3, LEVEL_1.len()));
        assert_eq!(Ok(decoded), decode_with(LEVEL_1, false));
        // Level 1, level 9 and level 2 in a row, then bytes that are no stream.
        let mut mixed = LEVEL_1.to_vec();
        mixed.extend_from_slice(HELLO);
        mixed.extend_from_slice(LEVEL_2);
        mixed.extend_from_slice(b"after");
        let all = decode(&mixed).expect("decodes");
        assert_eq!((all.streams, all.blocks.len(), all.out.consumed), (3, 6, mixed.len() - 5));
        assert_eq!(Ok(all), decode_with(&mixed, false));
        // Blocks of up to 200,000 bytes behind a header that names 100,000:
        // read ahead under the largest size, and refused in their turn.
        let mut lowered = LEVEL_2.to_vec();
        lowered[3] = b'1';
        let why = decode(&lowered).expect_err("past its block size");
        assert_eq!(why, "block 1 makes more than its 100000 bytes");
        assert_eq!(Err(why), decode_with(&lowered, false));
        for (file, step) in [(LEVEL_1, 3), (&mixed[..], 5)] {
            for at in (4..file.len()).step_by(step) {
                let mut spoiled = file.to_vec();
                spoiled[at] ^= 0x5A;
                assert_eq!(decode(&spoiled), decode_with(&spoiled, false), "byte {at} of {} spoiled", file.len());
            }
        }
    }

    /// One round of where a decode spends its time over the file
    /// `TREX_BZIP2_FIXTURE` names, for a runner that calls it once a round and
    /// reads the box's load around each call: the search for block magics, the
    /// decode read block after block and read ahead across the cores, and a
    /// copy of the bytes it makes as the control, in an order the round
    /// `TREX_ROUND` names rotates. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_BZIP2_FIXTURE and TREX_ROUND"]
    fn where_a_decode_spends_its_time() {
        let path = std::env::var("TREX_BZIP2_FIXTURE").expect("TREX_BZIP2_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let data = std::fs::read(&path).expect("the fixture reads");
        let made = decode_with(&data, false).expect("decodes");
        assert_eq!(decode(&data).as_ref(), Ok(&made), "both reads agree");
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 4] = [
            ("magic search", Box::new(|| drop(std::hint::black_box(block_magics(&data))))),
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

    /// One round of where a block's read spends its time over every block of
    /// the file `TREX_BZIP2_FIXTURE` names, the blocks read in turn on one
    /// thread, for a runner that calls it once a round and reads the box's
    /// load around each call: the symbols read through the Huffman codes and
    /// the move-to-front list, the transform and the run lengths undone from
    /// them by two chains and by one, the CRC-32 of the bytes made, and a copy
    /// of those bytes as the control, in an order the round `TREX_ROUND`
    /// names rotates. Each arm prints its milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_BZIP2_FIXTURE and TREX_ROUND"]
    fn where_a_block_spends_its_time() {
        let path = std::env::var("TREX_BZIP2_FIXTURE").expect("TREX_BZIP2_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let data = std::fs::read(&path).expect("the fixture reads");
        let decoded = decode_with(&data, false).expect("decodes");
        // Each block's symbols start past its 48-bit magic and its CRC-32.
        let read_symbols = || -> Vec<Symbols> {
            decoded
                .blocks
                .iter()
                .map(|b| {
                    let mut bits = Bits { data: &data, pos: b.at_bit + 80 };
                    symbols(&mut bits, MAX_BLOCK_SIZE, 0).expect("the block reads")
                })
                .collect()
        };
        let made: Vec<u8> = read_symbols().into_iter().flat_map(undone).collect();
        assert_eq!(made, decoded.out.bytes, "the phases make the bytes the decode makes");
        // Undoing the transform takes its symbols, so each of the round's
        // transform arms takes a copy made before the clock starts.
        let fresh = std::cell::RefCell::new(Some(read_symbols()));
        let fresh_for_one_chain = std::cell::RefCell::new(Some(read_symbols()));
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 5] = [
            ("symbols", Box::new(|| drop(std::hint::black_box(read_symbols())))),
            ("transform, two chains", Box::new(|| {
                let read = fresh.borrow_mut().take().expect("the transform is timed once a call");
                for one in read {
                    drop(std::hint::black_box(undone_alone(one)));
                }
            })),
            ("transform, one chain", Box::new(|| {
                let read = fresh_for_one_chain.borrow_mut().take().expect("the transform is timed once a call");
                for one in read {
                    drop(std::hint::black_box(undone(one)));
                }
            })),
            ("crc", Box::new(|| {
                std::hint::black_box(crc32(&decoded.out.bytes));
            })),
            ("copy", Box::new(|| drop(std::hint::black_box(decoded.out.bytes.clone())))),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }
}
