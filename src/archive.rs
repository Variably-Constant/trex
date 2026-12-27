//! The members of an archive: a ZIP by its central directory, with a stored
//! member as it is and a deflated one through [`crate::inflate`]; a tar by its
//! headers, ustar names with their prefix, GNU long names and pax path records
//! applied, and a sparse file read through its map with its holes as zeros;
//! and a gzip, lzip, xz or compress file read as far as its first
//! 512 bytes to see whether it holds either, and decoded on from there where
//! it does. A member that cannot be read is an error naming it and why,
//! beside the members that can.
//! The members of a ZIP are inflated in parallel, one member per core.
//!
//! ```
//! use trex::archive::open;
//!
//! let mut tar = vec![0u8; 1024];
//! tar[..5].copy_from_slice(b"a.txt");
//! tar[124..136].copy_from_slice(b"00000000002\0");
//! tar[156] = b'0';
//! tar[257..265].copy_from_slice(b"ustar\x0000");
//! let sum: usize = tar[..512].iter().enumerate().map(|(i, &c)| if (148..156).contains(&i) { 32 } else { usize::from(c) }).sum();
//! tar[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
//! tar[512..514].copy_from_slice(b"hi");
//! let opened = open(&tar).expect("a tar archive").expect("readable");
//! assert_eq!(opened.kind, "tar");
//! assert_eq!((opened.members[0].path.as_str(), &opened.members[0].bytes[..]), ("a.txt", &b"hi"[..]));
//! ```

use std::ops::Range;

use crate::spill::{Bytes, Placement};

/// One member of an archive.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    /// The member's path inside the archive, with `/` between its parts.
    pub path: String,
    /// The member's bytes. Where a walk opened the archive and the archive
    /// stores them unchanged, they are a range of its bytes, shared with it;
    /// otherwise they are in memory, or in a spill file when memory has no room
    /// for them.
    pub bytes: Bytes,
    /// What the container's header says about the member: for a section of an
    /// executable its `architecture`, `bits` and `byte_order`, and
    /// `executable` where the section holds code; for a stream of a media
    /// container its `encoding`, the picture size and frame rate of a video
    /// stream, and the sample rate, channels and bits of an audio one; empty
    /// for a member of an archive.
    pub fields: Vec<crate::detect::Field>,
}

/// How a reader of containers gives a member whose bytes are a range of the
/// container's, unchanged: shared with the container when it is opened from
/// [`Bytes`], copied when it is opened from a slice.
pub(crate) type RunOf<'a> = &'a (dyn Fn(Range<usize>) -> Result<Bytes, String> + Sync);

/// An archive's members, and the ones that could not be read, each an error
/// naming the member and why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Opened {
    /// The archive's kind: `zip`, `tar`, `cfb`, `sqlite`, `midi`, `apng`, a
    /// media container's (`mkv`, `webm`, `avi`, `flv`, `mpegts`, `mp4`,
    /// `ogg`), a mesh file's (`glb`, `stl`), or the format of the executable
    /// whose sections are the members.
    pub kind: &'static str,
    pub members: Vec<Member>,
    pub errors: Vec<String>,
}

fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

/// How many bytes from a file's start the tests of a container read at the
/// most: a tar header's 512.
const HEAD: usize = 512;

/// Whether `bytes` open a ZIP archive: a local file header, or the end
/// record of an archive with no members.
#[must_use]
pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
}

/// An octal field of a tar header: digits after any leading spaces, ended
/// by a space or a NUL.
fn octal(field: &[u8]) -> Option<usize> {
    let digits = field.trim_ascii_start();
    let digits = digits.iter().position(|&c| c == b' ' || c == 0).map_or(digits, |end| &digits[..end]);
    if digits.is_empty() || !digits.iter().all(|c| (b'0'..=b'7').contains(c)) {
        return None;
    }
    digits.iter().try_fold(0usize, |n, &c| n.checked_mul(8)?.checked_add(usize::from(c - b'0')))
}

/// Whether the checksum at byte 148 of a tar header, an octal number, is the
/// sum of its 512 bytes with that field read as eight spaces: the bytes
/// summed unsigned, or signed as some old tars summed them.
#[must_use]
pub(crate) fn checksum_matches(header: &[u8]) -> bool {
    let Some(header) = header.get(..512) else {
        return false;
    };
    let (unsigned, signed) = header.iter().enumerate().fold((0usize, 0isize), |(unsigned, signed), (i, &c)| {
        let c = if (148..156).contains(&i) { b' ' } else { c };
        (unsigned + usize::from(c), signed + isize::from(i8::from_ne_bytes([c])))
    });
    octal(&header[148..156]).is_some_and(|stored| stored == unsigned || isize::try_from(stored).is_ok_and(|stored| stored == signed))
}

/// Whether `bytes` open a tar archive: a ustar magic, or a header whose
/// checksum matches its bytes, summed unsigned or signed.
#[must_use]
pub fn is_tar(bytes: &[u8]) -> bool {
    bytes.get(257..262) == Some(b"ustar")
        || bytes.get(..512).is_some_and(|header| header.iter().any(|&c| c != 0) && checksum_matches(header))
}

/// Whether `head`, the first 512 bytes of a file or all of a shorter one,
/// says the file is compressed as one stream of bytes: a gzip, xz, bzip2,
/// Zstandard, lzip or compress file.
#[must_use]
pub fn is_compressed(head: &[u8]) -> bool {
    head.starts_with(&[0x1F, 0x8B])
        || crate::xz::is_xz(head)
        || crate::bzip2::is_bzip2(head)
        || crate::zstd::is_zstd(head)
        || crate::lzip::is_lzip(head)
        || crate::compress_z::is_compress(head)
}

/// Whether `head`, the first 512 bytes of a file or all of a shorter one,
/// says the file may be a file archive: a ZIP, tar or 7z archive, or a
/// compressed file, as [`is_compressed`] says, which may have one in it.
#[must_use]
pub fn may_be_archive(head: &[u8]) -> bool {
    is_zip(head) || is_tar(head) || crate::sevenzip::is_7z(head) || is_compressed(head)
}

/// Whether `head`, the first 512 bytes of a file or all of a shorter one,
/// says the file may be a container: a file archive, as [`may_be_archive`]
/// says, an executable, whose sections are its members, a SQLite database,
/// whose tables are, a Compound File, whose streams are, an animated PNG,
/// whose frames are, a GIF, whose frames are where it holds more than one
/// image, a TIFF, whose directories are where it holds more than one, a
/// media container, whose streams are: Matroska and WebM, AVI, FLV, an MPEG
/// transport stream, an ISO base media file (MP4, M4A, QuickTime, 3GP) or an
/// Ogg file; or a GLB file, whose parts are.
#[must_use]
pub fn may_be_container(head: &[u8]) -> bool {
    may_be_archive(head)
        || crate::sections::is_executable(head)
        || crate::sqlite::is_sqlite(head)
        || crate::cfb::is_cfb(head)
        || crate::png::is_apng(head)
        || crate::gif::is_gif(head)
        || crate::tiff::is_tiff(head)
        || crate::ebml::is_ebml(head)
        || crate::avi::is_avi(head)
        || crate::flv::is_flv(head)
        || crate::mpegts::is_mpegts(head)
        || crate::mp4::is_isobmff(head)
        || crate::ogg::is_ogg(head)
        || crate::gltf::is_glb(head)
}

/// Whether `head` says the file has members a path can name, though a walk
/// reads the file whole: a MIDI file, whose tracks are members reached as
/// `song.mid/2`, while the file itself reads as its events merged; or the
/// RIFF wrapper of one; or an STL file, whose welded meshes are members
/// reached as `part.stl/mesh` and `part.stl/mesh/writing`, while the file
/// itself reads as its facets.
#[must_use]
pub fn has_named_members(head: &[u8]) -> bool {
    may_be_container(head) || crate::midi::is_midi(head) || crate::midi::is_rmi(head) || crate::stl::may_open(head)
}

/// The end of central directory record: the last one whose whole comment is
/// in the bytes.
fn zip_end(b: &[u8]) -> Option<usize> {
    let mut at = b.len().checked_sub(22)?;
    loop {
        if b.get(at..at + 4) == Some(b"PK\x05\x06")
            && u16_le(b, at + 20).is_some_and(|comment| at + 22 + usize::from(comment) <= b.len())
        {
            return Some(at);
        }
        at = at.checked_sub(1)?;
    }
}

/// The name of a ZIP compression method, or its number where it has none.
fn zip_method(method: u16) -> String {
    let name = match method {
        0 => "store",
        1 => "shrink",
        2..=5 => "reduce",
        6 => "implode",
        8 => "deflate",
        9 => "deflate64",
        12 => "bzip2",
        14 => "lzma",
        93 => "zstd",
        95 => "xz",
        96 => "jpeg",
        97 => "wavpack",
        98 => "ppmd",
        99 => "aes",
        other => return other.to_string(),
    };
    name.to_string()
}

/// A member's location in a ZIP archive, from its central directory header.
struct Entry<'a> {
    path: String,
    method: u16,
    crc: u32,
    size: u32,
    data: &'a [u8],
    /// The byte of the archive at which its data starts.
    start: usize,
}

/// The bytes of `entry`, checked against the size and CRC-32 its header
/// gives, a stored member's as `run` gives them; where its deflate data
/// breaks, the error names the archive's byte.
fn read_entry(entry: &Entry<'_>, run: RunOf<'_>) -> Result<Bytes, String> {
    let bytes: Bytes = match entry.method {
        0 => run(entry.start..entry.start + entry.data.len())?,
        8 => crate::inflate::inflate_stated_bytes(entry.data, entry.size as usize).map_err(|e| e.in_input(entry.start).to_string())?.into(),
        other => return Err(format!("the {} method is not read", zip_method(other))),
    };
    if bytes.len() != entry.size as usize {
        return Err(format!("{} bytes where the directory says {}", bytes.len(), entry.size));
    }
    if crate::inflate::crc32_across_cores(&bytes) != entry.crc {
        return Err("a CRC-32 the bytes do not match".to_string());
    }
    Ok(bytes)
}

/// The members of the ZIP archive `b`, by its central directory.
///
/// # Errors
///
/// No end of central directory record, or a central directory header missing
/// or cut short, which leaves no member readable.
pub fn zip(b: &[u8]) -> Result<Opened, String> {
    zip_in(b, &|run| Bytes::copied(&b[run]))
}

