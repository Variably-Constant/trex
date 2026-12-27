//! Input transcoding: accept text in any UTF encoding, hand the lexer UTF-8.
//!
//! A BOM is an explicit declaration and selects UTF-32 LE/BE, UTF-16 LE/BE,
//! or UTF-8 (the BOM is stripped); the UTF-16 text behind a mark, as far as
//! it decodes, must also read as text by `measured::decoded_reads_as_text`
//! where it has `measured::MARKED_TEXT_WEIGHED_FROM` code units or more,
//! or the input is the bytes it is. Without a BOM the decoder is
//! conservative by construction, so a wrong guess cannot silently corrupt a
//! scan:
//!
//! - bytes that are valid UTF-8 (which includes all ASCII and much binary)
//!   pass through unchanged - the decoder never guesses against valid UTF-8;
//! - otherwise the bytes are accepted as BOM-less UTF-16 only when a strict
//!   full decode succeeds - even length, no unpaired surrogates - and the
//!   decoded text is control-clean (no control chars beyond tab / newline /
//!   carriage return) with at least one letter;
//! - when exactly one endianness passes, it is used; when both pass, the
//!   ASCII null-parity of the raw bytes picks the endianness (an ASCII char
//!   in UTF-16 LE puts its zero byte at odd offsets, BE at even), and a text
//!   with no ASCII signal at all falls to little-endian, the convention of
//!   every mainstream BOM-less UTF-16 producer;
//! - the text that endianness decodes to must read as text by
//!   `measured::decoded_reads_as_text`: the fused reading of every axis of
//!   its profile, or its spectral entropy;
//! - anything else - odd length, invalid units, control-laden decodes, plain
//!   binary - is returned unchanged and scanned as the bytes it is.

use std::borrow::Cow;

pub mod declared;
mod labels;
pub mod legacy;
pub(crate) mod utf16;

/// Decode `raw` to UTF-8 text per the module rules. Total: never fails,
/// never panics; input that is not confidently text comes back unchanged.
#[must_use]
pub fn decode(raw: Vec<u8>) -> Vec<u8> {
    match recognized(&raw) {
        Recognized::Marked(encoding, mark) => decode_units(&raw[mark..], encoding),
        Recognized::Utf16(_, _, decoded) => {
            let utf16::Decoded { text, .. } = *decoded;
            text
        }
        Recognized::Bytes => raw,
    }
}

/// The text of the file at `path`, in any encoding that [`decode`] reads.
///
/// # Errors
///
/// The file cannot be read, or its text is not UTF-8.
///
/// # Examples
///
/// ```
/// let path = std::env::temp_dir().join("trex_doc_read_text.txt");
/// let utf16: Vec<u8> = "\u{feff}item\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
/// std::fs::write(&path, utf16)?;
/// assert_eq!(trex::encoding::read_text(&path)?, "item\n");
/// # std::fs::remove_file(&path)?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn read_text(path: impl AsRef<std::path::Path>) -> std::io::Result<String> {
    String::from_utf8(decode(std::fs::read(path)?))
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("its text is not UTF-8: {e}")))
}

/// The text of `raw` as [`decode`] reads it, borrowed from `raw` wherever
/// the bytes past the mark are the text.
#[must_use]
pub fn text_of(raw: &[u8]) -> Cow<'_, [u8]> {
    match recognized(raw) {
        Recognized::Marked(Encoding::Utf8, mark) => Cow::Borrowed(&raw[mark..]),
        Recognized::Marked(encoding, mark) => Cow::Owned(decode_units(&raw[mark..], encoding)),
        Recognized::Utf16(_, _, decoded) => {
            let utf16::Decoded { text, .. } = *decoded;
            Cow::Owned(text)
        }
        Recognized::Bytes => Cow::Borrowed(raw),
    }
}

/// How many bytes from the start of `raw` decode as the encoding its byte
/// order mark declares: the mark, and every unit after it up to the first
/// that is not a character, or is a control character other than tab, line
/// feed and carriage return, or is cut short by the end. `None` where no
/// mark opens `raw`.
///
/// # Panics
///
/// Never: the prefix `Utf8Error::valid_up_to` names is UTF-8 by its
/// definition, and the expect below states that.
#[must_use]
pub fn marked_extent(raw: &[u8]) -> Option<usize> {
    let (encoding, mark) = Encoding::declared(raw);
    if mark == 0 {
        return None;
    }
    let body = &raw[mark..];
    let allowed = |c: char| !c.is_control() || matches!(c, '\t' | '\n' | '\r');
    let decoded = match encoding {
        Encoding::Utf8 => {
            let valid = match crate::utf8_simd::from_utf8(body) {
                Ok(s) => s,
                Err(e) => crate::utf8_simd::from_utf8(&body[..e.valid_up_to()]).expect("the prefix valid_up_to names is UTF-8"),
            };
            valid.char_indices().find(|&(_, c)| !allowed(c)).map_or(valid.len(), |(i, _)| i)
        }
        Encoding::Utf16Le | Encoding::Utf16Be => {
            // Plain units, each a character allowed, go by on registers; at
            // each other unit one character is decoded and weighed.
            let big_endian = encoding == Encoding::Utf16Be;
            let unit = if big_endian { u16::from_be_bytes } else { u16::from_le_bytes };
            let mut taken = 0;
            loop {
                taken += crate::utf16_simd::plain_units(&body[taken..], big_endian) * 2;
                let units = body[taken..].as_chunks::<2>().0.iter().map(|c| unit(*c));
                match char::decode_utf16(units).next() {
                    Some(Ok(c)) if allowed(c) => taken += c.len_utf16() * 2,
                    _ => break,
                }
            }
            taken
        }
        Encoding::Utf32Le | Encoding::Utf32Be => {
            let unit = if encoding == Encoding::Utf32Le { u32::from_le_bytes } else { u32::from_be_bytes };
            body.as_chunks::<4>().0.iter().map(|c| unit(*c)).take_while(|&u| char::from_u32(u).is_some_and(allowed)).count() * 4
        }
    };
    Some(mark + decoded)
}

/// The encoding in which [`decode`] reads `raw`, and how many bytes of byte order
/// mark it reads past: UTF-8 and none for bytes it takes as they are.
#[must_use]
pub fn read_as(raw: &[u8]) -> (Encoding, usize) {
    match recognized(raw) {
        Recognized::Marked(encoding, mark) | Recognized::Utf16(encoding, mark, _) => (encoding, mark),
        Recognized::Bytes => (Encoding::Utf8, 0),
    }
}

