//! The plain-slice cache: what a call over plain bytes keeps of the lex it
//! made, found again by a later call over the same buffer.
//!
//! A call such as [`crate::scan`] over a byte slice not seen before notes the
//! buffer's address and length and keeps nothing, which costs it nothing
//! measurable. The second call at that address and length keeps the whole lex
//! it makes, where its route makes one, in a lattice of its own with the key of
//! the bytes ([`crate::lattice::ContentKey`]). Every later call there makes the
//! key of the bytes now and, where it matches, reads the kept lex as a scan
//! through an [`crate::lattice::Input`] reads it, by the route the scans' table
//! chose for a file that held those bytes where it chose one. Where the key does
//! not match, the buffer changed since, and the lattice drops what it kept of the
//! old bytes before anything reads it. Keeping a lex costs 1.15 to 1.93 times a
//! plain scan when it happens, and a call that reads a kept lex runs at 0.14 to
//! 0.51 of one, measured over 16 MB of prose, code, wiki text, logs and data
//! (`examples/what_a_plain_cache_saves.rs`), which is why the first call over a
//! buffer only notes it: a buffer scanned once costs nothing more. Which call
//! keeps is [`Keep`], set for a measurement. The kept readings count against the
//! process's memory limit like every input's, the least recently read giving
//! way first.
//!
//! A time assertion's stream takes a place too, found by the key of its bytes
//! rather than by an address, since each pattern that names a stream reads its
//! bytes anew: the lattice there keeps what the assertion read of the stream,
//! so a later pattern naming the same bytes reads it again (`stream_lattice`).
//! Streams and buffers share the cache's places, and [`Keep::Off`] keeps
//! neither.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::ast::Pattern;
use crate::engine::{Lexed, Span};
use crate::lattice::kept::Table;
use crate::lattice::{CHUNK, ContentKey, Input, Lattice};

/// When a plain call keeps the lex it made. [`Keep::Second`] is what the owner
/// chose, by measurement; the others are for measuring against it.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// The first call over a buffer that lexes the whole input keeps its lex and
    /// makes the key, so the second call reads it.
    First,
    /// The first call over a buffer only notes it; the second at the same
    /// address and length keeps the lex it makes and the key, so the third call
    /// reads it.
    Second,
    /// No call keeps anything or notes a buffer.
    Off,
}

static KEEP: AtomicU8 = AtomicU8::new(1);

/// When plain calls keep their lex in this process, for a measurement that sets
/// each in turn.
#[doc(hidden)]
pub fn set_keep(keep: Keep) {
    KEEP.store(
        match keep {
            Keep::First => 0,
            Keep::Second => 1,
            Keep::Off => 2,
        },
        Ordering::Relaxed,
    );
}

fn keep() -> Keep {
    match KEEP.load(Ordering::Relaxed) {
        0 => Keep::First,
        1 => Keep::Second,
        _ => Keep::Off,
    }
}

/// How many places the cache notes at the most, buffers and streams together;
/// past it, a buffer seen once goes first, then the place whose lattice only the
/// cache holds and was read least recently, then the place whose lattice a
/// pattern or a call still holds and was read least recently.
const PLACES: usize = 64;

/// A place the cache notes: a buffer by its address and length, or a time
/// assertion's stream by the key of its bytes, their length and a key of what
/// is read of them.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Place {
    Buffer(usize, usize),
    Stream(ContentKey, usize, u64),
}

/// What is noted of a place: that a buffer was seen, or the lattice kept of it.
type Noted = Option<Arc<Lattice>>;

/// The places a cache notes, each with what is noted of it, found and changed
/// by every thread at once without waiting.
type Places = Table<Place, Noted, PLACES>;

/// The process's cache.
static NOTED: Places = Table::new();

fn place_of(bytes: &[u8]) -> Place {
    Place::Buffer(bytes.as_ptr() as usize, bytes.len())
}

/// The bit of a place's rank set while its lattice is held outside the cache,
/// above every stamp of when a lattice was read.
const HELD: u64 = 1 << 63;

