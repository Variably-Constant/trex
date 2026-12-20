//! The CCITT fax decoders of a TIFF's strips: modified Huffman runs
//! (compression 2), T.4 coding behind end-of-line codes, one- or
//! two-dimensional (compression 3), and T.6 two-dimensional coding
//! (compression 4). The rows come out as libtiff makes them: one bit a pixel,
//! white as zero and black as one, each row padded to a byte, a row that ends
//! early filled white, and the codes read through the same state tables, so a
//! file libtiff reads reads the same here.
//!
//! ```
//! use trex::ccitt::{decode, Scheme};
//!
//! // One row of eight pixels, white, as T.6 codes it: a vertical mode code,
//! // then the end of facsimile block.
//! let row = decode(&[0x80, 0x08, 0x00, 0x40], 8, 1, Scheme::Group4).expect("reads");
//! assert_eq!(row, [0x00]);
//! ```

use crate::spill::{ReadError, Refused};

/// Which coding a strip's data is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    /// Modified Huffman runs, each row one-dimensional and starting on a
    /// byte: compression 2.
    Rle,
    /// T.4: each row behind an end-of-line code, every row one-dimensional,
    /// or two-dimensional where its tag bit says so: compression 3.
    Group3 { two_d: bool },
    /// T.6: every row two-dimensional against the one before, no end-of-line
    /// codes: compression 4.
    Group4,
}

/// What a code word means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Code {
    /// Bits that are no code word.
    Null,
    /// An end-of-line code, or the zeros that begin one.
    Eol,
    /// The extension code announcing uncompressed mode, which is not read.
    Ext,
    Horiz,
    Pass,
    V0,
    Vr(u32),
    Vl(u32),
    /// A terminating code: a run of this many pixels.
    Term(u32),
    /// A make-up code: this many pixels more in the run.
    MakeUp(u32),
}

/// The mode codes of two-dimensional coding, each as transmitted.
const MODES: &[(&str, Code)] = &[
    ("0000000", Code::Eol),
    ("0000001", Code::Ext),
    ("001", Code::Horiz),
    ("0001", Code::Pass),
    ("1", Code::V0),
    ("010", Code::Vl(1)),
    ("000010", Code::Vl(2)),
    ("0000010", Code::Vl(3)),
    ("011", Code::Vr(1)),
    ("000011", Code::Vr(2)),
    ("0000011", Code::Vr(3)),
];

/// The codes both colors share: the end of line, and the make-up codes for
/// runs of 1792 and more.
const SHARED: &[(&str, Code)] = &[
    ("00000000000", Code::Eol),
    ("00000001000", Code::MakeUp(1792)),
    ("00000001100", Code::MakeUp(1856)),
    ("00000001101", Code::MakeUp(1920)),
    ("000000010010", Code::MakeUp(1984)),
    ("000000010011", Code::MakeUp(2048)),
    ("000000010100", Code::MakeUp(2112)),
    ("000000010101", Code::MakeUp(2176)),
    ("000000010110", Code::MakeUp(2240)),
    ("000000010111", Code::MakeUp(2304)),
    ("000000011100", Code::MakeUp(2368)),
    ("000000011101", Code::MakeUp(2432)),
    ("000000011110", Code::MakeUp(2496)),
    ("000000011111", Code::MakeUp(2560)),
];

