//! The monoid lattice: every reading of bytes that splits anywhere, on one grid.
//!
//! Bytes under concatenation are the free monoid. A reading that can be taken
//! piece by piece and joined, so that the reading of two pieces placed end to end
//! is the join of their readings, is a monoid homomorphism out of it, and it
//! splits at any byte: across a vector's lanes, the cores of the pool, the threads
//! of a device, or between the cores and a device on one input, each piece read
//! alone and the readings joined in order.
//!
//! A [`Cut`] is one such reading. The ones here read the line feeds of a span,
//! where its first NUL is, and which byte values it holds, and a pair or a triple
//! of cuts is a cut, so one pass over a chunk reads every cut of it while the
//! chunk is in the first-level cache. A [`Pyramid`] keeps a cut of each [`CHUNK`]
//! bytes of an input and of every run of chunks above them, so the reading of any
//! span joins a few kept readings with the bytes of at most two chunks at its
//! ends, and a later question about the input reads almost none of it.
//!
//! An [`Input`] is an input's bytes with its [`Lattice`], the readings kept of
//! it, each made on its first ask and shared by every operation after.
//!
//! ## The law every reading is held to
//!
//! A reading of bytes belongs here when it obeys the [`Cut`] law: the reading
//! of two pieces placed end to end is the join of their readings, at any byte.
//! Every reading here is a homomorphism out of the same free monoid, the bytes,
//! so they all compose along one axis, concatenation, and the tuple of every
//! reading of an input is itself a monoid under it: the readings of `u ++ v`
//! are the readings of `u` joined with the readings of `v`, component by
//! component, with the empty input's readings as the identity. That is what
//! [`Pyramid::over`] computes level by level and [`Pyramid::span`] reads back,
//! and it is why a reading made in pieces on any cores, lanes or device is the
//! reading made in one pass.
//!
//! Two kinds of reading share the tuple. For a presence set ([`Present`], the
//! token presence of [`tokens`]), the join is set union, so it is also the
//! lattice join, and a question that admits a union admits some part of it: the
//! short-circuits that read a pyramid from the top rest on that. For a count or
//! a transition ([`Feeds`], [`Utf8Edges`]), the join is a sum or a composition,
//! a monoid and not a semilattice, which answers a span exactly but rules
//! nothing out by itself.
//!
//! A reading whose join takes no order, a sum or a union, is also
//! [`Commutative`]: it reads a bag, pieces in no order, such as the records
//! of a collection or the voxels of a box, the same whatever order the pieces
//! join in.
//!
//! A reading of code units wider than a byte joins at unit boundaries alone:
//! the UTF-16 decode of `encoding::utf16` is a [`Monoid`] and not a [`Cut`],
//! since a piece cut inside a unit reads every unit after it a byte off. A
//! chunk is whole units, so it is read across the cores and joined as the
//! others are, a surrogate pair cut at a chunk's edge settled by the join.
//!
//! A reading that depends on the whole input, such as the lexer's state at a
//! chunk or the spectral field's decaying state, does not yet obey the law.
//! Each is made compositional the same way: by reading, for each entry
//! state, the exit state, which composes as a function does, so [`Utf8Edges`]
//! splits anywhere, and the token grain splits at the restart points where every
//! lexer state agrees. A query over the readings need not obey the law: a
//! pattern with registers or back-references is a fold over the lattice, not a
//! reading of it.
//!
//! [`Restarts`] keeps, for each chunk, where the lexer can start, so an
//! operation can lex the chunks it needs and no others.
//!
//! [`bricks`] keeps the readings of a volume's voxels the same way in three
//! dimensions: each brick's reading and each 2 x 2 x 2 group's above, so the
//! reading of any box joins a few kept readings with the voxels of the
//! bricks at its faces.
//!
//! [`crate::profile`] is the same lattice one grain up: its readings start at a
//! token and fold through the units above it.

use crate::byte_simd::count_byte;

mod axes;
pub mod bricks;
pub mod chunks;
pub mod forms;
pub mod input;
pub(crate) mod kept;
pub mod key;
pub mod lenses;
pub mod memory;
pub mod plain;
pub mod restarts;
#[cfg(test)]
mod spaces;
pub mod tokens;
pub mod words;

pub use axes::{ByteCounts, LineEnds, Rung};
pub(crate) use axes::{Leaves, number_pyramid, numbers_bytes};
#[cfg(test)]
pub(crate) use axes::line_ends_a_byte_a_step;
pub use input::{AsInput, ByteCuts, Cuts, Input, Keeps, KeptReadings, Lattice, Read, significant_lex, whole_lex};
pub use key::ContentKey;
#[doc(hidden)]
pub use kept::{Shared, Table};
pub use memory::{Memory, set_memory};
pub use restarts::Restarts;

/// How many bytes one chunk of a [`Pyramid`] holds: the slot of the device's place
/// map, so a chunk's readings and a slot's bits cover the same bytes.
pub const CHUNK: usize = 2048;
const _: () = assert!(CHUNK == crate::byte_search::PlaceMap::SLOT_BYTES, "a chunk covers the bytes of one slot of a place map");

/// A reading that joins: the reading of two pieces placed end to end is the join
/// of their readings, in any bracketing.
///
/// The laws the readings here are tested against: the identity joined on either
/// side of a reading gives that reading, and `join` is associative.
pub trait Monoid: Clone + PartialEq + std::fmt::Debug + Send + Sync {
    /// The reading of nothing.
    fn identity() -> Self;
    /// The reading of `self`'s piece followed by `later`'s.
    #[must_use]
    fn join(&self, later: &Self) -> Self;
}

