//! 7z, as 7-Zip's format description lays it out: a signature header that
//! points at the header, which may itself be packed as a stream the archive
//! describes; the header's pack, unpack and substream information, its
//! folders of coders bound into chains, and its files. Every member is read
//! through its folder's coders, LZMA, LZMA2, BCJ x86, delta and copy, and
//! checked against its CRC-32; any other coder, and any member or header
//! encrypted with 7zAES, is refused by name.

use crate::archive::{Member, Opened};
use crate::lzma::{self, FirstByte};

const MAGIC: &[u8] = b"7z\xBC\xAF\x27\x1C";

const END: u64 = 0x00;
const HEADER: u64 = 0x01;
const ARCHIVE_PROPERTIES: u64 = 0x02;
const ADDITIONAL_STREAMS_INFO: u64 = 0x03;
const MAIN_STREAMS_INFO: u64 = 0x04;
const FILES_INFO: u64 = 0x05;
const PACK_INFO: u64 = 0x06;
const UNPACK_INFO: u64 = 0x07;
const SUBSTREAMS_INFO: u64 = 0x08;
const SIZE: u64 = 0x09;
const CRC: u64 = 0x0A;
const FOLDER: u64 = 0x0B;
const CODERS_UNPACK_SIZE: u64 = 0x0C;
const NUM_UNPACK_STREAM: u64 = 0x0D;
const EMPTY_STREAM: u64 = 0x0E;
const EMPTY_FILE: u64 = 0x0F;
const NAME: u64 = 0x11;
const ENCODED_HEADER: u64 = 0x17;

const AES: &[u8] = &[0x06, 0xF1, 0x07, 0x01];

/// Whether `bytes` open a 7z archive: the magic and a major version of 0.
#[must_use]
pub fn is_7z(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC) && bytes.get(6) == Some(&0)
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

fn u64_le(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(*b.get(at..)?.first_chunk::<8>()?))
}

/// `n` as a byte count, where it fits one.
fn count_of(n: u64, what: &str) -> Result<usize, String> {
    match usize::try_from(n) {
        Ok(n) => Ok(n),
        Err(too_wide) => Err(format!("{what} of {n}, past any archive ({too_wide})")),
    }
}

/// The signature header: where the header is and how big.
#[derive(Debug)]
struct Start {
    minor: u8,
    header_at: usize,
    header_len: usize,
    header_crc: u32,
}

fn start(bytes: &[u8]) -> Result<Start, String> {
    if !is_7z(bytes) {
        return Err("no 7z signature at byte 0".to_string());
    }
    let Some(head) = bytes.get(..32) else {
        return Err(format!("a signature header of {} bytes, under 32", bytes.len()));
    };
    let minor = head[7];
    let (Some(stored), Some(offset), Some(len), Some(header_crc)) = (u32_le(head, 8), u64_le(head, 12), u64_le(head, 20), u32_le(head, 28)) else {
        return Err("a signature header cut short".to_string());
    };
    if stored != crate::inflate::crc32(&head[12..32]) {
        return Err("a signature header whose CRC-32 its fields do not match".to_string());
    }
    let offset = count_of(offset, "a header offset")?;
    let header_len = count_of(len, "a header size")?;
    let Some(header_at) = offset.checked_add(32) else {
        return Err("a signature header that places the header past any file".to_string());
    };
    Ok(Start { minor, header_at, header_len, header_crc })
}

/// Where the archive ends: after the header the signature header points at.
#[must_use]
pub fn extent(bytes: &[u8]) -> Option<usize> {
    let s = match start(bytes) {
        Ok(s) => s,
        Err(_no_header) => return None,
    };
    s.header_at.checked_add(s.header_len).filter(|&end| end <= bytes.len())
}

