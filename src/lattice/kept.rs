//! Readings the memory limit can drop while operations on other threads still
//! read them.
//!
//! A [`Readers`] counts the operations reading one lattice, each holding a
//! [`Reading`] while it reads, and a [`Kept`] cell of that lattice is read only
//! through one. Dropping a reading unlinks it from its cell at once and puts it
//! on the lattice's list of dropped readings; any thread that takes the list and
//! then finds no operation reading frees what it took, and otherwise puts it
//! back. Nothing waits on another thread and nothing is sized ahead.
//!
//! A [`Held`] cell holds a value that nothing reads in place: a take moves
//! it out and a put moves another in, each by one swap, so whoever a swap hands
//! the value to owns it alone and no count of readers is needed.
//!
//! A [`Table`] holds a few keys with their values in [`Kept`] cells of its own,
//! one key a slot, found and changed by many threads at once without waiting.
//!
//! A [`Shared`] cell holds one value in a [`Kept`] cell with readers of its own:
//! threads read copies of it, and put it in or out, without waiting.

// The pointers are the unsafe matter here. A cell's pointer is null or came from
// `Box::into_raw` in `Kept::keep`; a dropped node's came from `Box::into_raw` in
// `Kept::drop_into`. A reading is freed only by `Readers::free_unread`, which
// frees what it took off the list only after reading a count of zero, and by the
// drops of a cell or a `Readers`, which own what they hold. An operation counts
// itself in before it loads a cell, so a reading it follows was loaded before the
// unlink that dropped it, and the unlink came before the reading was put on the
// list. A count of zero read after taking the list was read after every such
// operation ended. All of these are `SeqCst`, so every thread sees them in one
// order, the order this argument follows.
//
// A `Held` cell's pointer is null or came from `Box::into_raw` in `Held::put`,
// and the only ways out of the cell are a swap, in `Held::take` and `Held::put`,
// and the drop of the cell, which owns it. No reference into the box is ever
// handed out through a shared cell, so the call whose swap returns a pointer is
// the one owner of its box.
//
// A `Table` reads each of its cells only through a guard of its own `Readers`,
// and every entry it puts out of a cell goes into those readers, so each read
// meets the contract of `Kept::get` and `Kept::replace`. A `Shared` cell reads
// its one cell only through a guard of its own `Readers`, and the value it puts
// out goes into those readers, so its read meets the contract of `Kept::get`.
#![allow(unsafe_code)]

use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering};

/// A kept reading and the bytes it is counted as, in one allocation, so the two
/// are published and unlinked together.
struct Slot<T> {
    value: T,
    bytes: usize,
}

/// A dropped reading waiting for the operations that may hold it to end.
struct Dropped {
    /// The reading, its type forgotten. It is held only so that freeing the
    /// node frees it.
    _value: Box<dyn Send>,
    /// How many bytes it was counted as, given back when it is freed.
    bytes: usize,
    /// The next dropped reading on the list.
    next: *mut Dropped,
}

/// The operations reading one lattice, and the readings dropped from it that one
/// of them may still hold.
pub(crate) struct Readers {
    /// How many operations are reading.
    count: AtomicUsize,
    /// The dropped readings not yet freed, a list linked through `next`.
    dropped: AtomicPtr<Dropped>,
    /// The count of kept bytes a freed reading's bytes come off.
    counted: &'static AtomicU64,
}

// SAFETY: every dropped value is `Send`, and the list is reached only through
// atomic swaps and compare-exchanges.
unsafe impl Send for Readers {}
// SAFETY: as above; a shared `Readers` hands out guards and takes dropped
// readings, both through atomics.
unsafe impl Sync for Readers {}

impl Readers {
    /// No operation reading and nothing dropped; each dropped reading's bytes
    /// come off `counted` once it is freed.
    #[must_use]
    pub(crate) const fn new(counted: &'static AtomicU64) -> Readers {
        Readers { count: AtomicUsize::new(0), dropped: AtomicPtr::new(std::ptr::null_mut()), counted }
    }

    /// A guard for an operation that reads: every reading it follows through a
    /// cell of this lattice lives as long as the guard does.
    #[must_use]
    pub(crate) fn read(&self) -> Reading<'_> {
        self.count.fetch_add(1, Ordering::SeqCst);
        Reading { readers: self }
    }

    /// How many operations are reading now.
    #[cfg(test)]
    fn reading(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    /// Put the run of dropped readings from `first` to `last` onto the list.
    fn put(&self, first: *mut Dropped, last: *mut Dropped) {
        let mut head = self.dropped.load(Ordering::SeqCst);
        loop {
            // SAFETY: `last` is a node of the run this call owns until the
            // exchange below publishes it.
            unsafe { (*last).next = head };
            match self.dropped.compare_exchange(head, first, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return,
                Err(now) => head = now,
            }
        }
    }

    /// Free every dropped reading where no operation is reading: take the list,
    /// then read the count, and free what was taken where it is zero, else put it
    /// back.
    fn free_unread(&self) {
        let taken = self.dropped.swap(std::ptr::null_mut(), Ordering::SeqCst);
        if taken.is_null() {
            return;
        }
        if self.count.load(Ordering::SeqCst) == 0 {
            // SAFETY: the swap took the list whole, and the zero count read after
            // it means no operation holds any reading on it.
            unsafe { self.free_list(taken) };
            return;
        }
        let mut last = taken;
        // SAFETY: the swap took the list whole, so this call owns every node.
        unsafe {
            while !(*last).next.is_null() {
                last = (*last).next;
            }
        }
        self.put(taken, last);
    }

    /// Free every node of the list from `first` on.
    ///
    /// # Safety
    ///
    /// The caller owns the list and no operation holds a reading on it.
    unsafe fn free_list(&self, mut first: *mut Dropped) {
        while !first.is_null() {
            // SAFETY: by the caller's contract this call owns the node.
            let node = unsafe { Box::from_raw(first) };
            first = node.next;
            let bytes = node.bytes;
            drop(node);
            self.counted.fetch_sub(bytes as u64, Ordering::SeqCst);
        }
    }
}

