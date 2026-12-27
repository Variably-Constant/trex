//! Records a reading holds, in memory or, past the memory available to it,
//! in a mapped file, read back as one slice either way.
//!
//! A cut counts its records before it makes them, so each structure is made
//! at its exact length: a `Vec`, or a [`SharedArray`] in the spill folder,
//! `TREX_SPILL_DIR` or the system temp folder when that is unset. A record
//! is plain data of a fixed layout; a spilled store is written a record at a
//! time and read back as `&[T]` through one checked cast, so code reading the
//! slice runs on it unchanged while the operating system pages the file in.
//! The file is removed when the last clone of its store is dropped.
//!
//! A stack a reader works with, which no count can size before the
//! reading needs it, keeps its newest records in memory and moves its older
//! ones to a spill file a block at a time once the memory available has no
//! room for them.
//!
//! A decoder, which cannot count its bytes before it makes them, makes them
//! in a [`Buffer`]: one owner's run of bytes, in a vector or in address
//! space reserved ahead and backed by memory as the bytes are written, so a
//! stream that states more than it makes holds what it made and no more.
//! [`Bytes`] takes a buffer as it is, with no copy.
//!
//! Reading a file's bytes as records is unsafe code, which this module allows
//! for the record layouts and the one cast; so is a buffer's write into room
//! it has seen to, a region's use of the addresses it reserved and a vector
//! made of zeroed memory the allocator gave, which it allows for those, each
//! block saying what makes it sound.

#![allow(unsafe_code)]

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::fmt;
use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::marker::PhantomData;
use std::mem::offset_of;
use std::num::NonZeroU32;
use std::ops::{Deref, DerefMut, Range};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use subetha_cxc::shared_array::{ArrayError, SharedArray};

use crate::supertoken::{SuperToken, Text};
use crate::token::{Token, TokenKind};

/// The environment variable naming the folder spilled records go to.
pub const SPILL_DIR: &str = "TREX_SPILL_DIR";

/// The environment variable that sends every structure to the spill folder,
/// whatever its size, when it is `always`: how a reading made spilled is
/// checked against the same reading made in memory.
pub const SPILL: &str = "TREX_SPILL";

/// The folder spilled records go to: `TREX_SPILL_DIR`, or the system temp
/// folder when it is unset or empty.
#[must_use]
pub fn folder() -> PathBuf {
    match std::env::var_os(SPILL_DIR) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => std::env::temp_dir(),
    }
}

/// Whether a `TREX_SPILL` of `value` sends every structure to the spill
/// folder: `always` does; unset or empty, a structure goes where its size
/// puts it.
///
/// # Errors
///
/// Any other value, since `always` is the one it takes.
fn spill_asked(value: Option<&std::ffi::OsStr>) -> Result<bool, SpillError> {
    match value {
        None => Ok(false),
        Some(value) if value.is_empty() => Ok(false),
        Some(value) if value == "always" => Ok(true),
        Some(value) => Err(SpillError::Setting(format!("{SPILL} is {}, and the one value it takes is always", value.to_string_lossy()))),
    }
}

#[cfg(test)]
thread_local! {
    /// The folder every structure of this thread goes to, where a [`Forced`]
    /// guard is held.
    static FORCED: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// The folder a [`Forced`] guard of this thread names, where one is held.
#[cfg(test)]
fn forced_folder() -> Option<PathBuf> {
    FORCED.with_borrow(Clone::clone)
}

/// While held, every structure the measured placement makes on this thread
/// goes to the folder it names, whatever its size, as `TREX_SPILL` of
/// `always` with `TREX_SPILL_DIR` sends them, for this thread alone; dropped,
/// the measured placement measures again. The tests of a reading whose
/// store the system refuses hold one naming a folder that is not there.
#[cfg(test)]
pub(crate) struct Forced(());

#[cfg(test)]
impl Forced {
    #[must_use]
    pub(crate) fn to(folder: PathBuf) -> Forced {
        FORCED.set(Some(folder));
        Forced(())
    }
}

#[cfg(test)]
impl Drop for Forced {
    fn drop(&mut self) {
        FORCED.set(None);
    }
}

/// Where a cut makes each structure it writes.
#[derive(Clone, Debug)]
pub enum Placement {
    /// In memory where the structure fits the memory the process can take
    /// as it is made, else in the spill [`folder`]; in the spill folder
    /// whatever its size where `TREX_SPILL` is `always`, or where that memory
    /// cannot be measured.
    Measured,
    /// In this folder, whatever the structure's size.
    Spill(PathBuf),
}

/// The bytes under which a structure is made in memory without probing the
/// memory free: the probe takes most of a small document's reading, and a
/// structure this small cannot decide whether the memory holds a reading.
pub(crate) const SMALL_STRUCTURE: u64 = 64 * 1024;

/// The most bytes of room a decoder makes ahead of its output for each byte
/// of input it was given. Room that is reserved and never written still
/// counts against what the machine can commit, so a file that states more
/// than it makes may hold this many times its own size and no more.
pub(crate) const ROOM_MULTIPLE: usize = 256;

/// The room a decoder makes ahead of its output: `asked` bytes, or
/// [`ROOM_MULTIPLE`] times the `input` bytes it was given where that is
/// less. Output past it is made by a vector that doubles as it fills.
#[must_use]
pub(crate) fn room_ahead(asked: usize, input: usize) -> usize {
    asked.min(input.saturating_mul(ROOM_MULTIPLE))
}

impl Placement {
    /// The folder for a structure of `count` records of `size` bytes each, or
    /// `None` to make it in memory. A structure under [`SMALL_STRUCTURE`] is
    /// made in memory without probing the memory free.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take.
    pub(crate) fn folder_for(&self, count: usize, size: usize) -> Result<Option<PathBuf>, SpillError> {
        match self {
            Placement::Spill(folder) => Ok(Some(folder.clone())),
            Placement::Measured if count == 0 => Ok(None),
            Placement::Measured => {
                #[cfg(test)]
                if let Some(folder) = forced_folder() {
                    return Ok(Some(folder));
                }
                if spill_asked(std::env::var_os(SPILL).as_deref())? || !crate::host::MEMORY_PROBE {
                    return Ok(Some(folder()));
                }
                let bytes = (count as u64).saturating_mul(size as u64);
                if bytes < SMALL_STRUCTURE {
                    return Ok(None);
                }
                match crate::host::available_memory() {
                    Ok(available) => Ok((bytes > available).then(folder)),
                    Err(why) => {
                        unmeasured(&why);
                        Ok(Some(folder()))
                    }
                }
            }
        }
    }
}

impl Placement {
    /// The bytes a structure of unknown size may hold in memory before it
    /// goes to the spill folder: the memory the process can take now, or
    /// `None` where every structure spills.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take.
    pub(crate) fn room(&self) -> Result<Option<u64>, SpillError> {
        match self {
            Placement::Spill(_) => Ok(None),
            Placement::Measured => {
                #[cfg(test)]
                if forced_folder().is_some() {
                    return Ok(None);
                }
                if spill_asked(std::env::var_os(SPILL).as_deref())? || !crate::host::MEMORY_PROBE {
                    return Ok(None);
                }
                match crate::host::available_memory() {
                    Ok(available) => Ok(Some(available)),
                    Err(why) => {
                        unmeasured(&why);
                        Ok(None)
                    }
                }
            }
        }
    }

    /// Whether a structure of `bytes` may be held in memory: not where every
    /// structure spills (`TREX_SPILL` is `always`, or the memory the process
    /// can take cannot be probed); yes, without a probe, under
    /// [`SMALL_STRUCTURE`]; else where the memory the process can take,
    /// probed now, has room for it.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take.
    pub(crate) fn holds(&self, bytes: u64) -> Result<bool, SpillError> {
        match self {
            Placement::Spill(_) => Ok(false),
            Placement::Measured => {
                #[cfg(test)]
                if forced_folder().is_some() {
                    return Ok(false);
                }
                if spill_asked(std::env::var_os(SPILL).as_deref())? || !crate::host::MEMORY_PROBE {
                    return Ok(false);
                }
                if bytes < SMALL_STRUCTURE {
                    return Ok(true);
                }
                match crate::host::available_memory() {
                    Ok(available) => Ok(available >= bytes),
                    Err(why) => {
                        unmeasured(&why);
                        Ok(false)
                    }
                }
            }
        }
    }

    /// The folder this placement spills to.
    pub(crate) fn spill_folder(&self) -> PathBuf {
        match self {
            Placement::Spill(folder) => folder.clone(),
            Placement::Measured => {
                #[cfg(test)]
                if let Some(folder) = forced_folder() {
                    return folder;
                }
                folder()
            }
        }
    }
}

impl Bytes {
    /// Every byte `reader` gives to its end, `len` of them where that is
    /// known: in memory while they fit the room `place` gives, else copied
    /// once into a spill file, the bytes read so far first. A length past
    /// the room goes to the file from the first byte, and so does the rest
    /// of an input of unknown length once memory cannot be had for it.
    ///
    /// # Errors
    ///
    /// The reader's error, a `TREX_SPILL` value it does not take, or a spill
    /// file that could not be made or written.
    pub(crate) fn read(mut reader: impl std::io::Read, len: Option<u64>, place: &Placement) -> Result<Bytes, String> {
        use std::io::Read;
        // No byte is held in memory where every structure spills; one byte
        // read past the room says the input does not fit it.
        let room = place.room()?.unwrap_or(0);
        let spill = |head: &[&[u8]], rest: &mut dyn std::io::Read| -> Result<Bytes, String> {
            match Spilled::adopt(&place.spill_folder(), head, rest).map_err(|e| e.to_string())? {
                Some(spilled) => Ok(Bytes::whole(Holding::Stored(Arc::new(Store { held: Held::Spilled(Arc::new(spilled)) })))),
                None => Ok(Bytes::from(Vec::new())),
            }
        };
        match len {
            Some(len) if len > room => spill(&[], &mut reader),
            Some(len) => {
                let mut held = Vec::new();
                let len = usize::try_from(len).expect("a length inside the room fits the address space");
                if held.try_reserve_exact(len).is_err() {
                    return spill(&[], &mut reader);
                }
                (&mut reader).take(room.saturating_add(1)).read_to_end(&mut held).map_err(|e| e.to_string())?;
                if held.len() as u64 <= room { Ok(Bytes::from(held)) } else { spill(&[&held], &mut reader) }
            }
            None => {
                let mut held = Vec::new();
                let mut chunk = vec![0u8; 1 << 20];
                loop {
                    let n = match reader.read(&mut chunk) {
                        Ok(n) => n,
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e.to_string()),
                    };
                    if n == 0 {
                        return Ok(Bytes::from(held));
                    }
                    if (held.len() + n) as u64 > room || held.try_reserve(n).is_err() {
                        return spill(&[&held, &chunk[..n]], &mut reader);
                    }
                    held.extend_from_slice(&chunk[..n]);
                }
            }
        }
    }
}

/// Says once in a process that the memory probe failed, so the readings
/// spill.
fn unmeasured(why: &str) {
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        crate::message::say(format_args!(
            "trex spill: the available memory could not be measured ({why}), so every structure spills to {}",
            folder().display()
        ));
    }
}

/// A record a spilled store holds: plain data of a fixed layout, written to
/// the file by [`Record::encode`] and read back in place.
///
/// # Safety
///
/// The type holds no pointer, reference or handle and has no drop glue, and
/// `encode`, given `size_of::<Self>()` zeroed bytes, leaves in them the bytes
/// of a valid value equal to `self` as the type lays it out in memory, a
/// padding byte holding any value.
pub(crate) unsafe trait Record: Sized {
    /// Writes `self` into `bytes`, which are zeroed and `size_of::<Self>()`
    /// long.
    fn encode(&self, bytes: &mut [u8]);
}

/// A token kind's two bytes as the type lays them out: the variant's tag,
/// then its payload, zero for a variant that carries none.
fn kind_bytes(kind: TokenKind) -> [u8; 2] {
    // SAFETY: `TokenKind` is `repr(u8)`, so its first byte is the tag of the
    // variant it holds, whichever that is.
    let tag = unsafe { *std::ptr::from_ref(&kind).cast::<u8>() };
    let payload = match kind {
        TokenKind::Open(bracket) | TokenKind::Close(bracket) => bracket as u8,
        TokenKind::Custom(id) => id,
        TokenKind::Sample(form) => form.code(),
        TokenKind::Pixel(form) => form.code(),
        TokenKind::Atom(form) => form.code(),
        TokenKind::Instruction(class) => class as u8,
        TokenKind::Cell(storage) => storage as u8,
        TokenKind::Event(class) => class as u8,
        TokenKind::Json(value) => value as u8,
        TokenKind::Value(form) => form.code(),
        TokenKind::Number
        | TokenKind::Word
        | TokenKind::Quoted
        | TokenKind::Ip
        | TokenKind::Url
        | TokenKind::Email
        | TokenKind::Timestamp
        | TokenKind::Version
        | TokenKind::Uuid
        | TokenKind::Mac
        | TokenKind::HexColor
        | TokenKind::Cidr
        | TokenKind::Percent
        | TokenKind::ByteSize
        | TokenKind::Money
        | TokenKind::HashDigest
        | TokenKind::Hex
        | TokenKind::Duration
        | TokenKind::Path
        | TokenKind::Jwt
        | TokenKind::CreditCard
        | TokenKind::Base64
        | TokenKind::Geo
        | TokenKind::Phone
        | TokenKind::Quantity
        | TokenKind::Whitespace
        | TokenKind::Punct
        | TokenKind::Rowid
        | TokenKind::Other => 0,
    };
    [tag, payload]
}

/// Copies `value` into `bytes` at `at`.
fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

const _: () = {
    assert!(size_of::<TokenKind>() == 2);
    assert!(size_of::<Token>() == 16 && align_of::<Token>() == 4);
    // A supertoken's four fields follow one another from its start with no
    // gap, and it ends at its role's byte rounded up to its alignment, so
    // `encode` writes every field it has: 32 bytes on a 64-bit target, 24 on
    // a 32-bit one whose `u64` aligns to 8, such as armv7, and 20 on one whose
    // `u64` aligns to 4, such as i686.
    let word = size_of::<usize>();
    assert!(offset_of!(SuperToken, start) == 0 && offset_of!(SuperToken, end) == word);
    assert!(offset_of!(SuperToken, depth) == 2 * word && offset_of!(SuperToken, role) == 2 * word + 8);
    assert!(size_of::<SuperToken>() == (2 * word + 9).next_multiple_of(align_of::<SuperToken>()));
};

// SAFETY: a token is `repr(C)`: its kind, a `repr(u8)` enum whose payloads
// are one byte each, takes two bytes, then come three four-byte fields, the
// mate an `Option<NonZeroU32>`, which is laid out as the `u32` it holds with
// `None` as zero. `encode` writes each field at its offset.
unsafe impl Record for Token {
    fn encode(&self, bytes: &mut [u8]) {
        put(bytes, offset_of!(Token, kind), &kind_bytes(self.kind));
        put(bytes, offset_of!(Token, start), &self.start.to_ne_bytes());
        put(bytes, offset_of!(Token, end), &self.end.to_ne_bytes());
        put(bytes, offset_of!(Token, mate_plus_one), &self.mate_plus_one.map_or(0, NonZeroU32::get).to_ne_bytes());
    }
}

// SAFETY: a supertoken is `repr(C)`: two `usize` offsets, a `u64` depth and
// a `repr(u8)` role, whose byte is its discriminant. `encode` writes each
// field at its offset.
unsafe impl Record for SuperToken {
    fn encode(&self, bytes: &mut [u8]) {
        put(bytes, offset_of!(SuperToken, start), &self.start.to_ne_bytes());
        put(bytes, offset_of!(SuperToken, end), &self.end.to_ne_bytes());
        put(bytes, offset_of!(SuperToken, depth), &self.depth.to_ne_bytes());
        bytes[offset_of!(SuperToken, role)] = self.role as u8;
    }
}

/// Writes each named number field of `$record`, a `$Type`, into `$bytes` at
/// the field's offset.
macro_rules! put_numbers {
    ($bytes:expr, $Type:ty, $record:expr, $($field:ident),+) => {
        $(put($bytes, offset_of!($Type, $field), &$record.$field.to_ne_bytes());)+
    };
}

/// Writes `text` into `bytes` at `at`, each of its fields at its offset.
fn put_text(bytes: &mut [u8], at: usize, text: &Text) {
    put(bytes, at + offset_of!(Text, start), &text.start.to_ne_bytes());
    put(bytes, at + offset_of!(Text, len), &text.len.to_ne_bytes());
    bytes[at + offset_of!(Text, from)] = text.from;
}

// SAFETY: a text is `repr(C)`: two `u64`s and a byte. `encode` writes each
// field at its offset.
unsafe impl Record for Text {
    fn encode(&self, bytes: &mut [u8]) {
        put_text(bytes, 0, self);
    }
}

// SAFETY: a pixel fold is `repr(C)`: three `u32` counts and an array of nine
// `u32` votes. `encode` writes each count, and each vote, at its offset.
unsafe impl Record for crate::raster::Fold {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::raster::Fold, self, count, runs, magnitude);
        for (i, vote) in self.flow.iter().enumerate() {
            put(bytes, offset_of!(crate::raster::Fold, flow) + i * size_of::<u32>(), &vote.to_ne_bytes());
        }
    }
}

// SAFETY: a wave fold is `repr(C)`: a `u64` and three `f64`s. `encode`
// writes each field at its offset.
unsafe impl Record for crate::samples::WaveFold {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::samples::WaveFold, self, period, peak, rms, fit);
    }
}

// SAFETY: a code fold is `repr(C)`: five `u32` counts. `encode` writes each
// at its offset.
unsafe impl Record for crate::instructions::CodeFold {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::instructions::CodeFold, self, len, bytes, calls, branches, frame);
    }
}

// SAFETY: a mesh fold record is `repr(C)`: three `u64`s and two `u32`s, with
// no padding between them. `encode` writes each at its offset.
unsafe impl Record for crate::mesh::FoldRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::mesh::FoldRecord, self, start, index, corners, element, kind);
    }
}

// SAFETY: a dicom unit's fold record is `repr(C)`: three `u64`s, two `u32`s,
// two `u16`s and a `u32`, with no padding between them. `encode` writes each
// at its offset.
unsafe impl Record for crate::dicom::UnitRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::dicom::UnitRecord, self, bytes, len, path, tag, depth, vr, kind, pad);
    }
}

// SAFETY: a bar's fold is `repr(C)` and all numbers. `encode` writes each
// field at its offset.
unsafe impl Record for crate::events::BarFold {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::events::BarFold, self, number, numerator, denominator, tempo, notes, events, ticks, tick, nanos, time_ns, track);
    }
}

// SAFETY: a beat's fold is `repr(C)` and all numbers. `encode` writes each
// field at its offset.
unsafe impl Record for crate::events::BeatFold {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::events::BeatFold, self, number, bar, notes, events, ticks, tick, nanos, time_ns);
    }
}

// SAFETY: a chord's fold is `repr(C)` and all numbers. `encode` writes each
// field at its offset.
unsafe impl Record for crate::events::ChordFold {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::events::ChordFold, self, notes, low, high, tick, time_ns, track);
    }
}

// SAFETY: a note's fold is `repr(C)` and all numbers. `encode` writes each
// field at its offset.
unsafe impl Record for crate::events::NoteFold {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::events::NoteFold, self, pitch, velocity, duration, nanos, channel, track, tick, time_ns);
    }
}

// SAFETY: a cell's record is `repr(C)`: numbers, a `repr(u8)` storage class
// whose byte is its discriminant, and a `bool`, one byte of 0 or 1. `encode`
// writes each field at its offset.
unsafe impl Record for crate::rows::CellRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::rows::CellRecord, self, rowid, column, len, bytes, row);
        bytes[offset_of!(crate::rows::CellRecord, storage)] = self.storage as u8;
        bytes[offset_of!(crate::rows::CellRecord, has_rowid)] = u8::from(self.has_rowid);
    }
}

// SAFETY: a row's record is `repr(C)`: numbers, a `repr(u8)` origin whose
// byte is its discriminant, and a `bool`, one byte of 0 or 1. `encode`
// writes each field at its offset.
unsafe impl Record for crate::rows::RowRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::rows::RowRecord, self, rowid, ranks_at, ranks, cells, bytes, page, row);
        bytes[offset_of!(crate::rows::RowRecord, origin)] = self.origin as u8;
        bytes[offset_of!(crate::rows::RowRecord, has_rowid)] = u8::from(self.has_rowid);
    }
}

// SAFETY: a page's fold is `repr(C)`: seven `u32`s and a `bool`, one byte of
// 0 or 1. `encode` writes each field at its offset.
unsafe impl Record for crate::rows::PageFold {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::rows::PageFold, self, page, rows, cells, bytes, free, freeblocks, fragmented);
        bytes[offset_of!(crate::rows::PageFold, deleted)] = u8::from(self.deleted);
    }
}

// SAFETY: a subtree's fold is `repr(C)`: six `u32`s. `encode` writes each at
// its offset.
unsafe impl Record for crate::rows::TreeFold {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::rows::TreeFold, self, page, depth, pages, rows, cells, bytes);
    }
}

// SAFETY: a key group's fold is `repr(C)`: two `u32`s. `encode` writes each
// at its offset.
unsafe impl Record for crate::rows::KeyFold {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::rows::KeyFold, self, entries, bytes);
    }
}

// SAFETY: a page is `repr(C)`: six `u32`s and a `bool`, one byte of 0 or 1.
// `encode` writes each field at its offset.
unsafe impl Record for crate::rows::Page {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::rows::Page, self, number, parent, free, freeblocks, fragmented, cells);
        bytes[offset_of!(crate::rows::Page, interior)] = u8::from(self.interior);
    }
}

// SAFETY: a page of the rows cut's page tree is `repr(C)`: numbers and two
// `bool`s, one byte of 0 or 1 each. `encode` writes each field at its
// offset.
unsafe impl Record for crate::rows::TreePage {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::rows::TreePage, self, number, parent, up, walk, start, end, free, freeblocks, fragmented, below, rows, cells);
        bytes[offset_of!(crate::rows::TreePage, listed)] = u8::from(self.listed);
        bytes[offset_of!(crate::rows::TreePage, closes)] = u8::from(self.closes);
    }
}