/// A reader over the header's bytes.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self, what: &str) -> Result<u8, String> {
        let Some(&b) = self.data.get(self.pos) else {
            return Err(format!("the header is cut short at {what}"));
        };
        self.pos += 1;
        Ok(b)
    }

    fn bytes(&mut self, n: usize, what: &str) -> Result<&'a [u8], String> {
        let Some(slice) = self.data.get(self.pos..self.pos.saturating_add(n)) else {
            return Err(format!("the header is cut short at {what}"));
        };
        self.pos += n;
        Ok(slice)
    }

    /// A 7z number: the leading one bits of the first byte count the bytes
    /// after it, which hold the low part, the rest of the first byte the
    /// high part.
    fn number(&mut self, what: &str) -> Result<u64, String> {
        let first = self.byte(what)?;
        let mut mask = 0x80u8;
        let mut value = 0u64;
        for i in 0..8 {
            if first & mask == 0 {
                let high = u64::from(first & (mask - 1));
                return Ok(value | (high << (8 * i)));
            }
            value |= u64::from(self.byte(what)?) << (8 * i);
            mask >>= 1;
        }
        Ok(value)
    }

    fn count(&mut self, what: &str) -> Result<usize, String> {
        let n = self.number(what)?;
        count_of(n, what)
    }

    /// The header's bytes not yet read.
    fn left(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// `n` things still to read of `each` bytes or more, held to the bytes
    /// left: a count the header cannot hold is cut short before a store is
    /// made for it.
    fn held(&self, n: usize, each: usize, what: &str) -> Result<(), String> {
        if n > self.left() / each {
            return Err(format!("the header is cut short at {what}"));
        }
        Ok(())
    }

    /// A count of things that each take a byte of the header or more after
    /// it, held to the bytes left.
    fn held_count(&mut self, what: &str) -> Result<usize, String> {
        let n = self.count(what)?;
        self.held(n, 1, what)?;
        Ok(n)
    }

    fn u32(&mut self, what: &str) -> Result<u32, String> {
        let b = self.bytes(4, what)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// `n` bits, high bit of each byte first.
    fn bits(&mut self, n: usize, what: &str) -> Result<Vec<bool>, String> {
        let bytes = self.bytes(n.div_ceil(8), what)?;
        Ok((0..n).map(|i| bytes[i / 8] & (0x80 >> (i % 8)) != 0).collect())
    }

    /// Which of `n` optional values of `each` bytes are present: all where the
    /// first byte says so, else those a bit vector marks. Where all are, the
    /// values follow, so a count the bytes left cannot hold is cut short
    /// before its store is made.
    fn defined(&mut self, n: usize, each: usize, what: &str) -> Result<Vec<bool>, String> {
        if self.byte(what)? != 0 {
            self.held(n, each, what)?;
            return Ok(vec![true; n]);
        }
        self.bits(n, what)
    }

    /// `n` optional CRC-32s.
    fn digests(&mut self, n: usize, what: &str) -> Result<Vec<Option<u32>>, String> {
        let defined = self.defined(n, 4, what)?;
        let mut out = Vec::with_capacity(n);
        for is_defined in defined {
            out.push(if is_defined { Some(self.u32(what)?) } else { None });
        }
        Ok(out)
    }
}

/// One coder of a folder.
#[derive(Clone, Debug)]
struct Coder {
    id: Vec<u8>,
    in_streams: usize,
    out_streams: usize,
    props: Vec<u8>,
}

impl Coder {
    /// The coder's name as 7-Zip lists it.
    fn name(&self) -> String {
        let name = match self.id.as_slice() {
            [0x00] => "Copy",
            [0x21] => "LZMA2",
            [0x03] => "Delta",
            [0x03, 0x01, 0x01] => "LZMA",
            [0x03, 0x03, 0x01, 0x03] => "BCJ",
            [0x03, 0x03, 0x01, 0x1B] => "BCJ2",
            [0x03, 0x03, 0x02, 0x05] => "PPC",
            [0x03, 0x03, 0x04, 0x01] => "IA64",
            [0x03, 0x03, 0x05, 0x01] => "ARM",
            [0x03, 0x03, 0x07, 0x01] => "ARMT",
            [0x03, 0x03, 0x08, 0x05] => "SPARC",
            [0x0A] => "ARM64",
            [0x0B] => "RISCV",
            [0x03, 0x04, 0x01] => "PPMd",
            [0x04, 0x01, 0x08] => "Deflate",
            [0x04, 0x01, 0x09] => "Deflate64",
            [0x04, 0x02, 0x02] => "BZip2",
            [0x06, 0xF1, 0x07, 0x01] => "7zAES",
            [0x04, 0xF7, 0x11, 0x01] => "ZSTD",
            [0x04, 0xF7, 0x11, 0x02] => "BROTLI",
            [0x04, 0xF7, 0x11, 0x04] => "LZ4",
            _ => return self.id.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(""),
        };
        name.to_string()
    }
}

/// One folder: a chain of coders over its packed streams.
#[derive(Clone, Debug, Default)]
struct Folder {
    coders: Vec<Coder>,
    /// Each pair binds a coder's in stream, by its index over the folder, to
    /// another coder's out stream.
    bind_pairs: Vec<(usize, usize)>,
    /// The in streams, by their index over the folder, that packed streams
    /// feed, in the order the packed streams come.
    packed: Vec<usize>,
    /// One size an out stream over the folder.
    unpack_sizes: Vec<u64>,
    crc: Option<u32>,
}

impl Folder {
    fn out_total(&self) -> usize {
        self.coders.iter().map(|c| c.out_streams).sum()
    }

    fn in_total(&self) -> usize {
        self.coders.iter().map(|c| c.in_streams).sum()
    }

    /// The out stream no bind pair takes, the folder's own output.
    fn main_out(&self) -> Result<usize, String> {
        match (0..self.out_total()).find(|&o| !self.bind_pairs.iter().any(|&(_, out)| out == o)) {
            Some(out) => Ok(out),
            None => Err("a folder with no unbound out stream".to_string()),
        }
    }

    fn unpack_size(&self) -> Result<u64, String> {
        let main = self.main_out()?;
        match self.unpack_sizes.get(main) {
            Some(&size) => Ok(size),
            None => Err("a folder with no size for its output".to_string()),
        }
    }

    /// The coder that writes out stream `out`.
    fn coder_of_out(&self, out: usize) -> Result<usize, String> {
        let mut base = 0;
        for (k, c) in self.coders.iter().enumerate() {
            if out < base + c.out_streams {
                return Ok(k);
            }
            base += c.out_streams;
        }
        Err(format!("an out stream {out} of no coder"))
    }

    /// The first in stream of coder `k`, by its index over the folder.
    fn in_base(&self, k: usize) -> usize {
        self.coders[..k].iter().map(|c| c.in_streams).sum()
    }

    fn method_names(&self) -> String {
        self.coders.iter().map(Coder::name).collect::<Vec<_>>().join(",")
    }
}

/// What the streams information says: where the packed streams are, the
/// folders, and how each folder's output divides into members.
#[derive(Clone, Debug, Default)]
struct Streams {
    pack_pos: u64,
    pack_sizes: Vec<u64>,
    folders: Vec<Folder>,
    /// One list a folder: the sizes of its substreams.
    substreams: Vec<Vec<u64>>,
    /// One list a folder: the CRC-32 of each substream, where known.
    sub_crcs: Vec<Vec<Option<u32>>>,
}

fn pack_info(r: &mut Reader<'_>, streams: &mut Streams) -> Result<(), String> {
    streams.pack_pos = r.number("the pack position")?;
    let count = r.held_count("the packed stream count")?;
    loop {
        match r.number("pack info")? {
            END => return Ok(()),
            SIZE => {
                streams.pack_sizes = (0..count).map(|_| r.number("a packed stream size")).collect::<Result<_, _>>()?;
            }
            CRC => {
                r.digests(count, "the packed streams' CRCs")?;
            }
            other => return Err(format!("a pack info property of {other:#x}, which 7z does not define")),
        }
    }
}

fn folder(r: &mut Reader<'_>) -> Result<Folder, String> {
    let count = r.count("the coder count")?;
    if count == 0 || count > 64 {
        return Err(format!("a folder of {count} coders"));
    }
    let mut f = Folder::default();
    for _ in 0..count {
        let flags = r.byte("a coder's flags")?;
        if flags & 0x80 != 0 {
            return Err("a coder with alternative methods, which 7z no longer defines".to_string());
        }
        let id = r.bytes(usize::from(flags & 0x0F), "a coder id")?.to_vec();
        let (in_streams, out_streams) = if flags & 0x10 != 0 { (r.count("a coder's in stream count")?, r.count("a coder's out stream count")?) } else { (1, 1) };
        let props = if flags & 0x20 != 0 {
            let n = r.count("a coder's properties size")?;
            r.bytes(n, "a coder's properties")?.to_vec()
        } else {
            Vec::new()
        };
        f.coders.push(Coder { id, in_streams, out_streams, props });
    }
    let out_total = f.out_total();
    let in_total = f.in_total();
    if out_total == 0 || in_total == 0 {
        return Err("a folder whose coders have no streams".to_string());
    }
    for _ in 0..out_total - 1 {
        let in_index = r.count("a bind pair's in stream")?;
        let out_index = r.count("a bind pair's out stream")?;
        if in_index >= in_total || out_index >= out_total {
            return Err("a bind pair naming a stream the folder does not have".to_string());
        }
        f.bind_pairs.push((in_index, out_index));
    }
    let packed = in_total - (out_total - 1);
    if packed == 1 {
        let Some(free) = (0..in_total).find(|&i| !f.bind_pairs.iter().any(|&(bound, _)| bound == i)) else {
            return Err("a folder whose every in stream is bound".to_string());
        };
        f.packed.push(free);
    } else {
        for _ in 0..packed {
            let index = r.count("a packed stream's in stream")?;
            if index >= in_total {
                return Err("a packed stream naming an in stream the folder does not have".to_string());
            }
            f.packed.push(index);
        }
    }
    Ok(f)
}

fn unpack_info(r: &mut Reader<'_>, streams: &mut Streams) -> Result<(), String> {
    if r.number("unpack info")? != FOLDER {
        return Err("unpack info that does not open with its folders".to_string());
    }
    let count = r.held_count("the folder count")?;
    if r.byte("the folders' external flag")? != 0 {
        return Err("folders stored in another stream, which 7z no longer writes".to_string());
    }
    streams.folders = (0..count).map(|_| folder(r)).collect::<Result<_, _>>()?;
    if r.number("unpack info")? != CODERS_UNPACK_SIZE {
        return Err("unpack info without the coders' unpack sizes".to_string());
    }
    for f in &mut streams.folders {
        f.unpack_sizes = (0..f.out_total()).map(|_| r.number("an unpack size")).collect::<Result<_, _>>()?;
    }
    loop {
        match r.number("unpack info")? {
            END => break,
            CRC => {
                let crcs = r.digests(count, "the folders' CRCs")?;
                for (f, crc) in streams.folders.iter_mut().zip(crcs) {
                    f.crc = crc;
                }
            }
            other => return Err(format!("an unpack info property of {other:#x}, which 7z does not define")),
        }
    }
    // Without substream information, each folder is one member of its whole
    // size.
    streams.substreams = streams.folders.iter().map(|f| f.unpack_size().map(|s| vec![s])).collect::<Result<_, _>>()?;
    streams.sub_crcs = streams.folders.iter().map(|f| vec![f.crc]).collect();
    Ok(())
}

fn substreams_info(r: &mut Reader<'_>, streams: &mut Streams) -> Result<(), String> {
    let folders = streams.folders.len();
    let mut counts = vec![1usize; folders];
    let mut property = r.number("substreams info")?;
    if property == NUM_UNPACK_STREAM {
        // Each count takes a byte, and each substream past a folder's first
        // states its size, a byte at least: the counts together are held to
        // the bytes left where they begin.
        let left = r.left();
        let mut stated = 0usize;
        counts = (0..folders)
            .map(|_| {
                let n = r.count("a folder's substream count")?;
                stated = stated.saturating_add(n);
                if stated > left {
                    return Err("the header is cut short at a folder's substream count".to_string());
                }
                Ok(n)
            })
            .collect::<Result<_, _>>()?;
        property = r.number("substreams info")?;
    }
    let mut sizes: Vec<Vec<u64>> = Vec::with_capacity(folders);
    let sizes_given = property == SIZE;
    for (f, &n) in streams.folders.iter().zip(&counts) {
        let total = f.unpack_size()?;
        if n == 0 {
            sizes.push(Vec::new());
            continue;
        }
        let mut given = Vec::with_capacity(n);
        let mut sum = 0u64;
        if sizes_given {
            for _ in 0..n - 1 {
                let s = r.number("a substream size")?;
                sum = match sum.checked_add(s) {
                    Some(sum) => sum,
                    None => return Err("substream sizes past any size".to_string()),
                };
                given.push(s);
            }
        }
        if sum > total {
            return Err(format!("substreams of {sum} bytes in a folder of {total}"));
        }
        given.push(total - sum);
        sizes.push(given);
    }
    if sizes_given {
        property = r.number("substreams info")?;
    }
    let mut crcs: Vec<Vec<Option<u32>>> = streams.folders.iter().zip(&counts).map(|(f, &n)| if n == 1 { vec![f.crc] } else { vec![None; n] }).collect();
    loop {
        match property {
            END => break,
            CRC => {
                let unknown: usize = streams.folders.iter().zip(&counts).map(|(f, &n)| if n == 1 && f.crc.is_some() { 0 } else { n }).sum();
                let digests = r.digests(unknown, "the substreams' CRCs")?;
                let mut next = digests.into_iter();
                for (f, (&n, list)) in streams.folders.iter().zip(counts.iter().zip(crcs.iter_mut())) {
                    if n == 1 && f.crc.is_some() {
                        continue;
                    }
                    for slot in list.iter_mut() {
                        *slot = next.next().flatten();
                    }
                }
            }
            other => return Err(format!("a substreams property of {other:#x}, which 7z does not define")),
        }
        property = r.number("substreams info")?;
    }
    streams.substreams = sizes;
    streams.sub_crcs = crcs;
    Ok(())
}

fn streams_info(r: &mut Reader<'_>) -> Result<Streams, String> {
    let mut streams = Streams::default();
    loop {
        match r.number("streams info")? {
            END => return Ok(streams),
            PACK_INFO => pack_info(r, &mut streams)?,
            UNPACK_INFO => unpack_info(r, &mut streams)?,
            SUBSTREAMS_INFO => substreams_info(r, &mut streams)?,
            other => return Err(format!("a streams info property of {other:#x}, which 7z does not define")),
        }
    }
}

/// One file of the archive.
#[derive(Clone, Debug)]
struct File {
    name: String,
    has_stream: bool,
    is_dir: bool,
}

fn files_info(r: &mut Reader<'_>) -> Result<Vec<File>, String> {
    let count = r.held_count("the file count")?;
    let mut names: Vec<String> = Vec::new();
    let mut empty_stream = vec![false; count];
    let mut empty_file: Vec<bool> = Vec::new();
    loop {
        let property = r.number("files info")?;
        if property == END {
            break;
        }
        let size = r.count("a file property's size")?;
        let body = r.bytes(size, "a file property")?;
        let mut inner = Reader { data: body, pos: 0 };
        match property {
            EMPTY_STREAM => empty_stream = inner.bits(count, "the empty stream bits")?,
            EMPTY_FILE => {
                let empties = empty_stream.iter().filter(|&&e| e).count();
                empty_file = inner.bits(empties, "the empty file bits")?;
            }
            NAME => {
                if inner.byte("the names' external flag")? != 0 {
                    return Err("names stored in another stream, which 7z no longer writes".to_string());
                }
                let (pairs, _odd_byte) = body[1..].as_chunks::<2>();
                let units: Vec<u16> = pairs.iter().map(|c| u16::from_le_bytes(*c)).collect();
                for piece in units.split(|&u| u == 0) {
                    if names.len() == count {
                        break;
                    }
                    names.push(String::from_utf16_lossy(piece).replace('\\', "/"));
                }
            }
            _ => {}
        }
    }
    if names.len() != count {
        return Err(format!("{} names for {count} files", names.len()));
    }
    let mut files = Vec::with_capacity(count);
    let mut empties = 0usize;
    for (name, &empty) in names.into_iter().zip(&empty_stream) {
        let is_dir = empty && empty_file.get(empties) != Some(&true);
        if empty {
            empties += 1;
        }
        files.push(File { name, has_stream: !empty, is_dir });
    }
    Ok(files)
}

/// The header proper: its main streams and its files.
struct Header {
    streams: Streams,
    files: Vec<File>,
}

fn header(r: &mut Reader<'_>) -> Result<Header, String> {
    let mut streams = Streams::default();
    let mut files = Vec::new();
    loop {
        match r.number("the header")? {
            END => return Ok(Header { streams, files }),
            ARCHIVE_PROPERTIES => loop {
                let kind = r.number("an archive property")?;
                if kind == END {
                    break;
                }
                let size = r.count("an archive property's size")?;
                r.bytes(size, "an archive property")?;
            },
            ADDITIONAL_STREAMS_INFO => {
                streams_info(r)?;
            }
            MAIN_STREAMS_INFO => streams = streams_info(r)?,
            FILES_INFO => files = files_info(r)?,
            other => return Err(format!("a header property of {other:#x}, which 7z does not define")),
        }
    }
}

/// The bytes of packed stream `index` in the archive.
fn packed_bytes<'a>(bytes: &'a [u8], streams: &Streams, index: usize) -> Result<&'a [u8], String> {
    let Some(&size) = streams.pack_sizes.get(index) else {
        return Err(format!("packed stream {index} has no size"));
    };
    let before: u64 = streams.pack_sizes[..index].iter().sum();
    let past = format!("packed stream {index} reaches past the end of the archive");
    let Some(start) = 32u64.checked_add(streams.pack_pos).and_then(|s| s.checked_add(before)) else {
        return Err(past);
    };
    let Some(end) = start.checked_add(size) else {
        return Err(past);
    };
    let start = count_of(start, "a packed stream's start")?;
    let end = count_of(end, "a packed stream's end")?;
    match bytes.get(start..end) {
        Some(slice) => Ok(slice),
        None => Err(past),
    }
}

