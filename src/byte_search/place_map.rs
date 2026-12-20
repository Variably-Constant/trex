//! Where a print can start in a buffer, as a search elsewhere found it.
//!
//! The device answers with one bit for each [`PlaceMap::BLOCK_BYTES`] of a buffer,
//! set where a place starts in those bytes, so an answer is the same size however
//! many places there are. A search asks it for places as it would ask a
//! [`Scout`](super::Scout), and reads the bytes of a set block as they come.
//!
//! The last bytes of a buffer have no answer, since a place there reads past what
//! the device read, so every position in them counts as a place.

/// One bit for each block of a buffer, set where a print can start in it.
#[derive(Clone, Debug)]
pub struct PlaceMap {
    words: Vec<u32>,
    /// How many bytes from the buffer's start the bits answer for.
    answered: usize,
    /// How many blocks are set, where the map's maker counted them as it set
    /// them.
    set: Option<usize>,
}

/// Two maps are one where their bits and what they answer for are, whether or
/// not a maker counted the blocks set.
impl PartialEq for PlaceMap {
    fn eq(&self, other: &PlaceMap) -> bool {
        self.words == other.words && self.answered == other.answered
    }
}

impl Eq for PlaceMap {}

impl PlaceMap {
    /// How many bytes one bit covers.
    pub const BLOCK_BYTES: usize = 64;
    /// How many bytes one word covers.
    pub const SLOT_BYTES: usize = Self::BLOCK_BYTES * 32;

    /// The map `words` gives, answering for the first `answered` bytes.
    #[must_use]
    pub fn new(words: Vec<u32>, answered: usize) -> PlaceMap {
        PlaceMap { words, answered, set: None }
    }

    /// [`Self::new`] for a maker that counted the `set` blocks it set, which
    /// [`Self::share_set`] then reads with no count of its own.
    #[must_use]
    pub(crate) fn counted(words: Vec<u32>, answered: usize, set: usize) -> PlaceMap {
        PlaceMap { words, answered, set: Some(set) }
    }

    /// The map's words, one a slot of [`Self::SLOT_BYTES`].
    pub(crate) fn slots(&self) -> &[u32] {
        &self.words
    }

    /// How many bytes from the buffer's start the bits answer for.
    pub(crate) fn answered(&self) -> usize {
        self.answered
    }

    /// The first place at or after `at` in a buffer of `len` bytes: `at` itself
    /// inside a set block, the start of the next one past it, and any position
    /// past what the bits answer for.
    #[must_use]
    pub fn next(&self, at: usize, len: usize) -> Option<usize> {
        if at >= self.answered {
            return (at < len).then_some(at);
        }
        let mut slot = at / Self::SLOT_BYTES;
        let mut word = self.words[slot] & (u32::MAX << (at / Self::BLOCK_BYTES % 32));
        loop {
            if word != 0 {
                let place = slot * Self::SLOT_BYTES + word.trailing_zeros() as usize * Self::BLOCK_BYTES;
                if place >= self.answered {
                    return (self.answered < len).then_some(self.answered);
                }
                return Some(place.max(at));
            }
            slot += 1;
            match self.words.get(slot) {
                Some(next) => word = *next,
                None => return (self.answered < len).then_some(self.answered),
            }
        }
    }

    /// Whether a place can start in `from..to` of a buffer of `len` bytes, past
    /// what the bits answer for counting as one.
    #[must_use]
    pub fn any_in(&self, from: usize, to: usize, len: usize) -> bool {
        self.next(from, len).is_some_and(|place| place < to)
    }

    /// The share of blocks that contain a place, which says whether the map narrows
    /// a search at all: by the count the map's maker kept, and else counted here.
    #[must_use]
    pub fn share_set(&self) -> f64 {
        let set = match self.set {
            Some(set) => set as u64,
            None => self.words.iter().map(|word| u64::from(word.count_ones())).sum(),
        };
        set as f64 / (self.words.len().max(1) * 32) as f64
    }

    /// The same bits with no count kept, so its share is counted on asking.
    #[cfg(test)]
    pub(crate) fn uncounted(&self) -> PlaceMap {
        PlaceMap::new(self.words.clone(), self.answered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map of where `byte` is in `text`, as the device's bitmap would be.
    fn map_of(text: &[u8], byte: u8, answered: usize) -> PlaceMap {
        let mut words = vec![0u32; text.len().div_ceil(PlaceMap::SLOT_BYTES)];
        for at in (0..answered).filter(|&at| text[at] == byte) {
            words[at / PlaceMap::SLOT_BYTES] |= 1 << (at / PlaceMap::BLOCK_BYTES % 32);
        }
        PlaceMap::new(words, answered)
    }

    /// Walking a map from any position passes over no place a scan would find.
    #[test]
    fn a_walk_of_the_map_passes_over_no_place() {
        let text: Vec<u8> = (0..9_000u32).map(|k| if k.wrapping_mul(2_654_435_761) >> 26 == 0 { b'x' } else { b'.' }).collect();
        for answered in [text.len() - 8, text.len() / 2, 0] {
            let map = map_of(&text, b'x', answered);
            for start in (0..text.len()).step_by(37) {
                let scanned = (start..text.len()).find(|&at| text[at] == b'x');
                let mut at = start;
                let mut found = None;
                while let Some(place) = map.next(at, text.len()) {
                    if text[place] == b'x' {
                        found = Some(place);
                        break;
                    }
                    at = place + 1;
                }
                assert_eq!(found, scanned, "from {start} with {answered} answered");
            }
        }
    }

    /// Past the last place only the bytes the bits leave out are left.
    #[test]
    fn the_bytes_with_no_answer_are_all_places() {
        let map = PlaceMap::new(vec![0u32; 1], 100);
        assert_eq!(map.next(0, 104), Some(100));
        assert_eq!(map.next(102, 104), Some(102));
        assert_eq!(map.next(104, 104), None);
        assert_eq!(PlaceMap::new(vec![0u32; 1], 104).next(0, 104), None);
    }

    /// A map whose maker kept its count of blocks set gives the share a count
    /// of its bits gives, and equals the map of the same bits with none kept.
    #[test]
    fn a_kept_count_gives_the_share_a_count_of_the_bits_gives() {
        let words = vec![u32::MAX, 0, 0x0000_00F0, u32::MAX];
        let set: usize = words.iter().map(|word| word.count_ones() as usize).sum();
        let counted = PlaceMap::counted(words.clone(), 4 * PlaceMap::SLOT_BYTES, set);
        assert!((counted.share_set() - counted.uncounted().share_set()).abs() < 1e-12);
        assert_eq!(counted, PlaceMap::new(words, 4 * PlaceMap::SLOT_BYTES));
    }

    /// A bit in a block past what the map answers for has no place of its own.
    #[test]
    fn a_share_counts_the_blocks_set() {
        assert!((PlaceMap::new(vec![0x0000_FFFF, 0], 4096).share_set() - 0.25).abs() < 1e-9);
        assert!(PlaceMap::new(Vec::new(), 0).share_set().abs() < 1e-9);
    }
}
