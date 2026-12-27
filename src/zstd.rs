//! Zstandard, as RFC 8878 lays it out: frames in a row, each a header naming
//! its window, its content size and its dictionary, blocks that are raw, one
//! byte repeated or compressed, and a checksum of the content; a compressed
//! block's literals through a Huffman code whose weights the block describes
//! or repeats, its sequences through finite-state-entropy codes for literal
//! lengths, offsets and match lengths, predefined, given or repeated, and the
//! three repeat offsets; skippable frames stepped over. A frame that names a
//! dictionary is refused by its id. Each block is recorded with the bytes it
//! took and made, for a lens that maps the bytes back to its block.

use crate::ahead::{OVERRUN, Writer};
use crate::inflate::Inflated;
use crate::spill::{Buffer, Placement, REGION_STEP, ROOM_MULTIPLE};

pub const MAGIC: u32 = 0xFD2F_B528;
const SKIPPABLE: u32 = 0x184D_2A50;
const MAX_HUFFMAN_BITS: u32 = 12;

/// Whether `bytes` open a Zstandard frame or a skippable frame.
#[must_use]
pub fn is_zstd(bytes: &[u8]) -> bool {
    match bytes.first_chunk::<4>() {
        Some(magic) => {
            let magic = u32::from_le_bytes(*magic);
            magic == MAGIC || magic & 0xFFFF_FFF0 == SKIPPABLE
        }
        None => false,
    }
}

/// The xxHash64 of `data` with a seed of zero, whose low four bytes a frame's
/// checksum holds.
#[must_use]
pub fn xxh64(data: &[u8]) -> u64 {
    const P1: u64 = 0x9E37_79B1_85EB_CA87;
    const P2: u64 = 0xC2B2_AE3D_27D4_EB4F;
    const P3: u64 = 0x1656_67B1_9E37_79F9;
    const P4: u64 = 0x85EB_CA77_C2B2_AE63;
    const P5: u64 = 0x27D4_EB2F_1656_67C5;
    let round = |acc: u64, input: u64| acc.wrapping_add(input.wrapping_mul(P2)).rotate_left(31).wrapping_mul(P1);
    let merge = |acc: u64, val: u64| (acc ^ round(0, val)).wrapping_mul(P1).wrapping_add(P4);
    let read64 = |b: &[u8]| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
    let (stripes, mut rest) = data.as_chunks::<32>();
    let mut h = if stripes.is_empty() {
        P5
    } else {
        let (mut v1, mut v2, mut v3, mut v4) = (P1.wrapping_add(P2), P2, 0u64, 0u64.wrapping_sub(P1));
        for stripe in stripes {
            v1 = round(v1, read64(&stripe[0..8]));
            v2 = round(v2, read64(&stripe[8..16]));
            v3 = round(v3, read64(&stripe[16..24]));
            v4 = round(v4, read64(&stripe[24..32]));
        }
        let mut h = v1.rotate_left(1).wrapping_add(v2.rotate_left(7)).wrapping_add(v3.rotate_left(12)).wrapping_add(v4.rotate_left(18));
        h = merge(h, v1);
        h = merge(h, v2);
        h = merge(h, v3);
        merge(h, v4)
    };
    h = h.wrapping_add(data.len() as u64);
    while rest.len() >= 8 {
        h ^= round(0, read64(rest));
        h = h.rotate_left(27).wrapping_mul(P1).wrapping_add(P4);
        rest = &rest[8..];
    }
    if rest.len() >= 4 {
        h ^= u64::from(u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]])).wrapping_mul(P1);
        h = h.rotate_left(23).wrapping_mul(P2).wrapping_add(P3);
        rest = &rest[4..];
    }
    for &b in rest {
        h ^= u64::from(b).wrapping_mul(P5);
        h = h.rotate_left(11).wrapping_mul(P1);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(P2);
    h ^= h >> 29;
    h = h.wrapping_mul(P3);
    h ^ (h >> 32)
}

/// Bits read forward, low bit of each byte first, as a table description is.
struct Forward<'a> {
    data: &'a [u8],
    /// Bits consumed from the start.
    pos: usize,
}

impl Forward<'_> {
    /// `n` bits, zero past the end of the data.
    fn bits(&mut self, n: u32) -> u32 {
        let mut v = 0u32;
        for i in 0..n {
            let at = self.pos + i as usize;
            let bit = self.data.get(at / 8).map_or(0, |b| u32::from(b >> (at % 8)) & 1);
            v |= bit << i;
        }
        self.pos += n as usize;
        v
    }

    fn peek(&self, n: u32) -> u32 {
        let mut copy = Forward { data: self.data, pos: self.pos };
        copy.bits(n)
    }

    fn bytes_used(&self) -> usize {
        self.pos.div_ceil(8)
    }
}

/// Bits read backward from the end of a stream, as the sequence and Huffman
/// streams are: the last byte's highest set bit is the end.
#[derive(Clone, Copy)]
struct Backward<'a> {
    data: &'a [u8],
    /// The next byte to load, counting down.
    next: usize,
    acc: u64,
    bits: u32,
}

impl<'a> Backward<'a> {
    fn new(data: &'a [u8], what: &str) -> Result<Backward<'a>, String> {
        let Some(&last) = data.last() else {
            return Err(format!("{what} of no bytes"));
        };
        if last == 0 {
            return Err(format!("{what} whose last byte is zero, so has no end mark"));
        }
        let take = data.len().min(8);
        let mut acc = 0u64;
        for &b in data[data.len() - take..].iter().rev() {
            acc = (acc << 8) | u64::from(b);
        }
        let mut reader = Backward { data, next: data.len() - take, acc, bits: take as u32 * 8 };
        reader.bits -= last.leading_zeros() + 1;
        Ok(reader)
    }

    /// Loads bytes one at a time until over 56 bits are unread or no byte is
    /// left to load.
    fn refill(&mut self) {
        while self.bits <= 56 && self.next > 0 {
            self.next -= 1;
            self.acc = (self.acc << 8) | u64::from(self.data[self.next]);
            self.bits += 8;
        }
    }

    /// What [`Backward::refill`] loads, in one load: `acc` holds the eight
    /// bytes from `next` on, and the whole bytes read off its top are
    /// replaced from below by the eight bytes from the new `next`. The eight
    /// bytes are in range: a stream of eight bytes or more opens with its
    /// last eight loaded, so `next` is never past the length less eight, and
    /// a shorter one opens with `next` at zero, where nothing is loaded.
    fn reload(&mut self) {
        let gone = (((64 - self.bits) >> 3) as usize).min(self.next);
        if gone != 0 {
            self.next -= gone;
            self.acc = u64::from_le_bytes(self.data[self.next..self.next + 8].try_into().expect("eight bytes"));
            self.bits += 8 * gone as u32;
        }
    }

    /// The whole bytes read replaced by the eight bytes from the new `next`,
    /// for a reader with eight bytes or more still to load. It leaves 57
    /// bits or more unread.
    #[inline(always)]
    fn fill(&mut self) {
        let gone = (64 - self.bits) >> 3;
        self.next -= gone as usize;
        self.acc = u64::from_le_bytes(self.data[self.next..self.next + 8].try_into().expect("eight bytes"));
        self.bits += gone << 3;
    }

    /// `n` bits as [`Backward::read`] gives them, for a reader that holds
    /// them unread.
    #[inline(always)]
    fn take(&mut self, n: u32) -> u64 {
        self.bits -= n;
        // With all 64 bits unread `n` is zero, and the mask leaves nothing.
        (self.acc >> (self.bits & 63)) & ((1u64 << n) - 1)
    }

    /// Four literals through `table` into `out`, for a reader that
    /// [`Backward::fill`] left 57 bits or more: four codes take 48 at the
    /// most.
    #[inline(always)]
    fn four(&mut self, table: &[u16; HUFFMAN_ENTRIES], out: &mut [u8; 4]) {
        // The unread bits from the top of a word, so that the next code's
        // index is the word's top twelve bits.
        let mut word = self.acc << (64 - self.bits);
        let mut used = 0u32;
        for slot in out {
            let entry = table[(word >> (64 - MAX_HUFFMAN_BITS)) as usize];
            *slot = (entry >> 8) as u8;
            // The shift takes its count from the entry's low six bits, which
            // hold the length alone.
            word = word.wrapping_shl(u32::from(entry));
            used += u32::from(entry & 0xFF);
        }
        self.bits -= used;
    }

    /// `n` bits as a little-endian value; `None` where the stream has fewer.
    fn read(&mut self, n: u32) -> Option<u64> {
        if n == 0 {
            return Some(0);
        }
        self.reload();
        if self.bits < n {
            return None;
        }
        self.bits -= n;
        Some((self.acc >> self.bits) & ((1u64 << n) - 1))
    }

    /// `n` bits, the missing ones zero where the stream has fewer, and
    /// whether any were missing.
    fn read_padded(&mut self, n: u32) -> (u64, bool) {
        if n == 0 {
            return (0, false);
        }
        self.reload();
        if self.bits >= n {
            self.bits -= n;
            return ((self.acc >> self.bits) & ((1u64 << n) - 1), false);
        }
        let have = self.bits;
        let v = (self.acc & ((1u64 << have) - 1)) << (n - have);
        self.bits = 0;
        (v, true)
    }

    /// The next `n` bits without consuming them, zero where the stream has
    /// fewer.
    fn peek(&mut self, n: u32) -> u64 {
        self.refill();
        if self.bits >= n {
            (self.acc >> (self.bits - n)) & ((1u64 << n) - 1)
        } else {
            (self.acc & ((1u64 << self.bits) - 1)) << (n - self.bits)
        }
    }

    fn skip(&mut self, n: u32) -> bool {
        if self.bits < n {
            return false;
        }
        self.bits -= n;
        true
    }

    fn finished(&self) -> bool {
        self.bits == 0 && self.next == 0
    }
}

/// A finite-state-entropy decoding table: for each state its symbol, the
/// bits to the next state and that state's base.
#[derive(Clone, Debug)]
struct Fse {
    log: u32,
    symbols: Vec<u8>,
    bits: Vec<u8>,
    base: Vec<u16>,
}

impl Fse {
    /// The table a normalized distribution gives, `probs` one a symbol with
    /// -1 for a probability under one, over `1 << log` states.
    fn from_distribution(probs: &[i16], log: u32) -> Result<Fse, String> {
        let size = 1usize << log;
        let mut symbols = vec![0u8; size];
        let mut next: Vec<u32> = probs.iter().map(|&p| if p < 0 { 1 } else { p as u32 }).collect();
        let mut high = size as i64 - 1;
        for (s, &p) in probs.iter().enumerate() {
            if p == -1 {
                if high < 0 {
                    return Err("a distribution with more low probabilities than states".to_string());
                }
                symbols[high as usize] = s as u8;
                high -= 1;
            }
        }
        let step = (size >> 1) + (size >> 3) + 3;
        let mask = size - 1;
        let mut pos = 0usize;
        for (s, &p) in probs.iter().enumerate() {
            for _ in 0..p.max(0) {
                symbols[pos] = s as u8;
                pos = (pos + step) & mask;
                while pos as i64 > high {
                    pos = (pos + step) & mask;
                }
            }
        }
        if pos != 0 {
            return Err("a distribution that does not fill its table".to_string());
        }
        let mut bits = vec![0u8; size];
        let mut base = vec![0u16; size];
        for i in 0..size {
            let s = usize::from(symbols[i]);
            let n = next[s];
            next[s] += 1;
            let nb = log - (31 - n.leading_zeros());
            bits[i] = nb as u8;
            base[i] = ((n << nb) - size as u32) as u16;
        }
        Ok(Fse { log, symbols, bits, base })
    }

