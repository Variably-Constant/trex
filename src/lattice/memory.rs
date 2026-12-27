//! How much memory a process may use for kept readings.
//!
//! A reading is what TREX works out about an input, such as its byte counts or
//! its lexed tokens. A lattice keeps an input's readings so that a later
//! operation on the same input can reuse them. All the readings a process keeps
//! share one memory limit unless `TREX_LATTICE_MEMORY` or [`set_memory`] sets
//! another: a sixteenth of the memory the process may use, [`DEFAULT`], or a
//! quarter of it, [`CAPPED`], where a limit on the process holds it below the
//! host's memory. The memory the process may use is the host's physical
//! memory, or less where a limit on the process is smaller: a job object's
//! memory limit on Windows, or a cgroup's on Linux.
//!
//! `TREX_LATTICE_MEMORY` is read the first time a reading is kept. It takes a
//! size (`2GB`, `512MiB`, or a count of bytes), a fraction of the memory the
//! process may use (`1/16`), or `0`, which keeps nothing once an operation
//! ends. Any other value panics then, saying what is wrong with it and what
//! the variable takes; [`crate::environment::check`] gives the same words as
//! an error.
//!
//! A reading that does not fit is made for its operation and then dropped. To
//! make room, the readings of the inputs read least recently are dropped first,
//! and are made again when next needed. Where the memory the process may use
//! cannot be measured, a fraction keeps nothing.
//!
//! The answers for each start that the set engine holds on a thread between its
//! scans count against the same limit and give way in the same order, by when a
//! scan last held them.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use crossbeam_queue::SegQueue;

use crate::lattice::input::Lattice;

/// What keeps bytes under an accountant's limit: a lattice's readings, or the
/// answers a thread's set engine holds between its scans. Where the limit needs
/// room, the accountant drops what the keeper read least recently keeps.
pub(crate) trait Keeper: Send + Sync {
    /// When it was last read, on its accountant's clock.
    fn last_read(&self) -> u64;

    /// Whether it keeps anything now.
    fn keeps_any(&self) -> bool;

    /// Drop everything it keeps, each part freed once nothing reads it, its
    /// bytes counted as kept no longer: whether anything was kept.
    fn drop_all(&self) -> bool;
}

impl Keeper for Lattice {
    fn last_read(&self) -> u64 {
        Lattice::last_read(self)
    }

    fn keeps_any(&self) -> bool {
        Lattice::keeps_any(self)
    }

    fn drop_all(&self) -> bool {
        Lattice::drop_all(self)
    }
}

/// How much memory a process's kept readings may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Memory {
    /// This many bytes.
    Bytes(u64),
    /// One part in this many of the memory the process may use.
    Share(u32),
}

/// The budget where nothing sets one and no limit on the process holds it
/// below the host's memory: a sixteenth of the memory the process may use.
pub const DEFAULT: Memory = Memory::Share(16);

/// The budget where nothing sets one and a limit on the process holds it below
/// the host's memory, a job object's on Windows or a cgroup's on Linux: a
/// quarter of the memory the process may use, which is that limit.
pub const CAPPED: Memory = Memory::Share(4);

/// The environment variable that sets the memory limit.
pub const VARIABLE: &str = "TREX_LATTICE_MEMORY";

/// What the setting takes, as its errors say it.
const TAKES: &str = "a size such as 2GB or 512MiB, a share such as 1/16, or 0";

/// A setting not read yet.
const UNREAD: u64 = u64::MAX;
/// The bit that marks a setting as a share.
const SHARE: u64 = 1 << 63;

/// A setting as one word: a share with [`SHARE`] set, a size without it.
fn encode(memory: Memory) -> u64 {
    match memory {
        Memory::Bytes(bytes) => bytes.min(SHARE - 1),
        Memory::Share(parts) => SHARE | u64::from(parts),
    }
}

/// The setting a word [`encode`] wrote holds.
fn decode(word: u64) -> Memory {
    if word & SHARE == 0 {
        Memory::Bytes(word)
    } else {
        Memory::Share(u32::try_from(word & !SHARE).expect("a share's parts fit a u32, as encode writes them"))
    }
}