/// A reading whose join takes no order: the reading of a bag, pieces in no
/// order, such as the records of a collection or the voxels of a box. The
/// join of any pieces, in any order and cut into any parts, each part joined
/// first, is the same reading.
///
/// The law the readings here are tested against, beside the [`Monoid`] laws:
/// `a.join(&b) == b.join(&a)`.
pub trait Commutative: Monoid {}

/// A reading of bytes that splits anywhere: a [`Monoid`] whose reading of two
/// byte strings placed end to end is the join of their readings,
/// `of(u ++ v) == of(u).join(&of(v))`, at any byte.
pub trait Cut: Monoid {
    /// The reading of `bytes`.
    fn of(bytes: &[u8]) -> Self;
}

/// How many line feeds a span holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Feeds(pub u64);

impl Monoid for Feeds {
    fn identity() -> Self {
        Feeds(0)
    }

    fn join(&self, later: &Self) -> Self {
        Feeds(self.0 + later.0)
    }
}

impl Cut for Feeds {
    fn of(bytes: &[u8]) -> Self {
        Feeds(count_byte(bytes, b'\n') as u64)
    }
}

impl Commutative for Feeds {}

impl Pyramid<Feeds> {
    /// How many line feeds `bytes`, the input the pyramid was made of, holds
    /// before byte `at`: the kept readings of the whole chunks before it, and a
    /// count of the bytes of at most one chunk.
    #[must_use]
    pub fn feeds_before(&self, bytes: &[u8], at: usize) -> u64 {
        let whole = (at / CHUNK).min(self.chunks());
        self.prefix(whole).0 + count_byte(&bytes[whole * CHUNK..at], b'\n') as u64
    }

    /// Where the `n`th line feed of `bytes`, the input the pyramid was made of,
    /// is, counted from one; `None` where it holds fewer. The kept readings say
    /// which chunk holds it, read from the top level down, and only that
    /// chunk's bytes are searched.
    #[must_use]
    pub fn nth_feed(&self, bytes: &[u8], n: u64) -> Option<usize> {
        if n == 0 {
            return None;
        }
        // The chunks passed over so far, and the line feeds they hold. At each
        // level `passed` is a multiple of the chunks a reading there covers, so
        // the reading at `passed >> level` covers the chunks from `passed` on.
        let (mut passed, mut before) = (0usize, 0u64);
        for (level, readings) in self.levels.iter().enumerate().rev() {
            if let Some(reading) = readings.get(passed >> level)
                && before + reading.0 < n
            {
                before += reading.0;
                passed += 1 << level;
            }
        }
        // The last reading of a level can cover fewer chunks than its place
        // on the level would hold, so passing it can count past the last chunk.
        let passed = passed.min(self.chunks());
        let from = passed * CHUNK;
        let to = if passed < self.chunks() { from + CHUNK } else { bytes.len() };
        // The stretch searched holds at most a chunk of line feeds, so a count
        // past that finds none either way, and it fits a usize on any target.
        let within = (n - before).min(CHUNK as u64 + 1) as usize;
        crate::byte_simd::nth_byte(&bytes[from..to], b'\n', within).map(|at| from + at)
    }

    /// Where the `n`th line feed of `bytes` from its end is, counted from one;
    /// `None` where it holds fewer.
    #[must_use]
    pub fn nth_feed_back(&self, bytes: &[u8], n: u64) -> Option<usize> {
        let total = self.feeds_before(bytes, bytes.len());
        if n == 0 || n > total {
            return None;
        }
        self.nth_feed(bytes, total - n + 1)
    }
}

/// The lines of an input, placed by the pyramid of its line feeds: where a
/// byte is, as a line and a column, found from the kept readings and the
/// bytes of the line it is on, where an index of every line start reads every
/// byte of the input first.
pub struct Lines<'a> {
    bytes: &'a [u8],
    feeds: &'a Pyramid<Feeds>,
}

impl<'a> Lines<'a> {
    /// The lines of `bytes`, placed by `feeds`, the pyramid of its line feeds.
    #[must_use]
    pub fn new(bytes: &'a [u8], feeds: &'a Pyramid<Feeds>) -> Lines<'a> {
        Lines { bytes, feeds }
    }

    /// The one-based line and one-based character column of byte `at`, as
    /// [`crate::files::LineIndex::line_col`] gives them for the whole input:
    /// the column counts the characters before `at` on its line, each byte no
    /// character is made of as one.
    #[must_use]
    pub fn line_col(&self, at: usize) -> (usize, usize) {
        let line = self.feeds.feeds_before(self.bytes, at) as usize + 1;
        let start = crate::byte_simd::nth_byte_back(&self.bytes[..at], b'\n', 1).map_or(0, |feed| feed + 1);
        let col = String::from_utf8_lossy(&self.bytes[start..at]).chars().count() + 1;
        (line, col)
    }
}

/// How many UTF-16 code units a span of UTF-8 text makes, as
/// [`crate::encoding::utf16_units`] counts them: what a surface that indexes
/// text in UTF-16 places a window by. Each character counts at its first byte,
/// so a character cut between two spans counts once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Utf16Units(pub u64);

impl Monoid for Utf16Units {
    fn identity() -> Self {
        Utf16Units(0)
    }

    fn join(&self, later: &Self) -> Self {
        Utf16Units(self.0 + later.0)
    }
}

impl Cut for Utf16Units {
    fn of(bytes: &[u8]) -> Self {
        Utf16Units(crate::encoding::utf16_units(bytes) as u64)
    }
}

impl Commutative for Utf16Units {}

/// How long a span is and where its first NUL is, from its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirstNul {
    /// The span's length.
    pub len: u64,
    /// Where its first NUL is.
    pub at: Option<u64>,
}