/// How [`decode`] reads an input.
pub(crate) enum Recognized {
    /// A byte order mark declares UTF-8 or UTF-32 and takes this many bytes.
    Marked(Encoding, usize),
    /// UTF-16 in this byte order, behind a mark of this many bytes or, where
    /// a strict decode read it, none; its text decoded across the cores.
    Utf16(Encoding, usize, Box<utf16::Decoded>),
    /// The bytes are the text.
    Bytes,
}

/// How [`decode`] reads `raw`, per the module rules.
pub(crate) fn recognized(raw: &[u8]) -> Recognized {
    // Explicit BOMs first; UTF-32 LE before UTF-16 LE, whose BOM it extends.
    let (encoding, mark) = Encoding::declared(raw);
    if mark > 0 {
        if !matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be) {
            return Recognized::Marked(encoding, mark);
        }
        let decoded = utf16::decode(&raw[mark..], encoding, mark);
        // Pixels that open FF FE decode too: the text behind a UTF-16 mark,
        // as far as it decodes, must read as text where it is long enough to
        // be read. It decodes as far as the first control character beyond
        // tab, line feed and carriage return, or surrogate with no partner,
        // as [`marked_extent`] reads.
        let (extent, text) = decoded.cut.first_disallowed.unwrap_or(((raw.len() - mark) & !1, decoded.text.len()));
        if extent / 2 >= crate::measured::MARKED_TEXT_WEIGHED_FROM && !crate::measured::decoded_reads_as_text(&decoded.text[..text]) {
            return Recognized::Bytes;
        }
        return Recognized::Utf16(encoding, mark, Box::new(decoded));
    }
    // No BOM: never guess against NUL-free valid UTF-8. (UTF-16 ASCII is
    // itself valid UTF-8 - every other byte is a NUL - so the pass-through
    // rule requires the absence of NUL, which no real text file contains.)
    if !raw.contains(&0) && crate::utf8_simd::is_utf8(raw) {
        return Recognized::Bytes;
    }
    // Detection needs evidence: below four chars any byte pair is as likely
    // binary as text, so short inputs stay raw.
    if raw.len() < 8 {
        return Recognized::Bytes;
    }
    // Bytes that are four in five printable ASCII or whitespace are 8-bit
    // text with a stray byte, not 16-bit text: a pair of ASCII letters is a
    // CJK letter in UTF-16, and UTF-16 text in a Latin script is half NUL
    // bytes.
    // The share is compared in 64 bits, since four times the length passes a
    // 32-bit `usize` past 1 GiB.
    let printable = raw.iter().filter(|&&b| (0x20..0x7F).contains(&b) || matches!(b, b'\t' | b'\n' | b'\r')).count();
    if printable as u64 * 5 >= raw.len() as u64 * 4 {
        return Recognized::Bytes;
    }
    // ASCII null-parity names the byte order to try first: an ASCII char's
    // zero byte is at odd offsets in LE, even in BE. With a decisive margin
    // the order it names is the reading wherever the strict decode reads it,
    // whether or not the other order would read too; without one, or with no
    // ASCII signal (a spaceless non-Latin line), little-endian is tried
    // first, by convention. The other order is tried only where the first
    // refuses.
    let parity: utf16::NulParity = utf16::whole(raw);
    let favored = if parity.even > parity.odd.saturating_mul(4) { Encoding::Utf16Be } else { Encoding::Utf16Le };
    let other = if favored == Encoding::Utf16Le { Encoding::Utf16Be } else { Encoding::Utf16Le };
    let picked = utf16::strict(raw, favored).map(|decoded| (favored, decoded)).or_else(|| utf16::strict(raw, other).map(|decoded| (other, decoded)));
    // A binary of one repeated unit decodes strictly too, and so does a
    // text read in the byte order it was not written in: the text the
    // strict decode gives must read as text.
    match picked {
        Some((encoding, decoded)) if crate::measured::decoded_reads_as_text(&decoded.text) => Recognized::Utf16(encoding, 0, Box::new(decoded)),
        _ => Recognized::Bytes,
    }
}

/// `text`, UTF-8, in `encoding`: as it is for UTF-8, and read as a string
/// reads UTF-8, each ill-formed part one U+FFFD, for the others.
#[must_use]
pub(crate) fn encode(text: &[u8], encoding: Encoding) -> Cow<'_, [u8]> {
    let chars = || String::from_utf8_lossy(text);
    match encoding {
        Encoding::Utf8 => Cow::Borrowed(text),
        Encoding::Utf16Le => Cow::Owned(chars().encode_utf16().flat_map(u16::to_le_bytes).collect()),
        Encoding::Utf16Be => Cow::Owned(chars().encode_utf16().flat_map(u16::to_be_bytes).collect()),
        Encoding::Utf32Le => Cow::Owned(chars().chars().flat_map(|c| u32::from(c).to_le_bytes()).collect()),
        Encoding::Utf32Be => Cow::Owned(chars().chars().flat_map(|c| u32::from(c).to_be_bytes()).collect()),
    }
}

/// A stretch of an input's bytes and the UTF-8 text it decodes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Run {
    /// Bytes that are their own text, offset for offset.
    Same(usize),
    /// A code unit, a surrogate pair, an ill-formed part of UTF-8 or the
    /// trailing part of a unit, `bytes` long, and the `text` bytes it
    /// decodes to whole; no offset of the text is inside them.
    Unit { bytes: usize, text: usize },
}

impl Run {
    fn bytes(self) -> usize {
        match self {
            Run::Same(n) | Run::Unit { bytes: n, .. } => n,
        }
    }

    fn text(self) -> usize {
        match self {
            Run::Same(n) | Run::Unit { text: n, .. } => n,
        }
    }
}

/// The runs an input's bytes past its mark make, from `at` on: in
/// `encoding` as [`decode_units`] reads them, and with `lossy` UTF-8 read as
/// a string reads it, each ill-formed part one U+FFFD.
struct Runs<'a> {
    units: &'a [u8],
    encoding: Encoding,
    lossy: bool,
    at: usize,
}

