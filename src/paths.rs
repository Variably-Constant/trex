//! The paths of a structured reading held as a tree of steps. Each node of a
//! JSON text, a table, an XML document or a YAML stream keeps the node its
//! path extends and its own step, so a node's path takes one step to hold at
//! any depth; a [`Path`] writes the steps out, root first, each after a
//! `/`, when it is read: a listing's line, a pattern's path field, a
//! binding's property.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::spill::{BLOCK, Placement, SpillError, Store, Writer};

/// One node's entry in the steps. `parent` is the node its path extends.
/// `start` and `len` give its label in the text. `number` is its number
/// among its siblings with the same label, or 0 for none, and is written
/// after the label as `[n]`. The layout is fixed, so the entries can be
/// written to a spill file.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub(crate) parent: u64,
    pub(crate) start: u64,
    pub(crate) len: u64,
    pub(crate) number: u64,
}

/// The start of the label of a node with no step of its own.
const NO_STEP: u64 = u64::MAX;

/// The steps of a reading's nodes, in the order they were added. The first
/// is the root, with no step, whose path is empty; a node with no step of
/// its own takes its parent's path unchanged. Steps added one at a time are
/// kept in memory. Steps that a cut counts first are written to stores,
/// which can spill.
#[derive(Debug)]
pub struct Steps {
    held: Held,
}

#[derive(Debug)]
enum Held {
    Growing { entries: Vec<Entry>, text: String },
    Stored { entries: Store<Entry>, text: Store<u8> },
}

impl Default for Steps {
    fn default() -> Self {
        let root = Entry { parent: Steps::ROOT as u64, start: NO_STEP, len: 0, number: 0 };
        Steps { held: Held::Growing { entries: vec![root], text: String::new() } }
    }
}

impl Steps {
    /// The root's index.
    pub const ROOT: usize = 0;

    /// Steps holding the root alone.
    #[must_use]
    pub fn new() -> Steps {
        Steps::default()
    }

    /// A node whose path is `parent`'s with `step` after it; its index.
    ///
    /// # Panics
    ///
    /// The steps were written to stores, as the XML reader's are.
    pub fn push(&mut self, parent: usize, step: &str) -> usize {
        let Held::Growing { entries, text } = &mut self.held else { panic!("steps written to stores take no more steps") };
        let start = text.len() as u64;
        text.push_str(step);
        entries.push(Entry { parent: parent as u64, start, len: step.len() as u64, number: 0 });
        entries.len() - 1
    }

    /// A node whose path is `parent`'s unchanged; its index.
    ///
    /// # Panics
    ///
    /// The steps were written to stores, as the XML reader's are.
    pub fn bare(&mut self, parent: usize) -> usize {
        let Held::Growing { entries, .. } = &mut self.held else { panic!("steps written to stores take no more steps") };
        entries.push(Entry { parent: parent as u64, start: NO_STEP, len: 0, number: 0 });
        entries.len() - 1
    }

    /// Every node's entry, the root first.
    fn entries(&self) -> &[Entry] {
        match &self.held {
            Held::Growing { entries, .. } => entries,
            Held::Stored { entries, .. } => entries,
        }
    }

    /// The labels' text.
    fn text(&self) -> &[u8] {
        match &self.held {
            Held::Growing { text, .. } => text.as_bytes(),
            Held::Stored { text, .. } => text,
        }
    }

    /// How many nodes the steps hold, the root among them.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries().len()
    }

    /// Whether the steps hold the root alone.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries().len() == 1
    }

    /// The path of the node `node` of `steps`.
    #[must_use]
    pub fn path(steps: &Arc<Steps>, node: usize) -> Path {
        Path { steps: Arc::clone(steps), node }
    }

    /// The path of the node `node`, borrowed from the steps.
    #[must_use]
    pub fn path_ref(&self, node: usize) -> PathRef<'_> {
        PathRef { steps: self, node }
    }

    /// The steps from `node` up to the root, the nearest first.
    fn up(&self, node: usize) -> Up<'_> {
        Up { entries: self.entries(), text: self.text(), at: node }
    }
}