/// The white run codes: terminating codes for 0 to 63, make-up codes for 64
/// to 1728.
const WHITE: &[(&str, Code)] = &[
    ("00110101", Code::Term(0)),
    ("000111", Code::Term(1)),
    ("0111", Code::Term(2)),
    ("1000", Code::Term(3)),
    ("1011", Code::Term(4)),
    ("1100", Code::Term(5)),
    ("1110", Code::Term(6)),
    ("1111", Code::Term(7)),
    ("10011", Code::Term(8)),
    ("10100", Code::Term(9)),
    ("00111", Code::Term(10)),
    ("01000", Code::Term(11)),
    ("001000", Code::Term(12)),
    ("000011", Code::Term(13)),
    ("110100", Code::Term(14)),
    ("110101", Code::Term(15)),
    ("101010", Code::Term(16)),
    ("101011", Code::Term(17)),
    ("0100111", Code::Term(18)),
    ("0001100", Code::Term(19)),
    ("0001000", Code::Term(20)),
    ("0010111", Code::Term(21)),
    ("0000011", Code::Term(22)),
    ("0000100", Code::Term(23)),
    ("0101000", Code::Term(24)),
    ("0101011", Code::Term(25)),
    ("0010011", Code::Term(26)),
    ("0100100", Code::Term(27)),
    ("0011000", Code::Term(28)),
    ("00000010", Code::Term(29)),
    ("00000011", Code::Term(30)),
    ("00011010", Code::Term(31)),
    ("00011011", Code::Term(32)),
    ("00010010", Code::Term(33)),
    ("00010011", Code::Term(34)),
    ("00010100", Code::Term(35)),
    ("00010101", Code::Term(36)),
    ("00010110", Code::Term(37)),
    ("00010111", Code::Term(38)),
    ("00101000", Code::Term(39)),
    ("00101001", Code::Term(40)),
    ("00101010", Code::Term(41)),
    ("00101011", Code::Term(42)),
    ("00101100", Code::Term(43)),
    ("00101101", Code::Term(44)),
    ("00000100", Code::Term(45)),
    ("00000101", Code::Term(46)),
    ("00001010", Code::Term(47)),
    ("00001011", Code::Term(48)),
    ("01010010", Code::Term(49)),
    ("01010011", Code::Term(50)),
    ("01010100", Code::Term(51)),
    ("01010101", Code::Term(52)),
    ("00100100", Code::Term(53)),
    ("00100101", Code::Term(54)),
    ("01011000", Code::Term(55)),
    ("01011001", Code::Term(56)),
    ("01011010", Code::Term(57)),
    ("01011011", Code::Term(58)),
    ("01001010", Code::Term(59)),
    ("01001011", Code::Term(60)),
    ("00110010", Code::Term(61)),
    ("00110011", Code::Term(62)),
    ("00110100", Code::Term(63)),
    ("11011", Code::MakeUp(64)),
    ("10010", Code::MakeUp(128)),
    ("010111", Code::MakeUp(192)),
    ("0110111", Code::MakeUp(256)),
    ("00110110", Code::MakeUp(320)),
    ("00110111", Code::MakeUp(384)),
    ("01100100", Code::MakeUp(448)),
    ("01100101", Code::MakeUp(512)),
    ("01101000", Code::MakeUp(576)),
    ("01100111", Code::MakeUp(640)),
    ("011001100", Code::MakeUp(704)),
    ("011001101", Code::MakeUp(768)),
    ("011010010", Code::MakeUp(832)),
    ("011010011", Code::MakeUp(896)),
    ("011010100", Code::MakeUp(960)),
    ("011010101", Code::MakeUp(1024)),
    ("011010110", Code::MakeUp(1088)),
    ("011010111", Code::MakeUp(1152)),
    ("011011000", Code::MakeUp(1216)),
    ("011011001", Code::MakeUp(1280)),
    ("011011010", Code::MakeUp(1344)),
    ("011011011", Code::MakeUp(1408)),
    ("010011000", Code::MakeUp(1472)),
    ("010011001", Code::MakeUp(1536)),
    ("010011010", Code::MakeUp(1600)),
    ("011000", Code::MakeUp(1664)),
    ("010011011", Code::MakeUp(1728)),
];