/// How a noted place ranks when the cache makes room, the lowest going first:
/// a buffer seen once, then a place whose lattice only the cache holds, then one
/// whose lattice a pattern or a call still holds, each by when it was last read.
/// Putting out the place of a lattice still held frees none of its memory, and a
/// later pattern naming the same bytes would no longer find it.
fn rank(noted: &Noted) -> u64 {
    noted.as_ref().map_or(0, |lattice| {
        let read = lattice.last_read() + 1;
        if Arc::strong_count(lattice) > 1 { read | HELD } else { read }
    })
}

/// The lattice that keeps what time assertions read of the stream bytes
/// `bytes`, as `reading` keys what is read of them: the one noted for these
/// bytes and that reading, found by the key of the bytes, else a new one noted
/// for them; `None` where plain calls keep nothing in this process. A stream's
/// reading is made whether or not it is kept, so it is kept from the first
/// pattern that reads it. A stream takes one of the cache's [`PLACES`] as a
/// buffer does.
pub(crate) fn stream_lattice(bytes: &[u8], reading: u64) -> Option<Arc<Lattice>> {
    stream_lattice_through(&NOTED, keep(), bytes, reading)
}

/// [`stream_lattice`] through the cache `places`, keeping as `keep` says.
fn stream_lattice_through(places: &Places, keep: Keep, bytes: &[u8], reading: u64) -> Option<Arc<Lattice>> {
    if keep == Keep::Off {
        return None;
    }
    let place = Place::Stream(ContentKey::of(bytes), bytes.len(), reading);
    if let Some(Some(lattice)) = places.get(&place) {
        return Some(lattice);
    }
    places.get_or_put(place, Some(Arc::new(Lattice::new())), rank)
}

/// Forget every buffer noted, for a measurement that times first calls.
#[doc(hidden)]
pub fn forget_all() {
    NOTED.clear();
}

/// The matches of `pattern` in the plain bytes `bytes`, through the cache: the
/// same matches a scan of the bytes finds.
pub(crate) fn scan(pattern: &Pattern, bytes: &[u8]) -> Vec<Span> {
    scan_through(&NOTED, keep(), pattern, bytes)
}

/// [`scan`] through the cache `places`, keeping as `keep` says.
fn scan_through(places: &Places, keep: Keep, pattern: &Pattern, bytes: &[u8]) -> Vec<Span> {
    // A raw search lexes nothing, so it has nothing to keep or to read.
    if keep == Keep::Off || bytes.len() < CHUNK || matches!(pattern, Pattern::Raw(_)) {
        return crate::engine::scan_reading_lex(pattern, bytes, None);
    }
    match places.get(&place_of(bytes)) {
        // A lex may be kept of the buffer: the key says whether the bytes are
        // still the ones it was made of.
        Some(Some(lattice)) if lattice.keeps().content_key => {
            let input = Input::with_checked(bytes, lattice);
            crate::trace::rung("scan", "a buffer seen before, through its lattice", bytes.len());
            crate::engine::scan_read(pattern, &input.read(), true)
        }
        // The buffer was seen, and nothing is kept of it now.
        Some(kept) => scan_keeping(places, pattern, bytes, kept),
        None if keep == Keep::First => scan_keeping(places, pattern, bytes, None),
        None => {
            places.put(place_of(bytes), None, rank);
            crate::engine::scan_reading_lex(pattern, bytes, None)
        }
    }
}