    /// The table a block describes, read forward from `data`, with the
    /// accuracy log at most `max_log` and symbols up to `max_symbol`; the
    /// table and how many bytes the description took.
    fn parse(data: &[u8], max_log: u32, max_symbol: usize, what: &str) -> Result<(Fse, usize), String> {
        let mut probs = [0i16; 256];
        let (log, symbols, used) = Fse::distribution(data, max_log, max_symbol, what, &mut probs)?;
        Ok((Fse::from_distribution(&probs[..symbols], log)?, used))
    }

    /// The normalized distribution a block describes, read forward from
    /// `data`, with the accuracy log at most `max_log` and symbols up to
    /// `max_symbol`, which is under 256. The probabilities are written to the
    /// start of `probs`, one a symbol, -1 for a probability under one; the
    /// accuracy log, how many symbols the description names and how many
    /// bytes it took are given.
    fn distribution(data: &[u8], max_log: u32, max_symbol: usize, what: &str, probs: &mut [i16; 256]) -> Result<(u32, usize, usize), String> {
        let mut reader = Forward { data, pos: 0 };
        let log = reader.bits(4) + 5;
        if log > max_log {
            return Err(format!("{what} with an accuracy log of {log}, over {max_log}"));
        }
        let mut remaining = (1i32 << log) + 1;
        let mut threshold = 1i32 << log;
        let mut nb_bits = log + 1;
        let mut symbols = 0usize;
        let mut previous_zero = false;
        while remaining > 1 {
            if symbols > max_symbol {
                return Err(format!("{what} with more symbols than {}", max_symbol + 1));
            }
            if previous_zero {
                let mut zeros = 0usize;
                loop {
                    let repeat = reader.bits(2) as usize;
                    zeros += repeat;
                    if repeat < 3 {
                        break;
                    }
                }
                if symbols + zeros > max_symbol + 1 {
                    return Err(format!("{what} with more symbols than {}", max_symbol + 1));
                }
                probs[symbols..symbols + zeros].fill(0);
                symbols += zeros;
                previous_zero = false;
                continue;
            }
            let max = 2 * threshold - 1 - remaining;
            let low = reader.peek(nb_bits - 1) as i32;
            let mut count = if low < max {
                reader.bits(nb_bits - 1);
                low
            } else {
                let full = reader.bits(nb_bits) as i32;
                if full >= threshold { full - max } else { full }
            };
            count -= 1;
            remaining -= if count < 0 { 1 } else { count };
            probs[symbols] = count as i16;
            symbols += 1;
            previous_zero = count == 0;
            while remaining < threshold {
                nb_bits -= 1;
                threshold >>= 1;
            }
        }
        if remaining != 1 {
            return Err(format!("{what} whose probabilities add past its table"));
        }
        if reader.bytes_used() > data.len() {
            return Err(format!("{what} cut short"));
        }
        Ok((log, symbols, reader.bytes_used()))
    }
}

/// How many entries a Huffman table has: one for each twelve bits, the
/// longest code a tree may have.
const HUFFMAN_ENTRIES: usize = 1 << MAX_HUFFMAN_BITS;

/// A Huffman decoding table for literals, indexed by the next twelve bits of
/// a stream: an entry holds the symbol in its high byte and the length of
/// the symbol's code in its low byte.
#[derive(Clone, Debug)]
struct Huffman {
    table: Box<[u16; HUFFMAN_ENTRIES]>,
}

impl Huffman {
    /// What refuses `weights`, one of which is over twelve: the first weight
    /// over thirty-two by name, and otherwise the weights' sum, made in 64
    /// bits, which hold the share of a weight of thirty-two and the sum of
    /// 255 of them. A sum with such a weight in it comes to no power of two
    /// or to a tree of over twelve bits, so such weights are always refused.
    #[cold]
    fn refused(weights: &[u8]) -> String {
        if let Some(w) = weights.iter().copied().find(|&w| w > 32) {
            return format!("a Huffman weight of {w}, over 12");
        }
        let total: u64 = weights.iter().map(|&w| if w > 0 { 1u64 << (w - 1) } else { 0 }).sum();
        let max_bits = 64 - total.leading_zeros();
        if !((1u64 << max_bits) - total).is_power_of_two() {
            return "a Huffman tree whose weights do not complete to a power of two".to_string();
        }
        format!("a Huffman tree of {max_bits} bits, over {MAX_HUFFMAN_BITS}")
    }

    /// The table `weights` describe, the last symbol's weight given by what
    /// completes the tree to a power of two.
    fn from_weights(mut weights: Vec<u8>) -> Result<Huffman, String> {
        // No tree has a weight over twelve, and weights with one among them
        // are refused by what `Huffman::refused` says of them. Where none
        // is, a weight's share of the tree is 2^11 at the most and 255 of
        // them sum in 32 bits, in a loop that takes no branch a weight,
        // which the compiler makes several weights a step.
        let most = weights.iter().fold(0u8, |most, &w| most.max(w));
        if u32::from(most) > MAX_HUFFMAN_BITS {
            return Err(Huffman::refused(&weights));
        }
        let total: u32 = weights.iter().map(|&w| if w > 0 { 1u32 << (w - 1) } else { 0 }).sum();
        if total == 0 {
            return Err("a Huffman tree with no weight".to_string());
        }
        let max_bits = 32 - total.leading_zeros();
        let rest = (1u32 << max_bits) - total;
        if !rest.is_power_of_two() {
            return Err("a Huffman tree whose weights do not complete to a power of two".to_string());
        }
        weights.push((31 - rest.leading_zeros() + 1) as u8);
        if max_bits > MAX_HUFFMAN_BITS {
            return Err(format!("a Huffman tree of {max_bits} bits, over {MAX_HUFFMAN_BITS}"));
        }
        if weights.len() > 256 {
            return Err(format!("a Huffman tree of {} symbols", weights.len()));
        }
        let mut table = Box::new([0u16; HUFFMAN_ENTRIES]);
        let mut code = 0usize;
        for weight in 1..=max_bits as u8 {
            for (symbol, &w) in weights.iter().enumerate() {
                if w != weight {
                    continue;
                }
                let length = max_bits + 1 - u32::from(w);
                // Every twelve-bit index that opens with the code.
                let count = 1usize << (MAX_HUFFMAN_BITS - length);
                table[code..code + count].fill((symbol as u16) << 8 | length as u16);
                code += count;
            }
        }
        if code != HUFFMAN_ENTRIES {
            return Err("a Huffman tree that does not fill its codes".to_string());
        }
        Ok(Huffman { table })
    }

    /// The table a block's tree description gives, and how many bytes the
    /// description took.
    fn parse(data: &[u8]) -> Result<(Huffman, usize), String> {
        let Some(&header) = data.first() else {
            return Err("a Huffman tree description of no bytes".to_string());
        };
        if header >= 128 {
            let count = usize::from(header - 127);
            let Some(packed) = data.get(1..1 + count.div_ceil(2)) else {
                return Err("a Huffman tree description cut short".to_string());
            };
            let weights = (0..count).map(|i| if i % 2 == 0 { packed[i / 2] >> 4 } else { packed[i / 2] & 0x0F }).collect();
            return Ok((Huffman::from_weights(weights)?, 1 + count.div_ceil(2)));
        }
        let Some(compressed) = data.get(1..1 + usize::from(header)) else {
            return Err("a Huffman tree description cut short".to_string());
        };
        let (table, used) = Fse::parse(compressed, 6, 255, "the Huffman weights' distribution")?;
        let mut stream = Backward::new(&compressed[used..], "the Huffman weights' stream")?;
        let (Some(mut s1), Some(mut s2)) = (stream.read(table.log), stream.read(table.log)) else {
            return Err("the Huffman weights' stream is shorter than its two states".to_string());
        };
        let mut weights: Vec<u8> = Vec::with_capacity(256);
        loop {
            if weights.len() > 255 {
                return Err("more than 255 Huffman weights".to_string());
            }
            weights.push(table.symbols[s1 as usize]);
            let (v, short) = stream.read_padded(u32::from(table.bits[s1 as usize]));
            s1 = u64::from(table.base[s1 as usize]) + v;
            if short {
                weights.push(table.symbols[s2 as usize]);
                break;
            }
            if weights.len() > 255 {
                return Err("more than 255 Huffman weights".to_string());
            }
            weights.push(table.symbols[s2 as usize]);
            let (v, short) = stream.read_padded(u32::from(table.bits[s2 as usize]));
            s2 = u64::from(table.base[s2 as usize]) + v;
            if short {
                weights.push(table.symbols[s1 as usize]);
                break;
            }
        }
        Ok((Huffman::from_weights(weights)?, 1 + usize::from(header)))
    }

    /// The literals of `out` from `bits`, one a step, and the check that the
    /// stream is consumed exactly.
    fn rest(&self, bits: &mut Backward<'_>, out: &mut [u8]) -> Result<(), String> {
        for slot in out {
            let entry = self.table[bits.peek(MAX_HUFFMAN_BITS) as usize & (HUFFMAN_ENTRIES - 1)];
            if !bits.skip(u32::from(entry & 0xFF)) {
                return Err("a literals stream that ends inside a code".to_string());
            }
            *slot = (entry >> 8) as u8;
        }
        if !bits.finished() {
            return Err("a literals stream with bits left after its literals".to_string());
        }
        Ok(())
    }

    /// The literals of `out` from `bits`, which must be consumed exactly:
    /// four a load while eight bytes or more are still to load, then one a
    /// step.
    fn one_stream(&self, bits: &mut Backward<'_>, out: &mut [u8]) -> Result<(), String> {
        let mut done = 0;
        let (groups, _) = out.as_chunks_mut::<4>();
        for group in groups {
            if bits.next < 8 {
                break;
            }
            bits.fill();
            bits.four(&self.table, group);
            done += 4;
        }
        self.rest(bits, &mut out[done..])
    }