/// The output of out stream `out` of `folder`, its coders run over the packed
/// streams `packed` and over one another as the bind pairs say.
fn out_stream(folder: &Folder, packed: &[&[u8]], out: usize) -> Result<Vec<u8>, String> {
    let k = folder.coder_of_out(out)?;
    let coder = &folder.coders[k];
    let name = coder.name();
    if coder.in_streams != 1 || coder.out_streams != 1 {
        return Err(format!("the {name} coder, which is not read"));
    }
    let in_index = folder.in_base(k);
    let input: Vec<u8> = match folder.bind_pairs.iter().find(|&&(bound, _)| bound == in_index) {
        Some(&(_, from)) => out_stream(folder, packed, from)?,
        None => {
            let Some(p) = folder.packed.iter().position(|&i| i == in_index) else {
                return Err(format!("the {name} coder's input is neither packed nor bound"));
            };
            let Some(stream) = packed.get(p) else {
                return Err(format!("the {name} coder's packed stream {p} is missing"));
            };
            stream.to_vec()
        }
    };
    let size = folder.unpack_sizes[out];
    let output = match coder.id.as_slice() {
        [0x00] => input,
        [0x21] => {
            let [dict] = coder.props.as_slice() else {
                return Err(format!("LZMA2 properties of {} bytes, not 1", coder.props.len()));
            };
            let decoded = lzma::decode_lzma2(&input, lzma::dictionary_size(*dict)?).map_err(|why| format!("LZMA2: {why}"))?;
            decoded.bytes.into_vec()
        }
        [0x03, 0x01, 0x01] => {
            let [props, d0, d1, d2, d3] = coder.props.as_slice() else {
                return Err(format!("LZMA properties of {} bytes, not 5", coder.props.len()));
            };
            let dict = u32::from_le_bytes([*d0, *d1, *d2, *d3]);
            let decoded = lzma::decode_lzma1(&input, lzma::Properties::from_byte(*props)?, dict, Some(size), FirstByte::Zero).map_err(|why| format!("LZMA: {why}"))?;
            decoded.bytes.into_vec()
        }
        [0x03, 0x03, 0x01, 0x03] => {
            let mut data = input;
            lzma::undo_x86(&mut data, 0);
            data
        }
        [0x03] => {
            let distance = match coder.props.as_slice() {
                [] => 1,
                [d] => usize::from(*d) + 1,
                _ => return Err(format!("delta properties of {} bytes, not 1", coder.props.len())),
            };
            let mut data = input;
            lzma::undo_delta(&mut data, distance);
            data
        }
        id if id == AES => return Err("7zAES encryption, which is not read".to_string()),
        _ => return Err(format!("the {name} coder, which is not read")),
    };
    if output.len() as u64 != size {
        return Err(format!("the {name} coder makes {} bytes where the folder states {size}", output.len()));
    }
    Ok(output)
}