/// The setting `text` names: a size as `\Z` reads one, so `4GB` is 4 billion
/// bytes and `4GiB` is 4 times 1024 to the third power, or a count of bytes with
/// no unit; a share written `1/` and a count of parts; or `0`. A part of a byte
/// is dropped.
///
/// # Errors
///
/// What is wrong with `text` and what the setting takes, for any other text.
pub fn parse(text: &str) -> Result<Memory, String> {
    let trimmed = text.trim();
    if let Some(parts) = trimmed.strip_prefix("1/") {
        return match parts.parse::<u32>() {
            Ok(0) => Err(format!("{text:?} is a share of no parts; it takes {TAKES}")),
            Ok(parts) => Ok(Memory::Share(parts)),
            Err(why) => Err(format!("{text:?} has no count of parts after 1/ ({why}); it takes {TAKES}")),
        };
    }
    let Some(size) = crate::typed::parse_bytes(trimmed) else {
        return Err(format!("{text:?} is not a size; it takes {TAKES}"));
    };
    let written = size.plain_text(usize::MAX).expect("a text of any length is allowed");
    let whole = match written.split_once('.') {
        Some((whole, _part_of_a_byte)) => whole,
        None => written.as_str(),
    };
    match whole.parse() {
        Ok(bytes) => Ok(Memory::Bytes(bytes)),
        Err(why) => Err(format!("{text:?} is more than the largest size, {} bytes ({why}); it takes {TAKES}", u64::MAX)),
    }
}

/// How much memory one process's kept readings take, the limit they must fit,
/// and the keepers that keep them.
pub(crate) struct Accountant {
    /// The bytes of every reading kept, and of every one dropped and not yet
    /// freed.
    kept: AtomicU64,
    /// The setting as [`encode`] writes it, or [`UNREAD`].
    setting: AtomicU64,
    /// The memory the process may use, 0 until read.
    total: AtomicU64,
    /// Whether this accountant reads `TREX_LATTICE_MEMORY` before it is set,
    /// and where the variable is unset, whether a limit holds the process
    /// below the host's memory; one that reads neither holds [`DEFAULT`] until
    /// it is set.
    reads_the_variable: bool,
    /// Every keeper that has kept anything, those since dropped included until
    /// a walk passes them.
    keepers: SegQueue<Weak<dyn Keeper>>,
    /// The clock a keeper's reads are stamped with.
    clock: AtomicU64,
}

/// The process's accountant.
pub(crate) static PROCESS: Accountant = Accountant::new(true);

impl Accountant {
    /// Nothing kept, the setting not read yet.
    pub(crate) const fn new(reads_the_variable: bool) -> Accountant {
        Accountant {
            kept: AtomicU64::new(0),
            setting: AtomicU64::new(UNREAD),
            total: AtomicU64::new(0),
            reads_the_variable,
            keepers: SegQueue::new(),
            clock: AtomicU64::new(0),
        }
    }

    /// The counter of kept bytes, which the readers of each lattice count down
    /// as they free dropped readings.
    pub(crate) fn counter(&'static self) -> &'static AtomicU64 {
        &self.kept
    }

    /// The setting in force: the last [`Accountant::set`], else the variable,
    /// else [`CAPPED`] or [`DEFAULT`] as a limit holds the process below the
    /// host's memory or not; [`DEFAULT`] for an accountant that reads neither.
    pub(crate) fn memory(&self) -> Memory {
        let word = self.setting.load(Ordering::SeqCst);
        if word != UNREAD {
            return decode(word);
        }
        let read = if self.reads_the_variable {
            from_variable().unwrap_or_else(|why| panic!("{why}")).unwrap_or_else(default_memory)
        } else {
            DEFAULT
        };
        match self.setting.compare_exchange(UNREAD, encode(read), Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_unread) => read,
            Err(set) => decode(set),
        }
    }

