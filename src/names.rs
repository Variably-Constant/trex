//! The different names of one open collection: a mapping's keys, an
//! object's member names, a start tag's attributes or an element's child
//! labels. A collection keeps its names in memory while the memory
//! available has room. Past that, each further name goes as its hash and a
//! key onto one stack the open collections share, which spills in blocks.
//! An inner collection closes before the outer one goes on, so the names a
//! collection put on the stack are the stack's newest run. When the
//! collection closes, its run is taken off the stack sorted by hash, and
//! names of one hash are compared by their text read again by their keys.

use std::collections::HashMap;
use std::hash::BuildHasher;

use crate::fxhash::FxFinalBuild;
use crate::spill::{BLOCK, Placement, SpillError, Stack, Store, sorted};

/// A name past memory: the hash of its text, and the key its text is read
/// again by, the node that spells it or the byte it starts at.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NameEntry {
    pub(crate) hash: u64,
    pub(crate) key: u64,
}

/// The names the open collections put past memory, each collection's the
/// stack's newest run while it is the innermost open.
pub(crate) struct NameStack {
    entries: Stack<NameEntry>,
    place: Placement,
    hasher: FxFinalBuild,
    /// How many names make a block, of the stack and of a collection's names
    /// in memory.
    block: usize,
}

impl NameStack {
    /// An empty stack whose older names go where `place` says, `block` at a
    /// time.
    pub(crate) fn new(place: &Placement, block: usize) -> NameStack {
        NameStack { entries: Stack::with_block(place, block), place: place.clone(), hasher: FxFinalBuild::default(), block }
    }

    /// How many names make a block.
    pub(crate) fn block(&self) -> usize {
        self.block
    }

    /// Whether the memory available has room for another block of names,
    /// each taking `each` bytes.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take.
    pub(crate) fn room(&self, each: usize) -> Result<bool, SpillError> {
        self.place.holds((self.block * each) as u64)
    }

    /// The hash a name goes past memory under.
    pub(crate) fn hash(&self, text: &str) -> u64 {
        self.hasher.hash_one(text)
    }

    /// How many names the stack holds.
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Puts the name `text`, read again by `key`, on the stack.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take, or the stack's file
    /// could not be made, reserved or written.
    pub(crate) fn push(&mut self, text: &str, key: usize) -> Result<(), SpillError> {
        let hash = self.hash(text);
        self.entries.push(NameEntry { hash, key: key as u64 })
    }

    /// The names from `start` to the top, taken off the stack and sorted by
    /// hash, the names of one hash in the order they went on.
    ///
    /// # Errors
    ///
    /// The stack's file, or a store the sort makes, could not be made,
    /// written or read.
    pub(crate) fn take(&mut self, start: usize) -> Result<Store<NameEntry>, SpillError> {
        let end = self.entries.len();
        let entries = &self.entries;
        let records = (start..end).step_by(BLOCK).flat_map(|from| match entries.range(from, BLOCK.min(end - from)) {
            Ok(names) => names.into_iter().map(Ok).collect::<Vec<_>>(),
            Err(why) => vec![Err(why)],
        });
        let run = sorted(end - start, records, &self.place, |name| name.hash)?;
        while self.entries.len() > start {
            self.entries.pop()?;
        }
        Ok(run)
    }
}

/// One open collection's names: each different name kept in memory with the
/// key of its first use, and where its run on the [`NameStack`] starts once
/// a name has gone there.
#[derive(Debug, Default)]
pub(crate) struct Names {
    pub(crate) kept: HashMap<String, usize>,
    /// Whether the memory available had no room when it was last read, so
    /// new names go to the stack.
    pub(crate) full: bool,
    pub(crate) run: Option<usize>,
}

impl Names {
    /// Adds the name `text`, read again by `key`, and gives false where the
    /// name is kept in memory already. The memory available is read each
    /// time the names kept fill another block, from the first full block
    /// on, so a collection of fewer names keeps them all.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take, or the stack's file could
    /// not be made, reserved or written.
    pub(crate) fn add(&mut self, text: &str, key: usize, stack: &mut NameStack) -> Result<bool, SpillError> {
        if self.kept.contains_key(text) {
            return Ok(false);
        }
        let kept = self.kept.len();
        if !self.full && kept >= stack.block && kept.is_multiple_of(stack.block) {
            self.full = !stack.room(size_of::<(String, usize)>())?;
        }
        if !self.full {
            self.kept.insert(text.to_string(), key);
            return Ok(true);
        }
        self.run.get_or_insert(stack.len());
        stack.push(text, key)?;
        Ok(true)
    }

