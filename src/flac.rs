//! FLAC, as RFC 9639 lays it out: the `fLaC` marker, a stream info block
//! first among the metadata blocks, then frames to the end. A frame opens
//! with a header of the sync code, the blocking strategy, the block size,
//! the sample rate, the channel assignment, the bit depth, a coded frame or
//! sample number and a CRC-8; one subframe a channel follows, constant,
//! verbatim, a fixed predictor of order 0 to 4 or a linear predictor of
//! order 1 to 32 with its residual in Rice-coded partitions; the frame ends
//! byte-aligned with a CRC-16. A side channel is undone to left and right,
//! and wasted bits are put back.
//!
//! The samples come out interleaved, little-endian and signed, each at the
//! stream's own depth in the fewest whole bytes that hold it, as the stream
//! stores them, so a 12-bit stream reads as samples of -2048 to 2047 held in
//! sixteen bits; the stream info's MD5 is checked over them. Every frame
//! must agree with the stream info: its channels, its depth, its rate, a
//! block within the block sizes and a length within the frame sizes the info
//! gives, and the frames together must hold the samples it counts. A frame
//! that disagrees refuses the stream naming the frame and the field. A
//! stream that starts at a frame header, with no marker and no stream info,
//! reads by its first frame's header, and an ID3v2 tag before the marker is
//! skipped.

use crate::checksum::Md5;

/// Whether `b` opens with the `fLaC` marker.
#[must_use]
pub fn is_flac(b: &[u8]) -> bool {
    b.starts_with(b"fLaC")
}

const fn crc8_table() -> [u8; 256] {
    let mut table = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u8;
        let mut k = 0;
        while k < 8 {
            crc = if crc & 0x80 != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
            k += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

const fn crc16_table() -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u16) << 8;
        let mut k = 0;
        while k < 8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x8005 } else { crc << 1 };
            k += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

const CRC8: [u8; 256] = crc8_table();
const CRC16: [u16; 256] = crc16_table();

/// The CRC-8 of a frame header: polynomial `x^8 + x^2 + x + 1`, from zero.
#[must_use]
pub fn crc8(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |crc, &b| CRC8[usize::from(crc ^ b)])
}

/// The CRC-16 of a frame: polynomial `x^16 + x^15 + x^2 + 1`, from zero.
#[must_use]
pub fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |crc, &b| (crc << 8) ^ CRC16[usize::from((crc >> 8) as u8 ^ b)])
}

/// A reader of bits most significant first, as FLAC writes them.
struct Bits<'a> {
    data: &'a [u8],
    /// The next bit, counted from the start of `data`.
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8], byte: usize) -> Self {
        Bits { data, pos: byte << 3 }
    }

    fn cut_short(&self) -> String {
        format!("the data ends at bit {}", self.pos.min(self.data.len() << 3))
    }

    /// Whether the bits left hold `count` samples of `width` bits or more: a
    /// count they cannot hold is cut short before a store is made for it.
    fn held(&self, count: usize, width: u32) -> Result<(), String> {
        let end = self.data.len() << 3;
        if width > 0 && count > end.saturating_sub(self.pos) / width as usize {
            return Err(format!(
                "the data ends at bit {end}, under the {} bits or more that {count} samples from bit {} take",
                count as u64 * u64::from(width),
                self.pos
            ));
        }
        Ok(())
    }

    /// The next `n` bits, up to 64, as an unsigned number.
    fn bits(&mut self, n: u32) -> Result<u64, String> {
        if n == 0 {
            return Ok(0);
        }
        let end = self.pos + n as usize;
        if end > self.data.len() << 3 {
            return Err(self.cut_short());
        }
        let mut value = 0u64;
        let mut pos = self.pos;
        let mut left = n;
        while left > 0 {
            let byte = u32::from(self.data[pos >> 3]);
            let offset = (pos & 7) as u32;
            let available = 8 - offset;
            let take = available.min(left);
            let chunk = (byte >> (available - take)) & ((1u32 << take) - 1);
            value = (value << take) | u64::from(chunk);
            pos += take as usize;
            left -= take;
        }
        self.pos = end;
        Ok(value)
    }

    /// The next `n` bits, up to 64, as a signed two's complement number.
    fn signed(&mut self, n: u32) -> Result<i64, String> {
        let raw = self.bits(n)?;
        if n == 0 || n == 64 {
            return Ok(raw as i64);
        }
        let sign = 1u64 << (n - 1);
        Ok(if raw & sign != 0 { (raw as i64) - (1i64 << n) } else { raw as i64 })
    }

    /// The zeros before the next one bit, that bit taken too.
    fn unary(&mut self) -> Result<u32, String> {
        let mut count = 0u32;
        loop {
            let Some(&byte) = self.data.get(self.pos >> 3) else {
                return Err(self.cut_short());
            };
            let offset = (self.pos & 7) as u32;
            let masked = (u32::from(byte) << offset) & 0xFF;
            if masked == 0 {
                count += 8 - offset;
                self.pos += (8 - offset) as usize;
                continue;
            }
            let zeros = masked.leading_zeros() - 24;
            self.pos += zeros as usize + 1;
            return Ok(count + zeros);
        }
    }

    /// To the next byte boundary, where the bits since the last are zero
    /// padding.
    fn align(&mut self) {
        self.pos = (self.pos + 7) & !7;
    }

    fn byte(&self) -> usize {
        self.pos >> 3
    }
}

/// The stream info block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamInfo {
    pub min_block: u16,
    pub max_block: u16,
    /// Zero where unknown.
    pub min_frame: u32,
    pub max_frame: u32,
    pub rate: u32,
    pub channels: u8,
    pub bits: u8,
    /// Interchannel samples; zero where unknown.
    pub samples: u64,
    /// All zero where unknown.
    pub md5: [u8; 16],
}

impl StreamInfo {
    fn parse(b: &[u8]) -> Result<StreamInfo, String> {
        let Some(block) = b.get(..34) else {
            return Err(format!("a stream info block of {} bytes, not 34", b.len()));
        };
        let (min_block, max_block) = (u16::from_be_bytes([block[0], block[1]]), u16::from_be_bytes([block[2], block[3]]));
        let min_frame = u32::from_be_bytes([0, block[4], block[5], block[6]]);
        let max_frame = u32::from_be_bytes([0, block[7], block[8], block[9]]);
        let packed = u64::from_be_bytes(block[10..18].try_into().expect("eight bytes"));
        let info = StreamInfo {
            min_block,
            max_block,
            min_frame,
            max_frame,
            rate: (packed >> 44) as u32,
            channels: ((packed >> 41) & 7) as u8 + 1,
            bits: ((packed >> 36) & 0x1F) as u8 + 1,
            samples: packed & 0xF_FFFF_FFFF,
            md5: block[18..34].try_into().expect("sixteen bytes"),
        };
        if min_block < 16 || max_block < min_block {
            return Err(format!("a stream info block whose block sizes, {min_block} to {max_block}, are not 16 to 65535 in order"));
        }
        if info.bits < 4 {
            return Err(format!("a stream info block giving {} bits a sample, under FLAC's 4", info.bits));
        }
        if min_frame != 0 && max_frame != 0 && max_frame < min_frame {
            return Err(format!("a stream info block whose frame sizes, {min_frame} to {max_frame}, are not in order"));
        }
        Ok(info)
    }
}

