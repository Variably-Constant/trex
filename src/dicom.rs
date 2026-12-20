//! DICOM files: a data set of tagged elements, the image's pixels among them.
//!
//! A DICOM file opens with a 128-byte preamble and `DICM`, then the file meta
//! information, group 0002, then the data set (PS3.10 section 7.1). Each
//! element is a tag, its group and element numbers, then a length and a
//! value. Under an explicit value representation (VR) the tag is followed by
//! the VR's two letters: the VRs `AE`, `AS`, `AT`, `CS`, `DA`, `DS`, `DT`,
//! `FL`, `FD`, `IS`, `LO`, `LT`, `PN`, `SH`, `SL`, `SS`, `ST`, `TM`, `UI`,
//! `UL` and `US` then take a two-byte length, and every other VR two reserved
//! bytes and a four-byte length. Under an implicit VR the tag
//! is followed by a four-byte length, and the VR is the one the data
//! dictionary gives the tag (PS3.5 section 7.1). The meta information is
//! always explicit VR little-endian; its transfer syntax, element (0002,0010),
//! says how the data set is written: implicit or explicit VR, little- or
//! big-endian, deflated, or with its pixel data encapsulated in a compressed
//! form (PS3.5 annex A). Some files leave the transfer syntax out; their
//! syntax is read from the data set's first element, as pydicom reads them.
//!
//! A sequence's value is items, each a data set of its own, of a length or of
//! an undefined length closed by an item delimiter; a sequence of undefined
//! length is closed by a sequence delimiter. Encapsulated pixel data is a
//! sequence of fragments: the basic offset table first, then each frame's
//! compressed bytes in one fragment or more (PS3.5 section A.4).
//!
//! A reading keeps where each element and value is written and never a copy
//! of it: a value is its span of the bytes read, or of the inflated bytes for
//! a deflated data set.
//!
//! The dicom cut reads a data set in place, each element a unit at its path,
//! whose steps are the keywords of PS3.6's registry of data elements, which
//! `src/dicom/dictionary.tsv` holds as `tools/dicom_dictionary.py` wrote it;
//! a tag the registry lacks is written as its eight hex digits. [`series`]
//! reads a folder's files as series, each one volume of slices.

use crate::spill::{Placement, ReadError};

/// The tag of an item, an item delimiter, a sequence delimiter, and the pixel
/// data element, each as its group and element numbers in one word.
const ITEM: u32 = 0xFFFE_E000;
const ITEM_END: u32 = 0xFFFE_E00D;
const SEQUENCE_END: u32 = 0xFFFE_E0DD;
pub const PIXEL_DATA: u32 = 0x7FE0_0010;
pub const FLOAT_PIXEL_DATA: u32 = 0x7FE0_0008;
pub const DOUBLE_PIXEL_DATA: u32 = 0x7FE0_0009;

/// A length that is undefined.
const UNDEFINED: u32 = 0xFFFF_FFFF;

/// How deep sequences may nest before a read refuses the file.
const MAX_DEPTH: u32 = 64;

/// The VRs whose length takes two bytes; every other VR's takes four after
/// two reserved ones (PS3.5 section 7.1.2).
const SHORT_VRS: [&[u8; 2]; 21] = [
    b"AE", b"AS", b"AT", b"CS", b"DA", b"DS", b"DT", b"FL", b"FD", b"IS", b"LO", b"LT", b"PN", b"SH", b"SL", b"SS", b"ST", b"TM", b"UI", b"UL", b"US",
];

/// The VRs whose length takes four bytes after two reserved ones.
const LONG_VRS: [&[u8; 2]; 13] = [b"OB", b"OD", b"OF", b"OL", b"OV", b"OW", b"SQ", b"SV", b"UC", b"UN", b"UR", b"UT", b"UV"];

/// The VRs of the elements a volume is read from, and of the sequences that
/// hold them, which an implicit VR data set does not write. Every other tag
/// of an implicit VR data set reads as `UN`, its value whole.
const DICTIONARY: &[(u32, &[u8; 2])] = &[
    (0x0008_0016, b"UI"),
    (0x0008_0060, b"CS"),
    (0x0018_0050, b"DS"),
    (0x0018_0088, b"DS"),
    (0x0020_000D, b"UI"),
    (0x0020_000E, b"UI"),
    (0x0020_0013, b"IS"),
    (0x0020_0032, b"DS"),
    (0x0020_0037, b"DS"),
    (0x0020_0052, b"UI"),
    (0x0020_1041, b"DS"),
    (0x0020_9113, b"SQ"),
    (0x0020_9116, b"SQ"),
    (0x0028_0002, b"US"),
    (0x0028_0004, b"CS"),
    (0x0028_0006, b"US"),
    (0x0028_0008, b"IS"),
    (0x0028_0009, b"AT"),
    (0x0028_0010, b"US"),
    (0x0028_0011, b"US"),
    (0x0028_0030, b"DS"),
    (0x0028_0100, b"US"),
    (0x0028_0101, b"US"),
    (0x0028_0102, b"US"),
    (0x0028_0103, b"US"),
    (0x0028_1052, b"DS"),
    (0x0028_1053, b"DS"),
    (0x0028_9110, b"SQ"),
    (0x3004_000C, b"DS"),
    (0x5200_9229, b"SQ"),
    (0x5200_9230, b"SQ"),
    (0x7FE0_0008, b"OF"),
    (0x7FE0_0009, b"OD"),
    (0x7FE0_0010, b"OW"),
];

/// The VR an implicit VR data set's element of `tag` has: the one the table
/// above gives the elements a volume is read from, else the first the data
/// dictionary names for it, `UN` for a tag neither lists.
fn dictionary_vr(tag: u32) -> [u8; 2] {
    let at = DICTIONARY.partition_point(|&(t, _)| t < tag);
    match DICTIONARY.get(at) {
        Some(&(t, vr)) if t == tag => *vr,
        Some(_) | None => match entry(tag).map(|e| e.vr.as_bytes()) {
            Some(&[a, b, ..]) => [a, b],
            Some(_) | None => *b"UN",
        },
    }
}

/// One entry of DICOM PS3.6's registry of data elements, as
/// `tools/dicom_dictionary.py` writes it to `src/dicom/dictionary.tsv`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The tag; for one the standard repeats over a range of groups, the
    /// tag's bits under `mask`.
    pub tag: u32,
    /// The bits of a tag the entry fixes: every bit, or every bit but those
    /// of the hex digits the registry writes as `x`.
    pub mask: u32,
    /// The VR, or the VRs the standard gives as a choice, `US or SS`.
    pub vr: &'static str,
    pub vm: &'static str,
    pub keyword: &'static str,
    pub name: &'static str,
    pub retired: bool,
}

/// The registry as the tool wrote it.
const REGISTRY_TEXT: &str = include_str!("dicom/dictionary.tsv");

/// The registry, read on first need: the entries of fixed tags in order of
/// their tags, then those of repeated ones.
static REGISTRY: crate::set_once::SetOnce<(Vec<Entry>, Vec<Entry>)> = crate::set_once::SetOnce::new();

/// The registry read from its text.
///
/// # Panics
///
/// A line of the text that is no entry, which the tool never writes.
fn registry() -> &'static (Vec<Entry>, Vec<Entry>) {
    REGISTRY.get_or_build(|| {
        let (mut fixed, mut repeated) = (Vec::new(), Vec::new());
        for line in REGISTRY_TEXT.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
            let cells: Vec<&'static str> = line.split('\t').collect();
            let [tag, vr, vm, keyword, name, retired] = cells[..] else { panic!("a registry line of six cells, not {line:?}") };
            let digits = |any: char| tag.chars().map(|c| if c == 'x' { any } else { c }).collect::<String>();
            let value = u32::from_str_radix(&digits('0'), 16).unwrap_or_else(|why| panic!("a registry tag, not {tag:?}: {why}"));
            let open = u32::from_str_radix(&digits('f'), 16).unwrap_or_else(|why| panic!("a registry tag, not {tag:?}: {why}"));
            let entry = Entry { tag: value, mask: !(open ^ value), vr, vm, keyword, name, retired: retired == "retired" };
            if entry.mask == u32::MAX { fixed.push(entry) } else { repeated.push(entry) }
        }
        fixed.sort_by_key(|e| e.tag);
        (fixed, repeated)
    })
}

/// The registry's entry for `tag`: its own, else the repeated one whose
/// groups hold it; `None` for a private tag or one the registry lacks.
#[must_use]
pub fn entry(tag: u32) -> Option<&'static Entry> {
    let (fixed, repeated) = registry();
    let at = fixed.partition_point(|e| e.tag < tag);
    match fixed.get(at) {
        Some(e) if e.tag == tag => Some(e),
        Some(_) | None => repeated.iter().find(|e| tag & e.mask == e.tag),
    }
}

/// How a data set is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Syntax {
    /// The transfer syntax's UID.
    pub uid: String,
    /// Whether the data set's elements write their VR: as the transfer syntax
    /// says, but for a data set whose first element writes no VR where the
    /// syntax says it does, as some files are written, which is read as
    /// implicit VR, as pydicom reads it.
    pub explicit: bool,
    pub big: bool,
    pub deflated: bool,
    /// Whether its pixel data is encapsulated, in fragments of a compressed
    /// form: every transfer syntax beside the four native ones.
    pub encapsulated: bool,
    /// Whether the meta information names no transfer syntax, so this one
    /// was read from the data set's first element.
    pub inferred: bool,
}

impl Syntax {
    /// The syntax a transfer syntax UID names.
    #[must_use]
    pub fn of(uid: &str) -> Syntax {
        let (explicit, big, deflated, encapsulated) = match uid {
            "1.2.840.10008.1.2" => (false, false, false, false),
            "1.2.840.10008.1.2.1" => (true, false, false, false),
            "1.2.840.10008.1.2.2" => (true, true, false, false),
            "1.2.840.10008.1.2.1.99" => (true, false, true, false),
            _ => (true, false, false, true),
        };
        Syntax { uid: uid.to_string(), explicit, big, deflated, encapsulated, inferred: false }
    }

    /// The syntax of a data set whose meta information names none, read from
    /// its first element at `at` of `b`: explicit VR little-endian where the
    /// two bytes after the element's tag are a VR, implicit VR little-endian
    /// otherwise.
    fn inferred(b: &[u8], at: usize) -> Result<Syntax, String> {
        if b.len() < at + 6 {
            return Err(format!("the meta information names no transfer syntax, and the file ends at byte {} before the data set shows one", b.len()));
        }
        let uid = if writes_vr(b, at) { "1.2.840.10008.1.2.1" } else { "1.2.840.10008.1.2" };
        Ok(Syntax { inferred: true, ..Syntax::of(uid) })
    }
}

/// Whether the element whose header starts at `at` of `b` writes a VR: the
/// two bytes after its tag are one.
fn writes_vr(b: &[u8], at: usize) -> bool {
    match b.get(at + 4..at + 6) {
        Some(&[first, second]) => SHORT_VRS.contains(&&[first, second]) || LONG_VRS.contains(&&[first, second]),
        Some(_) | None => false,
    }
}

/// One element as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Element {
    /// Its group in the high sixteen bits and its element number in the low.
    pub tag: u32,
    /// Its VR: as written under an explicit VR, from the dictionary under an
    /// implicit one.
    pub vr: [u8; 2],
    /// Where its header starts.
    pub start: usize,
    /// Its value's bytes; a sequence's are its items, delimiters among them.
    pub value: (usize, usize),
    /// Whether its length was undefined.
    pub undefined: bool,
    /// How many sequences it is inside.
    pub depth: u32,
    /// The sequence element it is inside, by its index among the elements,
    /// and the item, from 0.
    pub within: Option<(usize, u32)>,
}

/// One item of a sequence as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    /// The sequence element, by its index among the elements.
    pub sequence: usize,
    /// Its number in its sequence, from 0.
    pub number: u32,
    /// Its bytes, from its header to its end.
    pub start: usize,
    pub end: usize,
}

/// A DICOM file as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dicom {
    pub syntax: Syntax,
    /// The meta information's elements, then the data set's, in the order
    /// written, an element inside a sequence after the sequence's own.
    pub elements: Vec<Element>,
    /// How many of `elements` are the meta information's.
    pub meta: usize,
    /// Encapsulated pixel data's fragments, the basic offset table first;
    /// empty for native pixel data.
    pub fragments: Vec<(usize, usize)>,
    /// Every sequence's items, in the order written: the sequence element
    /// by its index among the elements, the item's number from 0, and its
    /// bytes from its header to its end, an item delimiter's end where it
    /// has one.
    pub items: Vec<Item>,
    /// The data set's bytes where the transfer syntax deflates them, as the
    /// inflater made them: the data set's elements and fragments are spans of
    /// these.
    pub inflated: Option<crate::spill::Buffer>,
    /// How many bytes of the file the read covered.
    pub read: usize,
}

/// What the image pixel module says of the pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixels {
    pub rows: u32,
    pub columns: u32,
    pub frames: u32,
    /// Samples a pixel, one for gray and three for color.
    pub samples: u32,
    pub allocated: u32,
    pub stored: u32,
    pub high: u32,
    pub signed: bool,
    pub photometric: String,
    /// Whether color planes are written apart, every red, then every green,
    /// then every blue.
    pub planar: bool,
    /// The pixel data element, by its index among the elements.
    pub element: usize,
    /// The element's tag: integers, 32-bit floats or 64-bit floats.
    pub tag: u32,
}

impl Pixels {
    /// The bytes one frame takes as native pixel data.
    #[must_use]
    pub fn frame_bytes(&self) -> usize {
        let bits = match self.tag {
            FLOAT_PIXEL_DATA => 32,
            DOUBLE_PIXEL_DATA => 64,
            _ => self.allocated as usize,
        };
        (self.rows as usize * self.columns as usize * self.samples as usize * bits).div_ceil(8)
    }
}

/// Whether `b` opens as a DICOM file: a preamble and `DICM`.
#[must_use]
pub fn is_dicom(b: &[u8]) -> bool {
    b.get(128..132) == Some(b"DICM")
}

/// `b` read as a DICOM file.
///
/// # Errors
///
/// No preamble and `DICM`; a file that ends before its data set shows its
/// syntax, where the meta information names none; an element whose header or
/// value the file cuts short; a sequence, an item or
/// fragments that do not close; sequences nested past 64; a deflated data
/// set that does not inflate; each as [`ReadError::Invalid`].
pub fn read(b: &[u8]) -> Result<Dicom, ReadError> {
    read_dicom(b).map_err(|fault| ReadError::Invalid(fault.why))
}

/// Why a read stopped, and how far it got first: the end of the last whole
/// element outside every sequence, the meta information's among them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub why: String,
    pub reached: usize,
}

/// How far a read of `b` gets: every byte its data set covers where it reads
/// whole; else the end of the last whole element outside every sequence
/// before the fault, the start of the deflated stream where a deflated data
/// set breaks, and 0 where no preamble and `DICM` open the file.
#[must_use]
pub fn extent(b: &[u8]) -> usize {
    match read_dicom(b) {
        Ok(d) => d.read,
        Err(fault) => fault.reached,
    }
}

fn read_dicom(b: &[u8]) -> Result<Dicom, Fault> {
    let mut reached = 0;
    read_into(b, &mut reached).map_err(|why| Fault { why, reached })
}

/// `b` read as a DICOM file, `reached` kept at the end of the last whole
/// element outside every sequence.
fn read_into(b: &[u8], reached: &mut usize) -> Result<Dicom, String> {
    if !is_dicom(b) {
        return Err("no 128-byte preamble and `DICM` open the file".to_string());
    }
    let mut meta_walk = Walk { b, big: false, elements: Vec::new(), fragments: Vec::new(), items: Vec::new(), reached: 132 };
    let mut at = 132usize;
    *reached = at;
    while at + 4 <= b.len() && meta_walk.u16_at(at)? == 0x0002 {
        at = meta_walk.element(at, true, 0, None)?;
        *reached = at;
    }
    let named = meta_walk.elements.iter().find(|e| e.tag == 0x0002_0010).map(|e| text(&b[e.value.0..e.value.1]));
    let mut syntax = match named {
        Some(uid) => Syntax::of(&uid),
        None => Syntax::inferred(b, at)?,
    };
    let meta = meta_walk.elements.len();
    let mut elements = meta_walk.elements;
    if syntax.deflated {
        let packed = crate::inflate::inflate(&b[at..]).map_err(|why| format!("the deflated data set at byte {at} does not inflate: {why}"))?;
        let inflated = packed.bytes;
        syntax.explicit = inflated.is_empty() || writes_vr(&inflated, 0);
        let mut walk = Walk { b: &inflated, big: false, elements: Vec::new(), fragments: Vec::new(), items: Vec::new(), reached: 0 };
        walk.data_set(0, Some(inflated.len()), syntax.explicit, 0, None)?;
        let read = at + packed.consumed;
        *reached = read;
        let base = elements.len();
        elements.extend(walk.elements.iter().map(|e| Element { within: e.within.map(|(sq, item)| (sq + base, item)), ..*e }));
        let items = walk.items.iter().map(|i| Item { sequence: i.sequence + base, ..*i }).collect();
        let fragments = walk.fragments;
        return Ok(Dicom { syntax, elements, meta, fragments, items, inflated: Some(inflated), read });
    }
    syntax.explicit = syntax.explicit && (at >= b.len() || writes_vr(b, at));
    let mut walk = Walk { b, big: syntax.big, elements: Vec::new(), fragments: Vec::new(), items: Vec::new(), reached: at };
    let walked = walk.data_set(at, Some(b.len()), syntax.explicit, 0, None);
    *reached = walk.reached;
    let read = walked?;
    let base = elements.len();
    elements.extend(walk.elements.iter().map(|e| Element { within: e.within.map(|(sq, item)| (sq + base, item)), ..*e }));
    let items = walk.items.iter().map(|i| Item { sequence: i.sequence + base, ..*i }).collect();
    Ok(Dicom { syntax, elements, meta, fragments: walk.fragments, items, inflated: None, read })
}

/// A value's text with trailing spaces and NULs left off.
fn text(value: &[u8]) -> String {
    String::from_utf8_lossy(value).trim_end_matches(['\0', ' ']).to_string()
}

/// A reader of elements.
struct Walk<'a> {
    b: &'a [u8],
    big: bool,
    elements: Vec<Element>,
    fragments: Vec<(usize, usize)>,
    items: Vec<Item>,
    /// The end of the last whole element outside every sequence.
    reached: usize,
}

