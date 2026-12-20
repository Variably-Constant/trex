//! Which trigrams each slot of a buffer has, one bit for each, taken before any
//! search for a pattern begins.
//!
//! A sketch gives each [`PlaceMap::SLOT_BYTES`] slot of a buffer
//! [`GramSketch::SLOT_BITS`] bits, and sets, for every three bytes that start in
//! the slot, the bit a hash of them names, each byte folded to ASCII lower case
//! first. It holds for every pattern, so it is made once for a buffer, and a search
//! asks it which slots a literal every match of the pattern contains can start in: a
//! slot where it and the slot after it set the bit of each of the literal's
//! trigrams, since a literal no longer than a slot reaches one slot past its own at
//! most. Another trigram can set the same bit, so a slot the sketch leaves in can
//! have no match; a slot a match starts in is never left out.
//!
//! The bits are kept a bit at a time across the slots, a row of one bit a slot
//! for each of the [`GramSketch::SLOT_BITS`] bits, cut into parts of
//! [`GramSketch::PART_SLOTS`] slots: a search reads only the rows of the bits its
//! literal sets, 64 slots a word, and the part a core sketches stays in its cache.

use super::PlaceMap;

/// Each byte folded to ASCII lower case, as the sketch takes it.
const FOLDED: [u8; 256] = {
    let mut folded = [0u8; 256];
    let mut byte = 0;
    while byte < 256 {
        folded[byte] = (byte as u8).to_ascii_lowercase();
        byte += 1;
    }
    folded
};

/// The bit a slot sets for the three folded bytes in the low three bytes of
/// `gram`.
#[inline]
fn bit_of(gram: u32) -> usize {
    (gram.wrapping_mul(0x9E37_79B1) >> (32 - GramSketch::SLOT_BITS.trailing_zeros())) as usize
}

/// The three bytes of `three`, folded, as [`bit_of`] takes them.
#[inline]
fn gram_of(three: &[u8]) -> u32 {
    u32::from(FOLDED[usize::from(three[0])]) << 16 | u32::from(FOLDED[usize::from(three[1])]) << 8 | u32::from(FOLDED[usize::from(three[2])])
}

/// One bit for each hash of three folded bytes, in each slot of a buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GramSketch {
    /// Part after part, each part's rows bit after bit, each row
    /// [`GramSketch::ROW_WORDS`] words of one bit a slot.
    words: Vec<u64>,
    /// The length of the buffer the sketch was made of.
    len: usize,
}

impl GramSketch {
    /// How many bits each slot has.
    pub const SLOT_BITS: usize = 2048;
    /// How many slots a part has.
    pub const PART_SLOTS: usize = 512;
    /// How many words a part's row of one bit a slot takes.
    pub const ROW_WORDS: usize = Self::PART_SLOTS / 64;
    /// How many words a part takes.
    pub const PART_WORDS: usize = Self::SLOT_BITS * Self::ROW_WORDS;
    /// How many bytes [`Self::fill_until`] reads between two askings of whether to
    /// stop.
    pub const STRETCH: usize = 64 * 1024;

    /// How many words the sketch of a buffer of `len` bytes takes.
    #[must_use]
    pub fn words_for(len: usize) -> usize {
        len.div_ceil(PlaceMap::SLOT_BYTES).div_ceil(Self::PART_SLOTS) * Self::PART_WORDS
    }

    /// Set in `words`, which contain part `first` and the parts after it, the bit of
    /// each trigram of `bytes` that starts in one of those parts' slots.
    pub fn fill(bytes: &[u8], first: usize, words: &mut [u64]) {
        let filled = Self::fill_until(bytes, first, words, || false);
        debug_assert!(filled, "a fill that is never stopped fills every part");
    }

