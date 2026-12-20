//! A lens's readings kept per lens expression: the decoded bytes, the tokens
//! and the supertokens a lens expression read of an input, kept whole on the
//! first ask so a later operation through the same lens over the same input
//! costs an `Arc` clone and not the decode and the cut again.
//!
//! What a lens reads depends on the expression, on the declared shapes in
//! effect, since a cut's tokens follow them, and on the fields detection gave
//! the bytes, which set a cut's layout, so a reading is kept under a key of all
//! three. A reading counts against the process's memory limit at what it holds
//! in memory, and is dropped least recently read like every other reading.

// Each read of a kept cell is unsafe: `Kept::get` is sound only with a guard of
// the readers the cell's dropped readings go into. Every cell here belongs to a
// `Lattice`, and every guard it is read with is that lattice's own.
//
// The list of cells is the other unsafe matter. A node's pointer came from
// `Box::into_raw` in `Cells::cell`, and the node is published by a
// compare-and-swap after every field of it is written, never changes once
// published, and is freed only by the drop of its `Cells`, which owns the list.
// So a walk through a shared `Cells` reads whole nodes that outlive the walk.
#![allow(unsafe_code)]

use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, Ordering};

use crate::custom::ShapeSet;
use crate::detect::Field;
use crate::lattice::kept::{Kept, Readers, Reading};
use crate::lens::{Expr, Reading as LensReading};

/// The key a lens's reading is kept under: a hash of the expression, the shapes
/// and the fields, as each prints.
pub(crate) fn key_of(expr: &Expr, shapes: &ShapeSet, fields: &[Field]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    format!("{expr:?}").hash(&mut hasher);
    format!("{shapes:?}").hash(&mut hasher);
    format!("{fields:?}").hash(&mut hasher);
    hasher.finish()
}

/// How many bytes `reading` holds in memory: its bytes, tokens and
/// supertokens, a part spilled to a file counted as none, the maps back to
/// its input, and the numbers it keeps of its units.
#[must_use]
pub fn size_of(reading: &LensReading) -> usize {
    let bytes = if reading.bytes.is_spilled() { 0 } else { reading.bytes.len() };
    let supertokens = if reading.supertokens.is_spilled() { 0 } else { std::mem::size_of_val(reading.supertokens.as_slice()) };
    bytes + std::mem::size_of_val(reading.flat_tokens()) + supertokens + reading.maps_size() + reading.numbers_size()
}

/// A cell that keeps one lens reading.
type Cell = Kept<Arc<LensReading>>;

/// The cells of a lattice that keep lens readings, one cell a key, each made
/// when its key is first asked for. They form a list that only grows while the
/// lattice lives: a new cell goes at its head by one compare-and-swap, and a
/// walk reads it without waiting on another thread.
pub(crate) struct Cells {
    /// The node made last, or null where no cell is made.
    first: AtomicPtr<Node>,
    /// The list owns its cells.
    owns: PhantomData<Arc<Cell>>,
}

/// A cell of the list, with its key and the node made before it.
struct Node {
    key: u64,
    cell: Arc<Cell>,
    next: *mut Node,
}

impl Cells {
    /// No reading kept.
    pub(crate) fn new() -> Cells {
        Cells { first: AtomicPtr::new(std::ptr::null_mut()), owns: PhantomData }
    }

    /// The cell for `key` among the nodes from `node` up to `end`, the first
    /// node not walked, or to the list's end where `end` is null.
    fn find(&self, mut node: *mut Node, end: *mut Node, key: u64) -> Option<Arc<Cell>> {
        while node != end {
            // SAFETY: by the module's contract a node in the list is whole and
            // lives as long as the cells, which `self` borrows.
            let here = unsafe { node.as_ref() }?;
            if here.key == key {
                return Some(Arc::clone(&here.cell));
            }
            node = here.next;
        }
        None
    }

    /// The cell for `key`, made where there is none. Callers that race to make
    /// the same key's cell are handed the one that went into the list first.
    pub(crate) fn cell(&self, key: u64) -> Arc<Cell> {
        let mut first = self.first.load(Ordering::SeqCst);
        if let Some(cell) = self.find(first, std::ptr::null_mut(), key) {
            return cell;
        }
        let made = Box::into_raw(Box::new(Node { key, cell: Arc::new(Kept::new()), next: first }));
        loop {
            match self.first.compare_exchange(first, made, Ordering::SeqCst, Ordering::SeqCst) {
                // SAFETY: the node is in the list now, and lives as long as the
                // cells do.
                Ok(_first) => return Arc::clone(&unsafe { &*made }.cell),
                Err(now) => {
                    // Only the nodes put in since the last look can hold the key.
                    if let Some(cell) = self.find(now, first, key) {
                        // SAFETY: the node was never published, so this is its
                        // one owner.
                        drop(unsafe { Box::from_raw(made) });
                        return cell;
                    }
                    // SAFETY: the node is not published yet, so nothing else
                    // reads or writes it.
                    unsafe { (*made).next = now };
                    first = now;
                }
            }
        }
    }

