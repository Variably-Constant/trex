//! The strings a script hands the module again and again, remembered by their
//! .NET identity, so a script that makes no `Trex.Input` shares kept readings
//! as one that does.
//!
//! The module notes a string in the order the library's own cache of plain
//! buffers notes a buffer. A string shorter than one chunk of the library's
//! readings is read as a plain call reads it, and noted nowhere. The first
//! call handed a longer string object notes it and keeps nothing: it reads the
//! string as a plain call does. The second call over the same object makes a
//! `Trex.Input` of the module's own, holding the string's text as UTF-8 and
//! not the string, and reads through it, so the readings that call makes are
//! kept. Every later call over the object reads what that input keeps.
//!
//! A string is noted in a `ConditionalWeakTable`, which keeps no string alive:
//! once a script lets go of a string its entry goes, and the input made for it
//! with the entry. At most [`NOTED`] strings are noted; past that, a string
//! seen once is forgotten first, then the string whose input was read least
//! recently. The texts the inputs hold and every reading kept stay under the
//! limit Set-TrexLatticeMemory sets: before an input is made, the inputs read
//! least recently are forgotten until its text fits beside what is kept, and
//! a text that does not fit at all is read as a plain call reads it. A string
//! forgotten is noted anew by the next call handed it.
//!
//! Calls on different threads note strings and read them at the same time,
//! none waiting on another: the notes are kept in the library's lock-free
//! table, and an input's text in its lock-free cell.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use pwrs::prelude::*;
use trex::lattice::Table;
use trex::set_once::SetOnce;

use crate::input::{Held, Kept, TrexInput};

/// How many strings are noted at the most: as many as the library's cache of
/// plain buffers notes.
const NOTED: usize = 64;

/// The type of the table that notes each string: a `ConditionalWeakTable`
/// keyed by the string, its value a box holding the string's note number, or
/// the input the module made for it.
const TABLE_TYPE: &str = "System.Runtime.CompilerServices.ConditionalWeakTable[string,System.Runtime.CompilerServices.StrongBox[object]]";

/// What a call handed a string reads: the string's text, or what the module's
/// input for the string keeps.
pub(crate) enum Remembered {
    Plain(String),
    Kept(Arc<Kept>),
}

impl Remembered {
    /// The text as UTF-8, or a mapped file's bytes.
    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            Remembered::Plain(text) => text.as_bytes(),
            Remembered::Kept(kept) => kept.bytes(),
        }
    }

    /// Whether the call reads the input as bytes, its offsets counting bytes:
    /// a `Trex.Input` mapping a file.
    pub(crate) fn as_bytes(&self) -> bool {
        match self {
            Remembered::Plain(_) => false,
            Remembered::Kept(kept) => kept.as_bytes(),
        }
    }
}

/// What a cmdlet that reads a string was handed as that string: the caller's
/// own string, given by position or by name, or a string piped in, which
/// PowerShell binds into the cmdlet's one reused buffer as text, so a pipe
/// costs no handle a record.
#[derive(Clone, Copy)]
pub(crate) enum Handed<'a> {
    String(&'a PsString),
    Piped(&'a str),
}

impl<'a> Handed<'a> {
    /// The string given by position or by name where there is one, and else
    /// the string piped in. The parameter that takes a string by position or
    /// name is mandatory in its own parameter set and takes no pipe, so it is
    /// `$null` only in the set a pipe binds.
    pub(crate) fn of(string: &'a PsString, piped: &'a str) -> Handed<'a> {
        if string.is_null() { Handed::Piped(piped) } else { Handed::String(string) }
    }
}

/// What is noted of one string.
#[derive(Clone)]
struct Note {
    /// The clock at the call that last read the string.
    read_at: u64,
    /// The input made at the string's second call, which the table's entry
    /// for the string holds; `None` while the string was seen once.
    input: Option<Weak<Held>>,
}

/// The `ConditionalWeakTable` of [`TABLE_TYPE`] every string is noted in,
/// made by the first call that notes one. Two first calls at once may each
/// make one, and one of the two is kept.
static ENTRIES: SetOnce<PsObject> = SetOnce::new();

/// Each note, by its number, found and changed by every call at once without
/// waiting.
static NOTES: Table<u64, Note, NOTED> = Table::new();

/// The number the last note took.
static NUMBERED: AtomicU64 = AtomicU64::new(0);

