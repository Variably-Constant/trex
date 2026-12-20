//! A raw search answered against a coarser cut of the same input.
//!
//! A coarser cut groups the units of a finer one: a token is a run of bytes.
//! A match found at the finer cut is then, against the coarser cut, made of
//! whole units, inside one unit, or across a joint, where two units touch
//! with no byte between. [`Split::of`] is the rule. For a raw search of a
//! shape it reads, it gives the words of a match in order, the test the
//! search applies at a word's edges, what the search takes between two
//! words, and the search itself, which reads the units in which a match can
//! hide.
//!
//! The shapes are a whole word, as `\bword\b` or under grep's `-w`; one of
//! several whole words; a run of whole words with only separator bytes
//! between; and each of those with letters folded under `(?i)` or `(?ia)`.
//!
//! [`Split::spans`] answers the search from an input's tokens, and finds what
//! the search finds over the bytes, on every input. It reads each unit by its
//! bytes, never by its kind:
//!
//! - a unit of word characters alone that no word character touches is a whole
//!   word to the search, since the search's own test finds an edge on each
//!   side of it and none inside it;
//! - a unit that has no word character can have no part of a word;
//! - any other unit that has a word character can hide one: a word of a
//!   match can be inside it, as in a quoted string, or run across its edge
//!   into the unit it touches, as `10M` runs across a number and a word.
//!
//! A barrier is a unit that cannot be part of a match: a whole word that is
//! none of the search's words, or a unit with no word character and with a
//! byte in it that the search's separators do not take. A match contains only
//! the search's words and its separators, and each of its words is a whole
//! run by the word test, so no match crosses a barrier. The barriers cut the
//! input into regions, and one engine answers each region whole: the search
//! itself where the region has a unit that can hide a word, and a walk of the
//! region's words, with the gap between each two read on the bytes, where it
//! has none. A scan takes the leftmost match and goes on from its end, which
//! is a fact about every candidate of a region together, so a region is never
//! shared between the two.
//!
//! Since a unit is read by its bytes, the rule applies to any cut of the input
//! into units, and a finer cut hides less: [`nested`] cuts each quoted string
//! into the tokens of its inside, and [`sliced`] cuts a token into its token
//! slices, its runs of word characters and of other bytes. A [`Column`] keeps
//! a mark for each token, and made by [`Column::with_slices`] it keeps
//! beside the tokens a mark for each token slice of the tokens no mark
//! settles, so a one-word search reads only the units that can contain its
//! word.

use std::sync::Arc;

use crate::byte_search::RawRegex;
use crate::bytepat::{ByteFold, BytePat, Look, folds_with, next_char};
use crate::engine::Span;
use crate::token::Token;

/// Which characters a raw search reads as part of a word at the edges of its
/// match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordTest {
    /// `\b`: a letter or a number of any script, or `_`.
    Boundary,
    /// grep's `-w`: a letter or a number of any script but the enclosed ones,
    /// or `_`.
    WholeWord,
}

impl WordTest {
    /// Whether `c` is a word character to this test.
    #[must_use]
    pub fn holds(self, c: char) -> bool {
        match self {
            WordTest::Boundary => crate::bytepat::is_word_char(c),
            WordTest::WholeWord => crate::posix::is_word_character(c),
        }
    }

    /// Whether a word character ends at `at` of `text`.
    fn before(self, text: &[u8], at: usize) -> bool {
        match self {
            WordTest::Boundary => crate::bytepat::word_before(text, at),
            WordTest::WholeWord => crate::posix::word_character_before(text, at),
        }
    }

    /// Whether a word character starts at `at` of `text`.
    fn at(self, text: &[u8], at: usize) -> bool {
        match self {
            WordTest::Boundary => crate::bytepat::word_at(text, at),
            WordTest::WholeWord => crate::posix::word_character_at(text, at),
        }
    }
}

/// One word of a search: its characters in order, each with the fold the
/// search reads it under, where it folds.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Word {
    chars: Vec<(char, Option<ByteFold>)>,
}

impl Word {
    /// Whether `text` is this word, each character as the search folds it.
    fn is(&self, text: &[u8]) -> bool {
        let mut at = 0;
        for &(c, fold) in &self.chars {
            let Some((d, width)) = next_char(text, at) else {
                return false;
            };
            let same = match fold {
                Some(fold) => folds_with(c, d, fold),
                None => c == d,
            };
            if !same {
                return false;
            }
            at += width;
        }
        at == text.len()
    }

    /// The word as written, a folded character as the first of its forms.
    fn text(&self) -> String {
        self.chars.iter().map(|&(c, _fold)| c).collect()
    }
}

/// What a search takes between two words of a run.
#[derive(Clone, Debug)]
struct Gap {
    /// The separator read against a gap's bytes whole, from their first to
    /// their last.
    whole: RawRegex,
}

impl Gap {
    /// Whether the search takes `bytes`, all of them, between two words.
    fn takes(&self, bytes: &[u8]) -> bool {
        self.whole.find_at(bytes, 0).is_some_and(|found| found.start == 0 && found.end == bytes.len())
    }
}

/// How a unit reads to a search's word test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    /// It has no word character, so no part of a word is in it.
    Wordless,
    /// Word characters alone, with none touching it: a whole word to the
    /// search.
    Word,
    /// It has a word character and is not a whole word: a word of a match
    /// can be inside it or run across its edge.
    Hiding,
}

/// The units since the last barrier.
#[derive(Default)]
struct Region {
    /// Where the region's first unit starts, where it has one.
    start: Option<usize>,
    /// Where its last unit ends.
    end: usize,
    /// Its whole words, each one of the search's, in order.
    words: Vec<(usize, usize)>,
    /// Whether it has a unit that can hide a word.
    hides: bool,
}

/// A raw search as it reads against the token cut.
#[derive(Clone, Debug)]
pub struct Split {
    /// The test the search applies at each edge of a word.
    test: WordTest,
    /// The words of a match, in order, each position with the words the
    /// search takes there.
    words: Vec<Vec<Word>>,
    /// What the search takes between each two positions, one fewer than the
    /// positions.
    gaps: Vec<Gap>,
    /// Each byte a gap of the search can contain.
    gap_bytes: [bool; 256],
    /// The search itself, which reads a region that can hide a word.
    raw: Arc<RawRegex>,
}

/// `pattern` as a run of parts, each sequence in it laid out flat and each
/// group read as its contents. A group's own span is found again by the
/// search at each match, so the parts lose nothing a scan reports.
fn parts_of<'p>(pattern: &'p BytePat, into: &mut Vec<&'p BytePat>) {
    match pattern {
        BytePat::Concat(parts) => parts.iter().for_each(|part| parts_of(part, into)),
        BytePat::Group(inner, _capture) => parts_of(inner, into),
        BytePat::Empty => {}
        other => into.push(other),
    }
}

/// The fold a class of single characters is of `c`'s forms under, where the
/// class is exactly those forms.
fn fold_of_class(ranges: &[(char, char)]) -> Option<(char, ByteFold)> {
    let &(first, _to) = ranges.first()?;
    if ranges.iter().any(|&(from, to)| from != to) {
        return None;
    }
    let forms: Vec<char> = ranges.iter().map(|&(c, _to)| c).collect();
    // An ASCII letter in its two cases and no other form folds the same way
    // under either fold, and is read as the ASCII one.
    let ascii = [first.to_ascii_uppercase(), first.to_ascii_lowercase()];
    if first.is_ascii_alphabetic() && forms == ascii {
        return Some((first, ByteFold::Ascii));
    }
    let simple = crate::casefold::class(first)?;
    (forms == simple).then_some((first, ByteFold::Simple))
}

/// The word `parts` spell, each a byte of a character or a class of one
/// character's forms; `None` where they spell anything else.
fn word_of(parts: &[&BytePat]) -> Option<Word> {
    let mut chars = Vec::new();
    let mut bytes: Vec<u8> = Vec::new();
    let flush = |bytes: &mut Vec<u8>, chars: &mut Vec<(char, Option<ByteFold>)>| -> Option<()> {
        let mut at = 0;
        while at < bytes.len() {
            let (c, width) = next_char(bytes, at)?;
            chars.push((c, None));
            at += width;
        }
        bytes.clear();
        Some(())
    };
    for part in parts {
        match part {
            BytePat::Byte(byte) => bytes.push(*byte),
            BytePat::Class(ranges, false) => {
                flush(&mut bytes, &mut chars)?;
                let (c, fold) = fold_of_class(ranges)?;
                chars.push((c, Some(fold)));
            }
            _not_a_character => return None,
        }
    }
    flush(&mut bytes, &mut chars)?;
    (!chars.is_empty()).then_some(Word { chars })
}

/// The one-character part a separator repeats, where `part` is a separator:
/// one such part, or one or more of it.
fn separator_of(part: &BytePat) -> Option<&BytePat> {
    let atom: &BytePat = match part {
        BytePat::Plus(atom) => atom,
        BytePat::Repeat(atom, least, _most) if *least >= 1 => atom,
        alone => alone,
    };
    // A byte that is a word character, and a class of one letter's forms, are
    // parts of a word. A class with a character past ASCII takes bytes that
    // no one byte of it shows, so it is not a separator here. Which bytes a
    // separator takes is read by `bytes_of`.
    let separates = match atom {
        BytePat::Builtin(_) => true,
        BytePat::Byte(byte) => byte.is_ascii() && !byte.is_ascii_alphanumeric() && *byte != b'_',
        BytePat::Class(ranges, false) => fold_of_class(ranges).is_none() && ranges.iter().all(|&(_from, to)| to.is_ascii()),
        _another_part => false,
    };
    separates.then_some(atom)
}

/// Each byte the one-character part `atom` takes, where it takes single bytes
/// alone: read by trying each byte, so a class is read as the search reads it.
fn bytes_of(atom: &BytePat) -> [bool; 256] {
    let alone = RawRegex::compile(&BytePat::Concat(vec![BytePat::Look(Look::Start), atom.clone(), BytePat::Look(Look::End)]));
    std::array::from_fn(|byte| alone.find_at(&[byte as u8], 0).is_some())
}

/// The kinds of token that hide no word in ASCII text, as bits of a token
/// reading's kinds: a word, a punctuation mark, and each bracket. A word token
/// of ASCII is a whole run of word characters, and the others have none.
fn plain_kinds() -> u64 {
    use crate::lattice::tokens::TokenPresence;
    use crate::token::{BracketKind, TokenKind};
    [BracketKind::Paren, BracketKind::Square, BracketKind::Brace]
        .into_iter()
        .flat_map(|bracket| [TokenKind::Open(bracket), TokenKind::Close(bracket)])
        .chain([TokenKind::Word, TokenKind::Punct])
        .fold(0u64, |bits, kind| bits | TokenPresence::kind_bit(kind))
}

/// A run of `word`'s bytes that every spelling of it contains, folded to ASCII
/// lower case: the longest run of characters the search reads as written or
/// in their two ASCII cases. `None` where it has no such run of three bytes,
/// the fewest a trigram sketch reads.
fn run_of(word: &Word) -> Option<Vec<u8>> {
    let mut best: Vec<u8> = Vec::new();
    let mut run: Vec<u8> = Vec::new();
    for &(c, fold) in &word.chars {
        if fold == Some(ByteFold::Simple) {
            run.clear();
            continue;
        }
        let mut utf8 = [0u8; 4];
        run.extend_from_slice(c.to_ascii_lowercase().encode_utf8(&mut utf8).as_bytes());
        if run.len() > best.len() {
            best.clone_from(&run);
        }
    }
    (best.len() >= 3).then_some(best)
}

/// The bytes of `word`'s longest spelling: each character in its longest
/// form under the fold the search reads it under.
fn longest_spelling(word: &Word) -> usize {
    word.chars
        .iter()
        .map(|&(c, fold)| match (fold, crate::casefold::class(c)) {
            (Some(ByteFold::Simple), Some(forms)) => forms.iter().map(|form| form.len_utf8()).fold(c.len_utf8(), usize::max),
            (_as_written_or_ascii, _forms) => c.len_utf8(),
        })
        .sum()
}

/// The share of a sketch's slots past which [`Split::chunks`] searches the
/// sketch's places from each chunk's start, where a place is near nearly
/// every start; at or under it the places are walked in chunk order, which
/// searches again only past each place it finds.
const SEARCHED_PAST: f64 = 0.4;

/// Whether the chunk `chunk` of an input of `len` bytes can contain a byte past
/// ASCII by the byte values `present`. A chunk for which they have no reading,
/// as the bytes past the last whole chunk have none, is read as one that can,
/// and a chunk past the input's end has no byte.
fn past_ascii(present: &crate::lattice::Pyramid<crate::lattice::Present>, chunk: usize, len: usize) -> bool {
    chunk * crate::lattice::CHUNK < len && present.chunk(chunk).is_none_or(|values| values.0[2] != 0 || values.0[3] != 0)
}

/// The most spellings of a stretch of a word [`Split::chunks`] asks a sketch
/// for, where a word of the search has no run.
const MOST_SPELLINGS: usize = 16;

/// Each form of `c` under `fold`, folded to ASCII lower case as a sketch
/// folds bytes, once each.
fn forms_of(c: char, fold: Option<ByteFold>) -> Vec<Vec<u8>> {
    let lower = |form: char| -> Vec<u8> {
        let mut utf8 = [0u8; 4];
        form.to_ascii_lowercase().encode_utf8(&mut utf8).as_bytes().to_vec()
    };
    let mut forms: Vec<Vec<u8>> = match (fold, crate::casefold::class(c)) {
        (Some(ByteFold::Simple), Some(class)) => class.iter().map(|&form| lower(form)).collect(),
        (_as_written_or_ascii, _class) => vec![lower(c)],
    };
    forms.sort();
    forms.dedup();
    forms
}

/// The spellings of `word`'s longest stretch of characters whose spellings
/// number at most `most`, any number where it is `None`, and are each three
/// bytes or more, of two as long the one with fewer spellings, and of those
/// the first: every form of each folded character in it, so a match in any
/// form contains one of them. `None` where no stretch is.
fn spellings_of_a_stretch(word: &Word, most: Option<usize>) -> Option<Vec<Vec<u8>>> {
    let forms: Vec<Vec<Vec<u8>>> = word.chars.iter().map(|&(c, fold)| forms_of(c, fold)).collect();
    let mut best: Option<(usize, usize, usize)> = None;
    for from in 0..forms.len() {
        let (mut count, mut least) = (1usize, 0usize);
        for to in from + 1..=forms.len() {
            count = count.saturating_mul(forms[to - 1].len());
            least += forms[to - 1].iter().map(Vec::len).fold(usize::MAX, usize::min);
            if most.is_some_and(|most| count > most) {
                break;
            }
            let better = best.is_none_or(|(first, last, spelled)| to - from > last - first || (to - from == last - first && count < spelled));
            if least >= 3 && better {
                best = Some((from, to, count));
            }
        }
    }
    let (from, to, _count) = best?;
    let mut spellings: Vec<Vec<u8>> = vec![Vec::new()];
    for forms in &forms[from..to] {
        spellings = spellings.iter().flat_map(|head| forms.iter().map(move |form| [head.as_slice(), form.as_slice()].concat())).collect();
    }
    Some(spellings)
}

/// What a trigram sketch gives the words of a one-word search: the places
/// a match of each word can start near.
enum Sketched {
    /// One map of every word's run, read for each word, where every word
    /// has a run.
    Runs(Option<crate::byte_search::PlaceMap>),
    /// A map of its own for each word, of every spelling of its longest
    /// stretch with at most [`MOST_SPELLINGS`] spellings, where a word has
    /// no run; `None` for a word with no such stretch.
    Spellings(Vec<Option<crate::byte_search::PlaceMap>>),
}

/// A sketch's places, read chunk by chunk in order: from each chunk's start
/// where `searched`, else walked, searched again only once a chunk's start
/// passes the last place found. With no places, every chunk is near one.
struct Places {
    places: Option<crate::byte_search::PlaceMap>,
    searched: bool,
    /// The first place at or after the start of the last chunk asked, `None`
    /// within where there is none; `None` before the first chunk asked.
    found: Option<Option<usize>>,
}

impl Places {
    /// `places` read by their density: searched from each chunk's start
    /// where more than [`SEARCHED_PAST`] of the sketch's slots can hold a
    /// place, a place being near nearly every start, and walked at or under
    /// it.
    fn of(places: Option<crate::byte_search::PlaceMap>) -> Places {
        let searched = places.as_ref().is_some_and(|places| places.share_set() > SEARCHED_PAST);
        Places { places, searched, found: None }
    }

    /// Whether a place is in the chunk `chunk` of an input of `len` bytes or
    /// in the next, where a run of a word that starts in the chunk starts.
    fn near(&mut self, chunk: usize, len: usize) -> bool {
        use crate::lattice::CHUNK;
        let Some(places) = &self.places else {
            return true;
        };
        let start = chunk * CHUNK;
        let place = if self.searched {
            places.next(start, len)
        } else {
            match self.found {
                Some(place) if place.is_none_or(|at| at >= start) => place,
                _behind_or_unasked => {
                    let place = places.next(start, len);
                    self.found = Some(place);
                    place
                }
            }
        };
        place.is_some_and(|at| at < (start + 2 * CHUNK).min(len))
    }
}

impl Split {
    /// What `pattern` is against the token cut, where it is one of the shapes
    /// this reads: a whole word between two `\b` or under grep's `-w`, one of
    /// several, or a run of them with a separator of ASCII bytes that are not
    /// word characters between each two. `None` for every other search, which
    /// the bytes answer alone.
    #[must_use]
    pub fn of(pattern: &BytePat) -> Option<Split> {
        Split::shaped(pattern, || Arc::new(RawRegex::compile(pattern)))
    }

    /// [`Self::of`] for the raw search of `pattern` whose program is `raw`,
    /// which the split shares where the search is one of the shapes.
    #[must_use]
    pub fn of_search(pattern: &BytePat, raw: &Arc<RawRegex>) -> Option<Split> {
        Split::shaped(pattern, || Arc::clone(raw))
    }

    /// Whether this is a one-word search: a match has one word, which the
    /// search names alone or among several. Only such a search reads by the
    /// column.
    #[must_use]
    pub fn one_word(&self) -> bool {
        self.words.len() == 1
    }

    /// Whether the fixed order reads this search by its column, as the owner
    /// chose on measured rows: a one-word search whose words contain a
    /// character the search folds, as a word under `(?i)` does, of any script;
    /// or whose words are several and all of ASCII.
    #[must_use]
    pub fn column_first(&self) -> bool {
        let [words] = self.words.as_slice() else {
            return false;
        };
        let ascii = words.iter().all(|word| word.chars.iter().all(|&(c, _fold)| c.is_ascii()));
        let folds = words.iter().any(|word| word.chars.iter().any(|&(_c, fold)| fold.is_some()));
        folds || (words.len() > 1 && ascii)
    }

    /// The words a match has at each position, each as written with a folded
    /// character as the first of its forms, and whether a trigram sketch,
    /// which folds bytes to ASCII lower case, places every spelling of it the
    /// search takes: where the search is grep's `-w`, whose words are whole
    /// runs of `-w`'s word characters wherever they match. `None` for a search
    /// between two `\b`, whose test leaves out characters `-w` reads as word
    /// characters, so a run of `-w`'s word characters can have such a word
    /// inside it.
    #[must_use]
    pub fn whole_words(&self) -> Option<Vec<Vec<(String, bool)>>> {
        (self.test == WordTest::WholeWord).then(|| {
            self.words
                .iter()
                .map(|any| any.iter().map(|word| (word.text(), word.chars.iter().all(|&(_c, fold)| fold != Some(ByteFold::Simple)))).collect())
                .collect()
        })
    }

    /// [`Self::of`], the search's program made by `raw` where the pattern is
    /// one of the shapes.
    fn shaped(pattern: &BytePat, raw: impl FnOnce() -> Arc<RawRegex>) -> Option<Split> {
        let mut parts = Vec::new();
        parts_of(pattern, &mut parts);
        let (test, body) = match parts.as_slice() {
            [BytePat::Look(Look::WordBoundary), body @ .., BytePat::Look(Look::WordBoundary)] => (WordTest::Boundary, body),
            [BytePat::Look(Look::NoWordBefore), body @ .., BytePat::Look(Look::NoWordAfter)] => (WordTest::WholeWord, body),
            _another_shape => return None,
        };
        let mut words: Vec<Vec<Word>> = Vec::new();
        let mut gaps = Vec::new();
        let mut gap_bytes = [false; 256];
        if let [BytePat::Alt(branches)] = body {
            let mut any = Vec::with_capacity(branches.len());
            for branch in branches {
                let mut spelled = Vec::new();
                parts_of(branch, &mut spelled);
                any.push(word_of(&spelled)?);
            }
            words.push(any);
        } else {
            let mut run: Vec<&BytePat> = Vec::new();
            for part in body {
                match separator_of(part) {
                    Some(atom) => {
                        words.push(vec![word_of(&run)?]);
                        run.clear();
                        let takes = bytes_of(atom);
                        let word_byte = |byte: usize| byte >= 0x80 || (byte as u8).is_ascii_alphanumeric() || byte == usize::from(b'_');
                        if (0..256).any(|byte| takes[byte] && word_byte(byte)) || !takes.contains(&true) {
                            return None;
                        }
                        for (byte, held) in gap_bytes.iter_mut().enumerate() {
                            *held |= takes[byte];
                        }
                        let whole = BytePat::Concat(vec![BytePat::Look(Look::Start), (*part).clone(), BytePat::Look(Look::End)]);
                        gaps.push(Gap { whole: RawRegex::compile(&whole) });
                    }
                    None => run.push(part),
                }
            }
            words.push(vec![word_of(&run)?]);
        }
        // Each word is word characters alone under the search's own test, in
        // every form a folded letter takes, so the test finds an edge on each
        // side of the word and none inside it.
        let whole_words = words.iter().flatten().all(|word| {
            word.chars.iter().all(|&(c, fold)| match fold {
                None => test.holds(c),
                Some(ByteFold::Ascii) => test.holds(c.to_ascii_uppercase()) && test.holds(c.to_ascii_lowercase()),
                Some(ByteFold::Simple) => match crate::casefold::class(c) {
                    Some(set) => set.iter().all(|&form| test.holds(form)),
                    None => test.holds(c),
                },
            })
        });
        whole_words.then(|| Split { test, words, gaps, gap_bytes, raw: raw() })
    }