/// The black run codes: terminating codes for 0 to 63, make-up codes for 64
/// to 1728.
const BLACK: &[(&str, Code)] = &[
    ("0000110111", Code::Term(0)),
    ("010", Code::Term(1)),
    ("11", Code::Term(2)),
    ("10", Code::Term(3)),
    ("011", Code::Term(4)),
    ("0011", Code::Term(5)),
    ("0010", Code::Term(6)),
    ("00011", Code::Term(7)),
    ("000101", Code::Term(8)),
    ("000100", Code::Term(9)),
    ("0000100", Code::Term(10)),
    ("0000101", Code::Term(11)),
    ("0000111", Code::Term(12)),
    ("00000100", Code::Term(13)),
    ("00000111", Code::Term(14)),
    ("000011000", Code::Term(15)),
    ("0000010111", Code::Term(16)),
    ("0000011000", Code::Term(17)),
    ("0000001000", Code::Term(18)),
    ("00001100111", Code::Term(19)),
    ("00001101000", Code::Term(20)),
    ("00001101100", Code::Term(21)),
    ("00000110111", Code::Term(22)),
    ("00000101000", Code::Term(23)),
    ("00000010111", Code::Term(24)),
    ("00000011000", Code::Term(25)),
    ("000011001010", Code::Term(26)),
    ("000011001011", Code::Term(27)),
    ("000011001100", Code::Term(28)),
    ("000011001101", Code::Term(29)),
    ("000001101000", Code::Term(30)),
    ("000001101001", Code::Term(31)),
    ("000001101010", Code::Term(32)),
    ("000001101011", Code::Term(33)),
    ("000011010010", Code::Term(34)),
    ("000011010011", Code::Term(35)),
    ("000011010100", Code::Term(36)),
    ("000011010101", Code::Term(37)),
    ("000011010110", Code::Term(38)),
    ("000011010111", Code::Term(39)),
    ("000001101100", Code::Term(40)),
    ("000001101101", Code::Term(41)),
    ("000011011010", Code::Term(42)),
    ("000011011011", Code::Term(43)),
    ("000001010100", Code::Term(44)),
    ("000001010101", Code::Term(45)),
    ("000001010110", Code::Term(46)),
    ("000001010111", Code::Term(47)),
    ("000001100100", Code::Term(48)),
    ("000001100101", Code::Term(49)),
    ("000001010010", Code::Term(50)),
    ("000001010011", Code::Term(51)),
    ("000000100100", Code::Term(52)),
    ("000000110111", Code::Term(53)),
    ("000000111000", Code::Term(54)),
    ("000000100111", Code::Term(55)),
    ("000000101000", Code::Term(56)),
    ("000001011000", Code::Term(57)),
    ("000001011001", Code::Term(58)),
    ("000000101011", Code::Term(59)),
    ("000000101100", Code::Term(60)),
    ("000001011010", Code::Term(61)),
    ("000001100110", Code::Term(62)),
    ("000001100111", Code::Term(63)),
    ("0000001111", Code::MakeUp(64)),
    ("000011001000", Code::MakeUp(128)),
    ("000011001001", Code::MakeUp(192)),
    ("000001011011", Code::MakeUp(256)),
    ("000000110011", Code::MakeUp(320)),
    ("000000110100", Code::MakeUp(384)),
    ("000000110101", Code::MakeUp(448)),
    ("0000001101100", Code::MakeUp(512)),
    ("0000001101101", Code::MakeUp(576)),
    ("0000001001010", Code::MakeUp(640)),
    ("0000001001011", Code::MakeUp(704)),
    ("0000001001100", Code::MakeUp(768)),
    ("0000001001101", Code::MakeUp(832)),
    ("0000001110010", Code::MakeUp(896)),
    ("0000001110011", Code::MakeUp(960)),
    ("0000001110100", Code::MakeUp(1024)),
    ("0000001110101", Code::MakeUp(1088)),
    ("0000001110110", Code::MakeUp(1152)),
    ("0000001110111", Code::MakeUp(1216)),
    ("0000001010010", Code::MakeUp(1280)),
    ("0000001010011", Code::MakeUp(1344)),
    ("0000001010100", Code::MakeUp(1408)),
    ("0000001010101", Code::MakeUp(1472)),
    ("0000001011010", Code::MakeUp(1536)),
    ("0000001011011", Code::MakeUp(1600)),
    ("0000001100100", Code::MakeUp(1664)),
    ("0000001100101", Code::MakeUp(1728)),
];

/// A lookup table over `width` bits, indexed as libtiff indexes its state
/// tables: the first bit transmitted in the low bit of the index. Each entry
/// is the code's length in bits and its meaning; bits that begin no code are
/// `Null` with a length of 0.
fn table(codes: &[&[(&str, Code)]], width: usize) -> Vec<(u8, Code)> {
    let mut t = vec![(0u8, Code::Null); 1 << width];
    for &(bits, code) in codes.iter().copied().flatten() {
        let len = bits.len();
        let mut base = 0usize;
        for (i, b) in bits.bytes().enumerate() {
            if b == b'1' {
                base |= 1 << i;
            }
        }
        for k in 0..(1usize << (width - len)) {
            t[base | (k << len)] = (len as u8, code);
        }
    }
    t
}

/// The three tables, built once a decode.
struct Tables {
    modes: Vec<(u8, Code)>,
    white: Vec<(u8, Code)>,
    black: Vec<(u8, Code)>,
}

/// The bit reader libtiff's decoder uses: each byte's bits reversed into an
/// accumulator with the first transmitted bit lowest, and zeros supplied
/// past the end of the data while bits of it remain unread.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    acc: u32,
    avail: usize,
}

impl Bits<'_> {
    /// `n` bits in the accumulator; `None` where the data is spent.
    fn need(&mut self, n: usize) -> Option<()> {
        while self.avail < n {
            if self.at >= self.data.len() {
                if self.avail == 0 {
                    return None;
                }
                self.avail = n;
                return Some(());
            }
            self.acc |= u32::from(self.data[self.at].reverse_bits()) << self.avail;
            self.at += 1;
            self.avail += 8;
        }
        Some(())
    }

    fn get(&self, n: usize) -> u32 {
        self.acc & ((1u32 << n) - 1)
    }

    fn clear(&mut self, n: usize) {
        self.avail = self.avail.saturating_sub(n);
        self.acc >>= n;
    }

    /// The next code in `table`, over `width` bits, consumed.
    fn lookup(&mut self, width: usize, table: &[(u8, Code)]) -> Option<Code> {
        self.need(width)?;
        let (len, code) = table[self.get(width) as usize];
        self.clear(usize::from(len));
        Some(code)
    }
}