    /// The bytes the names kept take in memory.
    pub(crate) fn bytes(&self) -> usize {
        self.kept.capacity() * size_of::<(String, usize)>() + self.kept.keys().map(String::capacity).sum::<usize>()
    }

    /// The collection's names past memory, taken off `stack` and sorted as
    /// [`NameStack::take`] sorts them. None went there where the run is
    /// empty.
    ///
    /// # Errors
    ///
    /// The stack's file, or a store the sort makes, could not be made,
    /// written or read.
    pub(crate) fn take_run(&mut self, stack: &mut NameStack) -> Result<Store<NameEntry>, SpillError> {
        match self.run.take() {
            Some(start) => stack.take(start),
            None => Ok(Store::default()),
        }
    }

    /// How many different names the collection has. `text_of` reads the
    /// text of a name past memory again by its key. The collection's run is
    /// taken off the stack.
    ///
    /// # Errors
    ///
    /// The stack's file, or a store the sort makes, could not be made,
    /// written or read, or `text_of` failed, each as `text_of`'s error type
    /// takes a [`SpillError`].
    pub(crate) fn close<E: From<SpillError>>(mut self, stack: &mut NameStack, mut text_of: impl FnMut(usize) -> Result<String, E>) -> Result<usize, E> {
        let run = self.take_run(stack)?;
        let mut different = self.kept.len();
        walk(&run, &mut text_of, |_, text, before| {
            if before == 0 && !self.kept.contains_key(text) {
                different += 1;
            }
        })?;
        Ok(different)
    }
}

/// Gives `each` every name of `run`, sorted as [`NameStack::take`] sorts
/// it, with its text read again by `text_of` and how many names of the run
/// before it have that text.
fn walk<E>(run: &[NameEntry], text_of: &mut impl FnMut(usize) -> Result<String, E>, mut each: impl FnMut(&NameEntry, &str, u64)) -> Result<(), E> {
    // The different texts of the hash at hand, each with how many names
    // have it so far.
    let mut texts: Vec<(String, u64)> = Vec::new();
    for (k, name) in run.iter().enumerate() {
        if k > 0 && run[k - 1].hash != name.hash {
            texts.clear();
        }
        let text = text_of(name.key as usize)?;
        let before = match texts.iter_mut().find(|(seen, _)| *seen == text) {
            Some((_, count)) => {
                *count += 1;
                *count - 1
            }
            None => {
                texts.push((text.clone(), 1));
                0
            }
        };
        each(name, &text, before);
    }
    Ok(())
}

/// The first key of `run`, in the order the names went on, whose name a
/// name before it in the run has. `text_of` reads a name's text again by
/// its key.
///
/// # Errors
///
/// `text_of` failed.
pub(crate) fn first_repeat<E>(run: &[NameEntry], mut text_of: impl FnMut(usize) -> Result<String, E>) -> Result<Option<usize>, E> {
    let mut first: Option<u64> = None;
    walk(run, &mut text_of, |name, _, before| {
        if before > 0 && first.is_none_or(|key| name.key < key) {
            first = Some(name.key);
        }
    })?;
    Ok(first.map(|key| key as usize))
}

