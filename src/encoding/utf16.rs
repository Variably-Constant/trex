//! UTF-16 code units decoded as a lattice reading.
//!
//! The units are cut into pieces of [`CHUNK`] bytes, each piece read on its
//! own core into the text its units make and what the rules of [`super`]
//! check in a decode - surrogates with no partner, control characters,
//! letters, scripts, and where the unit that ends a marked text's extent is -
//! and the pieces joined in order. The join settles the one thing a piece
//! cannot read alone, a surrogate pair cut between two pieces: a high
//! surrogate ending a piece and a low one opening the next wait for the join,
//! which reads them as the pair they are, or as the U+FFFD each is alone. The
//! pieces placed end to end then read as the whole decoded at once, as
//! [`String::from_utf16_lossy`] reads it.
//!
//! A piece is read from a unit boundary: every chunk starts an even number of
//! bytes into the units, and so does the piece past the last chunk. The
//! reading is a [`Monoid`] over pieces cut that way and not a [`Cut`], which
//! cuts at any byte: a piece cut inside a unit would read every unit after
//! it a byte off. [`NulParity`] is a [`Cut`]: it carries its length, so the
//! offsets of the piece after it keep their parity.
//!
//! The map back from the text to the units is kept a piece at a time: how
//! much text was made before the piece, how much before each run of
//! [`UNITS_A_RUN`] units inside it, and a code per unit saying what the unit
//! made, so a text offset is placed by two searches and a walk of at most
//! one run. The map takes a quarter of the units' bytes and 34 bytes per
//! chunk, where a list of stretches of equal units took 40 bytes per
//! stretch: 74 MB over the 24 MB of mixed prose that
//! `examples/what_a_split_text_lens_saves.rs` reads, 6.5 MB here.

use super::{Encoding, script_bucket};
use crate::lattice::{CHUNK, Cut, Monoid, per_chunk};

/// Code units in one chunk of units.
const UNITS_A_CHUNK: usize = CHUNK / 2;
/// Units in one run of a piece's map, the most a lookup walks.
const UNITS_A_RUN: usize = 64;
/// Runs in one chunk's map.
const RUNS_A_CHUNK: usize = UNITS_A_CHUNK / UNITS_A_RUN;
const _: () = assert!(CHUNK.is_multiple_of(2) && UNITS_A_CHUNK.is_multiple_of(UNITS_A_RUN), "a chunk is whole units and whole runs");
/// The code of a unit that opens a surrogate pair, which makes four bytes of
/// text from the pair's four; every other code is how many bytes the unit
/// made, one to three, or nothing for the unit that closes a pair.
const PAIR: u8 = 4;
/// The bytes U+FFFD takes in UTF-8, what a surrogate with no partner makes.
const REPLACEMENT_LEN: usize = 3;

fn is_high(unit: u16) -> bool {
    (0xD800..0xDC00).contains(&unit)
}

fn is_low(unit: u16) -> bool {
    (0xDC00..0xE000).contains(&unit)
}

/// The character a surrogate pair makes.
fn paired(high: u16, low: u16) -> char {
    let code = 0x1_0000 + ((u32::from(high) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
    char::from_u32(code).expect("a surrogate pair is a character")
}

/// Whether `c` belongs to every script and so says nothing about the text's:
/// ASCII, whitespace, and general, CJK and fullwidth punctuation and currency
/// signs. The whitespace beyond ASCII is the next line, no-break space and
/// Ogham space mark named here and the spaces inside the general and CJK
/// punctuation ranges, so the ranges are the whole of the test.
fn is_common(c: char) -> bool {
    c.is_ascii() || matches!(u32::from(c), 0x85 | 0xA0 | 0x1680 | 0x2000..=0x206F | 0x3000..=0x303F | 0xFF00..=0xFFEF | 0x20A0..=0x20CF)
}

/// Whether `c` is a control character other than tab, line feed and carriage
/// return: the two ranges of the Unicode control category.
fn is_disallowed_control(c: char) -> bool {
    let cp = u32::from(c);
    (cp < 0x20 && !matches!(cp, 0x09 | 0x0A | 0x0D)) || (0x7F..=0x9F).contains(&cp)
}

fn push_char(text: &mut Vec<u8>, c: char) {
    let mut buf = [0u8; 4];
    text.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
}

fn push_replacement(text: &mut Vec<u8>) {
    push_char(text, char::REPLACEMENT_CHARACTER);
}

/// Sets unit `unit`'s code in `codes`, a nibble per unit, the even unit in the
/// low nibble; a unit's code is set once.
fn set_code(codes: &mut [u8], unit: usize, code: u8) {
    codes[unit >> 1] |= code << ((unit & 1) << 2);
}

/// Zero bytes at even and at odd offsets of a span, by which the byte order of
/// UTF-16 text with no mark shows: an ASCII character's zero byte is at an odd
/// offset in little-endian, an even one in big-endian.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NulParity {
    /// The span's length, which says which offsets of the span after it are
    /// even.
    pub len: usize,
    pub even: usize,
    pub odd: usize,
}

impl Monoid for NulParity {
    fn identity() -> Self {
        NulParity::default()
    }

    fn join(&self, later: &Self) -> Self {
        let (even, odd) = if self.len & 1 == 0 { (later.even, later.odd) } else { (later.odd, later.even) };
        NulParity { len: self.len + later.len, even: self.even + even, odd: self.odd + odd }
    }
}

impl Cut for NulParity {
    fn of(bytes: &[u8]) -> Self {
        let (even, odd) = crate::cut_simd::nul_parity(bytes);
        NulParity { len: bytes.len(), even, odd }
    }
}

/// The zero bytes at even and at odd offsets, one pair of bytes per step: the
/// reference against which [`crate::cut_simd::nul_parity`] is checked.
#[cfg(test)]
pub(crate) fn nul_parity_a_pair_a_step(bytes: &[u8]) -> NulParity {
    let (pairs, rest) = bytes.as_chunks::<2>();
    let even = pairs.iter().filter(|c| c[0] == 0).count() + usize::from(rest.first() == Some(&0));
    let odd = pairs.iter().filter(|c| c[1] == 0).count();
    NulParity { len: bytes.len(), even, odd }
}

/// The reading `C` makes of the whole of `bytes`: its chunks read across the
/// cores and joined, with the bytes past the last whole chunk.
pub(crate) fn whole<C: Cut>(bytes: &[u8]) -> C {
    let chunks = per_chunk(bytes, C::of, C::identity());
    let tail = C::of(&bytes[chunks.len() * CHUNK..]);
    chunks.iter().fold(C::identity(), |all, chunk| all.join(chunk)).join(&tail)
}

/// What a decode reads of a piece of UTF-16 code units cut at unit
/// boundaries, its two edges aside: a low surrogate opening the piece and a
/// high surrogate ending it wait for the join with the pieces beside them,
/// and until then count for nothing here. Text offsets are counted from the
/// first settled unit's text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Utf16Cut {
    /// Bytes in the piece.
    pub len: usize,
    /// Bytes of text the settled units make.
    pub made: usize,
    /// A low surrogate opening the piece, waiting: part of a pair with a high
    /// surrogate ending the piece before, or U+FFFD alone.
    pub head_low: Option<u16>,
    /// A high surrogate ending the piece, waiting: part of a pair with a low
    /// surrogate opening the piece after, or U+FFFD alone.
    pub tail_high: Option<u16>,
    /// Surrogates with no partner, each read as U+FFFD.
    pub unpaired: usize,
    /// Control characters other than tab, line feed and carriage return.
    pub controls: usize,
    /// Characters made, the U+FFFD of an unpaired surrogate aside.
    pub chars: usize,
    /// Characters that are ASCII.
    pub ascii: usize,
    /// Whether a character is a letter.
    pub letter: bool,
    /// Characters in each script bucket of [`script_bucket`], the common ones
    /// aside, by bucket.
    pub scripts: Vec<(u32, usize)>,
    /// The first unit that is a control character other than tab, line feed
    /// and carriage return, or a surrogate with no partner, where the text a
    /// mark declares ends: how many bytes into the piece it is, and how many
    /// bytes of text come before it.
    pub first_disallowed: Option<(usize, usize)>,
}

