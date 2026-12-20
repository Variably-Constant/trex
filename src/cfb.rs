//! A Compound File, Microsoft's OLE2 structured storage, read as its streams.
//! Word 97 and Excel 97 documents, PowerPoint presentations, Visio drawings,
//! Outlook messages and Windows installers are Compound Files: a header, a
//! file allocation table reached through the DIFAT, a directory of storages
//! and streams in a chain of sectors, a mini FAT and the mini stream the root
//! entry holds for the streams under the cutoff, and every stream of every
//! storage as a member named by its storage path, `WordDocument`,
//! `_VBA_PROJECT_CUR/VBA/Module1`. A stream's name in the directory may open
//! with a control character, `\x01CompObj`; the path drops it, as the
//! registry's container signatures write the name, and the member's `name`
//! field keeps it.
//!
//! ```
//! assert!(trex::cfb::is_cfb(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"));
//! assert!(!trex::cfb::is_cfb(b"PK\x03\x04"));
//! ```

use crate::archive::{Member, Opened};
use crate::detect::Field;

/// The eight bytes a Compound File opens with.
pub const MAGIC: &[u8; 8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";

/// The FAT entry of a sector no chain uses.
const FREE: u32 = 0xFFFF_FFFF;
/// The FAT entry that ends a chain.
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
/// The highest number a sector can have; the values above it are marks.
const MAX_REGULAR: u32 = 0xFFFF_FFFA;
/// A directory entry's sibling or child field naming no entry.
const NO_ENTRY: u32 = 0xFFFF_FFFF;
const HEADER_LEN: usize = 512;
const ENTRY_LEN: usize = 128;
const STORAGE: u8 = 1;
const STREAM: u8 = 2;
const ROOT: u8 = 5;

/// Whether `head` opens a Compound File.
#[must_use]
pub fn is_cfb(head: &[u8]) -> bool {
    head.starts_with(MAGIC)
}

fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk::<2>()?))
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk::<4>()?))
}

fn u64_le(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(*b.get(at..)?.first_chunk::<8>()?))
}

/// The header: the version, the sector sizes, and where the FAT, the
/// directory, the mini FAT and the DIFAT start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub major_version: u16,
    pub minor_version: u16,
    /// 512 bytes in a version 3 file, 4096 in a version 4 file.
    pub sector_size: usize,
    /// 64 bytes.
    pub mini_sector_size: usize,
    pub fat_sectors: u32,
    pub first_directory_sector: u32,
    /// The size under which a stream is kept in the mini stream.
    pub mini_stream_cutoff: u32,
    pub first_mini_fat_sector: u32,
    pub mini_fat_sectors: u32,
    pub first_difat_sector: u32,
    pub difat_sectors: u32,
}

/// The header of `b`.
///
/// # Errors
///
/// No signature, fewer than 512 bytes, a byte order other than little-endian,
/// a major version other than 3 or 4, or a sector shift or a mini sector
/// shift that is not the version's.
pub fn header(b: &[u8]) -> Result<Header, String> {
    if !is_cfb(b) {
        return Err("no Compound File signature".to_string());
    }
    let short = || format!("a header of {} bytes, short of {HEADER_LEN}", b.len());
    let byte_order = u16_le(b, 28).ok_or_else(short)?;
    if byte_order != 0xFFFE {
        return Err(format!("a byte order mark of {byte_order:04X}, not FFFE"));
    }
    let major_version = u16_le(b, 26).ok_or_else(short)?;
    let shift = u16_le(b, 30).ok_or_else(short)?;
    let sector_size = match (major_version, shift) {
        (3, 9) => 512,
        (4, 12) => 4096,
        (3, _) => return Err(format!("a sector shift of {shift} in a version 3 file, which takes 9")),
        (4, _) => return Err(format!("a sector shift of {shift} in a version 4 file, which takes 12")),
        _ => return Err(format!("a major version of {major_version}, not 3 or 4")),
    };
    let mini_shift = u16_le(b, 32).ok_or_else(short)?;
    if mini_shift != 6 {
        return Err(format!("a mini sector shift of {mini_shift}, not 6"));
    }
    if b.len() < HEADER_LEN {
        return Err(short());
    }
    let word = |at: usize| u32_le(b, at).expect("an offset inside the header, whose length was checked");
    Ok(Header {
        major_version,
        minor_version: u16_le(b, 24).ok_or_else(short)?,
        sector_size,
        mini_sector_size: 64,
        fat_sectors: word(44),
        first_directory_sector: word(48),
        mini_stream_cutoff: word(56),
        first_mini_fat_sector: word(60),
        mini_fat_sectors: word(64),
        first_difat_sector: word(68),
        difat_sectors: word(72),
    })
}

