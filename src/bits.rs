//! The bit cut: bit-packed data read as atoms of any width, at any bit.
//!
//! An atom is a field of one to sixty-four bits. It may start at any bit of
//! its bytes and cross from one byte into the next. A [`BitGrid`] places
//! atoms in rows: the bit at which its first row starts, how many bits apart
//! its rows start, how many atoms a row has, how many bits each takes, and
//! the order in which its bits are read ([`BitOrder`]). An image's rows padded to a
//! byte are a grid whose rows start further apart than their atoms reach; a
//! planar image's planes, an interlaced image's passes and a DSD stream's
//! channels are a grid each. An atom's bits, its position and its value follow
//! from its index, so a grid keeps nothing for each atom.
//!
//! ## The law
//!
//! Bits under concatenation are a free monoid, and the bytes are a part of it:
//! each byte is its eight bits in the stream's order. So a reading of bits
//! that splits at any bit, as [`Ones`] does, is also a reading of bytes: the
//! same reading, taken only at the points between bytes, as the token grain
//! takes the byte cuts only at the points between tokens. Its pyramid is
//! kept over chunks of bytes, and a position inside a byte is answered from
//! the kept readings and the bits of the one chunk that contains it.
//!
//! A reading of atoms splits at the points between atoms: it is a
//! [`Monoid`] over a grid's atoms, not a [`Cut`] over its bytes, since a
//! piece cut inside an atom reads another atom. On the lattice's grid of
//! [`CHUNK`]-byte chunks each atom is read into the chunk its first bit is
//! in, however far past the chunk it runs, as a token is read into the chunk
//! it starts in, so the byte readings and the atom readings of an input are
//! kept on one grid of chunks.

use crate::ast::Pattern;
use crate::engine::{Match, Span};
use crate::lattice::{CHUNK, Cut, Monoid, Pyramid};
use crate::lens::{CutInput, Cutting, Layout, Reading};
use crate::set_once::SetOnce;
use crate::spill::{Placement, ReadError, Store, Writer};
use crate::token::{Token, TokenKind};

/// How many bits one chunk of a pyramid has.
const CHUNK_BITS: u64 = (CHUNK as u64) << 3;

/// The order in which a stream's bits are read. For an atom of whole bytes that
/// starts at a byte, the high order reads its bytes big-endian and the low
/// order little-endian.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BitOrder {
    /// Each byte's highest bit first, and each atom's first bit its highest:
    /// PNG, TIFF in its usual fill order, BMP, PBM, JPEG's coded data and
    /// FLAC.
    High,
    /// Each byte's lowest bit first, and each atom's first bit its lowest:
    /// DSF, deflate and GIF's codes.
    Low,
}

/// The eight bytes of `bytes` from byte `at`, with zeros past its end.
#[inline]
fn eight(bytes: &[u8], at: usize) -> [u8; 8] {
    match bytes.get(at..at.saturating_add(8)) {
        Some(whole) => whole.try_into().expect("a range of eight bytes"),
        None => {
            let mut word = [0u8; 8];
            if let Some(rest) = bytes.get(at..) {
                word[..rest.len()].copy_from_slice(rest);
            }
            word
        }
    }
}

/// The atom of `width` bits, one to thirty-two, whose first bit is bit `bit`
/// of `bytes` in `order`; a bit past the end of `bytes` reads as zero.
#[must_use]
#[inline]
pub fn atom(bytes: &[u8], bit: u64, width: u32, order: BitOrder) -> u32 {
    debug_assert!((1..=32).contains(&width), "an atom takes 1 to 32 bits");
    let word = eight(bytes, (bit >> 3) as usize);
    let skip = (bit & 7) as u32;
    match order {
        BitOrder::High => ((u64::from_be_bytes(word) << skip) >> (64 - width)) as u32,
        BitOrder::Low => ((u64::from_le_bytes(word) >> skip) & ((1u64 << width) - 1)) as u32,
    }
}

/// The atom of `width` bits, one to sixty-four, whose first bit is bit `bit`
/// of `bytes` in `order`, read from the sixteen bytes its first bit is in; a
/// bit past the end of `bytes` reads as zero.
#[must_use]
pub fn atom_wide(bytes: &[u8], bit: u64, width: u32, order: BitOrder) -> u64 {
    debug_assert!((1..=64).contains(&width), "an atom takes 1 to 64 bits");
    let at = (bit >> 3) as usize;
    let mut word = [0u8; 16];
    if let Some(rest) = bytes.get(at..) {
        let take = rest.len().min(16);
        word[..take].copy_from_slice(&rest[..take]);
    }
    let skip = (bit & 7) as u32;
    match order {
        BitOrder::High => ((u128::from_be_bytes(word) << skip) >> (128 - width)) as u64,
        BitOrder::Low => ((u128::from_le_bytes(word) >> skip) & ((1u128 << width) - 1)) as u64,
    }
}

/// Writes `value`'s low `width` bits, one to sixty-four, as the atom whose
/// first bit is bit `bit` of `bytes` in `order`, the inverse of
/// [`atom_wide`]; a bit past the end of `bytes` is not written.
pub fn put_atom(bytes: &mut [u8], bit: u64, width: u32, order: BitOrder, value: u64) {
    let width = u64::from(width);
    for k in 0..width {
        let set = match order {
            BitOrder::High => (value >> (width - 1 - k)) & 1,
            BitOrder::Low => (value >> k) & 1,
        };
        let at = bit + k;
        let place = match order {
            BitOrder::High => 7 - (at & 7),
            BitOrder::Low => at & 7,
        };
        if let Some(byte) = bytes.get_mut((at >> 3) as usize) {
            if set == 1 {
                *byte |= 1 << place;
            } else {
                *byte &= !(1 << place);
            }
        }
    }
}

/// How a row's atoms are read, each way timed separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kernel {
    /// The first way of the ones below the width, the order and the rung
    /// allow, in their order.
    Chosen,
    /// Each byte into its atoms, for widths that divide eight.
    Bytes,
    /// Eight atoms a step on registers, for widths of nine to sixteen read
    /// high bit first.
    Registers,
    /// Each run of whole bytes holding whole atoms into those atoms, for
    /// widths whose run fits in eight bytes.
    Groups,
    /// Each atom from the eight bytes its first bit is in.
    Each,
}

/// Rows of atoms of one width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BitGrid {
    /// The bit at which the first row's first atom starts.
    pub first: u64,
    /// How many bits apart the rows start.
    pub stride: u64,
    /// How many atoms a row has.
    pub across: u64,
    /// How many rows the grid has.
    pub rows: u64,
    /// How many atoms the last row has: `across`, or fewer where the stream
    /// ends inside it.
    pub last: u64,
    /// The bits an atom takes, one to sixty-four.
    pub width: u32,
    /// The order in which its bits are read.
    pub order: BitOrder,
}

impl BitGrid {
    /// This grid, where every atom of it is inside the first `bits` bits of
    /// its bytes.
    ///
    /// # Errors
    ///
    /// In words: a width outside one to sixty-four, rows of no atoms, a last
    /// row longer than the others, rows whose atoms reach past where the next
    /// row starts, or atoms that run past `bits`.
    pub fn within(self, bits: u64) -> Result<BitGrid, String> {
        if !(1..=64).contains(&self.width) {
            return Err(format!("atoms of {} bits, where an atom takes 1 to 64", self.width));
        }
        if self.rows == 0 {
            return Ok(self);
        }
        if self.across == 0 || self.last == 0 {
            return Err(format!("{} rows of no atoms", self.rows));
        }
        if self.last > self.across {
            return Err(format!("a last row of {} atoms, past the {} a row has", self.last, self.across));
        }
        let reach = self.across.saturating_mul(u64::from(self.width));
        if reach > self.stride {
            return Err(format!("rows of {reach} bits of atoms starting {} bits apart", self.stride));
        }
        let end = self.end();
        if end > bits {
            return Err(format!("atoms running to bit {end}, past the {bits} bits in the bytes"));
        }
        Ok(self)
    }

    /// How many atoms the grid has.
    #[must_use]
    pub fn atoms(&self) -> u64 {
        match self.rows {
            0 => 0,
            rows => (rows - 1).saturating_mul(self.across).saturating_add(self.last),
        }
    }

    /// How many atoms row `row` has.
    #[must_use]
    pub fn row_len(&self, row: u64) -> u64 {
        if row + 1 == self.rows { self.last } else { self.across }
    }

    /// The bit at which atom `index` starts.
    #[must_use]
    pub fn bit_of(&self, index: u64) -> u64 {
        self.first + index / self.across * self.stride + index % self.across * u64::from(self.width)
    }

    /// The bit after the grid's last atom, counted with no overflow.
    fn end(&self) -> u64 {
        match self.atoms() {
            0 => self.first,
            atoms => {
                let (row, col) = ((atoms - 1) / self.across, (atoms - 1) % self.across);
                self.first.saturating_add(row.saturating_mul(self.stride)).saturating_add((col + 1).saturating_mul(u64::from(self.width)))
            }
        }
    }

    /// The value of atom `index`, of up to thirty-two bits.
    #[must_use]
    pub fn value(&self, bytes: &[u8], index: u64) -> u32 {
        atom(bytes, self.bit_of(index), self.width, self.order)
    }

    /// The value of atom `index`, at any width.
    #[must_use]
    pub fn value_wide(&self, bytes: &[u8], index: u64) -> u64 {
        if self.width <= 32 { u64::from(self.value(bytes, index)) } else { atom_wide(bytes, self.bit_of(index), self.width, self.order) }
    }

    /// The first atom whose first bit is at or after bit `bit`, or the count
    /// of atoms where none is.
    #[must_use]
    pub fn first_at_or_after(&self, bit: u64) -> u64 {
        if bit <= self.first || self.rows == 0 {
            return 0;
        }
        let into = bit - self.first;
        let (row, rest) = (into / self.stride, into % self.stride);
        let col = rest.div_ceil(u64::from(self.width));
        let index = if col >= self.across { (row + 1).saturating_mul(self.across) } else { row * self.across + col };
        index.min(self.atoms())
    }

    /// The values of row `row`'s atoms from its atom `from` on, `out.len()`
    /// of them, into `out`. An atom takes one to sixteen bits.
    pub fn row_into(&self, bytes: &[u8], row: u64, from: u64, out: &mut [u16]) {
        self.row_with(Kernel::Chosen, bytes, row, from, out);
    }

    /// [`BitGrid::row_into`], read the way `kernel` reads where the width,
    /// the order and the row's first bit allow it, and each atom from its
    /// eight bytes for the atoms it leaves.
    pub(crate) fn row_with(&self, kernel: Kernel, bytes: &[u8], row: u64, from: u64, out: &mut [u16]) {
        debug_assert!(self.width <= 16, "a row is read into 16-bit values for atoms of up to 16 bits");
        debug_assert!(from + out.len() as u64 <= self.row_len(row), "the atoms are in the row");
        let start = self.bit_of(row * self.across + from);
        let aligned = start & 7 == 0;
        let at = (start >> 3) as usize;
        let kernel = match kernel {
            Kernel::Chosen => chosen_kernel(self.width, self.order),
            named => named,
        };
        let done = match (kernel, aligned) {
            (Kernel::Bytes, true) => by_bytes(self.width, self.order, &bytes[at..], out),
            (Kernel::Groups, true) => by_groups(self.width, self.order, &bytes[at..], out),
            #[cfg(target_arch = "x86_64")]
            (Kernel::Registers, true) if self.order == BitOrder::High => crate::cut_simd::atoms_high(&bytes[at..], self.width, out),
            _each_atom => 0,
        };
        let width = u64::from(self.width);
        for (k, slot) in out.iter_mut().enumerate().skip(done) {
            *slot = atom(bytes, start + k as u64 * width, self.width, self.order) as u16;
        }
    }

    /// The reading of atoms `lo..hi`: the join, a row at a time, of `read`
    /// over their values, read into `values`.
    pub fn fold<M: Monoid, F: Fn(&[u16]) -> M>(&self, bytes: &[u8], lo: u64, hi: u64, values: &mut Vec<u16>, read: &F) -> M {
        let mut joined = M::identity();
        let mut at = lo;
        while at < hi {
            let (row, col) = (at / self.across, at % self.across);
            let end = hi.min(row * self.across + self.row_len(row));
            values.clear();
            values.resize((end - at) as usize, 0);
            self.row_into(bytes, row, col, values);
            joined = joined.join(&read(values));
            at = end;
        }
        joined
    }

    /// The reading of every whole chunk of `bytes`: the join of `read` over
    /// the values of the atoms whose first bit is in it, the chunks read
    /// across the cores.
    pub fn pyramid<M: Monoid, F: Fn(&[u16]) -> M + Sync>(&self, bytes: &[u8], read: F) -> Pyramid<M> {
        let mut first = vec![M::identity(); bytes.len() / CHUNK];
        // A plan counts its items in a u32, and past that the count only sizes
        // how the work is shared, so it stops there.
        let batch = first.len().min(u32::MAX as usize) as u32;
        let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut first, 1, |base, readings| {
            let mut values = Vec::new();
            for (k, reading) in readings.iter_mut().enumerate() {
                let chunk = (base + k) as u64;
                let (lo, hi) = (self.first_at_or_after(chunk * CHUNK_BITS), self.first_at_or_after((chunk + 1) * CHUNK_BITS));
                *reading = self.fold(bytes, lo, hi, &mut values, &read);
            }
        });
        Pyramid::over(first)
    }

    /// The reading of atoms `lo..hi` from `pyramid`, made by
    /// [`BitGrid::pyramid`] over the same bytes with the same `read`: the kept
    /// readings of the whole chunks whose atoms are in the span, between the
    /// atoms at its two ends, which are the only atoms read.
    pub fn span<M: Monoid, F: Fn(&[u16]) -> M>(&self, pyramid: &Pyramid<M>, bytes: &[u8], lo: u64, hi: u64, read: F) -> M {
        let mut values = Vec::new();
        let atoms = self.atoms();
        let starts = |chunk: usize| self.first_at_or_after(chunk as u64 * CHUNK_BITS);
        // The first whole chunk whose atoms all come at or after `lo`, and the
        // chunk after the last whose atoms all come before `hi`.
        let from = if lo >= atoms {
            pyramid.chunks()
        } else {
            let holding = (self.bit_of(lo) / CHUNK_BITS) as usize;
            if starts(holding) == lo { holding } else { holding + 1 }
        };
        let to = if hi >= atoms { pyramid.chunks() } else { ((self.bit_of(hi) / CHUNK_BITS) as usize).min(pyramid.chunks()) };
        if from >= to {
            return self.fold(bytes, lo, hi, &mut values, &read);
        }
        let head = self.fold(bytes, lo, starts(from), &mut values, &read);
        let tail = self.fold(bytes, starts(to), hi, &mut values, &read);
        head.join(&pyramid.run(from, to)).join(&tail)
    }
}

/// The first way a row of atoms of `width` bits read in `order` can be read:
/// whole bytes, then registers, then runs of bytes, then each atom alone.
fn chosen_kernel(width: u32, order: BitOrder) -> Kernel {
    if 8 % width == 0 {
        Kernel::Bytes
    } else if (9..=16).contains(&width) && order == BitOrder::High && crate::cut_simd::atoms_on_registers() {
        Kernel::Registers
    } else if group_fits(width) {
        Kernel::Groups
    } else {
        Kernel::Each
    }
}

/// Each whole byte of `bytes` into its atoms of `width` bits, a width that
/// divides eight, as many as `out` takes: how many atoms were
/// written.
fn by_bytes(width: u32, order: BitOrder, bytes: &[u8], out: &mut [u16]) -> usize {
    match (width, order) {
        (1, BitOrder::High) => bytes_into::<1, true>(bytes, out),
        (1, BitOrder::Low) => bytes_into::<1, false>(bytes, out),
        (2, BitOrder::High) => bytes_into::<2, true>(bytes, out),
        (2, BitOrder::Low) => bytes_into::<2, false>(bytes, out),
        (4, BitOrder::High) => bytes_into::<4, true>(bytes, out),
        (4, BitOrder::Low) => bytes_into::<4, false>(bytes, out),
        (8, BitOrder::High | BitOrder::Low) => bytes_into::<8, true>(bytes, out),
        _no_whole_atoms_a_byte => 0,
    }
}

/// `by_bytes` at a width of `W` bits, high bit first where `HIGH`.
fn bytes_into<const W: usize, const HIGH: bool>(bytes: &[u8], out: &mut [u16]) -> usize {
    let per = 8 / W;
    let mask = ((1u16 << W) - 1) as u8;
    let whole = (out.len() / per).min(bytes.len());
    for (&byte, atoms) in bytes[..whole].iter().zip(out.chunks_exact_mut(per)) {
        for (j, slot) in atoms.iter_mut().enumerate() {
            let shift = if HIGH { 8 - W * (j + 1) } else { W * j };
            *slot = u16::from((byte >> shift) & mask);
        }
    }
    whole * per
}

/// Whether a run of whole bytes holding whole atoms of `width` bits fits in
/// eight bytes, at a width `by_groups` reads.
fn group_fits(width: u32) -> bool {
    matches!(width, 3 | 5 | 6 | 7 | 10 | 12 | 14 | 16)
}

/// Each run of whole bytes of `bytes` holding whole atoms of `width` bits
/// into those atoms, as many runs as `out` takes: how many atoms were
/// written, none at a width whose run does not fit in eight bytes.
fn by_groups(width: u32, order: BitOrder, bytes: &[u8], out: &mut [u16]) -> usize {
    let high = order == BitOrder::High;
    match (width, high) {
        (3, true) => groups_into::<3, 3, 8, true>(bytes, out),
        (3, false) => groups_into::<3, 3, 8, false>(bytes, out),
        (5, true) => groups_into::<5, 5, 8, true>(bytes, out),
        (5, false) => groups_into::<5, 5, 8, false>(bytes, out),
        (6, true) => groups_into::<6, 3, 4, true>(bytes, out),
        (6, false) => groups_into::<6, 3, 4, false>(bytes, out),
        (7, true) => groups_into::<7, 7, 8, true>(bytes, out),
        (7, false) => groups_into::<7, 7, 8, false>(bytes, out),
        (10, true) => groups_into::<10, 5, 4, true>(bytes, out),
        (10, false) => groups_into::<10, 5, 4, false>(bytes, out),
        (12, true) => groups_into::<12, 3, 2, true>(bytes, out),
        (12, false) => groups_into::<12, 3, 2, false>(bytes, out),
        (14, true) => groups_into::<14, 7, 4, true>(bytes, out),
        (14, false) => groups_into::<14, 7, 4, false>(bytes, out),
        (16, true) => groups_into::<16, 2, 1, true>(bytes, out),
        (16, false) => groups_into::<16, 2, 1, false>(bytes, out),
        _no_run_in_eight_bytes => 0,
    }
}

/// Each run of `G` bytes of `bytes` into its `A` atoms of `W` bits, high bit
/// first where `HIGH`, as many runs as `out` takes: how many
/// atoms were written.
fn groups_into<const W: usize, const G: usize, const A: usize, const HIGH: bool>(bytes: &[u8], out: &mut [u16]) -> usize {
    let mask = (1u64 << W) - 1;
    let groups = (bytes.len() / G).min(out.len() / A);
    for (run, atoms) in bytes[..groups * G].as_chunks::<G>().0.iter().zip(out.as_chunks_mut::<A>().0.iter_mut()) {
        let word = if HIGH {
            run.iter().fold(0u64, |word, &byte| (word << 8) | u64::from(byte))
        } else {
            run.iter().rev().fold(0u64, |word, &byte| (word << 8) | u64::from(byte))
        };
        for (a, slot) in atoms.iter_mut().enumerate() {
            let shift = if HIGH { (A - 1 - a) * W } else { a * W };
            *slot = ((word >> shift) & mask) as u16;
        }
    }
    groups * A
}

/// How many bits of a span are set.
///
/// Counted over bytes, as [`Cut::of`] counts it, it splits at any byte.
/// Counted over bits, as [`Ones::of_bits`] counts it, it splits at any bit,
/// and over a span of whole bytes the two counts are one, so the reading of
/// bytes is the reading of bits taken at the points between bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ones(pub u64);