/// The members of the ZIP archive `b` as [`zip`] reads them, a stored member's
/// bytes as `run` gives them.
///
/// # Errors
///
/// What [`zip`] refuses.
fn zip_in(b: &[u8], run: RunOf<'_>) -> Result<Opened, String> {
    let Some(end) = zip_end(b) else {
        return Err("no end of central directory record".to_string());
    };
    let (Some(count), Some(directory)) = (u16_le(b, end + 10), u32_le(b, end + 16)) else {
        return Err("an end of central directory record cut short".to_string());
    };
    let mut p = directory as usize;
    let mut opened = Opened { kind: "zip", ..Opened::default() };
    // A central directory header takes 46 bytes at least, so a count the
    // bytes from the directory cannot hold is cut short before a store is
    // made for it.
    if usize::from(count) > b.len().saturating_sub(p) / 46 {
        return Err(format!("a central directory of {count} headers cut short at {p}"));
    }
    let mut entries: Vec<Entry<'_>> = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        if b.get(p..p + 4) != Some(b"PK\x01\x02") {
            return Err(format!("no central directory header at {p}"));
        }
        let (Some(flags), Some(method), Some(crc), Some(csize), Some(size), Some(nlen), Some(xlen), Some(clen), Some(offset)) = (
            u16_le(b, p + 8),
            u16_le(b, p + 10),
            u32_le(b, p + 16),
            u32_le(b, p + 20),
            u32_le(b, p + 24),
            u16_le(b, p + 28),
            u16_le(b, p + 30),
            u16_le(b, p + 32),
            u32_le(b, p + 42),
        ) else {
            return Err(format!("a central directory header cut short at {p}"));
        };
        let Some(name) = b.get(p + 46..p + 46 + usize::from(nlen)) else {
            return Err(format!("a name cut short at {}", p + 46));
        };
        let path = String::from_utf8_lossy(name).into_owned();
        p += 46 + usize::from(nlen) + usize::from(xlen) + usize::from(clen);
        if path.ends_with('/') {
            continue;
        }
        if csize == 0xFFFF_FFFF || size == 0xFFFF_FFFF || offset == 0xFFFF_FFFF {
            opened.errors.push(format!("{path}: a ZIP64 entry, which is not read"));
            continue;
        }
        if flags & 1 != 0 {
            opened.errors.push(format!("{path}: encrypted"));
            continue;
        }
        let local = offset as usize;
        if b.get(local..local + 4) != Some(b"PK\x03\x04") {
            opened.errors.push(format!("{path}: no local file header at {local}"));
            continue;
        }
        let (Some(local_nlen), Some(local_xlen)) = (u16_le(b, local + 26), u16_le(b, local + 28)) else {
            opened.errors.push(format!("{path}: a local file header cut short at {local}"));
            continue;
        };
        let start = local + 30 + usize::from(local_nlen) + usize::from(local_xlen);
        let Some(data) = b.get(start..start + csize as usize) else {
            opened.errors.push(format!("{path}: data cut short at {start}"));
            continue;
        };
        entries.push(Entry { path, method, crc, size, data, start });
    }
    // A deflate stream is one chain of dependent bit reads, so the members,
    // not the bytes within one, are the work that divides: each is read on
    // its own core, and a sibling thread fills the stalls of the chain.
    let mut read: Vec<Option<Result<Bytes, String>>> = (0..entries.len()).map(|_| None).collect();
    if !read.is_empty() {
        let plan = flynnel::JobPlan::set_profile(0, entries.len() as u32, flynnel::DispatchProfile::LatencyBound);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut read, 1, |base, slots| {
            for (k, slot) in slots.iter_mut().enumerate() {
                *slot = Some(read_entry(&entries[base + k], run));
            }
        });
    }
    for (entry, bytes) in entries.into_iter().zip(read) {
        match bytes.expect("every member is read by the leaf with its slot") {
            Ok(bytes) => opened.members.push(Member { path: entry.path, bytes, fields: Vec::new() }),
            Err(e) => opened.errors.push(format!("{}: {e}", entry.path)),
        }
    }
    Ok(opened)
}

/// The text of a NUL-ended field.
fn nul_ended(field: &[u8]) -> String {
    let end = field.iter().position(|&c| c == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// A numeric field of a tar header: octal digits, as [`octal`] reads them, or a
/// GNU base-256 number, whose first byte has its top bit set and whose bits
/// after the first two hold the number, most significant first. `None` for a
/// negative base-256 number or one past `usize`.
fn numeric(field: &[u8]) -> Option<usize> {
    match field.split_first() {
        Some((&lead, rest)) if lead & 0x80 != 0 => {
            if lead & 0x40 != 0 {
                return None;
            }
            rest.iter().try_fold(usize::from(lead & 0x3F), |n, &c| n.checked_mul(256)?.checked_add(usize::from(c)))
        }
        _ => octal(field),
    }
}

/// Whether a GNU header's access and change times, the numbers at 345 and
/// 357, do not read where the field from 345 up to a NUL is ASCII text: a
/// name's prefix, as Go's writer before 1.8 put it there. A time whose first
/// byte is a NUL is not a time to read.
fn gnu_prefix_is_text(header: &[u8]) -> bool {
    let unread = [&header[345..357], &header[357..369]].iter().any(|time| time[0] != 0 && numeric(time).is_none());
    unread && header[345..500].split(|&c| c == 0).next().is_some_and(<[u8]>::is_ascii)
}

/// A decimal number in ASCII digits alone; `None` for anything else, an empty
/// field among them, or a number past `usize`.
fn decimal(digits: &[u8]) -> Option<usize> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    digits.iter().try_fold(0usize, |n, &c| n.checked_mul(10)?.checked_add(usize::from(c - b'0')))
}

/// The records of a pax header's data, in order, each its key and its value. A
/// record is its own length in decimal, a space, `key=value` and a line feed.
///
/// # Errors
///
/// A record whose length is not a number or runs past the data, or that has
/// no `=` or ends with no line feed, naming its byte in the data.
fn pax_records(data: &[u8]) -> Result<Vec<(String, String)>, String> {
    let mut records = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let rest = &data[at..];
        let space = rest.iter().position(|&c| c == b' ');
        let Some((space, length)) =
            space.and_then(|space| decimal(&rest[..space]).filter(|&length| length > space + 1 && length <= rest.len()).map(|length| (space, length)))
        else {
            return Err(format!("a record whose length is not a number within the data at byte {at}"));
        };
        let Some((&b'\n', body)) = rest[space + 1..length].split_last() else {
            return Err(format!("a record that ends with no line feed at byte {at}"));
        };
        let Some(eq) = body.iter().position(|&c| c == b'=') else {
            return Err(format!("a record with no = at byte {at}"));
        };
        records.push((String::from_utf8_lossy(&body[..eq]).into_owned(), String::from_utf8_lossy(&body[eq + 1..]).into_owned()));
        at += length;
    }
    Ok(records)
}

/// What a pax header says about the entry after it: its path, its size, and the
/// GNU records of a sparse file.
#[derive(Default)]
struct Pax {
    path: Option<String>,
    size: Option<String>,
    /// `GNU.sparse.major` and `GNU.sparse.minor`, which the 1.0 form gives.
    sparse_major: Option<String>,
    sparse_minor: Option<String>,
    /// The file's own name, where the header gives one of the form's making.
    sparse_name: Option<String>,
    /// The size of the file with its holes: `GNU.sparse.size` in the 0.0 and
    /// 0.1 forms, `GNU.sparse.realsize` in the 1.0 form.
    sparse_size: Option<String>,
    /// `GNU.sparse.numblocks`: how many runs of data the map gives.
    sparse_runs: Option<String>,
    /// The 0.1 form's map: each run's offset and length, joined by commas.
    sparse_map: Option<String>,
    /// The 0.0 form's map: its offsets and lengths in order, each marked
    /// whether it is an offset.
    sparse_pairs: Vec<(bool, String)>,
}

/// Where a sparse file's map is.
enum MapAt {
    /// Given in the header: each run of data's offset and length, in order.
    Records(Vec<(usize, usize)>),
    /// At the start of the entry's data, as the 1.0 form writes it
    /// ([`map_in_data`]).
    Data,
}

impl Pax {
    /// The records of the pax header whose data is `data`.
    ///
    /// # Errors
    ///
    /// What [`pax_records`] refuses.
    fn read(data: &[u8]) -> Result<Pax, String> {
        let mut pax = Pax::default();
        for (key, value) in pax_records(data)? {
            match key.as_str() {
                "path" => pax.path = Some(value),
                "size" => pax.size = Some(value),
                "GNU.sparse.major" => pax.sparse_major = Some(value),
                "GNU.sparse.minor" => pax.sparse_minor = Some(value),
                "GNU.sparse.name" => pax.sparse_name = Some(value),
                "GNU.sparse.size" | "GNU.sparse.realsize" => pax.sparse_size = Some(value),
                "GNU.sparse.numblocks" => pax.sparse_runs = Some(value),
                "GNU.sparse.map" => pax.sparse_map = Some(value),
                "GNU.sparse.offset" => pax.sparse_pairs.push((true, value)),
                "GNU.sparse.numbytes" => pax.sparse_pairs.push((false, value)),
                // The other records say nothing a member is read by.
                _ => {}
            }
        }
        Ok(pax)
    }

    /// The size, holes and all, of the entry after the records where they make
    /// it a sparse file, and where its map is; `None` where they do not. The
    /// 0.0 and 0.1 forms name no form of their own, and are known by their
    /// map.
    ///
    /// # Errors
    ///
    /// A GNU form TREX does not read, or a size or a map that is not a list of
    /// numbers.
    fn sparse(&self) -> Result<Option<(usize, MapAt)>, String> {
        let in_data = match (self.sparse_major.as_deref(), self.sparse_minor.as_deref()) {
            (Some("0"), Some("0" | "1")) => false,
            (Some("1"), Some("0")) => true,
            (None, None) if self.sparse_map.is_some() || !self.sparse_pairs.is_empty() => false,
            (None, None) => return Ok(None),
            (major, minor) => {
                let part = |part: Option<&str>| part.map_or_else(|| "none".to_string(), str::to_string);
                return Err(format!("a sparse file of the GNU form {}.{}, which is not read", part(major), part(minor)));
            }
        };
        let real = match self.sparse_size.as_deref() {
            Some(size) => decimal(size.as_bytes()).ok_or_else(|| format!("a sparse file whose size {size:?} is not a number"))?,
            None => return Err("a sparse file whose size no record gives".to_string()),
        };
        if in_data {
            return Ok(Some((real, MapAt::Data)));
        }
        let runs = match self.sparse_runs.as_deref() {
            Some(runs) => decimal(runs.as_bytes()).ok_or_else(|| format!("a sparse map whose count of runs {runs:?} is not a number"))?,
            None => return Err("a sparse map whose count of runs no record gives".to_string()),
        };
        let numbers: Vec<&str> = if self.sparse_pairs.is_empty() {
            match self.sparse_map.as_deref() {
                Some("") | None => Vec::new(),
                Some(map) => map.split(',').collect(),
            }
        } else if self.sparse_map.is_some() {
            return Err("a sparse map given both in one record and in a record for each number".to_string());
        } else if self.sparse_pairs.iter().enumerate().any(|(k, (offset, _))| *offset != k.is_multiple_of(2)) {
            return Err("a sparse map whose offsets and lengths do not alternate".to_string());
        } else {
            self.sparse_pairs.iter().map(|(_, number)| number.as_str()).collect()
        };
        if runs.checked_mul(2) != Some(numbers.len()) {
            return Err(format!("a sparse map of {} numbers where its count of runs is {runs}", numbers.len()));
        }
        let mut map = Vec::with_capacity(runs);
        for [offset, length] in numbers.as_chunks::<2>().0 {
            let (Some(at), Some(bytes)) = (decimal(offset.as_bytes()), decimal(length.as_bytes())) else {
                return Err(format!("a sparse map run {offset:?},{length:?} that is not a pair of numbers"));
            };
            map.push((at, bytes));
        }
        Ok(Some((real, MapAt::Records(map))))
    }
}

/// A sparse file's runs of data, each its offset and its length, in order, or
/// why its map does not read.
type Runs = Result<Vec<(usize, usize)>, String>;

/// The map of the old GNU sparse entry whose header, `header`, is at `p` of
/// `b`: the header's four slots for a run, then the twenty-one of each
/// extension block after it while the block before says another follows; with
/// how many extension blocks there are. A slot whose offset opens with a NUL
/// ends the slots of its block, as GNU and BSD tar read them.
///
/// # Errors
///
/// An extension block cut short, naming the entry's byte; inside, a slot that
/// is not a pair of numbers, naming its byte.
fn old_gnu_map(b: &[u8], p: usize, header: &[u8]) -> Result<(usize, Runs), String> {
    let mut map = Vec::new();
    let mut broken: Option<String> = None;
    let (mut block, mut at, mut blocks) = (&header[386..482], p + 386, 0usize);
    let mut extended = header[482] != 0;
    loop {
        for (k, slot) in block.as_chunks::<24>().0.iter().enumerate() {
            if slot[0] == 0 {
                break;
            }
            match (numeric(&slot[..12]), numeric(&slot[12..])) {
                (Some(offset), Some(length)) => map.push((offset, length)),
                (None, _) | (_, None) => {
                    broken.get_or_insert_with(|| format!("a sparse map slot that is not a pair of numbers at {}", at + k * 24));
                }
            }
        }
        if !extended {
            break;
        }
        let next = p + 512 + blocks * 512;
        let Some(extension) = b.get(next..next + 512) else {
            return Err(format!("an entry cut short at {p}"));
        };
        (block, at) = (&extension[..504], next);
        extended = extension[504] != 0;
        blocks += 1;
    }
    let map = match broken {
        Some(why) => Err(why),
        None => Ok(map),
    };
    Ok((blocks, map))
}