impl Monoid for FirstNul {
    fn identity() -> Self {
        FirstNul { len: 0, at: None }
    }

    fn join(&self, later: &Self) -> Self {
        FirstNul { len: self.len + later.len, at: self.at.or_else(|| later.at.map(|later_at| self.len + later_at)) }
    }
}

impl Cut for FirstNul {
    fn of(bytes: &[u8]) -> Self {
        FirstNul { len: bytes.len() as u64, at: crate::byte_simd::find(bytes, &[0]).map(|at| at as u64) }
    }
}

/// Which byte values a span holds, one bit for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Present(pub [u64; 4]);

impl Present {
    /// Whether the span holds `byte`.
    #[must_use]
    pub fn holds(&self, byte: u8) -> bool {
        (self.0[usize::from(byte >> 6)] >> (byte & 63)) & 1 == 1
    }

    /// Whether the span holds every byte of `bytes`, which a span holding a match
    /// of a pattern that needs those bytes must.
    #[must_use]
    pub fn holds_all(&self, bytes: &[u8]) -> bool {
        bytes.iter().all(|&byte| self.holds(byte))
    }
}

impl Monoid for Present {
    fn identity() -> Self {
        Present([0; 4])
    }

    fn join(&self, later: &Self) -> Self {
        Present(std::array::from_fn(|word| self.0[word] | later.0[word]))
    }
}

impl Cut for Present {
    fn of(bytes: &[u8]) -> Self {
        Present(crate::cut_simd::present(bytes))
    }
}

impl Commutative for Present {}

/// The byte values a span holds, a byte at a step into a table of flags and a
/// flag at a step into the words, which [`crate::cut_simd::present`] is held
/// to.
#[cfg(test)]
pub(crate) fn present_a_byte_a_step(bytes: &[u8]) -> Present {
    let mut seen = [false; 256];
    for &byte in bytes {
        seen[usize::from(byte)] = true;
    }
    let mut words = [0u64; 4];
    for (byte, &held) in seen.iter().enumerate() {
        words[byte >> 6] |= u64::from(held) << (byte & 63);
    }
    Present(words)
}

/// What a span does to a reader of UTF-8: for each state the reader can enter the
/// span in, the state it leaves in. Read from a character's start, the span is
/// well-formed text ending at a character's start when it takes
/// [`Utf8Edges::START`] to itself, and any other state it leaves in says how much
/// of a character it leaves open or that it held bytes no character is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Utf8Edges(pub [u8; 9]);

impl Utf8Edges {
    /// Between two characters.
    pub const START: u8 = 0;
    /// After a byte no character is made of, which no later byte undoes.
    pub const BROKEN: u8 = 1;

    /// Whether the span, read from a character's start, is well-formed text that
    /// ends at one.
    #[must_use]
    pub fn whole(&self) -> bool {
        self.0[usize::from(Self::START)] == Self::START
    }

    /// The state after `byte` from `state`: the states past [`Self::BROKEN`] are
    /// the continuation bytes a character still needs, and the ranges its next one
    /// may take.
    fn step(state: u8, byte: u8) -> u8 {
        match (state, byte) {
            (0, 0x00..=0x7F) | (2, 0x80..=0xBF) => 0,
            (0, 0xC2..=0xDF) | (3, 0x80..=0xBF) | (4, 0xA0..=0xBF) | (5, 0x80..=0x9F) => 2,
            (0, 0xE1..=0xEC | 0xEE..=0xEF) | (6, 0x80..=0xBF) | (7, 0x90..=0xBF) | (8, 0x80..=0x8F) => 3,
            (0, 0xE0) => 4,
            (0, 0xED) => 5,
            (0, 0xF1..=0xF3) => 6,
            (0, 0xF0) => 7,
            (0, 0xF4) => 8,
            _no_character => Self::BROKEN,
        }
    }

    /// The state after `bytes` from `state`.
    fn run(mut state: u8, bytes: &[u8]) -> u8 {
        for &byte in bytes {
            if state == Self::BROKEN {
                break;
            }
            state = Self::step(state, byte);
        }
        state
    }
}

impl Monoid for Utf8Edges {
    fn identity() -> Self {
        Utf8Edges(std::array::from_fn(|state| state as u8))
    }

    fn join(&self, later: &Self) -> Self {
        Utf8Edges(std::array::from_fn(|state| later.0[usize::from(self.0[state])]))
    }
}

impl Cut for Utf8Edges {
    fn of(bytes: &[u8]) -> Self {
        // Whatever state a reader enters in, by the first byte that is not a
        // continuation byte it is at a character's start or broken, so one reading
        // from there serves every entry.
        let first = bytes.iter().position(|&byte| byte & 0xC0 != 0x80).unwrap_or(bytes.len());
        let rest = &bytes[first..];
        let after_rest = if crate::utf8_simd::reads_on_registers(rest.len()) {
            // A character the span's end cuts opens in its last three bytes:
            // the bytes before it are read whole, on registers, and the
            // opening is stepped through from a character's start.
            let (whole, opening) = rest.split_at(crate::encoding::complete_prefix(rest));
            if crate::utf8_simd::is_utf8(whole) { Self::run(Self::START, opening) } else { Self::BROKEN }
        } else {
            // The standard library reads the bytes and says where a character
            // the span's end cuts opens.
            match std::str::from_utf8(rest) {
                Ok(_text) => Self::START,
                Err(why) => match why.error_len() {
                    Some(_bytes_of_no_character) => Self::BROKEN,
                    None => Self::run(Self::START, &rest[why.valid_up_to()..]),
                },
            }
        };
        Utf8Edges(std::array::from_fn(|entry| {
            let at_first = Self::run(entry as u8, &bytes[..first]);
            if first == bytes.len() {
                at_first
            } else if at_first == Self::START {
                after_rest
            } else {
                Self::BROKEN
            }
        }))
    }
}