    /// Hold the kept readings to `memory` from now on, dropping the least
    /// recently read lattices' readings until what is kept fits.
    ///
    /// # Panics
    ///
    /// For a share of zero parts.
    pub(crate) fn set(&self, memory: Memory) {
        assert!(memory != Memory::Share(0), "a share of the memory the process may use takes one part or more");
        self.setting.store(encode(memory), Ordering::SeqCst);
        // Each pass drops one lattice's readings; it stops once what is kept
        // fits or no lattice keeps a reading.
        loop {
            if self.kept.load(Ordering::SeqCst) <= self.budget() || !self.drop_least_recent() {
                break;
            }
        }
    }

    /// How many bytes the kept readings may take.
    pub(crate) fn budget(&self) -> u64 {
        match self.memory() {
            Memory::Bytes(bytes) => bytes,
            Memory::Share(parts) => self.usable_memory() / u64::from(parts),
        }
    }

    /// The memory the process may use, read once and named by the trace; 0
    /// where it cannot be measured, which the trace records.
    fn usable_memory(&self) -> u64 {
        let total = self.total.load(Ordering::SeqCst);
        if total != 0 {
            return total;
        }
        match crate::host::total_memory() {
            Ok(total) => {
                self.total.store(total, Ordering::SeqCst);
                crate::trace::event(format_args!("the process may use {total} bytes of memory, which a share of the lattice memory is a part of"));
                total
            }
            Err(why) => {
                crate::trace::event(format_args!("the memory the process may use could not be measured, so no reading is kept: {why}"));
                0
            }
        }
    }

    /// The bytes kept now, those dropped and not yet freed among them.
    pub(crate) fn kept(&self) -> u64 {
        self.kept.load(Ordering::SeqCst)
    }

    /// The next stamp for a lattice read now: later reads have larger stamps.
    pub(crate) fn tick(&self) -> u64 {
        self.clock.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Count `bytes` more as kept where they fit the memory limit, dropping the
    /// readings of the least recently read lattices to make room: whether they
    /// were counted. A reading not counted is not kept.
    pub(crate) fn admit(&self, bytes: usize) -> bool {
        let bytes = bytes as u64;
        loop {
            let budget = self.budget();
            let now = self.kept.load(Ordering::SeqCst);
            if now.saturating_add(bytes) <= budget {
                match self.kept.compare_exchange(now, now + bytes, Ordering::SeqCst, Ordering::SeqCst) {
                    Ok(_counted) => return true,
                    Err(_moved) => continue,
                }
            }
            if bytes > budget || !self.drop_least_recent() {
                return false;
            }
        }
    }

    /// Count `bytes` admitted and then not kept as kept no longer.
    pub(crate) fn give_back(&self, bytes: usize) {
        self.kept.fetch_sub(bytes as u64, Ordering::SeqCst);
    }

    /// Note `keeper` as one that keeps bytes, once, and walk past one other
    /// entry, dropping it where its keeper is gone, so the list stays near the
    /// count of keepers alive.
    pub(crate) fn note<K: Keeper + 'static>(&self, keeper: &Arc<K>, noted: &AtomicBool) {
        if noted.swap(true, Ordering::SeqCst) {
            return;
        }
        let entry: Weak<K> = Arc::downgrade(keeper);
        self.keepers.push(entry);
        if let Some(entry) = self.keepers.pop()
            && entry.strong_count() > 0
        {
            self.keepers.push(entry);
        }
    }

    /// Drop everything the least recently read keeper that keeps anything
    /// keeps: whether anything was dropped.
    fn drop_least_recent(&self) -> bool {
        let mut alive: Vec<Arc<dyn Keeper>> = Vec::new();
        while let Some(entry) = self.keepers.pop() {
            if let Some(keeper) = entry.upgrade() {
                alive.push(keeper);
            }
        }
        let dropped = alive
            .iter()
            .filter(|keeper| keeper.keeps_any())
            .min_by_key(|keeper| keeper.last_read())
            .is_some_and(|keeper| keeper.drop_all());
        for keeper in &alive {
            self.keepers.push(Arc::downgrade(keeper));
        }
        dropped
    }
}