/// The decimal number on the line at `*at` of `data`, `*at` moved past the line.
///
/// # Errors
///
/// A line that is not a number, or data that ends inside the line.
fn line_number(data: &[u8], at: &mut usize, what: &str) -> Result<usize, String> {
    let Some(end) = data[*at..].iter().position(|&c| c == b'\n') else {
        return Err(format!("a sparse map whose data ends inside its {what}"));
    };
    let Some(number) = decimal(&data[*at..*at + end]) else {
        return Err(format!("a sparse map {what} that is not a number at byte {} of the entry", *at));
    };
    *at += end + 1;
    Ok(number)
}

/// The map the 1.0 form writes at the start of a sparse file's data: the count
/// of runs of data, then each run's offset and length, every number in decimal
/// on a line of its own, the lines in whole blocks of 512 bytes; with the bytes
/// those blocks take.
///
/// # Errors
///
/// A line that is not a number, or data that ends before the map's last block.
fn map_in_data(data: &[u8]) -> Result<(Vec<(usize, usize)>, usize), String> {
    let mut at = 0;
    let runs = line_number(data, &mut at, "count of runs")?;
    let mut map = Vec::new();
    for _ in 0..runs {
        let offset = line_number(data, &mut at, "offset")?;
        let length = line_number(data, &mut at, "length")?;
        map.push((offset, length));
    }
    let taken = at.div_ceil(512) * 512;
    if taken > data.len() {
        return Err("a sparse map that runs past the entry's data".to_string());
    }
    Ok((map, taken))
}

/// The bytes of a sparse file from its start, read in order: each run of data
/// where its offset says, and zeros between the runs and after the last.
struct SparseRead<'a> {
    /// The runs not read to their ends yet, each its offset and its length.
    map: &'a [(usize, usize)],
    /// Their data, one after another, from the first byte not read yet.
    data: &'a [u8],
    /// The file's size.
    real: usize,
    /// The file's bytes read so far.
    at: usize,
}

impl std::io::Read for SparseRead<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while let Some(&(offset, length)) = self.map.first()
            && offset + length <= self.at
        {
            self.map = &self.map[1..];
        }
        let (zeros, until) = match self.map.first() {
            Some(&(offset, _)) if self.at < offset => (true, offset),
            Some(&(offset, length)) => (false, offset + length),
            None => (true, self.real),
        };
        let n = out.len().min(until - self.at);
        if zeros {
            out[..n].fill(0);
        } else {
            let (read, left) = self.data.split_at(n);
            out[..n].copy_from_slice(read);
            self.data = left;
        }
        self.at += n;
        Ok(n)
    }
}

/// The bytes of a sparse file `real` bytes long whose `map` gives each run of
/// data, its offset and its length, in order, and whose `data` holds the runs
/// one after another: each run where its offset says, and zeros between. They
/// are in memory where it has room for them, else in a spill file.
///
/// # Errors
///
/// A run that starts before the one before it ends or runs past the real size,
/// runs that do not take every byte of the data, a `TREX_SPILL` value it does
/// not take, or a spill file that could not be made or written.
fn sparse_bytes(real: usize, map: &[(usize, usize)], data: &[u8]) -> Result<Bytes, String> {
    let (mut end, mut mapped) = (0usize, 0usize);
    for &(offset, length) in map {
        if offset < end {
            return Err(format!("a sparse map run at {offset}, before the run before it ends at {end}"));
        }
        match offset.checked_add(length) {
            Some(past) if past <= real => end = past,
            Some(_) | None => return Err(format!("a sparse map run at {offset} of {length} bytes, past the file's {real}")),
        }
        mapped += length;
    }
    if mapped != data.len() {
        return Err(format!("a sparse map of {mapped} bytes of data where the entry has {}", data.len()));
    }
    if Placement::Measured.holds(real as u64)? {
        match crate::spill::zeroed(real) {
            Ok(mut bytes) => {
                let mut at = 0;
                for &(offset, length) in map {
                    bytes[offset..offset + length].copy_from_slice(&data[at..at + length]);
                    at += length;
                }
                return Ok(bytes.into());
            }
            Err(refused) => crate::trace::event(format_args!("a sparse file: {refused}; it goes to a spill file")),
        }
    }
    Bytes::spilled(SparseRead { map, data, real, at: 0 }, real as u64)
}

/// The bytes of the regular file whose data in the archive is the bytes of
/// `at`, `data`: the data itself, as `run` gives it, or, for a sparse file of
/// the size and map `sparse` gives, the data read through the map with the
/// holes as zeros.
///
/// # Errors
///
/// What [`map_in_data`], [`sparse_bytes`] and `run` refuse.
fn file_bytes(data: &[u8], at: Range<usize>, sparse: Option<(usize, MapAt)>, run: RunOf<'_>) -> Result<Bytes, String> {
    match sparse {
        None => run(at),
        Some((real, MapAt::Records(map))) => sparse_bytes(real, &map, data),
        Some((real, MapAt::Data)) => {
            let (map, taken) = map_in_data(data)?;
            sparse_bytes(real, &map, &data[taken..])
        }
    }
}

/// The regular files of the tar archive `b`: ustar names with their prefix,
/// GNU long names and pax path and size records applied, and a sparse file, of
/// the old GNU form or a pax one, read through its map with the holes between
/// its runs as zeros. A long name or a pax header applies to the one entry
/// after it, whatever that entry is. A file whose sparse map does not read is
/// an error naming it, beside the members that read.
///
/// # Errors
///
/// A header whose checksum does not match, a size that is not a number, a pax
/// header whose records do not read, or an entry cut short, naming the byte.
pub fn tar(b: &[u8]) -> Result<Opened, String> {
    tar_in(b, &|run| Bytes::copied(&b[run]))
}

/// The regular files of the tar archive `b` as [`tar`] reads them, the bytes
/// of one that is not sparse as `run` gives them.
///
/// # Errors
///
/// What [`tar`] refuses.
fn tar_in(b: &[u8], run: RunOf<'_>) -> Result<Opened, String> {
    let mut opened = Opened { kind: "tar", ..Opened::default() };
    let (mut p, mut long_name, mut pax): (usize, Option<String>, Option<Pax>) = (0, None, None);
    while let Some(header) = b.get(p..p + 512) {
        if header.iter().all(|&c| c == 0) {
            break;
        }
        if !checksum_matches(header) {
            return Err(format!("a header checksum that does not match at {}", p + 148));
        }
        let kind = header[156];
        let gnu = header.get(257..265) == Some(b"ustar  \0");
        // A pax header's size record gives the size of the entry after it.
        let size = match pax.as_ref().and_then(|pax| pax.size.as_deref()) {
            Some(size) if !matches!(kind, b'x' | b'g' | b'L' | b'K') => match decimal(size.as_bytes()) {
                Some(size) => size,
                None => return Err(format!("a pax size {size:?} that is not a number for the entry at {p}")),
            },
            Some(_) | None => match numeric(&header[124..136]) {
                Some(size) => size,
                None => return Err(format!("a size that is not a number at {}", p + 124)),
            },
        };
        // An old GNU sparse header is followed by the blocks that hold the
        // rest of its map, and its data comes after them.
        let (map_blocks, gnu_map) = if kind == b'S' && gnu {
            let (blocks, map) = old_gnu_map(b, p, header)?;
            (blocks, Some(map))
        } else {
            (0, None)
        };
        let data_start = p + 512 + map_blocks * 512;
        let Some(data) = data_start.checked_add(size).and_then(|end| b.get(data_start..end)) else {
            return Err(format!("an entry cut short at {p}"));
        };
        let mut name = nul_ended(&header[..100]);
        // A POSIX ustar header holds a prefix of the name there; a GNU header
        // holds its times and its sparse map, save where its times do not
        // read and the field is text, a prefix as Go's writer before 1.8 put
        // it there and as Go's reader takes it.
        if header.get(257..263) == Some(b"ustar\0") || (gnu && gnu_prefix_is_text(header)) {
            let prefix = nul_ended(&header[345..500]);
            if !prefix.is_empty() {
                name = format!("{prefix}/{name}");
            }
        }
        match kind {
            b'L' => long_name = Some(nul_ended(data)),
            b'x' => match Pax::read(data) {
                Ok(read) => pax = Some(read),
                Err(why) => return Err(format!("a pax header whose records do not read at {p}: {why}")),
            },
            // A long link name and a global pax header name no entry.
            b'K' | b'g' => {}
            b'0' | 0 | b'7' | b'S' => {
                let pax = pax.take();
                let named = pax.as_ref().and_then(|pax| pax.sparse_name.clone().or_else(|| pax.path.clone()));
                let path = named.or_else(|| long_name.take()).unwrap_or(name);
                long_name = None;
                let sparse = match gnu_map {
                    Some(Ok(map)) => match numeric(&header[483..495]) {
                        Some(real) => Ok(Some((real, MapAt::Records(map)))),
                        None => Err(format!("a sparse file whose size is not a number at {}", p + 483)),
                    },
                    Some(Err(why)) => Err(why),
                    None if kind == b'S' => Err("a sparse file whose header is not GNU's, which is not read".to_string()),
                    None => match &pax {
                        Some(pax) => pax.sparse(),
                        None => Ok(None),
                    },
                };
                match sparse.and_then(|sparse| file_bytes(data, data_start..data_start + size, sparse, run)) {
                    Ok(bytes) => opened.members.push(Member { path, bytes, fields: Vec::new() }),
                    Err(why) => opened.errors.push(format!("{path}: {why}")),
                }
            }
            // Links, devices, directories and the rest have no file of their
            // own; the long name and the pax header before one were for it.
            _ => (long_name, pax) = (None, None),
        }
        p = data_start + size.div_ceil(512) * 512;
    }
    Ok(opened)
}

/// The members of `bytes` where they are a file archive, as [`open`] reads
/// them: a ZIP, tar or 7z archive, or a compressed file containing a ZIP or a
/// tar. `None` where they are anything else, an executable or a SQLite
/// database among them, compressed or not.
///
/// # Errors
///
/// What [`open`] refuses of a file archive.
#[must_use]
pub fn open_archive(bytes: &[u8]) -> Option<Result<Opened, String>> {
    open_archive_in(bytes, &|run| Bytes::copied(&bytes[run]), false)
}

/// The members of `bytes` as [`open_archive`] reads them, each that is a range
/// of `bytes` sharing them.
#[must_use]
pub(crate) fn open_archive_shared(bytes: &Bytes) -> Option<Result<Opened, String>> {
    open_archive_in(bytes, &|run| Ok(bytes.run(run)), false)
}

/// The members of `bytes` as [`open_archive_shared`] reads them, and a compressed
/// file with no archive in it as [`open_decoded`] does.
#[must_use]
pub(crate) fn open_archive_decoded(bytes: &Bytes) -> Option<Result<Opened, String>> {
    open_archive_in(bytes, &|run| Ok(bytes.run(run)), true)
}

/// The members of `bytes` as [`open_archive`] reads them, each that is a range
/// of `bytes` as `run` gives it, and `alone` as [`open_in`] takes it.
fn open_archive_in(bytes: &[u8], run: RunOf<'_>, alone: bool) -> Option<Result<Opened, String>> {
    if !may_be_archive(bytes) {
        return None;
    }
    open_in(bytes, run, alone).filter(|opened| !opened.as_ref().is_ok_and(|o| o.kind == "sqlite"))
}