impl Monoid for Ones {
    fn identity() -> Self {
        Ones(0)
    }

    fn join(&self, later: &Self) -> Self {
        Ones(self.0 + later.0)
    }
}

impl Cut for Ones {
    fn of(bytes: &[u8]) -> Self {
        Ones(crate::cut_simd::ones(bytes))
    }
}

impl Ones {
    /// The set bits among bits `from..to` of `bytes`, bit 0 being the first
    /// bit `order` reads of the first byte.
    #[must_use]
    pub fn of_bits(bytes: &[u8], from: u64, to: u64, order: BitOrder) -> Ones {
        if to <= from {
            return Ones(0);
        }
        let (first, last) = ((from >> 3) as usize, ((to - 1) >> 3) as usize);
        let (skip, drop) = ((from & 7) as u32, 7 - ((to - 1) & 7) as u32);
        if first == last {
            return Ones(u64::from((bytes[first] & kept_bits(skip, drop, order)).count_ones()));
        }
        let ends = (bytes[first] & kept_bits(skip, 0, order)).count_ones() + (bytes[last] & kept_bits(0, drop, order)).count_ones();
        Ones(u64::from(ends) + crate::cut_simd::ones(&bytes[first + 1..last]))
    }
}

/// The bits of a byte a span keeps where it drops the `skip` bits `order`
/// reads first and the `drop` bits it reads last, each count under eight.
fn kept_bits(skip: u32, drop: u32, order: BitOrder) -> u8 {
    match order {
        BitOrder::High => (0xFF_u8 >> skip) & (0xFF_u8 << drop),
        BitOrder::Low => (0xFF_u8 << skip) & (0xFF_u8 >> drop),
    }
}

/// How many bits of `bytes`, the input `pyramid` was made of, are set before
/// bit `at`: the kept readings of the whole chunks before it, and the bits of
/// at most one chunk.
#[must_use]
pub fn ones_before(pyramid: &Pyramid<Ones>, bytes: &[u8], at: u64, order: BitOrder) -> u64 {
    let whole = ((at / CHUNK_BITS) as usize).min(pyramid.chunks());
    pyramid.prefix(whole).0 + Ones::of_bits(bytes, whole as u64 * CHUNK_BITS, at, order).0
}

/// Where the `n`th set bit of `bytes`, the input `pyramid` was made of, is,
/// counted from one; `None` where fewer are set. The kept readings say which
/// chunk contains it, and only that chunk's bytes are read.
#[must_use]
pub fn nth_one(pyramid: &Pyramid<Ones>, bytes: &[u8], n: u64, order: BitOrder) -> Option<u64> {
    if n == 0 || n > ones_before(pyramid, bytes, bytes.len() as u64 * 8, order) {
        return None;
    }
    // The most whole chunks that have fewer than `n` set bits.
    let (mut lo, mut hi) = (0usize, pyramid.chunks());
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if pyramid.prefix(mid).0 < n {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut left = n - pyramid.prefix(lo).0;
    let start = lo * CHUNK;
    for (k, &byte) in bytes[start..].iter().enumerate() {
        let here = u64::from(byte.count_ones());
        if left > here {
            left -= here;
            continue;
        }
        for place in 0..8u64 {
            let set = match order {
                BitOrder::High => (byte >> (7 - place)) & 1,
                BitOrder::Low => (byte >> place) & 1,
            };
            left -= u64::from(set);
            if set == 1 && left == 0 {
                return Some((start + k) as u64 * 8 + place);
            }
        }
    }
    None
}

/// How many atoms of each value a run of atoms has, for atoms of up to
/// eight bits: the atom form of the count of each byte value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtomCounts(pub [u64; 256]);

impl Monoid for AtomCounts {
    fn identity() -> Self {
        AtomCounts([0; 256])
    }

    fn join(&self, later: &Self) -> Self {
        AtomCounts(std::array::from_fn(|value| self.0[value] + later.0[value]))
    }
}

impl AtomCounts {
    /// How many of `values`, each under 256, are of each value.
    #[must_use]
    pub fn of_values(values: &[u16]) -> AtomCounts {
        let mut counts = [0u64; 256];
        for &value in values {
            counts[usize::from(value)] += 1;
        }
        AtomCounts(counts)
    }
}

/// How many atoms a run has, their least and greatest values, and their
/// sum, at any width and sign: the values are whole numbers of up to
/// sixty-four bits, and the sum of 2^64 of them fits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtomRange {
    pub count: u64,
    pub least: i128,
    pub most: i128,
    pub sum: i128,
}

impl Monoid for AtomRange {
    fn identity() -> Self {
        AtomRange { count: 0, least: i128::MAX, most: i128::MIN, sum: 0 }
    }

    fn join(&self, later: &Self) -> Self {
        AtomRange { count: self.count + later.count, least: self.least.min(later.least), most: self.most.max(later.most), sum: self.sum + later.sum }
    }
}

impl AtomRange {
    /// The range of `values`, a row read by a grid's kernels.
    #[must_use]
    pub fn of_values(values: &[u16]) -> AtomRange {
        values.iter().fold(AtomRange::identity(), |range, &value| range.with(i128::from(value)))
    }

    /// The range of the values in `held`, in `form`'s bytes, as a view keeps
    /// them.
    #[must_use]
    pub fn of_held(form: AtomForm, held: &[u8]) -> AtomRange {
        held.chunks_exact(form.bytes()).filter_map(|one| form.value(one)).fold(AtomRange::identity(), AtomRange::with)
    }

    /// This range with one more value.
    #[must_use]
    fn with(self, value: i128) -> AtomRange {
        AtomRange { count: self.count + 1, least: self.least.min(value), most: self.most.max(value), sum: self.sum + value }
    }

    /// Whether a value from `least` to `most` may be among this range's.
    #[must_use]
    pub fn may_hold(&self, least: i128, most: i128) -> bool {
        self.count > 0 && self.least <= most && self.most >= least
    }
}

/// How an atom's value is held where tokens are made for it: in the fewest
/// of one, two, four or eight bytes its width fits, little-endian, its sign
/// carried through the bits past its width where its reading is signed.
/// Three bits, so it rides in a token's kind.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AtomForm(u8);

/// The bits of an [`AtomForm`] that count its bytes: one, two, four or
/// eight, as a power of two.
const HELD_MASK: u8 = 0b11;
/// The bit of an [`AtomForm`] that says its value is signed.
const SIGNED_BIT: u8 = 1 << 2;

impl AtomForm {
    /// Every form: one, two, four and eight bytes, unsigned, then signed.
    pub const ALL: [AtomForm; 8] = [
        AtomForm(0),
        AtomForm(1),
        AtomForm(2),
        AtomForm(3),
        AtomForm(SIGNED_BIT),
        AtomForm(1 | SIGNED_BIT),
        AtomForm(2 | SIGNED_BIT),
        AtomForm(3 | SIGNED_BIT),
    ];

    /// The form that holds an atom of `width` bits, one to sixty-four, in the
    /// fewest whole bytes of the ladder of one, two, four and eight, signed
    /// where `signed`.
    #[must_use]
    pub fn of(width: u32, signed: bool) -> AtomForm {
        let held = match width {
            0..=8 => 0,
            9..=16 => 1,
            17..=32 => 2,
            _ => 3,
        };
        AtomForm(held | if signed { SIGNED_BIT } else { 0 })
    }

    /// The form's code, distinct for every form.
    #[must_use]
    pub fn code(self) -> u8 {
        self.0
    }

    /// The form a code [`Self::code`] gave, or `None` for a code no form has.
    #[must_use]
    pub fn from_code(code: u8) -> Option<AtomForm> {
        AtomForm::ALL.into_iter().find(|form| form.0 == code)
    }

    /// The bytes one value takes.
    #[must_use]
    pub fn bytes(self) -> usize {
        1 << (self.0 & HELD_MASK)
    }

    /// Whether the value is signed.
    #[must_use]
    pub fn signed(self) -> bool {
        self.0 & SIGNED_BIT != 0
    }

    /// The value of `bytes`, one value's worth; `None` where they are not
    /// one value's worth.
    #[must_use]
    pub fn value(self, bytes: &[u8]) -> Option<i128> {
        let mut word = [0u8; 8];
        let held = word.get_mut(..bytes.len())?;
        if bytes.len() != self.bytes() {
            return None;
        }
        held.copy_from_slice(bytes);
        let raw = u64::from_le_bytes(word);
        Some(extended(raw, (bytes.len() * 8) as u32, self.signed()))
    }

    /// A value's two's complement in the form's bytes, little-endian, as a
    /// view keeps it.
    #[must_use]
    pub fn held(self, value: i128) -> [u8; 8] {
        (value as u64).to_le_bytes()
    }

    /// The form as a listing names it: `u8`, `s16`, `u32`.
    #[must_use]
    pub fn label(self) -> String {
        format!("{}{}", if self.signed() { 's' } else { 'u' }, self.bytes() * 8)
    }
}

/// The value of an atom whose `width` bits, one to sixty-four, read as
/// `raw`: the number they write, or their two's complement where `signed`.
#[must_use]
#[inline]
pub fn extended(raw: u64, width: u32, signed: bool) -> i128 {
    if signed {
        let shift = 128 - width;
        (i128::from(raw) << shift) >> shift
    } else {
        i128::from(raw)
    }
}

/// The layout of the bits cut's reading, and of a view made of it for a
/// scan: where its atoms are, whether their bits are a two's complement
/// number, and the first atom in the view, zero for the reading itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BitLayout {
    pub grid: BitGrid,
    pub signed: bool,
    pub origin: u64,
}

impl BitLayout {
    /// The form in which a view keeps each atom's value.
    #[must_use]
    pub fn form(self) -> AtomForm {
        AtomForm::of(self.grid.width, self.signed)
    }

    /// Where the atom whose value starts at byte `offset` of a view is.
    #[must_use]
    pub fn place(self, offset: usize) -> AtomPlace {
        self.place_of(self.origin + (offset / self.form().bytes()) as u64)
    }

    /// Where atom `index` of the reading is: its position in its row and its
    /// row, from zero.
    #[must_use]
    pub fn place_of(self, index: u64) -> AtomPlace {
        let across = self.grid.across.max(1);
        AtomPlace { x: index % across, y: index / across }
    }

    /// The value of atom `index` of `bytes`, the bytes the cut read.
    #[must_use]
    pub fn value(self, bytes: &[u8], index: u64) -> i128 {
        extended(self.grid.value_wide(bytes, index), self.grid.width, self.signed)
    }
}

/// Where an atom is in its grid: its position in its row and its row, from
/// zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtomPlace {
    pub x: u64,
    pub y: u64,
}

/// An atom token's layout and its position in its grid, for the clauses that
/// read its position.
#[derive(Clone, Copy, Debug)]
pub struct AtomAt {
    pub layout: BitLayout,
    pub place: AtomPlace,
}

/// The ways a row of atoms of `width` bits read in `order` can be read, each
/// the rung and the width allow, ending with each atom alone.
fn kernels_for(width: u32, order: BitOrder) -> Vec<Kernel> {
    let mut ways = Vec::with_capacity(4);
    if 8 % width == 0 {
        ways.push(Kernel::Bytes);
    }
    if (9..=16).contains(&width) && order == BitOrder::High && crate::cut_simd::atoms_on_registers() {
        ways.push(Kernel::Registers);
    }
    if group_fits(width) {
        ways.push(Kernel::Groups);
    }
    ways.push(Kernel::Each);
    ways
}

/// The atoms a kernel is timed over when one is chosen for a grid: enough to
/// read past a timer's grain, few enough to cost little next to a view.
const MEASURED_ATOMS: u64 = 1 << 14;

/// The way that reads `grid`'s rows over `bytes` fastest, as measured on the
/// grid's first atoms: each way its width, its order and the rung allow is
/// timed twice over the same rows, and the least time wins. Where one way
/// alone reads the width, it is that way, untimed.
#[must_use]
pub(crate) fn measured_kernel(grid: &BitGrid, bytes: &[u8]) -> Kernel {
    let ways = kernels_for(grid.width, grid.order);
    if ways.len() == 1 {
        return ways[0];
    }
    let atoms = grid.atoms().min(MEASURED_ATOMS);
    let mut values = vec![0u16; grid.across.min(atoms) as usize];
    let mut best = (Kernel::Each, std::time::Duration::MAX);
    for &way in &ways {
        let mut least = std::time::Duration::MAX;
        for _pass in 0..2 {
            let began = std::time::Instant::now();
            let mut at = 0u64;
            while at < atoms {
                let (row, col) = (at / grid.across, at % grid.across);
                let end = atoms.min(row * grid.across + grid.row_len(row));
                let out = &mut values[..(end - at) as usize];
                grid.row_with(way, bytes, row, col, out);
                std::hint::black_box(&*out);
                at = end;
            }
            least = least.min(began.elapsed());
        }
        if least < best.1 {
            best = (way, least);
        }
    }
    best.0
}

/// Each pixel's color copied into `out`, `each` bytes a pixel, from the
/// entry of `table`, `each` bytes an entry, that `indexes` names for it, in
/// order; the first pixel whose index is past the table, where one is.
/// Entries of three, four, six and eight bytes, every form a palette's
/// colors take, are copied at their own fixed size.
fn colored(out: &mut [u8], table: &[u8], each: usize, indexes: impl Iterator<Item = usize>) -> Option<usize> {
    match each {
        3 => colored_as::<3>(out, table, indexes),
        4 => colored_as::<4>(out, table, indexes),
        6 => colored_as::<6>(out, table, indexes),
        8 => colored_as::<8>(out, table, indexes),
        _ => {
            for (k, (slot, index)) in out.chunks_exact_mut(each).zip(indexes).enumerate() {
                match table.get(index * each..(index + 1) * each) {
                    Some(color) => slot.copy_from_slice(color),
                    None => return Some(k),
                }
            }
            None
        }
    }
}

/// [`colored`] for entries of `N` bytes.
fn colored_as<const N: usize>(out: &mut [u8], table: &[u8], indexes: impl Iterator<Item = usize>) -> Option<usize> {
    let entries = table.as_chunks::<N>().0;
    for (k, (slot, index)) in out.as_chunks_mut::<N>().0.iter_mut().zip(indexes).enumerate() {
        match entries.get(index) {
            Some(color) => *slot = *color,
            None => return Some(k),
        }
    }
    None
}

/// The values of atoms `lo..hi` of `layout`'s grid over `bytes`, each in the
/// bytes of the layout's form, little-endian, its sign carried where the
/// layout is signed, appended to `out`: the bytes of a view of those atoms. Rows of up to sixteen bits a value are read the way `kernel` reads.
pub(crate) fn unpack(layout: BitLayout, bytes: &[u8], lo: u64, hi: u64, kernel: Kernel, out: &mut Vec<u8>) {
    let grid = layout.grid;
    let (width, signed) = (grid.width, layout.signed);
    let held = layout.form().bytes();
    out.reserve(((hi.saturating_sub(lo)) as usize).saturating_mul(held));
    let mut values: Vec<u16> = Vec::new();
    let mut at = lo;
    while at < hi {
        let (row, col) = (at / grid.across, at % grid.across);
        let end = hi.min(row * grid.across + grid.row_len(row));
        if width <= 16 {
            values.clear();
            values.resize((end - at) as usize, 0);
            grid.row_with(kernel, bytes, row, col, &mut values);
            // A value's two's complement, taken to its form's bytes,
            // is its low bytes: the sign is carried through them all.
            match (held, signed) {
                (1, false) => out.extend(values.iter().map(|&v| v as u8)),
                (1, true) => out.extend(values.iter().map(|&v| extended(u64::from(v), width, true) as u8)),
                (_, false) => {
                    for &v in &values {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
                (_, true) => {
                    for &v in &values {
                        out.extend_from_slice(&(extended(u64::from(v), width, true) as u16).to_le_bytes());
                    }
                }
            }
        } else {
            let form = layout.form();
            for index in at..end {
                let value = extended(grid.value_wide(bytes, index), width, signed);
                out.extend_from_slice(&form.held(value)[..held]);
            }
        }
        at = end;
    }
}

/// What a reading keeps once a command first needs it: the way the rows of a
/// grid of atoms read fastest, measured on its first atoms, the range of the
/// atoms in each chunk, the view of every atom a scan of them all reads,
/// and the numbers of its units, at each chunk and at each supertoken's tile;
/// and whether the reading is a view a scan made, whose tokens are its atoms'
/// values unpacked. A clone keeps which it is and nothing else, and makes each
/// reading again on its own first need.
#[derive(Default)]
pub struct Kept {
    kernel: SetOnce<Kernel>,
    ranges: SetOnce<Pyramid<AtomRange>>,
    whole: SetOnce<Reading>,
    pub(crate) numbers: [SetOnce<Pyramid<crate::numbers::NumberProfile>>; 2],
    view: bool,
}

impl Kept {
    /// What a view keeps: nothing yet, and that it is a view.
    pub(crate) fn view() -> Kept {
        Kept { view: true, ..Kept::default() }
    }

    /// Whether the reading keeping this is a view a scan made.
    pub(crate) fn is_view(&self) -> bool {
        self.view
    }
}

impl Clone for Kept {
    fn clone(&self) -> Kept {
        Kept { view: self.view, ..Kept::default() }
    }
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kept")
            .field("kernel", &self.kernel.get())
            .field("ranges", &self.ranges.get().map(Pyramid::chunks))
            .field("whole", &self.whole.get().map(|view| view.bytes.len()))
            .field("numbers", &self.numbers.each_ref().map(|rung| rung.get().map(Pyramid::chunks)))
            .field("view", &self.view)
            .finish()
    }
}

/// How a scan over atoms reads them: the windows around the chunks whose
/// kept ranges may contain an atom every match needs, or every atom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Windows(Vec<(u64, u64)>),
    Whole,
}

/// What a window costs a scan beyond its atoms, counted in atoms read: the
/// view, and the engine's readings over it, made again for each window.
const WINDOW_COST_ATOMS: u64 = 1024;

/// The ranges of values, one of which an atom of every match of `pattern`
/// has, from the value clauses of the atoms every match contains: `None`
/// where no atom every match contains has its value bounded.
fn required_values(pattern: &Pattern) -> Option<Vec<(i128, i128)>> {
    match pattern {
        Pattern::Atom(atom) => atom_values(atom),
        Pattern::Bind(_, _, inner) | Pattern::Plus(inner, _) | Pattern::Atomic(inner) => required_values(inner),
        Pattern::Repeat(inner, min, _, _) if *min >= 1 => required_values(inner),
        Pattern::Concat(items) => items.iter().find_map(required_values),
        Pattern::Alt(alternatives, _) => {
            let mut all = Vec::new();
            for alternative in alternatives {
                all.extend(required_values(alternative)?);
            }
            Some(all)
        }
        _ => None,
    }
}

/// The ranges of values an atom matched by `atom` can have: a bounded value
/// predicate on the bits cut's atoms, or a class of them.
fn atom_values(atom: &crate::ast::Atom) -> Option<Vec<(i128, i128)>> {
    use crate::ast::Atom;
    match atom {
        Atom::KindPred(TokenKind::Atom(_), pred) => pred.value_bounds().map(|bounds| vec![bounds]),
        Atom::Class(class) if !class.negated && class.all.is_empty() && class.none.is_empty() => {
            let mut all = Vec::new();
            for member in &class.any {
                all.extend(atom_values(member)?);
            }
            Some(all)
        }
        _ => None,
    }
}

/// What a reading of atoms has: the bits cut's atoms, or an image's pixels
/// whose channels' stored values are packed.
#[derive(Clone, Copy, Debug)]
pub enum Of {
    Bits(BitLayout),
    Pixels(crate::pixels::PixelLayout),
    Samples(crate::samples::SampleLayout),
}