/// Sector `n`, which follows the header and `n` sectors of the header's size.
fn sector<'a>(b: &'a [u8], h: &Header, n: u32) -> Result<&'a [u8], String> {
    let size = h.sector_size as u64;
    let start = (u64::from(n) + 1) * size;
    let end = start + size;
    if end > b.len() as u64 {
        return Err(format!("sector {n} at byte {start} runs past the end of the {} bytes", b.len()));
    }
    Ok(&b[start as usize..end as usize])
}

/// The little-endian words of a sector.
fn words(sector: &[u8]) -> impl Iterator<Item = u32> + '_ {
    sector.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c))
}

/// The FAT, one entry a sector: the FAT sectors the header's DIFAT entries
/// name, then the ones the DIFAT chain names, each sector's last word the
/// chain's next link.
fn fat(b: &[u8], h: &Header) -> Result<Vec<u32>, String> {
    let mut fat_sectors: Vec<u32> = words(&b[76..HEADER_LEN]).filter(|&n| n < MAX_REGULAR).collect();
    let mut next = h.first_difat_sector;
    let mut walked = 0u32;
    while next < MAX_REGULAR {
        if walked >= h.difat_sectors {
            return Err(format!("the DIFAT chain runs past the {} sectors the header counts", h.difat_sectors));
        }
        let s = sector(b, h, next).map_err(|e| format!("the DIFAT: {e}"))?;
        let entries: Vec<u32> = words(s).collect();
        let (links, tail) = entries.split_at(entries.len() - 1);
        fat_sectors.extend(links.iter().copied().filter(|&n| n < MAX_REGULAR));
        next = tail[0];
        walked += 1;
    }
    let mut fat = Vec::with_capacity(fat_sectors.len() * (h.sector_size / 4));
    for n in fat_sectors {
        let s = sector(b, h, n).map_err(|e| format!("the FAT: {e}"))?;
        fat.extend(words(s));
    }
    Ok(fat)
}

/// The sectors of the chain from `start`, in order, as `table` links them.
fn chain(table: &[u32], start: u32, what: &str) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    let mut n = start;
    while n != END_OF_CHAIN {
        if n >= MAX_REGULAR {
            return Err(format!("{what}: a link of {n:08X} where a sector or the end of the chain is wanted"));
        }
        if out.len() > table.len() {
            return Err(format!("{what}: a chain that loops"));
        }
        out.push(n);
        n = *table.get(n as usize).ok_or_else(|| format!("{what}: sector {n} is past the table's {} entries", table.len()))?;
    }
    Ok(out)
}

/// The first `size` bytes of the chain from `start` through the file's
/// sectors; every byte of the chain where `size` is `None`.
fn read_chain(b: &[u8], h: &Header, fat: &[u32], start: u32, size: Option<u64>, what: &str) -> Result<Vec<u8>, String> {
    let sectors = chain(fat, start, what)?;
    let held = sectors.len() as u64 * h.sector_size as u64;
    let wanted = match size {
        Some(size) if size > held => return Err(format!("{what}: {size} bytes wanted from {} sectors holding {held}", sectors.len())),
        Some(size) => size,
        None => held,
    };
    let wanted = usize::try_from(wanted).map_err(|e| format!("{what}: a size of {wanted} bytes does not fit: {e}"))?;
    let mut out = Vec::with_capacity(wanted);
    for n in sectors {
        let s = sector(b, h, n).map_err(|e| format!("{what}: {e}"))?;
        let need = wanted - out.len();
        out.extend_from_slice(&s[..need.min(s.len())]);
        if out.len() == wanted {
            break;
        }
    }
    Ok(out)
}

