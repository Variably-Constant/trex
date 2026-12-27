//! Case folding: Unicode's simple case folding, one character to one, and its
//! full case folding, one character to one, two or three, both read from one
//! table of the Unicode Consortium's CaseFolding.txt.
//!
//! Each is a map of characters, so the folding of two texts end to end is
//! their foldings end to end. Lowercasing a text is no such map: a capital
//! sigma lowercases to a final sigma at a word's end and to a plain one
//! elsewhere. Two texts are the same up to case where their foldings are
//! equal.
//!
//! Simple folding gives every character one character: `S`, `s` and the long
//! s fold to `s`. Full folding gives some characters two or three: the sharp
//! s folds to `ss`, so a word in capitals equals its spelling with one. The
//! Turkic foldings of the dotted and the dotless i are not read.

mod table;

/// `c` under simple case folding.
#[inline]
#[must_use]
pub(crate) fn simple(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let point = u32::from(c);
    match table::SIMPLE_PAGES.get((point >> table::SIMPLE_ROW_BITS) as usize) {
        Some(&row) if row != 0 => table::SIMPLE_ROWS[usize::from(row) - 1][(point & IN_ROW) as usize],
        _no_character_of_the_run_folds => c,
    }
}

/// The bits of a character that place it in its row of the simple folding.
const IN_ROW: u32 = (1 << table::SIMPLE_ROW_BITS) - 1;

/// The two or three characters `c` folds to under full case folding, where
/// it folds to more than one.
#[inline]
fn longer(c: char) -> Option<&'static str> {
    if c.is_ascii() {
        return None;
    }
    match table::FULL.binary_search_by_key(&c, |&(folds, _)| folds) {
        Ok(at) => Some(table::FULL[at].1),
        Err(_one_character) => None,
    }
}

/// `text` under simple case folding, which for ASCII text is its lowercase.
#[inline]
#[must_use]
pub(crate) fn simple_text(text: &str) -> String {
    if text.is_ascii() {
        return text.to_lowercase();
    }
    simple_text_past_ascii(text)
}

/// [`simple_text`] of a text holding a character past ASCII.
fn simple_text_past_ascii(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    folded.extend(text.chars().map(simple));
    folded
}

/// `text` under full case folding, which for ASCII text is its lowercase.
#[inline]
#[must_use]
pub(crate) fn full_text(text: &str) -> String {
    if text.is_ascii() {
        return text.to_lowercase();
    }
    full_text_past_ascii(text)
}

/// [`full_text`] of a text holding a character past ASCII.
fn full_text_past_ascii(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for c in text.chars() {
        match longer(c) {
            Some(characters) => folded.push_str(characters),
            None => folded.push(simple(c)),
        }
    }
    folded
}

/// The characters of `text` as a lossy reading of UTF-8 gives them, each run
/// of bytes that is no character read as U+FFFD, as
/// [`String::from_utf8_lossy`] reads it.
fn lossy_chars(text: &[u8]) -> impl Iterator<Item = char> + '_ {
    text.utf8_chunks().flat_map(|chunk| {
        let stray = (!chunk.invalid().is_empty()).then_some(char::REPLACEMENT_CHARACTER);
        chunk.valid().chars().chain(stray)
    })
}

/// Whether `a` and `b`, each read as lossy UTF-8, are equal under simple case
/// folding.
#[must_use]
pub(crate) fn simple_eq(a: &[u8], b: &[u8]) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    lossy_chars(a).map(simple).eq(lossy_chars(b).map(simple))
}

/// The characters of `text` as [`lossy_chars`] gives them, each with the number
/// of its bytes.
fn measured_chars(text: &[u8]) -> impl Iterator<Item = (char, usize)> + '_ {
    text.utf8_chunks().flat_map(|chunk| {
        let stray = (!chunk.invalid().is_empty()).then_some((char::REPLACEMENT_CHARACTER, chunk.invalid().len()));
        chunk.valid().chars().map(|c| (c, c.len_utf8())).chain(stray)
    })
}