/// The members of `bytes` where they are a container: a ZIP archive, a tar
/// archive, a 7z archive ([`crate::sevenzip`]), a gzip, xz, bzip2, Zstandard,
/// lzip or compress file containing a ZIP, a tar or a SQLite database, an
/// executable, whose sections are its members ([`crate::sections`]), a SQLite
/// database, whose tables are ([`crate::sqlite`]), a Compound File, whose
/// streams are ([`crate::cfb`]), an animated PNG, whose frames are
/// ([`crate::png`]), a GIF of several images, whose frames are
/// ([`crate::gif`]), a MIDI file, whose tracks are ([`crate::midi`]), or a
/// media container, whose streams are, each in its standalone form where
/// the codec has one, Annex B for H.264 and HEVC and ADTS for AAC: Matroska
/// and WebM ([`crate::ebml`]), AVI ([`crate::avi`]), FLV ([`crate::flv`]),
/// an MPEG transport stream ([`crate::mpegts`]), an ISO base media file
/// ([`crate::mp4`]) or an Ogg file ([`crate::ogg`]), a GLB file, whose parts
/// are ([`crate::gltf::members`]), or an STL file, whose welded meshes are
/// ([`crate::stl::members`]); `None` where they are none.
///
/// # Errors
///
/// What [`zip`], [`tar`], [`crate::sevenzip::members`],
/// [`crate::sections::members`], [`crate::sqlite::members`],
/// [`crate::cfb::members`], [`crate::png::frames`], [`crate::gif::frames`],
/// [`crate::midi::members`], [`crate::ebml::members`], [`crate::avi::members`],
/// [`crate::flv::members`], [`crate::mpegts::members`], [`crate::mp4::members`],
/// [`crate::ogg::members`], [`crate::gltf::members`] and
/// [`crate::stl::members`] refuse, or a compressed file that does not
/// decode.
#[must_use]
pub fn open(bytes: &[u8]) -> Option<Result<Opened, String>> {
    open_in(bytes, &|run| Bytes::copied(&bytes[run]), false)
}

/// The members of `bytes` as [`open`] reads them, each that is a range of
/// `bytes` sharing them: a tar's file that is not sparse, a ZIP's stored
/// member and an executable's section.
#[must_use]
pub(crate) fn open_shared(bytes: &Bytes) -> Option<Result<Opened, String>> {
    open_in(bytes, &|run| Ok(bytes.run(run)), false)
}

/// The members of `bytes` as [`open_shared`] reads them. A compressed file with no
/// container in it, such as `app.log.gz`, has one member, the bytes it decodes to,
/// whose path is empty.
#[must_use]
pub(crate) fn open_decoded(bytes: &Bytes) -> Option<Result<Opened, String>> {
    open_in(bytes, &|run| Ok(bytes.run(run)), true)
}

/// Whether `kind`, that of an [`Opened`], is a file archive or a compressed file,
/// whose members are files of their own, and not one file with parts, such as a
/// program or a database.
#[must_use]
pub(crate) fn has_files(kind: &str) -> bool {
    matches!(kind, "zip" | "tar" | "7z" | "gzip" | "lzip" | "xz" | "compress" | "bzip2" | "zstd")
}

/// What a compressed file of the kind `kind` opens as, `inside` being the bytes it
/// decodes to: the members of the container that those are, or where they are none
/// and `alone` asks for it, those bytes as one member with an empty path.
fn open_inside(inside: Bytes, kind: &'static str, alone: bool) -> Option<Result<Opened, String>> {
    if names_a_container(&inside) {
        return open_shared(&inside);
    }
    let member = Member { path: String::new(), bytes: inside, fields: Vec::new() };
    alone.then(|| Ok(Opened { kind, members: vec![member], errors: Vec::new() }))
}

/// The members of `bytes` as [`open`] reads them, each that is a range of
/// `bytes` as `run` gives it. The members of a container inside a compressed
/// file share the decoded bytes. `alone` says whether a compressed file with no
/// container in it opens too, as [`open_decoded`] opens one.
fn open_in(bytes: &[u8], run: RunOf<'_>, alone: bool) -> Option<Result<Opened, String>> {
    if is_zip(bytes) {
        return Some(zip_in(bytes, run));
    }
    if is_tar(bytes) {
        return Some(tar_in(bytes, run));
    }
    if crate::sections::is_executable(bytes) {
        return Some(crate::sections::members_in(bytes, run));
    }
    if crate::sqlite::is_sqlite(bytes) {
        return Some(crate::sqlite::members(bytes));
    }
    if crate::cfb::is_cfb(bytes) {
        return Some(crate::cfb::members(bytes));
    }
    if crate::png::is_apng(bytes) {
        return Some(crate::png::frames(bytes));
    }
    if crate::gif::is_animated(bytes) {
        return Some(crate::gif::frames(bytes));
    }
    // A TIFF of two or more directories, the SubIFDs counted, has them as
    // members; one of a single directory is the image alone. A TIFF whose
    // header does not walk is reported as such.
    if crate::tiff::is_tiff(bytes) {
        return match crate::tiff::walk(bytes) {
            Ok(parsed) if parsed.directories.len() >= 2 => Some(crate::tiff::directories(bytes)),
            Ok(_) => None,
            Err(why) => Some(Err(why)),
        };
    }
    // A MIDI file's tracks are members a path names, `song.mid/2`; the walk
    // never opens it, since the file reads whole as its events merged.
    if crate::midi::is_midi(bytes) {
        return Some(crate::midi::members(bytes));
    }
    if crate::midi::is_rmi(bytes) {
        return Some(crate::midi::rmi_data(bytes).and_then(|(start, len, _)| {
            let inner = &bytes[start..start + len];
            if crate::midi::is_midi(inner) { crate::midi::members(inner) } else { Err("the data chunk contains no MIDI file".to_string()) }
        }));
    }
    // A media container's streams are its members, `clip.mkv/video`, each in
    // the codec's standalone stream form where it has one.
    if crate::ebml::is_ebml(bytes) {
        return Some(crate::ebml::members(bytes));
    }
    if crate::avi::is_avi(bytes) {
        return Some(crate::avi::members(bytes));
    }
    if crate::flv::is_flv(bytes) {
        return Some(crate::flv::members(bytes));
    }
    if crate::mpegts::is_mpegts(bytes) {
        return Some(crate::mpegts::members(bytes));
    }
    // A file of the ISO media family with no movie box, a HEIF or AVIF
    // still image or a text whose bytes 4..8 spell a box type, has no
    // streams to walk and reads whole; one with a movie box walks, and
    // what it lacks is reported.
    if crate::mp4::is_isobmff(bytes) && crate::mp4::movie(bytes).is_some() {
        return Some(crate::mp4::members(bytes));
    }
    if crate::ogg::is_ogg(bytes) {
        return Some(crate::ogg::members(bytes));
    }
    // A GLB file's parts are its members, `model.glb/meshes/0/0`; an STL
    // file's welded meshes are members a path names, `part.stl/mesh`, and
    // the walk never opens it, since the file reads whole as its facets.
    if crate::gltf::is_glb(bytes) {
        return Some(crate::gltf::members(bytes));
    }
    if crate::stl::reads_as_binary(bytes) || crate::stl::opens_as_ascii(bytes) {
        return Some(crate::stl::members(bytes));
    }
    // A gzip file is read to the bytes the tests of a ZIP, a tar and a SQLite
    // database read, and inflated on from there only where they name one, or
    // where the file opens alone. Any other gzip file is left to be read whole
    // where its bytes are read.
    if bytes.starts_with(&[0x1F, 0x8B]) {
        let head = match crate::inflate::gunzip_head(bytes, HEAD) {
            Ok(head) => head,
            Err(e) => return Some(Err(e.to_string())),
        };
        if !alone && !names_a_container(head.head()) {
            return None;
        }
        let inflated = match crate::inflate::gunzip_rest(bytes, head) {
            Ok(inflated) => inflated,
            Err(e) => return Some(Err(e.to_string())),
        };
        return open_inside(inflated.into(), "gzip", alone);
    }
    if crate::sevenzip::is_7z(bytes) {
        return Some(crate::sevenzip::members(bytes));
    }
    // A lzip or xz file is read to the bytes the tests of a container read,
    // and on from there only where they name one, as a gzip file is.
    if crate::lzip::is_lzip(bytes) {
        let head = match crate::lzip::head(bytes, HEAD) {
            Ok(head) => head,
            Err(why) => return Some(Err(why.into())),
        };
        if !alone && !names_a_container(head.head()) {
            return None;
        }
        let unpacked = match crate::lzip::rest(bytes, head) {
            Ok(unpacked) => unpacked,
            Err(why) => return Some(Err(why.into())),
        };
        return open_inside(unpacked.into(), "lzip", alone);
    }
    if crate::xz::is_xz(bytes) {
        let head = match crate::xz::head(bytes, HEAD) {
            Ok(head) => head,
            Err(why) => return Some(Err(why.into())),
        };
        if !alone && !names_a_container(head.head()) {
            return None;
        }
        let unpacked = match crate::xz::rest(bytes, head) {
            Ok(unpacked) => unpacked,
            Err(why) => return Some(Err(why.into())),
        };
        return open_inside(unpacked.into(), "xz", alone);
    }
    // A compress file is read to the bytes the tests of a ZIP, a tar and a
    // SQLite database read, and decoded on from there only where they name
    // one; any other compress file is left to be read whole where its bytes
    // are read.
    if crate::compress_z::is_compress(bytes) {
        let head = match crate::compress_z::decode_head(bytes, HEAD) {
            Ok(head) => head,
            Err(e) => return Some(Err(e.to_string())),
        };
        if !alone && !names_a_container(head.head()) {
            return None;
        }
        let unpacked = match crate::compress_z::decode_rest(bytes, head) {
            Ok(unpacked) => unpacked.out.bytes,
            Err(e) => return Some(Err(e.to_string())),
        };
        return open_inside(unpacked.into(), "compress", alone);
    }
    // A bzip2 or Zstandard file containing a ZIP, a tar or a SQLite database
    // opens as the gzip one does; one that does not decode is reported as
    // such.
    let (unpacked, kind) = if crate::bzip2::is_bzip2(bytes) {
        (crate::bzip2::decode(bytes).map(|d| d.out.bytes), "bzip2")
    } else if crate::zstd::is_zstd(bytes) {
        (crate::zstd::decode(bytes).map(|d| d.out.bytes), "zstd")
    } else {
        return None;
    };
    match unpacked {
        Ok(inside) => open_inside(inside.into(), kind, alone),
        Err(why) => Some(Err(why)),
    }
}

/// Whether the bytes a compressed file starts with, as many as [`HEAD`] or
/// all of them where it has fewer, name a ZIP, a tar or a SQLite database.
fn names_a_container(first: &[u8]) -> bool {
    is_zip(first) || is_tar(first) || crate::sqlite::is_sqlite(first)
}