/// One directory entry: a storage, a stream, the root, or an unused slot.
#[derive(Clone, Debug)]
struct Entry {
    /// The name as the directory writes it, control characters included.
    name: String,
    kind: u8,
    left: u32,
    right: u32,
    child: u32,
    clsid: [u8; 16],
    start: u32,
    size: u64,
}

/// Every entry of the directory chain, unused ones included, so the sibling
/// and child links index them.
fn directory(b: &[u8], h: &Header, fat: &[u32]) -> Result<Vec<Entry>, String> {
    let bytes = read_chain(b, h, fat, h.first_directory_sector, None, "the directory")?;
    let mut out = Vec::with_capacity(bytes.len() / ENTRY_LEN);
    for raw in bytes.as_chunks::<ENTRY_LEN>().0 {
        let word = |at: usize| u32_le(raw, at).expect("an entry holds 128 bytes");
        // The name's length counts its terminating zero.
        let len = usize::from(u16_le(raw, 64).expect("an entry holds 128 bytes"));
        let name_len = if (2..=64).contains(&len) { len - 2 } else { 0 };
        let units: Vec<u16> = raw[..name_len].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        let size = u64_le(raw, 120).expect("an entry holds 128 bytes");
        // A version 3 file's size is its low word; the high word is not kept.
        let size = if h.major_version == 3 { size & 0xFFFF_FFFF } else { size };
        let mut clsid = [0u8; 16];
        clsid.copy_from_slice(&raw[80..96]);
        out.push(Entry { name: String::from_utf16_lossy(&units), kind: raw[66], left: word(68), right: word(72), child: word(76), clsid, start: word(116), size });
    }
    Ok(out)
}

/// A stream the directory's tree names: its path, as the registry's container
/// signatures write it, the entry's own name, and the entry's index.
struct Found {
    path: String,
    name: String,
    entry: usize,
}

/// The part a directory name gives a member path: the name with the control
/// characters it opens with dropped, `CompObj` for `\x01CompObj`; a name of
/// nothing else keeps them.
fn part(name: &str) -> &str {
    let bare = name.trim_start_matches(char::is_control);
    if bare.is_empty() { name } else { bare }
}

/// The directory's tree being walked: the entries, which of them were
/// visited, how many storages were, the streams found, and what broke the
/// walk.
struct Walk<'e> {
    entries: &'e [Entry],
    seen: Vec<bool>,
    storages: usize,
    found: Vec<Found>,
    errors: Vec<String>,
}

impl Walk<'_> {
    /// The streams of the tree whose top entry is `top`, a storage's child,
    /// in the tree's order, left before right; a storage's streams follow it
    /// under `prefix` and its name with a slash.
    fn streams(&mut self, top: u32, prefix: &str, depth: usize) {
        let entries = self.entries;
        if depth > entries.len() {
            self.errors.push(format!("{prefix}: storages nested deeper than the directory's {} entries", entries.len()));
            return;
        }
        let mut stack: Vec<usize> = Vec::new();
        let mut cursor = top;
        loop {
            while cursor != NO_ENTRY {
                let id = cursor as usize;
                if id >= entries.len() {
                    self.errors.push(format!("{prefix}: entry {cursor} is past the directory's {} entries", entries.len()));
                    break;
                }
                if self.seen[id] {
                    self.errors.push(format!("{prefix}: entry {id} is linked twice"));
                    break;
                }
                self.seen[id] = true;
                stack.push(id);
                cursor = entries[id].left;
            }
            let Some(id) = stack.pop() else { break };
            let e = &entries[id];
            match e.kind {
                STREAM => self.found.push(Found { path: format!("{prefix}{}", part(&e.name)), name: e.name.clone(), entry: id }),
                STORAGE => {
                    self.storages += 1;
                    self.streams(e.child, &format!("{prefix}{}/", part(&e.name)), depth + 1);
                }
                other => self.errors.push(format!("{prefix}{}: an entry of type {other}, neither a storage nor a stream", part(&e.name))),
            }
            cursor = e.right;
        }
    }
}

