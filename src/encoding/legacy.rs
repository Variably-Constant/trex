//! The encodings an XML declaration may name beside UTF-8, decoded to UTF-8
//! with every character's bytes: the WHATWG Encoding Standard's encodings,
//! by its decoders and index tables, UTF-32, and the Unicode Consortium's
//! EBCDIC pages. Each decoder reads in the standard's fatal mode, so a byte
//! sequence for which the encoding has no character is an error.
//!
//! A declared label is a claim about the bytes. [`claim`] gives the
//! encoding the label names by its own definition and the encodings in which
//! files so labeled are really written; [`read_claimed`] reads the bytes each
//! way and keeps the reading TREX's text signals favor: one that decodes,
//! then the fewest control characters, then the fewest words of more than one
//! writing system, then the fewest characters made from bytes above 0x7F,
//! the declared reading winning a tie.

use std::collections::HashMap;
use crate::set_once::SetOnce;

use super::labels::LABELS;

static INDEXES: &[u8] = include_bytes!("indexes.bin");

const NONE: u32 = 0xFFFF_FFFF;

/// A decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decoder {
    Utf8,
    Utf16Be,
    Utf16Le,
    Utf32Be,
    Utf32Le,
    /// Each byte the code point of its value.
    Latin1,
    /// Seven bits; a byte above 0x7F is not a character.
    Ascii,
    /// Bytes above 0x7F through the named index; where `iso`, bytes 0x80 to
    /// 0x9F are the C1 control characters, as the ISO page the index extends
    /// reads them.
    SingleByte { index: &'static str, iso: bool },
    /// All 256 bytes through the named EBCDIC page.
    Ebcdic(&'static str),
    Gb18030,
    Big5,
    EucJp,
    Iso2022Jp,
    ShiftJis,
    EucKr,
    XUserDefined,
    /// The encoding the standard reads as a single error: a label of an
    /// encoding whose bytes are not decoded.
    Replacement,
}

/// An encoding by its name, as the Encoding Standard or the registry
/// writes it, and its decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Named {
    pub name: &'static str,
    pub decoder: Decoder,
}

/// What a label claims: the encoding it names by its own definition, and
/// the encodings in which files so labeled are really written, in the order
/// in which they are weighed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub declared: Named,
    pub candidates: Vec<Named>,
}

/// Text decoded from bytes: the text, and in order each run of bytes read
/// with the bytes of text it makes, an escape making none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub text: String,
    pub units: Vec<(u8, u8)>,
}

/// The reading [`read_claimed`] keeps: the encoding read, the text, and why
/// it was kept over the declared encoding where it differs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub encoding: &'static str,
    pub decoded: Decoded,
    pub evidence: Vec<String>,
}

/// The labels of ISO-8859-1 and of US-ASCII, which the Encoding Standard
/// maps to windows-1252.
const LATIN1_LABELS: &[&str] = &["cp819", "csisolatin1", "ibm819", "iso-8859-1", "iso-ir-100", "iso8859-1", "iso88591", "iso_8859-1", "iso_8859-1:1987", "l1", "latin1"];
const ASCII_LABELS: &[&str] = &["ansi_x3.4-1968", "ascii", "us-ascii"];

/// The labels of the ISO pages the Encoding Standard maps to the windows
/// page extending them, with the ISO page's name.
const ISO_PAGES: &[(&str, &str)] = &[
    ("csisolatin5", "ISO-8859-9"),
    ("iso-8859-9", "ISO-8859-9"),
    ("iso-ir-148", "ISO-8859-9"),
    ("iso8859-9", "ISO-8859-9"),
    ("iso88599", "ISO-8859-9"),
    ("iso_8859-9", "ISO-8859-9"),
    ("iso_8859-9:1989", "ISO-8859-9"),
    ("l5", "ISO-8859-9"),
    ("latin5", "ISO-8859-9"),
    ("iso-8859-11", "ISO-8859-11"),
    ("iso8859-11", "ISO-8859-11"),
    ("iso885911", "ISO-8859-11"),
    ("tis-620", "ISO-8859-11"),
];

const UTF8: Named = Named { name: "UTF-8", decoder: Decoder::Utf8 };

/// The encoding the Encoding Standard, or the registry for UTF-32 and the
/// EBCDIC pages, names `name`.
fn by_name(name: &'static str) -> Option<Named> {
    let decoder = match name {
        "UTF-8" => Decoder::Utf8,
        "UTF-16BE" => Decoder::Utf16Be,
        "UTF-16LE" => Decoder::Utf16Le,
        "UTF-32BE" | "UTF-32" => Decoder::Utf32Be,
        "UTF-32LE" => Decoder::Utf32Le,
        "gb18030" | "GBK" => Decoder::Gb18030,
        "Big5" => Decoder::Big5,
        "EUC-JP" => Decoder::EucJp,
        "ISO-2022-JP" => Decoder::Iso2022Jp,
        "Shift_JIS" => Decoder::ShiftJis,
        "EUC-KR" => Decoder::EucKr,
        "x-user-defined" => Decoder::XUserDefined,
        "replacement" => Decoder::Replacement,
        "IBM037" => Decoder::Ebcdic("ibm037"),
        "IBM500" => Decoder::Ebcdic("ibm500"),
        "IBM875" => Decoder::Ebcdic("ibm875"),
        "IBM1026" => Decoder::Ebcdic("ibm1026"),
        "IBM866" => Decoder::SingleByte { index: "ibm866", iso: false },
        "KOI8-R" => Decoder::SingleByte { index: "koi8-r", iso: false },
        "KOI8-U" => Decoder::SingleByte { index: "koi8-u", iso: false },
        "macintosh" => Decoder::SingleByte { index: "macintosh", iso: false },
        "x-mac-cyrillic" => Decoder::SingleByte { index: "x-mac-cyrillic", iso: false },
        "windows-874" => Decoder::SingleByte { index: "windows-874", iso: false },
        "ISO-8859-8-I" => Decoder::SingleByte { index: "iso-8859-8", iso: false },
        other => Decoder::SingleByte { index: single_byte_index(other)?, iso: false },
    };
    Some(Named { name, decoder })
}