// SAFETY: a subtree kept for sorting is `repr(C)`: numbers alone. `encode`
// writes each at its offset.
unsafe impl Record for crate::rows::Subtree {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::rows::Subtree, self, depth, start, end, page, pages, rows, cells);
    }
}

// SAFETY: where a run of a sequence ends is `repr(C)`: numbers alone.
// `encode` writes each at its offset.
unsafe impl Record for crate::events::SequenceEnd {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::events::SequenceEnd, self, ordinal, tick, time_ns, seq);
    }
}

// SAFETY: a note's mark is `repr(C)`: numbers and a `bool`, one byte of 0 or
// 1. `encode` writes each field at its offset.
unsafe impl Record for crate::events::NoteMark {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::events::NoteMark, self, ordinal, at, tick, time_ns, note, track, seq, channel, pitch);
        bytes[offset_of!(crate::events::NoteMark, strikes)] = u8::from(self.strikes);
    }
}

// SAFETY: a decoded instruction's record is `repr(C)`: numbers, a
// `repr(u8)` class and mark, each its discriminant byte, and two `bool`s,
// one byte of 0 or 1 each. `encode` writes each field at its offset.
unsafe impl Record for crate::instructions::Decoded {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::instructions::Decoded, self, at, target, frame, len);
        bytes[offset_of!(crate::instructions::Decoded, class)] = self.class as u8;
        bytes[offset_of!(crate::instructions::Decoded, mark)] = self.mark as u8;
        bytes[offset_of!(crate::instructions::Decoded, has_target)] = u8::from(self.has_target);
        bytes[offset_of!(crate::instructions::Decoded, fill)] = u8::from(self.fill);
    }
}

// SAFETY: a pixel's flow is `repr(C)`: two `u8`s. `encode` writes each at
// its offset.
unsafe impl Record for crate::pixels::Flow {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::pixels::Flow, self, octant, size);
    }
}

// SAFETY: what an XML token reads for its value is `repr(C)`: numbers
// alone. `encode` writes each at its offset.
unsafe impl Record for crate::xml::HeadAt {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::xml::HeadAt, self, node, part);
    }
}

// SAFETY: what a YAML token reads for its value is `repr(C)`: numbers
// alone. `encode` writes each at its offset.
unsafe impl Record for crate::yaml::HeadAt {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::yaml::HeadAt, self, index, read);
    }
}

// SAFETY: an event token's place is `repr(C)`: numbers and a `bool`, one
// byte of 0 or 1. `encode` writes each field at its offset.
unsafe impl Record for crate::events::PlaceRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::events::PlaceRecord, self, tick, time_ns, track);
        bytes[offset_of!(crate::events::PlaceRecord, placed)] = u8::from(self.placed);
    }
}

// SAFETY: a database token's place is `repr(C)`: numbers, a `repr(u8)`
// storage class whose byte is its discriminant, and three `bool`s, one byte
// of 0 or 1 each. `encode` writes each field at its offset.
unsafe impl Record for crate::rows::PlaceRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::rows::PlaceRecord, self, row, column);
        bytes[offset_of!(crate::rows::PlaceRecord, storage)] = self.storage as u8;
        bytes[offset_of!(crate::rows::PlaceRecord, has_row)] = u8::from(self.has_row);
        bytes[offset_of!(crate::rows::PlaceRecord, has_column)] = u8::from(self.has_column);
        bytes[offset_of!(crate::rows::PlaceRecord, has_storage)] = u8::from(self.has_storage);
    }
}

// SAFETY: a note's length is `repr(C)`: numbers alone. `encode` writes each
// at its offset.
unsafe impl Record for crate::events::NoteLength {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::events::NoteLength, self, note, ticks, nanos);
    }
}

// SAFETY: a container's record is `repr(C)`: numbers and a `bool`, one byte
// of 0 or 1. `encode` writes each field at its offset.
unsafe impl Record for crate::json::ContainerRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::json::ContainerRecord, self, len, keys, bytes, path, depth);
        bytes[offset_of!(crate::json::ContainerRecord, object)] = u8::from(self.object);
    }
}

// SAFETY: a JSON member's record is `repr(C)`: a text, numbers and a
// `repr(u8)` kind whose byte is its discriminant. `encode` writes each field
// at its offset, the text's fields at theirs inside it.
unsafe impl Record for crate::json::MemberRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_text(bytes, offset_of!(crate::json::MemberRecord, name), &self.name);
        put_numbers!(bytes, crate::json::MemberRecord, self, bytes, path, depth);
        bytes[offset_of!(crate::json::MemberRecord, kind)] = self.kind as u8;
    }
}

// SAFETY: the record of a JSON Lines record or a table's row is `repr(C)`:
// numbers and a `repr(u8)` kind whose byte is its discriminant. `encode`
// writes each field at its offset.
unsafe impl Record for crate::json::LineRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::json::LineRecord, self, len, bytes, path, line);
        bytes[offset_of!(crate::json::LineRecord, kind)] = self.kind as u8;
    }
}

// SAFETY: a JSON value's record is `repr(C)`: numbers and a `repr(u8)` kind
// whose byte is its discriminant. `encode` writes each field at its offset.
unsafe impl Record for crate::json::NodeRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::json::NodeRecord, self, start, end, parent, name_start, name_end, index, len, keys, record, depth);
        bytes[offset_of!(crate::json::NodeRecord, kind)] = self.kind as u8;
    }
}

// SAFETY: a JSON container's record on the reader's stack is `repr(C)`:
// numbers, a `repr(u8)` kind whose byte is its discriminant, and a `bool`,
// one byte of 0 or 1. `encode` writes each field at its offset.
unsafe impl Record for crate::json::OpenRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::json::OpenRecord, self, node, start, len, names, run);
        bytes[offset_of!(crate::json::OpenRecord, kind)] = self.kind as u8;
        bytes[offset_of!(crate::json::OpenRecord, full)] = u8::from(self.full);
    }
}

// SAFETY: an element's record is `repr(C)`: two texts and numbers. `encode`
// writes each field at its offset, each text's fields at theirs inside it.
unsafe impl Record for crate::xml::ElementRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_text(bytes, offset_of!(crate::xml::ElementRecord, name), &self.name);
        put_text(bytes, offset_of!(crate::xml::ElementRecord, namespace), &self.namespace);
        put_numbers!(bytes, crate::xml::ElementRecord, self, bytes, len, keys, path, defaulted_at, defaulted, line, depth);
    }
}

// SAFETY: an attribute's record is `repr(C)`: two texts and numbers.
// `encode` writes each field at its offset, each text's fields at theirs
// inside it.
unsafe impl Record for crate::xml::AttributeRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_text(bytes, offset_of!(crate::xml::AttributeRecord, name), &self.name);
        put_text(bytes, offset_of!(crate::xml::AttributeRecord, namespace), &self.namespace);
        put_numbers!(bytes, crate::xml::AttributeRecord, self, bytes, path, depth);
    }
}

// SAFETY: an open element is `repr(C)`: numbers. `encode` writes each field
// at its offset.
unsafe impl Record for crate::xml::OpenElement {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::xml::OpenElement, self, me, name, start, source, bindings, depth);
    }
}

// SAFETY: a node's entry in a reading's steps is `repr(C)`: numbers.
// `encode` writes each field at its offset.
unsafe impl Record for crate::paths::Entry {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::paths::Entry, self, parent, start, len, number);
    }
}

// SAFETY: a record of an open element's level in the XML steps is
// `repr(C)`: two `u64`s. `encode` writes each field at its offset.
unsafe impl Record for crate::xml::LevelRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::xml::LevelRecord, self, first, count);
    }
}

// SAFETY: an element whose fold the XML cut is making is `repr(C)`:
// numbers. `encode` writes each field at its offset.
unsafe impl Record for crate::xml::OpenFold {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::xml::OpenFold, self, node, index, len, keys, defaulted);
    }
}

// SAFETY: a value's run is `repr(C)`: numbers, a `char` and two `repr(u8)`
// kinds whose bytes are their discriminants. `encode` writes each field at
// its offset, the character as its scalar value.
unsafe impl Record for crate::xml::ValueRun {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::xml::ValueRun, self, start, end, span_start, span_end);
        put(bytes, offset_of!(crate::xml::ValueRun, c), &u32::from(self.c).to_ne_bytes());
        bytes[offset_of!(crate::xml::ValueRun, from)] = self.from as u8;
        bytes[offset_of!(crate::xml::ValueRun, rule)] = self.rule as u8;
    }
}

// SAFETY: an XML node's record is `repr(C)`: numbers, three texts, a
// `repr(u8)` kind whose byte is its discriminant, and `bool`s, one byte of
// 0 or 1 each. `encode` writes each field at its offset, each text's fields
// at theirs inside it.
unsafe impl Record for crate::xml::NodeRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::xml::NodeRecord, self, start, end, value_start, value_end, parent, runs, run_count, len, name_start, name_end, close_start, close_end, line, depth);
        put_text(bytes, offset_of!(crate::xml::NodeRecord, name), &self.name);
        put_text(bytes, offset_of!(crate::xml::NodeRecord, close), &self.close);
        put_text(bytes, offset_of!(crate::xml::NodeRecord, namespace), &self.namespace);
        bytes[offset_of!(crate::xml::NodeRecord, kind)] = self.kind as u8;
        bytes[offset_of!(crate::xml::NodeRecord, collapsed)] = u8::from(self.collapsed);
        bytes[offset_of!(crate::xml::NodeRecord, blank)] = u8::from(self.blank);
        bytes[offset_of!(crate::xml::NodeRecord, defaulted)] = u8::from(self.defaulted);
        bytes[offset_of!(crate::xml::NodeRecord, in_value)] = u8::from(self.in_value);
    }
}

// SAFETY: a reference's record is `repr(C)`: a text and numbers. `encode`
// writes each field at its offset, the text's fields at theirs inside it.
unsafe impl Record for crate::xml::ReferenceRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_text(bytes, offset_of!(crate::xml::ReferenceRecord, name), &self.name);
        put_numbers!(bytes, crate::xml::ReferenceRecord, self, replaced_low, replaced_high, bytes, path, depth, measured);
    }
}

// SAFETY: a namespace binding is `repr(C)`: numbers. `encode` writes each
// field at its offset.
unsafe impl Record for crate::xml::Binding {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::xml::Binding, self, text, prefix, namespace, next, number, bucket);
    }
}

// SAFETY: a collection's record is `repr(C)`: two texts, numbers and a
// `bool`, one byte of 0 or 1. `encode` writes each field at its offset, each
// text's fields at theirs inside it.
unsafe impl Record for crate::yaml::CollectionRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_text(bytes, offset_of!(crate::yaml::CollectionRecord, tag), &self.tag);
        put_text(bytes, offset_of!(crate::yaml::CollectionRecord, anchor), &self.anchor);
        put_numbers!(bytes, crate::yaml::CollectionRecord, self, len, keys, bytes, tail, path, depth);
        bytes[offset_of!(crate::yaml::CollectionRecord, object)] = u8::from(self.object);
    }
}

// SAFETY: a YAML entry's record is `repr(C)`: three texts, numbers and a
// `repr(u8)` kind whose byte is its discriminant. `encode` writes each field
// at its offset, each text's fields at theirs inside it.
unsafe impl Record for crate::yaml::MemberRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_text(bytes, offset_of!(crate::yaml::MemberRecord, name), &self.name);
        put_text(bytes, offset_of!(crate::yaml::MemberRecord, tag), &self.tag);
        put_text(bytes, offset_of!(crate::yaml::MemberRecord, anchor), &self.anchor);
        put_numbers!(bytes, crate::yaml::MemberRecord, self, bytes, tail, path, depth);
        bytes[offset_of!(crate::yaml::MemberRecord, kind)] = self.kind as u8;
    }
}

// SAFETY: a document's record is `repr(C)`: numbers and a `repr(u8)` kind
// whose byte is its discriminant. `encode` writes each field at its offset.
unsafe impl Record for crate::yaml::DocumentRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::yaml::DocumentRecord, self, len, keys, bytes, tail, path, line);
        bytes[offset_of!(crate::yaml::DocumentRecord, kind)] = self.kind as u8;
    }
}

// SAFETY: a YAML node's record is `repr(C)`: numbers, a text, two
// `repr(u8)` kinds whose bytes are their discriminants, and `bool`s, one
// byte of 0 or 1 each. `encode` writes each field at its offset, the text's
// fields at theirs inside it.
unsafe impl Record for crate::yaml::NodeRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::yaml::NodeRecord, self, start, end, tail, parent, slot_at, document, len, keys, anchor_start, anchor_end, tag_start, tag_end, col, indent, depth, style);
        put_text(bytes, offset_of!(crate::yaml::NodeRecord, tag), &self.tag);
        bytes[offset_of!(crate::yaml::NodeRecord, kind)] = self.kind as u8;
        bytes[offset_of!(crate::yaml::NodeRecord, slot)] = self.slot as u8;
        bytes[offset_of!(crate::yaml::NodeRecord, flow)] = u8::from(self.flow);
        bytes[offset_of!(crate::yaml::NodeRecord, in_key)] = u8::from(self.in_key);
    }
}

// SAFETY: a YAML document is `repr(C)`: numbers. `encode` writes each field
// at its offset.
unsafe impl Record for crate::yaml::Document {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::yaml::Document, self, root, start, end, tail, line);
    }
}

// SAFETY: the bytes of a YAML comment or marker are `repr(C)`: two numbers.
// `encode` writes each field at its offset.
unsafe impl Record for crate::yaml::SpanRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::yaml::SpanRecord, self, start, end);
    }
}

// SAFETY: an entry the YAML cut holds is `repr(C)`: two numbers. `encode`
// writes each field at its offset.
unsafe impl Record for crate::yaml::HeldEntry {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::yaml::HeldEntry, self, key, at);
    }
}

// SAFETY: a YAML tag handle's record is `repr(C)`: numbers. `encode` writes
// each field at its offset.
unsafe impl Record for crate::yaml::HandleRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::yaml::HandleRecord, self, hash, at, handle, handle_end, prefix, prefix_end);
    }
}

// SAFETY: a table's field is `repr(C)`: numbers and a `bool`, one byte of 0
// or 1. `encode` writes each field at its offset.
unsafe impl Record for crate::csv::Field {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::csv::Field, self, start, end);
        bytes[offset_of!(crate::csv::Field, quoted)] = u8::from(self.quoted);
    }
}

// SAFETY: a table's record is `repr(C)`: numbers. `encode` writes each field
// at its offset.
unsafe impl Record for crate::csv::Record {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::csv::Record, self, start, end, first, fields, line);
    }
}

// SAFETY: a name past memory is `repr(C)`: two numbers. `encode` writes each
// field at its offset.
unsafe impl Record for crate::names::NameEntry {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::names::NameEntry, self, hash, key);
    }
}

// SAFETY: a key on the YAML scanner's stack of levels is `repr(C)`: numbers
// and `bool`s, one byte of 0 or 1 each. `encode` writes each field at its
// offset.
unsafe impl Record for crate::yaml::SimpleKey {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::yaml::SimpleKey, self, token_number, at, line, col);
        bytes[offset_of!(crate::yaml::SimpleKey, required)] = u8::from(self.required);
        bytes[offset_of!(crate::yaml::SimpleKey, tab)] = u8::from(self.tab);
        bytes[offset_of!(crate::yaml::SimpleKey, possible)] = u8::from(self.possible);
        bytes[offset_of!(crate::yaml::SimpleKey, expiring)] = u8::from(self.expiring);
    }
}

// SAFETY: a token in the YAML scanner's queue is `repr(C)`: numbers, two
// bytes, a `bool` of one byte holding 0 or 1, and a byte. `encode` writes
// each field at its offset.
unsafe impl Record for crate::yaml::QueuedToken {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::yaml::QueuedToken, self, start, end, a, b, c);
        bytes[offset_of!(crate::yaml::QueuedToken, kind)] = self.kind;
        bytes[offset_of!(crate::yaml::QueuedToken, form)] = self.form;
        bytes[offset_of!(crate::yaml::QueuedToken, flow)] = u8::from(self.flow);
        bytes[offset_of!(crate::yaml::QueuedToken, before)] = self.before;
    }
}

// SAFETY: a YAML collection's record on the builder's stack is `repr(C)`:
// numbers and `bool`s, one byte of 0 or 1 each. `encode` writes each field
// at its offset.
unsafe impl Record for crate::yaml::OpenRecord {
    fn encode(&self, bytes: &mut [u8]) {
        put_numbers!(bytes, crate::yaml::OpenRecord, self, node, start, count, key, end, keys, run, depth);
        bytes[offset_of!(crate::yaml::OpenRecord, object)] = u8::from(self.object);
        bytes[offset_of!(crate::yaml::OpenRecord, bracketed)] = u8::from(self.bracketed);
        bytes[offset_of!(crate::yaml::OpenRecord, block)] = u8::from(self.block);
        bytes[offset_of!(crate::yaml::OpenRecord, is_key)] = u8::from(self.is_key);
        bytes[offset_of!(crate::yaml::OpenRecord, in_key)] = u8::from(self.in_key);
        bytes[offset_of!(crate::yaml::OpenRecord, full)] = u8::from(self.full);
    }
}

/// `len` records of `T` read in place from `bytes`, once the bytes are
/// checked to be exactly that many records, starting aligned for `T`.
///
/// # Safety
///
/// The bytes hold `len` valid values of `T`, as [`Record::encode`] writes
/// them.
unsafe fn cast<T>(bytes: &[u8], len: usize) -> &[T] {
    assert_eq!(bytes.len(), len * size_of::<T>(), "the bytes hold the records and nothing else");
    let first = bytes.as_ptr().cast::<T>();
    assert!(first.is_aligned(), "the records start aligned for their type");
    // SAFETY: the length and the alignment are checked above and the caller
    // vouches for the values; the slice borrows `bytes`.
    unsafe { std::slice::from_raw_parts(first, len) }
}

/// What the system refused a reading: memory for the bytes it was to make,
/// or the file of a store it was to spill. A reading the system refuses
/// stops and says so in words.
///
/// ```
/// use trex::spill::{Buffer, Refused};
///
/// let mut made = Buffer::new();
/// made.extend_from_slice(b"held");
/// let refused = made.try_reserve(isize::MAX as usize).expect_err("no system gives that much memory");
/// assert!(matches!(refused, Refused::Memory { bytes } if bytes > isize::MAX as usize));
/// assert!(refused.to_string().starts_with("the system refused"));
/// assert_eq!(made, b"held");
/// made.try_reserve(16).expect("room for sixteen bytes");
/// assert!(made.capacity() >= 20);
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Memory: `bytes` is what the reading asked the system for in the call
    /// it refused, the room a vector was to grow to or the stretch of
    /// reserved address space that was to be backed.
    Memory { bytes: usize },
    /// The spill store at `path`: a spill file the system would not make,
    /// write or read, or the spill folder whose free space it would not say;
    /// `why` saying what it answered.
    Store { path: PathBuf, why: String },
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Memory { bytes } => write!(f, "the system refused {bytes} bytes of memory"),
            Refused::Store { path, why } => write!(f, "the system refused the spill store at {}: {why}", path.display()),
        }
    }
}

impl std::error::Error for Refused {}

impl Refused {
    /// Ends the process, as a vector that cannot grow does: memory refused
    /// goes to the allocator's error handler, and memory past what one
    /// allocation may be, or a store, to a panic that says it in words.
    #[cold]
    pub(crate) fn end(self) -> ! {
        match self {
            Refused::Memory { bytes } => match std::alloc::Layout::from_size_align(bytes, 1) {
                Ok(layout) => std::alloc::handle_alloc_error(layout),
                Err(_more_than_an_allocation_may_be) => panic!("{self}"),
            },
            Refused::Store { .. } => panic!("{self}"),
        }
    }
}

/// Why a reading of a text or a stream stopped: what breaks in its bytes,
/// or a setting the reading does not take, in words; or what the system
/// refused it, with the reading's words beside it. The JSON, YAML, XML,
/// table and record-stream readers give one, as do the cuts and a reading
/// through a lens expression, [`crate::lens::read`].
///
/// ```
/// use trex::spill::{ReadError, ReadErrorKind, Refused};
///
/// let why = trex::json::parse(b"{\"a\": }").expect_err("no value after the colon");
/// assert_eq!(why.kind(), ReadErrorKind::Invalid);
/// assert!(matches!(&why, ReadError::Invalid(words) if words.ends_with("at byte 6")));
/// let words: String = why.into();
/// assert_eq!(words, "a value expected at byte 6");
/// let refused = ReadError::from(Refused::Memory { bytes: 4096 });
/// assert_eq!(refused.kind(), ReadErrorKind::Memory);
/// assert_eq!(refused.to_string(), "the system refused 4096 bytes of memory");
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// What breaks, and where, or the setting the reading does not take, in
    /// words.
    Invalid(String),
    /// What the system refused the reading, `refused`, and the reading's
    /// `words`: what it was doing and where it was when the system refused
    /// it, and every way a lens expression tried. The words are what the
    /// error displays.
    Refused { refused: Refused, words: String },
}

/// Which of three a [`ReadError`] is, for a caller that answers each its
/// own way, as the Python binding raises its own exception for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadErrorKind {
    /// The bytes break the format, or a setting is not taken.
    Invalid,
    /// The system refused memory.
    Memory,
    /// The system refused the spill store, a spill file or its folder.
    Store,
}