/// The atoms of a reading the bits cut or the pixels cut made: its layout
/// over its bytes, and what the reading keeps of them. A position over them
/// counts the bits cut's atoms, or an image's pixels.
#[derive(Clone, Copy)]
pub struct Atoms<'r> {
    reading: &'r Reading,
    of: Of,
    kept: &'r Kept,
}

impl<'r> Atoms<'r> {
    pub(crate) fn new(reading: &'r Reading, of: Of, kept: &'r Kept) -> Atoms<'r> {
        Atoms { reading, of, kept }
    }

    /// What the reading's atoms are.
    #[must_use]
    pub fn of(&self) -> Of {
        self.of
    }

    /// The grid of the reading's stored values as the bits cut reads them:
    /// the bits cut's own, or an image's channels, every channel of a pixel
    /// in one grid where they are stored together and the first channel's
    /// plane where they are apart.
    #[must_use]
    pub fn values(&self) -> BitLayout {
        match self.of {
            Of::Bits(layout) => layout,
            Of::Pixels(layout) => {
                let grid = layout.values(0).expect("an image the pixels cut read keeps its packed layout");
                BitLayout { grid, signed: false, origin: 0 }
            }
            // A stream's samples as rows of frames, each sample in its
            // container's bits, the order its bytes are written in.
            Of::Samples(layout) => {
                let (bits, channels) = (u64::from(layout.form.bits()), u64::from(layout.channels.get()));
                let frames = self.reading.bytes.len() as u64 / layout.frame_bytes() as u64;
                let order = if layout.form.big() { BitOrder::High } else { BitOrder::Low };
                let grid = BitGrid { first: 0, stride: bits * channels, across: channels, rows: frames, last: channels, width: layout.form.bits(), order };
                BitLayout { grid, signed: layout.form.signed(), origin: 0 }
            }
        }
    }

    /// The bits cut's layout, where the atoms are its.
    #[must_use]
    pub fn layout(&self) -> Option<BitLayout> {
        match self.of {
            Of::Bits(layout) => Some(layout),
            Of::Pixels(_) | Of::Samples(_) => None,
        }
    }

    /// How many positions the reading has: the bits cut's atoms, or the
    /// pixels whose every channel is in the bytes.
    #[must_use]
    pub fn len(&self) -> u64 {
        match self.of {
            Of::Bits(layout) => layout.grid.atoms(),
            Of::Pixels(layout) => crate::pixels::pixels_held(layout, self.reading.bytes.len() as u64 * 8),
            // The samples of the whole frames in the bytes.
            Of::Samples(layout) => (self.reading.bytes.len() / layout.frame_bytes()) as u64 * u64::from(layout.channels.get()),
        }
    }

    /// Whether the reading has no position.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The value of the bits cut's atom `index`, or of the stored value
    /// `index` of an image's grid of values.
    #[must_use]
    pub fn value(&self, index: u64) -> i128 {
        if let Of::Samples(layout) = self.of {
            // A sample's value under its form, a float's whole part.
            let width = layout.form.bytes();
            let at = index as usize * width;
            return match self.reading.bytes.get(at..at + width).and_then(|bytes| layout.form.value(bytes)) {
                Some(crate::samples::SampleValue::Int(v)) => i128::from(v),
                Some(crate::samples::SampleValue::Float(v)) => v as i128,
                None => 0,
            };
        }
        self.values().value(self.reading.bytes.as_slice(), index)
    }

    /// The bit of the reading's bytes position `index` starts at, and the
    /// bits after it its values reach in the values' grid: an atom's width,
    /// or a pixel's channels where they are stored together.
    fn bits_of(&self, index: u64) -> (u64, u64) {
        let grid = self.values().grid;
        match self.of {
            Of::Bits(_) => (grid.bit_of(index), u64::from(grid.width)),
            Of::Samples(layout) => {
                let bits = u64::from(layout.form.bits());
                (index * bits, bits)
            }
            Of::Pixels(layout) => {
                let channels = u64::from(layout.form.channels());
                let stored_together = layout.packed.is_some_and(|p| p.plane.is_none());
                if stored_together { (grid.bit_of(index * channels), channels * u64::from(grid.width)) } else { (grid.bit_of(index), u64::from(grid.width)) }
            }
        }
    }

    /// The bytes of the reading's bytes that the bits of positions `lo..hi`
    /// are in, an image's first plane for a planar one; for no positions,
    /// the byte position `lo` starts in, or the end.
    #[must_use]
    pub fn byte_span(&self, lo: u64, hi: u64) -> (usize, usize) {
        let end = self.reading.bytes.len();
        if lo >= self.len() {
            return (end, end);
        }
        let first = (self.bits_of(lo).0 >> 3) as usize;
        if hi <= lo {
            return (first, first);
        }
        let (last, reach) = self.bits_of(hi.min(self.len()) - 1);
        (first, ((last + reach).div_ceil(8) as usize).min(end))
    }

    /// The way the values' rows read fastest, measured on their first values
    /// on the reading's first need and kept.
    pub(crate) fn kernel(&self) -> Kernel {
        *self.kept.kernel.get_or_build(|| measured_kernel(&self.values().grid, self.reading.bytes.as_slice()))
    }

    /// The bytes one position's token takes in a view: an atom's form's, a
    /// pixel's form's, or the form a palette image's view gives its colors.
    #[must_use]
    pub fn per_atom(&self) -> usize {
        match self.of {
            Of::Bits(layout) => layout.form().bytes(),
            Of::Pixels(layout) => match layout.palette {
                Some(palette) => palette.form(self.reading.bytes.as_slice()).bytes(),
                None if layout.cmyk => 3 * layout.form.channel_bytes(),
                None => layout.form.bytes(),
            },
            Of::Samples(layout) => layout.form.bytes(),
        }
    }

    /// A reading of positions `lo..hi` that a scan reads: their values
    /// unpacked into the bytes of the layout's form, a token a position over
    /// them in a store that spills to a file past the memory available, and
    /// the layout with its first position at `lo`, so a token's position is
    /// its own. Over an image the view is the pixels cut's over the unpacked
    /// values, with the runs, the rows and the axes it makes.
    ///
    /// # Errors
    ///
    /// Values past the four gigabytes a token's offsets reach, as
    /// [`ReadError::Invalid`]; a store the system would not make or write,
    /// as [`ReadError::Refused`].
    pub fn view(&self, lo: u64, hi: u64) -> Result<Reading, ReadError> {
        let held = self.per_atom();
        let count = usize::try_from(hi.saturating_sub(lo)).map_err(|e| ReadError::Invalid(format!("{} positions are past what this machine counts ({e})", hi - lo)))?;
        if count.saturating_mul(held) > u32::MAX as usize {
            return Err(ReadError::Invalid(format!(
                "{count} positions of {held} bytes each are past the 4 GiB a scan's tokens reach; a bounded pattern reads them a window at a time"
            )));
        }
        let bytes = self.reading.bytes.as_slice();
        // A stream's samples are in whole bytes already: a view of every one
        // shares the reading's bytes, and one of some has a copy of theirs.
        if let Of::Samples(layout) = self.of {
            let width = layout.form.bytes();
            let (from, to) = (lo as usize * width, hi as usize * width);
            let held: crate::spill::Bytes = if from == 0 && to == bytes.len() { self.reading.bytes.clone() } else { bytes[from..to].to_vec().into() };
            let cutting = crate::samples::cut_with(&held, crate::samples::SampleLayout { origin: lo, ..layout }, &Placement::Measured)?;
            return Ok(Reading::view(held, cutting, vec!["samples"]));
        }
        match self.of {
            Of::Samples(_) => unreachable!("a stream's samples are viewed above"),
            Of::Bits(layout) => {
                let mut values = Vec::with_capacity(count * held);
                unpack(layout, bytes, lo, hi, self.kernel(), &mut values);
                let mut tokens: Writer<Token> = Writer::placed(count, &Placement::Measured)?;
                let kind = TokenKind::Atom(layout.form());
                for k in 0..count {
                    tokens.push(Token::new(kind, k * held, (k + 1) * held));
                }
                let cutting = Cutting {
                    tokens: crate::repeats::Grammar::flat(tokens.finish()?),
                    supertokens: Store::from(Vec::new()),
                    folds: crate::supertoken::Folds::None,
                    layers: Vec::new(),
                    layout: Some(Layout::Bits(BitLayout { origin: lo, ..layout })),
                    axes: None,
                    notes: Vec::new(),
                };
                Ok(Reading::view(values.into(), cutting, vec!["bits"]))
            }
            Of::Pixels(layout) => {
                let (held, pixels, view) = self.unpacked_pixels(layout, lo, hi)?;
                let cutting = crate::pixels::cut_with(&held[..pixels], view, &Placement::Measured)?;
                Ok(Reading::view(held.into(), cutting, vec!["pixels"]))
            }
        }
    }

    /// The bytes of a view of pixels `lo..hi` of `layout`, how many of them
    /// are the pixels', and the layout the view's tokens read them by. A
    /// palette image's indexes follow its pixels.
    ///
    /// # Errors
    ///
    /// A palette index past the palette's entries.
    fn unpacked_pixels(&self, layout: crate::pixels::PixelLayout, lo: u64, hi: u64) -> Result<(Vec<u8>, usize, crate::pixels::PixelLayout), ReadError> {
        let (bytes, kernel) = (self.reading.bytes.as_slice(), self.kernel());
        let count = (hi - lo) as usize;
        if let Some(palette) = layout.palette {
            // The indexes, then each pixel's color from the palette in front of
            // them, so the tokens carry the colors and a clause on the stored
            // value reads the index behind them.
            let mut indexes = Vec::with_capacity(count * layout.form.bytes());
            unpack(self.values(), bytes, lo, hi, kernel, &mut indexes);
            let wide = layout.form.bits() > 8;
            let colors = palette.form(bytes);
            // Each entry's color read once, then a copy of one entry a pixel.
            let (each, table) = (colors.bytes(), palette.table(bytes, colors));
            let colors_len = count * each;
            let mut out = vec![0u8; colors_len + indexes.len()];
            let (color_bytes, index_bytes) = out.split_at_mut(colors_len);
            index_bytes.copy_from_slice(&indexes);
            let past = if wide {
                colored(color_bytes, &table, each, indexes.as_chunks::<2>().0.iter().map(|&i| usize::from(u16::from_le_bytes(i))))
            } else {
                colored(color_bytes, &table, each, indexes.iter().map(|&i| usize::from(i)))
            };
            if let Some(k) = past {
                let index = if wide { u16::from_le_bytes([indexes[2 * k], indexes[2 * k + 1]]) } else { u16::from(indexes[k]) };
                let (at, width) = (lo + k as u64, u64::from(layout.width.get()));
                return Err(ReadError::Invalid(format!("a palette index of {index} at pixel {}, {} past the palette's {} entries", at % width, at / width, palette.entries)));
            }
            let view = crate::pixels::PixelLayout {
                form: colors,
                depth: colors.bits() as u8,
                origin: lo,
                packed: None,
                palette: None,
                indexes: Some(crate::pixels::Indexes { at: colors_len as u64, wide }),
                ..layout
            };
            return Ok((out, colors_len, view));
        }
        let channels = u64::from(layout.form.channels());
        let mut values = Vec::with_capacity(count * layout.form.bytes());
        match layout.packed.and_then(|p| p.plane) {
            None => unpack(self.values(), bytes, lo * channels, hi * channels, kernel, &mut values),
            Some(_) => {
                // Each channel's plane unpacked separately, then a pixel's channels
                // laid side by side.
                let each = layout.form.channel_bytes();
                let mut planes = Vec::with_capacity(channels as usize);
                for c in 0..layout.form.channels() {
                    let grid = layout.values(c).expect("an image the pixels cut read keeps its packed layout");
                    let mut plane = Vec::with_capacity(count * each);
                    unpack(BitLayout { grid, signed: false, origin: 0 }, bytes, lo, hi, kernel, &mut plane);
                    planes.push(plane);
                }
                for k in 0..count {
                    for plane in &planes {
                        values.extend_from_slice(&plane[k * each..(k + 1) * each]);
                    }
                }
            }
        }
        if layout.cmyk {
            // The inks give way to the colors they leave: the tokens carry red,
            // green and blue at the stored depth.
            let (rgb, colors) = cmyk_colors(layout, &values);
            let len = colors.len();
            return Ok((colors, len, crate::pixels::PixelLayout { form: rgb, origin: lo, packed: None, cmyk: false, ..layout }));
        }
        let len = values.len();
        Ok((values, len, crate::pixels::PixelLayout { origin: lo, packed: None, ..layout }))
    }

    /// Positions `lo..hi` as a view of them keeps them, [`Self::per_atom`]
    /// bytes a position, and the kind of token a view makes of each, with no
    /// token made.
    ///
    /// # Errors
    ///
    /// A palette index past the palette's entries.
    pub(crate) fn held(&self, lo: u64, hi: u64) -> Result<(std::borrow::Cow<'r, [u8]>, TokenKind), ReadError> {
        let bytes: &'r [u8] = self.reading.bytes.as_slice();
        match self.of {
            Of::Samples(layout) => {
                let width = layout.form.bytes();
                Ok((std::borrow::Cow::Borrowed(&bytes[lo as usize * width..hi as usize * width]), TokenKind::Sample(layout.form)))
            }
            Of::Bits(layout) => {
                let mut values = Vec::new();
                unpack(layout, bytes, lo, hi, self.kernel(), &mut values);
                Ok((std::borrow::Cow::Owned(values), TokenKind::Atom(layout.form())))
            }
            Of::Pixels(layout) => {
                let (mut held, pixels, view) = self.unpacked_pixels(layout, lo, hi)?;
                held.truncate(pixels);
                Ok((std::borrow::Cow::Owned(held), TokenKind::Pixel(view.form)))
            }
        }
    }

    /// The first position whose first bit is at byte `byte` of the reading's
    /// bytes or past it, or the count of positions where none is: a planar
    /// image's pixels start in its first plane.
    pub(crate) fn first_at(&self, byte: usize) -> u64 {
        let value = self.values().grid.first_at_or_after((byte as u64) << 3);
        let each = match self.of {
            Of::Pixels(layout) if layout.packed.is_some_and(|p| p.plane.is_none()) => u64::from(layout.form.channels()),
            Of::Pixels(_) | Of::Bits(_) | Of::Samples(_) => 1,
        };
        value.div_ceil(each).min(self.len())
    }

    /// The view of every position, [`Self::view`] over them all: made on the
    /// reading's first scan of every atom, and kept, so a scan after it, and
    /// the registers and longest ends of its matches, read the same view.
    ///
    /// # Errors
    ///
    /// What [`Self::view`] refuses, in words.
    pub fn whole(&self) -> Result<&'r Reading, String> {
        let kept: &'r Kept = self.kept;
        if let Some(view) = kept.whole.get() {
            return Ok(view);
        }
        let view = self.view(0, self.len()).map_err(|e| e.to_string())?;
        // A scan on another thread that made its view first has its view
        // kept, and this one goes.
        if let Err(raced) = kept.whole.set(view) {
            drop(raced);
        }
        Ok(kept.whole.get().expect("a view is kept, by this scan or one before it"))
    }

    /// The range of the atoms in each whole chunk of the reading's bytes,
    /// each atom in the chunk its first bit is in: made across the cores on
    /// the reading's first need, and kept.
    pub fn ranges(&self) -> &'r Pyramid<AtomRange> {
        let kept: &'r Kept = self.kept;
        kept.ranges.get_or_build(|| {
            let layout = self.values();
            let (form, bytes) = (layout.form(), self.reading.bytes.as_slice());
            let grid = layout.grid;
            let kernel = self.kernel();
            let mut first = vec![AtomRange::identity(); bytes.len() / CHUNK];
            // A plan counts its items in a u32, and past that the count only
            // sizes how the work is shared, so it stops there.
            let batch = first.len().min(u32::MAX as usize) as u32;
            let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
            flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut first, 1, |base, readings| {
                let mut held = Vec::new();
                for (k, reading) in readings.iter_mut().enumerate() {
                    let chunk = (base + k) as u64;
                    let (lo, hi) = (grid.first_at_or_after(chunk * CHUNK_BITS), grid.first_at_or_after((chunk + 1) * CHUNK_BITS));
                    held.clear();
                    unpack(layout, bytes, lo, hi, kernel, &mut held);
                    *reading = AtomRange::of_held(form, &held);
                }
            });
            Pyramid::over(first)
        })
    }

    /// The windows a scan of `pattern` reads, where its matches are bounded
    /// in atoms, read only the atoms in them, and each contains an atom whose
    /// value the pattern bounds: the atoms of each whole chunk whose kept
    /// range may contain such an atom, and of the bytes past the last whole
    /// chunk, widened by a match's reach on each side, windows that meet
    /// joined into one. A match contains such an atom, so it is inside the
    /// window of that atom's chunk; and no match starting before a window
    /// reaches into it, so each window's matches are the ones a scan of every
    /// atom finds there. `None` where the pattern is not such a pattern.
    pub(crate) fn windows(&self, pattern: &Pattern) -> Option<Vec<(u64, u64)>> {
        let Of::Bits(layout) = self.of else { return None };
        if !pattern.reads_only_its_tokens() || pattern.depends_on_whole_input() {
            return None;
        }
        let longest = crate::nfa::bounded_max_len(pattern)?;
        if longest == 0 {
            return None;
        }
        let reach = longest as u64;
        let bounds = required_values(pattern)?;
        let (grid, atoms) = (layout.grid, self.len());
        let ranges = self.ranges();
        let mut windows: Vec<(u64, u64)> = Vec::new();
        let mut add = |lo: u64, hi: u64| {
            let (lo, hi) = (lo.saturating_sub(reach), hi.saturating_add(reach).min(atoms));
            match windows.last_mut() {
                Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
                _ => windows.push((lo, hi)),
            }
        };
        for chunk in 0..ranges.chunks() {
            let held = ranges.chunk(chunk).is_some_and(|range| bounds.iter().any(|&(least, most)| range.may_hold(least, most)));
            if held {
                let chunk = chunk as u64;
                add(grid.first_at_or_after(chunk * CHUNK_BITS), grid.first_at_or_after((chunk + 1) * CHUNK_BITS));
            }
        }
        let tail = grid.first_at_or_after(ranges.chunks() as u64 * CHUNK_BITS);
        if tail < atoms {
            add(tail, atoms);
        }
        Some(windows)
    }

    /// How a scan of `pattern` reads the atoms: the windows where the
    /// atoms in them and what each window costs beyond them come to fewer
    /// atoms read than every atom, every atom otherwise.
    pub(crate) fn route(&self, pattern: &Pattern) -> Route {
        match self.windows(pattern) {
            Some(windows) => {
                let read: u64 = windows.iter().map(|&(lo, hi)| hi - lo + WINDOW_COST_ATOMS).sum();
                if read < self.len() { Route::Windows(windows) } else { Route::Whole }
            }
            None => Route::Whole,
        }
    }

    /// The matches of `pattern` over the atoms, each span counting atoms,
    /// over the windows the kept ranges allow or a view of every atom: each
    /// view's spans read back as the atoms in their bytes.
    ///
    /// # Errors
    ///
    /// What [`Self::view`] refuses, what the engine refuses of the pattern
    /// over a view, or an atom past the 2^32 a span counts.
    pub fn scan(&self, pattern: &Pattern) -> Result<Vec<Span>, String> {
        let per = self.per_atom() as u32;
        let in_atoms = |s: Span, base: u32| Span { start: base + s.start / per, end: base + s.end.div_ceil(per) };
        let windows = match self.route(pattern) {
            Route::Windows(windows) => windows,
            Route::Whole => return Ok(crate::engine::scan_reading(pattern, self.whole()?)?.into_iter().map(|s| in_atoms(s, 0)).collect()),
        };
        let mut spans = Vec::new();
        for (lo, hi) in windows {
            let base = u32::try_from(lo).map_err(|e| format!("atom {lo} is past the 2^32 atoms a span counts ({e})"))?;
            let view = self.view(lo, hi).map_err(|e| e.to_string())?;
            spans.extend(crate::engine::scan_reading(pattern, &view)?.into_iter().map(|s| in_atoms(s, base)));
        }
        Ok(spans)
    }

    /// The registers each of `spans`, matches of [`Self::scan`] counting
    /// atoms, bound, every span of them counting atoms.
    ///
    /// # Errors
    ///
    /// As [`Self::scan`].
    pub fn captures(&self, pattern: &Pattern, spans: &[Span]) -> Result<Vec<Match>, String> {
        let per = self.per_atom() as u32;
        let in_view: Vec<Span> = spans.iter().map(|s| Span { start: s.start * per, end: s.end * per }).collect();
        let found = crate::engine::captures_reading(pattern, self.whole()?, &in_view)?;
        let per = per as usize;
        Ok(found.into_iter().map(|m| m.remapped(|at| at / per, |at| at.div_ceil(per))).collect())
    }

    /// The longest end of each of `matches`, matches of [`Self::scan`]
    /// counting atoms, as an atom.
    ///
    /// # Errors
    ///
    /// As [`Self::scan`].
    pub fn longest_ends(&self, pattern: &Pattern, matches: &[Match]) -> Result<Vec<usize>, String> {
        let per = self.per_atom();
        let in_view: Vec<Match> = matches.iter().map(|m| m.clone().remapped(|at| at * per, |at| at * per)).collect();
        Ok(crate::engine::longest_ends_reading(pattern, self.whole()?, &in_view)?.into_iter().map(|end| end.div_ceil(per)).collect())
    }

    /// Each position as a listing writes it: its index, its kind, its value,
    /// its position, the bit its first bit is at and the bits its values take,
    /// and the bytes of the input that contain it. An atom's value is its
    /// stored number; a pixel's its stored channels in hex, a digit for each
    /// four bits of its depth.
    pub fn listing(&self) -> impl Iterator<Item = Listed> + '_ {
        let mut held = Vec::new();
        (0..self.len()).map(move |index| {
            let (bit, width) = self.bits_of(index);
            let input = self.reading.source_span(index as usize, index as usize + 1);
            match self.of {
                Of::Bits(layout) => Listed {
                    index,
                    kind: TokenKind::Atom(layout.form()),
                    value: crate::typed::TypedValue::Num(crate::typed::atom_decimal(self.value(index))),
                    color: None,
                    place: layout.place_of(index),
                    bit,
                    width: width as u32,
                    input,
                },
                Of::Samples(layout) => {
                    // A sample's value as its form reads it, at its channel
                    // in its frame.
                    let width = layout.form.bytes();
                    let at = index as usize * width;
                    let held = &self.reading.bytes[at..at + width];
                    let value = crate::typed::value_of_token(TokenKind::Sample(layout.form), held, None).expect("a sample's bytes read under its form");
                    let channels = u64::from(layout.channels.get());
                    let place = AtomPlace { x: index % channels, y: index / channels };
                    Listed { index, kind: TokenKind::Sample(layout.form), value, color: None, place, bit, width: width as u32 * 8, input }
                }
                Of::Pixels(layout) if layout.palette.is_some() => {
                    // A palette image's pixel is its stored index, with the
                    // color its entry gives beside it, and none for an index
                    // for which the palette has no entry.
                    let palette = layout.palette.expect("a palette image's palette");
                    let bytes = self.reading.bytes.as_slice();
                    let stored = self.values().grid.value(bytes, index);
                    let form = palette.form(bytes);
                    let color = palette.color(bytes, stored).map(|rgba| {
                        let held: Vec<u8> = rgba[..form.channels() as usize].iter().flat_map(|&c| if palette.wide { (c as u16).to_le_bytes().to_vec() } else { vec![c as u8] }).collect();
                        form.hex(&held).expect("a color in its form's bytes")
                    });
                    let place = AtomPlace { x: index % u64::from(layout.width.get()), y: index / u64::from(layout.width.get()) };
                    let value = crate::typed::TypedValue::Num(crate::typed::atom_decimal(i128::from(stored)));
                    Listed { index, kind: TokenKind::Pixel(form), value, color, place, bit, width: width as u32, input }
                }
                Of::Pixels(layout) => {
                    held.clear();
                    let channels = u64::from(layout.form.channels());
                    match layout.packed.and_then(|p| p.plane) {
                        None => unpack(self.values(), self.reading.bytes.as_slice(), index * channels, (index + 1) * channels, Kernel::Each, &mut held),
                        Some(_) => {
                            for c in 0..layout.form.channels() {
                                let grid = layout.values(c).expect("an image the pixels cut read keeps its packed layout");
                                unpack(BitLayout { grid, signed: false, origin: 0 }, self.reading.bytes.as_slice(), index, index + 1, Kernel::Each, &mut held);
                            }
                        }
                    }
                    let hex = layout.form.hex_at(u32::from(layout.depth), &held).expect("a pixel's channels in its form's bytes");
                    // Inks have beside them the color they leave.
                    let color = layout.cmyk.then(|| {
                        let (rgb, colors) = cmyk_colors(layout, &held);
                        rgb.hex_at(u32::from(layout.depth), &colors).expect("a color in its form's bytes")
                    });
                    let place = AtomPlace { x: index % u64::from(layout.width.get()), y: index / u64::from(layout.width.get()) };
                    let width = if layout.packed.is_some_and(|p| p.plane.is_some()) { u64::from(layout.depth) * channels } else { width };
                    Listed { index, kind: TokenKind::Pixel(layout.form), value: crate::typed::TypedValue::Text(hex), color, place, bit, width: width as u32, input }
                }
            }
        })
    }
}