impl Iterator for Runs<'_> {
    type Item = Run;

    fn next(&mut self) -> Option<Run> {
        let rest = &self.units[self.at..];
        let run = match self.encoding {
            _ if rest.is_empty() => return None,
            Encoding::Utf8 if !self.lossy => Run::Same(rest.len()),
            Encoding::Utf8 => match rest.utf8_chunks().next() {
                Some(chunk) if chunk.valid().is_empty() => {
                    Run::Unit { bytes: chunk.invalid().len(), text: char::REPLACEMENT_CHARACTER.len_utf8() }
                }
                Some(chunk) => Run::Same(chunk.valid().len()),
                None => return None,
            },
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let order = if self.encoding == Encoding::Utf16Le { u16::from_le_bytes } else { u16::from_be_bytes };
                let unit = |i: usize| rest.get(i..i + 2).map(|c| order([c[0], c[1]]));
                let high = |u: u16| (0xD800..0xDC00).contains(&u);
                let low = |u: u16| (0xDC00..0xE000).contains(&u);
                match unit(0) {
                    None => Run::Unit { bytes: rest.len(), text: 0 },
                    Some(u) if high(u) && unit(2).is_some_and(low) => Run::Unit { bytes: 4, text: 4 },
                    Some(u) => Run::Unit {
                        bytes: 2,
                        text: char::from_u32(u32::from(u)).map_or(char::REPLACEMENT_CHARACTER.len_utf8(), char::len_utf8),
                    },
                }
            }
            Encoding::Utf32Le | Encoding::Utf32Be => {
                let order = if self.encoding == Encoding::Utf32Le { u32::from_le_bytes } else { u32::from_be_bytes };
                match rest.first_chunk::<4>() {
                    None => Run::Unit { bytes: rest.len(), text: 0 },
                    Some(c) => Run::Unit { bytes: 4, text: char::from_u32(order(*c)).map_or(0, char::len_utf8) },
                }
            }
        };
        self.at += run.bytes();
        Some(run)
    }
}

/// The stretches of `units`, an input's bytes past its mark, as
/// [`decode_units`] reads them in `encoding`: each stretch's length among the
/// bytes, the length of the text it decodes to, and whether the bytes are
/// their own text, offset for offset.
pub(crate) fn stretches(units: &[u8], encoding: Encoding) -> impl Iterator<Item = (usize, usize, bool)> + '_ {
    Runs { units, encoding, lossy: false, at: 0 }.map(|run| match run {
        Run::Same(n) => (n, n, true),
        Run::Unit { bytes, text } => (bytes, text, false),
    })
}

/// Maps offsets in an input's decoded text to offsets among its bytes past
/// the mark, in one walk over the bytes; the offsets are asked for in
/// ascending order.
pub(crate) struct Places<'a> {
    runs: Runs<'a>,
    /// The run the walk is at the start of, while one is left.
    run: Option<Run>,
    /// Where that run starts, among the bytes and in the text.
    byte: usize,
    text: usize,
}

impl<'a> Places<'a> {
    /// The offsets of the text that `units`, an input's bytes past its mark, make
    /// in `encoding`; with `lossy`, of that text read as a string reads
    /// UTF-8, each ill-formed part one U+FFFD.
    #[must_use]
    pub(crate) fn new(units: &'a [u8], encoding: Encoding, lossy: bool) -> Self {
        let mut runs = Runs { units, encoding, lossy, at: 0 };
        let run = runs.next();
        Places { runs, run, byte: 0, text: 0 }
    }

    /// The first byte whose text starts at `offset`: ahead of any unit that
    /// decodes to nothing there.
    pub(crate) fn earliest(&mut self, offset: usize) -> usize {
        self.find(offset, false)
    }

    /// The last byte whose text starts at `offset`: past every unit that
    /// decodes to nothing there.
    pub(crate) fn latest(&mut self, offset: usize) -> usize {
        self.find(offset, true)
    }

    fn find(&mut self, offset: usize, past_empty: bool) -> usize {
        while let Some(run) = self.run {
            let inside = offset > self.text && offset < self.text + run.text();
            if inside {
                return match run {
                    Run::Same(_) => self.byte + (offset - self.text),
                    Run::Unit { .. } => self.byte,
                };
            }
            let passed = offset > self.text || (past_empty && offset == self.text && run.text() == 0);
            if !passed {
                return self.byte;
            }
            self.byte += run.bytes();
            self.text += run.text();
            self.run = self.runs.next();
        }
        self.byte
    }
}

/// The UTF-8 text of `raw`, code units in `encoding` read from past any
/// mark, as [`decode`] reads a marked input: UTF-16 with an unpaired
/// surrogate read as U+FFFD, UTF-32 with a value that is not a character
/// dropped, and a trailing part of a unit dropped.
#[must_use]
pub fn decode_units(raw: &[u8], encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => raw.to_vec(),
        Encoding::Utf16Le => crate::utf16_simd::text(raw, false).into_bytes(),
        Encoding::Utf16Be => crate::utf16_simd::text(raw, true).into_bytes(),
        Encoding::Utf32Le => utf32_text(raw, u32::from_le_bytes),
        Encoding::Utf32Be => utf32_text(raw, u32::from_be_bytes),
    }
}

/// The UTF-8 text of `raw`, UTF-32 code units in the byte order `unit`
/// reads, a value that is not a character dropped and a trailing part of a unit
/// dropped. Each byte order is its own loop, so `unit` is inlined.
fn utf32_text(raw: &[u8], unit: impl Fn([u8; 4]) -> u32) -> Vec<u8> {
    raw.as_chunks::<4>().0.iter().filter_map(|c| char::from_u32(unit(*c))).collect::<String>().into_bytes()
}

/// The encoding a byte order mark declares an input to be in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    /// UTF-8, declared by its mark or by the absence of any: the bytes are
    /// the text.
    #[default]
    Utf8,
    Utf16Le,
    Utf16Be,
    Utf32Le,
    Utf32Be,
}