    /// [`Self::fill`], asking `stop` before each [`Self::STRETCH`] bytes and
    /// leaving the rest unset where it answers true. Answers whether every part was
    /// filled.
    pub fn fill_until(bytes: &[u8], first: usize, words: &mut [u64], stop: impl Fn() -> bool) -> bool {
        let part_bytes = Self::PART_SLOTS * PlaceMap::SLOT_BYTES;
        for (k, part) in words.chunks_mut(Self::PART_WORDS).enumerate() {
            let from = (first + k) * part_bytes;
            let to = (from + part_bytes).min(bytes.len().saturating_sub(2));
            if from >= to {
                return true;
            }
            let mut gram = u32::from(FOLDED[usize::from(bytes[from])]) << 8 | u32::from(FOLDED[usize::from(bytes[from + 1])]);
            let mut stretch = from;
            while stretch < to {
                if stop() {
                    return false;
                }
                let end = (stretch + Self::STRETCH).min(to);
                for at in stretch..end {
                    gram = (gram << 8 | u32::from(FOLDED[usize::from(bytes[at + 2])])) & 0x00FF_FFFF;
                    let slot = (at - from) / PlaceMap::SLOT_BYTES;
                    part[bit_of(gram) * Self::ROW_WORDS + slot / 64] |= 1 << (slot % 64);
                }
                stretch = end;
            }
        }
        true
    }

    /// The sketch `words` make of a buffer of `len` bytes, as [`Self::fill`] set
    /// them.
    ///
    /// # Panics
    ///
    /// Where `words` is not [`Self::words_for`] `len` words long.
    #[must_use]
    pub fn from_words(words: Vec<u64>, len: usize) -> GramSketch {
        assert_eq!(words.len(), Self::words_for(len), "a sketch takes a part's words for each part of its buffer");
        GramSketch { words, len }
    }

    /// The sketch of `bytes`, made on this thread.
    #[must_use]
    pub fn of(bytes: &[u8]) -> GramSketch {
        let mut words = vec![0; Self::words_for(bytes.len())];
        Self::fill(bytes, 0, &mut words);
        GramSketch { words, len: bytes.len() }
    }

    /// How many bytes the sketch takes in memory.
    #[must_use]
    pub fn size(&self) -> usize {
        self.words.len() * 8
    }

    /// The slots a line runs across with two others or more, one bit a slot in
    /// rows cut into parts as the sketch's are, by `feeds`, how many line feeds
    /// each slot of the buffer has, its last slot too. A slot before the last
    /// with no line feed is inside a line, which runs from the slot before it to
    /// the first slot after it that has one, or to the last slot. Empty where no
    /// line runs across three slots, as in most text.
    #[must_use]
    pub fn lines_across(feeds: &[u32]) -> Vec<u64> {
        let last = feeds.len().saturating_sub(1);
        let mut across = Vec::new();
        let mut slot = 0;
        while slot < last {
            if feeds[slot] > 0 {
                slot += 1;
                continue;
            }
            let first = slot.saturating_sub(1);
            while slot < last && feeds[slot] == 0 {
                slot += 1;
            }
            // The line ends in `slot`: the first slot after the run with a line
            // feed, or the last.
            if slot - first >= 2 {
                if across.is_empty() {
                    across = vec![0u64; feeds.len().div_ceil(Self::PART_SLOTS) * Self::ROW_WORDS];
                }
                for covered in first..=slot {
                    across[covered / 64] |= 1 << (covered % 64);
                }
            }
        }
        across
    }

    /// The slots `literal` can start in, as a map of the buffer with every block of
    /// those slots set: each slot where it and the one after it set the bit of each
    /// trigram of the literal's first slot of bytes. `None` for a literal under
    /// three bytes, which has no trigram, and where more than `most` of the slots
    /// can contain it, at which the reading of the rows stops.
    #[must_use]
    pub fn places_of(&self, literal: &[u8], most: f64) -> Option<PlaceMap> {
        self.places_of_any(&[literal], most)
    }