impl ReadError {
    /// Which of three this is.
    #[must_use]
    pub fn kind(&self) -> ReadErrorKind {
        match self {
            ReadError::Invalid(_) => ReadErrorKind::Invalid,
            ReadError::Refused { refused: Refused::Memory { .. }, .. } => ReadErrorKind::Memory,
            ReadError::Refused { refused: Refused::Store { .. }, .. } => ReadErrorKind::Store,
        }
    }
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Invalid(why) => f.write_str(why),
            ReadError::Refused { words, .. } => f.write_str(words),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<String> for ReadError {
    /// The words as [`ReadError::Invalid`].
    fn from(why: String) -> ReadError {
        ReadError::Invalid(why)
    }
}

impl From<&str> for ReadError {
    /// The words as [`ReadError::Invalid`].
    fn from(why: &str) -> ReadError {
        ReadError::Invalid(why.to_string())
    }
}

impl From<Refused> for ReadError {
    /// The refusal, its own words the reading's.
    fn from(refused: Refused) -> ReadError {
        ReadError::Refused { words: refused.to_string(), refused }
    }
}

impl From<ReadError> for String {
    /// The error in words, as it displays.
    fn from(error: ReadError) -> String {
        match error {
            ReadError::Invalid(why) => why,
            ReadError::Refused { words, .. } => words,
        }
    }
}

impl ReadError {
    /// The error with its words made by `words` from the words it has, as a
    /// reader puts the place it was reading before a part's words; what the
    /// system refused, where it refused something, stays.
    #[must_use]
    pub(crate) fn reworded(self, words: impl FnOnce(String) -> String) -> ReadError {
        match self {
            ReadError::Invalid(why) => ReadError::Invalid(words(why)),
            ReadError::Refused { refused, words: had } => ReadError::Refused { refused, words: words(had) },
        }
    }
}

/// Grows `vector` to room for `more` elements past its length, as a vector
/// grows: to that alone where `exact`, else to twice its room where that is
/// more, and to no fewer than eight elements of a byte, four of up to a
/// kilobyte or one of more. A vector with the room already is left as it
/// is.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room, with the vector
/// as it was.
pub(crate) fn grow<T>(vector: &mut Vec<T>, more: usize, exact: bool) -> Result<(), Refused> {
    let (len, room, size) = (vector.len(), vector.capacity(), size_of::<T>());
    let Some(needed) = len.checked_add(more) else {
        return Err(Refused::Memory { bytes: usize::MAX });
    };
    if needed <= room {
        return Ok(());
    }
    let least = match size {
        1 => 8,
        2..=1024 => 4,
        _ => 1,
    };
    let wanted = if exact { needed } else { needed.max(room.saturating_mul(2)).max(least) };
    #[cfg(test)]
    if VECTOR_CEILING.get().is_some_and(|most| wanted.saturating_mul(size) > most) {
        return Err(Refused::Memory { bytes: wanted.saturating_mul(size) });
    }
    if vector.try_reserve_exact(wanted - len).is_err() {
        return Err(Refused::Memory { bytes: wanted.saturating_mul(size) });
    }
    Ok(())
}

/// `len` zero bytes in a vector whose room is those bytes, made as
/// `vec![0u8; len]` makes them: one call for memory the allocator gives
/// zeroed, where room reserved and then filled with zeros would have every
/// byte written a second time. In a test, more bytes than the [`Ceiling`] its
/// thread holds are refused, as a system with no more memory refuses them.
///
/// # Errors
///
/// [`Refused::Memory`], the `len` bytes, where the system refuses them or they
/// are more than one allocation may be.
pub(crate) fn zeroed(len: usize) -> Result<Vec<u8>, Refused> {
    if len == 0 {
        return Ok(Vec::new());
    }
    let refused = Refused::Memory { bytes: len };
    #[cfg(test)]
    if CEILING.get().is_some_and(|most| len > most) {
        return Err(refused);
    }
    let layout = match std::alloc::Layout::array::<u8>(len) {
        Ok(layout) => layout,
        Err(_more_than_an_allocation_may_be) => return Err(refused),
    };
    // SAFETY: the layout's size, `len` bytes, is not zero.
    let place = unsafe { std::alloc::alloc_zeroed(layout) };
    if place.is_null() {
        return Err(refused);
    }
    // SAFETY: the global allocator gave `place` for `layout`, `len` bytes
    // aligned as a byte is, which is the room of a vector of `len` bytes; all
    // `len` are zero, so written; and the vector takes the only pointer to
    // them, which it gives back to the allocator with that layout.
    Ok(unsafe { Vec::from_raw_parts(place, len, len) })
}

/// Why a structure could not be stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SpillError {
    /// What the system refused: the memory for a store in memory, or a spill
    /// file it would not make, write or read.
    Refused(Refused),
    /// A cut made `made` records of a structure its count gave as `counted`.
    Count { counted: usize, made: usize },
    /// A setting the reading does not take, in words.
    Setting(String),
}

impl fmt::Display for SpillError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpillError::Refused(refused) => refused.fmt(f),
            SpillError::Count { counted, made } => write!(f, "{made} records were made where the count gave {counted}"),
            SpillError::Setting(why) => f.write_str(why),
        }
    }
}

impl From<SpillError> for String {
    /// The error in words, as it displays, for a reading that says why it
    /// stopped in words alone.
    fn from(error: SpillError) -> String {
        error.to_string()
    }
}

impl From<SpillError> for ReadError {
    /// What the system refused as [`ReadError::Refused`], its own words the
    /// reading's, and the rest in words.
    fn from(error: SpillError) -> ReadError {
        match error {
            SpillError::Refused(refused) => ReadError::from(refused),
            other => ReadError::Invalid(other.to_string()),
        }
    }
}

/// The spill file at `path` the system would not make, write or read, `why`
/// saying what it answered.
fn store_refused(path: &Path, why: impl Into<String>) -> SpillError {
    SpillError::Refused(Refused::Store { path: path.to_path_buf(), why: why.into() })
}

/// What an array error says, in words.
fn array_why(error: &ArrayError) -> String {
    match error {
        ArrayError::IoError(kind) => kind.to_string(),
        other => format!("{other:?}"),
    }
}

/// Records in a `SharedArray` file, which is removed when this is dropped,
/// or when the process ends without dropping it.
struct Spilled<T> {
    /// The array, held until the drop closes it.
    array: Option<SharedArray>,
    /// On Windows, a handle that removes the file when it closes, as the
    /// process's end closes it; elsewhere the name is removed once the file
    /// is mapped, and this is `None`.
    removal: Option<std::fs::File>,
    path: PathBuf,
    len: usize,
    records: PhantomData<T>,
}

impl<T: Record> Spilled<T> {
    /// A new file in `folder` for `len` records, zeroed, its disk reserved
    /// before a record is written, named and made by [`new_file`]. With
    /// [`Spilled::adopt`] for bytes, the one way a spilled file is made, so
    /// every one holds a [`Record`] type.
    fn create(folder: &Path, len: usize) -> Result<Spilled<T>, SpillError> {
        let stride = u32::try_from(size_of::<T>()).expect("a record is a few bytes");
        // The file's size, worked in 64 bits and refused where the array,
        // which works the same size out in `usize`, could not count it.
        let bytes = (len as u64)
            .checked_mul(u64::from(stride))
            .and_then(|records| records.checked_add(subetha_cxc::shared_array::ARRAY_DATA_OFFSET as u64));
        // Where `usize` has 32 bits, a store past 4 GiB does not fit one.
        #[cfg(target_pointer_width = "32")]
        let bytes = bytes.filter(|&bytes| bytes <= u64::from(u32::MAX));
        let bytes = bytes.ok_or_else(|| store_refused(folder, format!("{len} records of {stride} bytes, more than this target's address space maps")))?;
        let (path, made) = new_file(folder)?;
        let mut spilled = Spilled { array: None, removal: None, path, len, records: PhantomData };
        crate::host::reserve(&made, bytes).map_err(|why| store_refused(&spilled.path, why))?;
        drop(made);
        let array = SharedArray::create(&spilled.path, len as u64, stride).map_err(|e| store_refused(&spilled.path, array_why(&e)))?;
        spilled.array = Some(array);
        spilled.removal = remove_when_closed(&spilled.path).map_err(|why| store_refused(&spilled.path, why))?;
        Ok(spilled)
    }

    /// The record at `index`, which a writer has written.
    fn record(&self, index: usize) -> &T {
        let bytes = self.array().get(index as u64).expect("an index inside the array");
        // SAFETY: the record at `index` was written through `Record::encode`.
        unsafe { &cast::<T>(bytes, 1)[0] }
    }

    /// Writes `record` at `index`, `scratch` holding its bytes on the way.
    fn write(&mut self, index: usize, record: &T, scratch: &mut [u8]) {
        scratch.fill(0);
        record.encode(scratch);
        self.array_mut().set(index as u64, scratch).expect("a record of the array's stride, inside its length");
    }
}

impl Spilled<u8> {
    /// A new file in `folder` holding the bytes of `head`, then every byte
    /// `rest` gives to its end, adopted as an array of bytes: written with
    /// plain writes after the array's header, which report a full disk as
    /// an error, then mapped. `None`, the file removed, where there was no
    /// byte to hold.
    fn adopt(folder: &Path, head: &[&[u8]], rest: &mut dyn std::io::Read) -> Result<Option<Spilled<u8>>, SpillError> {
        use std::io::Write;
        let (path, file) = new_file(folder)?;
        let mut spilled = Spilled { array: None, removal: None, path, len: 0, records: PhantomData };
        let fail = |path: &Path, e: std::io::Error| store_refused(path, e.to_string());
        let mut out = std::io::BufWriter::with_capacity(1 << 20, file);
        out.write_all(&[0u8; subetha_cxc::shared_array::ARRAY_DATA_OFFSET]).map_err(|e| fail(&spilled.path, e))?;
        let mut len = 0u64;
        for part in head {
            out.write_all(part).map_err(|e| fail(&spilled.path, e))?;
            len += part.len() as u64;
        }
        len += std::io::copy(rest, &mut out).map_err(|e| fail(&spilled.path, e))?;
        out.flush().map_err(|e| fail(&spilled.path, e))?;
        drop(out);
        if len == 0 {
            return Ok(None);
        }
        spilled.len = usize::try_from(len).expect("the bytes of one input fit the address space");
        let array = SharedArray::create(&spilled.path, len, 1).map_err(|e| store_refused(&spilled.path, array_why(&e)))?;
        spilled.array = Some(array);
        spilled.removal = remove_when_closed(&spilled.path).map_err(|why| store_refused(&spilled.path, why))?;
        Ok(Some(spilled))
    }
}

/// A new file in `folder`, its name the process's id and a number no other
/// spill of the process takes, made new so no file already there is read.
fn new_file(folder: &Path) -> Result<(PathBuf, std::fs::File), SpillError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let path = folder.join(format!("trex-spill-{}-{}.bin", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(store_refused(&path, e.to_string())),
        }
    }
}

impl<T> Spilled<T> {
    fn array(&self) -> &SharedArray {
        self.array.as_ref().expect("the array is held until the drop")
    }

    fn array_mut(&mut self) -> &mut SharedArray {
        self.array.as_mut().expect("the array is held until the drop")
    }

    /// The first `len` records, once a writer has written them.
    fn prefix(&self, len: usize) -> &[T] {
        let bytes = &self.array().as_slice()[..len * size_of::<T>()];
        // SAFETY: a spilled file is made only by `create`, for a `Record`
        // type, and the caller has written its first `len` records through
        // `Record::encode`.
        unsafe { cast(bytes, len) }
    }

    /// Every record, once a writer has written them all.
    fn records(&self) -> &[T] {
        // SAFETY: a spilled file is made only by `create`, for a `Record`
        // type, and a store holds one only once every record of it was
        // written through `Record::encode`.
        unsafe { cast(self.array().as_slice(), self.len) }
    }
}

impl<T> Drop for Spilled<T> {
    fn drop(&mut self) {
        // The array is closed before the handle that removes its file, so no
        // mapping holds the file when it goes.
        drop(self.array.take());
        drop(self.removal.take());
        match std::fs::remove_file(&self.path) {
            // The file went as its handles closed, or its name went once it
            // was mapped.
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Ok(()) => {}
            Err(why) => crate::message::say(format_args!("trex spill: could not remove {}: {why}", self.path.display())),
        }
    }
}

/// Arranges for the file at `path`, which an array maps, to be removed when
/// the last handle to it closes, which the process's end does too: on
/// Windows a handle opened to delete the file on close, for the store to
/// hold; elsewhere the name is removed now, and the mapping keeps the bytes.
#[cfg(windows)]
fn remove_when_closed(path: &Path) -> Result<Option<std::fs::File>, String> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    const SHARE_READ_WRITE_DELETE: u32 = 0x0000_0007;
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    let removal = OpenOptions::new().access_mode(DELETE).share_mode(SHARE_READ_WRITE_DELETE).custom_flags(DELETE_ON_CLOSE).open(path);
    removal.map(Some).map_err(|e| format!("could not open it to be removed on close: {e}"))
}

/// Arranges for the file at `path`, which an array maps, to be removed when
/// the last handle to it closes, which the process's end does too: on
/// Windows a handle opened to delete the file on close, for the store to
/// hold; elsewhere the name is removed now, and the mapping keeps the bytes.
#[cfg(not(windows))]
fn remove_when_closed(path: &Path) -> Result<Option<std::fs::File>, String> {
    std::fs::remove_file(path).map(|()| None).map_err(|e| format!("could not remove its name: {e}"))
}

/// Records in memory, or in a spilled file read in place: a slice either
/// way. Every clone of a store reads the same records, so a clone copies
/// none of them.
pub struct Store<T> {
    held: Held<T>,
}

enum Held<T> {
    Memory(Arc<Vec<T>>),
    Spilled(Arc<Spilled<T>>),
}

impl<T> Store<T> {
    /// Whether the records are in a spilled file.
    #[must_use]
    pub fn is_spilled(&self) -> bool {
        matches!(self.held, Held::Spilled(_))
    }

    /// The file the records are spilled to, where they are spilled.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        match &self.held {
            Held::Memory(_) => None,
            Held::Spilled(file) => Some(&file.path),
        }
    }
}

impl<T> Store<T> {
    /// The records, in order.
    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        match &self.held {
            Held::Memory(records) => records,
            Held::Spilled(file) => file.records(),
        }
    }
}

impl<T> Deref for Store<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T> From<Vec<T>> for Store<T> {
    fn from(records: Vec<T>) -> Store<T> {
        Store { held: Held::Memory(Arc::new(records)) }
    }
}

impl<T> Default for Store<T> {
    /// No records.
    fn default() -> Store<T> {
        Store::from(Vec::new())
    }
}

impl<T> Clone for Store<T> {
    fn clone(&self) -> Store<T> {
        let held = match &self.held {
            Held::Memory(records) => Held::Memory(Arc::clone(records)),
            Held::Spilled(file) => Held::Spilled(Arc::clone(file)),
        };
        Store { held }
    }
}

impl<T: fmt::Debug> fmt::Debug for Store<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.as_slice()).finish()
    }
}

/// Two stores are equal when they hold equal records, in memory or spilled.
impl<T: PartialEq> PartialEq for Store<T> {
    fn eq(&self, other: &Store<T>) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<T: Eq> Eq for Store<T> {}

// SAFETY: a byte is plain data of one byte, and `encode` writes it.
unsafe impl Record for u8 {
    fn encode(&self, bytes: &mut [u8]) {
        bytes[0] = *self;
    }
}

// SAFETY: a `u16` is plain data of two bytes, and `encode` writes them.
unsafe impl Record for u16 {
    fn encode(&self, bytes: &mut [u8]) {
        bytes.copy_from_slice(&self.to_ne_bytes());
    }
}

// SAFETY: a `u32` is plain data of four bytes, and `encode` writes them.
unsafe impl Record for u32 {
    fn encode(&self, bytes: &mut [u8]) {
        bytes.copy_from_slice(&self.to_ne_bytes());
    }
}

// SAFETY: a `u64` is plain data of eight bytes, and `encode` writes them.
unsafe impl Record for u64 {
    fn encode(&self, bytes: &mut [u8]) {
        bytes.copy_from_slice(&self.to_ne_bytes());
    }
}

// SAFETY: an `i64` is plain data of eight bytes, and `encode` writes them.
unsafe impl Record for i64 {
    fn encode(&self, bytes: &mut [u8]) {
        bytes.copy_from_slice(&self.to_ne_bytes());
    }
}

/// The bytes a reading reads: in memory, copied once into a spill file and
/// read in place, or in the address space a decoder reserved and made them
/// in; a slice every way, which every clone shares. They can be a range of a
/// larger input's bytes, as an archive member's are of its archive's, and share
/// the memory with it.
#[derive(Clone)]
pub struct Bytes {
    held: Holding,
    /// Where these bytes start in the held ones.
    from: usize,
    /// How many bytes these are.
    len: usize,
}

/// Where a reading's bytes are held. A clone shares the holding and copies
/// no byte.
#[derive(Clone)]
enum Holding {
    /// In a vector, or in a spill file read in place.
    Stored(Arc<Store<u8>>),
    /// In the reserved address space a decoder made them in, handed over by
    /// its [`Buffer`].
    Reserved(Arc<Region>),
}

impl Bytes {
    /// Every byte of `held`.
    fn whole(held: Holding) -> Bytes {
        let len = held.as_slice().len();
        Bytes { held, from: 0, len }
    }

    /// The bytes in the range `run` of these, counted from the first of them,
    /// with no copy: the two share the memory or the file, which is kept as long
    /// as any range of it is in use.
    ///
    /// # Panics
    ///
    /// Panics where `run` ends before it starts, or past the last byte.
    #[must_use]
    pub(crate) fn run(&self, run: Range<usize>) -> Bytes {
        assert!(run.start <= run.end && run.end <= self.len, "a run {run:?} of {} bytes", self.len);
        Bytes { held: self.held.clone(), from: self.from + run.start, len: run.end - run.start }
    }

    /// A copy of `bytes`: in memory, or in a spill file where the system
    /// refuses the memory for it.
    ///
    /// # Errors
    ///
    /// The system refuses the memory, and the spill file could not be made or
    /// written.
    pub(crate) fn copied(bytes: &[u8]) -> Result<Bytes, String> {
        let mut held = Vec::new();
        match grow(&mut held, bytes.len(), true) {
            Ok(()) => {
                held.extend_from_slice(bytes);
                Ok(Bytes::from(held))
            }
            Err(refused) => {
                crate::trace::event(format_args!("a copy of bytes: {refused}; it goes to a spill file"));
                Bytes::spilled(bytes, bytes.len() as u64)
            }
        }
    }

    /// Every byte `reader` gives to its end, `len` of them, in a spill file.
    ///
    /// # Errors
    ///
    /// The reader's error, or a spill file that could not be made or written.
    pub(crate) fn spilled(reader: impl std::io::Read, len: u64) -> Result<Bytes, String> {
        Bytes::read(reader, Some(len), &Placement::Spill(Placement::Measured.spill_folder()))
    }

    /// Whether the bytes are in a spill file.
    #[must_use]
    pub fn is_spilled(&self) -> bool {
        match &self.held {
            Holding::Stored(store) => store.is_spilled(),
            Holding::Reserved(_) => false,
        }
    }

    /// The bytes, in order.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.held.as_slice()[self.from..self.from + self.len]
    }

    /// Whether `self` and `other` are the same range of the same memory or file,
    /// and so the same bytes without a comparison.
    fn shares(&self, other: &Bytes) -> bool {
        let one_holding = match (&self.held, &other.held) {
            (Holding::Stored(a), Holding::Stored(b)) => Arc::ptr_eq(a, b),
            (Holding::Reserved(a), Holding::Reserved(b)) => Arc::ptr_eq(a, b),
            (Holding::Stored(_), Holding::Reserved(_)) | (Holding::Reserved(_), Holding::Stored(_)) => false,
        };
        one_holding && self.from == other.from && self.len == other.len
    }
}

impl Holding {
    /// Every byte held, in order.
    fn as_slice(&self) -> &[u8] {
        match self {
            Holding::Stored(store) => store.as_slice(),
            Holding::Reserved(region) => region.as_slice(),
        }
    }
}

impl Deref for Bytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl From<Vec<u8>> for Bytes {
    fn from(bytes: Vec<u8>) -> Bytes {
        Bytes::whole(Holding::Stored(Arc::new(Store::from(bytes))))
    }
}

impl From<&[u8]> for Bytes {
    fn from(bytes: &[u8]) -> Bytes {
        Bytes::from(bytes.to_vec())
    }
}

impl Default for Bytes {
    /// No bytes.
    fn default() -> Bytes {
        Bytes::from(Vec::new())
    }
}

/// The bytes as a byte slice prints them.
impl fmt::Debug for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self[..], f)
    }
}

impl PartialEq for Bytes {
    fn eq(&self, other: &Bytes) -> bool {
        self.shares(other) || self[..] == other[..]
    }
}

impl Eq for Bytes {}

impl PartialEq<[u8]> for Bytes {
    fn eq(&self, other: &[u8]) -> bool {
        self[..] == *other
    }
}

impl PartialEq<&[u8]> for Bytes {
    fn eq(&self, other: &&[u8]) -> bool {
        self[..] == **other
    }
}

impl<const N: usize> PartialEq<[u8; N]> for Bytes {
    fn eq(&self, other: &[u8; N]) -> bool {
        self[..] == other[..]
    }
}

impl<const N: usize> PartialEq<&[u8; N]> for Bytes {
    fn eq(&self, other: &&[u8; N]) -> bool {
        self[..] == other[..]
    }
}

impl PartialEq<Vec<u8>> for Bytes {
    fn eq(&self, other: &Vec<u8>) -> bool {
        self[..] == other[..]
    }
}

/// The bytes a [`Region`] backs with memory at a time as its bytes are
/// written. Over gzip files that decode in one to forty milliseconds, round
/// by round against the same decode into a vector of the exact size: 64 KiB
/// at a time read 1.02 to 1.10 of the time on the smallest, 4 MiB held up to
/// 1.36 of the memory, and 1 MiB read 0.99 to 1.05 and held 1.01 to 1.09.
pub(crate) const REGION_STEP: usize = 1 << 20;

/// Address space reserved for a run of bytes, backed by memory a megabyte at
/// a time as the bytes are written and given back when this is dropped. The
/// bytes never move, and what is reserved and not yet backed counts against
/// no memory. One owner holds a region; its first `len` bytes are written.
struct Region {
    start: NonNull<u8>,
    /// How many bytes are written, from `start`.
    len: usize,
    /// How many bytes memory backs, from `start`: a whole number of pages.
    backed: usize,
    /// How many addresses are reserved, from `start`: a whole number of
    /// steps.
    reserved: usize,
}