/// The setting `TREX_LATTICE_MEMORY` names, or `None` where it is not set or is
/// blank.
///
/// # Errors
///
/// What is wrong with a value that [`parse`] does not take.
pub(crate) fn from_variable() -> Result<Option<Memory>, String> {
    match crate::environment::text_of(VARIABLE)? {
        Some(text) => parse(&text).map(Some).map_err(|why| format!("{VARIABLE}: {why}")),
        None => Ok(None),
    }
}

/// The budget where nothing sets one, for a process held to `cap` bytes below
/// the host's memory by a limit on it, or for a process under no such limit
/// where `cap` is `None`.
fn default_for(cap: Option<u64>) -> Memory {
    if cap.is_some() { CAPPED } else { DEFAULT }
}

/// The budget where nothing sets one: [`CAPPED`] where a limit on the process
/// holds it below the host's memory, and [`DEFAULT`] where none does or the
/// host does not say, each named by the trace with the limit.
fn default_memory() -> Memory {
    match crate::host::memory_cap() {
        Ok(Some(cap)) => {
            crate::trace::event(format_args!("a limit holds the process to {cap} bytes of memory, below the host's, so where nothing sets the lattice memory its readings may take a quarter of them"));
            default_for(Some(cap))
        }
        Ok(None) => {
            crate::trace::event(format_args!("no limit holds the process below the host's memory, so where nothing sets the lattice memory its readings may take a sixteenth of what it may use"));
            default_for(None)
        }
        Err(why) => {
            crate::trace::event(format_args!("whether a limit holds the process below the host's memory could not be read, so where nothing sets the lattice memory its readings may take a sixteenth of what it may use: {why}"));
            DEFAULT
        }
    }
}

/// Sets the memory limit for the readings this process keeps, in place of
/// `TREX_LATTICE_MEMORY`. A smaller limit drops the readings of the inputs read
/// least recently until the rest fit. A reading an operation is reading right
/// now is freed when that operation ends.
///
/// # Panics
///
/// For a share of zero parts.
pub fn set_memory(memory: Memory) {
    PROCESS.set(memory);
}

/// The memory limit for the readings this process keeps.
#[must_use]
pub fn memory() -> Memory {
    PROCESS.memory()
}

/// How many bytes the readings this process keeps take now, counting dropped
/// readings not yet freed.
#[must_use]
pub fn kept() -> u64 {
    PROCESS.kept()
}

/// Bytes held outside a lattice that count against the memory limit for as long
/// as this lives, as a kept reading's do: what the maker of a reading holds
/// between the pauses it is made in. The bytes are counted when [`Held::admit`]
/// gives one, and counted no longer once it is dropped. The command line's own,
/// for its resident.
#[doc(hidden)]
pub struct Held {
    bytes: usize,
    accountant: &'static Accountant,
}

impl Held {
    /// Count `bytes` as kept where they fit the memory limit, dropping the
    /// readings of the inputs read least recently to make room: `None` where they
    /// do not fit, with nothing counted.
    #[must_use]
    pub fn admit(bytes: usize) -> Option<Held> {
        Held::admit_in(&PROCESS, bytes)
    }

    /// [`Held::admit`] under `accountant`. A `Held` is made only once its bytes are
    /// admitted, since dropping one gives its bytes back.
    pub(crate) fn admit_in(accountant: &'static Accountant, bytes: usize) -> Option<Held> {
        if accountant.admit(bytes) { Some(Held { bytes, accountant }) } else { None }
    }