    /// The slots one of `literals` can start in, as [`Self::places_of`] gives
    /// them for one: a slot is left in where any of them can start in it. `None`
    /// where there is no literal, one is under three bytes, or more than `most`
    /// of the slots can contain one.
    #[must_use]
    pub fn places_of_any(&self, literals: &[&[u8]], most: f64) -> Option<PlaceMap> {
        let mut wanted: Vec<Vec<usize>> = Vec::with_capacity(literals.len());
        for literal in literals {
            let literal = &literal[..literal.len().min(PlaceMap::SLOT_BYTES)];
            if literal.len() < 3 {
                return None;
            }
            let mut bits: Vec<usize> = literal.windows(3).map(|three| bit_of(gram_of(three))).collect();
            bits.sort_unstable();
            bits.dedup();
            wanted.push(bits);
        }
        if wanted.is_empty() {
            return None;
        }
        let slots = self.len.div_ceil(PlaceMap::SLOT_BYTES);
        let parts = self.words.len() / Self::PART_WORDS;
        let allowed = (slots as f64 * most) as usize;
        let row = |part: usize, bit: usize| &self.words[part * Self::PART_WORDS + bit * Self::ROW_WORDS..][..Self::ROW_WORDS];
        let mut map = Vec::with_capacity(slots);
        let mut held = 0;
        for part in 0..parts {
            let mut can = [0u64; Self::ROW_WORDS];
            for bits in &wanted {
                let mut this = [u64::MAX; Self::ROW_WORDS];
                for &bit in bits {
                    let here = row(part, bit);
                    let after = if part + 1 < parts { row(part + 1, bit)[0] & 1 } else { 0 };
                    for at in 0..Self::ROW_WORDS {
                        // Each slot's bit beside the bit of the slot after it.
                        let carry = if at + 1 < Self::ROW_WORDS { here[at + 1] & 1 } else { after };
                        this[at] &= here[at] | (here[at] >> 1 | carry << 63);
                    }
                }
                for at in 0..Self::ROW_WORDS {
                    can[at] |= this[at];
                }
            }
            let first = part * Self::PART_SLOTS;
            for slot in 0..(slots - first).min(Self::PART_SLOTS) {
                if can[slot / 64] >> (slot % 64) & 1 == 1 {
                    held += 1;
                    map.push(u32::MAX);
                } else {
                    map.push(0);
                }
            }
            if held > allowed {
                return None;
            }
        }
        // Each slot left in sets all of its blocks, so the slots counted give
        // the blocks set.
        Some(PlaceMap::counted(map, self.len, held * 32))
    }