/// How a row's expansion ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    /// The row is complete, or was cut short by a bad code and filled.
    Done,
    /// An end-of-line code ended the row.
    Eol,
    /// The data ended inside the row.
    Eof,
}

/// A row being decoded, as libtiff keeps it: the runs so far, alternating
/// white and black from white, the position reached, and the make-up pixels
/// of the run in progress.
struct Row {
    runs: Vec<u32>,
    a0: i64,
    run_length: u32,
}

impl Row {
    fn new() -> Row {
        Row {
            runs: Vec::new(),
            a0: 0,
            run_length: 0,
        }
    }

    /// Ends the run in progress `x` pixels on.
    fn set_value(&mut self, x: i64) {
        self.runs.push(self.run_length.wrapping_add(x as u32));
        self.a0 += x;
        self.run_length = 0;
    }

    /// Settles the runs once the row's codes are read: a run in progress
    /// ended, runs past the width trimmed, and the rest of a short row white.
    fn cleanup(&mut self, lastx: i64) {
        if self.run_length != 0 {
            self.set_value(0);
        }
        if self.a0 != lastx {
            while self.a0 > lastx {
                let Some(run) = self.runs.pop() else { break };
                self.a0 -= i64::from(run);
            }
            if self.a0 < lastx {
                if self.a0 < 0 {
                    self.a0 = 0;
                }
                if self.runs.len() % 2 == 1 {
                    self.set_value(0);
                }
                self.set_value(lastx - self.a0);
            } else if self.a0 > lastx {
                self.set_value(lastx);
                self.set_value(0);
            }
        }
    }

    /// The row's bits from its runs: white as zero, black as one, each run
    /// cut at the row's end.
    fn fill(&self, lastx: usize) -> Vec<u8> {
        let mut out = vec![0u8; lastx.div_ceil(8)];
        let mut x = 0usize;
        for (i, &run) in self.runs.iter().enumerate() {
            let run = (run as usize).min(lastx - x);
            if i % 2 == 1 {
                for p in x..x + run {
                    out[p >> 3] |= 0x80 >> (p & 7);
                }
            }
            x += run;
        }
        out
    }
}

/// The reference line and the position on it: the runs of the row above,
/// and where the next changing element of the opposite color is.
struct Reference<'a> {
    runs: &'a [u32],
    pb: usize,
    b1: i64,
}

impl Reference<'_> {
    fn new(runs: &[u32]) -> Reference<'_> {
        Reference {
            runs,
            pb: 1,
            b1: i64::from(runs[0]),
        }
    }

    /// A run of the reference line, or the overflow libtiff refuses.
    fn run(&self, k: usize) -> Result<i64, String> {
        self.runs
            .get(k)
            .map(|&r| i64::from(r))
            .ok_or_else(|| "a code reaching past the reference line".to_string())
    }

    /// Moves `b1` to the first changing element past `a0`, where the row has
    /// begun.
    fn check_b1(&mut self, row: &Row, lastx: i64) -> Result<(), String> {
        if !row.runs.is_empty() {
            while self.b1 <= row.a0 && self.b1 < lastx {
                self.b1 += self.run(self.pb)? + self.run(self.pb + 1)?;
                self.pb += 2;
            }
        }
        Ok(())
    }
}

/// How many runs a row may hold before libtiff refuses the row.
fn run_limit(width: usize) -> usize {
    (width + 1).next_multiple_of(32)
}

/// Reads one run of `table` into `row`: make-up codes accumulated, the
/// terminating code ending it. `Ok(true)` for a run read, `Ok(false)` for
/// a code that is no run, `Err` for data that ended.
fn run(bits: &mut Bits<'_>, row: &mut Row, width: usize, table: &[(u8, Code)]) -> Result<bool, ()> {
    loop {
        let Some(code) = bits.lookup(width, table) else {
            return Err(());
        };
        match code {
            Code::Term(p) => {
                row.set_value(i64::from(p));
                return Ok(true);
            }
            Code::MakeUp(p) => {
                row.a0 += i64::from(p);
                row.run_length += p;
            }
            _ => return Ok(false),
        }
    }
}