/// The index of a single-byte encoding named by its index's own name.
fn single_byte_index(name: &str) -> Option<&'static str> {
    const PAGES: &[&str] = &[
        "iso-8859-2", "iso-8859-3", "iso-8859-4", "iso-8859-5", "iso-8859-6", "iso-8859-7", "iso-8859-8", "iso-8859-10", "iso-8859-13", "iso-8859-14",
        "iso-8859-15", "iso-8859-16", "windows-1250", "windows-1251", "windows-1252", "windows-1253", "windows-1254", "windows-1255", "windows-1256",
        "windows-1257", "windows-1258",
    ];
    PAGES.iter().copied().find(|page| page.eq_ignore_ascii_case(name))
}

/// What `label` claims, the label read as the Encoding Standard reads one:
/// ASCII whitespace around it ignored, letters in any case. None where no
/// encoding TREX decodes has the label.
#[must_use]
pub fn claim(label: &str) -> Option<Claim> {
    let label = label.trim_matches(|c: char| matches!(c, '\t' | '\n' | '\x0C' | '\r' | ' ')).to_ascii_lowercase();
    let mapped = match LABELS.binary_search_by(|(known, _)| (*known).cmp(label.as_str())) {
        Ok(k) => by_name(LABELS[k].1)?,
        Err(_no_such_label) => return None,
    };
    let (declared, mut candidates) = if LATIN1_LABELS.contains(&label.as_str()) {
        (Named { name: "ISO-8859-1", decoder: Decoder::Latin1 }, vec![mapped])
    } else if ASCII_LABELS.contains(&label.as_str()) {
        (Named { name: "US-ASCII", decoder: Decoder::Ascii }, vec![mapped])
    } else if let Some((_, iso)) = ISO_PAGES.iter().find(|(known, _)| *known == label) {
        let index = match mapped.decoder {
            Decoder::SingleByte { index, .. } => index,
            other => return Some(Claim { declared: Named { name: iso, decoder: other }, candidates: vec![mapped] }),
        };
        (Named { name: iso, decoder: Decoder::SingleByte { index, iso: true } }, vec![mapped])
    } else {
        (mapped, Vec::new())
    };
    if !matches!(declared.decoder, Decoder::Utf8 | Decoder::Utf16Be | Decoder::Utf16Le | Decoder::Utf32Be | Decoder::Utf32Le | Decoder::Replacement) {
        candidates.push(UTF8);
    }
    Some(Claim { declared, candidates })
}

/// The index tables, read once from the bytes the build embeds.
struct Tables {
    by_name: HashMap<&'static str, &'static [u8]>,
}

fn tables() -> Result<&'static Tables, String> {
    static TABLES: SetOnce<Result<Tables, String>> = SetOnce::new();
    match TABLES.get_or_build(|| read_tables(INDEXES)) {
        Ok(tables) => Ok(tables),
        Err(why) => Err(why.clone()),
    }
}

fn read_tables(b: &'static [u8]) -> Result<Tables, String> {
    let fault = |what: &str| format!("the encoding tables do not read: {what}");
    if !b.starts_with(b"TREXIDX1") {
        return Err(fault("no TREXIDX1 mark"));
    }
    let u32_at = |at: usize| -> Result<usize, String> {
        match b.get(at..at + 4) {
            Some(four) => Ok(u32::from_le_bytes([four[0], four[1], four[2], four[3]]) as usize),
            None => Err(fault(&format!("they end at byte {}, inside a count at byte {at}", b.len()))),
        }
    };
    let count = u32_at(8)?;
    let mut at = 12;
    let mut by_name = HashMap::new();
    for _ in 0..count {
        let Some(&len) = b.get(at) else {
            return Err(fault(&format!("they end at byte {at}, before an index's name")));
        };
        let name = match b.get(at + 1..at + 1 + usize::from(len)).map(std::str::from_utf8) {
            Some(Ok(name)) => name,
            Some(Err(e)) => return Err(fault(&format!("an index's name at byte {at} is not UTF-8 ({e})"))),
            None => return Err(fault(&format!("they end inside the index name at byte {at}"))),
        };
        at += 1 + usize::from(len);
        let entries = u32_at(at)?;
        at += 4;
        let Some(data) = b.get(at..at + entries * 4) else {
            return Err(fault(&format!("they end inside the index {name}")));
        };
        by_name.insert(name, data);
        at += entries * 4;
    }
    Ok(Tables { by_name })
}