impl Utf16Cut {
    /// Counts `c`, made from the unit `at` bytes into the piece.
    fn count(&mut self, c: char, at: usize) {
        self.chars += 1;
        if c.is_ascii() {
            self.ascii += 1;
        }
        if !self.letter && c.is_alphabetic() {
            self.letter = true;
        }
        if is_disallowed_control(c) {
            self.controls += 1;
            if self.first_disallowed.is_none() {
                self.first_disallowed = Some((at, self.made));
            }
        }
        if !is_common(c) {
            let bucket = script_bucket(c);
            match self.scripts.binary_search_by_key(&bucket, |&(b, _)| b) {
                Ok(k) => self.scripts[k].1 += 1,
                Err(k) => self.scripts.insert(k, (bucket, 1)),
            }
        }
        self.made += c.len_utf8();
    }

    /// Counts a surrogate with no partner, the unit `at` bytes into the piece,
    /// read as U+FFFD.
    fn count_unpaired(&mut self, at: usize) {
        self.unpaired += 1;
        if self.first_disallowed.is_none() {
            self.first_disallowed = Some((at, self.made));
        }
        self.made += REPLACEMENT_LEN;
    }

    /// The byte offset of the piece's last whole unit.
    fn last_unit(&self) -> usize {
        (self.len & !1) - 2
    }

    /// The reading with its edges settled as the ends of a whole input: a
    /// surrogate still waiting at either end is U+FFFD.
    fn finished(mut self) -> Self {
        if self.head_low.take().is_some() {
            self.unpaired += 1;
            self.made += REPLACEMENT_LEN;
            self.first_disallowed = Some((0, 0));
        }
        if self.tail_high.take().is_some() {
            let at = self.last_unit();
            self.count_unpaired(at);
        }
        self
    }

    /// Whether the piece contains a whole unit.
    fn has_units(&self) -> bool {
        self.len >= 2
    }
}

/// `a` and `b`, each sorted by bucket, merged with their counts summed.
fn merged(a: &[(u32, usize)], b: &[(u32, usize)]) -> Vec<(u32, usize)> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        match a[i].0.cmp(&b[j].0) {
            std::cmp::Ordering::Less => {
                out.push(a[i]);
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                out.push(b[j]);
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                out.push((a[i].0, a[i].1 + b[j].1));
                i += 1;
                j += 1;
            }
        }
    }
    out.extend_from_slice(&a[i..]);
    out.extend_from_slice(&b[j..]);
    out
}

impl Monoid for Utf16Cut {
    fn identity() -> Self {
        Utf16Cut::default()
    }

    fn join(&self, later: &Self) -> Self {
        // A piece with no whole unit, the identity or a lone byte ending an
        // input, leaves the other piece as it is, moved along by its bytes.
        if !self.has_units() {
            let mut out = later.clone();
            out.len += self.len;
            out.first_disallowed = later.first_disallowed.map(|(at, made)| (at + self.len, made));
            return out;
        }
        if !later.has_units() {
            let mut out = self.clone();
            out.len += later.len;
            return out;
        }
        let mut out = Utf16Cut {
            len: self.len + later.len,
            made: self.made,
            head_low: self.head_low,
            tail_high: later.tail_high,
            unpaired: self.unpaired + later.unpaired,
            controls: self.controls + later.controls,
            chars: self.chars + later.chars,
            ascii: self.ascii + later.ascii,
            letter: self.letter || later.letter,
            scripts: merged(&self.scripts, &later.scripts),
            first_disallowed: self.first_disallowed,
        };
        // The seam: a high surrogate ending this piece and a low one opening
        // the later are a pair; either alone is U+FFFD.
        match (self.tail_high, later.head_low) {
            (Some(high), Some(low)) => out.count(paired(high, low), self.last_unit()),
            (Some(_), None) => out.count_unpaired(self.last_unit()),
            (None, Some(_)) => out.count_unpaired(self.len),
            (None, None) => {}
        }
        if out.first_disallowed.is_none() {
            out.first_disallowed = later.first_disallowed.map(|(at, made)| (at + self.len, made + out.made));
        }
        out.made += later.made;
        out
    }
}

/// A piece of units read: its reading, the text its settled units make, a
/// code per unit saying what each made, and how much text comes before each run
/// of units, counted from the first settled unit's text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Piece {
    pub(crate) cut: Utf16Cut,
    text: Vec<u8>,
    codes: Vec<u8>,
    runs: Vec<u16>,
}

impl Piece {
    /// The text made so far, as a run's entry stores it: a chunk's units make
    /// three bytes each at most, which fits in sixteen bits.
    fn text_so_far(&self) -> u16 {
        u16::try_from(self.text.len()).expect("a chunk's text fits sixteen bits")
    }

    /// Reads unit `i`, `at` bytes into the piece, as a surrogate with no
    /// partner.
    fn replacement(&mut self, i: usize, at: usize) {
        self.cut.count_unpaired(at);
        push_replacement(&mut self.text);
        set_code(&mut self.codes, i, 3);
    }
}

/// `bytes`, code units in the byte order `unit` reads, from a unit boundary,
/// read as one piece; a trailing byte that is not a whole unit makes nothing.
/// A piece is a chunk at most, with a run entry for each run of a chunk; one
/// longer, which the tests of the laws read, has an entry for each run in it.
pub(crate) fn read_piece(bytes: &[u8], unit: impl Fn([u8; 2]) -> u16) -> Piece {
    // A piece that does not open with a run of plain ASCII is most often
    // text of another script, which the reading of one unit per step takes
    // as fast as any, so the runs are tried on registers only in a piece that
    // opens with one.
    let opens_plain = byte_order(&unit).is_some_and(|big| {
        bytes.as_chunks::<2>().0.first_chunk::<UNITS_A_RUN>().is_some_and(|run| {
            crate::utf16_simd::is_plain_ascii(unit(run[0]))
                && crate::utf16_simd::is_plain_ascii(unit(run[UNITS_A_RUN - 1]))
                && crate::utf16_simd::ascii_run(run, big).is_some()
        })
    });
    if opens_plain { read_piece_by::<true>(bytes, unit) } else { read_piece_by::<false>(bytes, unit) }
}