impl Drop for Readers {
    fn drop(&mut self) {
        let list = std::mem::replace(self.dropped.get_mut(), std::ptr::null_mut());
        // SAFETY: a `Readers` being dropped has no guard alive, since each borrows
        // it, so no operation holds a reading on its list.
        unsafe { self.free_list(list) };
    }
}

/// An operation reading a lattice: what it reads through the lattice's cells
/// lives at least as long as this does.
pub(crate) struct Reading<'r> {
    readers: &'r Readers,
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        if self.readers.count.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.readers.free_unread();
        }
    }
}

/// A reading kept in a lattice: made on its first need, read through a
/// [`Reading`] of the lattice's [`Readers`], and dropped to make room under the
/// memory limit.
pub(crate) struct Kept<T> {
    /// The reading with its count of bytes, boxed, or null where none is kept.
    slot: AtomicPtr<Slot<T>>,
    /// The cell owns a `T`, which it drops.
    owns: PhantomData<T>,
}

// SAFETY: a shared cell hands out `&T` to every thread reading, which needs
// `T: Sync`, and a reading is dropped by whichever thread frees it, which needs
// `T: Send`.
unsafe impl<T: Send + Sync> Sync for Kept<T> {}
// SAFETY: a cell moved to another thread takes its reading with it.
unsafe impl<T: Send> Send for Kept<T> {}

impl<T: Send + Sync + 'static> Kept<T> {
    /// A cell with no reading kept.
    #[must_use]
    pub(crate) const fn new() -> Kept<T> {
        Kept { slot: AtomicPtr::new(std::ptr::null_mut()), owns: PhantomData }
    }

    /// The kept reading, for as long as `_reading` lasts.
    ///
    /// # Safety
    ///
    /// `_reading` is a guard of the [`Readers`] that every drop of this cell's
    /// readings goes into.
    #[must_use]
    pub(crate) unsafe fn get<'g>(&'g self, _reading: &'g Reading<'_>) -> Option<&'g T> {
        // SAFETY: the pointer is null or a box's that is freed only once no
        // operation of those readers reads, and by the caller's contract the
        // guard is one, alive for `'g`.
        unsafe { self.slot.load(Ordering::SeqCst).as_ref() }.map(|slot| &slot.value)
    }

    /// Keep `value`, counted as `bytes`, where no reading is kept.
    ///
    /// # Errors
    ///
    /// `value` itself, given back, where a reading is kept already.
    pub(crate) fn keep(&self, value: T, bytes: usize) -> Result<(), T> {
        let boxed = Box::into_raw(Box::new(Slot { value, bytes }));
        match self.slot.compare_exchange(std::ptr::null_mut(), boxed, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_empty) => Ok(()),
            // SAFETY: the box was made above and, the exchange having failed,
            // never published, so this is its one owner.
            Err(_kept) => Err(unsafe { Box::from_raw(boxed) }.value),
        }
    }

    /// Whether a reading is kept now.
    #[must_use]
    pub(crate) fn is_kept(&self) -> bool {
        !self.slot.load(Ordering::SeqCst).is_null()
    }

    /// Drop the kept reading into `readers`, which frees it once no operation
    /// reads: how many bytes it was counted as, `None` where none was kept.
    #[must_use]
    pub(crate) fn drop_into(&self, readers: &Readers) -> Option<usize> {
        let unlinked = self.slot.swap(std::ptr::null_mut(), Ordering::SeqCst);
        if unlinked.is_null() {
            return None;
        }
        // SAFETY: the swap took the pointer out of the cell, so this call owns
        // it.
        Some(unsafe { Self::put_dropped(unlinked, readers) })
    }

    /// Put `value`, counted as `bytes`, in the cell in place of `current`, where
    /// the cell still holds it; `None` for `value` leaves the cell empty. The
    /// reading put out goes into `readers`, which frees it once no operation
    /// reads: how many bytes it was counted as, `None` where the cell was empty.
    ///
    /// # Errors
    ///
    /// `value` given back, where the cell holds something other than `current`.
    ///
    /// # Safety
    ///
    /// `_reading` is a guard of `readers`, the readers every drop of this
    /// cell's readings goes into, and `current` is what [`Kept::get`] gave
    /// through it.
    pub(crate) unsafe fn replace(&self, _reading: &Reading<'_>, current: Option<&T>, value: Option<(T, usize)>, readers: &Readers) -> Result<Option<usize>, Option<T>> {
        let held = self.slot.load(Ordering::SeqCst);
        // SAFETY: the pointer is null or a box's that is freed only once no
        // operation of those readers reads, and by the caller's contract the
        // guard is one, alive here. For as long as it lives no box it could
        // have followed is freed, so none is made again at the same address.
        let held_value = unsafe { held.as_ref() }.map(|slot| std::ptr::from_ref(&slot.value));
        if held_value != current.map(std::ptr::from_ref) {
            return Err(value.map(|(value, _bytes)| value));
        }
        let boxed = match value {
            Some((value, bytes)) => Box::into_raw(Box::new(Slot { value, bytes })),
            None => std::ptr::null_mut(),
        };
        match self.slot.compare_exchange(held, boxed, Ordering::SeqCst, Ordering::SeqCst) {
            // SAFETY: the exchange took the pointer out of the cell, so this
            // call owns it.
            Ok(_held) => Ok((!held.is_null()).then(|| unsafe { Self::put_dropped(held, readers) })),
            // SAFETY: the box was made above and, the exchange having failed,
            // never published, so this is its one owner.
            Err(_moved) => Err((!boxed.is_null()).then(|| unsafe { Box::from_raw(boxed) }.value)),
        }
    }

    /// Put the reading `unlinked` into `readers`, which frees it once no
    /// operation reads: how many bytes it was counted as.
    ///
    /// # Safety
    ///
    /// `unlinked` is a box's pointer that an atomic took out of this cell, so
    /// this call owns it; operations that loaded it before are counted in
    /// `readers`, which frees it only after they end.
    unsafe fn put_dropped(unlinked: *mut Slot<T>, readers: &Readers) -> usize {
        // SAFETY: by the caller's contract this call owns the box.
        let slot: Box<Slot<T>> = unsafe { Box::from_raw(unlinked) };
        let bytes = slot.bytes;
        let value: Box<dyn Send> = slot;
        let node = Box::into_raw(Box::new(Dropped { _value: value, bytes, next: std::ptr::null_mut() }));
        readers.put(node, node);
        readers.free_unread();
        bytes
    }
}