impl Encoding {
    /// The encoding `opening`, an input's first bytes, declares by a byte
    /// order mark, and how many bytes the mark takes; UTF-8 and none where it
    /// opens with no mark. UTF-32 LE is read before UTF-16 LE, whose mark it
    /// extends, as [`decode`] reads them.
    #[must_use]
    pub fn declared(opening: &[u8]) -> (Encoding, usize) {
        if opening.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
            (Encoding::Utf32Le, 4)
        } else if opening.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
            (Encoding::Utf32Be, 4)
        } else if opening.starts_with(&[0xFF, 0xFE]) {
            (Encoding::Utf16Le, 2)
        } else if opening.starts_with(&[0xFE, 0xFF]) {
            (Encoding::Utf16Be, 2)
        } else if opening.starts_with(&[0xEF, 0xBB, 0xBF]) {
            (Encoding::Utf8, 3)
        } else {
            (Encoding::Utf8, 0)
        }
    }

    /// How many bytes one code unit of this encoding takes.
    #[must_use]
    pub fn unit_width(self) -> usize {
        match self {
            Encoding::Utf8 => 1,
            Encoding::Utf16Le | Encoding::Utf16Be => 2,
            Encoding::Utf32Le | Encoding::Utf32Be => 4,
        }
    }

    /// The bytes of the code unit that is a newline in this encoding.
    #[must_use]
    pub fn newline(self) -> &'static [u8] {
        match self {
            Encoding::Utf8 => b"\n",
            Encoding::Utf16Le => &[0x0A, 0x00],
            Encoding::Utf16Be => &[0x00, 0x0A],
            Encoding::Utf32Le => &[0x0A, 0x00, 0x00, 0x00],
            Encoding::Utf32Be => &[0x00, 0x00, 0x00, 0x0A],
        }
    }
}

/// How many UTF-16 code units the UTF-8 text `text` makes: one for each
/// character, and a second for one beyond the Basic Multilingual Plane,
/// whose four-byte form is the only one opening with a byte at or above
/// 0xF0. What a surface that indexes text in UTF-16, as PowerShell's strings
/// are indexed, uses to place a window of a longer text.
#[must_use]
pub fn utf16_units(text: &[u8]) -> usize {
    crate::cut_simd::utf16_units(text)
}

/// The UTF-16 code units of `text` a byte at a step, the reference against
/// which [`crate::cut_simd::utf16_units`] is checked.
#[cfg(test)]
pub(crate) fn utf16_units_a_byte_a_step(text: &[u8]) -> usize {
    text.iter().map(|&b| usize::from((b & 0xC0) != 0x80) + usize::from(b >= 0xF0)).sum()
}

/// How much of `bytes` ends on a whole UTF-8 character: all of it, or all
/// but the opening of a character whose remaining bytes have not arrived. A
/// character is at most four bytes, so one still arriving opens in the last
/// three.
#[must_use]
pub fn complete_prefix(bytes: &[u8]) -> usize {
    for back in 1..=bytes.len().min(3) {
        let at = bytes.len() - back;
        let width = match bytes[at] {
            0x80..=0xBF => continue,
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        return if width > back { at } else { bytes.len() };
    }
    bytes.len()
}

/// The first byte of the character that byte `b` of `text` is part of: `b`
/// itself where a character begins there or the text ends. Bytes that are no
/// UTF-8 are characters too, each run of them that
/// [`String::from_utf8_lossy`] shows as one U+FFFD.
#[must_use]
pub fn char_start(text: &[u8], b: usize) -> usize {
    let continues = |at: usize| text[at] & 0xC0 == 0x80;
    if b == 0 || b >= text.len() || !continues(b) {
        return b;
    }
    // A character has at most four bytes, so one that goes on at `b` begins
    // in the three bytes ahead of it.
    match (b.saturating_sub(3)..b).rev().find(|&at| !continues(at)) {
        Some(lead) if char_end(text, lead) > b => lead,
        _ => b,
    }
}

/// Where the character that begins at byte `b` of `text` ends, bytes that are
/// no UTF-8 read as [`char_start`] reads them; the text's length where `b` is
/// at its end.
#[must_use]
pub fn char_end(text: &[u8], b: usize) -> usize {
    let rest = &text[b.min(text.len())..];
    if rest.first().is_none_or(u8::is_ascii) {
        return text.len().min(b + 1);
    }
    let Some(opening) = rest[..rest.len().min(4)].utf8_chunks().next() else {
        return text.len();
    };
    match opening.valid().chars().next() {
        Some(c) => b + c.len_utf8(),
        None => b + opening.invalid().len(),
    }
}

/// What a surface counts the offsets it hands back in: the unit its own
/// strings are indexed by, so an offset cuts the caller's own text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OffsetUnit {
    /// UTF-8 bytes, as the command line and Rust count them.
    #[default]
    Bytes,
    /// Unicode code points, as a Python `str` is indexed.
    CodePoints,
    /// UTF-16 code units, as a .NET string is indexed.
    Utf16,
}

impl OffsetUnit {
    /// How many of this unit the UTF-8 text `text` has. A character cut by
    /// the end of `text` counts in full, in the piece it opens in.
    #[must_use]
    pub fn count(self, text: &[u8]) -> usize {
        match self {
            OffsetUnit::Bytes => text.len(),
            OffsetUnit::CodePoints => text.iter().filter(|&&b| (b & 0xC0) != 0x80).count(),
            OffsetUnit::Utf16 => utf16_units(text),
        }
    }

    /// [`OffsetUnit::count`] for bytes that can be other than UTF-8: how many
    /// of this unit [`String::from_utf8_lossy`] of them has, where each run of
    /// bytes that is no character is one U+FFFD; in bytes, their own number.
    #[must_use]
    pub fn count_lossy(self, bytes: &[u8]) -> usize {
        if self == OffsetUnit::Bytes {
            return bytes.len();
        }
        let (mut rest, mut units) = (bytes, 0);
        while let Err(broken) = std::str::from_utf8(rest) {
            let (text, after) = rest.split_at(broken.valid_up_to());
            units += self.count(text) + 1;
            // A character that the bytes end inside has no length of its own.
            rest = &after[broken.error_len().unwrap_or(after.len())..];
        }
        units + self.count(rest)
    }
}

/// Byte offsets of a text read in one [`OffsetUnit`]. The cursor moves from
/// the offset last asked to the next, forward or back, counting only the
/// bytes between, so a scan's matches in order cost one pass over the text; a
/// text counted in bytes, or holding only ASCII, is its own offsets. Bytes
/// that are no UTF-8 count as the U+FFFD that [`String::from_utf8_lossy`]
/// shows them as.
#[derive(Clone, Debug)]
pub struct Offsets<'a> {
    text: &'a [u8],
    unit: OffsetUnit,
    /// Whether every byte offset is its own offset in the unit.
    plain: bool,
    /// Whether some of the bytes are no UTF-8.
    broken: bool,
    /// The byte offset last asked, and its offset in the unit.
    byte: usize,
    at: usize,
}