/// The labels of a reading's steps, counted before the text of the labels
/// is written. The table keeps each label the first time it occurs, with
/// where it starts in the text, while the memory available has room. The
/// memory is read as each block of kept labels begins. Once it has no room,
/// the table keeps no more labels, and a label it does not keep takes its
/// own bytes in the text each time it occurs. The same table then writes the
/// text, so the text written is the text counted.
pub(crate) struct LabelTable {
    /// Each label kept, and where it starts in the text.
    starts: HashMap<String, u64>,
    /// The bytes of the text counted so far.
    bytes: u64,
    /// Whether the table keeps new labels.
    growing: bool,
    /// How the memory available is read.
    place: Placement,
}

impl LabelTable {
    /// An empty table that grows while the memory `place` reads has room.
    pub(crate) fn new(place: &Placement) -> LabelTable {
        LabelTable { starts: HashMap::new(), bytes: 0, growing: true, place: place.clone() }
    }

    /// Counts one occurrence of `label`. Its bytes go into the text unless
    /// the table keeps it already.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take.
    pub(crate) fn count(&mut self, label: &str) -> Result<(), SpillError> {
        if self.starts.contains_key(label) {
            return Ok(());
        }
        if self.growing && self.starts.len().is_multiple_of(BLOCK) {
            self.growing = self.place.holds((BLOCK * size_of::<(String, u64)>()) as u64)?;
        }
        if self.growing {
            self.starts.insert(label.to_string(), self.bytes);
        }
        self.bytes += label.len() as u64;
        Ok(())
    }

    /// The bytes of the text counted.
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Where `label` starts in the text `text` writes. A label the table
    /// keeps is written the first time it occurs, and any other label each
    /// time. The labels must come in the order they were counted.
    pub(crate) fn write(&self, label: &str, text: &mut Writer<u8>) -> u64 {
        let written = text.len() as u64;
        match self.starts.get(label) {
            Some(&start) if start < written => start,
            _ => {
                for &b in label.as_bytes() {
                    text.push(b);
                }
                written
            }
        }
    }
}

/// Writes a reading's steps into stores. The entries and the label text are
/// counted first, and each store is made at its count. The root's entry is
/// the first entry. A label the table keeps is written to the text once. Any
/// other label is written each time it occurs. A step's number can be
/// changed after it is written.
pub(crate) struct StepsWriter {
    entries: Writer<Entry>,
    text: Writer<u8>,
    /// The labels counted, which say where each kept label starts.
    labels: LabelTable,
}

impl StepsWriter {
    /// A writer of `nodes` entries after the root's, and of the text that
    /// `labels` counted. `place` decides whether each store is kept in memory
    /// or spilled.
    ///
    /// # Errors
    ///
    /// `TREX_SPILL` holds a value it does not take, or a spill file could not
    /// be made.
    pub(crate) fn new(nodes: usize, labels: LabelTable, place: &Placement) -> Result<StepsWriter, SpillError> {
        let mut entries = Writer::placed(nodes + 1, place)?;
        entries.push(Entry { parent: Steps::ROOT as u64, start: NO_STEP, len: 0, number: 0 });
        Ok(StepsWriter { entries, text: Writer::placed(labels.bytes() as usize, place)?, labels })
    }

    /// Adds a node whose path is `parent`'s with `label` after it, and
    /// returns its index. `number` is its number among its siblings with
    /// that label, or 0 for none. The labels must come in the order they
    /// were counted.
    pub(crate) fn push(&mut self, parent: usize, label: &str, number: u64) -> usize {
        let start = self.labels.write(label, &mut self.text);
        self.entries.push(Entry { parent: parent as u64, start, len: label.len() as u64, number })
    }