/// The directory read and walked: the header, the entries, the streams in
/// tree order, how many storages the tree holds, and what broke the walk.
struct Listing {
    header: Header,
    fat: Vec<u32>,
    entries: Vec<Entry>,
    streams: Vec<Found>,
    storages: usize,
    errors: Vec<String>,
}

/// The header, the tables and the directory's tree of `b`.
///
/// # Errors
///
/// What [`header`] refuses, a FAT or a directory that does not read, or a
/// directory with no root entry.
fn listing(b: &[u8]) -> Result<Listing, String> {
    let header = header(b)?;
    let fat = fat(b, &header)?;
    let entries = directory(b, &header, &fat)?;
    let top = entries.first().filter(|e| e.kind == ROOT).ok_or_else(|| "a directory with no root entry".to_string())?.child;
    let mut walk = Walk { entries: &entries, seen: vec![false; entries.len()], storages: 0, found: Vec::new(), errors: Vec::new() };
    walk.seen[0] = true;
    walk.streams(top, "", 0);
    let Walk { storages, found, errors, .. } = walk;
    Ok(Listing { header, fat, entries, streams: found, storages, errors })
}

/// The mini FAT and the mini stream.
type Mini = (Vec<u32>, Vec<u8>);

/// The mini FAT and the mini stream, which the root entry's chain holds.
fn mini_tables(b: &[u8], h: &Header, fat: &[u32], root: &Entry) -> Result<Mini, String> {
    let mini_fat_bytes = read_chain(b, h, fat, h.first_mini_fat_sector, None, "the mini FAT")?;
    let mini_fat: Vec<u32> = words(&mini_fat_bytes).collect();
    let mini_stream = read_chain(b, h, fat, root.start, Some(root.size), "the mini stream")?;
    Ok((mini_fat, mini_stream))
}

/// The first `size` bytes of the chain from `start` through the mini stream,
/// in sectors of `unit` bytes.
fn read_mini(mini_fat: &[u32], mini_stream: &[u8], unit: usize, start: u32, size: u64, what: &str) -> Result<Vec<u8>, String> {
    let sectors = chain(mini_fat, start, what)?;
    let wanted = usize::try_from(size).map_err(|e| format!("{what}: a size of {size} bytes does not fit: {e}"))?;
    if sectors.len() * unit < wanted {
        return Err(format!("{what}: {wanted} bytes wanted from {} mini sectors holding {}", sectors.len(), sectors.len() * unit));
    }
    let mut out = Vec::with_capacity(wanted);
    for n in sectors {
        let at = n as usize * unit;
        let take = (wanted - out.len()).min(unit);
        let s = mini_stream.get(at..at + take).ok_or_else(|| format!("{what}: mini sector {n} at byte {at} runs past the mini stream's {} bytes", mini_stream.len()))?;
        out.extend_from_slice(s);
        if out.len() == wanted {
            break;
        }
    }
    Ok(out)
}

/// The Compound File `b` as its streams: one member a stream, named by its
/// storage path, holding the stream's bytes, with the directory's own name
/// and the stream's size as fields; a stream that does not read is an error
/// naming it and why, beside the ones that do.
///
/// # Errors
///
/// What [`header`] refuses, a FAT or a directory that does not read, or a
/// directory with no root entry.
pub fn members(b: &[u8]) -> Result<Opened, String> {
    let Listing { header: h, fat, entries, streams, errors, .. } = listing(b)?;
    let root = &entries[0];
    let mut opened = Opened { kind: "cfb", errors, ..Opened::default() };
    // The mini FAT and the mini stream are read when the first stream under
    // the cutoff wants them.
    let mut mini: Option<Result<Mini, String>> = None;
    for Found { path, name, entry } in streams {
        let e = &entries[entry];
        let bytes = if e.size == 0 {
            Ok(Vec::new())
        } else if e.size < u64::from(h.mini_stream_cutoff) {
            match mini.get_or_insert_with(|| mini_tables(b, &h, &fat, root)) {
                Ok((mini_fat, mini_stream)) => read_mini(mini_fat, mini_stream, h.mini_sector_size, e.start, e.size, &path),
                Err(why) => Err(format!("{path}: {why}")),
            }
        } else {
            read_chain(b, &h, &fat, e.start, Some(e.size), &path)
        };
        match bytes {
            Ok(bytes) => opened.members.push(Member { path, bytes: bytes.into(), fields: vec![Field::text("name", name), Field::int("size", e.size)] }),
            Err(why) => opened.errors.push(why),
        }
    }
    Ok(opened)
}