    /// The bytes counted.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Held").field("bytes", &self.bytes).finish_non_exhaustive()
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.accountant.give_back(self.bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_takes_sizes_shares_and_zero() {
        for (text, memory) in [
            ("4GiB", Memory::Bytes(4 << 30)),
            ("512MiB", Memory::Bytes(512 << 20)),
            (" 64KiB ", Memory::Bytes(64 << 10)),
            ("2TiB", Memory::Bytes(2 << 40)),
            ("2GB", Memory::Bytes(2_000_000_000)),
            ("2 GB", Memory::Bytes(2_000_000_000)),
            ("1.5kB", Memory::Bytes(1500)),
            ("0.3KiB", Memory::Bytes(307)),
            ("15EiB", Memory::Bytes(15 << 60)),
            ("123456", Memory::Bytes(123_456)),
            ("0", Memory::Bytes(0)),
            ("1/16", Memory::Share(16)),
        ] {
            assert_eq!(parse(text).expect(text), memory, "{text:?}");
        }
        for bad in ["", "4G", "4 miles", "1/0", "2/16", "-1", "GiB", "1/", "lots", "99999999999999999999TiB", "17179869184TiB", "16EiB"] {
            let why = parse(bad).expect_err(bad);
            assert!(why.contains(TAKES), "{bad:?}: the error says what the setting takes: {why}");
        }
        for memory in [Memory::Bytes(0), Memory::Bytes(4 << 30), Memory::Share(1), Memory::Share(16), Memory::Share(u32::MAX)] {
            assert_eq!(decode(encode(memory)), memory);
        }
    }

    #[test]
    fn a_size_admits_up_to_itself_and_no_further() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(100));
        assert_eq!(HERE.memory(), Memory::Bytes(100));
        assert!(HERE.admit(60));
        assert!(HERE.admit(40));
        assert!(!HERE.admit(1), "nothing is kept to drop, so nothing past the limit is admitted");
        HERE.give_back(40);
        assert_eq!(HERE.kept(), 60);
        assert!(!HERE.admit(200), "a reading past the whole budget is never admitted");
        HERE.set(Memory::Bytes(0));
        assert!(!HERE.admit(1), "a limit of 0 keeps nothing");
    }

    #[test]
    fn held_bytes_count_against_the_limit_until_they_are_dropped() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(100));
        let held = Held::admit_in(&HERE, 70).expect("70 bytes fit a limit of 100");
        assert_eq!(held.bytes(), 70);
        assert_eq!(HERE.kept(), 70);
        assert!(Held::admit_in(&HERE, 40).is_none(), "70 held and 40 more pass the limit, and nothing kept can be dropped");
        assert_eq!(HERE.kept(), 70, "bytes not admitted are not counted");
        assert!(!HERE.admit(31), "a reading that would pass the limit beside what is held is not kept");
        drop(held);
        assert_eq!(HERE.kept(), 0, "dropped, the held bytes count no longer");
        assert!(HERE.admit(100));
    }

    #[test]
    fn an_unset_accountant_holds_the_default() {
        static HERE: Accountant = Accountant::new(false);
        assert_eq!(HERE.memory(), DEFAULT);
        assert!(HERE.tick() < HERE.tick(), "a later read is stamped later");
    }

    /// Where nothing sets the limit, a process held to 4 GiB below the host's
    /// memory by a limit on it keeps its readings in a quarter of that, 1 GiB,
    /// and a process under no such limit keeps a sixteenth of what it may use.
    #[test]
    fn a_capped_process_keeps_a_quarter_of_its_cap() {
        const CAP: u64 = 4 << 30;
        static HELD: Accountant = Accountant::new(false);
        HELD.total.store(CAP, Ordering::SeqCst);
        HELD.set(default_for(Some(CAP)));
        assert_eq!(HELD.memory(), CAPPED);
        assert_eq!(HELD.budget(), 1 << 30, "a quarter of a 4 GiB cap");
        assert!(HELD.admit(1 << 30), "a reading the size of the quarter is kept");
        assert!(!HELD.admit(1), "nothing past the quarter is");
        static FREE: Accountant = Accountant::new(false);
        FREE.total.store(CAP, Ordering::SeqCst);
        FREE.set(default_for(None));
        assert_eq!(FREE.memory(), DEFAULT);
        assert_eq!(FREE.budget(), 256 << 20, "a sixteenth of the same memory where no limit holds the process");
    }
}