/// How many bytes at the start of `text` equal `whole` under simple case
/// folding, each read as lossy UTF-8, or `None` where `text` does not start
/// with `whole`.
#[must_use]
pub(crate) fn simple_prefix(text: &[u8], whole: &[u8]) -> Option<usize> {
    if let Some(start) = text.get(..whole.len())
        && start.is_ascii()
        && whole.is_ascii()
    {
        return start.eq_ignore_ascii_case(whole).then_some(whole.len());
    }
    // A character has four bytes at the most, so these bytes have as many
    // characters as `whole` has.
    let near = &text[..text.len().min(whole.len().saturating_mul(4))];
    let mut here = measured_chars(near);
    lossy_chars(whole).try_fold(0, |taken, wanted| {
        here.next().filter(|&(c, _)| simple(c) == simple(wanted)).map(|(_, bytes)| taken + bytes)
    })
}

/// The UTF-8 bytes of the simple case folding of `text`, read as lossy UTF-8.
pub(crate) fn simple_bytes(text: &[u8]) -> impl Iterator<Item = u8> + '_ {
    lossy_chars(text).flat_map(|c| {
        let mut utf8 = [0u8; 4];
        let width = simple(c).encode_utf8(&mut utf8).len();
        utf8.into_iter().take(width)
    })
}

/// The characters with the simple case folding of `c`, in character order
/// and `c` among them, where another character has it.
#[must_use]
pub(crate) fn class(c: char) -> Option<&'static [char]> {
    let folded = simple(c);
    match table::CLASSES.binary_search_by_key(&folded, |&(folds_to, _)| folds_to) {
        Ok(at) => Some(table::CLASSES[at].1),
        Err(_no_other_character) => None,
    }
}