impl Walk<'_> {
    fn u16_at(&self, at: usize) -> Result<u16, String> {
        let raw = self.b.get(at..at + 2).ok_or_else(|| format!("the file ends at byte {} inside an element's header", self.b.len()))?;
        Ok(if self.big { u16::from_be_bytes([raw[0], raw[1]]) } else { u16::from_le_bytes([raw[0], raw[1]]) })
    }

    fn u32_at(&self, at: usize) -> Result<u32, String> {
        let raw = self.b.get(at..at + 4).ok_or_else(|| format!("the file ends at byte {} inside an element's header", self.b.len()))?;
        Ok(if self.big { u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]) } else { u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) })
    }

    fn tag_at(&self, at: usize) -> Result<u32, String> {
        Ok((u32::from(self.u16_at(at)?) << 16) | u32::from(self.u16_at(at + 2)?))
    }

    /// The elements from `at` to `end`, or to an item delimiter, which the
    /// walk passes, where `end` is `None`: where the walk stops.
    fn data_set(&mut self, mut at: usize, end: Option<usize>, explicit: bool, depth: u32, within: Option<(usize, u32)>) -> Result<usize, String> {
        if depth > MAX_DEPTH {
            return Err(format!("sequences nest past {MAX_DEPTH} at byte {at}"));
        }
        loop {
            match end {
                Some(end) if at >= end => return Ok(at),
                None if at >= self.b.len() => return Err(format!("the file ends at byte {} inside an item of undefined length", self.b.len())),
                Some(_) | None => {}
            }
            if self.tag_at(at)? == ITEM_END {
                return match end {
                    None => Ok(at + 8),
                    Some(_) => Err(format!("an item delimiter at byte {at} inside an item of a defined length")),
                };
            }
            at = self.element(at, explicit, depth, within)?;
            if depth == 0 {
                self.reached = at;
            }
        }
    }

    /// The element whose header starts at `at`, with every element inside
    /// it: where the next starts.
    fn element(&mut self, at: usize, explicit: bool, depth: u32, within: Option<(usize, u32)>) -> Result<usize, String> {
        let tag = self.tag_at(at)?;
        let (vr, length, header) = if explicit {
            let vr: [u8; 2] = match self.b.get(at + 4..at + 6) {
                Some(&[a, c]) => [a, c],
                Some(_) | None => return Err(format!("the file ends at byte {} inside the header at byte {at}", self.b.len())),
            };
            if SHORT_VRS.contains(&&vr) { (vr, u32::from(self.u16_at(at + 6)?), 8) } else { (vr, self.u32_at(at + 8)?, 12) }
        } else {
            (dictionary_vr(tag), self.u32_at(at + 4)?, 8)
        };
        let start = at + header;
        let index = self.elements.len();
        self.elements.push(Element { tag, vr, start: at, value: (start, start), undefined: length == UNDEFINED, depth, within });
        let end = if length == UNDEFINED {
            if tag == PIXEL_DATA {
                self.fragments(start)?
            } else {
                // A value of undefined length is a sequence's items; one
                // written as UN reads as implicit VR little-endian.
                let nested = explicit && &vr != b"UN";
                self.items(start, None, nested, depth, index)?
            }
        } else {
            let end = start.checked_add(length as usize).filter(|&end| end <= self.b.len()).ok_or_else(|| {
                format!("the value of ({:04X},{:04X}) at byte {at}, {length} bytes, runs past the file's {}", tag >> 16, tag & 0xFFFF, self.b.len())
            })?;
            if &vr == b"SQ" {
                self.items(start, Some(end), explicit, depth, index)?;
            }
            end
        };
        self.elements[index].value.1 = end;
        Ok(end)
    }

    /// The items of sequence element `sq` from `at`: to `end`, or to a
    /// sequence delimiter, which the walk passes, where `end` is `None`.
    fn items(&mut self, mut at: usize, end: Option<usize>, explicit: bool, depth: u32, sq: usize) -> Result<usize, String> {
        let mut item = 0u32;
        loop {
            if let Some(end) = end
                && at >= end
            {
                return Ok(at);
            }
            let tag = self.tag_at(at)?;
            let length = self.u32_at(at + 4)?;
            match tag {
                ITEM => {
                    let (header, start) = (at, at + 8);
                    at = if length == UNDEFINED {
                        self.data_set(start, None, explicit, depth + 1, Some((sq, item)))?
                    } else {
                        let item_end = start.checked_add(length as usize).filter(|&e| e <= self.b.len()).ok_or_else(|| format!("the item at byte {at} runs past the file"))?;
                        self.data_set(start, Some(item_end), explicit, depth + 1, Some((sq, item)))?;
                        item_end
                    };
                    self.items.push(Item { sequence: sq, number: item, start: header, end: at });
                    item += 1;
                }
                SEQUENCE_END if end.is_none() => return Ok(at + 8),
                other => return Err(format!("({:04X},{:04X}) at byte {at} where an item is expected", other >> 16, other & 0xFFFF)),
            }
        }
    }

    /// Encapsulated pixel data's fragments from `at` to its sequence
    /// delimiter: where it ends.
    fn fragments(&mut self, mut at: usize) -> Result<usize, String> {
        loop {
            let tag = self.tag_at(at)?;
            let length = self.u32_at(at + 4)? as usize;
            match tag {
                ITEM => {
                    let start = at + 8;
                    let end = start.checked_add(length).filter(|&e| e <= self.b.len()).ok_or_else(|| format!("the fragment at byte {at} runs past the file"))?;
                    self.fragments.push((start, end));
                    at = end;
                }
                SEQUENCE_END => return Ok(at + 8),
                other => return Err(format!("({:04X},{:04X}) at byte {at} where a fragment is expected", other >> 16, other & 0xFFFF)),
            }
        }
    }
}

impl Dicom {
    /// The bytes that hold element `k`'s value: the file's, or the inflated
    /// data set's for an element of a deflated data set.
    #[must_use]
    pub fn value<'a>(&'a self, b: &'a [u8], k: usize) -> &'a [u8] {
        let (start, end) = self.elements[k].value;
        match &self.inflated {
            Some(inflated) if k >= self.meta => &inflated[start..end],
            Some(_) | None => &b[start..end],
        }
    }

    /// The bytes the data set's elements and fragments are spans of: the
    /// inflated data set where the transfer syntax deflates it, else `b`, the
    /// file's bytes.
    #[must_use]
    pub fn data_set_bytes<'a>(&'a self, b: &'a [u8]) -> &'a [u8] {
        match &self.inflated {
            Some(inflated) => &inflated[..],
            None => b,
        }
    }

    /// The first element of the data set outside every sequence with `tag`.
    #[must_use]
    pub fn find(&self, tag: u32) -> Option<usize> {
        (self.meta..self.elements.len()).find(|&k| self.elements[k].depth == 0 && self.elements[k].tag == tag)
    }

    /// Element `k`'s value as text, trailing spaces and NULs left off.
    #[must_use]
    pub fn text(&self, b: &[u8], k: usize) -> String {
        text(self.value(b, k))
    }

    /// Element `k`'s decimal values, a `DS` or an `IS` value's parts between
    /// backslashes.
    ///
    /// # Errors
    ///
    /// A part that is no number.
    pub fn numbers(&self, b: &[u8], k: usize) -> Result<Vec<f64>, String> {
        let tag = self.elements[k].tag;
        self.text(b, k)
            .split('\\')
            .map(|part| part.trim().parse::<f64>().map_err(|why| format!("({:04X},{:04X}) holds {part:?}, no number: {why}", tag >> 16, tag & 0xFFFF)))
            .collect()
    }

    /// Element `k`'s unsigned values: `US` two bytes each, `UL` four, in the
    /// data set's byte order.
    ///
    /// # Errors
    ///
    /// An element of another VR, or a value of a length that is no whole
    /// number of them.
    pub fn unsigned(&self, b: &[u8], k: usize) -> Result<Vec<u64>, String> {
        let element = &self.elements[k];
        let big = self.syntax.big && k >= self.meta;
        let value = self.value(b, k);
        let width = match &element.vr {
            b"US" => 2,
            b"UL" => 4,
            other => return Err(format!("({:04X},{:04X}) is {}, no unsigned VR", element.tag >> 16, element.tag & 0xFFFF, String::from_utf8_lossy(other))),
        };
        if !value.len().is_multiple_of(width) {
            return Err(format!("({:04X},{:04X}) holds {} bytes, no whole number of {width}-byte values", element.tag >> 16, element.tag & 0xFFFF, value.len()));
        }
        Ok(value
            .chunks_exact(width)
            .map(|c| match (width, big) {
                (2, false) => u64::from(u16::from_le_bytes([c[0], c[1]])),
                (2, true) => u64::from(u16::from_be_bytes([c[0], c[1]])),
                (_, false) => u64::from(u32::from_le_bytes([c[0], c[1], c[2], c[3]])),
                (_, true) => u64::from(u32::from_be_bytes([c[0], c[1], c[2], c[3]])),
            })
            .collect())
    }

    /// The first unsigned value of the data set's element `tag`.
    fn first_unsigned(&self, b: &[u8], tag: u32) -> Result<Option<u32>, String> {
        let Some(k) = self.find(tag) else { return Ok(None) };
        let values = self.unsigned(b, k)?;
        match values.first() {
            Some(&v) => u32::try_from(v).map(Some).map_err(|why| format!("({:04X},{:04X}) is {v}: {why}", tag >> 16, tag & 0xFFFF)),
            None => Ok(None),
        }
    }

    /// What the image pixel module says of the pixels, and the pixel data
    /// element.
    ///
    /// # Errors
    ///
    /// No pixel data element; no rows or columns; a number of frames that
    /// is no whole number; a value of the wrong VR.
    pub fn pixels(&self, b: &[u8]) -> Result<Pixels, String> {
        let element = self
            .find(PIXEL_DATA)
            .or_else(|| self.find(FLOAT_PIXEL_DATA))
            .or_else(|| self.find(DOUBLE_PIXEL_DATA))
            .ok_or("the data set holds no pixel data")?;
        let rows = self.first_unsigned(b, 0x0028_0010)?.ok_or("no Rows (0028,0010)")?;
        let columns = self.first_unsigned(b, 0x0028_0011)?.ok_or("no Columns (0028,0011)")?;
        let frames = match self.find(0x0028_0008) {
            Some(k) => {
                let text = self.text(b, k);
                text.trim().parse::<u32>().map_err(|why| format!("NumberOfFrames {text:?}: {why}"))?
            }
            None => 1,
        };
        let samples = self.first_unsigned(b, 0x0028_0002)?.unwrap_or(1);
        let allocated = self.first_unsigned(b, 0x0028_0100)?.unwrap_or(8);
        let stored = self.first_unsigned(b, 0x0028_0101)?.unwrap_or(allocated);
        let high = self.first_unsigned(b, 0x0028_0102)?.unwrap_or(stored.saturating_sub(1));
        let signed = self.first_unsigned(b, 0x0028_0103)? == Some(1);
        let planar = self.first_unsigned(b, 0x0028_0006)? == Some(1);
        let photometric = match self.find(0x0028_0004) {
            Some(k) => self.text(b, k),
            None => String::new(),
        };
        Ok(Pixels { rows, columns, frames, samples, allocated, stored, high, signed, photometric, planar, element, tag: self.elements[element].tag })
    }

    /// The pixel data's frames as samples, each frame's pixels in order,
    /// interleaved, each sample in the bytes `pixels` allocates it,
    /// little-endian: native pixel data as written, byte-swapped from a
    /// big-endian data set, a sample at a time, or a 16-bit word at a time
    /// where samples of a byte or less are written as OW; RLE Lossless frames
    /// decoded (PS3.5 annex G);
    /// JPEG frames of the baseline, extended, lossless and JPEG-LS processes
    /// through [`crate::jpeg`], a gray frame's samples as stored and a color
    /// frame's as its red, green and blue.
    ///
    /// # Errors
    ///
    /// Pixel data shorter than its frames; a frame of a syntax this reading
    /// leaves as its fragments, JPEG 2000 and HTJ2K among them; a frame that
    /// does not decode, or decodes to another size.
    pub fn frames(&self, b: &[u8], pixels: &Pixels) -> Result<Vec<Vec<u8>>, String> {
        let bytes = pixels.frame_bytes();
        let count = pixels.frames as usize;
        let element = &self.elements[pixels.element];
        if !element.undefined {
            let value = self.value(b, pixels.element);
            if value.len() < bytes * count {
                return Err(format!("pixel data of {} bytes holds no {count} frames of {bytes}", value.len()));
            }
            let width = (pixels.allocated as usize).div_ceil(8);
            if self.syntax.big && width < 2 && &element.vr == b"OW" {
                // A big-endian data set writes OW as 16-bit words, so samples
                // of a byte or less come two to a word, its bytes swapped.
                let mut words = value.to_vec();
                for word in words.as_chunks_mut::<2>().0 {
                    word.swap(0, 1);
                }
                return Ok(words.chunks_exact(bytes).take(count).map(<[u8]>::to_vec).collect());
            }
            return Ok(value.chunks_exact(bytes).take(count).map(|frame| {
                let mut frame = frame.to_vec();
                if self.syntax.big && width > 1 {
                    for sample in frame.chunks_exact_mut(width) {
                        sample.reverse();
                    }
                }
                frame
            }).collect());
        }
        let data = self.data_set_bytes(b);
        let encoded = self.encoded_frames(data, count)?;
        let uid = self.syntax.uid.as_str();
        let pixel_count = pixels.rows as usize * pixels.columns as usize;
        let width = (pixels.allocated as usize).div_ceil(8);
        encoded
            .iter()
            .enumerate()
            .map(|(k, frame)| {
                let decoded = match uid {
                    "1.2.840.10008.1.2.5" => rle_frame(frame, pixel_count, pixels.samples as usize, width)?,
                    "1.2.840.10008.1.2.4.50" | "1.2.840.10008.1.2.4.51" | "1.2.840.10008.1.2.4.57" | "1.2.840.10008.1.2.4.70" | "1.2.840.10008.1.2.4.80" | "1.2.840.10008.1.2.4.81" => {
                        jpeg_frame(frame, pixels)?
                    }
                    other => return Err(format!("frame {k} is of the transfer syntax {other}, whose frames this reading leaves as their fragments")),
                };
                if decoded.len() != bytes {
                    return Err(format!("frame {k} decodes to {} bytes where its pixels take {bytes}", decoded.len()));
                }
                Ok(decoded)
            })
            .collect()
    }

    /// The encapsulated pixel data's frames as written, each its fragments'
    /// bytes joined: by the basic offset table where it gives one offset a
    /// frame, else one fragment a frame where there are as many, else every
    /// fragment one frame where there is one frame, else each frame ending
    /// with a fragment the end-of-image marker ends.
    fn encoded_frames(&self, data: &[u8], count: usize) -> Result<Vec<Vec<u8>>, String> {
        let Some((&(table_start, table_end), fragments)) = self.fragments.split_first() else {
            return Err("encapsulated pixel data with no basic offset table".to_string());
        };
        let table: Vec<usize> = data[table_start..table_end].as_chunks::<4>().0.iter().map(|o| u32::from_le_bytes(*o) as usize).collect();
        let join = |range: &[(usize, usize)]| range.iter().flat_map(|&(s, e)| data[s..e].iter().copied()).collect::<Vec<u8>>();
        if table.len() == count && count > 0 {
            // An offset counts from the first fragment's item header.
            let first = match fragments.first() {
                Some(&(start, _)) => start - 8,
                None => return Err("a basic offset table over no fragment".to_string()),
            };
            let starts: Vec<usize> = table.iter().map(|&o| first + o).collect();
            return Ok((0..count)
                .map(|k| {
                    let end = match starts.get(k + 1) {
                        Some(&next) => next,
                        None => usize::MAX,
                    };
                    let held: Vec<(usize, usize)> = fragments.iter().copied().filter(|&(s, _)| s - 8 >= starts[k] && s - 8 < end).collect();
                    join(&held)
                })
                .collect());
        }
        if fragments.len() == count {
            return Ok(fragments.iter().map(|&(s, e)| data[s..e].to_vec()).collect());
        }
        if count == 1 {
            return Ok(vec![join(fragments)]);
        }
        // More fragments than frames and no offset table: a frame ends with
        // the fragment whose last ten bytes hold the JPEG end-of-image marker,
        // as pydicom splits them; read only where that makes every frame.
        if fragments.len() > count {
            let mut frames = Vec::with_capacity(count);
            let mut open: Vec<(usize, usize)> = Vec::new();
            for &(s, e) in fragments {
                open.push((s, e));
                if data[s..e][(e - s).saturating_sub(10)..].windows(2).any(|w| w == [0xFF, 0xD9]) {
                    frames.push(join(&open));
                    open.clear();
                }
            }
            if open.is_empty() && frames.len() == count {
                return Ok(frames);
            }
        }
        Err(format!("{} fragments and no offset table for {count} frames", fragments.len()))
    }

    /// The element `tag` inside item `item` of sequence element `sq`.
    fn inside(&self, sq: usize, item: u32, tag: u32) -> Option<usize> {
        (sq + 1..self.elements.len()).take_while(|&k| self.elements[k].value.0 <= self.elements[sq].value.1).find(|&k| self.elements[k].tag == tag && self.elements[k].within == Some((sq, item)))
    }

    /// Where each frame's first pixel is in the patient's space, as written:
    /// per frame from the functional groups of an enhanced image, from the
    /// grid frame offsets along the slice normal for a dose grid, and from
    /// the one image position otherwise; empty where the data set writes no
    /// position.
    ///
    /// # Errors
    ///
    /// A position or an orientation that is no list of numbers of its length.
    pub fn positions(&self, b: &[u8], frames: u32) -> Result<Vec<[f64; 3]>, String> {
        let triple = |k: usize| -> Result<[f64; 3], String> {
            match self.numbers(b, k)?.as_slice() {
                &[x, y, z] => Ok([x, y, z]),
                other => Err(format!("an image position of {} values", other.len())),
            }
        };
        if let Some(per_frame) = self.find(0x5200_9230) {
            // Each frame's position is an element the walk read, so the
            // frames a file states are held to the elements before a store
            // is made for them.
            let mut out = Vec::with_capacity((frames as usize).min(self.elements.len()));
            for frame in 0..frames {
                let Some(plane) = self.inside(per_frame, frame, 0x0020_9113) else { return Ok(Vec::new()) };
                let Some(position) = self.inside(plane, 0, 0x0020_0032) else { return Ok(Vec::new()) };
                out.push(triple(position)?);
            }
            return Ok(out);
        }
        let Some(position) = self.find(0x0020_0032) else { return Ok(Vec::new()) };
        let origin = triple(position)?;
        match self.find(0x3004_000C) {
            Some(offsets) => {
                let normal = self.normal(b)?.ok_or("a dose grid with frame offsets and no orientation")?;
                Ok(self.numbers(b, offsets)?.into_iter().map(|d| [origin[0] + d * normal[0], origin[1] + d * normal[1], origin[2] + d * normal[2]]).collect())
            }
            None => Ok(vec![origin]),
        }
    }

    /// The image's row and column direction cosines as written, from the
    /// data set or from the shared functional groups of an enhanced image.
    ///
    /// # Errors
    ///
    /// An orientation that is no six numbers.
    pub fn orientation(&self, b: &[u8]) -> Result<Option<[f64; 6]>, String> {
        let k = self
            .find(0x0020_0037)
            .or_else(|| self.find(0x5200_9229).and_then(|shared| self.inside(shared, 0, 0x0020_9116)).and_then(|plane| self.inside(plane, 0, 0x0020_0037)));
        let Some(k) = k else { return Ok(None) };
        match self.numbers(b, k)?.as_slice() {
            &[a, c, d, e, f, g] => Ok(Some([a, c, d, e, f, g])),
            other => Err(format!("an image orientation of {} values", other.len())),
        }
    }

    /// The spacing between rows and between columns as written, from the
    /// data set or from the shared functional groups of an enhanced image.
    ///
    /// # Errors
    ///
    /// A spacing that is no two numbers.
    pub fn spacing(&self, b: &[u8]) -> Result<Option<[f64; 2]>, String> {
        let k = self
            .find(0x0028_0030)
            .or_else(|| self.find(0x5200_9229).and_then(|shared| self.inside(shared, 0, 0x0028_9110)).and_then(|measures| self.inside(measures, 0, 0x0028_0030)));
        let Some(k) = k else { return Ok(None) };
        match self.numbers(b, k)?.as_slice() {
            &[rows, columns] => Ok(Some([rows, columns])),
            other => Err(format!("a pixel spacing of {} values", other.len())),
        }
    }

    /// The slice normal, the cross product of the row and column cosines.
    ///
    /// # Errors
    ///
    /// What [`Dicom::orientation`] refuses.
    pub fn normal(&self, b: &[u8]) -> Result<Option<[f64; 3]>, String> {
        Ok(self.orientation(b)?.map(cross))
    }
}

/// One RLE Lossless frame (PS3.5 annex G) decoded into `pixels` pixels of
/// `samples` samples of `bytes` bytes each, interleaved and little-endian:
/// a 64-byte header, the segment count and each segment's offset from the
/// header's start, then the segments, one a byte plane, a sample's most
/// significant byte first, each written as PackBits runs.
///
/// # Errors
///
/// A header cut short, a segment count other than `samples * bytes`, an
/// offset past the frame, or a segment that decodes to fewer bytes than the
/// pixels.
fn rle_frame(frame: &[u8], pixels: usize, samples: usize, bytes: usize) -> Result<Vec<u8>, String> {
    let word = |at: usize| -> Result<usize, String> {
        let raw = frame.get(at..at + 4).ok_or_else(|| format!("an RLE header of {} bytes, cut short at byte {at}", frame.len()))?;
        Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize)
    };
    let segments = word(0)?;
    if segments != samples * bytes || segments > 15 {
        return Err(format!("{segments} RLE segments for {samples} samples of {bytes} bytes"));
    }
    let mut out = vec![0u8; pixels * samples * bytes];
    for s in 0..segments {
        let start = word(4 + 4 * s)?;
        let end = if s + 1 < segments { word(8 + 4 * s)? } else { frame.len() };
        if start > end || end > frame.len() {
            return Err(format!("RLE segment {s} runs from byte {start} to {end} of a frame of {}", frame.len()));
        }
        let (sample, byte) = (s / bytes, bytes - 1 - s % bytes);
        let place = |k: usize| (k * samples + sample) * bytes + byte;
        let (mut k, mut at) = (0usize, start);
        while k < pixels && at < end {
            let n = frame[at];
            at += 1;
            match n {
                0..=127 => {
                    let count = usize::from(n) + 1;
                    if at + count > end {
                        return Err(format!("RLE segment {s}'s literal run at byte {at} runs past it"));
                    }
                    for (j, &v) in frame[at..at + count].iter().enumerate().take(pixels - k) {
                        out[place(k + j)] = v;
                    }
                    k += count;
                    at += count;
                }
                128 => {}
                _ => {
                    let count = 257 - usize::from(n);
                    if at >= end {
                        return Err(format!("RLE segment {s}'s repeat at byte {at} has no byte to repeat"));
                    }
                    let v = frame[at];
                    for j in 0..count.min(pixels - k) {
                        out[place(k + j)] = v;
                    }
                    k += count;
                    at += 1;
                }
            }
        }
        if k < pixels {
            return Err(format!("RLE segment {s} decodes to {k} bytes of the {pixels} its pixels take"));
        }
    }
    Ok(out)
}