/// The edges of `bytes` with the bytes from the first that is no continuation
/// byte read by the standard library, which the reading on registers is held
/// to.
#[cfg(test)]
pub(crate) fn utf8_edges_by_the_standard_library(bytes: &[u8]) -> Utf8Edges {
    let first = bytes.iter().take_while(|&&byte| byte & 0xC0 == 0x80).count();
    let rest = &bytes[first..];
    let after_rest = match std::str::from_utf8(rest) {
        Ok(_text) => Utf8Edges::START,
        Err(why) => match why.error_len() {
            Some(_bytes_of_no_character) => Utf8Edges::BROKEN,
            None => Utf8Edges::run(Utf8Edges::START, &rest[why.valid_up_to()..]),
        },
    };
    Utf8Edges(std::array::from_fn(|entry| {
        let at_first = Utf8Edges::run(entry as u8, &bytes[..first]);
        if first == bytes.len() {
            at_first
        } else if at_first == Utf8Edges::START {
            after_rest
        } else {
            Utf8Edges::BROKEN
        }
    }))
}

impl<A: Monoid, B: Monoid> Monoid for (A, B) {
    fn identity() -> Self {
        (A::identity(), B::identity())
    }

    fn join(&self, later: &Self) -> Self {
        (self.0.join(&later.0), self.1.join(&later.1))
    }
}

impl<A: Cut, B: Cut> Cut for (A, B) {
    fn of(bytes: &[u8]) -> Self {
        (A::of(bytes), B::of(bytes))
    }
}

impl<A: Commutative, B: Commutative> Commutative for (A, B) {}

impl<A: Monoid, B: Monoid, C: Monoid> Monoid for (A, B, C) {
    fn identity() -> Self {
        (A::identity(), B::identity(), C::identity())
    }

    fn join(&self, later: &Self) -> Self {
        (self.0.join(&later.0), self.1.join(&later.1), self.2.join(&later.2))
    }
}

impl<A: Cut, B: Cut, C: Cut> Cut for (A, B, C) {
    fn of(bytes: &[u8]) -> Self {
        (A::of(bytes), B::of(bytes), C::of(bytes))
    }
}

impl<A: Commutative, B: Commutative, C: Commutative> Commutative for (A, B, C) {}

/// Asserts the [`Commutative`] law over `pieces`: they join to one reading in
/// every order. Every permutation is tried where they number eight or fewer,
/// and for any number, a hundred random orders from `seed`, each cut into
/// random parts, each part joined first.
#[cfg(test)]
pub(crate) fn assert_commutes<C: Commutative>(pieces: &[C], seed: u64) {
    let join_in = |order: &[usize]| order.iter().fold(C::identity(), |joined, &k| joined.join(&pieces[k]));
    let in_order = join_in(&(0..pieces.len()).collect::<Vec<_>>());
    for (a, b) in pieces.iter().zip(pieces.iter().skip(1)) {
        assert_eq!(a.join(b), b.join(a), "two pieces join the same either way");
    }
    if pieces.len() <= 8 {
        // Heap's algorithm: every permutation, each one swap from the one before.
        let mut order: Vec<usize> = (0..pieces.len()).collect();
        let mut counters = vec![0usize; order.len()];
        let mut k = 1;
        while k < order.len() {
            if counters[k] < k {
                if k.is_multiple_of(2) {
                    order.swap(0, k);
                } else {
                    order.swap(counters[k], k);
                }
                assert_eq!(join_in(&order), in_order, "the pieces in the order {order:?}");
                counters[k] += 1;
                k = 1;
            } else {
                counters[k] = 0;
                k += 1;
            }
        }
    }
    let mut state = seed;
    let mut next = |n: usize| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % n
    };
    for _order in 0..100 {
        let mut order: Vec<usize> = (0..pieces.len()).collect();
        for k in (1..order.len()).rev() {
            let other = next(k + 1);
            order.swap(k, other);
        }
        let (mut joined, mut at) = (C::identity(), 0);
        while at < order.len() {
            let part = 1 + next(order.len() - at);
            joined = joined.join(&join_in(&order[at..at + part]));
            at += part;
        }
        assert_eq!(joined, in_order, "the pieces in the order {order:?}, cut into parts");
    }
}

/// A reading of every chunk of an input and of every run of chunks above them.
///
/// The first level holds a reading for each whole [`CHUNK`] of the input, and each
/// level above holds a reading for each pair of readings below it, the last one
/// alone where they number odd. The bytes past the last whole chunk have no
/// reading, and a span that reaches into them reads them.
#[derive(Clone, Debug)]
pub struct Pyramid<C: Monoid> {
    levels: Vec<Vec<C>>,
}

/// What `read` reads of each whole [`CHUNK`] of `bytes`, in order, the chunks
/// read across the cores. `none` fills the places before they are read.
pub(crate) fn per_chunk<T: Clone + Send + Sync>(bytes: &[u8], read: impl Fn(&[u8]) -> T + Send + Sync, none: T) -> Vec<T> {
    let mut first = vec![none; bytes.len() / CHUNK];
    // A plan counts its items in a u32, and past that the count only sizes how
    // the work is shared, so it stops there.
    let batch = first.len().min(u32::MAX as usize) as u32;
    let plan = flynnel::JobPlan::set_profile(0, batch, flynnel::DispatchProfile::Streaming);
    flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, &mut first, 1, |base, readings| {
        for (k, reading) in readings.iter_mut().enumerate() {
            let at = (base + k) * CHUNK;
            *reading = read(&bytes[at..at + CHUNK]);
        }
    });
    first
}