/// Archives built in memory for tests: a ustar tar, a ZIP, and a gzip of
/// stored blocks.
#[cfg(test)]
pub(crate) mod build {
    /// A ustar tar of `entries`, each a name and its bytes.
    pub(crate) fn tar_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, data) in entries {
            let mut header = vec![0u8; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            header[100..108].copy_from_slice(b"0000644\0");
            header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
            header[156] = b'0';
            header[257..265].copy_from_slice(b"ustar\x0000");
            let sum: usize =
                header.iter().enumerate().map(|(i, &c)| if (148..156).contains(&i) { 32 } else { usize::from(c) }).sum();
            header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
            out.extend_from_slice(&header);
            out.extend_from_slice(data);
            out.resize(out.len().div_ceil(512) * 512, 0);
        }
        out.extend_from_slice(&[0u8; 1024]);
        out
    }

    /// One member to build: its name, its bytes, and the deflate stream
    /// containing them where the member is deflated rather than stored.
    pub(crate) type ZipEntry<'a> = (&'a str, &'a [u8], Option<&'a [u8]>);

    /// A ZIP of `entries`.
    pub(crate) fn zip_of(entries: &[ZipEntry<'_>]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data, deflated) in entries {
            let offset = out.len() as u32;
            let crc = crate::inflate::crc32(data);
            let stored = deflated.unwrap_or(data);
            let method: u16 = if deflated.is_some() { 8 } else { 0 };
            let sizes = [(stored.len() as u32).to_le_bytes(), (data.len() as u32).to_le_bytes()].concat();
            out.extend_from_slice(b"PK\x03\x04\x14\x00\x00\x00");
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&sizes);
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(stored);
            central.extend_from_slice(b"PK\x01\x02\x14\x00\x14\x00\x00\x00");
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&[0, 0, 0, 0]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&sizes);
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0u8; 12]);
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let directory = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06\x00\x00\x00\x00");
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&directory.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out
    }

    /// A gzip file containing `data` in stored deflate blocks.
    pub(crate) fn gzip_of(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 255];
        if data.is_empty() {
            out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
        }
        let mut chunks = data.chunks(65_535).peekable();
        while let Some(chunk) = chunks.next() {
            out.push(u8::from(chunks.peek().is_none()));
            let len = chunk.len() as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
        }
        out.extend_from_slice(&crate::inflate::crc32(data).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::build::{gzip_of, tar_of, zip_of};
    use super::{SparseRead, checksum_matches, is_tar, may_be_archive, may_be_container, open, open_archive, open_shared, tar, zip};
    use crate::inflate::vectors;
    use crate::spill::Bytes;

    #[test]
    fn a_tar_gives_its_regular_files_by_name() {
        let archive = tar_of(&[("docs/a.txt", b"hello\n"), ("b.bin", &[0, 1, 2])]);
        let opened = tar(&archive).expect("reads");
        let names: Vec<&str> = opened.members.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(names, ["docs/a.txt", "b.bin"]);
        assert_eq!(opened.members[0].bytes, b"hello\n");
        assert!(opened.errors.is_empty());
        assert_eq!(open(&archive).expect("a container").expect("reads").kind, "tar");
        // Cut inside the first member's bytes; a cut inside the padding after
        // them leaves every member whole.
        let mut cut = archive.clone();
        cut.truncate(515);
        assert_eq!(tar(&cut).expect_err("cut short"), "an entry cut short at 0");
        cut.truncate(512);
        assert_eq!(tar(&cut).expect_err("cut short"), "an entry cut short at 0");
        let mut padding = archive.clone();
        padding.truncate(600);
        assert_eq!(tar(&padding).expect("the member is whole").members.len(), 1);
        // A gzip containing the tar opens as the tar does.
        let packed = gzip_of(&archive);
        assert!(may_be_container(&packed[..packed.len().min(512)]));
        assert_eq!(open(&packed).expect("a container").expect("reads"), opened);
        assert!(open(&gzip_of(b"just text")).is_none());
        assert!(open(b"plain text").is_none());
    }

    /// A header whose checksum does not match is not a tar header: the reading
    /// stops there with an error naming the checksum's byte, the first header
    /// or one after a member, as Go's reader stops. A checksum of the bytes
    /// summed signed, as some old tars summed them, matches as the unsigned
    /// sum does, for the reading and for a header with no magic.
    #[test]
    fn a_header_whose_checksum_does_not_match_ends_the_reading_and_a_signed_sum_matches() {
        let mut two = header("a.txt", b'0', 3, false, |_| {});
        two.extend(blocks(b"abc"));
        two.extend(header("b.txt", b'0', 0, false, |_| {}));
        two.extend([0u8; 1024]);
        assert_eq!(tar(&two).expect("reads").members.len(), 2);
        let mut first = two.clone();
        first[0] = b'A';
        assert_eq!(tar(&first).expect_err("no header at 0"), "a header checksum that does not match at 148");
        let mut second = two.clone();
        second[1024] = b'B';
        assert_eq!(tar(&second).expect_err("no header at 1024"), "a header checksum that does not match at 1172");
        let mut signed = header("x", b'0', 0, false, |h| {
            h[1] = 0xE9;
            h[257..265].fill(0);
        });
        let sum: isize = signed
            .iter()
            .enumerate()
            .map(|(i, &c)| if (148..156).contains(&i) { 32 } else { isize::from(i8::from_ne_bytes([c])) })
            .sum();
        signed[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        assert!(checksum_matches(&signed) && is_tar(&signed), "the signed sum {sum} matches");
        signed.extend([0u8; 1024]);
        assert_eq!(tar(&signed).expect("a signed sum matches").members.len(), 1);
    }

    /// A GNU header's times at 345 and 357 are not a prefix of its name, save
    /// where they do not read as numbers and the field is text, a prefix as
    /// Go's writer before 1.8 put it there and as Go's reader takes it.
    #[test]
    fn a_gnu_header_whose_times_are_text_has_a_prefix_of_its_name() {
        let timed = header("foo", b'0', 0, true, |h| {
            h[345..357].copy_from_slice(b"12574544345\0");
            h[357..369].copy_from_slice(b"12574544345\0");
        });
        let prefixed = header("foo", b'0', 0, true, |h| h[345..445].fill(b'a'));
        for (block, name) in [(timed, "foo".to_string()), (prefixed, format!("{}/foo", "a".repeat(100)))] {
            let mut archive = block;
            archive.extend([0u8; 1024]);
            let opened = tar(&archive).expect("reads");
            assert_eq!(opened.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), [name.as_str()]);
        }
    }

    /// A 512-byte tar header of `name`, of type `kind` and the size field
    /// `size`, with GNU's magic where `gnu` and POSIX ustar's otherwise;
    /// `fill` writes into it before its checksum is summed.
    fn header(name: &str, kind: u8, size: usize, gnu: bool, fill: impl FnOnce(&mut [u8])) -> Vec<u8> {
        let mut header = vec![0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000644\0");
        header[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
        header[156] = kind;
        header[257..265].copy_from_slice(if gnu { b"ustar  \0" } else { b"ustar\x0000" });
        fill(&mut header);
        let sum: usize = header.iter().enumerate().map(|(i, &c)| if (148..156).contains(&i) { 32 } else { usize::from(c) }).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        header
    }

    /// `data` with zeros after it to whole blocks of 512 bytes.
    fn blocks(data: &[u8]) -> Vec<u8> {
        let mut out = data.to_vec();
        out.resize(data.len().div_ceil(512) * 512, 0);
        out
    }

    /// A pax header of `records`, each a key and its value, for the entry
    /// after it: each record's length counts its own digits.
    fn pax_of(records: &[(&str, &str)]) -> Vec<u8> {
        let mut data = Vec::new();
        for (key, value) in records {
            let body = format!(" {key}={value}\n");
            let mut length = body.len() + 1;
            while length.to_string().len() + body.len() != length {
                length += 1;
            }
            data.extend_from_slice(format!("{length}{body}").as_bytes());
        }
        let mut out = header("./PaxHeaders/entry", b'x', data.len(), false, |_| {});
        out.extend(blocks(&data));
        out
    }

    /// An octal field of `width` bytes, its last a NUL.
    fn octal_field(n: usize, width: usize) -> Vec<u8> {
        format!("{n:0digits$o}\0", digits = width - 1).into_bytes()
    }

    /// The sparse file the tests below write in each form: 1000 bytes, five
    /// runs of two bytes each, at 100, 300, 500, 700 and 900, and the empty
    /// run at its end that GNU tar writes last.
    const RUNS: [(usize, usize); 6] = [(100, 2), (300, 2), (500, 2), (700, 2), (900, 2), (1000, 0)];
    const STORED: &[u8] = b"abcdefghij";

    fn sparse_file() -> Vec<u8> {
        let mut file = vec![0u8; 1000];
        for (k, &(offset, length)) in RUNS.iter().enumerate().take(5) {
            file[offset..offset + length].copy_from_slice(&STORED[k * 2..k * 2 + 2]);
        }
        file
    }

    /// The run list `RUNS` in the 0.1 form's map, and as the 1.0 form's lines.
    fn map_text(separator: &str) -> String {
        RUNS.iter().map(|(offset, length)| format!("{offset}{separator}{length}")).collect::<Vec<_>>().join(separator)
    }

    /// A sparse file in each of GNU's forms reads as the file it encodes, its
    /// holes as zeros: the old GNU form with four runs in its header and the
    /// rest in an extension block, the pax 0.0 form's run records, the 0.1
    /// form's map record and the 1.0 form's map at the start of its data,
    /// each named by its own name; the entry after them reads as before.
    #[test]
    fn a_sparse_file_in_each_gnu_form_reads_with_its_holes_as_zeros() {
        let mut archive = header("sparse-gnu", b'S', STORED.len(), true, |h| {
            for (k, &(offset, length)) in RUNS.iter().take(4).enumerate() {
                h[386 + k * 24..398 + k * 24].copy_from_slice(&octal_field(offset, 12));
                h[398 + k * 24..410 + k * 24].copy_from_slice(&octal_field(length, 12));
            }
            h[482] = 1;
            h[483..495].copy_from_slice(&octal_field(1000, 12));
        });
        let mut extension = vec![0u8; 512];
        for (k, &(offset, length)) in RUNS.iter().skip(4).enumerate() {
            extension[k * 24..k * 24 + 12].copy_from_slice(&octal_field(offset, 12));
            extension[k * 24 + 12..k * 24 + 24].copy_from_slice(&octal_field(length, 12));
        }
        archive.extend(extension);
        archive.extend(blocks(STORED));
        let pairs: Vec<(String, String)> = RUNS
            .iter()
            .flat_map(|(offset, length)| [("GNU.sparse.offset".to_string(), offset.to_string()), ("GNU.sparse.numbytes".to_string(), length.to_string())])
            .collect();
        let mut old: Vec<(&str, &str)> = vec![("GNU.sparse.size", "1000"), ("GNU.sparse.numblocks", "6")];
        old.extend(pairs.iter().map(|(key, value)| (key.as_str(), value.as_str())));
        archive.extend(pax_of(&old));
        archive.extend(header("sparse-0.0", b'0', STORED.len(), false, |_| {}));
        archive.extend(blocks(STORED));
        let map = map_text(",");
        archive.extend(pax_of(&[("GNU.sparse.size", "1000"), ("GNU.sparse.numblocks", "6"), ("GNU.sparse.map", &map), ("GNU.sparse.name", "sparse-0.1")]));
        archive.extend(header("./GNUSparseFile.0/sparse-0.1", b'0', STORED.len(), false, |_| {}));
        archive.extend(blocks(STORED));
        let mut data = blocks(format!("6\n{}\n", map_text("\n")).as_bytes());
        data.extend_from_slice(STORED);
        archive.extend(pax_of(&[("GNU.sparse.major", "1"), ("GNU.sparse.minor", "0"), ("GNU.sparse.name", "sparse-1.0"), ("GNU.sparse.realsize", "1000")]));
        archive.extend(header("./GNUSparseFile.0/sparse-1.0", b'0', data.len(), false, |_| {}));
        archive.extend(blocks(&data));
        archive.extend(header("end", b'0', 4, false, |_| {}));
        archive.extend(blocks(b"done"));
        archive.extend([0u8; 1024]);
        let opened = tar(&archive).expect("reads");
        assert!(opened.errors.is_empty(), "{:?}", opened.errors);
        let names: Vec<&str> = opened.members.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(names, ["sparse-gnu", "sparse-0.0", "sparse-0.1", "sparse-1.0", "end"]);
        for member in &opened.members[..4] {
            assert_eq!(member.bytes, sparse_file(), "{}", member.path);
        }
        assert_eq!(opened.members[4].bytes, b"done");
    }

    /// A sparse map that does not read is an error naming the file, beside the
    /// members that read: runs out of order, a run past the file's size, runs
    /// that do not take every byte stored, a form TREX does not read, and a
    /// sparse type in a POSIX header.
    #[test]
    fn a_sparse_map_that_does_not_read_is_an_error_naming_the_file() {
        let pax_sparse = |name: &str, size: &str, map: &str, stored: &[u8]| {
            let runs = (map.split(',').count() / 2).to_string();
            let mut entry = pax_of(&[("GNU.sparse.size", size), ("GNU.sparse.numblocks", &runs), ("GNU.sparse.map", map)]);
            entry.extend(header(name, b'0', stored.len(), false, |_| {}));
            entry.extend(blocks(stored));
            entry
        };
        let mut archive = pax_sparse("overlap", "200", "100,10,105,2", b"abcdefghijkl");
        archive.extend(pax_sparse("past", "1000", "995,10", b"abcdefghij"));
        archive.extend(pax_sparse("short", "1000", "10,4", b"abc"));
        archive.extend(pax_of(&[("GNU.sparse.major", "2"), ("GNU.sparse.minor", "0"), ("GNU.sparse.realsize", "10")]));
        archive.extend(header("later", b'0', 3, false, |_| {}));
        archive.extend(blocks(b"abc"));
        archive.extend(header("posix", b'S', 3, false, |_| {}));
        archive.extend(blocks(b"abc"));
        archive.extend(header("kept", b'0', 4, false, |_| {}));
        archive.extend(blocks(b"kept"));
        archive.extend([0u8; 1024]);
        let opened = tar(&archive).expect("reads");
        assert_eq!(
            opened.errors,
            [
                "overlap: a sparse map run at 105, before the run before it ends at 110",
                "past: a sparse map run at 995 of 10 bytes, past the file's 1000",
                "short: a sparse map of 4 bytes of data where the entry has 3",
                "later: a sparse file of the GNU form 2.0, which is not read",
                "posix: a sparse file whose header is not GNU's, which is not read",
            ]
        );
        let names: Vec<&str> = opened.members.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(names, ["kept"]);
    }

    /// A sparse file too large for memory is read from a spill file, whose
    /// bytes are the ones memory has where it has the room: where the system
    /// refuses the memory, and where every structure spills. One that neither
    /// memory nor a spill file takes is an error naming it.
    #[test]
    fn a_sparse_file_too_large_for_memory_is_read_from_a_spill_file() {
        let map = "100,2,300,2,500,2,700,2,900,2,1000,0";
        let mut archive = pax_of(&[("GNU.sparse.size", "1000"), ("GNU.sparse.numblocks", "6"), ("GNU.sparse.map", map)]);
        archive.extend(header("holes", b'0', STORED.len(), false, |_| {}));
        archive.extend(blocks(STORED));
        archive.extend([0u8; 1024]);
        let in_memory = tar(&archive).expect("reads");
        assert!(!in_memory.members[0].bytes.is_spilled());
        assert_eq!(in_memory.members[0].bytes, sparse_file());
        let ceiling = crate::spill::Ceiling::at(16);
        let refused = tar(&archive).expect("reads");
        drop(ceiling);
        assert!(refused.members[0].bytes.is_spilled(), "{:?}", refused.errors);
        assert_eq!(refused, in_memory);
        let folder = std::env::temp_dir().join(format!("trex-sparse-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder for the test");
        let forced = crate::spill::Forced::to(folder.clone());
        let spilled = tar(&archive).expect("reads");
        drop(forced);
        assert!(spilled.members[0].bytes.is_spilled(), "{:?}", spilled.errors);
        assert_eq!(spilled, in_memory);
        drop(spilled);
        std::fs::remove_dir_all(&folder).expect("the test's folder goes");
        let forced = crate::spill::Forced::to(folder);
        let neither = tar(&archive).expect("reads");
        drop(forced);
        assert!(neither.members.is_empty(), "{neither:?}");
        assert!(neither.errors.len() == 1 && neither.errors[0].starts_with("holes: "), "{:?}", neither.errors);
    }

    /// A sparse file's bytes read in order are the file's, however few are
    /// asked for at a time.
    #[test]
    fn a_sparse_file_reads_in_order_at_any_step() {
        use std::io::Read;
        let file = sparse_file();
        for step in [1, 2, 3, 7, 64, 99, 100, 101, 512, 1000, 4096] {
            let mut reader = SparseRead { map: &RUNS, data: STORED, real: file.len(), at: 0 };
            let (mut read, mut chunk) = (Vec::new(), vec![0xFF; step]);
            loop {
                let n = reader.read(&mut chunk).expect("a read in memory");
                if n == 0 {
                    break;
                }
                read.extend_from_slice(&chunk[..n]);
            }
            assert_eq!(read, file, "{step} bytes at a time");
        }
    }

    /// A container opened from shared bytes gives each member whose bytes are a
    /// range of its own with no copy: a tar's files, a ZIP's stored member, an
    /// executable's section, and the files of a tar inside a gzip file, which
    /// share the decoded tar. The members equal the ones the container gives
    /// when it is opened from a slice.
    #[test]
    fn the_members_that_are_ranges_of_a_container_share_its_bytes() {
        let inside = |part: &[u8], whole: &[u8]| whole.as_ptr_range().contains(&part.as_ptr());
        let tarred = tar_of(&[("docs/a.txt", b"hello\n"), ("b.bin", &[0, 1, 2])]);
        let deflated = &vectors::ZLIB[2..vectors::ZLIB.len() - 4];
        let zipped = zip_of(&[("stored.txt", b"stored text", None), ("notes.txt", vectors::TEXT, Some(deflated))]);
        for (archive, shared) in [(&tarred, [true, true]), (&zipped, [true, false])] {
            let whole = Bytes::from(archive.clone());
            let opened = open_shared(&whole).expect("a container").expect("reads");
            assert_eq!(opened, open(archive).expect("a container").expect("reads"));
            let runs: Vec<bool> = opened.members.iter().map(|m| inside(&m.bytes, &whole)).collect();
            assert_eq!(runs, shared, "{:?}", opened.kind);
        }
        let copied = open(&tarred).expect("a container").expect("reads");
        assert!(copied.members.iter().all(|m| !inside(&m.bytes, &tarred)), "a slice's members are copied out of it");
        let packed = open_shared(&Bytes::from(gzip_of(&tarred))).expect("a container").expect("reads");
        assert_eq!(packed, copied);
        let first = packed.members[0].bytes.as_ptr_range();
        assert_eq!(packed.members[1].bytes.as_ptr() as usize - first.start as usize, 1024, "both are ranges of the decoded tar");
        // A 64-bit ELF of no sections, whose one loaded segment is the four
        // bytes after its header and its program header.
        let mut elf = vec![0u8; 124];
        elf[..6].copy_from_slice(b"\x7FELF\x02\x01");
        elf[0x12..0x14].copy_from_slice(&62u16.to_le_bytes());
        elf[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
        elf[0x36..0x3A].copy_from_slice(&[56, 0, 1, 0]);
        elf[64..72].copy_from_slice(&[1, 0, 0, 0, 5, 0, 0, 0]);
        elf[72..80].copy_from_slice(&120u64.to_le_bytes());
        elf[96..104].copy_from_slice(&4u64.to_le_bytes());
        elf[120..].copy_from_slice(b"code");
        let whole = Bytes::from(elf.clone());
        let opened = open_shared(&whole).expect("a container").expect("reads");
        assert_eq!(opened, open(&elf).expect("a container").expect("reads"));
        assert_eq!(opened.members[0].bytes, b"code");
        assert!(inside(&opened.members[0].bytes, &whole));
    }

    /// The fields around a tar entry's name and size read as their header says:
    /// a size in GNU's base-256 form, a pax size record over the header's own,
    /// no name prefix from a GNU header, whose times and sparse map are where a
    /// POSIX header has the prefix, and a pax path or a long name before a
    /// directory or a link applied to that entry alone, not to the next file. A
    /// pax header whose records do not read stops the archive.
    #[test]
    fn a_tar_reads_base_256_sizes_pax_sizes_and_names_for_one_entry() {
        let mut archive = header("big", b'0', 0, false, |h| {
            h[124..136].copy_from_slice(&[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5]);
        });
        archive.extend(blocks(b"12345"));
        archive.extend(pax_of(&[("size", "3")]));
        archive.extend(header("sized", b'0', 9, false, |_| {}));
        archive.extend(blocks(b"abc"));
        archive.extend(header("timed", b'0', 2, true, |h| h[345..357].copy_from_slice(&octal_field(1_500_000_000, 12))));
        archive.extend(blocks(b"hi"));
        archive.extend(pax_of(&[("path", "named-dir/")]));
        archive.extend(header("d/", b'5', 0, false, |_| {}));
        archive.extend(header("././@LongLink", b'L', 9, true, |_| {}));
        archive.extend(blocks(b"long-link"));
        archive.extend(header("l", b'2', 0, true, |_| {}));
        archive.extend(header("file", b'0', 2, false, |_| {}));
        archive.extend(blocks(b"ok"));
        archive.extend([0u8; 1024]);
        let opened = tar(&archive).expect("reads");
        assert!(opened.errors.is_empty(), "{:?}", opened.errors);
        let read: Vec<(&str, &[u8])> = opened.members.iter().map(|m| (m.path.as_str(), m.bytes.as_slice())).collect();
        assert_eq!(read, [("big", &b"12345"[..]), ("sized", &b"abc"[..]), ("timed", &b"hi"[..]), ("file", &b"ok"[..])]);
        let mut broken = header("./PaxHeaders/entry", b'x', 8, false, |_| {});
        broken.extend(blocks(b"8 path=x"));
        broken.extend([0u8; 1024]);
        assert_eq!(tar(&broken).expect_err("no line feed"), "a pax header whose records do not read at 0: a record that ends with no line feed at byte 0");
    }

    /// The members of each tar the file `TREX_TAR_LIST` names, one path per
    /// line, written to `TREX_TAR_OUT` for a comparison with another reader:
    /// one line per member, the tar's path, `member`, the member's path, its
    /// size and the SHA-256 of its bytes in hex, tab-separated; a line
    /// `member_error` with the words for a member that does not read, and a
    /// line `error` with the words for a tar that does not read.
    #[test]
    #[ignore = "a measurement over the tars TREX_TAR_LIST names, written to TREX_TAR_OUT"]
    fn the_members_of_each_tar_a_list_names() {
        use std::fmt::Write as _;
        let list = std::env::var("TREX_TAR_LIST").expect("TREX_TAR_LIST names the list of tars");
        let out = std::env::var("TREX_TAR_OUT").expect("TREX_TAR_OUT names the file to write");
        let mut written = String::new();
        for path in std::fs::read_to_string(&list).expect("the list reads").lines().filter(|line| !line.is_empty()) {
            let bytes = std::fs::read(path).expect("a tar the list names reads");
            match tar(&bytes) {
                Ok(opened) => {
                    for member in &opened.members {
                        let sum: String = crate::checksum::sha256(&member.bytes).iter().map(|byte| format!("{byte:02x}")).collect();
                        writeln!(written, "{path}\tmember\t{}\t{}\t{sum}", member.path, member.bytes.len()).expect("a line is written");
                    }
                    for why in &opened.errors {
                        writeln!(written, "{path}\tmember_error\t{why}").expect("a line is written");
                    }
                }
                Err(why) => writeln!(written, "{path}\terror\t{why}").expect("a line is written"),
            }
        }
        std::fs::write(&out, written).expect("the measurement is written");
    }

    /// A gzip file of a tar, a ZIP or a SQLite database opens as what it
    /// contains: a tar packed in members of 50 bytes, whose first 512 bytes
    /// run across eleven of them, as one packed in a single member does.
    #[test]
    fn a_gzip_of_a_tar_a_zip_or_a_database_opens_as_what_it_contains() {
        let archive = tar_of(&[("a.txt", b"hello\n")]);
        let in_one = open(&gzip_of(&archive)).expect("a container").expect("reads");
        assert_eq!(in_one.kind, "tar");
        let in_members: Vec<u8> = archive.chunks(50).flat_map(gzip_of).collect();
        assert_eq!(open(&in_members).expect("a container").expect("reads"), in_one);
        let deflated = &vectors::ZLIB[2..vectors::ZLIB.len() - 4];
        let packed_zip = zip_of(&[("notes.txt", vectors::TEXT, Some(deflated))]);
        assert_eq!(open(&gzip_of(&packed_zip)).expect("a container").expect("reads"), zip(&packed_zip).expect("reads"));
        // A database of one page of 512 bytes, its schema empty.
        let mut database = crate::sqlite::MAGIC.to_vec();
        database.extend_from_slice(&[0x02, 0x00, 1, 1, 0, 64, 32, 32]);
        database.resize(100, 0);
        database[28..32].copy_from_slice(&1u32.to_be_bytes());
        database[44..48].copy_from_slice(&4u32.to_be_bytes());
        database[56..60].copy_from_slice(&1u32.to_be_bytes());
        database.extend_from_slice(&[0x0D, 0, 0, 0, 0, 0x02, 0x00, 0]);
        database.resize(512, 0);
        let opened = open(&gzip_of(&database)).expect("a container");
        assert_eq!(opened, crate::sqlite::members(&database));
        assert_eq!(opened.expect("reads").kind, "sqlite");
    }

    /// A gzip file that contains no container is read as far as its first 512
    /// bytes and no further: four megabytes of text, which a whole inflate is
    /// refused under a ceiling of one, open as none under it.
    #[test]
    fn a_gzip_of_text_is_read_only_as_far_as_its_head() {
        use crate::spill::{Ceiling, REGION_STEP};
        let packed = vectors::gzip_of_repeats(b"the walk reads a line or two of this\n", 4 * REGION_STEP);
        let ceiling = Ceiling::at(REGION_STEP);
        let whole = crate::inflate::gunzip_bytes(&packed);
        let opened = open(&packed);
        drop(ceiling);
        assert!(whole.expect_err("refused under the ceiling").refused.is_some());
        assert_eq!(opened, None);
        assert_eq!(crate::inflate::gunzip_bytes(&packed).expect("decodes").len(), 4 * REGION_STEP);
    }

    /// A gzip file whose first 512 bytes do not decode is named as one that
    /// does not, as the walk names it, and one that breaks past them and
    /// contains no container opens as none, so its break is met where its
    /// bytes are read.
    #[test]
    fn a_gzip_broken_in_its_head_is_named_and_one_broken_past_it_opens_as_none() {
        let text: Vec<u8> = (0..70_000u32).map(|k| b"plain words\n"[(k % 12) as usize]).collect();
        let mut early = gzip_of(&text);
        early[10 + 3] ^= 0xFF;
        assert_eq!(open(&early), Some(Err("a stored block whose length and its complement disagree at byte 11".to_string())));
        let mut late = gzip_of(&text);
        late[10 + 5 + 65_535 + 3] ^= 0xFF;
        assert_eq!(open(&late), None);
        assert_eq!(
            crate::inflate::gunzip_bytes(&late).expect_err("broken past the head").to_string(),
            format!("a stored block whose length and its complement disagree at byte {}", 10 + 5 + 65_535 + 1)
        );
    }

    /// A gigabyte of zeros in 6.8 MB of gzip is left to the reading of its
    /// bytes, which the system's refusal stops with its kind: under a ceiling
    /// of a megabyte, it opens as none, and the `detect` lens's way through
    /// is refused that megabyte. The ceiling is on address space reserved
    /// ahead, which a 32-bit target cannot reserve for a gigabyte; there the
    /// spill store for its tokens is refused instead.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_gigabyte_of_zeros_is_left_to_the_reading_which_is_refused_by_kind() {
        use crate::spill::{Ceiling, REGION_STEP, ReadError, Refused};
        let zeros = vectors::gzip_of_repeats(&[0], 1 << 30);
        assert!(zeros.len() < 7_000_000, "{} bytes", zeros.len());
        let detect = crate::lens::parse("detect").expect("a lens");
        let ceiling = Ceiling::at(REGION_STEP);
        let opened = open(&zeros);
        let read = crate::lens::read(&zeros, &detect);
        drop(ceiling);
        assert_eq!(opened, None);
        match read {
            Ok(reading) => panic!("read through {:?} where the system refused the memory", reading.path),
            Err(ReadError::Refused { refused: Refused::Memory { bytes }, words }) => {
                assert_eq!(bytes, REGION_STEP);
                assert!(words.contains(&format!("gzip: the system refused {REGION_STEP} bytes of memory at byte ")), "{words}");
            }
            Err(other) => panic!("not refused by the system: {other}"),
        }
    }

    /// A lzip file of a tar opens as the tar it contains, its first 512 bytes
    /// read and the rest read on from there; one of text opens as none. One
    /// whose stream is wrong at its start is named as the whole decode names
    /// it, and one broken past its first 512 bytes opens as none, its break
    /// met where its bytes are read.
    #[test]
    fn a_lzip_file_opens_as_what_it_contains_from_its_first_bytes() {
        let tar_lz = std::fs::read(crate::oracle::source_dir("file-type").join("fixture").join("fixture.tar.lz")).expect("fixture.tar.lz");
        let tar = crate::lzip::decode(&tar_lz).expect("decodes").out.bytes;
        let opened = open(&tar_lz).expect("a container");
        assert_eq!(opened, open(&tar).expect("a tar"));
        assert_eq!(opened.expect("reads").kind, "tar");
        let dumps = crate::oracle::dumps("lzip");
        let text = dumps.iter().find(|d| d.name == "test.txt.lz").expect("test.txt.lz").data();
        assert_eq!(open(&text), None);
        // The range coder's first code, after its first byte, all ones.
        let mut opening = text.clone();
        opening[7..11].fill(0xFF);
        let error = crate::lzip::decode(&opening).expect_err("a first code of all ones").to_string();
        assert_eq!(error, "member 1: the range coder's first code at 0 is all ones");
        assert_eq!(open(&opening), Some(Err(error)));
        // The CRC-32 opens the trailer, the last 20 bytes of a version 1 member.
        let mut late = text.clone();
        let crc_at = late.len() - 20;
        late[crc_at] ^= 1;
        assert_eq!(open(&late), None);
        assert_eq!(crate::lzip::decode(&late).expect_err("a CRC-32 the bytes do not match").to_string(), "member 1 has a CRC-32 its bytes do not match");
    }

    /// A lzip member of zeros whose bytes expand past what the system gives
    /// is left by the walk, which reads its first bytes alone, to the reading
    /// of its bytes, which the system's refusal stops with its kind: under a
    /// ceiling of a megabyte on vectors, it opens as none, and the `lzip`
    /// lens's way through is refused for memory.
    #[test]
    fn a_lzip_member_of_zeros_is_left_to_the_reading_which_is_refused_by_kind() {
        use crate::spill::{Ceiling, ReadError, ReadErrorKind};
        let mut member = b"LZIP\x01\x17".to_vec();
        member.extend_from_slice(&[0u8; 1 << 16]);
        let lens = crate::lens::parse("lzip").expect("a lens");
        let ceiling = Ceiling::vectors(1 << 20);
        let opened = open(&member);
        let read = crate::lens::read(&member, &lens);
        drop(ceiling);
        assert_eq!(opened, None);
        match read {
            Ok(reading) => panic!("read through {:?} where the system refused the memory", reading.path),
            Err(refused @ ReadError::Refused { .. }) => {
                assert_eq!(refused.kind(), ReadErrorKind::Memory, "{refused}");
                let words = refused.to_string();
                assert!(words.contains("lzip: member 1: the system refused "), "{words}");
            }
            Err(other) => panic!("not refused by the system: {other}"),
        }
    }

    /// An xz file of a tar opens as the tar it contains, its first 512 bytes
    /// read and the rest read on from there; one of text opens as none. One
    /// whose stream header is wrong is named as the whole decode names it,
    /// and one whose block check is wrong, past its first 512 bytes, opens as
    /// none, its break met where its bytes are read.
    #[test]
    fn an_xz_file_opens_as_what_it_contains_from_its_first_bytes() {
        let tar_xz = std::fs::read(crate::oracle::source_dir("file-type").join("fixture").join("fixture.tar.xz")).expect("fixture.tar.xz");
        let tar = crate::xz::decode(&tar_xz).expect("decodes").out.bytes;
        let opened = open(&tar_xz).expect("a container");
        assert_eq!(opened, open(&tar).expect("a tar"));
        assert_eq!(opened.expect("reads").kind, "tar");
        let dumps = crate::oracle::dumps("xz-written");
        let text = dumps.iter().find(|d| d.name == "text-check-crc64.xz").expect("text-check-crc64.xz").data();
        let decoded = crate::xz::decode(&text).expect("decodes");
        assert!(decoded.out.bytes.len() > 512, "{} bytes", decoded.out.bytes.len());
        assert_eq!(open(&text), None);
        let mut header = text.clone();
        header[8] ^= 1;
        let error = crate::xz::decode(&header).expect_err("a stream header whose CRC-32 is wrong").to_string();
        assert_eq!(error, "a stream header at byte 0 whose CRC-32 its flags do not match");
        assert_eq!(open(&header), Some(Err(error)));
        let block = &decoded.blocks[0];
        let mut late = text.clone();
        late[block.at + block.len - 8] ^= 1;
        assert_eq!(open(&late), None);
        assert_eq!(crate::xz::decode(&late).expect_err("a check the bytes do not match").to_string(), "a block at byte 12 whose crc64 check its bytes do not match");
    }

    /// An xz block of zeros whose bytes expand past what the system gives is
    /// left by the walk, which reads its first bytes alone, to the reading of
    /// its bytes, which the system's refusal stops with its kind: a block
    /// whose one LZMA2 chunk states 2 MiB over 64 KiB of zeros, under a
    /// ceiling of a megabyte on vectors, opens as none, and the `xz` lens's
    /// way through is refused for memory.
    #[test]
    fn an_xz_block_of_zeros_is_left_to_the_reading_which_is_refused_by_kind() {
        use crate::spill::{Ceiling, ReadError, ReadErrorKind};
        let flags = [0x00, 0x04];
        let mut file = b"\xFD7zXZ\x00".to_vec();
        file.extend_from_slice(&flags);
        file.extend_from_slice(&crate::inflate::crc32(&flags).to_le_bytes());
        // A header of 12 bytes: one filter, LZMA2 under a 64 KiB dictionary,
        // no sizes stated, padding, then its CRC-32.
        let header = [0x02, 0x00, 0x21, 0x01, 0x08, 0x00, 0x00, 0x00];
        file.extend_from_slice(&header);
        file.extend_from_slice(&crate::inflate::crc32(&header).to_le_bytes());
        // One chunk resetting the dictionary and setting the properties,
        // stating 2 MiB from the high five bits of its control byte and the
        // two bytes after it, its data the zeros, then the end byte.
        file.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x5D]);
        file.extend_from_slice(&[0u8; 1 << 16]);
        file.push(0x00);
        let lens = crate::lens::parse("xz").expect("a lens");
        let ceiling = Ceiling::vectors(1 << 20);
        let opened = open(&file);
        let read = crate::lens::read(&file, &lens);
        drop(ceiling);
        assert_eq!(opened, None);
        match read {
            Ok(reading) => panic!("read through {:?} where the system refused the memory", reading.path),
            Err(refused @ ReadError::Refused { .. }) => {
                assert_eq!(refused.kind(), ReadErrorKind::Memory, "{refused}");
                let words = refused.to_string();
                assert!(words.contains("xz: block 1 at byte 12: the system refused "), "{words}");
            }
            Err(other) => panic!("not refused by the system: {other}"),
        }
    }

    #[test]
    fn only_a_file_archive_opens_as_one() {
        let archive = tar_of(&[("a.txt", b"hello\n")]);
        let opened = open_archive(&archive).expect("an archive").expect("reads");
        assert_eq!((opened.kind, opened.members.len()), ("tar", 1));
        let packed = open_archive(&gzip_of(&archive)).expect("a gzip containing one").expect("reads");
        assert_eq!(packed.kind, "tar");
        assert!(open_archive(&gzip_of(b"just text")).is_none());
        assert!(may_be_archive(&gzip_of(b"just text")));
        assert!(!may_be_archive(b"\x7FELF") && may_be_container(b"\x7FELF"));
        assert!(!may_be_archive(b"SQLite format 3\0") && may_be_container(b"SQLite format 3\0"));
        assert!(open_archive(b"\x7FELF").is_none(), "{:?}", open(b"\x7FELF"));
        assert!(open_archive(b"plain text").is_none());
    }

    /// An end of central directory record stating more headers than the
    /// bytes from the directory can hold is refused as cut short before a
    /// store is made for them: 65535 in a file of 22 bytes.
    #[test]
    fn a_directory_count_the_bytes_left_cannot_hold_is_cut_short() {
        let end = [&b"PK\x05\x06\0\0\0\0"[..], &u16::MAX.to_le_bytes(), &u16::MAX.to_le_bytes(), &[0; 10]].concat();
        match zip(&end) {
            Ok(opened) => panic!("a directory of {} members read from 22 bytes", opened.members.len()),
            Err(why) => assert_eq!(why, "a central directory of 65535 headers cut short at 0"),
        }
    }

    #[test]
    fn a_zip_gives_its_members_checked_against_the_directory() {
        // The zlib vector less its two-byte header and four-byte check is the
        // raw deflate stream of a ZIP member.
        let deflated = &vectors::ZLIB[2..vectors::ZLIB.len() - 4];
        let archive =
            zip_of(&[("x/y.txt", b"stored text", None), ("notes.txt", vectors::TEXT, Some(deflated)), ("z", b"", None)]);
        let opened = zip(&archive).expect("reads");
        let names: Vec<&str> = opened.members.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(names, ["x/y.txt", "notes.txt", "z"]);
        assert_eq!(&opened.members[0].bytes[..], b"stored text");
        assert_eq!(opened.members[1].bytes, vectors::TEXT);
        assert!(opened.errors.is_empty());
        assert_eq!(open(&archive).expect("a container").expect("reads").kind, "zip");
        let mut wrong = archive.clone();
        wrong[30 + 7] ^= 1;
        let checked = zip(&wrong).expect("reads the directory");
        assert_eq!(checked.members.len(), 2);
        assert_eq!(checked.errors, ["x/y.txt: a CRC-32 the bytes do not match"]);
        assert_eq!(zip(b"PK\x03\x04").expect_err("no directory"), "no end of central directory record");
    }

    /// A deflated member whose data breaks names the archive's byte, as the
    /// directory's errors do: past the members before it and its own local
    /// header.
    #[test]
    fn a_zip_members_broken_data_names_the_archives_byte() {
        // A stored block whose length and its complement disagree, named at
        // byte 1 of the member's data.
        let broken: &[u8] = &[0x01, 0x05, 0x00, 0x00, 0x00];
        let archive = zip_of(&[("a.txt", b"stored", None), ("bad.txt", b"hello", Some(broken))]);
        // The first member takes 30 + 5 + 6 = 41 bytes, and the second's data
        // starts 30 + 7 bytes past its own header, at byte 78.
        let opened = zip(&archive).expect("reads the directory");
        assert_eq!(opened.members.len(), 1);
        assert_eq!(opened.errors, ["bad.txt: a stored block whose length and its complement disagree at byte 79"]);
    }

    /// A deflated member read alone, on the thread that asks, names the
    /// archive's byte where its data breaks: the byte its data starts at
    /// past the byte of the data the stream names.
    #[test]
    fn a_member_read_alone_names_the_archives_byte_where_its_data_breaks() {
        let broken: &[u8] = &[0x01, 0x05, 0x00, 0x00, 0x00];
        let entry = super::Entry { path: "bad.txt".to_string(), method: 8, crc: 0, size: 5, data: broken, start: 78 };
        let read = super::read_entry(&entry, &|run| super::Bytes::copied(&broken[run]));
        assert_eq!(read, Err("a stored block whose length and its complement disagree at byte 79".to_string()));
    }

    /// One round of what a walk costs over the file `TREX_WALK_FIXTURE`
    /// names, for a runner that calls it once per round: [`open`], as a walk
    /// asks whether the file is a container and opens it where it is; the
    /// file read through the lens `TREX_WALK_LENS` names, `gzip` where it
    /// names none, as the reading of a file the walk hands on reads it; the
    /// two one after the other, the read where the file does not open as a
    /// container, as a walk and its reading take them; and a copy of the
    /// file's bytes as the control, in an order the round `TREX_ROUND` names
    /// rotates. Each arm prints its milliseconds. Before the arms the file is
    /// opened and read through the lens once, so every build starts its arms
    /// with the whole file decoded once in the process, whatever its open
    /// decodes.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_WALK_FIXTURE, TREX_WALK_LENS and TREX_ROUND"]
    fn where_a_walk_spends_its_time() {
        let path = std::env::var("TREX_WALK_FIXTURE").expect("TREX_WALK_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let lens_name = match std::env::var("TREX_WALK_LENS") {
            Ok(name) => name,
            Err(std::env::VarError::NotPresent) => "gzip".to_string(),
            Err(e) => panic!("TREX_WALK_LENS: {e}"),
        };
        let data = std::fs::read(&path).expect("the fixture reads");
        let lens = crate::lens::parse(&lens_name).expect("a lens");
        if let Some(Err(why)) = open(&data) {
            panic!("{path} does not open: {why}");
        }
        drop(crate::lens::read(&data, &lens).expect("reads"));
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 4] = [
            ("open", Box::new(|| drop(std::hint::black_box(open(&data))))),
            ("lens", Box::new(|| drop(std::hint::black_box(crate::lens::read(&data, &lens).expect("reads"))))),
            ("open and lens", Box::new(|| {
                if std::hint::black_box(open(&data)).is_none() {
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

    /// A compress file of a tar, a ZIP or a SQLite database opens as what it
    /// contains, read on from its head: a tar under the widths and modes
    /// compress writes, a ZIP and a database of one page.
    #[test]
    fn a_compress_file_of_a_tar_a_zip_or_a_database_opens_as_what_it_contains() {
        use crate::compress_z::build::compress;
        let archive = tar_of(&[("a.txt", b"hello\n"), ("b.txt", &[b'x'; 3000])]);
        let opened = open(&archive).expect("a container").expect("reads");
        for (max_bits, block_mode) in [(9, true), (12, false), (16, true)] {
            assert_eq!(open(&compress(&archive, max_bits, block_mode)).expect("a container").expect("reads"), opened, "{max_bits} bits, block {block_mode}");
        }
        let deflated = &vectors::ZLIB[2..vectors::ZLIB.len() - 4];
        let packed_zip = zip_of(&[("notes.txt", vectors::TEXT, Some(deflated))]);
        assert_eq!(open(&compress(&packed_zip, 16, true)).expect("a container").expect("reads"), zip(&packed_zip).expect("reads"));
        // A database of one page of 512 bytes, its schema empty.
        let mut database = crate::sqlite::MAGIC.to_vec();
        database.extend_from_slice(&[0x02, 0x00, 1, 1, 0, 64, 32, 32]);
        database.resize(100, 0);
        database[28..32].copy_from_slice(&1u32.to_be_bytes());
        database[44..48].copy_from_slice(&4u32.to_be_bytes());
        database[56..60].copy_from_slice(&1u32.to_be_bytes());
        database.extend_from_slice(&[0x0D, 0, 0, 0, 0, 0x02, 0x00, 0]);
        database.resize(512, 0);
        let opened = open(&compress(&database, 16, true)).expect("a container");
        assert_eq!(opened, crate::sqlite::members(&database));
        assert_eq!(opened.expect("reads").kind, "sqlite");
    }

    /// A compress file that contains no container is read as far as its
    /// first 512 bytes and no further: four megabytes of text, which a whole
    /// decode is refused under a ceiling of one over the vectors that hold its
    /// bytes, open as none under it.
    #[test]
    fn a_compress_file_of_text_is_read_only_as_far_as_its_head() {
        use crate::spill::{Ceiling, REGION_STEP};
        let line = b"the walk reads a line or two of this\n";
        let text: Vec<u8> = (0..4 * REGION_STEP).map(|k| line[k % line.len()]).collect();
        let packed = crate::compress_z::build::compress(&text, 16, true);
        let ceiling = Ceiling::vectors(REGION_STEP);
        let whole = crate::compress_z::decode(&packed);
        let opened = open(&packed);
        drop(ceiling);
        assert_eq!(whole.expect_err("refused under the ceiling").kind(), crate::spill::ReadErrorKind::Memory);
        assert_eq!(opened, None);
        assert!(crate::compress_z::decode(&packed).expect("decodes").out.bytes == text);
    }

    /// A compress file whose first 512 bytes do not decode is named as one
    /// that does not, as the walk names it, and one that breaks past them and
    /// contains no container opens as none, so its break is met where its
    /// bytes are read.
    #[test]
    fn a_compress_file_broken_in_its_head_is_named_and_one_broken_past_it_opens_as_none() {
        use crate::compress_z::{build::compress, decode};
        let text: Vec<u8> = (0..20_000u32).map(|k| b"plain words\n"[(k % 12) as usize] ^ ((k / 1999) as u8 & 1)).collect();
        let coded = compress(&text, 12, true);
        // Three bytes of ones from `at` on: the first position from `from` on
        // at which they make a code the stream refuses.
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
        assert_eq!(open(&early), Some(Err(decode(&early).expect_err("refused").to_string())));
        let late = broken_from(coded.len() / 2);
        assert_eq!(open(&late), None);
        assert!(decode(&late).is_err());
    }

    /// Every Matroska, WebM, AVI, FLV, transport stream, ISO base media and
    /// Ogg file the corpus contains walks to the streams ffmpeg demuxes, as
    /// tools/container_oracle.py dumps them: each member ffmpeg names, under
    /// the same name, with the same bytes, an H.264 or HEVC stream as
    /// Annex B and an AAC stream as ADTS on both sides, with the codec ffmpeg
    /// names. An Ogg member opens with the codec headers ffmpeg keeps as
    /// extradata, so ffmpeg's packets end it. A file ffmpeg refuses is
    /// compared on nothing.
    #[test]
    fn every_corpus_container_walks_to_the_streams_ffmpeg_demuxes() {
        const WALKED: [&str; 7] = ["mkv", "webm", "avi", "flv", "mpegts", "mp4", "ogg"];
        let mut checked = 0;
        let mut compared = 0;
        let mut problems = Vec::new();
        for source in ["file-type", "small"] {
            let dir = crate::oracle::corpus_dir().join("oracle").join(source);
            for dump in crate::oracle::dumps_of(source, |format| WALKED.contains(&format)) {
                if dump.error.is_some() {
                    continue;
                }
                let name = format!("{source}/{}", dump.name);
                let data = dump.data();
                checked += 1;
                // A file ffmpeg finds no stream in may be one the walk
                // refuses for the same want.
                let opened = match open(&data) {
                    Some(Ok(opened)) => opened,
                    Some(Err(_why)) if dump.members.is_empty() => continue,
                    Some(Err(why)) => {
                        problems.push(format!("{name}: the walk refuses it: {why}"));
                        continue;
                    }
                    None => {
                        problems.push(format!("{name}: the walk does not open it"));
                        continue;
                    }
                };
                let ours: Vec<&str> = opened.members.iter().map(|m| m.path.as_str()).collect();
                for theirs in &dump.members {
                    let Some(member) = opened.members.iter().find(|m| m.path == theirs.name) else {
                        problems.push(format!(
                            "{name}: no member {} where ffmpeg demuxes one; the members are {} and the errors {:?}",
                            theirs.name,
                            ours.join(", "),
                            opened.errors
                        ));
                        continue;
                    };
                    // A PCM stream is `pcm` or `float` with its layout in
                    // fields, where ffmpeg names the layout in the codec.
                    if let Some(codec) = theirs.field("codec") {
                        let encoding = member.fields.iter().find(|f| f.name == "encoding").map(|f| f.shown());
                        let pcm = encoding.as_deref() == Some("encoding=pcm") || encoding.as_deref() == Some("encoding=float");
                        if !pcm && encoding.as_deref() != Some(format!("encoding={codec}").as_str()) {
                            problems.push(format!("{name}/{}: {} where ffmpeg names the codec {codec}", theirs.name, encoding.unwrap_or_else(|| "no encoding".to_string())));
                        }
                    }
                    let Some(file) = theirs.field("file") else { continue };
                    let bytes = std::fs::read(dir.join(file)).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dir.join(file).display()));
                    compared += 1;
                    let same = if dump.format == "ogg" { member.bytes.ends_with(&bytes) } else { member.bytes == bytes };
                    if !same {
                        let hex = |b: &[u8], at: usize| -> String { b.iter().skip(at.saturating_sub(8)).take(24).map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ") };
                        let differ = member.bytes.iter().zip(&bytes).position(|(a, b)| a != b).unwrap_or(member.bytes.len().min(bytes.len()));
                        problems.push(format!(
                            "{name}/{}: {} bytes where ffmpeg gives {}, the first difference at byte {differ}: ours {} / theirs {}; errors {:?}",
                            theirs.name,
                            member.bytes.len(),
                            bytes.len(),
                            hex(&member.bytes, differ),
                            hex(&bytes, differ),
                            opened.errors
                        ));
                    }
                }
            }
        }
        assert!(problems.is_empty(), "{} of {checked} files:\n{}", problems.len(), problems.join("\n"));
        assert!(compared >= 20, "{compared} members compared over {checked} files");
    }
}