    /// Adds a node whose path is `parent`'s unchanged, and returns its index.
    pub(crate) fn bare(&mut self, parent: usize) -> usize {
        self.entries.push(Entry { parent: parent as u64, start: NO_STEP, len: 0, number: 0 })
    }

    /// Changes the number of the node at `index`.
    pub(crate) fn renumber(&mut self, index: usize, number: u64) {
        self.entries.update(index, |entry| entry.number = number);
    }

    /// The steps written.
    ///
    /// # Errors
    ///
    /// More or fewer entries or label bytes were written than counted.
    pub(crate) fn finish(self) -> Result<Steps, SpillError> {
        let entries = self.entries.finish()?;
        let text = self.text.finish()?;
        Ok(Steps { held: Held::Stored { entries, text } })
    }
}

/// The steps from a node up to the root, the nearest first.
struct Up<'a> {
    entries: &'a [Entry],
    text: &'a [u8],
    at: usize,
}

impl<'a> Iterator for Up<'a> {
    type Item = Step<'a>;

    fn next(&mut self) -> Option<Step<'a>> {
        while self.at != Steps::ROOT {
            let entry = self.entries[self.at];
            self.at = entry.parent as usize;
            if entry.start != NO_STEP {
                let label = &self.text[entry.start as usize..(entry.start + entry.len) as usize];
                return Some(Step { label, number: entry.number });
            }
        }
        None
    }
}

/// One step of a path. `label` is the bytes of its UTF-8 text. `number` is
/// the step's number among its siblings with the same label, or 0 for none,
/// and is written after the label as `[n]`.
#[derive(Clone, Copy)]
struct Step<'a> {
    label: &'a [u8],
    number: u64,
}

impl Step<'_> {
    /// How many bytes the step takes when written out.
    fn len(&self) -> usize {
        let mut digits = [0u8; 20];
        self.label.len() + if self.number > 0 { decimal(self.number, &mut digits).len() + 2 } else { 0 }
    }

    /// Writes the step into `out`, which is as long as the step.
    fn write(&self, out: &mut [u8]) {
        out[..self.label.len()].copy_from_slice(self.label);
        if self.number > 0 {
            let mut digits = [0u8; 20];
            let digits = decimal(self.number, &mut digits);
            let at = self.label.len();
            out[at] = b'[';
            out[at + 1..at + 1 + digits.len()].copy_from_slice(digits);
            out[at + 1 + digits.len()] = b']';
        }
    }

    /// `rest` with the step taken off its end, or `None` where `rest` does
    /// not end with the step.
    fn strip_from<'r>(&self, rest: &'r str) -> Option<&'r str> {
        let mut bytes = rest.as_bytes();
        if self.number > 0 {
            let mut digits = [0u8; 20];
            bytes = bytes.strip_suffix(b"]")?.strip_suffix(decimal(self.number, &mut digits))?.strip_suffix(b"[")?;
        }
        let before = bytes.strip_suffix(self.label)?;
        rest.get(..before.len())
    }
}

impl PartialEq for Step<'_> {
    /// Two steps are equal when they are written the same.
    fn eq(&self, other: &Step<'_>) -> bool {
        if self.number == other.number {
            return self.label == other.label;
        }
        let len = self.len();
        if len != other.len() {
            return false;
        }
        let (mut mine, mut theirs) = (vec![0u8; len], vec![0u8; len]);
        self.write(&mut mine);
        other.write(&mut theirs);
        mine == theirs
    }
}

/// The decimal digits of `n`, written into the end of `buf`.
fn decimal(mut n: u64, buf: &mut [u8; 20]) -> &[u8] {
    let mut at = buf.len();
    loop {
        at -= 1;
        buf[at] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            return &buf[at..];
        }
    }
}

/// A node's path, held as the node and the steps it is in, and written out
/// when read: `/` and each step from the root down, the root's path empty.
#[derive(Clone)]
pub struct Path {
    steps: Arc<Steps>,
    node: usize,
}