/// A one-dimensional row: alternating white and black runs until the width
/// is reached, an end-of-line code, a bad code or the end of the data.
fn expand_1d(
    bits: &mut Bits<'_>,
    row: &mut Row,
    lastx: i64,
    tables: &Tables,
    eol: &mut bool,
) -> Result<Flow, String> {
    let limit = run_limit(lastx as usize);
    loop {
        for (width, table) in [(12, &tables.white), (13, &tables.black)] {
            if row.runs.len() >= limit {
                return Err("more runs than a row holds".to_string());
            }
            match bits.lookup(width, table) {
                None => {
                    row.cleanup(lastx);
                    return Ok(Flow::Eof);
                }
                Some(Code::Eol) => {
                    *eol = true;
                    row.cleanup(lastx);
                    return Ok(Flow::Eol);
                }
                Some(Code::Term(p)) => row.set_value(i64::from(p)),
                Some(Code::MakeUp(p)) => {
                    row.a0 += i64::from(p);
                    row.run_length += p;
                    // The run goes on with its terminating code.
                    loop {
                        match bits.lookup(width, table) {
                            None => {
                                row.cleanup(lastx);
                                return Ok(Flow::Eof);
                            }
                            Some(Code::Eol) => {
                                *eol = true;
                                row.cleanup(lastx);
                                return Ok(Flow::Eol);
                            }
                            Some(Code::Term(p)) => {
                                row.set_value(i64::from(p));
                                break;
                            }
                            Some(Code::MakeUp(p)) => {
                                row.a0 += i64::from(p);
                                row.run_length += p;
                            }
                            Some(_) => {
                                row.cleanup(lastx);
                                return Ok(Flow::Done);
                            }
                        }
                    }
                }
                Some(_) => {
                    row.cleanup(lastx);
                    return Ok(Flow::Done);
                }
            }
            if row.a0 >= lastx {
                row.cleanup(lastx);
                return Ok(Flow::Done);
            }
        }
        let n = row.runs.len();
        if n >= 2 && row.runs[n - 1] == 0 && row.runs[n - 2] == 0 {
            row.runs.truncate(n - 2);
        }
    }
}

/// A two-dimensional row against the reference line: pass, horizontal and
/// vertical modes until the width is reached, an end-of-line code, an
/// extension code, a bad code or the end of the data.
fn expand_2d(
    bits: &mut Bits<'_>,
    row: &mut Row,
    reference: &mut Reference<'_>,
    lastx: i64,
    tables: &Tables,
    eol: &mut bool,
) -> Result<Flow, String> {
    let limit = run_limit(lastx as usize);
    while row.a0 < lastx {
        if row.runs.len() >= limit {
            return Err("more runs than a row holds".to_string());
        }
        let Some(code) = bits.lookup(7, &tables.modes) else {
            row.cleanup(lastx);
            return Ok(Flow::Eof);
        };
        match code {
            Code::Pass => {
                reference.check_b1(row, lastx)?;
                reference.b1 += reference.run(reference.pb)?;
                reference.pb += 1;
                row.run_length = row.run_length.wrapping_add((reference.b1 - row.a0) as u32);
                row.a0 = reference.b1;
                reference.b1 += reference.run(reference.pb)?;
                reference.pb += 1;
            }
            Code::Horiz => {
                let order = if row.runs.len() % 2 == 1 {
                    [(13, &tables.black), (12, &tables.white)]
                } else {
                    [(12, &tables.white), (13, &tables.black)]
                };
                for (width, table) in order {
                    match run(bits, row, width, table) {
                        Ok(true) => {}
                        Ok(false) => {
                            row.cleanup(lastx);
                            return Ok(Flow::Done);
                        }
                        Err(()) => {
                            row.cleanup(lastx);
                            return Ok(Flow::Eof);
                        }
                    }
                }
                reference.check_b1(row, lastx)?;
            }
            Code::V0 | Code::Vr(_) => {
                reference.check_b1(row, lastx)?;
                let d = if let Code::Vr(n) = code {
                    i64::from(n)
                } else {
                    0
                };
                row.set_value(reference.b1 - row.a0 + d);
                reference.b1 += reference.run(reference.pb)?;
                reference.pb += 1;
            }
            Code::Vl(n) => {
                reference.check_b1(row, lastx)?;
                if reference.b1 < row.a0 + i64::from(n) {
                    row.cleanup(lastx);
                    return Ok(Flow::Done);
                }
                row.set_value(reference.b1 - row.a0 - i64::from(n));
                if reference.pb == 0 {
                    return Err(
                        "a vertical mode code before the reference line's first run".to_string()
                    );
                }
                reference.pb -= 1;
                reference.b1 -= reference.run(reference.pb)?;
            }
            Code::Ext => {
                row.runs.push((lastx - row.a0) as u32);
                row.cleanup(lastx);
                return Ok(Flow::Done);
            }
            Code::Eol => {
                row.runs.push((lastx - row.a0) as u32);
                if bits.need(4).is_none() {
                    row.cleanup(lastx);
                    return Ok(Flow::Eof);
                }
                bits.clear(4);
                *eol = true;
                row.cleanup(lastx);
                return Ok(Flow::Eol);
            }
            Code::Null | Code::Term(_) | Code::MakeUp(_) => {
                row.cleanup(lastx);
                return Ok(Flow::Done);
            }
        }
    }
    if row.run_length != 0 {
        if i64::from(row.run_length) + row.a0 < lastx {
            // A final vertical mode code is due.
            if bits.need(1).is_none() {
                row.cleanup(lastx);
                return Ok(Flow::Eof);
            }
            if bits.get(1) == 0 {
                row.cleanup(lastx);
                return Ok(Flow::Done);
            }
            bits.clear(1);
        }
        row.set_value(0);
    }
    row.cleanup(lastx);
    Ok(Flow::Done)
}