// SAFETY: a region owns its addresses alone, as a vector owns its
// allocation, and its bytes are plain data, so it may move to another thread.
unsafe impl Send for Region {}

// SAFETY: a shared region is only read, and its bytes are plain data.
unsafe impl Sync for Region {}

impl Region {
    /// A region of no bytes with addresses for `most` of them, rounded up to
    /// a whole number of steps, none backed yet. `None` where `most` is 0 or
    /// too many to round up, or the system has no such stretch to give.
    fn reserve(most: usize) -> Option<Region> {
        let reserved = most.checked_next_multiple_of(REGION_STEP)?;
        let start = crate::host::addresses::reserve(reserved)?;
        Some(Region { start, len: 0, backed: 0, reserved })
    }

    /// Backs the first `needed` bytes with memory, to the next whole step;
    /// false, with nothing changed, where `needed` is past the reservation.
    ///
    /// # Errors
    ///
    /// [`Refused::Memory`] where the system has no memory to back the
    /// steps, with nothing changed.
    fn back(&mut self, needed: usize) -> Result<bool, Refused> {
        if needed <= self.backed {
            return Ok(true);
        }
        if needed > self.reserved {
            return Ok(false);
        }
        // The reservation is a whole number of steps, so the next whole step
        // past `needed` is inside it.
        let to = needed.next_multiple_of(REGION_STEP);
        // SAFETY: `start` is this region's reservation, and `backed` and
        // `to` are whole pages inside it, in order: a step is a whole number
        // of pages.
        if !unsafe { backs(self.start, self.backed, to) } {
            return Err(Refused::Memory { bytes: to - self.backed });
        }
        self.backed = to;
        Ok(true)
    }

    /// Takes back the memory past the bytes written, to the page. The
    /// addresses stay reserved.
    fn trim(&mut self) {
        let Some(page) = page() else {
            return;
        };
        let kept = self.len.next_multiple_of(page);
        // SAFETY: `start` is this region's reservation, `kept` and `backed`
        // are whole pages inside it, and no byte past `len` is read or
        // written until it is backed again.
        if kept < self.backed && unsafe { crate::host::addresses::unback(self.start, kept, self.backed) } {
            self.backed = kept;
        }
    }

    /// The bytes written.
    fn as_slice(&self) -> &[u8] {
        // SAFETY: the first `len` bytes are written, inside the backed part
        // of the reservation, and the slice borrows the region.
        unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.len) }
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        // SAFETY: `start` is this region's reservation of `reserved`
        // addresses, and nothing reads it after its one owner is dropped.
        if !unsafe { crate::host::addresses::release(self.start, self.reserved) } {
            crate::message::say(format_args!(
                "trex spill: could not give back {} reserved bytes: {}",
                self.reserved,
                std::io::Error::last_os_error()
            ));
        }
    }
}

/// Whether the system backs the addresses from `from` to `to` bytes past
/// `start` with memory. In a test, a region is backed no further than the
/// ceiling its thread holds, where it holds one.
///
/// # Safety
///
/// As [`crate::host::addresses::back`].
unsafe fn backs(start: NonNull<u8>, from: usize, to: usize) -> bool {
    #[cfg(test)]
    if CEILING.get().is_some_and(|most| to > most) {
        return false;
    }
    // SAFETY: the caller's contract is this function's.
    unsafe { crate::host::addresses::back(start, from, to) }
}

#[cfg(test)]
thread_local! {
    /// The most bytes from its start a region of this thread is backed to,
    /// and the most zero bytes [`zeroed`] makes it, where a [`Ceiling::at`]
    /// is held.
    static CEILING: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// The most bytes a vector of this thread grows to through [`grow`],
    /// which a buffer's vector grows through too, where a
    /// [`Ceiling::vectors`] is held.
    static VECTOR_CEILING: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// While held, a ceiling on the memory a test's thread is given, refused
/// past it as a system with no more memory refuses it; dropped, the thread
/// is given what the system gives. The tests of a reading the system refuses
/// hold one: [`Ceiling::at`] over regions and zeroed bytes, or
/// [`Ceiling::vectors`] over vectors.
#[cfg(test)]
pub(crate) struct Ceiling {
    /// Whether this ceiling is over vectors, not regions.
    vectors: bool,
}

#[cfg(test)]
impl Ceiling {
    /// A region of this thread is backed to no more than `most` bytes from
    /// its start, and more than `most` zero bytes are refused of [`zeroed`];
    /// a vector grows as the system lets it.
    #[must_use]
    pub(crate) fn at(most: usize) -> Ceiling {
        CEILING.set(Some(most));
        Ceiling { vectors: false }
    }

    /// A vector of this thread that [`grow`] would give room for more than
    /// `most` bytes is refused, a buffer's vector with it; every such vector
    /// of the thread, not one alone, so a test holds it around one reading,
    /// with a `most` past the reading's other vectors.
    #[must_use]
    pub(crate) fn vectors(most: usize) -> Ceiling {
        VECTOR_CEILING.set(Some(most));
        Ceiling { vectors: true }
    }
}

#[cfg(test)]
impl Drop for Ceiling {
    fn drop(&mut self) {
        if self.vectors {
            VECTOR_CEILING.set(None);
        } else {
            CEILING.set(None);
        }
    }
}

/// The bytes of a page of the host's memory, read on first need and kept for
/// the process, or `None` where the host does not say, which is said once.
/// Two first callers at once may each read it; one answer is kept.
fn page() -> Option<usize> {
    static PAGE: crate::set_once::SetOnce<Option<usize>> = crate::set_once::SetOnce::new();
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    *PAGE.get_or_build(|| {
        // Miri runs no call into the system; its stretches are the
        // allocator's, which a page of any size fits.
        if cfg!(miri) {
            return Some(4096);
        }
        match crate::host::page_size() {
            Ok(bytes) => Some(bytes),
            Err(why) => {
                if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    crate::message::say(format_args!("trex spill: the page size could not be read ({why}), so a region keeps the memory past its bytes"));
                }
                None
            }
        }
    })
}

/// A run of bytes that one owner holds and grows: what a decoder makes its
/// output in. The bytes are in a vector, or in address space reserved ahead
/// and backed by memory as they are written, which never moves them. Either
/// way a buffer reads as a slice and is pushed to, cut and written in place
/// as a `Vec<u8>` is, and a clone of it is a copy. [`Bytes`] takes one by
/// move, with no copy.
///
/// ```
/// use trex::spill::Buffer;
///
/// let mut made = Buffer::new();
/// made.extend_from_slice(b"hello");
/// made.push(b'!');
/// made[0] = b'H';
/// assert_eq!(made, b"Hello!");
/// made.truncate(5);
/// assert_eq!(made.into_vec(), b"Hello");
/// ```
pub struct Buffer {
    /// The first byte: the vector's, as of its last growth, or the region's.
    start: NonNull<u8>,
    /// How many bytes are written, from `start`.
    len: usize,
    /// How many bytes have room, from `start`: the vector's capacity, or
    /// what the region has backed.
    room: usize,
    /// Where the bytes are in a vector, how many bytes to reserve address
    /// space for and move them into, once, when the vector would grow to
    /// [`REGION_STEP`] bytes or more; 0 where they stay in the vector.
    most: usize,
    backing: Backing,
}

/// Where a buffer's bytes are. The vector's and the region's own lengths are
/// set when the buffer grows them or hands them over; until then the
/// buffer's `len` is the count written.
enum Backing {
    Vector(Vec<u8>),
    Reserved(Region),
}

// SAFETY: a buffer owns its bytes alone, in a vector or a region, both of
// which may move to another thread.
unsafe impl Send for Buffer {}

// SAFETY: a shared buffer is only read, and its bytes are plain data.
unsafe impl Sync for Buffer {}

impl Buffer {
    /// A buffer of no bytes and no room, in a vector.
    #[must_use]
    pub fn new() -> Buffer {
        Buffer::from(Vec::new())
    }

    /// A buffer of no bytes with room for `room` of them, in a vector.
    #[must_use]
    pub fn with_capacity(room: usize) -> Buffer {
        Buffer::from(Vec::with_capacity(room))
    }

    /// A buffer of no bytes in address space reserved for up to `most` of
    /// them, none backed by memory yet: memory backs them a megabyte at a
    /// time as they are written, and they never move. `None` where `most`
    /// is 0 or the system has no such stretch of addresses to give.
    #[must_use]
    pub(crate) fn reserved(most: usize) -> Option<Buffer> {
        let region = Region::reserve(most)?;
        Some(Buffer { start: region.start, len: 0, room: 0, most: 0, backing: Backing::Reserved(region) })
    }

    /// Has the bytes, where they are in a vector, move into address space
    /// reserved for `most` of them when the vector would grow to
    /// [`REGION_STEP`] bytes or more, once, so a run that outgrows a
    /// megabyte is not copied again each time its room doubles. They stay
    /// in the vector where `most` is under a step, or the system has no such
    /// stretch of addresses to give.
    pub(crate) fn move_at_a_step(&mut self, most: usize) {
        if matches!(self.backing, Backing::Vector(_)) {
            self.most = most;
        }
    }

    /// Whether the bytes are in reserved address space.
    #[must_use]
    pub(crate) fn is_reserved(&self) -> bool {
        matches!(self.backing, Backing::Reserved(_))
    }

    /// How many bytes have room before more must be made.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.room
    }

    /// The bytes written, in order.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        // SAFETY: the first `len` bytes from `start` are written, inside the
        // room, and the slice borrows the buffer.
        unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.len) }
    }

    /// The bytes written, to change in place.
    #[must_use]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: as in `as_slice`, and the buffer is borrowed alone.
        unsafe { std::slice::from_raw_parts_mut(self.start.as_ptr(), self.len) }
    }

    /// Appends `byte`.
    #[inline]
    pub fn push(&mut self, byte: u8) {
        if self.len == self.room {
            self.make_room(1, false);
        }
        // SAFETY: `len < room`, so the place is inside the room.
        unsafe { self.start.as_ptr().add(self.len).write(byte) };
        self.len += 1;
    }

    /// Appends `bytes`, by one copy.
    #[inline]
    pub fn extend_from_slice(&mut self, bytes: &[u8]) {
        if self.room - self.len < bytes.len() {
            self.make_room(bytes.len(), false);
        }
        // SAFETY: the `bytes.len()` places from `len` are inside the room,
        // and `bytes` is borrowed apart from this buffer.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.start.as_ptr().add(self.len), bytes.len()) };
        self.len += bytes.len();
    }

    /// [`Buffer::extend_from_slice`], or what the system refused, with
    /// nothing appended.
    ///
    /// # Errors
    ///
    /// [`Refused::Memory`] where the system refuses the memory for the room.
    #[inline]
    pub(crate) fn try_extend_from_slice(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        if self.room - self.len < bytes.len() {
            self.try_make_room(bytes.len(), false)?;
        }
        // SAFETY: as in `extend_from_slice`.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.start.as_ptr().add(self.len), bytes.len()) };
        self.len += bytes.len();
        Ok(())
    }

    /// Makes room for `more` bytes past the length, and for more than that
    /// where the bytes are in a vector, as a vector grows. Where the system
    /// refuses the memory the process ends, as it does where a vector cannot
    /// grow; [`Buffer::try_reserve`] says so instead.
    pub fn reserve(&mut self, more: usize) {
        if self.room - self.len < more {
            self.make_room(more, false);
        }
    }

    /// Makes room for `more` bytes past the length and, where the bytes are
    /// in a vector, for no more than the allocator gives with that. Where the
    /// system refuses the memory the process ends, as it does where a vector
    /// cannot grow; [`Buffer::try_reserve_exact`] says so instead.
    pub fn reserve_exact(&mut self, more: usize) {
        if self.room - self.len < more {
            self.make_room(more, true);
        }
    }

    /// Makes room for `more` bytes past the length, as [`Buffer::reserve`]
    /// does, or says what the system refused.
    ///
    /// # Errors
    ///
    /// [`Refused::Memory`] where the system refuses the memory, with the
    /// bytes and the room as they were.
    pub fn try_reserve(&mut self, more: usize) -> Result<(), Refused> {
        if self.room - self.len < more {
            return self.try_make_room(more, false);
        }
        Ok(())
    }

    /// Makes room for `more` bytes past the length, as
    /// [`Buffer::reserve_exact`] does, or says what the system refused.
    ///
    /// # Errors
    ///
    /// [`Refused::Memory`] where the system refuses the memory, with the
    /// bytes and the room as they were.
    pub fn try_reserve_exact(&mut self, more: usize) -> Result<(), Refused> {
        if self.room - self.len < more {
            return self.try_make_room(more, true);
        }
        Ok(())
    }

    /// Cuts the buffer to its first `len` bytes; a buffer no longer than
    /// that is left as it is. The room stays.
    pub fn truncate(&mut self, len: usize) {
        if len < self.len {
            self.len = len;
        }
    }

    /// Cuts the buffer to no bytes. The room stays.
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// The bytes as a vector: the vector itself where they are in one, and a
    /// copy where they are in reserved address space, which is then given
    /// back.
    #[must_use]
    pub fn into_vec(self) -> Vec<u8> {
        let Buffer { len, backing, .. } = self;
        match backing {
            Backing::Vector(mut vector) => {
                // SAFETY: the first `len` bytes are written, inside the
                // vector's capacity.
                unsafe { vector.set_len(len) };
                vector
            }
            Backing::Reserved(mut region) => {
                region.len = len;
                region.as_slice().to_vec()
            }
        }
    }

    /// Gives back the memory past the bytes written where they are in
    /// reserved address space, to the page; a vector keeps its room.
    pub(crate) fn trim(&mut self) {
        if let Backing::Reserved(region) = &mut self.backing {
            region.len = self.len;
            region.trim();
            self.room = region.backed;
        }
    }

    /// Makes room for `more` bytes past the length, as
    /// [`Buffer::try_make_room`] does; where the system refuses the memory
    /// the process ends, as it does where a vector cannot grow.
    #[cold]
    #[inline(never)]
    fn make_room(&mut self, more: usize, exact: bool) {
        if let Err(refused) = self.try_make_room(more, exact) {
            refused.end();
        }
    }

    /// Makes room for `more` bytes past the length: the vector grows, as a
    /// vector does or, where `exact`, by what is asked alone; the region
    /// backs its next steps. A vector that is to move at a step and would
    /// grow to one moves into a region instead. A region asked past its
    /// reservation hands its bytes to a vector, which a caller that reserved
    /// enough never sees.
    ///
    /// # Errors
    ///
    /// [`Refused::Memory`] where the system refuses the memory, with the
    /// bytes and the room as they were.
    #[cold]
    #[inline(never)]
    fn try_make_room(&mut self, more: usize, exact: bool) -> Result<(), Refused> {
        let Some(needed) = self.len.checked_add(more) else {
            return Err(Refused::Memory { bytes: usize::MAX });
        };
        // The room a vector grows to: what is asked, or at least twice its
        // room where the growth is not exact, as a vector grows.
        let grown = if exact { needed } else { needed.max(self.room.saturating_mul(2)) };
        if self.most >= needed && grown >= REGION_STEP && self.move_into_a_region(needed) {
            return Ok(());
        }
        let moved = match &mut self.backing {
            Backing::Vector(vector) => {
                // SAFETY: the first `len` bytes are written, inside the
                // vector's capacity.
                unsafe { vector.set_len(self.len) };
                let grew = grow(vector, more, exact);
                self.start = NonNull::new(vector.as_mut_ptr()).expect("a vector's pointer is not null");
                self.room = vector.capacity();
                return grew;
            }
            Backing::Reserved(region) => {
                if region.back(needed)? {
                    self.room = region.backed;
                    return Ok(());
                }
                let mut vector = Vec::new();
                grow(&mut vector, needed.max(self.len.saturating_mul(2)), true)?;
                region.len = self.len;
                vector.extend_from_slice(region.as_slice());
                vector
            }
        };
        *self = Buffer::from(moved);
        Ok(())
    }

    /// Moves the bytes of the vector into address space reserved for `most`
    /// of them, `needed` of it backed, and gives the vector back; whether it
    /// did, which it does not where the system has no such stretch to give.
    #[cold]
    #[inline(never)]
    fn move_into_a_region(&mut self, needed: usize) -> bool {
        let Some(mut region) = Region::reserve(self.most) else {
            return false;
        };
        // The reservation is `most` or more, which is `needed` or more, so
        // the region backs `needed` bytes unless the system refuses the
        // memory; then the bytes stay in the vector, which grows or is
        // refused in its turn, and the region is given back.
        if !matches!(region.back(needed), Ok(true)) {
            return false;
        }
        // SAFETY: the first `len` bytes from `start` are the vector's written
        // bytes; the region backs `needed` bytes from its start, `len` or
        // more, and it is a stretch of its own apart from the vector's.
        unsafe { std::ptr::copy_nonoverlapping(self.start.as_ptr(), region.start.as_ptr(), self.len) };
        self.start = region.start;
        self.room = region.backed;
        self.most = 0;
        self.backing = Backing::Reserved(region);
        true
    }
}

/// A decoder's writer appends to a buffer through its first byte's place,
/// its length and its room, which it keeps as values of its own, and hands
/// the length back.
impl crate::ahead::Sink for Buffer {
    type Item = u8;

    fn parts(&mut self) -> (*mut u8, usize, usize) {
        (self.start.as_ptr(), self.len, self.room)
    }

    unsafe fn grown(&mut self, len: usize, more: usize) -> Result<(*mut u8, usize), Refused> {
        // The first `len` bytes are written, inside the room, by the
        // caller's contract, which is what the buffer's length says.
        self.len = len;
        self.try_make_room(more, false)?;
        Ok((self.start.as_ptr(), self.room))
    }

    unsafe fn written(&mut self, len: usize) {
        // As in `grown`.
        self.len = len;
    }
}

impl From<Vec<u8>> for Buffer {
    /// The vector whole, with no copy.
    fn from(mut vector: Vec<u8>) -> Buffer {
        let start = NonNull::new(vector.as_mut_ptr()).expect("a vector's pointer is not null");
        Buffer { start, len: vector.len(), room: vector.capacity(), most: 0, backing: Backing::Vector(vector) }
    }
}

impl From<&[u8]> for Buffer {
    /// A copy of the bytes.
    fn from(bytes: &[u8]) -> Buffer {
        Buffer::from(bytes.to_vec())
    }
}

impl From<Buffer> for Vec<u8> {
    /// [`Buffer::into_vec`].
    fn from(buffer: Buffer) -> Vec<u8> {
        buffer.into_vec()
    }
}

impl From<Buffer> for Bytes {
    /// The buffer's bytes, by move: its vector, or its region with the
    /// memory past the bytes given back.
    fn from(buffer: Buffer) -> Bytes {
        let Buffer { len, backing, .. } = buffer;
        match backing {
            Backing::Vector(mut vector) => {
                // SAFETY: the first `len` bytes are written, inside the
                // vector's capacity.
                unsafe { vector.set_len(len) };
                Bytes::from(vector)
            }
            Backing::Reserved(_) if len == 0 => Bytes::default(),
            Backing::Reserved(mut region) => {
                region.len = len;
                region.trim();
                Bytes::whole(Holding::Reserved(Arc::new(region)))
            }
        }
    }
}

impl Deref for Buffer {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl DerefMut for Buffer {
    fn deref_mut(&mut self) -> &mut [u8] {
        self.as_mut_slice()
    }
}

impl AsRef<[u8]> for Buffer {
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl Default for Buffer {
    /// No bytes and no room, in a vector.
    fn default() -> Buffer {
        Buffer::new()
    }
}

/// A clone is a copy of the bytes, in a vector of their exact length.
impl Clone for Buffer {
    fn clone(&self) -> Buffer {
        Buffer::from(self.as_slice().to_vec())
    }
}

/// The bytes as a byte slice prints them.
impl fmt::Debug for Buffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_slice(), f)
    }
}

impl Extend<u8> for Buffer {
    /// Appends an iterator's bytes. Where the bytes are in a vector the
    /// vector takes them itself, so an iterator of a known length is
    /// appended as fast as a vector appends it.
    fn extend<I: IntoIterator<Item = u8>>(&mut self, bytes: I) {
        match &mut self.backing {
            Backing::Vector(vector) => {
                // SAFETY: the first `len` bytes are written, inside the
                // vector's capacity.
                unsafe { vector.set_len(self.len) };
                vector.extend(bytes);
                self.start = NonNull::new(vector.as_mut_ptr()).expect("a vector's pointer is not null");
                self.len = vector.len();
                self.room = vector.capacity();
            }
            Backing::Reserved(_) => {
                let bytes = bytes.into_iter();
                self.reserve(bytes.size_hint().0);
                for byte in bytes {
                    self.push(byte);
                }
            }
        }
    }
}