impl<C: Cut> Pyramid<C> {
    /// The pyramid of `bytes`, its chunks read across the cores.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self::over(per_chunk(bytes, C::of, C::identity()))
    }

    /// The reading of `span`, the bytes of the input the pyramid was made from that
    /// start `at` bytes into it: the readings kept for the whole chunks inside the
    /// span, in order, between the readings of the bytes at its two ends, which are
    /// the only bytes read.
    #[must_use]
    pub fn span(&self, span: &[u8], at: usize) -> C {
        let end = at + span.len();
        let mut lo = at.div_ceil(CHUNK);
        let mut hi = (end / CHUNK).min(self.levels[0].len());
        if lo >= hi {
            return C::of(span);
        }
        let head = C::of(&span[..lo * CHUNK - at]);
        let tail = C::of(&span[hi * CHUNK - at..]);
        let (mut left, mut right) = (C::identity(), C::identity());
        for level in &self.levels {
            if lo >= hi {
                break;
            }
            if lo & 1 == 1 {
                left = left.join(&level[lo]);
                lo += 1;
            }
            if hi & 1 == 1 {
                hi -= 1;
                right = level[hi].join(&right);
            }
            lo >>= 1;
            hi >>= 1;
        }
        head.join(&left).join(&right).join(&tail)
    }
}

impl<C: Monoid> Pyramid<C> {
    /// The pyramid over `first`, the readings of an input's whole chunks in order,
    /// as a device or another reader gave them.
    #[must_use]
    pub fn over(first: Vec<C>) -> Self {
        let mut levels = vec![first];
        while levels[levels.len() - 1].len() > 1 {
            let above: Vec<C> = levels[levels.len() - 1]
                .chunks(2)
                .map(|pair| pair[1..].iter().fold(pair[0].clone(), |joined, next| joined.join(next)))
                .collect();
            levels.push(above);
        }
        Pyramid { levels }
    }

    /// How many bytes from the input's start the readings cover.
    #[must_use]
    pub fn covered(&self) -> usize {
        self.levels[0].len() * CHUNK
    }

    /// How many whole chunks have a reading.
    #[must_use]
    pub fn chunks(&self) -> usize {
        self.levels[0].len()
    }

    /// The pyramid of a part of each reading: every kept reading mapped by `part`.
    /// It is the pyramid the parts' own readings would make where `part` takes a
    /// join to the join of its parts, as taking one reading of a pair does.
    #[must_use]
    pub fn map<D: Monoid>(&self, part: impl Fn(&C) -> D) -> Pyramid<D> {
        Pyramid { levels: self.levels.iter().map(|level| level.iter().map(&part).collect()).collect() }
    }

    /// How many bytes the kept readings take, every level's.
    #[must_use]
    pub fn size(&self) -> usize {
        self.levels.iter().map(Vec::len).sum::<usize>() * std::mem::size_of::<C>()
    }

    /// The reading of chunk `k`, `None` for a chunk past the last whole one.
    #[must_use]
    pub fn chunk(&self, k: usize) -> Option<&C> {
        self.levels[0].get(k)
    }

    /// The reading of whole chunks `lo..hi`, from the kept readings alone: at
    /// most two of them a level, so no byte is read. A run reaching past the
    /// last whole chunk stops at it.
    #[must_use]
    pub fn run(&self, lo: usize, hi: usize) -> C {
        let (mut lo, mut hi) = (lo, hi.min(self.levels[0].len()));
        let (mut left, mut right) = (C::identity(), C::identity());
        for level in &self.levels {
            if lo >= hi {
                break;
            }
            if lo & 1 == 1 {
                left = left.join(&level[lo]);
                lo += 1;
            }
            if hi & 1 == 1 {
                hi -= 1;
                right = level[hi].join(&right);
            }
            lo >>= 1;
            hi >>= 1;
        }
        left.join(&right)
    }

    /// The reading of the input's first `chunks` whole chunks, or of all of them
    /// where it has fewer: one kept reading for each set bit of the count, the
    /// longest run first, so no byte is read.
    #[must_use]
    pub fn prefix(&self, chunks: usize) -> C {
        let chunks = chunks.min(self.levels[0].len());
        let mut joined = C::identity();
        let mut at = 0;
        for (level, readings) in self.levels.iter().enumerate().rev() {
            let run = 1 << level;
            // `at` is a multiple of `run` here, so the reading at `at >> level`
            // is the join of exactly the `run` chunks from `at` on.
            if chunks - at >= run {
                joined = joined.join(&readings[at >> level]);
                at += run;
            }
        }
        joined
    }

    /// The first chunk, in order, whose reading `keep` admits and `take` takes,
    /// or `None` where there is none. The pyramid is read from the top down as
    /// [`Pyramid::chunks_where`] reads it, so `keep` must admit the join of any
    /// readings one of which it admits, and the search stops at the first chunk
    /// taken: asking whether any chunk holds something common reads a few
    /// readings, not every one.
    #[must_use]
    pub fn first_chunk_where(&self, keep: impl Fn(&C) -> bool, mut take: impl FnMut(usize) -> bool) -> Option<usize> {
        let top = self.levels.len() - 1;
        // A level and an index on it, the later runs pushed first so the earlier
        // are read first.
        let mut ahead: Vec<(usize, usize)> = (0..self.levels[top].len()).rev().map(|index| (top, index)).collect();
        while let Some((level, index)) = ahead.pop() {
            if !keep(&self.levels[level][index]) {
                continue;
            }
            if level == 0 {
                if take(index) {
                    return Some(index);
                }
                continue;
            }
            let below = self.levels[level - 1].len();
            for child in [2 * index + 1, 2 * index] {
                if child < below {
                    ahead.push((level - 1, child));
                }
            }
        }
        None
    }