/// Passes the end-of-line code before a row: the zeros it begins with, any
/// fill before it, and its final one bit. `None` where the data ends first.
fn sync_eol(bits: &mut Bits<'_>, eol: &mut bool) -> Option<()> {
    if !*eol {
        loop {
            bits.need(11)?;
            if bits.get(11) == 0 {
                break;
            }
            bits.clear(1);
        }
    }
    loop {
        bits.need(8)?;
        if bits.get(8) != 0 {
            break;
        }
        bits.clear(8);
    }
    while bits.get(1) == 0 {
        bits.clear(1);
    }
    bits.clear(1);
    *eol = false;
    Some(())
}

/// The `rows` rows of `width` pixels that `data` codes under `scheme`, one
/// bit a pixel, white as zero and black as one, each row padded to a byte;
/// the data with its first bit in each byte's high bit (reverse the bytes
/// first where the file's fill order puts it in the low bit).
///
/// # Errors
///
/// [`ReadError::Refused`] where the system refuses memory for the rows.
/// [`ReadError::Invalid`] for rows whose bytes cannot be counted, and for
/// data that ends before the rows do, as libtiff refuses it: inside any row
/// under compression 2 or 3, inside the first row under compression 4, where
/// a later row ending early leaves the rows after it white instead.
pub fn decode(data: &[u8], width: usize, rows: usize, scheme: Scheme) -> Result<Vec<u8>, ReadError> {
    let tables = Tables {
        modes: table(&[MODES], 7),
        white: table(&[SHARED, WHITE], 12),
        black: table(&[SHARED, BLACK], 13),
    };
    let lastx = width as i64;
    let row_bytes = width.div_ceil(8);
    let total = rows.checked_mul(row_bytes).ok_or_else(|| format!("{rows} rows of {width} pixels, more bytes than can be counted"))?;
    // The rows are made into room for them as far as the rule gives for the
    // data's bytes, since the rows come from the tags whatever the codes
    // make; past that room they are lengthened as they are made, and the
    // white rows after a strip that ends early are made when it ends.
    let ahead = crate::spill::room_ahead(total, data.len());
    #[cfg(test)]
    {
        LARGEST_ROOM.set(LARGEST_ROOM.get().max(ahead));
    }
    let refused = |refused: Refused| ReadError::Refused { words: format!("room for {rows} rows of {width} pixels: {refused}"), refused };
    let mut out: Vec<u8> = Vec::new();
    crate::spill::grow(&mut out, ahead, true).map_err(refused)?;
    let mut bits = Bits {
        data,
        at: 0,
        acc: 0,
        avail: 0,
    };
    let mut eol = false;
    let mut reference: Vec<u32> = vec![width as u32, 0];
    pad(&mut reference, width);
    let ended = |line: usize| ReadError::Invalid(format!("the data ends inside row {} of {rows}", line + 1));
    for line in 0..rows {
        let mut row = Row::new();
        let flow = match scheme {
            Scheme::Rle => {
                let flow = expand_1d(&mut bits, &mut row, lastx, &tables, &mut eol)?;
                put_row(&mut out, &row.fill(width), total).map_err(refused)?;
                if flow == Flow::Eof {
                    return Err(ended(line));
                }
                bits.clear(bits.avail % 8);
                continue;
            }
            Scheme::Group3 { two_d } => {
                if sync_eol(&mut bits, &mut eol).is_none() {
                    return Err(ended(line));
                }
                let flow = if two_d {
                    if bits.need(1).is_none() {
                        return Err(ended(line));
                    }
                    let one_d = bits.get(1) == 1;
                    bits.clear(1);
                    let mut r = Reference::new(&reference);
                    if one_d {
                        expand_1d(&mut bits, &mut row, lastx, &tables, &mut eol)?
                    } else {
                        expand_2d(&mut bits, &mut row, &mut r, lastx, &tables, &mut eol)?
                    }
                } else {
                    expand_1d(&mut bits, &mut row, lastx, &tables, &mut eol)?
                };
                put_row(&mut out, &row.fill(width), total).map_err(refused)?;
                if flow == Flow::Eof {
                    return Err(ended(line));
                }
                if two_d {
                    row.set_value(0);
                    reference = row.runs;
                    pad(&mut reference, width);
                }
                continue;
            }
            Scheme::Group4 => {
                let mut r = Reference::new(&reference);
                expand_2d(&mut bits, &mut row, &mut r, lastx, &tables, &mut eol)?
            }
        };
        if flow != Flow::Done {
            // The end of facsimile block, or the end of the data: the row so
            // far, and white for every row after it, as libtiff leaves them;
            // a strip that ends inside its first row is refused.
            if line == 0 {
                return Err(ended(line));
            }
            put_row(&mut out, &row.fill(width), total).map_err(refused)?;
            let white = total - out.len();
            crate::spill::grow(&mut out, white, true).map_err(refused)?;
            out.resize(total, 0);
            return Ok(out);
        }
        put_row(&mut out, &row.fill(width), total).map_err(refused)?;
        row.set_value(0);
        reference = row.runs;
        pad(&mut reference, width);
    }
    Ok(out)
}