/// The colors the inks of `values`, each pixel's cyan, magenta, yellow and
/// black in the containers of `layout`'s form, leave: the form of red, green
/// and blue in the same containers, and the pixels in it.
fn cmyk_colors(layout: crate::pixels::PixelLayout, values: &[u8]) -> (crate::pixels::PixelForm, Vec<u8>) {
    let depth = u32::from(layout.depth);
    let each = layout.form.channel_bytes();
    let rgb = crate::pixels::PixelForm::holding(3, depth).expect("three channels of a stored depth are a form");
    let read = |at: &[u8]| -> u32 {
        let mut word = [0u8; 4];
        word[..each].copy_from_slice(at);
        u32::from_le_bytes(word)
    };
    let mut colors = Vec::with_capacity(values.len() / 4 * 3);
    for pixel in values.chunks_exact(4 * each) {
        let inks = [0, 1, 2, 3].map(|c| read(&pixel[c * each..(c + 1) * each]));
        for value in crate::pixels::cmyk_rgb(depth, inks) {
            colors.extend_from_slice(&value.to_le_bytes()[..each]);
        }
    }
    (rgb, colors)
}

/// One position of a listing: an atom of the bits cut, or a pixel.
#[derive(Clone, Debug)]
pub struct Listed {
    /// The position's index.
    pub index: u64,
    /// Its token's kind.
    pub kind: TokenKind,
    /// Its value: an atom's stored number, a pixel's stored channels in hex,
    /// or a palette image's pixel's stored index.
    pub value: crate::typed::TypedValue,
    /// The color beside a palette image's index, in hex, where the palette
    /// has an entry for it.
    pub color: Option<String>,
    pub place: AtomPlace,
    /// The bit of the cut's bytes its first bit is at.
    pub bit: u64,
    /// The bits its values take.
    pub width: u32,
    /// The bytes of the input its bits are in.
    pub input: (usize, usize),
}

/// Whether `t` is the first atom of a row of `layout`'s grid, `@row` over
/// the bits cut.
#[must_use]
pub fn row_start(layout: Option<&Layout>, t: &Token) -> bool {
    match (t.kind, layout) {
        (TokenKind::Atom(_), Some(Layout::Bits(l))) => l.place(t.start()).x == 0,
        _ => false,
    }
}

/// The bits cut: `input`'s bytes as atoms on the grid the lens body sets,
/// over fields an unwrap lens before it carried: `width=N`, one to
/// sixty-four, the one key every body needs; `high` or `low`, the order in
/// which bits are read, high where neither is written; `first=N`, the bit at
/// which the first row starts, zero where unwritten; `stride=N`, how many
/// bits apart rows start; `across=N`, how many atoms a row has; `rows=N` and
/// `last=N`, how many rows and how many atoms the last has; and `signed`, which reads an
/// atom as its two's complement. Over a candump lens's slots or records a
/// row is a frame: `stride` is the slot's or the record's bits and `across`
/// one. Elsewhere, with neither `stride` nor `across`, the atoms are one row
/// from `first` to the end; with `across` alone, rows of that many atoms
/// with no bits between them; with `stride` alone, one atom a row. Rows run
/// as far as the bytes contain whole atoms where `rows` is unwritten.
///
/// # Errors
///
/// A key the body does not have or a value that does not read, no width, or
/// a grid that does not fit the bytes.
pub fn cut(input: &CutInput<'_>) -> Result<Cutting, ReadError> {
    let layout = layout_of(input.params, input.fields, input.bytes.len() as u64 * 8)?;
    cut_as(input.bytes, layout)
}

/// [`cut`] under a layout already decided: no token kept, the layout
/// checked against the bytes.
///
/// # Errors
///
/// A grid that does not fit the bytes, in words.
pub fn cut_as(bytes: &[u8], layout: BitLayout) -> Result<Cutting, ReadError> {
    let grid = layout.grid.within(bytes.len() as u64 * 8)?;
    Ok(Cutting {
        tokens: crate::repeats::Grammar::flat(Store::from(Vec::new())),
        supertokens: Store::from(Vec::new()),
        folds: crate::supertoken::Folds::None,
        layers: Vec::new(),
        layout: Some(Layout::Bits(BitLayout { grid, ..layout })),
        axes: None,
        notes: Vec::new(),
    })
}

/// The layout a bits lens body sets over `bits` bits, with the fields an
/// unwrap lens before it carried.
fn layout_of(params: &[(String, String)], fields: &[crate::detect::Field], bits: u64) -> Result<BitLayout, String> {
    let number = |key: &str, value: &str| value.parse::<u64>().map_err(|e| format!("{key}={value}: a whole number is expected ({e})"));
    let int = |name: &str| {
        fields.iter().find(|f| f.name == name).and_then(|f| match f.value {
            crate::detect::FieldValue::Integer(n) => Some(n),
            _ => None,
        })
    };
    // A DSD stream's blocks: each channel's samples in blocks of this many
    // bytes, a block of each channel after another, a byte's samples in the
    // order its header gives.
    let dsd = match (int("block_bytes"), int("channels"), int("samples")) {
        (Some(block), Some(channels), Some(samples)) if block > 0 && channels > 0 => {
            let high = fields.iter().any(|f| f.name == "bit_order" && matches!(&f.value, crate::detect::FieldValue::Text(order) if order == "high"));
            Some((block * 8, channels, samples, if high { BitOrder::High } else { BitOrder::Low }))
        }
        _ => None,
    };
    let (mut width, mut order, mut signed) = (None, None, false);
    let (mut first, mut stride, mut across, mut rows, mut last, mut channel) = (0u64, None, None, None, None, None);
    for (key, value) in params {
        match (key.as_str(), value.as_str()) {
            ("width", v) => width = Some(number("width", v)?),
            ("first", v) => first = number("first", v)?,
            ("stride", v) => stride = Some(number("stride", v)?),
            ("across", v) => across = Some(number("across", v)?),
            ("rows", v) => rows = Some(number("rows", v)?),
            ("last", v) => last = Some(number("last", v)?),
            ("channel", v) => channel = Some(number("channel", v)?),
            ("high", "") => order = Some(BitOrder::High),
            ("low", "") => order = Some(BitOrder::Low),
            ("signed", "") => signed = true,
            ("high" | "low" | "signed", v) => return Err(format!("{key} takes no value, and {v:?} was given")),
            (k, _) => return Err(format!("{k} is not a key of the bits lens; the keys are width, high, low, first, stride, across, rows, last, channel and signed")),
        }
    }
    // Over a DSD stream an atom is a sample of the bits the fields name, in
    // the stream's order, a row a block of the channel `channel` names.
    if let Some((block, channels, samples, stored)) = dsd {
        let channel = channel.unwrap_or(0);
        if channel >= channels {
            return Err(format!("channel={channel}: the stream has channels 0 to {}", channels - 1));
        }
        if width.is_none() {
            width = int("bits_per_sample");
        }
        order = order.or(Some(stored));
        if stride.is_none() && across.is_none() {
            first += channel * block;
            stride = Some(channels * block);
            across = Some(block);
            let blocks = samples.div_ceil(block);
            rows = rows.or(Some(blocks));
            last = last.or(Some(if blocks == 0 { block } else { samples - (blocks - 1) * block }));
        }
    } else if let Some(channel) = channel {
        return Err(format!("channel={channel}: only a DSD stream's fields name channels for the bits lens"));
    }
    let order = order.unwrap_or(BitOrder::High);
    let Some(width) = width else {
        return Err("the body leaves the layout incomplete: it needs width, the bits an atom takes".to_string());
    };
    let width = u32::try_from(width).map_err(|e| format!("width={width}: an atom takes 1 to 64 bits ({e})"))?;
    if !(1..=64).contains(&width) {
        return Err(format!("width={width}: an atom takes 1 to 64 bits"));
    }
    // A candump lens's slot or record is a row of one atom.
    let frame = fields.iter().find(|f| matches!(f.name, "slot" | "record")).and_then(|f| match f.value {
        crate::detect::FieldValue::Integer(bytes) => Some(bytes * 8),
        _ => None,
    });
    let w = u64::from(width);
    let after = bits.saturating_sub(first);
    let (stride, across) = match (stride, across, frame) {
        (Some(stride), Some(across), _) => (stride, across),
        (Some(stride), None, _) => (stride, 1),
        (None, Some(across), _) => (across.saturating_mul(w), across),
        (None, None, Some(frame)) => (frame, 1),
        (None, None, None) => {
            let across = after / w;
            (across.saturating_mul(w).max(1), across)
        }
    };
    if across == 0 {
        return Ok(BitLayout { grid: BitGrid { first, stride, across: 0, rows: 0, last: 0, width, order }, signed, origin: 0 });
    }
    let reach = across.saturating_mul(w);
    let (rows, last) = match (rows, last) {
        (Some(rows), Some(last)) => (rows, last),
        (Some(rows), None) => (rows, across),
        (None, Some(last)) => {
            let whole = if after >= reach { (after - reach) / stride.max(1) + 1 } else { 0 };
            (whole, last)
        }
        (None, None) => {
            let whole = if after >= reach { (after - reach) / stride.max(1) + 1 } else { 0 };
            // The atoms the next row has before the bytes end.
            let next = first.saturating_add(whole.saturating_mul(stride));
            let fit = (bits.saturating_sub(next) / w).min(across);
            if fit > 0 && fit < across { (whole + 1, fit) } else { (whole, across) }
        }
    };
    Ok(BitLayout { grid: BitGrid { first, stride, across, rows, last, width, order }, signed, origin: 0 })
}

/// The little-endian number of `N` bytes at byte `at` of `bytes`.
fn le<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at.checked_add(N)?).map(|got| got.try_into().expect("a range of N bytes"))
}

/// The channels of a DSF file, a grid each: one channel's DSD samples, a bit
/// each, in blocks of the file's block size, a block of each channel after
/// another, the last block of each cut to the file's sample count.
///
/// # Errors
///
/// In words: a file that does not open with the DSD, fmt and data chunks a
/// DSF has, a format other than plain DSD, a sample size other than one bit
/// read low bit first or eight read high bit first, no channels, blocks of
/// no bytes, or blocks that run past the file.
pub fn dsf_channels(file: &[u8]) -> Result<Vec<BitGrid>, String> {
    let dsd = dsd(file)?;
    let start = dsd.start as u64;
    let across = u64::from(dsd.block) << 3;
    let rows = dsd.samples.div_ceil(across);
    let last = if rows == 0 { across } else { dsd.samples - (rows - 1) * across };
    let stride = across * u64::from(dsd.channels);
    (0..u64::from(dsd.channels))
        .map(|c| BitGrid { first: (start + c * u64::from(dsd.block)) << 3, stride, across, rows, last, width: 1, order: dsd.order }.within(file.len() as u64 * 8))
        .collect()
}

/// What a DSF file's header says about its DSD stream: where its data
/// chunk's samples start among the file's bytes and how many bytes they take,
/// the channels, the sampling rate, the header's bits a sample, the samples
/// in a channel, the bytes of a block, and the order in which a byte's
/// samples are read. A DSD sample is a bit either way: the header's 1 reads a byte's
/// lowest bit first, its 8 the highest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dsd {
    pub start: usize,
    pub len: usize,
    pub channels: u32,
    pub rate: u32,
    pub bits: u32,
    pub samples: u64,
    pub block: u32,
    pub order: BitOrder,
}