    /// The chunks whose readings `keep` admits, in order. The pyramid is read from
    /// the top down, and a run of chunks whose joined reading `keep` refuses is
    /// passed over whole, so `keep` must admit the join of any readings one of
    /// which it admits: true of a presence that only grows as readings join,
    /// asked whether something may be present in it.
    #[must_use]
    pub fn chunks_where(&self, keep: impl Fn(&C) -> bool) -> Vec<usize> {
        let mut kept = Vec::new();
        let top = self.levels.len() - 1;
        // A level and an index on it, the later runs pushed first so the earlier
        // are read first.
        let mut ahead: Vec<(usize, usize)> = (0..self.levels[top].len()).rev().map(|index| (top, index)).collect();
        while let Some((level, index)) = ahead.pop() {
            if !keep(&self.levels[level][index]) {
                continue;
            }
            if level == 0 {
                kept.push(index);
                continue;
            }
            let below = self.levels[level - 1].len();
            for child in [2 * index + 1, 2 * index] {
                if child < below {
                    ahead.push((level - 1, child));
                }
            }
        }
        kept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type All = (Feeds, FirstNul, Present);

    /// Bytes with line feeds, NULs and every value among them, from `seed`.
    fn text(len: usize, seed: u64) -> Vec<u8> {
        let mut state = seed;
        (0..len)
            .map(|_k| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                match state >> 59 {
                    0 => b'\n',
                    1 => 0,
                    _other => (state >> 33) as u8,
                }
            })
            .collect()
    }

    /// The identity on either side, associativity, and the reading of a string
    /// split anywhere joined from its pieces.
    fn keeps_the_laws<C: Cut>() {
        let bytes = text(9_000, 7);
        let cuts = [0, 1, 13, 2047, 2048, 4100, 9_000];
        for &a in &cuts {
            for &b in cuts.iter().filter(|&&b| b >= a) {
                assert_eq!(C::of(&bytes[..b]), C::of(&bytes[..a]).join(&C::of(&bytes[a..b])), "{a}..{b}");
            }
        }
        let (x, y, z) = (C::of(&bytes[..100]), C::of(&bytes[100..3000]), C::of(&bytes[3000..]));
        assert_eq!(C::identity().join(&x), x);
        assert_eq!(x.join(&C::identity()), x);
        assert_eq!(x.join(&y).join(&z), x.join(&y.join(&z)));
    }

    /// The line feeds before any byte, and the place of every line feed counted
    /// from either end, read from the pyramid, are what a count and a search of
    /// the bytes give, at every count, inside one chunk and across many, with and
    /// without bytes past the last whole chunk.
    #[test]
    fn line_feeds_found_from_the_pyramid_are_the_bytes_own() {
        for len in [0, 1, 100, CHUNK, CHUNK + 1, 5 * CHUNK + 17, 37 * CHUNK, 37 * CHUNK + 900] {
            let bytes = text(len, len as u64 + 9);
            let pyramid = Pyramid::<Feeds>::of(&bytes);
            let feeds: Vec<usize> = (0..bytes.len()).filter(|&at| bytes[at] == b'\n').collect();
            for at in (0..=len).step_by(97).chain([len]) {
                assert_eq!(pyramid.feeds_before(&bytes, at), feeds.partition_point(|&f| f < at) as u64, "{len}: before {at}");
            }
            for n in 0..=feeds.len() + 2 {
                let want = n.checked_sub(1).and_then(|k| feeds.get(k)).copied();
                assert_eq!(pyramid.nth_feed(&bytes, n as u64), want, "{len}: line feed {n}");
                let back = n.checked_sub(1).and_then(|k| feeds.len().checked_sub(k + 1)).and_then(|k| feeds.get(k)).copied();
                assert_eq!(pyramid.nth_feed_back(&bytes, n as u64), back, "{len}: line feed {n} from the end");
            }
        }
    }

    #[test]
    fn every_cut_keeps_the_laws() {
        keeps_the_laws::<Feeds>();
        keeps_the_laws::<FirstNul>();
        keeps_the_laws::<Present>();
        keeps_the_laws::<Utf8Edges>();
        keeps_the_laws::<Utf16Units>();
        keeps_the_laws::<All>();
        keeps_the_laws::<(Utf8Edges, Feeds)>();
    }

    /// The readings whose join takes no order keep the [`Commutative`] law:
    /// the readings of pieces of bytes, and the token readings of a text's
    /// chunks, join to one reading in every order and every cutting into
    /// parts.
    #[test]
    fn readings_that_take_no_order_keep_the_commutative_law() {
        let bytes = text(12_000, 3);
        let cuts = [0, 1, 700, 2048, 2049, 5000, 9000, 11_999, 12_000];
        let pieces: Vec<&[u8]> = cuts.windows(2).map(|pair| &bytes[pair[0]..pair[1]]).collect();
        assert_commutes(&pieces.iter().map(|piece| Feeds::of(piece)).collect::<Vec<_>>(), 1);
        assert_commutes(&pieces.iter().map(|piece| Present::of(piece)).collect::<Vec<_>>(), 2);
        assert_commutes(&pieces.iter().map(|piece| Utf16Units::of(piece)).collect::<Vec<_>>(), 3);
        assert_commutes(&pieces.iter().map(|piece| ByteCounts::of(piece)).collect::<Vec<_>>(), 4);
        assert_commutes(&pieces.iter().map(|piece| <(Feeds, Present, ByteCounts)>::of(piece)).collect::<Vec<_>>(), 5);
        let words: Vec<u8> = (0..4000).flat_map(|k| format!("word{} other{}\n", k % 37, k % 11).into_bytes()).collect();
        let tokens = tokens::lines_reading(&words);
        let chunks: Vec<tokens::TokenPresence> = (0..tokens.chunks()).filter_map(|k| tokens.chunk(k).copied()).collect();
        assert!(chunks.len() > 8, "the text has chunks enough for random orders");
        assert_commutes(&chunks[..8], 6);
        assert_commutes(&chunks, 7);
    }