impl<T: Send + Sync + 'static> Default for Kept<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Drop for Kept<T> {
    fn drop(&mut self) {
        let slot = *self.slot.get_mut();
        if !slot.is_null() {
            // SAFETY: the cell is owned here and nothing reads through it, so the
            // box is taken once.
            drop(unsafe { Box::from_raw(slot) });
        }
    }
}

/// A value that nothing reads in place: [`Held::take`] moves it out and
/// [`Held::put`] moves another in, each by one swap.
pub(crate) struct Held<T> {
    /// The value, boxed, or null where none is held.
    value: AtomicPtr<T>,
    /// The cell owns a `T`, which it drops.
    owns: PhantomData<T>,
}

// SAFETY: a value moves through a shared cell only whole, to the thread whose
// swap takes it, and is never read in place, which needs `T: Send` alone.
unsafe impl<T: Send> Sync for Held<T> {}
// SAFETY: a cell moved to another thread takes its value with it.
unsafe impl<T: Send> Send for Held<T> {}

impl<T> Held<T> {
    /// A cell holding nothing.
    #[must_use]
    pub(crate) const fn new() -> Held<T> {
        Held { value: AtomicPtr::new(std::ptr::null_mut()), owns: PhantomData }
    }

    /// The value held, moved out, so the cell holds nothing.
    #[must_use]
    pub(crate) fn take(&self) -> Option<Box<T>> {
        let taken = self.value.swap(std::ptr::null_mut(), Ordering::SeqCst);
        // SAFETY: by the module's contract the pointer is null or a box's, and
        // the swap took it out of the cell, so this call owns it.
        (!taken.is_null()).then(|| unsafe { Box::from_raw(taken) })
    }

    /// Hold `value`: what was held before, moved out.
    #[must_use]
    pub(crate) fn put(&self, value: Box<T>) -> Option<Box<T>> {
        let before = self.value.swap(Box::into_raw(value), Ordering::SeqCst);
        // SAFETY: as in `take`, the swap took the pointer out of the cell.
        (!before.is_null()).then(|| unsafe { Box::from_raw(before) })
    }

    /// Whether a value is held now.
    #[must_use]
    pub(crate) fn is_held(&self) -> bool {
        !self.value.load(Ordering::SeqCst).is_null()
    }
}

impl<T> Default for Held<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Drop for Held<T> {
    fn drop(&mut self) {
        let value = *self.value.get_mut();
        if !value.is_null() {
            // SAFETY: the cell is owned here, so the box is taken once.
            drop(unsafe { Box::from_raw(value) });
        }
    }
}

/// A value that many threads read at once, and that any of them puts in where
/// none is or puts out, none waiting on another. A read hands out a copy of the
/// value, and a value put out is freed once no read that found it is left. The
/// bindings hold what they keep of an input in one.
#[doc(hidden)]
pub struct Shared<T> {
    /// The value, read only through a guard of `readers`.
    cell: Kept<T>,
    /// The reads under way, and the values put out that one of them may still
    /// hold.
    readers: Readers,
}

impl<T: Clone + Send + Sync + 'static> Shared<T> {
    /// A cell with nothing in it.
    #[must_use]
    pub const fn new() -> Shared<T> {
        Shared { cell: Kept::new(), readers: Readers::new(&NOTHING_COUNTED) }
    }

    /// A copy of the value, where one is in.
    #[must_use]
    pub fn get(&self) -> Option<T> {
        let reading = self.readers.read();
        // SAFETY: the guard is of the readers every value put out of this cell
        // goes into.
        unsafe { self.cell.get(&reading) }.cloned()
    }

    /// A copy of the value in the cell once this returns: the one already in,
    /// else `value`, put in. Where a value is in when `value` is offered and is
    /// put out before it is read, `value` is offered again.
    pub fn get_or_put(&self, value: T) -> T {
        let mut offered = value;
        loop {
            let copy = offered.clone();
            match self.cell.keep(offered, 0) {
                Ok(()) => return copy,
                Err(given_back) => match self.get() {
                    Some(there) => return there,
                    None => offered = given_back,
                },
            }
        }
    }

    /// Put the value out, where one is in: whether one was. It is freed once no
    /// read that found it is left.
    pub fn put_out(&self) -> bool {
        self.cell.drop_into(&self.readers).is_some()
    }
}

impl<T: Clone + Send + Sync + 'static> Default for Shared<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// The count that a [`Table`]'s entries and a [`Shared`] cell's values come off
/// once freed: they count no bytes.
static NOTHING_COUNTED: AtomicU64 = AtomicU64::new(0);

/// The hash state a key's print is made in: one rotate, one xor and one
/// multiply a word.
struct Mixer(u64);