/// The DSD stream of the DSF file `file`, as its DSD, fmt and data chunks
/// lay it out.
///
/// # Errors
///
/// A file with no DSD chunk at its start, no fmt or data chunk where the
/// chunks before them point, a format other than plain DSD, a sample of
/// other than one or eight bits, no channel or a block of no bytes, or a
/// header cut short.
pub fn dsd(file: &[u8]) -> Result<Dsd, String> {
    let short = |what: &str| format!("a DSF file cut short in its {what}");
    let word = |at: usize, what: &str| le::<4>(file, at).map(u32::from_le_bytes).ok_or_else(|| short(what));
    let long = |at: usize, what: &str| le::<8>(file, at).map(u64::from_le_bytes).ok_or_else(|| short(what));
    if file.get(..4) != Some(b"DSD ") {
        return Err("no DSD chunk at the start of the file".to_string());
    }
    let fmt = usize::try_from(long(4, "DSD chunk")?).map_err(|e| format!("a DSD chunk too long to count: {e}"))?;
    if file.get(fmt..fmt.saturating_add(4)) != Some(b"fmt ") {
        return Err(format!("no fmt chunk at byte {fmt}"));
    }
    let fmt_size = usize::try_from(long(fmt + 4, "fmt chunk")?).map_err(|e| format!("an fmt chunk too long to count: {e}"))?;
    let format = word(fmt + 16, "fmt chunk")?;
    let channels = word(fmt + 24, "fmt chunk")?;
    let rate = word(fmt + 28, "fmt chunk")?;
    let bits = word(fmt + 32, "fmt chunk")?;
    let samples = long(fmt + 36, "fmt chunk")?;
    let block = word(fmt + 44, "fmt chunk")?;
    if format != 0 {
        return Err(format!("format {format}, where plain DSD is 0"));
    }
    let order = match bits {
        1 => BitOrder::Low,
        8 => BitOrder::High,
        other => return Err(format!("{other} bits a sample, where a DSF writes 1 or 8")),
    };
    if channels == 0 || block == 0 {
        return Err(format!("{channels} channels in blocks of {block} bytes"));
    }
    let data = fmt.saturating_add(fmt_size);
    if file.get(data..data.saturating_add(4)) != Some(b"data") {
        return Err(format!("no data chunk at byte {data}"));
    }
    let size = usize::try_from(long(data + 4, "data chunk")?).map_err(|e| format!("a data chunk too long to count: {e}"))?;
    let start = data + 12;
    // The samples run to the end of the data chunk, or of the file where
    // the chunk says further.
    let len = size.saturating_sub(12).min(file.len().saturating_sub(start));
    Ok(Dsd { start, len, channels, rate, bits, samples, block, order })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes of every value from a seeded stream.
    fn noise(len: usize, seed: u64) -> Vec<u8> {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..len)
            .map(|_k| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 29) as u8
            })
            .collect()
    }

    /// Bit `bit` of `bytes` in `order`, read alone.
    fn bit_at(bytes: &[u8], bit: u64, order: BitOrder) -> u32 {
        let byte = bytes[(bit >> 3) as usize];
        let place = (bit & 7) as u32;
        u32::from(match order {
            BitOrder::High => (byte >> (7 - place)) & 1,
            BitOrder::Low => (byte >> place) & 1,
        })
    }

    /// The atom at bit `bit`, read a bit at a time as the definition reads
    /// it, a bit past the end of `bytes` reading as zero.
    fn atom_a_bit_at_a_time(bytes: &[u8], bit: u64, width: u32, order: BitOrder) -> u64 {
        (0..u64::from(width)).fold(0u64, |value, k| {
            let b = if bit + k < bytes.len() as u64 * 8 { u64::from(bit_at(bytes, bit + k, order)) } else { 0 };
            match order {
                BitOrder::High => (value << 1) | b,
                BitOrder::Low => value | (b << k),
            }
        })
    }

    #[test]
    fn an_atom_reads_as_its_bits_read_one_at_a_time() {
        let bytes = noise(40, 1);
        for order in [BitOrder::High, BitOrder::Low] {
            for width in 1..=64 {
                for bit in 0..=bytes.len() as u64 * 8 {
                    let want = atom_a_bit_at_a_time(&bytes, bit, width, order);
                    assert_eq!(atom_wide(&bytes, bit, width, order), want, "{order:?}, {width} bits at bit {bit}");
                    if width <= 32 {
                        assert_eq!(u64::from(atom(&bytes, bit, width, order)), want, "{order:?}, {width} bits at bit {bit}");
                    }
                }
            }
        }
    }

    /// A grid over `bytes` of three rows of `across` atoms of `width` bits,
    /// each row padded `pad` bits past its atoms, the first at bit `first`.
    fn padded(first: u64, across: u64, width: u32, pad: u64, order: BitOrder, bytes: &[u8]) -> BitGrid {
        let stride = across * u64::from(width) + pad;
        BitGrid { first, stride, across, rows: 3, last: across, width, order }.within(bytes.len() as u64 * 8).expect("the grid fits its bytes")
    }

    /// Every way of reading a row gives the values each atom read alone
    /// gives: at every width to sixteen, in both orders, from rows that start
    /// at a byte and inside one, padded or not, from every position in a row,
    /// over lengths about each way's step.
    #[test]
    fn every_kernel_reads_the_values_each_atom_reads() {
        let bytes = noise(8_000, 2);
        let kernels = [Kernel::Chosen, Kernel::Bytes, Kernel::Registers, Kernel::Groups, Kernel::Each];
        for order in [BitOrder::High, BitOrder::Low] {
            for width in 1..=16u32 {
                for first in [0u64, 8, 3, 17, 64] {
                    for pad in [0u64, 4, 8, 13] {
                        let grid = padded(first, 301, width, pad, order, &bytes);
                        for row in 0..grid.rows {
                            for from in [0u64, 1, 7, 8, 9, 100] {
                                for len in [0usize, 1, 7, 8, 9, 16, 31, 33, 100, 201] {
                                    if from + len as u64 > grid.row_len(row) {
                                        continue;
                                    }
                                    let want: Vec<u16> = (0..len as u64).map(|k| grid.value(&bytes, row * grid.across + from + k) as u16).collect();
                                    for kernel in kernels {
                                        let mut got = vec![0u16; len];
                                        grid.row_with(kernel, &bytes, row, from, &mut got);
                                        assert_eq!(got, want, "{kernel:?}, {order:?}, {width} bits, first {first}, pad {pad}, row {row} from {from}, {len} atoms");
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Each form names itself by its code, keeps its value in one, two, four
    /// or eight bytes, and reads a signed value's two's complement back as
    /// the value it was.
    #[test]
    fn an_atom_form_holds_its_value_in_its_bytes() {
        for form in AtomForm::ALL {
            assert_eq!(AtomForm::from_code(form.code()), Some(form));
            assert!(matches!(form.bytes(), 1 | 2 | 4 | 8), "{form:?}");
            assert_eq!(form.value(&[0u8; 3]), None, "three bytes are not a value of {form:?}");
        }
        assert_eq!(AtomForm::from_code(8), None);
        assert_eq!((AtomForm::of(1, false).bytes(), AtomForm::of(8, false).bytes(), AtomForm::of(9, true).bytes()), (1, 1, 2));
        assert_eq!((AtomForm::of(16, false).bytes(), AtomForm::of(17, false).bytes(), AtomForm::of(32, true).bytes()), (2, 4, 4));
        assert_eq!((AtomForm::of(33, false).bytes(), AtomForm::of(64, true).bytes()), (8, 8));
        assert_eq!(AtomForm::of(12, true).value(&(-2048i16).to_le_bytes()), Some(-2048));
        assert_eq!(AtomForm::of(12, false).value(&4095u16.to_le_bytes()), Some(4095));
        assert_eq!(AtomForm::of(32, false).value(&u32::MAX.to_le_bytes()), Some(i128::from(u32::MAX)));
        assert_eq!(AtomForm::of(64, false).value(&u64::MAX.to_le_bytes()), Some(i128::from(u64::MAX)));
        assert_eq!(AtomForm::of(64, true).value(&i64::MIN.to_le_bytes()), Some(i128::from(i64::MIN)));
        assert_eq!(AtomForm::of(4, true).value(&[0xF8]), Some(-8));
        assert_eq!(AtomForm::of(40, true).held(-3)[..8], (-3i64).to_le_bytes());
        assert_eq!((AtomForm::of(4, true).label(), AtomForm::of(20, false).label(), AtomForm::of(50, true).label()), ("s8".to_string(), "u32".to_string(), "s64".to_string()));
        for width in 1..=64u32 {
            let top = 1u64.checked_shl(width).map_or(u64::MAX, |past| past - 1);
            assert_eq!(extended(top, width, false), i128::from(top));
            assert_eq!(extended(top, width, true), -1, "every bit set is -1 at {width} bits");
            assert_eq!(extended(top >> 1, width, true), i128::from(top >> 1), "the largest positive value at {width} bits");
        }
    }

    /// The values in a view are the atoms read one at a time, sign carried
    /// where the layout is signed: at every width, in both orders, over rows
    /// padded or not and starting inside a byte, from any atom to any other,
    /// read by every way a width allows and by the way measured fastest.
    #[test]
    fn unpacked_values_are_the_atoms_read_one_at_a_time() {
        let bytes = noise(12_000, 11);
        for order in [BitOrder::High, BitOrder::Low] {
            for width in 1..=64u32 {
                for (first, pad) in [(0u64, 0u64), (3, 5), (16, 8)] {
                    let grid = padded(first, 211, width, pad, order, &bytes);
                    for signed in [false, true] {
                        let layout = BitLayout { grid, signed, origin: 0 };
                        let form = layout.form();
                        let mut ways = kernels_for(width, order);
                        ways.push(measured_kernel(&grid, &bytes));
                        for (lo, hi) in [(0u64, grid.atoms()), (5, 6), (200, 423), (grid.atoms() - 1, grid.atoms()), (17, 17)] {
                            let want: Vec<i128> = (lo..hi).map(|index| extended(atom_a_bit_at_a_time(&bytes, grid.bit_of(index), width, order), width, signed)).collect();
                            for &way in &ways {
                                let mut out = Vec::new();
                                unpack(layout, &bytes, lo, hi, way, &mut out);
                                let got: Vec<i128> = out.chunks(form.bytes()).map(|held| form.value(held).expect("a value's bytes")).collect();
                                assert_eq!(got, want, "{way:?}, {order:?}, {width} bits, signed {signed}, first {first}, pad {pad}, atoms {lo}..{hi}");
                            }
                        }
                    }
                }
            }
        }
    }

    /// An atom's position is its position in its row and its row, whether read
    /// from its index or from where its value starts in a view that contains
    /// it.
    #[test]
    fn an_atoms_place_is_read_from_its_index_or_its_view() {
        let grid = BitGrid { first: 0, stride: 80, across: 7, rows: 4, last: 3, width: 10, order: BitOrder::High };
        let layout = BitLayout { grid, signed: false, origin: 0 };
        assert_eq!(layout.place_of(0), AtomPlace { x: 0, y: 0 });
        assert_eq!(layout.place_of(13), AtomPlace { x: 6, y: 1 });
        assert_eq!(layout.place_of(21), AtomPlace { x: 0, y: 3 });
        // A view from atom 12 keeps two bytes an atom, so its byte 4 is the
        // start of atom 14.
        let view = BitLayout { origin: 12, ..layout };
        assert_eq!(view.place(4), AtomPlace { x: 0, y: 2 });
        assert_eq!(view.place(5), AtomPlace { x: 0, y: 2 }, "a byte inside a value is that value's atom");
    }

    /// `values`, each of `width` bits, packed one after another from bit 0
    /// in `order`, the last byte filled with zeros.
    fn packed(values: &[u64], width: u32, order: BitOrder) -> Vec<u8> {
        let mut bytes = vec![0u8; (values.len() * width as usize).div_ceil(8)];
        for (k, &value) in values.iter().enumerate() {
            for b in 0..u64::from(width) {
                let bit = k as u64 * u64::from(width) + b;
                let set = match order {
                    BitOrder::High => (value >> (u64::from(width) - 1 - b)) & 1,
                    BitOrder::Low => (value >> b) & 1,
                };
                let place = match order {
                    BitOrder::High => 7 - (bit & 7),
                    BitOrder::Low => bit & 7,
                };
                bytes[(bit >> 3) as usize] |= (set as u8) << place;
            }
        }
        bytes
    }

    /// The spans of `pattern` over `reading`, each as a pair.
    fn atom_spans(pattern: &str, reading: &Reading) -> Vec<(u32, u32)> {
        let parsed = crate::parse(pattern).expect(pattern);
        crate::engine::scan_reading(&parsed, reading).expect(pattern).into_iter().map(|s| (s.start, s.end)).collect()
    }

    /// The bits cut keeps no token for an atom, reads each atom's value from
    /// its bits, and a scan over it makes its tokens from the layout, its
    /// spans counting atoms: by value, by position in a row and by row, with
    /// `@row`, signed and in either order, and its spans read back to the
    /// bytes their bits are in.
    #[test]
    fn the_bits_cut_reads_atoms_on_its_grid_and_a_scan_counts_atoms() {
        let values: Vec<u64> = (0..10).map(|k| k * 410).collect();
        let bytes = packed(&values, 12, BitOrder::High);
        let read = |expr: &str| crate::lens::read(&bytes, &crate::lens::parse(expr).expect(expr)).expect(expr);
        let reading = read("bits{width=12}");
        let atoms = reading.atoms().expect("the bits cut's atoms");
        assert_eq!(atoms.len(), 10);
        assert!(reading.flat_tokens().is_empty(), "no token kept for an atom");
        assert_eq!((0..10).map(|i| atoms.value(i)).collect::<Vec<_>>(), values.iter().map(|&v| i128::from(v)).collect::<Vec<_>>());
        assert_eq!(atom_spans(r"\{atom}{>2000}", &reading), [(5, 6), (6, 7), (7, 8), (8, 9), (9, 10)]);
        assert_eq!(atom_spans(r"\{atom}{>2000}+", &reading), [(5, 10)]);
        assert_eq!(atom_spans(r"\{atom}{=0} \{atom}{=410}", &reading), [(0, 2)]);
        // A register binds atoms, and a match's longest end is an atom.
        let bound = crate::parse(r"\{atom}{=410}:v \{atom}{>500}+?").expect("parses");
        let spans = crate::engine::scan_reading(&bound, &reading).expect("scans");
        assert_eq!(spans.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(), [(1, 3)]);
        let matches = crate::engine::captures_reading(&bound, &reading, &spans).expect("binds");
        assert_eq!(matches[0].capture_named("v").map(|s| (s.start, s.end)), Some((1, 2)));
        assert_eq!(crate::engine::longest_ends_reading(&bound, &reading, &matches).expect("reads"), [10]);
        // Atom 1's twelve bits are bits 12 to 23, in bytes 1 and 2.
        assert_eq!(reading.source_span(1, 2), (1, 3));
        assert_eq!(reading.source_span(0, 10), (0, 15));
        let rows = read("bits{width=12,across=5}");
        assert_eq!(atom_spans(r"\{atom}{x=0}", &rows), [(0, 1), (5, 6)]);
        assert_eq!(atom_spans(r"@row \{atom}", &rows), [(0, 1), (5, 6)]);
        assert_eq!(atom_spans(r"\{atom}{y=1,x>=3}", &rows), [(8, 9), (9, 10)]);
        // Read signed, 2048 and up are 4096 less: atoms 5 to 9 are -2046,
        // -1636, -1226, -816 and -406.
        let signed = read("bits{width=12,signed}");
        assert_eq!(signed.atoms().expect("atoms").value(6), 2460 - 4096);
        assert_eq!(atom_spans(r"\{atom}{<-1000}", &signed), [(5, 6), (6, 7), (7, 8)]);
        let low = crate::lens::read(&packed(&values, 12, BitOrder::Low), &crate::lens::parse("bits{width=12,low}").expect("parses")).expect("reads");
        assert_eq!(low.atoms().expect("atoms").value(9), 3690);
        // A layout that does not fit the bytes, and a body that sets none, are
        // refused in words.
        let refused = |expr: &str| crate::lens::read(&bytes, &crate::lens::parse(expr).expect(expr)).expect_err(expr).to_string();
        assert!(refused("bits{width=12,rows=11,across=1,stride=12}").contains("past the 120 bits"), "{}", refused("bits{width=12,rows=11,across=1,stride=12}"));
        assert!(refused("bits{high}").contains("needs width"));
        assert!(refused("bits{width=65}").contains("1 to 64"));
        assert!(refused("bits{width=8,wide}").contains("wide is not a key of the bits lens"));
        // A pattern that reads an atom's position over a reading with no atoms
        // is refused, naming the bits lens.
        let text = crate::lens::read(b"plain words", &crate::lens::parse("standard").expect("parses")).expect("reads");
        let why = crate::engine::scan_reading(&crate::parse(r"\{atom}{x=0}").expect("parses"), &text).expect_err("no atoms");
        assert_eq!(why, "the pattern is for bit fields, and the input was read as text; to read such a file, use the lens bits");
    }

    /// A bounded pattern whose every match contains an atom of a bounded value
    /// reads only the windows around the chunks whose kept ranges may contain
    /// one, and finds there each match a scan of every atom finds; a pattern
    /// that every chunk may match, that reads an anchor, or whose matches are
    /// unbounded reads every atom.
    #[test]
    fn a_bounded_pattern_reads_the_windows_its_kept_ranges_allow() {
        let mut values: Vec<u64> = (0..200_000u64).map(|k| k % 97).collect();
        for spike in [1_000, 50_000, 50_001, 150_000, 199_999] {
            values[spike] = 4_000 + spike as u64 % 50;
        }
        let bytes = packed(&values, 12, BitOrder::High);
        let reading = crate::lens::read(&bytes, &crate::lens::parse("bits{width=12}").expect("parses")).expect("reads");
        let atoms = reading.atoms().expect("atoms");
        let every_atom = |pattern: &Pattern| -> Vec<Span> {
            let view = atoms.view(0, atoms.len()).expect("a view of every atom");
            crate::engine::scan_reading(pattern, &view).expect("scans").into_iter().map(|s| Span { start: s.start / 2, end: s.end.div_ceil(2) }).collect()
        };
        for pattern in [r"\{atom}{>4000}", r"\{atom}{>4000} \{atom}", r"\{atom} \{atom}{>=4000}", r"\{atom}{>4000}{1,3}", r"\{atom}{=4000}|\{atom}{>4040}"] {
            let parsed = crate::parse(pattern).expect(pattern);
            match atoms.route(&parsed) {
                Route::Windows(windows) => assert!((1..=5).contains(&windows.len()), "{pattern}: {windows:?}"),
                Route::Whole => panic!("{pattern} reads every atom"),
            }
            let found = atoms.scan(&parsed).expect(pattern);
            assert!(!found.is_empty(), "{pattern}");
            assert_eq!(found, every_atom(&parsed), "{pattern}");
        }
        for pattern in [r"\{atom}{<100}", r"@row \{atom}{>4000}", r"\{atom}{>4000} \{atom}*", r"\{atom}"] {
            let parsed = crate::parse(pattern).expect(pattern);
            assert_eq!(atoms.route(&parsed), Route::Whole, "{pattern}");
        }
    }

    /// The bits cut reads one signal from each frame a candump lens lays in
    /// its slots: the slot's bits are its stride, and a frame shorter than
    /// the slot reads zeros past its payload.
    #[test]
    fn the_bits_cut_reads_a_signal_from_each_candump_slot() {
        let trace = b"(1.0) can0 225#054552\n(2.0) can0 243#00\n(3.0) can0 225#0A0B\n(4.0) can0 225#FF\n";
        let reading = crate::lens::read(trace, &crate::lens::parse("candump{id=0x225} bits{width=8,low,first=8}").expect("parses")).expect("reads");
        let atoms = reading.atoms().expect("atoms");
        assert_eq!((0..atoms.len()).map(|i| atoms.value(i)).collect::<Vec<_>>(), [0x45, 0x0B, 0]);
        // The second frame of ID 0x225 is the third line, and its second
        // byte is the one its digits at bytes 57 and 58 write.
        assert_eq!(reading.source_span(1, 2), (57, 59));
    }

    /// The corpus folder: `TREX_CORPUS`, or `target/corpus` under the crate.
    fn corpus() -> std::path::PathBuf {
        match std::env::var_os("TREX_CORPUS") {
            Some(dir) => std::path::PathBuf::from(dir),
            None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
        }
    }

    /// One signal the CAN oracle reads.
    struct OracleSignal {
        name: String,
        first: u64,
        width: u32,
        order: BitOrder,
        signed: bool,
        mux: Option<(String, Vec<i128>)>,
        values: usize,
        sha256: String,
    }

    /// One message the CAN oracle reads: its ID, its multiplexers and the
    /// values of each that select a signal, and its integer signals.
    struct OracleMessage {
        id: u32,
        selectors: Vec<(String, Vec<i128>)>,
        signals: Vec<OracleSignal>,
    }

    /// The `M:1,2` of a selector or a signal's multiplexer.
    fn selector(text: &str) -> (String, Vec<i128>) {
        let (name, ids) = text.split_once(':').expect("a multiplexer and its values");
        (name.to_string(), ids.split(',').map(|id| id.parse().expect("a multiplexer value")).collect())
    }

    /// The messages in a dump of `tools/can_oracle.py`.
    fn oracle_messages(dump: &str) -> Vec<OracleMessage> {
        let mut messages: Vec<OracleMessage> = Vec::new();
        for line in dump.lines() {
            let fields: std::collections::HashMap<&str, &str> = line.split('\t').skip(1).filter_map(|kv| kv.split_once('=')).collect();
            let id = u32::from_str_radix(fields["id"].trim_start_matches("0x"), 16).expect("a hex ID");
            if fields.contains_key("name") {
                let selectors = match fields["selectors"] {
                    "-" => Vec::new(),
                    some => some.split(';').map(selector).collect(),
                };
                messages.push(OracleMessage { id, selectors, signals: Vec::new() });
                continue;
            }
            if fields.contains_key("float") {
                continue;
            }
            let message = messages.last_mut().expect("a signal follows its message");
            assert_eq!(message.id, id, "{line}");
            message.signals.push(OracleSignal {
                name: fields["signal"].to_string(),
                first: fields["first"].parse().expect("a first bit"),
                width: fields["width"].parse().expect("a width"),
                order: if fields["order"] == "high" { BitOrder::High } else { BitOrder::Low },
                signed: fields["signed"] == "1",
                mux: (fields["mux"] != "-").then(|| selector(fields["mux"])),
                values: fields["values"].parse().expect("a count"),
                sha256: fields["sha256"].to_string(),
            });
        }
        messages
    }

    /// Every integer signal of every message the two Tesla traces carry,
    /// read by the bit cut from each frame's slot, is what cantools reads
    /// with its scaling off: Intel signals low bit first and Motorola ones
    /// high bit first, signed where the DBC says, of 1 to 64 bits, at the
    /// frames that contain their bits and whose multiplexers select them. The
    /// small trace is read through the lens chain for each signal, and the
    /// large one decompressed by the xz lens and laid out by the candump
    /// lens's own read, with its multiplexed message 0x201 read through the
    /// chain from the xz bytes.
    #[test]
    fn can_signals_read_as_cantools_reads_them() {
        let source = corpus().join("kuksa-can-4133db0");
        let oracle = corpus().join("oracle").join("kuksa-can-4133db0");
        for (log, xz) in [("candump.log", false), ("candump-2021-12-08_151848.log.xz", true)] {
            let dump = match std::fs::read_to_string(oracle.join(format!("{log}.tsv"))) {
                Ok(dump) => dump,
                Err(e) => panic!("the CAN oracle for {log} is absent ({e}): run tools/fetch_corpus.py --only kuksa-can, then tools/can_oracle.py"),
            };
            let raw = std::fs::read(source.join(log)).expect("the trace");
            let text = if xz { crate::lens::read(&raw, &crate::lens::parse("xz").expect("parses")).expect("an xz trace").bytes.as_slice().to_vec() } else { raw.clone() };
            let mut payloads = Vec::new();
            let frames = crate::candump::frames(&text, &mut payloads).expect("a candump trace");
            let mut checked = 0usize;
            for message in oracle_messages(&dump) {
                let lens = crate::candump::read(&text, Some(message.id)).expect("the message's frames");
                let slot = match lens.fields.iter().find(|f| f.name == "slot").map(|f| &f.value) {
                    Some(crate::detect::FieldValue::Integer(slot)) => *slot,
                    _ => panic!("a slot field"),
                };
                let lens_bytes = lens.bytes;
                let lengths: Vec<u64> = frames.iter().filter(|f| f.id == message.id).map(|f| f.len as u64 * 8).collect();
                let layout_of = |signal: &OracleSignal| BitLayout {
                    grid: BitGrid { first: signal.first, stride: slot * 8, across: 1, rows: lengths.len() as u64, last: 1, width: signal.width, order: signal.order },
                    signed: signal.signed,
                    origin: 0,
                };
                let value_of = |name: &str, index: u64| {
                    let mux = message.signals.iter().find(|s| s.name == name).expect("a multiplexer is a signal of its message");
                    (mux.first + u64::from(mux.width) <= lengths[index as usize]).then(|| layout_of(mux).value(&lens_bytes, index))
                };
                // A frame whose multiplexer has a value the oracle's
                // selectors leave out is one cantools refuses whole.
                let refused = |index: u64| message.selectors.iter().any(|(mux, ids)| value_of(mux, index).is_some_and(|v| !ids.contains(&v)));
                let through_chain = !xz || message.id == 0x201;
                let chained = |signal: &OracleSignal| {
                    let expr = format!(
                        "{}candump{{id={:#x}}} bits{{width={},{},first={}{}}}",
                        if xz { "xz " } else { "" },
                        message.id,
                        signal.width,
                        if signal.order == BitOrder::High { "high" } else { "low" },
                        signal.first,
                        if signal.signed { ",signed" } else { "" }
                    );
                    crate::lens::read(&raw, &crate::lens::parse(&expr).expect("parses")).expect(&expr)
                };
                for signal in &message.signals {
                    let layout = layout_of(signal);
                    let chain = through_chain.then(|| chained(signal));
                    let atoms = chain.as_ref().map(|reading| reading.atoms().expect("the chain's atoms"));
                    let mut digest = Vec::new();
                    let mut count = 0usize;
                    for index in 0..lengths.len() as u64 {
                        let holds = signal.first + u64::from(signal.width) <= lengths[index as usize];
                        let selected = match &signal.mux {
                            Some((mux, ids)) => value_of(mux, index).is_some_and(|v| ids.contains(&v)),
                            None => true,
                        };
                        if !holds || !selected || refused(index) {
                            continue;
                        }
                        let value = match &atoms {
                            Some(atoms) => atoms.value(index),
                            None => layout.value(&lens_bytes, index),
                        };
                        digest.extend_from_slice(&(index as u32).to_le_bytes());
                        digest.extend_from_slice(&value.to_le_bytes());
                        count += 1;
                    }
                    let sha: String = crate::checksum::sha256(&digest).iter().map(|b| format!("{b:02x}")).collect();
                    assert_eq!((count, sha.as_str()), (signal.values, signal.sha256.as_str()), "{log}: {:#x} {}", message.id, signal.name);
                    checked += 1;
                }
            }
            assert!(checked >= 26, "{log}: {checked} signals checked");
        }
    }

    /// The set bits split at any bit: the count of a span is the join of the
    /// counts of its two parts wherever it is cut, inside a byte or between
    /// bytes, and over whole bytes the count of bits is the count of bytes.
    #[test]
    fn the_ones_split_at_any_bit_and_read_bytes_as_their_bits() {
        let bytes = noise(3 * CHUNK + 77, 3);
        let total = bytes.len() as u64 * 8;
        let points = [0, 1, 3, 7, 8, 9, 63, 64, 65, 1_000, CHUNK_BITS - 1, CHUNK_BITS, CHUNK_BITS + 5, 2 * CHUNK_BITS + 3, total - 9, total - 1, total];
        for order in [BitOrder::High, BitOrder::Low] {
            for &a in &points {
                for &b in points.iter().filter(|&&b| b >= a) {
                    let want: u64 = (a..b).map(|bit| u64::from(bit_at(&bytes, bit, order))).sum();
                    assert_eq!(Ones::of_bits(&bytes, a, b, order).0, want, "{order:?} {a}..{b}");
                    for &c in points.iter().filter(|&&c| c >= b) {
                        let joined = Ones::of_bits(&bytes, a, b, order).join(&Ones::of_bits(&bytes, b, c, order));
                        assert_eq!(Ones::of_bits(&bytes, a, c, order), joined, "{order:?} {a}..{b}..{c}");
                    }
                }
            }
            for x in [0usize, 1, 5, 100, bytes.len()] {
                for y in [x, x + 1, x + 9, bytes.len()].into_iter().filter(|y| (x..=bytes.len()).contains(y)) {
                    assert_eq!(Ones::of(&bytes[x..y]), Ones::of_bits(&bytes, x as u64 * 8, y as u64 * 8, order), "{order:?} bytes {x}..{y}");
                }
            }
        }
        let (x, y, z) = (Ones::of(&bytes[..10]), Ones::of(&bytes[10..900]), Ones::of(&bytes[900..]));
        assert_eq!(Ones::identity().join(&x), x);
        assert_eq!(x.join(&Ones::identity()), x);
        assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)));
    }

    /// The set bits before any bit, and the position of every set bit, read from
    /// the pyramid of the counts, are what a count and a search of the bits
    /// give, in both orders, inside one chunk and across many.
    #[test]
    fn rank_and_select_from_the_pyramid_are_the_bits_own() {
        for len in [0, 100, CHUNK, CHUNK + 1, 5 * CHUNK + 17, 37 * CHUNK + 900] {
            let bytes: Vec<u8> = noise(len, len as u64 + 5).into_iter().map(|byte| if byte < 24 { byte } else { 0 }).collect();
            let pyramid = Pyramid::<Ones>::of(&bytes);
            let total = len as u64 * 8;
            for order in [BitOrder::High, BitOrder::Low] {
                let set: Vec<u64> = (0..total).filter(|&bit| bit_at(&bytes, bit, order) == 1).collect();
                for at in (0..=total).step_by(97).chain([total]) {
                    assert_eq!(ones_before(&pyramid, &bytes, at, order), set.partition_point(|&one| one < at) as u64, "{len}: {order:?} before {at}");
                }
                for n in 0..=set.len() as u64 + 2 {
                    let want = n.checked_sub(1).and_then(|k| set.get(k as usize)).copied();
                    assert_eq!(nth_one(&pyramid, &bytes, n, order), want, "{len}: {order:?} set bit {n}");
                }
            }
        }
    }

    /// A reading of atoms joins at any atom, and a span read from the
    /// pyramid of a grid's chunks reads as its atoms do: each chunk's reading
    /// is of the atoms whose first bit is in it, at widths that divide a byte
    /// and widths that cross bytes, in both orders, over rows padded past
    /// their atoms and a last row cut short.
    #[test]
    fn atom_readings_join_at_any_atom_and_read_from_the_pyramid() {
        let bytes = noise(9 * CHUNK + 300, 7);
        for (width, order) in [(1, BitOrder::Low), (4, BitOrder::High), (12, BitOrder::High), (10, BitOrder::Low), (14, BitOrder::High), (16, BitOrder::High)] {
            let across = 517u64;
            let stride = across * u64::from(width) + 9;
            let rows = (bytes.len() as u64 * 8 - 40) / stride;
            let grid = BitGrid { first: 40, stride, across, rows, last: across - 3, width, order }.within(bytes.len() as u64 * 8).expect("the grid fits its bytes");
            let atoms = grid.atoms();
            let range = |values: &[u16]| AtomRange::of_values(values);
            let mut scratch = Vec::new();
            let whole = grid.fold(&bytes, 0, atoms, &mut scratch, &range);
            let values: Vec<i128> = (0..atoms).map(|i| i128::from(grid.value(&bytes, i))).collect();
            assert_eq!((whole.count, whole.sum), (atoms, values.iter().sum::<i128>()), "{width} bits");
            for mid in [0, 1, across - 1, across, across + 1, atoms / 2, atoms - 1, atoms] {
                let joined = grid.fold(&bytes, 0, mid, &mut scratch, &range).join(&grid.fold(&bytes, mid, atoms, &mut scratch, &range));
                assert_eq!(joined, whole, "{width} bits split at atom {mid}");
            }
            let pyramid = grid.pyramid(&bytes, range);
            assert_eq!(pyramid.chunks(), bytes.len() / CHUNK);
            for k in 0..pyramid.chunks() {
                let (lo, hi) = (grid.first_at_or_after(k as u64 * CHUNK_BITS), grid.first_at_or_after((k as u64 + 1) * CHUNK_BITS));
                assert!(lo == hi || grid.bit_of(lo) / CHUNK_BITS == k as u64, "atom {lo} starts in chunk {k}");
                assert_eq!(pyramid.chunk(k), Some(&grid.fold(&bytes, lo, hi, &mut scratch, &range)), "{width} bits, chunk {k}");
            }
            let edge = |k: u64| grid.first_at_or_after(k * CHUNK_BITS);
            let mut points: Vec<u64> = vec![0, 1, 2, edge(1) - 1, edge(1), edge(1) + 1, edge(2), edge(3) + 2, atoms / 3, atoms / 2, atoms - 1, atoms];
            points.sort_unstable();
            points.dedup();
            for &lo in &points {
                for &hi in points.iter().filter(|&&hi| hi >= lo) {
                    assert_eq!(grid.span(&pyramid, &bytes, lo, hi, range), grid.fold(&bytes, lo, hi, &mut scratch, &range), "{width} bits, atoms {lo}..{hi}");
                }
            }
            if width <= 8 {
                let counts = |values: &[u16]| AtomCounts::of_values(values);
                let all = grid.fold(&bytes, 0, atoms, &mut scratch, &counts);
                assert_eq!(all.0.iter().sum::<u64>(), atoms);
                let kept = grid.pyramid(&bytes, counts);
                assert_eq!(grid.span(&kept, &bytes, 0, atoms, counts), all, "{width}-bit counts");
            }
        }
    }

    #[test]
    fn a_grid_refuses_a_layout_that_runs_past_its_bytes() {
        let base = BitGrid { first: 0, stride: 16, across: 4, rows: 2, last: 4, width: 4, order: BitOrder::High };
        assert_eq!(base.within(32), Ok(base));
        assert!(base.within(31).is_err(), "the last atom ends at bit 32");
        assert!(BitGrid { width: 0, ..base }.within(64).is_err());
        assert!(BitGrid { width: 33, ..base }.within(1 << 20).is_err());
        assert!(BitGrid { stride: 15, ..base }.within(64).is_err(), "a row's atoms reach past the next row");
        assert!(BitGrid { last: 5, ..base }.within(64).is_err());
        assert!(BitGrid { across: 0, ..base }.within(64).is_err());
        let short = BitGrid { rows: 1, last: 3, ..base };
        assert_eq!(short.within(12).map(|grid| grid.atoms()), Ok(3));
        assert_eq!(BitGrid { rows: 0, ..base }.within(0).map(|grid| grid.atoms()), Ok(0));
    }

    /// A DSF file of two channels in blocks of four bytes, forty samples a
    /// channel, the header giving `bits` bits a sample, its data `blocks`.
    fn dsf_file(bits: u32, blocks: &[u8]) -> Vec<u8> {
        let mut file = b"DSD ".to_vec();
        for value in [28u64, 0, 0] {
            file.extend(value.to_le_bytes());
        }
        file.extend(b"fmt ");
        file.extend(52u64.to_le_bytes());
        for value in [1u32, 0, 2, 2, 2_822_400, bits] {
            file.extend(value.to_le_bytes());
        }
        file.extend(40u64.to_le_bytes());
        file.extend(4u32.to_le_bytes());
        file.extend(0u32.to_le_bytes());
        file.extend(b"data");
        file.extend((12u64 + blocks.len() as u64).to_le_bytes());
        file.extend(blocks);
        file
    }

    /// The data of `dsf_file`: four blocks of four bytes.
    fn dsf_blocks() -> Vec<u8> {
        (0..16u8).map(|k| k.wrapping_mul(37) ^ 0x5A).collect()
    }

    /// A DSF file of two channels in blocks of four bytes, forty samples a
    /// channel: each channel's grid reads its own blocks, the second cut to
    /// eight samples, each byte's bits low bit first.
    #[test]
    fn a_dsf_files_channels_are_its_blocks_of_bits() {
        let blocks = dsf_blocks();
        let file = dsf_file(1, &blocks);
        let grids = dsf_channels(&file).expect("the file reads");
        assert_eq!(grids.len(), 2);
        for (c, grid) in grids.iter().enumerate() {
            assert_eq!(grid.atoms(), 40);
            let own: Vec<u8> = blocks[c * 4..c * 4 + 4].iter().chain(&blocks[8 + c * 4..9 + c * 4]).copied().collect();
            let want: Vec<u32> = own.iter().flat_map(|&byte| (0..8).map(move |k| u32::from((byte >> k) & 1))).collect();
            let got: Vec<u32> = (0..40).map(|i| grid.value(&file, i)).collect();
            assert_eq!(got, want, "channel {c}");
        }
        assert!(dsf_channels(b"RIFF....").is_err());
        let mut wrong = file.clone();
        wrong[44] = 1;
        assert!(dsf_channels(&wrong).expect_err("a format other than plain DSD").contains("format 1"));
        assert!(dsf_channels(&file[..70]).is_err(), "an fmt chunk cut short");
    }

    /// Through the dsf lens a channel's samples are a bit each in the order
    /// the header gives: a byte's lowest bit first where it writes 1 bit a
    /// sample, its highest first where it writes 8.
    #[test]
    fn the_dsf_lens_reads_a_channel_in_the_order_its_header_gives() {
        let blocks = dsf_blocks();
        let own: Vec<u8> = blocks[4..8].iter().chain(&blocks[12..13]).copied().collect();
        let expr = crate::lens::parse("dsf bits{channel=1}").expect("parses");
        for (bits, order) in [(1u32, BitOrder::Low), (8, BitOrder::High)] {
            let reading = crate::lens::read(&dsf_file(bits, &blocks), &expr).expect("reads");
            let atoms = reading.atoms().expect("the bits cut keeps its atoms");
            let grid = atoms.layout().expect("the bits cut's layout").grid;
            assert_eq!((grid.width, grid.order, atoms.len()), (1, order, 40), "{bits} bits a sample in the header");
            let want: Vec<u32> = own.iter().flat_map(|&byte| (0..8).map(move |k| bit_at(&[byte], k, order))).collect();
            let got: Vec<u32> = (0..40).map(|i| grid.value(&reading.bytes, i)).collect();
            assert_eq!(got, want, "{bits} bits a sample in the header");
        }
    }

    /// The rows of one grid of a dump: each row's count of values and the
    /// MD5 of its values.
    struct Dumped {
        rows: Vec<(u64, String)>,
    }

    /// A dump: the file it is of, the directory of a TIFF, the format, the
    /// grids, or the refusal of the reader that made it.
    struct Dump {
        path: String,
        page: usize,
        format: String,
        grids: Vec<Dumped>,
        refusal: Option<String>,
    }

    fn read_dump(text: &str) -> Dump {
        let mut dump = Dump { path: String::new(), page: 0, format: String::new(), grids: Vec::new(), refusal: None };
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.first().copied() {
                Some("file") => {
                    let (path, page) = match fields[1].rsplit_once('#') {
                        Some((path, page)) => (path, page.parse().expect("a directory number")),
                        None => (fields[1], 0),
                    };
                    dump.path = path.to_string();
                    dump.page = page;
                    dump.format = fields[2].trim_start_matches("format=").to_string();
                }
                Some("grid") => dump.grids.push(Dumped { rows: Vec::new() }),
                Some("row") => dump.grids.last_mut().expect("a row follows its grid").rows.push((fields[1].parse().expect("a count"), fields[2].to_string())),
                Some("error") => dump.refusal = Some(fields[1..].join("\t")),
                _another_line => {}
            }
        }
        dump
    }

    /// The MD5 of `values` as 32-bit little-endian words, in hex.
    fn md5_of(values: &[u32]) -> String {
        let bytes: Vec<u8> = values.iter().flat_map(|value| value.to_le_bytes()).collect();
        crate::checksum::md5(&bytes).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The values of one row of `grid`, the values of more than sixteen
    /// bits each read alone.
    fn row_values(grid: &BitGrid, bytes: &[u8], row: u64) -> Vec<u32> {
        let len = grid.row_len(row);
        if grid.width > 16 {
            return (0..len).map(|k| grid.value(bytes, row * grid.across + k)).collect();
        }
        let mut values = vec![0u16; len as usize];
        grid.row_into(bytes, row, 0, &mut values);
        values.into_iter().map(u32::from).collect()
    }

    /// What the bit cut reads of `file`, grid by grid, row by row, through
    /// the crate's own decoders: a PNG's samples at their depth, every pass
    /// placed in image order; a TIFF directory's samples as stored, a plane
    /// a grid; a DSF file's channels.
    fn rows_of(format: &str, file: &[u8], page: usize) -> Result<Vec<Vec<Vec<u32>>>, String> {
        match format {
            "png" => {
                let crate::png::PackedRows { header, passes, .. } = crate::png::packed_rows(file).map_err(|e| e.to_string())?;
                let channels = header.channels();
                let (width, height) = (header.width as usize, header.height as usize);
                let mut image = vec![vec![0u32; width * channels]; height];
                for (pass, rows) in &passes {
                    let grid = png_grid(&header, pass, rows)?;
                    for r in 0..pass.height {
                        let values = row_values(&grid, rows, r as u64);
                        let y = pass.y0 + r * pass.dy;
                        for xi in 0..pass.width {
                            let x = pass.x0 + xi * pass.dx;
                            image[y][x * channels..(x + 1) * channels].copy_from_slice(&values[xi * channels..(xi + 1) * channels]);
                        }
                    }
                }
                Ok(vec![image])
            }
            "tiff" => {
                let member;
                let file = if page == 0 {
                    file
                } else {
                    let opened = crate::tiff::directories(file)?;
                    member = opened.members.get(page).ok_or_else(|| format!("no directory {page}"))?.bytes.clone();
                    &member[..]
                };
                let packed = crate::tiff::packed(file).map_err(|e| e.to_string())?;
                let (planes, samples) = if packed.planar { (packed.spp, 1) } else { (1, packed.spp) };
                let mut image = vec![vec![vec![0u32; packed.width * samples]; packed.height]; planes];
                for seg in &packed.segments {
                    let grid = tiff_grid(&packed, seg)?;
                    let shown = seg.width.min(packed.width - seg.x) * samples;
                    for r in 0..seg.height {
                        let y = seg.y + r;
                        if y >= packed.height {
                            break;
                        }
                        let values = row_values(&grid, &seg.bytes, r as u64);
                        image[seg.plane][y][seg.x * samples..seg.x * samples + shown].copy_from_slice(&values[..shown]);
                    }
                }
                Ok(image)
            }
            "dsf" => {
                let grids = dsf_channels(file)?;
                Ok(grids.iter().map(|grid| (0..grid.rows).map(|row| row_values(grid, file, row)).collect()).collect())
            }
            other => Err(format!("no reading of {other}")),
        }
    }

    /// Every value the bit cut reads of each file the dumps name equals the
    /// value an oracle decoder reads, row by row: Pillow's for PNGs at 1, 2
    /// and 4 bits, tifffile's for TIFFs at every depth, PyAV's for the DSF.
    /// Where the oracle refuses a file, the bit cut refuses it too.
    #[test]
    #[ignore = "a check of every value against the dumps in the folder TREX_BITS_ORACLE names"]
    fn atoms_match_the_oracle_dumps() {
        let folder = std::env::var("TREX_BITS_ORACLE").expect("TREX_BITS_ORACLE names the folder of dumps");
        let mut dumps: Vec<std::path::PathBuf> = std::fs::read_dir(&folder)
            .expect("the folder reads")
            .map(|entry| entry.expect("an entry of the folder").path())
            .filter(|path| path.to_string_lossy().ends_with(".bits.dump"))
            .collect();
        dumps.sort();
        assert!(!dumps.is_empty(), "no dumps in {folder}");
        let (mut files, mut rows, mut atoms) = (0usize, 0usize, 0u64);
        let (mut failures, mut refused) = (Vec::new(), Vec::new());
        for path in &dumps {
            let dump = read_dump(&std::fs::read_to_string(path).expect("the dump reads"));
            let file = std::fs::read(&dump.path).expect("the dumped file reads");
            match (&dump.refusal, rows_of(&dump.format, &file, dump.page)) {
                (Some(theirs), Err(ours)) => refused.push(format!("{}: the oracle: {theirs}; the bit cut: {ours}", dump.path)),
                (Some(theirs), Ok(_grids)) => failures.push(format!("{}: the oracle refuses it ({theirs}) and the bit cut reads it", dump.path)),
                (None, Err(ours)) => failures.push(format!("{}: the bit cut refuses it: {ours}", dump.path)),
                (None, Ok(grids)) => {
                    if grids.len() != dump.grids.len() {
                        failures.push(format!("{}: {} grids where the oracle has {}", dump.path, grids.len(), dump.grids.len()));
                        continue;
                    }
                    for (k, (ours, theirs)) in grids.iter().zip(&dump.grids).enumerate() {
                        if ours.len() != theirs.rows.len() {
                            failures.push(format!("{}: grid {k} has {} rows where the oracle has {}", dump.path, ours.len(), theirs.rows.len()));
                            continue;
                        }
                        for (y, (row, (count, md5))) in ours.iter().zip(&theirs.rows).enumerate() {
                            rows += 1;
                            atoms += row.len() as u64;
                            let mine = md5_of(row);
                            if row.len() as u64 != *count || mine != *md5 {
                                failures.push(format!("{}: grid {k} row {y}: {} values hashing to {mine} where the oracle has {count} hashing to {md5}", dump.path, row.len()));
                            }
                        }
                    }
                    files += 1;
                }
            }
        }
        println!("checked\t{files} files\t{rows} rows\t{atoms} atoms\t{} refused by both", refused.len());
        for line in &refused {
            println!("refused\t{line}");
        }
        assert!(failures.is_empty(), "{} disagreements over {} dumps, the first:\n{}", failures.len(), dumps.len(), failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
    }

    /// The directory the corpus source `source` is fetched into, as
    /// tools/corpus.tsv names it in its `#dir` lines.
    fn source_dir(source: &str) -> std::path::PathBuf {
        let dir = include_str!("../tools/corpus.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("#dir\t"))
            .find_map(|rest| rest.split_once('\t').filter(|(name, _)| *name == source).map(|(_, dir)| dir))
            .expect("the manifest names the source's directory");
        corpus().join(dir)
    }

    /// The stored values the pixels cut reads of `file` through the lens
    /// expression `lens`, grid by grid as tools/bits_oracle.py dumps them:
    /// each plane of a planar image a grid of its own, a pixel's channels
    /// side by side in one grid otherwise; `None` where the lens hands over
    /// the image's colors rather than its stored rows, which it names with
    /// no `row_bytes` field.
    fn stored_grids(file: &[u8], lens: &str) -> Result<Option<Vec<Vec<Vec<u32>>>>, String> {
        let reading = crate::lens::read(file, &crate::lens::parse(lens).expect("parses")).map_err(|e| e.to_string())?;
        if !reading.fields.iter().any(|f| f.name == "row_bytes") {
            return Ok(None);
        }
        let Some(Of::Pixels(layout)) = reading.atoms().map(|atoms| atoms.of()) else {
            return Err(format!("{lens} reads no image's atoms"));
        };
        let planes = match layout.packed.and_then(|p| p.plane) {
            Some(_) => layout.form.channels(),
            None => 1,
        };
        let bytes = reading.bytes.as_slice();
        let grids = (0..planes)
            .map(|c| {
                let grid = layout.values(c).expect("the pixels cut keeps the packed layout");
                (0..grid.rows).map(|row| row_values(&grid, bytes, row)).collect()
            })
            .collect();
        Ok(Some(grids))
    }

    /// Every stored value the png and tiff lenses hand the pixels cut, of
    /// each corpus image tools/bits_oracle.py dumps, equals the value the
    /// oracle decoder reads, row by row: Pillow's for the PngSuite's images
    /// of 1, 2 and 4 bits, tifffile's for libtiff's depth series and its
    /// 1-bit images, a planar image plane by plane. Where the oracle refuses
    /// a file the lens refuses it too, both refusals printed. The images a
    /// lens still reads as their colors are named separately, and the count
    /// checked stays what it was measured to be.
    #[test]
    fn stored_pixels_match_the_oracle_dumps() {
        let folder = corpus().join("oracle").join("bits");
        let mut dumps: Vec<std::path::PathBuf> = match std::fs::read_dir(&folder) {
            Ok(entries) => entries.map(|entry| entry.expect("an entry of the folder").path()).filter(|path| path.extension().is_some_and(|e| e == "dump")).collect(),
            Err(e) => panic!("{}: {e}; run tools/fetch_corpus.py, then tools/bits_oracle.py", folder.display()),
        };
        dumps.sort();
        let (pngs, pics) = (source_dir("pngsuite"), source_dir("libtiff"));
        let (mut checked, mut rows, mut values) = (0usize, 0usize, 0u64);
        let (mut refused, mut colors, mut failures) = (Vec::new(), Vec::new(), Vec::new());
        for path in &dumps {
            let dump = read_dump(&std::fs::read_to_string(path).expect("the dump reads"));
            let (source, lens) = match dump.format.as_str() {
                "png" => (pngs.join(&dump.path), "png pixels"),
                "tiff" if pics.join("depth").join(&dump.path).is_file() => (pics.join("depth").join(&dump.path), "tiff pixels"),
                "tiff" => (pics.join(&dump.path), "tiff pixels"),
                // A DSF file's channels are samples, which the samples cut
                // reads.
                _samples => continue,
            };
            let whole = std::fs::read(&source).unwrap_or_else(|e| panic!("{}: {e}", source.display()));
            let file = match dump.page {
                0 => whole,
                page => crate::tiff::directories(&whole).expect("a TIFF's directories").members.swap_remove(page).bytes.to_vec(),
            };
            match (&dump.refusal, stored_grids(&file, lens)) {
                (Some(theirs), Err(ours)) => refused.push(format!("{}: the oracle: {theirs}; the {lens} lens: {ours}", dump.path)),
                (Some(theirs), Ok(_)) => failures.push(format!("{}: the oracle refuses it ({theirs}) and the {lens} lens reads it", dump.path)),
                (None, Err(ours)) => failures.push(format!("{}: the {lens} lens refuses it: {ours}", dump.path)),
                (None, Ok(None)) => colors.push(dump.path.clone()),
                (None, Ok(Some(grids))) => {
                    if grids.len() != dump.grids.len() {
                        failures.push(format!("{}: {} grids where the oracle has {}", dump.path, grids.len(), dump.grids.len()));
                        continue;
                    }
                    for (k, (ours, theirs)) in grids.iter().zip(&dump.grids).enumerate() {
                        if ours.len() != theirs.rows.len() {
                            failures.push(format!("{}: grid {k} has {} rows where the oracle has {}", dump.path, ours.len(), theirs.rows.len()));
                            continue;
                        }
                        for (y, (row, (count, md5))) in ours.iter().zip(&theirs.rows).enumerate() {
                            rows += 1;
                            values += row.len() as u64;
                            let mine = md5_of(row);
                            if row.len() as u64 != *count || mine != *md5 {
                                failures.push(format!("{}: grid {k} row {y}: {} values hashing to {mine} where the oracle has {count} hashing to {md5}", dump.path, row.len()));
                            }
                        }
                    }
                    checked += 1;
                }
            }
        }
        println!("checked\t{checked} images\t{rows} rows\t{values} values\t{} refused by both\t{} read as colors: {}", refused.len(), colors.len(), colors.join(" "));
        for line in &refused {
            println!("refused\t{line}");
        }
        assert!(failures.is_empty(), "{} disagreements, the first:\n{}", failures.len(), failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
        assert_eq!((checked, refused.len()), (CHECKED_IMAGES, 8), "the images whose stored values the oracle checks, and the ones both refuse");
    }

    /// Every DSD sample the dsf lens hands the bits cut, a channel at a time
    /// through `dsf bits{channel=N}`, equals PyAV's reading of the corpus
    /// fixture's channels, a block of 4096 bytes a row.
    #[test]
    fn dsd_samples_match_the_oracle_dump() {
        let path = corpus().join("oracle").join("bits").join("fixture.dsf.0.dump");
        let dump = match std::fs::read_to_string(&path) {
            Ok(text) => read_dump(&text),
            Err(e) => panic!("{}: {e}; run tools/fetch_corpus.py, then tools/bits_oracle.py", path.display()),
        };
        let source = source_dir("file-type").join("fixture").join("fixture.dsf");
        let file = std::fs::read(&source).unwrap_or_else(|e| panic!("{}: {e}", source.display()));
        assert_eq!(dump.grids.len(), 2, "the fixture's two channels");
        for (c, theirs) in dump.grids.iter().enumerate() {
            let expr = format!("dsf bits{{channel={c}}}");
            let reading = crate::lens::read(&file, &crate::lens::parse(&expr).expect("parses")).expect(&expr);
            let grid = reading.atoms().and_then(|atoms| atoms.layout()).expect("the bits cut's layout").grid;
            let rows: Vec<Vec<u32>> = (0..grid.rows).map(|row| row_values(&grid, &reading.bytes, row)).collect();
            assert_eq!(rows.len(), theirs.rows.len(), "channel {c}'s blocks");
            for (y, (row, (count, md5))) in rows.iter().zip(&theirs.rows).enumerate() {
                assert_eq!((row.len() as u64, md5_of(row)), (*count, md5.clone()), "channel {c} block {y}");
            }
        }
        let past = crate::lens::read(&file, &crate::lens::parse("dsf bits{channel=2}").expect("parses")).expect_err("no third channel");
        assert!(past.to_string().contains("channels 0 to 1"), "{past}");
    }

    /// How many of the oracle's images the lenses hand over as stored rows:
    /// every one but a gray image a tRNS chunk makes transparent.
    const CHECKED_IMAGES: usize = 108;

    /// The files under `dir` whose extension is one of `extensions`, every
    /// folder beneath it walked, in order.
    fn files_under(dir: &std::path::Path, extensions: &[&str]) -> Vec<std::path::PathBuf> {
        let mut found = Vec::new();
        let mut folders = vec![dir.to_path_buf()];
        while let Some(folder) = folders.pop() {
            let entries = std::fs::read_dir(&folder).unwrap_or_else(|e| panic!("{}: {e}; run tools/fetch_corpus.py", folder.display()));
            for entry in entries {
                let path = entry.expect("an entry of the folder").path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x))) {
                    found.push(path);
                }
            }
        }
        found.sort();
        found
    }

    /// A palette entry's channels as a view keeps them: a byte each, or two
    /// little-endian where `wide`.
    fn entry_bytes(channels: &[u32], wide: bool) -> Vec<u8> {
        channels.iter().flat_map(|&c| if wide { (c as u16).to_le_bytes().to_vec() } else { vec![c as u8] }).collect()
    }

    /// A palette image's view takes each pixel's color from a table read
    /// once a palette: every entry of the table has what `Palette::color`
    /// reads from it, and every pixel of the view has the color
    /// `Palette::color` reads for its index, over every palette image of the
    /// PngSuite, libtiff's pictures, giflib's images and the other PNGs,
    /// TIFFs, GIFs and BMPs of the file-type, libjpeg-turbo and small
    /// sources. Those sources' BMPs have no palette, so the count it asserts
    /// is of the PNG, TIFF and GIF palette images.
    #[test]
    fn a_palette_views_colors_are_the_ones_palette_color_reads() {
        let mut files = Vec::new();
        for source in ["pngsuite", "libtiff", "giflib", "file-type", "libjpeg-turbo", "small"] {
            files.extend(files_under(&source_dir(source), &["png", "tif", "tiff", "gif", "bmp"]));
        }
        let lenses = ["png pixels", "tiff pixels", "gif pixels", "bmp pixels"];
        let mut palettes: std::collections::BTreeMap<&str, usize> = lenses.iter().map(|&lens| (lens, 0)).collect();
        let (mut entries, mut pixels) = (0u64, 0u64);
        let (mut unread, mut refused, mut failures) = (Vec::new(), Vec::new(), Vec::new());
        for path in &files {
            let lens = match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
                Some("png") => lenses[0],
                Some("tif" | "tiff") => lenses[1],
                Some("gif") => lenses[2],
                _bmp => lenses[3],
            };
            let file = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let reading = match crate::lens::read(&file, &crate::lens::parse(lens).expect("parses")) {
                Ok(reading) => reading,
                Err(why) => {
                    unread.push(format!("{}: {why}", path.display()));
                    continue;
                }
            };
            let Some(Layout::Pixels(layout)) = reading.layout else { continue };
            let Some(palette) = layout.palette else { continue };
            let colors = palette.form(&reading.bytes);
            let (each, channels) = (colors.bytes(), colors.channels() as usize);
            let color = |index: u32| palette.color(&reading.bytes, index).map(|rgba| entry_bytes(&rgba[..channels], palette.wide));
            let table = palette.table(&reading.bytes, colors);
            for index in 0..palette.entries {
                entries += 1;
                let held = table.get(index as usize * each..(index as usize + 1) * each);
                if held != color(index).as_deref() {
                    failures.push(format!("{}: entry {index} of the table has {held:?} where Palette::color reads {:?}", path.display(), color(index)));
                }
            }
            let atoms = reading.atoms().expect("the pixels cut keeps its atoms");
            let view = match atoms.whole() {
                Ok(view) => view,
                Err(why) if why.contains("past the palette's") => {
                    refused.push(format!("{}: {why}", path.display()));
                    continue;
                }
                Err(why) => {
                    failures.push(format!("{}: no view: {why}", path.display()));
                    continue;
                }
            };
            let Some(Layout::Pixels(shown)) = view.layout else {
                failures.push(format!("{}: the view keeps no pixel layout", path.display()));
                continue;
            };
            let Some(indexes) = shown.indexes else {
                failures.push(format!("{}: the view keeps no indexes", path.display()));
                continue;
            };
            let start = indexes.at as usize;
            for k in 0..atoms.len() as usize {
                let index = if indexes.wide { u32::from(u16::from_le_bytes([view.bytes[start + 2 * k], view.bytes[start + 2 * k + 1]])) } else { u32::from(view.bytes[start + k]) };
                pixels += 1;
                let held = &view.bytes[k * each..(k + 1) * each];
                if color(index).as_deref() != Some(held) {
                    failures.push(format!("{}: pixel {k} of index {index} has {held:?} where Palette::color reads {:?}", path.display(), color(index)));
                    break;
                }
            }
            *palettes.get_mut(lens).expect("one of the four lenses") += 1;
        }
        println!("palettes\t{palettes:?}\t{entries} entries\t{pixels} pixels\t{} unread\t{} with an index past the palette", unread.len(), refused.len());
        for line in &refused {
            println!("refused\t{line}");
        }
        assert!(failures.is_empty(), "{} disagreements, the first:\n{}", failures.len(), failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
        assert!(palettes["png pixels"] >= 40 && palettes["tiff pixels"] >= 1 && palettes["gif pixels"] >= 1, "the palette images each lens read: {palettes:?}");
    }

    /// A timed arm: its label, and what it runs, which hands back a number
    /// its work made.
    type Arm<'a> = (&'static str, Box<dyn Fn() -> u64 + 'a>);

    /// The sum of the values of every atom of `grids`, each grid over its
    /// bytes, read the way `kernel` reads, a row at a time into one buffer.
    fn summed(grids: &[(BitGrid, &[u8])], kernel: Kernel) -> u64 {
        let mut values = Vec::new();
        let mut sum = 0u64;
        for (grid, bytes) in grids {
            for row in 0..grid.rows {
                values.clear();
                values.resize(grid.row_len(row) as usize, 0u16);
                grid.row_with(kernel, bytes, row, 0, &mut values);
                sum += values.iter().map(|&value| u64::from(value)).sum::<u64>();
            }
        }
        sum
    }

    /// The atoms of `grids` read the way `kernel` reads, a row at a time into
    /// one buffer, with no work done on the values: what the kernel alone
    /// takes. Hands back each row's first and last values folded together.
    fn unpacked(grids: &[(BitGrid, &[u8])], kernel: Kernel) -> u64 {
        let widest = grids.iter().map(|(grid, _bytes)| grid.across as usize).max().expect("a grid");
        let mut values = vec![0u16; widest];
        let mut seen = 0u64;
        for (grid, bytes) in grids {
            for row in 0..grid.rows {
                let row_values = &mut values[..grid.row_len(row) as usize];
                grid.row_with(kernel, bytes, row, 0, row_values);
                seen ^= u64::from(row_values[0]) ^ (u64::from(row_values[row_values.len() - 1]) << 16);
            }
        }
        seen
    }

    /// Each row's values as `read` gives them a value at a time, a row at a
    /// time into one buffer, folded as `unpacked` folds them: the decoders'
    /// own readers, timed on the same terms as the kernels.
    fn a_value_at_a_time(rows: &[(&[u8], usize)], read: impl Fn(&[u8], usize) -> u16) -> u64 {
        let widest = rows.iter().map(|&(_row, count)| count).max().expect("a row");
        let mut values = vec![0u16; widest];
        let mut seen = 0u64;
        for &(row, count) in rows {
            for (k, slot) in values[..count].iter_mut().enumerate() {
                *slot = read(row, k);
            }
            seen ^= u64::from(values[0]) ^ (u64::from(values[count - 1]) << 16);
        }
        seen
    }

    /// A 16-byte token for each atom of `grids`, as a cut that keeps one a
    /// token writes them: how many.
    fn tokens_for(grids: &[(BitGrid, &[u8])]) -> u64 {
        let kind = crate::token::TokenKind::Pixel(crate::pixels::PixelForm::new(1, 16, true).expect("a 16-bit gray form"));
        let count: u64 = grids.iter().map(|(grid, _bytes)| grid.atoms()).sum();
        let mut tokens = Vec::with_capacity(count as usize);
        for (grid, _bytes) in grids {
            let width = u64::from(grid.width);
            for index in 0..grid.atoms() {
                let bit = grid.bit_of(index);
                tokens.push(crate::token::Token::new(kind, (bit >> 3) as usize, ((bit + width + 7) >> 3) as usize));
            }
        }
        std::hint::black_box(&tokens);
        tokens.len() as u64
    }

    /// The grid of one pass of a PNG's packed rows: its pixels' samples, high
    /// bit first, each row starting at a byte.
    fn png_grid(header: &crate::png::Header, pass: &crate::png::Pass, rows: &[u8]) -> Result<BitGrid, String> {
        let across = (pass.width * header.channels()) as u64;
        let stride = header.row_bytes(pass.width) as u64 * 8;
        BitGrid { first: 0, stride, across, rows: pass.height as u64, last: across, width: u32::from(header.depth), order: BitOrder::High }.within(rows.len() as u64 * 8)
    }

    /// The grid of one strip or tile of a packed TIFF: its samples, each row
    /// starting at a byte. Samples of whole bytes are words in the file's
    /// byte order; narrower ones are one stream of bits, high bit first.
    fn tiff_grid(packed: &crate::tiff::Packed, seg: &crate::tiff::PackedSegment) -> Result<BitGrid, String> {
        let samples = if packed.planar { 1 } else { packed.spp };
        let across = (seg.width * samples) as u64;
        let stride = ((seg.width * samples * packed.bps).div_ceil(8) * 8) as u64;
        let order = if packed.bps.is_multiple_of(8) && packed.little { BitOrder::Low } else { BitOrder::High };
        BitGrid { first: 0, stride, across, rows: seg.height as u64, last: across, width: packed.bps as u32, order }.within(seg.bytes.len() as u64 * 8)
    }

    /// The sum of every sample of the PNG `file`, its rows inflated and
    /// unfiltered and its atoms read the way `kernel` reads.
    fn png_summed(file: &[u8], kernel: Kernel) -> u64 {
        let crate::png::PackedRows { header, passes, .. } = crate::png::packed_rows(file).expect("the rows read");
        let grids: Vec<(BitGrid, &[u8])> = passes.iter().map(|(pass, rows)| (png_grid(&header, pass, rows).expect("a pass's grid"), &rows[..])).collect();
        summed(&grids, kernel)
    }

    /// The sum of every sample of the TIFF `file`, its strips read and their
    /// atoms read the way `kernel` reads.
    fn tiff_summed(file: &[u8], kernel: Kernel) -> u64 {
        let packed = crate::tiff::packed(file).expect("the strips read");
        let grids: Vec<(BitGrid, &[u8])> = packed.segments.iter().map(|seg| (tiff_grid(&packed, seg).expect("a strip's grid"), &seg.bytes[..])).collect();
        summed(&grids, kernel)
    }

    /// The arms over a TIFF fixture: the decode that widens every sample, its
    /// strips alone, its reader of a sample at a time, the bit cut's ways of
    /// reading the atoms, the atom ranges kept per chunk, a token for each
    /// atom, and the decode with the pixels cut after it.
    fn tiff_arms(file: &[u8]) -> Vec<Arm<'_>> {
        let packed = crate::tiff::packed(file).expect("the fixture's strips read");
        let (bps, little, samples) = (packed.bps, packed.little, if packed.planar { 1 } else { packed.spp });
        assert!((1..=16).contains(&bps), "the arms read atoms of up to 16 bits");
        let want = tiff_summed(file, Kernel::Each);
        let mut arms: Vec<Arm<'_>> = vec![
            ("tiff decode, every sample widened", Box::new(move || crate::tiff::decode(file).expect("the fixture decodes").pixels.len() as u64)),
            ("the strips alone", Box::new(move || crate::tiff::packed(file).expect("the strips read").segments.len() as u64)),
            (
                "sample_at, a sample at a time",
                Box::new(move || {
                    let packed = crate::tiff::packed(file).expect("the strips read");
                    let mut sum = 0u64;
                    for seg in &packed.segments {
                        let row_bytes = (seg.width * samples * bps).div_ceil(8);
                        for row in seg.bytes.chunks_exact(row_bytes) {
                            for k in 0..seg.width * samples {
                                sum += crate::tiff::sample_at(row, k, bps, little);
                            }
                        }
                    }
                    sum
                }),
            ),
            ("bit cut, each atom from its eight bytes", Box::new(move || tiff_summed(file, Kernel::Each))),
        ];
        let ways = [
            (Kernel::Bytes, "bit cut, whole bytes into their atoms", 8 % bps == 0),
            (Kernel::Groups, "bit cut, runs of whole bytes into their atoms", group_fits(bps as u32)),
            (Kernel::Registers, "bit cut, eight atoms a step on registers", (9..=16).contains(&bps) && crate::cut_simd::atoms_on_registers()),
        ];
        for (kernel, label, fits) in ways {
            if fits {
                assert_eq!(tiff_summed(file, kernel), want, "{label} reads as each atom does");
                arms.push((label, Box::new(move || tiff_summed(file, kernel))));
            }
        }
        // The readers over strips read once, outside the timing, each row into
        // one buffer: what each reader alone takes.
        let strips = std::rc::Rc::new(packed);
        let today = std::rc::Rc::clone(&strips);
        arms.push((
            "sample_at alone, a sample at a time",
            Box::new(move || {
                let rows: Vec<(&[u8], usize)> = today
                    .segments
                    .iter()
                    .flat_map(|seg| seg.bytes.chunks_exact((seg.width * samples * bps).div_ceil(8)).map(move |row| (row, seg.width * samples)))
                    .collect();
                a_value_at_a_time(&rows, |row, k| crate::tiff::sample_at(row, k, bps, little) as u16)
            }),
        ));
        let alone = [
            (Kernel::Each, "kernel alone, each atom from its eight bytes", true),
            (Kernel::Bytes, "kernel alone, whole bytes into their atoms", 8 % bps == 0),
            (Kernel::Groups, "kernel alone, runs of whole bytes into their atoms", group_fits(bps as u32)),
            (Kernel::Registers, "kernel alone, eight atoms a step on registers", (9..=16).contains(&bps) && crate::cut_simd::atoms_on_registers()),
        ];
        for (kernel, label, fits) in alone {
            if fits {
                let strips = std::rc::Rc::clone(&strips);
                arms.push((
                    label,
                    Box::new(move || {
                        let grids: Vec<(BitGrid, &[u8])> = strips.segments.iter().map(|seg| (tiff_grid(&strips, seg).expect("a strip's grid"), &seg.bytes[..])).collect();
                        unpacked(&grids, kernel)
                    }),
                ));
            }
        }
        arms.push((
            "bit cut, atom ranges kept per chunk across the cores",
            Box::new(move || {
                let packed = crate::tiff::packed(file).expect("the strips read");
                packed.segments.iter().map(|seg| tiff_grid(&packed, seg).expect("a strip's grid").pyramid(&seg.bytes, AtomRange::of_values).chunks() as u64).sum()
            }),
        ));
        if bps == 1 {
            arms.push((
                "bit cut, set bits kept per chunk across the cores",
                Box::new(move || {
                    let packed = crate::tiff::packed(file).expect("the strips read");
                    packed.segments.iter().map(|seg| Pyramid::<Ones>::of(&seg.bytes).prefix(usize::MAX).0).sum()
                }),
            ));
        }
        arms.push((
            "a 16-byte token for each atom",
            Box::new(move || {
                let packed = crate::tiff::packed(file).expect("the strips read");
                let grids: Vec<(BitGrid, &[u8])> = packed.segments.iter().map(|seg| (tiff_grid(&packed, seg).expect("a strip's grid"), &seg.bytes[..])).collect();
                tokens_for(&grids)
            }),
        ));
        arms.push((
            "tiff decode then the pixels cut",
            Box::new(move || {
                let image = crate::tiff::decode(file).expect("the fixture decodes");
                let form = crate::pixels::PixelForm::new(u32::from(image.channels), u32::from(image.bits), true).expect("a pixel form");
                let layout = crate::pixels::PixelLayout::of(form, std::num::NonZeroU32::new(image.width).expect("a width"), image.height);
                crate::pixels::cut_with(&image.pixels, layout, &Placement::Measured).expect("the pixels cut").flat_tokens().len() as u64
            }),
        ));
        arms.extend(lens_arms(file, "tiff", |file| {
            let image = crate::tiff::decode(file).expect("the fixture decodes");
            (image.pixels, u32::from(image.channels), u32::from(image.bits), image.width, image.height)
        }));
        arms
    }

    /// A scan that reads every sample of a stream once: its loud samples.
    const EVERY_SAMPLE: &str = r"\{sample}{abs>-12dB}";

    /// The arms that read a sound end to end through `lens`: the lens and
    /// the samples cut, which keeps no token, and that with a scan of every
    /// sample after it, beside the lens's bytes cut one token a sample at
    /// read time and that scan over the tokens.
    fn samples_arms<'a>(file: &'a [u8], lens: &'static str) -> Vec<Arm<'a>> {
        let expr = crate::lens::parse(&format!("{lens} samples")).expect("parses");
        let crate::lens::Op::Unwrap(unwrap) = crate::lens::lens(lens).expect("a shipped lens").op else {
            panic!("{lens} is an unwrap lens");
        };
        let pattern = crate::parse(EVERY_SAMPLE).expect("parses");
        let (stored, scanned, tokens) = (expr.clone(), expr, pattern.clone());
        vec![
            ("the lens and the samples cut, no tokens", Box::new(move || crate::lens::read(file, &stored).expect("reads").atoms().expect("the samples cut keeps its atoms").len())),
            (
                "the lens, the samples cut, then a scan of every sample",
                Box::new(move || {
                    let reading = crate::lens::read(file, &scanned).expect("reads");
                    crate::engine::scan_reading(&pattern, &reading).expect("scans").len() as u64
                }),
            ),
            (
                "the lens, a token a sample, then a scan of every sample",
                Box::new(move || {
                    let unwrapped = unwrap(file).expect("unwraps");
                    let layout = crate::samples::SampleLayout::from_fields(&unwrapped.fields).expect("reads").expect("a layout");
                    let cutting = crate::samples::cut_with(&unwrapped.bytes, layout, &Placement::Measured).expect("the samples cut");
                    let reading = Reading::view(unwrapped.bytes, cutting, vec!["samples"]);
                    crate::engine::scan_reading(&tokens, &reading).expect("scans").len() as u64
                }),
            ),
        ]
    }

    /// A scan that reads every DSD sample of a channel once: the first of
    /// each block.
    const EVERY_DSD_SAMPLE: &str = r"\{atom}{x=0}";

    /// The arms over a DSF fixture, every channel read in turn: the dsf lens
    /// and the bits cut of a channel, which keeps no token, and that with a
    /// scan of every sample after it, beside the bits cut over the file with
    /// each channel's grid written out in its body and a 16-byte token for
    /// each sample.
    fn dsf_arms(file: &[u8]) -> Vec<Arm<'_>> {
        let grids = dsf_channels(file).expect("the fixture reads");
        let lensed: Vec<crate::lens::Expr> = (0..grids.len()).map(|c| crate::lens::parse(&format!("dsf bits{{channel={c}}}")).expect("parses")).collect();
        let written: Vec<crate::lens::Expr> = grids
            .iter()
            .map(|g| {
                let order = if g.order == BitOrder::High { "high" } else { "low" };
                crate::lens::parse(&format!("bits{{width=1,{order},first={},stride={},across={},rows={},last={}}}", g.first, g.stride, g.across, g.rows, g.last)).expect("parses")
            })
            .collect();
        let pattern = crate::parse(EVERY_DSD_SAMPLE).expect("parses");
        let atoms_of = move |exprs: &[crate::lens::Expr]| -> u64 { exprs.iter().map(|expr| crate::lens::read(file, expr).expect("reads").atoms().expect("the bits cut keeps its atoms").len()).sum() };
        let (stored, scanned) = (lensed.clone(), lensed);
        vec![
            ("the dsf lens and the bits cut, every channel, no tokens", Box::new(move || atoms_of(&stored[..]))),
            (
                "the dsf lens, the bits cut, then a scan of every sample, every channel",
                Box::new(move || {
                    scanned
                        .iter()
                        .map(|expr| {
                            let reading = crate::lens::read(file, expr).expect("reads");
                            crate::engine::scan_reading(&pattern, &reading).expect("scans").len() as u64
                        })
                        .sum()
                }),
            ),
            ("the bits cut over the file, each channel's grid written out", Box::new(move || atoms_of(&written[..]))),
            (
                "a 16-byte token for each sample, every channel",
                Box::new(move || {
                    let held: Vec<(BitGrid, &[u8])> = grids.iter().map(|&grid| (grid, file)).collect();
                    tokens_for(&held)
                }),
            ),
        ]
    }

    /// A scan that reads every pixel of an image once: the first column.
    const EVERY_PIXEL: &str = r"\{pixel}{x=0}";

    /// An image's pixels given their colors: the pixel bytes, the channels,
    /// the bits a channel, the width and the height.
    type Colored = (Vec<u8>, u32, u32, u32, u32);

    /// The arms that read an image end to end through `lens`: the lens and
    /// the pixels cut over its stored rows, and that with a scan of every
    /// pixel after it, beside the colors `decode` gives each pixel cut one
    /// token a pixel and that scan over the tokens.
    fn lens_arms<'a>(file: &'a [u8], lens: &'static str, decode: fn(&[u8]) -> Colored) -> Vec<Arm<'a>> {
        let expr = crate::lens::parse(&format!("{lens} pixels")).expect("parses");
        let pattern = crate::parse(EVERY_PIXEL).expect("parses");
        let (stored, scanned) = (expr.clone(), expr);
        let tokens = pattern.clone();
        let colored = move |file: &[u8]| {
            let (pixels, channels, bits, width, height) = decode(file);
            let form = crate::pixels::PixelForm::new(channels, bits, true).expect("a pixel form");
            let layout = crate::pixels::PixelLayout::of(form, std::num::NonZeroU32::new(width).expect("a width"), height);
            let cutting = crate::pixels::cut_with(&pixels, layout, &Placement::Measured).expect("the pixels cut");
            Reading::view(pixels.into(), cutting, vec!["pixels"])
        };
        vec![
            ("the lens and the pixels cut, stored rows", Box::new(move || crate::lens::read(file, &stored).expect("reads").atoms().expect("the pixels cut keeps its atoms").len())),
            (
                "the lens, the pixels cut, then a scan of every pixel",
                Box::new(move || {
                    let reading = crate::lens::read(file, &scanned).expect("reads");
                    crate::engine::scan_reading(&pattern, &reading).expect("scans").len() as u64
                }),
            ),
            (
                "decode, a token a pixel, then a scan of every pixel",
                Box::new(move || {
                    let reading = colored(file);
                    crate::engine::scan_reading(&tokens, &reading).expect("scans").len() as u64
                }),
            ),
        ]
    }

    /// The arms over a PNG fixture: the decode that gives every pixel its
    /// color, its rows inflated and unfiltered alone, its reader of a sample
    /// at a time, the bit cut's ways of reading the atoms, the atom ranges
    /// kept per chunk, a token for each atom, and the decode with the pixels
    /// cut after it.
    fn png_arms(file: &[u8]) -> Vec<Arm<'_>> {
        let header = crate::png::packed_rows(file).expect("the fixture's rows read").header;
        let (depth, channels) = (u32::from(header.depth), header.channels());
        assert_eq!(8 % depth, 0, "the arms read atoms that divide a byte");
        assert_eq!(png_summed(file, Kernel::Bytes), png_summed(file, Kernel::Each), "whole bytes read as each atom does");
        let mut arms: Vec<Arm<'_>> = vec![
            ("png decode, every pixel given its color", Box::new(move || crate::png::decode(file).expect("the fixture decodes").pixels.len() as u64)),
            ("the rows inflated and unfiltered alone", Box::new(move || crate::png::packed_rows(file).expect("the rows read").passes.len() as u64)),
            (
                "sample, a sample at a time",
                Box::new(move || {
                    let crate::png::PackedRows { header, passes, .. } = crate::png::packed_rows(file).expect("the rows read");
                    let mut sum = 0u64;
                    for (pass, rows) in &passes {
                        for row in rows.chunks_exact(header.row_bytes(pass.width)) {
                            for k in 0..pass.width * channels {
                                sum += u64::from(crate::png::sample(row, k, depth as usize));
                            }
                        }
                    }
                    sum
                }),
            ),
            ("bit cut, each atom from its eight bytes", Box::new(move || png_summed(file, Kernel::Each))),
            ("bit cut, whole bytes into their atoms", Box::new(move || png_summed(file, Kernel::Bytes))),
            (
                "bit cut, atom ranges kept per chunk across the cores",
                Box::new(move || {
                    let crate::png::PackedRows { header, passes, .. } = crate::png::packed_rows(file).expect("the rows read");
                    passes.iter().map(|(pass, rows)| png_grid(&header, pass, rows).expect("a pass's grid").pyramid(rows, AtomRange::of_values).chunks() as u64).sum()
                }),
            ),
            (
                "a 16-byte token for each atom",
                Box::new(move || {
                    let crate::png::PackedRows { header, passes, .. } = crate::png::packed_rows(file).expect("the rows read");
                    let grids: Vec<(BitGrid, &[u8])> = passes.iter().map(|(pass, rows)| (png_grid(&header, pass, rows).expect("a pass's grid"), &rows[..])).collect();
                    tokens_for(&grids)
                }),
            ),
            (
                "png decode then the pixels cut",
                Box::new(move || {
                    let image = crate::png::decode(file).expect("the fixture decodes");
                    let form = crate::pixels::PixelForm::new(u32::from(image.channels), u32::from(image.bits), true).expect("a pixel form");
                    let layout = crate::pixels::PixelLayout::of(form, std::num::NonZeroU32::new(image.width).expect("a width"), image.height);
                    crate::pixels::cut_with(&image.pixels, layout, &Placement::Measured).expect("the pixels cut").flat_tokens().len() as u64
                }),
            ),
        ];
        // The readers over rows inflated and unfiltered once, outside the
        // timing, each row into one buffer: what each reader alone takes.
        let packed = std::rc::Rc::new(crate::png::packed_rows(file).expect("the fixture's rows read"));
        let today = std::rc::Rc::clone(&packed);
        arms.push((
            "sample alone, a sample at a time",
            Box::new(move || {
                let rows: Vec<(&[u8], usize)> = today
                    .passes
                    .iter()
                    .flat_map(|(pass, bytes)| bytes.chunks_exact(today.header.row_bytes(pass.width)).map(move |row| (row, pass.width * channels)))
                    .collect();
                a_value_at_a_time(&rows, |row, k| crate::png::sample(row, k, depth as usize))
            }),
        ));
        for (kernel, label) in [(Kernel::Each, "kernel alone, each atom from its eight bytes"), (Kernel::Bytes, "kernel alone, whole bytes into their atoms")] {
            let packed = std::rc::Rc::clone(&packed);
            arms.push((
                label,
                Box::new(move || {
                    let grids: Vec<(BitGrid, &[u8])> = packed.passes.iter().map(|(pass, bytes)| (png_grid(&packed.header, pass, bytes).expect("a pass's grid"), &bytes[..])).collect();
                    unpacked(&grids, kernel)
                }),
            ));
        }
        arms.extend(lens_arms(file, "png", |file| {
            let image = crate::png::decode(file).expect("the fixture decodes");
            (image.pixels, u32::from(image.channels), u32::from(image.bits), image.width, image.height)
        }));
        arms
    }

    /// One round of where reading bit-packed atoms spends its time, for a
    /// runner that calls it once a round: each arm over the file
    /// `TREX_BITS_FIXTURE` names, a PNG, a TIFF, a WAV, a FLAC or a DSF, in
    /// an order the round `TREX_ROUND` names rotates. Each arm prints its
    /// milliseconds.
    #[test]
    #[ignore = "a timing round over the file TREX_BITS_FIXTURE names, its arms in the order TREX_ROUND rotates"]
    fn where_bit_atoms_spend_their_time() {
        let path = std::env::var("TREX_BITS_FIXTURE").expect("TREX_BITS_FIXTURE names the file to time");
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let file = std::fs::read(&path).expect("the fixture reads");
        let arms = if path.ends_with(".png") {
            png_arms(&file)
        } else if path.ends_with(".wav") || path.ends_with(".flac") {
            samples_arms(&file, if path.ends_with(".wav") { "wav" } else { "flac" })
        } else if path.ends_with(".dsf") {
            dsf_arms(&file)
        } else {
            tiff_arms(&file)
        };
        for k in 0..arms.len() {
            let (label, run) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            let made = run();
            let ms = clock.elapsed().as_secs_f64() * 1e3;
            std::hint::black_box(made);
            println!("arm\t{label}\t{ms:.6}");
        }
    }
}