    /// The values a span holds, read eight bytes a step, are the ones a byte
    /// at a step reads: at every length to 700 from every offset to 8, over
    /// bytes of every value, over a whole chunk and three, each value alone,
    /// and every pair of values across a step's edge.
    #[test]
    fn the_values_held_read_as_a_byte_at_a_step_reads_them() {
        let bytes = text(3 * CHUNK + 9, 31);
        for offset in 0..9 {
            for len in (0..=700).chain([CHUNK, 3 * CHUNK]) {
                let span = &bytes[offset..offset + len];
                assert_eq!(Present::of(span), present_a_byte_a_step(span), "{len} bytes at {offset}");
            }
        }
        for value in 0..=255u8 {
            assert_eq!(Present::of(&[value]), present_a_byte_a_step(&[value]), "{value} alone");
            assert_eq!(Present::of(&[value; 11]), present_a_byte_a_step(&[value; 11]), "{value}");
        }
        // The eighth byte and the ninth are on either side of a step's edge.
        let mut span = [b'a'; 17];
        for first in 0..=255u8 {
            for second in 0..=255u8 {
                (span[7], span[8]) = (first, second);
                assert_eq!(Present::of(&span), present_a_byte_a_step(&span), "{first} and {second} across a step's edge");
            }
        }
    }

    /// A span read from the pyramid of `bytes` reads as its bytes do, at every
    /// length and place, inside one chunk, across many, and into the bytes past
    /// the last.
    fn spans_read_as_their_bytes<C: Cut>(of_len: impl Fn(usize) -> Vec<u8>) {
        for len in [0, 100, 2048, 2049, 4096 * 3 + 5, 40_000] {
            let bytes = of_len(len);
            let pyramid = Pyramid::<C>::of(&bytes);
            assert_eq!(pyramid.covered(), len / CHUNK * CHUNK);
            for at in (0..=len).step_by(997) {
                for span in [0, 1, 2047, 2048, 6000, 20_000, len] {
                    let end = (at + span).min(len);
                    assert_eq!(pyramid.span(&bytes[at..end], at), C::of(&bytes[at..end]), "{len}: {at}..{end}");
                }
            }
        }
    }

    /// The reading of an input's first chunks, from the kept readings alone, is
    /// the reading of their bytes, at every count up to past the last whole
    /// chunk, and each chunk's reading is its own bytes'.
    #[test]
    fn counting_the_first_chunks_matches_counting_their_bytes() {
        for len in [0, 100, CHUNK, 5 * CHUNK + 17, 37 * CHUNK] {
            let bytes = text(len, len as u64 + 5);
            let pyramid = Pyramid::<All>::of(&bytes);
            let whole = len / CHUNK;
            assert_eq!(pyramid.chunks(), whole);
            for chunks in 0..=whole + 2 {
                let reach = chunks.min(whole) * CHUNK;
                assert_eq!(pyramid.prefix(chunks), All::of(&bytes[..reach]), "{len}: {chunks}");
            }
            for k in 0..=whole {
                let own = (k < whole).then(|| All::of(&bytes[k * CHUNK..(k + 1) * CHUNK]));
                assert_eq!(pyramid.chunk(k), own.as_ref(), "{len}: chunk {k}");
            }
        }
    }

    /// Searching the pyramid from the top for the chunks that hold a byte finds
    /// the chunks a check of each chunk finds, in order, whether the byte is in
    /// no chunk, a few, or every one.
    #[test]
    fn searching_from_the_top_finds_the_same_chunks_as_checking_each_one() {
        for len in [0, CHUNK, 3 * CHUNK, 37 * CHUNK + 5, 300 * CHUNK] {
            let mut bytes = vec![b'a'; len];
            for k in [0, 5, 36, 37, 128, 299] {
                if k * CHUNK + 7 < len {
                    bytes[k * CHUNK + 7] = b'z';
                }
            }
            let pyramid = Pyramid::<Present>::of(&bytes);
            for &byte in b"zaq" {
                let keep = |present: &Present| present.holds(byte);
                let own: Vec<usize> = (0..pyramid.chunks()).filter(|&k| pyramid.chunk(k).is_some_and(keep)).collect();
                assert_eq!(pyramid.chunks_where(keep), own, "{len}: {}", byte as char);
            }
        }
    }

    /// The first chunk a search from the top finds is the first of the chunks
    /// a check of each chunk finds that the second test takes, whether there are
    /// none, a few, or every chunk.
    #[test]
    fn the_first_chunk_found_from_the_top_is_the_first_a_check_of_each_finds() {
        for len in [0, CHUNK, 37 * CHUNK + 5, 300 * CHUNK] {
            let mut bytes = vec![b'a'; len];
            for k in [0, 5, 36, 37, 128, 299] {
                if k * CHUNK + 7 < len {
                    bytes[k * CHUNK + 7] = b'z';
                }
            }
            let pyramid = Pyramid::<Present>::of(&bytes);
            for &byte in b"zaq" {
                for after in [0, 6, 100] {
                    let keep = |present: &Present| present.holds(byte);
                    let own = (0..pyramid.chunks()).find(|&k| k >= after && pyramid.chunk(k).is_some_and(keep));
                    assert_eq!(pyramid.first_chunk_where(keep, |k| k >= after), own, "{len}: {} from {after}", byte as char);
                }
            }
        }
    }