impl<'a> Offsets<'a> {
    /// The offsets of `text` in `unit`, counted from its first byte.
    #[must_use]
    pub fn new(text: &'a [u8], unit: OffsetUnit) -> Self {
        let plain = unit == OffsetUnit::Bytes || text.is_ascii();
        let broken = !plain && std::str::from_utf8(text).is_err();
        Offsets { text, unit, plain, broken, byte: 0, at: 0 }
    }

    /// The unit in which these offsets are counted.
    #[must_use]
    pub fn unit(&self) -> OffsetUnit {
        self.unit
    }

    /// How many of the unit are between two characters' offsets.
    fn between(&self, start: usize, end: usize) -> usize {
        let bytes = &self.text[start..end];
        if self.broken { self.unit.count_lossy(bytes) } else { self.unit.count(bytes) }
    }

    /// The offset of byte offset `b` in this unit. Counted in code points or
    /// UTF-16 units, a byte inside a character takes the character's offset,
    /// and the text's end is at the text's length.
    pub fn at(&mut self, b: usize) -> usize {
        if self.plain {
            return b;
        }
        let b = char_start(self.text, b);
        if b >= self.byte {
            self.at += self.between(self.byte, b);
        } else {
            self.at -= self.between(b, self.byte);
        }
        self.byte = b;
        self.at
    }
}

/// Whether `bytes` could still grow into a longer byte order mark than the
/// one in them, so the encoding they declare is not decided yet.
pub(crate) fn opens_a_longer_mark(bytes: &[u8]) -> bool {
    const MARKS: [&[u8]; 5] =
        [&[0xFF, 0xFE, 0x00, 0x00], &[0x00, 0x00, 0xFE, 0xFF], &[0xFF, 0xFE], &[0xFE, 0xFF], &[0xEF, 0xBB, 0xBF]];
    MARKS.iter().any(|mark| mark.len() > bytes.len() && mark.starts_with(bytes))
}

/// A decoder for an input that arrives a piece at a time, as a file followed
/// while it grows does: each piece decoded by the encoding the input's mark
/// declared, as [`decode`] decodes a whole input, with a code unit or a
/// surrogate pair cut between two pieces held until the rest arrives. An
/// input with no mark passes through as the bytes it is.
#[derive(Clone, Debug, Default)]
pub struct Incremental {
    /// The encoding, once the input's opening bytes have declared it.
    encoding: Option<Encoding>,
    /// Bytes not yet decoded: a mark still arriving, or a unit or a pair
    /// still incomplete.
    held: Vec<u8>,
}

impl Incremental {
    /// A decoder for an input read from its first byte, which learns the
    /// encoding from the mark the input opens with.
    #[must_use]
    pub fn from_start() -> Self {
        Incremental { encoding: None, held: Vec::new() }
    }

    /// A decoder for an input read from past its mark, in the encoding the
    /// mark declared.
    #[must_use]
    pub fn after(encoding: Encoding) -> Self {
        Incremental { encoding: Some(encoding), held: Vec::new() }
    }

    /// A decoder for what an input gains after its first `read` bytes, which
    /// were read in `encoding`. An input that was still empty then has
    /// declared no encoding, so its first bytes are read for a mark.
    #[must_use]
    pub fn resuming(encoding: Encoding, read: usize) -> Self {
        if read == 0 { Incremental::from_start() } else { Incremental::after(encoding) }
    }

    /// [`Self::decode`] up to the last whole character: where the piece ends
    /// inside a UTF-8 character, its first bytes wait for the next piece, so
    /// the characters of the texts given add up to those of the input.
    pub fn decode_whole(&mut self, piece: &[u8]) -> Vec<u8> {
        let mut text = self.decode(piece);
        if self.encoding == Some(Encoding::Utf8) {
            self.held = text.split_off(complete_prefix(&text));
        }
        text
    }

    /// The text of `piece`, the input's next bytes, in UTF-8; what cannot be
    /// decoded until more arrives is held for the next piece.
    pub fn decode(&mut self, piece: &[u8]) -> Vec<u8> {
        self.held.extend_from_slice(piece);
        let encoding = match self.encoding {
            Some(e) => e,
            None => {
                if opens_a_longer_mark(&self.held) {
                    return Vec::new();
                }
                let (e, mark) = Encoding::declared(&self.held);
                self.held.drain(..mark);
                self.encoding = Some(e);
                e
            }
        };
        match encoding {
            Encoding::Utf8 => std::mem::take(&mut self.held),
            Encoding::Utf16Le => self.take_utf16(false),
            Encoding::Utf16Be => self.take_utf16(true),
            Encoding::Utf32Le | Encoding::Utf32Be => {
                let taken = self.held.len() / 4 * 4;
                let text = decode_units(&self.held[..taken], encoding);
                self.held.drain(..taken);
                text
            }
        }
    }

    /// The text of the whole UTF-16 code units held, in the byte order
    /// `big_endian` names, less a high surrogate ending them, which waits for
    /// the low one.
    fn take_utf16(&mut self, big_endian: bool) -> Vec<u8> {
        let (units, _) = self.held.as_chunks::<2>();
        let last = units.last().map(|c| if big_endian { u16::from_be_bytes(*c) } else { u16::from_le_bytes(*c) });
        let taken = units.len() - usize::from(last.is_some_and(|u| (0xD800..0xDC00).contains(&u)));
        let text = crate::utf16_simd::text(&self.held[..taken * 2], big_endian).into_bytes();
        self.held.drain(..taken * 2);
        text
    }

    /// The text of what is still held once the input has ended, read as
    /// [`decode`] reads the end of a whole input: a surrogate still waiting
    /// for its pair is U+FFFD, a part of a unit is dropped, and an input too
    /// short to have declared its encoding is decoded whole.
    pub fn finish(&mut self) -> Vec<u8> {
        let held = std::mem::take(&mut self.held);
        match self.encoding {
            Some(encoding) => decode_units(&held, encoding),
            None => decode(held),
        }
    }
}