    /// How the unit `input[start..end]` reads to the search's word test.
    fn unit_of(&self, input: &[u8], start: usize, end: usize) -> Unit {
        let (mut any, mut all, mut at) = (false, true, start);
        while at < end {
            let byte = input[at];
            if byte < 0x80 {
                if byte.is_ascii_alphanumeric() || byte == b'_' {
                    any = true;
                } else {
                    all = false;
                }
                at += 1;
                continue;
            }
            match next_char(input, at) {
                // A character that runs past the unit's end is cut by the
                // unit's edge, so the unit is read as one that can hide a word.
                Some((_c, width)) if at + width > end => return Unit::Hiding,
                Some((c, width)) => {
                    if self.test.holds(c) {
                        any = true;
                    } else {
                        all = false;
                    }
                    at += width;
                }
                None => {
                    all = false;
                    at += 1;
                }
            }
        }
        if !any {
            Unit::Wordless
        } else if all && !self.test.before(input, start) && !self.test.at(input, end) {
            Unit::Word
        } else {
            Unit::Hiding
        }
    }

    /// Whether `text` is one of the search's words, at any position of a match.
    fn names(&self, text: &[u8]) -> bool {
        self.words.iter().flatten().any(|word| word.is(text))
    }

    /// Whether the words `at`, as many as a match has, are a match: each the
    /// word of its position, and each gap between two what the search takes
    /// there.
    fn matches(&self, input: &[u8], at: &[(usize, usize)]) -> bool {
        let words = at.iter().zip(&self.words).all(|(&(start, end), any)| any.iter().any(|word| word.is(&input[start..end])));
        words && at.windows(2).zip(&self.gaps).all(|(pair, gap)| gap.takes(&input[pair[0].1..pair[1].0]))
    }

    /// The search's own matches that start in `from..to`, leftmost first, each
    /// from where the one before it ended, into `found`. Past `to` the search
    /// reads only as far as a match begun before it runs. No match is empty,
    /// since each word of the search has a character.
    fn search(&self, input: &[u8], from: usize, to: usize, found: &mut Vec<Span>) {
        let mut at = from;
        while at < to {
            let Some(hit) = self.raw.find_starting(input, at, to - 1) else {
                break;
            };
            found.push(crate::byte_search::span(hit.start, hit.end));
            at = hit.end;
        }
    }

    /// Answer `region`, which ends here, into `found`, and start a new one.
    fn close(&self, input: &[u8], region: &mut Region, found: &mut Vec<Span>) {
        let ended = std::mem::take(region);
        let Some(start) = ended.start else {
            return;
        };
        if ended.hides {
            self.search(input, start, ended.end, found);
            return;
        }
        let places = self.words.len();
        let mut at = 0;
        while at + places <= ended.words.len() {
            let run = &ended.words[at..at + places];
            if self.matches(input, run) {
                found.push(crate::byte_search::span(run[0].0, run[places - 1].1));
                at += places;
            } else {
                at += 1;
            }
        }
    }

    /// Read the unit `input[start..end]` into `region`, closing the region at a
    /// barrier.
    fn take(&self, input: &[u8], start: usize, end: usize, region: &mut Region, found: &mut Vec<Span>) {
        if start >= end {
            return;
        }
        let held = match self.unit_of(input, start, end) {
            Unit::Wordless => input[start..end].iter().all(|&byte| self.gap_bytes[usize::from(byte)]),
            Unit::Word => {
                let named = self.names(&input[start..end]);
                if named {
                    region.words.push((start, end));
                }
                named
            }
            Unit::Hiding => {
                region.hides = true;
                true
            }
        };
        if held {
            region.start.get_or_insert(start);
            region.end = end;
        } else {
            self.close(input, region, found);
        }
    }

    /// The spans of the search in `input`, `tokens` being every token of it in
    /// order: what the search finds over the bytes, leftmost first, each from
    /// where the one before it ended.
    #[must_use]
    pub fn spans(&self, input: &[u8], tokens: &[Token]) -> Vec<Span> {
        let mut found = Vec::new();
        let mut region = Region::default();
        let mut at = 0;
        for token in tokens {
            // Bytes between two tokens are read as a unit of their own.
            self.take(input, at, token.start(), &mut region, &mut found);
            self.take(input, token.start(), token.end(), &mut region, &mut found);
            at = token.end();
        }
        self.take(input, at, input.len(), &mut region, &mut found);
        self.close(input, &mut region, &mut found);
        found
    }

    /// The first word of a match, in each form the search takes there, as
    /// written: what a reading of the units' texts is asked for.
    #[must_use]
    pub fn first_words(&self) -> Vec<String> {
        self.words.first().map_or_else(Vec::new, |any| any.iter().map(Word::text).collect())
    }

    /// The search's word test.
    #[must_use]
    pub fn test(&self) -> WordTest {
        self.test
    }

    /// For each word a match can be, [`run_of`] the word. `None` where some
    /// word has no such run.
    fn sketched_runs(&self) -> Option<Vec<Vec<u8>>> {
        self.words.first()?.iter().map(run_of).collect()
    }

    /// The chunks a match of a one-word search can start in, by readings an
    /// input's lattice keeps: the scan's token reading `scan`, the byte values
    /// `present`, the trigram `sketch`, and the kept `tokens`, which say what
    /// unit runs over each chunk's start. `None` for a run of words, whose
    /// match can start chunks before the bytes a reading is asked for, and for
    /// a word longer than a chunk in its longest spelling, each folded letter
    /// in its longest form.
    ///
    /// A match that starts in a chunk is a whole unit there, whose text is in
    /// the token reading under simple case folding, or it is inside a unit
    /// that can hide a word or across a joint. A chunk has neither of the
    /// last two where every byte of it and of the chunk after it is ASCII, no
    /// unit runs over its start, and its units are words, brackets and
    /// punctuation alone: over ASCII a word unit is a whole word to both word
    /// tests, and a bracket or a punctuation mark has no word character. And
    /// a match's bytes are in the chunk it starts in and the next, so the
    /// sketch leaves out a chunk where no word can start in either.
    ///
    /// Where every word has a run, the sketch is asked for one map of every
    /// word's run, which a match of each word contains. Where a word has none,
    /// as under `(?i)` a word such as `test` has none, the sketch is asked
    /// for a map of each word's own: of every spelling of its longest stretch
    /// of characters with at most 16 spellings, each three bytes or more,
    /// every form of each folded character in it, so a match in any form
    /// contains one of them. A word with no such stretch can start in any
    /// chunk.
    ///
    /// A chunk for which the byte values have no reading is read as one that
    /// can contain a byte past ASCII. A lattice keeps byte values for whole
    /// chunks alone, so the chunk of the bytes past an input's last whole
    /// chunk, and the chunk before it, are left out by the sketch alone.
    ///
    /// Where more than 0.4 of the sketch's slots can hold a place of a map,
    /// its places are searched from each chunk's start, a place being near
    /// nearly every start; at or under that they are walked in chunk order,
    /// searched again only past each place found. Each way keeps the same
    /// chunks.
    #[must_use]
    pub fn chunks(
        &self,
        tokens: &[Token],
        scan: &crate::lattice::Pyramid<crate::lattice::tokens::TokenPresence>,
        present: &crate::lattice::Pyramid<crate::lattice::Present>,
        sketch: &crate::byte_search::GramSketch,
        len: usize,
    ) -> Option<Vec<usize>> {
        let sketched = self.sketched(sketch)?;
        self.chunks_of(tokens, scan, present, len, sketched, Places::of)
    }

    /// What `sketch` gives the words of a one-word search, as
    /// [`Self::chunks`] asks it: `None` for a search with no words.
    fn sketched(&self, sketch: &crate::byte_search::GramSketch) -> Option<Sketched> {
        if let Some(runs) = self.sketched_runs() {
            let runs: Vec<&[u8]> = runs.iter().map(Vec::as_slice).collect();
            return Some(Sketched::Runs(sketch.places_of_any(&runs, 1.0)));
        }
        let each = self.words.first()?.iter().map(|word| {
            let spellings = spellings_of_a_stretch(word, Some(MOST_SPELLINGS))?;
            let literals: Vec<&[u8]> = spellings.iter().map(Vec::as_slice).collect();
            sketch.places_of_any(&literals, 1.0)
        });
        Some(Sketched::Spellings(each.collect()))
    }

    /// [`Self::chunks_where`] by the places `sketched` gives, each map read
    /// as `read` reads it.
    fn chunks_of(
        &self,
        tokens: &[Token],
        scan: &crate::lattice::Pyramid<crate::lattice::tokens::TokenPresence>,
        present: &crate::lattice::Pyramid<crate::lattice::Present>,
        len: usize,
        sketched: Sketched,
        read: impl Fn(Option<crate::byte_search::PlaceMap>) -> Places,
    ) -> Option<Vec<usize>> {
        match sketched {
            Sketched::Runs(places) => {
                let mut places = read(places);
                self.chunks_where(tokens, scan, present, len, move |chunk, may| may.fill(places.near(chunk, len)))
            }
            Sketched::Spellings(each) => {
                let mut each: Vec<Places> = each.into_iter().map(read).collect();
                self.chunks_where(tokens, scan, present, len, move |chunk, may| {
                    for (can, places) in may.iter_mut().zip(&mut each) {
                        *can = places.near(chunk, len);
                    }
                })
            }
        }
    }

    /// [`Self::chunks`] with `sketched` given each chunk in order, once, and a
    /// flag for each word at its position among the search's words, which it
    /// sets where a sketch leaves a place of the word in the chunk or the next,
    /// so a match of it can start in the chunk. A chunk in which no word can
    /// start is left out, and a chunk is kept where the token reading may
    /// contain the text of a word that can start in it, or the chunk can hide
    /// a word.
    fn chunks_where(
        &self,
        tokens: &[Token],
        scan: &crate::lattice::Pyramid<crate::lattice::tokens::TokenPresence>,
        present: &crate::lattice::Pyramid<crate::lattice::Present>,
        len: usize,
        mut sketched: impl FnMut(usize, &mut [bool]),
    ) -> Option<Vec<usize>> {
        use crate::lattice::CHUNK;
        use crate::lattice::tokens::text_hash;
        let [any] = self.words.as_slice() else {
            return None;
        };
        if any.iter().any(|word| longest_spelling(word) > CHUNK) {
            return None;
        }
        let texts: Vec<u64> = any.iter().map(|word| text_hash(word.text().as_bytes())).collect();
        let plain = plain_kinds();
        let count = len.div_ceil(CHUNK);
        let mut kept = Vec::new();
        let mut may = vec![false; any.len()];
        for chunk in 0..count {
            let start = chunk * CHUNK;
            sketched(chunk, &mut may[..]);
            if !may.contains(&true) {
                continue;
            }
            let Some(read) = scan.chunk(chunk) else {
                kept.push(chunk);
                continue;
            };
            let named = texts.iter().zip(&may).any(|(&text, &can)| can && read.may_have_text(text));
            let over_the_start = || {
                let after = tokens.partition_point(|token| token.start() < start);
                after > 0 && tokens[after - 1].end() > start
            };
            if named || read.kinds & !plain != 0 || past_ascii(present, chunk, len) || past_ascii(present, chunk + 1, len) || over_the_start() {
                kept.push(chunk);
            }
        }
        Some(kept)
    }

    /// The spans of a one-word search that start in the chunks `kept`, read as
    /// [`Self::spans`] reads the whole input: each run of chunks from its first
    /// unit on, a match kept where it starts inside the run.
    #[must_use]
    pub fn spans_in(&self, input: &[u8], tokens: &[Token], kept: &[usize]) -> Vec<Span> {
        use crate::lattice::CHUNK;
        let mut found = Vec::new();
        let mut at = 0;
        while at < kept.len() {
            let mut last = at;
            while last + 1 < kept.len() && kept[last + 1] == kept[last] + 1 {
                last += 1;
            }
            let (from, to) = (kept[at] * CHUNK, ((kept[last] + 1) * CHUNK).min(input.len()));
            let first = tokens.partition_point(|token| token.end() <= from);
            let after = tokens.partition_point(|token| token.start() < to);
            let mut here = Vec::new();
            let mut region = Region::default();
            let mut read = tokens.get(first).map_or(from, |token| token.start().min(from));
            for token in &tokens[first..after] {
                self.take(input, read, token.start(), &mut region, &mut here);
                self.take(input, token.start(), token.end(), &mut region, &mut here);
                read = token.end();
            }
            self.close(input, &mut region, &mut here);
            found.extend(here.into_iter().filter(|span| span.start() >= from && span.start() < to));
            at = last + 1;
        }
        found
    }

    /// The spans the search itself finds that start in the chunks `kept`, the
    /// bytes of every other chunk left unread.
    #[must_use]
    pub fn bytes_in(&self, input: &[u8], kept: &[usize]) -> Vec<Span> {
        use crate::lattice::CHUNK;
        let mut found = Vec::new();
        let mut at = 0;
        while at < kept.len() {
            let mut last = at;
            while last + 1 < kept.len() && kept[last + 1] == kept[last] + 1 {
                last += 1;
            }
            let (from, to) = (kept[at] * CHUNK, ((kept[last] + 1) * CHUNK).min(input.len()));
            self.search(input, from, to, &mut found);
            at = last + 1;
        }
        found
    }

    /// The tokens a one-word search reads by `column`, in order: those whose
    /// mark is 0 or a fingerprint of one of the search's words. Every form a
    /// word's characters take folds as the word does under simple case
    /// folding, so a token the search names has its word's fingerprint. A
    /// token the column keeps slices for is among them, and
    /// [`Self::spans_by_column`] reads it by its slices. `None` for a run of
    /// words, whose gaps join tokens the column does not mark.
    #[must_use]
    pub fn column_reads(&self, column: &Column) -> Option<Vec<usize>> {
        let [any] = self.words.as_slice() else {
            return None;
        };
        // A bit for each mark the search reads, 8 KiB for the 65,536 marks.
        let mut wanted = [0u64; 1 << 10];
        let mut want = |mark: u16| wanted[usize::from(mark >> 6)] |= 1 << (mark & 63);
        want(READ);
        for word in any {
            want(fingerprint(word.text().as_bytes()));
        }
        let reads = column.marks.iter().enumerate().filter(|&(_at, &mark)| wanted[usize::from(mark >> 6)] >> (mark & 63) & 1 != 0).map(|(at, _mark)| at).collect();
        Some(reads)
    }

    /// Hand `each` the units a one-word search reads by `column`, which is
    /// of `tokens`, in order: each token whose mark is 0 or a fingerprint of
    /// one of the search's words, and in place of a token for which the column
    /// keeps slices, those of its slices with such a mark. The answer is
    /// whether the input's last unit was read. `None` for a run of words.
    fn column_units(&self, tokens: &[Token], column: &Column, mut each: impl FnMut(ColumnUnit)) -> Option<bool> {
        let [any] = self.words.as_slice() else {
            return None;
        };
        // A bit for each mark the search reads, 8 KiB for the 65,536 marks.
        let mut wanted = [0u64; 1 << 10];
        let mut want = |mark: u16| wanted[usize::from(mark >> 6)] |= 1 << (mark & 63);
        want(READ);
        for word in any {
            want(fingerprint(word.text().as_bytes()));
        }
        let reads = |mark: u16| wanted[usize::from(mark >> 6)] >> (mark & 63) & 1 != 0;
        let (mut joined, mut before, mut sliced) = (true, 0, 0);
        for (at, (&mark, token)) in column.marks.iter().zip(tokens).enumerate() {
            let (start, end) = (token.start(), token.end());
            if !reads(mark) {
                joined = false;
            } else if column.sliced.get(sliced).is_some_and(|&cut| cut as usize == at) {
                let slices = column.slices_at(sliced);
                sliced += 1;
                // The bytes before a token are the bytes before its first
                // slice, and no byte is between two of its slices.
                let (mut gap, mut from) = (before, start);
                for (&to, &mark) in column.ends[slices.clone()].iter().zip(&column.slice_marks[slices]) {
                    let to = to as usize;
                    if reads(mark) {
                        each(ColumnUnit { before: gap, start: from, end: to, mark, joined });
                        joined = true;
                    } else {
                        joined = false;
                    }
                    (gap, from) = (to, to);
                }
            } else {
                each(ColumnUnit { before, start, end, mark, joined });
                joined = true;
            }
            before = end;
        }
        Some(joined)
    }

    /// The spans of a one-word search in `input`, those [`Self::spans`]
    /// finds, read by `column`, which is of `tokens`: the split reads the
    /// units the column names and the bytes before each, a token for which
    /// the column keeps slices by its slices, and every other unit is a
    /// barrier to the search. `None` for a run of words, for which the column
    /// names no units.
    #[must_use]
    pub fn spans_by_column(&self, input: &[u8], tokens: &[Token], column: &Column) -> Option<Vec<Span>> {
        let mut found = Vec::new();
        let mut region = Region::default();
        let last_read = self.column_units(tokens, column, |unit| {
            if !unit.joined {
                self.close(input, &mut region, &mut found);
            }
            self.take(input, unit.before, unit.start, &mut region, &mut found);
            self.take(input, unit.start, unit.end, &mut region, &mut found);
        })?;
        if !last_read {
            self.close(input, &mut region, &mut found);
        }
        let from = tokens.last().map_or(0, Token::end);
        self.take(input, from, input.len(), &mut region, &mut found);
        self.close(input, &mut region, &mut found);
        Some(found)
    }

    /// What a one-word search reads by `column`, which is of `tokens`: the
    /// units it reads, those among them whose mark is a fingerprint of one
    /// of its words, and of those the ones whose text is none of its words.
    /// `None` as for [`Self::spans_by_column`].
    #[must_use]
    pub fn column_hits(&self, input: &[u8], tokens: &[Token], column: &Column) -> Option<(usize, usize, usize)> {
        let (mut reads, mut printed, mut none_of_them) = (0, 0, 0);
        self.column_units(tokens, column, |unit| {
            reads += 1;
            if unit.mark != READ {
                printed += 1;
                none_of_them += usize::from(!self.names(&input[unit.start..unit.end]));
            }
        })?;
        Some((reads, printed, none_of_them))
    }
}

/// The mark of a token the split has to read.
const READ: u16 = 0;

/// The mark of a token with no word character.
const WORDLESS: u16 = 1;

/// A mark of two bytes for each of an input's tokens, kept beside them, and
/// where the column is made with slices, for each token marked 0 that has
/// more than one token slice, a mark for each of its slices. A token slice
/// is a run of word characters, or a run of other bytes, inside a token. A
/// unit is a token or a slice, each character of it read as both word tests
/// read it. Its mark is 0 where the split has to read it, because it has a
/// byte that is not a whole character, a character the two tests read
/// differently, or a word character and another one, because a word
/// character touches it, or because it comes after bytes that contain a word
/// character or a byte past ASCII; 1 where it has no word character; and for
/// a whole word, a fingerprint of its text under simple case folding, from 2
/// up. A one-word search reads only the units whose mark is 0 or one of its
/// words' fingerprints, a sliced token by its slices, and every other unit is
/// a barrier to it, as [`Split::spans_by_column`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    marks: Vec<u16>,
    /// The tokens cut into slices, ascending.
    sliced: Vec<u32>,
    /// Where each sliced token's slices start in `ends` and `slice_marks`.
    first: Vec<u32>,
    /// Where each slice ends in the input. A slice starts where the slice
    /// before it ends, the first of a token where the token starts.
    ends: Vec<u32>,
    /// Each slice's mark.
    slice_marks: Vec<u16>,
}

impl Column {
    /// The column of `tokens`, `input`'s tokens in order, with no token
    /// sliced: a mark for each token alone, in one pass over the tokens a
    /// lex made.
    #[must_use]
    pub fn of(input: &[u8], tokens: &[Token]) -> Column {
        let mut marks = Vec::with_capacity(tokens.len());
        let mut from = 0;
        for token in tokens {
            marks.push(mark_of(input, from, token.start(), token.end()));
            from = token.end();
        }
        Column { marks, sliced: Vec::new(), first: Vec::new(), ends: Vec::new(), slice_marks: Vec::new() }
    }

    /// The column of `tokens`, `input`'s tokens in order, with the slices of
    /// each token it marks 0 kept beside the tokens: the marks
    /// [`Self::of`] gives, and a mark for each slice, in one pass over the
    /// tokens a lex made.
    #[must_use]
    pub fn with_slices(input: &[u8], tokens: &[Token]) -> Column {
        let mut column = Column { marks: Vec::with_capacity(tokens.len()), sliced: Vec::new(), first: Vec::new(), ends: Vec::new(), slice_marks: Vec::new() };
        let mut from = 0;
        for (at, token) in tokens.iter().enumerate() {
            let mark = mark_of(input, from, token.start(), token.end());
            column.marks.push(mark);
            if mark == READ {
                column.slice(input, from, at, token);
            }
            from = token.end();
        }
        column
    }

    /// Where the slices of the sliced token at `index` among the sliced
    /// tokens are in `ends` and `slice_marks`.
    fn slices_at(&self, index: usize) -> std::ops::Range<usize> {
        self.first[index] as usize..self.first.get(index + 1).map_or(self.ends.len(), |&next| next as usize)
    }