    #[test]
    fn a_span_of_the_pyramid_reads_as_its_bytes_do() {
        spans_read_as_their_bytes::<All>(|len| text(len, len as u64 + 1));
        spans_read_as_their_bytes::<Utf8Edges>(|len| characters(len, len as u64 + 3));
        spans_read_as_their_bytes::<Utf16Units>(|len| characters(len, len as u64 + 5));
    }

    /// Characters of one to four bytes with a few bytes no character is made of
    /// among them, `len` bytes from `seed`.
    fn characters(len: usize, seed: u64) -> Vec<u8> {
        let units: [&[u8]; 10] = [b"a", b"z", b" ", "\u{e9}".as_bytes(), "\u{20ac}".as_bytes(), "\u{1f600}".as_bytes(), "\u{10ffff}".as_bytes(), b"\xff", b"\x80", b"\xe2\x82"];
        let mut state = seed;
        let mut out = Vec::with_capacity(len + 4);
        while out.len() < len {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let pick = (state >> 58) as usize;
            out.extend_from_slice(units[if pick < 54 { pick % 7 } else { 7 + pick % 3 }]);
        }
        out.truncate(len);
        out
    }

    /// A span read from a character's start is whole exactly where the standard
    /// library reads it as text, and a split inside any character joins back.
    #[test]
    fn utf8_edges_read_text_as_the_standard_library_does() {
        let bytes = characters(5_000, 11);
        for at in (0..bytes.len()).step_by(7) {
            for end in [at, at + 1, at + 2, at + 3, at + 50, at + 1_000, bytes.len()] {
                let end = end.min(bytes.len());
                let text = match std::str::from_utf8(&bytes[at..end]) {
                    Ok(_text) => true,
                    Err(_not_text) => false,
                };
                assert_eq!(Utf8Edges::of(&bytes[at..end]).whole(), text, "{at}..{end}");
            }
        }
        let clean: Vec<u8> = "caf\u{e9} \u{20ac}1 \u{1f600}!".bytes().collect();
        for split in 0..=clean.len() {
            assert!(Utf8Edges::of(&clean[..split]).join(&Utf8Edges::of(&clean[split..])).whole(), "{split}");
        }
    }

    /// The edges read on registers are the ones the standard library's reading
    /// gives, for every state a reader enters in: over characters of every
    /// width with bytes no character is made of among them, from every start
    /// at lengths that end inside characters; over text ended at every byte;
    /// over every opening of a character, whole and wrong, after text of
    /// lengths about each register's width; and over bytes of every value.
    #[test]
    fn utf8_edges_read_on_registers_as_the_standard_library_reads_them() {
        let bytes = characters(3_000, 17);
        for at in 0..400 {
            for len in (0..=200).chain([255, 256, 257, 1_000, 2_048, 2_500]) {
                let end = (at + len).min(bytes.len());
                assert_eq!(Utf8Edges::of(&bytes[at..end]), utf8_edges_by_the_standard_library(&bytes[at..end]), "{at}..{end}");
            }
        }
        let clean = "caf\u{e9} \u{20ac}1 \u{1f600}! \u{10ffff} \u{4e2d}\u{6587}\n".repeat(40).into_bytes();
        for end in 0..=clean.len() {
            assert_eq!(Utf8Edges::of(&clean[..end]), utf8_edges_by_the_standard_library(&clean[..end]), "text to {end}");
        }
        let openings: [&[u8]; 18] = [
            b"\xC3",
            b"\xE2",
            b"\xE2\x82",
            b"\xF0",
            b"\xF0\x9F",
            b"\xF0\x9F\x98",
            b"\xE0\x80",
            b"\xE0\xA0",
            b"\xED\xA0",
            b"\xF0\x80",
            b"\xF4\x90",
            b"\xC0",
            b"\xF5",
            b"\xFF",
            b"\x80",
            b"\xF8\x80",
            b"\xE2\x82\xAC\x80",
            b"\xE2\x82\xAC",
        ];
        for opening in openings {
            for before in [0, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 200] {
                for filler in ["a", "\u{e9}", "\u{4e2d}"] {
                    let mut span = filler.repeat(before / filler.len()).into_bytes();
                    span.extend_from_slice(opening);
                    assert_eq!(Utf8Edges::of(&span), utf8_edges_by_the_standard_library(&span), "{opening:x?} after {before} bytes of {filler:?}");
                }
            }
        }
        let any = text(2_000, 23);
        for at in 0..64 {
            for len in [0, 1, 2, 3, 4, 31, 32, 33, 64, 100, 1_000] {
                assert_eq!(Utf8Edges::of(&any[at..at + len]), utf8_edges_by_the_standard_library(&any[at..at + len]), "bytes {at}..{}", at + len);
            }
        }
    }

    /// What a span holds says which bytes a match in it can take.
    #[test]
    fn a_span_holds_the_bytes_it_holds_and_no_others() {
        let present = Present::of(b"a needle\n");
        assert!(present.holds_all(b"needle"));
        assert!(present.holds(b'\n'));
        assert!(!present.holds(b'z'));
        assert!(!present.holds(0));
        assert!(Present::identity().holds_all(b""));
    }
}