/// A class identifier as text, `00020906-0000-0000-c000-000000000046`: the
/// first three parts little-endian words, the rest in order.
fn clsid_text(c: &[u8; 16]) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
        u16::from_le_bytes([c[4], c[5]]),
        u16::from_le_bytes([c[6], c[7]]),
        c[8],
        c[9],
        c[10],
        c[11],
        c[12],
        c[13],
        c[14],
        c[15]
    )
}

/// What the header and the directory say of the file, for detection: the
/// version, the sector size, how many streams and storages the directory's
/// tree holds, and the root entry's class identifier where it has one.
#[must_use]
pub fn fields(b: &[u8]) -> Vec<Field> {
    let h = match header(b) {
        Ok(h) => h,
        Err(_no_header_that_reads) => return Vec::new(),
    };
    let mut out = vec![Field::int("version", u64::from(h.major_version)), Field::int("sector_size", h.sector_size as u64)];
    let found = match listing(b) {
        Ok(found) => found,
        Err(_a_table_that_does_not_read) => return out,
    };
    out.push(Field::int("streams", found.streams.len() as u64));
    out.push(Field::int("storages", found.storages as u64));
    let root = &found.entries[0];
    if root.clsid.iter().any(|&x| x != 0) {
        out.push(Field::text("root_clsid", clsid_text(&root.clsid)));
    }
    out
}

/// Where the file ends by its FAT: the end of the last sector in use; `None`
/// where the FAT does not read or the file is cut before that end.
#[must_use]
pub fn extent(b: &[u8]) -> Option<usize> {
    let h = match header(b) {
        Ok(h) => h,
        Err(_no_header_that_reads) => return None,
    };
    let fat = match fat(b, &h) {
        Ok(fat) => fat,
        Err(_a_table_that_does_not_read) => return None,
    };
    let last = fat.iter().rposition(|&entry| entry != FREE)?;
    let end = (last as u64 + 2) * h.sector_size as u64;
    (end <= b.len() as u64).then_some(end as usize)
}

#[cfg(test)]
pub(crate) mod build {
    //! A Compound File built in memory for tests: one FAT sector, one
    //! directory sector, one mini FAT sector, one mini stream sector and
    //! the regular sectors the large streams take.

    use super::{END_OF_CHAIN, FREE, NO_ENTRY};

    /// The FAT entry of the sector holding the FAT itself.
    const FAT_SECTOR: u32 = 0xFFFF_FFFD;

    /// One entry to write: its name as the directory writes it, its type,
    /// its left and right siblings, its child, its start sector and size.
    pub(crate) struct Spec {
        pub(crate) name: &'static str,
        pub(crate) kind: u8,
        pub(crate) left: u32,
        pub(crate) right: u32,
        pub(crate) child: u32,
        pub(crate) start: u32,
        pub(crate) size: u64,
    }