/// A count of the calls answered, which orders the notes by when each string
/// was last read.
static CLOCK: AtomicU64 = AtomicU64::new(0);

/// How a note ranks to go out to make room, the lowest first: a string seen
/// once before a string with an input, and among each, the one read least
/// recently.
fn rank(note: &Note) -> u64 {
    (u64::from(note.input.is_some()) << 63) | note.read_at
}

/// What a call handed `string` reads, through the input the module made for
/// it where this is the string's second call or a later one.
///
/// # Errors
///
/// The string could not be read, or the table could not be made or read.
pub(crate) fn read(string: &PsString) -> PsResult<Remembered> {
    if string.is_null() {
        return Ok(Remembered::Plain(String::new()));
    }
    {
        let units = string.units()?;
        if units.len() < trex::lattice::CHUNK {
            return Ok(Remembered::Plain(crate::input::utf8_of(&units)?));
        }
    }
    let entries = match ENTRIES.get() {
        Some(made) => made,
        None => {
            let made = PsType::from_name(TABLE_TYPE).new(&[])?;
            ENTRIES.get_or_build(|| made)
        }
    };
    answer(entries, string)
}

/// What a cmdlet handed -Input or a string reads: the `Trex.Input` given to
/// -Input as it keeps its text, else the string given to `parameter` through
/// [`read`].
///
/// # Errors
///
/// The input was disposed; the string is a `Trex.Input`'s name, which
/// `parameter` is handed when an input is named to it; or as [`read`].
pub(crate) fn given_or_read(
    input: &Option<PsProxy<TrexInput>>,
    parameter: &str,
    handed: Handed<'_>,
) -> PsResult<Remembered> {
    if let Some(kept) = crate::input::given(input)? {
        return Ok(Remembered::Kept(kept));
    }
    let string = match handed {
        Handed::String(string) => string,
        // A string piped in is a record of its own, read as the text it was
        // bound as and noted nowhere.
        Handed::Piped(text) => {
            crate::input::refuse_named(parameter, text)?;
            return Ok(Remembered::Plain(text.to_string()));
        }
    };
    if string.is_null() {
        return Ok(Remembered::Plain(String::new()));
    }
    // A string shorter than the library's chunk is read plain, from the same
    // units its name is checked on.
    {
        let units = string.units()?;
        crate::input::refuse_named_units(parameter, &units)?;
        if units.len() < trex::lattice::CHUNK {
            return Ok(Remembered::Plain(crate::input::utf8_of(&units)?));
        }
    }
    read(string)
}

/// The text of `string` as UTF-8, read from its units where the runtime keeps
/// them; `$null` reads as no text.
///
/// # Errors
///
/// The string's units could not be read, or the allocator refused its text's
/// room.
fn text_of(string: &PsString) -> PsResult<String> {
    if string.is_null() {
        return Ok(String::new());
    }
    crate::input::utf8_of(&string.units()?)
}

/// What a call handed `string` reads, and what is noted of it, in the notes
/// and in `entries`, the table every string is noted in. Calls on other
/// threads note and read strings at the same time: two handed one string at
/// once may each note it, or each make its input, and a note with no entry
/// goes out first to make room, as a string seen once does.
fn answer(entries: &PsObject, string: &PsString) -> PsResult<Remembered> {
    let now = CLOCK.fetch_add(1, Ordering::AcqRel) + 1;
    drop_gone();
    // The readings the inputs keep grow after the call that made them, so
    // every call brings the texts and readings back under the limit.
    fit(0, None);
    let entry = entries.call("GetOrCreateValue", &[string.object().clone()])?;
    let value = entry.get("Value")?;
    let number = if value.is_null() {
        None
    } else if value.type_name()? == "Trex.Input" {
        PsProxy::<TrexInput>::from_ps(&value)?.with(|input| input.held().remembered())?
    } else {
        Some(u64::from_ps(&value)?)
    };
    let Some((number, noted)) = number.and_then(|number| NOTES.get(&number).map(|noted| (number, noted))) else {
        // A string not noted, or noted and forgotten since.
        note(&entry, now)?;
        return Ok(Remembered::Plain(text_of(string)?));
    };
    if let Some(held) = noted.input.as_ref().and_then(Weak::upgrade) {
        return Ok(match held.kept_now() {
            Some(kept) => {
                put(number, Note { read_at: now, input: noted.input });
                Remembered::Kept(kept)
            }
            // Another call forgot the input after its note was read: the note
            // goes, so the next call notes the string anew, and this call reads
            // it plain, as a call handed a string forgotten does.
            None => {
                forget(number);
                Remembered::Plain(text_of(string)?)
            }
        });
    }
    // The string's second call: the module makes an input of its text where
    // the text fits beside what is kept.
    let text = text_of(string)?;
    put(number, Note { read_at: now, input: None });
    if !fit(text.len(), Some(number)) {
        return Ok(Remembered::Plain(text));
    }
    let input = TrexInput::remembered(text, number);
    let held = input.held();
    let kept = held.kept()?;
    entry.set("Value", &input.into_ps()?)?;
    put(number, Note { read_at: now, input: Some(Arc::downgrade(&held)) });
    Ok(Remembered::Kept(kept))
}

