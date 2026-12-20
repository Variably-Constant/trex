//! LZMA, as the LZMA SDK specifies it: a range coder over adaptive bit
//! probabilities, literals coded under their context, matches as a length and
//! a distance with four repeat distances; read as an LZMA1 stream with a known
//! or an unknown size, as the LZMA-alone file format, and as LZMA2's chunks,
//! which reset the dictionary, the state and the properties as each chunk's
//! control byte says; with the BCJ x86 and delta filters that xz and 7z put
//! before it. Every literal, match and uncompressed chunk is recorded with the
//! bytes it took and made, for a lens that maps the bytes back. The bytes and
//! the records are written through `crate::ahead::Writer`, a match copied
//! from its distance back in steps, into room the system may refuse, which a
//! decode says as [`ReadError::Refused`].

use crate::ahead::Writer;
use crate::inflate::Inflated;
use crate::spill::{Buffer, Placement, ReadError, Refused, room_ahead};

/// The literal, literal-position and position bits of a stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Properties {
    pub lc: u32,
    pub lp: u32,
    pub pb: u32,
}

impl Properties {
    /// The properties a stream's byte codes, `(pb * 5 + lp) * 9 + lc`.
    ///
    /// # Errors
    ///
    /// A byte of 225 or over, which codes no properties.
    pub fn from_byte(byte: u8) -> Result<Properties, String> {
        if byte >= 225 {
            return Err(format!("a properties byte of {byte}, where the largest is 224"));
        }
        let lc = u32::from(byte % 9);
        let rest = byte / 9;
        Ok(Properties { lc, lp: u32::from(rest % 5), pb: u32::from(rest / 5) })
    }
}

/// The dictionary size an LZMA2 filter's one property byte codes: two or
/// three times a power of two, from 4 KiB up, with 40 the largest size.
///
/// # Errors
///
/// A byte over 40.
pub fn dictionary_size(byte: u8) -> Result<u32, String> {
    match byte {
        0..=39 => Ok((2 | u32::from(byte & 1)) << (byte / 2 + 11)),
        40 => Ok(u32::MAX),
        _ => Err(format!("an LZMA2 dictionary size byte of {byte}, where the largest is 40")),
    }
}

/// What the range coder's first byte may hold: the coder's own output shifts
/// it out, so the LZMA SDK writes zero and refuses anything else, while lzip
/// uses it to mark a member and reads any value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstByte {
    Zero,
    Any,
}

/// The range decoder over one stretch of input.
struct Range<'a> {
    data: &'a [u8],
    pos: usize,
    end: usize,
    range: u32,
    code: u32,
}

impl<'a> Range<'a> {
    /// A decoder over `data[start..end]`, whose first byte is as `first`
    /// allows and whose next four start the code.
    fn new(data: &'a [u8], start: usize, end: usize, first: FirstByte) -> Result<Range<'a>, String> {
        let Some(head) = data.get(start..end).and_then(|d| d.get(..5)) else {
            return Err(format!("the range coder's data at byte {start} is under five bytes"));
        };
        if head[0] != 0 && first == FirstByte::Zero {
            return Err(format!("the range coder's first byte at {start} is {}, not 0", head[0]));
        }
        let code = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
        if code == u32::MAX {
            return Err(format!("the range coder's first code at {start} is all ones"));
        }
        Ok(Range { data, pos: start + 5, end, range: u32::MAX, code })
    }

    #[inline]
    fn byte(&mut self) -> Result<u8, String> {
        if self.pos >= self.end {
            return Err(format!("the range coder runs past the end of its data at byte {}", self.pos));
        }
        let b = self.data[self.pos];
        self.pos += 1;
        Ok(b)
    }

    #[inline]
    fn normalize(&mut self) -> Result<(), String> {
        if self.range < 1 << 24 {
            self.range <<= 8;
            self.code = (self.code << 8) | u32::from(self.byte()?);
        }
        Ok(())
    }

    /// One bit under the adaptive probability `prob`, which moves toward the
    /// bit read.
    #[inline]
    fn bit(&mut self, prob: &mut u16) -> Result<u32, String> {
        let bound = (self.range >> 11) * u32::from(*prob);
        let bit = if self.code < bound {
            self.range = bound;
            *prob += (2048 - *prob) >> 5;
            0
        } else {
            self.range -= bound;
            self.code -= bound;
            *prob -= *prob >> 5;
            1
        };
        self.normalize()?;
        Ok(bit)
    }

    /// `count` bits coded with a fixed probability of one half.
    fn direct(&mut self, count: u32) -> Result<u32, String> {
        let mut result = 0u32;
        for _ in 0..count {
            self.range >>= 1;
            self.code = self.code.wrapping_sub(self.range);
            let t = 0u32.wrapping_sub(self.code >> 31);
            self.code = self.code.wrapping_add(self.range & t);
            if self.code == self.range {
                return Err(format!("the range coder is corrupt at byte {}", self.pos));
            }
            self.normalize()?;
            result = (result << 1).wrapping_add(t.wrapping_add(1));
        }
        Ok(result)
    }

    /// Whether the coder has nothing in flight, as it has after the last
    /// symbol of a stream.
    fn finished(&self) -> bool {
        self.code == 0
    }
}

/// Reads `bits` bits as a tree of probabilities, most significant first.
#[inline]
fn tree(rc: &mut Range<'_>, probs: &mut [u16], bits: u32) -> Result<u32, String> {
    let mut m = 1usize;
    for _ in 0..bits {
        m = (m << 1) + rc.bit(&mut probs[m])? as usize;
    }
    Ok((m - (1 << bits)) as u32)
}

/// Reads `bits` bits as a tree of probabilities, least significant first.
#[inline]
fn tree_reverse(rc: &mut Range<'_>, probs: &mut [u16], bits: u32) -> Result<u32, String> {
    let mut m = 1usize;
    let mut symbol = 0u32;
    for i in 0..bits {
        let bit = rc.bit(&mut probs[m])?;
        m = (m << 1) + bit as usize;
        symbol |= bit << i;
    }
    Ok(symbol)
}

const PROB_INIT: u16 = 1024;
const STATES: usize = 12;
const POS_STATES: usize = 16;
const LEN_LOW_BITS: u32 = 3;
const LEN_MID_BITS: u32 = 3;
const LEN_HIGH_BITS: u32 = 8;
const MATCH_MIN: u32 = 2;
const END_POS_MODEL: u32 = 14;
const FULL_DISTANCES: u32 = 128;
const ALIGN_BITS: u32 = 4;

/// The length coder: a choice between the low, the mid and the high tree.
struct Lengths {
    choice: u16,
    choice2: u16,
    low: [[u16; 1 << LEN_LOW_BITS]; POS_STATES],
    mid: [[u16; 1 << LEN_MID_BITS]; POS_STATES],
    high: [u16; 1 << LEN_HIGH_BITS],
}

impl Lengths {
    fn new() -> Lengths {
        Lengths {
            choice: PROB_INIT,
            choice2: PROB_INIT,
            low: [[PROB_INIT; 1 << LEN_LOW_BITS]; POS_STATES],
            mid: [[PROB_INIT; 1 << LEN_MID_BITS]; POS_STATES],
            high: [PROB_INIT; 1 << LEN_HIGH_BITS],
        }
    }

    /// A length less its minimum of two: 0 to 7 from the low tree, 8 to 15
    /// from the mid, 16 to 271 from the high.
    #[inline]
    fn decode(&mut self, rc: &mut Range<'_>, pos_state: usize) -> Result<u32, String> {
        if rc.bit(&mut self.choice)? == 0 {
            return tree(rc, &mut self.low[pos_state], LEN_LOW_BITS);
        }
        if rc.bit(&mut self.choice2)? == 0 {
            return Ok(8 + tree(rc, &mut self.mid[pos_state], LEN_MID_BITS)?);
        }
        Ok(16 + tree(rc, &mut self.high, LEN_HIGH_BITS)?)
    }
}

/// The adaptive model of a stream: its probabilities, its state and its four
/// repeat distances, which LZMA2 keeps or resets between chunks.
struct Model {
    props: Properties,
    literal: Vec<u16>,
    is_match: [[u16; POS_STATES]; STATES],
    is_rep: [u16; STATES],
    is_rep_g0: [u16; STATES],
    is_rep_g1: [u16; STATES],
    is_rep_g2: [u16; STATES],
    is_rep0_long: [[u16; POS_STATES]; STATES],
    pos_slot: [[u16; 64]; 4],
    pos_decoders: [u16; 1 + (FULL_DISTANCES - END_POS_MODEL) as usize],
    align: [u16; 1 << ALIGN_BITS],
    lengths: Lengths,
    rep_lengths: Lengths,
    state: usize,
    reps: [u32; 4],
}

impl Model {
    fn new(props: Properties) -> Model {
        Model::with_literal(props, vec![PROB_INIT; 0x300 << (props.lc + props.lp)])
    }

