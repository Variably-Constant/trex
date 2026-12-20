//! The LZW decoders of GIF, TIFF and compress: codes read from a stream of
//! bytes, from the low bit of each byte up as GIF packs them or from the high
//! bit down as TIFF does, a table of strings cleared by a clear code and grown
//! by one entry a code until twelve bits, the width of a code growing one
//! entry earlier under TIFF's early change; and compress's codes of nine to
//! sixteen bits, padded to groups of eight as compress writes them, each
//! string copied from the bytes made before it. Each code is recorded with
//! the bits it took and the bytes it made, for a lens that maps the bytes back.
//! The bytes are made in a [`Buffer`] through a `Writer`, and memory the
//! system refuses them is a [`ReadError::Refused`].

use crate::ahead::{OVERRUN, Writer};
use crate::spill::{Buffer, ReadError};

/// How many codes a GIF or TIFF table holds at most: twelve bits of code.
pub const CODES: usize = 4096;

/// Which end of each byte the codes are packed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// GIF: the first code in the low bits of the first byte.
    LowFirst,
    /// TIFF: the first code in the high bits of the first byte.
    HighFirst,
}

/// The bytes a stream's codes make, and how each code traces back: an entry
/// a code, the bits it took in the high sixteen bits and the bytes it made in
/// the low; and how many bits of the data the codes took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub bytes: Buffer,
    pub codes: Vec<u32>,
    pub bits: usize,
}

/// The `wanted` bytes the codes in `data` make, under `min_code_size` (the
/// literals are the codes under `1 << min_code_size`), read in `order`, the
/// code width growing when the table reaches `1 << width` entries, or one
/// entry earlier under `early_change`. A clear code starts the table over;
/// the end code is not read where the bytes are complete before it.
///
/// # Errors
///
/// [`ReadError::Refused`] where the system refuses memory for the bytes or
/// the entries. [`ReadError::Invalid`] where the data ends before the bytes
/// are complete, the end code comes before they are, a code is one the table
/// does not have, or a code right after a clear is not a literal.
pub fn decode(
    data: &[u8],
    min_code_size: u8,
    wanted: usize,
    order: Order,
    early_change: bool,
) -> Result<Decoded, ReadError> {
    // The bytes are made in room ahead for the `wanted` ones and what a
    // copy's last step writes past them, as far as the rule gives for the
    // data's bytes, since the count wanted comes from a header whatever the
    // codes make. Past that room the writer makes more as the codes need it.
    // Room of a step or more is address space reserved for the count wanted
    // and backed as it is written, so the bytes never move; a smaller room
    // is a vector that moves there when it would grow to a step.
    let stated = wanted.saturating_add(OVERRUN);
    let ahead = crate::spill::room_ahead(stated, data.len());
    #[cfg(test)]
    {
        LARGEST_ROOM.set(LARGEST_ROOM.get().max(ahead));
    }
    let mut bytes = if ahead >= crate::spill::REGION_STEP
        && let Some(reserved) = Buffer::reserved(stated)
    {
        reserved
    } else {
        Buffer::new()
    };
    bytes.try_reserve_exact(ahead)?;
    bytes.move_at_a_step(stated);
    let mut codes = Vec::new();
    let bits = codes_into(data, min_code_size, wanted, order, early_change, &mut bytes, &mut codes)?;
    Ok(Decoded { bytes, codes, bits })
}