/// Whether `unit` reads a unit's high byte first; `None` where it reads
/// neither byte order.
fn byte_order(unit: &impl Fn([u8; 2]) -> u16) -> Option<bool> {
    match unit([0x34, 0x12]) {
        0x1234 => Some(false),
        0x3412 => Some(true),
        _neither => None,
    }
}

/// [`read_piece`] with every unit read one at a time: the reference against
/// which its reading of whole runs on registers is checked.
#[cfg(test)]
pub(crate) fn read_piece_a_unit_a_step(bytes: &[u8], unit: impl Fn([u8; 2]) -> u16) -> Piece {
    read_piece_by::<false>(bytes, unit)
}

/// [`read_piece`], a whole run of plain ASCII read on registers where
/// `RUNS_ON_REGISTERS`, and every other unit one at a time. The two are
/// two bodies, so the one with no runs on registers is the loop alone.
fn read_piece_by<const RUNS_ON_REGISTERS: bool>(bytes: &[u8], unit: impl Fn([u8; 2]) -> u16) -> Piece {
    let units = bytes.as_chunks::<2>().0;
    let n = units.len();
    let mut piece = Piece {
        cut: Utf16Cut { len: bytes.len(), ..Utf16Cut::default() },
        text: Vec::with_capacity(bytes.len()),
        codes: vec![0; n.div_ceil(2)],
        runs: vec![0; RUNS_A_CHUNK.max(n.div_ceil(UNITS_A_RUN))],
    };
    // The byte order, where runs are read on registers and `unit` reads one
    // of the two.
    let big = if RUNS_ON_REGISTERS { byte_order(&unit) } else { None };
    let mut i = 0;
    while i < n {
        if i % UNITS_A_RUN == 0 {
            piece.runs[i / UNITS_A_RUN] = piece.text_so_far();
            // A run of plain ASCII makes one byte per unit, each a character
            // that is ASCII, belongs to every script and is not a control
            // character the rules refuse, so nothing of the reading but these
            // counts moves. The
            // run's first and last units are tried before its registers are:
            // in text of another script one of the two ends most runs.
            if let Some(big) = big
                && let Some(run) = units[i..].first_chunk::<UNITS_A_RUN>()
                && crate::utf16_simd::is_plain_ascii(unit(run[0]))
                && crate::utf16_simd::is_plain_ascii(unit(run[UNITS_A_RUN - 1]))
                && let Some((text, letter)) = crate::utf16_simd::ascii_run(run, big)
            {
                piece.text.extend_from_slice(&text);
                piece.codes[i / 2..(i + UNITS_A_RUN) / 2].fill(0x11);
                piece.cut.chars += UNITS_A_RUN;
                piece.cut.ascii += UNITS_A_RUN;
                piece.cut.made += UNITS_A_RUN;
                piece.cut.letter |= letter;
                i += UNITS_A_RUN;
                continue;
            }
        }
        let u = unit(units[i]);
        let at = i * 2;
        if is_low(u) {
            if i == 0 {
                piece.cut.head_low = Some(u);
            } else {
                piece.replacement(i, at);
            }
            i += 1;
        } else if is_high(u) {
            if i + 1 == n {
                piece.cut.tail_high = Some(u);
                i += 1;
                continue;
            }
            let v = unit(units[i + 1]);
            if is_low(v) {
                let c = paired(u, v);
                piece.cut.count(c, at);
                push_char(&mut piece.text, c);
                set_code(&mut piece.codes, i, PAIR);
                let next = i + 1;
                if next % UNITS_A_RUN == 0 && next / UNITS_A_RUN < piece.runs.len() {
                    piece.runs[next / UNITS_A_RUN] = piece.text_so_far();
                }
                i += 2;
            } else {
                piece.replacement(i, at);
                i += 1;
            }
        } else {
            let c = char::from_u32(u32::from(u)).expect("a unit that is not a surrogate is a character");
            piece.cut.count(c, at);
            push_char(&mut piece.text, c);
            set_code(&mut piece.codes, i, u8::try_from(c.len_utf8()).expect("a character is four bytes at most"));
            i += 1;
        }
    }
    // The runs past the piece's units are set to its end, so no search lands
    // in one.
    let so_far = piece.text_so_far();
    for run in &mut piece.runs[n.div_ceil(UNITS_A_RUN)..] {
        *run = so_far;
    }
    piece
}

/// Where each byte of a decode's text came from among the units, a piece at
/// a time: how much text was made before each piece and after the last, how
/// much before each run of [`UNITS_A_RUN`] units of each piece, and a code
/// per unit saying what the unit made.
#[derive(Clone, Debug)]
pub struct Map {
    /// Bytes before the units: the byte order mark's.
    mark: usize,
    /// How many whole units the map covers.
    units: usize,
    made_before: Vec<usize>,
    runs: Vec<u16>,
    codes: Vec<u8>,
}

impl Map {
    fn code(&self, unit: usize) -> u8 {
        (self.codes[unit >> 1] >> ((unit & 1) << 2)) & 0xF
    }

    /// The bytes of the input, the mark counted, from which the text byte at
    /// `k` comes: a unit's two bytes, or a pair's four.
    #[must_use]
    pub fn span_of(&self, k: usize) -> (usize, usize) {
        let pieces = self.made_before.len() - 1;
        let p = (self.made_before.partition_point(|&m| m <= k) - 1).min(pieces.saturating_sub(1));
        let base = self.made_before[p];
        let runs = &self.runs[p * RUNS_A_CHUNK..(p + 1) * RUNS_A_CHUNK];
        let r = runs.partition_point(|&m| base + usize::from(m) <= k) - 1;
        let mut made = base + usize::from(runs[r]);
        let mut unit = p * UNITS_A_CHUNK + r * UNITS_A_RUN;
        while unit < self.units {
            let (width, read) = match self.code(unit) {
                PAIR => (4, 4),
                code => (usize::from(code), 2),
            };
            if width > 0 && made + width > k {
                let at = self.mark + unit * 2;
                return (at, at + read);
            }
            made += width;
            unit += 1;
        }
        let end = self.mark + self.units * 2;
        (end, end)
    }

    /// How many bytes the map takes in memory.
    #[must_use]
    pub fn size(&self) -> usize {
        std::mem::size_of_val(self.made_before.as_slice()) + std::mem::size_of_val(self.runs.as_slice()) + self.codes.len()
    }
}

/// UTF-16 units decoded: the text, the reading of the whole with its edges
/// settled, and the map back from the text to the units.
#[derive(Clone, Debug)]
pub(crate) struct Decoded {
    pub(crate) text: Vec<u8>,
    pub(crate) cut: Utf16Cut,
    pub(crate) map: Map,
}

