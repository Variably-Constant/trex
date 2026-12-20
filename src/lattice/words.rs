//! The word reading of the lattice: which of grep's word runs start in each
//! chunk, read as `trex grep -w` reads a word, so a word search of a held file
//! can skip every chunk none of its words starts in.
//!
//! grep -w takes an occurrence no word character touches, a word character
//! being `_` or a letter or a number of any script but the enclosed letters,
//! and a byte that starts no character being none. For a word every character
//! of which is a word character, such an occurrence is a whole maximal run of
//! word characters, so a match is a run equal to the word. A run's edges
//! depend only on the characters beside it, and the byte that ends a line is
//! no word character, so the runs are the same whichever bytes end lines. A
//! chunk's reading is of the runs that start in it, each read whole however
//! far past the chunk it goes, kept in a Bloom filter under simple case
//! folding as [`super::tokens::text_hash`] keeps a token's text, so a word
//! compared as written and one under `-i` test the same bits. It is a
//! [`Monoid`] whose join is a union, as the token reading is.

use super::tokens::{TEXT_BITS, TEXT_PROBES, probes, text_hash};
use crate::lattice::{CHUNK, Monoid, Pyramid};

const RUN_WORDS: usize = TEXT_BITS / 64;

/// Which word runs a run of lines has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WordPresence {
    /// A Bloom filter of the runs, each under simple case folding.
    pub runs: [u64; RUN_WORDS],
}

impl Monoid for WordPresence {
    fn identity() -> Self {
        WordPresence { runs: [0; RUN_WORDS] }
    }

    fn join(&self, later: &Self) -> Self {
        WordPresence { runs: std::array::from_fn(|word| self.runs[word] | later.runs[word]) }
    }
}

impl crate::lattice::Commutative for WordPresence {}

impl WordPresence {
    /// Whether a run whose text has the [`text_hash`] `folded` may be here.
    #[must_use]
    pub fn may_have_run(&self, folded: u64) -> bool {
        probes(folded, TEXT_BITS, TEXT_PROBES).all(|bit| (self.runs[bit >> 6] >> (bit & 63)) & 1 == 1)
    }

    /// Whether a run of one of `words`, each a [`text_hash`], may be here.
    #[must_use]
    pub fn may_have_any(&self, words: &[u64]) -> bool {
        words.iter().any(|&word| self.may_have_run(word))
    }

    fn add_run(&mut self, run: &[u8]) {
        for bit in probes(text_hash(run), TEXT_BITS, TEXT_PROBES) {
            self.runs[bit >> 6] |= 1 << (bit & 63);
        }
    }
}

/// Whether the character at `at` of `bytes` is a word character to grep's
/// `-w`, and how many bytes it takes: an ASCII letter, digit or `_` by its
/// byte, any other character decoded, and a byte that starts no character a
/// byte that is none.
fn word_character(bytes: &[u8], at: usize) -> (bool, usize) {
    let byte = bytes[at];
    if byte.is_ascii() {
        return (byte.is_ascii_alphanumeric() || byte == b'_', 1);
    }
    match crate::bytepat::next_char(bytes, at) {
        Some((c, width)) => (crate::posix::is_word_character(c), width),
        None => (false, 1),
    }
}

/// Each maximal run of word characters in `bytes` that starts at `at` or after
/// it and before `before`, read whole however far past `before` it goes; `at`
/// is where a character starts, inside no run.
fn runs_starting(bytes: &[u8], mut at: usize, before: usize, mut each: impl FnMut(&[u8])) {
    let mut start: Option<usize> = None;
    while at < bytes.len() {
        if start.is_none() && at >= before {
            return;
        }
        let (word, width) = word_character(bytes, at);
        match (word, start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                each(&bytes[from..at]);
                start = None;
            }
            (true, Some(_)) | (false, None) => {}
        }
        at += width;
    }
    if let Some(from) = start {
        each(&bytes[from..]);
    }
}

/// Each maximal run of word characters in `text`, as grep's `-w` reads a word
/// character.
pub fn word_runs(text: &[u8], each: impl FnMut(&[u8])) {
    runs_starting(text, 0, text.len(), each);
}