    /// A model under `props` whose literal probabilities are `literal`, every
    /// other probability even, the state the first and the repeat distances
    /// zero.
    fn with_literal(props: Properties, literal: Vec<u16>) -> Model {
        Model {
            props,
            literal,
            is_match: [[PROB_INIT; POS_STATES]; STATES],
            is_rep: [PROB_INIT; STATES],
            is_rep_g0: [PROB_INIT; STATES],
            is_rep_g1: [PROB_INIT; STATES],
            is_rep_g2: [PROB_INIT; STATES],
            is_rep0_long: [[PROB_INIT; POS_STATES]; STATES],
            pos_slot: [[PROB_INIT; 64]; 4],
            pos_decoders: [PROB_INIT; 1 + (FULL_DISTANCES - END_POS_MODEL) as usize],
            align: [PROB_INIT; 1 << ALIGN_BITS],
            lengths: Lengths::new(),
            rep_lengths: Lengths::new(),
            state: 0,
            reps: [0; 4],
        }
    }

    /// Every probability back to even, the state to the first and the repeat
    /// distances to zero, in place: the literal probabilities keep their room,
    /// so a reset makes no allocation.
    fn reset(&mut self) {
        let mut literal = std::mem::take(&mut self.literal);
        literal.fill(PROB_INIT);
        *self = Model::with_literal(self.props, literal);
    }

    /// The distance a match's position slot codes, less one, or `u32::MAX`
    /// for the end marker.
    fn distance(&mut self, rc: &mut Range<'_>, len: u32) -> Result<u32, String> {
        let len_state = len.min(3) as usize;
        let pos_slot = tree(rc, &mut self.pos_slot[len_state], 6)?;
        if pos_slot < 4 {
            return Ok(pos_slot);
        }
        let direct_bits = (pos_slot >> 1) - 1;
        let mut dist = (2 | (pos_slot & 1)) << direct_bits;
        if pos_slot < END_POS_MODEL {
            let base = (dist - pos_slot) as usize;
            dist += tree_reverse(rc, &mut self.pos_decoders[base..], direct_bits)?;
        } else {
            dist = dist.wrapping_add(rc.direct(direct_bits - ALIGN_BITS)? << ALIGN_BITS);
            dist = dist.wrapping_add(tree_reverse(rc, &mut self.align, ALIGN_BITS)?);
        }
        Ok(dist)
    }
}

/// The window the symbols write into: the whole output so far, whose bytes
/// and records the symbols append through writers, with the point of the
/// last dictionary reset, before which no match may reach. Each call of
/// [`symbols`] makes its own, so its loop holds the writers' places, counts
/// and rooms as values of its own, which it may keep in registers.
struct Window<'o> {
    bytes: Writer<'o, Buffer>,
    records: Writer<'o, Vec<u32>>,
    dict_start: usize,
    dict_size: u32,
}

impl<'o> Window<'o> {
    /// A window over `out`, whose bytes from `dict_start` on a match may
    /// reach back into.
    fn new(out: &'o mut Inflated, dict_start: usize, dict_size: u32) -> Window<'o> {
        Window { bytes: Writer::new(&mut out.bytes), records: Writer::new(&mut out.symbols), dict_start, dict_size }
    }

    #[inline]
    fn len(&self) -> usize {
        self.bytes.len()
    }

    #[inline]
    fn held(&self) -> usize {
        self.bytes.len() - self.dict_start
    }

    #[inline]
    fn byte_back(&self, dist: u32) -> u8 {
        self.bytes.as_slice()[self.bytes.len() - 1 - dist as usize]
    }

    #[inline]
    fn push(&mut self, byte: u8) -> Result<(), Refused> {
        self.bytes.try_push(byte)
    }

    /// Appends the `len` bytes of a match whose distance less one is `dist`.
    #[inline]
    fn copy(&mut self, dist: u32, len: u32) -> Result<(), Refused> {
        self.bytes.try_copy_back(dist as usize + 1, len as usize)
    }

    /// Records that `read_bits` bits of input made `made` bytes, in entries
    /// that fit, as [`Inflated::advance`] records them.
    #[inline]
    fn advance(&mut self, mut made: usize, mut read_bits: usize) -> Result<(), Refused> {
        loop {
            let m = made.min(0xFFFF);
            let r = read_bits.min(0xFFFF);
            self.records.try_push((r as u32) << 16 | m as u32)?;
            made -= m;
            read_bits -= r;
            if made == 0 && read_bits == 0 {
                return Ok(());
            }
        }
    }

    /// Hands the bytes and the records written to the output.
    fn finish(self) {
        self.bytes.finish();
        self.records.finish();
    }
}

/// How a stretch of LZMA symbols may end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// The end marker ends it; the size, where given, is checked against it.
    Marker,
    /// The size ends it; a marker there is allowed as well.
    SizeOrMarker,
    /// The size ends it, with no marker allowed.
    SizeOnly,
}

/// Where [`symbols`] stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stopped {
    /// The stretch ended: its size made, or its end marker read.
    Ended,
    /// The output holds the bytes asked for, and the stretch goes on from the
    /// next symbol.
    Asked,
}