/// `units`, the bytes past a mark of `mark` bytes, decoded as UTF-16 in the
/// byte order `encoding` names, its chunks read across the cores and joined.
///
/// # Panics
///
/// An `encoding` that is not UTF-16.
#[must_use]
pub(crate) fn decode(units: &[u8], encoding: Encoding, mark: usize) -> Decoded {
    match encoding {
        Encoding::Utf16Le => decode_with(units, mark, u16::from_le_bytes),
        Encoding::Utf16Be => decode_with(units, mark, u16::from_be_bytes),
        Encoding::Utf8 | Encoding::Utf32Le | Encoding::Utf32Be => panic!("{encoding:?} is not UTF-16"),
    }
}

fn decode_with(units: &[u8], mark: usize, unit: impl Fn([u8; 2]) -> u16 + Copy + Send + Sync) -> Decoded {
    let mut pieces = per_chunk(units, |chunk| read_piece(chunk, unit), Piece::default());
    pieces.push(read_piece(&units[pieces.len() * CHUNK..], unit));
    assemble(&pieces, mark)
}

/// What a piece's closing high surrogate makes, once the piece after it is
/// known.
#[derive(Clone, Copy)]
enum Tail {
    /// No high surrogate closes the piece.
    None,
    /// A pair with the low surrogate opening the piece after.
    Pair(char),
    /// U+FFFD, alone.
    Alone,
}

/// How a piece's edges settle against its neighbors, as [`Utf16Cut::join`]
/// settles them: what its opening low surrogate makes alone, and what its
/// closing high surrogate makes.
#[derive(Clone, Copy)]
struct Seam {
    /// Three bytes where the opening low surrogate pairs with nothing, else
    /// none.
    head_made: usize,
    tail: Tail,
}

/// The pieces of a decode, in order, placed end to end. One pass in order
/// settles each seam and places each piece's slot in the text; then every
/// piece writes its slot - the text its opening edge makes, its own text, the
/// text its closing edge makes - and its codes and runs, across the cores.
fn assemble(pieces: &[Piece], mark: usize) -> Decoded {
    let mut seams: Vec<Seam> = Vec::with_capacity(pieces.len());
    let mut made_before = Vec::with_capacity(pieces.len() + 1);
    let mut cut = Utf16Cut::identity();
    let mut made = 0;
    // A high surrogate ending the last piece with units, waiting, and that
    // piece's index.
    let mut pending: Option<(usize, u16)> = None;
    for (p, piece) in pieces.iter().enumerate() {
        cut = cut.join(&piece.cut);
        let mut head_made = 0;
        if piece.cut.has_units() {
            match (pending, piece.cut.head_low) {
                (Some((before, high)), Some(low)) => {
                    seams[before].tail = Tail::Pair(paired(high, low));
                    made += 4;
                }
                (Some((before, _)), None) => {
                    seams[before].tail = Tail::Alone;
                    made += REPLACEMENT_LEN;
                }
                (None, Some(_)) => head_made = REPLACEMENT_LEN,
                (None, None) => {}
            }
            pending = piece.cut.tail_high.map(|high| (p, high));
        }
        made_before.push(made);
        made += head_made + piece.text.len();
        seams.push(Seam { head_made, tail: Tail::None });
    }
    if let Some((before, _)) = pending {
        seams[before].tail = Tail::Alone;
        made += REPLACEMENT_LEN;
        // The pieces after it have no units, so no text: their positions
        // start after its replacement mark.
        for start in &mut made_before[before + 1..] {
            *start += REPLACEMENT_LEN;
        }
    }
    made_before.push(made);

    let mut text = vec![0u8; made];
    let mut codes = vec![0u8; pieces.iter().map(|p| p.codes.len()).sum()];
    let mut runs = vec![0u16; pieces.len() * RUNS_A_CHUNK];
    // Each piece's slot of the text, its codes and its runs, disjoint, so the
    // pieces write them at once.
    let mut slots: Vec<(&mut [u8], &mut [u8], &mut [u16])> = Vec::with_capacity(pieces.len());
    let (mut text_left, mut codes_left, mut runs_left) = (&mut text[..], &mut codes[..], &mut runs[..]);
    for (p, piece) in pieces.iter().enumerate() {
        let (slot, rest) = text_left.split_at_mut(made_before[p + 1] - made_before[p]);
        text_left = rest;
        let (code_slot, rest) = codes_left.split_at_mut(piece.codes.len());
        codes_left = rest;
        let (run_slot, rest) = runs_left.split_at_mut(RUNS_A_CHUNK);
        runs_left = rest;
        slots.push((slot, code_slot, run_slot));
    }
    let batch = slots.len().min(u32::MAX as usize) as u32;
    let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut slots, 1, |base, slots| {
        for (k, (slot, code_slot, run_slot)) in slots.iter_mut().enumerate() {
            let (piece, seam) = (&pieces[base + k], seams[base + k]);
            code_slot.copy_from_slice(&piece.codes);
            let mut at = 0;
            if seam.head_made > 0 {
                at += write_replacement(&mut slot[..]);
                set_code(code_slot, 0, 3);
            }
            slot[at..at + piece.text.len()].copy_from_slice(&piece.text);
            at += piece.text.len();
            match seam.tail {
                Tail::Pair(c) => {
                    c.encode_utf8(&mut slot[at..]);
                    set_code(code_slot, piece.cut.len / 2 - 1, PAIR);
                }
                Tail::Alone => {
                    write_replacement(&mut slot[at..]);
                    set_code(code_slot, piece.cut.len / 2 - 1, 3);
                }
                Tail::None => {}
            }
            // The runs after the first move along by what the opening edge
            // made, which is the first unit's own text; the first run starts
            // at the piece's start whatever it made.
            debug_assert_eq!(piece.runs.len(), RUNS_A_CHUNK, "a piece is a chunk at most");
            let head = u16::try_from(seam.head_made).expect("three bytes at most");
            for (r, (run, &made)) in run_slot.iter_mut().zip(&piece.runs).enumerate() {
                *run = if r == 0 { made } else { made + head };
            }
        }
    });
    let cut = cut.finished();
    debug_assert_eq!(cut.made, text.len(), "the reading counts the text made");
    let units = cut.len / 2;
    Decoded { text, cut, map: Map { mark, units, made_before, runs, codes } }
}

/// Writes U+FFFD at the start of `slot`: how many bytes it took.
fn write_replacement(slot: &mut [u8]) -> usize {
    char::REPLACEMENT_CHARACTER.encode_utf8(slot).len()
}