    /// The cell for `key`, where one was made.
    pub(crate) fn existing(&self, key: u64) -> Option<Arc<Cell>> {
        self.find(self.first.load(Ordering::SeqCst), std::ptr::null_mut(), key)
    }

    /// Every cell made so far, the newest first.
    fn all(&self) -> impl Iterator<Item = &Cell> {
        let mut node = self.first.load(Ordering::SeqCst);
        std::iter::from_fn(move || {
            // SAFETY: by the module's contract a node in the list is whole and
            // lives as long as the cells, which `self` borrows.
            let here = unsafe { node.as_ref() }?;
            node = here.next;
            Some(&*here.cell)
        })
    }

    /// Drop every reading kept into `readers`, the lattice's: whether any was
    /// kept.
    pub(crate) fn drop_into(&self, readers: &Readers) -> bool {
        self.all().filter_map(|cell| cell.drop_into(readers)).count() > 0
    }

    /// How many readings are kept now.
    pub(crate) fn kept_count(&self) -> usize {
        self.all().filter(|cell| cell.is_kept()).count()
    }

    /// How many bytes the kept readings hold, read through `reading`, a guard
    /// of the lattice's readers.
    pub(crate) fn size(&self, reading: &Reading<'_>) -> usize {
        self.all()
            // SAFETY: `reading` is a guard of the readers every drop of these cells
            // goes into, by the caller's contract.
            .filter_map(|cell| unsafe { cell.get(reading) }.map(|kept| size_of(kept)))
            .sum()
    }
}