    /// The four streams of a literals section into `out`, the first three
    /// making `each` literals and the fourth the rest: side by side while
    /// every stream has eight bytes or more still to load, then each in its
    /// turn. Each stream must be consumed exactly.
    fn four_streams(&self, streams: [&[u8]; 4], out: &mut [u8], each: usize) -> Result<(), String> {
        let (o1, rest) = out.split_at_mut(each);
        let (o2, rest) = rest.split_at_mut(each);
        let (o3, o4) = rest.split_at_mut(each);
        // A stream with no bytes or no end mark is refused in its turn, after
        // the streams before it are read whole.
        if !streams.iter().all(|stream| stream.last().is_some_and(|&last| last != 0)) {
            for (k, (stream, part)) in streams.into_iter().zip([o1, o2, o3, o4]).enumerate() {
                let mut bits = Backward::new(stream, "a literals stream").map_err(|why| format!("literals stream {}: {why}", k + 1))?;
                self.one_stream(&mut bits, part).map_err(|why| format!("literals stream {}: {why}", k + 1))?;
            }
            return Ok(());
        }
        let mut a = Backward::new(streams[0], "a literals stream").map_err(|why| format!("literals stream 1: {why}"))?;
        let mut b = Backward::new(streams[1], "a literals stream").map_err(|why| format!("literals stream 2: {why}"))?;
        let mut c = Backward::new(streams[2], "a literals stream").map_err(|why| format!("literals stream 3: {why}"))?;
        let mut d = Backward::new(streams[3], "a literals stream").map_err(|why| format!("literals stream 4: {why}"))?;
        let mut done = 0;
        {
            let (g1, _) = o1.as_chunks_mut::<4>();
            let (g2, _) = o2.as_chunks_mut::<4>();
            let (g3, _) = o3.as_chunks_mut::<4>();
            let (g4, _) = o4.as_chunks_mut::<4>();
            for (((q1, q2), q3), q4) in g1.iter_mut().zip(g2).zip(g3).zip(g4) {
                if a.next.min(b.next).min(c.next).min(d.next) < 8 {
                    break;
                }
                a.fill();
                b.fill();
                c.fill();
                d.fill();
                a.four(&self.table, q1);
                b.four(&self.table, q2);
                c.four(&self.table, q3);
                d.four(&self.table, q4);
                done += 4;
            }
        }
        self.one_stream(&mut a, &mut o1[done..]).map_err(|why| format!("literals stream 1: {why}"))?;
        self.one_stream(&mut b, &mut o2[done..]).map_err(|why| format!("literals stream 2: {why}"))?;
        self.one_stream(&mut c, &mut o3[done..]).map_err(|why| format!("literals stream 3: {why}"))?;
        self.one_stream(&mut d, &mut o4[done..]).map_err(|why| format!("literals stream 4: {why}"))?;
        Ok(())
    }
}

/// The most states a sequence field's code has: an accuracy log of nine.
const STATES: usize = 512;

/// The three fields of a sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    LiteralsLength,
    Offset,
    MatchLength,
}

impl Field {
    /// The value a code of this field starts from, and how many more bits
    /// the value takes; none for a code the field does not have.
    const fn known(self, code: u8) -> Option<(u32, u32)> {
        match self {
            Field::LiteralsLength => literals_length(code),
            Field::MatchLength => match_length(code),
            Field::Offset if code > 31 => None,
            Field::Offset => Some((1u32 << code, code as u32)),
        }
    }

    /// The value a code of this field starts from, and how many more bits
    /// the value takes.
    fn value(self, code: u8) -> Result<(u32, u32), String> {
        self.known(code).ok_or_else(|| self.refused(code))
    }

    /// What refuses `code`, which is over the field's last.
    fn refused(self, code: u8) -> String {
        match self {
            Field::LiteralsLength => format!("a literals length code of {code}, over 35"),
            Field::MatchLength => format!("a match length code of {code}, over 52"),
            Field::Offset => format!("an offset code of {code}, over 31"),
        }
    }

    /// The greatest accuracy log and the greatest symbol a table of this
    /// field may have, and what an error calls the table.
    fn limits(self) -> (u32, usize, &'static str) {
        match self {
            Field::LiteralsLength => (9, 35, "the literals length table"),
            Field::Offset => (8, 31, "the offset table"),
            Field::MatchLength => (9, 52, "the match length table"),
        }
    }

    /// The code a block uses for this field where it describes none.
    fn predefined(self) -> &'static Predefined {
        match self {
            Field::LiteralsLength => &LL_CODE,
            Field::Offset => &OF_CODE,
            Field::MatchLength => &ML_CODE,
        }
    }
}

/// One state of a sequence field's code: the value its symbol starts from and
/// how many more bits the value takes, then where the next state starts and
/// how many bits pick it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Step {
    base: u32,
    next: u16,
    extra: u8,
    bits: u8,
}

impl Step {
    /// The state after this one, read from `bits`.
    fn after(self, bits: &mut Backward<'_>) -> Result<usize, String> {
        let v = bits.read(u32::from(self.bits)).ok_or_else(|| "a sequences stream that ends inside a state".to_string())?;
        Ok(usize::from(self.next) + v as usize)
    }
}

/// What keeps a distribution from giving a code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unbuilt {
    /// More symbols of a probability under one than the table has states.
    Low,
    /// Probabilities that do not fill the table.
    Unfilled,
    /// A symbol that is no code of the field.
    Symbol(u8),
}

impl Unbuilt {
    /// The refusal, for a code of `field`.
    fn said(self, field: Field) -> String {
        match self {
            Unbuilt::Low => "a distribution with more low probabilities than states".to_string(),
            Unbuilt::Unfilled => "a distribution that does not fill its table".to_string(),
            Unbuilt::Symbol(code) => field.refused(code),
        }
    }
}

/// Writes the code that the distribution `probs` gives over `1 << log` states
/// for `field` to the first `1 << log` records of `steps`, and to no record
/// past them. `probs` holds one probability a symbol, -1 for a probability
/// under one, for 256 symbols at the most, and `log` is nine at the most.
/// The states are the ones [`Fse::from_distribution`] gives, each with its
/// symbol's value as the field codes it.
const fn fill(probs: &[i16], log: u32, field: Field, steps: &mut [Step; STATES]) -> Result<(), Unbuilt> {
    let size = 1usize << log;
    let mut symbols = [0u8; STATES];
    let mut next = [0u16; 256];
    let mut high = size;
    let mut s = 0;
    while s < probs.len() {
        if probs[s] < 0 {
            if high == 0 {
                return Err(Unbuilt::Low);
            }
            high -= 1;
            symbols[high] = s as u8;
            next[s] = 1;
        } else {
            next[s] = probs[s] as u16;
        }
        s += 1;
    }
    let step = (size >> 1) + (size >> 3) + 3;
    let mask = size - 1;
    let mut pos = 0usize;
    s = 0;
    while s < probs.len() {
        let mut k = 0;
        while k < probs[s] {
            symbols[pos] = s as u8;
            pos = (pos + step) & mask;
            while pos >= high {
                pos = (pos + step) & mask;
            }
            k += 1;
        }
        s += 1;
    }
    if pos != 0 {
        return Err(Unbuilt::Unfilled);
    }
    let mut state = 0;
    while state < size {
        let symbol = symbols[state];
        let count = next[symbol as usize] as u32;
        next[symbol as usize] += 1;
        let bits = log - (31 - count.leading_zeros());
        let Some((base, extra)) = field.known(symbol) else {
            return Err(Unbuilt::Symbol(symbol));
        };
        steps[state] = Step { base, next: ((count << bits) - size as u32) as u16, extra: extra as u8, bits: bits as u8 };
        state += 1;
    }
    Ok(())
}

/// The code a sequence field is read with: `1 << log` states, a single state
/// that takes no bits where one symbol is repeated.
#[derive(Clone, Debug)]
struct Code {
    log: u32,
    steps: Box<[Step; STATES]>,
}

impl Code {
    /// The code `table` gives for `field`, in a second step after the table:
    /// the two-step build the tests hold [`fill`] to.
    #[cfg(test)]
    fn from_table(table: &Fse, field: Field) -> Result<Code, String> {
        let mut steps = Box::new([Step::default(); STATES]);
        for (step, ((&symbol, &bits), &next)) in steps.iter_mut().zip(table.symbols.iter().zip(&table.bits).zip(&table.base)) {
            let (base, extra) = field.value(symbol)?;
            *step = Step { base, next, extra: extra as u8, bits };
        }
        Ok(Code { log: table.log, steps })
    }

    /// The code of `symbol` repeated.
    fn repeated(symbol: u8, field: Field) -> Result<Code, String> {
        let (base, extra) = field.value(symbol)?;
        let mut steps = Box::new([Step::default(); STATES]);
        steps[0] = Step { base, next: 0, extra: extra as u8, bits: 0 };
        Ok(Code { log: 0, steps })
    }

    /// The first state, read from `bits`.
    fn first(&self, bits: &mut Backward<'_>) -> Result<usize, String> {
        match bits.read(self.log) {
            Some(state) => Ok(state as usize),
            None => Err("a sequences stream shorter than its states".to_string()),
        }
    }

    /// The record of `state`.
    #[inline(always)]
    fn step(&self, state: usize) -> Step {
        self.steps[state & (STATES - 1)]
    }
}

const LL_DEFAULT: [i16; 36] = [4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1, -1, -1, -1, -1];
const ML_DEFAULT: [i16; 53] = [
    1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1,
];
const OF_DEFAULT: [i16; 29] = [1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1];