/// A frame as read: where it is, what it made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The byte the frame starts at.
    pub at: usize,
    /// How many bytes it takes, header and CRC included.
    pub len: usize,
    /// The interchannel samples it holds.
    pub samples: u32,
    /// How many output bytes it made.
    pub made: usize,
    /// The header's coded number: the frame's ordinal from zero in a fixed
    /// block size stream, the number of its first sample in a variable one.
    pub number: u64,
}

/// How a frame's channels are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Assignment {
    Independent,
    LeftSide,
    SideRight,
    MidSide,
}

/// What a frame header says, with the rate and the depth resolved against
/// the stream info where the header defers to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Header {
    variable: bool,
    block_size: u32,
    rate: u32,
    channels: u8,
    assignment: Assignment,
    depth: u8,
    number: u64,
}

/// The shape every frame of a stream must share: from the stream info, or
/// from the first frame where there is none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    rate: u32,
    channels: u8,
    depth: u8,
}

/// Whether the stream info's MD5 was checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Md5Check {
    /// The samples hash to what the stream info carries.
    Verified,
    /// The stream info carries no MD5, all its bytes zero.
    Absent,
    /// There is no stream info block.
    NoStreamInfo,
}

/// A FLAC stream as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    /// The samples, interleaved, little-endian, signed, each at the stream's
    /// depth in the container `container_bits` names, unshifted.
    pub out: Vec<u8>,
    pub frames: Vec<Frame>,
    /// The stream info, where the stream has one.
    pub info: Option<StreamInfo>,
    pub rate: u32,
    pub channels: u8,
    /// The stream's depth, 4 to 32 bits.
    pub depth: u8,
    /// The width of a sample in `out`: 8, 16, 24 or 32.
    pub container_bits: u8,
    /// Interchannel samples decoded.
    pub samples: u64,
    pub variable_block_size: bool,
    pub metadata_blocks: usize,
    pub md5: Md5Check,
    /// How many bytes of the input the stream took, an ID3v2 tag included.
    pub read: usize,
}

/// The metadata blocks from `at`: the stream info and where the frames
/// start, with the blocks counted.
fn metadata(data: &[u8], at: usize) -> Result<(StreamInfo, usize, usize), String> {
    let mut pos = at;
    let mut info = None;
    let mut count = 0usize;
    loop {
        count += 1;
        let Some(header) = data.get(pos..pos + 4) else {
            return Err(format!("metadata block {count} at byte {pos} is cut short"));
        };
        let (last, kind) = (header[0] & 0x80 != 0, header[0] & 0x7F);
        let len = (usize::from(header[1]) << 16) | (usize::from(header[2]) << 8) | usize::from(header[3]);
        if kind == 127 {
            return Err(format!("metadata block {count} at byte {pos} has the forbidden type 127"));
        }
        let (start, end) = (pos + 4, pos + 4 + len);
        if end > data.len() {
            return Err(format!("metadata block {count} at byte {pos}, of type {kind} and {len} bytes, runs past the end of the input"));
        }
        let body = &data[start..end];
        if count == 1 {
            if kind != 0 {
                return Err(format!("the first metadata block is of type {kind}, not the stream info"));
            }
            info = Some(StreamInfo::parse(body)?);
        } else if kind == 0 {
            return Err(format!("metadata block {count} at byte {pos} is a second stream info block"));
        }
        match kind {
            3 if !len.is_multiple_of(18) => {
                return Err(format!("a seek table of {len} bytes at byte {pos}, not a whole number of 18-byte points"));
            }
            4 => vorbis_comment(body, pos)?,
            _ => {}
        }
        pos = end;
        if last {
            break;
        }
    }
    Ok((info.expect("the first block is the stream info"), pos, count))
}