/// Whether `text`, whose hash is `hash`, is among the names of `run`.
/// `text_of` reads a name's text again by its key.
///
/// # Errors
///
/// `text_of` failed.
pub(crate) fn holds<E>(run: &[NameEntry], hash: u64, text: &str, mut text_of: impl FnMut(usize) -> Result<String, E>) -> Result<bool, E> {
    let first = run.partition_point(|name| name.hash < hash);
    for name in run[first..].iter().take_while(|name| name.hash == hash) {
        if text_of(name.key as usize)? == text {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Gives `each` the key of each name of `run` whose text more than one name
/// of the run has, with its place among those names from 1, in the order
/// they went on. `text_of` reads a name's text again by its key.
///
/// # Errors
///
/// `text_of` failed.
pub(crate) fn number<E>(run: &[NameEntry], mut text_of: impl FnMut(usize) -> Result<String, E>, mut each: impl FnMut(usize, u64)) -> Result<(), E> {
    let mut start = 0;
    while start < run.len() {
        let hash = run[start].hash;
        let end = start + run[start..].iter().take_while(|name| name.hash == hash).count();
        let group = &run[start..end];
        // How many names of the hash have each of its texts.
        let mut totals: Vec<(String, u64)> = Vec::new();
        walk(group, &mut text_of, |_, text, before| {
            if before == 0 {
                totals.push((text.to_string(), 1));
            } else if let Some((_, total)) = totals.iter_mut().find(|(seen, _)| seen == text) {
                *total += 1;
            }
        })?;
        walk(group, &mut text_of, |name, text, before| {
            if totals.iter().any(|(seen, total)| seen == text && *total > 1) {
                each(name.key as usize, before + 1);
            }
        })?;
        start = end;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names of three collections, the second inside the first and the
    /// third after it, each counted the same in memory and past it. In
    /// blocks of two with no room in memory, a collection keeps its first two
    /// names and puts the rest on the stack, where a name kept in memory
    /// counts once.
    #[test]
    fn a_collections_names_past_memory_count_as_they_do_in_memory() {
        let folder = std::env::temp_dir().join(format!("trex-names-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        // The nodes spell these names; a name used twice is one name.
        let texts = ["a", "b", "a", "c", "x", "y", "z", "x", "w", "b", "d", "a", "e", "e"];
        let text_of = |node: usize| Ok::<_, SpillError>(texts[node].to_string());
        let count = |place: &Placement| -> Vec<usize> {
            let mut stack = NameStack::new(place, 2);
            // Adds the names of the nodes from `from` to `to`.
            let add = |names: &mut Names, from: usize, to: usize, stack: &mut NameStack| {
                for (node, text) in texts.iter().enumerate().take(to).skip(from) {
                    names.add(text, node, stack).expect("adds");
                }
            };
            let mut outer = Names::default();
            let mut counts = Vec::new();
            add(&mut outer, 0, 4, &mut stack);
            let mut inner = Names::default();
            add(&mut inner, 4, 9, &mut stack);
            counts.push(inner.close(&mut stack, text_of).expect("closes"));
            add(&mut outer, 9, 12, &mut stack);
            counts.push(outer.close(&mut stack, text_of).expect("closes"));
            let mut after = Names::default();
            add(&mut after, 12, 14, &mut stack);
            counts.push(after.close(&mut stack, text_of).expect("closes"));
            assert_eq!(stack.len(), 0, "every run is taken off");
            counts
        };
        assert_eq!(count(&Placement::Measured), [4, 4, 1]);
        assert_eq!(count(&Placement::Spill(folder.clone())), [4, 4, 1]);
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }

    /// A run sorted in the spill folder, in blocks of two, finds its first
    /// repeat, whether it holds a name, and the places of the names it holds
    /// more than once, as one sorted in memory does.
    #[test]
    fn a_run_finds_its_first_repeat_its_names_and_their_places() {
        let folder = std::env::temp_dir().join(format!("trex-names-run-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder of its own");
        // Key k spells texts[k].
        let texts = ["p", "q", "r", "q", "s", "p", "q", "t"];
        let text_of = |key: usize| Ok::<_, SpillError>(texts[key].to_string());
        for place in [Placement::Measured, Placement::Spill(folder.clone())] {
            let mut stack = NameStack::new(&place, 2);
            for (key, text) in texts.iter().enumerate() {
                stack.push(text, key).expect("pushed");
            }
            let run = stack.take(0).expect("taken");
            assert_eq!(stack.len(), 0);
            assert_eq!(first_repeat(&run, text_of).expect("read"), Some(3), "the second q comes before the second p");
            let held = |text: &str| holds(&run, stack.hash(text), text, text_of).expect("read");
            assert!(held("s") && held("t") && !held("u"));
            let mut places: Vec<(usize, u64)> = Vec::new();
            number(&run, text_of, |key, place| places.push((key, place))).expect("read");
            places.sort_unstable();
            assert_eq!(places, [(0, 1), (1, 1), (3, 2), (5, 2), (6, 3)], "p and q numbered, r, s and t alone");
        }
        let left: Vec<_> = std::fs::read_dir(&folder).expect("the folder reads").collect();
        assert!(left.is_empty(), "every spill file goes with its store: {left:?}");
        std::fs::remove_dir(&folder).expect("the folder is empty");
    }
}