/// A coarse script bucket for a letter: major scripts get one bucket across
/// their blocks (CJK spans many blocks, Latin several), and anything rarer
/// falls to a 2048-codepoint superblock - fine enough that binary-decoded
/// letter sprays land in many buckets, coarse enough that one language's
/// text lands in one. Script coherence is read over every script-bearing
/// char - letters and script-specific punctuation or marks - so gibberish
/// like "Syriac punct + Samaritan letter + CJK letter" cannot pass on its
/// letters alone; ASCII, whitespace, and pan-script punctuation (general and
/// CJK punctuation, fullwidth forms, currency) are Common and exempt.
fn script_bucket(c: char) -> u32 {
    let cp = c as u32;
    match cp {
        0x0041..=0x024F | 0x1E00..=0x1EFF => 1,               // Latin + extensions
        0x0370..=0x03FF | 0x1F00..=0x1FFF => 2,               // Greek
        0x0400..=0x052F => 3,                                 // Cyrillic
        0x0530..=0x058F => 4,                                 // Armenian
        0x0590..=0x05FF => 5,                                 // Hebrew
        0x0600..=0x077F | 0x08A0..=0x08FF => 6,               // Arabic
        0x0900..=0x0DFF => 7 + ((cp - 0x0900) >> 7),          // Indic, one per block
        0x0E00..=0x0E7F => 30,                                // Thai
        0x0E80..=0x0EFF => 31,                                // Lao
        0x0F00..=0x0FFF => 32,                                // Tibetan
        0x1000..=0x109F => 33,                                // Myanmar
        0x10A0..=0x10FF => 34,                                // Georgian
        0x1200..=0x139F => 35,                                // Ethiopic
        0x3040..=0x30FF | 0x31F0..=0x31FF => 36,              // Kana
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7FF => 37, // Hangul
        0x2E80..=0x2FDF | 0x3400..=0x9FFF | 0xF900..=0xFAFF => 38, // CJK
        _ => 1000 + (cp >> 11),                               // rare: superblock
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16le(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }
    fn utf16be(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_be_bytes).collect()
    }

    #[test]
    fn boms_select_the_encoding() {
        let text = "hi \u{4E2D}\u{6587}"; // "hi 中文"
        let mut le = vec![0xFF, 0xFE];
        le.extend(utf16le(text));
        assert_eq!(decode(le), text.as_bytes());
        let mut be = vec![0xFE, 0xFF];
        be.extend(utf16be(text));
        assert_eq!(decode(be), text.as_bytes());
        let mut u8bom = vec![0xEF, 0xBB, 0xBF];
        u8bom.extend(text.as_bytes());
        assert_eq!(decode(u8bom), text.as_bytes());
        let mut u32le = vec![0xFF, 0xFE, 0x00, 0x00];
        u32le.extend(text.chars().flat_map(|c| (c as u32).to_le_bytes()));
        assert_eq!(decode(u32le), text.as_bytes());
        let mut u32be = vec![0x00, 0x00, 0xFE, 0xFF];
        u32be.extend(text.chars().flat_map(|c| (c as u32).to_be_bytes()));
        assert_eq!(decode(u32be), text.as_bytes());
    }

    #[test]
    fn bomless_utf16_ascii_both_endians() {
        // ASCII text without a BOM: the null-parity signal is decisive.
        let text = "call f(42) ok\n";
        assert_eq!(decode(utf16le(text)), text.as_bytes());
        assert_eq!(decode(utf16be(text)), text.as_bytes());
    }

    #[test]
    fn bomless_utf16_cjk() {
        // CJK with ordinary whitespace: the newline's null byte still betrays
        // the endianness, and eight letters of one script are the evidence a
        // reading with no ASCII signal needs.
        let text = "\u{4E2D}\u{6587}\u{5206}\u{8BCD}\u{7CFB}\u{7EDF}\u{6D4B}\u{8BD5} ok\n";
        assert_eq!(decode(utf16le(text)), text.as_bytes());
        assert_eq!(decode(utf16be(text)), text.as_bytes());
        // A spaceless non-Latin line has no ASCII signal: LE by convention.
        let pure = "\u{4E2D}\u{6587}\u{5206}\u{8BCD}\u{7CFB}\u{7EDF}\u{6D4B}\u{8BD5}";
        assert_eq!(decode(utf16le(pure)), pure.as_bytes());
        // Four letters of one script are what a short binary header lands on
        // by chance, so they are not a reading.
        let four = "\u{4E2D}\u{6587}\u{5206}\u{8BCD}";
        assert_eq!(decode(utf16le(four)), utf16le(four));
        assert_eq!(decode(b"P4 1 1 \0".to_vec()), b"P4 1 1 \0");
        // Pairs of ASCII letters are CJK letters in UTF-16, so bytes that
        // are four in five printable ASCII are 8-bit text with a stray byte.
        assert_eq!(decode(b"\x89HDF_silolibinfo".to_vec()), b"\x89HDF_silolibinfo");
    }

    #[test]
    fn a_mark_runs_as_far_as_its_text_decodes() {
        let mut le = vec![0xFF, 0xFE];
        le.extend(utf16le("hi"));
        assert_eq!(marked_extent(&le), Some(6));
        le.extend([0x00, 0x00, 0x01, 0x02]);
        assert_eq!(marked_extent(&le), Some(6), "a NUL character ends the text");
        let mut be = vec![0xFE, 0xFF];
        be.extend(utf16be("ok\n"));
        be.push(0x00);
        assert_eq!(marked_extent(&be), Some(8), "a trailing byte is not a unit");
        let mut u8bom = vec![0xEF, 0xBB, 0xBF];
        u8bom.extend(b"abc\xFFdef");
        assert_eq!(marked_extent(&u8bom), Some(6));
        assert_eq!(marked_extent(b"plain"), None);
    }

    #[test]
    fn utf8_and_ascii_pass_untouched() {
        for text in ["plain ascii", "caf\u{E9} \u{4E2D}\u{6587}", ""] {
            assert_eq!(decode(text.as_bytes().to_vec()), text.as_bytes());
        }
    }

    /// An input decoded a piece at a time, cut at every byte, reads as the
    /// whole input decoded at once, for every mark and none, with a pair of
    /// surrogates among the text.
    #[test]
    fn an_input_decoded_in_pieces_reads_as_the_whole_decoded_at_once() {
        let text = "a \u{4E2D}\u{6587} \u{1F600} line\nnext\n";
        let mut inputs: Vec<Vec<u8>> = Vec::new();
        let mut le = vec![0xFF, 0xFE];
        le.extend(utf16le(text));
        inputs.push(le);
        let mut be = vec![0xFE, 0xFF];
        be.extend(utf16be(text));
        inputs.push(be);
        let mut u32le = vec![0xFF, 0xFE, 0x00, 0x00];
        u32le.extend(text.chars().flat_map(|c| (c as u32).to_le_bytes()));
        inputs.push(u32le);
        let mut u32be = vec![0x00, 0x00, 0xFE, 0xFF];
        u32be.extend(text.chars().flat_map(|c| (c as u32).to_be_bytes()));
        inputs.push(u32be);
        let mut u8bom = vec![0xEF, 0xBB, 0xBF];
        u8bom.extend(text.as_bytes());
        inputs.push(u8bom);
        inputs.push(text.as_bytes().to_vec());
        for input in &inputs {
            for piece in 1..=5 {
                let mut decoder = Incremental::from_start();
                let mut out = Vec::new();
                for chunk in input.chunks(piece) {
                    out.extend(decoder.decode(chunk));
                }
                assert_eq!(out, decode(input.clone()), "{:02X?} in pieces of {piece}", &input[..4]);
            }
        }
        // Read from past its mark, an input decodes in the encoding the mark
        // declared.
        let mut decoder = Incremental::after(Encoding::Utf16Le);
        let body = utf16le(text);
        let mut out = decoder.decode(&body[..3]);
        out.extend(decoder.decode(&body[3..]));
        assert_eq!(out, text.as_bytes());
    }

    #[test]
    fn utf16_units_count_the_units_of_a_utf16_string() {
        for text in ["", "plain", "caf\u{E9}", "\u{4E2D}\u{6587}", "a\u{1F600}b\n", "\u{10FFFF}"] {
            assert_eq!(utf16_units(text.as_bytes()), text.encode_utf16().count(), "{text:?}");
        }
        let long = "ab \u{E9}\u{A0}\u{4E2D}\u{6587}\t\u{1F600}\u{10FFFF}\n".repeat(400);
        assert_eq!(utf16_units(long.as_bytes()), long.encode_utf16().count());
    }

    /// The code units the registers count are the ones a byte at a step
    /// counts: at every length to 700 from every offset to 3 over text of
    /// every UTF-8 width, over every byte value, and over bytes that count
    /// twice, more of them than a register's byte counters take before they
    /// are added out.
    #[test]
    fn utf16_units_count_as_a_byte_at_a_step_counts_them() {
        let mut bytes = "ab \u{E9}\u{A0}\u{4E2D}\u{6587}\t\u{1F600}\u{10FFFF}\n".repeat(60).into_bytes();
        bytes.extend((0..=255u8).cycle().take(1_000));
        for offset in 0..4 {
            for len in 0..=700 {
                let span = &bytes[offset..offset + len];
                assert_eq!(utf16_units(span), utf16_units_a_byte_a_step(span), "{len} bytes at {offset}");
            }
        }
        assert_eq!(utf16_units(&bytes), utf16_units_a_byte_a_step(&bytes));
        for len in [1_000, 1_001, 1_700, 2_048] {
            let span = &bytes[bytes.len() - len..];
            assert_eq!(utf16_units(span), utf16_units_a_byte_a_step(span), "the last {len} bytes");
        }
        let twice = vec![0xF4u8; 5_000];
        assert_eq!(utf16_units(&twice), utf16_units_a_byte_a_step(&twice));
        assert_eq!(utf16_units(&twice), 10_000);
    }

    #[test]
    fn each_unit_counts_what_its_strings_index_by() {
        for text in ["", "plain", "caf\u{E9}", "\u{4E2D}\u{6587}", "a\u{1F600}b\n", "\u{10FFFF}"] {
            let b = text.as_bytes();
            assert_eq!(OffsetUnit::Bytes.count(b), text.len(), "{text:?}");
            assert_eq!(OffsetUnit::CodePoints.count(b), text.chars().count(), "{text:?}");
            assert_eq!(OffsetUnit::Utf16.count(b), text.encode_utf16().count(), "{text:?}");
        }
    }

    #[test]
    fn offsets_read_the_same_in_either_direction() {
        let text = "\u{E9}\u{1F600} abc\n\u{4E2D}x";
        let b = text.as_bytes();
        let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([b.len()]).collect();
        for unit in [OffsetUnit::Bytes, OffsetUnit::CodePoints, OffsetUnit::Utf16] {
            let expect = |at: usize| unit.count(&b[..at]);
            let mut forward = Offsets::new(b, unit);
            for &at in &starts {
                assert_eq!(forward.at(at), expect(at), "{unit:?} forward at {at}");
            }
            let mut back = Offsets::new(b, unit);
            for &at in starts.iter().rev() {
                assert_eq!(back.at(at), expect(at), "{unit:?} back at {at}");
            }
        }
        // `abc` is at byte 7, code point 3 and UTF-16 unit 4.
        let at = text.find("abc").expect("abc is in the text");
        assert_eq!(Offsets::new(b, OffsetUnit::Bytes).at(at), 7);
        assert_eq!(Offsets::new(b, OffsetUnit::CodePoints).at(at), 3);
        assert_eq!(Offsets::new(b, OffsetUnit::Utf16).at(at), 4);
    }

    #[test]
    fn a_character_cut_between_pieces_is_kept_whole() {
        let text = "a\u{E9}\u{4E2D}\u{1F600}".as_bytes();
        for cut in 0..=text.len() {
            let head = &text[..cut];
            let whole = complete_prefix(head);
            assert!(std::str::from_utf8(&head[..whole]).is_ok(), "cut at {cut}");
            assert!(head.len() - whole < 4, "cut at {cut}");
        }
        assert_eq!(complete_prefix(text), text.len());
    }

    #[test]
    fn a_byte_inside_a_character_takes_the_characters_offset() {
        let b = "a\u{1F600}b".as_bytes();
        for inside in 2..5 {
            assert_eq!(Offsets::new(b, OffsetUnit::CodePoints).at(inside), 1, "code points at {inside}");
            assert_eq!(Offsets::new(b, OffsetUnit::Utf16).at(inside), 1, "UTF-16 at {inside}");
        }
        assert_eq!(Offsets::new(b, OffsetUnit::Bytes).at(3), 3);
    }

    #[test]
    fn bytes_that_are_no_text_have_the_offsets_of_the_text_that_shows_them() {
        // A character of each width; and a byte that begins none, one that
        // no character has, a form of two bytes that is refused, and a
        // character cut after one byte, two and three.
        let pieces: [&[u8]; 10] = [
            b"a",
            "\u{E9}".as_bytes(),
            "\u{4E2D}".as_bytes(),
            "\u{1F600}".as_bytes(),
            &[0x80],
            &[0xFF],
            &[0xC0, 0x80],
            &[0xC3],
            &[0xE4, 0xB8],
            &[0xF0, 0x9F, 0x98],
        ];
        let mut texts = vec![Vec::new()];
        for a in pieces {
            for b in pieces {
                texts.extend(pieces.map(|c| [a, b, c].concat()));
            }
        }
        for bytes in texts {
            let shown = String::from_utf8_lossy(&bytes).into_owned();
            let mut spans = Vec::new();
            let mut at = 0;
            while at < bytes.len() {
                let end = char_end(&bytes, at);
                spans.push(at..end);
                at = end;
            }
            assert_eq!(spans.len(), shown.chars().count(), "{bytes:02X?} shown as {shown:?}");
            for unit in [OffsetUnit::CodePoints, OffsetUnit::Utf16] {
                let mut offsets = Offsets::new(&bytes, unit);
                let mut units = 0;
                for (span, c) in spans.iter().zip(shown.chars()) {
                    for b in span.clone() {
                        assert_eq!(char_start(&bytes, b), span.start, "byte {b} of {bytes:02X?}");
                        assert_eq!(offsets.at(b), units, "{unit:?} at byte {b} of {bytes:02X?}");
                    }
                    units += unit.count(c.encode_utf8(&mut [0; 4]).as_bytes());
                }
                assert_eq!(offsets.at(bytes.len()), units, "{unit:?} at the end of {bytes:02X?}");
                assert_eq!(unit.count_lossy(&bytes), units, "{unit:?} of {bytes:02X?}");
                assert_eq!(offsets.at(0), 0, "{unit:?} back at the start of {bytes:02X?}");
            }
        }
    }

    #[test]
    fn binary_is_never_misread() {
        // Odd length: cannot be UTF-16.
        assert_eq!(decode(vec![0xFF, 0x00, 0xFF]), vec![0xFF, 0x00, 0xFF]);
        // Even length but decodes to control chars: stays raw.
        let ctl = vec![0x07, 0x00, 0x08, 0x00, 0x61, 0x00, 0x07, 0x00];
        assert_eq!(decode(ctl.clone()), ctl);
        // An unpaired surrogate: strict decode fails, stays raw.
        let surr = vec![0x00, 0xD8, 0x61, 0x00];
        assert_eq!(decode(surr.clone()), surr);
        // PNG-style header bytes: control-clean when read as UTF-16 LE, but
        // the letters spray across unrelated scripts - the coherence gate
        // keeps it raw.
        let png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        assert_eq!(decode(png.clone()), png);
        // Short binary below the evidence floor: stays raw.
        let tiny = vec![0x2D, 0x4E];
        assert_eq!(decode(tiny.clone()), tiny);
        // Longer structured binary (an LCG byte stream): stays raw.
        let mut x = 0x1234_5678_u32;
        let blob: Vec<u8> = (0..64)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect();
        assert_eq!(decode(blob.clone()), blob);
    }

    #[test]
    fn a_strict_decode_that_reads_as_data_stays_bytes() {
        // brotli's empty.compressed.18: 01 0B, then 00 58 16 over and over,
        // which a strict decode reads as UTF-16BE, three characters of three
        // scripts repeated; its text reads as data.
        let mut brotli = vec![0x01, 0x0B];
        for _ in 0..65_536 {
            brotli.extend_from_slice(&[0x00, 0x58, 0x16]);
        }
        assert!(utf16::strict(&brotli, Encoding::Utf16Be).is_some());
        assert_eq!(read_as(&brotli), (Encoding::Utf8, 0));
        assert_eq!(decode(brotli.clone()), brotli);
        // `<foo>`, U+0080, `</foo>` in UTF-16LE: its own byte order has a
        // control character, and its units read the other way are CJK, a
        // text the strict decode reads in the order it was not written in.
        let swapped = utf16le("<foo>\u{80}</foo>");
        assert!(utf16::strict(&swapped, Encoding::Utf16Le).is_none());
        assert!(utf16::strict(&swapped, Encoding::Utf16Be).is_some());
        assert_eq!(read_as(&swapped), (Encoding::Utf8, 0));
    }

    #[test]
    fn pixels_behind_a_mark_read_as_bytes() {
        // Near-white pixels open FF FE where the first one's blue is FE: a
        // mark, and behind it units of U+FFFF with no control character.
        let mut pixels = vec![0xFF, 0xFE];
        pixels.extend(std::iter::repeat_n(0xFF, 4096));
        assert_eq!(marked_extent(&pixels), Some(pixels.len()));
        assert_eq!(read_as(&pixels), (Encoding::Utf8, 0));
        assert_eq!(decode(pixels.clone()), pixels);
    }

    #[test]
    fn a_text_too_short_to_weigh_keeps_the_marks_reading() {
        // The mark alone, the mark and `{}`, and the mark and U+FFFF
        // repeated to one unit short of `MARKED_TEXT_WEIGHED_FROM`: each is
        // UTF-16 as its mark says.
        let mut short = vec![0xFF, 0xFE];
        short.extend(std::iter::repeat_n(0xFF, 2 * (crate::measured::MARKED_TEXT_WEIGHED_FROM - 1)));
        for marked in [vec![0xFF, 0xFE], [vec![0xFF, 0xFE], utf16le("{}")].concat(), short] {
            assert_eq!(read_as(&marked), (Encoding::Utf16Le, 2), "{marked:02X?}");
        }
    }

    #[test]
    fn prose_reads_as_utf16_without_a_mark_and_behind_one() {
        for prose in [
            "It was the best of times, it was the worst of times, it was the age of wisdom, it was the age of \
             foolishness, it was the epoch of belief, it was the epoch of incredulity.",
            "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している。",
            "道可道，非常道。名可名，非常名。無名天地之始；有名萬物之母。故常無欲，以觀其妙；常有欲，以觀其徼。此兩者，同出而異名，同謂之玄。玄之又玄，眾妙之門。",
        ] {
            assert_eq!(read_as(&utf16le(prose)), (Encoding::Utf16Le, 0), "{prose}");
            assert_eq!(read_as(&utf16be(prose)), (Encoding::Utf16Be, 0), "{prose}");
            let mut marked = vec![0xFF, 0xFE];
            marked.extend(utf16le(prose));
            assert_eq!(read_as(&marked), (Encoding::Utf16Le, 2), "{prose}");
            assert_eq!(decode(marked), prose.as_bytes(), "{prose}");
        }
    }
}