/// Whether a Vorbis comment block's vendor string and fields stay within it.
fn vorbis_comment(body: &[u8], at: usize) -> Result<(), String> {
    let u32_le = |p: usize| body.get(p..p + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let Some(vendor) = u32_le(0) else {
        return Err(format!("a Vorbis comment block of {} bytes at byte {at}, under the 4 of its vendor length", body.len()));
    };
    let mut pos = 4 + vendor;
    let Some(count) = u32_le(pos) else {
        return Err(format!("a Vorbis comment block at byte {at} whose vendor string of {vendor} bytes runs past its {} bytes", body.len()));
    };
    pos += 4;
    for field in 0..count {
        let Some(len) = u32_le(pos) else {
            return Err(format!("a Vorbis comment block at byte {at} that declares {count} fields and holds {field}"));
        };
        pos += 4 + len;
        if pos > body.len() {
            return Err(format!("a Vorbis comment block at byte {at} whose field {} of {len} bytes runs past its {} bytes", field + 1, body.len()));
        }
    }
    Ok(())
}

/// Whether the two bytes at `at` are a frame sync code.
fn sync_at(data: &[u8], at: usize) -> bool {
    data.get(at) == Some(&0xFF) && data.get(at + 1).is_some_and(|&b| b & 0xFE == 0xF8)
}

/// The frame header at `at`, resolved against `info`; the bits left at the
/// first subframe.
fn header(bits: &mut Bits<'_>, info: Option<&StreamInfo>, at: usize) -> Result<Header, String> {
    if bits.bits(15)? != 0x7FFC {
        return Err("no frame sync code".to_string());
    }
    let variable = bits.bits(1)? == 1;
    let block_code = bits.bits(4)? as u8;
    let rate_code = bits.bits(4)? as u8;
    let channel_code = bits.bits(4)? as u8;
    let depth_code = bits.bits(3)? as u8;
    if bits.bits(1)? != 0 {
        return Err("a header whose reserved bit is set".to_string());
    }
    let first = bits.bits(8)? as u8;
    let more = first.leading_ones() as usize;
    let number = match more {
        0 => u64::from(first),
        1 | 8 => return Err(format!("a coded number opening with the byte {first:#04x}, which no UTF-8-like code opens with")),
        n => {
            let mut value = u64::from(first & (0x7F >> n));
            for _ in 1..n {
                let next = bits.bits(8)? as u8;
                if next & 0xC0 != 0x80 {
                    return Err(format!("a coded number whose continuation byte {next:#04x} is not one"));
                }
                value = (value << 6) | u64::from(next & 0x3F);
            }
            value
        }
    };
    let block_size = match block_code {
        0 => return Err("a reserved block size code".to_string()),
        1 => 192,
        2..=5 => 576u32 << (block_code - 2),
        6 => bits.bits(8)? as u32 + 1,
        7 => {
            let size = bits.bits(16)? as u32 + 1;
            if size == 65536 {
                return Err("a block of 65536 samples, which the stream info cannot describe".to_string());
            }
            size
        }
        _ => 256u32 << (block_code - 8),
    };
    let rate = match rate_code {
        0 => match info {
            Some(info) if info.rate > 0 => info.rate,
            Some(_zero_rate) => return Err("a header that defers to a stream info block whose sample rate is zero".to_string()),
            None => return Err("a header that defers to a stream info block the stream has none of for its sample rate".to_string()),
        },
        1 => 88_200,
        2 => 176_400,
        3 => 192_000,
        4 => 8000,
        5 => 16_000,
        6 => 22_050,
        7 => 24_000,
        8 => 32_000,
        9 => 44_100,
        10 => 48_000,
        11 => 96_000,
        12 => bits.bits(8)? as u32 * 1000,
        13 => bits.bits(16)? as u32,
        14 => bits.bits(16)? as u32 * 10,
        _ => return Err("the forbidden sample rate code".to_string()),
    };
    let (channels, assignment) = match channel_code {
        0..=7 => (channel_code + 1, Assignment::Independent),
        8 => (2, Assignment::LeftSide),
        9 => (2, Assignment::SideRight),
        10 => (2, Assignment::MidSide),
        _ => return Err(format!("the reserved channel assignment {channel_code}")),
    };
    let depth = match depth_code {
        0 => match info {
            Some(info) => info.bits,
            None => return Err("a header that defers to a stream info block the stream has none of for its bit depth".to_string()),
        },
        1 => 8,
        2 => 12,
        3 => return Err("the reserved bit depth code".to_string()),
        4 => 16,
        5 => 20,
        6 => 24,
        _ => 32,
    };
    let crc_at = bits.byte();
    let stored = bits.bits(8)? as u8;
    let computed = crc8(&bits.data[at..crc_at]);
    if stored != computed {
        return Err(format!("a header CRC-8 of {stored:#04x} where its bytes give {computed:#04x}"));
    }
    Ok(Header { variable, block_size, rate, channels, assignment, depth, number })
}

/// The residual of a subframe of `block_size` samples: the `block_size -
/// order` after the `order` warm-up samples `samples` holds, each partition's
/// made once the bits left are seen to hold them.
fn residual(bits: &mut Bits<'_>, samples: &mut Vec<i64>, block_size: usize, order: usize) -> Result<(), String> {
    let method = bits.bits(2)?;
    let (param_bits, escape) = match method {
        0 => (4, 15u64),
        1 => (5, 31u64),
        _ => return Err(format!("the reserved residual coding method {method}")),
    };
    let partition_order = bits.bits(4)? as u32;
    let partitions = 1usize << partition_order;
    if !block_size.is_multiple_of(partitions) {
        return Err(format!("a partition order of {partition_order} over a block of {block_size} samples, which does not divide into {partitions}"));
    }
    let per_partition = block_size >> partition_order;
    if per_partition < order {
        return Err(format!("a partition order of {partition_order} whose partitions of {per_partition} samples are under the predictor order {order}"));
    }
    let mut at = order;
    for partition in 0..partitions {
        let count = if partition == 0 { per_partition - order } else { per_partition };
        let parameter = bits.bits(param_bits)?;
        if parameter == escape {
            let width = bits.bits(5)? as u32;
            bits.held(count, width)?;
            samples.resize(at + count, 0);
            for slot in &mut samples[at..at + count] {
                *slot = bits.signed(width)?;
            }
        } else {
            let k = parameter as u32;
            // A Rice code takes its stop bit and its k low bits at least.
            bits.held(count, k + 1)?;
            samples.resize(at + count, 0);
            for slot in &mut samples[at..at + count] {
                let quotient = u64::from(bits.unary()?);
                let folded = (quotient << k) | bits.bits(k)?;
                *slot = ((folded >> 1) as i64) ^ -((folded & 1) as i64);
            }
        }
        at += count;
    }
    Ok(())
}

/// One subframe of `block_size` samples into the empty `samples`, at `depth`
/// bits a sample, the samples made as the subframe's bits are read.
fn subframe(bits: &mut Bits<'_>, samples: &mut Vec<i64>, block_size: usize, depth: u32, channel: usize) -> Result<(), String> {
    if bits.bits(1)? != 0 {
        return Err(format!("subframe {channel} opens with a one bit"));
    }
    let kind = bits.bits(6)? as u8;
    let wasted = if bits.bits(1)? == 1 { bits.unary()? + 1 } else { 0 };
    if wasted >= depth {
        return Err(format!("subframe {channel} wastes {wasted} of its {depth} bits, leaving none"));
    }
    let width = depth - wasted;
    match kind {
        0 => {
            let value = bits.signed(width)?;
            samples.resize(block_size, value);
        }
        1 => {
            bits.held(block_size, width)?;
            samples.resize(block_size, 0);
            for slot in samples.iter_mut() {
                *slot = bits.signed(width)?;
            }
        }
        8..=12 => {
            let order = usize::from(kind - 8);
            if order > block_size {
                return Err(format!("subframe {channel} has a fixed predictor of order {order} over a block of {block_size} samples"));
            }
            samples.resize(order, 0);
            for slot in &mut samples[..order] {
                *slot = bits.signed(width)?;
            }
            residual(bits, samples, block_size, order)?;
            for i in order..block_size {
                let prediction = match order {
                    0 => 0,
                    1 => samples[i - 1],
                    2 => 2 * samples[i - 1] - samples[i - 2],
                    3 => 3 * samples[i - 1] - 3 * samples[i - 2] + samples[i - 3],
                    _ => 4 * samples[i - 1] - 6 * samples[i - 2] + 4 * samples[i - 3] - samples[i - 4],
                };
                samples[i] += prediction;
            }
        }
        32..=63 => {
            let order = usize::from(kind - 31);
            if order > block_size {
                return Err(format!("subframe {channel} has a linear predictor of order {order} over a block of {block_size} samples"));
            }
            samples.resize(order, 0);
            for slot in &mut samples[..order] {
                *slot = bits.signed(width)?;
            }
            let precision = bits.bits(4)? as u32 + 1;
            if precision == 16 {
                return Err(format!("subframe {channel} has the forbidden coefficient precision code 15"));
            }
            let shift = bits.signed(5)?;
            if shift < 0 {
                return Err(format!("subframe {channel} has a negative prediction shift of {shift}"));
            }
            let mut coefficients = [0i64; 32];
            for coefficient in &mut coefficients[..order] {
                *coefficient = bits.signed(precision)?;
            }
            residual(bits, samples, block_size, order)?;
            let coefficients = &coefficients[..order];
            for i in order..block_size {
                let mut sum = 0i64;
                for (j, &c) in coefficients.iter().enumerate() {
                    sum = sum.wrapping_add(c.wrapping_mul(samples[i - 1 - j]));
                }
                samples[i] += sum >> shift;
            }
        }
        _ => return Err(format!("subframe {channel} has the reserved type {kind:#08b}")),
    }
    if wasted > 0 {
        for slot in samples.iter_mut() {
            *slot <<= wasted;
        }
    }
    Ok(())
}

/// The frame at `at`: its header, its samples one channel a vector, and
/// how many bytes it takes.
fn frame(data: &[u8], at: usize, info: Option<&StreamInfo>, channels: &mut Vec<Vec<i64>>) -> Result<(Header, usize), String> {
    let mut bits = Bits::new(data, at);
    let head = header(&mut bits, info, at)?;
    let count = usize::from(head.channels);
    channels.resize_with(count.max(channels.len()), Vec::new);
    for (channel, samples) in channels.iter_mut().enumerate().take(count) {
        samples.clear();
        let side = matches!((head.assignment, channel), (Assignment::LeftSide, 1) | (Assignment::SideRight, 0) | (Assignment::MidSide, 1));
        subframe(&mut bits, samples, head.block_size as usize, u32::from(head.depth) + u32::from(side), channel)?;
    }
    bits.align();
    let crc_at = bits.byte();
    let stored = bits.bits(16)? as u16;
    let computed = crc16(&data[at..crc_at]);
    if stored != computed {
        return Err(format!("a frame CRC-16 of {stored:#06x} where its bytes give {computed:#06x}"));
    }
    match head.assignment {
        Assignment::Independent => {}
        Assignment::LeftSide => {
            let (left, side) = channels.split_at_mut(1);
            for (l, s) in left[0].iter().zip(side[0].iter_mut()) {
                *s = l - *s;
            }
        }
        Assignment::SideRight => {
            let (side, right) = channels.split_at_mut(1);
            for (s, r) in side[0].iter_mut().zip(right[0].iter()) {
                *s += r;
            }
        }
        Assignment::MidSide => {
            let (mid, side) = channels.split_at_mut(1);
            for (m, s) in mid[0].iter_mut().zip(side[0].iter_mut()) {
                let mid = (*m << 1) | (*s & 1);
                *m = (mid + *s) >> 1;
                *s = (mid - *s) >> 1;
            }
        }
    }
    Ok((head, bits.byte() - at))
}

/// The samples of the FLAC stream `data`.
///
/// # Errors
///
/// No `fLaC` marker and no frame header at the start, a metadata block that
/// is not what it says, a frame whose header or subframes are wrong or whose
/// CRC the bytes do not match, a frame that disagrees with the stream info
/// in its channels, depth, rate, block size or length, frames that do not
/// hold the samples the stream info counts, or an MD5 the samples do not
/// hash to, each naming the frame.
pub fn decode(data: &[u8]) -> Result<Decoded, String> {
    let skipped = crate::mp3::id3v2_len(data);
    let (info, mut pos, metadata_blocks) = if data.get(skipped..skipped + 4) == Some(b"fLaC") {
        let (info, pos, count) = metadata(data, skipped + 4)?;
        (Some(info), pos, count)
    } else if skipped == 0 && sync_at(data, 0) {
        (None, 0, 0)
    } else {
        return Err(format!("no fLaC marker and no frame header at byte {skipped}"));
    };
    let mut channels: Vec<Vec<i64>> = Vec::new();
    let mut frames = Vec::new();
    let mut out = Vec::new();
    let mut md5 = Md5::new();
    let mut shape: Option<Shape> = info.as_ref().map(|i| Shape { rate: i.rate, channels: i.channels, depth: i.bits });
    let mut variable: Option<bool> = None;
    let mut decoded = 0u64;
    // A block under the stream info's minimum, allowed of the last frame
    // alone: its ordinal and size, until a frame follows it.
    let mut small: Option<(usize, u32)> = None;
    let total = info.as_ref().map_or(0, |i| i.samples);
    while pos < data.len() {
        if total != 0 && decoded >= total {
            break;
        }
        let ordinal = frames.len() + 1;
        if !sync_at(data, pos) {
            if total != 0 {
                return Err(format!("no frame sync at byte {pos} after frame {}, with {} samples still to come", ordinal - 1, total - decoded));
            }
            break;
        }
        let (head, len) = frame(data, pos, info.as_ref(), &mut channels).map_err(|why| format!("frame {ordinal} at byte {pos}: {why}"))?;
        if let Some((earlier, size)) = small {
            let min = info.as_ref().map_or(16, |i| i.min_block);
            return Err(format!("frame {earlier} holds {size} samples, under the stream info's minimum block of {min}, and is not the last"));
        }
        let agreed = match shape {
            Some(s) => s,
            None => {
                let first = Shape { rate: head.rate, channels: head.channels, depth: head.depth };
                shape = Some(first);
                first
            }
        };
        let field = if info.is_some() { "the stream info gives" } else { "the first frame gives" };
        if head.channels != agreed.channels {
            return Err(format!("frame {ordinal} at byte {pos} has {} channels where {field} {}", head.channels, agreed.channels));
        }
        if head.depth != agreed.depth {
            return Err(format!("frame {ordinal} at byte {pos} has {} bits a sample where {field} {}", head.depth, agreed.depth));
        }
        if head.rate != agreed.rate {
            return Err(format!("frame {ordinal} at byte {pos} has a sample rate of {} where {field} {}", head.rate, agreed.rate));
        }
        match variable {
            None => variable = Some(head.variable),
            Some(v) if v != head.variable => {
                return Err(format!("frame {ordinal} at byte {pos} changes the blocking strategy to {}", if head.variable { "variable" } else { "fixed" }));
            }
            Some(_same) => {}
        }
        if let Some(info) = &info {
            if head.block_size > u32::from(info.max_block) {
                return Err(format!("frame {ordinal} at byte {pos} holds {} samples, over the stream info's maximum block of {}", head.block_size, info.max_block));
            }
            if head.block_size < u32::from(info.min_block) {
                small = Some((ordinal, head.block_size));
            }
            if info.max_frame != 0 && len > info.max_frame as usize {
                return Err(format!("frame {ordinal} at byte {pos} is {len} bytes, over the stream info's maximum frame of {}", info.max_frame));
            }
            if info.min_frame != 0 && len < info.min_frame as usize {
                return Err(format!("frame {ordinal} at byte {pos} is {len} bytes, under the stream info's minimum frame of {}", info.min_frame));
            }
            if total != 0 && decoded + u64::from(head.block_size) > total {
                return Err(format!(
                    "frame {ordinal} at byte {pos} holds {} samples where the stream info has {} left of its {total}",
                    head.block_size,
                    total - decoded
                ));
            }
        } else if head.block_size < 16 {
            small = Some((ordinal, head.block_size));
        }
        let made = write_samples(&channels[..usize::from(head.channels)], head.depth, &mut out, &mut md5);
        decoded += u64::from(head.block_size);
        frames.push(Frame { at: pos, len, samples: head.block_size, made, number: head.number });
        pos += len;
    }
    let Some(agreed) = shape else {
        return Err("no frame".to_string());
    };
    if total != 0 && decoded != total {
        return Err(format!("the stream info counts {total} samples and the {} frames hold {decoded}", frames.len()));
    }
    let md5 = match &info {
        None => Md5Check::NoStreamInfo,
        Some(info) if info.md5 == [0; 16] => Md5Check::Absent,
        Some(info) => {
            let computed = md5.finish();
            if computed != info.md5 {
                return Err(format!(
                    "the samples hash to the MD5 {} where the stream info carries {}",
                    hex(&computed),
                    hex(&info.md5)
                ));
            }
            Md5Check::Verified
        }
    };
    Ok(Decoded {
        out,
        frames,
        info,
        rate: agreed.rate,
        channels: agreed.channels,
        depth: agreed.depth,
        container_bits: container_bits(agreed.depth),
        samples: decoded,
        variable_block_size: variable.unwrap_or(false),
        metadata_blocks,
        md5,
        read: pos,
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The width of the container a sample of `depth` bits is written in.
#[must_use]
pub fn container_bits(depth: u8) -> u8 {
    depth.div_ceil(8) * 8
}

/// Writes a frame's samples interleaved to `out` as the stream stores them,
/// each at its own depth in the fewest whole bytes that hold it, and feeds
/// the MD5 with them; how many bytes were written.
fn write_samples(channels: &[Vec<i64>], depth: u8, out: &mut Vec<u8>, md5: &mut Md5) -> usize {
    let bytes = usize::from(depth.div_ceil(8));
    let block = channels.first().map_or(0, Vec::len);
    let start = out.len();
    for i in 0..block {
        for samples in channels {
            out.extend_from_slice(&samples[i].to_le_bytes()[..bytes]);
        }
    }
    md5.update(&out[start..]);
    out.len() - start
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 9639's first example: two channels of one 16-bit sample each,
    /// verbatim subframes with wasted bits.
    const EXAMPLE1: &[u8] = &[
        0x66, 0x4c, 0x61, 0x43, 0x80, 0x00, 0x00, 0x22, 0x10, 0x00, 0x10, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x0f, 0x0a, 0xc4, 0x42, 0xf0, 0x00, 0x00, 0x00, 0x01,
        0x3e, 0x84, 0xb4, 0x18, 0x07, 0xdc, 0x69, 0x03, 0x07, 0x58, 0x6a, 0x3d, 0xad, 0x1a, 0x2e, 0x0f, 0xff, 0xf8, 0x69, 0x18, 0x00, 0x00, 0xbf, 0x03, 0x58, 0xfd,
        0x03, 0x12, 0x8b, 0xaa, 0x9a,
    ];
    /// RFC 9639's second example: a seek table, a Vorbis comment and padding,
    /// then a frame of 16 side-right stereo samples with fixed predictors and
    /// a frame of 3 verbatim samples.
    const EXAMPLE2: &[u8] = &[
        0x66, 0x4c, 0x61, 0x43, 0x00, 0x00, 0x00, 0x22, 0x00, 0x10, 0x00, 0x10, 0x00, 0x00, 0x17, 0x00, 0x00, 0x44, 0x0a, 0xc4, 0x42, 0xf0, 0x00, 0x00, 0x00, 0x13,
        0xd5, 0xb0, 0x56, 0x49, 0x75, 0xe9, 0x8b, 0x8d, 0x8b, 0x93, 0x04, 0x22, 0x75, 0x7b, 0x81, 0x03, 0x03, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x04, 0x00, 0x00, 0x3a, 0x20, 0x00, 0x00, 0x00, 0x72, 0x65, 0x66, 0x65, 0x72, 0x65,
        0x6e, 0x63, 0x65, 0x20, 0x6c, 0x69, 0x62, 0x46, 0x4c, 0x41, 0x43, 0x20, 0x31, 0x2e, 0x33, 0x2e, 0x33, 0x20, 0x32, 0x30, 0x31, 0x39, 0x30, 0x38, 0x30, 0x34,
        0x01, 0x00, 0x00, 0x00, 0x0e, 0x00, 0x00, 0x00, 0x54, 0x49, 0x54, 0x4c, 0x45, 0x3d, 0xd7, 0xa9, 0xd7, 0x9c, 0xd7, 0x95, 0xd7, 0x9d, 0x81, 0x00, 0x00, 0x06,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xf8, 0x69, 0x98, 0x00, 0x0f, 0x99, 0x12, 0x08, 0x67, 0x01, 0x62, 0x3d, 0x14, 0x42, 0x99, 0x8f, 0x5d, 0xf7, 0x0d,
        0x6f, 0xe0, 0x0c, 0x17, 0xca, 0xeb, 0x21, 0x00, 0x0e, 0xe7, 0xa7, 0x7a, 0x24, 0xa1, 0x59, 0x0c, 0x12, 0x17, 0xb6, 0x03, 0x09, 0x7b, 0x78, 0x4f, 0xaa, 0x9a,
        0x33, 0xd2, 0x85, 0xe0, 0x70, 0xad, 0x5b, 0x1b, 0x48, 0x51, 0xb4, 0x01, 0x0d, 0x99, 0xd2, 0xcd, 0x1a, 0x68, 0xf1, 0xe6, 0xb8, 0x10, 0xff, 0xf8, 0x69, 0x18,
        0x01, 0x02, 0xa4, 0x02, 0xc3, 0x82, 0xc4, 0x0b, 0xc1, 0x4a, 0x03, 0xee, 0x48, 0xdd, 0x03, 0xb6, 0x7c, 0x13, 0x30,
    ];
    /// RFC 9639's third example: one channel of 24 8-bit samples under a
    /// third-order linear predictor with four residual partitions, one of
    /// them escaped.
    const EXAMPLE3: &[u8] = &[
        0x66, 0x4c, 0x61, 0x43, 0x80, 0x00, 0x00, 0x22, 0x10, 0x00, 0x10, 0x00, 0x00, 0x00, 0x1f, 0x00, 0x00, 0x1f, 0x07, 0xd0, 0x00, 0x70, 0x00, 0x00, 0x00, 0x18,
        0xf8, 0xf9, 0xe3, 0x96, 0xf5, 0xcb, 0xcf, 0xc6, 0xdc, 0x80, 0x7f, 0x99, 0x77, 0x90, 0x6b, 0x32, 0xff, 0xf8, 0x68, 0x02, 0x00, 0x17, 0xe9, 0x44, 0x00, 0x4f,
        0x6f, 0x31, 0x3d, 0x10, 0x47, 0xd2, 0x27, 0xcb, 0x6d, 0x09, 0x08, 0x31, 0x45, 0x2b, 0xdc, 0x28, 0x22, 0x22, 0x80, 0x57, 0xa3,
    ];
    /// Twenty stereo 16-bit frames of a ramp and its negative, as libFLAC
    /// 1.4.3 writes them through libsndfile: mid-side stereo, one frame of
    /// an uncommon block size.
    const RAMP: &[u8] = &[
        0x66, 0x4c, 0x61, 0x43, 0x00, 0x00, 0x00, 0x22, 0x10, 0x00, 0x10, 0x00, 0x00, 0x00, 0x15, 0x00, 0x00, 0x15, 0x01, 0xf4, 0x02, 0xf0, 0x00, 0x00, 0x00, 0x14,
        0xff, 0xac, 0xcf, 0x49, 0xa7, 0x15, 0xd6, 0x9a, 0x29, 0x2c, 0x31, 0x9c, 0x81, 0x45, 0x6c, 0x26, 0x84, 0x00, 0x00, 0x28, 0x20, 0x00, 0x00, 0x00, 0x72, 0x65,
        0x66, 0x65, 0x72, 0x65, 0x6e, 0x63, 0x65, 0x20, 0x6c, 0x69, 0x62, 0x46, 0x4c, 0x41, 0x43, 0x20, 0x31, 0x2e, 0x34, 0x2e, 0x33, 0x20, 0x32, 0x30, 0x32, 0x33,
        0x30, 0x36, 0x32, 0x33, 0x00, 0x00, 0x00, 0x00, 0xff, 0xf8, 0x64, 0xa8, 0x00, 0x13, 0xd2, 0x00, 0x00, 0x00, 0x15, 0x1d, 0xcd, 0xf0, 0x60, 0x00, 0xff, 0xff,
        0xc0, 0x25, 0xa1,
    ];

    fn samples16(out: &[u8]) -> Vec<i16> {
        out.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect()
    }

    #[test]
    fn the_crcs_match_the_published_vectors() {
        assert_eq!(crc8(b"123456789"), 0xF4);
        assert_eq!(crc16(b"123456789"), 0xFEE8);
        assert_eq!(crc8(&EXAMPLE1[0x2a..0x30]), 0xbf, "the first example's header");
        assert_eq!(crc16(&EXAMPLE1[0x2a..0x37]), 0xaa9a, "the first example's frame");
    }

    #[test]
    fn the_rfc_examples_decode_to_the_samples_they_work_through() {
        let one = decode(EXAMPLE1).expect("decodes");
        assert_eq!(samples16(&one.out), [25588, 10416]);
        assert_eq!((one.rate, one.channels, one.depth, one.container_bits, one.samples, one.md5), (44100, 2, 16, 16, 1, Md5Check::Verified));
        assert_eq!((one.frames.len(), one.metadata_blocks, one.read), (1, 1, EXAMPLE1.len()));
        assert_eq!(one.frames[0], Frame { at: 0x2a, len: 15, samples: 1, made: 4, number: 0 });
        let two = decode(EXAMPLE2).expect("decodes");
        let left_right = samples16(&two.out);
        assert_eq!(&left_right[..6], [10372, 6070, 18041, 10545, 14942, 8743]);
        assert_eq!(&left_right[30..32], [-14818, -8653], "the last frame of the first block");
        assert_eq!(&left_right[32..], [-15486, -9072, -15349, -8958, -16054, -9410]);
        assert_eq!((two.frames.len(), two.metadata_blocks, two.samples, two.md5), (2, 4, 19, Md5Check::Verified));
        assert_eq!((two.frames[0].at, two.frames[0].len), (0x88, 68));
        assert_eq!(two.frames[1], Frame { at: 0xcc, len: 0xe3 - 0xcc, samples: 3, made: 12, number: 1 });
        let three = decode(EXAMPLE3).expect("decodes");
        let bytes: Vec<i8> = three.out.iter().map(|&b| b as i8).collect();
        assert_eq!(&bytes[..13], [0, 79, 111, 78, 8, -61, -90, -68, -13, 42, 67, 53, 13]);
        assert_eq!(bytes[13], -27);
        assert_eq!((three.channels, three.depth, three.container_bits, three.samples, three.md5), (1, 8, 8, 24, Md5Check::Verified));
    }

    #[test]
    fn a_libflac_stream_decodes_with_its_mid_side_stereo_undone() {
        let ramp = decode(RAMP).expect("decodes");
        let expected: Vec<i16> = (0..20).flat_map(|i| [i * 1000 - 9000, 9000 - i * 1000]).collect();
        assert_eq!(samples16(&ramp.out), expected);
        assert_eq!((ramp.rate, ramp.channels, ramp.frames.len(), ramp.md5, ramp.read), (8000, 2, 1, Md5Check::Verified, RAMP.len()));
        assert_eq!(ramp.frames[0], Frame { at: 86, len: 21, samples: 20, made: 80, number: 0 });
        assert!(is_flac(RAMP));
    }

    #[test]
    fn a_stream_that_disagrees_with_itself_is_refused_naming_what_is_wrong() {
        // The stream info's MD5 turned.
        let mut turned = EXAMPLE1.to_vec();
        turned[0x1a] ^= 1;
        assert!(decode(&turned).expect_err("md5").starts_with("the samples hash to the MD5 "));
        // An MD5 of zeros is not checked.
        let mut absent = EXAMPLE1.to_vec();
        absent[0x1a..0x2a].fill(0);
        assert_eq!(decode(&absent).expect("decodes").md5, Md5Check::Absent);
        // A sample where the CRC-16 was; the frame's own check.
        let mut crc = EXAMPLE1.to_vec();
        crc[0x37] ^= 1;
        assert!(decode(&crc).expect_err("crc16").contains("a frame CRC-16 of 0xab9a where its bytes give 0xaa9a"));
        let mut head = EXAMPLE1.to_vec();
        head[0x30] ^= 1;
        assert!(decode(&head).expect_err("crc8").contains("a header CRC-8 of 0xbe where its bytes give 0xbf"));
        // The stream info saying three channels, or 24 bits, or 8000 Hz.
        let mut channels = EXAMPLE1.to_vec();
        channels[0x14] = 0x44;
        assert_eq!(decode(&channels).expect_err("channels"), "frame 1 at byte 42 has 2 channels where the stream info gives 3");
        let mut bits = EXAMPLE1.to_vec();
        bits[0x14] = 0x43;
        bits[0x15] = 0x70;
        assert_eq!(decode(&bits).expect_err("bits"), "frame 1 at byte 42 has 16 bits a sample where the stream info gives 24");
        let mut rate = EXAMPLE1.to_vec();
        rate[0x12..0x14].copy_from_slice(&[0x01, 0xf4]);
        rate[0x14] = 0x02;
        assert_eq!(decode(&rate).expect_err("rate"), "frame 1 at byte 42 has a sample rate of 44100 where the stream info gives 8000");
        // The stream info counting two samples where the frame holds one.
        let mut total = EXAMPLE1.to_vec();
        total[0x19] = 2;
        assert_eq!(decode(&total).expect_err("total"), "the stream info counts 2 samples and the 1 frames hold 1");
        // A maximum frame size of 15 bytes against a frame of 16.
        let mut frame_size = EXAMPLE2.to_vec();
        frame_size[0x11] = 0x40;
        assert_eq!(decode(&frame_size).expect_err("frame size"), "frame 1 at byte 136 is 68 bytes, over the stream info's maximum frame of 64");
        // A maximum block of 15 against a block of 16 in the second example.
        let mut block = EXAMPLE2.to_vec();
        block[0x08..0x0c].copy_from_slice(&[0x00, 0x10, 0x00, 0x0f]);
        assert!(decode(&block).expect_err("block order").contains("block sizes, 16 to 15, are not 16 to 65535 in order"));
        block[0x08..0x0c].copy_from_slice(&[0x00, 0x11, 0x00, 0x11]);
        assert_eq!(decode(&block).expect_err("block under min"), "frame 1 holds 16 samples, under the stream info's minimum block of 17, and is not the last");
        // The first block not the stream info, a second stream info, the
        // forbidden type, a block past the end.
        let mut first = EXAMPLE2.to_vec();
        first[4] = 0x01;
        assert_eq!(decode(&first).expect_err("first"), "the first metadata block is of type 1, not the stream info");
        let mut second = EXAMPLE2.to_vec();
        second[0x2a] = 0x00;
        assert_eq!(decode(&second).expect_err("second"), "metadata block 2 at byte 42 is a second stream info block");
        second[0x2a] = 0x7f;
        assert_eq!(decode(&second).expect_err("forbidden"), "metadata block 2 at byte 42 has the forbidden type 127");
        second[0x2a] = 0x03;
        second[0x2c] = 0x10;
        assert_eq!(decode(&second).expect_err("past"), "metadata block 2 at byte 42, of type 3 and 4114 bytes, runs past the end of the input");
        second[0x2c] = 0x00;
        second[0x2d] = 0x11;
        assert!(decode(&second).expect_err("seek table").starts_with("a seek table of 17 bytes at byte 42"));
        // A Vorbis comment declaring ten fields and holding one.
        let mut comment = EXAMPLE2.to_vec();
        comment[0x68] = 10;
        assert_eq!(decode(&comment).expect_err("comment"), "a Vorbis comment block at byte 64 that declares 10 fields and holds 1");
        assert_eq!(decode(b"plain text").expect_err("marker"), "no fLaC marker and no frame header at byte 0");
        assert!(decode(&EXAMPLE1[..40]).expect_err("cut").contains("runs past the end of the input"));
        assert!(decode(&EXAMPLE1[..50]).expect_err("cut frame").contains("the data ends at bit"));
    }

    /// Every FLAC the corpus holds decodes to the samples libsndfile gives,
    /// or, where libsndfile reads no FLAC of its depth, to samples whose MD5
    /// the stream info carries; every faulty file of the IETF test bench
    /// refuses naming what is wrong, and every uncommon file decodes or
    /// refuses by the feature named.
    #[test]
    fn every_corpus_flac_decodes_as_the_oracle_or_its_stream_info_says() {
        // The faulty files, each with words its refusal holds.
        const FAULTY: &[(&str, &str)] = &[
            ("01 - wrong max blocksize.flac", "over the stream info's maximum block of 4096"),
            ("02 - wrong maximum framesize.flac", "over the stream info's maximum frame of 654"),
            ("03 - wrong bit depth.flac", "has 16 bits a sample where the stream info gives 24"),
            ("04 - wrong number of channels.flac", "has 1 channels where the stream info gives 5"),
            ("05 - wrong total number of samples.flac", "of its 39842"),
            ("06 - missing streaminfo metadata block.flac", "not the stream info"),
            ("07 - other metadata blocks preceding streaminfo metadata block.flac", "not the stream info"),
            ("08 - blocksize 65536.flac", "block sizes, 0 to 0, are not 16 to 65535"),
            ("09 - blocksize 1.flac", "block sizes, 1 to 1, are not 16 to 65535"),
            ("10 - invalid vorbis comment metadata block.flac", "a Vorbis comment block"),
            ("11 - incorrect metadata block length.flac", "metadata block"),
        ];
        // The uncommon files that refuse, each with words its refusal holds;
        // the rest decode.
        const UNCOMMON_REFUSED: &[(&str, &str)] = &[
            ("01 - changing samplerate.flac", "has a sample rate of 24000 where the stream info gives 32000"),
            ("02 - increasing number of channels.flac", "has 2 channels where the stream info gives 1"),
            ("03 - decreasing number of channels.flac", "has 2 channels where the stream info gives 4"),
            ("04 - changing bitdepth.flac", "has 8 bits a sample where the stream info gives 16"),
            ("11 - file starting with unparsable data.flac", "no fLaC marker and no frame header at byte 0"),
        ];
        let mut checked = 0;
        let mut problems = Vec::new();
        for source in ["flac", "flac-written", "file-type", "skeleton"] {
            for dump in crate::oracle::dumps_of(source, |format| format == "flac") {
                let group = dump.file.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()).unwrap_or("").to_string();
                let name = format!("{source}/{group}/{}", dump.name);
                let data = dump.data();
                checked += 1;
                let refused = FAULTY.iter().chain(UNCOMMON_REFUSED).find(|(file, _)| *file == dump.name && (group == "faulty" || group == "uncommon"));
                let decoded = match (decode(&data), refused) {
                    (Err(why), Some((_, words))) => {
                        if !why.contains(words) {
                            problems.push(format!("{name}: refused for another reason: {why}"));
                        }
                        continue;
                    }
                    (Err(why), None) => {
                        match &dump.error {
                            Some(theirs) if !theirs.contains("unimplemented format") => {}
                            Some(theirs) => problems.push(format!("{name}: {why}; libsndfile reads no FLAC of its depth: {theirs}")),
                            None => problems.push(format!("{name}: {why}")),
                        }
                        continue;
                    }
                    (Ok(decoded), Some((_, words))) => {
                        problems.push(format!("{name}: read to {} samples where it refuses with {words:?}", decoded.samples));
                        continue;
                    }
                    (Ok(decoded), None) => decoded,
                };
                match (&dump.bytes, &dump.error) {
                    (Some((n, sha)), _) => {
                        let ours = crate::oracle::sha256_hex(&decoded.out);
                        if decoded.out.len() != *n || &ours != sha {
                            problems.push(format!("{name}: {} sample bytes hashing to {ours} where libsndfile gives {n} and {sha}", decoded.out.len()));
                        }
                        let layout = (Some(decoded.rate as usize), Some(usize::from(decoded.channels)), Some(usize::from(decoded.container_bits)), Some(decoded.samples as usize));
                        let theirs = (dump.count("rate"), dump.count("channels"), dump.count("bits"), dump.count("frames"));
                        if layout != theirs {
                            problems.push(format!("{name}: a layout of {layout:?} where libsndfile gives {theirs:?}"));
                        }
                    }
                    // libsndfile reads no FLAC at 12, 15, 20 or 32 bits, and
                    // cannot seek one whose stream info gives no total; those
                    // files are checked by their MD5 alone.
                    (None, Some(theirs)) if theirs.contains("unimplemented format") || theirs.contains("psf_fseek") || group == "uncommon" => {}
                    (None, Some(theirs)) => problems.push(format!("{name}: read where libsndfile refuses it: {theirs}")),
                    (None, None) => problems.push(format!("{name}: a dump with neither bytes nor an error")),
                }
                let expected_md5 = if group == "uncommon" && dump.name.starts_with("10 ") { Md5Check::NoStreamInfo } else { Md5Check::Verified };
                if decoded.md5 != expected_md5 {
                    problems.push(format!("{name}: the MD5 check is {:?}", decoded.md5));
                }
                if decoded.read != data.len() {
                    problems.push(format!("{name}: read {} of {} bytes", decoded.read, data.len()));
                }
            }
        }
        assert!(problems.is_empty(), "{} of {checked} files:\n{}", problems.len(), problems.join("\n"));
        assert!(checked >= 100, "{checked} files checked");
    }

    #[test]
    fn a_stream_may_start_at_a_frame_header_or_behind_an_id3_tag() {
        let bare = decode(&EXAMPLE2[0x88..]).expect("decodes");
        assert_eq!((bare.frames.len(), bare.samples, bare.md5, bare.info.is_none()), (2, 19, Md5Check::NoStreamInfo, true));
        assert_eq!(samples16(&bare.out)[..2], [10372, 6070]);
        // A second frame whose rate differs from the first's, its CRCs
        // recomputed so the disagreement is what refuses it.
        let mut changed = EXAMPLE2[0x88..].to_vec();
        changed[0xce - 0x88] = 0x6a;
        changed[0xd2 - 0x88] = crc8(&changed[0xcc - 0x88..0xd2 - 0x88]);
        let crc = crc16(&changed[0xcc - 0x88..0xe1 - 0x88]).to_be_bytes();
        changed[0xe1 - 0x88..0xe3 - 0x88].copy_from_slice(&crc);
        let why = decode(&changed).expect_err("rate change");
        assert!(why.ends_with("has a sample rate of 48000 where the first frame gives 44100"), "{why}");
        let mut tagged = b"ID3\x04\x00\x00\x00\x00\x00\x05hello".to_vec();
        tagged.extend_from_slice(EXAMPLE1);
        let behind = decode(&tagged).expect("decodes");
        assert_eq!((behind.read, behind.frames[0].at), (tagged.len(), 15 + 0x2a));
        assert!(decode(b"ID3\x04\x00\x00\x00\x00\x00\x05helloplain").expect_err("no marker").ends_with("at byte 15"));
    }

    /// A frame header stating eight channels of 65535 samples is refused as
    /// cut short before a sample of it is made, where the bits left cannot
    /// hold its subframes: none after the header; a verbatim subframe of 16
    /// bits a sample; a fixed predictor's residual of one Rice partition.
    #[test]
    fn a_block_the_bits_left_cannot_hold_makes_no_samples() {
        // Fixed blocking, a 16-bit block size after the coded number, 44.1
        // kHz, eight independent channels of 16 bits, frame 0, 65535 samples.
        let mut head = vec![0xFF, 0xF8, 0x79, 0x78, 0x00, 0xFF, 0xFE];
        head.push(crc8(&head));
        // A verbatim subframe's header; a fixed predictor of order 0 and the
        // residual's coding method, partition order and Rice parameter 0.
        for (what, subframe, bit) in [("no subframe", &[][..], 64), ("verbatim", &[0x02][..], 72), ("rice", &[0x10, 0x00, 0x00][..], 82)] {
            let data = [&head[..], subframe].concat();
            let mut channels = Vec::new();
            match frame(&data, 0, None, &mut channels) {
                Ok((header, len)) => panic!("{what}: a frame of {len} bytes read as {header:?}"),
                Err(why) => assert!(why.starts_with(&format!("the data ends at bit {}", data.len() << 3)) && why.contains(&format!("bit {bit}")), "{what}: {why}"),
            }
            let made: Vec<usize> = channels.iter().map(Vec::capacity).collect();
            assert!(made.iter().all(|&n| n == 0), "{what}: {made:?}");
        }
    }
}