/// One index: the code point each pointer decodes to.
#[derive(Clone, Copy)]
struct Index {
    data: &'static [u8],
}

impl Index {
    fn get(name: &str) -> Result<Index, String> {
        match tables()?.by_name.get(name) {
            Some(&data) => Ok(Index { data }),
            None => Err(format!("the encoding tables have no index {name}")),
        }
    }

    fn len(self) -> usize {
        self.data.len() / 4
    }

    /// The code point of `pointer`, where the index has one.
    fn at(self, pointer: usize) -> Option<u32> {
        let four = self.data.get(pointer * 4..pointer * 4 + 4)?;
        let value = u32::from_le_bytes([four[0], four[1], four[2], four[3]]);
        (value != NONE).then_some(value)
    }
}

/// Decoded text under construction.
struct Out {
    text: String,
    units: Vec<(u8, u8)>,
}

impl Out {
    fn new(capacity: usize) -> Out {
        Out { text: String::with_capacity(capacity), units: Vec::with_capacity(capacity) }
    }

    /// `c`, made from `read` bytes.
    fn char(&mut self, c: char, read: usize) {
        self.text.push(c);
        self.units.push((read as u8, c.len_utf8() as u8));
    }

    /// The code point `value`, made from `read` bytes; an error where it is
    /// not a Unicode scalar value.
    fn scalar(&mut self, value: u32, read: usize, at: usize, name: &str) -> Result<(), String> {
        match char::from_u32(value) {
            Some(c) => {
                self.char(c, read);
                Ok(())
            }
            None => Err(format!("the {name} bytes at byte {at} decode to U+{value:04X}, which is not a character")),
        }
    }

    /// `read` bytes that make no text, as an escape sequence.
    fn none(&mut self, read: usize) {
        self.units.push((read as u8, 0));
    }

    fn done(self) -> Decoded {
        Decoded { text: self.text, units: self.units }
    }
}

fn no_character(name: &str, bytes: &[u8], at: usize) -> String {
    let shown: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!("{} at byte {at} {} not a {name} character", shown.join(" "), if bytes.len() == 1 { "is" } else { "are" })
}

fn ends_inside(name: &str, at: usize) -> String {
    format!("the bytes end inside a {name} character opened at byte {at}")
}

/// `bytes` decoded by `named`.
///
/// # Errors
///
/// A byte sequence for which the encoding has no character, the bytes ending
/// inside a character, the replacement encoding, or encoding tables that do
/// not read.
pub fn decode(bytes: &[u8], named: Named) -> Result<Decoded, String> {
    let name = named.name;
    let mut out = Out::new(bytes.len());
    match named.decoder {
        Decoder::Utf8 => match crate::utf8_simd::from_utf8(bytes) {
            Ok(text) => {
                for c in text.chars() {
                    out.char(c, c.len_utf8());
                }
            }
            Err(e) => return Err(format!("bytes that are not UTF-8 at byte {}", e.valid_up_to())),
        },
        Decoder::Utf16Be | Decoder::Utf16Le => {
            let big = named.decoder == Decoder::Utf16Be;
            let unit = |at: usize| -> u16 { if big { u16::from_be_bytes([bytes[at], bytes[at + 1]]) } else { u16::from_le_bytes([bytes[at], bytes[at + 1]]) } };
            let mut at = 0;
            while at < bytes.len() {
                if at + 1 >= bytes.len() {
                    return Err(ends_inside(name, at));
                }
                let first = unit(at);
                match first {
                    0xD800..=0xDBFF => {
                        if at + 3 >= bytes.len() {
                            return Err(ends_inside(name, at));
                        }
                        let second = unit(at + 2);
                        if !(0xDC00..=0xDFFF).contains(&second) {
                            return Err(no_character(name, &bytes[at..at + 4], at));
                        }
                        let value = 0x10000 + ((u32::from(first) - 0xD800) << 10) + (u32::from(second) - 0xDC00);
                        out.scalar(value, 4, at, name)?;
                        at += 4;
                    }
                    0xDC00..=0xDFFF => return Err(no_character(name, &bytes[at..at + 2], at)),
                    _ => {
                        out.scalar(u32::from(first), 2, at, name)?;
                        at += 2;
                    }
                }
            }
        }
        Decoder::Utf32Be | Decoder::Utf32Le => {
            if !bytes.len().is_multiple_of(4) {
                return Err(ends_inside(name, bytes.len() - bytes.len() % 4));
            }
            for (k, four) in bytes.as_chunks::<4>().0.iter().enumerate() {
                let quad = *four;
                let value = if named.decoder == Decoder::Utf32Be { u32::from_be_bytes(quad) } else { u32::from_le_bytes(quad) };
                out.scalar(value, 4, k * 4, name)?;
            }
        }
        Decoder::Latin1 => {
            for &b in bytes {
                out.char(char::from(b), 1);
            }
        }
        Decoder::Ascii => {
            for (at, &b) in bytes.iter().enumerate() {
                if b > 0x7F {
                    return Err(no_character(name, &[b], at));
                }
                out.char(char::from(b), 1);
            }
        }
        Decoder::SingleByte { index, iso } => {
            let index = Index::get(index)?;
            for (at, &b) in bytes.iter().enumerate() {
                if b < 0x80 || (iso && b < 0xA0) {
                    out.char(char::from(b), 1);
                    continue;
                }
                match index.at(usize::from(b - 0x80)) {
                    Some(value) => out.scalar(value, 1, at, name)?,
                    None => return Err(no_character(name, &[b], at)),
                }
            }
        }
        Decoder::Ebcdic(page) => {
            let index = Index::get(page)?;
            for (at, &b) in bytes.iter().enumerate() {
                match index.at(usize::from(b)) {
                    Some(value) => out.scalar(value, 1, at, name)?,
                    None => return Err(no_character(name, &[b], at)),
                }
            }
        }
        Decoder::XUserDefined => {
            for (at, &b) in bytes.iter().enumerate() {
                let value = if b < 0x80 { u32::from(b) } else { 0xF780 + u32::from(b - 0x80) };
                out.scalar(value, 1, at, name)?;
            }
        }
        Decoder::Replacement => return Err(format!("{name} names an encoding TREX does not decode")),
        Decoder::Gb18030 => gb18030(bytes, name, &mut out)?,
        Decoder::Big5 => big5(bytes, name, &mut out)?,
        Decoder::EucJp => euc_jp(bytes, name, &mut out)?,
        Decoder::Iso2022Jp => iso_2022_jp(bytes, name, &mut out)?,
        Decoder::ShiftJis => shift_jis(bytes, name, &mut out)?,
        Decoder::EucKr => euc_kr(bytes, name, &mut out)?,
    }
    Ok(out.done())
}