impl Mixer {
    fn mix(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for Mixer {
    fn write(&mut self, bytes: &[u8]) {
        let (words, tail) = bytes.as_chunks::<8>();
        for word in words {
            self.mix(u64::from_le_bytes(*word));
        }
        for &byte in tail {
            self.mix(u64::from(byte));
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.mix(n);
    }

    fn write_usize(&mut self, n: usize) {
        self.mix(n as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// The print of `key`, never 0: what a [`Table`] reads first, to pass over the
/// slots of other keys without following their entries.
fn print_of<K: Hash>(key: &K) -> u64 {
    let mut mixer = Mixer(0xcbf2_9ce4_8422_2325);
    key.hash(&mut mixer);
    mixer.finish().max(1)
}

/// Up to `N` keys, each with its value in a slot of its own, that threads find,
/// put and put out at once, none waiting on another. A slot is taken for a key
/// by writing the key's print into it, then filled with the key and its value,
/// and given up by writing 0 once its entry is out. A look reads the prints and
/// follows an entry only where the print is the key's. A change that finds a
/// slot changed since it read it reads the table again. Two calls that put one
/// key at once may each take a slot for it; each then looks at the table again,
/// and of two slots for one key the later one's entry goes, so one stays. The
/// bindings note the strings they are handed again in one.
#[doc(hidden)]
pub struct Table<K, V, const N: usize> {
    /// The print of the key each slot is taken for, 0 where the slot is free.
    prints: [AtomicU64; N],
    /// Each slot's key and value, from when it is filled until it is given up.
    entries: [Kept<(K, V)>; N],
    /// The operations reading the entries, and the entries put out that one
    /// may still hold.
    readers: Readers,
}

impl<K, V, const N: usize> Default for Table<K, V, N>
where
    K: Clone + Hash + Eq + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V, const N: usize> Table<K, V, N>
where
    K: Clone + Hash + Eq + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    /// A table with nothing in it.
    #[must_use]
    pub const fn new() -> Self {
        Table { prints: [const { AtomicU64::new(0) }; N], entries: [const { Kept::new() }; N], readers: Readers::new(&NOTHING_COUNTED) }
    }

    /// The value `key` has in the table.
    #[must_use]
    pub fn get(&self, key: &K) -> Option<V> {
        let print = print_of(key);
        let mut reading = None;
        for (slot, cell) in self.prints.iter().zip(&self.entries) {
            if slot.load(Ordering::SeqCst) != print {
                continue;
            }
            let reading = reading.get_or_insert_with(|| self.readers.read());
            // SAFETY: by the module's contract the guard is of the readers every
            // entry put out of this cell goes into.
            if let Some((held, value)) = unsafe { cell.get(reading) }
                && held == key
            {
                return Some(value.clone());
            }
        }
        None
    }

    /// Put `value` as `key`'s, in place of the value it has, else in a free
    /// slot; where none is free, the entry whose value `rank` reads lowest goes
    /// out first, the first such in the table.
    pub fn put(&self, key: K, value: V, rank: impl Fn(&V) -> u64) {
        drop(self.place((key, value), &rank, true, &mut Vec::new()));
    }

    /// [`Table::put`], giving back every entry put out to make room for it.
    #[must_use]
    pub fn put_giving_out(&self, key: K, value: V, rank: impl Fn(&V) -> u64) -> Vec<(K, V)> {
        let mut out = Vec::new();
        drop(self.place((key, value), &rank, true, &mut out));
        out
    }

    /// The value `key` has, else `value`, put in as [`Table::put`] puts it.
    pub fn get_or_put(&self, key: K, value: V, rank: impl Fn(&V) -> u64) -> V {
        self.place((key, value), &rank, false, &mut Vec::new())
    }

    /// Put `key`'s entry out, where the table holds one: the value it had.
    pub fn take(&self, key: &K) -> Option<V> {
        let print = print_of(key);
        let reading = self.readers.read();
        'look: loop {
            for (place, (slot, cell)) in self.prints.iter().zip(&self.entries).enumerate() {
                if slot.load(Ordering::SeqCst) != print {
                    continue;
                }
                // SAFETY: by the module's contract the guard is of the readers
                // every entry put out of this cell goes into.
                let current = unsafe { cell.get(&reading) };
                let Some((held, value)) = current else { continue };
                if held != key {
                    continue;
                }
                let had = value.clone();
                match self.give_up(&reading, place, current) {
                    Ok(_bytes) => return Some(had),
                    // The slot changed since it was read: look at the table again.
                    Err(_given_back) => continue 'look,
                }
            }
            return None;
        }
    }

    /// A copy of every entry the table holds now.
    #[must_use]
    pub fn entries(&self) -> Vec<(K, V)> {
        let reading = self.readers.read();
        // SAFETY: by the module's contract the guard is of the readers every
        // entry put out of these cells goes into.
        self.entries.iter().filter_map(|cell| unsafe { cell.get(&reading) }.cloned()).collect()
    }

    /// Put every entry out.
    pub fn clear(&self) {
        let reading = self.readers.read();
        for (place, cell) in self.entries.iter().enumerate() {
            loop {
                // SAFETY: by the module's contract the guard is of the readers
                // every entry put out of this cell goes into.
                let current = unsafe { cell.get(&reading) };
                if current.is_none() {
                    break;
                }
                match self.give_up(&reading, place, current) {
                    Ok(_bytes) => break,
                    // The slot changed since it was read: read it again.
                    Err(_given_back) => continue,
                }
            }
        }
    }

    /// How many keys the table holds now.
    #[must_use]
    pub fn len(&self) -> usize {
        let reading = self.readers.read();
        // SAFETY: by the module's contract the guard is of the readers every
        // entry put out of these cells goes into.
        self.entries.iter().filter(|cell| unsafe { cell.get(&reading) }.is_some()).count()
    }

    /// Whether the table holds no key now.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Put `entry` in, its value in place of the value its key has where
    /// `over`, else leaving the value the key has: the value the key has once
    /// this returns, as far as this call saw. Each entry put out to make room
    /// goes into `out`.
    fn place(&self, mut entry: (K, V), rank: &dyn Fn(&V) -> u64, over: bool, out: &mut Vec<(K, V)>) -> V {
        let print = print_of(&entry.0);
        loop {
            entry = match self.place_once(print, entry, rank, over, out) {
                Ok(value) => return value,
                // The table changed under the try: try again.
                Err(again) => again,
            };
        }
    }

    /// One try at [`Table::place`] for `entry`, whose key's print is `print`:
    /// the entry handed back where the table changed under the try, and an entry
    /// put out to make room into `out`.
    fn place_once(&self, print: u64, entry: (K, V), rank: &dyn Fn(&V) -> u64, over: bool, out: &mut Vec<(K, V)>) -> Result<V, (K, V)> {
        {
            let reading = self.readers.read();
            for (slot, cell) in self.prints.iter().zip(&self.entries) {
                if slot.load(Ordering::SeqCst) != print {
                    continue;
                }
                // SAFETY: by the module's contract the guard is of the readers
                // every entry put out of this cell goes into.
                let current = unsafe { cell.get(&reading) };
                let Some((held, value)) = current else { continue };
                if *held != entry.0 {
                    continue;
                }
                if !over {
                    return Ok(value.clone());
                }
                let now = entry.1.clone();
                // SAFETY: as above, and `current` is what `get` gave through the
                // guard.
                return match unsafe { cell.replace(&reading, current, Some((entry, 0)), &self.readers) } {
                    Ok(_bytes) => Ok(now),
                    Err(given_back) => Err(given_back.expect("a replace that puts an entry in hands it back where it fails")),
                };
            }
        }
        let Some(taken) = self.take_free_slot(print) else {
            out.extend(self.make_room(rank));
            return Err(entry);
        };
        let key = entry.0.clone();
        let value = entry.1.clone();
        if let Err(entry) = self.entries[taken].keep(entry, 0) {
            self.prints[taken].store(0, Ordering::SeqCst);
            return Err(entry);
        }
        Ok(match self.first_of(print, &key) {
            Some(kept) => kept,
            None => value,
        })
    }

    /// The value of `key`, whose print is `print`, in the first slot that holds
    /// it, once every later slot that holds it too has given its entry up.
    fn first_of(&self, print: u64, key: &K) -> Option<V> {
        let reading = self.readers.read();
        'look: loop {
            let mut first: Option<&V> = None;
            for (place, (slot, cell)) in self.prints.iter().zip(&self.entries).enumerate() {
                if slot.load(Ordering::SeqCst) != print {
                    continue;
                }
                // SAFETY: by the module's contract the guard is of the readers
                // every entry put out of this cell goes into.
                let current = unsafe { cell.get(&reading) };
                let Some((held, held_value)) = current else { continue };
                if held != key {
                    continue;
                }
                if first.is_none() {
                    first = Some(held_value);
                    continue;
                }
                match self.give_up(&reading, place, current) {
                    Ok(_bytes) => {}
                    // The slot changed since it was read: look at the table again.
                    Err(_given_back) => continue 'look,
                }
            }
            return first.cloned();
        }
    }

    /// A free slot, taken for the key whose print is `print`: its place.
    fn take_free_slot(&self, print: u64) -> Option<usize> {
        for (place, slot) in self.prints.iter().enumerate() {
            if slot.load(Ordering::SeqCst) != 0 {
                continue;
            }
            match slot.compare_exchange(0, print, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_free) => return Some(place),
                // Another call took it meanwhile: the next slot.
                Err(_taken) => continue,
            }
        }
        None
    }

    /// Put out the entry whose value `rank` reads lowest, the first such in the
    /// table, and give its slot up, where any slot holds an entry: a copy of the
    /// entry put out.
    fn make_room(&self, rank: &dyn Fn(&V) -> u64) -> Option<(K, V)> {
        let reading = self.readers.read();
        loop {
            let mut lowest: Option<(usize, &(K, V), u64)> = None;
            for (place, cell) in self.entries.iter().enumerate() {
                // SAFETY: by the module's contract the guard is of the readers
                // every entry put out of this cell goes into.
                let Some(entry) = (unsafe { cell.get(&reading) }) else { continue };
                let ranked = rank(&entry.1);
                if lowest.is_none_or(|(_place, _entry, low)| ranked < low) {
                    lowest = Some((place, entry, ranked));
                }
            }
            let (place, entry, _ranked) = lowest?;
            let put_out = entry.clone();
            match self.give_up(&reading, place, Some(entry)) {
                Ok(_bytes) => return Some(put_out),
                // The slot changed since it was read: rank the entries again.
                Err(_given_back) => continue,
            }
        }
    }

    /// Put `current`, the entry `get` gave through `reading` for the slot at
    /// `place`, out of the slot and give the slot up, where the slot still
    /// holds it; the slot left as it is where it holds something else now.
    fn give_up(&self, reading: &Reading<'_>, place: usize, current: Option<&(K, V)>) -> Result<Option<usize>, Option<(K, V)>> {
        // SAFETY: by the module's contract `reading` is a guard of the readers
        // every entry put out of this cell goes into, and `current` is what `get`
        // gave through it.
        let given_up = unsafe { self.entries[place].replace(reading, current, None, &self.readers) }?;
        self.prints[place].store(0, Ordering::SeqCst);
        Ok(given_up)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A count of kept bytes for the tests that do not read it.
    static UNREAD: AtomicU64 = AtomicU64::new(u64::MAX / 2);

    /// A value that counts its own drops, so a test sees each freed exactly once.
    #[derive(Debug)]
    struct Counted(Arc<AtomicUsize>);

    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_kept_reading_is_read_and_a_second_keep_given_back() {
        let readers = Readers::new(&UNREAD);
        let cell = Kept::new();
        let reading = readers.read();
        // SAFETY: the guard is of the readers this cell's drops go into.
        assert!(unsafe { cell.get(&reading) }.is_none());
        cell.keep(7_u64, 8).expect("an empty cell keeps");
        assert_eq!(cell.keep(9_u64, 8).expect_err("a second keep is given back"), 9);
        // SAFETY: as above.
        assert_eq!(unsafe { cell.get(&reading) }, Some(&7));
        assert!(cell.is_kept());
    }

    #[test]
    fn a_reading_dropped_while_read_is_freed_when_the_last_reader_ends() {
        let drops = Arc::new(AtomicUsize::new(0));
        let readers = Readers::new(&UNREAD);
        let cell = Kept::new();
        cell.keep(Counted(Arc::clone(&drops)), 1).expect("an empty cell keeps");
        let first = readers.read();
        let second = readers.read();
        // SAFETY: the guard is of the readers this cell's drops go into.
        assert!(unsafe { cell.get(&first) }.is_some());
        assert_eq!(cell.drop_into(&readers), Some(1));
        // SAFETY: as above.
        assert!(unsafe { cell.get(&second) }.is_none(), "a dropped reading is unlinked at once");
        assert_eq!(drops.load(Ordering::SeqCst), 0, "a reading two operations may hold is not freed");
        drop(first);
        assert_eq!(drops.load(Ordering::SeqCst), 0, "one operation still reads");
        drop(second);
        assert_eq!(drops.load(Ordering::SeqCst), 1, "freed once the last operation ends");
    }

    #[test]
    fn a_reading_dropped_while_nothing_reads_is_freed_at_once_and_counted() {
        static COUNTED: AtomicU64 = AtomicU64::new(40);
        let drops = Arc::new(AtomicUsize::new(0));
        let readers = Readers::new(&COUNTED);
        let cell = Kept::new();
        cell.keep(Counted(Arc::clone(&drops)), 40).expect("an empty cell keeps");
        assert_eq!(cell.drop_into(&readers), Some(40));
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert_eq!(COUNTED.load(Ordering::SeqCst), 0, "the freed reading's bytes come off the count");
        assert_eq!(cell.drop_into(&readers), None, "nothing is kept to drop");
    }

    #[test]
    fn readings_left_dropped_are_freed_with_their_lattice() {
        let drops = Arc::new(AtomicUsize::new(0));
        {
            let readers = Readers::new(&UNREAD);
            let cell = Kept::new();
            cell.keep(Counted(Arc::clone(&drops)), 1).expect("an empty cell keeps");
            let reading = readers.read();
            assert_eq!(cell.drop_into(&readers), Some(1));
            std::mem::forget(reading);
        }
        assert_eq!(drops.load(Ordering::SeqCst), 1, "a dropped reading goes with the lattice");
        let kept = Arc::new(AtomicUsize::new(0));
        {
            let cell = Kept::new();
            cell.keep(Counted(Arc::clone(&kept)), 1).expect("an empty cell keeps");
        }
        assert_eq!(kept.load(Ordering::SeqCst), 1, "a kept reading goes with its cell");
    }

    /// Threads reading a cell while others drop and keep it again: a reading any
    /// thread followed reads whole, and every reading made is freed exactly once
    /// by the end.
    #[test]
    fn readings_dropped_under_racing_readers_are_freed_once() {
        let made = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let readers = Readers::new(&UNREAD);
        let cell: Kept<(Counted, u64)> = Kept::new();
        std::thread::scope(|scope| {
            for t in 0..4_u64 {
                let (cell, readers, made, drops) = (&cell, &readers, &made, &drops);
                scope.spawn(move || {
                    for k in 0..20_000_u64 {
                        let reading = readers.read();
                        // SAFETY: the guard is of the readers this cell's drops go
                        // into.
                        match unsafe { cell.get(&reading) } {
                            Some((_alive, seal)) => assert_eq!(*seal, 0x5eed_u64, "a reading followed while kept is whole"),
                            None => {
                                made.fetch_add(1, Ordering::SeqCst);
                                if let Err(spare) = cell.keep((Counted(Arc::clone(drops)), 0x5eed), 1) {
                                    drop(spare);
                                }
                            }
                        }
                        drop(reading);
                        if (k + t) % 7 == 0
                            && let Some(bytes) = cell.drop_into(readers)
                        {
                            assert_eq!(bytes, 1, "a dropped reading gives back the bytes it was kept as");
                        }
                    }
                });
            }
        });
        if let Some(bytes) = cell.drop_into(&readers) {
            assert_eq!(bytes, 1);
        }
        assert_eq!(readers.reading(), 0);
        assert_eq!(drops.load(Ordering::SeqCst), made.load(Ordering::SeqCst), "every reading made is freed once");
    }

    #[test]
    fn a_replace_puts_its_reading_where_the_one_read_still_is() {
        let readers = Readers::new(&UNREAD);
        let cell: Kept<u64> = Kept::new();
        let reading = readers.read();
        // SAFETY: every guard here is of the readers this cell's drops go into,
        // and every `current` is what `get` gave through it.
        unsafe {
            assert!(matches!(cell.replace(&reading, None, Some((1, 8)), &readers), Ok(None)), "an empty cell takes a reading");
            let one = cell.get(&reading);
            assert_eq!(one, Some(&1));
            assert!(matches!(cell.replace(&reading, None, Some((2, 8)), &readers), Err(Some(2))), "the cell is not empty");
            assert!(matches!(cell.replace(&reading, one, Some((3, 16)), &readers), Ok(Some(8))), "in place of the one read, counted as 8");
            assert_eq!(cell.get(&reading), Some(&3));
            assert!(matches!(cell.replace(&reading, one, None, &readers), Err(None)), "the one read is there no longer");
            let three = cell.get(&reading);
            assert!(matches!(cell.replace(&reading, three, None, &readers), Ok(Some(16))), "the cell emptied");
            assert_eq!(cell.get(&reading), None);
        }
    }

    #[test]
    fn a_reading_replaced_while_read_is_freed_when_the_last_reader_ends() {
        let drops = Arc::new(AtomicUsize::new(0));
        let readers = Readers::new(&UNREAD);
        let cell = Kept::new();
        cell.keep(Counted(Arc::clone(&drops)), 1).expect("an empty cell keeps");
        let reading = readers.read();
        // SAFETY: the guard is of the readers this cell's drops go into, and
        // `current` is what `get` gave through it.
        let replaced = unsafe {
            let current = cell.get(&reading);
            cell.replace(&reading, current, Some((Counted(Arc::clone(&drops)), 2)), &readers)
        };
        assert!(matches!(replaced, Ok(Some(1))), "the reading put out was counted as 1");
        assert_eq!(drops.load(Ordering::SeqCst), 0, "a reading an operation may hold is not freed");
        drop(reading);
        assert_eq!(drops.load(Ordering::SeqCst), 1, "freed once the last operation ends");
        drop(cell);
        assert_eq!(drops.load(Ordering::SeqCst), 2, "the reading put in goes with its cell");
    }

    /// Threads each adding one to a kept count by replacing the reading they
    /// read: no addition is lost, and every reading made is freed once.
    #[test]
    fn replaces_by_racing_threads_lose_no_change_and_free_each_reading_once() {
        let made = Arc::new(AtomicUsize::new(1));
        let drops = Arc::new(AtomicUsize::new(0));
        let readers = Readers::new(&UNREAD);
        let cell: Kept<(Counted, u64)> = Kept::new();
        cell.keep((Counted(Arc::clone(&drops)), 0), 1).expect("an empty cell keeps");
        std::thread::scope(|scope| {
            for _thread in 0..4 {
                let (cell, readers, made, drops) = (&cell, &readers, &made, &drops);
                scope.spawn(move || {
                    for _addition in 0..5_000 {
                        loop {
                            let reading = readers.read();
                            // SAFETY: the guard is of the readers this cell's
                            // drops go into, and `current` is what `get` gave
                            // through it.
                            let current = unsafe { cell.get(&reading) };
                            let count = current.map_or(0, |(_alive, count)| *count);
                            made.fetch_add(1, Ordering::SeqCst);
                            let next = ((Counted(Arc::clone(drops)), count + 1), 1);
                            // SAFETY: as above.
                            match unsafe { cell.replace(&reading, current, Some(next), readers) } {
                                Ok(_counted) => break,
                                Err(spare) => drop(spare),
                            }
                        }
                    }
                });
            }
        });
        let reading = readers.read();
        // SAFETY: the guard is of the readers this cell's drops go into.
        assert_eq!(unsafe { cell.get(&reading) }.map(|(_alive, count)| *count), Some(20_000), "no addition is lost");
        drop(reading);
        drop(cell);
        drop(readers);
        assert_eq!(drops.load(Ordering::SeqCst), made.load(Ordering::SeqCst), "every reading made is freed once");
    }

    #[test]
    fn a_held_value_is_taken_once_and_a_put_hands_back_the_one_before() {
        let cell: Held<u64> = Held::new();
        assert!(cell.take().is_none() && !cell.is_held(), "nothing is held at first");
        assert!(cell.put(Box::new(1)).is_none(), "nothing was held before");
        assert!(cell.is_held());
        assert_eq!(cell.put(Box::new(2)).map(|value| *value), Some(1), "the value held before is handed back");
        assert_eq!(cell.take().map(|value| *value), Some(2));
        assert!(cell.take().is_none() && !cell.is_held(), "a take leaves nothing held");
    }

    /// Threads putting values and taking them at once: each value moved out is
    /// whole, and every value made is dropped exactly once by the end.
    #[test]
    fn values_put_and_taken_by_racing_threads_are_dropped_once() {
        let made = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let cell: Held<(Counted, u64)> = Held::new();
        std::thread::scope(|scope| {
            for thread in 0..4_u64 {
                let (cell, made, drops) = (&cell, &made, &drops);
                scope.spawn(move || {
                    for k in 0..20_000_u64 {
                        let moved = if (k + thread) % 3 == 0 {
                            cell.take()
                        } else {
                            made.fetch_add(1, Ordering::SeqCst);
                            cell.put(Box::new((Counted(Arc::clone(drops)), 0x5eed)))
                        };
                        if let Some(value) = moved {
                            assert_eq!(value.1, 0x5eed, "a value moved out is whole");
                        }
                    }
                });
            }
        });
        drop(cell);
        assert_eq!(drops.load(Ordering::SeqCst), made.load(Ordering::SeqCst), "every value made is dropped once");
    }

    /// A key's value is found and put in place of the one before, a get or
    /// put leaves it, and a full table puts out the entry ranked lowest, the
    /// first such, to make room for a key it does not hold.
    #[test]
    fn a_table_finds_replaces_and_makes_room_by_rank() {
        let table: Table<u64, u64, 4> = Table::new();
        let rank = |value: &u64| *value;
        assert_eq!(table.get(&1), None);
        table.put(1, 10, rank);
        table.put(2, 20, rank);
        assert_eq!(table.get(&1), Some(10));
        table.put(1, 11, rank);
        assert_eq!(table.get(&1), Some(11), "a put replaces the value a key has");
        assert_eq!(table.get_or_put(2, 99, rank), 20, "a get or put leaves the value a key has");
        assert_eq!(table.get_or_put(3, 30, rank), 30, "and puts one where it has none");
        table.put(4, 5, rank);
        table.put(6, 5, rank);
        assert_eq!(table.len(), 4, "a full table made room for 6");
        assert_eq!(table.get(&4), None, "the lowest ranked entry, 4's, went to make room");
        assert_eq!(table.get(&6), Some(5));
        table.put(6, 51, rank);
        assert_eq!(table.len(), 4, "a key the table holds takes no more room");
        for (key, value) in [(1, 11), (2, 20), (3, 30), (6, 51)] {
            assert_eq!(table.get(&key), Some(value), "{key}");
        }
        table.clear();
        assert_eq!(table.len(), 0);
        assert_eq!(table.get(&1), None);
    }

    /// Threads putting, finding and replacing the same keys at once: a value
    /// found is one put for its key, and once they end no key has two slots.
    #[test]
    fn threads_putting_the_same_keys_at_once_leave_each_key_in_one_slot() {
        let table: Table<u64, (u64, u64), 16> = Table::new();
        std::thread::scope(|scope| {
            for thread in 0..8_u64 {
                let table = &table;
                scope.spawn(move || {
                    for k in 0..4_000_u64 {
                        let key = (k * 7 + thread) % 24;
                        let found = match k % 3 {
                            0 => {
                                table.put(key, (key, k), |value| value.1);
                                None
                            }
                            1 => Some(table.get_or_put(key, (key, k), |value| value.1)),
                            _ => table.get(&key),
                        };
                        if let Some((owner, _when)) = found {
                            assert_eq!(owner, key, "a value found is one put for its key");
                        }
                    }
                });
            }
        });
        let reading = table.readers.read();
        let mut keys: Vec<u64> = Vec::new();
        for cell in &table.entries {
            // SAFETY: the guard is of the readers every entry put out of this
            // cell goes into.
            if let Some((key, (owner, _when))) = unsafe { cell.get(&reading) } {
                assert_eq!(owner, key, "an entry's value is its key's");
                keys.push(*key);
            }
        }
        let held = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), held, "no key has two slots: {keys:?}");
        assert!(held <= 16);
    }

    /// A key taken is put out and its value given back, the entries are listed
    /// as the table holds them, and a put into a full table gives back the
    /// entry it put out to make room.
    #[test]
    fn a_table_takes_a_key_lists_its_entries_and_gives_back_what_it_puts_out() {
        let table: Table<u64, u64, 2> = Table::new();
        let rank = |value: &u64| *value;
        assert!(table.is_empty());
        assert!(table.put_giving_out(1, 10, rank).is_empty(), "a free slot puts nothing out");
        assert!(table.put_giving_out(2, 20, rank).is_empty());
        assert_eq!(table.put_giving_out(3, 30, rank), vec![(1, 10)], "the entry ranked lowest is given back");
        let mut entries = table.entries();
        entries.sort_unstable();
        assert_eq!(entries, vec![(2, 20), (3, 30)]);
        assert_eq!(table.take(&2), Some(20));
        assert_eq!(table.take(&2), None, "a key taken is gone");
        assert_eq!(table.len(), 1);
        assert!(!table.is_empty());
    }

    #[test]
    fn a_shared_value_is_put_in_once_and_put_out() {
        let cell: Shared<u64> = Shared::new();
        assert_eq!(cell.get(), None, "nothing is in at first");
        assert_eq!(cell.get_or_put(1), 1, "an empty cell takes the value offered");
        assert_eq!(cell.get_or_put(2), 1, "a cell with a value keeps it");
        assert_eq!(cell.get(), Some(1));
        assert!(cell.put_out());
        assert_eq!(cell.get(), None, "a value put out is gone");
        assert!(!cell.put_out(), "nothing is left to put out");
        assert_eq!(cell.get_or_put(3), 3);
    }

    /// A value put out while a read holds a copy of it lives as long as the
    /// copy, and is freed once.
    #[test]
    fn a_shared_value_put_out_while_a_copy_is_held_is_freed_with_the_copy() {
        let drops = Arc::new(AtomicUsize::new(0));
        let cell: Shared<Arc<Counted>> = Shared::new();
        drop(cell.get_or_put(Arc::new(Counted(Arc::clone(&drops)))));
        let copy = cell.get().expect("a value is in");
        assert!(cell.put_out());
        assert_eq!(drops.load(Ordering::SeqCst), 0, "the copy keeps the value");
        drop(copy);
        assert_eq!(drops.load(Ordering::SeqCst), 1, "freed with the last copy");
        drop(cell);
        assert_eq!(drops.load(Ordering::SeqCst), 1, "freed once");
    }

    /// Threads reading, putting in and putting out values at once: each copy
    /// read is whole, and every value made is freed exactly once by the end.
    #[test]
    fn values_shared_by_racing_threads_are_freed_once() {
        let made = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let cell: Shared<Arc<(Counted, u64)>> = Shared::new();
        std::thread::scope(|scope| {
            for thread in 0..4_u64 {
                let (cell, made, drops) = (&cell, &made, &drops);
                scope.spawn(move || {
                    for k in 0..20_000_u64 {
                        let read = match (k + thread) % 3 {
                            0 => {
                                cell.put_out();
                                None
                            }
                            1 => {
                                made.fetch_add(1, Ordering::SeqCst);
                                Some(cell.get_or_put(Arc::new((Counted(Arc::clone(drops)), 0x5eed))))
                            }
                            _ => cell.get(),
                        };
                        if let Some(value) = read {
                            assert_eq!(value.1, 0x5eed, "a copy read is whole");
                        }
                    }
                });
            }
        });
        drop(cell);
        assert_eq!(drops.load(Ordering::SeqCst), made.load(Ordering::SeqCst), "every value made is freed once");
    }
}