/// Every set of two or more characters with one simple case folding, each in
/// character order.
pub(crate) fn classes() -> impl Iterator<Item = &'static [char]> {
    table::CLASSES.iter().map(|&(_, set)| set)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn every_character() -> impl Iterator<Item = char> {
        (0..=0x10FFFF_u32).filter_map(char::from_u32)
    }

    /// The table is of the Unicode version `char`'s own tables are of, so a
    /// character `char` reads as a letter is one the table can fold.
    #[test]
    fn the_table_is_of_the_unicode_version_of_chars_own_tables() {
        assert_eq!(
            table::UNICODE,
            char::UNICODE_VERSION,
            "pin that version's CaseFolding.txt in tools/fetch_corpus.py and write the table again with tools/case_folding_table.py"
        );
    }

    /// Every character there is folds as the Unicode Consortium's
    /// CaseFolding.txt gives: by its C or S line under simple folding, by its
    /// F or C line under full folding, and to itself where it has no such
    /// line. The file is the corpus source unicode-casefolding, fetched by
    /// `python tools/fetch_corpus.py unicode-casefolding`. Its lines by status,
    /// as `rg -c "^[0-9A-F]+; C; " CaseFolding.txt` counts them and the same
    /// for S and F: 1501, 32 and 105.
    #[test]
    fn every_character_folds_as_unicodes_file_gives() {
        let file = crate::oracle::case_foldings();
        assert_eq!(file.version, table::UNICODE);
        assert_eq!((file.simple.len(), file.full.len()), (1501 + 32, 1501 + 105));
        for c in every_character() {
            let (point, text) = (u32::from(c), c.to_string());
            assert_eq!(simple(c).to_string(), file.simply(&text), "the simple folding of U+{point:04X}");
            assert_eq!(simple_text(&text), file.simply(&text), "the simple folding of the text U+{point:04X}");
            assert_eq!(full_text(&text), file.fully(&text), "the full folding of U+{point:04X}");
        }
    }

    /// Full folding is what Python's `str.casefold` gives, for every
    /// character Python's Unicode version assigns. The oracle is
    /// python_casefold.tsv, written by `python tools/case_folding_oracle.py`
    /// under Python 3.13.7, whose tables are Unicode 15.1.0: it assigns
    /// 287,346 characters and folds 1,530 of them to something else.
    #[test]
    fn full_folding_is_what_pythons_casefold_gives() {
        let python = crate::oracle::python_casefold();
        assert_eq!((python.unicode.as_str(), python.folds.len()), ("15.1.0", 1530));
        let mut read = 0;
        for &(first, last) in &python.assigned {
            for c in (first..=last).filter_map(char::from_u32) {
                let text = c.to_string();
                let folded = match python.folds.get(&c) {
                    Some(folded) => folded,
                    None => &text,
                };
                assert_eq!(&full_text(&text), folded, "the full folding of U+{:04X}", u32::from(c));
                read += 1;
            }
        }
        assert_eq!(read, 287_346);
    }

    /// A character's class is every character with its simple folding in the
    /// Unicode file, and no class where it alone has that folding. The file
    /// folds to 1,502 distinct characters by its C and S lines, as
    /// `rg -o "^[0-9A-F]+; [CS]; ([0-9A-F]+);" -r '$1' CaseFolding.txt | sort -u | wc -l`
    /// counts them.
    #[test]
    fn a_class_is_the_characters_with_one_simple_folding() {
        let file = crate::oracle::case_foldings();
        let mut sets: BTreeMap<char, Vec<char>> = BTreeMap::new();
        for (&c, &folded) in &file.simple {
            sets.entry(folded).or_insert_with(|| vec![folded]).push(c);
        }
        for set in sets.values_mut() {
            set.sort_unstable();
        }
        assert_eq!(sets.len(), 1502);
        for c in every_character() {
            let folded = match file.simple.get(&c) {
                Some(&folded) => folded,
                None => c,
            };
            assert_eq!(class(c), sets.get(&folded).map(Vec::as_slice), "the class of U+{:04X}", u32::from(c));
        }
        let listed: Vec<&[char]> = classes().collect();
        let held: Vec<&[char]> = sets.values().map(Vec::as_slice).collect();
        assert_eq!(listed, held);
    }

    /// Bytes fold as their lossy reading as UTF-8 folds, whether compared,
    /// written out or folded as text: ASCII, text past ASCII, a pair simple
    /// folding joins and lowercase does not, and bytes that are no character.
    #[test]
    fn bytes_fold_as_their_lossy_reading_does() {
        let texts: [&[u8]; 12] = [
            b"",
            b"Cat",
            b"CAT",
            b"cab",
            "\u{3a3}\u{3a3}".as_bytes(),
            "\u{3c3}\u{3c2}".as_bytes(),
            "stra\u{df}e".as_bytes(),
            "STRASSE".as_bytes(),
            "\u{212a}".as_bytes(),
            b"k",
            b"a\xFFb",
            b"A\xC3b",
        ];
        for a in texts {
            let read = String::from_utf8_lossy(a);
            assert_eq!(simple_bytes(a).collect::<Vec<u8>>(), simple_text(&read).into_bytes(), "{a:?}");
            for b in texts {
                let other = String::from_utf8_lossy(b);
                assert_eq!(simple_eq(a, b), simple_text(&read) == simple_text(&other), "{a:?} and {b:?}");
            }
        }
        assert!(simple_eq("\u{3a3}\u{3a3}".as_bytes(), "\u{3c3}\u{3c2}".as_bytes()));
        assert!(simple_eq("\u{212a}".as_bytes(), b"k"));
        assert!(simple_eq(b"a\xFFb", b"A\xC3b"), "each stray byte reads as U+FFFD");
        assert!(!simple_eq("stra\u{df}e".as_bytes(), b"STRASSE"));
    }

    /// The bytes that [`simple_prefix`] gives are the first part of the text that
    /// is equal to the other text, also where a character has more bytes than the
    /// one it folds with.
    #[test]
    fn a_prefix_has_the_bytes_that_fold_to_the_whole() {
        let texts = [
            "",
            "Cat",
            "cat nap",
            "KILO",
            "\u{212a}ilo",
            "stra\u{df}e",
            "\u{3a3}\u{3c2} x",
            "\u{3c3}\u{3c3}",
            "\u{17f}how S",
            "S",
            "\u{e9}t\u{e9}",
        ];
        for text in texts {
            for whole in texts {
                let first = (0..=text.len()).find(|&n| simple_eq(&text.as_bytes()[..n], whole.as_bytes()));
                assert_eq!(simple_prefix(text.as_bytes(), whole.as_bytes()), first, "{text:?} and {whole:?}");
            }
        }
        assert_eq!(simple_prefix(b"a\xFFb", "A\u{fffd}".as_bytes()), Some(2));
    }

    /// `c` under the simple folding read from an index and rows laid out as
    /// the table lays them out, a row holding `1 << bits` characters and the
    /// rows held end to end.
    fn read_from<Entry: Copy + Into<usize>>(index: &[Entry], rows: &[char], bits: u32, c: char) -> char {
        if c.is_ascii() {
            return c.to_ascii_lowercase();
        }
        let point = u32::from(c);
        match index.get((point >> bits) as usize) {
            Some(&row) if row.into() != 0 => rows[((row.into() - 1) << bits) + (point & ((1 << bits) - 1)) as usize],
            _no_character_of_the_run_folds => c,
        }
    }

    /// `text` under the simple folding read through [`read_from`], made as
    /// [`simple_text`] makes the folding of a text past ASCII.
    fn fold_through<Entry: Copy + Into<usize>>(index: &[Entry], rows: &[char], bits: u32, text: &str) -> String {
        let mut folded = String::with_capacity(text.len());
        folded.extend(text.chars().map(|c| read_from(index, rows, bits, c)));
        folded
    }

    /// What a row's size costs a fold of text, for rounds of timing. The
    /// simple folding is laid out at every row size
    /// `tools/case_folding_table.py` weighs, from one character to a row to
    /// every character that folds in one row, an index entry a byte where a
    /// byte numbers the rows and two bytes past that, as the tool lays the
    /// table out. Each layout is held to [`simple`] over every character, and
    /// then folds three texts as [`simple_text`] folds a text past ASCII:
    /// every character there is, in order; the letters case folding joins, in
    /// order; and those letters ordered by their bits reversed, so each is far
    /// from the one before it. A text is folded until as many characters have
    /// been read as eight passes over every character hold, which puts a
    /// timing well past the clock's grain. The sizes are read in an order the
    /// round `TREX_ROUND` names rotates, and each prints its milliseconds.
    #[test]
    #[ignore = "a timing round, run by name with TREX_ROUND naming the round"]
    fn what_a_rows_size_costs_a_fold() {
        let round: u32 = std::env::var("TREX_ROUND").expect("TREX_ROUND names the round").parse().expect("TREX_ROUND is a count");
        let folding: Vec<char> = every_character().filter(|&c| simple(c) != c).collect();
        let last = u32::from(folding[folding.len() - 1]);
        let sizes = u32::BITS - last.leading_zeros() + 1;
        let every: String = every_character().collect();
        let letters: String = classes().flatten().collect();
        let mut by_bits: Vec<char> = letters.chars().collect();
        by_bits.sort_by_key(|&c| u32::from(c).reverse_bits());
        let scattered: String = by_bits.into_iter().collect();
        let texts: [(&str, &str); 3] =
            [("every character", &every), ("the letters case joins, in order", &letters), ("the letters case joins, scattered", &scattered)];
        let read = every.chars().count() * 8;
        for k in 0..sizes {
            let bits = (round + k) % sizes;
            let mut index = vec![0u16; (last >> bits) as usize + 1];
            let mut rows: Vec<char> = Vec::new();
            for &c in &folding {
                let run = u32::from(c) >> bits;
                if index[run as usize] == 0 {
                    let first = run << bits;
                    rows.extend((first..first + (1 << bits)).map(|point| char::from_u32(point).map_or(char::REPLACEMENT_CHARACTER, simple)));
                    index[run as usize] = u16::try_from(rows.len() >> bits).expect("the rows number under 65536");
                }
            }
            let narrow: Vec<u8> = index.iter().map(|&row| row.to_le_bytes()[0]).collect();
            let by_a_byte = (rows.len() >> bits) < 256;
            for c in every.chars() {
                let laid_out = if by_a_byte { read_from(&narrow, &rows, bits, c) } else { read_from(&index, &rows, bits, c) };
                assert_eq!(laid_out, simple(c), "U+{:04X} through rows of {}", u32::from(c), 1u32 << bits);
            }
            for (name, text) in texts {
                let passes = read / text.chars().count();
                let clock = std::time::Instant::now();
                let mut folded = 0;
                for _pass in 0..passes {
                    folded += if by_a_byte { fold_through(&narrow, &rows, bits, text).len() } else { fold_through(&index, &rows, bits, text).len() };
                }
                println!("arm\trows of {}: {name}\t{:.3}", 1u32 << bits, clock.elapsed().as_secs_f64() * 1e3);
                std::hint::black_box(folded);
            }
        }
    }
}