/// The code point of a four-byte gb18030 pointer, by index gb18030 ranges.
fn gb18030_range(ranges: Index, pointer: usize) -> Option<u32> {
    if (pointer > 39419 && pointer < 189_000) || pointer > 1_237_575 {
        return None;
    }
    if pointer == 7457 {
        return Some(0xE7C7);
    }
    let pairs = ranges.len() / 2;
    let mut last: Option<(usize, u32)> = None;
    for k in 0..pairs {
        let start = ranges.at(2 * k)? as usize;
        if start > pointer {
            break;
        }
        last = Some((start, ranges.at(2 * k + 1)?));
    }
    let (start, code) = last?;
    Some(code + (pointer - start) as u32)
}

fn gb18030(bytes: &[u8], name: &str, out: &mut Out) -> Result<(), String> {
    let index = Index::get("gb18030")?;
    let ranges = Index::get("gb18030-ranges")?;
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        match b {
            0x00..=0x7F => {
                out.char(char::from(b), 1);
                at += 1;
            }
            0x80 => {
                out.char('\u{20AC}', 1);
                at += 1;
            }
            0x81..=0xFE => {
                let Some(&second) = bytes.get(at + 1) else {
                    return Err(ends_inside(name, at));
                };
                if (0x30..=0x39).contains(&second) {
                    let (Some(&third), Some(&fourth)) = (bytes.get(at + 2), bytes.get(at + 3)) else {
                        return Err(ends_inside(name, at));
                    };
                    if !(0x81..=0xFE).contains(&third) || !(0x30..=0x39).contains(&fourth) {
                        return Err(no_character(name, &bytes[at..at + 4], at));
                    }
                    let pointer = (((usize::from(b) - 0x81) * 10 + usize::from(second) - 0x30) * 126 + usize::from(third) - 0x81) * 10 + usize::from(fourth) - 0x30;
                    match gb18030_range(ranges, pointer) {
                        Some(value) => out.scalar(value, 4, at, name)?,
                        None => return Err(no_character(name, &bytes[at..at + 4], at)),
                    }
                    at += 4;
                    continue;
                }
                let offset = if second < 0x7F { 0x40 } else { 0x41 };
                let value = match second {
                    0x40..=0x7E | 0x80..=0xFE => index.at((usize::from(b) - 0x81) * 190 + usize::from(second) - offset),
                    _ => None,
                };
                match value {
                    Some(value) => out.scalar(value, 2, at, name)?,
                    None => return Err(no_character(name, &bytes[at..at + 2], at)),
                }
                at += 2;
            }
            0xFF => return Err(no_character(name, &[b], at)),
        }
    }
    Ok(())
}

fn big5(bytes: &[u8], name: &str, out: &mut Out) -> Result<(), String> {
    let index = Index::get("big5")?;
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        match b {
            0x00..=0x7F => {
                out.char(char::from(b), 1);
                at += 1;
            }
            0x81..=0xFE => {
                let Some(&trail) = bytes.get(at + 1) else {
                    return Err(ends_inside(name, at));
                };
                let offset = if trail < 0x7F { 0x40 } else { 0x62 };
                if !matches!(trail, 0x40..=0x7E | 0xA1..=0xFE) {
                    return Err(no_character(name, &bytes[at..at + 2], at));
                }
                let pointer = (usize::from(b) - 0x81) * 157 + usize::from(trail) - offset;
                let pair = match pointer {
                    1133 => Some(('\u{00CA}', '\u{0304}')),
                    1135 => Some(('\u{00CA}', '\u{030C}')),
                    1164 => Some(('\u{00EA}', '\u{0304}')),
                    1166 => Some(('\u{00EA}', '\u{030C}')),
                    _ => None,
                };
                match (pair, index.at(pointer)) {
                    (Some((first, second)), _) => {
                        out.text.push(first);
                        out.text.push(second);
                        out.units.push((2, (first.len_utf8() + second.len_utf8()) as u8));
                    }
                    (None, Some(value)) => out.scalar(value, 2, at, name)?,
                    (None, None) => return Err(no_character(name, &bytes[at..at + 2], at)),
                }
                at += 2;
            }
            _ => return Err(no_character(name, &[b], at)),
        }
    }
    Ok(())
}