/// The [`text_hash`] a word reading keeps `word` under, where every character
/// of it is a word character to grep's `-w`, so a match of it under `-w` is a
/// whole run; `None` for an empty word and one with any other character or a
/// byte that starts no character.
#[must_use]
pub fn word_hash(word: &[u8]) -> Option<u64> {
    let mut at = 0;
    while at < word.len() {
        let (is_word, width) = word_character(word, at);
        if !is_word {
            return None;
        }
        at += width;
    }
    (!word.is_empty()).then(|| text_hash(word))
}

/// The reading of the runs of `bytes` that start in chunk `k`: the runs from
/// the chunk's first character on, past a run begun in an earlier chunk, whose
/// own reading has it, each read whole however far past the chunk it goes.
#[must_use]
pub fn reading_of_chunk(bytes: &[u8], k: usize) -> WordPresence {
    let from = k * CHUNK;
    let before = (from + CHUNK).min(bytes.len());
    let mut at = from;
    // Bytes that continue a character begun before the chunk start no run.
    while at < before && bytes[at] & 0xC0 == 0x80 {
        at += 1;
    }
    if at < before && crate::posix::word_character_before(bytes, at) {
        while at < bytes.len() {
            let (word, width) = word_character(bytes, at);
            if !word {
                break;
            }
            at += width;
        }
    }
    let mut read = WordPresence::identity();
    runs_starting(bytes, at, before, |run| read.add_run(run));
    read
}

/// About how many nanoseconds a byte of text takes to read into its runs, which
/// only says how the work is shared across the cores.
const RUN_BYTE_NS: usize = 2;