/// One JPEG frame decoded as `pixels` lays it out: a gray frame's samples as
/// the stream stores them, each in the bytes `pixels` allocates it,
/// little-endian; a color frame's red, green and blue at eight bits.
///
/// # Errors
///
/// A frame [`crate::jpeg`] refuses.
fn jpeg_frame(frame: &[u8], pixels: &Pixels) -> Result<Vec<u8>, String> {
    let width = (pixels.allocated as usize).div_ceil(8);
    if pixels.samples == 1 {
        let planes = crate::jpeg::decode_planes(None, frame)?;
        let Some(plane) = planes.planes.first() else { return Err("a JPEG frame of no component".to_string()) };
        let mut out = Vec::with_capacity(planes.width * planes.height * width);
        for row in 0..planes.height {
            for &sample in &plane.samples[row * plane.stride..row * plane.stride + planes.width] {
                out.extend_from_slice(&sample.to_le_bytes()[..width]);
            }
        }
        return Ok(out);
    }
    Ok(crate::jpeg::decode(frame)?.pixels)
}

/// What a reading carries of the data set the dicom cut read: how many
/// elements the file writes, its meta information's among them, and how its
/// data set is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DicomLayout {
    pub elements: u64,
    pub explicit: bool,
    pub big: bool,
    pub deflated: bool,
}

/// What a unit of the dicom cut is: the data set, an element, a sequence's
/// items, or one item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum UnitKind {
    DataSet = 0,
    Element = 1,
    Sequence = 2,
    Item = 3,
}

/// One unit's fold as its store keeps it: its bytes, how many it holds (the
/// data set's and an item's elements, a sequence's items, an element's
/// value bytes), its path's node among the steps, its tag and VR where it is
/// an element or a sequence, and its depth among the sequences. Its fields
/// have fixed places in memory, so a store keeps it in memory or in a spill
/// file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitRecord {
    pub bytes: u64,
    pub len: u64,
    pub path: u64,
    pub tag: u32,
    pub depth: u32,
    /// The VR's two letters as a little-endian number, 0 for no VR.
    pub vr: u16,
    /// The unit's kind as [`UnitKind`] numbers it.
    pub kind: u16,
    pub pad: u32,
}

/// The folds of the dicom cut's partition or of one of its layers, with the
/// tree of steps their paths are nodes of.
#[derive(Clone, Debug)]
pub struct Folds {
    records: crate::spill::Store<UnitRecord>,
    steps: std::sync::Arc<crate::paths::Steps>,
}

impl Folds {
    /// How many folds there are, one a unit.
    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether there is no fold.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The fold of unit `k`; `None` past the last fold.
    #[must_use]
    pub fn get(&self, k: usize) -> Option<Fold<'_>> {
        let r = self.records.get(k)?;
        let kind = match r.kind {
            0 => UnitKind::DataSet,
            1 => UnitKind::Element,
            2 => UnitKind::Sequence,
            _ => UnitKind::Item,
        };
        Some(Fold { kind, tag: r.tag, vr: r.vr.to_le_bytes(), len: r.len, depth: r.depth, bytes: r.bytes, path: self.steps.path_ref(r.path as usize) })
    }
}

/// One unit's fold, as a body reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fold<'a> {
    pub kind: UnitKind,
    pub tag: u32,
    pub vr: [u8; 2],
    pub len: u64,
    pub depth: u32,
    pub bytes: u64,
    pub path: crate::paths::PathRef<'a>,
}

/// `path`, a path a pattern writes over a dicom reading, each of its steps
/// that writes a tag, as eight hex digits (`0009101A`, as PS3.18's JSON
/// model writes one) or as `(0009,101A)`, in either case, written as the
/// reading writes it ([`tag_step`]); every other step, a keyword, an item's
/// number or a glob's, as written.
#[must_use]
pub fn normalized_path(path: &str) -> String {
    path.split('/').map(|step| match step_tag(step) {
        Some(tag) => tag_step(tag),
        None => step.to_string(),
    }).collect::<Vec<String>>().join("/")
}

/// The tag `step` writes, as eight hex digits or as `(gggg,eeee)`; `None`
/// for a step that writes none.
fn step_tag(step: &str) -> Option<u32> {
    let hex = match step.strip_prefix('(').and_then(|inner| inner.strip_suffix(')')) {
        Some(inner) => {
            let (group, element) = inner.split_once(',')?;
            if group.len() != 4 || element.len() != 4 {
                return None;
            }
            format!("{group}{element}")
        }
        None if step.len() == 8 => step.to_string(),
        None => return None,
    };
    if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match u32::from_str_radix(&hex, 16) {
        Ok(tag) => Some(tag),
        Err(why) => panic!("eight hex digits read as a tag: {why}"),
    }
}

/// A tag as a path names it: its keyword where the dictionary has one, else
/// its eight hex digits, as PS3.18's JSON model writes a tag.
#[must_use]
pub fn tag_step(tag: u32) -> String {
    match entry(tag) {
        Some(e) if !e.keyword.is_empty() => e.keyword.to_string(),
        Some(_) | None => format!("{tag:08X}"),
    }
}

impl Fold<'_> {
    /// An element's or a sequence's name: its keyword where the dictionary
    /// has one, else its tag's eight hex digits; empty for the data set and
    /// an item.
    #[must_use]
    pub fn name(&self) -> String {
        match self.kind {
            UnitKind::Element | UnitKind::Sequence => tag_step(self.tag),
            UnitKind::DataSet | UnitKind::Item => String::new(),
        }
    }

    /// An element's type, its VR; empty for any other unit.
    #[must_use]
    pub fn type_name(&self) -> String {
        match self.kind {
            UnitKind::Element => String::from_utf8_lossy(&self.vr).into_owned(),
            UnitKind::DataSet | UnitKind::Sequence | UnitKind::Item => String::new(),
        }
    }

    /// The fold's value for `field`, where the unit has it: `len`, `depth`
    /// and `bytes`.
    #[must_use]
    pub fn field(&self, field: &crate::ast::UnitField) -> Option<f64> {
        use crate::ast::UnitField;
        match field {
            UnitField::Len => Some(self.len as f64),
            UnitField::Depth => Some(f64::from(self.depth)),
            UnitField::Bytes => Some(self.bytes as f64),
            _ => None,
        }
    }
}

/// What a listing shows of a unit's fold, as `name=value` pairs: the path,
/// an element's name and type, the count it holds, its depth and its bytes.
#[must_use]
pub fn fold_pairs(fold: &Fold<'_>) -> Vec<(String, String)> {
    let mut out = vec![("path".to_string(), fold.path.text())];
    if matches!(fold.kind, UnitKind::Element | UnitKind::Sequence) {
        out.push(("name".to_string(), fold.name()));
    }
    if fold.kind == UnitKind::Element {
        out.push(("type".to_string(), fold.type_name()));
    }
    if fold.kind != UnitKind::Element {
        out.push(("len".to_string(), fold.len.to_string()));
    }
    out.push(("depth".to_string(), fold.depth.to_string()));
    out.push(("bytes".to_string(), fold.bytes.to_string()));
    out
}

/// The VRs whose value is text, which the standard cut reads.
const TEXT_VRS: [&[u8; 2]; 17] = [b"AE", b"AS", b"CS", b"DA", b"DS", b"DT", b"IS", b"LO", b"LT", b"PN", b"SH", b"ST", b"TM", b"UC", b"UI", b"UR", b"UT"];

/// The token kind of one value of the binary VR `vr`, in a data set written
/// `big`-endian where it is, and the bytes a value takes; `None` for a VR
/// whose value is no run of numbers a form reads.
///
/// # Panics
///
/// A width no sample form has, which no VR here writes.
fn value_form(vr: [u8; 2], big: bool) -> Option<(crate::token::TokenKind, usize)> {
    let (bits, signed, float) = match &vr {
        b"US" | b"AT" => (16, false, false),
        b"SS" => (16, true, false),
        b"UL" => (32, false, false),
        b"SL" => (32, true, false),
        b"FL" => (32, true, true),
        b"FD" => (64, true, true),
        _ => return None,
    };
    let form = crate::samples::SampleForm::new(bits, signed, big, float).expect("every binary VR's value has a sample form");
    Some((crate::token::TokenKind::Value(form), (bits / 8) as usize))
}

/// The paths of `dicom`'s units: the steps, the node of each element, the
/// node of each item, by its index among the items. An element's step is its
/// tag as [`tag_step`] names it, under the item that holds it, else under
/// the root; an item's is its number, under its sequence element.
fn steps_of(dicom: &Dicom) -> (crate::paths::Steps, Vec<usize>, Vec<usize>) {
    let mut steps = crate::paths::Steps::new();
    let mut element_nodes = Vec::with_capacity(dicom.elements.len());
    let mut item_nodes = vec![crate::paths::Steps::ROOT; dicom.items.len()];
    let mut item_at: std::collections::HashMap<(usize, u32), usize> = std::collections::HashMap::with_capacity(dicom.items.len());
    for (i, item) in dicom.items.iter().enumerate() {
        item_at.insert((item.sequence, item.number), i);
    }
    for e in &dicom.elements {
        let parent = match e.within.and_then(|place| item_at.get(&place)) {
            Some(&i) => {
                if item_nodes[i] == crate::paths::Steps::ROOT {
                    let item = dicom.items[i];
                    item_nodes[i] = steps.push(element_nodes[item.sequence], &item.number.to_string());
                }
                item_nodes[i]
            }
            None => crate::paths::Steps::ROOT,
        };
        element_nodes.push(steps.push(parent, &tag_step(e.tag)));
    }
    // An item that holds no element still has its path.
    for (i, item) in dicom.items.iter().enumerate() {
        if item_nodes[i] == crate::paths::Steps::ROOT {
            item_nodes[i] = steps.push(element_nodes[item.sequence], &item.number.to_string());
        }
    }
    (steps, element_nodes, item_nodes)
}

/// The layout of `bytes` where they are a DICOM file that reads whole; `None`
/// for bytes no preamble and `DICM` open.
///
/// # Errors
///
/// A file that opens as DICOM and does not read, as [`read`] refuses it.
pub fn layout(bytes: &[u8]) -> Result<Option<DicomLayout>, ReadError> {
    if !is_dicom(bytes) {
        return Ok(None);
    }
    let dicom = read(bytes)?;
    Ok(Some(layout_of(&dicom)))
}

fn layout_of(dicom: &Dicom) -> DicomLayout {
    DicomLayout { elements: dicom.elements.len() as u64, explicit: dicom.syntax.explicit, big: dicom.syntax.big, deflated: dicom.syntax.deflated }
}

/// The element `k` of `dicom` as the dicom cut reads it in the file's bytes:
/// whether its span is the file's, which every element's is but a deflated
/// data set's, whose spans are the inflated bytes'.
fn in_file(dicom: &Dicom, k: usize) -> bool {
    dicom.inflated.is_none() || k < dicom.meta
}

/// Gives `each` the dicom cut's tokens of the file `b` read as `dicom`, in
/// order, every byte in one: the preamble and `DICM` one token of kind
/// `other`; each element's header one of kind `other`; a text VR's value by
/// the standard cut, `standard` its tokens over each value as `values` gives
/// them; a binary VR's values each a token of kind `value` with its form;
/// any other value, a fragment of encapsulated pixel data and the bytes
/// between, an item's header and a delimiter, one token each of kind
/// `other`; a deflated data set's bytes one token of kind `other`.
fn dicom_tokens(b: &[u8], dicom: &Dicom, shapes: &crate::custom::ShapeSet, mut each: impl FnMut(crate::token::Token)) {
    use crate::token::{Token, TokenKind};
    let mut cursor = 0usize;
    let other = |each: &mut dyn FnMut(Token), cursor: &mut usize, to: usize| {
        if to > *cursor {
            each(Token::new(TokenKind::Other, *cursor, to));
            *cursor = to;
        }
    };
    let mut fragments = dicom.fragments.iter().peekable();
    for (k, e) in dicom.elements.iter().enumerate() {
        if !in_file(dicom, k) {
            continue;
        }
        other(&mut each, &mut cursor, e.start);
        other(&mut each, &mut cursor, e.value.0);
        let (start, end) = e.value;
        let big = dicom.syntax.big && k >= dicom.meta;
        if &e.vr == b"SQ" || (e.undefined && e.tag != PIXEL_DATA) {
            continue;
        }
        if e.undefined && e.tag == PIXEL_DATA {
            while let Some(&&(f_start, f_end)) = fragments.peek().filter(|f| f.0 >= start && f.1 <= end) {
                other(&mut each, &mut cursor, f_start);
                other(&mut each, &mut cursor, f_end);
                fragments.next();
            }
            other(&mut each, &mut cursor, end);
            continue;
        }
        if TEXT_VRS.contains(&&e.vr) {
            for mut t in crate::lexer::lex_with_shapes_as::<crate::lexer::Standard>(&b[start..end], shapes) {
                t.shift(start);
                each(t);
            }
            cursor = end;
            continue;
        }
        if let Some((kind, width)) = value_form(e.vr, big) {
            let whole = start + (end - start) / width * width;
            for at in (start..whole).step_by(width) {
                each(Token::new(kind, at, at + width));
            }
            cursor = whole;
        }
        other(&mut each, &mut cursor, end);
    }
    other(&mut each, &mut cursor, b.len());
}

/// The units of the dicom cut over `dicom`, in a layer of one kind, each with
/// its fold: the data set, the elements, the sequences' values or the items.
fn dicom_units(
    b: &[u8],
    dicom: &Dicom,
    kind: UnitKind,
    element_nodes: &[usize],
    item_nodes: &[usize],
    place: &Placement,
) -> Result<(crate::spill::Store<crate::supertoken::SuperToken>, crate::spill::Store<UnitRecord>), ReadError> {
    use crate::supertoken::{Role, SuperToken, UnitsWriter};
    let record = |bytes: usize, len: u64, path: usize, tag: u32, depth: u32, vr: [u8; 2]| UnitRecord {
        bytes: bytes as u64,
        len,
        path: path as u64,
        tag,
        depth,
        vr: u16::from_le_bytes(vr),
        kind: kind as u16,
        pad: 0,
    };
    let in_file_elements = || dicom.elements.iter().enumerate().filter(|&(k, _)| in_file(dicom, k));
    let units: Vec<(SuperToken, UnitRecord)> = match kind {
        UnitKind::DataSet => {
            let len = in_file_elements().filter(|(_, e)| e.depth == 0).count() as u64;
            vec![(SuperToken { start: 0, end: b.len(), depth: 0, role: Role::Record }, record(b.len(), len, crate::paths::Steps::ROOT, 0, 0, [0; 2]))]
        }
        UnitKind::Element => in_file_elements()
            .map(|(k, e)| {
                let unit = SuperToken { start: e.start, end: e.value.1, depth: u64::from(e.depth), role: Role::Member };
                (unit, record(e.value.1 - e.start, (e.value.1 - e.value.0) as u64, element_nodes[k], e.tag, e.depth, e.vr))
            })
            .collect(),
        UnitKind::Sequence => in_file_elements()
            .filter(|(_, e)| &e.vr == b"SQ" || (e.undefined && e.tag != PIXEL_DATA))
            .map(|(k, e)| {
                let items = dicom.items.iter().filter(|i| i.sequence == k).count() as u64;
                let unit = SuperToken { start: e.value.0, end: e.value.1, depth: u64::from(e.depth), role: Role::Array };
                (unit, record(e.value.1 - e.value.0, items, element_nodes[k], e.tag, e.depth, e.vr))
            })
            .collect(),
        UnitKind::Item => dicom
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| in_file(dicom, i.sequence))
            .map(|(n, i)| {
                let held = dicom.elements.iter().filter(|e| e.within == Some((i.sequence, i.number)) ).count() as u64;
                let depth = dicom.elements[i.sequence].depth + 1;
                let unit = SuperToken { start: i.start, end: i.end, depth: u64::from(depth), role: Role::Object };
                (unit, record(i.end - i.start, held, item_nodes[n], 0, depth, [0; 2]))
            })
            .collect(),
    };
    let mut writer = UnitsWriter::new(units.len(), place)?;
    for (unit, fold) in units {
        writer.push(unit, fold);
    }
    Ok(writer.finish()?)
}

/// The dicom cut: `input`'s bytes, a DICOM file, cut in place. Each element
/// is a unit of role `member` at its path, a sequence's value a unit of role
/// `array` and each of its items one of role `object`, the data set a unit
/// of role `record`, the partition; a text VR's value is read by the
/// standard cut, a binary VR's values are tokens of kind `value` with their
/// forms, and every other byte, a header, a delimiter, a value of bytes, is
/// in a token of kind `other`. A path's steps are the elements' keywords and
/// the items' numbers, `/ReferencedImageSequence/0/ReferencedSOPInstanceUID`,
/// a tag the dictionary lacks by its eight hex digits. A deflated data set's
/// elements are the inflated bytes', so its bytes are one token and the meta
/// information's elements its only units.
///
/// # Errors
///
/// Bytes that are no DICOM file, as [`read`] refuses them, or a store the
/// system would not make or write.
pub fn cut(input: &crate::lens::CutInput<'_>) -> Result<crate::lens::Cutting, ReadError> {
    cut_with(input.bytes, input.shapes, &Placement::Measured)
}

/// [`cut`] over `bytes` under the declared `shapes`.
///
/// # Errors
///
/// What [`cut`] refuses.
pub fn cut_as(bytes: &[u8], shapes: &crate::custom::ShapeSet) -> Result<crate::lens::Cutting, ReadError> {
    cut_with(bytes, shapes, &Placement::Measured)
}

/// [`cut_as`], with `place` deciding where each structure is kept.
///
/// # Errors
///
/// What [`cut`] refuses.
pub(crate) fn cut_with(bytes: &[u8], shapes: &crate::custom::ShapeSet, place: &Placement) -> Result<crate::lens::Cutting, ReadError> {
    let dicom = read(bytes)?;
    let mut count = 0usize;
    dicom_tokens(bytes, &dicom, shapes, |_| count += 1);
    let mut tokens = crate::spill::Writer::placed(count, place)?;
    dicom_tokens(bytes, &dicom, shapes, |t| {
        tokens.push(t);
    });
    let tokens = tokens.finish()?;
    let (steps, element_nodes, item_nodes) = steps_of(&dicom);
    let steps = std::sync::Arc::new(steps);
    let folds = |records| crate::supertoken::Folds::Dicom(Folds { records, steps: std::sync::Arc::clone(&steps) });
    let (record, record_folds) = dicom_units(bytes, &dicom, UnitKind::DataSet, &element_nodes, &item_nodes, place)?;
    let mut layers = Vec::new();
    for (name, kind) in [("members", UnitKind::Element), ("arrays", UnitKind::Sequence), ("objects", UnitKind::Item)] {
        let (units, records) = dicom_units(bytes, &dicom, kind, &element_nodes, &item_nodes, place)?;
        layers.push(crate::supertoken::Layer::new(name, units, folds(records)));
    }
    let mut notes = Vec::new();
    if dicom.inflated.is_some() {
        notes.push("the data set is deflated, so its elements are read from the bytes it inflates to and its bytes are one token".to_string());
    }
    Ok(crate::lens::Cutting {
        tokens: crate::repeats::Grammar::flat(tokens),
        supertokens: record,
        folds: folds(record_folds),
        layers,
        layout: Some(crate::lens::Layout::Dicom(layout_of(&dicom))),
        axes: None,
        notes,
    })
}