fn euc_jp(bytes: &[u8], name: &str, out: &mut Out) -> Result<(), String> {
    let jis0208 = Index::get("jis0208")?;
    let jis0212 = Index::get("jis0212")?;
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        match b {
            0x00..=0x7F => {
                out.char(char::from(b), 1);
                at += 1;
            }
            0x8E => {
                let Some(&trail) = bytes.get(at + 1) else {
                    return Err(ends_inside(name, at));
                };
                if !(0xA1..=0xDF).contains(&trail) {
                    return Err(no_character(name, &bytes[at..at + 2], at));
                }
                out.scalar(0xFF61 - 0xA1 + u32::from(trail), 2, at, name)?;
                at += 2;
            }
            0x8F => {
                let (Some(&lead), Some(&trail)) = (bytes.get(at + 1), bytes.get(at + 2)) else {
                    return Err(ends_inside(name, at));
                };
                let value = if (0xA1..=0xFE).contains(&lead) && (0xA1..=0xFE).contains(&trail) {
                    jis0212.at((usize::from(lead) - 0xA1) * 94 + usize::from(trail) - 0xA1)
                } else {
                    None
                };
                match value {
                    Some(value) => out.scalar(value, 3, at, name)?,
                    None => return Err(no_character(name, &bytes[at..at + 3], at)),
                }
                at += 3;
            }
            0xA1..=0xFE => {
                let Some(&trail) = bytes.get(at + 1) else {
                    return Err(ends_inside(name, at));
                };
                let value = if (0xA1..=0xFE).contains(&trail) { jis0208.at((usize::from(b) - 0xA1) * 94 + usize::from(trail) - 0xA1) } else { None };
                match value {
                    Some(value) => out.scalar(value, 2, at, name)?,
                    None => return Err(no_character(name, &bytes[at..at + 2], at)),
                }
                at += 2;
            }
            _ => return Err(no_character(name, &[b], at)),
        }
    }
    Ok(())
}

fn shift_jis(bytes: &[u8], name: &str, out: &mut Out) -> Result<(), String> {
    let jis0208 = Index::get("jis0208")?;
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        match b {
            0x00..=0x80 => {
                out.char(char::from(b), 1);
                at += 1;
            }
            0xA1..=0xDF => {
                out.scalar(0xFF61 - 0xA1 + u32::from(b), 1, at, name)?;
                at += 1;
            }
            0x81..=0x9F | 0xE0..=0xFC => {
                let Some(&trail) = bytes.get(at + 1) else {
                    return Err(ends_inside(name, at));
                };
                if !matches!(trail, 0x40..=0x7E | 0x80..=0xFC) {
                    return Err(no_character(name, &bytes[at..at + 2], at));
                }
                let offset = if trail < 0x7F { 0x40 } else { 0x41 };
                let lead_offset = if b < 0xA0 { 0x81 } else { 0xC1 };
                let pointer = (usize::from(b) - lead_offset) * 188 + usize::from(trail) - offset;
                if (8836..=10715).contains(&pointer) {
                    out.scalar(0xE000 - 8836 + pointer as u32, 2, at, name)?;
                } else {
                    match jis0208.at(pointer) {
                        Some(value) => out.scalar(value, 2, at, name)?,
                        None => return Err(no_character(name, &bytes[at..at + 2], at)),
                    }
                }
                at += 2;
            }
            _ => return Err(no_character(name, &[b], at)),
        }
    }
    Ok(())
}

fn euc_kr(bytes: &[u8], name: &str, out: &mut Out) -> Result<(), String> {
    let index = Index::get("euc-kr")?;
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        match b {
            0x00..=0x7F => {
                out.char(char::from(b), 1);
                at += 1;
            }
            0x81..=0xFE => {
                let Some(&trail) = bytes.get(at + 1) else {
                    return Err(ends_inside(name, at));
                };
                let value = if (0x41..=0xFE).contains(&trail) { index.at((usize::from(b) - 0x81) * 190 + usize::from(trail) - 0x41) } else { None };
                match value {
                    Some(value) => out.scalar(value, 2, at, name)?,
                    None => return Err(no_character(name, &bytes[at..at + 2], at)),
                }
                at += 2;
            }
            _ => return Err(no_character(name, &[b], at)),
        }
    }
    Ok(())
}

/// The sets ISO-2022-JP switches between.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Set {
    Ascii,
    Roman,
    Katakana,
    Jis0208,
}