impl Drop for Cells {
    fn drop(&mut self) {
        let mut node = *self.first.get_mut();
        while !node.is_null() {
            // SAFETY: the cells are owned here, so each node is taken once.
            let owned = unsafe { Box::from_raw(node) };
            node = owned.next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lattice::memory::{Accountant, Memory};
    use crate::lattice::{Input, Lattice};

    const JSON: &[u8] = br#"{"name": "alpha", "count": 42, "tags": ["one", "two"], "nested": {"deep": true}}"#;

    /// A second read through the same lens over the same input hands back the
    /// reading kept by the first, the one `read_member` makes; another
    /// expression, other shapes or other fields read and keep their own.
    #[test]
    fn a_second_read_through_the_same_lens_hands_back_the_kept_reading() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let shapes = ShapeSet::new();
        let json = crate::lens::parse("json").expect("the lens parses");
        let input = Input::with(JSON, Arc::new(Lattice::new_in(&HERE)));
        let first = crate::lens::read_in(&input, &json, &shapes, &[]).expect("json reads");
        let plain = crate::lens::read_member(JSON, &json, &shapes, &[]).expect("json reads");
        assert_eq!(first.flat_tokens(), plain.flat_tokens(), "the kept reading is the plain one");
        assert_eq!(&*first.bytes, &*plain.bytes);
        assert_eq!(input.lattice().keeps().lens_readings, 1);
        let again = crate::lens::read_in(&input, &json, &shapes, &[]).expect("json reads again");
        assert!(Arc::ptr_eq(&first, &again), "the same reading, not made again");
        let kept = input.lattice().kept();
        let with_no_bytes = kept.lens_reading(&json, &shapes, &[]).expect("read with no bytes in hand");
        assert!(Arc::ptr_eq(&first, &with_no_bytes));
        assert_eq!(input.lattice().size(), size_of(&first), "counted at what it holds");
        let standard = crate::lens::parse("standard").expect("the lens parses");
        let other = crate::lens::read_in(&input, &standard, &shapes, &[]).expect("standard reads");
        assert!(!Arc::ptr_eq(&first, &other), "another expression reads its own");
        assert_eq!(input.lattice().keeps().lens_readings, 2);
        let field = crate::detect::Field::int("width", 4u32);
        let with_field = crate::lens::read_in(&input, &json, &shapes, std::slice::from_ref(&field)).expect("json reads");
        assert!(!Arc::ptr_eq(&first, &with_field), "other fields read their own");
        let mut declared = ShapeSet::new();
        declared.declare_text("shape hexish = `[0-9a-f]{6,12}`").expect("a shape declares");
        let with_shape = crate::lens::read_in(&input, &json, &declared, &[]).expect("json reads");
        assert!(!Arc::ptr_eq(&first, &with_shape), "other shapes read their own");
        assert_eq!(input.lattice().keeps().lens_readings, 4);
        // A dropped reading is freed, and stops counting, once no read of the
        // lattice is open.
        drop(kept);
        assert!(input.lattice().drop_all(), "the readings drop with the rest");
        assert_eq!(input.lattice().keeps().lens_readings, 0);
        assert_eq!(HERE.kept(), 0, "and stop counting");
        let bytes_only = crate::lens::read_in(JSON, &json, &shapes, &[]).expect("bytes read");
        assert_eq!(bytes_only.flat_tokens(), plain.flat_tokens(), "over bytes the reading is made for the call");
    }

    /// Threads asking for cells at once, several for each key: every thread is
    /// handed the one cell its key has, and the list holds one cell a key.
    #[test]
    fn threads_asking_for_one_key_at_once_are_handed_one_cell() {
        let cells = Cells::new();
        let handed: Vec<Vec<Arc<Cell>>> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8).map(|_thread| scope.spawn(|| (0..64_u64).map(|asked| cells.cell(asked % 16)).collect::<Vec<_>>())).collect();
            threads.into_iter().map(|thread| thread.join().expect("a thread asking for cells does not panic")).collect()
        });
        for each in &handed {
            for (asked, got) in (0..64_u64).zip(each) {
                let cell = cells.existing(asked % 16).expect("each key asked for has a cell");
                assert!(Arc::ptr_eq(got, &cell), "key {} is handed its one cell", asked % 16);
            }
        }
        assert_eq!(cells.all().count(), 16, "one cell a key");
        assert!(cells.existing(16).is_none(), "no cell for a key never asked for");
    }

    /// Threads reading one input through one lens at once each find the tokens
    /// a read of the bytes finds, and the lattice keeps one reading of the lens.
    #[test]
    fn threads_reading_through_one_lens_at_once_find_one_reading() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let shapes = ShapeSet::new();
        let json = crate::lens::parse("json").expect("the lens parses");
        let input = Input::with(JSON, Arc::new(Lattice::new_in(&HERE)));
        let plain = crate::lens::read_member(JSON, &json, &shapes, &[]).expect("json reads");
        std::thread::scope(|scope| {
            for _thread in 0..8 {
                scope.spawn(|| {
                    for _read in 0..50 {
                        let read = crate::lens::read_in(&input, &json, &shapes, &[]).expect("json reads");
                        assert_eq!(read.flat_tokens(), plain.flat_tokens(), "the reading is the plain one");
                    }
                });
            }
        });
        assert_eq!(input.lattice().keeps().lens_readings, 1, "one reading of the lens is kept");
    }

    /// The numbers of a kept reading are made on the first ask and kept with it,
    /// counted at what they take; over bytes they are the same numbers, made
    /// for the call.
    #[test]
    fn the_numbers_of_a_kept_reading_are_kept_with_it_and_counted() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(1 << 30));
        let shapes = ShapeSet::new();
        let samples = crate::lens::parse("samples{bits=16,channels=1,rate=8000}").expect("the lens parses");
        let bytes: Vec<u8> = (0..6000i16).flat_map(i16::to_le_bytes).collect();
        let input = Input::with(&bytes, Arc::new(Lattice::new_in(&HERE)));
        let reading = crate::lens::read_in(&input, &samples, &shapes, &[]).expect("the samples read");
        let before = size_of(&reading);
        assert_eq!(input.lattice().size(), before);
        let first = crate::numbers::of_lens_in(&input, &samples, &shapes, &[], true).expect("the numbers read");
        assert_eq!((first.profile.count, first.width), (6000, Some(16)));
        assert!(first.tiles.is_some_and(|tiles| !tiles.is_empty()), "a run of samples is a supertoken");
        let after = size_of(&reading);
        assert_eq!(after, before + reading.numbers_size(), "the reading's numbers are counted with it");
        assert!(after > before, "and take bytes of their own");
        assert_eq!(input.lattice().size(), after, "in the lattice too");
        let again = crate::numbers::of_lens_in(&input, &samples, &shapes, &[], true).expect("the numbers read again");
        assert_eq!(again.profile, first.profile);
        assert_eq!(size_of(&reading), after, "a second ask makes no reading");
        let over_bytes = crate::numbers::of_lens_in(bytes.as_slice(), &samples, &shapes, &[], false).expect("the numbers read over bytes");
        assert_eq!(over_bytes.profile, first.profile);
        assert!(over_bytes.tiles.is_none(), "tiles were not asked for");
    }

    /// Under a memory limit the reading does not fit, each read makes its own
    /// and the lattice keeps none.
    #[test]
    fn a_reading_past_the_memory_limit_is_made_for_each_read_and_kept_by_none() {
        static HERE: Accountant = Accountant::new(false);
        HERE.set(Memory::Bytes(0));
        let shapes = ShapeSet::new();
        let json = crate::lens::parse("json").expect("the lens parses");
        let input = Input::with(JSON, Arc::new(Lattice::new_in(&HERE)));
        let first = crate::lens::read_in(&input, &json, &shapes, &[]).expect("json reads");
        let second = crate::lens::read_in(&input, &json, &shapes, &[]).expect("json reads");
        assert!(!Arc::ptr_eq(&first, &second), "made for each read");
        assert_eq!(first.flat_tokens(), second.flat_tokens());
        assert_eq!(input.lattice().keeps().lens_readings, 0);
        assert!(input.lattice().kept().lens_reading(&json, &shapes, &[]).is_none());
    }
}