/// The place of each of `tokens`, the dicom cut's over the file `bytes`: the
/// path of the innermost element or item whose bytes hold the token's start,
/// the data set's for a token outside every element.
///
/// # Errors
///
/// Bytes that are no DICOM file, as [`read`] refuses them, or a store the
/// system would not make or write.
pub fn places(tokens: &[crate::token::Token], bytes: &[u8]) -> Result<crate::json::Places, ReadError> {
    let dicom = read(bytes)?;
    let (steps, element_nodes, item_nodes) = steps_of(&dicom);
    let mut spans: Vec<(usize, usize, usize)> = dicom.elements.iter().enumerate().filter(|&(k, _)| in_file(&dicom, k)).map(|(k, e)| (e.start, e.value.1, element_nodes[k])).collect();
    spans.extend(dicom.items.iter().enumerate().filter(|(_, i)| in_file(&dicom, i.sequence)).map(|(n, i)| (i.start, i.end, item_nodes[n])));
    // The outer of two spans that start together comes first.
    spans.sort_by_key(|&(start, end, _)| (start, std::cmp::Reverse(end)));
    let mut writer = crate::json::PlacesWriter::new(tokens.len(), false, &Placement::Measured)?;
    let (mut open, mut next): (Vec<(usize, usize)>, usize) = (Vec::new(), 0);
    for t in tokens {
        let at = t.start();
        while next < spans.len() && spans[next].0 <= at {
            open.push((spans[next].1, spans[next].2));
            next += 1;
        }
        while open.last().is_some_and(|&(end, _)| end <= at) {
            open.pop();
        }
        let node = match open.last() {
            Some(&(_, node)) => node,
            None => crate::paths::Steps::ROOT,
        };
        writer.push(Some((node, 0)));
    }
    Ok(writer.finish(std::sync::Arc::new(steps))?)
}

/// The tags a series is told apart, ordered and placed by.
const SERIES_INSTANCE_UID: u32 = 0x0020_000E;
const SERIES_NUMBER: u32 = 0x0020_0011;
const TEMPORAL_POSITION: u32 = 0x0020_0100;
const ACQUISITION_NUMBER: u32 = 0x0020_0012;
const INSTANCE_NUMBER: u32 = 0x0020_0013;
const ECHO_NUMBERS: u32 = 0x0018_0086;
const ECHO_TIME: u32 = 0x0018_0081;
const IMAGE_TYPE: u32 = 0x0008_0008;
const SLICE_THICKNESS: u32 = 0x0018_0050;
const SPACING_BETWEEN_SLICES: u32 = 0x0018_0088;
const RESCALE_INTERCEPT: u32 = 0x0028_1052;
const RESCALE_SLOPE: u32 = 0x0028_1053;

/// An enhanced image's functional groups, the ones its frames share and
/// each frame's own, and the groups and elements a frame's orientation, echo
/// and pixel measures are read from where the data set writes them for no
/// frame.
const SHARED_GROUPS: u32 = 0x5200_9229;
const PER_FRAME_GROUPS: u32 = 0x5200_9230;
const PLANE_ORIENTATION: u32 = 0x0020_9116;
const IMAGE_ORIENTATION: u32 = 0x0020_0037;
const MR_ECHO: u32 = 0x0018_9114;
const EFFECTIVE_ECHO_TIME: u32 = 0x0018_9082;
const PIXEL_MEASURES: u32 = 0x0028_9110;
const PIXEL_SPACING: u32 = 0x0028_0030;

/// How far apart, in millimeters, two slices' places along the normal may
/// be and still be one position, and two pixel spacings and still be one
/// grid's.
const PLACE_TOLERANCE: f64 = 1e-3;

/// How far apart two orientations' cosines may be and still be one grid's.
const COSINE_TOLERANCE: f64 = 1e-4;

/// A folder's DICOM files read as series: each series, and each image that
/// is in none, with why.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub series: Vec<Series>,
    /// Each DICOM file whose image the reading cannot take, by its index
    /// among the files, and each series whose slices fill no volume, by its
    /// first file's index, with why. A file that is no DICOM file, or a DICOM
    /// file that holds no image, a directory or a report, is in no series
    /// and is not listed.
    pub refused: Vec<(usize, String)>,
}

/// One series of a folder's DICOM files read as one volume: its slices in
/// order, position along the slices' normal fastest, then time, then echo;
/// how many positions, times and echoes it has; its grid and its samples;
/// and how its positions fall along the normal.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    /// The series instance UID its files write, empty where they write none.
    pub uid: String,
    /// Each slice in order: its file's index among the files, its frame's
    /// number in the file, and its tile's in a mosaic frame, 0 in a frame
    /// that is no mosaic.
    pub slices: Vec<(usize, u32, u32)>,
    pub positions: usize,
    pub times: usize,
    pub echoes: usize,
    /// A slice's rows and columns: a frame's, or a mosaic tile's.
    pub rows: u32,
    pub columns: u32,
    /// The slices one mosaic frame unpacks to; 0 where the frames are no
    /// mosaics.
    pub mosaic: u32,
    pub samples: u32,
    pub allocated: u32,
    pub stored: u32,
    pub high: u32,
    pub signed: bool,
    pub photometric: String,
    /// The positions along the normal that the regular spacing has and the
    /// files lack.
    pub gaps: usize,
    /// The degrees between the slices' normal and the line their positions
    /// step along; 0 where they step along the normal or there is one
    /// position.
    pub tilt: f64,
    /// The spacing between rows and between columns, where the files write
    /// it.
    pub spacing: Option<[f64; 2]>,
    /// The spacing between positions along the normal: the median step
    /// between them; where there is one position or the files place no
    /// slice, the spacing between slices the first file writes, else its
    /// slice thickness, else 0.
    pub step: f64,
    pub orientation: Option<[f64; 6]>,
    /// The first slice's first voxel's place, where the files place it.
    pub position: Option<[f64; 3]>,
    pub rescale_slope: Option<f64>,
    pub rescale_intercept: Option<f64>,
    pub transfer_syntax: String,
}

/// An image file's slices: each one's frame, its tile, and its first voxel's
/// place where the file writes one.
type Slices = Vec<(u32, u32, Option<[f64; 3]>)>;

/// What the series reading takes of one image file, or of the frames of one
/// orientation and echo of a file whose frames write their own: the series
/// it is of, its grid and samples, each of its slices with its place, and
/// what orders the slices at one place.
#[derive(Clone, Debug)]
struct Image {
    file: usize,
    uid: String,
    /// The series number its file writes, where it writes one.
    number: Option<f64>,
    pixels: Pixels,
    /// A slice's rows and columns: a frame's, or a mosaic tile's.
    rows: u32,
    columns: u32,
    mosaic: u32,
    orientation: Option<[f64; 6]>,
    spacing: Option<[f64; 2]>,
    /// The spacing between slices the file writes, else its slice
    /// thickness: the data set's, else its shared pixel measures', else its
    /// first frame's own.
    between: Option<f64>,
    slices: Slices,
    /// The temporal position, the acquisition number and the instance
    /// number, which order the slices at one place in time in that order.
    time: [Option<f64>; 3],
    /// The echo numbers, else the echo time, else the effective echo time an
    /// enhanced MR image's echo group writes.
    echo: Option<f64>,
    rescale_slope: Option<f64>,
    rescale_intercept: Option<f64>,
    syntax: String,
}

/// The first number a data set writes as text in its first element `tag`
/// outside every sequence; `None` where it writes no such element or an
/// empty one.
///
/// # Errors
///
/// A value whose text is no number.
fn first_number(d: &Dicom, b: &[u8], tag: u32) -> Result<Option<f64>, String> {
    match d.find(tag) {
        Some(k) => number_at(d, b, k),
        None => Ok(None),
    }
}

/// The first number element `k` writes as text; `None` where its value is
/// empty.
///
/// # Errors
///
/// A value whose text is no number.
fn number_at(d: &Dicom, b: &[u8], k: usize) -> Result<Option<f64>, String> {
    if d.text(b, k).trim().is_empty() {
        return Ok(None);
    }
    Ok(d.numbers(b, k)?.first().copied())
}

/// The first number the element `tag` writes as text in the first item of
/// the sequence element `group`; `None` where there is no such sequence or
/// element, or its value is empty.
///
/// # Errors
///
/// A value whose text is no number.
fn item_number(d: &Dicom, b: &[u8], group: Option<usize>, tag: u32) -> Result<Option<f64>, String> {
    match group.and_then(|sq| d.inside(sq, 0, tag)) {
        Some(k) => number_at(d, b, k),
        None => Ok(None),
    }
}

/// A pixel spacing's two numbers, between rows and between columns, as
/// element `k` writes them.
///
/// # Errors
///
/// A value that is no two numbers.
fn spacing_at(d: &Dicom, b: &[u8], k: usize) -> Result<[f64; 2], String> {
    match d.numbers(b, k)?.as_slice() {
        &[rows, columns] => Ok([rows, columns]),
        other => Err(format!("a pixel spacing of {} values", other.len())),
    }
}

/// The element `(group, bb low)` of the private block whose creator, the
/// element `(group, 00bb)` outside every sequence, writes `creator`.
fn private_element(d: &Dicom, b: &[u8], group: u16, creator: &str, low: u8) -> Option<usize> {
    let group = u32::from(group);
    let block = (d.meta..d.elements.len()).find_map(|k| {
        let e = &d.elements[k];
        let element = e.tag & 0xFFFF;
        (e.depth == 0 && e.tag >> 16 == group && (0x10..=0xFF).contains(&element) && d.text(b, k).trim() == creator).then_some(element)
    })?;
    d.find((group << 16) | (block << 8) | u32::from(low))
}

/// The items of the tag `name` of a Siemens CSA header, `csa` its bytes, each
/// as its text: the header's SV10 form or the older one, as nibabel's
/// csareader reads them; `None` where the header has no tag of that name.
///
/// # Errors
///
/// A header cut short, one that counts more than 1000 tags or a tag's more
/// than 1000 items, or one of the older form whose first tag holds items.
fn csa_items(csa: &[u8], name: &str) -> Result<Option<Vec<String>>, String> {
    let int = |at: usize| -> Result<i64, String> {
        let raw = csa.get(at..at + 4).ok_or_else(|| format!("a CSA header of {} bytes, cut short at byte {at}", csa.len()))?;
        Ok(i64::from(i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])))
    };
    let until_nul = |raw: &[u8]| -> String {
        let text = match raw.iter().position(|&c| c == 0) {
            Some(end) => &raw[..end],
            None => raw,
        };
        String::from_utf8_lossy(text).trim().to_string()
    };
    let second_form = csa.starts_with(b"SV10");
    let mut at = if second_form { 8 } else { 0 };
    let tags = int(at)?;
    if !(1..=1000).contains(&tags) {
        return Err(format!("a CSA header of {tags} tags"));
    }
    at += 8;
    // The older form counts an item's length past the second tag's count of
    // items.
    let mut second_count = None;
    for tag in 0..tags {
        let header = csa.get(at..at + 84).ok_or_else(|| format!("a CSA header of {} bytes, cut short in tag {tag} at byte {at}", csa.len()))?;
        let wanted = until_nul(&header[..64]) == name;
        let vm = int(at + 64)?;
        let items = int(at + 76)?;
        at += 84;
        if tag == 1 {
            second_count = Some(items);
        }
        if !(0..=1000).contains(&items) {
            return Err(format!("CSA tag {tag} of {items} items"));
        }
        let kept = if vm == 0 { items } else { vm };
        let mut values = Vec::new();
        for item in 0..items {
            let (first, second) = (int(at)?, int(at + 4)?);
            at += 16;
            let length = if second_form {
                second
            } else {
                match second_count {
                    Some(count) => first - count,
                    None => return Err("a CSA header of the older form whose first tag holds items".to_string()),
                }
            };
            let end = if length >= 0 { at.checked_add(length as usize).filter(|&end| end <= csa.len()) } else { None };
            let Some(end) = end else {
                if second_form {
                    return Err(format!("CSA tag {tag}'s item {item} of {length} bytes at byte {at}, past the header's end"));
                }
                // The older form's items end where a length runs past the
                // header, as nibabel reads them.
                break;
            };
            if wanted && item < kept {
                values.push(until_nul(&csa[at..end]));
            }
            at = at + (end - at).next_multiple_of(4);
        }
        if wanted {
            return Ok(Some(values));
        }
    }
    Ok(None)
}