    /// A version 3 file: `fat` as sector 0, the directory `entries` as
    /// sectors 1 and 2, `mini_fat` as sector 3, `mini_stream` as sector 4,
    /// then `big`, the bytes of the regular sectors from 5 on. The root
    /// entry's class identifier is `clsid`.
    pub(crate) fn file(fat: &[u32], entries: &[Spec], mini_fat: &[u32], mini_stream: &[u8], big: &[u8], clsid: [u8; 16]) -> Vec<u8> {
        let mut out = vec![0u8; 512];
        out[..8].copy_from_slice(super::MAGIC);
        out[24..26].copy_from_slice(&0x3Eu16.to_le_bytes());
        out[26..28].copy_from_slice(&3u16.to_le_bytes());
        out[28..30].copy_from_slice(&0xFFFEu16.to_le_bytes());
        out[30..32].copy_from_slice(&9u16.to_le_bytes());
        out[32..34].copy_from_slice(&6u16.to_le_bytes());
        out[44..48].copy_from_slice(&1u32.to_le_bytes());
        out[48..52].copy_from_slice(&1u32.to_le_bytes());
        out[56..60].copy_from_slice(&4096u32.to_le_bytes());
        out[60..64].copy_from_slice(&3u32.to_le_bytes());
        out[64..68].copy_from_slice(&1u32.to_le_bytes());
        out[68..72].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
        out[76..80].copy_from_slice(&0u32.to_le_bytes());
        for k in 1..109 {
            out[76 + 4 * k..80 + 4 * k].copy_from_slice(&FREE.to_le_bytes());
        }
        let mut sector0 = vec![FREE; 128];
        sector0[..fat.len()].copy_from_slice(fat);
        out.extend(sector0.iter().flat_map(|w| w.to_le_bytes()));
        let mut directory = vec![0u8; 1024];
        for (k, spec) in entries.iter().enumerate() {
            let at = 128 * k;
            let units: Vec<u8> = spec.name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            directory[at..at + units.len()].copy_from_slice(&units);
            directory[at + 64..at + 66].copy_from_slice(&((units.len() + 2) as u16).to_le_bytes());
            directory[at + 66] = spec.kind;
            directory[at + 68..at + 72].copy_from_slice(&spec.left.to_le_bytes());
            directory[at + 72..at + 76].copy_from_slice(&spec.right.to_le_bytes());
            directory[at + 76..at + 80].copy_from_slice(&spec.child.to_le_bytes());
            if k == 0 {
                directory[at + 80..at + 96].copy_from_slice(&clsid);
            }
            directory[at + 116..at + 120].copy_from_slice(&spec.start.to_le_bytes());
            directory[at + 120..at + 128].copy_from_slice(&spec.size.to_le_bytes());
        }
        out.extend_from_slice(&directory);
        let mut sector2 = vec![FREE; 128];
        sector2[..mini_fat.len()].copy_from_slice(mini_fat);
        out.extend(sector2.iter().flat_map(|w| w.to_le_bytes()));
        let mut sector3 = mini_stream.to_vec();
        sector3.resize(512, 0);
        out.extend_from_slice(&sector3);
        out.extend_from_slice(big);
        out.resize(out.len().div_ceil(512) * 512, 0);
        out
    }

    /// A storage named `name` whose streams start at the entry `child`.
    pub(crate) fn storage(name: &'static str, right: u32, child: u32) -> Spec {
        Spec { name, kind: 1, left: NO_ENTRY, right, child, start: 0, size: 0 }
    }

    /// A stream named `name` of `size` bytes from `start`.
    pub(crate) fn stream(name: &'static str, right: u32, start: u32, size: u64) -> Spec {
        Spec { name, kind: 2, left: NO_ENTRY, right, child: NO_ENTRY, start, size }
    }