impl Path {
    /// The path, borrowed from its steps.
    #[must_use]
    pub fn borrowed(&self) -> PathRef<'_> {
        self.steps.path_ref(self.node)
    }

    /// The path written out, as [`PathRef::text`] writes it.
    #[must_use]
    pub fn text(&self) -> String {
        self.borrowed().text()
    }

    /// Whether the path is empty, as a JSON text's root's is.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.borrowed().is_empty()
    }
}

/// A node's path, borrowed from the steps it is in. A fold of a structured
/// reading gives its path this way. It is written out when it is read, as a
/// [`Path`] is.
#[derive(Clone, Copy)]
pub struct PathRef<'a> {
    steps: &'a Steps,
    node: usize,
}

impl PathRef<'_> {
    /// The path written out, into one allocation of its exact length filled
    /// from its last step back.
    #[must_use]
    pub fn text(&self) -> String {
        let len = self.steps.up(self.node).map(|step| step.len() + 1).sum();
        let mut out = vec![0u8; len];
        let mut end = len;
        for step in self.steps.up(self.node) {
            step.write(&mut out[end - step.len()..end]);
            end -= step.len() + 1;
            out[end] = b'/';
        }
        String::from_utf8(out).expect("steps of UTF-8 text joined at a slash are UTF-8")
    }

    /// Whether the path is empty, as a JSON text's root's is.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.steps.up(self.node).next().is_none()
    }
}

impl From<&str> for Path {
    /// A path written as `text`, a step for each part after a `/`.
    fn from(text: &str) -> Path {
        let mut steps = Steps::new();
        let mut at = Steps::ROOT;
        if let Some(rest) = text.strip_prefix('/') {
            for part in rest.split('/') {
                at = steps.push(at, part);
            }
        }
        Path { steps: Arc::new(steps), node: at }
    }
}

impl fmt::Display for PathRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

impl fmt::Debug for PathRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.text(), f)
    }
}

impl PartialEq for PathRef<'_> {
    /// Two paths are equal when their steps are, compared from the last.
    fn eq(&self, other: &PathRef<'_>) -> bool {
        self.steps.up(self.node).eq(other.steps.up(other.node))
    }
}

impl Eq for PathRef<'_> {}

impl PartialEq<str> for PathRef<'_> {
    /// The path is `other` written out: `other` ends with each step after a
    /// `/`, the last step first, and nothing is left before the first.
    fn eq(&self, other: &str) -> bool {
        let mut rest = other;
        for step in self.steps.up(self.node) {
            match step.strip_from(rest).and_then(|before| before.strip_suffix('/')) {
                Some(before) => rest = before,
                None => return false,
            }
        }
        rest.is_empty()
    }
}

impl PartialEq<&str> for PathRef<'_> {
    fn eq(&self, other: &&str) -> bool {
        *self == **other
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.borrowed(), f)
    }
}

impl fmt::Debug for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.borrowed(), f)
    }
}

impl PartialEq for Path {
    /// Two paths are equal when their steps are, compared from the last.
    fn eq(&self, other: &Path) -> bool {
        self.borrowed() == other.borrowed()
    }
}

impl Eq for Path {}

impl PartialEq<str> for Path {
    /// The path is `other` written out.
    fn eq(&self, other: &str) -> bool {
        self.borrowed() == *other
    }
}