/// The codes of [`decode`], their bytes appended to `bytes` and their
/// entries to `codes`; how many bits of `data` they took.
fn codes_into(
    data: &[u8],
    min_code_size: u8,
    wanted: usize,
    order: Order,
    early_change: bool,
    bytes: &mut Buffer,
    codes: &mut Vec<u32>,
) -> Result<usize, ReadError> {
    let min = usize::from(min_code_size);
    let clear = 1usize << min;
    let end = clear + 1;
    let mut width = min + 1;
    // The next code to be given a string, and where each code's string is
    // among the bytes made: a start counted from `base`, the place of the
    // first string after the last clear, and a length. A code's string is
    // the string of the code read before it was given one and a byte more,
    // and those are together in the bytes made, so a string is copied from
    // there.
    let mut next = clear + 2;
    let mut spans = [Span { start: 0, length: 0 }; CODES];
    let mut base = 0usize;
    let mut out = Writer::new(bytes);
    let mut entries = Writer::new(codes);
    let (mut acc, mut have, mut pos, mut bits) = (0u64, 0usize, 0usize, 0usize);
    // Where the string the code before made starts, and its length; none
    // right after a clear.
    let mut last: Option<(usize, usize)> = None;
    let early = usize::from(early_change);
    while out.len() < wanted {
        while have < width {
            let Some(&byte) = data.get(pos) else {
                return Err(ReadError::Invalid(format!(
                    "the data ends after {} of {wanted} bytes",
                    out.len()
                )));
            };
            match order {
                Order::LowFirst => acc |= u64::from(byte) << have,
                Order::HighFirst => acc = (acc << 8) | u64::from(byte),
            }
            have += 8;
            pos += 1;
        }
        let code = match order {
            Order::LowFirst => {
                let code = (acc & ((1u64 << width) - 1)) as usize;
                acc >>= width;
                code
            }
            Order::HighFirst => {
                let code = ((acc >> (have - width)) & ((1u64 << width) - 1)) as usize;
                acc &= (1u64 << (have - width)) - 1;
                code
            }
        };
        have -= width;
        let took = width;
        bits += took;
        let made = if code == clear {
            width = min + 1;
            next = clear + 2;
            last = None;
            0
        } else if code == end {
            return Err(ReadError::Invalid(format!(
                "the end code comes after {} of {wanted} bytes",
                out.len()
            )));
        } else {
            let limit = wanted - out.len();
            let at = out.len();
            // The string's whole length, of which `limit` bytes at most are
            // written.
            let whole = match last {
                None if code < clear => {
                    // The first string after a clear: the spans given from
                    // here on count their starts from it.
                    base = at;
                    out.try_push(code as u8)?;
                    1
                }
                None => {
                    return Err(ReadError::Invalid(format!(
                        "a code of {code} at bit {} right after a clear, where a literal under {clear} is wanted",
                        bits - took
                    )));
                }
                Some(_) if code < clear => {
                    out.try_push(code as u8)?;
                    1
                }
                Some(_) if code < next => {
                    let span = spans[code];
                    let whole = span.length as usize;
                    out.try_copy_back(at - (base + span.start as usize), whole.min(limit))?;
                    whole
                }
                Some((last_at, last_len)) if code == next => {
                    // The code being given a string now: the string the code
                    // before made, which ends where this one starts, and that
                    // string's first byte, which a copy from its start that
                    // runs one byte past it repeats.
                    out.try_copy_back(at - last_at, (last_len + 1).min(limit))?;
                    last_len + 1
                }
                Some(_) => {
                    return Err(ReadError::Invalid(format!(
                        "a code of {code} at bit {} where the table has {next} entries",
                        bits - took
                    )));
                }
            };
            // The next code's string is the one the code before made and the
            // first byte of this one, which are together in the bytes made.
            if let Some((last_at, last_len)) = last
                && next < CODES
            {
                let start = match u32::try_from(last_at - base) {
                    Ok(start) => start,
                    Err(e) => return Err(ReadError::Invalid(format!("a string {} bytes past the first the table holds: {e}", last_at - base))),
                };
                spans[next] = Span { start, length: last_len as u32 + 1 };
                next += 1;
            }
            if next + early == (1 << width) && width < 12 {
                width += 1;
            }
            let made = whole.min(limit);
            last = Some((at, made));
            made
        };
        entries.try_push(((took as u32) << 16) | made as u32)?;
    }
    out.finish();
    entries.finish();
    Ok(bits)
}