/// Two buffers are equal when they hold equal bytes, in a vector or in
/// reserved address space.
impl PartialEq for Buffer {
    fn eq(&self, other: &Buffer) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for Buffer {}

impl PartialEq<[u8]> for Buffer {
    fn eq(&self, other: &[u8]) -> bool {
        self.as_slice() == other
    }
}

impl PartialEq<&[u8]> for Buffer {
    fn eq(&self, other: &&[u8]) -> bool {
        self.as_slice() == *other
    }
}

impl<const N: usize> PartialEq<[u8; N]> for Buffer {
    fn eq(&self, other: &[u8; N]) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<const N: usize> PartialEq<&[u8; N]> for Buffer {
    fn eq(&self, other: &&[u8; N]) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl PartialEq<Vec<u8>> for Buffer {
    fn eq(&self, other: &Vec<u8>) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl PartialEq<Buffer> for Vec<u8> {
    fn eq(&self, other: &Buffer) -> bool {
        self.as_slice() == other.as_slice()
    }
}

/// Writes a structure of exactly `count` records, into a `Vec` or into a new
/// file in a spill folder, and hands it over as a [`Store`].
pub(crate) struct Writer<T> {
    held: Pending<T>,
    count: usize,
    /// Records offered past `count`, kept out of the store and reported by
    /// [`Writer::finish`].
    over: usize,
}

enum Pending<T> {
    Memory(Vec<T>),
    Spilled { file: Spilled<T>, written: usize, scratch: Vec<u8> },
}

/// An empty vector with room for exactly `count` elements, reserved as
/// [`grow`] reserves it.
///
/// # Errors
///
/// [`Refused::Memory`] where the system refuses the room.
fn reserved<T>(count: usize) -> Result<Vec<T>, SpillError> {
    let mut made = Vec::new();
    grow(&mut made, count, true).map_err(SpillError::Refused)?;
    Ok(made)
}

impl<T: Record> Writer<T> {
    /// A writer of `count` records, in memory or, given a folder, in a new
    /// file there; no file is made for no records.
    ///
    /// # Errors
    ///
    /// The system refused the memory for the records, [`Refused::Memory`],
    /// or the spill file.
    pub(crate) fn new(count: usize, folder: Option<&Path>) -> Result<Writer<T>, SpillError> {
        let held = match folder {
            Some(folder) if count > 0 => Pending::Spilled { file: Spilled::create(folder, count)?, written: 0, scratch: vec![0; size_of::<T>()] },
            _ => Pending::Memory(reserved(count)?),
        };
        Ok(Writer { held, count, over: 0 })
    }

    /// A writer of `count` records, in memory or in the spill folder as
    /// `place` decides for their size.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take, or the system refused the
    /// memory for the records or a spill file.
    pub(crate) fn placed(count: usize, place: &Placement) -> Result<Writer<T>, SpillError> {
        let folder = place.folder_for(count, size_of::<T>())?;
        Writer::new(count, folder.as_deref())
    }

    /// The vector the records go into, with room for every one of them, where they
    /// are kept in memory and none is written yet: filled to the count, it is what
    /// [`Writer::finish`] hands over.
    pub(crate) fn room(&mut self) -> Option<&mut Vec<T>> {
        match &mut self.held {
            Pending::Memory(records) if records.is_empty() => Some(records),
            Pending::Memory(_) | Pending::Spilled { .. } => None,
        }
    }

    /// How many records were offered, past the count included.
    pub(crate) fn len(&self) -> usize {
        let written = match &self.held {
            Pending::Memory(records) => records.len(),
            Pending::Spilled { written, .. } => *written,
        };
        written + self.over
    }

    /// Writes the next record, returning its index; a record past the count
    /// is counted and not kept.
    pub(crate) fn push(&mut self, record: T) -> usize {
        let index = self.len();
        if index >= self.count {
            self.over += 1;
            return index;
        }
        match &mut self.held {
            Pending::Memory(records) => records.push(record),
            Pending::Spilled { file, written, scratch } => {
                file.write(*written, &record, scratch);
                *written += 1;
            }
        }
        index
    }

    /// Takes back every record from `len` on, so the next record is written
    /// at `len`. A spill file keeps its size, and the records taken back are
    /// written over.
    pub(crate) fn truncate(&mut self, len: usize) {
        if len >= self.len() {
            return;
        }
        let kept = len.min(self.count);
        self.over = len - kept;
        match &mut self.held {
            Pending::Memory(records) => records.truncate(kept),
            Pending::Spilled { written, .. } => *written = kept,
        }
    }

    /// The record at `index`, which is written; `None` past the count.
    pub(crate) fn get(&self, index: usize) -> Option<&T> {
        if index >= self.count {
            return None;
        }
        match &self.held {
            Pending::Memory(records) => records.get(index),
            Pending::Spilled { file, written, .. } => {
                assert!(index < *written, "a record is read after it is written");
                Some(file.record(index))
            }
        }
    }

    /// Changes the record at `index`, which is written; nothing past the
    /// count.
    pub(crate) fn update(&mut self, index: usize, change: impl FnOnce(&mut T))
    where
        T: Copy,
    {
        if index >= self.count {
            return;
        }
        match &mut self.held {
            Pending::Memory(records) => change(&mut records[index]),
            Pending::Spilled { file, written, scratch } => {
                assert!(index < *written, "a record is changed after it is written");
                let mut record = *file.record(index);
                change(&mut record);
                file.write(index, &record, scratch);
            }
        }
    }

    /// Puts `record` at `index`, which is written, in place of the record
    /// there; nothing past the count.
    pub(crate) fn set(&mut self, index: usize, record: T) {
        if index >= self.count {
            return;
        }
        match &mut self.held {
            Pending::Memory(records) => records[index] = record,
            Pending::Spilled { file, written, scratch } => {
                assert!(index < *written, "a record is set after it is written");
                file.write(index, &record, scratch);
            }
        }
    }

    /// The store of the records written.
    ///
    /// # Errors
    ///
    /// More or fewer records were offered than the count; a spilled file is
    /// then removed.
    pub(crate) fn finish(self) -> Result<Store<T>, SpillError> {
        let made = self.len();
        if made != self.count {
            return Err(SpillError::Count { counted: self.count, made });
        }
        let held = match self.held {
            Pending::Memory(records) => Held::Memory(Arc::new(records)),
            Pending::Spilled { file, .. } => Held::Spilled(Arc::new(file)),
        };
        Ok(Store { held })
    }
}

/// Records written again and again, for a run of jobs that each write some
/// records and read them back as one slice before the next job starts. The
/// store is made at a job's exact count, in memory or in the spill folder as
/// a placement decides, and made again only when a job needs more records
/// than it has room for. A spilled one is one file, removed when the store
/// is made again or dropped.
pub(crate) struct Scratch<T> {
    held: Pending<T>,
    /// How many records the store has room for.
    room: usize,
}

impl<T> Default for Scratch<T> {
    /// No room yet.
    fn default() -> Scratch<T> {
        Scratch { held: Pending::Memory(Vec::new()), room: 0 }
    }
}

impl<T: Record> Scratch<T> {
    /// Starts a job of `count` records. The records of the job before are
    /// let go, and the store is made again at `count`, in memory or in the
    /// spill folder as `place` decides, where it has room for fewer.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take, or the system refused the
    /// memory for the records, [`Refused::Memory`], or a spill file. The
    /// store is then as it was.
    pub(crate) fn start(&mut self, count: usize, place: &Placement) -> Result<(), SpillError> {
        if count > self.room {
            self.held = match place.folder_for(count, size_of::<T>())? {
                Some(folder) => Pending::Spilled { file: Spilled::create(&folder, count)?, written: 0, scratch: vec![0; size_of::<T>()] },
                None => Pending::Memory(reserved(count)?),
            };
            self.room = count;
        }
        match &mut self.held {
            Pending::Memory(records) => records.clear(),
            Pending::Spilled { written, .. } => *written = 0,
        }
        Ok(())
    }

    /// How many records the job has written.
    pub(crate) fn len(&self) -> usize {
        match &self.held {
            Pending::Memory(records) => records.len(),
            Pending::Spilled { written, .. } => *written,
        }
    }

    /// Writes the job's next record, returning its index.
    ///
    /// # Panics
    ///
    /// The job writes more records than it was started with room for.
    pub(crate) fn push(&mut self, record: T) -> usize {
        let index = self.len();
        assert!(index < self.room, "a job writes no more records than it counted");
        match &mut self.held {
            Pending::Memory(records) => records.push(record),
            Pending::Spilled { file, written, scratch } => {
                file.write(index, &record, scratch);
                *written += 1;
            }
        }
        index
    }

    /// The job's record at `index`, where it is written.
    pub(crate) fn get(&self, index: usize) -> Option<&T> {
        match &self.held {
            Pending::Memory(records) => records.get(index),
            Pending::Spilled { file, written, .. } => (index < *written).then(|| file.record(index)),
        }
    }

    /// Changes the job's record at `index`.
    ///
    /// # Panics
    ///
    /// The record is not written.
    pub(crate) fn update(&mut self, index: usize, change: impl FnOnce(&mut T))
    where
        T: Copy,
    {
        assert!(index < self.len(), "a record is changed after it is written");
        match &mut self.held {
            Pending::Memory(records) => change(&mut records[index]),
            Pending::Spilled { file, scratch, .. } => {
                let mut record = *file.record(index);
                change(&mut record);
                file.write(index, &record, scratch);
            }
        }
    }

    /// The records the job has written, in order.
    pub(crate) fn as_slice(&self) -> &[T] {
        match &self.held {
            Pending::Memory(records) => records,
            Pending::Spilled { file, written, .. } => file.prefix(*written),
        }
    }
}

/// How many records of a [`Stack`] go to its file, or come back from it, at
/// once. The XML steps take the same block for their open elements and for
/// their table of labels.
pub(crate) const BLOCK: usize = 4096;

/// A stack of records whose newest records stay in memory. While the memory
/// available has room for another block of records, every record stays
/// there. Once it has none, the older records go to a file in the spill
/// folder a block at a time, and come back a block at a time as the stack
/// shrinks into them. The file is removed when the stack is dropped.
pub(crate) struct Stack<T> {
    /// The records above those in the file, the newest last. While the file
    /// holds a block, at least one record is here.
    top: Vec<T>,
    /// How many blocks the file holds.
    blocks: usize,
    /// The file the older records are in, made when the first block goes.
    file: Option<StackFile>,
    /// Where the file goes, and how the memory available is read.
    place: Placement,
    /// How many records make a block.
    block: usize,
}

impl<T: Record> Stack<T> {
    /// An empty stack whose older records go where `place` says, once the
    /// memory available has no room for them.
    pub(crate) fn new(place: &Placement) -> Stack<T> {
        Stack::with_block(place, BLOCK)
    }

    /// An empty stack that moves its records `block` at a time.
    pub(crate) fn with_block(place: &Placement, block: usize) -> Stack<T> {
        Stack { top: Vec::new(), blocks: 0, file: None, place: place.clone(), block }
    }

    /// How many records the stack holds.
    pub(crate) fn len(&self) -> usize {
        self.blocks * self.block + self.top.len()
    }

    /// Whether the stack holds no record.
    pub(crate) fn is_empty(&self) -> bool {
        self.top.is_empty()
    }

    /// The newest record.
    pub(crate) fn last(&self) -> Option<&T> {
        self.top.last()
    }

    /// The newest record, to change.
    pub(crate) fn last_mut(&mut self) -> Option<&mut T> {
        self.top.last_mut()
    }

    /// Puts `record` at `index`, counting from the oldest, in place of the
    /// record there: in memory, or in the file if it went there.
    ///
    /// # Errors
    ///
    /// The file could not be written.
    ///
    /// # Panics
    ///
    /// `index` past the newest record.
    pub(crate) fn set(&mut self, index: usize, record: T) -> Result<(), SpillError> {
        let filed = self.blocks * self.block;
        if index >= filed {
            self.top[index - filed] = record;
            return Ok(());
        }
        let file = self.file.as_mut().expect("a file holds the blocks");
        file.write(index, &[record])
    }

    /// The record at `index`, counting from the oldest: from memory, or from
    /// the file if it went there.
    ///
    /// # Errors
    ///
    /// The file could not be read.
    ///
    /// # Panics
    ///
    /// `index` past the newest record.
    pub(crate) fn get(&self, index: usize) -> Result<T, SpillError>
    where
        T: Copy,
    {
        let filed = self.blocks * self.block;
        if index >= filed {
            return Ok(self.top[index - filed]);
        }
        let file = self.file.as_ref().expect("a file holds the blocks");
        let mut records = file.read_at(index * size_of::<T>(), 1)?;
        Ok(records.remove(0))
    }

    /// The `len` records from `start`, counting from the oldest: from memory,
    /// or from the file for those that went there.
    ///
    /// # Errors
    ///
    /// The file could not be read, or the system refused the memory for the
    /// records, [`Refused::Memory`].
    ///
    /// # Panics
    ///
    /// The records reach past the newest.
    pub(crate) fn range(&self, start: usize, len: usize) -> Result<Vec<T>, SpillError>
    where
        T: Copy,
    {
        let filed = self.blocks * self.block;
        let mut records = if start < filed {
            let file = self.file.as_ref().expect("a file holds the blocks");
            file.read_at(start * size_of::<T>(), len.min(filed - start))?
        } else {
            reserved(len)?
        };
        let from = start.max(filed) - filed;
        records.extend_from_slice(&self.top[from..from + (len - records.len())]);
        Ok(records)
    }

    /// Adds `record` as the newest. Each time the records in memory fill
    /// another block, the memory available is read. Where it has no room for
    /// one more block, every block in memory but the newest goes to the
    /// file.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take, the system refused the
    /// memory for one more record, [`Refused::Memory`], with the stack as it
    /// was, or the file could not be made, reserved or written.
    pub(crate) fn push(&mut self, record: T) -> Result<(), SpillError> {
        grow(&mut self.top, 1, false).map_err(SpillError::Refused)?;
        self.top.push(record);
        if self.top.len() >= 2 * self.block && self.top.len().is_multiple_of(self.block) && !self.room()? {
            self.spill()?;
        }
        Ok(())
    }

    /// Takes the newest record off. Where that empties the memory and the
    /// file holds a block, the file's newest block comes back.
    ///
    /// # Errors
    ///
    /// The file could not be read.
    pub(crate) fn pop(&mut self) -> Result<Option<T>, SpillError> {
        let popped = self.top.pop();
        if self.top.is_empty() && self.blocks > 0 {
            self.blocks -= 1;
            let file = self.file.as_mut().expect("a file holds the blocks");
            self.top = file.read(self.blocks, self.block)?;
        }
        Ok(popped)
    }

    /// Whether the memory available has room for another block of records.
    fn room(&self) -> Result<bool, SpillError> {
        self.place.holds((self.block * size_of::<T>()) as u64)
    }

    /// Writes every block in memory but the newest to the file, the oldest
    /// first.
    fn spill(&mut self) -> Result<(), SpillError> {
        let out = self.top.len() - self.block;
        if self.file.is_none() {
            self.file = Some(StackFile::create(&self.place.spill_folder())?);
        }
        let file = self.file.as_mut().expect("the file is made");
        for records in self.top[..out].chunks(self.block) {
            file.write(self.blocks, records)?;
            self.blocks += 1;
        }
        self.top.drain(..out);
        Ok(())
    }
}

/// A queue of records whose oldest and newest records stay in memory. While
/// the memory available has room for another block of records, every record
/// stays there. Once it has none, the records between the oldest block and
/// the newest go to a file in the spill folder a block at a time. They come
/// back a block at a time, the oldest first, as records are taken. The file
/// is removed when the queue is dropped.
pub(crate) struct Queue<T> {
    /// The oldest records, the next to be taken first. While the file holds
    /// a block, at least one record is here.
    front: VecDeque<T>,
    /// The block of the file that holds its oldest records, and how many
    /// blocks from there hold records.
    first: usize,
    blocks: usize,
    /// The newest records, the newest last.
    back: Vec<T>,
    /// The file the middle records are in, made when the first block goes.
    file: Option<StackFile>,
    /// Where the file goes, and how the memory available is read.
    place: Placement,
    /// How many records make a block.
    block: usize,
}

impl<T: Record + Copy> Queue<T> {
    /// An empty queue whose middle records go where `place` says, once the
    /// memory available has no room for them, `block` records at a time.
    pub(crate) fn with_block(place: &Placement, block: usize) -> Queue<T> {
        Queue { front: VecDeque::new(), first: 0, blocks: 0, back: Vec::new(), file: None, place: place.clone(), block }
    }

    /// How many records the queue holds.
    pub(crate) fn len(&self) -> usize {
        self.front.len() + self.blocks * self.block + self.back.len()
    }

    /// Whether the queue holds no record.
    pub(crate) fn is_empty(&self) -> bool {
        self.front.is_empty() && self.back.is_empty()
    }

    /// The oldest record.
    pub(crate) fn front(&self) -> Option<&T> {
        self.front.front().or_else(|| self.back.first())
    }

    /// Adds `record` as the newest. Each time the newest records fill
    /// another block, the memory available is read. Where it has no room
    /// for one more block, every block of the newest but the last goes to
    /// the file, or, where no record is older, stays as the oldest.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take, or the file could not be
    /// made, reserved or written.
    pub(crate) fn push_back(&mut self, record: T) -> Result<(), SpillError> {
        self.back.push(record);
        if self.back.len() >= 2 * self.block && self.back.len().is_multiple_of(self.block) && !self.room()? {
            self.spill()?;
        }
        Ok(())
    }

    /// Takes the oldest record off. Where that empties the oldest records in
    /// memory and the file holds a block, the file's oldest block comes back.
    /// Where no oldest record is in memory, the newest become the oldest, and
    /// the emptied buffer of the oldest takes the newest records from then
    /// on, so a queue that fills and empties in turn keeps both buffers.
    ///
    /// # Errors
    ///
    /// The file could not be read.
    pub(crate) fn pop_front(&mut self) -> Result<Option<T>, SpillError> {
        if self.front.is_empty() {
            let emptied = Vec::from(std::mem::take(&mut self.front));
            self.front = VecDeque::from(std::mem::replace(&mut self.back, emptied));
        }
        let taken = self.front.pop_front();
        if self.front.is_empty() && self.blocks > 0 {
            let file = self.file.as_ref().expect("a file holds the blocks");
            self.front = VecDeque::from(file.read(self.first, self.block)?);
            self.first += 1;
            self.blocks -= 1;
            if self.blocks == 0 {
                self.first = 0;
            }
        }
        Ok(taken)
    }

    /// Changes the record `index` places after the oldest: in memory, or in
    /// the file if it went there.
    ///
    /// # Errors
    ///
    /// The file could not be read or written.
    ///
    /// # Panics
    ///
    /// `index` past the newest record.
    pub(crate) fn update(&mut self, index: usize, change: impl FnOnce(&mut T)) -> Result<(), SpillError> {
        if index < self.front.len() {
            change(&mut self.front[index]);
            return Ok(());
        }
        let index = index - self.front.len();
        let filed = self.blocks * self.block;
        if index >= filed {
            change(&mut self.back[index - filed]);
            return Ok(());
        }
        let at = self.first * self.block + index;
        let file = self.file.as_mut().expect("a file holds the blocks");
        let mut record = file.read_at::<T>(at * size_of::<T>(), 1)?.remove(0);
        change(&mut record);
        file.write(at, &[record])
    }

    /// Whether the memory available has room for another block of records.
    fn room(&self) -> Result<bool, SpillError> {
        self.place.holds((self.block * size_of::<T>()) as u64)
    }

    /// Writes every block of the newest records but the last to the file,
    /// the oldest first. Where no record is older, the first of those blocks
    /// stays in memory as the oldest records.
    fn spill(&mut self) -> Result<(), SpillError> {
        let mut kept = 0;
        if self.front.is_empty() {
            self.front.extend(self.back[..self.block].iter().copied());
            kept = self.block;
        }
        let out = self.back.len() - self.block;
        if out > kept {
            if self.file.is_none() {
                self.file = Some(StackFile::create(&self.place.spill_folder())?);
            }
            let file = self.file.as_mut().expect("the file is made");
            for records in self.back[kept..out].chunks(self.block) {
                file.write(self.first + self.blocks, records)?;
                self.blocks += 1;
            }
        }
        self.back.drain(..out);
        Ok(())
    }
}

/// The `count` records `records` gives, sorted by `key` into a store made
/// at that count, in memory or in the spill folder as `place` decides for
/// its size. Records with equal keys keep their order. The records are
/// sorted in memory while the memory available has room for another block.
/// Where it has none, they are sorted a run at a time into a first store,
/// and the runs are merged into the store given back.
///
/// # Errors
///
/// An error `records` gives, more or fewer records than `count`,
/// `TREX_SPILL` holding a value it does not take, or a store that could not
/// be made, written or read, each as the records' error type takes a
/// [`SpillError`].
pub(crate) fn sorted<T, K, E>(count: usize, records: impl IntoIterator<Item = Result<T, E>>, place: &Placement, key: impl Fn(&T) -> K) -> Result<Store<T>, E>
where
    T: Record + Copy,
    K: Ord,
    E: From<SpillError>,
{
    sorted_in_blocks(count, records, place, BLOCK, key)
}

/// [`sorted`], reading the memory available each `block` records.
fn sorted_in_blocks<T, K, E>(count: usize, records: impl IntoIterator<Item = Result<T, E>>, place: &Placement, block: usize, key: impl Fn(&T) -> K) -> Result<Store<T>, E>
where
    T: Record + Copy,
    K: Ord,
    E: From<SpillError>,
{
    let room = (block * size_of::<T>()) as u64;
    let mut run: Vec<T> = Vec::new();
    // The runs written to the first store, each as its first record and its
    // end.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut first: Option<Writer<T>> = None;
    for record in records {
        run.push(record?);
        if run.len().is_multiple_of(block) && !place.holds(room)? {
            let out = match &mut first {
                Some(out) => out,
                None => first.insert(Writer::placed(count, place)?),
            };
            let start = out.len();
            run.sort_by_key(&key);
            for record in run.drain(..) {
                out.push(record);
            }
            runs.push((start, out.len()));
        }
    }
    run.sort_by_key(&key);
    let Some(mut out) = first else {
        let mut out = Writer::placed(count, place)?;
        for record in run {
            out.push(record);
        }
        return Ok(out.finish()?);
    };
    let start = out.len();
    for record in run {
        out.push(record);
    }
    runs.push((start, out.len()));
    let first = out.finish()?;
    let written = first.as_slice();
    // Each run's next record, the least key first, and an earlier run first
    // among equal keys.
    let mut heads: BinaryHeap<Reverse<(K, usize)>> = BinaryHeap::with_capacity(runs.len());
    let mut next: Vec<usize> = runs.iter().map(|&(start, _)| start).collect();
    for (k, &(start, end)) in runs.iter().enumerate() {
        if start < end {
            heads.push(Reverse((key(&written[start]), k)));
        }
    }
    let mut merged = Writer::placed(count, place)?;
    while let Some(Reverse((_, k))) = heads.pop() {
        merged.push(written[next[k]]);
        next[k] += 1;
        if next[k] < runs[k].1 {
            heads.push(Reverse((key(&written[next[k]]), k)));
        }
    }
    Ok(merged.finish()?)
}

/// The file a [`Stack`] or a [`Queue`] keeps its records in, block after
/// block. It is removed when it is dropped, or when the process ends without
/// dropping it.
struct StackFile {
    /// The file, open to write and to read until the drop closes it.
    file: Option<std::fs::File>,
    /// On Windows, a handle that removes the file when it closes, as the
    /// process's end closes it; elsewhere the name is removed once the file
    /// is open, and this is `None`.
    removal: Option<std::fs::File>,
    path: PathBuf,
    /// How many bytes of the disk the file has reserved.
    reserved: u64,
}

impl StackFile {
    /// A new file in `folder`, open to write and to read, named and made by
    /// [`new_file`].
    fn create(folder: &Path) -> Result<StackFile, SpillError> {
        let (path, made) = new_file(folder)?;
        drop(made);
        let file = OpenOptions::new().read(true).write(true).open(&path).map_err(|e| store_refused(&path, e.to_string()))?;
        let removal = remove_when_closed(&path).map_err(|why| store_refused(&path, why))?;
        Ok(StackFile { file: Some(file), removal, path, reserved: 0 })
    }

    /// Writes `records` as block `index` of blocks that size, the disk for
    /// it reserved first.
    fn write<T: Record>(&mut self, index: usize, records: &[T]) -> Result<(), SpillError> {
        use std::io::{Seek, SeekFrom, Write};
        let size = size_of::<T>();
        let mut bytes = vec![0u8; size_of_val(records)];
        for (record, place) in records.iter().zip(bytes.chunks_exact_mut(size)) {
            record.encode(place);
        }
        let at = (index * bytes.len()) as u64;
        let end = at + bytes.len() as u64;
        let fail = |why: String| store_refused(&self.path, why);
        let file = self.file.as_mut().expect("the file is open until the drop");
        if end > self.reserved {
            crate::host::reserve(file, end).map_err(fail)?;
            file.set_len(end).map_err(|e| fail(e.to_string()))?;
            self.reserved = end;
        }
        file.seek(SeekFrom::Start(at)).map_err(|e| fail(e.to_string()))?;
        file.write_all(&bytes).map_err(|e| fail(e.to_string()))
    }

    /// Block `index` of blocks of `block` records, read back.
    fn read<T: Record>(&self, index: usize, block: usize) -> Result<Vec<T>, SpillError> {
        self.read_at(index * block * size_of::<T>(), block)
    }

    /// `count` records read back from byte `at` of the file.
    fn read_at<T: Record>(&self, at: usize, count: usize) -> Result<Vec<T>, SpillError> {
        use std::io::{Read, Seek, SeekFrom};
        let size = size_of::<T>();
        let mut bytes = vec![0u8; count * size];
        let fail = |e: std::io::Error| store_refused(&self.path, e.to_string());
        let mut file: &std::fs::File = self.file.as_ref().expect("the file is open until the drop");
        file.seek(SeekFrom::Start(at as u64)).map_err(fail)?;
        file.read_exact(&mut bytes).map_err(fail)?;
        let records = bytes
            .chunks_exact(size)
            .map(|place| {
                // SAFETY: each chunk holds the bytes `Record::encode` wrote for
                // a valid record, and the read copies them out whatever their
                // alignment.
                unsafe { std::ptr::read_unaligned(place.as_ptr().cast::<T>()) }
            })
            .collect();
        Ok(records)
    }
}

impl Drop for StackFile {
    fn drop(&mut self) {
        // The file is closed before the handle that removes it, so no handle
        // of this one holds the file when it goes.
        drop(self.file.take());
        drop(self.removal.take());
        match std::fs::remove_file(&self.path) {
            // The file went as its handles closed, or its name went once it
            // was open.
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Ok(()) => {}
            Err(why) => crate::message::say(format_args!("trex spill: could not remove {}: {why}", self.path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supertoken::Role;
    use crate::token::BracketKind;

    /// One round of where a small document's parse spends its time, for a
    /// runner that calls it once a round and reads the box's load around each
    /// call: 10,000 parses of `<r/>` and of an element with one namespace
    /// declaration, and each read a placement makes, 10,000 times alone: a
    /// store's folder for one record, the room a structure of unknown size
    /// asks, the `TREX_SPILL` read and the free memory read, with a copy of
    /// 4 KB 10,000 times as the control, in an order the round `TREX_ROUND`
    /// names rotates. Each arm prints its milliseconds; a parse's share of
    /// placement reads is the reads it makes times their cost.
    #[test]
    #[ignore = "a timing round named by TREX_ROUND"]
    fn where_a_small_parse_spends_its_time() {
        const TIMES: usize = 10_000;
        let round: usize = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let place = Placement::Measured;
        let control = vec![7u8; 4 * 1024];
        // An arm: its label, and what it runs.
        type Arm<'a> = (&'static str, Box<dyn Fn() + 'a>);
        let arms: [Arm<'_>; 7] = [
            ("parse <r/>", Box::new(|| {
                for _ in 0..TIMES {
                    drop(std::hint::black_box(crate::xml::parse(std::hint::black_box(b"<r/>")).expect("parses")));
                }
            })),
            ("parse one xmlns", Box::new(|| {
                for _ in 0..TIMES {
                    drop(std::hint::black_box(crate::xml::parse(std::hint::black_box(b"<r xmlns=\"urn:x\"/>")).expect("parses")));
                }
            })),
            ("folder for a store", Box::new(|| {
                for _ in 0..TIMES {
                    drop(std::hint::black_box(place.folder_for(1, 8).expect("placed")));
                }
            })),
            ("room", Box::new(|| {
                for _ in 0..TIMES {
                    std::hint::black_box(place.room().expect("measured"));
                }
            })),
            ("TREX_SPILL read", Box::new(|| {
                for _ in 0..TIMES {
                    drop(std::hint::black_box(std::env::var_os(SPILL)));
                }
            })),
            ("free memory read", Box::new(|| {
                for _ in 0..TIMES {
                    drop(std::hint::black_box(crate::host::available_memory()));
                }
            })),
            ("copy", Box::new(|| {
                for _ in 0..TIMES {
                    drop(std::hint::black_box(control.clone()));
                }
            })),
        ];
        for k in 0..arms.len() {
            let (label, arm) = &arms[(round + k) % arms.len()];
            let clock = std::time::Instant::now();
            arm();
            println!("arm\t{label}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// Every token kind: the plain kinds, each bracket, every custom id and
    /// every form and class a payload takes.
    fn every_kind() -> Vec<TokenKind> {
        let mut kinds: Vec<TokenKind> = (0..=33).map(TokenKind::from_code).collect();
        kinds.extend((0..=u8::MAX).map(TokenKind::Custom));
        kinds.extend(crate::samples::SampleForm::ALL.map(TokenKind::Sample));
        kinds.extend(crate::pixels::PixelForm::ALL.map(TokenKind::Pixel));
        kinds.extend(crate::instructions::Class::ALL.map(TokenKind::Instruction));
        kinds.extend(crate::rows::Storage::ALL.map(TokenKind::Cell));
        kinds.push(TokenKind::Rowid);
        kinds.extend(crate::events::Class::ALL.map(TokenKind::Event));
        kinds.extend(crate::json::ValueKind::ALL.map(TokenKind::Json));
        kinds.extend(crate::bits::AtomForm::ALL.map(TokenKind::Atom));
        kinds
    }

    /// One token of every kind, with offsets and mates across their range.
    fn every_token() -> Vec<Token> {
        let kinds = every_kind();
        let last = kinds.len() - 1;
        kinds
            .into_iter()
            .enumerate()
            .map(|(i, kind)| {
                let mut t = Token { kind, start: (i as u32).wrapping_mul(0x9E37_79B9), end: u32::MAX - i as u32, mate_plus_one: None };
                t.set_mate(match i % 3 {
                    0 => None,
                    1 => Some(last - i),
                    _ => Some(u32::MAX as usize - 1 - i),
                });
                t
            })
            .collect()
    }

    fn written<T: Record + Copy>(records: &[T], folder: Option<&Path>) -> Store<T> {
        let mut writer = Writer::new(records.len(), folder).expect("a writer");
        for &record in records {
            writer.push(record);
        }
        writer.finish().expect("as many records as the count")
    }

    #[test]
    fn every_token_kind_reads_back_from_a_spilled_file_as_it_was_written() {
        let tokens = every_token();
        let codes: std::collections::HashSet<u32> = tokens.iter().map(|t| t.kind.code()).collect();
        assert_eq!(codes.len(), tokens.len(), "each kind once");
        let folder = std::env::temp_dir();
        let spilled = written(&tokens, Some(&folder));
        assert!(spilled.is_spilled());
        assert_eq!(spilled.as_slice(), &tokens[..]);
        let in_memory = written(&tokens, None);
        assert!(!in_memory.is_spilled() && in_memory.path().is_none());
        assert_eq!(in_memory.as_slice(), &tokens[..]);
    }

    #[test]
    fn every_supertoken_role_reads_back_from_a_spilled_file_as_it_was_written() {
        let units: Vec<SuperToken> = Role::ALL
            .iter()
            .enumerate()
            .map(|(i, &role)| SuperToken { start: usize::MAX - i, end: i.wrapping_mul(0x9E37_79B9), depth: u64::MAX - i as u64, role })
            .collect();
        let mut writer = Writer::new(units.len(), Some(&std::env::temp_dir())).expect("a writer");
        for unit in &units {
            writer.push(unit.clone());
        }
        let store = writer.finish().expect("as many records as the count");
        assert!(store.is_spilled());
        assert_eq!(store.as_slice(), &units[..]);
    }

    /// Whether `records`, written to a spill file, read back as they were
    /// written.
    fn reads_back<T: Record + Copy + PartialEq + std::fmt::Debug>(records: &[T]) {
        let store = written(records, Some(&std::env::temp_dir()));
        assert!(store.is_spilled());
        assert_eq!(store.as_slice(), records);
    }

    #[test]
    fn every_fold_record_reads_back_from_a_spilled_file_as_it_was_written() {
        use crate::json::Kind as JsonKind;
        use crate::rows::{CellRecord, Origin, RowRecord, Storage};
        use crate::yaml::Kind as YamlKind;
        let text = |start: u64, len: u64, from: u8| Text { start, len, from };
        let (none, span, copy) = (text(0, 0, Text::NONE), text(u64::MAX - 3, 3, Text::BYTES), text(7, u64::MAX, Text::TABLE));
        reads_back(&[none, span, copy]);
        reads_back(&[crate::raster::Fold { count: 1, runs: u32::MAX, magnitude: 7, flow: [1, 2, 3, 4, 5, 6, 7, 8, u32::MAX] }]);
        reads_back(&[crate::samples::WaveFold { period: u64::MAX, peak: -1.5, rms: f64::MIN_POSITIVE, fit: 0.25 }]);
        reads_back(&[crate::instructions::CodeFold { len: 1, bytes: 2, calls: 3, branches: 4, frame: u32::MAX }]);
        reads_back(&[crate::events::BarFold { number: 1, numerator: u8::MAX, denominator: u16::MAX, tempo: 3, notes: 4, events: 5, ticks: u64::MAX, tick: 6, nanos: 7, time_ns: 8, track: u32::MAX }]);
        reads_back(&[crate::events::BeatFold { number: 1, bar: 2, notes: 3, events: 4, ticks: 5, tick: 6, nanos: 7, time_ns: u64::MAX }]);
        reads_back(&[crate::events::ChordFold { notes: 3, low: 1, high: u8::MAX, tick: u64::MAX, time_ns: 9, track: 2 }]);
        reads_back(&[crate::events::NoteFold { pitch: 60, velocity: u8::MAX, duration: 1, nanos: 2, channel: 15, track: 3, tick: 4, time_ns: u64::MAX }]);
        let cells: Vec<CellRecord> = Storage::ALL
            .iter()
            .enumerate()
            .map(|(i, &storage)| CellRecord { rowid: i64::MIN + i as i64, column: 1, len: 2, bytes: 3, row: u32::MAX, storage, has_rowid: i % 2 == 0 })
            .collect();
        reads_back(&cells);
        let rows: Vec<RowRecord> = [Origin::Live, Origin::Deleted, Origin::Orphan]
            .iter()
            .enumerate()
            .map(|(i, &origin)| RowRecord { rowid: -1, ranks_at: u64::MAX - i as u64, ranks: 2, cells: 3, bytes: 4, page: 5, row: 6, origin, has_rowid: i % 2 == 1 })
            .collect();
        reads_back(&rows);
        let page = crate::rows::PageFold { page: 1, rows: 2, cells: 3, bytes: 4, free: 5, freeblocks: 6, fragmented: u32::MAX, deleted: true };
        reads_back(&[page, crate::rows::PageFold { deleted: false, ..page }]);
        reads_back(&[crate::rows::TreeFold { page: 1, depth: 2, pages: 3, rows: 4, cells: 5, bytes: u32::MAX }]);
        reads_back(&[crate::rows::KeyFold { entries: u32::MAX, bytes: 1 }]);
        reads_back(&[crate::rows::Page { number: 1, parent: 2, interior: true, free: 3, freeblocks: 4, fragmented: 5, cells: u32::MAX }]);
        reads_back(&[crate::rows::TreePage {
            number: 1,
            parent: 2,
            up: u64::MAX,
            walk: 3,
            start: 4,
            end: 5,
            free: 6,
            freeblocks: 7,
            fragmented: 8,
            below: 9,
            rows: 10,
            cells: u32::MAX,
            listed: true,
            closes: false,
        }]);
        reads_back(&[crate::rows::Subtree { depth: u64::MAX, start: 1, end: 2, page: 3, pages: 4, rows: 5, cells: u32::MAX }]);
        reads_back(&[crate::events::SequenceEnd { ordinal: 1, tick: 2, time_ns: u64::MAX, seq: u32::MAX }]);
        reads_back(&[crate::events::NoteMark { ordinal: 1, at: 2, tick: 3, time_ns: 4, note: u64::MAX, track: 5, seq: 6, channel: 7, pitch: u8::MAX, strikes: true }]);
        reads_back(&[crate::events::NoteLength { note: 1, ticks: 2, nanos: u64::MAX }]);
        reads_back(&[crate::pixels::Flow { octant: 7, size: u8::MAX }]);
        reads_back(&[crate::xml::HeadAt { node: u64::MAX, part: 2 }]);
        reads_back(&[crate::yaml::HeadAt { index: 7, read: 5 }]);
        reads_back(&[crate::events::PlaceRecord { tick: 1, time_ns: u64::MAX, track: 3, placed: true }]);
        reads_back(&[crate::rows::PlaceRecord { row: -1, column: u32::MAX, storage: crate::rows::Storage::Blob, has_row: true, has_column: false, has_storage: true }]);
        reads_back(&[crate::instructions::Decoded {
            at: 1,
            target: -2,
            frame: u32::MAX,
            len: 15,
            class: crate::instructions::Class::Call,
            mark: crate::instructions::Mark::SetFrame,
            has_target: true,
            fill: false,
        }]);
        let container = crate::json::ContainerRecord { len: 1, keys: 2, bytes: u64::MAX, path: 3, depth: u32::MAX, object: true };
        reads_back(&[container, crate::json::ContainerRecord { object: false, ..container }]);
        let json_kinds = [JsonKind::Object, JsonKind::Array, JsonKind::String, JsonKind::Number, JsonKind::Bool, JsonKind::Null, JsonKind::Text];
        let members: Vec<crate::json::MemberRecord> = json_kinds.iter().map(|&kind| crate::json::MemberRecord { name: span, bytes: 1, path: u64::MAX, depth: 2, kind }).collect();
        reads_back(&members);
        let lines: Vec<crate::json::LineRecord> = json_kinds.iter().map(|&kind| crate::json::LineRecord { len: 1, bytes: 2, path: 3, line: u64::MAX, kind }).collect();
        reads_back(&lines);
        let values: Vec<crate::json::NodeRecord> = json_kinds
            .iter()
            .enumerate()
            .map(|(i, &kind)| crate::json::NodeRecord { start: 1, end: usize::MAX - i, parent: crate::json::NO_PARENT, name_start: 2, name_end: 3, index: 4, len: 5, keys: 6, record: u64::MAX, depth: 7, kind })
            .collect();
        reads_back(&values);
        reads_back(&[
            crate::json::OpenRecord { node: 1, start: 2, len: u64::MAX, names: 3, run: 7, kind: JsonKind::Object, full: true },
            crate::json::OpenRecord { node: 4, start: 5, len: 6, names: 0, run: u64::MAX, kind: JsonKind::Array, full: false },
        ]);
        reads_back(&[crate::xml::ElementRecord { name: span, namespace: copy, bytes: 1, len: 2, keys: 3, path: 4, defaulted_at: u64::MAX, defaulted: 5, line: 6, depth: u64::MAX }]);
        reads_back(&[crate::xml::AttributeRecord { name: copy, namespace: none, bytes: 1, path: u64::MAX, depth: 2 }]);
        let node = crate::xml::NodeRecord {
            start: 1,
            end: 2,
            value_start: 3,
            value_end: 4,
            parent: crate::xml::NO_PARENT,
            runs: 5,
            run_count: 6,
            len: 7,
            name_start: 8,
            name_end: 9,
            name: span,
            close_start: 10,
            close_end: 11,
            close: copy,
            namespace: none,
            line: 12,
            depth: u64::MAX,
            kind: crate::xml::Kind::Attribute,
            collapsed: true,
            blank: false,
            defaulted: true,
            in_value: false,
        };
        reads_back(&[
            node,
            crate::xml::NodeRecord { kind: crate::xml::Kind::Instruction, collapsed: false, blank: true, defaulted: false, ..node },
            crate::xml::NodeRecord { kind: crate::xml::Kind::Reference, in_value: true, ..node },
        ]);
        reads_back(&[
            crate::xml::ReferenceRecord { name: span, replaced_low: u64::MAX, replaced_high: 1, bytes: 2, path: 3, depth: u64::MAX, measured: 2 },
            crate::xml::ReferenceRecord { name: copy, replaced_low: 0, replaced_high: 0, bytes: u64::MAX, path: 0, depth: 0, measured: 0 },
        ]);
        let run = crate::xml::ValueRun { start: 1, end: 2, span_start: 3, span_end: 4, c: '\u{10FFFF}', from: crate::xml::RunFrom::Char, rule: crate::xml::Rule::Attribute };
        reads_back(&[run, crate::xml::ValueRun { c: '\0', from: crate::xml::RunFrom::Table, rule: crate::xml::Rule::Content, ..run }]);
        let collection = crate::yaml::CollectionRecord { tag: copy, anchor: span, len: 1, keys: 2, bytes: 3, tail: 4, path: u64::MAX, depth: 5, object: true };
        reads_back(&[collection, crate::yaml::CollectionRecord { object: false, tag: none, ..collection }]);
        let yaml_kinds = [YamlKind::Object, YamlKind::Array, YamlKind::String, YamlKind::Number, YamlKind::Bool, YamlKind::Null, YamlKind::Alias];
        let entries: Vec<crate::yaml::MemberRecord> =
            yaml_kinds.iter().map(|&kind| crate::yaml::MemberRecord { name: span, tag: none, anchor: copy, bytes: 1, tail: 2, path: 3, depth: u32::MAX, kind }).collect();
        reads_back(&entries);
        let documents: Vec<crate::yaml::DocumentRecord> = yaml_kinds.iter().map(|&kind| crate::yaml::DocumentRecord { len: 1, keys: 2, bytes: 3, tail: 4, path: u64::MAX, line: 5, kind }).collect();
        reads_back(&documents);
        let slots = [crate::yaml::SlotKind::Root, crate::yaml::SlotKind::Key, crate::yaml::SlotKind::Value, crate::yaml::SlotKind::Item];
        let yaml_nodes: Vec<crate::yaml::NodeRecord> = yaml_kinds
            .iter()
            .zip(slots.iter().cycle())
            .enumerate()
            .map(|(i, (&kind, &slot))| crate::yaml::NodeRecord {
                start: 1,
                end: usize::MAX - i,
                tail: 2,
                parent: crate::yaml::NO_PARENT,
                slot_at: 3,
                document: 4,
                len: 5,
                keys: 6,
                anchor_start: 7,
                anchor_end: 8,
                tag_start: 9,
                tag_end: 10,
                tag: [none, span, copy][i % 3],
                col: 11,
                indent: -1 - i as isize,
                depth: u32::MAX,
                kind,
                slot,
                style: (i % 6) as u8,
                flow: i % 2 == 0,
                in_key: i % 2 == 1,
            })
            .collect();
        reads_back(&yaml_nodes);
        reads_back(&[crate::yaml::Document { root: 1, start: 2, end: 3, tail: usize::MAX, line: u64::MAX }]);
        reads_back(&[crate::yaml::SpanRecord { start: 0, end: usize::MAX }]);
        let open = crate::yaml::OpenRecord { node: 1, start: 2, count: 3, key: u64::MAX, end: 4, keys: 5, run: u64::MAX, depth: u32::MAX, object: true, bracketed: false, block: true, is_key: false, in_key: true, full: false };
        reads_back(&[open, crate::yaml::OpenRecord { key: 6, run: 7, object: false, bracketed: true, block: false, is_key: true, in_key: false, full: true, ..open }]);
        reads_back(&[crate::yaml::HeldEntry { key: 1, at: u64::MAX }]);
        let queued = crate::yaml::QueuedToken { start: 1, end: u64::MAX, a: 2, b: 3, c: -1, kind: 21, form: 5, flow: true, before: 3 };
        reads_back(&[queued, crate::yaml::QueuedToken { c: i64::MAX, kind: 20, form: 2, flow: false, before: 0, ..queued }]);
        let key = crate::yaml::SimpleKey { token_number: u64::MAX, at: 1, line: 2, col: 3, required: true, tab: false, possible: true, expiring: false };
        reads_back(&[key, crate::yaml::SimpleKey { required: false, tab: true, possible: false, expiring: true, ..key }]);
        reads_back(&[crate::names::NameEntry { hash: u64::MAX, key: 1 }]);
        reads_back(&[crate::csv::Field { start: 1, end: usize::MAX, quoted: true }, crate::csv::Field { start: 2, end: 3, quoted: false }]);
        reads_back(&[crate::csv::Record { start: 1, end: 2, first: 3, fields: usize::MAX, line: u64::MAX }]);
        reads_back(&[crate::yaml::HandleRecord { hash: u64::MAX, at: 1, handle: 2, handle_end: 3, prefix: 4, prefix_end: u64::MAX }]);
        reads_back(&[i64::MIN, -1, i64::MAX]);
    }

    #[test]
    fn a_scratch_is_made_again_only_when_a_job_needs_more_room() {
        let folder = std::env::temp_dir().join(format!("trex-scratch-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let place = Placement::Spill(folder.clone());
        let tokens = every_token();
        let path = |scratch: &Scratch<Token>| match &scratch.held {
            Pending::Memory(_) => panic!("the records are spilled"),
            Pending::Spilled { file, .. } => file.path.clone(),
        };
        let files = || std::fs::read_dir(&folder).expect("the folder reads").count();
        // A file in use has a name in the folder on Windows alone.
        let in_use = usize::from(cfg!(windows));
        let mut scratch: Scratch<Token> = Scratch::default();
        // Jobs of three, two and three records share the file made for the
        // first.
        let mut paths = Vec::new();
        for len in [3, 2, 3] {
            scratch.start(len, &place).expect("a job starts");
            for &t in &tokens[..len] {
                scratch.push(t);
            }
            assert_eq!(scratch.as_slice(), &tokens[..len]);
            paths.push(path(&scratch));
        }
        assert!(paths.iter().all(|p| *p == paths[0]), "one file serves every job that fits it: {paths:?}");
        assert_eq!(files(), in_use);
        // A job of five needs more room, so the store is made again.
        scratch.start(5, &place).expect("a bigger job starts");
        for &t in &tokens[..5] {
            scratch.push(t);
        }
        scratch.update(0, |t| t.set_mate(Some(4)));
        assert_eq!(scratch.get(0).and_then(Token::mate), Some(4));
        assert_eq!(&scratch.as_slice()[1..], &tokens[1..5]);
        assert_ne!(path(&scratch), paths[0], "the store is made again in a file of its own");
        assert_eq!(files(), in_use, "the smaller file goes when the store is made again");
        drop(scratch);
        assert_eq!(files(), 0, "the file goes with the store");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn records_taken_back_are_written_over_in_memory_and_in_a_spill_file() {
        for folder in [None, Some(std::env::temp_dir())] {
            let mut writer: Writer<u64> = Writer::new(3, folder.as_deref()).expect("a writer");
            for record in [1, 2, 3] {
                writer.push(record);
            }
            writer.truncate(1);
            assert_eq!(writer.len(), 1);
            writer.push(4);
            writer.push(5);
            assert_eq!(writer.finish().expect("three records").as_slice(), &[1, 4, 5]);
            // Records offered past the count are taken back too.
            let mut over: Writer<u64> = Writer::new(2, folder.as_deref()).expect("a writer");
            for record in [1, 2, 3] {
                over.push(record);
            }
            over.truncate(1);
            over.push(9);
            assert_eq!(over.finish().expect("two records").as_slice(), &[1, 9]);
        }
    }

    #[test]
    fn a_spilled_record_is_read_and_changed_after_it_is_written() {
        let mut writer: Writer<Token> = Writer::new(3, Some(&std::env::temp_dir())).expect("a writer");
        let open = writer.push(Token::new(TokenKind::Open(BracketKind::Square), 0, 1));
        writer.push(Token::new(TokenKind::Number, 1, 2));
        let close = writer.push(Token::new(TokenKind::Close(BracketKind::Square), 2, 3));
        assert_eq!(writer.get(open).map(|t| t.kind), Some(TokenKind::Open(BracketKind::Square)));
        writer.update(open, |t| t.set_mate(Some(close)));
        writer.update(close, |t| t.set_mate(Some(open)));
        let store = writer.finish().expect("three records");
        assert_eq!(store.iter().map(Token::mate).collect::<Vec<_>>(), [Some(2), None, Some(0)]);
    }

    #[test]
    fn a_spilled_file_is_removed_when_the_last_clone_of_its_store_is_dropped() {
        let tokens = every_token();
        let store = written(&tokens[..8], Some(&std::env::temp_dir()));
        let path = store.path().expect("a spilled store has a file").to_path_buf();
        let clone = store.clone();
        drop(store);
        assert_eq!(clone.as_slice(), &tokens[..8], "a clone still reads the file");
        drop(clone);
        assert!(!path.exists(), "the file is removed with the last clone");
    }

    #[test]
    fn trex_spill_takes_always_and_refuses_any_other_value() {
        let os = |s: &'static str| Some(std::ffi::OsStr::new(s));
        assert!(!spill_asked(None).expect("unset is a value it takes"));
        assert!(!spill_asked(os("")).expect("empty is a value it takes"));
        assert!(spill_asked(os("always")).expect("always is the value it takes"));
        assert!(matches!(spill_asked(os("alwyas")), Err(SpillError::Setting(why)) if why.contains("always")));
        let temp = std::env::temp_dir();
        assert_eq!(Placement::Spill(temp.clone()).folder_for(1, 16).expect("a folder is given"), Some(temp));
        assert_eq!(Placement::Measured.folder_for(0, 16).expect("nothing to place"), None, "no records need no file");
    }

    /// A structure under SMALL_STRUCTURE is held in memory without a probe
    /// of the memory free, where every structure does not spill; one past
    /// what any memory holds is not; and a spill placement holds nothing.
    #[test]
    fn a_structure_under_the_floor_is_held_in_memory_without_a_probe() {
        assert!(!Placement::Spill(std::env::temp_dir()).holds(1).expect("a spill placement holds nothing in memory"));
        if std::env::var_os(SPILL).is_none() && crate::host::MEMORY_PROBE {
            let place = Placement::Measured;
            assert!(place.holds(SMALL_STRUCTURE - 1).expect("held"));
            assert_eq!(place.folder_for(1, (SMALL_STRUCTURE - 1) as usize).expect("placed"), None);
            assert!(!place.holds(u64::MAX).expect("measured"), "no memory holds 2^64 bytes");
        }
    }

    /// The room made ahead is what a decoder asks while that is no more than
    /// ROOM_MULTIPLE times its input, and that many times its input past it,
    /// for an input of no bytes and for one too long to multiply.
    #[test]
    fn room_ahead_is_the_room_wanted_up_to_the_multiple_of_the_input() {
        assert_eq!(room_ahead(0, 100), 0);
        assert_eq!(room_ahead(100 * ROOM_MULTIPLE - 1, 100), 100 * ROOM_MULTIPLE - 1);
        assert_eq!(room_ahead(100 * ROOM_MULTIPLE, 100), 100 * ROOM_MULTIPLE);
        assert_eq!(room_ahead(100 * ROOM_MULTIPLE + 1, 100), 100 * ROOM_MULTIPLE);
        assert_eq!(room_ahead(usize::MAX, 100), 100 * ROOM_MULTIPLE);
        assert_eq!(room_ahead(1, 0), 0, "no input, no room ahead");
        assert_eq!(room_ahead(usize::MAX - 1, usize::MAX), usize::MAX - 1, "an input too long to multiply bounds nothing");
    }

    #[test]
    fn a_count_the_cut_does_not_meet_is_refused_and_its_file_removed() {
        let tokens = every_token();
        let mut short: Writer<Token> = Writer::new(3, Some(&std::env::temp_dir())).expect("a writer");
        short.push(tokens[0]);
        short.push(tokens[1]);
        let path = match &short.held {
            Pending::Spilled { file, .. } => file.path.clone(),
            Pending::Memory(_) => panic!("a writer given a folder spills"),
        };
        assert!(matches!(short.finish(), Err(SpillError::Count { counted: 3, made: 2 })));
        assert!(!path.exists(), "the refused file is removed");
        let mut long: Writer<Token> = Writer::new(1, None).expect("a writer");
        long.push(tokens[0]);
        assert_eq!(long.push(tokens[1]), 1);
        assert!(long.get(1).is_none());
        assert!(matches!(long.finish(), Err(SpillError::Count { counted: 1, made: 2 })));
    }

    #[test]
    fn bytes_read_in_memory_and_spilled_are_the_same_bytes() {
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let memory = Bytes::read(&data[..], Some(data.len() as u64), &Placement::Measured).expect("reads");
        assert!(!memory.is_spilled());
        assert_eq!(memory, data);
        let folder = std::env::temp_dir().join(format!("trex-bytes-read-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        for len in [Some(data.len() as u64), None] {
            let spilled = Bytes::read(&data[..], len, &Placement::Spill(folder.clone())).expect("reads");
            assert!(spilled.is_spilled(), "spilled with the length {len:?}");
            assert_eq!(spilled, data);
            assert_eq!(spilled.clone(), memory, "a clone reads the same file");
        }
        // A length past the room with no byte behind it, and no byte at all,
        // make no file.
        for len in [Some(5), None] {
            let empty = Bytes::read(&b""[..], len, &Placement::Spill(folder.clone())).expect("reads");
            assert!(empty.is_empty() && !empty.is_spilled(), "no bytes make no file");
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its bytes: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    /// A range of bytes in memory, in a spill file and in reserved address space
    /// is the same range of the slice, and a range of it counts from its own
    /// first byte. The bytes are kept as long as any range of them, so a spill
    /// file is removed with the last range of it.
    #[test]
    fn a_range_of_bytes_is_the_range_of_their_slice_and_keeps_them() {
        let data = varied(3 << 20);
        let folder = std::env::temp_dir().join(format!("trex-bytes-run-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let mut reserved = Buffer::reserved(data.len()).expect("the address space is there");
        reserved.extend_from_slice(&data);
        let spilled = Bytes::read(&data[..], Some(data.len() as u64), &Placement::Spill(folder.clone())).expect("reads");
        for whole in [Bytes::from(data.clone()), spilled, Bytes::from(reserved)] {
            for run in [0..0, 0..data.len(), 1..2, 4096..1 << 20, 5..data.len() - 5, data.len()..data.len()] {
                let part = whole.run(run.clone());
                assert_eq!(part, data[run.clone()], "{run:?}");
                assert_eq!(part.is_spilled(), whole.is_spilled());
                assert_eq!(part, whole.run(run.clone()), "the same range of the same bytes");
                if run.len() > 2 {
                    assert_eq!(part.run(1..run.len() - 1), data[run.start + 1..run.end - 1], "a range of {run:?}");
                }
            }
            assert_ne!(whole.run(0..4098), whole.run(1..4099), "two ranges of the same bytes");
            let last = whole.run(7..9);
            drop(whole);
            assert_eq!(last, data[7..9]);
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file is removed with its last range: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    #[should_panic(expected = "a run 2..5 of 4 bytes")]
    fn a_run_past_the_last_byte_is_refused() {
        drop(Bytes::from(vec![0u8; 9]).run(3..7).run(2..5));
    }

    /// A copy the system refuses the memory for is in a spill file, the same
    /// bytes; one of no bytes is in memory.
    #[test]
    fn a_copy_the_memory_refuses_is_in_a_spill_file() {
        let data = varied(1 << 20);
        let held = Bytes::copied(&data).expect("the memory holds it");
        assert!(!held.is_spilled());
        assert_eq!(held, data);
        let ceiling = Ceiling::vectors(16);
        let (spilled, empty) = (Bytes::copied(&data), Bytes::copied(b""));
        drop(ceiling);
        let spilled = spilled.expect("the spill file holds it");
        assert!(spilled.is_spilled());
        assert_eq!(spilled, data);
        let empty = empty.expect("no bytes need no memory");
        assert!(empty.is_empty() && !empty.is_spilled());
    }

    /// `len` bytes that no run makes up and that repeat only every 4,099
    /// bytes, a count no page and no megabyte is a multiple of, so bytes put
    /// a page or a megabyte from their place do not read as the right ones.
    fn varied(len: usize) -> Vec<u8> {
        let block: Vec<u8> = (0..4099u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let mut bytes = Vec::with_capacity(len + block.len());
        while bytes.len() < len {
            bytes.extend_from_slice(&block);
        }
        bytes.truncate(len);
        bytes
    }

    /// An empty buffer of each kind: in a vector with no room, in a vector
    /// with room, and in reserved address space.
    fn each_buffer() -> [(&'static str, Buffer); 3] {
        [
            ("a vector", Buffer::new()),
            ("a vector with room", Buffer::with_capacity(64)),
            ("reserved address space", Buffer::reserved(4 * REGION_STEP).expect("address space for four steps")),
        ]
    }

    /// A buffer is pushed to, extended, written in place, cut and read as a
    /// vector is, wherever its bytes are; a clone of it is a copy in a vector
    /// of the exact length, and it compares with a buffer, a slice, an array
    /// and a vector.
    #[test]
    fn a_buffer_is_written_cut_and_read_as_a_vector_is() {
        let data = varied(3000);
        for (kind, mut buffer) in each_buffer() {
            let mut model: Vec<u8> = Vec::new();
            assert!(buffer.is_empty() && buffer == model, "{kind}: no bytes yet");
            for &byte in &data[..300] {
                buffer.push(byte);
                model.push(byte);
            }
            buffer.extend_from_slice(&data[300..2000]);
            model.extend_from_slice(&data[300..2000]);
            buffer.extend(data[2000..].iter().copied());
            model.extend(data[2000..].iter().copied());
            assert_eq!(buffer, model, "{kind}: after the appends");
            assert!(buffer.capacity() >= buffer.len(), "{kind}: the bytes have room");
            buffer[7] = 0xEE;
            model[7] = 0xEE;
            buffer.as_mut_slice()[100..200].fill(3);
            model[100..200].fill(3);
            buffer.reserve(10);
            buffer.reserve_exact(5000);
            assert!(buffer.capacity() - buffer.len() >= 5000, "{kind}: room for what was asked");
            assert_eq!(buffer, model, "{kind}: after the writes in place and the room made");
            buffer.truncate(5000);
            assert_eq!(buffer.len(), 3000, "{kind}: a cut past the end cuts nothing");
            buffer.truncate(1234);
            model.truncate(1234);
            buffer.push(9);
            model.push(9);
            assert_eq!(buffer, model, "{kind}: a byte pushed after a cut lands right after it");
            let copy = buffer.clone();
            assert!(!copy.is_reserved() && copy == buffer && copy.capacity() == copy.len(), "{kind}: a clone is a copy in a vector");
            assert_eq!(Vec::from(copy), model);
            assert_eq!(model, buffer, "{kind}: a vector compares with a buffer");
            assert_eq!(buffer.as_slice(), &model[..]);
            assert_eq!(format!("{buffer:?}"), format!("{model:?}"), "{kind}: it prints as its bytes");
            buffer.clear();
            assert!(buffer.is_empty(), "{kind}: cleared");
            buffer.extend_from_slice(b"again");
            assert_eq!(buffer, b"again");
            assert_eq!(buffer, *b"again");
            assert_eq!(buffer, &b"again"[..]);
            assert_eq!(buffer.as_ref(), b"again");
            assert_eq!(buffer.into_vec(), b"again", "{kind}: handed over as a vector");
        }
        assert!(Buffer::default().is_empty() && !Buffer::default().is_reserved());
        assert_eq!(Buffer::from(&b"abc"[..]), Buffer::from(b"abc".to_vec()));
    }

    /// A buffer in reserved address space is backed by memory a step at a
    /// time as it is written, and keeps its bytes where they are as it
    /// grows.
    #[test]
    fn a_buffer_in_reserved_address_space_never_moves_its_bytes() {
        let mut buffer = Buffer::reserved(3 * REGION_STEP).expect("address space for three steps");
        assert!(buffer.is_reserved() && buffer.is_empty() && buffer.capacity() == 0, "nothing is backed before a byte is written");
        buffer.push(1);
        let first = buffer.as_ptr();
        assert_eq!(buffer.capacity(), REGION_STEP, "the first step is backed");
        let chunk = varied(REGION_STEP / 2 + 1);
        for _ in 0..5 {
            buffer.extend_from_slice(&chunk);
        }
        assert_eq!(buffer.as_ptr(), first, "no byte moved");
        assert_eq!(buffer.capacity(), 3 * REGION_STEP, "every step written into is backed");
        assert_eq!(buffer.len(), 1 + 5 * chunk.len());
        assert!(buffer[0] == 1 && buffer[1..].chunks(chunk.len()).all(|part| part == chunk), "the bytes are the ones written");
    }

    /// A buffer asked for more room than its address space holds hands its
    /// bytes to a vector and goes on there.
    #[test]
    fn a_buffer_past_its_reserved_address_space_goes_on_in_a_vector() {
        let mut buffer = Buffer::reserved(1).expect("address space for a step");
        let chunk = varied(REGION_STEP / 2);
        buffer.extend_from_slice(&chunk);
        buffer.extend_from_slice(&chunk);
        assert!(buffer.is_reserved() && buffer.len() == REGION_STEP, "a whole step is written where it was reserved");
        buffer.push(7);
        assert!(!buffer.is_reserved(), "the byte past it went to a vector");
        assert_eq!(buffer.len(), REGION_STEP + 1);
        assert!(buffer[..chunk.len()] == chunk[..] && buffer[chunk.len()..REGION_STEP] == chunk[..] && buffer[REGION_STEP] == 7, "with every byte written before");
    }

    /// A buffer in a vector that is to move at a step stays in the vector
    /// while the vector grows to less than a megabyte, and moves its bytes
    /// into reserved address space, once, when the vector would grow to a
    /// megabyte or more; its bytes then stay where they are. One whose
    /// reservation would be under a step, and one in a vector told nothing,
    /// stay in the vector.
    #[test]
    fn a_buffer_that_moves_at_a_step_moves_into_reserved_address_space_once() {
        let piece = varied(64 << 10);
        let mut moving = Buffer::with_capacity(16);
        moving.move_at_a_step(4 * REGION_STEP);
        let mut expected: Vec<u8> = Vec::new();
        // The vector doubles to half a megabyte, and its next growth would
        // take it to a megabyte.
        while expected.len() + piece.len() <= REGION_STEP / 2 {
            moving.extend_from_slice(&piece);
            expected.extend_from_slice(&piece);
        }
        assert!(!moving.is_reserved() && moving.capacity() == REGION_STEP / 2, "to half a megabyte the bytes stay in the vector");
        moving.extend_from_slice(&piece);
        expected.extend_from_slice(&piece);
        assert!(moving.is_reserved(), "a growth to a megabyte moves the bytes");
        let first = moving.as_ptr();
        for _ in 0..20 {
            moving.extend_from_slice(&piece);
            expected.extend_from_slice(&piece);
        }
        assert_eq!(moving.as_ptr(), first, "the bytes move once");
        assert_eq!(moving, expected);
        let mut short = Buffer::with_capacity(16);
        short.move_at_a_step(REGION_STEP / 2);
        let mut plain = Buffer::with_capacity(16);
        for _ in 0..20 {
            short.extend_from_slice(&piece);
            plain.extend_from_slice(&piece);
        }
        assert!(!short.is_reserved() && !plain.is_reserved(), "no move under a step's reservation, and none unasked");
        assert!(short == plain && plain.len() == 20 * piece.len());
    }

    /// No address space is reserved for no bytes, or for more bytes than an
    /// address counts.
    #[test]
    fn a_buffer_of_no_bytes_or_of_too_many_reserves_nothing() {
        assert!(Buffer::reserved(0).is_none());
        assert!(Buffer::reserved(usize::MAX).is_none());
    }

    /// A buffer asked for more room than any system gives says what was
    /// refused, the room it asked for, and keeps its bytes and its room,
    /// wherever its bytes are; one asked for more than an address counts is
    /// refused as many bytes as an address counts. It makes the room the
    /// system gives after.
    #[test]
    fn a_buffer_refused_room_says_so_and_keeps_its_bytes() {
        let data = varied(5000);
        let past = isize::MAX as usize;
        for (kind, mut buffer) in each_buffer() {
            buffer.extend_from_slice(&data);
            let (at, room, reserved) = (buffer.as_ptr(), buffer.capacity(), buffer.is_reserved());
            for (asked, refused) in [("reserve", buffer.try_reserve(past)), ("reserve_exact", buffer.try_reserve_exact(past))] {
                assert_eq!(refused, Err(Refused::Memory { bytes: data.len() + past }), "{kind}: try_{asked} past what a system gives");
            }
            assert_eq!(buffer.try_reserve(usize::MAX), Err(Refused::Memory { bytes: usize::MAX }), "{kind}: more than an address counts");
            assert_eq!(buffer.try_reserve_exact(usize::MAX), Err(Refused::Memory { bytes: usize::MAX }), "{kind}: more than an address counts");
            assert!(buffer == data && buffer.as_ptr() == at, "{kind}: the bytes are where they were");
            assert!(buffer.capacity() == room && buffer.is_reserved() == reserved, "{kind}: the room is as it was");
            buffer.try_reserve(1000).expect("room the system gives");
            assert!(buffer.capacity() - buffer.len() >= 1000, "{kind}: the room asked");
            buffer.try_extend_from_slice(b"more").expect("room the system gives");
            assert!(buffer[..data.len()] == data[..] && buffer[data.len()..] == *b"more", "{kind}: appended after the refusals");
        }
    }

    /// A buffer in reserved address space whose next step the system will
    /// not back says so, the memory refused being the steps it asked
    /// backed, and keeps its bytes where they are; once the system backs
    /// the step, the buffer goes on there. A vector that was to move into
    /// reserved address space the system will not back goes on in the
    /// vector.
    #[test]
    fn a_buffer_the_system_refuses_a_step_says_so_and_keeps_its_bytes_in_place() {
        let chunk = varied(REGION_STEP / 4);
        let mut buffer = Buffer::reserved(4 * REGION_STEP).expect("address space for four steps");
        let ceiling = Ceiling::at(REGION_STEP);
        for _ in 0..4 {
            buffer.try_extend_from_slice(&chunk).expect("the first step is backed");
        }
        let at = buffer.as_ptr();
        assert_eq!((buffer.len(), buffer.capacity()), (REGION_STEP, REGION_STEP));
        assert_eq!(buffer.try_extend_from_slice(b"x"), Err(Refused::Memory { bytes: REGION_STEP }));
        assert_eq!(buffer.try_reserve(1), Err(Refused::Memory { bytes: REGION_STEP }));
        assert_eq!(buffer.try_reserve_exact(2 * REGION_STEP), Err(Refused::Memory { bytes: 2 * REGION_STEP }));
        assert!(buffer.is_reserved() && buffer.as_ptr() == at, "the bytes stay where they are");
        assert_eq!((buffer.len(), buffer.capacity()), (REGION_STEP, REGION_STEP), "with the room as it was");
        drop(ceiling);
        buffer.try_extend_from_slice(b"x").expect("the system backs the next step");
        assert!(buffer.as_ptr() == at && buffer.capacity() == 2 * REGION_STEP, "the next step is backed where the bytes are");
        assert!(buffer[..REGION_STEP].chunks(chunk.len()).all(|part| part == chunk) && buffer[REGION_STEP] == b'x');

        let piece = varied(64 << 10);
        let mut moving = Buffer::with_capacity(16);
        moving.move_at_a_step(4 * REGION_STEP);
        let mut expected: Vec<u8> = Vec::new();
        let ceiling = Ceiling::at(0);
        for _ in 0..20 {
            moving.try_extend_from_slice(&piece).expect("the vector grows");
            expected.extend_from_slice(&piece);
        }
        drop(ceiling);
        assert!(!moving.is_reserved(), "no step backed, so the bytes stay in the vector");
        assert_eq!(moving, expected);
    }

    /// A vector grows as a vector grows: to twice its room where that is
    /// more, to no fewer than eight elements of a byte or four larger ones,
    /// or by what is asked alone where the growth is exact. One asked for
    /// more than any system gives says what was refused and is left as it
    /// was.
    #[test]
    fn a_vector_grows_as_a_vector_does_or_says_what_was_refused() {
        fn as_a_vector<T: Clone>(kind: &str, element: T) {
            for (len, room) in [(0, 0), (0, 3), (3, 3), (5, 9), (64, 64), (100, 300)] {
                for (more, exact) in [(1, false), (2, false), (9, false), (500, false), (1, true), (500, true)] {
                    let mut ours: Vec<T> = Vec::with_capacity(room);
                    ours.resize(len, element.clone());
                    let mut theirs: Vec<T> = Vec::with_capacity(room);
                    theirs.resize(len, element.clone());
                    grow(&mut ours, more, exact).expect("room the system gives");
                    if exact {
                        theirs.reserve_exact(more);
                    } else {
                        theirs.reserve(more);
                    }
                    assert_eq!(ours.capacity(), theirs.capacity(), "{kind}: {len} held in room for {room}, {more} more, exact {exact}");
                }
            }
            let mut held: Vec<T> = vec![element; 3];
            let room = held.capacity();
            let past = isize::MAX as usize;
            assert!(matches!(grow(&mut held, past, false), Err(Refused::Memory { bytes }) if bytes >= past), "{kind}: past what a system gives");
            assert_eq!(grow(&mut held, usize::MAX, true), Err(Refused::Memory { bytes: usize::MAX }), "{kind}: past what an address counts");
            assert!(held.len() == 3 && held.capacity() == room, "{kind}: the vector is as it was");
        }
        as_a_vector("bytes", 7u8);
        as_a_vector("four-byte elements", 7u32);
        as_a_vector("elements of two thousand bytes", [7u8; 2000]);
    }

    /// Zero bytes are made as `vec![0u8; len]` makes them, in room of those
    /// bytes alone. More than the ceiling a test holds are refused, as a
    /// system with no more memory refuses them, and so are more than one
    /// allocation may be, each refusal saying how many bytes were asked.
    #[test]
    fn zero_bytes_are_made_as_a_vector_makes_them_or_refused() {
        for len in [0, 1, 7, 4096, REGION_STEP + 5] {
            match zeroed(len) {
                Ok(zeros) => assert!(zeros == vec![0u8; len] && zeros.capacity() == len, "{len} zero bytes in room for {}", zeros.capacity()),
                Err(refused) => panic!("{len} zero bytes: {refused}"),
            }
        }
        let ceiling = Ceiling::at(4096);
        let at_the_ceiling = zeroed(4096);
        let past_the_ceiling = zeroed(4097);
        drop(ceiling);
        match at_the_ceiling {
            Ok(zeros) => assert_eq!(zeros.len(), 4096, "as many zero bytes as the ceiling"),
            Err(refused) => panic!("4096 zero bytes under a ceiling of 4096: {refused}"),
        }
        match past_the_ceiling {
            Ok(zeros) => panic!("{} zero bytes made past a ceiling of 4096", zeros.len()),
            Err(refused) => assert_eq!(refused, Refused::Memory { bytes: 4097 }),
        }
        for len in [isize::MAX as usize + 1, usize::MAX] {
            match zeroed(len) {
                Ok(zeros) => panic!("{} zero bytes made past what an allocation may be", zeros.len()),
                Err(refused) => assert_eq!(refused, Refused::Memory { bytes: len }),
            }
        }
    }

    /// A ceiling over vectors refuses a vector's growth past it, through
    /// [`grow`] and through a buffer's vector, as the room asked; it leaves
    /// zeroed bytes to [`Ceiling::at`], and once it is dropped the vector
    /// grows.
    #[test]
    fn a_ceiling_over_vectors_refuses_their_growth_past_it() {
        let ceiling = Ceiling::vectors(64);
        let mut held: Vec<u8> = Vec::new();
        let at_most = grow(&mut held, 64, true);
        let past = grow(&mut held, 65, true);
        let mut buffer = Buffer::new();
        let buffer_past = buffer.try_reserve_exact(100);
        let zeros = zeroed(100);
        drop(ceiling);
        if let Err(refused) = at_most {
            panic!("64 bytes under a ceiling of 64: {refused}");
        }
        match past {
            Ok(()) => panic!("room for 65 bytes made past a ceiling of 64"),
            Err(refused) => assert_eq!(refused, Refused::Memory { bytes: 65 }),
        }
        match buffer_past {
            Ok(()) => panic!("room for 100 bytes made in a buffer's vector past a ceiling of 64"),
            Err(refused) => assert_eq!(refused, Refused::Memory { bytes: 100 }),
        }
        match zeros {
            Ok(zeros) => assert_eq!(zeros.len(), 100, "zeroed bytes are under Ceiling::at alone"),
            Err(refused) => panic!("100 zeroed bytes under a ceiling over vectors: {refused}"),
        }
        if let Err(refused) = grow(&mut held, 65, true) {
            panic!("the vector grows once the ceiling is gone: {refused}");
        }
        assert!(held.capacity() >= 65);
    }

    /// A store kept in memory whose room the system refuses is refused as
    /// memory, with the room it asked: a writer of 100 records of eight bytes,
    /// a scratch store started at that count, which keeps its room as it was,
    /// a stack's next record past the room, which leaves the stack as it was,
    /// and a stack's range read back. Once the memory is given each is made.
    #[test]
    fn a_store_in_memory_the_system_refuses_is_refused_as_memory() {
        let place = Placement::Measured;
        let mut scratch: Scratch<u64> = Scratch::default();
        let mut stack: Stack<u64> = Stack::with_block(&place, 4);
        for k in 0..8 {
            stack.push(k).expect("eight records fit before the ceiling");
        }
        let ceiling = Ceiling::vectors(64);
        let writer = Writer::<u64>::new(100, None);
        let started = scratch.start(100, &place);
        let pushed = stack.push(8);
        drop(ceiling);
        let memory = |what: &str, found: Result<(), SpillError>, bytes: usize| match found {
            Ok(()) => panic!("{what} made past a ceiling of 64 bytes"),
            Err(refused) => assert_eq!(refused, SpillError::Refused(Refused::Memory { bytes }), "{what}"),
        };
        memory("a writer of 100 records", writer.map(drop), 800);
        memory("a scratch store of 100 records", started, 800);
        assert_eq!(scratch.room, 0, "a scratch store whose room was refused keeps the room it had");
        memory("a stack's ninth record", pushed, 128);
        assert_eq!((stack.len(), stack.get(7).expect("the last record")), (8, 7), "the stack is as it was");
        let ceiling = Ceiling::vectors(16);
        let ranged = stack.range(0, 8);
        drop(ceiling);
        memory("a stack's range of eight records", ranged.map(drop), 64);
        Writer::<u64>::new(100, None).expect("a writer once the memory is given");
        scratch.start(100, &place).expect("a scratch store once the memory is given");
        stack.push(8).expect("the ninth record once the memory is given");
        assert_eq!(stack.range(0, 9).expect("the records read back"), (0..9).collect::<Vec<u64>>());
    }

    /// A read error's words are made over and its kind stays: words a
    /// reader puts before a part's, on bytes that break the format and on a
    /// refusal of memory and of a store.
    #[test]
    fn a_read_error_is_reworded_and_keeps_its_kind() {
        let store = Refused::Store { path: PathBuf::from("spill"), why: "the disk is full".to_string() };
        for (error, kind) in [
            (ReadError::Invalid("the data ends".to_string()), ReadErrorKind::Invalid),
            (ReadError::from(Refused::Memory { bytes: 4096 }), ReadErrorKind::Memory),
            (ReadError::from(store.clone()), ReadErrorKind::Store),
        ] {
            let had = error.to_string();
            let reworded = error.clone().reworded(|words| format!("strip 1: {words}"));
            assert_eq!((reworded.kind(), reworded.to_string()), (kind, format!("strip 1: {had}")));
            match (error, reworded) {
                (ReadError::Refused { refused, .. }, ReadError::Refused { refused: kept, .. }) => assert_eq!(refused, kept),
                (ReadError::Invalid(_), ReadError::Invalid(_)) => {}
                (error, reworded) => panic!("{error:?} reworded as {reworded:?}"),
            }
        }
    }

    /// What the system refused is said in words.
    #[test]
    fn a_refusal_says_what_was_refused_in_words() {
        assert_eq!(Refused::Memory { bytes: 1_048_576 }.to_string(), "the system refused 1048576 bytes of memory");
        let path = Path::new("spill").join("trex-spill-1-0.bin");
        let store = Refused::Store { path: path.clone(), why: "the disk is full".to_string() };
        assert_eq!(store.to_string(), format!("the system refused the spill store at {}: the disk is full", path.display()));
    }

    /// A reading's error says which of three it is and reads in words as it
    /// displays: what breaks in the bytes, memory refused or a store
    /// refused, a refusal with the reading's words beside it. A spill error
    /// turns into one with its refusal kept as a refusal and the rest in
    /// words.
    #[test]
    fn a_read_error_says_which_of_three_it_is_and_reads_in_words() {
        let invalid = ReadError::from("a value expected at byte 6");
        let memory = ReadError::from(Refused::Memory { bytes: 4096 });
        let path = Path::new("spill").join("trex-spill-1-0.bin");
        let refused = Refused::Store { path: path.clone(), why: "the disk is full".to_string() };
        let store = ReadError::from(refused.clone());
        assert_eq!([invalid.kind(), memory.kind(), store.kind()], [ReadErrorKind::Invalid, ReadErrorKind::Memory, ReadErrorKind::Store]);
        assert_eq!(String::from(invalid), "a value expected at byte 6");
        assert_eq!(memory.to_string(), "the system refused 4096 bytes of memory");
        assert_eq!(String::from(store.clone()), format!("the system refused the spill store at {}: the disk is full", path.display()));
        assert_eq!(ReadError::from(store_refused(&path, "the disk is full")), store);
        let worded = ReadError::Refused { refused, words: "json: the stack at byte 9: the store refused".to_string() };
        assert_eq!((worded.kind(), worded.to_string()), (ReadErrorKind::Store, "json: the stack at byte 9: the store refused".to_string()));
        assert_eq!(ReadError::from(SpillError::Count { counted: 3, made: 2 }), ReadError::Invalid("2 records were made where the count gave 3".to_string()));
        let setting = ReadError::from(SpillError::Setting("TREX_SPILL is x, and the one value it takes is always".to_string()));
        assert_eq!(setting.kind(), ReadErrorKind::Invalid);
        assert_eq!(String::from(SpillError::Setting("words".to_string())), "words");
    }

    /// While a thread holds a guard naming a folder, every structure the
    /// measured placement makes there goes to that folder whatever its size,
    /// and a folder that is not there refuses the store, naming the file it
    /// would have made. Dropped, the guard sends nothing there.
    #[test]
    fn a_forced_folder_takes_every_structure_and_a_missing_one_refuses_the_store() {
        let missing = std::env::temp_dir().join(format!("trex-forced-{}", std::process::id())).join("missing");
        let forced = Forced::to(missing.clone());
        match Placement::Measured.folder_for(1, 8) {
            Ok(folder) => assert_eq!(folder.as_ref(), Some(&missing)),
            Err(why) => panic!("the placement's folder could not be read: {why}"),
        }
        match Placement::Measured.room() {
            Ok(room) => assert_eq!(room, None, "every structure spills"),
            Err(why) => panic!("the placement's room could not be read: {why}"),
        }
        match Placement::Measured.holds(1) {
            Ok(holds) => assert!(!holds, "not even a byte is held in memory"),
            Err(why) => panic!("whether the placement holds a byte could not be read: {why}"),
        }
        assert_eq!(Placement::Measured.spill_folder(), missing);
        match Writer::<u64>::placed(4, &Placement::Measured) {
            Ok(_made) => panic!("a store made in a folder that is not there"),
            Err(refused) => assert!(matches!(&refused, SpillError::Refused(Refused::Store { path, .. }) if path.starts_with(&missing)), "{refused}"),
        }
        drop(forced);
        assert_ne!(Placement::Measured.spill_folder(), missing);
    }

    /// Bytes take a buffer where its bytes are, a vector or reserved address
    /// space, with no byte moved; a clone shares them and reads them after
    /// the first is dropped; and bytes held either way are equal where the
    /// bytes are.
    #[test]
    fn bytes_take_a_buffer_where_its_bytes_are() {
        let data = varied(REGION_STEP + 5000);
        for (kind, mut buffer) in each_buffer() {
            buffer.extend_from_slice(&data);
            let at = buffer.as_ptr();
            let bytes = Bytes::from(buffer);
            assert_eq!(bytes.as_ptr(), at, "{kind}: no byte moved");
            assert!(!bytes.is_spilled(), "{kind}: no file was made");
            assert_eq!(bytes, data, "{kind}: the bytes written");
            let clone = bytes.clone();
            assert_eq!(clone.as_ptr(), at, "{kind}: a clone shares the bytes");
            assert_eq!(clone, bytes);
            drop(bytes);
            assert_eq!(clone, data, "{kind}: a clone reads them after the first is dropped");
            assert_eq!(clone, Bytes::from(data.clone()), "{kind}: equal to the same bytes in memory");
        }
        let empty = Bytes::from(Buffer::reserved(REGION_STEP).expect("address space for a step"));
        assert!(empty.is_empty() && !empty.is_spilled(), "a buffer of no bytes hands over no bytes");
    }

    /// A reading that splits anywhere reads bytes held in reserved address
    /// space as it reads them in memory, and joins across a split of them at
    /// any byte, the megabyte where the memory behind them was extended
    /// among them.
    #[test]
    fn a_cut_reads_reserved_bytes_as_it_reads_them_in_memory() {
        use crate::lattice::{Cut, Feeds, FirstNul, Monoid, Present};
        /// The readings held to the law over the bytes.
        type All = (Feeds, FirstNul, Present);
        let data: Vec<u8> = varied(REGION_STEP + 70_000).into_iter().map(|byte| if byte < 8 { b'\n' } else { byte }).collect();
        let memory = Bytes::from(data.clone());
        let mut buffer = Buffer::reserved(data.len()).expect("address space for the bytes");
        buffer.extend_from_slice(&data);
        let reserved = Bytes::from(buffer);
        assert_eq!(All::of(&reserved), All::of(&memory));
        for cut in [0, 1, 4096, REGION_STEP - 1, REGION_STEP, REGION_STEP + 1, data.len()] {
            assert_eq!(All::of(&reserved), All::of(&reserved[..cut]).join(&All::of(&reserved[cut..])), "split at {cut}");
        }
    }

    #[test]
    fn no_records_make_no_file() {
        let empty: Store<Token> = Writer::new(0, Some(&std::env::temp_dir())).expect("a writer").finish().expect("no records");
        assert!(!empty.is_spilled() && empty.is_empty());
    }

    #[test]
    fn a_stack_moves_its_older_records_to_a_file_and_reads_them_back_in_order() {
        let folder = std::env::temp_dir().join(format!("trex-stack-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let mut stack: Stack<u64> = Stack::with_block(&Placement::Spill(folder.clone()), 4);
        let mut model: Vec<u64> = Vec::new();
        let mut next = 0u64;
        let mut most_blocks = 0;
        // Rounds of pushes and pops that cross the blocks' edges both ways.
        for (pushes, pops) in [(30, 12), (20, 25), (9, 3), (40, 59)] {
            for _ in 0..pushes {
                stack.push(next).expect("pushes");
                model.push(next);
                next += 1;
            }
            most_blocks = most_blocks.max(stack.blocks);
            // A record reads the same from the file as from memory.
            for at in [0, model.len() / 2, model.len() - 1] {
                assert_eq!(stack.get(at).expect("reads"), model[at], "record {at}");
            }
            for _ in 0..pops {
                assert_eq!(stack.pop().expect("pops"), model.pop());
            }
            assert_eq!((stack.len(), stack.last()), (model.len(), model.last()));
        }
        assert_eq!(stack.pop().expect("pops"), None);
        assert!(most_blocks >= 6, "the older records went to the file, {most_blocks} blocks at most");
        drop(stack);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "the stack's file goes with it: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn a_stack_with_room_in_memory_makes_no_file() {
        let mut stack: Stack<u64> = Stack::with_block(&Placement::Measured, 4);
        for k in 0..100 {
            stack.push(k).expect("pushes");
        }
        assert!(stack.file.is_none() && stack.blocks == 0);
        assert_eq!((stack.len(), stack.last()), (100, Some(&99)));
        assert_eq!(stack.pop().expect("pops"), Some(99));
    }

    #[test]
    fn a_stack_record_in_the_file_is_set_in_place() {
        let folder = std::env::temp_dir().join(format!("trex-stack-set-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let mut stack: Stack<u64> = Stack::with_block(&Placement::Spill(folder.clone()), 4);
        for k in 0..20 {
            stack.push(k).expect("pushes");
        }
        assert!(stack.blocks > 0, "the older records went to the file");
        stack.set(1, 101).expect("sets in the file");
        stack.set(19, 119).expect("sets in memory");
        let mut popped = Vec::new();
        while let Some(k) = stack.pop().expect("pops") {
            popped.push(k);
        }
        popped.reverse();
        let want: Vec<u64> = (0..20).map(|k| if k == 1 || k == 19 { k + 100 } else { k }).collect();
        assert_eq!(popped, want);
        drop(stack);
        std::fs::remove_dir(&folder).expect("the stack's file goes with it");
    }

    #[test]
    fn a_queue_moves_its_middle_records_to_a_file_and_gives_them_back_in_order() {
        let folder = std::env::temp_dir().join(format!("trex-queue-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        let mut queue: Queue<u64> = Queue::with_block(&Placement::Spill(folder.clone()), 4);
        let mut model: VecDeque<u64> = VecDeque::new();
        let mut next = 0u64;
        let mut most_blocks = 0;
        // Rounds of pushes and takes that cross the blocks' edges, with a
        // record changed in the oldest block, the file and the newest.
        for (pushes, takes) in [(30, 12), (20, 25), (9, 3), (40, 59)] {
            for _ in 0..pushes {
                queue.push_back(next).expect("pushes");
                model.push_back(next);
                next += 1;
            }
            most_blocks = most_blocks.max(queue.blocks);
            for at in [0, model.len() / 2, model.len() - 1] {
                queue.update(at, |k| *k += 1000).expect("changes");
                model[at] += 1000;
            }
            for _ in 0..takes {
                assert_eq!(queue.pop_front().expect("takes"), model.pop_front());
            }
            assert_eq!((queue.len(), queue.front()), (model.len(), model.front()));
        }
        assert!(queue.is_empty());
        assert_eq!(queue.pop_front().expect("takes"), None);
        assert!(most_blocks >= 6, "the middle records went to the file, {most_blocks} blocks at most");
        drop(queue);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "the queue's file goes with it: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn records_sorted_in_runs_merge_in_the_order_a_stable_sort_gives() {
        let folder = std::env::temp_dir().join(format!("trex-sorted-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        // Ten thousand numbers in a scrambled order, sorted by their value
        // over 7, so many keys are equal and keep the order they came in.
        let input: Vec<u64> = (0..10_000u64).map(|k| (k * 7919) % 10_000).collect();
        let key = |n: &u64| *n / 7;
        let mut want = input.clone();
        want.sort_by_key(key);
        // In memory one run is sorted; in the spill folder, with no room,
        // runs of 64 are sorted into a file and merged.
        for place in [Placement::Measured, Placement::Spill(folder.clone())] {
            let got = sorted_in_blocks(input.len(), input.iter().map(|&n| Ok::<_, SpillError>(n)), &place, 64, key).expect("sorts");
            assert_eq!(got.as_slice(), &want[..], "{place:?}");
        }
        match sorted_in_blocks(5, [1u64, 2, 3].map(Ok::<_, SpillError>), &Placement::Measured, 64, |n: &u64| *n) {
            Ok(_) => panic!("three records sorted where five were counted"),
            Err(why) => assert_eq!(why, SpillError::Count { counted: 5, made: 3 }, "fewer records than counted"),
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    #[test]
    fn a_queue_with_room_in_memory_makes_no_file() {
        let mut queue: Queue<u64> = Queue::with_block(&Placement::Measured, 4);
        for k in 0..100 {
            queue.push_back(k).expect("pushes");
        }
        assert!(queue.file.is_none() && queue.blocks == 0);
        assert_eq!((queue.len(), queue.front()), (100, Some(&0)));
        assert_eq!(queue.pop_front().expect("takes"), Some(0));
    }
}