impl PartialEq<&str> for Path {
    fn eq(&self, other: &&str) -> bool {
        *self == **other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_its_steps_written_out_root_first() {
        let mut steps = Steps::new();
        let catalog = steps.push(Steps::ROOT, "catalog");
        let book = steps.push(catalog, "book[2]");
        let id = steps.push(book, "@id");
        let inside = steps.bare(book);
        let empty = steps.push(catalog, "");
        let steps = Arc::new(steps);
        assert_eq!(Steps::path(&steps, id).text(), "/catalog/book[2]/@id");
        assert_eq!(Steps::path(&steps, inside), Steps::path(&steps, book));
        assert_eq!(Steps::path(&steps, empty), "/catalog/");
        assert!(Steps::path(&steps, Steps::ROOT).is_empty() && Steps::path(&steps, Steps::ROOT).text().is_empty());
        assert_eq!(Path::from("/catalog/book[2]/@id"), Steps::path(&steps, id));
        assert!(Steps::path(&steps, id) != "catalog/book[2]/@id" && Steps::path(&steps, id) != "/book[2]/@id" && Steps::path(&steps, book) != "/catalog/book[2]/@id");
        let (long, short) = (Path::from("/a/b"), Path::from("/a"));
        assert!(Steps::path(&steps, id) != Steps::path(&steps, book) && long != short);
        assert_eq!(format!("{:?}", Path::from("/a/b")), "\"/a/b\"");
        assert_eq!((steps.len(), Path::from("").is_empty()), (6, true));
        // A borrowed path reads as the path it borrows.
        let borrowed = steps.path_ref(id);
        assert_eq!(borrowed.text(), "/catalog/book[2]/@id");
        assert!(borrowed == "/catalog/book[2]/@id" && borrowed == Steps::path(&steps, id).borrowed() && borrowed != steps.path_ref(book));
        assert!(steps.path_ref(Steps::ROOT).is_empty() && format!("{borrowed} {borrowed:?}") == "/catalog/book[2]/@id \"/catalog/book[2]/@id\"");
        // Each level of a deep chain holds its own step alone: a hundred
        // thousand levels hold a hundred thousand steps.
        let mut deep = Steps::new();
        let mut at = Steps::ROOT;
        for _ in 0..100_000 {
            at = deep.push(at, "a");
        }
        assert_eq!(Steps::path(&Arc::new(deep), at).text().len(), 200_000);
    }

    #[test]
    fn steps_written_to_stores_read_as_steps_pushed_one_at_a_time() {
        let folder = std::env::temp_dir();
        for place in [Placement::Measured, Placement::Spill(folder)] {
            // "book" twice, numbered 1 and then 2, and "title" numbered and
            // then blanked, as a lone sibling is.
            let labels = ["catalog", "book", "book", "@id", "title"];
            let mut table = LabelTable::new(&place);
            for label in labels {
                table.count(label).expect("counted");
            }
            if matches!(place, Placement::Spill(_)) {
                // A table with no room keeps no label, so "book" takes its
                // bytes twice.
                assert_eq!(table.bytes(), "catalogbookbook@idtitle".len() as u64);
            }
            let mut writer = StepsWriter::new(labels.len(), table, &place).expect("a writer");
            let catalog = writer.push(Steps::ROOT, "catalog", 0);
            let first = writer.push(catalog, "book", 1);
            let second = writer.push(catalog, "book", 2);
            let id = writer.push(second, "@id", 0);
            let title = writer.push(first, "title", 1);
            writer.renumber(title, 0);
            let stored = Arc::new(writer.finish().expect("the steps"));
            let mut pushed = Steps::new();
            let p_catalog = pushed.push(Steps::ROOT, "catalog");
            let p_first = pushed.push(p_catalog, "book[1]");
            let p_second = pushed.push(p_catalog, "book[2]");
            let p_id = pushed.push(p_second, "@id");
            let p_title = pushed.push(p_first, "title");
            let pushed = Arc::new(pushed);
            for (s, p) in [(first, p_first), (id, p_id), (title, p_title)] {
                assert_eq!(Steps::path(&stored, s).text(), Steps::path(&pushed, p).text());
                assert_eq!(Steps::path(&stored, s), Steps::path(&pushed, p));
            }
            assert_eq!(Steps::path(&stored, id), "/catalog/book[2]/@id");
            assert!(Steps::path(&stored, title) == "/catalog/book[1]/title" && Steps::path(&stored, title) != "/catalog/book[1]/title[1]");
        }
    }
}