/// A scan of `bytes` as a scan of plain bytes runs, keeping the whole lex it
/// makes, where it makes one, with the key of the bytes, in `lattice` or in a
/// new one, and noting the buffer with it in `places` for the next call there.
/// A scan that makes no whole lex allocates nothing.
fn scan_keeping(places: &Places, pattern: &Pattern, bytes: &[u8], lattice: Noted) -> Vec<Span> {
    let mut kept_in: Noted = None;
    let spans = {
        let mut keep_lex = |_spans: &[Span], lexed: Lexed<'_>| {
            let lattice = lattice.clone().unwrap_or_else(|| Arc::new(Lattice::new()));
            let input = Input::with(bytes, Arc::clone(&lattice));
            let read = input.read();
            let kept = match lexed {
                Lexed::Parts(parts) => read.keep_lexer_parts(parts),
                Lexed::Tokens(tokens) => read.keep_lexer_tokens(tokens),
            };
            if kept {
                // The key says whose lex this is, so a later call at this address
                // reads it only while the buffer holds these bytes.
                let _key = read.content_key();
            }
            drop(read);
            if lattice.keeps().content_key {
                kept_in = Some(lattice);
            }
        };
        crate::engine::scan_reading_lex(pattern, bytes, Some(&mut keep_lex))
    };
    if kept_in.is_some() {
        places.put(place_of(bytes), kept_in, rank);
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lattice::ContentKey;

    /// Lines of a word, a number, a word and a number, more than a chunk of them.
    fn corpus(lines: usize) -> Vec<u8> {
        (0..lines).flat_map(|k| format!("alpha {k} beta {k}\n").into_bytes()).collect()
    }

    fn plain(pattern: &Pattern, bytes: &[u8]) -> Vec<Span> {
        crate::engine::scan_reading_lex(pattern, bytes, None)
    }

    /// What `places` notes of the buffer at `bytes`' address and length: `None`
    /// for a buffer not seen, `Some(None)` for one seen with nothing kept, and
    /// the lattice kept of one.
    fn noted(places: &Places, bytes: &[u8]) -> Option<Noted> {
        places.get(&place_of(bytes))
    }

    /// A first call over a buffer that lexes the whole input keeps the lex and the
    /// key, a repeat finds the same matches through the kept lex, and a buffer
    /// changed in place, at the same address and length, finds its own matches
    /// under its own key.
    #[test]
    fn a_repeat_reads_the_kept_lex_and_a_changed_buffer_finds_only_its_own_matches() {
        let places: Places = Table::new();
        let scan = |pattern: &Pattern, bytes: &[u8]| scan_through(&places, Keep::First, pattern, bytes);
        let mut bytes = corpus(400);
        assert!(bytes.len() > CHUNK);
        let pattern = crate::parse(r"\W \N").expect("the pattern parses");
        let want = plain(&pattern, &bytes);
        assert_eq!(scan(&pattern, &bytes), want, "a first call");
        let lattice = noted(&places, &bytes).flatten().expect("a call that lexed the whole input keeps a lattice of its buffer");
        let keeps = lattice.keeps();
        assert!(keeps.parts || keeps.tokens, "the lex is kept");
        assert!(keeps.content_key, "with the key of the bytes");
        assert_eq!(*lattice.kept().content_key().expect("kept"), ContentKey::of(&bytes));
        assert_eq!(scan(&pattern, &bytes), want, "a repeat through the kept lex");
        bytes[6] = b'x';
        let changed = plain(&pattern, &bytes);
        assert_eq!(changed.len(), want.len() - 1, "the first line lost its first match");
        assert_eq!(scan(&pattern, &bytes), changed, "a buffer changed in place finds its own matches");
        let lattice = noted(&places, &bytes).flatten().expect("the buffer keeps a lattice");
        assert_eq!(*lattice.kept().content_key().expect("kept"), ContentKey::of(&bytes), "under the key of the bytes now");
        assert_eq!(scan(&pattern, &bytes), changed, "and a repeat of the changed buffer");
    }

    /// A call whose route lexes no whole input keeps nothing and notes no buffer;
    /// neither does a call over less than a chunk, a raw search, or any call with
    /// the cache off.
    #[test]
    fn a_call_that_lexes_nothing_notes_no_buffer() {
        let places: Places = Table::new();
        let scan = |pattern: &Pattern, bytes: &[u8]| scan_through(&places, Keep::First, pattern, bytes);
        let bytes = corpus(400);
        let absent = crate::parse(r#""qqqq" \W"#).expect("the pattern parses");
        assert!(scan(&absent, &bytes).is_empty());
        assert!(noted(&places, &bytes).is_none(), "the windows around a literal lexed no whole input");
        let raw = crate::parse_bytes("alpha").expect("the raw search parses");
        assert_eq!(scan(&raw, &bytes).len(), 400);
        assert!(noted(&places, &bytes).is_none(), "a raw search lexes nothing");
        let short = corpus(3);
        let words = crate::parse(r"\W \N").expect("the pattern parses");
        assert_eq!(scan(&words, &short), plain(&words, &short));
        assert!(noted(&places, &short).is_none(), "less than a chunk");
        assert_eq!(scan_through(&places, Keep::Off, &words, &bytes), plain(&words, &bytes));
        assert!(noted(&places, &bytes).is_none(), "the cache off");
    }

    /// Keeping from the second call: the first call over a buffer notes it and
    /// keeps nothing, the second keeps what it lexes, and the third reads it.
    #[test]
    fn keeping_from_the_second_call_notes_first_and_keeps_next() {
        let places: Places = Table::new();
        let scan = |pattern: &Pattern, bytes: &[u8]| scan_through(&places, Keep::Second, pattern, bytes);
        let bytes = corpus(400);
        let pattern = crate::parse(r"\W \N").expect("the pattern parses");
        let want = plain(&pattern, &bytes);
        assert_eq!(scan(&pattern, &bytes), want, "the first call");
        assert!(matches!(noted(&places, &bytes), Some(None)), "the first call notes the buffer and keeps nothing");
        assert_eq!(scan(&pattern, &bytes), want, "the second call");
        let keeps = noted(&places, &bytes).flatten().expect("the second call keeps a lattice").keeps();
        assert!((keeps.parts || keeps.tokens) && keeps.content_key, "the second call keeps the lex and the key");
        assert_eq!(scan(&pattern, &bytes), want, "the third call reads it");
    }

    /// The cache notes 64 places at the most: past it, a buffer seen once gives
    /// way first, then the place whose lattice was read least recently.
    #[test]
    fn a_full_cache_lets_a_buffer_seen_once_go_first_then_the_lattice_read_least_recently() {
        let places: Places = Table::new();
        let pattern = crate::parse(r"\W \N").expect("the pattern parses");
        let buffers: Vec<Vec<u8>> = (0..=PLACES).map(|k| corpus(200 + k)).collect();
        // Two buffers keep a lattice each, the first read before the second.
        for bytes in &buffers[..2] {
            assert_eq!(scan_through(&places, Keep::First, &pattern, bytes), plain(&pattern, bytes));
        }
        // One buffer is seen once, and the rest fill the cache with lattices.
        assert_eq!(scan_through(&places, Keep::Second, &pattern, &buffers[2]), plain(&pattern, &buffers[2]));
        for bytes in &buffers[3..PLACES] {
            assert_eq!(scan_through(&places, Keep::First, &pattern, bytes), plain(&pattern, bytes));
        }
        assert_eq!(places.len(), PLACES, "the cache is full");
        assert!(matches!(noted(&places, &buffers[2]), Some(None)));
        // A new place takes the room of the buffer seen once.
        assert_eq!(scan_through(&places, Keep::First, &pattern, &buffers[PLACES]), plain(&pattern, &buffers[PLACES]));
        assert!(noted(&places, &buffers[2]).is_none(), "the buffer seen once went first");
        assert!(noted(&places, &buffers[0]).flatten().is_some(), "every lattice stays");
        // Then the lattice read least recently: the first buffer's, though the
        // stream after it is new.
        let stream = stream_lattice_through(&places, Keep::First, &buffers[1], 7).expect("a stream's lattice");
        assert!(noted(&places, &buffers[0]).is_none(), "the lattice read least recently went");
        assert!(noted(&places, &buffers[1]).flatten().is_some(), "the next one stays");
        assert!(Arc::ptr_eq(&stream, &stream_lattice_through(&places, Keep::First, &buffers[1], 7).expect("a stream's lattice")));
        assert_eq!(places.len(), PLACES);
    }

    /// A lattice a pattern still holds gives way after every lattice only the
    /// cache holds, however long ago it was read: here a stream's lattice, held
    /// as the pattern naming the stream holds it, is the one read least recently
    /// when the cache is full, and the first buffer's lattice goes in its place.
    #[test]
    fn a_full_cache_keeps_the_place_of_a_lattice_still_held_past_the_ones_only_it_holds() {
        let places: Places = Table::new();
        let pattern = crate::parse(r"\W \N").expect("the pattern parses");
        let buffers: Vec<Vec<u8>> = (0..PLACES).map(|k| corpus(200 + k)).collect();
        let held = stream_lattice_through(&places, Keep::First, &buffers[0], 7).expect("a stream's lattice");
        // The other buffers fill the cache with lattices read after it.
        for bytes in &buffers[1..] {
            assert_eq!(scan_through(&places, Keep::First, &pattern, bytes), plain(&pattern, bytes));
        }
        assert_eq!(places.len(), PLACES, "the cache is full");
        let other = corpus(500);
        assert!(stream_lattice_through(&places, Keep::First, &other, 7).is_some(), "a new stream's lattice");
        assert!(noted(&places, &buffers[1]).is_none(), "the lattice only the cache held and read least recently went");
        let again = stream_lattice_through(&places, Keep::First, &buffers[0], 7).expect("a stream's lattice");
        assert!(Arc::ptr_eq(&held, &again), "the held lattice stays, found by its bytes");
        assert_eq!(places.len(), PLACES);
    }

    /// Threads scanning several buffers through one cache at once, each buffer
    /// by several threads: every call finds what a scan of the plain bytes
    /// finds, and each buffer has one place noted.
    #[test]
    fn threads_scanning_buffers_through_one_cache_find_what_one_thread_finds() {
        let places: Places = Table::new();
        let buffers: Vec<Vec<u8>> = (0..6).map(|k| corpus(300 + 40 * k)).collect();
        let pattern = crate::parse(r"\W \N").expect("the pattern parses");
        let want: Vec<Vec<Span>> = buffers.iter().map(|bytes| plain(&pattern, bytes)).collect();
        std::thread::scope(|scope| {
            for thread in 0..8 {
                let (places, buffers, want, pattern) = (&places, &buffers, &want, &pattern);
                scope.spawn(move || {
                    for k in 0..24 {
                        let which = (k + thread) % buffers.len();
                        assert_eq!(scan_through(places, Keep::Second, pattern, &buffers[which]), want[which], "buffer {which}");
                    }
                });
            }
        });
        assert_eq!(places.len(), buffers.len(), "one place a buffer");
        for (bytes, want) in buffers.iter().zip(&want) {
            // A call that found the buffer unseen notes it seen, and may do so
            // after a later call kept its lex; the next call keeps it again.
            assert_eq!(&scan_through(&places, Keep::Second, &pattern, bytes), want);
            let lattice = noted(&places, bytes).flatten().expect("a buffer scanned again keeps its lex");
            assert!(lattice.keeps().content_key, "with the key of its bytes");
            assert_eq!(&scan_through(&places, Keep::Second, &pattern, bytes), want, "read through the kept lex");
        }
    }

    /// A stream's lattice is found by the key of its bytes, so a copy of the
    /// bytes at another address finds it; other bytes, or another reading of the
    /// same bytes, take a lattice of their own; with the cache off no lattice is
    /// noted.
    #[test]
    fn a_streams_lattice_is_found_by_its_bytes_and_what_is_read_of_them() {
        let places: Places = Table::new();
        let stream_lattice = |bytes: &[u8], reading: u64| stream_lattice_through(&places, Keep::First, bytes, reading);
        let bytes = corpus(40);
        let first = stream_lattice(&bytes, 7).expect("a stream's lattice");
        let copy = bytes.clone();
        let again = stream_lattice(&copy, 7).expect("a stream's lattice");
        assert!(Arc::ptr_eq(&first, &again), "the same bytes at another address");
        let other_reading = stream_lattice(&bytes, 8).expect("a stream's lattice");
        assert!(!Arc::ptr_eq(&first, &other_reading), "another reading of the same bytes");
        let mut changed = bytes.clone();
        changed[0] = b'x';
        let other_bytes = stream_lattice(&changed, 7).expect("a stream's lattice");
        assert!(!Arc::ptr_eq(&first, &other_bytes), "other bytes");
        assert!(stream_lattice_through(&places, Keep::Off, &bytes, 7).is_none(), "the cache off");
    }
}