/// Whether the reading of a whole input passes the rules that a UTF-16 text
/// with no mark must meet, as [`super`] states them: no surrogate without a
/// partner, no control character beyond tab, line feed and carriage return,
/// a letter at least, script coherence, and ASCII four characters in five or
/// eight script-bearing characters that cohere.
fn passes(cut: &Utf16Cut) -> bool {
    if cut.unpaired > 0 || cut.controls > 0 || !cut.letter {
        return false;
    }
    let bucketed: usize = cut.scripts.iter().map(|&(_, n)| n).sum();
    if bucketed > 0 {
        let mut by_count: Vec<usize> = cut.scripts.iter().map(|&(_, n)| n).collect();
        by_count.sort_unstable_by(|a, b| b.cmp(a));
        // Evidence-scaled coherence: a short input can look two-script by
        // coincidence (an 8-byte PNG header reads as 2 CJK + 2 Gurmukhi
        // characters), so below 16 script-bearing characters the text must
        // be in a single script; with more evidence a second script is
        // allowed (bilingual documents).
        let allowed = if bucketed < 16 { 1 } else { 2 };
        let top: usize = by_count.iter().take(allowed).sum();
        if top * 100 < bucketed * 95 {
            return false;
        }
    }
    // Text in a Latin script shows itself in its ASCII, four characters in
    // five at least, the margin the null-parity rule asks for; text in
    // another script shows itself in eight script-bearing characters that
    // cohere. One to four letters of one script, which a short binary header
    // can have by chance, do not make a reading.
    !(cut.ascii * 5 < cut.chars * 4 && bucketed < 8)
}