    /// A file of a storage `Macros` holding `Module1`, a `\x01CompObj` stream,
    /// both in the mini stream, and a `WordDocument` stream of 4600 bytes in
    /// nine regular sectors: the bytes, and each stream's path and bytes.
    pub(crate) fn sample() -> (Vec<u8>, Vec<(&'static str, Vec<u8>)>) {
        let comp: Vec<u8> = (0..100u32).map(|k| (k * 7 % 251) as u8).collect();
        let module: Vec<u8> = (0..70u32).map(|k| (k * 13 % 253) as u8).collect();
        let word: Vec<u8> = (0..4600u32).map(|k| (k * 3 % 255) as u8).collect();
        let mut mini_stream = comp.clone();
        mini_stream.resize(128, 0);
        mini_stream.extend_from_slice(&module);
        mini_stream.resize(256, 0);
        let fat = [FAT_SECTOR, 2, END_OF_CHAIN, END_OF_CHAIN, END_OF_CHAIN, 6, 7, 8, 9, 10, 11, 12, 13, END_OF_CHAIN];
        let entries = [
            Spec { name: "Root Entry", kind: 5, left: NO_ENTRY, right: NO_ENTRY, child: 1, start: 4, size: 256 },
            storage("Macros", 2, 3),
            stream("\u{1}CompObj", 4, 0, 100),
            stream("Module1", NO_ENTRY, 2, 70),
            stream("WordDocument", NO_ENTRY, 5, 4600),
        ];
        let mini_fat = [1, END_OF_CHAIN, 3, END_OF_CHAIN];
        let clsid = [0x06, 0x09, 0x02, 0x00, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
        let bytes = file(&fat, &entries, &mini_fat, &mini_stream, &word, clsid);
        (bytes, vec![("Macros/Module1", module), ("CompObj", comp), ("WordDocument", word)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::FieldValue;

    fn corpus_dir() -> std::path::PathBuf {
        match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        }
    }

    /// The directory of the corpus source `source`, as tools/corpus.tsv names
    /// it in its `#dir` lines.
    fn corpus_source_dir(source: &str) -> std::path::PathBuf {
        let dir = include_str!("../tools/corpus.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("#dir\t"))
            .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
            .expect("the manifest names the source's directory");
        corpus_dir().join(dir)
    }

    /// The oracle dump's escaping undone: `\t`, `\n`, `\r` and `\\`.
    fn unescaped(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        }
        out
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Every Compound File of the corpus, the file-type fixtures that open
    /// with the signature and the OLE2 container skeletons, read as its
    /// streams as olefile reads them: the same paths, names, sizes and
    /// bytes, and the header's fields as the oracle states them.
    #[test]
    fn every_corpus_compound_file_opens_as_olefile_reads_it() {
        let mut files: Vec<(&str, std::path::PathBuf)> = Vec::new();
        for (source, under) in [("file-type", "fixture"), ("skeleton", "skeleton-container-suite-20170920/ole2")] {
            let dir = corpus_source_dir(source).join(under);
            let entries = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dir.display()));
            for entry in entries {
                let path = entry.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).path();
                if path.is_file() {
                    files.push((source, path));
                }
            }
        }
        files.sort();
        let mut compared = 0usize;
        for (source, path) in files {
            let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            if !is_cfb(&bytes) {
                continue;
            }
            let name = path.file_name().expect("a file name").to_string_lossy().into_owned();
            let dump_path = corpus_dir().join("oracle").join(source).join(format!("{name}.dump"));
            let dump = std::fs::read_to_string(&dump_path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", dump_path.display()));
            let opened = members(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(opened.errors.is_empty(), "{name}: {:?}", opened.errors);
            let mut got: std::collections::BTreeMap<String, (String, u64, String)> = std::collections::BTreeMap::new();
            for m in &opened.members {
                let own = match &m.fields[0].value {
                    FieldValue::Text(s) => s.clone(),
                    other => panic!("{name}: a name field, not {other:?}"),
                };
                let size = match m.fields[1].value {
                    FieldValue::Integer(n) => n,
                    ref other => panic!("{name}: a size field, not {other:?}"),
                };
                got.insert(m.path.clone(), (own, size, hex(&m.bytes)));
            }
            let mut want: std::collections::BTreeMap<String, (String, u64, String)> = std::collections::BTreeMap::new();
            let mut head: Vec<String> = Vec::new();
            for line in dump.lines() {
                let parts: Vec<&str> = line.split('\t').collect();
                match parts.first().copied() {
                    Some("file") => head = parts[1..].iter().map(|p| (*p).to_string()).collect(),
                    Some("stream") => {
                        want.insert(unescaped(parts[1]), (unescaped(parts[2]), parts[3].parse::<u64>().expect("a size"), parts[4].to_string()));
                    }
                    Some("error") => panic!("{name}: olefile refused it: {}", parts[1..].join("\t")),
                    other => panic!("{name}: a dump line of {other:?}"),
                }
            }
            assert_eq!(got.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>(), "{name}: the streams");
            for (path, wanted) in &want {
                assert_eq!(&got[path], wanted, "{name}: {path}");
            }
            let shown: Vec<String> = fields(&bytes).iter().map(Field::shown).collect();
            assert_eq!(shown, head, "{name}: the header's fields");
            compared += 1;
        }
        assert!(compared >= 87, "{compared} Compound Files compared");
    }

    #[test]
    fn the_header_reads_and_refuses_what_is_not_a_compound_file() {
        let (bytes, _) = build::sample();
        let h = header(&bytes).expect("the sample's header reads");
        assert_eq!((h.major_version, h.minor_version, h.sector_size, h.mini_sector_size), (3, 0x3E, 512, 64));
        assert_eq!((h.fat_sectors, h.first_directory_sector, h.mini_stream_cutoff, h.first_mini_fat_sector, h.mini_fat_sectors), (1, 1, 4096, 3, 1));
        assert_eq!((h.first_difat_sector, h.difat_sectors), (END_OF_CHAIN, 0));
        assert!(!is_cfb(b"PK\x03\x04"));
        assert_eq!(header(b"PK\x03\x04").expect_err("no signature"), "no Compound File signature");
        assert!(header(&bytes[..40]).expect_err("short").starts_with("a header of 40 bytes"));
        let mut shift = bytes.clone();
        shift[30] = 12;
        assert_eq!(header(&shift).expect_err("a wrong shift"), "a sector shift of 12 in a version 3 file, which takes 9");
        shift[26] = 5;
        assert_eq!(header(&shift).expect_err("a wrong version"), "a major version of 5, not 3 or 4");
        let mut order = bytes.clone();
        order[28] = 0xFF;
        assert_eq!(header(&order).expect_err("a wrong byte order"), "a byte order mark of FFFF, not FFFE");
    }

    #[test]
    fn the_streams_are_members_by_storage_path_with_the_directory_name_kept() {
        let (bytes, want) = build::sample();
        let opened = members(&bytes).expect("the sample opens");
        assert_eq!(opened.kind, "cfb");
        assert!(opened.errors.is_empty(), "{:?}", opened.errors);
        let got: Vec<(&str, &[u8])> = opened.members.iter().map(|m| (m.path.as_str(), m.bytes.as_slice())).collect();
        let wanted: Vec<(&str, &[u8])> = want.iter().map(|(p, b)| (*p, b.as_slice())).collect();
        assert_eq!(got, wanted);
        let shown: Vec<String> = opened.members[1].fields.iter().map(Field::shown).collect();
        assert_eq!(shown, ["name=\"\\u0001CompObj\"", "size=100"]);
        assert_eq!(opened.members[0].fields[0].shown(), "name=Module1");
        assert_eq!(
            fields(&bytes).iter().map(Field::shown).collect::<Vec<_>>(),
            ["version=3", "sector_size=512", "streams=3", "storages=1", "root_clsid=00020906-0000-0000-c000-000000000046"]
        );
        assert_eq!(extent(&bytes), Some(bytes.len()));
        // Bytes after the last sector in use are not the file's.
        let mut trailed = bytes.clone();
        trailed.extend_from_slice(b"after the file");
        assert_eq!(extent(&trailed), Some(bytes.len()));
    }

    #[test]
    fn a_stream_that_runs_past_the_end_is_an_error_beside_the_members_that_read() {
        let (bytes, want) = build::sample();
        let cut = &bytes[..bytes.len() - 512];
        let opened = members(cut).expect("the directory and the small streams read");
        assert_eq!(opened.members.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["Macros/Module1", "CompObj"]);
        assert_eq!(opened.members[1].bytes, want[1].1);
        assert_eq!(opened.errors, ["WordDocument: sector 13 at byte 7168 runs past the end of the 7168 bytes"]);
        assert_eq!(extent(cut), None);
        // A directory the FAT does not reach leaves no stream to read.
        let mut broken = bytes.clone();
        broken[48..52].copy_from_slice(&300u32.to_le_bytes());
        assert_eq!(members(&broken).expect_err("no directory"), "the directory: sector 300 is past the table's 128 entries");
        assert_eq!(fields(&broken).iter().map(Field::shown).collect::<Vec<_>>(), ["version=3", "sector_size=512"]);
    }

    #[test]
    fn a_name_of_control_characters_alone_keeps_them() {
        assert_eq!(part("\u{1}CompObj"), "CompObj");
        assert_eq!(part("\u{5}SummaryInformation"), "SummaryInformation");
        assert_eq!(part("WordDocument"), "WordDocument");
        assert_eq!(part("\u{1}\u{2}"), "\u{1}\u{2}");
        assert_eq!(clsid_text(&[0x10, 0x08, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]), "00020810-0000-0000-c000-000000000046");
    }
}