#[cfg(test)]
thread_local! {
    /// The bytes of the largest room a decode on this thread made ahead of
    /// the bytes it was asked for, for a test to read.
    static LARGEST_ROOM: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The `width` bits of `data` from bit `pos`, low bit first: sixteen at
/// most, all of them inside the data.
#[inline(always)]
fn code_at(data: &[u8], pos: usize, width: u32) -> usize {
    let rest = &data[pos / 8..];
    let word = match rest.first_chunk::<4>() {
        Some(four) => u32::from_le_bytes(*four),
        // The data's last bytes, fewer than four.
        None => rest.iter().rev().fold(0u32, |word, &byte| (word << 8) | u32::from(byte)),
    };
    ((word >> (pos % 8)) as usize) & ((1 << width) - 1)
}

/// Where a code's string is among the bytes a compress stream has made: how
/// far its first byte is past the table's base, and its length. A code's
/// string is the string of the code read before it was given one and a byte
/// more, and those are together in the bytes made, so a string is copied
/// from there. A table holds 65,280 strings at most, each a byte longer than
/// an earlier one at most, so the strings made while it fills are under 2.2
/// billion bytes together and a start fits 32 bits.
#[derive(Clone, Copy, Debug)]
struct Span {
    start: u32,
    length: u32,
}

/// The bytes the codes of a compress stream make, under compress's rules:
/// codes of nine bits up to `max_bits`, read from the low bit of each byte,
/// the width growing by one when the table outgrows it, with the reading
/// moved to the next group of eight codes, groups counted from the last such
/// move, as compress pads its output there; a stated width of nine grows to
/// ten all the same, as compress wrote it. In `block_mode` a code of 256
/// clears the table and pads the same way, and the first new code is 257,
/// else 256. The codes have no end: they run to the last whole code the data
/// holds, and the bits of a padding that reaches the end are left.
///
/// # Errors
///
/// [`ReadError::Refused`] where the system refuses memory for the bytes or
/// the entries. [`ReadError::Invalid`] for a width outside nine to sixteen, a
/// first code that is not a literal, a code past the table's next entry, or
/// data that ends inside a code.
pub fn decode_compress(data: &[u8], max_bits: u32, block_mode: bool) -> Result<Decoded, ReadError> {
    decode_compress_after(data, max_bits, block_mode, Vec::new())
}

/// What [`decode_compress`] gives, with the codes' entries put after the ones
/// `codes` holds, which stay first in what comes back: a caller with entries
/// of its own before the codes' is given one vector and copies none.
///
/// # Errors
///
/// Those of [`decode_compress`].
pub(crate) fn decode_compress_after(data: &[u8], max_bits: u32, block_mode: bool, mut codes: Vec<u32>) -> Result<Decoded, ReadError> {
    let mut from = CompressCodes::start(max_bits, block_mode)?;
    let mut bytes = Buffer::new();
    bytes.try_reserve_exact(data.len().saturating_mul(3))?;
    // A code takes nine bits at least, so the data holds fewer codes than
    // bytes.
    crate::spill::grow(&mut codes, data.len(), true)?;
    compress_codes::<false>(data, max_bits, block_mode, &mut from, &mut bytes, &mut codes, usize::MAX)?;
    Ok(Decoded { bytes, codes, bits: from.pos })
}

/// Where the codes of a compress stream are at the top of [`compress_codes`]'
/// loop, between one code and the next: all the loop carries from code to
/// code, so that codes read to some byte and stopped read on from there as if
/// they had not stopped.
#[derive(Debug)]
pub(crate) struct CompressCodes {
    /// The next code to be given a string.
    next: usize,
    /// The span of each code from 256 on, so there are `next - 256` spans.
    /// In block mode 256 is the clear code, whose span is never read.
    spans: Vec<Span>,
    /// The place among the bytes made that the spans' starts count from.
    base: usize,
    /// The width of the next code, and the code past which it grows.
    width: u32,
    max_code: usize,
    /// The bit of the data the next code starts at, and the bit the groups
    /// of eight codes that a padding fills out are counted from.
    pos: usize,
    mark: usize,
    /// Where the string the code before made starts, and its length; none
    /// before the first code.
    last: Option<(usize, usize)>,
}

impl CompressCodes {
    /// Where a stream's codes are before the first, under `max_bits` and
    /// `block_mode`.
    ///
    /// # Errors
    ///
    /// [`ReadError::Invalid`] for a width outside nine to sixteen.
    fn start(max_bits: u32, block_mode: bool) -> Result<CompressCodes, ReadError> {
        if !(9..=16).contains(&max_bits) {
            return Err(ReadError::Invalid(format!("a largest code width of {max_bits}, outside 9 to 16")));
        }
        let mut spans: Vec<Span> = Vec::new();
        if block_mode {
            spans.push(Span { start: 0, length: 0 });
        }
        Ok(CompressCodes { next: if block_mode { 257 } else { 256 }, spans, base: 0, width: 9, max_code: (1 << 9) - 1, pos: 0, mark: 0, last: None })
    }
}

/// The codes of a compress stream `data` from where `from` says they are,
/// under `max_bits` and `block_mode` as [`decode_compress`] reads them, their
/// bytes appended to `bytes` and their entries to `codes`; `from` is left
/// where they stopped. Where `HEAD` they stop before the first code read once
/// `bytes` holds `want` bytes, else at the end of the data; whether they
/// reached it.
///
/// # Errors
///
/// Those of [`decode_compress`] past the width's check, which `from` passed
/// when it was made.
#[inline(always)]
fn compress_codes<const HEAD: bool>(
    data: &[u8],
    max_bits: u32,
    block_mode: bool,
    from: &mut CompressCodes,
    bytes: &mut Buffer,
    codes: &mut Vec<u32>,
    want: usize,
) -> Result<bool, ReadError> {
    const CLEAR: usize = 256;
    let max_bits = max_bits.max(10);
    let max_max = 1usize << max_bits;
    let limit = |width: u32| if width == max_bits { max_max } else { (1usize << width) - 1 };
    // The loop carries what `from` holds in locals of its own, so they stay
    // in registers, and hands them back where it stops.
    let mut spans = std::mem::take(&mut from.spans);
    let CompressCodes { mut next, mut base, mut width, mut max_code, mut pos, mut mark, mut last, .. } = *from;
    let mut out = Writer::new(bytes);
    let mut entries = Writer::new(codes);
    let total = data.len() * 8;
    let padding = |pos: usize, mark: usize, width: u32| {
        let group = width as usize * 8;
        (group - (pos - mark) % group) % group
    };
    let ended = loop {
        if HEAD && out.len() >= want {
            break false;
        }
        if next > max_code {
            let skip = padding(pos, mark, width);
            if pos + skip >= total {
                break true;
            }
            if skip > 0 {
                entries.try_push((skip as u32) << 16)?;
                pos += skip;
            }
            mark = pos;
            width += 1;
            max_code = limit(width);
        }
        if pos.div_ceil(8) >= data.len() {
            break true;
        }
        if total - pos < width as usize {
            return Err(ReadError::Invalid(format!("the data ends in the middle of a code at bit {pos}")));
        }
        let code = code_at(data, pos, width);
        pos += width as usize;
        let Some((last_at, last_len)) = last else {
            if code >= 256 {
                return Err(ReadError::Invalid(format!("a first code of {code}, where a literal under 256 is wanted")));
            }
            out.try_push(code as u8)?;
            entries.try_push((width << 16) | 1)?;
            last = Some((0, 1));
            continue;
        };
        if block_mode && code == CLEAR {
            // The first string given after a clear is the one the code
            // before made and a byte more, so the spans count from there.
            next = CLEAR;
            spans.clear();
            base = last_at;
            let skip = padding(pos, mark, width);
            if pos + skip > total {
                entries.try_push(((total - pos + width as usize) as u32) << 16)?;
                pos = total;
                break true;
            }
            entries.try_push(((skip + width as usize) as u32) << 16)?;
            pos += skip;
            mark = pos;
            width = 9;
            max_code = limit(width);
            continue;
        }
        if code > next {
            return Err(ReadError::Invalid(format!("a code of {code} at bit {} where the table has {next} entries", pos - width as usize)));
        }
        let at = out.len();
        let made = if code == next {
            // The code being given a string now: the string the code before
            // made, which ends where this one starts, and that string's first
            // byte, which a copy from its start that runs one byte past it
            // repeats.
            out.try_copy_back(at - last_at, last_len + 1)?;
            last_len + 1
        } else if code < 256 {
            out.try_push(code as u8)?;
            1
        } else {
            let span = spans[code - 256];
            out.try_copy_back(at - (base + span.start as usize), span.length as usize)?;
            span.length as usize
        };
        // The next code's string is the one the code before made and the
        // first byte of this one, which are together in the bytes made.
        if next < max_max {
            let start = match u32::try_from(last_at - base) {
                Ok(start) => start,
                Err(e) => return Err(ReadError::Invalid(format!("a string {} bytes past the first the table holds: {e}", last_at - base))),
            };
            spans.push(Span { start, length: last_len as u32 + 1 });
            next += 1;
        }
        entries.try_push((width << 16) | made as u32)?;
        last = Some((at, made));
    };
    out.finish();
    entries.finish();
    *from = CompressCodes { next, spans, base, width, max_code, pos, mark, last };
    Ok(ended)
}

/// The head of a compress stream's codes, as [`decode_compress_head`] reads
/// it: the bytes made, the entries, and where the codes are.
#[derive(Debug)]
pub(crate) struct CompressHead {
    /// The bytes made: as many as the head was asked for and the rest of the
    /// string that made the last of them, or all the codes make where they
    /// make fewer.
    bytes: Buffer,
    /// The entries given before the codes', then the codes'.
    codes: Vec<u32>,
    /// How many entries were given before the codes'.
    before: usize,
    /// Where the codes are after the head.
    from: CompressCodes,
    /// Whether the codes ran to the end of the data inside the head.
    ended: bool,
}

impl CompressHead {
    /// The bytes made.
    pub(crate) fn bytes(&self) -> &[u8] {
        self.bytes.as_slice()
    }

    /// How many entries were given before the codes'.
    pub(crate) fn before(&self) -> usize {
        self.before
    }
}

/// The codes of the compress stream `data` as [`decode_compress_after`] reads
/// them, read until `want` bytes are made and no further: the code that makes
/// the byte at `want` is the last read, whole, with its entry and the string
/// it gives the table. The bytes are made in room for `want` of them, or for
/// what the whole decode gives room where that is less, and a copy's steps;
/// a longer last string grows it.
///
/// # Errors
///
/// Those of [`decode_compress`], of the codes the head reads, naming the same
/// bit.
pub(crate) fn decode_compress_head(data: &[u8], max_bits: u32, block_mode: bool, mut codes: Vec<u32>, want: usize) -> Result<CompressHead, ReadError> {
    let mut from = CompressCodes::start(max_bits, block_mode)?;
    let before = codes.len();
    let mut bytes = Buffer::new();
    bytes.try_reserve_exact(want.min(data.len().saturating_mul(3)).saturating_add(OVERRUN))?;
    let ended = compress_codes::<true>(data, max_bits, block_mode, &mut from, &mut bytes, &mut codes, want)?;
    Ok(CompressHead { bytes, codes, before, from, ended })
}

/// What [`decode_compress_after`] gives for the compress stream `data`, read
/// on from the `head` [`decode_compress_head`] read of it: the head's bytes
/// and entries kept, in the room [`decode_compress_after`] gives them, and the
/// codes after the head read as it reads them. No code is read twice.
///
/// # Errors
///
/// Those of [`decode_compress`], of the codes after the head, naming the same
/// bit.
pub(crate) fn decode_compress_rest(data: &[u8], max_bits: u32, block_mode: bool, head: CompressHead) -> Result<Decoded, ReadError> {
    let CompressHead { bytes: made, mut codes, before, mut from, ended } = head;
    if ended {
        return Ok(Decoded { bytes: made, codes, bits: from.pos });
    }
    let mut bytes = Buffer::new();
    bytes.try_reserve_exact(data.len().saturating_mul(3))?;
    bytes.try_extend_from_slice(made.as_slice())?;
    drop(made);
    // The entries' room is the whole decode's: those given before the
    // codes' and one for each byte of the data.
    let more = (before + data.len()).saturating_sub(codes.len());
    crate::spill::grow(&mut codes, more, true)?;
    compress_codes::<false>(data, max_bits, block_mode, &mut from, &mut bytes, &mut codes, usize::MAX)?;
    Ok(Decoded { bytes, codes, bits: from.pos })
}

#[cfg(test)]
pub(crate) mod build {
    //! An LZW coder for tests, the mirror of the decoder.

    use std::collections::HashMap;

    use super::{CODES, Order};

    /// Codes packed into bytes in `order`.
    struct Writer {
        out: Vec<u8>,
        acc: u64,
        have: usize,
        order: Order,
    }

    impl Writer {
        fn put(&mut self, code: usize, width: usize) {
            match self.order {
                Order::LowFirst => {
                    self.acc |= (code as u64) << self.have;
                    self.have += width;
                    while self.have >= 8 {
                        self.out.push(self.acc as u8);
                        self.acc >>= 8;
                        self.have -= 8;
                    }
                }
                Order::HighFirst => {
                    self.acc = (self.acc << width) | code as u64;
                    self.have += width;
                    while self.have >= 8 {
                        self.out.push((self.acc >> (self.have - 8)) as u8);
                        self.have -= 8;
                        self.acc &= (1u64 << self.have) - 1;
                    }
                }
            }
        }

        fn finish(mut self) -> Vec<u8> {
            if self.have > 0 {
                let byte = match self.order {
                    Order::LowFirst => self.acc as u8,
                    Order::HighFirst => (self.acc << (8 - self.have)) as u8,
                };
                self.out.push(byte);
            }
            self.out
        }
    }

    /// The LZW codes for `bytes` under `min_code_size` in `order`, with the
    /// early change where asked: a clear code first, the end code last, and
    /// the table cleared when it is full.
    pub(crate) fn encode(
        bytes: &[u8],
        min_code_size: u8,
        order: Order,
        early_change: bool,
    ) -> Vec<u8> {
        let min = usize::from(min_code_size);
        let (clear, end) = (1usize << min, (1usize << min) + 1);
        let (mut width, mut next) = (min + 1, clear + 2);
        let early = usize::from(early_change);
        let mut dict: HashMap<(usize, u8), usize> = HashMap::new();
        let mut writer = Writer {
            out: Vec::new(),
            acc: 0,
            have: 0,
            order,
        };
        writer.put(clear, width);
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
            writer.put(c, width);
            if next + early >= CODES {
                writer.put(clear, width);
                dict.clear();
                next = clear + 2;
                width = min + 1;
            } else {
                dict.insert((c, b), next);
                next += 1;
                if next + early > (1 << width) && width < 12 {
                    width += 1;
                }
            }
            current = Some(usize::from(b));
        }
        if let Some(c) = current {
            writer.put(c, width);
        }
        writer.put(end, width);
        writer.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::build::encode;
    use super::*;

    #[test]
    fn bytes_the_system_refuses_memory_for_are_refused_with_words() {
        // Sixteen megabytes of zeros from about fourteen kilobytes of codes:
        // the room made ahead is 256 times the codes, past a step, in address
        // space reserved for the sixteen megabytes. Where the system backs
        // no more than four megabytes of it the decode says what it refused;
        // once the system backs them, the bytes decode.
        let made = vec![0u8; 16 << 20];
        let coded = encode(&made, 8, Order::HighFirst, true);
        let ceiling = crate::spill::Ceiling::at(4 << 20);
        let refused = match decode(&coded, 8, made.len(), Order::HighFirst, true) {
            Ok(decoded) => panic!("{} bytes made past what the system backs", decoded.bytes.len()),
            Err(refused) => refused,
        };
        drop(ceiling);
        assert_eq!(refused.kind(), crate::spill::ReadErrorKind::Memory, "{refused}");
        let words = refused.to_string();
        assert!(words.starts_with("the system refused ") && words.ends_with(" bytes of memory"), "{words}");
        match decode(&coded, 8, made.len(), Order::HighFirst, true) {
            Ok(decoded) => assert!(decoded.bytes == made, "the zeros decode once the system backs them"),
            Err(why) => panic!("{why}"),
        }
    }

    #[test]
    fn codes_stating_more_than_they_make_are_given_room_by_their_bytes() {
        // The four codes of a GIF of 35 bytes that states 65,535 by 65,535
        // pixels, in two bytes: room for the pixels stated would be
        // 4,294,836,225 bytes, and the room made ahead of them is 256 times
        // the two bytes at most.
        LARGEST_ROOM.set(0);
        let data = [0x04, 0x00];
        let refused = match decode(&data, 2, 65_535 * 65_535, Order::LowFirst, false) {
            Ok(made) => panic!("{} bytes made from two bytes of codes", made.bytes.len()),
            Err(refused) => refused,
        };
        assert_eq!(refused, ReadError::Invalid("the data ends after 4 of 4294836225 bytes".to_string()));
        let most = crate::spill::ROOM_MULTIPLE * data.len();
        assert!(LARGEST_ROOM.get() <= most, "{} bytes of room made ahead of two bytes of codes, where {most} is the most", LARGEST_ROOM.get());
    }

    #[test]
    fn a_code_is_the_bits_at_its_place_through_the_last_byte_of_the_data() {
        // Each bit taken from its byte, and a code of every width at every
        // place checked against them.
        let data: Vec<u8> = (0..23u32).map(|i| (i * 89 + 7) as u8).collect();
        let bit = |at: usize| usize::from(data[at / 8] >> (at % 8)) & 1;
        for width in 9..=16u32 {
            for pos in 0..=data.len() * 8 - width as usize {
                let want = (0..width as usize).fold(0usize, |v, i| v | bit(pos + i) << i);
                assert_eq!(code_at(&data, pos, width), want, "{width} bits at bit {pos}");
            }
        }
    }

    #[test]
    fn both_orders_decode_what_the_coder_wrote_through_a_full_table() {
        let bytes: Vec<u8> = (0..30_000u32).map(|i| (i * 7919 % 251) as u8).collect();
        for (order, early) in [
            (Order::LowFirst, false),
            (Order::HighFirst, true),
            (Order::HighFirst, false),
            (Order::LowFirst, true),
        ] {
            let coded = encode(&bytes, 8, order, early);
            let decoded = decode(&coded, 8, bytes.len(), order, early)
                .unwrap_or_else(|e| panic!("{order:?} early {early}: {e}"));
            assert_eq!(decoded.bytes, bytes, "{order:?} early {early}");
            assert_eq!(
                decoded.codes.iter().map(|c| c & 0xFFFF).sum::<u32>(),
                30_000
            );
            assert!(decoded.bits <= coded.len() * 8);
        }
        // A short stream, and the refusals.
        let coded = encode(&[1, 2, 2, 2, 3], 2, Order::LowFirst, false);
        assert_eq!(
            decode(&coded, 2, 5, Order::LowFirst, false)
                .expect("reads")
                .bytes,
            [1, 2, 2, 2, 3]
        );
        assert_eq!(
            decode(&coded, 2, 6, Order::LowFirst, false).expect_err("short"),
            ReadError::Invalid("the end code comes after 5 of 6 bytes".to_string())
        );
        assert_eq!(
            decode(&coded[..1], 2, 5, Order::LowFirst, false).expect_err("cut"),
            ReadError::Invalid("the data ends after 1 of 5 bytes".to_string())
        );
        assert_eq!(
            decode(&[0xFF, 0xFF], 2, 5, Order::LowFirst, false).expect_err("stray"),
            ReadError::Invalid("a code of 7 at bit 0 right after a clear, where a literal under 4 is wanted".to_string())
        );
    }

    /// The decoder as a walk of a table of codes: each code's string kept as
    /// the code before it and its last byte, and written back to front. It is
    /// what [`decode`] has to agree with in bytes, entries and refusals.
    fn table_decode(data: &[u8], min_code_size: u8, wanted: usize, order: Order, early_change: bool) -> Result<Decoded, String> {
        let min = usize::from(min_code_size);
        let clear = 1usize << min;
        let end = clear + 1;
        let mut width = min + 1;
        let (mut prefix, mut suffix, mut first, mut length) = (vec![0u16; CODES], vec![0u8; CODES], vec![0u8; CODES], vec![0u16; CODES]);
        for code in 0..clear {
            suffix[code] = code as u8;
            first[code] = code as u8;
            length[code] = 1;
        }
        let mut next = clear + 2;
        let mut bytes = Vec::with_capacity(wanted);
        let mut codes = Vec::new();
        let (mut acc, mut have, mut pos, mut bits) = (0u64, 0usize, 0usize, 0usize);
        let mut prev: Option<usize> = None;
        let early = usize::from(early_change);
        while bytes.len() < wanted {
            while have < width {
                let Some(&byte) = data.get(pos) else {
                    return Err(format!("the data ends after {} of {wanted} bytes", bytes.len()));
                };
                match order {
                    Order::LowFirst => acc |= u64::from(byte) << have,
                    Order::HighFirst => acc = (acc << 8) | u64::from(byte),
                }
                have += 8;
                pos += 1;
            }
            let code = match order {
                Order::LowFirst => {
                    let code = (acc & ((1u64 << width) - 1)) as usize;
                    acc >>= width;
                    code
                }
                Order::HighFirst => {
                    let code = ((acc >> (have - width)) & ((1u64 << width) - 1)) as usize;
                    acc &= (1u64 << (have - width)) - 1;
                    code
                }
            };
            have -= width;
            let took = width;
            bits += took;
            let made = if code == clear {
                width = min + 1;
                next = clear + 2;
                prev = None;
                0
            } else if code == end {
                return Err(format!("the end code comes after {} of {wanted} bytes", bytes.len()));
            } else {
                let limit = wanted - bytes.len();
                match prev {
                    None if code < clear => {}
                    None => {
                        return Err(format!("a code of {code} at bit {} right after a clear, where a literal under {clear} is wanted", bits - took));
                    }
                    Some(_) if code > next => {
                        return Err(format!("a code of {code} at bit {} where the table has {next} entries", bits - took));
                    }
                    Some(before) => {
                        // The entry the code before is given: its string and
                        // the first byte of this code's, which is its own
                        // first byte where this code is the one being given
                        // a string.
                        let follows = if code == next { first[before] } else { first[code] };
                        if next < CODES {
                            prefix[next] = before as u16;
                            suffix[next] = follows;
                            first[next] = first[before];
                            length[next] = length[before] + 1;
                            next += 1;
                        }
                    }
                }
                let len = usize::from(length[code]);
                let keep = len.min(limit);
                let start = bytes.len();
                bytes.resize(start + keep, 0);
                let mut walked = code;
                for i in (0..len).rev() {
                    if i < keep {
                        bytes[start + i] = suffix[walked];
                    }
                    walked = usize::from(prefix[walked]);
                }
                if next + early == (1 << width) && width < 12 {
                    width += 1;
                }
                prev = Some(code);
                keep
            };
            codes.push(((took as u32) << 16) | made as u32);
        }
        Ok(Decoded { bytes: bytes.into(), codes, bits })
    }

    #[test]
    fn the_copy_from_the_bytes_made_agrees_with_the_walk_of_the_table() {
        // What the coder writes of bytes with runs in them, under every code
        // size, both orders and both changes of width, read whole, read
        // short and read past its end; then the same streams with one bit
        // changed and cut short, which both decoders refuse or read alike.
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut draw = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut compared = 0;
        for min_code_size in 2..=8u8 {
            for (order, early) in [(Order::LowFirst, false), (Order::HighFirst, true), (Order::HighFirst, false), (Order::LowFirst, true)] {
                for size in [1usize, 2, 3, 17, 300, 5_000, 40_000] {
                    let mut bytes = Vec::with_capacity(size);
                    while bytes.len() < size {
                        let value = (draw() % (1u64 << min_code_size)) as u8;
                        let run = if draw() % 3 == 0 { 1 + (draw() % 40) as usize } else { 1 };
                        bytes.extend(std::iter::repeat_n(value, run.min(size - bytes.len())));
                    }
                    let coded = encode(&bytes, min_code_size, order, early);
                    for wanted in [size, (size - 1).max(1), size / 2 + 1, size + 1] {
                        assert_eq!(decode(&coded, min_code_size, wanted, order, early).map_err(String::from), table_decode(&coded, min_code_size, wanted, order, early), "{size} bytes under {min_code_size} bits, {order:?}, early {early}, {wanted} wanted");
                        compared += 1;
                    }
                    for _ in 0..4 {
                        let at = (draw() % coded.len() as u64) as usize;
                        let mut other = coded.clone();
                        other[at] ^= 1 << (draw() % 8);
                        assert_eq!(decode(&other, min_code_size, size, order, early).map_err(String::from), table_decode(&other, min_code_size, size, order, early), "{size} bytes under {min_code_size} bits, {order:?}, early {early}, a bit of byte {at} changed");
                        assert_eq!(decode(&coded[..at], min_code_size, size, order, early).map_err(String::from), table_decode(&coded[..at], min_code_size, size, order, early), "{size} bytes under {min_code_size} bits, {order:?}, early {early}, cut at byte {at}");
                        compared += 2;
                    }
                }
            }
        }
        assert!(compared >= 2_000, "{compared} decodes compared");
    }

    /// What a GIF, a PNG or a TIFF file decodes to.
    #[derive(Debug, PartialEq, Eq)]
    enum Picture {
        Gif(crate::gif::Image),
        Png(crate::png::Image),
        Tiff(crate::tiff::Image),
    }

    impl Picture {
        /// The first image of `file`: a GIF or a PNG where it opens as one,
        /// and a TIFF otherwise.
        fn of(file: &[u8]) -> Result<Picture, String> {
            let read = if crate::gif::is_gif(file) {
                crate::gif::decode(file).map(Picture::Gif)
            } else if crate::png::is_png(file) {
                crate::png::decode(file).map(Picture::Png)
            } else {
                crate::tiff::decode(file).map(Picture::Tiff)
            };
            read.map_err(String::from)
        }

        fn pixels(&self) -> &[u8] {
            match self {
                Picture::Gif(image) => &image.pixels,
                Picture::Png(image) => &image.pixels,
                Picture::Tiff(image) => &image.pixels,
            }
        }

        /// The pixels' count and hash, and the hash of everything the decode
        /// gave, the trace back to the file with it.
        fn made(&self) -> String {
            let (kind, width, height) = match self {
                Picture::Gif(image) => ("gif", u32::from(image.width), u32::from(image.height)),
                Picture::Png(image) => ("png", image.width, image.height),
                Picture::Tiff(image) => ("tiff", image.width, image.height),
            };
            format!(
                "{kind} {width} by {height}\t{} bytes {}\tall {}",
                self.pixels().len(),
                crate::oracle::sha256_hex(self.pixels()),
                crate::oracle::sha256_hex(format!("{self:?}").as_bytes())
            )
        }
    }

    /// One round of where the decode of a GIF, a PNG or a TIFF spends its
    /// time over the file `TREX_IMAGE_FIXTURE` names, for a runner that calls
    /// it once a round and reads the box's load around each call: the decode
    /// of the file, as many times over as make 16 MiB of pixels so a small
    /// image's arm is long enough to time, and as many copies of its pixels
    /// as the control, in an order the round `TREX_ROUND` names rotates. Each
    /// arm prints its milliseconds. In round 0 a line before them gives what
    /// the decode made, which a second decode has to make again. With
    /// `TREX_PROFILE_ARM` naming an arm, that arm alone runs
    /// `TREX_PROFILE_TIMES` times (20 when unset), for a profiler to sample.
    #[test]
    #[ignore = "a timing round over a GIF, PNG or TIFF file named by TREX_IMAGE_FIXTURE and TREX_ROUND"]
    fn where_an_image_decode_spends_its_time() {
        let path = std::env::var("TREX_IMAGE_FIXTURE").expect("TREX_IMAGE_FIXTURE names the file to time");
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
        let file = std::fs::read(&path).expect("the fixture reads");
        let made = Picture::of(&file).expect("the fixture decodes");
        let repeats = ((16 << 20) / made.pixels().len().max(1)).max(1);
        if round == 0 {
            assert_eq!(Picture::of(&file).expect("the fixture decodes"), made, "a second decode makes the same");
            println!("made\t{}\t{repeats} decodes an arm", made.made());
        }
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 2] = [
            ("decode", Box::new(|| {
                for _ in 0..repeats {
                    drop(std::hint::black_box(Picture::of(&file)));
                }
            })),
            ("copy", Box::new(|| {
                for _ in 0..repeats {
                    drop(std::hint::black_box(made.pixels().to_vec()));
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

    /// One round of what the decode of each image in a list takes, for a
    /// runner that calls it once a round. `TREX_IMAGE_FIXTURE` names a file
    /// of paths, one a line, each taken from the list's own folder where it
    /// is not whole. A file that decodes is decoded as many times over as
    /// make 2 MiB of pixels, 512 times at most, and its line gives the
    /// milliseconds under the file's name; the files are taken in an order
    /// the round `TREX_ROUND`
    /// names rotates. In round 0 a line before them counts the files that
    /// decoded and those refused, with a hash of what each made or was
    /// refused with, which two builds that read the files alike agree on.
    #[test]
    #[ignore = "a timing round over the images listed in the file TREX_IMAGE_FIXTURE names, by TREX_ROUND"]
    fn where_a_list_of_images_spends_its_time() {
        let list = std::path::PathBuf::from(std::env::var("TREX_IMAGE_FIXTURE").expect("TREX_IMAGE_FIXTURE names the list of files to time"));
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let text = std::fs::read_to_string(&list).expect("the list reads");
        let paths: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        let folder = list.parent().expect("the list is in a folder");
        // What each file made, or the words it was refused with, by its name.
        let mut read = std::collections::BTreeMap::new();
        let mut arms = Vec::new();
        for k in 0..paths.len() {
            let path = std::path::Path::new(paths[(round + k) % paths.len()]);
            let name = path.file_name().expect("a listed path names a file").to_string_lossy().into_owned();
            let file = std::fs::read(folder.join(path)).expect("a listed file reads");
            match Picture::of(&file) {
                Ok(made) => {
                    let repeats = ((2 << 20) / made.pixels().len().max(1)).clamp(1, 512);
                    let clock = std::time::Instant::now();
                    for _ in 0..repeats {
                        drop(std::hint::black_box(Picture::of(&file)));
                    }
                    arms.push(format!("arm\t{name}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3));
                    if round == 0 {
                        read.insert(name, made.made());
                    }
                }
                Err(why) => {
                    if round == 0 {
                        read.insert(name, format!("refused: {why}"));
                    }
                }
            }
        }
        if round == 0 {
            let refused = read.values().filter(|what| what.starts_with("refused: ")).count();
            let all: String = read.iter().map(|(name, what)| format!("{name}\t{what}\n")).collect();
            println!("made\t{} decoded, {refused} refused\tall {}", read.len() - refused, crate::oracle::sha256_hex(all.as_bytes()));
        }
        for arm in arms {
            println!("{arm}");
        }
    }

    /// What a decode gives for the GIF, PNG or TIFF file `TREX_IMAGE_FIXTURE`
    /// names where the file is cut short and where one of its bytes is
    /// changed, both in memory, at `TREX_CUTS` evenly spaced places (30 when
    /// unset) and at the file's first and last bytes. One line a place and
    /// kind: the error, or what the decode made where it reads. Two builds
    /// that print the same lines refuse the same files with the same words
    /// and make the same pixels of the rest.
    #[test]
    #[ignore = "the errors of a GIF, PNG or TIFF file named by TREX_IMAGE_FIXTURE, cut short and changed"]
    fn what_a_cut_image_is_refused_with() {
        let path = std::env::var("TREX_IMAGE_FIXTURE").expect("TREX_IMAGE_FIXTURE names the file to cut");
        let cuts: usize = match std::env::var("TREX_CUTS") {
            Ok(n) => n.parse().expect("TREX_CUTS is a count"),
            Err(std::env::VarError::NotPresent) => 30,
            Err(e) => panic!("TREX_CUTS: {e}"),
        };
        let mut file = std::fs::read(&path).expect("the fixture reads");
        let len = file.len();
        let mut places: Vec<usize> = (1..=cuts).map(|k| len * k / (cuts + 1)).collect();
        places.extend([0, 1, 2, 3, 4, len.saturating_sub(2), len.saturating_sub(1)]);
        places.retain(|&p| p < len);
        places.sort_unstable();
        places.dedup();
        let line = |kind: &str, place: usize, read: Result<Picture, String>| match read {
            Ok(made) => println!("{kind}\t{place}\tmade\t{}", made.made()),
            Err(why) => println!("{kind}\t{place}\trefused\t{why}"),
        };
        for &place in &places {
            line("cut", place, Picture::of(&file[..place]));
        }
        for &place in &places {
            file[place] ^= 0x55;
            line("changed", place, Picture::of(&file));
            file[place] ^= 0x55;
        }
    }
}