/// The baseline and the extra bits of a literals length code; none for a code
/// over 35.
const fn literals_length(code: u8) -> Option<(u32, u32)> {
    const BASE: [u32; 20] = [16, 18, 20, 22, 24, 28, 32, 40, 48, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536];
    const BITS: [u32; 20] = [1, 1, 1, 1, 2, 2, 3, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
    match code {
        0..=15 => Some((code as u32, 0)),
        16..=35 => Some((BASE[code as usize - 16], BITS[code as usize - 16])),
        _ => None,
    }
}

/// The baseline and the extra bits of a match length code; none for a code
/// over 52.
const fn match_length(code: u8) -> Option<(u32, u32)> {
    const BASE: [u32; 21] = [35, 37, 39, 41, 43, 47, 51, 59, 67, 83, 99, 131, 259, 515, 1027, 2051, 4099, 8195, 16387, 32771, 65539];
    const BITS: [u32; 21] = [1, 1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
    match code {
        0..=31 => Some((code as u32 + 3, 0)),
        32..=52 => Some((BASE[code as usize - 32], BITS[code as usize - 32])),
        _ => None,
    }
}

/// What carries from block to block within a frame.
struct FrameState {
    huffman: Option<Huffman>,
    tables: [Option<Code>; 3],
    reps: [u64; 3],
    /// Where the frame's output starts in the whole output.
    start: usize,
    window: u64,
    /// Where a block's literals are made, kept from block to block.
    scratch: Vec<u8>,
}

impl FrameState {
    /// The state a frame opens with, its output starting at `start`.
    fn new(start: usize, window: u64) -> FrameState {
        FrameState { huffman: None, tables: [None, None, None], reps: [1, 4, 8], start, window, scratch: Vec::new() }
    }
}

/// The literals of a compressed block, and how many bytes their section took.
/// Literals stored as they are come from `content`. The others are made in
/// `scratch`, through `huffman`, the tree the frame's blocks share.
fn literals<'a>(content: &'a [u8], huffman: &mut Option<Huffman>, scratch: &'a mut Vec<u8>) -> Result<(&'a [u8], usize), String> {
    let Some(&first) = content.first() else {
        return Err("a block with no literals section".to_string());
    };
    let kind = first & 3;
    let size_format = (first >> 2) & 3;
    if kind <= 1 {
        let (header_len, regenerated) = match size_format {
            0 | 2 => (1, usize::from(first >> 3)),
            1 => (2, (usize::from(first) >> 4) | (usize::from(*content.get(1).ok_or("a literals header cut short")?) << 4)),
            _ => {
                let [_, b1, b2] = content.get(..3).ok_or("a literals header cut short")?.first_chunk::<3>().copied().ok_or("a literals header cut short")?;
                (3, (usize::from(first) >> 4) | (usize::from(b1) << 4) | (usize::from(b2) << 12))
            }
        };
        if kind == 0 {
            let Some(raw) = content.get(header_len..header_len + regenerated) else {
                return Err("raw literals cut short".to_string());
            };
            return Ok((raw, header_len + regenerated));
        }
        let Some(&byte) = content.get(header_len) else {
            return Err("a literals section of one repeated byte with no byte".to_string());
        };
        scratch.clear();
        scratch.resize(regenerated, byte);
        return Ok((&scratch[..], header_len + 1));
    }
    let (header_len, bits) = match size_format {
        0 | 1 => (3usize, 10u32),
        2 => (4, 14),
        _ => (5, 18),
    };
    let Some(header) = content.get(..header_len) else {
        return Err("a literals header cut short".to_string());
    };
    let mut value = 0u64;
    for (i, &b) in header.iter().enumerate() {
        value |= u64::from(b) << (8 * i);
    }
    value >>= 4;
    let regenerated = (value & ((1 << bits) - 1)) as usize;
    let compressed = ((value >> bits) & ((1 << bits) - 1)) as usize;
    let streams = if size_format == 0 { 1 } else { 4 };
    let Some(mut body) = content.get(header_len..header_len + compressed) else {
        return Err("compressed literals cut short".to_string());
    };
    if kind == 2 {
        let (table, used) = Huffman::parse(body)?;
        *huffman = Some(table);
        body = &body[used..];
    }
    let Some(table) = huffman.as_ref() else {
        return Err("literals that repeat a Huffman tree where the frame has none".to_string());
    };
    // Every place of `out` is written before the literals are read.
    if scratch.len() < regenerated {
        scratch.resize(regenerated, 0);
    }
    let out = &mut scratch[..regenerated];
    if streams == 1 {
        let mut bits = Backward::new(body, "a literals stream")?;
        table.one_stream(&mut bits, out)?;
    } else {
        let Some(jump) = body.get(..6) else {
            return Err("a jump table cut short".to_string());
        };
        let sizes = [
            usize::from(u16::from_le_bytes([jump[0], jump[1]])),
            usize::from(u16::from_le_bytes([jump[2], jump[3]])),
            usize::from(u16::from_le_bytes([jump[4], jump[5]])),
        ];
        let total: usize = sizes.iter().sum();
        if 6 + total > body.len() {
            return Err("a jump table past its streams".to_string());
        }
        let each = regenerated.div_ceil(4);
        if regenerated < 3 * each {
            return Err("four literals streams for fewer than three literals".to_string());
        }
        let (first, rest) = body[6..].split_at(sizes[0]);
        let (second, rest) = rest.split_at(sizes[1]);
        let (third, fourth) = rest.split_at(sizes[2]);
        table.four_streams([first, second, third, fourth], out, each)?;
    }
    Ok((&scratch[..regenerated], header_len + compressed))
}

/// The code a sequences section names for one field, and how many bytes its
/// description took. A section that repeats the code of the block before
/// takes it out of `repeat`, which the block gives back when it ends.
fn sequence_code(mode: u8, content: &[u8], repeat: &mut Option<Code>, field: Field) -> Result<(Code, usize), String> {
    let (max_log, max_symbol, what) = field.limits();
    match mode {
        0 => Ok((field.predefined().code(), 0)),
        1 => {
            let Some(&symbol) = content.first() else {
                return Err(format!("{what} of one symbol with no symbol"));
            };
            if usize::from(symbol) > max_symbol {
                return Err(format!("{what} of the one symbol {symbol}, over {max_symbol}"));
            }
            Ok((Code::repeated(symbol, field)?, 1))
        }
        2 => {
            let mut probs = [0i16; 256];
            let (log, symbols, used) = Fse::distribution(content, max_log, max_symbol, what, &mut probs)?;
            let mut steps = Box::new([Step::default(); STATES]);
            fill(&probs[..symbols], log, field, &mut steps).map_err(|why| why.said(field))?;
            Ok((Code { log, steps }, used))
        }
        _ => match repeat.take() {
            Some(code) => Ok((code, 0)),
            None => Err(format!("{what} repeated where the frame has none")),
        },
    }
}

/// What a block's sequences are carried out on: the output, the block's
/// literals and how many of them are used, how many bytes the block has made,
/// and the frame's repeat offsets and bounds.
struct Run<'a> {
    /// What the block's bytes are written through, into the decode's buffer.
    out: Writer<'a, Buffer>,
    literals: &'a [u8],
    literal_at: usize,
    made: usize,
    reps: [u64; 3],
    /// Where the frame's output starts in `out`.
    start: usize,
    window: u64,
    block_max: usize,
}

impl Run<'_> {
    /// Carries out one sequence: `literal_len` literals appended, then
    /// `match_len` bytes copied from the offset that `offset_value` codes.
    #[inline(always)]
    fn sequence(&mut self, literal_len: usize, match_len: usize, offset_value: u64) -> Result<(), String> {
        let offset = if offset_value > 3 {
            let offset = offset_value - 3;
            self.reps = [offset, self.reps[0], self.reps[1]];
            offset
        } else {
            let index = offset_value as usize - 1 + usize::from(literal_len == 0);
            let used = match index {
                0 => self.reps[0],
                1 => self.reps[1],
                2 => self.reps[2],
                _ => self.reps[0].wrapping_sub(1),
            };
            if used == 0 {
                return Err("a repeat offset of zero".to_string());
            }
            match index {
                0 => {}
                1 => {
                    self.reps[1] = self.reps[0];
                    self.reps[0] = used;
                }
                _ => {
                    self.reps[2] = self.reps[1];
                    self.reps[1] = self.reps[0];
                    self.reps[0] = used;
                }
            }
            used
        };
        let Some(copied) = self.literals.get(self.literal_at..self.literal_at + literal_len) else {
            return Err(format!("a sequence wanting {literal_len} literals where {} remain", self.literals.len() - self.literal_at));
        };
        self.made += literal_len + match_len;
        if self.made > self.block_max {
            return Err(format!("a block of over {} bytes, the frame's largest", self.block_max));
        }
        self.out.try_extend_from_slice(copied).map_err(|refused| refused.to_string())?;
        self.literal_at += literal_len;
        let decoded = (self.out.len() - self.start) as u64;
        if offset > decoded || offset > self.window {
            return Err(format!("an offset of {offset} where {decoded} bytes are decoded in a window of {}", self.window));
        }
        self.out.try_copy_back(offset as usize, match_len).map_err(|refused| refused.to_string())?;
        Ok(())
    }
}

/// One compressed block's bytes appended to `out`, through a writer that
/// keeps the place and the room in registers.
///
/// # Errors
///
/// What makes a block's codes, streams or sequences wrong, and the system's
/// refusal of the memory for the block's bytes, said in its own words.
fn compressed_block(content: &[u8], state: &mut FrameState, out: &mut Buffer, block_max: usize) -> Result<(), String> {
    let (literals, used) = literals(content, &mut state.huffman, &mut state.scratch)?;
    let rest = &content[used..];
    let Some(&first) = rest.first() else {
        return Err("a block with no sequences section".to_string());
    };
    let (count, header_len) = if first < 128 {
        (usize::from(first), 1)
    } else if first < 255 {
        let Some(&b1) = rest.get(1) else {
            return Err("a sequence count cut short".to_string());
        };
        (((usize::from(first) - 128) << 8) + usize::from(b1), 2)
    } else {
        let Some(&[b1, b2]) = rest.get(1..3).and_then(|s| s.first_chunk::<2>()) else {
            return Err("a sequence count cut short".to_string());
        };
        (usize::from(b1) + (usize::from(b2) << 8) + 0x7F00, 3)
    };
    if count == 0 {
        if rest.len() > header_len {
            return Err(format!("{} bytes after a sequences section of no sequences", rest.len() - header_len));
        }
        if literals.len() > block_max {
            return Err(format!("a block of {} bytes where the frame's largest is {block_max}", literals.len()));
        }
        out.try_extend_from_slice(literals).map_err(|refused| refused.to_string())?;
        return Ok(());
    }
    let Some(&modes) = rest.get(header_len) else {
        return Err("a sequences section with no modes byte".to_string());
    };
    if modes & 3 != 0 {
        return Err("a sequences modes byte with its reserved bits set".to_string());
    }
    let mut at = header_len + 1;
    let (ll, used) = sequence_code(modes >> 6, &rest[at..], &mut state.tables[0], Field::LiteralsLength)?;
    at += used;
    let (of, used) = sequence_code((modes >> 4) & 3, &rest[at..], &mut state.tables[1], Field::Offset)?;
    at += used;
    let (ml, used) = sequence_code((modes >> 2) & 3, &rest[at..], &mut state.tables[2], Field::MatchLength)?;
    at += used;
    let mut bits = Backward::new(&rest[at..], "a sequences stream")?;
    let mut ll_state = ll.first(&mut bits)?;
    let mut of_state = of.first(&mut bits)?;
    let mut ml_state = ml.first(&mut bits)?;
    let mut run = Run { out: Writer::new(out), literals, literal_at: 0, made: 0, reps: state.reps, start: state.start, window: state.window, block_max };
    let mut k = 0usize;
    // A sequence takes 63 bits at the most for its three values and 26 for
    // the three states after it. While another sequence follows and sixteen
    // bytes or more are still to load, they are taken with no check: one
    // load leaves 57 bits or more, and a second is made where the values
    // take over 31. The reader is a local copy, whose address no call
    // takes, so its fields stay in registers.
    let mut ahead = bits;
    while k + 1 < count && ahead.next >= 16 {
        ahead.fill();
        let (l, o, m) = (ll.step(ll_state), of.step(of_state), ml.step(ml_state));
        let offset_value = u64::from(o.base) + ahead.take(u32::from(o.extra));
        let match_len = m.base as usize + ahead.take(u32::from(m.extra)) as usize;
        if u32::from(o.extra) + u32::from(m.extra) + u32::from(l.extra) > 31 {
            ahead.fill();
        }
        let literal_len = l.base as usize + ahead.take(u32::from(l.extra)) as usize;
        ll_state = usize::from(l.next) + ahead.take(u32::from(l.bits)) as usize;
        ml_state = usize::from(m.next) + ahead.take(u32::from(m.bits)) as usize;
        of_state = usize::from(o.next) + ahead.take(u32::from(o.bits)) as usize;
        run.sequence(literal_len, match_len, offset_value)?;
        k += 1;
    }
    bits = ahead;
    // The sequences near the stream's start, each read checked.
    while k < count {
        let (l, o, m) = (ll.step(ll_state), of.step(of_state), ml.step(ml_state));
        let offset_value = u64::from(o.base) + bits.read(u32::from(o.extra)).ok_or("a sequences stream that ends inside an offset")?;
        let match_len = m.base as usize + bits.read(u32::from(m.extra)).ok_or("a sequences stream that ends inside a match length")? as usize;
        let literal_len = l.base as usize + bits.read(u32::from(l.extra)).ok_or("a sequences stream that ends inside a literals length")? as usize;
        if k + 1 < count {
            ll_state = l.after(&mut bits)?;
            ml_state = m.after(&mut bits)?;
            of_state = o.after(&mut bits)?;
        }
        run.sequence(literal_len, match_len, offset_value)?;
        k += 1;
    }
    state.reps = run.reps;
    if !bits.finished() {
        return Err("a sequences stream with bits left after its sequences".to_string());
    }
    run.made += literals.len() - run.literal_at;
    if run.made > block_max {
        return Err(format!("a block of over {block_max} bytes, the frame's largest"));
    }
    run.out.try_extend_from_slice(&literals[run.literal_at..]).map_err(|refused| refused.to_string())?;
    run.out.finish();
    // The block's codes go to the frame for the block after it, moved, not
    // copied: a block that is refused before this ends the decode.
    state.tables = [Some(ll), Some(of), Some(ml)];
    Ok(())
}