/// Notes the string `entry` is the table's entry for, as seen once; where
/// [`NOTED`] are noted, the note ranked lowest goes out first.
fn note(entry: &PsObject, now: u64) -> PsResult<()> {
    let number = NUMBERED.fetch_add(1, Ordering::AcqRel) + 1;
    entry.set("Value", &number.into_ps()?)?;
    put(number, Note { read_at: now, input: None });
    Ok(())
}

/// Puts `noted` as the note of the string noted as `number`, letting go of the
/// input of each note put out to make room.
fn put(number: u64, noted: Note) {
    for (_number, out) in NOTES.put_giving_out(number, noted, rank) {
        if let Some(held) = out.input.as_ref().and_then(Weak::upgrade) {
            held.forget();
        }
    }
}

/// Forgets the string noted as `number`, letting go of the input made for it.
fn forget(number: u64) {
    if let Some(Note { input: Some(input), .. }) = NOTES.take(&number)
        && let Some(held) = input.upgrade()
    {
        held.forget();
    }
}

/// Drops the notes of the strings a script let go of: once a string goes, its
/// entry goes, and the input the entry held.
fn drop_gone() {
    for (number, noted) in NOTES.entries() {
        if noted.input.as_ref().is_some_and(|input| input.strong_count() == 0) {
            NOTES.take(&number);
        }
    }
}

/// Whether `bytes` more fit beside every reading kept and the texts the
/// module's inputs hold, forgetting the inputs read least recently, the one
/// noted as `keep` aside, until they do.
fn fit(bytes: usize, keep: Option<u64>) -> bool {
    let limit = limit();
    loop {
        let notes = NOTES.entries();
        let texts: u64 = notes
            .iter()
            .filter_map(|(_number, noted)| noted.input.as_ref().and_then(Weak::upgrade))
            .map(|held| held.text_bytes() as u64)
            .sum();
        if texts + bytes as u64 + trex::lattice::memory::kept() <= limit {
            return true;
        }
        let least = notes
            .iter()
            .filter(|(number, noted)| Some(*number) != keep && noted.input.is_some())
            .min_by_key(|(_number, noted)| noted.read_at)
            .map(|(number, _noted)| *number);
        match least {
            Some(goes) => forget(goes),
            None => return false,
        }
    }
}

/// How many bytes the kept readings may take, as the library reckons its
/// limit from the setting: a size as it is, a share of the memory the process
/// may use as that share.
fn limit() -> u64 {
    match trex::lattice::memory::memory() {
        trex::lattice::Memory::Bytes(bytes) => bytes,
        trex::lattice::Memory::Share(parts) => host_memory() / u64::from(parts),
    }
}

/// What [`host_memory`] keeps before the memory the process may use is read:
/// no process may use this many bytes.
const NOT_READ: u64 = u64::MAX;

/// The memory the process may use, read once and kept, though two first calls
/// at once may each read it; 0 where it cannot be measured, so nothing is
/// kept, as the library keeps nothing then.
fn host_memory() -> u64 {
    static TOTAL: AtomicU64 = AtomicU64::new(NOT_READ);
    let kept = TOTAL.load(Ordering::Acquire);
    if kept != NOT_READ {
        return kept;
    }
    let total = match trex::host::total_memory() {
        Ok(total) => total,
        Err(why) => {
            trex::trace::event(format_args!("the memory the process may use could not be measured, so no string is kept: {why}"));
            0
        }
    };
    match TOTAL.compare_exchange(NOT_READ, total, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_not_read) => total,
        Err(kept) => kept,
    }
}