/// Decodes symbols from `rc` onto `out`, whose bytes from `dict_start` on a
/// match may reach back into, no further than `dict_size` bytes, until `size`
/// bytes are made or the end marker comes, as `ending` allows. A stretch read
/// on from where a head stopped is handed the bytes it has left as `size` and
/// those it made before as `made_before`, which its errors count with what it
/// makes, so they say what one read of the stretch says. Each symbol's record
/// is written where `MAP` is true. Where `HEAD` is true it stops sooner,
/// before the first symbol once `out` holds `want` bytes or more; where it is
/// false, `want` is not read. The bytes and the records go through a
/// [`Window`] of its own, handed to `out` where the symbols stop.
///
/// # Errors
///
/// [`ReadError::Invalid`] where the symbols break, naming the byte, and
/// [`ReadError::Refused`] where the system refuses the memory for the bytes
/// or the records.
#[allow(clippy::too_many_arguments)]
fn symbols<const MAP: bool, const HEAD: bool>(model: &mut Model, rc: &mut Range<'_>, out: &mut Inflated, dict_start: usize, dict_size: u32, size: Option<u64>, ending: Ending, want: usize, made_before: u64) -> Result<Stopped, ReadError> {
    let mut window = Window::new(out, dict_start, dict_size);
    let start = window.len();
    let pb_mask = (1usize << model.props.pb) - 1;
    let lp_mask = (1usize << model.props.lp) - 1;
    loop {
        if HEAD && window.len() >= want {
            window.finish();
            return Ok(Stopped::Asked);
        }
        let made = (window.len() - start) as u64;
        let full = size.is_some_and(|n| made >= n);
        if full && ending != Ending::Marker && rc.finished() {
            window.finish();
            return Ok(Stopped::Ended);
        }
        let before = rc.pos;
        let pos_state = window.held() & pb_mask;
        let state = model.state;
        if rc.bit(&mut model.is_match[state][pos_state])? == 0 {
            if full {
                return Err(ReadError::Invalid(format!("a literal after the {} bytes the size states, at byte {}", made_before + made, rc.pos)));
            }
            let prev = if window.held() > 0 { window.byte_back(0) } else { 0 };
            let lit_state = ((window.held() & lp_mask) << model.props.lc) + (usize::from(prev) >> (8 - model.props.lc));
            let probs = &mut model.literal[0x300 * lit_state..0x300 * (lit_state + 1)];
            let mut symbol = 1usize;
            if state >= 7 {
                let mut match_byte = u32::from(window.byte_back(model.reps[0]));
                loop {
                    let match_bit = ((match_byte >> 7) & 1) as usize;
                    match_byte <<= 1;
                    let bit = rc.bit(&mut probs[((1 + match_bit) << 8) + symbol])? as usize;
                    symbol = (symbol << 1) | bit;
                    if match_bit != bit || symbol >= 0x100 {
                        break;
                    }
                }
            }
            while symbol < 0x100 {
                symbol = (symbol << 1) | rc.bit(&mut probs[symbol])? as usize;
            }
            window.push((symbol - 0x100) as u8)?;
            model.state = if state < 4 { 0 } else if state < 10 { state - 3 } else { state - 6 };
            if MAP {
                window.advance(1, (rc.pos - before) * 8)?;
            }
            continue;
        }
        let len;
        if rc.bit(&mut model.is_rep[state])? != 0 {
            if full {
                return Err(ReadError::Invalid(format!("a match after the {} bytes the size states, at byte {}", made_before + made, rc.pos)));
            }
            if window.held() == 0 {
                return Err(ReadError::Invalid(format!("a repeat match before any byte, at byte {}", rc.pos)));
            }
            if rc.bit(&mut model.is_rep_g0[state])? == 0 {
                if rc.bit(&mut model.is_rep0_long[state][pos_state])? == 0 {
                    model.state = if state < 7 { 9 } else { 11 };
                    let b = window.byte_back(model.reps[0]);
                    window.push(b)?;
                    if MAP {
                        window.advance(1, (rc.pos - before) * 8)?;
                    }
                    continue;
                }
            } else {
                let dist = if rc.bit(&mut model.is_rep_g1[state])? == 0 {
                    model.reps[1]
                } else {
                    let d = if rc.bit(&mut model.is_rep_g2[state])? == 0 {
                        model.reps[2]
                    } else {
                        let d = model.reps[3];
                        model.reps[3] = model.reps[2];
                        d
                    };
                    model.reps[2] = model.reps[1];
                    d
                };
                model.reps[1] = model.reps[0];
                model.reps[0] = dist;
            }
            len = model.rep_lengths.decode(rc, pos_state)?;
            model.state = if state < 7 { 8 } else { 11 };
        } else {
            model.reps[3] = model.reps[2];
            model.reps[2] = model.reps[1];
            model.reps[1] = model.reps[0];
            len = model.lengths.decode(rc, pos_state)?;
            model.state = if state < 7 { 7 } else { 10 };
            let dist = model.distance(rc, len)?;
            if dist == u32::MAX {
                if ending == Ending::SizeOnly {
                    return Err(ReadError::Invalid(format!("an end marker in a chunk, at byte {}", rc.pos)));
                }
                if !rc.finished() {
                    return Err(ReadError::Invalid(format!("the range coder is not finished after the end marker, at byte {}", rc.pos)));
                }
                if let Some(n) = size
                    && made != n
                {
                    return Err(ReadError::Invalid(format!("the end marker comes after {} of the {} bytes the size states", made_before + made, made_before + n)));
                }
                if MAP {
                    window.advance(0, (rc.pos - before) * 8)?;
                }
                window.finish();
                return Ok(Stopped::Ended);
            }
            if full {
                return Err(ReadError::Invalid(format!("a match after the {} bytes the size states, at byte {}", made_before + made, rc.pos)));
            }
            if dist >= window.dict_size || dist as usize >= window.held() {
                return Err(ReadError::Invalid(format!("a match distance of {} where the dictionary holds {} bytes, at byte {}", u64::from(dist) + 1, window.held(), rc.pos)));
            }
            model.reps[0] = dist;
        }
        let len = len + MATCH_MIN;
        if let Some(n) = size
            && n - made < u64::from(len)
        {
            return Err(ReadError::Invalid(format!("a match of {len} bytes after {} of the {} bytes the size states, at byte {}", made_before + made, made_before + n, rc.pos)));
        }
        window.copy(model.reps[0], len)?;
        if MAP {
            window.advance(len as usize, (rc.pos - before) * 8)?;
        }
    }
}

/// The bytes the LZMA1 stream at the start of `data` holds, under `props` and
/// a dictionary of `dict_size` bytes: `size` bytes where the size is known,
/// with an end marker allowed after them, else up to the end marker; `first`
/// says what the range coder's first byte may hold.
///
/// # Errors
///
/// [`ReadError::Invalid`] for a range coder that does not open or runs out
/// of data, a match reaching before the window or past the size, a size the
/// end marker contradicts, or a stream that ends in the middle of the coder's
/// work, each naming the byte; [`ReadError::Refused`] where the system
/// refuses the memory for the bytes or the records.
pub fn decode_lzma1(data: &[u8], props: Properties, dict_size: u32, size: Option<u64>, first: FirstByte) -> Result<Inflated, ReadError> {
    let mut out = Inflated::default();
    let mut model = Model::new(props);
    let mut rc = Range::new(data, 0, data.len(), first)?;
    out.try_advance(0, 5 * 8)?;
    let ending = if size.is_some() { Ending::SizeOrMarker } else { Ending::Marker };
    symbols::<true, false>(&mut model, &mut rc, &mut out, 0, dict_size.max(4096), size, ending, usize::MAX, 0)?;
    out.consumed = rc.pos;
    Ok(out)
}

/// An LZMA1 stream that ends in its marker, read a stretch at a time: its
/// model, and its range coder where the next symbol starts. Read by
/// [`Lzma1::head`] and then [`Lzma1::rest`], it makes the bytes and takes the
/// input [`decode_lzma1`] does with no size given, and records no entries.
/// [`Lzma1::reopen`] reads the next stream under the same properties on the
/// same model, reset in place, so the streams of a file make one model. The
/// model is held in place, under four kilobytes, its literal probabilities
/// in a vector of their own, so a stream read where it is opened allocates
/// those probabilities alone; one kept to be read on later is boxed by
/// whatever keeps it.
pub(crate) struct Lzma1<'a> {
    model: Model,
    rc: Range<'a>,
    dict_size: u32,
}