/// The word reading of `bytes`, its chunks read across the cores: a reading for
/// each chunk, of the runs that start in it.
#[must_use]
pub fn words_reading(bytes: &[u8]) -> Pyramid<WordPresence> {
    Pyramid::over(crate::filled::made_taking(bytes.len().div_ceil(CHUNK), CHUNK * RUN_BYTE_NS, |k| reading_of_chunk(bytes, k)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs_of(text: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        word_runs(text, |run| out.push(run.to_vec()));
        out
    }

    /// A text's runs are its maximal runs of word characters as grep's `-w`
    /// reads them: ASCII letters, digits and `_`, and the letters, numbers and
    /// vowel signs of other scripts, a stray byte, an enclosed letter and every
    /// other character ending one.
    #[test]
    fn a_text_s_runs_are_its_maximal_runs_of_word_characters() {
        assert_eq!(runs_of(b"the cat's whiskers"), [b"the".to_vec(), b"cat".to_vec(), b"s".to_vec(), b"whiskers".to_vec()]);
        assert_eq!(runs_of(b"snake_case-x9 v2.0"), [b"snake_case".to_vec(), b"x9".to_vec(), b"v2".to_vec(), b"0".to_vec()]);
        assert_eq!(runs_of("caf\u{e9} \u{663}\u{664}".as_bytes()), ["caf\u{e9}".as_bytes().to_vec(), "\u{663}\u{664}".as_bytes().to_vec()]);
        // A vowel sign, which `\b` reads as no word character and -w as one.
        assert_eq!(runs_of("\u{915}\u{93E} x".as_bytes()), ["\u{915}\u{93E}".as_bytes().to_vec(), b"x".to_vec()]);
        assert_eq!(runs_of("x\u{24D0}y".as_bytes()), [b"x".to_vec(), b"y".to_vec()]);
        assert_eq!(runs_of(b"ab\xffcd"), [b"ab".to_vec(), b"cd".to_vec()]);
        assert!(runs_of(b" -- ").is_empty());
    }

    /// A word has a hash where every character of it is a word character as
    /// grep's -w reads them, the hash its text has under simple folding.
    #[test]
    fn a_word_has_a_hash_where_every_character_is_a_word_character() {
        assert_eq!(word_hash(b"Whale"), Some(text_hash(b"whale")));
        assert_eq!(word_hash("\u{915}\u{93E}".as_bytes()), Some(text_hash("\u{915}\u{93E}".as_bytes())));
        assert_eq!(word_hash(b""), None);
        assert_eq!(word_hash(b"a-b"), None);
        assert_eq!(word_hash(b"ab\xff"), None);
        assert_eq!(word_hash("x\u{24D0}".as_bytes()), None, "an enclosed letter");
    }

    /// A run is read into the chunk it starts in, however far past the chunk's
    /// end it goes, and a chunk that starts inside a run, or inside a character
    /// of one, reads none of it.
    #[test]
    fn a_run_is_read_into_the_chunk_it_starts_in() {
        // Each word with how many of its bytes come before the chunks' edge: the
        // second chunk starts inside the word, then inside its letter past ASCII.
        for (word, cut, tails) in [("whalebone", 3, ["lebone", "bone"]), ("caf\u{e9}s", 4, ["\u{e9}s", "s"])] {
            let mut bytes = vec![b' '; CHUNK - cut];
            bytes.extend_from_slice(word.as_bytes());
            bytes.extend_from_slice(b" x\n");
            let (first, second) = (reading_of_chunk(&bytes, 0), reading_of_chunk(&bytes, 1));
            let hash = |text: &str| word_hash(text.as_bytes()).expect("a word of word characters");
            assert!(first.may_have_run(hash(word)), "{word} starts in the first chunk");
            assert!(!second.may_have_run(hash(word)), "{word} starts before the second chunk");
            for tail in tails {
                assert!(!second.may_have_run(hash(tail)), "{tail} is inside {word}");
            }
            assert!(second.may_have_run(hash("x")), "x starts in the second chunk");
        }
    }

    /// Whether `text` has `word` at `at` as grep -w finds it there: an
    /// occurrence no word character touches.
    fn whole_at(text: &[u8], at: usize, word: &[u8]) -> bool {
        text[at..].starts_with(word) && crate::posix::clear_of_words(text, at, at + word.len())
    }

    /// Every occurrence of a word that no word character touches starts in a
    /// chunk whose reading may have the word, as written and in another case,
    /// words with vowel signs and letters past ASCII across chunk edges too;
    /// a word no text has leaves most chunks out.
    #[test]
    fn every_whole_word_starts_in_a_chunk_that_may_have_it() {
        let pieces: [&str; 11] = ["the", "there", "cat", "x", "a_b", "caf\u{e9}", "9", "other", "Th\u{e9}", "9.5", "\u{915}\u{93E}\u{928}"];
        let gaps: [&str; 6] = [" ", "-", ". ", "'", ", ", "\n"];
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |below: usize| -> usize {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % below
        };
        let mut bytes = Vec::new();
        for k in 0..16_000 {
            if k > 0 {
                bytes.extend_from_slice(gaps[next(gaps.len())].as_bytes());
            }
            bytes.extend_from_slice(pieces[next(pieces.len())].as_bytes());
        }
        let read = words_reading(&bytes);
        // A word under -i asks the same bits as the word written.
        assert_eq!(text_hash(b"THE"), text_hash(b"the"));
        assert_eq!(text_hash("CAF\u{c9}".as_bytes()), text_hash("caf\u{e9}".as_bytes()));
        for word in ["the", "cat", "x", "a_b", "caf\u{e9}", "9", "other", "Th\u{e9}", "\u{915}\u{93E}\u{928}"] {
            let hash = word_hash(word.as_bytes()).expect("a word of word characters");
            let kept = read.chunks_where(|chunk| chunk.may_have_run(hash));
            let mut found = 0;
            for at in 0..bytes.len() {
                if whole_at(&bytes, at, word.as_bytes()) {
                    found += 1;
                    assert!(kept.binary_search(&(at / CHUNK)).is_ok(), "{word} at {at}");
                }
            }
            assert!(found > 0, "{word} is in the text");
        }
        let absent = read.chunks_where(|chunk| chunk.may_have_run(text_hash(b"zebra")));
        assert!(absent.len() < read.chunks() / 4, "zebra kept {} of {} chunks", absent.len(), read.chunks());
    }
}