/// A predefined code: its accuracy log and its steps, the states past
/// `1 << log` zeroed. Each is built when the crate is compiled.
struct Predefined {
    log: u32,
    steps: [Step; STATES],
}

impl Predefined {
    /// The code the distribution `probs` gives over `1 << log` states for
    /// `field`, as [`fill`] builds a code a block describes. A distribution
    /// that gives no code stops the crate's compile, with what kept it from
    /// one.
    const fn of(probs: &[i16], log: u32, field: Field) -> Predefined {
        let mut steps = [Step { base: 0, next: 0, extra: 0, bits: 0 }; STATES];
        match fill(probs, log, field, &mut steps) {
            Ok(()) => Predefined { log, steps },
            Err(why) => match why {
                Unbuilt::Low => panic!("a predefined distribution with more low probabilities than states"),
                Unbuilt::Unfilled => panic!("a predefined distribution that does not fill its table"),
                Unbuilt::Symbol(_) => panic!("a predefined distribution with a symbol that is no code of its field"),
            },
        }
    }

    /// A code a block owns, holding this one's steps.
    fn code(&self) -> Code {
        Code { log: self.log, steps: Box::new(self.steps) }
    }
}

static LL_CODE: Predefined = Predefined::of(&LL_DEFAULT, 6, Field::LiteralsLength);
static ML_CODE: Predefined = Predefined::of(&ML_DEFAULT, 6, Field::MatchLength);
static OF_CODE: Predefined = Predefined::of(&OF_DEFAULT, 5, Field::Offset);

/// One frame as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The byte the frame starts at.
    pub at: usize,
    /// How many bytes it takes.
    pub len: usize,
    /// How many bytes it made.
    pub made: usize,
    pub blocks: usize,
    pub window: u64,
    pub checksum: bool,
}

/// A Zstandard file as read: the bytes of every frame, the frames, and how
/// many skippable frames were stepped over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decoded {
    pub out: Inflated,
    pub frames: Vec<Frame>,
    pub skipped: usize,
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

/// Makes the decode's buffer ready for a frame's bytes before its blocks are
/// read: room for them through the holder, as inflate's `room_of` makes a
/// stream's. `stated` is the content size the frame's header gives, `most`
/// the bytes the input past the header can make, and `input` the bytes from
/// the frame's first on. A stated size of no more than `most` is believed:
/// the frame is taken to make that size and the bytes a copy's last step may
/// write past it. Its room ahead is that, no more than [`ROOM_MULTIPLE`]
/// times `input`, made only where `place` holds it, so under
/// `TREX_SPILL=always` the bytes grow as they come. Its space is all the
/// frame is taken to make or [`ROOM_MULTIPLE`] times `input`, the larger, so
/// a frame past that ratio and the frames after this one fit it. A buffer
/// with no bytes yet, given a room of [`REGION_STEP`] or more, becomes
/// address space reserved for the space, backed by memory a step at a time
/// as the bytes are written, so they never move; given less, it becomes a
/// vector of that room. A buffer in a vector, the room made or not, moves
/// its bytes once, where they would grow to a step, into address space for
/// the space past them; one that holds bytes already, an
/// earlier frame's, grows by doubling as they come, so the frames of a file
/// of many are not copied each in turn. A frame with no size believed is
/// given no room ahead: a buffer in a vector grows as the bytes come and
/// moves them once, where they would grow to a step, into address space for
/// `most` past them, all the input past the header can make. Reserved space
/// already there is backed as it fills.
///
/// # Errors
///
/// `TREX_SPILL` holding a value it does not take, and the system's refusal of
/// the memory for a vector's room, said in its own words.
fn frame_room(bytes: &mut Buffer, place: &Placement, stated: Option<u64>, most: usize, input: usize) -> Result<(), String> {
    let bound = input.saturating_mul(ROOM_MULTIPLE);
    if bytes.is_reserved() {
        return Ok(());
    }
    let made = match stated {
        Some(size) if size <= most as u64 => (size as usize).saturating_add(OVERRUN),
        Some(_) | None => {
            bytes.move_at_a_step(bytes.len().saturating_add(most));
            return Ok(());
        }
    };
    let room = made.min(bound);
    let space = made.max(bound);
    if !place.holds(room as u64)? {
        return Ok(());
    }
    if bytes.is_empty() {
        if room >= REGION_STEP
            && let Some(reserved) = Buffer::reserved(space)
        {
            *bytes = reserved;
            return Ok(());
        }
        if room < REGION_STEP {
            bytes.try_reserve_exact(room).map_err(|refused| refused.to_string())?;
        }
    }
    bytes.move_at_a_step(bytes.len().saturating_add(space));
    Ok(())
}

/// What the header of a frame says.
struct FrameHeader {
    /// Where the header ends and the first block begins.
    end: usize,
    window: u64,
    content_size: Option<u64>,
    checksum: bool,
    /// The most bytes that a block of the frame makes.
    block_max: usize,
}

/// The header of the frame at byte `at` of `data`, frame `ordinal` of the
/// file.
///
/// # Errors
///
/// A header cut short or with its reserved bit set, and a dictionary named.
fn frame_header(data: &[u8], at: usize, ordinal: usize) -> Result<FrameHeader, String> {
    let cut = || format!("frame {ordinal} at byte {at} is cut short in its header");
    let descriptor = *data.get(at + 4).ok_or_else(cut)?;
    if descriptor & 0x08 != 0 {
        return Err(format!("frame {ordinal} at byte {at} has its reserved header bit set"));
    }
    let single_segment = descriptor & 0x20 != 0;
    let mut end = at + 5;
    let mut window = 0u64;
    if !single_segment {
        let wd = *data.get(end).ok_or_else(cut)?;
        let exponent = u64::from(wd >> 3);
        let mantissa = u64::from(wd & 7);
        let base = 1u64 << (10 + exponent);
        window = base + (base / 8) * mantissa;
        end += 1;
    }
    let number = |bytes: &[u8]| bytes.iter().rev().fold(0u64, |n, &b| (n << 8) | u64::from(b));
    let did = data.get(end..end + [0usize, 1, 2, 4][usize::from(descriptor & 3)]).ok_or_else(cut)?;
    end += did.len();
    let fcs_size = match descriptor >> 6 {
        0 => usize::from(single_segment),
        1 => 2,
        2 => 4,
        _ => 8,
    };
    let fcs = data.get(end..end + fcs_size).ok_or_else(cut)?;
    end += fcs_size;
    let content_size = match fcs_size {
        0 => None,
        2 => Some(number(fcs) + 256),
        _ => Some(number(fcs)),
    };
    let dictionary = number(did);
    if dictionary != 0 {
        return Err(format!("frame {ordinal} at byte {at} names dictionary {dictionary}, which is not read"));
    }
    if single_segment
        && let Some(size) = content_size
    {
        window = size;
    }
    Ok(FrameHeader { end, window, content_size, checksum: descriptor & 0x04 != 0, block_max: window.min(128 * 1024) as usize })
}

/// Whether the frame at the start of `data` reads as far as the block with
/// the first `want` bytes that it makes, or to its last block where it makes
/// fewer.
pub(crate) fn head_reads(data: &[u8], want: usize) -> bool {
    read_head(data, want).is_ok()
}

/// Reads the blocks that [`head_reads`] asks for.
///
/// # Errors
///
/// What [`decode`] refuses of the header and of these blocks, and an empty
/// block that is not the frame's last.
fn read_head(data: &[u8], want: usize) -> Result<(), String> {
    let FrameHeader { end: mut p, window, block_max, .. } = frame_header(data, 0, 1)?;
    let (mut out, mut state) = (Buffer::new(), FrameState::new(0, window));
    while out.len() < want {
        let Some(&[a, b, c]) = data.get(p..).and_then(|rest| rest.first_chunk::<3>()) else {
            return Err(format!("no block header at byte {p}"));
        };
        let word = u32::from_le_bytes([a, b, c, 0]);
        let (last, kind, size) = (word & 1 == 1, (word >> 1) & 3, (word >> 3) as usize);
        let Some(content) = data.get(p + 3..p + 3 + if kind == 1 { 1 } else { size }) else {
            return Err(format!("the block at byte {p} is cut short"));
        };
        match kind {
            0 | 1 if size > block_max || (size == 0 && !last) => return Err(format!("a block of {size} bytes at byte {p}")),
            0 => out.extend_from_slice(content),
            1 => out.extend(std::iter::repeat_n(content[0], size)),
            2 => compressed_block(content, &mut state, &mut out, block_max)?,
            _ => return Err(format!("a block of the reserved type at byte {p}")),
        }
        if last {
            break;
        }
        p += 3 + content.len();
    }
    Ok(())
}

/// The bytes the Zstandard frames at the start of `data` hold.
///
/// # Errors
///
/// No frame magic at the start, a header with its reserved bit set, a
/// dictionary named, a block of the reserved type or over the frame's
/// largest, a block whose codes or streams are wrong, a content size or
/// checksum the bytes do not match, or a frame cut short, each naming the
/// frame and the block; and the system's refusal of the memory for a frame's
/// room or its bytes, in the system's words, or a `TREX_SPILL` value it does
/// not take.
pub fn decode(data: &[u8]) -> Result<Decoded, String> {
    decode_with(data, &Placement::Measured)
}