impl<'a> Lzma1<'a> {
    /// The LZMA1 stream at the start of `data`, under `props` and a
    /// dictionary of `dict_size` bytes, its range coder's first byte as
    /// `first` allows.
    ///
    /// # Errors
    ///
    /// A range coder that does not open, as [`decode_lzma1`] says it.
    pub(crate) fn open(data: &'a [u8], props: Properties, dict_size: u32, first: FirstByte) -> Result<Lzma1<'a>, ReadError> {
        let rc = Range::new(data, 0, data.len(), first)?;
        Ok(Lzma1 { model: Model::new(props), rc, dict_size: dict_size.max(4096) })
    }

    /// The LZMA1 stream at the start of `data` in this one's place, under its
    /// properties and a dictionary of `dict_size` bytes, its range coder's
    /// first byte as `first` allows, its model reset in place.
    ///
    /// # Errors
    ///
    /// A range coder that does not open, as [`decode_lzma1`] says it.
    pub(crate) fn reopen(&mut self, data: &'a [u8], dict_size: u32, first: FirstByte) -> Result<(), ReadError> {
        self.rc = Range::new(data, 0, data.len(), first)?;
        self.model.reset();
        self.dict_size = dict_size.max(4096);
        Ok(())
    }

    /// Appends the stream's bytes to `out`, whose bytes from `start` on are
    /// this stream's, until `out` holds `want` bytes or more or the end marker
    /// comes; whether the marker came. The symbol that makes the `want`th
    /// byte may make up to 272 more, which `out` keeps.
    ///
    /// # Errors
    ///
    /// What [`decode_lzma1`] refuses of the symbols read, naming the same
    /// byte.
    pub(crate) fn head(&mut self, out: &mut Inflated, start: usize, want: usize) -> Result<bool, ReadError> {
        let stopped = symbols::<false, true>(&mut self.model, &mut self.rc, out, start, self.dict_size, None, Ending::Marker, want, 0)?;
        Ok(stopped == Stopped::Ended)
    }

    /// Appends the rest of the stream's bytes to `out`, whose bytes from
    /// `start` on are this stream's, to the end marker; how many bytes of its
    /// data the stream took.
    ///
    /// # Errors
    ///
    /// What [`decode_lzma1`] refuses of the symbols read, naming the same
    /// byte.
    pub(crate) fn rest(&mut self, out: &mut Inflated, start: usize) -> Result<usize, ReadError> {
        symbols::<false, false>(&mut self.model, &mut self.rc, out, start, self.dict_size, None, Ending::Marker, usize::MAX, 0)?;
        Ok(self.rc.pos)
    }

    /// How many bytes of its data the stream has taken.
    pub(crate) fn taken(&self) -> usize {
        self.rc.pos
    }
}

/// The bytes an LZMA-alone file holds: a header of the properties byte, the
/// dictionary size and the uncompressed size, all ones for unknown, then the
/// LZMA1 stream.
///
/// # Errors
///
/// [`ReadError::Invalid`] for a header cut short or with a properties byte
/// that codes none; and what [`decode_lzma1`] refuses.
pub fn decode_alone(data: &[u8]) -> Result<Inflated, ReadError> {
    let Some(header) = data.get(..13) else {
        return Err(ReadError::Invalid(format!("an LZMA-alone header of {} bytes, under 13", data.len())));
    };
    let props = Properties::from_byte(header[0])?;
    let dict_size = u32::from_le_bytes([header[1], header[2], header[3], header[4]]);
    let size = u64::from_le_bytes([header[5], header[6], header[7], header[8], header[9], header[10], header[11], header[12]]);
    let inner = decode_lzma1(&data[13..], props, dict_size, (size != u64::MAX).then_some(size), FirstByte::Zero)?;
    let mut out = Inflated::default();
    out.try_advance(0, 13 * 8)?;
    out.bytes = inner.bytes;
    crate::spill::grow(&mut out.symbols, inner.symbols.len(), true)?;
    out.symbols.extend_from_slice(&inner.symbols);
    out.consumed = inner.consumed + 13;
    Ok(out)
}

/// What the LZMA2 chunks at the start of `data` make and take, read from
/// their headers alone up to and including the end byte: each chunk states
/// the bytes it makes and the bytes its data takes ahead of that data, so
/// the walk decodes nothing. `None` where a header is cut short, a control
/// byte is one LZMA2 reserves, or no end byte comes, each of which decoding
/// refuses, naming the byte.
pub(crate) fn lzma2_sizes(data: &[u8]) -> Option<(u64, usize)> {
    let mut pos = 0usize;
    let mut made = 0u64;
    loop {
        let control = *data.get(pos)?;
        pos += 1;
        match control {
            0 => return Some((made, pos)),
            1 | 2 => {
                let sizes = data.get(pos..pos + 2)?;
                let size = usize::from(u16::from_be_bytes([sizes[0], sizes[1]])) + 1;
                pos = pos.checked_add(2 + size)?;
                made += size as u64;
            }
            0x80..=0xFF => {
                let sizes = data.get(pos..pos + 4)?;
                made += (u64::from(control & 0x1F) << 16) + u64::from(u16::from_be_bytes([sizes[0], sizes[1]])) + 1;
                let packed = usize::from(u16::from_be_bytes([sizes[2], sizes[3]])) + 1;
                pos = pos.checked_add(4 + usize::from(control >= 0xC0) + packed)?;
            }
            _ => return None,
        }
    }
}

/// The bytes the LZMA2 chunks at the start of `data` hold, under a dictionary
/// of `dict_size` bytes, up to and including the end byte.
///
/// # Errors
///
/// [`ReadError::Invalid`] for a first chunk that does not reset the
/// dictionary, a chunk that sets no properties where none are set,
/// properties with more than four literal and literal-position bits
/// together, a reserved control byte, a chunk cut short, a chunk whose data
/// makes other than its stated size or leaves the range coder unfinished, an
/// end marker inside a chunk, and what the LZMA symbols refuse, each naming
/// the byte, or `TREX_SPILL` holding a value it does not take;
/// [`ReadError::Refused`] where the system refuses the memory for the bytes
/// or the records.
pub fn decode_lzma2(data: &[u8], dict_size: u32) -> Result<Inflated, ReadError> {
    decode_lzma2_making(data, dict_size, lzma2_sizes(data))
}

/// The output a decode of LZMA2 chunks starts from: empty, with room ahead
/// where `sizes` gives what [`lzma2_sizes`] read from the chunk headers, the
/// bytes the chunks state they make and the bytes they take. The room is for
/// the bytes stated and the [`OVERRUN`](crate::ahead::OVERRUN) bytes a
/// match's steps may write past them, so the last match makes no more room,
/// and for a map entry for each byte taken, each as far as [`room_ahead`]
/// gives for the bytes taken, where the physical memory free holds both as
/// [`Placement::room`] reads it. The bytes the chunks take are the input
/// counted: the data handed to a decode may run on past the end byte, to the
/// end of a file.
///
/// # Errors
///
/// [`ReadError::Invalid`] for `TREX_SPILL` holding a value it does not take;
/// [`ReadError::Refused`] where the system refuses the room it reads as
/// free.
fn lzma2_room(sizes: Option<(u64, usize)>) -> Result<Inflated, ReadError> {
    let mut out = Inflated::default();
    lzma2_room_for(&mut out, sizes, true)?;
    Ok(out)
}

/// Makes `out`, which holds only bytes the chunks made, the room
/// [`lzma2_room`] makes for `sizes`: room for the bytes stated past those it
/// holds, and, where `map`, for the map's entries. A rest read on from a head
/// that made the first bytes, and keeps no map, is given the room for its
/// bytes the whole decode has.
///
/// # Errors
///
/// As [`lzma2_room`].
pub(crate) fn lzma2_room_for(out: &mut Inflated, sizes: Option<(u64, usize)>, map: bool) -> Result<(), ReadError> {
    let Some((made, took)) = sizes else {
        return Ok(());
    };
    let stated = match usize::try_from(made) {
        Ok(stated) => stated,
        Err(_wider_than_an_address) => usize::MAX,
    };
    let ahead = room_ahead(stated.saturating_add(crate::ahead::OVERRUN), took);
    // The map's room in bytes, four to an entry.
    let entries = if map { room_ahead(took.saturating_mul(4), took) } else { 0 };
    if Placement::Measured.room()?.is_some_and(|free| (ahead as u64).saturating_add(entries as u64) <= free) {
        out.bytes.try_reserve_exact(ahead.saturating_sub(out.bytes.len()))?;
        crate::spill::grow(&mut out.symbols, entries / 4, true)?;
    }
    Ok(())
}

/// [`decode_lzma2`], its output starting from the room [`lzma2_room`] makes
/// for `sizes`: bytes made into room are written once, where growing as they
/// come copies them each time the room doubles.
///
/// # Errors
///
/// What [`decode_lzma2`] refuses.
pub(crate) fn decode_lzma2_making(data: &[u8], dict_size: u32, sizes: Option<(u64, usize)>) -> Result<Inflated, ReadError> {
    let mut out = lzma2_room(sizes)?;
    let mut chunks = Lzma2::new(data, dict_size);
    chunks.read::<true, false>(&mut out, usize::MAX)?;
    out.consumed = chunks.pos;
    Ok(out)
}

/// LZMA2's chunks read a stretch at a time: where the next chunk's control
/// byte is, the model and the dictionary the chunks before it set, and the
/// chunk a stretch stopped inside, read on from where it stopped. Read whole
/// by [`decode_lzma2_making`], with a record for each symbol and chunk
/// header, and by a head and then its rest, which record none; the bytes and
/// every error, at the byte it names, are the same. The model is held in
/// place, as [`Lzma1`] holds its own, so chunks read where they are opened
/// allocate their literal probabilities alone, and chunks kept to be read on
/// later are boxed by whatever keeps them.
pub(crate) struct Lzma2<'a> {
    data: &'a [u8],
    dict_size: u32,
    model: Option<Model>,
    need_props: bool,
    need_dict_reset: bool,
    /// Where the last dictionary reset put the output, before which no match
    /// may reach.
    dict_start: usize,
    /// Where the next chunk's control byte is, or, inside an LZMA chunk,
    /// where its data starts.
    pos: usize,
    inside: Option<Chunk<'a>>,
}