    /// The slots a match can start in by `clauses`, the literal texts every
    /// match has, met with `within`, a map of the same buffer slot for slot: a
    /// clause leaves a slot in where it and the slot after it set the bit of
    /// each trigram of one of its literals, as [`Self::places_of_any`] reads
    /// them, and a block is kept where every clause leaves its slot in and
    /// `within` keeps the block. So a line that ends in the slot it starts in or
    /// the next is left in, at the slot it starts in, by every clause it has a
    /// literal of. `across`, as [`Self::lines_across`] gives it, marks the slots
    /// of the lines that run further, whose literals can be slots apart, and
    /// every clause leaves those in, so a `within` that keeps a line by the slot
    /// it starts in, as a token reading does, loses no line. A part where
    /// `within` keeps no block is not read, and a clause with a literal under
    /// three bytes, which has no trigram, leaves every slot in. `None` where no
    /// clause gives a place and `within` is none, or where more than `most` of
    /// the blocks are kept, which the reading stops at.
    #[must_use]
    pub fn places_within(&self, clauses: &[Vec<&[u8]>], within: Option<&PlaceMap>, across: &[u64], most: f64) -> Option<PlaceMap> {
        // Each clause's literals as the sorted bits of their first slot's
        // trigrams.
        let mut wanted: Vec<Vec<Vec<usize>>> = Vec::with_capacity(clauses.len());
        'clauses: for clause in clauses {
            let mut literals = Vec::with_capacity(clause.len());
            for literal in clause {
                let literal = &literal[..literal.len().min(PlaceMap::SLOT_BYTES)];
                if literal.len() < 3 {
                    continue 'clauses;
                }
                let mut bits: Vec<usize> = literal.windows(3).map(|three| bit_of(gram_of(three))).collect();
                bits.sort_unstable();
                bits.dedup();
                literals.push(bits);
            }
            if !literals.is_empty() {
                wanted.push(literals);
            }
        }
        if wanted.is_empty() && within.is_none() {
            return None;
        }
        let slots = self.len.div_ceil(PlaceMap::SLOT_BYTES);
        let parts = self.words.len() / Self::PART_WORDS;
        let allowed = ((slots * 32) as f64 * most) as usize;
        let row = |part: usize, bit: usize| &self.words[part * Self::PART_WORDS + bit * Self::ROW_WORDS..][..Self::ROW_WORDS];
        let within_words = within.map(PlaceMap::slots);
        let mut words = Vec::with_capacity(slots);
        let mut held = 0usize;
        for part in 0..parts {
            let first = part * Self::PART_SLOTS;
            let here = (slots - first).min(Self::PART_SLOTS);
            // The words `within` has for this part's slots; a slot past them
            // keeps every block, as every position past what a map answers for
            // is a place.
            let part_kept = within_words.map(|kept| &kept[first.min(kept.len())..(first + here).min(kept.len())]);
            if part_kept.is_some_and(|kept| kept.len() == here && kept.iter().all(|&word| word == 0)) {
                words.resize(words.len() + here, 0);
                continue;
            }
            // One bit a slot, left set where every clause can start a match.
            let mut every = [u64::MAX; Self::ROW_WORDS];
            for literals in &wanted {
                let mut can = [0u64; Self::ROW_WORDS];
                for bits in literals {
                    let mut this = [u64::MAX; Self::ROW_WORDS];
                    for &bit in bits {
                        let at_part = row(part, bit);
                        let after = if part + 1 < parts { row(part + 1, bit)[0] & 1 } else { 0 };
                        for at in 0..Self::ROW_WORDS {
                            // Each slot's bit beside the bit of the slot after it.
                            let carry = if at + 1 < Self::ROW_WORDS { at_part[at + 1] & 1 } else { after };
                            this[at] &= at_part[at] | (at_part[at] >> 1 | carry << 63);
                        }
                    }
                    for at in 0..Self::ROW_WORDS {
                        can[at] |= this[at];
                    }
                }
                for at in 0..Self::ROW_WORDS {
                    every[at] &= can[at];
                }
            }
            if let Some(lines) = across.get(part * Self::ROW_WORDS..(part + 1) * Self::ROW_WORDS) {
                for (at, line) in every.iter_mut().zip(lines) {
                    *at |= line;
                }
            }
            for slot in 0..here {
                // Every block of the slot where every clause can start there, else none.
                let text = 0u32.wrapping_sub((every[slot / 64] >> (slot % 64) & 1) as u32);
                let word = match part_kept {
                    Some(kept) if slot < kept.len() => text & kept[slot],
                    Some(_) | None => text,
                };
                held += word.count_ones() as usize;
                words.push(word);
            }
            if held > allowed {
                return None;
            }
        }
        let answered = match within {
            Some(places) => self.len.min(places.answered()),
            None => self.len,
        };
        let answered = answered.min(words.len() * PlaceMap::SLOT_BYTES);
        Some(PlaceMap::counted(words, answered, held))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text of words from a small alphabet, so trigrams repeat across slots.
    fn text(len: usize, seed: u32) -> Vec<u8> {
        let mut state = seed;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                match state >> 27 {
                    0..=3 => b' ',
                    4 => b'\n',
                    value => b"etaoinshrdlucmfwyp"[value as usize % 18],
                }
            })
            .collect()
    }

    /// A literal planted on either side of slot edges and of parts' edges, in upper
    /// case and as written, is never left out of the slot each occurrence starts in.
    #[test]
    fn no_slot_in_which_a_literal_starts_is_left_out() {
        let literals: [&[u8]; 4] = [b"zqx", b"zebra", b"Quixotic", b"jabberwocky over the edge"];
        let part_bytes = GramSketch::PART_SLOTS * PlaceMap::SLOT_BYTES;
        for literal in literals {
            let mut bytes = text(3 * part_bytes + 50_000, 11);
            let mut edges: Vec<usize> = (PlaceMap::SLOT_BYTES..bytes.len() - 64)
                .step_by(PlaceMap::SLOT_BYTES * 3)
                .chain([part_bytes, 2 * part_bytes, 3 * part_bytes])
                .collect();
            edges.sort_unstable();
            edges.dedup();
            for &edge in &edges {
                for (k, at) in [edge - literal.len() + 1, edge - 1, edge, edge + 5].into_iter().enumerate() {
                    let planted = if k % 2 == 0 { literal.to_ascii_uppercase() } else { literal.to_vec() };
                    bytes[at..at + planted.len()].copy_from_slice(&planted);
                }
            }
            let map = GramSketch::of(&bytes).places_of(literal, 1.0).expect("a literal of three bytes or more has places");
            let folded_text = bytes.to_ascii_lowercase();
            let folded = literal.to_ascii_lowercase();
            let mut found = 0;
            for start in 0..=folded_text.len() - folded.len() {
                if folded_text[start..].starts_with(&folded) {
                    found += 1;
                    assert!(map.any_in(start, start + 1, bytes.len()), "{} at {start}", String::from_utf8_lossy(literal));
                }
            }
            // The plant past each edge is the last there and outlives the others.
            assert!(found >= edges.len(), "{} was planted past {} edges", String::from_utf8_lossy(literal), edges.len());
        }
    }

    /// Two literals asked together leave in every slot either starts in, and a
    /// literal under three bytes among them leaves no cut at all.
    #[test]
    fn either_of_two_literals_is_never_left_out() {
        let mut bytes = text(200_000, 5);
        let plants: [(&[u8], usize); 4] = [(b"Bulkington", 10_000), (b"tashtego", 70_000), (b"BULKINGTON", 131_070), (b"Tashtego", 190_000)];
        for (word, at) in plants {
            bytes[at..at + word.len()].copy_from_slice(word);
        }
        let sketch = GramSketch::of(&bytes);
        let map = sketch.places_of_any(&[b"bulkington", b"tashtego"], 1.0).expect("both literals have trigrams");
        for (_word, at) in plants {
            assert!(map.any_in(at, at + 1, bytes.len()), "the plant at {at}");
        }
        assert!(map.share_set() < 0.5, "{}", map.share_set());
        assert!((map.share_set() - map.uncounted().share_set()).abs() < 1e-12, "the kept count is the count of the map's bits");
        assert_eq!(sketch.places_of_any(&[b"bulkington", b"ta"], 1.0), None);
        assert_eq!(sketch.places_of_any(&[], 1.0), None);
    }

    /// A sketch made a few parts at a time, as the cores make one, is the sketch
    /// made of the whole buffer at once.
    #[test]
    fn a_sketch_made_in_parts_is_the_sketch_made_whole() {
        let bytes = text(5 * GramSketch::PART_SLOTS * PlaceMap::SLOT_BYTES + 3001, 3);
        let mut words = vec![0; GramSketch::words_for(bytes.len())];
        for (k, chunk) in words.chunks_mut(GramSketch::PART_WORDS * 2).enumerate() {
            GramSketch::fill(&bytes, k * 2, chunk);
        }
        assert_eq!(GramSketch::from_words(words, bytes.len()), GramSketch::of(&bytes));
        let mut stopped = vec![0; GramSketch::words_for(bytes.len())];
        let asked = std::cell::Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() > 3
        };
        assert!(!GramSketch::fill_until(&bytes, 0, &mut stopped, stop), "a fill told to stop says so");
    }

    /// Clauses met with a map of the same buffer keep the blocks every clause's
    /// own places and the map keep, a part the map keeps nothing of giving no
    /// place; a clause with a literal under three bytes leaves every slot in,
    /// more blocks kept than a search allows give no places, and with no clause
    /// and no map there are none to give.
    #[test]
    fn clauses_met_with_a_map_keep_the_blocks_every_one_keeps() {
        let mut bytes = text(3 * GramSketch::PART_SLOTS * PlaceMap::SLOT_BYTES + 7_000, 9);
        let plants: [(&[u8], usize); 4] = [(b"Bulkington", 10_000), (b"tashtego", 1_200_000), (b"bulkington tashtego", 2_100_000), (b"Tashtego", 3_000_000)];
        for (word, at) in plants {
            bytes[at..at + word.len()].copy_from_slice(word);
        }
        let sketch = GramSketch::of(&bytes);
        let slots = bytes.len().div_ceil(PlaceMap::SLOT_BYTES);
        // A map keeping one slot in three, and no slot of the second part.
        let second = GramSketch::PART_SLOTS..2 * GramSketch::PART_SLOTS;
        let kept: Vec<u32> = (0..slots).map(|slot| if slot % 3 == 0 && !second.contains(&slot) { u32::MAX } else { 0 }).collect();
        let within = PlaceMap::new(kept.clone(), bytes.len());
        let bulkington = sketch.places_of_any(&[b"bulkington"], 1.0).expect("a literal of three bytes or more has places");
        let tashtego = sketch.places_of_any(&[b"tashtego"], 1.0).expect("a literal of three bytes or more has places");
        let clauses: [Vec<&[u8]>; 2] = [vec![&b"bulkington"[..]], vec![&b"tashtego"[..]]];
        let met = sketch.places_within(&clauses, Some(&within), &[], 1.0).expect("the meet is within what a search allows");
        let every: Vec<u32> = (0..slots).map(|slot| bulkington.slots()[slot] & tashtego.slots()[slot] & kept[slot]).collect();
        assert_eq!(met, PlaceMap::new(every, bytes.len()));
        assert!((met.share_set() - met.uncounted().share_set()).abs() < 1e-12, "the kept count is the count of the map's bits");
        assert!(second.clone().all(|slot| met.slots()[slot] == 0), "a part the map keeps nothing of");
        let short: [Vec<&[u8]>; 1] = [vec![&b"bulkington"[..], &b"ta"[..]]];
        assert_eq!(sketch.places_within(&short, Some(&within), &[], 1.0), Some(within.clone()), "a short literal's clause leaves every slot in");
        let wide: [Vec<&[u8]>; 1] = [vec![&b"e t"[..]]];
        assert_eq!(sketch.places_within(&wide, None, &[], 0.01), None, "a clause most slots can start in");
        assert_eq!(sketch.places_within(&[], None, &[], 1.0), None);
    }

    /// A slot before the last with no line feed is inside a line that runs from
    /// the slot before it to the next slot with one, and every clause leaves in
    /// the slots of a line across three slots or more, the parts' edge too; a
    /// line across two slots, and a buffer of none, mark nothing.
    #[test]
    fn every_clause_leaves_in_a_line_across_three_slots_or_more() {
        let bytes = text(2 * GramSketch::PART_SLOTS * PlaceMap::SLOT_BYTES + 9_000, 13);
        let slots = bytes.len().div_ceil(PlaceMap::SLOT_BYTES);
        let mut feeds = vec![2u32; slots];
        feeds[0] = 0;
        feeds[510..=513].fill(0);
        feeds[700] = 0;
        feeds[slots - 2] = 0;
        feeds[slots - 1] = 0;
        let across = GramSketch::lines_across(&feeds);
        let marked: Vec<usize> = (0..slots).filter(|&slot| across[slot / 64] >> (slot % 64) & 1 == 1).collect();
        let lines: Vec<usize> = (509..=514).chain(699..=701).chain(slots - 3..slots).collect();
        assert_eq!(marked, lines, "the first line runs into slot 1 alone");
        assert!(GramSketch::lines_across(&[0, 2, 0]).is_empty(), "lines across two slots");
        assert!(GramSketch::lines_across(&[]).is_empty());
        let sketch = GramSketch::of(&bytes);
        let clauses: [Vec<&[u8]>; 2] = [vec![&b"zqxzqx"[..]], vec![&b"xqzxqz"[..]]];
        let alone = sketch.places_within(&clauses, None, &[], 1.0).expect("the clauses give places");
        let met = sketch.places_within(&clauses, None, &across, 1.0).expect("the clauses give places");
        for slot in 0..slots {
            let kept = if lines.contains(&slot) { u32::MAX } else { alone.slots()[slot] };
            assert_eq!(met.slots()[slot], kept, "slot {slot}");
        }
    }

    /// A literal under three bytes has no places to give, one whose trigrams a
    /// buffer never has leaves no slot in, and one that more slots can contain
    /// than a search allows gives no places.
    #[test]
    fn a_short_literal_has_no_places_and_an_absent_one_none_set() {
        let sketch = GramSketch::of(&vec![b'a'; 20_000]);
        assert_eq!(sketch.places_of(b"ab", 1.0), None);
        let map = sketch.places_of(b"xyz", 0.0).expect("a literal of three bytes has places");
        assert!(map.share_set().abs() < 1e-9, "{}", map.share_set());
        assert_eq!(sketch.places_of(b"aaaa", 0.5), None);
        assert!((sketch.places_of(b"aaaa", 1.0).expect("every slot contains it").share_set() - 1.0).abs() < 1e-9);
        assert_eq!(sketch.size(), GramSketch::PART_WORDS * 8);
    }
}