/// The cross product of an orientation's row and column cosines: the slices'
/// normal (PS3.3 C.7.6.2.1.1).
fn cross(o: [f64; 6]) -> [f64; 3] {
    let [rx, ry, rz, cx, cy, cz] = o;
    [ry * cz - rz * cy, rz * cx - rx * cz, rx * cy - ry * cx]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// How many slices one Siemens mosaic frame of `d` holds where its ImageType
/// names `MOSAIC`: its private NumberOfImagesInMosaic, in the block the
/// creator `SIEMENS MR HEADER` reserves in group 0019, else the CSA image
/// header's; 0 for a frame that is no mosaic.
///
/// # Errors
///
/// A count that is no two or four bytes, or no number in the CSA header; a
/// CSA header that does not read.
fn mosaic_of(d: &Dicom, b: &[u8]) -> Result<u32, String> {
    let Some(kind) = d.find(IMAGE_TYPE) else { return Ok(0) };
    if !d.text(b, kind).split('\\').any(|part| part.trim() == "MOSAIC") {
        return Ok(0);
    }
    let big = d.syntax.big;
    if let Some(count) = private_element(d, b, 0x0019, "SIEMENS MR HEADER", 0x0A) {
        return match *d.value(b, count) {
            [x, y] => Ok(u32::from(if big { u16::from_be_bytes([x, y]) } else { u16::from_le_bytes([x, y]) })),
            [x, y, z, w] => Ok(if big { u32::from_be_bytes([x, y, z, w]) } else { u32::from_le_bytes([x, y, z, w]) }),
            ref other => Err(format!("a mosaic's NumberOfImagesInMosaic of {} bytes", other.len())),
        };
    }
    let Some(header) = private_element(d, b, 0x0029, "SIEMENS CSA HEADER", 0x10) else { return Ok(0) };
    match csa_items(d.value(b, header), "NumberOfImagesInMosaic")?.as_deref() {
        Some([count, ..]) if !count.is_empty() => count.parse::<f64>().map(|n| n as u32).map_err(|why| format!("the CSA header's NumberOfImagesInMosaic {count:?}: {why}")),
        Some(_) | None => Ok(0),
    }
}

/// The normal a Siemens mosaic stacks its tiles along: the cross product of
/// the orientation's cosines, turned to the side the CSA image header's
/// SliceNormalVector points to where the header names one, as nibabel's
/// SiemensWrapper turns it.
///
/// # Errors
///
/// A CSA header that does not read, or a SliceNormalVector that is no three
/// numbers.
fn mosaic_normal(d: &Dicom, b: &[u8], o: [f64; 6]) -> Result<[f64; 3], String> {
    let n = cross(o);
    let Some(header) = private_element(d, b, 0x0029, "SIEMENS CSA HEADER", 0x10) else { return Ok(n) };
    let Some(items) = csa_items(d.value(b, header), "SliceNormalVector")? else { return Ok(n) };
    let written: Vec<f64> = items
        .iter()
        .filter(|item| !item.is_empty())
        .map(|item| item.parse::<f64>().map_err(|why| format!("the CSA header's SliceNormalVector {item:?}: {why}")))
        .collect::<Result<_, _>>()?;
    match written[..] {
        [] => Ok(n),
        [x, y, z] if dot([x, y, z], n) < 0.0 => Ok([-n[0], -n[1], -n[2]]),
        [_, _, _] => Ok(n),
        ref other => Err(format!("a CSA SliceNormalVector of {} values", other.len())),
    }
}

/// How many tiles a side of a mosaic of `count` slices holds: the least whose
/// square holds them all.
fn mosaic_side(count: u32) -> u32 {
    let mut side = 1;
    while side * side < count {
        side += 1;
    }
    side
}

/// The slices of a Siemens mosaic frame of `count` tiles: a tile's rows and
/// columns, and each tile's frame, its number and its first voxel's place,
/// the mosaic's written position moved to the first tile's corner and each
/// next tile on along the slice normal by the spacing between slices, as
/// nibabel's MosaicWrapper places them; unplaced where the file writes no
/// position, orientation, pixel spacing or spacing between slices.
///
/// # Errors
///
/// A mosaic of more than one frame, or whose rows or columns its tiles do
/// not divide; what [`mosaic_normal`] refuses.
fn mosaic_slices(d: &Dicom, b: &[u8], pixels: &Pixels, count: u32, image: (Option<[f64; 6]>, Option<[f64; 2]>, Option<f64>), positions: &[[f64; 3]]) -> Result<(u32, u32, Slices), String> {
    if pixels.frames != 1 {
        return Err(format!("a mosaic of {} frames", pixels.frames));
    }
    let side = mosaic_side(count);
    if !pixels.rows.is_multiple_of(side) || !pixels.columns.is_multiple_of(side) {
        return Err(format!("a mosaic of {} by {} pixels, which {side} tiles a side do not divide", pixels.rows, pixels.columns));
    }
    let (rows, columns) = (pixels.rows / side, pixels.columns / side);
    let placed: Vec<Option<[f64; 3]>> = match (positions.first(), image) {
        (Some(&written), (Some(o), Some(spacing), Some(step))) => {
            let normal = mosaic_normal(d, b, o)?;
            let down = f64::from(pixels.rows - rows) / 2.0 * spacing[0];
            let across = f64::from(pixels.columns - columns) / 2.0 * spacing[1];
            let first: [f64; 3] = std::array::from_fn(|i| written[i] + o[3 + i] * down + o[i] * across);
            (0..count).map(|k| Some(std::array::from_fn(|i| first[i] + f64::from(k) * step * normal[i]))).collect()
        }
        (Some(_) | None, _) => vec![None; count as usize],
    };
    Ok((rows, columns, (0..count).zip(placed).map(|(k, place)| (0, k, place)).collect()))
}

/// Element `k`'s first number as a binary `FD` or `FL` value writes it, in
/// the data set's byte order; `None` for an empty value.
///
/// # Errors
///
/// An element of another VR, or a value shorter than one number.
fn first_float(d: &Dicom, b: &[u8], k: usize) -> Result<Option<f64>, String> {
    let element = &d.elements[k];
    let big = d.syntax.big && k >= d.meta;
    let value = d.value(b, k);
    match &element.vr {
        _ if value.is_empty() => Ok(None),
        b"FD" if value.len() >= 8 => {
            let raw: [u8; 8] = std::array::from_fn(|i| value[i]);
            Ok(Some(if big { f64::from_be_bytes(raw) } else { f64::from_le_bytes(raw) }))
        }
        b"FL" if value.len() >= 4 => {
            let raw = [value[0], value[1], value[2], value[3]];
            Ok(Some(f64::from(if big { f32::from_be_bytes(raw) } else { f32::from_le_bytes(raw) })))
        }
        vr => Err(format!("({:04X},{:04X}) is {} of {} bytes, no binary number", element.tag >> 16, element.tag & 0xFFFF, String::from_utf8_lossy(vr), value.len())),
    }
}

/// Each frame's element `tag` in the first item of its functional group
/// `group`, in the frame's item of an enhanced image's per-frame functional
/// groups; `None` where the data set writes no such groups, or a frame's
/// item no such element.
fn per_frame(d: &Dicom, frames: u32, group: u32, tag: u32) -> Option<Vec<usize>> {
    let groups = d.find(PER_FRAME_GROUPS)?;
    let end = d.elements[groups].value.1;
    let (mut out, mut open): (Vec<usize>, Option<(usize, u32)>) = (Vec::new(), None);
    // The frames' items come in order, so one pass meets each frame's group
    // and then the element in its first item.
    for (k, e) in d.elements.iter().enumerate().skip(groups + 1) {
        if e.value.0 > end || out.len() == frames as usize {
            break;
        }
        match e.within {
            Some((sq, frame)) if sq == groups && e.tag == group => open = Some((k, frame)),
            Some((sq, 0)) if e.tag == tag && open.is_some_and(|(at, frame)| at == sq && frame as usize == out.len()) => out.push(k),
            Some(_) | None => {}
        }
    }
    (out.len() == frames as usize).then_some(out)
}

/// An orientation's six cosines as element `k` writes them.
///
/// # Errors
///
/// A value that is no six numbers.
fn cosines(d: &Dicom, b: &[u8], k: usize) -> Result<[f64; 6], String> {
    match d.numbers(b, k)?.as_slice() {
        &[a, c, e, f, g, h] => Ok([a, c, e, f, g, h]),
        other => Err(format!("an image orientation of {} values", other.len())),
    }
}

/// File `file`'s images as the series reading takes them, `b` its bytes: one
/// image of all its frames, or, where the data set writes no orientation, no
/// echo or no pixel measures for every frame and an enhanced image's
/// per-frame functional groups write them for each frame, one image for each
/// orientation, echo and pixel spacing its frames have, in the order their
/// first frames come, its spacing between slices its first frame's; none for
/// a DICOM file that holds no pixel data.
///
/// # Errors
///
/// A file that does not read, as [`read`] refuses it; what
/// [`Dicom::pixels`], [`Dicom::positions`], [`Dicom::orientation`],
/// [`Dicom::spacing`] and [`mosaic_slices`] refuse; a number written as text
/// that is no number; a frame's orientation that is no six numbers, its
/// pixel spacing no two, or its effective echo time no binary number.
fn images_of(file: usize, b: &[u8]) -> Result<Vec<Image>, String> {
    let d = read(b).map_err(|why| why.to_string())?;
    if d.find(PIXEL_DATA).or_else(|| d.find(FLOAT_PIXEL_DATA)).or_else(|| d.find(DOUBLE_PIXEL_DATA)).is_none() {
        return Ok(Vec::new());
    }
    let pixels = d.pixels(b)?;
    if pixels.frames == 0 {
        return Err("NumberOfFrames 0, which holds no slice".to_string());
    }
    let uid = match d.find(SERIES_INSTANCE_UID) {
        Some(k) => d.text(b, k),
        None => String::new(),
    };
    let orientation = d.orientation(b)?;
    let spacing = d.spacing(b)?;
    let measures = d.find(SHARED_GROUPS).and_then(|shared| d.inside(shared, 0, PIXEL_MEASURES));
    let between = match first_number(&d, b, SPACING_BETWEEN_SLICES)? {
        Some(step) => Some(step),
        None => match first_number(&d, b, SLICE_THICKNESS)? {
            Some(step) => Some(step),
            None => match item_number(&d, b, measures, SPACING_BETWEEN_SLICES)? {
                Some(step) => Some(step),
                None => item_number(&d, b, measures, SLICE_THICKNESS)?,
            },
        },
    };
    let positions = d.positions(b, pixels.frames)?;
    let mosaic = mosaic_of(&d, b)?;
    let (rows, columns, slices) = if mosaic > 0 {
        mosaic_slices(&d, b, &pixels, mosaic, (orientation, spacing, between), &positions)?
    } else {
        let placed = positions.len() == pixels.frames as usize;
        (pixels.rows, pixels.columns, (0..pixels.frames).map(|f| (f, 0, placed.then(|| positions[f as usize]))).collect())
    };
    let shared_echo = d.find(SHARED_GROUPS).and_then(|shared| d.inside(shared, 0, MR_ECHO)).and_then(|group| d.inside(group, 0, EFFECTIVE_ECHO_TIME));
    let echo = match first_number(&d, b, ECHO_NUMBERS)? {
        Some(echo) => Some(echo),
        None => match first_number(&d, b, ECHO_TIME)? {
            Some(echo) => Some(echo),
            None => match shared_echo {
                Some(k) => first_float(&d, b, k)?,
                None => None,
            },
        },
    };
    let frame_orientations = match orientation {
        Some(_) => None,
        None => per_frame(&d, pixels.frames, PLANE_ORIENTATION, IMAGE_ORIENTATION).map(|elements| elements.iter().map(|&k| cosines(&d, b, k)).collect::<Result<Vec<[f64; 6]>, String>>()).transpose()?,
    };
    let frame_echoes = match echo {
        Some(_) => None,
        None => per_frame(&d, pixels.frames, MR_ECHO, EFFECTIVE_ECHO_TIME).map(|elements| elements.iter().map(|&k| first_float(&d, b, k)).collect::<Result<Vec<Option<f64>>, String>>()).transpose()?,
    };
    let frame_spacings = match spacing {
        Some(_) => None,
        None => per_frame(&d, pixels.frames, PIXEL_MEASURES, PIXEL_SPACING).map(|elements| elements.iter().map(|&k| spacing_at(&d, b, k)).collect::<Result<Vec<[f64; 2]>, String>>()).transpose()?,
    };
    let frame_betweens = match between {
        Some(_) => None,
        None => per_frame(&d, pixels.frames, PIXEL_MEASURES, SPACING_BETWEEN_SLICES)
            .or_else(|| per_frame(&d, pixels.frames, PIXEL_MEASURES, SLICE_THICKNESS))
            .map(|elements| elements.iter().map(|&k| number_at(&d, b, k)).collect::<Result<Vec<Option<f64>>, String>>())
            .transpose()?,
    };
    let image = Image {
        file,
        uid,
        number: first_number(&d, b, SERIES_NUMBER)?,
        rows,
        columns,
        mosaic,
        orientation,
        spacing,
        between,
        slices,
        time: [first_number(&d, b, TEMPORAL_POSITION)?, first_number(&d, b, ACQUISITION_NUMBER)?, first_number(&d, b, INSTANCE_NUMBER)?],
        echo,
        rescale_slope: first_number(&d, b, RESCALE_SLOPE)?,
        rescale_intercept: first_number(&d, b, RESCALE_INTERCEPT)?,
        syntax: d.syntax.uid.clone(),
        pixels,
    };
    if frame_orientations.is_none() && frame_echoes.is_none() && frame_spacings.is_none() && frame_betweens.is_none() {
        return Ok(vec![image]);
    }
    let mut parts: Vec<Image> = Vec::new();
    for &(frame, tile, place) in &image.slices {
        let orientation = match &frame_orientations {
            Some(each) => Some(each[frame as usize]),
            None => image.orientation,
        };
        let echo = match &frame_echoes {
            Some(each) => each[frame as usize],
            None => image.echo,
        };
        let spacing = match &frame_spacings {
            Some(each) => Some(each[frame as usize]),
            None => image.spacing,
        };
        match parts.iter_mut().find(|part| same_orientation(part.orientation, orientation) && by_value(part.echo, echo) == std::cmp::Ordering::Equal && same_spacing(part.spacing, spacing)) {
            Some(part) => part.slices.push((frame, tile, place)),
            None => {
                let between = match &frame_betweens {
                    Some(each) => each[frame as usize],
                    None => image.between,
                };
                parts.push(Image { orientation, echo, spacing, between, slices: vec![(frame, tile, place)], ..image.clone() });
            }
        }
    }
    Ok(parts)
}

/// Whether two orientations are one grid's: each cosine of one within
/// [`COSINE_TOLERANCE`] of the other's, or neither written.
fn same_orientation(a: Option<[f64; 6]>, b: Option<[f64; 6]>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x.iter().zip(y).all(|(u, v)| (u - v).abs() < COSINE_TOLERANCE),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// Whether two pixel spacings are one grid's: each of one within
/// [`PLACE_TOLERANCE`] of the other's, or neither written.
fn same_spacing(a: Option<[f64; 2]>, b: Option<[f64; 2]>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x.iter().zip(y).all(|(u, v)| (u - v).abs() <= PLACE_TOLERANCE),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// Whether two images are of one series and one grid: one series instance
/// UID and one series number, a slice's rows and columns, the mosaic's
/// count, the samples' form, the orientation ([`same_orientation`]) and the
/// pixel spacing ([`same_spacing`]).
fn same_grid(a: &Image, b: &Image) -> bool {
    let (p, q) = (&a.pixels, &b.pixels);
    a.uid == b.uid
        && by_value(a.number, b.number) == std::cmp::Ordering::Equal
        && (a.rows, a.columns, a.mosaic) == (b.rows, b.columns, b.mosaic)
        && (p.samples, p.allocated, p.stored, p.high, p.signed, p.planar, p.tag) == (q.samples, q.allocated, q.stored, q.high, q.signed, q.planar, q.tag)
        && same_orientation(a.orientation, b.orientation)
        && same_spacing(a.spacing, b.spacing)
}

/// Two optional numbers in order: none first, then by value.
fn by_value(a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
    }
}

/// The images of one series and grid, `images` in file order, as one
/// series: placed slices ordered by position along the first image's normal,
/// then by time, then by echo, the slices at one position and echo ordered
/// by their images' temporal positions, acquisition numbers and instance
/// numbers, then in file order; slices a file does not place, each its own
/// position, ordered by echo, the slices of one echo in order of their
/// images' instance numbers, then in file order.
///
/// # Errors
///
/// Placed slices whose positions and echoes hold unequal counts of slices,
/// so they fill no grid of times; slices no file places whose echoes hold
/// unequal counts; color written plane by plane.
fn ordered(images: &[&Image]) -> Result<Series, String> {
    let first = images[0];
    if first.pixels.planar && first.pixels.samples > 1 {
        return Err("color written plane by plane, which the series reading does not interleave".to_string());
    }
    let slices: Vec<(usize, u32, u32, Option<[f64; 3]>)> =
        images.iter().enumerate().flat_map(|(i, image)| image.slices.iter().map(move |&(frame, tile, place)| (i, frame, tile, place))).collect();
    let normal = first.orientation.map(cross);
    let along: Option<Vec<f64>> = normal.and_then(|n| slices.iter().map(|s| s.3.map(|p| dot(p, n))).collect());
    let mut echo_values: Vec<Option<f64>> = images.iter().map(|image| image.echo).collect();
    echo_values.sort_by(|&a, &c| by_value(a, c));
    echo_values.dedup_by(|a, c| by_value(*a, *c) == std::cmp::Ordering::Equal);
    let echo_of = |s: usize| echo_values.partition_point(|&e| by_value(e, images[slices[s].0].echo) == std::cmp::Ordering::Less);
    let echoes = echo_values.len();
    let (order, positions, times, distinct) = match &along {
        Some(values) => {
            let mut by_place: Vec<usize> = (0..slices.len()).collect();
            by_place.sort_by(|&a, &c| values[a].total_cmp(&values[c]));
            let (mut position_of, mut distinct) = (vec![0usize; slices.len()], Vec::<f64>::new());
            for &s in &by_place {
                if distinct.last().is_none_or(|&last| values[s] - last > PLACE_TOLERANCE) {
                    distinct.push(values[s]);
                }
                position_of[s] = distinct.len() - 1;
            }
            let positions = distinct.len();
            let mut cells: Vec<Vec<usize>> = vec![Vec::new(); positions * echoes];
            for s in 0..slices.len() {
                cells[echo_of(s) * positions + position_of[s]].push(s);
            }
            let (least, most) = cells.iter().fold((usize::MAX, 0), |(least, most), cell| (least.min(cell.len()), most.max(cell.len())));
            if least != most {
                return Err(format!("{} slices at {positions} positions and {echoes} echoes, from {least} to {most} at each, which fill no grid of times", slices.len()));
            }
            let time_of = |s: usize| images[slices[s].0].time;
            for cell in &mut cells {
                cell.sort_by(|&a, &c| {
                    let (x, y) = (time_of(a), time_of(c));
                    by_value(x[0], y[0]).then(by_value(x[1], y[1])).then(by_value(x[2], y[2]))
                });
            }
            let mut order = Vec::with_capacity(slices.len());
            for echo_cells in cells.chunks(positions) {
                for t in 0..most {
                    order.extend(echo_cells.iter().map(|cell| cell[t]));
                }
            }
            (order, positions, most, distinct)
        }
        None => {
            let mut cells: Vec<Vec<usize>> = vec![Vec::new(); echoes];
            for s in 0..slices.len() {
                cells[echo_of(s)].push(s);
            }
            let (least, most) = cells.iter().fold((usize::MAX, 0), |(least, most), cell| (least.min(cell.len()), most.max(cell.len())));
            if least != most {
                return Err(format!("{} slices no file places, at {echoes} echoes, from {least} to {most} at each, which fill no grid of echoes", slices.len()));
            }
            for cell in &mut cells {
                cell.sort_by(|&a, &c| by_value(images[slices[a].0].time[2], images[slices[c].0].time[2]));
            }
            (cells.concat(), most, 1, Vec::new())
        }
    };
    let steps: Vec<f64> = distinct.windows(2).map(|w| w[1] - w[0]).collect();
    let step = match (steps.len(), first.between) {
        (0, Some(between)) => between,
        (0, None) => 0.0,
        (n, _) => {
            let mut sorted = steps.clone();
            sorted.sort_by(f64::total_cmp);
            sorted[n / 2]
        }
    };
    let gaps = if step > 0.0 { steps.iter().map(|&d| ((d / step).round() as usize).saturating_sub(1)).sum() } else { 0 };
    let place_of = |k: usize| slices[order[k]].3;
    // The first time's first echo runs through every position in order, so
    // its first and last slices are the first and the last position's.
    let tilt = match (normal, along.is_some() && positions > 1) {
        (Some(n), true) => match (place_of(0), place_of(positions - 1)) {
            (Some(start), Some(end)) => {
                let line: [f64; 3] = std::array::from_fn(|i| end[i] - start[i]);
                let length = dot(line, line).sqrt();
                if length > 0.0 { (dot(line, n).abs() / length).min(1.0).acos().to_degrees() } else { 0.0 }
            }
            (Some(_) | None, _) => 0.0,
        },
        (Some(_) | None, _) => 0.0,
    };
    Ok(Series {
        uid: first.uid.clone(),
        slices: order.iter().map(|&s| (images[slices[s].0].file, slices[s].1, slices[s].2)).collect(),
        positions,
        times,
        echoes,
        rows: first.rows,
        columns: first.columns,
        mosaic: first.mosaic,
        samples: first.pixels.samples,
        allocated: first.pixels.allocated,
        stored: first.pixels.stored,
        high: first.pixels.high,
        signed: first.pixels.signed,
        photometric: first.pixels.photometric.clone(),
        gaps,
        tilt,
        spacing: first.spacing,
        step,
        orientation: first.orientation,
        position: place_of(0),
        rescale_slope: first.rescale_slope,
        rescale_intercept: first.rescale_intercept,
        transfer_syntax: first.syntax.clone(),
    })
}

/// The series `files` make, the files of one folder in the order their paths
/// sort in: each DICOM file's images read, one for each orientation, echo
/// and pixel spacing an enhanced image's frames have, the images grouped by
/// series instance UID, series number and grid, a slice's rows and columns,
/// the mosaic's count, the samples' form, the orientation and the pixel
/// spacing, and each group ordered as one volume.
#[must_use]
pub fn series(files: &[&[u8]]) -> Folder {
    let (mut images, mut refused): (Vec<Image>, Vec<(usize, String)>) = (Vec::new(), Vec::new());
    for (file, b) in files.iter().enumerate() {
        if !is_dicom(b) {
            continue;
        }
        match images_of(file, b) {
            Ok(parts) => images.extend(parts),
            Err(why) => refused.push((file, why)),
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, image) in images.iter().enumerate() {
        match groups.iter_mut().find(|group| same_grid(&images[group[0]], image)) {
            Some(group) => group.push(i),
            None => groups.push(vec![i]),
        }
    }
    let mut out = Vec::with_capacity(groups.len());
    for group in groups {
        let members: Vec<&Image> = group.iter().map(|&i| &images[i]).collect();
        match ordered(&members) {
            Ok(one) => out.push(one),
            Err(why) => refused.push((members[0].file, format!("the series {:?}: {why}", members[0].uid))),
        }
    }
    refused.sort_by_key(|&(file, _)| file);
    Folder { series: out, refused }
}

/// A number as a field's text shows it: to six places, with no sign on zero.
fn number_text(v: f64) -> String {
    let rounded = (v * 1e6).round() / 1e6;
    if rounded == 0.0 { "0".to_string() } else { format!("{rounded}") }
}

impl Series {
    /// The voxels in one buffer: each slice's rows top first, a row's columns
    /// left first, a voxel's samples side by side, each sample in the bytes
    /// its files allocate it, little-endian, as [`Dicom::frames`] decodes
    /// it; then slice after slice in the series' order, a mosaic tile cut out
    /// of its frame.
    ///
    /// # Errors
    ///
    /// A file that does not read, or whose frames do not decode, as [`read`]
    /// and [`Dicom::frames`] refuse them; a slice whose frame the file does
    /// not hold.
    pub fn voxels(&self, files: &[&[u8]]) -> Result<Vec<u8>, String> {
        let voxel = (self.allocated as usize).div_ceil(8) * self.samples as usize;
        let row = self.columns as usize * voxel;
        let mut last_use = std::collections::HashMap::with_capacity(self.slices.len());
        for (k, &(file, _, _)) in self.slices.iter().enumerate() {
            last_use.insert(file, k);
        }
        let mut decoded: std::collections::HashMap<usize, Vec<Vec<u8>>> = std::collections::HashMap::new();
        let mut out = Vec::with_capacity(row * self.rows as usize * self.slices.len());
        for (k, &(file, frame, tile)) in self.slices.iter().enumerate() {
            let frames = match decoded.entry(file) {
                std::collections::hash_map::Entry::Occupied(held) => held.into_mut(),
                std::collections::hash_map::Entry::Vacant(slot) => {
                    let b = files[file];
                    let d = read(b).map_err(|why| format!("file {file}: {why}"))?;
                    let pixels = d.pixels(b).map_err(|why| format!("file {file}: {why}"))?;
                    slot.insert(d.frames(b, &pixels).map_err(|why| format!("file {file}: {why}"))?)
                }
            };
            let bytes = frames.get(frame as usize).ok_or_else(|| format!("file {file} holds no frame {frame}"))?;
            if self.mosaic == 0 {
                out.extend_from_slice(bytes);
            } else {
                let side = mosaic_side(self.mosaic) as usize;
                let (top, left) = ((tile as usize / side) * self.rows as usize, (tile as usize % side) * row);
                for r in 0..self.rows as usize {
                    let at = (top + r) * row * side + left;
                    out.extend_from_slice(&bytes[at..at + row]);
                }
            }
            if last_use.get(&file) == Some(&k) {
                decoded.remove(&file);
            }
        }
        Ok(out)
    }

    /// What the series says of its volume, as fields: `rows` and `columns`
    /// of a slice, its `slices` along the normal, its `times` and `echoes`,
    /// `mosaic` where its frames are mosaics, its `spacing` between rows,
    /// columns and positions, its `orientation` and `position`, its `gaps`
    /// and `tilt` where it has more than one position, `stored_bits` and
    /// `high_bit`, `rescale_slope` and `rescale_intercept` where its files
    /// write them, and its `transfer_syntax`; a list of numbers is written
    /// between commas.
    #[must_use]
    pub fn fields(&self) -> Vec<crate::detect::Field> {
        use crate::detect::Field;
        let list = |values: &[f64]| values.iter().map(|&v| number_text(v)).collect::<Vec<String>>().join(",");
        let mut out = vec![
            Field::int("rows", self.rows),
            Field::int("columns", self.columns),
            Field::int("slices", self.positions as u64),
            Field::int("times", self.times as u64),
            Field::int("echoes", self.echoes as u64),
        ];
        if self.mosaic > 0 {
            out.push(Field::int("mosaic", self.mosaic));
        }
        if let Some([between_rows, between_columns]) = self.spacing {
            out.push(Field::text("spacing", list(&[between_rows, between_columns, self.step])));
        }
        if let Some(o) = self.orientation {
            out.push(Field::text("orientation", list(&o)));
        }
        if let Some(p) = self.position {
            out.push(Field::text("position", list(&p)));
        }
        if self.positions > 1 {
            out.push(Field::int("gaps", self.gaps as u64));
            out.push(Field::num("tilt", self.tilt, 6));
        }
        out.push(Field::int("stored_bits", self.stored));
        out.push(Field::int("high_bit", self.high));
        if let Some(slope) = self.rescale_slope {
            out.push(Field::num("rescale_slope", slope, 6));
        }
        if let Some(intercept) = self.rescale_intercept {
            out.push(Field::num("rescale_intercept", intercept, 6));
        }
        out.push(Field::text("transfer_syntax", self.transfer_syntax.clone()));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{ITEM, ITEM_END, PIXEL_DATA, SEQUENCE_END, read};

    fn tag_bytes(tag: u32, big: bool) -> Vec<u8> {
        let (group, element) = ((tag >> 16) as u16, (tag & 0xFFFF) as u16);
        if big { [group.to_be_bytes(), element.to_be_bytes()].concat() } else { [group.to_le_bytes(), element.to_le_bytes()].concat() }
    }

    /// An element as written: under an explicit VR where `vr` is given, an
    /// implicit one where it is not; its length field `length`, or its
    /// value's own length where that is `None`.
    fn element(tag: u32, vr: Option<&[u8; 2]>, value: &[u8], big: bool, length: Option<u32>) -> Vec<u8> {
        let mut out = tag_bytes(tag, big);
        let n = length.unwrap_or(u32::try_from(value.len()).expect("a test's value"));
        match vr {
            Some(vr) if matches!(vr, b"OB" | b"OW" | b"SQ" | b"UN") => {
                out.extend_from_slice(vr);
                out.extend_from_slice(&[0, 0]);
                out.extend(if big { n.to_be_bytes() } else { n.to_le_bytes() });
            }
            Some(vr) => {
                out.extend_from_slice(vr);
                let n = u16::try_from(n).expect("a short value");
                out.extend(if big { n.to_be_bytes() } else { n.to_le_bytes() });
            }
            None => out.extend(if big { n.to_be_bytes() } else { n.to_le_bytes() }),
        }
        out.extend_from_slice(value);
        out
    }

    /// An item, an item delimiter or a sequence delimiter, little-endian.
    fn item(tag: u32, length: u32) -> Vec<u8> {
        let mut out = tag_bytes(tag, false);
        out.extend(length.to_le_bytes());
        out
    }

    /// A file of the preamble, `DICM`, a meta group naming `syntax`, and
    /// `body`.
    fn file(syntax: &str, body: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 128];
        b.extend_from_slice(b"DICM");
        let mut uid = syntax.as_bytes().to_vec();
        if !uid.len().is_multiple_of(2) {
            uid.push(0);
        }
        b.extend(element(0x0002_0010, Some(b"UI"), &uid, false, None));
        b.extend_from_slice(body);
        b
    }

    fn us(v: u16, big: bool) -> [u8; 2] {
        if big { v.to_be_bytes() } else { v.to_le_bytes() }
    }

    /// The pixel module of two frames of two rows of three signed 12-bit
    /// samples in 16, and their pixel data, written as the syntax says.
    fn image(explicit: bool, big: bool) -> (Vec<u8>, Vec<u8>) {
        let vr = |v: &'static [u8; 2]| if explicit { Some(v) } else { None };
        let pixels: Vec<u8> = (0..24).collect();
        let mut body = Vec::new();
        body.extend(element(0x0028_0002, vr(b"US"), &us(1, big), big, None));
        body.extend(element(0x0028_0008, vr(b"IS"), b"2 ", big, None));
        body.extend(element(0x0028_0010, vr(b"US"), &us(2, big), big, None));
        body.extend(element(0x0028_0011, vr(b"US"), &us(3, big), big, None));
        body.extend(element(0x0028_0100, vr(b"US"), &us(16, big), big, None));
        body.extend(element(0x0028_0101, vr(b"US"), &us(12, big), big, None));
        body.extend(element(0x0028_0102, vr(b"US"), &us(11, big), big, None));
        body.extend(element(0x0028_0103, vr(b"US"), &us(1, big), big, None));
        body.extend(element(PIXEL_DATA, vr(b"OW"), &pixels, big, None));
        (body, pixels)
    }

    /// Every native syntax reads the same pixel module and pixel data.
    #[test]
    fn every_native_syntax_reads_the_same_pixel_module() {
        for (syntax, explicit, big) in [("1.2.840.10008.1.2", false, false), ("1.2.840.10008.1.2.1", true, false), ("1.2.840.10008.1.2.2", true, true)] {
            let (body, pixels) = image(explicit, big);
            let b = file(syntax, &body);
            let d = read(&b).unwrap_or_else(|why| panic!("{syntax}: {why}"));
            assert_eq!((d.syntax.explicit, d.syntax.big), (explicit, big), "{syntax}");
            let p = d.pixels(&b).unwrap_or_else(|why| panic!("{syntax}: {why}"));
            assert_eq!((p.rows, p.columns, p.frames, p.allocated, p.stored, p.high, p.signed), (2, 3, 2, 16, 12, 11, true), "{syntax}");
            assert_eq!(d.value(&b, p.element), &pixels[..], "{syntax}");
            assert_eq!(p.frame_bytes(), 12, "{syntax}");
        }
    }

    /// A big-endian data set's OW pixel data of a byte a sample reads a
    /// 16-bit word at a time, each word's two bytes swapped, as pydicom reads
    /// it, an odd count of samples among them.
    #[test]
    fn big_endian_ow_bytes_read_a_word_at_a_time() {
        let mut body = Vec::new();
        body.extend(element(0x0028_0002, Some(b"US"), &us(1, true), true, None));
        body.extend(element(0x0028_0010, Some(b"US"), &us(1, true), true, None));
        body.extend(element(0x0028_0011, Some(b"US"), &us(3, true), true, None));
        body.extend(element(0x0028_0100, Some(b"US"), &us(8, true), true, None));
        body.extend(element(0x0028_0101, Some(b"US"), &us(8, true), true, None));
        body.extend(element(0x0028_0102, Some(b"US"), &us(7, true), true, None));
        body.extend(element(PIXEL_DATA, Some(b"OW"), &[2, 1, 0, 3], true, None));
        let b = file("1.2.840.10008.1.2.2", &body);
        let d = read(&b).unwrap_or_else(|why| panic!("{why}"));
        let p = d.pixels(&b).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(d.frames(&b, &p).unwrap_or_else(|why| panic!("{why}")), vec![vec![1, 2, 3]]);
    }

    /// A meta group that names no transfer syntax, as the small corpus file's
    /// does, is read by its data set's first element: explicit VR where the
    /// two bytes after its tag are a VR, implicit VR where they are not.
    #[test]
    fn a_meta_group_with_no_transfer_syntax_reads_by_its_data_set() {
        for explicit in [true, false] {
            let (body, pixels) = image(explicit, false);
            let mut b = vec![0u8; 128];
            b.extend_from_slice(b"DICM");
            b.extend(element(0x0002_0001, Some(b"OB"), &[0, 1], false, None));
            b.extend_from_slice(&body);
            let d = read(&b).unwrap_or_else(|why| panic!("explicit={explicit}: {why}"));
            assert_eq!((d.syntax.explicit, d.syntax.inferred), (explicit, true));
            let p = d.pixels(&b).unwrap_or_else(|why| panic!("explicit={explicit}: {why}"));
            assert_eq!(d.value(&b, p.element), &pixels[..]);
        }
    }

    /// An enhanced image's frames are placed from the per-frame functional
    /// groups, sequences and items of undefined length nested two deep.
    #[test]
    fn an_enhanced_image_places_each_frame_from_its_functional_groups() {
        let (mut body, _) = image(true, false);
        body.extend(element(0x5200_9230, Some(b"SQ"), &[], false, Some(0xFFFF_FFFF)));
        for place in [&b"0\\0\\0 "[..], &b"0\\0\\2.5 "[..]] {
            body.extend(item(ITEM, 0xFFFF_FFFF));
            body.extend(element(0x0020_9113, Some(b"SQ"), &[], false, Some(0xFFFF_FFFF)));
            body.extend(item(ITEM, 0xFFFF_FFFF));
            body.extend(element(0x0020_0032, Some(b"DS"), place, false, None));
            body.extend(item(ITEM_END, 0));
            body.extend(item(SEQUENCE_END, 0));
            body.extend(item(ITEM_END, 0));
        }
        body.extend(item(SEQUENCE_END, 0));
        let b = file("1.2.840.10008.1.2.1", &body);
        let d = read(&b).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(d.read, b.len());
        assert_eq!(d.positions(&b, 2).unwrap_or_else(|why| panic!("{why}")), vec![[0.0, 0.0, 0.0], [0.0, 0.0, 2.5]]);
    }

    /// Encapsulated pixel data keeps its fragments, the basic offset table
    /// first.
    #[test]
    fn encapsulated_pixel_data_keeps_its_fragments() {
        let mut body = Vec::new();
        body.extend(element(0x0028_0010, Some(b"US"), &us(2, false), false, None));
        body.extend(element(0x0028_0011, Some(b"US"), &us(2, false), false, None));
        body.extend(element(PIXEL_DATA, Some(b"OB"), &[], false, Some(0xFFFF_FFFF)));
        body.extend(item(ITEM, 0));
        for _frame in 0..2 {
            body.extend(item(ITEM, 4));
            body.extend_from_slice(b"\xFF\xD8\xFF\xD9");
        }
        body.extend(item(SEQUENCE_END, 0));
        let b = file("1.2.840.10008.1.2.4.50", &body);
        let d = read(&b).unwrap_or_else(|why| panic!("{why}"));
        assert!(d.syntax.encapsulated);
        assert_eq!(d.fragments.len(), 3);
        assert_eq!(&b[d.fragments[2].0..d.fragments[2].1], b"\xFF\xD8\xFF\xD9");
        assert_eq!(d.read, b.len());
    }

    /// A data set holding a sequence of one item with a reference in it, a
    /// private element under its creator, a patient's name and the rows of
    /// an image.
    fn data_set_file() -> Vec<u8> {
        let mut body = Vec::new();
        body.extend(element(0x0008_1140, Some(b"SQ"), &[], false, Some(0xFFFF_FFFF)));
        body.extend(item(ITEM, 0xFFFF_FFFF));
        body.extend(element(0x0008_1155, Some(b"UI"), &text("1.2.3"), false, None));
        body.extend(item(ITEM_END, 0));
        body.extend(item(SEQUENCE_END, 0));
        body.extend(element(0x0009_0010, Some(b"LO"), &text("ACME"), false, None));
        body.extend(element(0x0009_101A, Some(b"LO"), &text("private"), false, None));
        body.extend(element(0x0010_0010, Some(b"PN"), &text("Doe^Jane"), false, None));
        body.extend(element(0x0028_0010, Some(b"US"), &us(2, false), false, None));
        file("1.2.840.10008.1.2.1", &body)
    }

    /// A path's tag step written as its keyword, as eight hex digits or as
    /// `(gggg,eeee)`, in either case, names the same element, a private
    /// tag's two forms among them, and an item is the step of its number.
    #[test]
    fn every_form_of_a_tag_step_reaches_the_same_element() {
        let b = data_set_file();
        let reading = crate::lens::read(&b, &crate::lens::parse("dicom").expect("a lens")).expect("reads");
        let spans = |pattern: &str| -> Vec<(u32, u32)> {
            let p = crate::parse(pattern).unwrap_or_else(|why| panic!("{pattern}: {why:?}"));
            crate::engine::scan_reading(&p, &reading).unwrap_or_else(|why| panic!("{pattern}: {why}")).iter().map(|s| (s.start, s.end)).collect()
        };
        let name = spans(r"\{member}{path=/PatientName}");
        assert_eq!(name.len(), 1);
        for form in [r"\{member}{path=/00100010}", r"\{member}{path=/(0010,0010)}", r"\{member}{name=PatientName}", r"\{member}{type=PN}"] {
            assert_eq!(spans(form), name, "{form}");
        }
        let private = spans(r"\{member}{path=/0009101A}");
        assert_eq!(private.len(), 1);
        for form in [r"\{member}{path=/(0009,101A)}", r"\{member}{path=/(0009,101a)}", r"\{member}{path=/0009101a}", r"\{member}{name=0009101A}"] {
            assert_eq!(spans(form), private, "{form}");
        }
        let reference = spans(r"\{member}{path=/ReferencedImageSequence/0/ReferencedSOPInstanceUID}");
        assert_eq!(reference.len(), 1);
        assert_eq!(spans(r"\{member}{path=/00081140/0/(0008,1155)}"), reference);
        assert_eq!(spans(r"\{object}{path=/ReferencedImageSequence/0}").len(), 1);
        assert_eq!(spans(r"\{array}{path=/(0008,1140)}").len(), 1);
    }

    /// Text of an even length, a space after text of an odd one, as a DICOM
    /// text value is written.
    fn text(s: &str) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        if !v.len().is_multiple_of(2) {
            v.push(b' ');
        }
        v
    }

    /// A one-frame image file of series `uid`: `rows` by `columns` unsigned
    /// 16-bit samples `pixels`, placed at `place` under the axial
    /// orientation with a pixel spacing of 0.5, and `extra` elements
    /// written before its image pixel module.
    fn slice_file(uid: &str, place: [f64; 3], extra: &[Vec<u8>], (rows, columns): (u16, u16), pixels: &[u16]) -> Vec<u8> {
        let mut body = Vec::new();
        for e in extra {
            body.extend_from_slice(e);
        }
        body.extend(element(0x0020_000E, Some(b"UI"), &text(uid), false, None));
        body.extend(element(0x0020_0032, Some(b"DS"), &text(&format!("{}\\{}\\{}", place[0], place[1], place[2])), false, None));
        body.extend(element(0x0020_0037, Some(b"DS"), &text("1\\0\\0\\0\\1\\0"), false, None));
        body.extend(element(0x0028_0010, Some(b"US"), &us(rows, false), false, None));
        body.extend(element(0x0028_0011, Some(b"US"), &us(columns, false), false, None));
        body.extend(element(0x0028_0030, Some(b"DS"), &text("0.5\\0.5"), false, None));
        body.extend(element(0x0028_0100, Some(b"US"), &us(16, false), false, None));
        body.extend(element(0x0028_0101, Some(b"US"), &us(16, false), false, None));
        body.extend(element(0x0028_0102, Some(b"US"), &us(15, false), false, None));
        let samples: Vec<u8> = pixels.iter().flat_map(|v| v.to_le_bytes()).collect();
        body.extend(element(PIXEL_DATA, Some(b"OW"), &samples, false, None));
        file("1.2.840.10008.1.2.1", &body)
    }

    /// An IS element of `value`.
    fn integer(tag: u32, value: u32) -> Vec<u8> {
        element(tag, Some(b"IS"), &text(&value.to_string()), false, None)
    }

    /// The samples of `voxels` read back as unsigned 16-bit numbers.
    fn words(voxels: &[u8]) -> Vec<u16> {
        voxels.as_chunks::<2>().0.iter().map(|w| u16::from_le_bytes(*w)).collect()
    }

    /// A folder's files read as series: each series' slices ordered by
    /// position along the normal fastest, then by time, then by echo,
    /// whatever order the files come in; a second series apart; a file that
    /// is no DICOM file and one that holds no image in none.
    #[test]
    fn a_folders_files_read_as_series_by_position_then_time_then_echo() {
        let mut files: Vec<Vec<u8>> = Vec::new();
        for (p, t, e) in [(2, 1, 2), (0, 2, 1), (1, 1, 1), (2, 2, 1), (0, 1, 2), (1, 2, 2), (0, 1, 1), (2, 1, 1), (1, 1, 2), (0, 2, 2), (1, 2, 1), (2, 2, 2)] {
            let extra = [integer(0x0018_0086, e), integer(0x0020_0100, t)];
            let value = u16::try_from(100 * e + 10 * t + p).expect("a small value");
            files.push(slice_file("1.1", [0.0, 0.0, 2.0 * f64::from(p)], &extra, (2, 3), &[value; 6]));
        }
        files.push(slice_file("2.2", [5.0, 5.0, 5.0], &[], (1, 1), &[7]));
        files.push(b"no DICOM file".to_vec());
        files.push(file("1.2.840.10008.1.2.1", &element(0x0008_0016, Some(b"UI"), &text("1.2.840.10008.1.3.10"), false, None)));
        let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let folder = super::series(&refs);
        assert!(folder.refused.is_empty(), "{:?}", folder.refused);
        assert_eq!(folder.series.len(), 2);
        let s = &folder.series[0];
        assert_eq!((s.positions, s.times, s.echoes, s.rows, s.columns, s.mosaic), (3, 2, 2, 2, 3, 0));
        assert_eq!((s.step, s.gaps, s.tilt, s.position, s.spacing), (2.0, 0, 0.0, Some([0.0, 0.0, 0.0]), Some([0.5, 0.5])));
        let voxels = s.voxels(&refs).unwrap_or_else(|why| panic!("{why}"));
        let mut want = Vec::new();
        for e in 1..=2u16 {
            for t in 1..=2u16 {
                for p in 0..3u16 {
                    want.extend([100 * e + 10 * t + p; 6]);
                }
            }
        }
        assert_eq!(words(&voxels), want);
        let shown: Vec<String> = s.fields().iter().map(crate::detect::Field::shown).collect();
        assert_eq!(
            shown,
            [
                "rows=2",
                "columns=3",
                "slices=3",
                "times=2",
                "echoes=2",
                "spacing=0.5,0.5,2",
                "orientation=1,0,0,0,1,0",
                "position=0,0,0",
                "gaps=0",
                "tilt=0",
                "stored_bits=16",
                "high_bit=15",
                "transfer_syntax=1.2.840.10008.1.2.1",
            ]
        );
        assert_eq!((folder.series[1].uid.as_str(), folder.series[1].slices.as_slice()), ("2.2", &[(12, 0, 0)][..]));
    }

    /// A position the regular spacing has and the files lack is a gap, and
    /// positions that step along a line away from the normal tilt by the
    /// angle between them.
    #[test]
    fn gaps_and_tilt_say_how_the_positions_fall_along_the_normal() {
        fn refs(files: &[Vec<u8>]) -> Vec<&[u8]> {
            files.iter().map(Vec::as_slice).collect()
        }
        let gapped: Vec<Vec<u8>> = [0.0, 2.0, 6.0, 8.0].iter().map(|&z| slice_file("1", [0.0, 0.0, z], &[], (1, 1), &[0])).collect();
        let s = &super::series(&refs(&gapped)).series[0];
        assert_eq!((s.positions, s.step, s.gaps), (4, 2.0, 1));
        let lean = 2.0 * 10f64.to_radians().tan();
        let tilted: Vec<Vec<u8>> = (0..3).map(|k| slice_file("1", [0.0, lean * f64::from(k), 2.0 * f64::from(k)], &[], (1, 1), &[0])).collect();
        let s = &super::series(&refs(&tilted)).series[0];
        assert!((s.tilt - 10.0).abs() < 1e-9, "{}", s.tilt);
        assert_eq!(s.gaps, 0);
    }

    /// Slices whose positions hold unequal counts fill no grid of times, so
    /// their series is refused, with why.
    #[test]
    fn slices_that_fill_no_grid_are_refused() {
        let files: Vec<Vec<u8>> = [(0.0, 1), (0.0, 2), (2.0, 1)].iter().map(|&(z, t)| slice_file("1", [0.0, 0.0, z], &[integer(0x0020_0100, t)], (1, 1), &[0])).collect();
        let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let folder = super::series(&refs);
        assert!(folder.series.is_empty());
        assert_eq!(folder.refused.len(), 1);
        assert!(folder.refused[0].1.contains("fill no grid"), "{:?}", folder.refused);
    }

    /// Files of one series instance UID and one grid that write two series
    /// numbers read as two series.
    #[test]
    fn two_series_numbers_of_one_uid_read_as_two_series() {
        let files: Vec<Vec<u8>> = [(1, 0.0), (2, 0.0), (1, 2.0), (2, 2.0)].iter().map(|&(number, z)| slice_file("1", [0.0, 0.0, z], &[integer(0x0020_0011, number)], (1, 1), &[0])).collect();
        let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let folder = super::series(&refs);
        assert!(folder.refused.is_empty(), "{:?}", folder.refused);
        let slices: Vec<Vec<(usize, u32, u32)>> = folder.series.iter().map(|s| s.slices.clone()).collect();
        assert_eq!(slices, [vec![(0, 0, 0), (2, 0, 0)], vec![(1, 0, 0), (3, 0, 0)]]);
    }

    /// A one-frame image file of series `uid` that places nothing: one
    /// unsigned 16-bit sample `value`, and `extra` elements written before
    /// its image pixel module.
    fn unplaced_file(uid: &str, extra: &[Vec<u8>], value: u16) -> Vec<u8> {
        let mut body = Vec::new();
        for e in extra {
            body.extend_from_slice(e);
        }
        body.extend(element(0x0020_000E, Some(b"UI"), &text(uid), false, None));
        body.extend(element(0x0028_0010, Some(b"US"), &us(1, false), false, None));
        body.extend(element(0x0028_0011, Some(b"US"), &us(1, false), false, None));
        body.extend(element(0x0028_0100, Some(b"US"), &us(16, false), false, None));
        body.extend(element(0x0028_0101, Some(b"US"), &us(16, false), false, None));
        body.extend(element(0x0028_0102, Some(b"US"), &us(15, false), false, None));
        body.extend(element(PIXEL_DATA, Some(b"OW"), &value.to_le_bytes(), false, None));
        file("1.2.840.10008.1.2.1", &body)
    }

    /// Slices no file places are each their own position, their echoes
    /// apart as where slices are placed, the slices of one echo in order of
    /// their instance numbers; echoes of unequal counts of slices fill no
    /// grid, and their series is refused.
    #[test]
    fn slices_no_file_places_read_by_echo_then_instance_number() {
        let files: Vec<Vec<u8>> = [(2, 2), (1, 1), (1, 2), (2, 1)]
            .iter()
            .map(|&(instance, echo)| unplaced_file("1", &[integer(0x0018_0086, echo), integer(0x0020_0013, instance)], u16::try_from(10 * echo + instance).expect("a small value")))
            .collect();
        let refs: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let folder = super::series(&refs);
        assert!(folder.refused.is_empty(), "{:?}", folder.refused);
        let s = &folder.series[0];
        assert_eq!((s.positions, s.times, s.echoes, s.position), (2, 1, 2, None));
        assert_eq!(s.slices, vec![(1, 0, 0), (3, 0, 0), (2, 0, 0), (0, 0, 0)]);
        assert_eq!(words(&s.voxels(&refs).unwrap_or_else(|why| panic!("{why}"))), [11, 12, 21, 22]);
        let unequal = super::series(&refs[1..]);
        assert!(unequal.series.is_empty());
        assert!(unequal.refused.len() == 1 && unequal.refused[0].1.contains("fill no grid of echoes"), "{:?}", unequal.refused);
    }

    /// An enhanced image of series `uid`, each of whose `frames` writes its
    /// place, its orientation, its effective echo time and its pixel spacing
    /// in the per-frame functional groups alone; frame `f` one row of two
    /// unsigned 16-bit samples, `f` and `f` plus ten.
    fn enhanced_file(uid: &str, frames: &[([f64; 3], &str, f64, &str)]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend(element(0x0020_000E, Some(b"UI"), &text(uid), false, None));
        body.extend(integer(0x0028_0008, u32::try_from(frames.len()).expect("a few frames")));
        body.extend(element(0x0028_0010, Some(b"US"), &us(1, false), false, None));
        body.extend(element(0x0028_0011, Some(b"US"), &us(2, false), false, None));
        body.extend(element(0x0028_0100, Some(b"US"), &us(16, false), false, None));
        body.extend(element(0x0028_0101, Some(b"US"), &us(16, false), false, None));
        body.extend(element(0x0028_0102, Some(b"US"), &us(15, false), false, None));
        body.extend(element(0x5200_9230, Some(b"SQ"), &[], false, Some(0xFFFF_FFFF)));
        for &(place, orientation, echo_time, spacing) in frames {
            body.extend(item(ITEM, 0xFFFF_FFFF));
            for (group, tag, vr, value) in [
                (0x0018_9114, 0x0018_9082, b"FD", echo_time.to_le_bytes().to_vec()),
                (0x0020_9113, 0x0020_0032, b"DS", text(&format!("{}\\{}\\{}", place[0], place[1], place[2]))),
                (0x0020_9116, 0x0020_0037, b"DS", text(orientation)),
                (0x0028_9110, 0x0028_0030, b"DS", text(spacing)),
            ] {
                body.extend(element(group, Some(b"SQ"), &[], false, Some(0xFFFF_FFFF)));
                body.extend(item(ITEM, 0xFFFF_FFFF));
                body.extend(element(tag, Some(vr), &value, false, None));
                body.extend(item(ITEM_END, 0));
                body.extend(item(SEQUENCE_END, 0));
            }
            body.extend(item(ITEM_END, 0));
        }
        body.extend(item(SEQUENCE_END, 0));
        let samples: Vec<u8> = (0..frames.len()).map(|f| u16::try_from(f).expect("a few frames")).flat_map(|v| [v, v + 10]).flat_map(u16::to_le_bytes).collect();
        body.extend(element(PIXEL_DATA, Some(b"OW"), &samples, false, None));
        file("1.2.840.10008.1.2.1", &body)
    }

    /// An enhanced image whose frames write their own orientation and echo,
    /// and the data set neither for every frame, reads as an image for each
    /// orientation and echo: the frames of one orientation one series, its
    /// echoes apart, and the frames of another orientation a series of
    /// their own.
    #[test]
    fn an_enhanced_images_frames_read_as_an_image_for_each_orientation_and_echo() {
        let (axial, coronal, half) = ("1\\0\\0\\0\\1\\0", "1\\0\\0\\0\\0\\-1", "0.5\\0.5");
        let frames = [([0.0, 0.0, 2.0], axial, 20.0, half), ([0.0, 0.0, 0.0], axial, 10.0, half), ([0.0, 0.0, 0.0], coronal, 10.0, half), ([0.0, 0.0, 2.0], axial, 10.0, half), ([0.0, 0.0, 0.0], axial, 20.0, half)];
        let b = enhanced_file("1", &frames);
        let folder = super::series(&[&b]);
        assert!(folder.refused.is_empty(), "{:?}", folder.refused);
        assert_eq!(folder.series.len(), 2);
        let s = &folder.series[0];
        assert_eq!((s.positions, s.times, s.echoes, s.step, s.orientation), (2, 1, 2, 2.0, Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0])));
        assert_eq!(s.spacing, Some([0.5, 0.5]));
        assert_eq!(s.slices, vec![(0, 1, 0), (0, 3, 0), (0, 4, 0), (0, 0, 0)]);
        assert_eq!(words(&s.voxels(&[&b]).unwrap_or_else(|why| panic!("{why}"))), [1, 11, 3, 13, 4, 14, 0, 10]);
        let c = &folder.series[1];
        assert_eq!((c.positions, c.echoes, c.slices.as_slice(), c.orientation), (1, 1, &[(0, 2, 0)][..], Some([1.0, 0.0, 0.0, 0.0, 0.0, -1.0])));
    }

    /// An enhanced image's frames that write their pixel spacing in their
    /// own functional groups alone are one image where every frame's
    /// spacing agrees, the series carrying it, and an image for each spacing
    /// where they differ, each a series of its own grid.
    #[test]
    fn an_enhanced_images_frames_read_their_own_pixel_spacing() {
        let axial = "1\\0\\0\\0\\1\\0";
        let agreeing = enhanced_file("1", &[([0.0, 0.0, 0.0], axial, 10.0, "0.5\\0.5"), ([0.0, 0.0, 2.0], axial, 10.0, "0.5\\0.5")]);
        let folder = super::series(&[&agreeing]);
        assert!(folder.refused.is_empty(), "{:?}", folder.refused);
        assert_eq!(folder.series.len(), 1);
        assert_eq!((folder.series[0].positions, folder.series[0].spacing), (2, Some([0.5, 0.5])));
        let shown: Vec<String> = folder.series[0].fields().iter().map(crate::detect::Field::shown).collect();
        assert!(shown.contains(&"spacing=0.5,0.5,2".to_string()), "{shown:?}");
        let two = enhanced_file("1", &[([0.0, 0.0, 0.0], axial, 10.0, "0.5\\0.5"), ([0.0, 0.0, 0.0], axial, 10.0, "1\\1"), ([0.0, 0.0, 2.0], axial, 10.0, "0.5\\0.5"), ([0.0, 0.0, 2.0], axial, 10.0, "1\\1")]);
        let folder = super::series(&[&two]);
        assert!(folder.refused.is_empty(), "{:?}", folder.refused);
        assert_eq!(folder.series.len(), 2);
        assert_eq!((folder.series[0].spacing, folder.series[0].slices.as_slice()), (Some([0.5, 0.5]), &[(0, 0, 0), (0, 2, 0)][..]));
        assert_eq!((folder.series[1].spacing, folder.series[1].slices.as_slice()), (Some([1.0, 1.0]), &[(0, 1, 0), (0, 3, 0)][..]));
    }

    /// A Siemens CSA header of the SV10 form holding `tags`, each its name
    /// and its items' text.
    fn csa(tags: &[(&str, &[&str])]) -> Vec<u8> {
        let mut out = b"SV10\x04\x03\x02\x01".to_vec();
        out.extend(u32::try_from(tags.len()).expect("a few tags").to_le_bytes());
        out.extend(77u32.to_le_bytes());
        for (name, items) in tags {
            let mut field = name.as_bytes().to_vec();
            field.resize(64, 0);
            out.extend(field);
            // The tag's VM, VR, SyngoDT, count of items and check word.
            let count = i32::try_from(items.len()).expect("a few items");
            out.extend(count.to_le_bytes());
            out.extend_from_slice(b"FD\0\0");
            out.extend(0i32.to_le_bytes());
            out.extend(count.to_le_bytes());
            out.extend(77i32.to_le_bytes());
            for item in *items {
                let mut value = item.as_bytes().to_vec();
                value.push(0);
                let length = i32::try_from(value.len()).expect("a short item");
                for word in [length, length, 77, length] {
                    out.extend(word.to_le_bytes());
                }
                value.resize(value.len().next_multiple_of(4), 0);
                out.extend(value);
            }
        }
        out
    }

    /// A mosaic of three tiles two rows by three columns, laid two tiles a
    /// side in four rows by six columns, each pixel 100 times its tile plus
    /// ten times its row plus its column, the fourth tile blank; a CSA
    /// header with `normal` as its SliceNormalVector where it is given.
    fn mosaic_file(normal: Option<&[&str]>) -> Vec<u8> {
        let mut pixels = Vec::new();
        for row in 0..4u16 {
            for column in 0..6u16 {
                pixels.push(100 * ((row / 2) * 2 + column / 3) + 10 * (row % 2) + column % 3);
            }
        }
        let mut extra = vec![
            element(0x0008_0008, Some(b"CS"), &text("ORIGINAL\\PRIMARY\\M\\MOSAIC"), false, None),
            element(0x0018_0088, Some(b"DS"), &text("2"), false, None),
            element(0x0019_0010, Some(b"LO"), &text("SIEMENS MR HEADER"), false, None),
            element(0x0019_100A, Some(b"US"), &us(3, false), false, None),
        ];
        if let Some(items) = normal {
            extra.push(element(0x0029_0010, Some(b"LO"), &text("SIEMENS CSA HEADER"), false, None));
            extra.push(element(0x0029_1010, Some(b"OB"), &csa(&[("NumberOfImagesInMosaic", &["3"]), ("SliceNormalVector", items)]), false, None));
        }
        slice_file("1", [-10.0, -10.0, 0.0], &extra, (4, 6), &pixels)
    }

    /// A Siemens mosaic unpacks to its tiles, the first placed at the
    /// mosaic's written position moved to its corner and each next one on
    /// along the slice normal by the spacing between slices, as nibabel's
    /// MosaicWrapper places them, the normal turned to the side the CSA
    /// header's SliceNormalVector points to.
    #[test]
    fn a_mosaic_unpacks_to_its_tiles_placed_as_nibabel_places_them() {
        let b = mosaic_file(None);
        let s = &super::series(&[&b]).series[0];
        assert_eq!((s.mosaic, s.positions, s.rows, s.columns, s.step), (3, 3, 2, 3, 2.0));
        // A row down and a column and a half across, each 0.5 apart.
        assert_eq!(s.position, Some([-9.25, -9.5, 0.0]));
        assert_eq!(s.slices, vec![(0, 0, 0), (0, 0, 1), (0, 0, 2)]);
        let want: Vec<u16> = (0..3u16).flat_map(|k| (0..2u16).flat_map(move |r| (0..3u16).map(move |c| 100 * k + 10 * r + c))).collect();
        assert_eq!(words(&s.voxels(&[&b]).unwrap_or_else(|why| panic!("{why}"))), want);
        let down = mosaic_file(Some(&["0.0", "0.0", "-1.0"]));
        let s = &super::series(&[&down]).series[0];
        assert_eq!(s.slices, vec![(0, 0, 2), (0, 0, 1), (0, 0, 0)], "tiles stacked down the normal read bottom first");
        assert_eq!(s.position, Some([-9.25, -9.5, -4.0]));
        let level = mosaic_file(Some(&["0.0", "0.0", "1.0"]));
        assert_eq!(super::series(&[&level]).series[0].slices, vec![(0, 0, 0), (0, 0, 1), (0, 0, 2)]);
    }
}