    /// Keep the slices of `token`, the token at `at`, where it has more than
    /// one, each with its mark. The bytes before the token start at `from`,
    /// and they are the bytes before its first slice. A token keeps its span
    /// in two `u32`, so a slice's end and a token's index fit one.
    fn slice(&mut self, input: &[u8], from: usize, at: usize, token: &Token) {
        let kept = self.ends.len();
        slices_of(input, token.start(), token.end(), |_word, _start, end| self.ends.push(end as u32));
        if self.ends.len() - kept < 2 {
            self.ends.truncate(kept);
            return;
        }
        self.sliced.push(at as u32);
        self.first.push(kept as u32);
        let (mut before, mut start) = (from, token.start());
        for &end in &self.ends[kept..] {
            let end = end as usize;
            self.slice_marks.push(mark_of(input, before, start, end));
            (before, start) = (end, end);
        }
    }

    /// The bytes the column keeps.
    #[must_use]
    pub fn bytes(&self) -> usize {
        (self.marks.len() + self.slice_marks.len()) * std::mem::size_of::<u16>() + (self.sliced.len() + self.first.len() + self.ends.len()) * std::mem::size_of::<u32>()
    }

    /// How many units every search reads whole: the tokens marked 0 that are
    /// not sliced, and the slices marked 0.
    #[must_use]
    pub fn read_whole(&self) -> usize {
        let unmarked = |marks: &[u16]| marks.iter().filter(|&&mark| mark == READ).count();
        unmarked(&self.marks) - self.sliced.len() + unmarked(&self.slice_marks)
    }

    /// Whether the mark of the token at `at` is 0: every search reads the
    /// token, whole or by its slices.
    #[must_use]
    pub fn reads_whole(&self, at: usize) -> bool {
        self.marks[at] == READ
    }

    /// The marks, one for each token in the tokens' order.
    #[must_use]
    pub fn marks(&self) -> &[u16] {
        &self.marks
    }

    /// How many token slices the column keeps.
    #[must_use]
    pub fn slices(&self) -> usize {
        self.slice_marks.len()
    }

    /// The marks of the slices of the token at `at`, in order, and none
    /// where the token is not sliced.
    #[must_use]
    pub fn slice_marks(&self, at: usize) -> &[u16] {
        let place = self.sliced.partition_point(|&sliced| (sliced as usize) < at);
        if self.sliced.get(place).is_some_and(|&sliced| sliced as usize == at) {
            &self.slice_marks[self.slices_at(place)]
        } else {
            &[]
        }
    }
}

/// A unit a one-word search reads by a [`Column`]: a token or a token slice.
struct ColumnUnit {
    /// Where the bytes before the unit start, which is where the unit before
    /// it ends.
    before: usize,
    start: usize,
    end: usize,
    mark: u16,
    /// Whether the unit before it was read too.
    joined: bool,
}

/// Whether `byte` is an ASCII word character, to both word tests.
fn ascii_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The mark of the token `input[start..end]`, the bytes before it starting at
/// `from`, as [`Column`] says.
fn mark_of(input: &[u8], from: usize, start: usize, end: usize) -> u16 {
    let text = &input[start..end];
    if text.is_empty() || input[from..start].iter().any(|&byte| byte >= 0x80 || ascii_word(byte)) {
        return READ;
    }
    let (mut words, mut others) = (0, 0);
    if text.is_ascii() {
        words = text.iter().filter(|&&byte| ascii_word(byte)).count();
        others = text.len() - words;
    } else {
        let mut at = 0;
        while at < text.len() {
            let Some((c, width)) = next_char(text, at) else {
                return READ;
            };
            // `-w`'s word characters are `\b`'s but the enclosed letters, so
            // one reading of the character answers both tests.
            let word = crate::bytepat::is_word_char(c);
            if word && crate::posix::enclosed_letter(c) {
                return READ;
            }
            if word {
                words += 1;
            } else {
                others += 1;
            }
            at += width;
        }
    }
    if words == 0 {
        return WORDLESS;
    }
    if others > 0 {
        return READ;
    }
    // A word character to `-w` is one to `\b`, so `\b`'s test answers for
    // both; an ASCII neighbor is read as its byte.
    let touched_before = match start.checked_sub(1).map(|at| input[at]) {
        None => false,
        Some(byte) if byte < 0x80 => ascii_word(byte),
        Some(_past_ascii) => crate::bytepat::word_before(input, start),
    };
    let touched_after = match input.get(end) {
        None => false,
        Some(&byte) if byte < 0x80 => ascii_word(byte),
        Some(_past_ascii) => crate::bytepat::word_at(input, end),
    };
    if touched_before || touched_after {
        return READ;
    }
    fingerprint(text)
}

/// The fingerprint of `text` under simple case folding: the FNV-1a hash of
/// its folded characters' UTF-8 bytes, brought into the marks from 2 up. A
/// byte that is not a whole character is hashed as it is.
fn fingerprint(text: &[u8]) -> u16 {
    let step = |hash: u32, byte: u8| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    let mut hash = 0x811C_9DC5_u32;
    let mut at = 0;
    while at < text.len() {
        let byte = text[at];
        if byte < 0x80 {
            hash = step(hash, byte.to_ascii_lowercase());
            at += 1;
            continue;
        }
        match next_char(text, at) {
            Some((c, width)) => {
                let mut utf8 = [0u8; 4];
                hash = crate::casefold::simple(c).encode_utf8(&mut utf8).bytes().fold(hash, step);
                at += width;
            }
            None => {
                hash = step(hash, byte);
                at += 1;
            }
        }
    }
    // The 65,534 marks from 2 up, so the remainder is a `u16` with room for 2.
    2 + (hash % (u32::from(u16::MAX) - 1)) as u16
}

/// `tokens`, the tokens of `input` in order, with each quoted string that
/// contains anything replaced by the tokens of its inside, lexed again as an
/// input of its own as `trex grep -t` reads it, to every depth: a finer cut
/// of the same input, each quote character left as a byte between two
/// tokens. No token of it pairs with a bracket.
#[must_use]
pub fn nested(input: &[u8], tokens: &[Token]) -> Vec<Token> {
    let mut out = Vec::with_capacity(tokens.len());
    for token in tokens {
        match crate::lexer::quoted_inside(token) {
            Some(inside) => crate::lexer::lex_nested(&input[inside.clone()], inside.start, &mut |_lexed, base, inner| {
                if crate::lexer::quoted_inside(inner).is_none() {
                    out.push(Token::new(inner.kind, base + inner.start(), base + inner.end()));
                }
            }),
            None => out.push(Token::new(token.kind, token.start(), token.end())),
        }
    }
    out
}

/// Whether the character at `at` of `input[..end]` is a word character to
/// `\b`, and how many bytes it takes; a byte that is not a whole character is
/// not a word character and takes one byte.
fn word_char_at(input: &[u8], at: usize, end: usize) -> (bool, usize) {
    let byte = input[at];
    if byte < 0x80 {
        return (ascii_word(byte), 1);
    }
    match next_char(&input[..end], at) {
        Some((c, width)) => (crate::bytepat::is_word_char(c), width),
        None => (false, 1),
    }
}

/// `tokens`, the tokens of `input` in order, with each token `which` names,
/// by its position among them and itself, replaced by its token slices where it
/// has more than one. A token slice is a run of word characters inside a
/// token, a run of ASCII digits alone read as a number and any other as a
/// word, or a run of other bytes, read as punctuation. A finer cut of the
/// same input, and no token of it pairs with a bracket. A token that is a
/// whole word, or has no word character, is one slice, so naming only the
/// tokens a [`Column`] of `tokens` reads whole gives the cut that naming every
/// token gives.
#[must_use]
pub fn sliced(input: &[u8], tokens: &[Token], which: impl Fn(usize, &Token) -> bool) -> Vec<Token> {
    use crate::token::TokenKind;
    let mut out = Vec::with_capacity(tokens.len());
    for (place, token) in tokens.iter().enumerate() {
        let first = out.len();
        if which(place, token) {
            slices_of(input, token.start(), token.end(), |word, start, end| {
                let kind = if !word {
                    TokenKind::Punct
                } else if input[start..end].iter().all(u8::is_ascii_digit) {
                    TokenKind::Number
                } else {
                    TokenKind::Word
                };
                out.push(Token::new(kind, start, end));
            });
        }
        // A token of one slice, and one `which` does not name, is itself.
        if out.len() <= first + 1 {
            out.truncate(first);
            out.push(Token::new(token.kind, token.start(), token.end()));
        }
    }
    out
}