/// The whole output of folder `f`, whose packed streams start at pack stream
/// `pack_base`.
fn folder_output(bytes: &[u8], streams: &Streams, f: usize, pack_base: usize) -> Result<Vec<u8>, String> {
    let folder = &streams.folders[f];
    let packed: Vec<&[u8]> = (0..folder.packed.len()).map(|k| packed_bytes(bytes, streams, pack_base + k)).collect::<Result<_, _>>()?;
    out_stream(folder, &packed, folder.main_out()?)
}

/// The header, unpacked where the signature header points at an encoded one.
fn read_header(bytes: &[u8]) -> Result<(Start, Header), String> {
    let s = start(bytes)?;
    let Some(raw) = bytes.get(s.header_at..s.header_at.saturating_add(s.header_len)) else {
        return Err(format!("a header of {} bytes at byte {}, past the end of the archive", s.header_len, s.header_at));
    };
    if crate::inflate::crc32(raw) != s.header_crc {
        return Err("a header whose CRC-32 its bytes do not match".to_string());
    }
    let mut held = raw.to_vec();
    for _ in 0..4 {
        let mut r = Reader { data: &held, pos: 0 };
        match r.number("the header's kind")? {
            HEADER => return Ok((s, header(&mut r)?)),
            ENCODED_HEADER => {
                let streams = streams_info(&mut r)?;
                let Some(first) = streams.folders.first() else {
                    return Err("an encoded header with no folder".to_string());
                };
                if first.coders.iter().any(|c| c.id == AES) {
                    return Err("a header encrypted with 7zAES, which is not read".to_string());
                }
                let unpacked = folder_output(bytes, &streams, 0, 0).map_err(|why| format!("the encoded header: {why}"))?;
                if let Some(crc) = first.crc
                    && crc != crate::inflate::crc32_across_cores(&unpacked)
                {
                    return Err("an encoded header whose CRC-32 its bytes do not match".to_string());
                }
                held = unpacked;
            }
            other => return Err(format!("a header opening with {other:#x}, where 7z writes a header or an encoded header")),
        }
    }
    Err("a header encoded more than four deep".to_string())
}