#[cfg(test)]
thread_local! {
    /// The bytes of the largest room a decode on this thread made ahead of
    /// the rows it was asked for, for a test to read.
    static LARGEST_ROOM: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Appends `row` to `out`, making room first where `out` holds too little:
/// twice its length at least, as a vector grows where bytes are pushed onto
/// it, and `total` at most where that is past its length and the row.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room, with `out` left as
/// it is.
fn put_row(out: &mut Vec<u8>, row: &[u8], total: usize) -> Result<(), Refused> {
    if out.capacity() - out.len() < row.len() {
        let len = out.len();
        let to = len.saturating_mul(2).min(total).max(len.saturating_add(row.len()));
        crate::spill::grow(out, to - len, true)?;
    }
    out.extend_from_slice(row);
    Ok(())
}

/// Pads a row's runs with the zeros libtiff's run buffers hold past them, so
/// the next row's codes read zeros where they reach past the reference line.
fn pad(reference: &mut Vec<u32>, width: usize) {
    let limit = run_limit(width);
    if reference.len() < limit {
        reference.resize(limit, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_that_cannot_be_given_room_are_refused_with_words() {
        // Rows of a byte each, as many as a `usize` counts: the strip's one
        // row is read, and the white rows after it are refused, since no
        // system gives room for them; then rows of two bytes, whose bytes it
        // cannot count.
        let refused = decode(&[0x80], 8, usize::MAX, Scheme::Group4).expect_err("no room of that size");
        let words = format!("room for {} rows of 8 pixels: the system refused {} bytes of memory", usize::MAX, usize::MAX);
        assert_eq!(refused, ReadError::Refused { refused: Refused::Memory { bytes: usize::MAX }, words });
        let uncounted = decode(&[0x80], 16, usize::MAX, Scheme::Group4).expect_err("more bytes than are counted");
        assert_eq!(uncounted, ReadError::Invalid(format!("{} rows of 16 pixels, more bytes than can be counted", usize::MAX)));
    }

    #[test]
    fn rows_stated_past_the_data_are_given_room_by_its_bytes() {
        // Two bytes of T.6 codes that make one row and end, under a stated
        // 65,536 rows: the rows after the data are white, as libtiff leaves
        // them, made when the data ends, and the room made ahead of the rows
        // is 256 times the two bytes at most.
        LARGEST_ROOM.set(0);
        let data = bytes("001 0111 011 1");
        let rows = decode(&data, 8, 1 << 16, Scheme::Group4).expect("reads what is there");
        assert_eq!(rows.len(), 1 << 16);
        assert_eq!(rows[0], 0x3C);
        assert!(rows[1..].iter().all(|&b| b == 0), "the rows after the data are white");
        let most = crate::spill::ROOM_MULTIPLE * data.len();
        assert!(LARGEST_ROOM.get() <= most, "{} bytes of room made ahead of two bytes of codes, where {most} is the most", LARGEST_ROOM.get());
    }

    #[test]
    fn a_row_past_the_room_lengthens_the_rows_as_far_as_the_total() {
        // Three rows of eight bytes into room for nine, under a total of
        // twenty-four: the second row takes the room to sixteen, twice the
        // eight made, and the third to twenty-four, the total, where twice
        // the sixteen made would be thirty-two.
        let mut out: Vec<u8> = Vec::new();
        out.try_reserve_exact(9).expect("room for nine bytes");
        put_row(&mut out, &[1; 8], 24).expect("room for the first row");
        put_row(&mut out, &[2; 8], 24).expect("room for the second row");
        assert_eq!((out.len(), out.capacity()), (16, 16));
        put_row(&mut out, &[3; 8], 24).expect("room for the third row");
        assert_eq!((out.len(), out.capacity()), (24, 24));
        assert_eq!(out, [[1u8; 8], [2; 8], [3; 8]].concat());
    }

    /// Bytes from a string of bits, the last byte padded with zeros.
    fn bytes(bits: &str) -> Vec<u8> {
        let digits: Vec<u8> = bits
            .bytes()
            .filter(|b| *b == b'0' || *b == b'1')
            .map(|b| b - b'0')
            .collect();
        digits
            .chunks(8)
            .map(|c| {
                c.iter()
                    .enumerate()
                    .fold(0u8, |acc, (i, &b)| acc | (b << (7 - i)))
            })
            .collect()
    }

    #[test]
    fn each_scheme_decodes_a_row_of_two_white_four_black_and_two_white() {
        // Horizontal mode: white 2, black 4; then vertical mode to the end.
        let g4 = bytes("001 0111 011 1 000000000001 000000000001");
        assert_eq!(decode(&g4, 8, 1, Scheme::Group4).expect("reads"), [0x3C]);
        // Two rows: the second copies the first with three vertical codes.
        let g4_two = bytes("001 0111 011 1 1 1 1 000000000001 000000000001");
        assert_eq!(
            decode(&g4_two, 8, 2, Scheme::Group4).expect("reads"),
            [0x3C, 0x3C]
        );
        // T.4 one-dimensional rows behind end-of-line codes.
        let g3 = bytes("000000000001 0111 011 0111 000000000001 0111 011 0111");
        assert_eq!(
            decode(&g3, 8, 2, Scheme::Group3 { two_d: false }).expect("reads"),
            [0x3C, 0x3C]
        );
        // T.4 two-dimensional: a one-dimensional row tagged 1, then a
        // two-dimensional row tagged 0 made of vertical codes.
        let g3_2d = bytes("000000000001 1 0111 011 0111 000000000001 0 1 1 1");
        assert_eq!(
            decode(&g3_2d, 8, 2, Scheme::Group3 { two_d: true }).expect("reads"),
            [0x3C, 0x3C]
        );
        // Modified Huffman runs, each row starting on a byte.
        let rle = bytes("0111 011 0111 00000 0111 011 0111");
        assert_eq!(
            decode(&rle, 8, 2, Scheme::Rle).expect("reads"),
            [0x3C, 0x3C]
        );
        // Data that ends early: refused inside the first row, and white after
        // the rows read under T.6. Bits past the end read as zeros while any
        // of the data is unread, so a run cut off by the end is an
        // end-of-line code where a run is due, and the row is white from
        // there.
        assert_eq!(
            decode(&[], 8, 1, Scheme::Group4).expect_err("empty"),
            ReadError::Invalid("the data ends inside row 1 of 1".to_string())
        );
        assert_eq!(
            decode(&bytes("001 0111"), 8, 1, Scheme::Group4).expect("reads what is there"),
            [0x00]
        );
        assert_eq!(
            decode(&bytes("001 0111 011 1"), 8, 3, Scheme::Group4).expect("reads what is there"),
            [0x3C, 0x00, 0x00]
        );
        assert_eq!(
            decode(&bytes("0111 011"), 8, 2, Scheme::Rle).expect_err("short"),
            ReadError::Invalid("the data ends inside row 2 of 2".to_string())
        );
    }

    #[test]
    fn make_up_codes_carry_long_runs_and_a_short_row_is_filled_white() {
        // White 64 + 3, black 2, under T.6 horizontal mode over 69 pixels.
        let g4 = bytes("001 11011 1000 11 000000000001 000000000001");
        let row = decode(&g4, 69, 1, Scheme::Group4).expect("reads");
        assert_eq!(row.len(), 9);
        assert_eq!(&row[..8], &[0; 8]);
        assert_eq!(row[8], 0b0001_1000);
        // A row whose codes stop at pixel 2 is white from there.
        let short = bytes("000000000001 0111 000000000001");
        assert_eq!(
            decode(&short, 8, 1, Scheme::Group3 { two_d: false }).expect("reads"),
            [0x00]
        );
    }
}