fn iso_2022_jp(bytes: &[u8], name: &str, out: &mut Out) -> Result<(), String> {
    let jis0208 = Index::get("jis0208")?;
    let mut set = Set::Ascii;
    let mut escaped_last = false;
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        if b == 0x1B {
            let switch = match (bytes.get(at + 1), bytes.get(at + 2)) {
                (Some(0x28), Some(0x42)) => Set::Ascii,
                (Some(0x28), Some(0x4A)) => Set::Roman,
                (Some(0x28), Some(0x49)) => Set::Katakana,
                (Some(0x24), Some(0x40 | 0x42)) => Set::Jis0208,
                (None, _) | (Some(0x24 | 0x28), None) => return Err(ends_inside(name, at)),
                _ => return Err(no_character(name, &bytes[at..(at + 3).min(bytes.len())], at)),
            };
            if escaped_last {
                return Err(format!("two escape sequences in a row at byte {at}, which ISO-2022-JP refuses"));
            }
            set = switch;
            escaped_last = true;
            out.none(3);
            at += 3;
            continue;
        }
        escaped_last = false;
        match set {
            Set::Ascii | Set::Roman => {
                if b > 0x7F || b == 0x0E || b == 0x0F {
                    return Err(no_character(name, &[b], at));
                }
                let c = match (set, b) {
                    (Set::Roman, 0x5C) => '\u{00A5}',
                    (Set::Roman, 0x7E) => '\u{203E}',
                    _ => char::from(b),
                };
                out.char(c, 1);
                at += 1;
            }
            Set::Katakana => {
                if !(0x21..=0x5F).contains(&b) {
                    return Err(no_character(name, &[b], at));
                }
                out.scalar(0xFF61 - 0x21 + u32::from(b), 1, at, name)?;
                at += 1;
            }
            Set::Jis0208 => {
                if !(0x21..=0x7E).contains(&b) {
                    return Err(no_character(name, &[b], at));
                }
                let Some(&trail) = bytes.get(at + 1) else {
                    return Err(ends_inside(name, at));
                };
                let value = if (0x21..=0x7E).contains(&trail) { jis0208.at((usize::from(b) - 0x21) * 94 + usize::from(trail) - 0x21) } else { None };
                match value {
                    Some(value) => out.scalar(value, 2, at, name)?,
                    None => return Err(no_character(name, &bytes[at..at + 2], at)),
                }
                at += 2;
            }
        }
    }
    Ok(())
}

/// The words of `text`, its runs of letters, that have letters of more than
/// one writing system, the East Asian scripts (Han, kana and hangul)
/// counting as one, as a Japanese or a Korean word writes them together.
fn mixed_words(text: &str) -> usize {
    let mut mixed = 0;
    let mut first: Option<u32> = None;
    let mut other = false;
    for c in text.chars() {
        if !c.is_alphabetic() {
            mixed += usize::from(other);
            first = None;
            other = false;
            continue;
        }
        let system = match super::script_bucket(c) {
            36 | 37 => 38,
            bucket => bucket,
        };
        match first {
            None => first = Some(system),
            Some(held) => other |= held != system,
        }
    }
    mixed + usize::from(other)
}

/// What TREX's text signals count against a decoded text: its control
/// characters other than tab, line feed, carriage return and the line ends
/// in `line_ends`, then its words of more than one writing system, then the
/// characters it makes from bytes above 0x7F.
fn faults(decoded: &Decoded, bytes: &[u8], line_ends: &[char]) -> (usize, usize, usize) {
    let controls = decoded.text.chars().filter(|&c| c.is_control() && !matches!(c, '\t' | '\n' | '\r') && !line_ends.contains(&c)).count();
    let mixed = mixed_words(&decoded.text);
    let mut high = 0;
    let mut at = 0;
    let mut chars = decoded.text.chars();
    for &(read, made) in &decoded.units {
        let read = usize::from(read);
        let mut left = usize::from(made);
        let from_high = bytes[at..at + read].iter().any(|&b| b > 0x7F);
        while left > 0 {
            let Some(c) = chars.next() else { break };
            left = left.saturating_sub(c.len_utf8());
            high += usize::from(from_high);
        }
        at += read;
    }
    (controls, mixed, high)
}

/// Whether `bytes` are UTF-8 with a character of two bytes or more.
fn multibyte_utf8(bytes: &[u8]) -> bool {
    match crate::utf8_simd::from_utf8(bytes) {
        Ok(text) => text.len() != text.chars().count(),
        Err(_bytes_that_are_no_utf8_hold_no_utf8_character) => false,
    }
}