/// What the archive says of itself, for detection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// The minor version of the format, the major being 0.
    pub version: u8,
    /// How many files the header lists, directories among them.
    pub files: usize,
    /// The first folder's coders, as 7-Zip names them, joined with commas.
    pub methods: String,
    /// Whether the header itself is encrypted, so nothing of it is read.
    pub header_encrypted: bool,
    /// Whether the header or any folder is encrypted with 7zAES.
    pub encrypted: bool,
}

/// What `bytes` say of themselves as a 7z archive.
///
/// # Errors
///
/// No signature, a signature header or a header that is cut short or fails
/// its CRC-32, or a header this reader cannot walk, each saying what.
pub fn info(bytes: &[u8]) -> Result<Info, String> {
    match read_header(bytes) {
        Ok((s, h)) => {
            let methods = match h.streams.folders.first() {
                Some(first) => first.method_names(),
                None => String::new(),
            };
            let encrypted = h.streams.folders.iter().any(|f| f.coders.iter().any(|c| c.id == AES));
            Ok(Info { version: s.minor, files: h.files.len(), methods, header_encrypted: false, encrypted })
        }
        Err(why) if why.starts_with("a header encrypted") => {
            Ok(Info { version: start(bytes)?.minor, files: 0, methods: "7zAES".to_string(), header_encrypted: true, encrypted: true })
        }
        Err(why) => Err(why),
    }
}