/// The chunk a stretch stopped inside: an LZMA chunk, its range coder where
/// its next symbol starts, the bytes its data takes and makes and the byte of
/// the output its bytes start at; or an uncompressed chunk, the bytes of it
/// yet to be copied.
enum Chunk<'a> {
    Lzma { rc: Range<'a>, packed: usize, unpacked: u64, start: usize },
    Stored { left: &'a [u8] },
}

impl<'a> Lzma2<'a> {
    /// The LZMA2 chunks at the start of `data`, under a dictionary of
    /// `dict_size` bytes, none read yet.
    pub(crate) fn new(data: &'a [u8], dict_size: u32) -> Lzma2<'a> {
        Lzma2 { data, dict_size: dict_size.max(4096), model: None, need_props: true, need_dict_reset: true, dict_start: 0, pos: 0, inside: None }
    }

    /// Appends the chunks' bytes to `out`, which holds no bytes of another
    /// stream, up to and including the end byte; or, where `HEAD`, until
    /// `out` holds `want` bytes or more: before the next symbol of an LZMA
    /// chunk, inside an uncompressed chunk at the byte asked, or between
    /// chunks. Whether the end byte was read. A record for each symbol, chunk
    /// header and uncompressed chunk is written where `MAP`, which is never
    /// asked with `HEAD`, so a chunk is split only where no records are.
    ///
    /// # Errors
    ///
    /// What [`decode_lzma2`] refuses, each naming the byte of the chunks.
    fn read<const MAP: bool, const HEAD: bool>(&mut self, out: &mut Inflated, want: usize) -> Result<bool, ReadError> {
        loop {
            match self.inside.take() {
                Some(Chunk::Lzma { mut rc, packed, unpacked, start }) => {
                    let Some(model) = self.model.as_mut() else {
                        return Err(ReadError::Invalid(format!("an LZMA2 chunk at byte {} without properties where the stream has set none", self.pos)));
                    };
                    let made_before = (out.bytes.len() - start) as u64;
                    if symbols::<MAP, HEAD>(model, &mut rc, out, self.dict_start, self.dict_size, Some(unpacked - made_before), Ending::SizeOnly, want, made_before)? == Stopped::Asked {
                        self.inside = Some(Chunk::Lzma { rc, packed, unpacked, start });
                        return Ok(false);
                    }
                    if rc.pos != self.pos + packed {
                        return Err(ReadError::Invalid(format!("an LZMA2 chunk of {packed} bytes at byte {} whose symbols take {}", self.pos, rc.pos - self.pos)));
                    }
                    self.pos += packed;
                }
                Some(Chunk::Stored { left }) => {
                    let take = if HEAD { left.len().min(want.saturating_sub(out.bytes.len())) } else { left.len() };
                    out.bytes.try_extend_from_slice(&left[..take])?;
                    if take < left.len() {
                        self.inside = Some(Chunk::Stored { left: &left[take..] });
                        return Ok(false);
                    }
                }
                None => {}
            }
            if HEAD && out.bytes.len() >= want {
                return Ok(false);
            }
            if self.chunk::<MAP>(out)? {
                return Ok(true);
            }
        }
    }

    /// Reads the header of the chunk at the next control byte, and, for an
    /// LZMA chunk, opens its range coder, leaving the chunk to be read as
    /// the one inside; an uncompressed chunk is copied whole where `MAP`,
    /// with its record, and is left to be copied otherwise. Whether it was the
    /// end byte.
    fn chunk<const MAP: bool>(&mut self, out: &mut Inflated) -> Result<bool, ReadError> {
        let data = self.data;
        let mut pos = self.pos;
        let Some(&control) = data.get(pos) else {
            return Err(ReadError::Invalid(format!("the LZMA2 chunks end without an end byte, at byte {pos}")));
        };
        let chunk_at = pos;
        pos += 1;
        if control == 0 {
            if MAP {
                out.try_advance(0, 8)?;
            }
            self.pos = pos;
            return Ok(true);
        }
        if control >= 0xE0 || control == 1 {
            self.need_props = true;
            self.need_dict_reset = false;
            self.dict_start = out.bytes.len();
        } else if self.need_dict_reset {
            return Err(ReadError::Invalid(format!("the first LZMA2 chunk, at byte {chunk_at}, does not reset the dictionary")));
        }
        if control >= 0x80 {
            let Some(sizes) = data.get(pos..pos + 4) else {
                return Err(ReadError::Invalid(format!("an LZMA2 chunk header cut short at byte {pos}")));
            };
            let unpacked = (u64::from(control & 0x1F) << 16) + u64::from(u16::from_be_bytes([sizes[0], sizes[1]])) + 1;
            let packed = usize::from(u16::from_be_bytes([sizes[2], sizes[3]])) + 1;
            pos += 4;
            if control >= 0xC0 {
                let Some(&byte) = data.get(pos) else {
                    return Err(ReadError::Invalid(format!("an LZMA2 chunk header cut short at byte {pos}")));
                };
                pos += 1;
                let props = Properties::from_byte(byte)?;
                if props.lc + props.lp > 4 {
                    return Err(ReadError::Invalid(format!("LZMA2 properties with lc {} and lp {}, over 4 together, at byte {}", props.lc, props.lp, pos - 1)));
                }
                self.need_props = false;
                self.model = Some(Model::new(props));
            } else if self.need_props {
                return Err(ReadError::Invalid(format!("an LZMA2 chunk at byte {chunk_at} without properties where the stream has set none")));
            } else if control >= 0xA0
                && let Some(m) = self.model.as_mut()
            {
                m.reset();
            }
            if self.model.is_none() {
                return Err(ReadError::Invalid(format!("an LZMA2 chunk at byte {chunk_at} without properties where the stream has set none")));
            }
            if data.len() < pos + packed {
                return Err(ReadError::Invalid(format!("an LZMA2 chunk of {packed} bytes cut short at byte {pos}")));
            }
            let rc = Range::new(data, pos, pos + packed, FirstByte::Zero)?;
            if MAP {
                out.try_advance(0, (pos + 5 - chunk_at) * 8)?;
            }
            self.pos = pos;
            self.inside = Some(Chunk::Lzma { rc, packed, unpacked, start: out.bytes.len() });
        } else {
            if control > 2 {
                return Err(ReadError::Invalid(format!("a reserved LZMA2 control byte of {control:#04x} at byte {chunk_at}")));
            }
            let Some(sizes) = data.get(pos..pos + 2) else {
                return Err(ReadError::Invalid(format!("an LZMA2 chunk header cut short at byte {pos}")));
            };
            let size = usize::from(u16::from_be_bytes([sizes[0], sizes[1]])) + 1;
            pos += 2;
            let Some(stored) = data.get(pos..pos + size) else {
                return Err(ReadError::Invalid(format!("an uncompressed LZMA2 chunk of {size} bytes cut short at byte {pos}")));
            };
            if MAP {
                out.bytes.try_extend_from_slice(stored)?;
                out.try_advance(size, (size + 3) * 8)?;
            } else {
                self.inside = Some(Chunk::Stored { left: stored });
            }
            self.pos = pos + size;
        }
        Ok(false)
    }

    /// Appends the chunks' bytes to `out` until it holds `want` bytes or more
    /// or the end byte comes; whether the end byte came. The symbol that
    /// makes the `want`th byte may make up to 272 more, which `out` keeps.
    ///
    /// # Errors
    ///
    /// What [`decode_lzma2`] refuses of the chunks read, naming the same
    /// byte.
    pub(crate) fn head(&mut self, out: &mut Inflated, want: usize) -> Result<bool, ReadError> {
        self.read::<false, true>(out, want)
    }

    /// Appends the rest of the chunks' bytes to `out`, up to and including
    /// the end byte; how many bytes of the data the chunks took.
    ///
    /// # Errors
    ///
    /// What [`decode_lzma2`] refuses of the chunks read, naming the same
    /// byte.
    pub(crate) fn rest(mut self, out: &mut Inflated) -> Result<usize, ReadError> {
        self.read::<false, false>(out, usize::MAX)?;
        Ok(self.pos)
    }
}

/// Whether a byte is 0x00 or 0xFF, the high byte of a near call's target.
fn near(b: u8) -> bool {
    (b.wrapping_add(1) & 0xFE) == 0
}

/// Undoes the BCJ x86 filter over `data`, which starts at `start` in the
/// stream the filter was applied to: every E8 call and E9 jump whose target
/// was made absolute is made relative again, as the LZMA SDK's converter does
/// it, the last four bytes left as they are.
pub fn undo_x86(data: &mut [u8], start: u32) {
    if data.len() < 5 {
        return;
    }
    let size = data.len() - 4;
    let ip = start.wrapping_add(5);
    let mut mask = 0u32;
    let mut pos = 0usize;
    loop {
        let mut p = pos;
        while p < size && data[p] & 0xFE != 0xE8 {
            p += 1;
        }
        let d = p - pos;
        pos = p;
        if p >= size {
            return;
        }
        if d > 2 {
            mask = 0;
        } else {
            mask >>= d;
            if mask != 0 && (mask > 4 || mask == 3 || near(data[p + (mask >> 1) as usize + 1])) {
                mask = (mask >> 1) | 4;
                pos += 1;
                continue;
            }
        }
        if near(data[p + 4]) {
            let mut v = u32::from_le_bytes([data[p + 1], data[p + 2], data[p + 3], data[p + 4]]);
            let cur = ip.wrapping_add(pos as u32);
            pos += 5;
            v = v.wrapping_sub(cur);
            if mask != 0 {
                let sh = (mask & 6) << 2;
                if near((v >> sh) as u8) {
                    v ^= (0x100u32 << sh).wrapping_sub(1);
                    v = v.wrapping_sub(cur);
                }
                mask = 0;
            }
            data[p + 1] = v as u8;
            data[p + 2] = (v >> 8) as u8;
            data[p + 3] = (v >> 16) as u8;
            data[p + 4] = 0u8.wrapping_sub(((v >> 24) & 1) as u8);
        } else {
            mask = (mask >> 1) | 4;
            pos += 1;
        }
    }
}

/// Undoes the delta filter over `data`: each byte is added to the byte
/// `distance` before it.
pub fn undo_delta(data: &mut [u8], distance: usize) {
    for i in distance..data.len() {
        data[i] = data[i].wrapping_add(data[i - distance]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &[u8] = b"hello hello hello hello, the quick brown fox jumps over the lazy dog; the quick brown fox jumps over the lazy dog.";

    fn bytes_of(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex")).collect()
    }

    /// The text as the lzma module writes it with FORMAT_ALONE: an unknown
    /// size and an end marker.
    const ALONE: &str = "5d00008000ffffffffffffffff00341949ee8de9560ae7799c6ab71eb2a53457c95ba299e747de91b4b434283e95e509b926438d8ffa317681b03cc69be1bcc97b38d8bda5d3c47cdfff143e0000";
    /// The text as one LZMA2 chunk setting its properties, then the end byte.
    const LZMA2: &str = "e00071003a5d00341949ee8de9560ae7799c6ab71eb2a53457c95ba299e747de91b4b434283e95e509b926438d8ffa317681b03cc69be1bcc97b38d8bda4085b2600";
    /// The same under lc 0, lp 0 and pb 0.
    const LZMA2_LC0: &str = "e0007100380000341a726172049d6f30540d443e0c2add98ee00874e840618f37c7f3a1434b836f8c1cd92f1253bbeab8b46e499fbd4844e01aa85d91e580000";
    /// Eight copies of two near calls, through the x86 filter and LZMA2.
    const X86_LZMA2: &str = "e0005f002a5d0074053c1938b7160263e7516c23e4819c3ae9d4ddb3b97a096d8b8bc3ed75e3ca8464597b8519217430fb00";

    /// The walk over the chunk headers gives the bytes decoding makes and the
    /// bytes it takes, without decoding, and nothing where decoding refuses
    /// the chunks' framing: a header cut short, a reserved control byte, or
    /// no end byte.
    #[test]
    fn the_chunk_walk_states_what_decoding_makes_and_takes() {
        for (name, hex) in [("LZMA2", LZMA2), ("LZMA2_LC0", LZMA2_LC0), ("X86_LZMA2", X86_LZMA2)] {
            let coded = bytes_of(hex);
            let decoded = decode_lzma2(&coded, 1 << 20).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(lzma2_sizes(&coded), Some((decoded.bytes.len() as u64, decoded.consumed)), "{name}");
        }
        let stored = [0x01, 0x00, 0x02, b'a', b'b', b'c', 0x02, 0x00, 0x00, b'd', 0x00];
        assert_eq!(decode_lzma2(&stored, 4096).expect("decodes").bytes, b"abcd");
        assert_eq!(lzma2_sizes(&stored), Some((4, stored.len())));
        assert_eq!(lzma2_sizes(&stored[..stored.len() - 1]), None, "no end byte");
        assert_eq!(lzma2_sizes(&[0x01, 0x00]), None, "a header cut short");
        assert_eq!(lzma2_sizes(&[0x03, 0x00, 0x00]), None, "a reserved control byte");
    }

    /// Chunks that state more than their bytes can be given room for: 512
    /// chunks stating 2 MiB each, the most a chunk states, 1 GiB together,
    /// over about 1 MB of data. The room made ahead for them is no more than
    /// [`ROOM_MULTIPLE`](crate::spill::ROOM_MULTIPLE) times the bytes the
    /// chunks take, with a map entry for each of those bytes at most, and a
    /// decode refuses the first chunk, whose data ends long before the bytes
    /// it states are made. Chunks that state no more than that multiple are
    /// given room for all they state.
    #[test]
    fn chunks_stating_a_gibibyte_over_a_megabyte_are_given_room_by_their_bytes() {
        // A chunk: the control byte that resets the dictionary and sets
        // properties, holding the high five bits of 2 MiB less one; the low
        // sixteen bits; the 2,040 bytes of its data less one; the properties
        // byte; the data, all zero.
        let chunk = [&[0xFF, 0xFF, 0xFF, 0x07, 0xF7, 0x5D][..], &[0u8; 2040][..]].concat();
        let chunks: Vec<u8> = chunk.iter().copied().cycle().take(chunk.len() * 512).chain([0]).collect();
        let sizes = lzma2_sizes(&chunks);
        assert_eq!(sizes, Some((1 << 30, chunks.len())), "the headers state 1 GiB and take every byte");
        let room = lzma2_room(sizes).expect("TREX_SPILL holds a value it takes");
        let most = crate::spill::ROOM_MULTIPLE * chunks.len();
        assert!(room.bytes.capacity() <= most, "{} bytes of room for chunks of {} bytes, where {most} is the most", room.bytes.capacity(), chunks.len());
        assert!(room.symbols.capacity() <= chunks.len(), "{} map entries of room for chunks of {} bytes", room.symbols.capacity(), chunks.len());
        drop(room);
        // Chunks stating no more than the multiple of their bytes are given
        // room for all they state, or none where the memory free is not
        // read.
        let whole = lzma2_room(Some((114, 66))).expect("TREX_SPILL holds a value it takes");
        assert!(whole.bytes.capacity() == 0 || whole.bytes.capacity() >= 114, "{} bytes of room for chunks stating 114", whole.bytes.capacity());
        let first = [&chunk[..], &[0][..]].concat();
        assert_eq!(decode_lzma2(&first, 1 << 20).expect_err("refused"), ReadError::Invalid("the range coder runs past the end of its data at byte 2046".to_string()));
    }

    #[test]
    fn the_properties_byte_codes_three_counts() {
        assert_eq!(Properties::from_byte(0x5D).expect("codes"), Properties { lc: 3, lp: 0, pb: 2 });
        assert_eq!(Properties::from_byte(0).expect("codes"), Properties { lc: 0, lp: 0, pb: 0 });
        assert_eq!(Properties::from_byte(224).expect("codes"), Properties { lc: 8, lp: 4, pb: 4 });
        assert_eq!(Properties::from_byte(225).expect_err("too big"), "a properties byte of 225, where the largest is 224");
        assert_eq!(dictionary_size(0).expect("codes"), 4096);
        assert_eq!(dictionary_size(1).expect("codes"), 6144);
        assert_eq!(dictionary_size(18).expect("codes"), 2 << 20);
        assert_eq!(dictionary_size(40).expect("codes"), u32::MAX);
        assert!(dictionary_size(41).is_err());
    }

    #[test]
    fn an_alone_file_and_a_raw_stream_decode_to_the_text() {
        let alone = decode_alone(&bytes_of(ALONE)).expect("decodes");
        assert_eq!(alone.bytes, TEXT);
        assert_eq!(alone.consumed, ALONE.len() / 2);
        assert_eq!(alone.symbols.iter().map(|s| (s & 0xFFFF) as usize).sum::<usize>(), TEXT.len());
        // The stream alone, with the size known and the marker after it.
        let raw = &bytes_of(ALONE)[13..];
        let props = Properties { lc: 3, lp: 0, pb: 2 };
        let known = decode_lzma1(raw, props, 1 << 23, Some(TEXT.len() as u64), FirstByte::Zero).expect("decodes");
        assert_eq!((known.bytes.as_slice(), known.consumed), (TEXT, raw.len()));
        // A size the marker contradicts, and a size the stream runs past.
        let short = decode_lzma1(raw, props, 1 << 23, Some(TEXT.len() as u64 + 5), FirstByte::Zero).expect_err("too big");
        assert_eq!(short, ReadError::Invalid("the end marker comes after 114 of the 119 bytes the size states".to_string()));
        let long = decode_lzma1(raw, props, 1 << 23, Some(100), FirstByte::Zero).expect_err("too small");
        assert!(long.to_string().contains("the 100 bytes the size states"), "{long}");
        // Cut short, and a first byte other than zero, which lzip's marking
        // reads through.
        assert!(decode_alone(&bytes_of(ALONE)[..40]).expect_err("cut").to_string().contains("runs past the end"));
        let mut bad = bytes_of(ALONE);
        bad[13] = 1;
        assert_eq!(decode_alone(&bad).expect_err("first byte"), ReadError::Invalid("the range coder's first byte at 0 is 1, not 0".to_string()));
        let marked = decode_lzma1(&bad[13..], props, 1 << 23, None, FirstByte::Any).expect("the mark is read through");
        assert_eq!(marked.bytes, TEXT);
    }

    /// An LZMA1 stream read by its head and then its rest makes the bytes one
    /// decode makes and takes as much of the input, for every count asked: at
    /// the start, inside a literal run and a match, at the end and past it;
    /// after bytes of another stream, which no match reaches back into; and
    /// cut short, refused in the same words. The head stops at the first
    /// symbol boundary at or past the count, and neither records an entry.
    /// Nothing here computes a CRC-32, so Miri runs it.
    #[test]
    fn a_streams_head_and_its_rest_make_what_one_decode_makes() {
        let raw = &bytes_of(ALONE)[13..];
        let props = Properties { lc: 3, lp: 0, pb: 2 };
        let whole = decode_lzma1(raw, props, 1 << 23, None, FirstByte::Zero).expect("decodes");
        assert_eq!(whole.bytes, TEXT);
        for before in [&b""[..], b"another stream's bytes"] {
            for want in [0, 1, 5, 6, 23, 24, 25, 60, 113, 114, 115, 1000] {
                let mut out = Inflated::default();
                out.bytes.extend_from_slice(before);
                let mut stream = Lzma1::open(raw, props, 1 << 23, FirstByte::Zero).expect("opens");
                let ended = stream.head(&mut out, before.len(), before.len() + want).expect("the head decodes");
                let made = out.bytes.len() - before.len();
                assert_eq!(&out.bytes[before.len()..], &TEXT[..made], "{want}: the head is the first bytes");
                assert!(made >= want.min(TEXT.len()) && made < want.max(1) + 273, "{want}: {made} bytes made");
                assert_eq!(ended, made == TEXT.len() && want > TEXT.len(), "{want}: the marker read only past the last byte asked");
                let taken = if ended { stream.taken() } else { stream.rest(&mut out, before.len()).expect("the rest decodes") };
                assert_eq!((&out.bytes[..before.len()], &out.bytes[before.len()..], taken), (before, TEXT, whole.consumed), "{want}");
                assert!(out.symbols.is_empty(), "{want}: no entry recorded");
            }
        }
        let cut = &raw[..raw.len() - 8];
        let error = decode_lzma1(cut, props, 1 << 23, None, FirstByte::Zero).expect_err("cut short");
        let mut out = Inflated::default();
        let mut stream = Lzma1::open(cut, props, 1 << 23, FirstByte::Zero).expect("opens");
        assert!(!stream.head(&mut out, 0, 24).expect("the head is before the cut"));
        assert_eq!(stream.rest(&mut out, 0).expect_err("cut short"), error);
    }

    /// An LZMA2 chunk that resets the state and keeps the properties and the
    /// dictionary (a control byte of 0xA0) decodes on a model reset in place
    /// as on a new one: `LZMA2_LC0`'s chunk, coded under no literal context
    /// and no position bits, twice, the second time behind 0xA0, makes the
    /// text twice, and a model reset in place reads as a new one field by
    /// field. The chunks are decoded with no sizes read ahead, so no room is
    /// made by the memory free and nothing computes a CRC-32: Miri runs it.
    #[test]
    fn a_chunk_that_resets_the_state_decodes_on_a_model_reset_in_place() {
        let lc0 = bytes_of(LZMA2_LC0);
        let chunk = &lc0[..lc0.len() - 1];
        assert_eq!(&chunk[..6], &[0xE0, 0x00, 0x71, 0x00, 0x38, 0x00], "a chunk that resets the dictionary and sets lc 0, lp 0 and pb 0");
        let again = [&[0xA0, 0x00, 0x71, 0x00, 0x38][..], &chunk[6..]].concat();
        let chunks = [chunk, &again[..], &[0x00][..]].concat();
        let decoded = decode_lzma2_making(&chunks, 1 << 20, None).expect("decodes");
        assert_eq!(decoded.bytes.as_slice(), [TEXT, TEXT].concat().as_slice());
        assert_eq!(decoded.consumed, chunks.len());
        let props = Properties { lc: 3, lp: 0, pb: 2 };
        let mut model = Model::new(props);
        let alone = bytes_of(ALONE);
        let raw = &alone[13..];
        let mut rc = Range::new(raw, 0, raw.len(), FirstByte::Zero).expect("opens");
        let mut out = Inflated::default();
        symbols::<false, false>(&mut model, &mut rc, &mut out, 0, 1 << 23, None, Ending::Marker, usize::MAX, 0).expect("decodes");
        assert_eq!(out.bytes.as_slice(), TEXT, "the model has read a stream");
        let room = model.literal.capacity();
        model.reset();
        let fresh = Model::new(props);
        assert_eq!(model.literal.capacity(), room, "the literal probabilities keep their room");
        assert_eq!((&model.literal, model.is_match, model.is_rep, model.is_rep_g0, model.is_rep_g1, model.is_rep_g2), (&fresh.literal, fresh.is_match, fresh.is_rep, fresh.is_rep_g0, fresh.is_rep_g1, fresh.is_rep_g2));
        assert_eq!((model.is_rep0_long, model.pos_slot, model.pos_decoders, model.align, model.state, model.reps), (fresh.is_rep0_long, fresh.pos_slot, fresh.pos_decoders, fresh.align, fresh.state, fresh.reps));
        assert_eq!((model.lengths.choice, model.lengths.low, model.lengths.high, model.rep_lengths.choice2, model.rep_lengths.mid), (fresh.lengths.choice, fresh.lengths.low, fresh.lengths.high, fresh.rep_lengths.choice2, fresh.rep_lengths.mid));
    }

    /// LZMA2's chunks read by their head and then their rest make the bytes
    /// one decode makes and take as much of the data, for every count asked:
    /// two LZMA chunks, each resetting the dictionary and setting properties
    /// and each followed by an uncompressed chunk, the head stopping inside
    /// an LZMA chunk, inside an uncompressed one, between chunks, before the
    /// end byte and past it; neither records an entry. Cut short, the rest is
    /// refused in the words the whole decode is. The whole decode reads no
    /// sizes ahead, so no room is made by the memory free, and nothing here
    /// computes a CRC-32: Miri runs it.
    #[test]
    fn lzma2_chunks_head_and_their_rest_make_what_one_decode_makes() {
        let lzma = bytes_of(LZMA2);
        let one = &lzma[..lzma.len() - 1];
        let chunks = [one, &[0x02, 0x00, 0x02, b'a', b'b', b'c'][..], one, &[0x02, 0x00, 0x00, b'd', 0x00][..]].concat();
        let whole = decode_lzma2_making(&chunks, 1 << 20, None).expect("decodes");
        assert_eq!(whole.bytes.as_slice(), [TEXT, &b"abc"[..], TEXT, &b"d"[..]].concat().as_slice());
        let made = whole.bytes.len();
        for want in [0, 1, 5, 60, 113, 114, 115, 116, 117, 118, 200, made - 1, made, made + 1, 1000] {
            let mut out = Inflated::default();
            let mut stream = Lzma2::new(&chunks, 1 << 20);
            let ended = stream.head(&mut out, want).expect("the head decodes");
            let head_made = out.bytes.len();
            assert_eq!(out.bytes.as_slice(), &whole.bytes[..head_made], "{want}: the head is the first bytes");
            assert!(head_made >= want.min(made) && head_made < want.max(1) + 273, "{want}: {head_made} bytes made");
            assert_eq!(ended, want > made, "{want}: the end byte read only past the last byte asked");
            let taken = if ended { stream.pos } else { stream.rest(&mut out).expect("the rest decodes") };
            assert_eq!((out.bytes.as_slice(), taken), (whole.bytes.as_slice(), whole.consumed), "{want}");
            assert!(out.symbols.is_empty(), "{want}: no entry recorded");
        }
        let cut = &chunks[..chunks.len() - 8];
        let error = decode_lzma2_making(cut, 1 << 20, None).expect_err("cut short");
        let mut out = Inflated::default();
        let mut stream = Lzma2::new(cut, 1 << 20);
        assert!(!stream.head(&mut out, 10).expect("the head is before the cut"));
        assert_eq!(stream.rest(&mut out).expect_err("cut short"), error);
    }

    /// A stream whose bytes or records the system will not give room past a
    /// megabyte is refused, saying what the system refused: an LZMA1 stream
    /// and an LZMA2 chunk, each of 64 KiB of zeros, which a range coder reads
    /// as a literal zero a symbol, about forty to a byte. Given the room,
    /// each runs to where its data or its size ends it.
    #[test]
    fn a_stream_the_system_refuses_memory_says_what_it_refused() {
        use crate::spill::{Ceiling, ReadErrorKind};
        let zeros = vec![0u8; 1 << 16];
        let props = Properties { lc: 3, lp: 0, pb: 2 };
        // One chunk resetting the dictionary and setting the properties,
        // stating 2 MiB, its data the zeros, then the end byte.
        let chunk = [&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x5D][..], &zeros[..], &[0][..]].concat();
        let ceiling = Ceiling::vectors(1 << 20);
        let lzma1 = decode_lzma1(&zeros, props, 1 << 23, None, FirstByte::Zero).expect_err("refused");
        let lzma2 = decode_lzma2(&chunk, 1 << 23).expect_err("refused");
        drop(ceiling);
        for refused in [lzma1, lzma2] {
            assert_eq!(refused.kind(), ReadErrorKind::Memory, "{refused}");
            let words = refused.to_string();
            assert!(words.starts_with("the system refused ") && words.ends_with(" bytes of memory"), "{words}");
        }
        let ran_out = decode_lzma1(&zeros, props, 1 << 23, None, FirstByte::Zero).expect_err("the data runs out");
        assert_eq!(ran_out, ReadError::Invalid("the range coder runs past the end of its data at byte 65536".to_string()));
        let chunk_out = decode_lzma2(&chunk, 1 << 23).expect_err("the chunk does not end where it states");
        assert_eq!(chunk_out, ReadError::Invalid("an LZMA2 chunk of 65536 bytes at byte 6 whose symbols take 51994".to_string()));
    }

    #[test]
    fn lzma2_chunks_decode_with_their_resets_and_refuse_what_the_spec_forbids() {
        for (hex, name) in [(LZMA2, "lc3"), (LZMA2_LC0, "lc0")] {
            let coded = bytes_of(hex);
            let decoded = decode_lzma2(&coded, 1 << 20).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(decoded.bytes, TEXT, "{name}");
            assert_eq!(decoded.consumed, coded.len(), "{name}");
            assert_eq!(decoded.symbols.iter().map(|s| (s >> 16) as usize).sum::<usize>(), coded.len() * 8, "{name}: the bits add up to the stream");
        }
        // An uncompressed chunk resetting the dictionary, then one not, then
        // the end byte.
        let stored = [&[0x01, 0x00, 0x02, b'a', b'b', b'c'][..], &[0x02, 0x00, 0x01, b'd', b'e'][..], &[0x00][..]].concat();
        let decoded = decode_lzma2(&stored, 4096).expect("decodes");
        assert_eq!((decoded.bytes.as_slice(), decoded.consumed), (&b"abcde"[..], stored.len()));
        // The first chunk must reset the dictionary.
        assert_eq!(decode_lzma2(&stored[6..], 4096).expect_err("no reset"), ReadError::Invalid("the first LZMA2 chunk, at byte 0, does not reset the dictionary".to_string()));
        // An LZMA chunk after an uncompressed one needs properties.
        let mut no_props = stored[..6].to_vec();
        no_props.extend_from_slice(&bytes_of(LZMA2)[..]);
        no_props[6] = 0xA0;
        let why = decode_lzma2(&no_props, 4096).expect_err("no props");
        assert!(why.to_string().contains("without properties"), "{why}");
        // A reserved control byte, and chunks cut short.
        assert_eq!(decode_lzma2(&[0x01, 0, 0, b'a', 0x03, 0, 0], 4096).expect_err("reserved"), ReadError::Invalid("a reserved LZMA2 control byte of 0x03 at byte 4".to_string()));
        assert!(decode_lzma2(&bytes_of(LZMA2)[..20], 1 << 20).expect_err("cut").to_string().contains("cut short"));
        assert!(decode_lzma2(&stored[..stored.len() - 1], 4096).expect_err("no end").to_string().contains("without an end byte"));
        // Properties with lc + lp over four.
        let mut wide = bytes_of(LZMA2);
        wide[5] = 0x67;
        assert!(decode_lzma2(&wide, 1 << 20).expect_err("lc + lp").to_string().contains("over 4 together"));
    }

    #[test]
    fn the_x86_and_delta_filters_undo_what_the_coder_did() {
        let payload = bytes_of("e81000000090e92000000090").repeat(8);
        let mut decoded = decode_lzma2(&bytes_of(X86_LZMA2), 1 << 20).expect("decodes");
        assert_ne!(decoded.bytes, payload, "the filter changed the calls");
        undo_x86(&mut decoded.bytes, 0);
        assert_eq!(decoded.bytes, payload);
        // A buffer under five bytes is left alone.
        let mut tiny = vec![0xE8, 1, 2, 3];
        undo_x86(&mut tiny, 0);
        assert_eq!(tiny, [0xE8, 1, 2, 3]);
        let mut deltas = vec![1u8, 2, 3, 1, 1, 1, 250, 0];
        undo_delta(&mut deltas, 3);
        assert_eq!(deltas, [1, 2, 3, 2, 3, 4, 252, 3]);
    }
}