/// `bytes` read by what `label` claims: each candidate decoded, the
/// readings that decode weighed by `faults` (the fewest control
/// characters, then the fewest words of more than one writing system, then
/// the fewest characters made from bytes above 0x7F), the declared reading
/// winning a tie; a UTF-8 candidate is weighed only where the bytes are
/// UTF-8 with a character of two bytes or more. `line_ends` are the
/// characters the document's own rules read as line ends.
///
/// # Errors
///
/// A label that no encoding TREX decodes has, the replacement encoding's labels
/// among them, or bytes no candidate decodes, with the declared encoding's
/// error.
pub fn read_claimed(bytes: &[u8], label: &str, line_ends: &[char]) -> Result<Reading, String> {
    let Some(claim) = claim(label).filter(|claim| claim.declared.decoder != Decoder::Replacement) else {
        return Err(format!("the encoding {label:?}, which TREX does not decode"));
    };
    let utf8_holds_more = multibyte_utf8(bytes);
    let mut best: Option<(Named, Decoded, (usize, usize, usize))> = None;
    let mut weigh = |named: Named, decoded: Decoded| {
        let score = faults(&decoded, bytes, line_ends);
        if best.as_ref().is_none_or(|(_, _, held)| score < *held) {
            best = Some((named, decoded, score));
        }
        score
    };
    let declared = match decode(bytes, claim.declared) {
        Ok(decoded) => Ok(weigh(claim.declared, decoded)),
        Err(why) => Err(why),
    };
    for named in claim.candidates {
        if named.decoder == Decoder::Utf8 && !utf8_holds_more {
            continue;
        }
        match decode(bytes, named) {
            Ok(decoded) => {
                weigh(named, decoded);
            }
            Err(_a_candidate_that_does_not_decode_is_out) => {}
        }
    }
    let Some((named, decoded, (controls, mixed, high))) = best else {
        return Err(match declared {
            Err(why) => why,
            Ok(_declared_score) => format!("no reading of the bytes as {}", claim.declared.name),
        });
    };
    let mut evidence = Vec::new();
    if named.name != claim.declared.name {
        let why = match &declared {
            Err(error) => format!("the bytes are not {}: {error}", claim.declared.name),
            Ok((was_controls, was_mixed, was_high)) => {
                let plural = |n: usize| if n == 1 { "" } else { "s" };
                format!(
                    "read as {} they give {controls} control character{}, {mixed} word{} of more than one writing system and {high} character{} from bytes above 0x7F, against {was_controls}, {was_mixed} and {was_high} read as {}",
                    named.name,
                    plural(controls),
                    plural(mixed),
                    plural(high),
                    claim.declared.name
                )
            }
        };
        evidence.push(format!("declared {}, read as {}: {why}", claim.declared.name, named.name));
    }
    Ok(Reading { encoding: named.name, decoded, evidence })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(bytes: &[u8], label: &str) -> String {
        let claim = claim(label).expect("a label TREX decodes");
        decode(bytes, claim.declared).expect("decodes").text
    }

    fn refusal(bytes: &[u8], label: &str) -> String {
        let claim = claim(label).expect("a label TREX decodes");
        decode(bytes, claim.declared).expect_err("refused")
    }

    #[test]
    fn each_decoder_reads_the_characters_its_standard_defines() {
        assert_eq!(text(b"caf\xE9", "iso-8859-1"), "café");
        assert_eq!(refusal(b"caf\xE9", "us-ascii"), "E9 at byte 3 is not a US-ASCII character");
        assert_eq!(text(b"\x80", "windows-1252"), "\u{20AC}");
        assert_eq!(text(b"\xA4\xA2", "euc-jp"), "\u{3042}");
        assert_eq!(text(b"\x82\xA0", "shift_jis"), "\u{3042}");
        assert_eq!(text(b"\x1B$B$\"\x1B(B!", "iso-2022-jp"), "\u{3042}!");
        assert_eq!(text(b"\xB0\xA1", "euc-kr"), "\u{AC00}");
        assert_eq!(text(b"\xA4@", "big5"), "\u{4E00}");
        assert_eq!(text(b"\x81\x30\x81\x30", "gb18030"), "\u{0080}");
        assert_eq!(text(b"\xC1\x40", "ibm037"), "A ");
        assert_eq!(text(b"\x00\x00\x00A", "utf-32be"), "A");
        assert_eq!(refusal(b"x", "iso-2022-kr"), "replacement names an encoding TREX does not decode");
        assert_eq!(claim("x-no-such-encoding"), None);
        assert_eq!(refusal(b"\xA4", "euc-jp"), "the bytes end inside a EUC-JP character opened at byte 0");
    }

    #[test]
    fn a_declared_encoding_is_a_claim_against_which_the_bytes_are_weighed() {
        // ISO-8859-1 and windows-1252 read alike where no byte is in 0x80 to
        // 0x9F, and the declared encoding is kept.
        let plain = read_claimed(b"caf\xE9", "ISO-8859-1", &[]).expect("reads");
        assert_eq!((plain.encoding, plain.decoded.text.as_str(), plain.evidence.len()), ("ISO-8859-1", "café", 0));
        // A windows-1252 quote under an ISO-8859-1 label is a control
        // character read as ISO-8859-1 and a quote read as windows-1252.
        let quoted = read_claimed(b"\x93hi\x94", "latin1", &[]).expect("reads");
        assert_eq!((quoted.encoding, quoted.decoded.text.as_str()), ("windows-1252", "\u{201C}hi\u{201D}"));
        assert_eq!(
            quoted.evidence,
            ["declared ISO-8859-1, read as windows-1252: read as windows-1252 they give 0 control characters, 0 words of more than one writing system and 2 characters from bytes above 0x7F, against 2, 0 and 2 read as ISO-8859-1"]
        );
        let one = read_claimed(b"\x93", "latin1", &[]).expect("reads");
        assert_eq!(
            one.evidence,
            ["declared ISO-8859-1, read as windows-1252: read as windows-1252 they give 0 control characters, 0 words of more than one writing system and 1 character from bytes above 0x7F, against 1, 0 and 1 read as ISO-8859-1"]
        );
        // UTF-8 under an ASCII label is not ASCII and reads as UTF-8.
        let utf8 = read_claimed("café".as_bytes(), "us-ascii", &[]).expect("reads");
        assert_eq!((utf8.encoding, utf8.decoded.text.as_str()), ("UTF-8", "café"));
        // UTF-8 under a Latin-1 label makes fewer characters as UTF-8.
        let mislabeled = read_claimed("café".as_bytes(), "iso-8859-1", &[]).expect("reads");
        assert_eq!((mislabeled.encoding, mislabeled.decoded.text.as_str()), ("UTF-8", "café"));
        // Under an EUC-JP label the same bytes make as many characters from
        // high bytes either way, and read as EUC-JP a word of Latin letters
        // and a kanji.
        let latin = read_claimed("café".as_bytes(), "euc-jp", &[]).expect("reads");
        assert_eq!((latin.encoding, latin.decoded.text.as_str()), ("UTF-8", "café"));
        assert_eq!(mixed_words("caf\u{6F22} 日本語のテキスト Ελληνικά"), 1, "Han and kana write one word together");
        // Under XML 1.1's rules a NEL is a line end, so the ISO reading of
        // 0x85 has no control and the declared encoding is kept.
        let nel = read_claimed(b"a\x85b", "iso-8859-1", &['\u{0085}']).expect("reads");
        assert_eq!((nel.encoding, nel.decoded.text.as_str()), ("ISO-8859-1", "a\u{0085}b"));
    }

    /// Each entry of `index` with a code point, the bytes `bytes_of` gives
    /// its pointer decoded by `named`: the problems where the text is not
    /// that code point, and how many entries were decoded.
    fn round_trip(index: &str, named: Named, bytes_of: impl Fn(usize) -> Option<Vec<u8>>) -> (Vec<String>, usize) {
        let table = Index::get(index).expect("an index");
        let (mut problems, mut checked) = (Vec::new(), 0usize);
        for pointer in 0..table.len() {
            let (Some(value), Some(bytes)) = (table.at(pointer), bytes_of(pointer)) else { continue };
            checked += 1;
            match decode(&bytes, named) {
                Ok(d) if d.text.chars().eq(char::from_u32(value)) => {}
                other => problems.push(format!("{index} pointer {pointer}, bytes {bytes:02X?}: {other:?}")),
            }
        }
        (problems, checked)
    }

    #[test]
    fn every_index_entry_decodes_from_the_bytes_its_pointer_names() {
        let mut runs = Vec::new();
        let pages = [
            "ibm866", "iso-8859-2", "iso-8859-3", "iso-8859-4", "iso-8859-5", "iso-8859-6", "iso-8859-7", "iso-8859-8", "iso-8859-10", "iso-8859-13", "iso-8859-14",
            "iso-8859-15", "iso-8859-16", "koi8-r", "koi8-u", "macintosh", "windows-874", "windows-1250", "windows-1251", "windows-1252", "windows-1253",
            "windows-1254", "windows-1255", "windows-1256", "windows-1257", "windows-1258", "x-mac-cyrillic",
        ];
        for page in pages {
            let named = Named { name: page, decoder: Decoder::SingleByte { index: page, iso: false } };
            runs.push(round_trip(page, named, |p| Some(vec![0x80 + p as u8])));
        }
        for page in ["ibm037", "ibm500", "ibm875", "ibm1026"] {
            runs.push(round_trip(page, Named { name: page, decoder: Decoder::Ebcdic(page) }, |p| Some(vec![p as u8])));
        }
        runs.push(round_trip("jis0208", Named { name: "Shift_JIS", decoder: Decoder::ShiftJis }, |p| {
            let (lead, trail) = (p / 188, p % 188);
            let lead = lead + if lead < 0x1F { 0x81 } else { 0xC1 };
            (lead <= 0xFC && !(8836..=10715).contains(&p)).then(|| vec![lead as u8, (trail + if trail < 0x3F { 0x40 } else { 0x41 }) as u8])
        }));
        runs.push(round_trip("jis0212", Named { name: "EUC-JP", decoder: Decoder::EucJp }, |p| (p < 94 * 94).then(|| vec![0x8F, (p / 94 + 0xA1) as u8, (p % 94 + 0xA1) as u8])));
        runs.push(round_trip("euc-kr", Named { name: "EUC-KR", decoder: Decoder::EucKr }, |p| Some(vec![(p / 190 + 0x81) as u8, (p % 190 + 0x41) as u8])));
        runs.push(round_trip("big5", Named { name: "Big5", decoder: Decoder::Big5 }, |p| {
            let (lead, trail) = (p / 157 + 0x81, p % 157);
            (lead <= 0xFE && ![1133, 1135, 1164, 1166].contains(&p)).then(|| vec![lead as u8, (trail + if trail < 0x3F { 0x40 } else { 0x62 }) as u8])
        }));
        runs.push(round_trip("gb18030", Named { name: "gb18030", decoder: Decoder::Gb18030 }, |p| {
            let (lead, trail) = (p / 190 + 0x81, p % 190);
            (lead <= 0xFE).then(|| vec![lead as u8, (trail + if trail < 0x3F { 0x40 } else { 0x41 }) as u8])
        }));
        let problems: Vec<String> = runs.iter().flat_map(|(p, _)| p.iter().cloned()).collect();
        let checked: usize = runs.iter().map(|(_, n)| n).sum();
        assert!(problems.is_empty(), "{} problems over {checked} entries:\n{}", problems.len(), problems.join("\n"));
        assert_eq!(checked, 77_735, "every entry with a code point is decoded");
    }
}