/// Hand `each` every token slice of `input[start..end]` in order: whether it
/// is a run of word characters, where it starts and where it ends.
fn slices_of(input: &[u8], start: usize, end: usize, mut each: impl FnMut(bool, usize, usize)) {
    let mut at = start;
    while at < end {
        let from = at;
        let (word, width) = word_char_at(input, at, end);
        at += width;
        while at < end {
            let (next, width) = word_char_at(input, at, end);
            if next != word {
                break;
            }
            at += width;
        }
        each(word, from, at);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::byte_search::RawMatches;
    use crate::route_table::ScanRoute;

    fn split(source: &str) -> Split {
        let pattern = match crate::bytepat::parse_raw(source.as_bytes()) {
            Ok(pattern) => pattern,
            Err(why) => panic!("{source}: {why}"),
        };
        match Split::of(&pattern) {
            Some(split) => split,
            None => panic!("{source} is none of the shapes the rule reads"),
        }
    }

    /// The whole-word form grep's `-w` gives `source`.
    fn whole_word(source: &str) -> Split {
        let pattern = match crate::bytepat::parse_raw(source.as_bytes()) {
            Ok(pattern) => crate::posix::whole_word(pattern),
            Err(why) => panic!("{source}: {why}"),
        };
        match Split::of(&pattern) {
            Some(split) => split,
            None => panic!("{source} under -w is none of the shapes the rule reads"),
        }
    }

    fn by_the_bytes(split: &Split, input: &[u8]) -> Vec<(usize, usize)> {
        RawMatches::new(&*split.raw, input, 0, None).map(|hit| (hit.start, hit.end)).collect()
    }

    fn by_the_split(split: &Split, input: &[u8]) -> Vec<(usize, usize)> {
        split.spans(input, &crate::lexer::lex(input)).iter().map(|span| (span.start(), span.end())).collect()
    }

    /// The lemma a whole word rests on, over every scalar value: each
    /// character the lexer puts in a word run is a word character to the word
    /// test, so a word unit no word character touches is one run of the test's
    /// word characters. Over ASCII the lexer and both tests give the same
    /// answer for every byte. Past ASCII the lexer's runs take the alphabetic
    /// characters, marks such as U+0345, U+05B0 and U+093E among them, and
    /// `\b` reads a letter as an alphabetic character, so under `\b` the lemma
    /// has no exception. Under `-w` its only exceptions are the 130 enclosed
    /// letters [`crate::posix::enclosed_letter`] names, which Unicode calls
    /// alphabetic and grep's classes call punctuation: a word unit containing
    /// one has an edge of `-w` inside it. That is why the rule reads a unit by
    /// its bytes and never by its kind.
    #[test]
    fn every_character_of_a_word_run_is_a_word_character_to_each_test() {
        let run = |c: char| {
            let text = format!("a{c}a");
            let tokens = crate::lexer::lex(text.as_bytes());
            tokens.len() == 1 && tokens[0].kind == crate::token::TokenKind::Word
        };
        let enclosed = crate::posix::enclosed_letter;
        for mark in ['\u{345}', '\u{5B0}', '\u{93E}'] {
            assert!(run(mark), "U+{:04X} is in a word run", u32::from(mark));
            assert!(WordTest::Boundary.holds(mark) && WordTest::WholeWord.holds(mark), "U+{:04X} is a word character to both tests", u32::from(mark));
        }
        for test in [WordTest::Boundary, WordTest::WholeWord] {
            let mut outside: Vec<char> = Vec::new();
            for c in (0..=0x10FFFF_u32).filter_map(char::from_u32) {
                if c.is_ascii() {
                    assert_eq!(run(c), c.is_ascii_alphanumeric() || c == '_', "{c:?} in a word run");
                    assert_eq!(test.holds(c), c.is_ascii_alphanumeric() || c == '_', "{c:?} under {test:?}");
                } else if run(c) && !test.holds(c) {
                    outside.push(c);
                }
            }
            println!("{test:?}: {} characters of a word run are not word characters to the test", outside.len());
            let expected: Vec<char> = match test {
                WordTest::Boundary => Vec::new(),
                WordTest::WholeWord => (0..=0x10FFFF_u32).filter_map(char::from_u32).filter(|&c| enclosed(c)).collect(),
            };
            assert_eq!(outside, expected, "the characters of a word run that are not word characters under {test:?}");
        }
        assert_eq!((0..=0x10FFFF_u32).filter_map(char::from_u32).filter(|&c| enclosed(c)).count(), 130);
    }

    /// The shapes the rule reads, and searches near them that it leaves to the
    /// bytes.
    #[test]
    fn the_rule_reads_whole_words_and_runs_of_them() {
        let one = split(r"\bfoo\b");
        assert_eq!((one.test(), one.first_words(), one.words.len(), one.gaps.len()), (WordTest::Boundary, vec!["foo".to_string()], 1, 0));
        let any = split(r"\b(?:foo|bar|baz)\b");
        assert_eq!((any.first_words(), any.words.len()), (vec!["foo".to_string(), "bar".to_string(), "baz".to_string()], 1));
        let captured = split(r"\b(foo|bar)\b");
        assert_eq!(captured.first_words(), ["foo", "bar"]);
        let run = split(r"\bfoo\s+bar baz\b");
        assert_eq!((run.words.len(), run.gaps.len(), run.first_words()), (3, 2, vec!["foo".to_string()]));
        // `i` has its two cases alone under either fold; `s` has the long s too
        // under simple folding.
        let folded = split(r"(?i)\bis\b");
        assert_eq!(folded.words[0][0].chars, [('I', Some(ByteFold::Ascii)), ('S', Some(ByteFold::Simple))]);
        let narrow = split(r"(?ia)\bis\b");
        assert_eq!(narrow.words[0][0].chars, [('I', Some(ByteFold::Ascii)), ('S', Some(ByteFold::Ascii))]);
        let past_ascii = split("\\bcaf\u{e9}\\b");
        assert_eq!(past_ascii.first_words(), ["caf\u{e9}"]);
        assert_eq!(whole_word("foo").test(), WordTest::WholeWord);
        assert_eq!(whole_word("foo|bar").first_words(), ["foo", "bar"]);
        // A mark between two words is a gap of one byte, as a space is.
        let joined = split(r"\bfoo-bar\b");
        assert_eq!((joined.words.len(), joined.gaps.len(), joined.first_words()), (2, 1, vec!["foo".to_string()]));
        assert_eq!(whole_word("foo-bar").words.len(), 2);
        for source in [r"foo", r"\bfoo", r"foo\b", r"\bfo+\b", r"\bfoo\s*bar\b", r"\bfoo.bar\b", r"\b[fg]oo\b", r"\bfoo\w+bar\b", r"\bfoo\Wbar\b", r"\b(?:foo|ba+r)\b", r"\b\b"] {
            let pattern = crate::bytepat::parse_raw(source.as_bytes()).expect(source);
            assert!(Split::of(&pattern).is_none(), "{source} is left to the bytes");
        }
    }

    /// A separator whose class contains a character past ASCII matches more
    /// than one byte at a time, as it matches the no-break space's two, and
    /// no test of a single byte can tell which bytes it takes, so the rule
    /// leaves the search to the bytes; where the rule reads a search, the
    /// split finds what the bytes find. The spans are what Python's regular
    /// expressions over bytes give:
    /// python -c "import re; print([m.span() for m in re.finditer(rb'\bfoo(?: |\xc2\xa0)+bar\b', 'foo\xa0bar foo bar'.encode())])"
    /// gives [(0, 8), (9, 16)].
    #[test]
    fn a_separator_class_past_ascii_is_left_to_the_bytes() {
        let source = "\\bfoo[ \u{a0}]+bar\\b";
        let pattern = match crate::bytepat::parse_raw(source.as_bytes()) {
            Ok(pattern) => pattern,
            Err(why) => panic!("{source}: {why}"),
        };
        let input = "foo\u{a0}bar foo bar".as_bytes();
        let raw = RawRegex::compile(&pattern);
        let by_bytes: Vec<(usize, usize)> = RawMatches::new(&raw, input, 0, None).map(|hit| (hit.start, hit.end)).collect();
        assert_eq!(by_bytes, [(0, 8), (9, 16)], "{source} by the bytes");
        if let Some(split) = Split::of(&pattern) {
            assert_eq!(by_the_split(&split, input), by_bytes, "{source} by the split, which the rule read");
        }
        assert!(Split::of(&pattern).is_none(), "{source} is left to the bytes");
    }

    /// The split finds what the bytes find, on inputs made for each way the
    /// two halves could differ: a word hidden in a quoted string, a version,
    /// a path and a number; a word across a joint; a word a digit or a letter
    /// of another token touches; a hidden part at each position of a run;
    /// candidates that overlap; each separator in a gap and a no-break space,
    /// which is not a separator; marks inside a word token; bytes that are not
    /// characters.
    #[test]
    fn the_split_finds_what_the_bytes_find() {
        let inputs: Vec<Vec<u8>> = [
            "foo bar foo",
            "say \"foo bar\" and foo",
            "foo 1.0.2 v1.foo.2 foo_bar foo",
            "10M M 10 M10 M_ _M",
            "C:\\foo\\bar /usr/foo/bar foo.txt foo",
            "foo foo foo.txt",
            "version 1.0.2 and version 1 here",
            "foo\u{a0}bar foo bar foo\tbar foo\r\nbar foo  bar",
            "a a\u{a0}a a a",
            "is IS i\u{17f} Is\u{17f}",
            "ab\u{345}cd ab cd \u{5d0}\u{5b0}\u{5d1} ab",
            "foo, bar; foo-bar foo/bar (foo) [bar] {foo}",
            "x=foo&y=bar http://foo.bar/foo?bar=foo foo@bar.com",
            "foo123 123foo foo_123 123 foo",
            "caf\u{e9} CAF\u{c9} cafe\u{301} caf\u{e9}s",
            "foo 10M baz and /usr/foo bar baz and foo bar www.example.com",
            "\"foo bar baz\" 10 MB free, foo\x0Bbar foo\x0Cbar",
            "foo-bar foo - bar foo-bar.txt x-foo-bar-y foo--bar foo-bar",
            "",
            "foo",
            " foo ",
        ]
        .iter()
        .map(|text| text.as_bytes().to_vec())
        .chain([b"foo \xFF foo\xFFbar \xC3 foo".to_vec(), b"\xFFfoo\xFF bar".to_vec()])
        .collect();
        let sources = [
            r"\bfoo\b",
            r"\bbar\b",
            r"\bM\b",
            r"\b10M\b",
            r"\b1\b",
            r"\b(?:foo|bar)\b",
            r"\b(foo|10|M)\b",
            r"\bfoo\s+bar\b",
            r"\bfoo bar\b",
            r"\bfoo\s+foo\b",
            r"\bversion\s+1\b",
            r"\ba\s+a\b",
            r"\ba a a\b",
            r"\bfoo\s+10M\s+baz\b",
            r"\bfoo\s+bar\s+baz\b",
            r"\bfoo\s+bar\s+www\b",
            r"\b10\s+MB\s+free\b",
            r"\bfoo-bar\b",
            r"(?i)\bis\b",
            r"(?ia)\bis\b",
            r"(?i)\bFOO\s+BAR\b",
            r"\bab\b",
            r"\bcd\b",
            "\\bcaf\u{e9}\\b",
            "(?i)\\bcaf\u{e9}\\b",
            "\\b\u{5d0}\\b",
        ];
        for source in sources {
            let by_boundary = split(source);
            for input in &inputs {
                assert_eq!(by_the_split(&by_boundary, input), by_the_bytes(&by_boundary, input), "{source} over {:?}", String::from_utf8_lossy(input));
            }
        }
        for source in [
            "foo",
            "bar",
            "M",
            "10M",
            "1",
            "foo|bar",
            "foo bar",
            r"foo\s+bar",
            r"foo\s+foo",
            r"foo\s+10M\s+baz",
            r"foo\s+bar\s+www",
            "foo-bar",
            "a a",
            "(?i)is",
            r"(?i)FOO\s+BAR",
            "ab",
            "cd",
        ] {
            let under_w = whole_word(source);
            for input in &inputs {
                assert_eq!(by_the_split(&under_w, input), by_the_bytes(&under_w, input), "-w {source} over {:?}", String::from_utf8_lossy(input));
            }
        }
        // The cases in order: a part on the cut and a part hidden;
        // candidates that overlap, of which a scan takes only the first; a
        // no-break space, which `\s` does not take; a word across a joint; a
        // word inside a quoted string. Each span is what Python's regular
        // expressions over bytes give, whose `\s` and `\b` read only ASCII,
        // as these inputs' word characters are:
        // python -c "import re; print([m.span() for m in re.finditer(rb'\bversion\s+1\b', b'version 1.0.2')])"
        // gives [(0, 9)], and so for the others.
        assert_eq!(by_the_split(&split(r"\bversion\s+1\b"), b"version 1.0.2"), [(0, 9)]);
        assert_eq!(by_the_split(&split(r"\bfoo\s+foo\b"), b"foo foo foo.txt"), [(0, 7)]);
        assert_eq!(by_the_split(&split(r"\ba\s+a\b"), "a\u{a0}a a a".as_bytes()), [(3, 6)]);
        assert_eq!(by_the_split(&split(r"\bM\b"), b"10M M"), [(4, 5)]);
        assert_eq!(by_the_split(&split(r"\bfoo\b"), b"say \"foo bar\" and foo"), [(5, 8), (18, 21)]);
    }

    /// A rare word and an absent word over thousands of units that can hide a
    /// word: the split finds the spans the bytes find, which are the two
    /// positions at which the word was written into the input, as a whole
    /// word once and inside a quoted string once, and none for the absent
    /// word; over the whole input, over the chunks the readings keep, and by
    /// the bytes of those chunks. Each region's search reads only matches
    /// that start inside it, so each of the rare word's two occurrences is
    /// found by its own region's search, which reads only as far as a match
    /// begun inside the region runs.
    #[test]
    fn a_rare_and_an_absent_word_are_found_in_their_own_regions() {
        let mut text = String::new();
        let mut written: Vec<(usize, usize)> = Vec::new();
        for line in 0..3000 {
            text.push_str(&format!("\"note {line}\" v1.{line}.2 path/to/{line}.txt http://h{line}.example.com/x?q={line} plain words here\n"));
            if line == 1200 {
                text.push_str("then ");
                written.push((text.len(), text.len() + 4));
                text.push_str("zeta here\n");
            }
            if line == 2900 {
                text.push_str("say \"a ");
                written.push((text.len(), text.len() + 4));
                text.push_str("zeta b\" now\n");
            }
        }
        let bytes = text.as_bytes();
        let kept = Kept::of(bytes);
        let read = |spans: Vec<Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
        for (source, under_w, expected) in [(r"\bzeta\b", false, written.clone()), ("zeta", true, written.clone()), (r"\bzqxjkv\b", false, Vec::new())] {
            let split = if under_w { whole_word(source) } else { split(source) };
            assert_eq!(by_the_bytes(&split, bytes), expected, "{source}: the bytes");
            assert_eq!(read(split.spans(bytes, &kept.tokens)), expected, "{source}: the split");
            let some = match kept.chunks(&split, bytes.len()) {
                Some(some) => some,
                None => panic!("{source}: a search of one word has chunks"),
            };
            assert_eq!(read(split.spans_in(bytes, &kept.tokens, &some)), expected, "{source}: the split over the chunks kept");
            assert_eq!(read(split.bytes_in(bytes, &some)), expected, "{source}: the bytes of the chunks kept");
        }
    }

    /// A match in the bytes past an input's last whole chunk, across a joint
    /// of two tokens there, is in a chunk the readings keep: the byte values
    /// have no reading for those bytes, as in a lattice. Over an
    /// input shorter than a chunk and over one with a whole chunk before the
    /// match, the split over the chunks kept and the bytes of those chunks
    /// find the span the search finds. Each span is what Python's regular
    /// expressions give, counted in bytes:
    /// python -c "import re; s = 'x\u00b3 y\n'; print([(len(s[:m.start()].encode()), len(s[:m.end()].encode())) for m in re.finditer(r'\bx\u00b3\b', s)])"
    /// gives [(0, 3)], and with 'one two three four five six seven\n' * 90
    /// before it, [(3060, 3063)].
    #[test]
    fn a_match_past_the_last_whole_chunk_is_in_a_chunk_kept() {
        use crate::lattice::CHUNK;
        let tail = "x\u{b3} y\n";
        let after_a_chunk = format!("{}{tail}", "one two three four five six seven\n".repeat(90));
        let read = |spans: Vec<Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
        for (text, expected) in [(tail.to_string(), [(0, 3)]), (after_a_chunk, [(3060, 3063)])] {
            let bytes = text.as_bytes();
            let kept = Kept::of(bytes);
            assert_eq!(kept.present.chunks(), bytes.len() / CHUNK, "the byte values have a reading for whole chunks alone");
            assert!(bytes.len() % CHUNK != 0, "the input ends past its last whole chunk");
            let split = split("\\bx\u{b3}\\b");
            assert_eq!(by_the_bytes(&split, bytes), expected, "the bytes");
            assert_eq!(read(split.spans(bytes, &kept.tokens)), expected, "the split over every token");
            let some = match kept.chunks(&split, bytes.len()) {
                Some(some) => some,
                None => panic!("a search of one word has chunks"),
            };
            assert!(some.contains(&(expected[0].0 / CHUNK)), "the chunk the match starts in is kept: {some:?}");
            assert_eq!(read(split.spans_in(bytes, &kept.tokens, &some)), expected, "the split over the chunks kept");
            assert_eq!(read(split.bytes_in(bytes, &some)), expected, "the bytes of the chunks kept");
        }
    }

    /// With each character the two word tests read differently placed at one
    /// edge of a word, at both edges, and by itself between two words, the
    /// split finds what the bytes find under each test.
    #[test]
    fn where_the_word_tests_differ_the_split_finds_what_the_bytes_find() {
        let differ: Vec<char> =
            (0..=0x10FFFF_u32).filter_map(char::from_u32).filter(|&c| WordTest::Boundary.holds(c) != WordTest::WholeWord.holds(c)).collect();
        assert!(!differ.is_empty(), "the two word tests read every character the same way");
        let (by_boundary, under_w) = (split(r"\bfoo\b"), whole_word("foo"));
        for &c in &differ {
            for input in [format!("{c}foo bar"), format!("bar foo{c}"), format!("{c}foo{c}"), format!("foo {c} foo")] {
                let input = input.as_bytes();
                assert_eq!(by_the_split(&by_boundary, input), by_the_bytes(&by_boundary, input), "\\bfoo\\b beside U+{:04X}", u32::from(c));
                assert_eq!(by_the_split(&under_w, input), by_the_bytes(&under_w, input), "-w foo beside U+{:04X}", u32::from(c));
            }
        }
        println!("{} characters are word characters to only one test", differ.len());
    }

    /// The readings of `bytes` a lattice keeps, from which a split's chunks
    /// are read: every token, the scan's token reading, the byte values and
    /// the trigram sketch. The byte values have a reading for each whole
    /// chunk and none for the bytes past the last one, as in a lattice.
    struct Kept {
        tokens: Vec<Token>,
        scan: crate::lattice::Pyramid<crate::lattice::tokens::TokenPresence>,
        present: crate::lattice::Pyramid<crate::lattice::Present>,
        sketch: crate::byte_search::GramSketch,
    }

    impl Kept {
        fn of(bytes: &[u8]) -> Kept {
            let tokens = crate::lexer::lex(bytes);
            let scan = crate::lattice::tokens::scan_reading_of_tokens(bytes, &tokens);
            let present = crate::lattice::Pyramid::of(bytes);
            Kept { tokens, scan, present, sketch: crate::byte_search::GramSketch::of(bytes) }
        }

        /// The chunks `split` keeps of an input of `len` bytes.
        fn chunks(&self, split: &Split, len: usize) -> Option<Vec<usize>> {
            split.chunks(&self.tokens, &self.scan, &self.present, &self.sketch, len)
        }

        /// The chunks `split` keeps of an input of `len` bytes, where `near`
        /// says in which chunks the sketch lets each word start.
        fn chunks_by(&self, split: &Split, len: usize, near: &Near) -> Option<Vec<usize>> {
            split.chunks_where(&self.tokens, &self.scan, &self.present, len, |chunk, may| {
                for (word, can) in may.iter_mut().enumerate() {
                    *can = near[word].as_ref().is_none_or(|near| near[chunk]);
                }
            })
        }

        /// The chunks `split` keeps of an input of `len` bytes, with the
        /// places [`Split::chunks`] requests from the sketch searched again
        /// from each chunk's start, one search for each chunk and map.
        fn chunks_by_place_search(&self, split: &Split, len: usize) -> Option<Vec<usize>> {
            let sketched = split.sketched(&self.sketch)?;
            split.chunks_of(&self.tokens, &self.scan, &self.present, len, sketched, |places| Places { places, searched: true, found: None })
        }

        /// The chunks `split` keeps of an input of `len` bytes, with the
        /// places [`Split::chunks`] requests from the sketch walked in chunk
        /// order: the first place at or after the last chunk's start is kept,
        /// and a map's places are searched again only once a chunk's start
        /// passes it.
        fn chunks_by_walk(&self, split: &Split, len: usize) -> Option<Vec<usize>> {
            let sketched = split.sketched(&self.sketch)?;
            split.chunks_of(&self.tokens, &self.scan, &self.present, len, sketched, |places| Places { places, searched: false, found: None })
        }
    }

    /// For each word of a one-word search, at the word's index, whether a
    /// way of sketching the search lets the word start in each chunk: `None`
    /// for a word the way gives no places, which can start in any chunk.
    type Near = Vec<Option<Vec<bool>>>;

    /// A way of sketching a one-word search, by name: what it gives the words
    /// of a split over an input of a given length, with the input's kept
    /// readings.
    type Way = (&'static str, Box<dyn Fn(&Split, &Kept, usize) -> Near>);

    /// Every way of sketching a one-word search that the timing round and
    /// the tests check against the bytes. [`Split::chunks`] reads a search
    /// whose every word has a run as the first reads it, and one with a word
    /// with no run as every spelling of a stretch, at most 16, reads it.
    fn ways() -> Vec<Way> {
        let mut ways: Vec<Way> = Vec::new();
        ways.push(("every word's run or none", Box::new(|split: &Split, kept: &Kept, len: usize| every_run_or_none(split, &kept.sketch, len))));
        ways.push(("each word's own run", Box::new(|split: &Split, kept: &Kept, len: usize| each_own_run(split, &kept.sketch, len))));
        ways.push(("the ASCII spelling in ASCII chunks", Box::new(ascii_spelling_in_ascii_chunks)));
        for (label, most) in [
            ("every spelling of a stretch, at most 4", Some(4)),
            ("every spelling of a stretch, at most 16", Some(16)),
            ("every spelling of a stretch, at most 64", Some(64)),
            ("every spelling of a stretch, every one", None),
        ] {
            ways.push((label, Box::new(move |split: &Split, kept: &Kept, len: usize| every_spelling(split, &kept.sketch, len, most))));
        }
        ways
    }

    /// For each chunk of an input of `len` bytes, whether one of `places` is
    /// in the chunk or the next: read in one pass over the places, the chunks
    /// in order.
    fn chunks_near(places: &crate::byte_search::PlaceMap, len: usize) -> Vec<bool> {
        use crate::lattice::CHUNK;
        let count = len.div_ceil(CHUNK);
        let mut near = Vec::with_capacity(count);
        let mut place = places.next(0, len);
        for chunk in 0..count {
            let start = chunk * CHUNK;
            if place.is_some_and(|at| at < start) {
                place = places.next(start, len);
            }
            near.push(place.is_some_and(|at| at < (start + 2 * CHUNK).min(len)));
        }
        near
    }

    /// Every word by its run, and no word by anything where one word has no
    /// run: the way [`Split::chunks`] sketches a search whose every word has
    /// a run.
    fn every_run_or_none(split: &Split, sketch: &crate::byte_search::GramSketch, len: usize) -> Near {
        let near = split
            .sketched_runs()
            .and_then(|runs| {
                let runs: Vec<&[u8]> = runs.iter().map(Vec::as_slice).collect();
                sketch.places_of_any(&runs, 1.0)
            })
            .map(|places| chunks_near(&places, len));
        vec![near; split.words[0].len()]
    }

    /// Each word by its own run, a word with no run by nothing.
    fn each_own_run(split: &Split, sketch: &crate::byte_search::GramSketch, len: usize) -> Near {
        split.words[0].iter().map(|word| run_of(word).and_then(|run| sketch.places_of(&run, 1.0)).map(|places| chunks_near(&places, len))).collect()
    }

    /// Each word, in a chunk whose bytes and the next chunk's are all ASCII by
    /// the byte values, by its ASCII spelling, in which a match there is
    /// spelled: a word with a character that has no ASCII form is in no such
    /// chunk, and one whose spelling is under three bytes is read as
    /// [`each_own_run`] reads it. In every other chunk each word is read as
    /// [`each_own_run`] reads it.
    fn ascii_spelling_in_ascii_chunks(split: &Split, kept: &Kept, len: usize) -> Near {
        let count = len.div_ceil(crate::lattice::CHUNK);
        let ascii: Vec<bool> = (0..count).map(|chunk| !past_ascii(&kept.present, chunk, len) && !past_ascii(&kept.present, chunk + 1, len)).collect();
        split.words[0]
            .iter()
            .zip(each_own_run(split, &kept.sketch, len))
            .map(|(word, own)| {
                let in_ascii = match ascii_spelling(word) {
                    None => Some(vec![false; count]),
                    Some(spelling) => kept.sketch.places_of(&spelling, 1.0).map(|places| chunks_near(&places, len)),
                };
                match in_ascii {
                    None => own,
                    Some(in_ascii) => Some((0..count).map(|chunk| if ascii[chunk] { in_ascii[chunk] } else { own.as_ref().is_none_or(|own| own[chunk]) }).collect()),
                }
            })
            .collect()
    }

    /// `word` spelled in ASCII and folded to ASCII lower case, as a sketch
    /// folds bytes: each character in its ASCII form under the fold the
    /// search applies to it. `None` where a character has no ASCII form.
    fn ascii_spelling(word: &Word) -> Option<Vec<u8>> {
        word.chars
            .iter()
            .map(|&(c, fold)| {
                let ascii = match (fold, crate::casefold::class(c)) {
                    (Some(ByteFold::Simple), Some(forms)) => forms.iter().copied().find(char::is_ascii),
                    (_as_written_or_ascii, _forms) => c.is_ascii().then_some(c),
                }?;
                Some(ascii.to_ascii_lowercase() as u8)
            })
            .collect()
    }

    /// Each word by every spelling of its longest stretch of characters whose
    /// spellings number at most `most`, any number where it is `None`, and are
    /// each three bytes or more: every form of each folded character, so the
    /// places cover a match in any form. A word with no such stretch by
    /// nothing.
    fn every_spelling(split: &Split, sketch: &crate::byte_search::GramSketch, len: usize, most: Option<usize>) -> Near {
        split.words[0]
            .iter()
            .map(|word| {
                let spellings = spellings_of_a_stretch(word, most)?;
                let literals: Vec<&[u8]> = spellings.iter().map(Vec::as_slice).collect();
                sketch.places_of_any(&literals, 1.0).map(|places| chunks_near(&places, len))
            })
            .collect()
    }

    /// Words from the tokens of `bytes`, by how often each is a token: the
    /// `each` most common, `each` from the middle of the list by count, and the
    /// first `each` seen once; words of ASCII letters and digits alone.
    fn words_of(bytes: &[u8], tokens: &[Token], each: usize) -> Vec<String> {
        let mut counts: std::collections::HashMap<&[u8], usize> = std::collections::HashMap::new();
        let mut seen: Vec<&[u8]> = Vec::new();
        for token in tokens.iter().filter(|token| token.kind == crate::token::TokenKind::Word) {
            let text = &bytes[token.start()..token.end()];
            if text.iter().all(u8::is_ascii_alphanumeric) {
                let count = counts.entry(text).or_insert(0);
                if *count == 0 {
                    seen.push(text);
                }
                *count += 1;
            }
        }
        let mut by_count = seen.clone();
        by_count.sort_by(|a, b| counts[b].cmp(&counts[a]).then(a.cmp(b)));
        let middle = by_count.len() / 2;
        let once = seen.iter().filter(|text| counts[**text] == 1).take(each);
        let picked = by_count.iter().take(each).chain(by_count.iter().skip(middle).take(each)).chain(once);
        let mut words: Vec<String> = picked.map(|text| String::from_utf8_lossy(text).into_owned()).collect();
        words.sort();
        words.dedup();
        words
    }

    /// The paths in `dir`.
    fn paths_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(why) => panic!("{}: {why}; run `python tools/fetch_corpus.py --only loghub`", dir.display()),
        };
        let mut paths = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => paths.push(entry.path()),
                Err(why) => panic!("{}: {why}", dir.display()),
            }
        }
        paths
    }

    /// Loghub's sixteen 2,000-line logs, the corpus source loghub
    /// (`python tools/fetch_corpus.py --only loghub`), each in a folder of
    /// its system's name, as tools/corpus.tsv lists them, with its bytes.
    pub(crate) fn loghub_logs() -> Vec<(std::path::PathBuf, Vec<u8>)> {
        let dir = crate::oracle::source_dir("loghub");
        let mut logs: Vec<(std::path::PathBuf, Vec<u8>)> = Vec::new();
        for folder in paths_in(&dir).into_iter().filter(|path| path.is_dir()) {
            for path in paths_in(&folder) {
                if path.to_string_lossy().ends_with("_2k.log") {
                    let bytes = match std::fs::read(&path) {
                        Ok(bytes) => bytes,
                        Err(why) => panic!("{}: {why}", path.display()),
                    };
                    logs.push((path, bytes));
                }
            }
        }
        logs.sort();
        assert_eq!(logs.len(), 16, "{}", dir.display());
        logs
    }

    /// Two tokens that touch inside a run of ASCII word characters are never
    /// both of the kinds [`Split::chunks`] reads as hiding no word, so a chunk
    /// of those kinds alone contains no joint: over every pair of ASCII
    /// characters between two letters, and over each of Loghub's logs.
    #[test]
    fn no_two_plain_tokens_touch_inside_a_word() {
        let plain = plain_kinds();
        let is_plain = |kind: crate::token::TokenKind| crate::lattice::tokens::TokenPresence::kind_bit(kind) & plain != 0;
        let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        let check = |bytes: &[u8], named: &str| {
            let tokens = crate::lexer::lex(bytes);
            for pair in tokens.windows(2) {
                let at = pair[1].start();
                if pair[0].end() == at && at > 0 && word(bytes[at - 1]) && word(bytes[at]) {
                    assert!(!(is_plain(pair[0].kind) && is_plain(pair[1].kind)), "{named}: {:?} and {:?} touch at byte {at}", pair[0], pair[1]);
                }
            }
        };
        for first in 0u8..128 {
            for second in 0u8..128 {
                check(&[b' ', b'x', first, second, b'y', b' '], "a pair of ASCII characters between two letters");
            }
        }
        for (log, bytes) in loghub_logs() {
            check(&bytes, &log.to_string_lossy());
        }
    }

    /// Over each of Loghub's sixteen 2,000-line logs, the corpus source loghub
    /// (`python tools/fetch_corpus.py --only loghub`), the split finds what the
    /// bytes find, for words from the log's own tokens in each shape the rule
    /// reads: a word between two `\b`, under `-w`, under `(?i)`, one of three
    /// as written and under `(?i)`, and a run of two. So do the split over the
    /// chunks its readings keep and the search over those chunks alone, where
    /// the readings leave a chunk out, by every way of sketching a search,
    /// and the chunks [`Split::chunks`] keeps are those its own way keeps with
    /// the sketch's places searched again for each chunk and those it keeps
    /// with them walked in chunk order, whichever its density picks, and
    /// those kept by the way of [`ways`] by which it reads the search: no
    /// match starts in a chunk they leave out.
    #[test]
    fn over_real_logs_the_split_finds_what_the_bytes_find() {
        let (mut searches, mut left_out, mut chunks) = (0, 0, 0);
        let ways = ways();
        let way_of = |split: &Split| if split.sketched_runs().is_some() { "every word's run or none" } else { "every spelling of a stretch, at most 16" };
        for (log, bytes) in loghub_logs() {
            let kept = Kept::of(&bytes);
            let words = words_of(&bytes, &kept.tokens, 4);
            let mut sources: Vec<(String, bool)> = Vec::new();
            for word in &words {
                sources.push((format!(r"\b{word}\b"), false));
                sources.push((format!(r"(?i)\b{word}\b"), false));
                sources.push((word.clone(), true));
            }
            for three in words.chunks(3) {
                sources.push((format!(r"\b(?:{})\b", three.join("|")), false));
                sources.push((format!(r"(?i)\b(?:{})\b", three.join("|")), false));
            }
            for pair in words.windows(2).take(6) {
                sources.push((format!(r"\b{}\s+{}\b", pair[0], pair[1]), false));
            }
            for (source, under_w) in &sources {
                let split = if *under_w { whole_word(source) } else { split(source) };
                let by_bytes: Vec<(usize, usize)> = by_the_bytes(&split, &bytes);
                let read = |spans: Vec<Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
                assert_eq!(read(split.spans(&bytes, &kept.tokens)), by_bytes, "{source} over {}", log.display());
                searches += 1;
                if let Some(some) = kept.chunks(&split, bytes.len()) {
                    assert_eq!(read(split.spans_in(&bytes, &kept.tokens, &some)), by_bytes, "{source} over the kept chunks of {}", log.display());
                    assert_eq!(read(split.bytes_in(&bytes, &some)), by_bytes, "{source} by the bytes of the kept chunks of {}", log.display());
                    assert_eq!(kept.chunks_by_place_search(&split, bytes.len()).as_ref(), Some(&some), "{source} over {}: the places searched for each chunk", log.display());
                    assert_eq!(kept.chunks_by_walk(&split, bytes.len()).as_ref(), Some(&some), "{source} over {}: the places walked", log.display());
                    for (way, near) in &ways {
                        let Some(by_way) = kept.chunks_by(&split, bytes.len(), &near(&split, &kept, bytes.len())) else {
                            panic!("{source} over {}: {way} gives no chunks", log.display());
                        };
                        assert_eq!(read(split.spans_in(&bytes, &kept.tokens, &by_way)), by_bytes, "{source} over the chunks {way} keeps of {}", log.display());
                        assert_eq!(read(split.bytes_in(&bytes, &by_way)), by_bytes, "{source} by the bytes of the chunks {way} keeps of {}", log.display());
                        if *way == way_of(&split) {
                            assert_eq!(by_way, some, "{source} over {}: Split::chunks keeps what {way} keeps", log.display());
                        }
                    }
                    left_out += bytes.len().div_ceil(crate::lattice::CHUNK) - some.len();
                    chunks += bytes.len().div_ceil(crate::lattice::CHUNK);
                }
            }
        }
        println!("{searches} searches; the readings left out {left_out} of {chunks} chunks");
        assert!(searches > 400, "{searches} searches");
        assert!(left_out > 0, "the readings left out no chunk of {chunks}");
    }

    /// How a search under `(?i)` reads `c` in a word of the split: the fold
    /// under which it reads `c`, `None` within for a character read as
    /// written; `None` where the split reads no word of it.
    fn fold_under_i(c: char) -> Option<Option<ByteFold>> {
        let source = format!("(?i){c}");
        let pattern = match crate::bytepat::parse_raw(source.as_bytes()) {
            Ok(pattern) => pattern,
            Err(why) => panic!("U+{:04X}: {why}", u32::from(c)),
        };
        let mut parts = Vec::new();
        parts_of(&pattern, &mut parts);
        match word_of(&parts).as_ref().map(|word| word.chars.as_slice()) {
            Some([(_c, fold)]) => Some(*fold),
            None => None,
            Some(other) => panic!("U+{:04X} reads as {other:?}, not one character", u32::from(c)),
        }
    }

    /// Under `(?i)` a word keeps a run of three bytes only between the
    /// letters that end one, k and s among them, so `test` has none, while as
    /// written and under `(?ia)` its run is the whole word, and one such word
    /// among several leaves the search with no runs. Each word is then
    /// sketched by every spelling of a stretch of it: `test` by `test` and
    /// `teſt`, `zebra` and `quartz` by themselves. Where a number in each
    /// chunk can hide a word, a search with no sketch keeps every chunk, and
    /// [`Split::chunks`] keeps the chunks near a spelling, the chunk of the
    /// one match among them.
    #[test]
    fn under_i_a_word_with_no_run_is_sketched_by_every_spelling_of_a_stretch() {
        use crate::lattice::CHUNK;
        assert_eq!(split(r"\btest\b").sketched_runs(), Some(vec![b"test".to_vec()]));
        assert_eq!(split(r"(?ia)\btest\b").sketched_runs(), Some(vec![b"test".to_vec()]), "under (?ia) s folds to its two ASCII cases alone");
        assert_eq!(split(r"(?i)\btest\b").sketched_runs(), None, "under (?i) s folds with the long s too");
        assert_eq!(split(r"(?i)\b(?:zebra|quartz)\b").sketched_runs(), Some(vec![b"zebra".to_vec(), b"quartz".to_vec()]));
        let search = split(r"(?i)\b(?:test|zebra|quartz)\b");
        assert_eq!(search.sketched_runs(), None, "one word with no run leaves the search none");
        let spelled: Vec<Option<Vec<Vec<u8>>>> = search.words[0].iter().map(|word| spellings_of_a_stretch(word, Some(MOST_SPELLINGS))).collect();
        assert_eq!(spelled, [Some(vec![b"test".to_vec(), "te\u{17F}t".as_bytes().to_vec()]), Some(vec![b"zebra".to_vec()]), Some(vec![b"quartz".to_vec()])]);
        let mut text = "item 42 holds the quick brown fox\n".repeat(4000);
        text.insert_str(3 * CHUNK + 7, " tE\u{17F}t ");
        let bytes = text.as_bytes();
        let kept = Kept::of(bytes);
        let count = bytes.len().div_ceil(CHUNK);
        let Some(unsketched) = kept.chunks_by(&search, bytes.len(), &every_run_or_none(&search, &kept.sketch, bytes.len())) else {
            panic!("a one-word search has chunks");
        };
        assert_eq!(unsketched.len(), count, "a number in each chunk can hide a word");
        let Some(sketched) = kept.chunks(&search, bytes.len()) else {
            panic!("a one-word search has chunks");
        };
        assert!(sketched.contains(&3) && sketched.len() < count / 4, "{} of {count} chunks: {sketched:?}", sketched.len());
        let read = |spans: Vec<Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
        let found = by_the_bytes(&search, bytes);
        assert_eq!(found.len(), 1, "the long s folds with s");
        assert_eq!(read(search.bytes_in(bytes, &sketched)), found);
        assert_eq!(read(search.spans_in(bytes, &kept.tokens, &sketched)), found);
    }

    /// The characters at which a run under `(?i)` ends, which a sketch cannot
    /// read as one byte string: those the search reads under simple case
    /// folding with a form past their two ASCII cases. Of ASCII, only `K`,
    /// `S`, `k` and `s`, which fold with the Kelvin sign and the long s; past
    /// ASCII, every character that has another form under simple case
    /// folding, and none that has no other, which is read as written. Each is
    /// printed, one line per character.
    #[test]
    fn under_i_a_run_ends_at_k_s_and_every_cased_character_past_ascii() {
        let ends = |c: char| fold_under_i(c) == Some(Some(ByteFold::Simple));
        let ascii: String = (0u8..128).map(char::from).filter(char::is_ascii_alphanumeric).filter(|&c| ends(c)).collect();
        assert_eq!(ascii, "KSks");
        let mut past = 0;
        for class in crate::casefold::classes() {
            for &c in class.iter().filter(|c| !c.is_ascii()) {
                assert!(ends(c), "U+{:04X} folds with another character and is read as {:?}", u32::from(c), fold_under_i(c));
                println!("ends\tU+{:04X}\t{c}", u32::from(c));
                past += 1;
            }
        }
        for c in ['\u{130}', '\u{4E2D}', '\u{5D0}', '\u{663}', '\u{2B0}', '\u{E01}'] {
            assert_eq!(crate::casefold::class(c), None, "U+{:04X} has no other form under simple case folding", u32::from(c));
            assert_eq!(fold_under_i(c), Some(None), "U+{:04X} is read as written", u32::from(c));
        }
        println!("{past} characters past ASCII end a run");
        assert!(past > 1_000, "{past} characters past ASCII end a run");
    }

    /// A one-word search has no chunks where its word is longer than a chunk
    /// in its longest spelling, each folded letter in its longest form, though
    /// it is shorter as written: its match could run past the chunk after the
    /// one in which it starts, and a run of it start there. For each character
    /// whose forms under simple case folding differ in length, a word of it
    /// repeated as many times as fit in a chunk with three bytes to spare,
    /// then `abc`, under `(?i)`, its match spelled in the longest form from
    /// the first chunk's last byte on: the search has no chunks where that
    /// spelling is longer than a chunk, and else the chunks kept include the
    /// first one and their bytes find the match. Among them the word of 683
    /// `k` spelled in Kelvin signs, 2,052 bytes.
    #[test]
    fn a_word_longer_than_a_chunk_in_its_longest_spelling_has_no_chunks() {
        use crate::lattice::CHUNK;
        let read = |spans: Vec<Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
        let (mut refused, mut read_by_chunks) = (0, 0);
        for class in crate::casefold::classes() {
            let Some(long) = class.iter().copied().max_by_key(|form| form.len_utf8()) else {
                panic!("a class holds two characters or more");
            };
            if class.iter().all(|form| form.len_utf8() == long.len_utf8()) {
                continue;
            }
            for &c in class {
                let times = (CHUNK - 3) / c.len_utf8();
                let source = format!("(?i)\\b{}abc\\b", c.to_string().repeat(times));
                let pattern = match crate::bytepat::parse_raw(source.as_bytes()) {
                    Ok(pattern) => pattern,
                    Err(why) => panic!("U+{:04X}: {why}", u32::from(c)),
                };
                // A word with a form that is not a word character to `\b` is
                // one the split leaves to the bytes.
                let Some(search) = Split::of(&pattern) else {
                    continue;
                };
                let spelled = format!("{}abc", long.to_string().repeat(times));
                let text = format!("{}{spelled} \n", " ".repeat(CHUNK - 1));
                let bytes = text.as_bytes();
                let found = by_the_bytes(&search, bytes);
                assert_eq!(found, [(CHUNK - 1, CHUNK - 1 + spelled.len())], "U+{:04X}: the search finds its longest spelling", u32::from(c));
                match Kept::of(bytes).chunks(&search, bytes.len()) {
                    None => {
                        assert!(spelled.len() > CHUNK, "U+{:04X}: no chunks, though no spelling is longer than a chunk", u32::from(c));
                        refused += 1;
                    }
                    Some(some) => {
                        assert!(spelled.len() <= CHUNK, "U+{:04X}: chunks for a word longer than a chunk in one spelling", u32::from(c));
                        assert!(some.contains(&0), "U+{:04X}: the chunk the match starts in is kept: {some:?}", u32::from(c));
                        assert_eq!(read(search.bytes_in(bytes, &some)), found, "U+{:04X}: the bytes of the chunks kept", u32::from(c));
                        read_by_chunks += 1;
                    }
                }
            }
        }
        println!("{refused} words with no chunks, {read_by_chunks} read by their chunks");
        assert!(refused > 10 && read_by_chunks > 10, "{refused} with no chunks, {read_by_chunks} read by their chunks");
        let kelvin = split(&format!("(?i)\\b{}abc\\b", "k".repeat(683)));
        let text = format!("{}{}abc \n", " ".repeat(CHUNK - 1), "\u{212A}".repeat(683));
        assert_eq!(by_the_bytes(&kelvin, text.as_bytes()), [(CHUNK - 1, CHUNK - 1 + 2052)]);
        assert_eq!(Kept::of(text.as_bytes()).chunks(&kelvin, text.len()), None, "683 Kelvin signs and abc are 2,052 bytes");
    }

    /// Every way of sketching a one-word search keeps each chunk in which a
    /// match starts. An input of lines of plain words and a number contains
    /// words with k and s in every form, the Kelvin sign and the long s among
    /// them, a Greek word in each case, a word past ASCII and a word of two
    /// letters: each in a chunk of ASCII bytes alone, in a chunk with a byte
    /// past ASCII, across a chunk's edge and past the last whole chunk. For
    /// each search, as written and under `(?i)`, the bytes of the chunks each
    /// way keeps, and the split over them, find what the search finds; where
    /// `(?i)` leaves a word with no run, a sketch of every spelling keeps
    /// fewer chunks than every word's run or none; and [`Split::chunks`]
    /// keeps what the way by which it reads the search keeps.
    #[test]
    fn every_way_of_sketching_keeps_the_chunks_in_which_a_match_starts() {
        use crate::lattice::CHUNK;
        let plants = [
            "test",
            "TEST",
            "te\u{17F}t",
            "Te\u{17F}T",
            "desk",
            "DES\u{212A}",
            "de\u{17F}\u{212A}",
            "\u{3BB}\u{3CC}\u{3B3}\u{3BF}\u{3C2}",
            "\u{39B}\u{38C}\u{393}\u{39F}\u{3A3}",
            "caf\u{E9}",
            "CAF\u{C9}",
            "is",
            "\u{17F}ky",
        ];
        let line = b"the quick brown fox 42 jumps over the lazy dog\n";
        let mut bytes: Vec<u8> = Vec::new();
        let fill_to = |bytes: &mut Vec<u8>, at: usize| {
            while bytes.len() < at {
                bytes.push(line[bytes.len() % line.len()]);
            }
        };
        let plant = |bytes: &mut Vec<u8>, word: &str| {
            bytes.push(b' ');
            bytes.extend_from_slice(word.as_bytes());
            bytes.push(b' ');
        };
        for (k, &word) in plants.iter().enumerate() {
            fill_to(&mut bytes, (1 + k) * CHUNK + 100);
            plant(&mut bytes, word);
        }
        for (k, &word) in plants.iter().enumerate() {
            fill_to(&mut bytes, (16 + k) * CHUNK - 3);
            plant(&mut bytes, word);
        }
        for (k, &word) in plants.iter().enumerate() {
            fill_to(&mut bytes, (32 + k) * CHUNK + 10);
            bytes.extend_from_slice(" na\u{EF}ve ".as_bytes());
            fill_to(&mut bytes, (32 + k) * CHUNK + 500);
            plant(&mut bytes, word);
        }
        fill_to(&mut bytes, 48 * CHUNK + 100);
        for word in plants {
            plant(&mut bytes, word);
        }
        bytes.push(b'\n');
        assert!(!bytes.len().is_multiple_of(CHUNK), "the input ends past its last whole chunk");
        let kept = Kept::of(&bytes);
        let read = |spans: Vec<Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
        let searches = [
            r"(?i)\btest\b",
            r"(?i)\bdesk\b",
            r"(?i)\b(?:test|desk|zebra)\b",
            "(?i)\\b\u{3BB}\u{3CC}\u{3B3}\u{3BF}\u{3C2}\\b",
            "(?i)\\b(?:caf\u{E9}|test)\\b",
            r"(?i)\b(?:is|test|zebra)\b",
            r"(?i)\bsky\b",
            r"\btest\b",
            r"\b(?:desk|is)\b",
        ];
        let ways = ways();
        for source in searches {
            let search = split(source);
            let found = by_the_bytes(&search, &bytes);
            assert!(found.len() >= 4, "{source} finds {} matches", found.len());
            let mut kept_by = Vec::new();
            for (way, near) in &ways {
                let Some(some) = kept.chunks_by(&search, bytes.len(), &near(&search, &kept, bytes.len())) else {
                    panic!("{source}: {way} gives no chunks");
                };
                assert_eq!(read(search.bytes_in(&bytes, &some)), found, "{source}: the bytes of the chunks {way} keeps");
                assert_eq!(read(search.spans_in(&bytes, &kept.tokens, &some)), found, "{source}: the split over the chunks {way} keeps");
                kept_by.push(some);
            }
            if search.sketched_runs().is_none() && source.contains("test") && !source.contains("is|") {
                assert!(kept_by[6].len() < kept_by[0].len(), "{source}: every spelling keeps {} chunks, every word's run or none {}", kept_by[6].len(), kept_by[0].len());
            }
            let own = if search.sketched_runs().is_some() { "every word's run or none" } else { "every spelling of a stretch, at most 16" };
            let Some(at) = ways.iter().position(|(way, _near)| *way == own) else {
                panic!("{own} is a way");
            };
            assert_eq!(kept.chunks(&search, bytes.len()).as_ref(), Some(&kept_by[at]), "{source}: Split::chunks keeps what {own} keeps");
        }
    }

    /// Words, each with its class: among the most common, from the middle of
    /// the list by count, or seen once.
    type ClassWords = Vec<(&'static str, String)>;

    /// The timing round's words off the tokens of `bytes`: words of three
    /// ASCII letters or more, among the most common, from the middle of the
    /// list by count and seen once, those with no run of three bytes under
    /// `(?i)` and those with one, each with its class; and the most common
    /// word of two letters.
    fn words_by_run(bytes: &[u8], tokens: &[Token]) -> (ClassWords, ClassWords, Option<String>) {
        /// Whether a word of ASCII letters has a run under `(?i)`, where every
        /// letter but k and s folds to its two cases alone.
        fn has_run(text: &[u8]) -> bool {
            text.split(|byte| matches!(byte.to_ascii_lowercase(), b'k' | b's')).any(|part| part.len() >= 3)
        }
        let mut counts: std::collections::HashMap<&[u8], usize> = std::collections::HashMap::new();
        for token in tokens.iter().filter(|token| token.kind == crate::token::TokenKind::Word) {
            let text = &bytes[token.start()..token.end()];
            if text.len() >= 2 && text.iter().all(u8::is_ascii_alphabetic) {
                *counts.entry(text).or_insert(0) += 1;
            }
        }
        let mut by_count: Vec<(&[u8], usize)> = counts.into_iter().collect();
        by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let two = by_count.iter().find(|(text, _count)| text.len() == 2).map(|(text, _count)| String::from_utf8_lossy(text).into_owned());
        let pick = |with_run: bool| -> Vec<(&'static str, String)> {
            let words: Vec<(&[u8], usize)> = by_count.iter().copied().filter(|(text, _count)| text.len() >= 3 && has_run(text) == with_run).collect();
            let once = words.iter().find(|(_text, count)| *count == 1);
            [("common", words.first()), ("middle", words.get(words.len() / 2)), ("rare", once)]
                .into_iter()
                .filter_map(|(class, word)| word.map(|(text, _count)| (class, String::from_utf8_lossy(text).into_owned())))
                .collect()
        };
        (pick(false), pick(true), two)
    }

    /// What a one-word search keeps of an input and costs where `(?i)` leaves
    /// a word with no run, by each way of sketching it, for rounds of timing:
    /// the files `TREX_SPLIT_FIXTURES` names, separated by `;`, each read with
    /// its lex and readings kept, as a lattice keeps them. For the words of
    /// [`words_by_run`], under `(?i)`: each word with no run alone; one of it
    /// and two words with a run; and one of the most common word of two
    /// letters and those two, which no stretch of three bytes sketches. A
    /// file with no word lacking a run, or with fewer than two that have one,
    /// gives no row. The arms: every word's run or none, which gives such a
    /// search no sketch, and it again as the copy; every spelling of a
    /// stretch, at most 16, its flags made in one pass over the chunks; and
    /// the chunks [`Split::chunks`] keeps. Each keeps the chunks and searches
    /// their bytes, its sketch's places and its chunks made inside the time,
    /// in an order the round `TREX_ROUND` names rotates, the median of three
    /// readings in milliseconds. In the first round each arm's spans, by the
    /// bytes of its chunks and by the split over them, are checked against
    /// the search's over the bytes before any time is taken, and the chunks
    /// [`Split::chunks`] keeps against those every spelling, at most 16,
    /// keeps; a line says how many chunks each arm keeps, and a line gives a
    /// hash of the spellings [`Split::chunks`] requests from the sketch and
    /// their count.
    #[test]
    #[ignore = "a timing round, run by name with TREX_SPLIT_FIXTURES naming the files and TREX_ROUND the round"]
    fn where_a_word_with_no_run_is_sketched() {
        let fixtures = match std::env::var("TREX_SPLIT_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_SPLIT_FIXTURES names the files to time: {why}"),
        };
        let round: usize = match std::env::var("TREX_ROUND") {
            Ok(round) => match round.parse() {
                Ok(round) => round,
                Err(why) => panic!("TREX_ROUND is a count, not {round:?}: {why}"),
            },
            Err(why) => panic!("TREX_ROUND names the round: {why}"),
        };
        let read = |spans: Vec<Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
        type Arm = (&'static str, Box<dyn Fn(&Split, &Kept, usize) -> Option<Vec<usize>>>);
        let arms: [Arm; 4] = [
            ("every word's run or none", Box::new(|split: &Split, kept: &Kept, len: usize| kept.chunks_by(split, len, &every_run_or_none(split, &kept.sketch, len)))),
            ("every word's run or none again", Box::new(|split: &Split, kept: &Kept, len: usize| kept.chunks_by(split, len, &every_run_or_none(split, &kept.sketch, len)))),
            ("every spelling of a stretch, at most 16", Box::new(|split: &Split, kept: &Kept, len: usize| kept.chunks_by(split, len, &every_spelling(split, &kept.sketch, len, Some(MOST_SPELLINGS))))),
            ("as Split::chunks keeps them", Box::new(|split: &Split, kept: &Kept, len: usize| kept.chunks(split, len))),
        ];
        for path in fixtures.split(';').filter(|path| !path.is_empty()) {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            let kept = Kept::of(&bytes);
            let count = bytes.len().div_ceil(crate::lattice::CHUNK);
            let (no_run, with_run, two) = words_by_run(&bytes, &kept.tokens);
            // A file whose every word has a run under `(?i)`, as a log of a
            // few words repeated can be, gives no row.
            if with_run.len() < 2 || no_run.is_empty() {
                println!("found\tno rows, {name}\t{} words with no run, {} with one", no_run.len(), with_run.len());
                continue;
            }
            let (first, second) = (&with_run[0].1, &with_run[1].1);
            let mut searches: Vec<(String, String)> = Vec::new();
            for (class, word) in &no_run {
                searches.push((format!("(?i) a {class} word with no run alone, {word}"), format!(r"(?i)\b{word}\b")));
                searches.push((format!("(?i) one of a {class} word with no run and two with one, {word}"), format!(r"(?i)\b(?:{word}|{first}|{second})\b")));
            }
            if let Some(two) = &two {
                searches.push((format!("(?i) one of a word of two letters and two with a run, {two}"), format!(r"(?i)\b(?:{two}|{first}|{second})\b")));
            }
            for (reading, source) in &searches {
                let search = split(source);
                // Each way's spans are checked against the bytes' in the first
                // round, which every build runs.
                if round == 0 {
                    let found = by_the_bytes(&search, &bytes);
                    let mut kept_by: Vec<Vec<usize>> = Vec::new();
                    for (way, arm) in &arms {
                        let Some(some) = arm(&search, &kept, bytes.len()) else {
                            panic!("{reading} over {path}: {way} gives no chunks");
                        };
                        assert_eq!(read(search.bytes_in(&bytes, &some)), found, "{reading} over {path}: the bytes of the chunks {way} keeps");
                        assert_eq!(read(search.spans_in(&bytes, &kept.tokens, &some)), found, "{reading} over {path}: the split over the chunks {way} keeps");
                        println!("found\t{way}: {reading} | chunks kept, {name}\t{} of {count}, {} spans", some.len(), found.len());
                        kept_by.push(some);
                    }
                    assert_eq!(kept_by[3], kept_by[2], "{reading} over {path}: Split::chunks keeps what every spelling of a stretch, at most 16, keeps");
                    let spellings: Vec<Option<Vec<Vec<u8>>>> = search.words[0].iter().map(|word| spellings_of_a_stretch(word, Some(MOST_SPELLINGS))).collect();
                    let mut hasher = std::hash::DefaultHasher::new();
                    std::hash::Hash::hash(&spellings, &mut hasher);
                    let spelled: usize = spellings.iter().flatten().map(Vec::len).sum();
                    println!("found\tas Split::chunks keeps them: {reading} | spellings, {name}\t{:016x}, {spelled} spellings", std::hash::Hasher::finish(&hasher));
                }
                for k in 0..arms.len() {
                    let (way, arm) = &arms[(round + k) % arms.len()];
                    let mut times: Vec<f64> = (0..3)
                        .map(|_reading| {
                            let clock = std::time::Instant::now();
                            let spans = match arm(&search, &kept, bytes.len()) {
                                Some(some) => search.bytes_in(&bytes, &some),
                                None => panic!("{reading}: {way} gives no chunks"),
                            };
                            std::hint::black_box(spans);
                            clock.elapsed().as_secs_f64() * 1e3
                        })
                        .collect();
                    times.sort_by(f64::total_cmp);
                    println!("arm\t{way}: {reading} | kept, then searched by the bytes, {name}\t{:.6}", times[1]);
                }
            }
        }
    }

    /// What making a sketch's chunk map costs a one-word search, for rounds of
    /// timing: the files `TREX_SPLIT_FIXTURES` names, separated by `;`, each
    /// read with its lex and readings kept, as a lattice keeps them. For the
    /// words of [`words_by_run`] with a run and a word the file does not
    /// contain, each alone as written and under `(?i)`, and one of three as
    /// written and under `(?i)`: the chunks kept with the sketch's places
    /// searched again from each chunk's start, one search for each chunk, and
    /// that again as the copy; with the places walked in chunk order, searched
    /// again only once a chunk's start passes the last place found; and by
    /// the sketch's density, as [`Split::chunks`] keeps them, searched from
    /// each chunk's start past [`SEARCHED_PAST`] of the slots and walked at
    /// or under it, the density read inside the time from the count the
    /// sketch kept as it made its places. The sketch's places are made inside
    /// each time. The chunks each keeps are checked against one another
    /// first, and a line gives each search's density, with the time of
    /// reading it alone; the arms come in an order the round `TREX_ROUND`
    /// names rotates, each the median of five readings in milliseconds.
    #[test]
    #[ignore = "a timing round, run by name with TREX_SPLIT_FIXTURES naming the files and TREX_ROUND the round"]
    fn where_a_sketch_s_chunk_map_spends_its_time() {
        let fixtures = match std::env::var("TREX_SPLIT_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_SPLIT_FIXTURES names the files to time: {why}"),
        };
        let round: usize = match std::env::var("TREX_ROUND") {
            Ok(round) => match round.parse() {
                Ok(round) => round,
                Err(why) => panic!("TREX_ROUND is a count, not {round:?}: {why}"),
            },
            Err(why) => panic!("TREX_ROUND names the round: {why}"),
        };
        type ChunksArm<'a> = (&'static str, Box<dyn Fn(&Split) -> Option<Vec<usize>> + 'a>);
        for path in fixtures.split(';').filter(|path| !path.is_empty()) {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            let kept = Kept::of(&bytes);
            let (_no_run, with_run, _two) = words_by_run(&bytes, &kept.tokens);
            let mut words: Vec<(String, String)> = with_run.iter().map(|(class, word)| ((*class).to_string(), word.clone())).collect();
            words.push(("absent".to_string(), "zqxjkvwyzq".to_string()));
            let mut searches: Vec<(String, String)> = Vec::new();
            for (class, word) in &words {
                let upper = word.to_ascii_uppercase();
                searches.push((format!("a {class} word, {word}"), format!(r"\b{word}\b")));
                searches.push((format!("(?i) a {class} word, {word}"), format!(r"(?i)\b{upper}\b")));
            }
            let three: Vec<&str> = words.iter().map(|(_class, word)| word.as_str()).take(3).collect();
            searches.push((format!("one of three, {}", three.join(" ")), format!(r"\b(?:{})\b", three.join("|"))));
            searches.push((format!("(?i) one of three, {}", three.join(" ")), format!(r"(?i)\b(?:{})\b", three.join("|"))));
            let arms: [ChunksArm<'_>; 4] = [
                ("the places searched chunk by chunk", Box::new(|search: &Split| kept.chunks_by_place_search(search, bytes.len()))),
                ("the places searched chunk by chunk again", Box::new(|search: &Split| kept.chunks_by_place_search(search, bytes.len()))),
                ("the places walked in chunk order", Box::new(|search: &Split| kept.chunks_by_walk(search, bytes.len()))),
                ("by density, searched past 0.4", Box::new(|search: &Split| kept.chunks(search, bytes.len()))),
            ];
            for (reading, source) in &searches {
                let search = split(source);
                let chunks: Vec<Option<Vec<usize>>> = arms.iter().map(|(_label, arm)| arm(&search)).collect();
                assert!(chunks.windows(2).all(|pair| pair[0] == pair[1]), "{reading} over {path}: the arms keep different chunks");
                let held = chunks[0].as_ref().map_or_else(|| "no".to_string(), |some| some.len().to_string());
                let places = search.sketched_runs().and_then(|runs| {
                    let runs: Vec<&[u8]> = runs.iter().map(Vec::as_slice).collect();
                    kept.sketch.places_of_any(&runs, 1.0)
                });
                let (density, read_ms) = match &places {
                    Some(places) => {
                        let mut times: Vec<f64> = (0..5)
                            .map(|_reading| {
                                let clock = std::time::Instant::now();
                                std::hint::black_box(places.share_set());
                                clock.elapsed().as_secs_f64() * 1e3
                            })
                            .collect();
                        times.sort_by(f64::total_cmp);
                        (format!("{:.4}", places.share_set()), format!("{:.6}", times[2]))
                    }
                    None => ("no sketch".to_string(), "-".to_string()),
                };
                println!("found\t{reading}, {name}\t{held} of {} chunks kept, density {density}, read in {read_ms} ms", bytes.len().div_ceil(crate::lattice::CHUNK));
                for k in 0..arms.len() {
                    let (label, arm) = &arms[(round + k) % arms.len()];
                    let mut times: Vec<f64> = (0..5)
                        .map(|_reading| {
                            let clock = std::time::Instant::now();
                            std::hint::black_box(arm(&search));
                            clock.elapsed().as_secs_f64() * 1e3
                        })
                        .collect();
                    times.sort_by(f64::total_cmp);
                    println!("arm\t{label}: {reading} | the chunks kept, {name}\t{:.6}", times[2]);
                }
            }
        }
    }

    /// The mark of each token of a line says what the token can contain: a
    /// whole word has the fingerprint of its text under simple case folding,
    /// the same for each of its forms and from 2 up; a token with no word
    /// character has 1; and a token that can hide a word, or that a word
    /// character touches, has 0.
    #[test]
    fn a_column_marks_each_token_by_what_it_can_contain() {
        let input = "foo, FOO Foo bar 10M \"foo bar\" caf\u{e9} CAF\u{c9} \u{24b6}b foo".as_bytes();
        let tokens = crate::lexer::lex(input);
        let column = Column::of(input, &tokens);
        assert_eq!(column.bytes(), 2 * tokens.len());
        assert_eq!(Column::with_slices(input, &tokens).marks(), column.marks(), "a column with slices marks each token the same way");
        let marks = |text: &str| -> Vec<u16> {
            let found: Vec<u16> = tokens.iter().zip(&column.marks).filter(|(token, _mark)| &input[token.start()..token.end()] == text.as_bytes()).map(|(_token, &mark)| mark).collect();
            assert!(!found.is_empty(), "{text:?} is a token of the line");
            found
        };
        let foo = marks("foo");
        assert!(foo[0] >= 2 && foo.iter().all(|&mark| mark == foo[0]), "foo is a whole word each time: {foo:?}");
        assert_eq!(marks("FOO"), [foo[0]], "a form of foo has its fingerprint");
        assert_eq!(marks("Foo"), [foo[0]]);
        let bar = marks("bar");
        assert!(bar[0] >= 2 && bar[0] != foo[0], "bar has a fingerprint of its own");
        let cafe = marks("caf\u{e9}");
        assert!(cafe[0] >= 2, "a whole word past ASCII has a fingerprint");
        assert_eq!(marks("CAF\u{c9}"), cafe, "and so has its form in capitals, the same one");
        assert_eq!(marks(","), [WORDLESS]);
        assert_eq!(marks("\"foo bar\""), [READ], "a quoted string can hide a word");
        assert_eq!(marks("10"), [READ], "a word character touches the number");
        assert_eq!(marks("M"), [READ], "and the word after it");
        assert_eq!(marks("\u{24b6}b"), [READ], "the two word tests read an enclosed letter differently");
        assert_eq!(column.read_whole(), column.marks.iter().filter(|&&mark| mark == READ).count());
        assert_eq!(column.read_whole(), 4);
    }

    /// A one-word search read by a column finds what the walk of every token
    /// finds: over inputs where a word is hidden, touched, past ASCII or next
    /// to bytes past ASCII, and over each of Loghub's logs, for words from
    /// each input's tokens, under `\b`, `-w` and `(?i)` and as one of several,
    /// and for words past ASCII whose forms fold to the same text, among them
    /// the Kelvin sign, a final sigma and an enclosed letter. A fingerprint is
    /// of a folded text, so it names tokens that are not among a search's
    /// words, a word in another case among them, and the bytes set those
    /// aside. A run of words is left to the walk.
    #[test]
    fn a_column_finds_what_the_walk_finds() {
        let mut inputs: Vec<Vec<u8>> = [
            "foo bar foo",
            "say \"foo bar\" and foo",
            "10M M 10 M10 M_ _M foo",
            "foo_bar foo-bar foo.bar foo",
            "caf\u{e9} foo caf\u{e9}foo foo\u{e9} \u{e9}foo foo",
            "foo\u{a0}foo foo \u{24b6}foo foo\u{24b6} foo",
            "FOO Foo foo fOO",
            "caf\u{e9} CAF\u{c9} Caf\u{e9} caf\u{e9}s \u{201c}caf\u{e9}\u{201d} caf\u{e9}\u{2014}foo",
            "key KEY \u{212a}ey \u{212a}EY keys",
            "\u{3c3}\u{3af}\u{3c3}\u{3c5}\u{3c6}\u{3bf}\u{3c2} \u{3a3}\u{38a}\u{3a3}\u{3a5}\u{3a6}\u{39f}\u{3a3} \u{3c3}\u{3af}\u{3c3}\u{3c5}\u{3c6}\u{3bf}\u{3c3}",
            "\u{24b6}\u{24b7} ab \u{24d0}\u{24d1} \u{24b6}b",
            "",
            "foo",
        ]
        .iter()
        .map(|text| text.as_bytes().to_vec())
        .chain([b"foo \xFF foo\xFFbar \xC3 foo".to_vec()])
        .collect();
        inputs.extend(loghub_logs().into_iter().map(|(_path, bytes)| bytes));
        let (mut searches, mut false_hits) = (0, 0);
        for input in &inputs {
            let tokens = crate::lexer::lex(input);
            let columns = [("with its slices", Column::with_slices(input, &tokens)), ("of the tokens alone", Column::of(input, &tokens))];
            let mut words = words_of(input, &tokens, 4);
            words.extend(["foo".to_string(), "zqxjkvwyzq".to_string()]);
            let mut sources: Vec<(String, bool)> = Vec::new();
            for word in &words {
                sources.push((format!(r"\b{word}\b"), false));
                sources.push((format!(r"(?i)\b{}\b", word.to_ascii_uppercase()), false));
                sources.push((word.clone(), true));
            }
            sources.push((format!(r"\b(?:{})\b", words.join("|")), false));
            // An enclosed letter is not a word character to `-w`, which the
            // rule leaves to the bytes, so that word is searched only under
            // `\b`.
            for (word, under_w) in [("caf\u{e9}", true), ("key", true), ("\u{3c3}\u{3af}\u{3c3}\u{3c5}\u{3c6}\u{3bf}\u{3c2}", true), ("\u{24b6}\u{24b7}", false)] {
                sources.push((format!(r"\b{word}\b"), false));
                sources.push((format!(r"(?i)\b{}\b", word.to_uppercase()), false));
                if under_w {
                    sources.push((word.to_string(), true));
                }
            }
            for (source, under_w) in &sources {
                let split = if *under_w { whole_word(source) } else { split(source) };
                let walked = split.spans(input, &tokens);
                for (which, column) in &columns {
                    assert_eq!(
                        split.spans_by_column(input, &tokens, column),
                        Some(walked.clone()),
                        "{source} by the column {which} over {:?}",
                        String::from_utf8_lossy(&input[..input.len().min(80)])
                    );
                    if let Some((_reads, _printed, none_of_them)) = split.column_hits(input, &tokens, column) {
                        false_hits += none_of_them;
                    }
                }
                searches += 1;
            }
        }
        let tokens = crate::lexer::lex(b"foo bar");
        let column = Column::of(b"foo bar", &tokens);
        assert_eq!(split(r"\bfoo\s+bar\b").spans_by_column(b"foo bar", &tokens, &column), None, "a run of words is left to the walk");
        // `\bfoo\b` over `FOO Foo foo fOO` reads four tokens by foo's
        // fingerprint, and three of them are not among its words.
        let line = b"FOO Foo foo fOO";
        let tokens = crate::lexer::lex(line);
        let column = Column::of(line, &tokens);
        assert_eq!(split(r"\bfoo\b").column_hits(line, &tokens, &column), Some((4, 4, 3)));
        assert_eq!(split(r"(?i)\bfoo\b").column_hits(line, &tokens, &column), Some((4, 4, 0)));
        println!("{searches} searches; {false_hits} false hits set aside");
        assert!(searches > 500, "{searches} searches");
        assert!(false_hits > 0, "a fingerprint names a token that is not among a search's words");
    }

    /// A column keeps the token slices of each token it marks 0 that has
    /// more than one: a quoted string's are its quotes, its words and the
    /// space between, and a version's are its numbers and dots. A word slice
    /// has the fingerprint the same word has as a token, and a slice with no
    /// word character has 1. A token of one slice is not sliced, so a number
    /// and a word that touch are each read whole. A search then reads a word
    /// inside the string by its own slice. Each span is what Python's
    /// regular expressions over bytes give:
    /// python -c "import re; s = b'foo bar \"foo bar\" 1.0.2 10M 1 0 2'; print([m.span() for m in re.finditer(rb'\bfoo\b', s)], [m.span() for m in re.finditer(rb'\b1\b', s)], [m.span() for m in re.finditer(rb'\bM\b', s)])"
    /// gives [(0, 3), (9, 12)], [(18, 19), (28, 29)] and [].
    #[test]
    fn a_column_keeps_the_slices_of_the_tokens_it_marks_zero() {
        let line = b"foo bar \"foo bar\" 1.0.2 10M 1 0 2";
        let tokens = crate::lexer::lex(line);
        let texts: Vec<&[u8]> = tokens.iter().map(|token| &line[token.start()..token.end()]).collect();
        let expected: [&[u8]; 16] = [b"foo", b" ", b"bar", b" ", b"\"foo bar\"", b" ", b"1.0.2", b" ", b"10", b"M", b" ", b"1", b" ", b"0", b" ", b"2"];
        assert_eq!(texts, expected, "the line's tokens");
        let column = Column::with_slices(line, &tokens);
        let marks = column.marks();
        let (foo, bar, one, zero, two) = (marks[0], marks[2], marks[11], marks[13], marks[15]);
        assert!([foo, bar, one, zero, two].iter().all(|&mark| mark >= 2), "each whole word has a fingerprint");
        assert_eq!([marks[4], marks[6], marks[8], marks[9]], [READ; 4], "the string, the version, and the number and word that touch");
        assert_eq!(column.slice_marks(4), [WORDLESS, foo, WORDLESS, bar, WORDLESS], "the string's slices");
        assert_eq!(column.slice_marks(6), [one, WORDLESS, zero, WORDLESS, two], "the version's slices");
        assert!(column.slice_marks(8).is_empty() && column.slice_marks(9).is_empty() && column.slice_marks(0).is_empty(), "a token of one slice is not sliced");
        assert_eq!(column.sliced, [4, 6]);
        assert_eq!(column.first, [0, 5]);
        assert_eq!(column.ends, [9, 12, 13, 16, 17, 19, 20, 21, 22, 23], "where each slice ends");
        assert_eq!(column.slices(), 10);
        assert_eq!(column.read_whole(), 2, "the number and the word that touch are the units left to read whole");
        assert_eq!(column.bytes(), 2 * (16 + 10) + 4 * (2 + 2 + 10));
        let read = |spans: Option<Vec<Span>>| spans.map(|spans| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>());
        let tokens_alone = Column::of(line, &tokens);
        assert_eq!(tokens_alone.read_whole(), 4, "with no token sliced the string and the version are read whole too");
        for (source, spans, units, units_of_tokens) in [
            (r"\bfoo\b", vec![(0, 3), (9, 12)], (4, 2, 0), (5, 1, 0)),
            (r"\b1\b", vec![(18, 19), (28, 29)], (4, 2, 0), (5, 1, 0)),
            (r"\bM\b", Vec::new(), (2, 0, 0), (4, 0, 0)),
        ] {
            let split = split(source);
            assert_eq!(by_the_bytes(&split, line), spans, "{source} by the bytes");
            assert_eq!(read(split.spans_by_column(line, &tokens, &column)), Some(spans.clone()), "{source} by the column with its slices");
            assert_eq!(read(split.spans_by_column(line, &tokens, &tokens_alone)), Some(spans), "{source} by the column of the tokens alone");
            assert_eq!(split.column_hits(line, &tokens, &column), Some(units), "{source}: the units read, those by fingerprint, and those that are not among its words");
            assert_eq!(split.column_hits(line, &tokens, &tokens_alone), Some(units_of_tokens), "{source} by the tokens alone");
        }
    }

    /// A column with its slices marks the units that make up the slice cut:
    /// in place of each token for which it keeps slices, the slices that
    /// [`sliced`] gives for the tokens marked 0, span for span, each with the
    /// mark a column of that cut's tokens alone gives it; over lines with
    /// strings, versions, numbers and words past ASCII, and over each of
    /// Loghub's logs.
    #[test]
    fn a_column_with_slices_marks_the_units_of_the_slice_cut() {
        let mut inputs: Vec<Vec<u8>> = [
            "say \"foo bar\" and foo",
            "x = \"foo 'bar foo' 1.0.2\" + 'foo \"bar\" foo'",
            "v1.0.2 1.0.2 10M 3.14 1,000 foo-1.2 foo 1",
            "\"caf\u{e9} foo\" \u{201c}foo bar\u{201d} 'FOO Foo' foo \u{24b6}b-c",
            "\"foo",
            "",
        ]
        .iter()
        .map(|text| text.as_bytes().to_vec())
        .chain([b"foo \xFF \"foo\xFFbar\" \xC3 foo".to_vec()])
        .collect();
        inputs.extend(loghub_logs().into_iter().map(|(_path, bytes)| bytes));
        let (mut units, mut kept) = (0, 0);
        for input in &inputs {
            let tokens = crate::lexer::lex(input);
            let column = Column::with_slices(input, &tokens);
            let cut = sliced(input, &tokens, |at, _token| column.reads_whole(at));
            let of_the_cut = Column::of(input, &cut);
            let (mut spans, mut marks) = (Vec::new(), Vec::new());
            let mut next = 0;
            for (at, token) in tokens.iter().enumerate() {
                if column.sliced.get(next).is_some_and(|&sliced| sliced as usize == at) {
                    let mut start = token.start();
                    for (&end, &mark) in column.ends[column.slices_at(next)].iter().zip(&column.slice_marks[column.slices_at(next)]) {
                        spans.push((start, end as usize));
                        marks.push(mark);
                        start = end as usize;
                    }
                    assert_eq!(start, token.end(), "a token's slices end where it ends");
                    assert_eq!(column.slice_marks(at), &column.slice_marks[column.slices_at(next)]);
                    next += 1;
                } else {
                    assert!(column.slice_marks(at).is_empty());
                    spans.push((token.start(), token.end()));
                    marks.push(column.marks[at]);
                }
            }
            let shown = String::from_utf8_lossy(&input[..input.len().min(80)]);
            assert_eq!(next, column.sliced.len(), "every sliced token is a token of {shown:?}");
            assert_eq!(spans, cut.iter().map(|token| (token.start(), token.end())).collect::<Vec<_>>(), "the units of {shown:?}");
            assert_eq!(marks, of_the_cut.marks(), "the marks of {shown:?}");
            assert_eq!(column.read_whole(), of_the_cut.read_whole(), "the units every search reads whole in {shown:?}");
            units += spans.len();
            kept += column.slices();
        }
        println!("{units} units, {kept} of them slices");
        assert!(kept > 1_000, "{kept} slices kept");
    }

    /// A nested reading replaces a quoted string by the tokens of its inside,
    /// to every depth, and leaves every other token where it is: the cut is
    /// pinned on a short line, and over lines with a string inside a string,
    /// an empty string, an escaped quote and a quote left open, its tokens
    /// are in order, none overlaps, and none is a quoted string left uncut.
    #[test]
    fn a_nested_reading_cuts_a_quoted_string_into_the_tokens_of_its_inside() {
        let spans = |tokens: &[Token]| tokens.iter().map(|token| (token.start(), token.end())).collect::<Vec<_>>();
        let line = b"a \"b c\" d";
        let tokens = crate::lexer::lex(line);
        assert_eq!(spans(&tokens), [(0, 1), (1, 2), (2, 7), (7, 8), (8, 9)]);
        assert_eq!(spans(&nested(line, &tokens)), [(0, 1), (1, 2), (3, 4), (4, 5), (5, 6), (7, 8), (8, 9)]);
        for text in ["say \"foo 'bar baz' 1.0.2\" and \"\" end", "x = \"a \\\" b\" + 'c \"d e\" f'", "\"\"", "\"a\"", "\"foo", "no strings here", ""] {
            let input = text.as_bytes();
            let tokens = crate::lexer::lex(input);
            let inner = nested(input, &tokens);
            assert!(inner.iter().all(|token| crate::lexer::quoted_inside(token).is_none()), "{text:?}: a quoted string that holds anything is cut");
            assert!(inner.windows(2).all(|pair| pair[0].end() <= pair[1].start()), "{text:?}: the tokens are in order and none overlaps");
            assert!(inner.iter().all(|token| token.start() < token.end() && token.end() <= input.len()), "{text:?}: each token is in the input");
            let plain: Vec<(usize, usize)> = spans(&tokens).into_iter().filter(|&(start, end)| !tokens.iter().any(|token| crate::lexer::quoted_inside(token).is_some() && token.start() == start && token.end() == end)).collect();
            assert!(plain.iter().all(|span| spans(&inner).contains(span)), "{text:?}: every other token is where it was");
        }
        let line = b"say \"foo 'bar baz' 1.0.2\" end";
        let inner = nested(line, &crate::lexer::lex(line));
        let texts: Vec<String> = inner.iter().filter(|token| token.is_significant()).map(|token| String::from_utf8_lossy(&line[token.start()..token.end()]).into_owned()).collect();
        assert_eq!(texts, ["say", "foo", "bar", "baz", "1.0.2", "end"], "a string inside a string is cut too");
    }

    /// A sliced token is its token slices, its runs of word characters and of
    /// other bytes, a run of digits a number, another run of word characters
    /// a word and the rest punctuation; a token of one slice, and one not
    /// named, stays itself.
    #[test]
    fn a_sliced_token_is_its_runs_of_word_characters_and_of_others() {
        use crate::token::TokenKind;
        let line = "v 1.0.2 caf\u{e9}-au-lait 10M x".as_bytes();
        let tokens = crate::lexer::lex(line);
        let text = |token: &Token| String::from_utf8_lossy(&line[token.start()..token.end()]).into_owned();
        let every = sliced(line, &tokens, |_place, _token| true);
        let texts: Vec<String> = every.iter().map(text).collect();
        assert_eq!(texts, ["v", " ", "1", ".", "0", ".", "2", " ", "caf\u{e9}", "-", "au", "-", "lait", " ", "10", "M", " ", "x"]);
        let kinds: Vec<TokenKind> = every[2..7].iter().map(|token| token.kind).collect();
        assert_eq!(kinds, [TokenKind::Number, TokenKind::Punct, TokenKind::Number, TokenKind::Punct, TokenKind::Number]);
        let version = match tokens.iter().find(|token| text(token) == "1.0.2") {
            Some(version) => *version,
            None => panic!("1.0.2 is one token of the line"),
        };
        let only = sliced(line, &tokens, |_place, token| token.kind == version.kind);
        assert_eq!(only.len(), tokens.len() + 4, "the version alone is cut, into five slices");
        let untouched = sliced(line, &tokens, |_place, _token| false);
        assert_eq!(untouched.iter().map(text).collect::<Vec<_>>(), tokens.iter().map(text).collect::<Vec<_>>());
        // A token the column does not read whole is one slice, so slicing
        // only those it reads whole gives the cut of every token sliced.
        let column = Column::of(line, &tokens);
        let read_whole = sliced(line, &tokens, |place, _token| column.reads_whole(place));
        assert_eq!(read_whole, every);
    }

    /// Over a finer cut of the input the split finds what the bytes find, by
    /// its walk and by a column of that cut: over a nested reading, over one
    /// with its versions and numbers sliced, over one with every token
    /// sliced, and over the lexer's tokens with every token sliced, which is
    /// what slicing the tokens a column reads whole gives; over lines with
    /// words inside strings, strings inside strings, a quote left open,
    /// versions and numbers, and over each of Loghub's logs.
    #[test]
    fn over_a_finer_cut_the_split_finds_what_the_bytes_find() {
        use crate::token::TokenKind;
        let mut inputs: Vec<Vec<u8>> = [
            "say \"foo bar\" and foo",
            "x = \"foo 'bar foo' 1.0.2\" + 'foo \"bar\" foo'",
            "\"foo\" \"\" \"foo bar \\\" foo\" foo",
            "v1.0.2 1.0.2 10M 3.14 1,000 foo-1.2 foo 1",
            "\"caf\u{e9} foo\" \u{201c}foo bar\u{201d} 'FOO Foo' foo",
            "\"foo",
            "foo\" bar \"foo",
            "{\"foo\": \"bar foo\", \"n\": 1, \"v\": \"1.0.2\"}",
        ]
        .iter()
        .map(|text| text.as_bytes().to_vec())
        .collect();
        inputs.extend(loghub_logs().into_iter().map(|(_path, bytes)| bytes));
        let (mut searches, mut by_column) = (0, 0);
        for input in &inputs {
            let tokens = crate::lexer::lex(input);
            let inner = nested(input, &tokens);
            let numbered = sliced(input, &inner, |_place, token| matches!(token.kind, TokenKind::Version | TokenKind::Number));
            let every = sliced(input, &inner, |_place, _token| true);
            // Slicing only the tokens the column reads whole gives the cut of
            // every token sliced, over the lexer's tokens too.
            let plain = Column::of(input, &tokens);
            let slices = sliced(input, &tokens, |place, _token| plain.reads_whole(place));
            assert_eq!(slices, sliced(input, &tokens, |_place, _token| true), "the slices of the tokens read whole, over {:?}", String::from_utf8_lossy(&input[..input.len().min(80)]));
            let streams = [("nested", inner), ("nested, versions and numbers sliced", numbered), ("nested, every token sliced", every), ("every token sliced", slices)];
            let mut words = words_of(input, &tokens, 4);
            words.extend(["foo".to_string(), "bar".to_string(), "1".to_string(), "zqxjkvwyzq".to_string()]);
            let mut sources: Vec<(String, bool)> = Vec::new();
            for word in &words {
                sources.push((format!(r"\b{word}\b"), false));
                sources.push((format!(r"(?i)\b{}\b", word.to_ascii_uppercase()), false));
                sources.push((word.clone(), true));
            }
            sources.push((format!(r"\b(?:{})\b", words.join("|")), false));
            sources.push((r"\bfoo\s+bar\b".to_string(), false));
            for (source, under_w) in &sources {
                let split = if *under_w { whole_word(source) } else { split(source) };
                let by_bytes = by_the_bytes(&split, input);
                let read = |spans: Vec<Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
                for (cut, stream) in &streams {
                    let shown = String::from_utf8_lossy(&input[..input.len().min(80)]);
                    assert_eq!(read(split.spans(input, stream)), by_bytes, "{source} by the walk over the {cut} cut of {shown:?}");
                    if let Some(found) = split.spans_by_column(input, stream, &Column::of(input, stream)) {
                        assert_eq!(read(found), by_bytes, "{source} by the column over the {cut} cut of {shown:?}");
                        by_column += 1;
                    }
                }
                searches += 1;
            }
        }
        println!("{searches} searches, {by_column} read by a column");
        assert!(searches > 500, "{searches} searches");
        assert!(by_column > 3 * 400, "{by_column} read by a column");
    }

    /// How many lines contain one of `spans`, which are in order and contain
    /// no line feed, so a span's line is its start's.
    fn lines_containing(bytes: &[u8], spans: &[(usize, usize)]) -> usize {
        let mut lines = 0;
        let mut last: Option<usize> = None;
        for &(start, _end) in spans {
            let new_line = match last {
                None => true,
                Some(previous) => bytes[previous..start].contains(&b'\n'),
            };
            lines += usize::from(new_line);
            last = Some(start);
        }
        lines
    }

    /// How many lines of `bytes` contain a match of the split's search, as
    /// grep's raw path reads lines: the line search the search's program
    /// makes, each line it selects read by the search itself where the line
    /// search is not exact, and where the program makes no line search, the
    /// search over each line.
    fn lines_by_the_bytes(split: &Split, bytes: &[u8]) -> usize {
        match crate::byte_search::LineSearch::new(Arc::clone(&split.raw)) {
            Some(mut search) => {
                let exact = search.is_exact();
                let (mut lines, mut at) = (0, 0);
                while let Some((start, end)) = search.next_line(bytes, at) {
                    lines += usize::from(exact || split.raw.find_at(&bytes[start..end], 0).is_some());
                    at = end + 1;
                }
                lines
            }
            None => bytes.split(|&byte| byte == b'\n').filter(|line| split.raw.find_at(line, 0).is_some()).count(),
        }
    }

    /// The searches a timing round runs over a file, each named by its shape:
    /// shape 1 under `\b` for a word of each class, and under `-w` for the
    /// common one; shape 2, one of the class words; shape 3, the most common
    /// two words with spaces between, where `pair` names them, with `\s+`
    /// between under `\b`, and with `[ \t]+` between under `\b` and in
    /// capitals under `(?i)`; and shape 4, the common word in capitals under
    /// `(?i)`.
    fn timed_searches(classes: &[(String, String)], pair: Option<&[String]>) -> Vec<(String, Split)> {
        let mut searches = Vec::new();
        for (class, word) in classes {
            searches.push((format!("shape 1 \\b, {class} word"), split(&format!(r"\b{word}\b"))));
        }
        if let Some((_class, common)) = classes.first() {
            searches.push(("shape 1 -w, common word".to_string(), whole_word(common)));
            searches.push(("shape 4 (?i), common word".to_string(), split(&format!(r"(?i)\b{}\b", common.to_ascii_uppercase()))));
        }
        let words: Vec<&str> = classes.iter().map(|(_class, word)| word.as_str()).collect();
        searches.push(("shape 2, one of the words".to_string(), split(&format!(r"\b(?:{})\b", words.join("|")))));
        if let Some([first, second]) = pair {
            searches.push(("shape 3, the common pair, \\s+ between".to_string(), split(&format!(r"\b{first}\s+{second}\b"))));
            searches.push(("shape 3, the common pair, [ \\t]+ between".to_string(), split(&format!(r"\b{first}[ \t]+{second}\b"))));
            let (first, second) = (first.to_ascii_uppercase(), second.to_ascii_uppercase());
            searches.push(("shape 3 (?i), the common pair, [ \\t]+ between".to_string(), split(&format!(r"(?i)\b{first}[ \t]+{second}\b"))));
        }
        searches
    }

    /// Where a split spends its time over real files, for rounds of timing:
    /// the files `TREX_SPLIT_FIXTURES` names, separated by `;`, each read with
    /// its lex and readings kept, as a lattice keeps them. For words from the
    /// file's own tokens, among the most common, from the middle of the list by
    /// count and seen once, a word the file does not contain, and the most
    /// common two words with spaces between, it times each search
    /// `timed_searches` names in up to seven arms, in an order the round
    /// `TREX_ROUND` names rotates. For spans: the search over the bytes alone;
    /// the split over every token; and for a search of one word, the split
    /// over the chunks its readings keep and the search over those chunks
    /// alone, the reading of the chunks counted in both. For lines, where no
    /// match can contain a line feed, the count of lines containing a match:
    /// grep's line search over the bytes; the split; and for a search of one
    /// word, the search over the chunks kept. Each arm's spans and lines are
    /// checked against the bytes', and a line beside the times says how many
    /// spans and lines there are and how many chunks the readings keep.
    #[test]
    #[ignore = "a timing round, run by name with TREX_SPLIT_FIXTURES naming the files and TREX_ROUND the round"]
    fn where_a_split_spends_its_time() {
        let fixtures = match std::env::var("TREX_SPLIT_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_SPLIT_FIXTURES names the files to time: {why}"),
        };
        let round: usize = match std::env::var("TREX_ROUND") {
            Ok(round) => match round.parse() {
                Ok(round) => round,
                Err(why) => panic!("TREX_ROUND is a count, not {round:?}: {why}"),
            },
            Err(why) => panic!("TREX_ROUND names the round: {why}"),
        };
        type SpansArm<'a> = (&'static str, Box<dyn Fn() -> Vec<(usize, usize)> + 'a>);
        type LinesArm<'a> = (&'static str, Box<dyn Fn() -> usize + 'a>);
        for path in fixtures.split(';').filter(|path| !path.is_empty()) {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            let kept = Kept::of(&bytes);
            let names = ["common", "middle", "once"];
            // A file in which every word repeats has no word seen once, as
            // with a log of repeated records; its other classes are timed.
            let mut classes: Vec<(String, String)> = words_by_class(&bytes, &kept.tokens).into_iter().zip(names).map(|(word, class)| (class.to_string(), word)).collect();
            assert!(!classes.is_empty(), "{path} has a word of three letters or more");
            classes.push(("absent".to_string(), "zqxjkvwyzq".to_string()));
            let pair = runs_by_class(&bytes, &kept.tokens, 2, b" ").into_iter().next();
            let read = |spans: Vec<Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
            let chunks = |split: &Split| match kept.chunks(split, bytes.len()) {
                Some(some) => some,
                None => panic!("a search of one word has chunks"),
            };
            for (search, split) in timed_searches(&classes, pair.as_deref()) {
                // A run of words has no chunks: its match can start chunks
                // before the bytes for which a reading is asked.
                let kept_chunks = kept.chunks(&split, bytes.len());
                let every: [SpansArm<'_>; 2] = [
                    ("spans, the bytes alone", Box::new(|| by_the_bytes(&split, &bytes))),
                    ("spans, the split", Box::new(|| read(split.spans(&bytes, &kept.tokens)))),
                ];
                let in_chunks: [SpansArm<'_>; 2] = [
                    ("spans, the split over the chunks kept", Box::new(|| read(split.spans_in(&bytes, &kept.tokens, &chunks(&split))))),
                    ("spans, the bytes of the chunks kept", Box::new(|| read(split.bytes_in(&bytes, &chunks(&split))))),
                ];
                let mut spans_arms: Vec<SpansArm<'_>> = Vec::from(every);
                if kept_chunks.is_some() {
                    spans_arms.extend(in_chunks);
                }
                let every_line: [LinesArm<'_>; 2] = [
                    ("lines, the bytes alone", Box::new(|| lines_by_the_bytes(&split, &bytes))),
                    ("lines, the split", Box::new(|| lines_containing(&bytes, &read(split.spans(&bytes, &kept.tokens))))),
                ];
                let line_in_chunks: [LinesArm<'_>; 1] = [("lines, the bytes of the chunks kept", Box::new(|| lines_containing(&bytes, &read(split.bytes_in(&bytes, &chunks(&split))))))];
                // A line count from the spans over the whole input is grep's,
                // which reads a line at a time, only where no match contains a
                // line feed: a search whose gap can take one, as `\s+` can, has
                // no lines arms.
                let mut lines_arms: Vec<LinesArm<'_>> = Vec::new();
                if !split.gap_bytes[usize::from(b'\n')] {
                    lines_arms.extend(every_line);
                    if kept_chunks.is_some() {
                        lines_arms.extend(line_in_chunks);
                    }
                }
                let mut spans: Vec<Vec<(usize, usize)>> = Vec::new();
                for k in 0..spans_arms.len() {
                    let (label, arm) = &spans_arms[(round + k) % spans_arms.len()];
                    let clock = std::time::Instant::now();
                    let found = std::hint::black_box(arm());
                    println!("arm\t{label}: {search}, {name}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
                    spans.push(found);
                }
                assert!(spans.windows(2).all(|pair| pair[0] == pair[1]), "{search} over {path}: the spans arms differ");
                let mut lines: Vec<usize> = Vec::new();
                for k in 0..lines_arms.len() {
                    let (label, arm) = &lines_arms[(round + k) % lines_arms.len()];
                    let clock = std::time::Instant::now();
                    let found = std::hint::black_box(arm());
                    println!("arm\t{label}: {search}, {name}\t{:.3}", clock.elapsed().as_secs_f64() * 1e3);
                    lines.push(found);
                }
                assert!(lines.windows(2).all(|pair| pair[0] == pair[1]), "{search} over {path}: the lines arms differ, {lines:?}");
                let held = kept_chunks.map_or_else(|| "no".to_string(), |some| some.len().to_string());
                let holding = lines.first().map_or_else(|| "uncounted".to_string(), usize::to_string);
                println!("found\t{search}, {name}\t{} spans, {holding} lines, {held} of {} chunks kept", spans[0].len(), bytes.len().div_ceil(crate::lattice::CHUNK));
            }
        }
    }

    /// Where a first scan of a raw search of a word, or of a run of two words,
    /// spends its time with nothing kept, for rounds of timing and as the arms
    /// for reading a prefix of the input before a route is chosen, by a count of
    /// the search's first word or by the raw search: the files
    /// `TREX_SPLIT_FIXTURES` names, separated by `;`.
    /// For the searches [`word_searches`] makes of each file, each pass scans a
    /// new input: by the raw search alone, by the split's walk and, for one
    /// word, by its column; and beside them the count of the
    /// first word's bytes in the input's first 64 KiB, 256 KiB and 1 MiB, and
    /// the raw search over each such prefix, finding the matches starting in it,
    /// which a scan going on by the raw search keeps. The arms come in an order
    /// the round `TREX_ROUND` names rotates, and each prints the median of five
    /// passes in milliseconds. The first round says how many spans each search
    /// finds, the same by every route, and what each prefix counts and how many
    /// matches start in it, so a route chosen by a count past a cut can be read
    /// off the rows.
    #[test]
    #[ignore = "a timing round, run by name with TREX_SPLIT_FIXTURES naming the files and TREX_ROUND the round"]
    fn where_a_first_scan_of_a_word_spends_its_time() {
        use crate::route_table::ScanRoute;
        type Arm<'a> = (String, Box<dyn Fn() -> usize + 'a>);
        const PREFIXES: [usize; 3] = [64 << 10, 256 << 10, 1 << 20];
        let fixtures = match std::env::var("TREX_SPLIT_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_SPLIT_FIXTURES names the files to time: {why}"),
        };
        let round: usize = match std::env::var("TREX_ROUND") {
            Ok(round) => match round.parse() {
                Ok(round) => round,
                Err(why) => panic!("TREX_ROUND is a count, not {round:?}: {why}"),
            },
            Err(why) => panic!("TREX_ROUND names the round: {why}"),
        };
        let median_ms = |call: &dyn Fn() -> usize| -> f64 {
            let mut times: Vec<f64> = (0..5)
                .map(|_pass| {
                    let clock = std::time::Instant::now();
                    std::hint::black_box(call());
                    clock.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            times.sort_by(f64::total_cmp);
            times[2]
        };
        for path in fixtures.split(';').filter(|path| !path.is_empty()) {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            for (search, source, first) in &word_searches(&bytes) {
                let pattern = match crate::parse_bytes(source) {
                    Ok(pattern) => pattern,
                    Err(why) => panic!("{source}: {}", why.msg),
                };
                let one_word = matches!(&pattern, crate::ast::Pattern::Raw(raw) if raw.split().is_some_and(|split| split.one_word()));
                let by = |route: ScanRoute| -> Option<Vec<Span>> { crate::engine::scan_by_route(route, &pattern, &crate::lattice::Input::new(&bytes)) };
                let alone = || crate::engine::raw_spans(&pattern, &bytes, 0);
                let Some(want) = alone() else { panic!("{source} is a raw search") };
                let crate::ast::Pattern::Raw(raw) = &pattern else { panic!("{source} is a raw search") };
                let regex = raw.regex();
                // The matches starting in the input's first `head` bytes, by the
                // raw search reading past them only to end a match begun there.
                let raw_head = |head: usize| -> usize {
                    let (mut at, mut found, last) = (0, 0, head.saturating_sub(1));
                    while let Some(m) = regex.find_starting(&bytes, at, last) {
                        assert!(m.end > m.start, "{source} matches no empty span");
                        found += 1;
                        at = m.end;
                    }
                    found
                };
                let mut routes = vec![ScanRoute::Walk];
                if one_word {
                    routes.push(ScanRoute::Column);
                }
                if round == 0 {
                    for &route in &routes {
                        assert_eq!(by(route).as_deref(), Some(want.as_slice()), "{source} over {path} by {route:?}");
                    }
                    let counts: Vec<String> = PREFIXES.iter().map(|&prefix| format!("{} in {} KiB", crate::byte_simd::find_all(&bytes[..prefix.min(bytes.len())], first.as_bytes()).len(), prefix >> 10)).collect();
                    let starts: Vec<String> = PREFIXES.iter().map(|&prefix| format!("{} matches in {} KiB", raw_head(prefix), prefix >> 10)).collect();
                    let first_spans = want.iter().take_while(|span| (span.start as usize) < PREFIXES[0]).count();
                    assert_eq!(raw_head(PREFIXES[0]), first_spans, "{source} over {path}: the matches starting in {} KiB", PREFIXES[0] >> 10);
                    println!("found\t{search}, {name}\t{source}: {} spans in {} bytes; {first}: {}; the raw search: {}", want.len(), bytes.len(), counts.join(", "), starts.join(", "));
                }
                let mut arms: Vec<Arm<'_>> = vec![("the raw search".to_string(), Box::new(move || alone().map_or(0, |spans| spans.len())) as Box<dyn Fn() -> usize + '_>)];
                arms.extend(routes.iter().map(|&route| (format!("{route:?}"), Box::new(move || by(route).map_or(0, |spans| spans.len())) as Box<dyn Fn() -> usize + '_>)));
                for prefix in PREFIXES {
                    let head = &bytes[..prefix.min(bytes.len())];
                    arms.push((format!("a count in {} KiB", prefix >> 10), Box::new(move || crate::byte_simd::find_all(head, first.as_bytes()).len())));
                    arms.push((format!("a raw search of {} KiB", prefix >> 10), Box::new(move || raw_head(prefix))));
                }
                for k in 0..arms.len() {
                    let (label, arm) = &arms[(round + k) % arms.len()];
                    println!("arm\t{label} | {search}, {source}, {name}\t{:.6}", median_ms(arm.as_ref()));
                }
            }
        }
    }

    /// The word searches timed over `bytes`: a word from its own tokens among
    /// the most common, from the middle of the list by count and seen once, a
    /// word it does not contain, and the most common two words with a space
    /// between, each with its name, its source and its first word.
    fn word_searches(bytes: &[u8]) -> Vec<(String, String, String)> {
        let tokens = crate::lexer::lex(bytes);
        let mut searches: Vec<(String, String, String)> = words_by_class(bytes, &tokens)
            .into_iter()
            .zip(["common", "middle", "once"])
            .map(|(word, class)| (format!("a word, {class}"), format!(r"\b{word}\b"), word))
            .collect();
        searches.push(("a word, absent".to_string(), r"\bzqxjkvwyzq\b".to_string(), "zqxjkvwyzq".to_string()));
        if let Some(pair) = runs_by_class(bytes, &tokens, 2, b" ").into_iter().next()
            && let [first, second] = pair.as_slice()
        {
            searches.push(("a run of two words, common".to_string(), format!(r"\b{first}\s+{second}\b"), first.clone()));
        }
        searches
    }

    /// Where a word search's scans by the fixed order spend their time, for
    /// rounds of timing a build against the build before: the files
    /// `TREX_SPLIT_FIXTURES` names, separated by `;`, and the searches
    /// [`word_searches`] makes of each. Each search is timed by a scan through a
    /// new input with nothing kept, with its token reading kept, with its lex
    /// kept and with its lex and the split's column kept, what is kept made
    /// before the timed scan, and by a scan of the bytes. Each prints the median
    /// of three passes in milliseconds, in an order the round `TREX_ROUND` names
    /// rotates. The first round checks every scan against the spans the raw
    /// search finds and says how many.
    #[test]
    #[ignore = "a timing round, run by name with TREX_SPLIT_FIXTURES naming the files and TREX_ROUND the round"]
    fn where_a_word_search_s_scans_spend_their_time() {
        type Keep = fn(&crate::lattice::Input<'_>);
        type Timed<'a> = (&'a str, Box<dyn Fn() -> f64 + 'a>);
        let fixtures = match std::env::var("TREX_SPLIT_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_SPLIT_FIXTURES names the files to time: {why}"),
        };
        let round: usize = match std::env::var("TREX_ROUND") {
            Ok(round) => match round.parse() {
                Ok(round) => round,
                Err(why) => panic!("TREX_ROUND is a count, not {round:?}: {why}"),
            },
            Err(why) => panic!("TREX_ROUND names the round: {why}"),
        };
        // What a scan through an input finds kept before it, made by asking for
        // it and kept where it fits the memory limit.
        let kept: [(&str, Keep); 4] = [
            ("a first scan", |_input| {}),
            ("the readings kept", |input| {
                std::hint::black_box(input.read().scan_tokens());
            }),
            ("the lex kept", |input| {
                std::hint::black_box(input.read().tokens());
            }),
            ("the lex and the column kept", |input| {
                let read = input.read();
                std::hint::black_box(read.tokens());
                std::hint::black_box(read.column());
            }),
        ];
        let median_ms = |pass: &dyn Fn() -> f64| -> f64 {
            let mut times: Vec<f64> = (0..3).map(|_pass| pass()).collect();
            times.sort_by(f64::total_cmp);
            times[1]
        };
        for path in fixtures.split(';').filter(|path| !path.is_empty()) {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(why) => panic!("{path}: {why}"),
            };
            let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
            for (search, source, _first) in &word_searches(&bytes) {
                let pattern = match crate::parse_bytes(source) {
                    Ok(pattern) => pattern,
                    Err(why) => panic!("{source}: {}", why.msg),
                };
                // A scan through a new input kept as `keep` makes it, the scan
                // alone timed, and what it found and kept dropped after.
                let through = |keep: Keep| -> (f64, Vec<Span>) {
                    let input = crate::lattice::Input::new(&bytes);
                    keep(&input);
                    let clock = std::time::Instant::now();
                    let spans = crate::scan_in(&pattern, &input);
                    (clock.elapsed().as_secs_f64() * 1e3, spans)
                };
                let of_bytes = || -> (f64, Vec<Span>) {
                    let clock = std::time::Instant::now();
                    let spans = crate::scan(&pattern, &bytes);
                    (clock.elapsed().as_secs_f64() * 1e3, spans)
                };
                if round == 0 {
                    let Some(want) = crate::engine::raw_spans(&pattern, &bytes, 0) else { panic!("{source} is a raw search") };
                    for (label, keep) in kept {
                        assert_eq!(through(keep).1, want, "{source} over {path}, {label}");
                    }
                    assert_eq!(of_bytes().1, want, "{source} over {path}, a scan of the bytes");
                    println!("found\t{search}, {name}\t{source}: {} spans in {} bytes", want.len(), bytes.len());
                }
                let mut arms: Vec<Timed<'_>> = kept.iter().map(|&(label, keep)| (label, Box::new(move || through(keep).0) as Box<dyn Fn() -> f64 + '_>)).collect();
                arms.push(("a scan of the bytes", Box::new(|| of_bytes().0)));
                for k in 0..arms.len() {
                    let (label, arm) = &arms[(round + k) % arms.len()];
                    println!("arm\t{label} | {search}, {source}, {name}\t{:.6}", median_ms(arm.as_ref()));
                }
            }
        }
    }

    /// One word of each class from the tokens of `bytes`: among the most
    /// common, from the middle of the list by count, and seen once; each of
    /// three letters or more, so a trigram sketch can be asked for it.
    pub(crate) fn words_by_class(bytes: &[u8], tokens: &[Token]) -> Vec<String> {
        let mut counts: std::collections::HashMap<&[u8], usize> = std::collections::HashMap::new();
        for token in tokens.iter().filter(|token| token.kind == crate::token::TokenKind::Word) {
            let text = &bytes[token.start()..token.end()];
            if text.len() >= 3 && text.iter().all(u8::is_ascii_alphabetic) {
                *counts.entry(text).or_insert(0) += 1;
            }
        }
        let mut by_count: Vec<(&[u8], usize)> = counts.into_iter().collect();
        by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let once = by_count.iter().find(|(_text, count)| *count == 1);
        let picked = [by_count.first(), by_count.get(by_count.len() / 2), once];
        picked.into_iter().flatten().map(|(text, _count)| String::from_utf8_lossy(text).into_owned()).collect()
    }

    /// Every file tools/corpus.tsv lists in its text category.
    pub(crate) fn corpus_text_files() -> Vec<std::path::PathBuf> {
        let mut files = Vec::new();
        for line in include_str!("../tools/corpus.tsv").lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
            let fields: Vec<&str> = line.split('\t').collect();
            if let [source, path, _format, "text", ..] = fields.as_slice() {
                files.push(crate::oracle::source_dir(source).join(path));
            }
        }
        files
    }

    /// The searches of shapes 1, 2 and 4 over `words`, each with whether it is
    /// read as grep's `-w` reads it: each word, under `\b` and under `-w`; each
    /// word in capitals under `(?i)`, under `\b` and under `-w`, and under
    /// `(?ia)` with `\b`; and one of the words, as written and in capitals
    /// under `(?i)`, under `\b` and under `-w`.
    fn shape_searches(words: &[String]) -> Vec<(String, bool)> {
        let mut searches = Vec::new();
        for word in words {
            let upper = word.to_ascii_uppercase();
            searches.push((format!(r"\b{word}\b"), false));
            searches.push((word.clone(), true));
            searches.push((format!(r"(?i)\b{upper}\b"), false));
            searches.push((format!("(?i){upper}"), true));
            searches.push((format!(r"(?ia)\b{upper}\b"), false));
        }
        if words.len() > 1 {
            let any = words.join("|");
            let upper = any.to_ascii_uppercase();
            searches.push((format!(r"\b(?:{any})\b"), false));
            searches.push((any, true));
            searches.push((format!(r"(?i)\b(?:{upper})\b"), false));
            searches.push((format!("(?i){upper}"), true));
        }
        searches
    }

    /// What the searches over some files found, and every way the split and
    /// the bytes differed. `by_column` counts the searches a column of the
    /// file's tokens read too, `routed` those scanned through an input by the
    /// split's routes, `left` the searches the rule leaves to the bytes and
    /// `left_spans` the spans the bytes find for them.
    #[derive(Default)]
    struct Sweep {
        files: usize,
        searches: usize,
        by_column: usize,
        routed: usize,
        spans: usize,
        lines: usize,
        kept: usize,
        chunks: usize,
        left: usize,
        left_spans: usize,
        differing: Vec<String>,
    }

    impl Sweep {
        fn add(&mut self, other: Sweep) {
            self.files += other.files;
            self.searches += other.searches;
            self.by_column += other.by_column;
            self.routed += other.routed;
            self.spans += other.spans;
            self.lines += other.lines;
            self.kept += other.kept;
            self.chunks += other.chunks;
            self.left += other.left;
            self.left_spans += other.left_spans;
            self.differing.extend(other.differing);
        }
    }

    /// The searches a sweep runs over one file, each with whether it is read
    /// as grep's `-w` reads it: those the rule reads, each checked against the
    /// bytes, and those it leaves to the bytes.
    struct Searches {
        read: Vec<(String, bool)>,
        left: Vec<(String, bool)>,
    }

    /// `source` as a raw search, with grep's `-w` around it where `under_w`
    /// says.
    fn pattern_of(source: &str, under_w: bool) -> BytePat {
        match crate::bytepat::parse_raw(source.as_bytes()) {
            Ok(pattern) if under_w => crate::posix::whole_word(pattern),
            Ok(pattern) => pattern,
            Err(why) => panic!("{source}: {why}"),
        }
    }

    /// The searches of shapes 1, 2 and 4 over a file: `shape_searches` over
    /// words from its own tokens and a word in none of the files.
    fn shapes_one_two_and_four(bytes: &[u8], tokens: &[Token]) -> Searches {
        let mut words = words_by_class(bytes, tokens);
        words.push("zqxjkvwyzq".to_string());
        words.sort();
        words.dedup();
        Searches { read: shape_searches(&words), left: Vec::new() }
    }

    /// Runs of `length` words from the tokens of `bytes`, each word of three
    /// ASCII letters or more and `joint` the bytes between each two: among the
    /// most common, from the middle of the list by count, and seen once.
    fn runs_by_class(bytes: &[u8], tokens: &[Token], length: usize, joint: &[u8]) -> Vec<Vec<String>> {
        let words: Vec<&Token> = tokens.iter().filter(|token| token.kind == crate::token::TokenKind::Word).collect();
        let mut counts: std::collections::HashMap<Vec<&[u8]>, usize> = std::collections::HashMap::new();
        for window in words.windows(length) {
            let joined = window.windows(2).all(|pair| &bytes[pair[0].end()..pair[1].start()] == joint);
            let texts: Vec<&[u8]> = window.iter().map(|token| &bytes[token.start()..token.end()]).collect();
            if joined && texts.iter().all(|text| text.len() >= 3 && text.iter().all(u8::is_ascii_alphabetic)) {
                *counts.entry(texts).or_insert(0) += 1;
            }
        }
        let mut by_count: Vec<(Vec<&[u8]>, usize)> = counts.into_iter().collect();
        by_count.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let once = by_count.iter().find(|(_texts, count)| *count == 1);
        let picked = [by_count.first(), by_count.get(by_count.len() / 2), once];
        let mut runs: Vec<Vec<String>> = picked.into_iter().flatten().map(|(texts, _count)| texts.iter().map(|text| String::from_utf8_lossy(text).into_owned()).collect()).collect();
        runs.dedup();
        runs
    }

    /// The searches of shape 3 over a file's own runs: two words with spaces
    /// between, among the most common, from the middle of the list and seen
    /// once, each with `\s+` between; the most common two with one space and
    /// with `[ \t]+` too; the most common three words with spaces between; the
    /// most common two joined by a hyphen; and two words in none of the
    /// files. Each run under `\b` and under `-w`, and in capitals under `(?i)`
    /// with each and under `(?ia)` with `\b`.
    fn run_searches(bytes: &[u8], tokens: &[Token]) -> Vec<(String, bool)> {
        let pairs = runs_by_class(bytes, tokens, 2, b" ");
        let mut runs: Vec<(Vec<String>, &str)> = pairs.iter().map(|pair| (pair.clone(), r"\s+")).collect();
        if let Some(common) = pairs.first() {
            runs.push((common.clone(), " "));
            runs.push((common.clone(), r"[ \t]+"));
        }
        runs.extend(runs_by_class(bytes, tokens, 3, b" ").into_iter().take(1).map(|three| (three, r"\s+")));
        runs.extend(runs_by_class(bytes, tokens, 2, b"-").into_iter().take(1).map(|pair| (pair, "-")));
        runs.push((vec!["zqxjkv".to_string(), "wyzqx".to_string()], r"\s+"));
        let mut searches = Vec::new();
        for (words, separator) in &runs {
            let joined = words.join(separator);
            let upper = words.iter().map(|word| word.to_ascii_uppercase()).collect::<Vec<_>>().join(separator);
            searches.push((format!(r"\b{joined}\b"), false));
            searches.push((joined.clone(), true));
            searches.push((format!(r"(?i)\b{upper}\b"), false));
            searches.push((format!("(?i){upper}"), true));
            searches.push((format!(r"(?ia)\b{upper}\b"), false));
        }
        searches
    }

    /// The searches of shape 3 over a file: `run_searches`, and the most
    /// common two words with spaces between, or two in none of the files, with
    /// a class of a space and a no-break space between, under `\b` and under
    /// `-w`, which the rule leaves to the bytes.
    fn shape_three(bytes: &[u8], tokens: &[Token]) -> Searches {
        let pair = match runs_by_class(bytes, tokens, 2, b" ").into_iter().next() {
            Some(pair) => pair,
            None => vec!["zqxjkv".to_string(), "wyzqx".to_string()],
        };
        let past_ascii = pair.join("[ \u{a0}]+");
        Searches { read: run_searches(bytes, tokens), left: vec![(format!(r"\b{past_ascii}\b"), false), (past_ascii, true)] }
    }

    /// The searches `searches_of` gives for the file at `path`, read with its
    /// lex and readings kept. Each search the rule reads: its spans by the
    /// split over the whole input, and for a search of one word over the
    /// chunks its readings keep and by the search over those chunks alone,
    /// against the spans the search finds over the bytes; where a column of
    /// the file's tokens reads the search, its spans by the column with its
    /// token slices and by the column of the tokens alone, each against the
    /// walk's; where the search is not read as `-w` reads it, its spans by
    /// the walk's route and the column's through an input of the file, each
    /// first with nothing kept and then with what the other way kept, against
    /// the bytes', and that the walk's route takes it and the column's takes
    /// it where it names one word; and over each line read alone, as grep
    /// reads lines, whether the split finds a match in it against whether the
    /// search does. Each search the rule leaves to the bytes: that the rule
    /// gives no split for it, and the spans the bytes find.
    fn sweep_file(path: &std::path::Path, searches_of: fn(&[u8], &[Token]) -> Searches) -> Sweep {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(why) => panic!("{}: {why}", path.display()),
        };
        let kept = Kept::of(&bytes);
        let columns = [("with its slices", Column::with_slices(&bytes, &kept.tokens)), ("of the tokens alone", Column::of(&bytes, &kept.tokens))];
        let searches = searches_of(&bytes, &kept.tokens);
        let lines: Vec<&[u8]> = bytes.split(|&byte| byte == b'\n').collect();
        let line_tokens: Vec<Vec<Token>> = lines.iter().map(|line| crate::lexer::lex(line)).collect();
        let read = |spans: Vec<Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
        let mut sweep = Sweep { files: 1, ..Sweep::default() };
        for (source, under_w) in &searches.left {
            let pattern = pattern_of(source, *under_w);
            sweep.left += 1;
            sweep.left_spans += RawMatches::new(&RawRegex::compile(&pattern), &bytes, 0, None).count();
            if Split::of(&pattern).is_some() {
                sweep.differing.push(format!("{}{source} over {}: the rule reads a search it leaves to the bytes", if *under_w { "-w " } else { "" }, path.display()));
            }
        }
        for (source, under_w) in &searches.read {
            let named = format!("{}{source} over {}", if *under_w { "-w " } else { "" }, path.display());
            let Some(split) = Split::of(&pattern_of(source, *under_w)) else {
                sweep.differing.push(format!("{named}: the rule leaves a search it reads to the bytes"));
                continue;
            };
            sweep.searches += 1;
            let by_bytes = by_the_bytes(&split, &bytes);
            sweep.spans += by_bytes.len();
            let walked = read(split.spans(&bytes, &kept.tokens));
            if walked != by_bytes {
                sweep.differing.push(format!("{named}: the split over every token"));
            }
            let mut by_column = false;
            for (which, column) in &columns {
                if let Some(found) = split.spans_by_column(&bytes, &kept.tokens, column) {
                    by_column = true;
                    if read(found) != walked {
                        sweep.differing.push(format!("{named}: the column {which} against the walk"));
                    }
                }
            }
            sweep.by_column += usize::from(by_column);
            if !*under_w {
                sweep.routed += 1;
                let pattern = match crate::parse_bytes(source) {
                    Ok(pattern) => pattern,
                    Err(why) => panic!("{named}: {why:?}"),
                };
                for order in [[ScanRoute::Walk, ScanRoute::Column], [ScanRoute::Column, ScanRoute::Walk]] {
                    let input = crate::lattice::Input::new(&bytes);
                    for route in order {
                        let state = if input.lattice().keeps().tokens { "the lex kept" } else { "nothing kept" };
                        let takes = route == ScanRoute::Walk || split.one_word();
                        match crate::engine::scan_by_route(route, &pattern, &input).map(&read) {
                            Some(found) if found != by_bytes => sweep.differing.push(format!("{named}: the route {route:?} with {state}")),
                            Some(_same) => {}
                            None if takes => sweep.differing.push(format!("{named}: the route {route:?} does not take it")),
                            None => {}
                        }
                    }
                }
            }
            if let Some(some) = kept.chunks(&split, bytes.len()) {
                sweep.kept += some.len();
                sweep.chunks += bytes.len().div_ceil(crate::lattice::CHUNK);
                if read(split.spans_in(&bytes, &kept.tokens, &some)) != by_bytes {
                    sweep.differing.push(format!("{named}: the split over the chunks kept"));
                }
                if read(split.bytes_in(&bytes, &some)) != by_bytes {
                    sweep.differing.push(format!("{named}: the bytes of the chunks kept"));
                }
            }
            for (at, (line, tokens)) in lines.iter().zip(&line_tokens).enumerate() {
                let holds = split.raw.find_at(line, 0).is_some();
                if holds != !split.spans(line, tokens).is_empty() {
                    sweep.differing.push(format!("{named}: line {}", at + 1));
                }
                sweep.lines += usize::from(holds);
            }
        }
        if bytes.len() >= 1 << 20 {
            println!(
                "{}: {} searches, {} spans, {} lines containing a match, {} left to the bytes, {} differing",
                path.display(),
                sweep.searches,
                sweep.spans,
                sweep.lines,
                sweep.left,
                sweep.differing.len()
            );
        }
        sweep
    }

    /// The searches `searches_of` gives, over every text file of the corpus
    /// and each file `TREX_SPLIT_FIXTURES` names, separated by `;`, as
    /// `sweep_file` reads each one, the files shared across the cores. It
    /// prints a line for each file of a mebibyte or more and the counts over
    /// them all, and checks every search against the bytes.
    fn sweep_the_corpora(searches_of: fn(&[u8], &[Token]) -> Searches) {
        let fixtures = match std::env::var("TREX_SPLIT_FIXTURES") {
            Ok(fixtures) => fixtures,
            Err(why) => panic!("TREX_SPLIT_FIXTURES names the campaign files: {why}"),
        };
        let mut files = corpus_text_files();
        assert!(files.len() > 2_000, "{} text files in the corpus manifest", files.len());
        files.extend(fixtures.split(';').filter(|path| !path.is_empty()).map(std::path::PathBuf::from));
        let threads = match std::thread::available_parallelism() {
            Ok(count) => count.get(),
            Err(why) => panic!("the cores this host has: {why}"),
        };
        let total = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|first| {
                    let files = &files;
                    scope.spawn(move || {
                        let mut sweep = Sweep::default();
                        for path in files.iter().skip(first).step_by(threads) {
                            sweep.add(sweep_file(path, searches_of));
                        }
                        sweep
                    })
                })
                .collect();
            let mut total = Sweep::default();
            for worker in workers {
                match worker.join() {
                    Ok(sweep) => total.add(sweep),
                    Err(why) => std::panic::resume_unwind(why),
                }
            }
            total
        });
        println!(
            "{} files, {} searches, {} of them read by the column too, {} scanned through an input by the routes, {} spans, {} lines containing a match, {} of {} chunks kept, {} searches left to the bytes with {} spans, {} differing",
            total.files,
            total.searches,
            total.by_column,
            total.routed,
            total.spans,
            total.lines,
            total.kept,
            total.chunks,
            total.left,
            total.left_spans,
            total.differing.len()
        );
        assert_eq!(total.files, files.len());
        assert!(total.differing.is_empty(), "{} differing:\n{}", total.differing.len(), total.differing.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
    }

    /// Shapes 1, 2 and 4 find what the bytes find, in spans and in lines, over
    /// the corpora, as `sweep_the_corpora` reads them.
    #[test]
    #[ignore = "reads every text file of the corpus and the files TREX_SPLIT_FIXTURES names; run by name"]
    fn shapes_one_two_and_four_find_what_the_bytes_find_over_the_corpora() {
        sweep_the_corpora(shapes_one_two_and_four);
    }

    /// Shape 3 finds what the bytes find, in spans and in lines, over the
    /// corpora, as `sweep_the_corpora` reads them, and the rule leaves to the
    /// bytes each run whose separator is a class with a character past ASCII.
    #[test]
    #[ignore = "reads every text file of the corpus and the files TREX_SPLIT_FIXTURES names; run by name"]
    fn shape_three_finds_what_the_bytes_find_over_the_corpora() {
        sweep_the_corpora(shape_three);
    }
}