/// `units` decoded as UTF-16 with no mark in the byte order `encoding`
/// names, where the whole passes the rules of [`passes`]; none where it does
/// not. The first chunk is read alone first: a surrogate with no partner or
/// a control character anywhere fails the whole, and binary has one within a
/// few units, so what is not text is refused before the cores are used.
///
/// # Panics
///
/// An `encoding` that is not UTF-16.
#[must_use]
pub(crate) fn strict(units: &[u8], encoding: Encoding) -> Option<Decoded> {
    if units.len() < 2 || units.len() & 1 == 1 {
        return None;
    }
    let opening = &units[..units.len().min(CHUNK)];
    let first = match encoding {
        Encoding::Utf16Le => read_piece(opening, u16::from_le_bytes),
        Encoding::Utf16Be => read_piece(opening, u16::from_be_bytes),
        Encoding::Utf8 | Encoding::Utf32Le | Encoding::Utf32Be => panic!("{encoding:?} is not UTF-16"),
    };
    if first.cut.unpaired > 0 || first.cut.controls > 0 || first.cut.head_low.is_some() {
        return None;
    }
    let decoded = decode(units, encoding, 0);
    passes(&decoded.cut).then_some(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str, encoding: Encoding) -> Vec<u8> {
        match encoding {
            Encoding::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Encoding::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            other => panic!("{other:?}"),
        }
    }

    fn bytes_of(units: &[u16], encoding: Encoding) -> Vec<u8> {
        match encoding {
            Encoding::Utf16Le => units.iter().flat_map(|&u| u.to_le_bytes()).collect(),
            Encoding::Utf16Be => units.iter().flat_map(|&u| u.to_be_bytes()).collect(),
            other => panic!("{other:?}"),
        }
    }

    /// Text of every UTF-8 width - ASCII, a no-break space, CJK letters and
    /// a surrogate pair in every line - over a little more than three chunks,
    /// `extra` units of filler first so the pairs move about the chunk edges.
    /// Its scripts cohere: the space is common, and the letters are CJK and
    /// the pair alone.
    fn mixed(extra: usize) -> String {
        let mut s = "x".repeat(extra);
        let line = "ab \u{A0}\u{4E2D}\u{6587}\t\u{1F600}\n";
        while s.encode_utf16().count() < UNITS_A_CHUNK * 3 + 7 {
            s.push_str(line);
        }
        s
    }

    /// Units of the letter `a` over a little more than three chunks, with
    /// CJK letters at 100 to 109: a base in which to plant surrogates and
    /// controls at known positions.
    fn plain() -> Vec<u16> {
        let mut units = vec![0x61u16; UNITS_A_CHUNK * 3 + 7];
        for unit in &mut units[100..110] {
            *unit = 0x4E2D;
        }
        units
    }

    /// Every file under the corpus that opens with a UTF-16 byte order mark:
    /// its path and the bytes after the mark.
    fn corpus_utf16() -> Vec<(std::path::PathBuf, Vec<u8>)> {
        fn walk(dir: &std::path::Path, found: &mut Vec<(std::path::PathBuf, Vec<u8>)>) {
            use std::io::Read;
            for entry in std::fs::read_dir(dir).expect("a corpus folder reads") {
                let path = entry.expect("a corpus entry reads").path();
                if path.is_dir() {
                    walk(&path, found);
                    continue;
                }
                let mut head = Vec::new();
                std::fs::File::open(&path).expect("a corpus file opens").take(4).read_to_end(&mut head).expect("a corpus file reads");
                // The UTF-32 mark opens with the little-endian UTF-16 one.
                if matches!(head.get(..2), Some([0xFF, 0xFE] | [0xFE, 0xFF])) && head.get(2..) != Some(&[0, 0][..]) {
                    let units = std::fs::read(&path).expect("a corpus file reads")[2..].to_vec();
                    found.push((path, units));
                }
            }
        }
        let root = match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        };
        let mut found = Vec::new();
        walk(&root, &mut found);
        found
    }

    /// `bytes` read as a piece with its whole runs of plain ASCII on
    /// registers and read one unit per step are one piece, every field, in
    /// either byte order, and so with a byte past the last whole unit.
    fn reads_alike(bytes: &[u8], what: &str) {
        let mut odd = bytes.to_vec();
        odd.push(0x41);
        for (order, unit) in [("little", u16::from_le_bytes as fn([u8; 2]) -> u16), ("big", u16::from_be_bytes)] {
            assert_eq!(read_piece(bytes, unit), read_piece_a_unit_a_step(bytes, unit), "{what}, {order}-endian");
            assert_eq!(read_piece(&odd, unit), read_piece_a_unit_a_step(&odd, unit), "{what} and a byte, {order}-endian");
            // The body with runs on registers, whatever the piece opens with.
            assert_eq!(read_piece_by::<true>(bytes, unit), read_piece_a_unit_a_step(bytes, unit), "{what}, {order}-endian, runs on registers");
            assert_eq!(read_piece_by::<true>(&odd, unit), read_piece_a_unit_a_step(&odd, unit), "{what} and a byte, {order}-endian, runs on registers");
        }
    }

    /// A piece read with its runs on registers is the piece read one unit per
    /// step: over every UTF-16 file of the corpus, a chunk at a time from its
    /// first unit and from its second, a piece being a chunk at most; over
    /// text of every width with a pair in every line, a chunk at a time, so
    /// pairs are cut at piece edges; over each count of plain ASCII
    /// units from 0 to 130 after 0, 1, 63, 64 and 65 other units and before
    /// each kind of unit that ends a run; and with a pair, a high surrogate
    /// alone and a low one alone at each position around the edges of a run.
    #[test]
    fn a_piece_read_on_registers_is_the_piece_read_a_unit_at_a_step() {
        let files = corpus_utf16();
        assert!(!files.is_empty(), "the corpus holds UTF-16 files");
        for (path, units) in &files {
            for from in [0, 2] {
                for (k, chunk) in units[from.min(units.len())..].chunks(CHUNK).enumerate() {
                    reads_alike(chunk, &format!("chunk {k} from byte {from} of {}", path.display()));
                }
            }
        }
        for extra in 0..4 {
            for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
                let bytes = utf16(&mixed(extra), encoding);
                for (k, chunk) in bytes.chunks(CHUNK).enumerate() {
                    reads_alike(chunk, &format!("mixed text after {extra}, chunk {k}, {encoding:?}"));
                }
            }
        }
        let tails: [&[u16]; 8] = [&[], &[0x4E2D], &[0xD83D, 0xDE00], &[0xD83D], &[0xDE00], &[0x07], &[0x7F], &[0x0D, 0x0A]];
        for lead in [0usize, 1, 63, 64, 65] {
            for ascii in 0..=130usize {
                for tail in tails {
                    let mut units = vec![0x4E2Du16; lead];
                    units.extend((0..ascii).map(|k| 0x20 + (k % 0x5F) as u16));
                    units.extend_from_slice(tail);
                    units.extend(std::iter::repeat_n(0x7Au16, 70));
                    for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
                        reads_alike(&bytes_of(&units, encoding), &format!("{ascii} plain units after {lead}, then {tail:04X?}, {encoding:?}"));
                    }
                }
            }
        }
        for at in (60..=66).chain(124..=130) {
            for planted in [&[0xD83Du16, 0xDE00][..], &[0xD83D], &[0xDE00]] {
                let mut units = vec![0x61u16; 200];
                units[at..at + planted.len()].copy_from_slice(planted);
                for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
                    reads_alike(&bytes_of(&units, encoding), &format!("{planted:04X?} at {at}, {encoding:?}"));
                }
            }
        }
    }

    /// The reading of pieces at unit boundaries: the identity on either side,
    /// associativity, and a whole's reading as the join of its pieces, with
    /// pairs and lone surrogates at the cuts.
    #[test]
    fn the_reading_joins_at_unit_boundaries() {
        let mut units = plain();
        // A lone high at 10 before a letter, a lone low at 20, a control at
        // 30, a pair cut at the first chunk's edge, a lone high at the
        // second's, and a lone low opening the fourth.
        units[10] = 0xD83D;
        units[20] = 0xDE00;
        units[30] = 0x07;
        units[UNITS_A_CHUNK - 1] = 0xD83D;
        units[UNITS_A_CHUNK] = 0xDE00;
        units[UNITS_A_CHUNK * 2 - 1] = 0xD83D;
        units[UNITS_A_CHUNK * 3] = 0xDE00;
        let bytes = bytes_of(&units, Encoding::Utf16Le);
        let of = |b: &[u8]| read_piece(b, u16::from_le_bytes).cut;
        let cuts = [0, 2, 20, 22, 40, 60, CHUNK - 2, CHUNK, CHUNK + 2, 2 * CHUNK, 3 * CHUNK, bytes.len()];
        for &a in &cuts {
            for &b in cuts.iter().filter(|&&b| b >= a) {
                assert_eq!(of(&bytes[..b]), of(&bytes[..a]).join(&of(&bytes[a..b])), "{a}..{b}");
            }
        }
        let (x, y, z) = (of(&bytes[..CHUNK]), of(&bytes[CHUNK..2 * CHUNK]), of(&bytes[2 * CHUNK..]));
        assert_eq!(Utf16Cut::identity().join(&x), x);
        assert_eq!(x.join(&Utf16Cut::identity()), x);
        assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)));
        let whole = of(&bytes).finished();
        let text = String::from_utf16_lossy(&units);
        assert_eq!(whole.made, text.len());
        assert_eq!(whole.unpaired, 4, "a lone high before a letter, a lone low, a lone high at a chunk's end, a lone low at a chunk's start");
        assert_eq!(whole.controls, 1);
        assert_eq!(whole.first_disallowed, Some((20, 10)), "the lone high at unit 10, ten letters before it");
        assert_eq!(whole.chars, text.chars().filter(|&c| c != char::REPLACEMENT_CHARACTER).count());
        assert!(whole.letter);
        assert!(!of(&bytes[60..62]).letter, "a control character alone is not a letter");
        assert_eq!(whole.scripts, vec![(38, 10), (1000 + (0x1F600 >> 11), 1)], "ten CJK letters, and the pair's picture in a rare bucket of its own");
        assert_eq!(whole.ascii, whole.chars - 11, "the CJK letters and the pair's character");
    }

    /// The pieces placed end to end read as the whole decoded at once, with a
    /// pair cut at the chunk edges, lone surrogates at the edges and the ends,
    /// and a trailing byte.
    #[test]
    fn pieces_placed_end_to_end_read_as_the_whole_decoded_at_once() {
        for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
            for extra in 0..4 {
                let text = mixed(extra);
                let bytes = utf16(&text, encoding);
                let decoded = decode(&bytes, encoding, 0);
                assert_eq!(decoded.text, text.as_bytes(), "{encoding:?} {extra}");
                assert_eq!(decoded.cut.made, text.len());
                assert_eq!(decoded.cut.unpaired, 0);
                assert_eq!(decoded.cut.chars, text.chars().count());
                assert_eq!(decoded.cut.ascii, text.chars().filter(char::is_ascii).count());
                assert!(decoded.cut.letter);
                assert_eq!(decoded.cut.first_disallowed, None);
            }
            // A lone low opening the input, a lone high ending the first
            // chunk, a lone low opening the third, a lone high ending the
            // input, and a trailing byte.
            let mut units = plain();
            units[0] = 0xDE00;
            units[UNITS_A_CHUNK - 1] = 0xD83D;
            units[UNITS_A_CHUNK * 2] = 0xDE00;
            let last = units.len() - 1;
            units[last] = 0xD83D;
            let mut bytes = bytes_of(&units, encoding);
            bytes.push(0x41);
            let decoded = decode(&bytes, encoding, 0);
            assert_eq!(decoded.text, String::from_utf16_lossy(&units).into_bytes(), "{encoding:?}");
            assert_eq!(decoded.cut.unpaired, 4);
            assert_eq!(decoded.cut.first_disallowed, Some((0, 0)));
            assert_eq!(decoded.cut.len, bytes.len(), "the trailing byte is counted among the bytes");
            for units in [Vec::new(), vec![0x41], vec![0xD83D], vec![0xDE00], vec![0xD83D, 0xDE00], vec![0xDE00, 0xD83D]] {
                let decoded = decode(&bytes_of(&units, encoding), encoding, 0);
                assert_eq!(decoded.text, String::from_utf16_lossy(&units).into_bytes(), "{units:04X?}");
            }
            assert_eq!(decode(&[0x41], encoding, 0).text, b"", "a lone byte is not a unit");
        }
    }

    /// A high surrogate alone at the end of a whole number of chunks ends in
    /// its replacement mark, at one, two and three chunks, in either byte
    /// order, with another high surrogate before it and without one, and with
    /// a byte past the last whole unit and without one: the text is the units
    /// read in order, and the map places every byte at its unit.
    #[test]
    fn a_high_surrogate_alone_closing_whole_chunks_ends_in_its_mark() {
        for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
            for chunks in 1..=3usize {
                for (doubled, odd) in [(false, false), (true, false), (false, true), (true, true)] {
                    let mut units = vec![0x61u16; UNITS_A_CHUNK * chunks];
                    let last = units.len() - 1;
                    units[last] = 0xD83D;
                    if doubled {
                        units[last - 1] = 0xD83D;
                    }
                    let mut bytes = bytes_of(&units, encoding);
                    if odd {
                        bytes.push(0x41);
                    }
                    let what = format!("{encoding:?}, {chunks} chunks, doubled {doubled}, a byte past the units {odd}");
                    let decoded = decode(&bytes, encoding, 0);
                    assert_eq!(decoded.text, String::from_utf16_lossy(&units).into_bytes(), "{what}");
                    assert_eq!(decoded.cut.unpaired, 1 + usize::from(doubled), "{what}");
                    assert_eq!(decoded.cut.len, bytes.len(), "{what}");
                    let mut k = 0;
                    for (at, read, made) in spans_of(&units) {
                        for _ in 0..made {
                            assert_eq!(decoded.map.span_of(k), (at, at + read), "{what}, byte {k}");
                            k += 1;
                        }
                    }
                    assert_eq!(k, decoded.text.len(), "{what}");
                    assert_eq!(decoded.map.span_of(k), (units.len() * 2, units.len() * 2), "{what}, past the text, the end");
                }
            }
        }
    }

    /// Where each unit or pair of `units` starts among the bytes, how many
    /// bytes it takes and how many of text it makes.
    fn spans_of(units: &[u16]) -> Vec<(usize, usize, usize)> {
        let mut want: Vec<(usize, usize, usize)> = Vec::new();
        let mut i = 0;
        while i < units.len() {
            let u = units[i];
            if is_high(u) && i + 1 < units.len() && is_low(units[i + 1]) {
                want.push((i * 2, 4, 4));
                i += 2;
            } else {
                let made = if is_high(u) || is_low(u) { REPLACEMENT_LEN } else { char::from_u32(u32::from(u)).map_or(0, char::len_utf8) };
                want.push((i * 2, 2, made));
                i += 1;
            }
        }
        want
    }

    /// Every byte of the text is placed at the unit, or the pair, from which
    /// it came, behind a mark and without one, across the chunk edges.
    #[test]
    fn the_map_places_every_text_byte_at_its_unit() {
        for (encoding, mark) in [(Encoding::Utf16Le, 0), (Encoding::Utf16Be, 2)] {
            let mut units: Vec<u16> = mixed(1).encode_utf16().collect();
            units[UNITS_A_CHUNK - 1] = 0xD83D;
            units[UNITS_A_CHUNK] = 0xDE00;
            units[UNITS_A_CHUNK * 2] = 0xDE00;
            units[UNITS_A_CHUNK * 3 - 1] = 0xD83D;
            units[UNITS_A_CHUNK * 3] = 0x41;
            let bytes = bytes_of(&units, encoding);
            let decoded = decode(&bytes, encoding, mark);
            // Each unit or pair, as a walk of the units reads it: where it
            // starts among the bytes, how many bytes it takes and how many of
            // text it makes.
            let mut k = 0;
            for (at, read, made) in spans_of(&units) {
                for _ in 0..made {
                    assert_eq!(decoded.map.span_of(k), (mark + at, mark + at + read), "{encoding:?} text byte {k}");
                    k += 1;
                }
            }
            assert_eq!(k, decoded.text.len());
            assert_eq!(decoded.map.span_of(k), (mark + units.len() * 2, mark + units.len() * 2), "past the text, the end");
        }
    }

    #[test]
    fn nul_parity_keeps_the_laws_at_any_byte() {
        let bytes: Vec<u8> = (0..5000u32).map(|k| if k % 3 == 0 || k % 7 == 0 { 0 } else { u8::try_from(k % 251).expect("under 251") + 1 }).collect();
        let cuts = [0, 1, 2, 13, 2047, 2048, 2049, 4100, 5000];
        for &a in &cuts {
            for &b in cuts.iter().filter(|&&b| b >= a) {
                assert_eq!(NulParity::of(&bytes[..b]), NulParity::of(&bytes[..a]).join(&NulParity::of(&bytes[a..b])), "{a}..{b}");
            }
        }
        let (x, y, z) = (NulParity::of(&bytes[..101]), NulParity::of(&bytes[101..3000]), NulParity::of(&bytes[3000..]));
        assert_eq!(NulParity::identity().join(&x), x);
        assert_eq!(x.join(&NulParity::identity()), x);
        assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)));
        let all: NulParity = whole(&bytes);
        assert_eq!(all, NulParity::of(&bytes));
        assert_eq!(all.even + all.odd, bytes.iter().filter(|&&b| b == 0).count());
    }

    /// The zeros the registers count at even and at odd offsets are the ones
    /// counted one pair of bytes per step: at every length to 700 from every
    /// offset to 3 over bytes thick with zeros, over UTF-16 text in both byte
    /// orders from its first and its second byte, and over zeros alone, more
    /// of them than a register's byte counters take before they are added out.
    #[test]
    fn nul_parity_reads_as_a_pair_at_a_step_reads_it() {
        let bytes: Vec<u8> = (0..6000u32).map(|k| if k % 3 == 0 || k % 7 == 0 { 0 } else { u8::try_from(k % 251).expect("under 251") + 1 }).collect();
        for offset in 0..4 {
            for len in 0..=700 {
                let span = &bytes[offset..offset + len];
                assert_eq!(NulParity::of(span), nul_parity_a_pair_a_step(span), "{len} bytes at {offset}");
            }
        }
        for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
            let text = utf16(&mixed(3), encoding);
            assert_eq!(NulParity::of(&text), nul_parity_a_pair_a_step(&text), "{encoding:?}");
            assert_eq!(NulParity::of(&text[1..]), nul_parity_a_pair_a_step(&text[1..]), "{encoding:?} from its second byte");
        }
        let zeros = vec![0u8; 9_001];
        assert_eq!(NulParity::of(&zeros), nul_parity_a_pair_a_step(&zeros));
    }

    /// Where a decode of the file `TREX_UTF16_FIXTURE` names spends its time:
    /// the pieces read across the cores, the pieces read one after another on
    /// this thread, the assembly, the whole decode, the strict decode, the
    /// parity, and the serial decode for scale. Ignored: it reads a file and
    /// prints, and asserts nothing.
    #[test]
    #[ignore = "a timing over a fixture named by TREX_UTF16_FIXTURE"]
    fn where_a_decode_spends_its_time() {
        let path = std::env::var("TREX_UTF16_FIXTURE").expect("TREX_UTF16_FIXTURE names the UTF-16 file to time");
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let (encoding, mark) = super::super::read_as(&bytes);
        let units = &bytes[mark..];
        let time = |label: &str, mut f: Box<dyn FnMut()>| {
            let mut best = f64::MAX;
            for _ in 0..5 {
                let clock = std::time::Instant::now();
                f();
                best = best.min(clock.elapsed().as_secs_f64() * 1e3);
            }
            println!("{label}\t{best:.3} ms");
        };
        time("pieces across the cores", Box::new(|| {
            std::hint::black_box(per_chunk(units, |chunk| read_piece(chunk, u16::from_le_bytes), Piece::default()));
        }));
        time("pieces one after another", Box::new(|| {
            let mut pieces = Vec::with_capacity(units.len() / CHUNK + 1);
            for chunk in units.chunks(CHUNK) {
                pieces.push(read_piece(chunk, u16::from_le_bytes));
            }
            std::hint::black_box(pieces);
        }));
        let pieces = per_chunk(units, |chunk| read_piece(chunk, u16::from_le_bytes), Piece::default());
        time("assembly", Box::new(|| {
            std::hint::black_box(assemble(&pieces, mark));
        }));
        time("decode", Box::new(|| {
            std::hint::black_box(decode(units, encoding, mark));
        }));
        time("strict", Box::new(|| {
            std::hint::black_box(strict(units, encoding));
        }));
        time("parity", Box::new(|| {
            std::hint::black_box(whole::<NulParity>(&bytes));
        }));
        time("decode_units, serial", Box::new(|| {
            std::hint::black_box(super::super::decode_units(units, encoding));
        }));
        println!("{} bytes, {encoding:?}, mark {mark}, {} threads", bytes.len(), std::thread::available_parallelism().map_or(1, std::num::NonZero::get));
    }

    /// One round of where a decode of each size spends its time, for a runner
    /// that calls it once a round under each cap of the rung: the first units
    /// of the file `TREX_UTF16_FIXTURE` names, from 4 KB to the whole of it,
    /// decoded by the lattice, by the serial kernel, and read as pieces on one
    /// thread and across the cores, with the runs on registers and a unit at
    /// a step, each arm reading sixteen megabytes or the whole once, in an
    /// order the round `TREX_ROUND` names rotates. Each arm prints the
    /// milliseconds one read took.
    #[test]
    #[ignore = "a timing round over a fixture named by TREX_UTF16_FIXTURE and TREX_ROUND"]
    fn where_a_decode_of_each_size_spends_its_time() {
        type Form = fn(&[u8], Encoding, fn([u8; 2]) -> u16);
        const KB: usize = 1024;
        const SIZES: [usize; 11] = [4 * KB, 16 * KB, 64 * KB, 128 * KB, 256 * KB, 512 * KB, 1024 * KB, 2048 * KB, 4096 * KB, 8192 * KB, 16_384 * KB];
        const AN_ARM: usize = 16 * 1024 * KB;
        let path = std::env::var("TREX_UTF16_FIXTURE").expect("TREX_UTF16_FIXTURE names the UTF-16 file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let bytes = std::fs::read(&path).expect("the fixture reads");
        let (encoding, mark) = super::super::read_as(&bytes);
        let unit: fn([u8; 2]) -> u16 = if encoding == Encoding::Utf16Be { u16::from_be_bytes } else { u16::from_le_bytes };
        let units = &bytes[mark..];
        let forms: [(&str, Form); 6] = [
            ("the lattice's decode", |units, encoding, _unit| {
                std::hint::black_box(decode(units, encoding, 0));
            }),
            ("the serial kernel", |units, encoding, _unit| {
                std::hint::black_box(super::super::decode_units(units, encoding));
            }),
            ("pieces one after another", |units, _encoding, unit| {
                for chunk in units.chunks(CHUNK) {
                    std::hint::black_box(read_piece(chunk, unit));
                }
            }),
            ("pieces a unit a step one after another", |units, _encoding, unit| {
                for chunk in units.chunks(CHUNK) {
                    std::hint::black_box(read_piece_a_unit_a_step(chunk, unit));
                }
            }),
            ("pieces across the cores", |units, _encoding, unit| {
                std::hint::black_box(per_chunk(units, |chunk| read_piece(chunk, unit), Piece::default()));
            }),
            ("pieces a unit a step across the cores", |units, _encoding, unit| {
                std::hint::black_box(per_chunk(units, |chunk| read_piece_a_unit_a_step(chunk, unit), Piece::default()));
            }),
        ];
        let mut sizes: Vec<(String, usize)> = SIZES.iter().filter(|&&size| size < units.len()).map(|&size| (format!("{} KB", size / KB), size)).collect();
        sizes.push(("the whole".to_string(), units.len() & !1));
        let mut arms: Vec<(String, Form, usize)> = Vec::new();
        for &(name, form) in &forms {
            for (size, len) in &sizes {
                arms.push((format!("{name} {size}"), form, *len));
            }
        }
        for k in 0..arms.len() {
            let (label, form, len) = &arms[(round + k) % arms.len()];
            let reads = (AN_ARM / len).max(1);
            let clock = std::time::Instant::now();
            for _ in 0..reads {
                form(&units[..*len], encoding, unit);
            }
            println!("arm\t{label}\t{:.6}", clock.elapsed().as_secs_f64() * 1e3 / reads as f64);
        }
    }

    /// The strict decode reads text in its own byte order, refuses a lone
    /// surrogate or a control character wherever it is, and refuses binary
    /// from its first chunk.
    #[test]
    fn the_strict_decode_holds_the_whole_to_the_rules() {
        let text = mixed(2);
        let le = utf16(&text, Encoding::Utf16Le);
        assert!(strict(&le, Encoding::Utf16Le).is_some_and(|d| d.text == text.as_bytes()));
        let mut late_control = le.clone();
        late_control[CHUNK * 2 + 100] = 0x01;
        late_control[CHUNK * 2 + 101] = 0x00;
        assert!(strict(&late_control, Encoding::Utf16Le).is_none(), "a control character past the first chunk");
        let mut late_lone = le.clone();
        late_lone[CHUNK * 3 + 2] = 0x00;
        late_lone[CHUNK * 3 + 3] = 0xDC;
        assert!(strict(&late_lone, Encoding::Utf16Le).is_none(), "a lone surrogate past the first chunk");
        let mut odd = le.clone();
        odd.push(0x41);
        assert!(strict(&odd, Encoding::Utf16Le).is_none(), "an odd length");
        assert!(strict(&[], Encoding::Utf16Le).is_none());
        let mut x = 0x1234_5678_u32;
        let noise: Vec<u8> = (0..4096)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                u8::try_from(x >> 24).expect("one byte")
            })
            .collect();
        assert!(strict(&noise, Encoding::Utf16Le).is_none());
        assert!(strict(&noise, Encoding::Utf16Be).is_none());
    }
}