/// The members of the 7z archive `bytes`: every file with a stream, read
/// through its folder's coders and checked against its CRC-32, and every
/// empty file; a directory is no member. A member whose coders are not read,
/// or whose bytes do not match their CRC-32, is an error naming it.
///
/// # Errors
///
/// What [`info`] refuses, and a header that is encrypted.
pub fn members(bytes: &[u8]) -> Result<Opened, String> {
    let (_, h) = read_header(bytes)?;
    let streams = &h.streams;
    let mut opened = Opened { kind: "7z", members: Vec::new(), errors: Vec::new() };
    let mut with_stream = h.files.iter().filter(|f| f.has_stream);
    let mut pack_base = 0usize;
    for (f, folder) in streams.folders.iter().enumerate() {
        let sizes = &streams.substreams[f];
        let crcs = &streams.sub_crcs[f];
        // The folder's files share its decoded bytes.
        let output = folder_output(bytes, streams, f, pack_base).map(crate::spill::Bytes::from);
        pack_base += folder.packed.len();
        let mut at = 0usize;
        for (k, &size) in sizes.iter().enumerate() {
            let Some(file) = with_stream.next() else {
                return Err("more substreams than files with a stream".to_string());
            };
            if size == 0 {
                opened.members.push(Member { path: file.name.clone(), bytes: crate::spill::Bytes::default(), fields: Vec::new() });
                continue;
            }
            let output = match &output {
                Ok(output) => output,
                Err(why) => {
                    opened.errors.push(format!("{}: {why}", file.name));
                    continue;
                }
            };
            let size = match usize::try_from(size) {
                Ok(size) => size,
                Err(too_wide) => {
                    opened.errors.push(format!("{}: a size of {size} bytes, past any archive ({too_wide})", file.name));
                    continue;
                }
            };
            let run = at..at + size;
            let Some(data) = output.get(run.clone()) else {
                opened.errors.push(format!("{}: {size} bytes at {at} of a folder of {}", file.name, output.len()));
                at += size;
                continue;
            };
            at += size;
            if let Some(crc) = crcs.get(k).copied().flatten()
                && crc != crate::inflate::crc32_across_cores(data)
            {
                opened.errors.push(format!("{}: a CRC-32 its bytes do not match", file.name));
                continue;
            }
            opened.members.push(Member { path: file.name.clone(), bytes: output.run(run), fields: Vec::new() });
        }
    }
    if with_stream.next().is_some() {
        return Err("more files with a stream than substreams".to_string());
    }
    for file in h.files.iter().filter(|f| !f.has_stream && !f.is_dir) {
        opened.members.push(Member { path: file.name.clone(), bytes: crate::spill::Bytes::default(), fields: Vec::new() });
    }
    Ok(opened)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_take_as_many_bytes_as_their_first_byte_says() {
        let mut r = Reader { data: &[0x7F, 0x80, 0x01, 0xC0, 0x02, 0x03, 0xFF, 1, 2, 3, 4, 5, 6, 7, 8], pos: 0 };
        assert_eq!(r.number("a").expect("one byte"), 0x7F);
        assert_eq!(r.number("b").expect("two bytes"), 0x01);
        assert_eq!(r.number("c").expect("three bytes"), 0x0302);
        assert_eq!(r.number("d").expect("nine bytes"), 0x0807_0605_0403_0201);
        assert!(r.number("e").is_err());
    }

    /// Every 7z archive the corpus holds, and every variant the oracle writes,
    /// gives the members py7zr gives where its coders are read, and refuses
    /// each member by its coder's name where they are not; an encrypted
    /// archive is refused as py7zr refuses it.
    #[test]
    fn every_corpus_7z_archive_walks_as_the_oracle_walks_it() {
        const READ: [&str; 5] = ["LZMA2", "LZMA", "BCJ", "Delta", "Copy"];
        let mut checked = 0;
        for source in ["7z-written", "file-type"] {
            for dump in crate::oracle::dumps_of(source, |format| format == "7z") {
                let data = dump.data();
                let name = format!("{source}/{}", dump.name);
                let readable = dump.methods.split(',').filter(|m| !m.is_empty()).all(|m| READ.iter().any(|r| r.eq_ignore_ascii_case(m)));
                let encrypted = dump.error.is_some();
                match members(&data) {
                    Err(why) => assert!(encrypted && why.contains("7zAES"), "{name}: {why}"),
                    Ok(opened) if encrypted => {
                        // py7zr needs a password: every member with bytes is an error
                        // naming 7zAES, and a member of no bytes needs no coder.
                        assert!(!opened.errors.is_empty() && opened.errors.iter().all(|e| e.contains("7zAES")), "{name}: {opened:?}");
                        assert!(opened.members.iter().all(|m| m.bytes.is_empty()), "{name}: {opened:?}");
                    }
                    Ok(opened) => {
                        // py7zr leaves the delta filter out of its method names, so
                        // every coder it names must be among the ones read here.
                        let found = info(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
                        let named: Vec<String> = found.methods.split(',').map(str::to_uppercase).collect();
                        for coder in dump.methods.split(',').filter(|m| !m.is_empty()) {
                            assert!(named.contains(&coder.to_uppercase()), "{name}: the coders {named:?} without {coder}");
                        }
                        let files: Vec<&crate::oracle::DumpMember> = dump.members.iter().filter(|m| m.bytes.is_some()).collect();
                        if readable {
                            assert!(opened.errors.is_empty(), "{name}: {:?}", opened.errors);
                            assert_eq!(opened.members.len(), files.len(), "{name}: the member count");
                            for (member, want) in opened.members.iter().zip(&files) {
                                let (n, sha) = want.bytes.as_ref().expect("a file member");
                                assert_eq!((&member.path, member.bytes.len(), &crate::oracle::sha256_hex(&member.bytes)), (&want.name, *n, sha), "{name}");
                            }
                        } else {
                            // A member of no bytes needs no coder; every other is
                            // refused by the coder's name.
                            let with_bytes = files.iter().filter(|m| m.bytes.as_ref().is_some_and(|(n, _)| *n > 0)).count();
                            assert_eq!(opened.errors.len(), with_bytes, "{name}: one refusal a member with bytes: {:?}", opened.errors);
                            assert!(opened.errors.iter().all(|e| e.contains("which is not read")), "{name}: {:?}", opened.errors);
                            assert_eq!(opened.members.len(), files.len() - with_bytes, "{name}: the members of no bytes");
                        }
                    }
                }
                checked += 1;
            }
        }
        assert!(checked >= 15, "{checked} archives checked");
    }

    #[test]
    fn the_signature_header_is_checked_and_names_the_extent() {
        assert!(!is_7z(b"7z\xBC\xAF\x27\x1C\x01\x04"));
        assert_eq!(start(b"plain").expect_err("magic"), "no 7z signature at byte 0");
        let mut head = vec![0u8; 32];
        head[..6].copy_from_slice(MAGIC);
        head[7] = 4;
        head[12] = 8;
        head[20] = 3;
        let crc = crate::inflate::crc32(&head[12..32]).to_le_bytes();
        head[8..12].copy_from_slice(&crc);
        head.extend_from_slice(&[0u8; 8]);
        head.extend_from_slice(&[1, 0, 0]);
        assert_eq!(extent(&head), Some(32 + 8 + 3));
        assert_eq!(extent(&head[..40]), None);
        head[9] ^= 1;
        assert_eq!(start(&head).expect_err("crc"), "a signature header whose CRC-32 its fields do not match");
    }

    /// One round of where a read of a 7z archive spends its time over the
    /// file `TREX_7Z_FIXTURE` names, for a runner that calls it once a round:
    /// every member read, and a copy of the archive's bytes as the control,
    /// in an order the round `TREX_ROUND` names rotates. Each arm prints its
    /// milliseconds.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_7Z_FIXTURE and TREX_ROUND"]
    fn where_a_read_spends_its_time() {
        let path = std::env::var("TREX_7Z_FIXTURE").expect("TREX_7Z_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let data = std::fs::read(&path).expect("the fixture reads");
        let opened = members(&data).expect("reads");
        assert!(opened.errors.is_empty(), "{path}: {:?}", opened.errors);
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 2] = [
            ("members", Box::new(|| drop(std::hint::black_box(members(&data).expect("reads"))))),
            ("copy", Box::new(|| drop(std::hint::black_box(data.clone())))),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// A 7z archive whose header is `header`, behind a signature header that
    /// points at it and carries its CRC-32.
    fn archive_of(header: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; 32];
        out[..6].copy_from_slice(MAGIC);
        out[7] = 4;
        out[20..28].copy_from_slice(&(header.len() as u64).to_le_bytes());
        out[28..32].copy_from_slice(&crate::inflate::crc32(header).to_le_bytes());
        let crc = crate::inflate::crc32(&out[12..32]).to_le_bytes();
        out[8..12].copy_from_slice(&crc);
        out.extend_from_slice(header);
        out
    }

    /// A count the header cannot hold is refused as cut short before a store
    /// is made for it: the packed streams, a folder's substreams and the
    /// files, each stated as 2^64 - 1 in a header of a few bytes, and
    /// CRC-32s said to be all present where the bytes left hold fewer.
    #[test]
    fn a_count_the_header_cannot_hold_is_cut_short_before_its_store() {
        let most = [0xFF; 9];
        // The header, the main streams, and the pack position 0.
        let packed = [&[0x01, 0x04, 0x06, 0x00][..], &most, &[0x0A, 0x01]].concat();
        // One folder of one Copy coder making 5 bytes, then the substreams.
        let substreams = [&[0x01, 0x04, 0x07, 0x0B, 0x01, 0x00, 0x01, 0x01, 0x00, 0x0C, 0x05, 0x00, 0x08, 0x0D][..], &most, &[0x00, 0x00, 0x00]].concat();
        let files = [&[0x01, 0x05][..], &most].concat();
        for (what, header) in [("the packed stream count", packed), ("a folder's substream count", substreams), ("the file count", files)] {
            match members(&archive_of(&header)) {
                Ok(opened) => panic!("{what}: an archive of {} header bytes opened as {opened:?}", header.len()),
                // Where `usize` has 32 bits, the count does not fit one and is
                // refused as past any archive before the bytes are counted.
                Err(why) if usize::BITS < 64 => assert!(why.starts_with(&format!("{what} of {}, past any archive", u64::MAX)), "{why}"),
                Err(why) => assert_eq!(why, format!("the header is cut short at {what}")),
            }
        }
        let mut r = Reader { data: &[0x01, 0, 0, 0, 0], pos: 0 };
        match r.digests(2, "the CRCs") {
            Ok(digests) => panic!("two CRC-32s read from four bytes: {digests:?}"),
            Err(why) => assert_eq!(why, "the header is cut short at the CRCs"),
        }
        let mut r = Reader { data: &[0x01], pos: 0 };
        match r.digests(usize::MAX, "the CRCs") {
            Ok(digests) => panic!("{} CRC-32s read from one byte", digests.len()),
            Err(why) => assert_eq!(why, "the header is cut short at the CRCs"),
        }
    }
}