/// The DICOM reader held to tools/dicom_oracle.py's dumps of the corpus's
/// DICOM files, which pydicom wrote.
#[cfg(test)]
mod corpus_tests {
    use std::path::{Path, PathBuf};

    use super::{Dicom, Fault, Folder, is_dicom, read, read_dicom, series};
    use crate::oracle::{corpus_dir, sha256_hex, source_dir};

    /// The corpus sources the oracle dumps the DICOM files of, each with the
    /// folder under it they are in.
    const SOURCES: [(&str, &str); 9] = [
        ("file-type", "fixture"),
        ("small", ""),
        ("pydicom", "src/pydicom/data/test_files"),
        ("pydicom-data", "data_store/data"),
        ("dcm-qa-nih", "In"),
        ("dcm-qa-ts", "In"),
        ("dcm-qa-12bit", "In"),
        ("dcm-qa-jpg", "In"),
        ("dcm-qa-me", "In"),
    ];

    /// Whether `fault` is a file cut short: the read stops at an element, an
    /// item or a header the file ends inside, having read the whole elements
    /// before it.
    fn cut_short(fault: &Fault, length: usize) -> bool {
        (132..length).contains(&fault.reached) && (fault.why.contains("past the file") || fault.why.contains("the file ends"))
    }

    /// Every file under `dir`, its subdirectories walked, in sorted order.
    fn files_under(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(next) = pending.pop() {
            for entry in std::fs::read_dir(&next).unwrap_or_else(|why| panic!("{}: {why}", next.display())) {
                let path = entry.unwrap_or_else(|why| panic!("{}: {why}", next.display())).path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    out.push(path);
                }
            }
        }
        out.sort();
        out
    }

    /// The values of a multi-valued element as pydicom writes them, between
    /// backslashes, each read as a number.
    fn numbers(text: &str) -> Result<Vec<f64>, String> {
        text.split('\\').map(|part| part.trim().parse::<f64>().map_err(|why| format!("{text:?}: {why}"))).collect()
    }

    /// The differences between TREX's image pixel module and pydicom's
    /// `image` line, whose fields are `name=value`; a field pydicom writes
    /// empty, an element the file leaves out, is not compared.
    fn image_differences(d: &Dicom, b: &[u8], fields: &[&str]) -> Vec<String> {
        let p = match d.pixels(b) {
            Ok(p) => p,
            Err(why) => return vec![format!("TREX reads no pixel module where pydicom reads one: {why}")],
        };
        let got = [
            ("rows", p.rows.to_string()),
            ("columns", p.columns.to_string()),
            ("frames", p.frames.to_string()),
            ("samples", p.samples.to_string()),
            ("allocated", p.allocated.to_string()),
            ("stored", p.stored.to_string()),
            ("high", p.high.to_string()),
            ("signed", u8::from(p.signed).to_string()),
            ("photometric", p.photometric.clone()),
            ("planar", u8::from(p.planar).to_string()),
        ];
        let mut out = Vec::new();
        for field in fields {
            let (name, want) = field.split_once('=').unwrap_or((*field, ""));
            if want.is_empty() {
                continue;
            }
            match got.iter().find(|(n, _)| *n == name) {
                Some((_, value)) if value == want => {}
                Some((_, value)) => out.push(format!("{name} {value} where pydicom reads {want}")),
                None => out.push(format!("pydicom writes {name}, which TREX has no value for")),
            }
        }
        out
    }

    /// The differences between TREX's reading `d` of `b` and pydicom's dump
    /// of it, none where they agree.
    fn differences(d: &Dicom, b: &[u8], dump: &str) -> Vec<String> {
        let (mut out, mut written, mut computed) = (Vec::new(), Vec::new(), Vec::new());
        let (mut orientation, mut spacing) = (None, None);
        for line in dump.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[..] {
                ["file", syntax] => {
                    let uid = syntax.trim_start_matches("syntax=");
                    if uid.is_empty() && !d.syntax.inferred {
                        out.push(format!("pydicom finds no transfer syntax in the meta group; TREX reads {}", d.syntax.uid));
                    } else if !uid.is_empty() && d.syntax.uid != uid {
                        out.push(format!("the transfer syntax {} where pydicom reads {uid}", d.syntax.uid));
                    }
                }
                ["image", ..] => out.extend(image_differences(d, b, &fields[1..])),
                ["position", _, place] => match numbers(place) {
                    Ok(values) => written.push(values),
                    Err(why) => out.push(format!("pydicom writes a position that is no number: {why}")),
                },
                ["computed", _, x, y, z] => match numbers(&format!("{x}\\{y}\\{z}")) {
                    Ok(values) => computed.push(values),
                    Err(why) => out.push(format!("the oracle computes a position that is no number: {why}")),
                },
                ["orientation", values] => orientation = Some(numbers(values)),
                ["spacing", values] => spacing = Some(numbers(values)),
                ["stored", sha, bytes] => match d.pixels(b) {
                    Ok(p) => {
                        let value = d.value(b, p.element);
                        if value.len().to_string() != bytes || sha256_hex(value) != sha {
                            out.push(format!("pixel data of {} bytes, SHA-256 {}, where pydicom reads {bytes} bytes, {sha}", value.len(), sha256_hex(value)));
                        }
                    }
                    Err(why) => out.push(format!("pixel data: TREX reads no pixel module: {why}")),
                },
                ["values", sha, _dtype, _shape] => out.extend(values_differences(d, b, sha)),
                ["error", "no image pixel module"] => match d.pixels(b) {
                    Ok(p) => out.push(format!("TREX reads a pixel module of {} by {} where pydicom reads none", p.rows, p.columns)),
                    Err(why) => {
                        if !why.contains("Rows") && !why.contains("pixel data") {
                            out.push(format!("TREX refuses the pixel module for another reason than pydicom: {why}"));
                        }
                    }
                },
                _ => {}
            }
        }
        if !written.is_empty() || !computed.is_empty() {
            let want = if computed.is_empty() { written } else { computed };
            match d.pixels(b) {
                Ok(p) => match d.positions(b, p.frames) {
                    Ok(got) => {
                        let got: Vec<Vec<f64>> = got.iter().map(|place| place.to_vec()).collect();
                        if got != want {
                            out.push(format!("the positions {got:?} where pydicom reads {want:?}"));
                        }
                    }
                    Err(why) => out.push(format!("TREX reads no positions: {why}")),
                },
                Err(why) => out.push(format!("positions: TREX reads no pixel module: {why}")),
            }
        }
        match (orientation, d.orientation(b)) {
            (Some(Ok(want)), Ok(Some(got))) if got.to_vec() == want => {}
            (None, Ok(None)) => {}
            (want, got) => out.push(format!("the orientation {got:?} where pydicom reads {want:?}")),
        }
        match (spacing, d.spacing(b)) {
            (Some(Ok(want)), Ok(Some(got))) if got.to_vec() == want => {}
            (None, Ok(None)) => {}
            (want, got) => out.push(format!("the spacing {got:?} where pydicom reads {want:?}")),
        }
        out
    }

    /// The JPEG transfer syntaxes, whose frames the oracle decodes with
    /// imagecodecs.
    const JPEG_SYNTAXES: [&str; 6] = ["1.2.840.10008.1.2.4.50", "1.2.840.10008.1.2.4.51", "1.2.840.10008.1.2.4.57", "1.2.840.10008.1.2.4.70", "1.2.840.10008.1.2.4.80", "1.2.840.10008.1.2.4.81"];

    /// Each sample of `words`, each in the `allocated` bits of a word
    /// little-endian, as pydicom's pixel array holds it: an integer's
    /// `stored` bits under its `high` bit, a signed one's sign carried up,
    /// in the bytes of its word; a float, or an integer every bit of whose
    /// word is stored, as it is.
    fn as_values(words: &[u8], (allocated, stored, high, signed): (u32, u32, u32, bool), float: bool) -> Vec<u8> {
        if float || (stored >= allocated && high + 1 == allocated) || stored == 0 {
            return words.to_vec();
        }
        let width = (allocated as usize).div_ceil(8);
        let shift = (high + 1).saturating_sub(stored);
        let mask = (1u64 << stored) - 1;
        words
            .chunks_exact(width)
            .flat_map(|w| {
                let mut word = [0u8; 8];
                word[..width].copy_from_slice(w);
                let raw = (u64::from_le_bytes(word) >> shift) & mask;
                let value = if signed && (raw >> (stored - 1)) & 1 == 1 { raw as i64 - (1i64 << stored) } else { raw as i64 };
                value.to_le_bytes()[..width].to_vec()
            })
            .collect()
    }

    /// The difference between TREX's decoded frames of `b` and the pixel
    /// array whose SHA-256 the oracle writes, none where they agree or where
    /// pydicom makes the array in a way this reading does not: bits packed
    /// eight to a byte, which it unpacks to a byte each; YBR color of native
    /// or RLE frames, which it turns to RGB; native color written plane by
    /// plane, which it interleaves.
    fn values_differences(d: &Dicom, b: &[u8], sha: &str) -> Vec<String> {
        let p = match d.pixels(b) {
            Ok(p) => p,
            Err(why) => return vec![format!("pixel values: TREX reads no pixel module: {why}")],
        };
        let jpeg = JPEG_SYNTAXES.contains(&d.syntax.uid.as_str());
        if p.allocated == 1 || (!jpeg && p.photometric.starts_with("YBR")) || (p.planar && p.samples > 1 && !d.syntax.encapsulated) {
            return Vec::new();
        }
        let float = matches!(p.tag, super::FLOAT_PIXEL_DATA | super::DOUBLE_PIXEL_DATA);
        match d.frames(b, &p) {
            Ok(frames) => {
                let got = sha256_hex(&as_values(&frames.concat(), (p.allocated, p.stored, p.high, p.signed), float));
                if got == sha { Vec::new() } else { vec![format!("decoded frames whose values' SHA-256 is {got} where the oracle's is {sha}")] }
            }
            Err(why) => vec![format!("TREX decodes no frames where the oracle does: {why}")],
        }
    }

    /// TREX's reading of a file pydicom refuses: it reads it, or refuses it
    /// with why, and never panics; where it reads a pixel module, it reads
    /// the positions too or says why not.
    fn read_without_panic(b: &[u8]) -> Result<(), String> {
        let d = read(b).map_err(|why| why.to_string())?;
        let p = d.pixels(b)?;
        d.positions(b, p.frames)?;
        Ok(())
    }

    /// Every DICOM file of the corpus reads as pydicom reads it, wherever
    /// pydicom reads it (tools/dicom_oracle.py): the transfer syntax, or for
    /// a meta group that names none a syntax read from the data set; the
    /// image pixel module; each frame's position, the orientation and the
    /// spacing as written; a dose grid's frame positions as numpy computes
    /// them; and native pixel data, by its length and SHA-256. A file cut
    /// short, which pydicom reads as far as it goes, TREX refuses, its read
    /// reaching the end of the last whole element before the cut. A file
    /// pydicom refuses is read without a panic.
    #[test]
    fn every_corpus_dicom_reads_as_pydicom_says() {
        let (mut compared, mut refused, mut cut, mut failures) = (0usize, Vec::new(), Vec::new(), Vec::new());
        for (source, under) in SOURCES {
            let base = source_dir(source);
            for file in files_under(&base.join(under)) {
                let bytes = std::fs::read(&file).unwrap_or_else(|why| panic!("{}: {why}", file.display()));
                if !is_dicom(&bytes) {
                    continue;
                }
                let relative = file.strip_prefix(&base).expect("a file under its source").to_string_lossy().replace('\\', "/");
                let dump_path = corpus_dir().join("oracle").join(source).join(format!("{}.dicom", relative.replace('/', "__")));
                let dump = std::fs::read_to_string(&dump_path).unwrap_or_else(|why| panic!("{}: {why}; run tools/dicom_oracle.py", dump_path.display()));
                if dump.starts_with("error\t") {
                    refused.push(format!("{source}/{relative}: {}", read_without_panic(&bytes).map_or_else(|why| why, |()| "TREX reads it".to_string())));
                    continue;
                }
                compared += 1;
                match read_dicom(&bytes) {
                    Ok(d) => {
                        for difference in differences(&d, &bytes, &dump) {
                            failures.push(format!("{source}/{relative}: {difference}"));
                        }
                    }
                    Err(fault) if cut_short(&fault, bytes.len()) => cut.push(format!("{source}/{relative}: {} (read to byte {} of {})", fault.why, fault.reached, bytes.len())),
                    Err(fault) => failures.push(format!("{source}/{relative}: TREX refuses what pydicom reads: {}", fault.why)),
                }
            }
        }
        assert!(compared > 900, "{compared} DICOM files compared; run tools/dicom_oracle.py to write the dumps");
        assert!(refused.len() < 10, "pydicom refuses {} files:\n{}", refused.len(), refused.join("\n"));
        assert!(cut.len() < 10, "{} files cut short:\n{}", cut.len(), cut.join("\n"));
        assert!(failures.is_empty(), "{} differences over {compared} files:\n{}", failures.len(), failures.join("\n"));
    }

    /// Three numbers written between backslashes, as the oracle writes a
    /// place, each within a millionth of `got`'s; both absent where the
    /// oracle writes none.
    fn same_place(got: Option<[f64; 3]>, want: &str) -> bool {
        match (got, want.is_empty()) {
            (None, true) => true,
            (Some(place), false) => numbers(want).is_ok_and(|values| values.len() == 3 && values.iter().zip(place).all(|(w, g)| (w - g).abs() < 1e-6)),
            (Some(_), true) | (None, false) => false,
        }
    }

    /// The oracle's series of a folder, as series.txt writes them: each
    /// series' fields by name, and its slices in order, each its file's path,
    /// its frame and its tile.
    type OracleSeries<'a> = Vec<(Vec<(&'a str, &'a str)>, Vec<(String, u32, u32)>)>;

    /// The differences between TREX's series of a folder, `named` its files
    /// by their paths, and the oracle's series.txt of it, `dump`: the
    /// series in the order their first files come, each by its header's
    /// fields and its slices in order; the series each refuses.
    fn series_differences(folder: &Folder, named: &[(String, Vec<u8>)], dump: &str) -> Vec<String> {
        let mut out = Vec::new();
        let (mut want, mut refused): (OracleSeries<'_>, Vec<&str>) = (Vec::new(), Vec::new());
        for line in dump.lines() {
            let cells: Vec<&str> = line.split('\t').collect();
            match cells[..] {
                ["series", ..] => want.push((cells[1..].iter().filter_map(|cell| cell.split_once('=')).collect(), Vec::new())),
                ["slice", path, frame, tile] => {
                    let frame = frame.parse::<u32>().unwrap_or_else(|why| panic!("{line:?}: {why}"));
                    let tile = tile.parse::<u32>().unwrap_or_else(|why| panic!("{line:?}: {why}"));
                    match want.last_mut() {
                        Some((_, slices)) => slices.push((path.to_string(), frame, tile)),
                        None => panic!("a slice before any series: {line:?}"),
                    }
                }
                ["refused", path, _] => refused.push(path),
                _ => {}
            }
        }
        if folder.series.len() != want.len() {
            out.push(format!("{} series where the oracle reads {}", folder.series.len(), want.len()));
        }
        for (got, (fields, slices)) in folder.series.iter().zip(&want) {
            let field = |name: &str| match fields.iter().find(|(n, _)| *n == name) {
                Some(&(_, value)) => value,
                None => panic!("the oracle's series line has no {name}"),
            };
            let number = |name: &str| field(name).parse::<f64>().unwrap_or_else(|why| panic!("the oracle's {name}: {why}"));
            let counts = (got.positions.to_string(), got.times.to_string(), got.echoes.to_string(), got.rows.to_string(), got.columns.to_string(), got.mosaic.to_string(), got.gaps.to_string());
            let wanted = (field("slices"), field("times"), field("echoes"), field("rows"), field("columns"), field("mosaic"), field("gaps"));
            let as_text = (counts.0.as_str(), counts.1.as_str(), counts.2.as_str(), counts.3.as_str(), counts.4.as_str(), counts.5.as_str(), counts.6.as_str());
            if got.uid != field("uid") || as_text != wanted {
                out.push(format!("series {} of slices, times, echoes, rows, columns, mosaic and gaps {as_text:?} where the oracle reads {} of {wanted:?}", got.uid, field("uid")));
            }
            if (got.step - number("step")).abs() > 1e-6 || (got.tilt - number("tilt")).abs() > 1e-6 || !same_place(got.position, field("position")) {
                out.push(format!("series {}: step {}, tilt {} and position {:?} where the oracle reads {}, {} and {}", got.uid, got.step, got.tilt, got.position, field("step"), field("tilt"), field("position")));
            }
            let order: Vec<(String, u32, u32)> = got.slices.iter().map(|&(file, frame, tile)| (named[file].0.clone(), frame, tile)).collect();
            if &order != slices {
                let at = order.iter().zip(slices).position(|(g, w)| g != w);
                out.push(format!("series {}: {} slices where the oracle reads {}, the first apart at {at:?}", got.uid, order.len(), slices.len()));
            }
        }
        for (file, why) in &folder.refused {
            let (path, bytes) = (named[*file].0.as_str(), named[*file].1.as_slice());
            // A file cut short, which pydicom reads as far as it goes and TREX
            // refuses, is passed over, as the per-file test passes over it.
            let cut = matches!(read_dicom(bytes), Err(fault) if cut_short(&fault, bytes.len()));
            if !why.starts_with("the series ") {
                if !cut {
                    out.push(format!("TREX refuses {path}, which the oracle reads: {why}"));
                }
            } else if !refused.contains(&path) {
                out.push(format!("TREX refuses the series of {path}, which the oracle reads: {why}"));
            }
        }
        for path in refused {
            if !folder.refused.iter().any(|(file, _)| named[*file].0 == path) {
                out.push(format!("the oracle refuses the series of {path}, which TREX reads"));
            }
        }
        out
    }

    /// Each DICOM source's files read as one folder of series, held to
    /// tools/dicom_oracle.py's series.txt, which pydicom and nibabel wrote:
    /// each series, with its counts of positions, times and echoes, its grid
    /// and mosaic, its step, gaps, tilt and first position, and its slices in
    /// order; each series the oracle refuses, refused; and each Siemens
    /// mosaic file read as a series of its own, its tiles unpacked to the
    /// values nibabel's MosaicWrapper unpacks, by their SHA-256, the first
    /// placed where it places it. The files the oracle dumps but cannot read,
    /// an image whose pixel data is shorter than its frames among them, are
    /// left out of both readings, and a file cut short, which TREX refuses,
    /// is passed over, as the per-file test passes over it.
    #[test]
    fn every_corpus_folder_reads_as_the_oracles_series() {
        let (mut compared, mut mosaics, mut failures) = (0usize, 0usize, Vec::new());
        for (source, under) in SOURCES {
            let base = source_dir(source);
            let oracle = corpus_dir().join("oracle").join(source);
            let dump_path = oracle.join("series.txt");
            let dump = std::fs::read_to_string(&dump_path).unwrap_or_else(|why| panic!("{}: {why}; run tools/dicom_oracle.py", dump_path.display()));
            let skipped: Vec<&str> = dump.lines().filter_map(|line| line.strip_prefix("skipped\t")).filter_map(|rest| rest.split_once('\t')).map(|(path, _)| path).collect();
            let mut named: Vec<(String, Vec<u8>)> = Vec::new();
            for file in files_under(&base.join(under)) {
                let relative = file.strip_prefix(&base).expect("a file under its source").to_string_lossy().replace('\\', "/");
                // The files the oracle dumped, which are the ones its globs name.
                if skipped.contains(&relative.as_str()) || !oracle.join(format!("{}.dicom", relative.replace('/', "__"))).is_file() {
                    continue;
                }
                named.push((relative, std::fs::read(&file).unwrap_or_else(|why| panic!("{}: {why}", file.display()))));
            }
            named.sort_by(|a, c| a.0.cmp(&c.0));
            let files: Vec<&[u8]> = named.iter().map(|(_, b)| b.as_slice()).collect();
            let folder = series(&files);
            compared += folder.series.len();
            failures.extend(series_differences(&folder, &named, &dump).into_iter().map(|difference| format!("{source}: {difference}")));
            for line in dump.lines().filter(|line| line.starts_with("mosaic\t")) {
                let cells: Vec<&str> = line.split('\t').collect();
                let [_, path, values, position, _normal] = cells[..] else { panic!("a mosaic line of five cells, not {line:?}") };
                let Some((_, b)) = named.iter().find(|(name, _)| name == path) else { panic!("the oracle's mosaic {path} is no file the test read") };
                mosaics += 1;
                let one = series(&[b.as_slice()]);
                let Some(s) = one.series.first() else {
                    failures.push(format!("{source}/{path}: TREX reads no mosaic: {:?}", one.refused));
                    continue;
                };
                // A mosaic whose frame the oracle decodes no values of, a JPEG
                // 2000 one, is held to its places alone.
                if let Some(want) = values.strip_prefix("values=") {
                    match s.voxels(&[b.as_slice()]) {
                        Ok(voxels) => {
                            let got = sha256_hex(&as_values(&voxels, (s.allocated, s.stored, s.high, s.signed), false));
                            if got != want {
                                failures.push(format!("{source}/{path}: tiles whose values' SHA-256 is {got} where nibabel's is {want}"));
                            }
                        }
                        Err(why) => failures.push(format!("{source}/{path}: TREX unpacks no tiles: {why}")),
                    }
                }
                if !same_place(s.position, position.trim_start_matches("position=")) {
                    failures.push(format!("{source}/{path}: the first tile at {:?} where nibabel places it at {position}", s.position));
                }
            }
        }
        assert!(compared >= 20, "{compared} series compared; run tools/dicom_oracle.py to write series.txt");
        assert!(mosaics >= 10, "{mosaics} mosaics compared");
        assert!(failures.is_empty(), "{} differences over {compared} series and {mosaics} mosaics:\n{}", failures.len(), failures.join("\n"));
    }

    /// The dcm_qa sets whose Ref/ folder holds the NIfTI and JSON sidecars
    /// dcm2niix wrote from their In/ folder, each with whether its batch.sh
    /// ran dcm2niix over In/ a subfolder at a time.
    const NIFTI_SETS: [(&str, bool); 5] = [("dcm-qa-nih", false), ("dcm-qa-ts", false), ("dcm-qa-12bit", false), ("dcm-qa-jpg", true), ("dcm-qa-me", false)];

    /// The transfer syntaxes of JPEG's lossy processes, the baseline and the
    /// extended.
    const LOSSY_JPEG: [&str; 2] = ["1.2.840.10008.1.2.4.50", "1.2.840.10008.1.2.4.51"];

    /// The folder dcm2niix read a set's file `relative` from: its subfolder
    /// of In/ where dcm2niix read In/ a subfolder at a time, else In/ whole.
    fn folder_of(relative: &str, per_folder: bool) -> String {
        if per_folder { relative.split('/').nth(1).expect("a file under a subfolder of In/").to_string() } else { String::new() }
    }

    /// Every NIfTI dcm2niix wrote from a dcm_qa set's In/ folder, which the
    /// set's Ref/ folder holds, holds the series TREX reads its files as,
    /// laid out as tools/dicom_oracle.py's nifti.txt lays it out: the series
    /// of the NIfTI's first file, read from the folder dcm2niix read, the
    /// NIfTI of the k-th echo number its k-th echo; its times, positions,
    /// rows, columns and samples; its first voxel's place, within
    /// PLACE_TOLERANCE; and its values, by their SHA-256, each sample in the
    /// type and bytes TREX's decoded samples are read as.
    ///
    /// Thirty-two NIfTI hold their series voxel for voxel. Six are of lossy
    /// JPEG frames, which dcm2niix's decoder rounds apart from TREX's, whose
    /// values the oracle's libjpeg-turbo decodes the same, voxel for voxel;
    /// they hold the series by shape and place. In dcm-qa-jpg the field maps
    /// of the baseline process differ from TREX's values in 1,896 and 1,798
    /// of their 135,168 values, echoes 1 and 2, those of the extended
    /// process in 5,839 and 5,645, each by 1 at most, and the color FA maps
    /// of the baseline and of the extended process in 213,136 of 606,528
    /// each, by 20 at most. One NIfTI, of dcm-qa-ts, is of JPEG 2000 frames,
    /// which TREX keeps as their fragments and the oracle's venv decodes
    /// none of; it holds the series by shape and place.
    #[test]
    fn every_dcm2niix_nifti_holds_its_series() {
        let (mut by_values, mut lossy, mut by_shape, mut failures) = (0usize, 0usize, 0usize, Vec::new());
        for (source, per_folder) in NIFTI_SETS {
            let base = source_dir(source);
            assert!(base.join("Ref").is_dir(), "{} holds no Ref/ folder: run python tools/fetch_corpus.py --force --only {source}, then python tools/dicom_oracle.py", base.display());
            let dump_path = corpus_dir().join("oracle").join(source).join("nifti.txt");
            let dump = std::fs::read_to_string(&dump_path).unwrap_or_else(|why| panic!("{}: {why}; run tools/dicom_oracle.py", dump_path.display()));
            let mut folders: std::collections::BTreeMap<String, Vec<(String, Vec<u8>)>> = std::collections::BTreeMap::new();
            for file in files_under(&base.join("In")) {
                let bytes = std::fs::read(&file).unwrap_or_else(|why| panic!("{}: {why}", file.display()));
                if !is_dicom(&bytes) {
                    continue;
                }
                let relative = file.strip_prefix(&base).expect("a file under its source").to_string_lossy().replace('\\', "/");
                folders.entry(folder_of(&relative, per_folder)).or_default().push((relative, bytes));
            }
            let readings: std::collections::BTreeMap<&str, Folder> = folders
                .iter()
                .map(|(name, named)| (name.as_str(), series(&named.iter().map(|(_, b)| b.as_slice()).collect::<Vec<&[u8]>>())))
                .collect();
            // Each NIfTI's cells by name, the NIfTIs of one series together.
            let mut of_series: std::collections::BTreeMap<String, Vec<std::collections::HashMap<&str, &str>>> = std::collections::BTreeMap::new();
            for line in dump.lines() {
                let mut cells: std::collections::HashMap<&str, &str> = line.split('\t').skip(2).filter_map(|cell| cell.split_once('=')).collect();
                let name = line.split('\t').nth(1).unwrap_or_else(|| panic!("a nifti line names its NIfTI: {line:?}"));
                cells.insert("name", name);
                match cells.get("first") {
                    Some(first) => of_series.entry((*first).to_string()).or_default().push(cells),
                    None => failures.push(format!("{source}/{name}: the oracle matches no series: {:?}", cells.get("unmatched"))),
                }
            }
            for (first, mut niftis) in of_series {
                let echo = |cells: &std::collections::HashMap<&str, &str>| match cells.get("echo") {
                    Some(&"") | None => None,
                    Some(text) => Some(text.parse::<f64>().unwrap_or_else(|why| panic!("{source}/{first}: echo {text:?}: {why}"))),
                };
                niftis.sort_by(|a, c| super::by_value(echo(a), echo(c)));
                let folder = folder_of(&first, per_folder);
                let named = &folders[&folder];
                let file = named.iter().position(|(name, _)| *name == first).unwrap_or_else(|| panic!("{source}: the oracle's {first} is no DICOM file under In/"));
                let holding: Vec<&super::Series> = readings[folder.as_str()].series.iter().filter(|s| s.slices.iter().any(|&(f, _, _)| f == file)).collect();
                let [s] = holding[..] else {
                    failures.push(format!("{source}/{first}: in {} series of TREX's where dcm2niix's {} NIfTI find one", holding.len(), niftis.len()));
                    continue;
                };
                if niftis.len() != s.echoes {
                    failures.push(format!("{source}/{first}: a series of {} echoes, where dcm2niix writes {} NIfTI", s.echoes, niftis.len()));
                    continue;
                }
                let files: Vec<&[u8]> = named.iter().map(|(_, b)| b.as_slice()).collect();
                let voxels = s.voxels(&files);
                let per_echo = s.times * s.positions * s.rows as usize * s.columns as usize * s.samples as usize * (s.allocated as usize).div_ceil(8);
                let shape = format!("{},{},{},{},{}", s.times, s.positions, s.rows, s.columns, s.samples);
                for (k, cells) in niftis.iter().enumerate() {
                    let name = cells["name"];
                    let cell = |key: &str| -> &str { cells.get(key).copied().unwrap_or_else(|| panic!("{source}/{name}: a nifti line with no {key}")) };
                    if cell("shape") != shape {
                        failures.push(format!("{source}/{name}: TREX's series of {first} is {shape} where the NIfTI is {}", cell("shape")));
                        continue;
                    }
                    let place = cell("position");
                    if !place.is_empty() {
                        let want = numbers(place).unwrap_or_else(|why| panic!("{source}/{name}: the oracle's position: {why}"));
                        let placed = match s.position {
                            Some(got) => want.len() == 3 && want.iter().zip(got).all(|(w, g)| (w - g).abs() <= super::PLACE_TOLERANCE),
                            None => false,
                        };
                        if !placed {
                            failures.push(format!("{source}/{name}: TREX's series of {first} starts at {:?} where the NIfTI's first voxel is at {place}", s.position));
                        }
                    }
                    let got = match &voxels {
                        Ok(v) if v.len() == per_echo * s.echoes => Ok(sha256_hex(&as_values(&v[k * per_echo..(k + 1) * per_echo], (s.allocated, s.stored, s.high, s.signed), false))),
                        Ok(v) => Err(format!("{} bytes of voxels where {} echoes of {per_echo} were due", v.len(), s.echoes)),
                        Err(why) => Err(why.clone()),
                    };
                    match (cell("differ"), got) {
                        ("", Err(why)) if why.contains("as their fragments") => by_shape += 1,
                        ("0" | "", Ok(sha)) if sha == cell("values") => by_values += 1,
                        (_, Ok(sha)) if sha == cell("decoded") && LOSSY_JPEG.contains(&s.transfer_syntax.as_str()) => lossy += 1,
                        (differ, Ok(sha)) => failures.push(format!("{source}/{name}: values whose SHA-256 is {sha} where the NIfTI's is {} and the oracle's decode's {}, {differ} apart", cell("values"), cell("decoded"))),
                        (_, Err(why)) => failures.push(format!("{source}/{name}: TREX gives no values of {first}'s series: {why}")),
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{} differences:\n{}", failures.len(), failures.join("\n"));
        assert_eq!((by_values, lossy, by_shape), (32, 6, 1), "NIfTI held voxel for voxel, of lossy JPEG frames, and of frames neither reader decodes");
    }
}