/// [`decode`], each frame's room made where `place` holds it.
///
/// # Errors
///
/// As [`decode`].
fn decode_with(data: &[u8], place: &Placement) -> Result<Decoded, String> {
    let mut decoded = Decoded::default();
    let mut pos = 0usize;
    loop {
        let Some(magic) = u32_le(data, pos) else {
            if decoded.frames.is_empty() && decoded.skipped == 0 {
                return Err("no Zstandard frame at byte 0".to_string());
            }
            break;
        };
        if magic & 0xFFFF_FFF0 == SKIPPABLE {
            let Some(size) = u32_le(data, pos + 4) else {
                return Err(format!("a skippable frame cut short at byte {pos}"));
            };
            let end = pos + 8 + size as usize;
            if end > data.len() {
                return Err(format!("a skippable frame of {size} bytes at byte {pos}, past the end of the data"));
            }
            decoded.out.advance(0, (end - pos) * 8);
            pos = end;
            decoded.skipped += 1;
            continue;
        }
        if magic != MAGIC {
            if decoded.frames.is_empty() && decoded.skipped == 0 {
                return Err("no Zstandard frame at byte 0".to_string());
            }
            break;
        }
        let frame_at = pos;
        let ordinal = decoded.frames.len() + 1;
        let FrameHeader { end: mut p, window, content_size, checksum, block_max } = frame_header(data, frame_at, ordinal)?;
        decoded.out.advance(0, (p - frame_at) * 8);
        // A block takes four bytes at the least and makes no more than the
        // frame's largest, so the input past the header bounds the size
        // believed.
        let most = (data.len() - p).div_ceil(4).saturating_mul(block_max);
        frame_room(&mut decoded.out.bytes, place, content_size, most, data.len() - frame_at)
            .map_err(|why| format!("frame {ordinal} at byte {frame_at}: {why}"))?;
        let mut state = FrameState::new(decoded.out.bytes.len(), window);
        let mut blocks = 0usize;
        loop {
            let Some(header) = data.get(p..p + 3) else {
                return Err(format!("frame {ordinal} is cut short at byte {p}, before a block header"));
            };
            let word = u32::from(header[0]) | (u32::from(header[1]) << 8) | (u32::from(header[2]) << 16);
            let last = word & 1 == 1;
            let kind = (word >> 1) & 3;
            let size = (word >> 3) as usize;
            let content_len = match kind {
                1 => 1,
                3 => return Err(format!("block {} of frame {ordinal} at byte {p} is of the reserved type", blocks + 1)),
                _ => size,
            };
            let Some(content) = data.get(p + 3..p + 3 + content_len) else {
                return Err(format!("block {} of frame {ordinal} at byte {p} is cut short", blocks + 1));
            };
            let before = decoded.out.bytes.len();
            match kind {
                0 => {
                    if size > block_max {
                        return Err(format!("block {} of frame {ordinal} holds {size} bytes where the frame's largest is {block_max}", blocks + 1));
                    }
                    decoded.out.bytes.extend_from_slice(content);
                }
                1 => {
                    if size > block_max {
                        return Err(format!("block {} of frame {ordinal} makes {size} bytes where the frame's largest is {block_max}", blocks + 1));
                    }
                    decoded.out.bytes.extend(std::iter::repeat_n(content[0], size));
                }
                2 => {
                    compressed_block(content, &mut state, &mut decoded.out.bytes, block_max)
                        .map_err(|why| format!("block {} of frame {ordinal} at byte {p}: {why}", blocks + 1))?;
                }
                _ => return Err(format!("block {} of frame {ordinal} at byte {p} is of the reserved type", blocks + 1)),
            }
            let taken = 3 + content.len();
            decoded.out.advance(decoded.out.bytes.len() - before, taken * 8);
            p += taken;
            blocks += 1;
            if last {
                break;
            }
        }
        let made = decoded.out.bytes.len() - state.start;
        if let Some(stated) = content_size
            && stated != made as u64
        {
            return Err(format!("frame {ordinal} states {stated} bytes of content and makes {made}"));
        }
        if checksum {
            let Some(stored) = u32_le(data, p) else {
                return Err(format!("frame {ordinal} is cut short at byte {p}, before its checksum"));
            };
            if stored != xxh64(&decoded.out.bytes[state.start..]) as u32 {
                return Err(format!("frame {ordinal}'s checksum is not what its bytes give"));
            }
            decoded.out.advance(0, 32);
            p += 4;
        }
        decoded.frames.push(Frame { at: frame_at, len: p - frame_at, made, blocks, window, checksum });
        pos = p;
    }
    decoded.out.consumed = pos;
    decoded.out.bytes.trim();
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes_of(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex")).collect()
    }

    const TEXT: &[u8] = b"hello hello hello hello, the quick brown fox jumps over the lazy dog; the quick brown fox jumps over the lazy dog.";
    /// The text at level 3 with its content size, as the zstandard package
    /// writes it.
    const PLAIN: &str = "28b52ffd2072ed0100040368656c6c6f202c2074686520717569636b2062726f776e20666f78206a756d7073206f7665726c617a7920646f673b2e030041650e84125ee65204";
    /// The same with a checksum.
    const CHECKSUM: &str = "28b52ffd2472ed0100040368656c6c6f202c2074686520717569636b2062726f776e20666f78206a756d7073206f7665726c617a7920646f673b2e030041650e84125ee6520420614038";
    /// The same with no content size and a window descriptor.
    const NO_SIZE: &str = "28b52ffd0400ed0100040368656c6c6f202c2074686520717569636b2062726f776e20666f78206a756d7073206f7665726c617a7920646f673b2e030041650e84125ee6520420614038";
    /// Five thousand zero bytes at level 19.
    const ZEROS: &str = "28b52ffd6088124500000800010084d30321";
    /// Seventy letters a and one b at level 1: literals of one repeated byte.
    const RLE: &str = "28b52ffd20474d000018616162010081022c";
    /// No bytes.
    const EMPTY: &str = "28b52ffd2000010000";
    /// The text forty times at level 19 with a checksum: a block with given
    /// tables and repeat offsets.
    const BIG: &str = "28b52ffd64d0100d0200040368656c6c6f202c2074686520717569636b2062726f776e20666f78206a756d7073206f7665726c617a7920646f673b2e04005b51875e049539104a78994b118b31a8a8";

    #[test]
    fn xxh64_matches_the_published_values() {
        assert_eq!(xxh64(b""), 0xEF46_DB37_51D8_E999);
        assert_eq!(xxh64(b"a"), 0xD24E_C4F1_A98C_6E5B);
        assert_eq!(xxh64(b"abc"), 0x44BC_2CF5_AD77_0999);
    }

    #[test]
    fn the_predefined_tables_match_the_rfcs_appendix() {
        let ll = Fse::from_distribution(&LL_DEFAULT, 6).expect("builds");
        assert_eq!((ll.symbols[0], ll.bits[0], ll.base[0]), (0, 4, 0));
        assert_eq!((ll.symbols[1], ll.bits[1], ll.base[1]), (0, 4, 16));
        assert_eq!((ll.symbols[2], ll.bits[2], ll.base[2]), (1, 5, 32));
        assert_eq!((ll.symbols[22], ll.bits[22], ll.base[22]), (0, 4, 32));
        assert_eq!((ll.symbols[63], ll.bits[63], ll.base[63]), (32, 6, 0));
        let ml = Fse::from_distribution(&ML_DEFAULT, 6).expect("builds");
        assert_eq!((ml.symbols[0], ml.bits[0], ml.base[0]), (0, 6, 0));
        assert_eq!((ml.symbols[44], ml.bits[44], ml.base[44]), (1, 4, 48));
        assert_eq!((ml.symbols[63], ml.bits[63], ml.base[63]), (46, 6, 0));
        let of = Fse::from_distribution(&OF_DEFAULT, 5).expect("builds");
        assert_eq!((of.symbols[0], of.bits[0], of.base[0]), (0, 5, 0));
        assert_eq!((of.symbols[15], of.bits[15], of.base[15]), (7, 4, 16));
        assert_eq!((of.symbols[31], of.bits[31], of.base[31]), (24, 5, 0));
    }

    /// Each predefined code, built when the crate is compiled, is the code
    /// its distribution builds where a block describes it: the accuracy log,
    /// every step, and the code a block is given.
    #[test]
    fn the_predefined_codes_are_what_their_distributions_build() {
        let all: [(&Predefined, &[i16], u32, Field); 3] =
            [(&LL_CODE, &LL_DEFAULT[..], 6, Field::LiteralsLength), (&ML_CODE, &ML_DEFAULT[..], 6, Field::MatchLength), (&OF_CODE, &OF_DEFAULT[..], 5, Field::Offset)];
        for (fixed, probs, log, field) in all {
            let table = Fse::from_distribution(probs, log).expect("a predefined table builds");
            let built = Code::from_table(&table, field).expect("a predefined table holds the field's own codes");
            assert_eq!(fixed.log, built.log, "{field:?}: the accuracy log");
            assert_eq!(fixed.steps[..], built.steps[..], "{field:?}: the steps");
            let given = fixed.code();
            assert_eq!((given.log, &given.steps[..]), (built.log, &built.steps[..]), "{field:?}: the code a block is given");
        }
    }

    /// The three fields, each with its greatest accuracy log and how many
    /// codes it has.
    const FIELDS: [(Field, u32, usize); 3] = [(Field::LiteralsLength, 9, 36), (Field::Offset, 8, 32), (Field::MatchLength, 9, 53)];

    /// A distribution over `1 << log` states for a field of `symbols` codes,
    /// picked by `seed`: up to three codes with a probability under one, some
    /// codes with none, and the rest sharing the states left.
    fn a_distribution(log: u32, symbols: usize, seed: u32) -> Vec<i16> {
        let size = 1usize << log;
        let mut roll = seed.wrapping_mul(2_654_435_761).wrapping_add(log);
        let mut next = move || {
            roll = roll.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (roll >> 16) as usize
        };
        let low = next() % 4;
        let shared = 1 + next() % (symbols - low).min(size - low);
        let first = next() % symbols;
        let mut probs = vec![0i16; symbols];
        for k in 0..low {
            probs[(first + shared + k) % symbols] = -1;
        }
        for k in 0..shared {
            probs[(first + k) % symbols] = 1;
        }
        for _ in 0..size - low - shared {
            probs[(first + next() % shared) % symbols] += 1;
        }
        probs
    }

    /// A code built in one step is what the two steps give, the table of
    /// `Fse::from_distribution` and then each state's symbol as the field
    /// codes it: for forty generated distributions at every accuracy log of
    /// each field, every record of the code, and no record past the code's
    /// own is written.
    #[test]
    fn a_code_built_in_one_step_is_what_the_two_steps_give() {
        let mark = Step { base: 7, next: 7, extra: 7, bits: 7 };
        let mut built = 0;
        for (field, max_log, symbols) in FIELDS {
            for log in 5..=max_log {
                for seed in 0..40 {
                    let probs = a_distribution(log, symbols, seed);
                    let size = 1usize << log;
                    let mut steps = [mark; STATES];
                    match fill(&probs, log, field, &mut steps) {
                        Ok(()) => {}
                        Err(why) => panic!("{field:?}, log {log}, seed {seed}: {why:?} for {probs:?}"),
                    }
                    let table = Fse::from_distribution(&probs, log).expect("the distribution gives a table");
                    let two = Code::from_table(&table, field).expect("a code of the field");
                    assert_eq!(steps[..size], two.steps[..size], "{field:?}, log {log}, seed {seed}: {probs:?}");
                    assert!(steps[size..].iter().all(|step| *step == mark), "{field:?}, log {log}, seed {seed}: a record past the code's own was written");
                    built += 1;
                }
            }
        }
        assert_eq!(built, 560, "forty distributions at each of fourteen accuracy logs");
    }

    /// A distribution the one-step builder cannot build is refused with the
    /// words and in the order the two steps refuse it: more symbols under
    /// one than states, probabilities that do not fill the table, and a
    /// symbol that is no code of the field.
    #[test]
    fn a_distribution_that_gives_no_code_is_refused_as_the_two_steps_refuse_it() {
        let cases: [(&[i16], u32, Field); 4] = [
            (&[-1; 33], 5, Field::Offset),
            (&[1, 1, 1], 5, Field::Offset),
            (&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 32], 5, Field::Offset),
            (&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 32], 5, Field::LiteralsLength),
        ];
        for (probs, log, field) in cases {
            let mut steps = [Step::default(); STATES];
            let one = match fill(probs, log, field, &mut steps) {
                Ok(()) => panic!("{field:?}: {probs:?} gave a code"),
                Err(why) => why.said(field),
            };
            let two = match Fse::from_distribution(probs, log) {
                Ok(table) => match Code::from_table(&table, field) {
                    Ok(_) => panic!("{field:?}: {probs:?} gave a code in two steps"),
                    Err(why) => why,
                },
                Err(why) => why,
            };
            assert_eq!(one, two, "{field:?}: {probs:?}");
        }
    }

    /// A tree's weights are summed without a wrap: two weights of 32, whose
    /// shares sum past 32 bits, one weight of 32, whose tree is over twelve
    /// bits, and a weight over 32 are each refused by name, the first weight
    /// over 32 where there are several. Generated weights are refused, or
    /// give a tree, as a sum in 128 bits says.
    #[test]
    fn huffman_weights_past_a_32_bit_sum_are_refused_by_name() {
        let refused = |weights: &[u8]| Huffman::from_weights(weights.to_vec()).expect_err("the weights are refused");
        assert_eq!(refused(&[32, 32, 1, 1]), "a Huffman tree whose weights do not complete to a power of two");
        assert_eq!(refused(&[32]), "a Huffman tree of 32 bits, over 12");
        assert_eq!(refused(&[33, 1]), "a Huffman weight of 33, over 12");
        assert_eq!(refused(&[255]), "a Huffman weight of 255, over 12");
        assert_eq!(refused(&[1, 200, 33]), "a Huffman weight of 200, over 12");
        assert_eq!(refused(&[64, 64, 1]), "a Huffman weight of 64, over 12");
        assert_eq!(refused(&[13]), "a Huffman tree of 13 bits, over 12");
        assert_eq!(refused(&[12, 12, 12]), "a Huffman tree of 13 bits, over 12");
        let mut roll = 1u32;
        let mut next = move || {
            roll = roll.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (roll >> 16) as usize
        };
        let mut trees = 0;
        for _ in 0..4000 {
            let len = 1 + next() % 12;
            // Mostly weights a tree may have, now and then one past them.
            let weights: Vec<u8> = (0..len).map(|_| if next() % 8 == 0 { (next() % 40) as u8 } else { (next() % 14) as u8 }).collect();
            let total: u128 = weights.iter().map(|&w| if w > 0 { 1u128 << (w - 1) } else { 0 }).sum();
            let said = match (weights.iter().copied().find(|&w| w > 32), total) {
                (Some(w), _) => Some(format!("a Huffman weight of {w}, over 12")),
                (None, 0) => Some("a Huffman tree with no weight".to_string()),
                (None, total) => {
                    let max_bits = 128 - total.leading_zeros();
                    if !((1u128 << max_bits) - total).is_power_of_two() {
                        Some("a Huffman tree whose weights do not complete to a power of two".to_string())
                    } else if max_bits > 12 {
                        Some(format!("a Huffman tree of {max_bits} bits, over 12"))
                    } else {
                        None
                    }
                }
            };
            match (Huffman::from_weights(weights.clone()), said) {
                (Ok(_), None) => trees += 1,
                (Err(why), Some(said)) => assert_eq!(why, said, "{weights:?}"),
                (Ok(_), Some(said)) => panic!("{weights:?} give a tree where they are refused: {said}"),
                (Err(why), None) => panic!("{weights:?} are refused where they give a tree: {why}"),
            }
        }
        assert!(trees >= 100, "{trees} of the generated weights give a tree");
    }

    /// The reader gives the same bits whichever way it refills. Streams of 1
    /// to 24 bytes, the end mark at each bit of the last byte, are read to
    /// their ends and past them: a bit at a time through `read`, which loads
    /// eight bytes at once, and through `peek` and `skip`, which load a byte
    /// at a time; then in mixed widths through `read` and `read_padded`.
    /// Every value is held to the bits counted from the bytes here.
    #[test]
    fn a_reader_gives_the_same_bits_whichever_way_it_refills() {
        for len in 1..=24usize {
            for mark in 0..8u32 {
                let mut bytes: Vec<u8> = (0..len).map(|i| ((i as u32 * 8 + mark + 1).wrapping_mul(2_654_435_761) >> 13) as u8).collect();
                // The last byte's highest set bit, the end mark, at bit `mark`.
                bytes[len - 1] = (bytes[len - 1] | 0x80) >> (7 - mark);
                // The bits in reading order: those under the end mark, high
                // bit first, then each byte before it, high bit first.
                let mut expected: Vec<u64> = (0..mark).rev().map(|k| u64::from(bytes[len - 1] >> k) & 1).collect();
                for &b in bytes[..len - 1].iter().rev() {
                    expected.extend((0..8).rev().map(|k| u64::from(b >> k) & 1));
                }
                let name = format!("{len} bytes, the end mark at bit {mark}");
                let mut by_read = Backward::new(&bytes, "a stream").expect("opens");
                let mut by_peek = Backward::new(&bytes, "a stream").expect("opens");
                for (i, &bit) in expected.iter().enumerate() {
                    assert_eq!(by_read.read(1), Some(bit), "{name}: bit {i} through read");
                    assert_eq!(by_peek.peek(1), bit, "{name}: bit {i} through peek");
                    assert!(by_peek.skip(1), "{name}: bit {i} skipped");
                }
                assert_eq!(by_read.read(1), None, "{name}: a read past the end");
                assert!(by_read.finished(), "{name}: read to the end");
                assert_eq!(by_peek.peek(1), 0, "{name}: a peek past the end");
                assert!(!by_peek.skip(1) && by_peek.finished(), "{name}: peeked to the end");
                for widths in [[1u32, 7, 13, 31], [9, 9, 8, 5], [31, 26, 3, 16], [57, 1, 2, 3]] {
                    let mut by_read = Backward::new(&bytes, "a stream").expect("opens");
                    let mut padded = Backward::new(&bytes, "a stream").expect("opens");
                    let mut at = 0usize;
                    for &n in widths.iter().cycle() {
                        let width = n as usize;
                        let left = &expected[at..];
                        let value = left.iter().take(width).fold(0u64, |v, &bit| (v << 1) | bit);
                        if left.len() < width {
                            assert_eq!(by_read.read(n), None, "{name}: {n} bits where {} are left", left.len());
                            assert_eq!(padded.read_padded(n), (value << (width - left.len()), true), "{name}: {n} bits padded from {}", left.len());
                            break;
                        }
                        assert_eq!(by_read.read(n), Some(value), "{name}: {n} bits from bit {at}");
                        assert_eq!(padded.read_padded(n), (value, false), "{name}: {n} bits from bit {at}, padded");
                        at += width;
                    }
                }
            }
        }
    }


    /// Every Zstandard file the corpus holds, zstd's golden files among them,
    /// and every variant the oracle writes, decodes to what the zstandard
    /// package gives, or is refused where it is.
    #[test]
    fn every_corpus_zstd_decodes_as_the_oracle_decodes_it() {
        let mut checked = 0;
        for source in ["zstd", "zstd-written", "file-type"] {
            for dump in crate::oracle::dumps_of(source, |format| format == "zstd") {
                let data = dump.data();
                let name = format!("{source}/{}", dump.name);
                match decode(&data) {
                    Ok(decoded) => {
                        let Some((n, sha)) = &dump.bytes else {
                            panic!("{name}: read to {} bytes where the oracle refuses it: {:?}", decoded.out.bytes.len(), dump.error);
                        };
                        assert_eq!((decoded.out.bytes.len(), &crate::oracle::sha256_hex(&decoded.out.bytes)), (*n, sha), "{name}");
                        assert_eq!((decoded.frames.len(), decoded.out.consumed), (dump.streams, data.len() - dump.trailing), "{name}: the frames and the bytes read");
                    }
                    Err(why) => assert!(dump.bytes.is_none(), "{name}: {why}"),
                }
                checked += 1;
            }
        }
        assert!(checked >= 28, "{checked} files checked");
    }

    #[test]
    fn frames_decode_and_every_check_is_held() {
        for (hex, want, name) in [
            (PLAIN, TEXT.to_vec(), "plain"),
            (CHECKSUM, TEXT.to_vec(), "checksum"),
            (NO_SIZE, TEXT.to_vec(), "no size"),
            (ZEROS, vec![0u8; 5000], "zeros"),
            (RLE, [vec![b'a'; 70], vec![b'b']].concat(), "rle"),
            (EMPTY, Vec::new(), "empty"),
            (BIG, TEXT.repeat(40), "big"),
        ] {
            let coded = bytes_of(hex);
            let decoded = decode(&coded).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(decoded.out.bytes, want, "{name}");
            assert_eq!((decoded.frames.len(), decoded.out.consumed), (1, coded.len()), "{name}");
            assert_eq!(decoded.out.symbols.iter().map(|s| (s >> 16) as usize).sum::<usize>(), coded.len() * 8, "{name}: the bits add up");
        }
        // Two frames with a skippable frame between, then trailing bytes.
        let mut two = bytes_of(PLAIN);
        two.extend_from_slice(&[0x5A, 0x2A, 0x4D, 0x18, 4, 0, 0, 0, 1, 2, 3, 4]);
        two.extend_from_slice(&bytes_of(CHECKSUM));
        two.extend_from_slice(b"after");
        let both = decode(&two).expect("decodes");
        assert_eq!((both.frames.len(), both.skipped, both.out.bytes.len(), both.out.consumed), (2, 1, 2 * TEXT.len(), two.len() - 5));
        assert!(both.frames[1].checksum && !both.frames[0].checksum);
        // A checksum the bytes do not give, a content size they do not make,
        // a dictionary, and the reserved bit.
        let mut bad = bytes_of(CHECKSUM);
        let n = bad.len();
        bad[n - 1] ^= 1;
        assert_eq!(decode(&bad).expect_err("checksum"), "frame 1's checksum is not what its bytes give");
        let mut size = bytes_of(PLAIN);
        size[5] = 0x73;
        assert_eq!(decode(&size).expect_err("size"), "frame 1 states 115 bytes of content and makes 114");
        let mut dict = bytes_of(NO_SIZE);
        dict[4] |= 1;
        dict.insert(6, 7);
        assert_eq!(decode(&dict).expect_err("dictionary"), "frame 1 at byte 0 names dictionary 7, which is not read");
        let mut reserved = bytes_of(PLAIN);
        reserved[4] |= 0x08;
        assert_eq!(decode(&reserved).expect_err("reserved"), "frame 1 at byte 0 has its reserved header bit set");
        assert_eq!(decode(b"plain text").expect_err("magic"), "no Zstandard frame at byte 0");
        assert!(decode(&bytes_of(BIG)[..40]).expect_err("cut").contains("cut short"));
    }

    /// A frame's head reads whatever comes after its first blocks, and does
    /// not read where the magic is before other bytes.
    #[test]
    fn a_head_reads_where_the_first_blocks_do() {
        for hex in [PLAIN, CHECKSUM, NO_SIZE, ZEROS, RLE, EMPTY, BIG] {
            assert!(head_reads(&bytes_of(hex), 512), "{hex}");
        }
        assert!(!head_reads(&bytes_of(BIG)[..40], 512), "a first block cut short");
        let raw = |size: u32| (size << 3).to_le_bytes()[..3].to_vec();
        let long = [bytes_of("28b52ffd0058"), raw(600), vec![7; 600], raw(600), vec![7; 100]].concat();
        assert!(head_reads(&long, 512));
        assert!(!head_reads(&long, 700), "the second block is cut short");
        let code = [0x74, 0x0A, 0x48, 0x8B, 0xC8, 0xE8, 0x11, 0x22, 0x33, 0x44, 0x48, 0x83];
        for after in [&[0; 40][..], b"the magic in a message of a program", &code] {
            assert!(!head_reads(&[&MAGIC.to_le_bytes()[..], after].concat(), 512), "{after:?}");
        }
    }

    /// The bytes of the file `TREX_ZSTD_FIXTURE` names.
    fn fixture() -> Vec<u8> {
        let path = std::env::var("TREX_ZSTD_FIXTURE").expect("TREX_ZSTD_FIXTURE names the file to read");
        std::fs::read(&path).expect("the fixture reads")
    }

    /// The count the variable `name` holds, or `unset` where it is not set.
    fn count_from(name: &str, unset: usize) -> usize {
        match std::env::var(name) {
            Ok(text) => text.parse().expect("the variable holds a count"),
            Err(std::env::VarError::NotPresent) => unset,
            Err(e) => panic!("{name}: {e}"),
        }
    }

    /// A frame's room: a believed size of a step or more makes an empty
    /// buffer reserved space, a smaller one a vector of that room and the
    /// bytes a copy's last step may write; a size past what the input can
    /// make, or none, is given no room ahead; a placement that holds
    /// nothing makes no room; reserved space already there is left as it is.
    #[test]
    fn a_frame_is_given_the_holder_s_room_where_its_size_is_believed() {
        let measured = Placement::Measured;
        let mut big = Buffer::new();
        frame_room(&mut big, &measured, Some(2 << 20), 4 << 20, 1 << 20).expect("a room of two megabytes");
        assert!(big.is_reserved(), "a believed size of a step or more is reserved space");
        assert!(big.is_empty(), "the room holds no bytes yet");
        let mut small = Buffer::new();
        frame_room(&mut small, &measured, Some(1000), 4 << 20, 1000).expect("a room of a thousand bytes");
        assert!(!small.is_reserved(), "a room under a step is a vector");
        assert!(small.capacity() >= 1000 + OVERRUN, "the vector holds the size and a step's overrun: {}", small.capacity());
        let mut past = Buffer::new();
        frame_room(&mut past, &measured, Some(1 << 20), 4096, 10).expect("no room ahead");
        assert!(past.capacity() == 0 && !past.is_reserved(), "a size past what the input makes is given no room ahead: {}", past.capacity());
        let mut unstated = Buffer::new();
        frame_room(&mut unstated, &measured, None, 4096, 10).expect("no room ahead");
        assert!(unstated.capacity() == 0 && !unstated.is_reserved(), "no size is given no room ahead: {}", unstated.capacity());
        let mut none = Buffer::new();
        frame_room(&mut none, &Placement::Spill(std::path::PathBuf::new()), Some(1000), 4 << 20, 1000).expect("no room");
        assert_eq!(none.capacity(), 0, "a placement that holds nothing makes no room");
        let mut later = Buffer::new();
        later.extend_from_slice(&[7; 100]);
        let held = later.capacity();
        frame_room(&mut later, &measured, Some(1000), 4 << 20, 1000).expect("a later frame's room");
        assert_eq!(later.capacity(), held, "a buffer that holds an earlier frame's bytes grows as they come");
        let mut capped = Buffer::new();
        frame_room(&mut capped, &measured, Some(16 << 20), 32 << 20, 1000).expect("a room capped by the input");
        assert!(
            !capped.is_reserved() && capped.capacity() == 1000 * ROOM_MULTIPLE,
            "a believed size past the input's bound is a vector of the bound: {}",
            capped.capacity()
        );
        capped.extend_from_slice(&vec![7; 2 << 20]);
        assert!(capped.is_reserved(), "the vector moves into reserved space for the believed size once it outgrows a step");
        let backed = big.capacity();
        frame_room(&mut big, &measured, Some(3 << 20), 4 << 20, 1 << 20).expect("reserved space as it was");
        assert!(big.is_reserved() && big.capacity() == backed, "reserved space is left to be backed as it fills");
    }

    /// The room each way of making it leaves a decode of each file
    /// `TREX_ZSTD_FIXTURE` names, the paths parted by `;`: grown as the bytes
    /// come, as with no room made, and made ahead through the holder; each
    /// with whether it is reserved space. Both decodes make the same bytes.
    #[test]
    #[ignore = "a listing of the room a decode ends with, over fixtures named by TREX_ZSTD_FIXTURE"]
    fn the_room_a_decode_ends_with() {
        let paths = std::env::var("TREX_ZSTD_FIXTURE").expect("TREX_ZSTD_FIXTURE names the files to read");
        for path in paths.split(';') {
            let data = std::fs::read(path).expect("the fixture reads");
            let grown = decode_with(&data, &Placement::Spill(std::path::PathBuf::new())).expect("the fixture decodes with no room made");
            let held = decode(&data).expect("the fixture decodes in the holder's room");
            assert_eq!(grown.out.bytes.as_slice(), held.out.bytes.as_slice(), "{path}: both ways make the same bytes");
            println!(
                "{path}\tbytes made {}\tgrown as they come: room {}, reserved {}\tmade ahead in the holder: room {}, reserved {}",
                held.out.bytes.len(),
                grown.out.bytes.capacity(),
                grown.out.bytes.is_reserved(),
                held.out.bytes.capacity(),
                held.out.bytes.is_reserved()
            );
        }
    }

    /// The content of each compressed block of `data`, frame by frame, the
    /// frames being the ones `decode` read from it.
    fn compressed_blocks<'a>(data: &'a [u8], frames: &[Frame]) -> Vec<Vec<&'a [u8]>> {
        frames
            .iter()
            .map(|frame| {
                let descriptor = data[frame.at + 4];
                let single_segment = descriptor & 0x20 != 0;
                let did_size = [0usize, 1, 2, 4][usize::from(descriptor & 3)];
                let fcs_size = match descriptor >> 6 {
                    0 => usize::from(single_segment),
                    1 => 2,
                    2 => 4,
                    _ => 8,
                };
                let mut p = frame.at + 5 + usize::from(!single_segment) + did_size + fcs_size;
                let mut contents = Vec::new();
                for _ in 0..frame.blocks {
                    let word = u32::from(data[p]) | (u32::from(data[p + 1]) << 8) | (u32::from(data[p + 2]) << 16);
                    let (kind, size) = ((word >> 1) & 3, (word >> 3) as usize);
                    let len = if kind == 1 { 1 } else { size };
                    if kind == 2 {
                        contents.push(&data[p + 3..p + 3 + len]);
                    }
                    p += 3 + len;
                }
                assert_eq!(p + if frame.checksum { 4 } else { 0 }, frame.at + frame.len, "the blocks end where the frame ends");
                contents
            })
            .collect()
    }

    /// One round of where a Zstandard decode spends its time over the file
    /// `TREX_ZSTD_FIXTURE` names, for a runner that calls it once a round and
    /// reads the box's load around each call: the whole decode (every frame's
    /// blocks and its checksum), the literals of every compressed block
    /// decoded alone, the checksum of the bytes made, and a copy of those
    /// bytes as the control, in an order the round `TREX_ROUND` names
    /// rotates. Each arm prints its milliseconds. With `TREX_PROFILE_ARM`
    /// naming an arm, that arm alone runs `TREX_PROFILE_TIMES` times (20 when
    /// unset), for a profiler to sample.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_ZSTD_FIXTURE and TREX_ROUND"]
    fn where_a_decode_spends_its_time() {
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let profile = match std::env::var("TREX_PROFILE_ARM") {
            Ok(label) => Some(label),
            Err(std::env::VarError::NotPresent) => None,
            Err(e) => panic!("TREX_PROFILE_ARM: {e}"),
        };
        let times = count_from("TREX_PROFILE_TIMES", 20);
        let data = fixture();
        let made = decode(&data).expect("decodes");
        assert!(decode(&data).expect("decodes a second time") == made, "two decodes of the fixture agree");
        let blocks = compressed_blocks(&data, &made.frames);
        // The literals of every compressed block, each frame's blocks sharing
        // the Huffman tree a block of the frame repeats; how many bytes.
        let all_literals = || {
            let mut bytes = 0usize;
            for (frame, contents) in made.frames.iter().zip(&blocks) {
                let mut state = FrameState::new(0, frame.window);
                for content in contents {
                    let (block, _) = literals(content, &mut state.huffman, &mut state.scratch).expect("the literals decode");
                    bytes += std::hint::black_box(block).len();
                }
            }
            bytes
        };
        println!(
            "fixture: {} bytes make {} in {} frames and {} blocks, {} of them compressed, holding {} bytes of literals",
            data.len(),
            made.out.bytes.len(),
            made.frames.len(),
            made.frames.iter().map(|f| f.blocks).sum::<usize>(),
            blocks.iter().map(Vec::len).sum::<usize>(),
            all_literals()
        );
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 4] = [
            ("decode", Box::new(|| drop(std::hint::black_box(decode(&data).expect("decodes"))))),
            ("literals", Box::new(|| {
                std::hint::black_box(all_literals());
            })),
            ("checksum", Box::new(|| {
                std::hint::black_box(xxh64(&made.out.bytes));
            })),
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

    /// What `decode` gives for the file `TREX_ZSTD_FIXTURE` names cut short,
    /// and for the whole file with one bit changed, a line each: the count and
    /// the SHA-256 of the bytes made, or the error. The cuts are at every
    /// length under 64, at each of the last 16, and at `TREX_ZSTD_CUTS`
    /// lengths spread evenly between (64 when unset); the changes are at the
    /// same places. The listings of two builds are compared line by line.
    #[test]
    #[ignore = "a listing of what cut and changed streams decode to, over a fixture named by TREX_ZSTD_FIXTURE"]
    fn what_a_cut_or_changed_stream_decodes_to() {
        let data = fixture();
        let spread = count_from("TREX_ZSTD_CUTS", 64);
        let mut places: Vec<usize> = (0..data.len().min(64)).collect();
        places.extend((1..=spread).map(|k| (data.len() as u128 * k as u128 / (spread as u128 + 1)) as usize));
        places.extend(data.len().saturating_sub(16)..data.len());
        places.sort_unstable();
        places.dedup();
        let line = |what: &str, at: usize, read: Result<Decoded, String>| match read {
            Ok(decoded) => println!(
                "{what}\t{at}\tmade {} bytes {} in {} frames from {} bytes",
                decoded.out.bytes.len(),
                crate::oracle::sha256_hex(&decoded.out.bytes),
                decoded.frames.len(),
                decoded.out.consumed
            ),
            Err(why) => println!("{what}\t{at}\trefused: {why}"),
        };
        for &at in &places {
            line("cut", at, decode(&data[..at]));
        }
        let mut changed = data.clone();
        for &at in &places {
            let bit = 1u8 << (at % 8);
            changed[at] ^= bit;
            line("changed", at, decode(&changed));
            changed[at] ^= bit;
        }
    }
}
