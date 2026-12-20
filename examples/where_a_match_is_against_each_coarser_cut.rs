//! Where a match is against each cut above the token, counted over real files.
//!
//! Usage: `where_a_match_is_against_each_coarser_cut [--genre NAME] [--lens EXPR]
//! <file>... [--corpus DIR] [--words N] [--rounds N]`
//!
//! A cut groups an input's bytes into units. The lexer cuts bytes into tokens.
//! Each cut above the token is a supertoken layer, a grouping of the same
//! tokens into larger structures: the scan's role units, the lines, the
//! paragraphs, runs of 2, 4, 8 and 16 paragraphs, the whole document, and each
//! layer a lens reading keeps, the records of a table or of a JSON Lines file
//! among them. A match is found at a finer cut, by a raw search over the bytes
//! or by a token pattern over the tokens. This example counts where real
//! matches are against each coarser cut, what a cut keeps of a unit that shows
//! the unit has no match in it, what the readings kept below a layer say of
//! its units once they are joined, and what an answer given in lines or
//! records need not search.
//!
//! # The readings and their cuts
//!
//! Each file is read as a scan reads it, the reading `scan`, with these cuts:
//! `tokens`, one lex of the whole input, whitespace among them; `role units`,
//! the units `@super` reads in a scan, each a run of tokens with one of six
//! roles; `lines`, each line without its line feed; `paragraphs`, each run of
//! lines holding something other than whitespace, as the record unit
//! `paragraph` cuts them; `2 paragraphs`, `4 paragraphs`, `8 paragraphs` and
//! `16 paragraphs`, each run of that many paragraphs in order, from the
//! first's start to the last's end, the last run of a file shorter where the
//! paragraphs do not divide; `document`, the whole input as one unit, as the
//! record unit `file` cuts it; and `chunks`, the 2 KiB grid an input's kept
//! readings are made on. Where the lens expression, `detect` unless `--lens`
//! names another, reads the file through an unwrap lens or through a cut other
//! than `standard`, the file is read through it too, the reading named by its
//! cut: `tokens` are that cut's, `partition` its own role units, and each
//! layer it keeps is a cut under the layer's name, beside `lines`, `document`
//! and `chunks`.
//!
//! The reading `slices` is the scan's with one finer cut below the tokens:
//! `slices`, the tokens with each one every search reads whole cut into its
//! token slices, the runs of word characters and the runs of other bytes
//! inside it, as `trex::split::sliced` cuts them. Above the slices are the
//! scan's own cuts, `tokens` the first. The reading counts the raw searches
//! alone.
//!
//! # The classes
//!
//! For a match and a cut, the unit around the match is the smallest unit of the
//! cut with every byte of the match in it; where the cut has none, the whole
//! input is around it. The parts are the units of the cut directly inside the
//! one around the match. Every match is in exactly one class:
//!
//! - `whole units`: the match is all of the unit around it, or it starts where
//!   a part starts and ends where that part or a later one ends.
//! - `inside one unit`: a unit is around the match, the match is less than all
//!   of it, and no part has a byte of the match.
//! - `across a joint`: two parts or more have a byte of the match, and the
//!   match is not made of whole units.
//! - `over an edge`: one part alone has a byte of the match, and the match is
//!   not that part whole, so it has bytes in no part too.
//! - `outside every unit`: no unit is around the match and no unit has a byte
//!   of it.
//!
//! A cut whose units cover every byte, as a scan's tokens do, has matches of
//! the first three classes alone. The last two are found at a cut that leaves
//! bytes outside its units, as the role units leave the paired brackets and
//! the whitespace between them. A unit's bytes are the cut's own, so a unit
//! atom's match, which runs from the unit's first token to its last, is inside
//! a unit whose bytes start or end with bytes that are no token.
//!
//! # The searches
//!
//! The words of a file are read off its own tokens, among the texts made of
//! word characters: the most common, those from the middle of the list ordered
//! by count, and the first ones seen once or twice, `N` of each sort, 8 unless
//! `--words` says. Two more sorts are words no token spells: `hidden`, the `N`
//! most common runs of word characters inside a token that can hide a word,
//! and `absent`, one word the file does not have. A run of two is two word
//! tokens of ASCII letters with one space between, common, middle or rare.
//! Three more runs are of words not picked for being side by side, the file's
//! first common word and its first rare word of ASCII letters: `common then
//! rare` and `rare then common`; and its first two common words of ASCII
//! letters, `common then common`. A file may hold any of them nowhere.
//! Each search belongs to a family:
//!
//! - raw searches, the four shapes a split reads: `raw word`, `\bW\b`; `raw one
//!   of three`, `\b(?:A|B|C)\b`; `raw run of two`, `\bA\s+B\b`; and each under
//!   `(?i)`. And `raw run of two, one space`, `\bA B\b`, a run whose separator
//!   takes no line feed.
//! - token patterns: `token word`, `"W"`; `token case orbit`,
//!   `(?orbit:case "W")`; `token run of two`, `"A" "B"`; the kind atoms `\W`,
//!   `\N`, `\Q` and `\P`; a bracket group, `\B`; and the role unit anchors,
//!   `@super \W`, and for each role of text `@super:ROLE \W`, `@super:ROLE \N`
//!   and `@super:ROLE "W"` with the most common word. A lens reading adds
//!   `\{record}` and `\{member}` and the anchors `@super:record \W` and
//!   `@super:member \W` where it has such units.
//!
//! Spans are the engines' own. In the `scan` reading, before anything is
//! counted, each raw search's spans are compared with the spans its split
//! gives from the tokens, and for each word the raw matches that are one whole
//! token are compared with the token pattern's matches that no word character
//! touches, with and without folding. A search or a pair that differs is
//! printed under `checked` with the first span that differs, and the counts
//! are of the engines' spans as given.
//!
//! # What shows a unit has no match in it
//!
//! A unit holds a match where every byte of the match is in the unit. A ruling
//! says a unit holds no match of a search by what the cut keeps of the unit,
//! with no byte inside the unit read:
//!
//! - `length`: the unit has fewer bytes than the search's shortest match.
//! - `role`: the search names a role with `@super:ROLE` or as a unit atom, no
//!   other cut of the reading has a unit of that role, and the unit has another
//!   role. A search that names no role rules out no unit by role.
//! - `fold`: what the unit's fold says. A member of a JSON text is ruled out
//!   for a raw search of whole words where its fold says its value is a
//!   number, `true`, `false` or `null`, no such literal has room for one of the
//!   search's words, and the search finds nothing in the member's name as
//!   written. No other fold rules a unit out: a record's, a container's and a
//!   table member's fold hold counts, a line, a path and a column's name, and
//!   none of those says what text the unit has.
//!
//! Beside the units a ruling rules out are the units that hold no match, which
//! no ruling can exceed, and the units ruled out that hold a match, 0 for a
//! ruling that is sound.
//!
//! # What the readings kept below a layer say of its units
//!
//! Two readings of a plain input are made below every layer. The token column
//! is a mark of two bytes for each token: 0 for a token a search has to read,
//! 1 for a token with no word character, and from 2 up a fingerprint of a
//! whole word's text under simple case folding. The chunk readings are, for
//! each 2 KiB chunk, the token kinds and a filter of the token texts, the byte
//! values and the trigram sketch. A unit's reading is their join over the
//! unit, and for a raw search of one word, or of one of several, the two give
//! four rulings in the `scan` reading:
//!
//! - `marks`: the join of the column's marks over the unit's tokens. A
//!   token's reach is the bytes from the end of the token before it to its own
//!   end, and a unit's tokens are those whose reach has a byte in the unit. The
//!   unit is ruled out where none of them has the mark 0 or a fingerprint of
//!   one of the search's words, and the unit's bytes after the last token hold
//!   no word character and no byte past ASCII.
//! - `chunks`: the unit is ruled out where the split keeps none of the chunks
//!   the unit has a byte in, by the chunk readings alone.
//! - `marks and chunks`: each whole chunk inside the unit is read by its chunk
//!   reading, and the unit's bytes outside those chunks by the marks of their
//!   tokens. A unit with no whole chunk inside it is ruled as `marks` rules it.
//! - `marks or chunks`: the unit is ruled out where `marks` rules it out or
//!   `chunks` does, which is what the two readings say together.
//!
//! The reading `slices` has a column of the same marks made over the slices,
//! a mark for each slice, and the four rulings read that column there: a
//! word inside a token every search reads whole has a mark of its own in it.
//!
//! A search of a run of two words, `\bA\s+B\b`, has none of the four of its
//! own: the column marks no tokens for a run, and its match can start chunks
//! before the bytes a reading is asked for. Its row `no reading` says 0 ruled
//! out. In a match of it whitespace comes after `A` and before `B`, so the
//! match begins with a match of `\bA\b` and ends with a match of `\bB\b`
//! under the same flags, and the one-word rulings of its two words give it
//! six more: `first word marks`, `first word chunks` and `first word marks or
//! chunks` rule a unit out where that ruling rules it out for `\bA\b`, and
//! `both words marks`, `both words chunks` and `both words marks or chunks`
//! where it rules the unit out for `\bA\b` or for `\bB\b`.
//!
//! These rulings are counted three ways, in a cut whose units are apart:
//! by the units that hold a match, by the units a match starts in, and by the
//! units a match has a byte in. A word that starts in one chunk and ends in
//! the next is held by neither chunk and starts in the first. A ruling by the
//! first word is of the units a match starts in, and a one-word ruling is
//! too. A ruling by both words is of the units that hold a whole match: a
//! unit a run starts in and leaves before its second word is one it may rule
//! out.
//!
//! # The joints of a run of two words
//!
//! A match that is not inside one unit is at a joint, and is settled there by
//! a check at the token cut. In a cut whose units are apart, a joint is the
//! place between two units next to each other, with the bytes between them. A
//! cut's units are those that hold a byte, so between two lines the bytes are
//! the line feed and those of the empty lines between them; between two
//! paragraphs, or two runs of paragraphs, the blank lines with their line
//! feeds; between two role units whitespace, a line end, a paired bracket or
//! a `;`; between two chunks, two tokens or two slices no byte, or the bytes
//! in no token. The bytes before the first unit and after the last are a
//! joint where there are any, and the document has none. A match is at a
//! joint where it has a byte between the joint's two units, or a byte in each
//! of them.
//!
//! The check of a joint reads the marks of the tokens at it, in the reading
//! `slices` those of the slices. Among the tokens that are a whole word or
//! one every search reads, take two next to each other with such bytes
//! between them. The joint passes to the token cut where the earlier is read
//! by the one-word search of the run's first word, the later by that of its
//! second, and the tokens between the two hold bytes of the run's separator
//! alone. It passes too where a token every search reads has a byte between
//! the two units or a byte in each, and where a word character or a byte
//! past ASCII after the last token is between the two units or in the unit
//! after them. Every other joint is ruled out. The separator's bytes are
//! those the raw search of the separator's one character finds: `\s` takes a
//! line feed and a space does not, so a run with `\s+` can be at a line's
//! joint and a run with one space cannot. The tokens at a joint are read off
//! the places the join keeps for the joint's two units, so one pass of the
//! check reads the joints and no token away from one.
//!
//! So a run of two words is ruled on in two parts: its units by both words'
//! marks, which is sound for a match inside one unit, and its joints by the
//! check, which is for every other match.
//!
//! The check need not read every joint. The join over a cut says, with no
//! token at a joint read, whether the two units beside a joint leave room for
//! a run that crosses it: the unit before it holds a token the first word's
//! search reads, or whitespace alone, and the unit after it one the second
//! word's search reads, or whitespace alone; or a token between the two units
//! is one either search reads. A joint with a token between its units that
//! holds another byte than whitespace, and that neither search reads, has
//! room only for a match that starts or ends in a token reaching into those
//! bytes. The joints with room are counted beside all the joints, with the
//! matches at a joint that are at no joint with room that passes the check,
//! 0 where reading the joints with room alone loses no match.
//!
//! # A run searched by a cut's units, three ways
//!
//! Each way is a whole search, from the kept readings to the spans, and is
//! held to the raw search's spans before it is timed. The join's marks rule
//! the units, the column's marks check the joints, and the raw search reads
//! what is left. A word's marks are taken from the column before the timing:
//! 0 and the word's own.
//!
//! - `first word`: the units the first word's marks keep are searched, each
//!   run of them from its start, the search reading on past the run's end as
//!   far as a match that starts before it can go: over the word at the end,
//!   the whitespace after it and the word after that. No joint is checked.
//! - `form, every joint`: the record's form. The units both words' marks keep
//!   are searched inside themselves, every joint is checked, and the search
//!   reads on through a joint that passes, from the last word before it where
//!   the unit before it is not kept.
//! - `form, joints with room`: the same with the check made at the joints
//!   with room alone.
//!
//! They are timed in the same rounds as the raw search over the whole file,
//! the raw search a second time, which says how far apart two times of one
//! search are, one copy of the file's bytes, and the raw search in the two
//! other forms a scan's table can choose for it, `trex::engine::scan_by_route`
//! with `Waiting`, which looks for the second word once the threads begun at
//! a start have read past the first, and with `EveryRun`, which looks for it
//! from the first start; each form is held to the raw search's spans first.
//! A form that reads as the plain search does, as where the second word is
//! no run the search keeps, is the plain search and is timed as it; the rows
//! count the files where each form reads apart.
//! In a round each runs once, the one a round starts with moving on by one
//! each round. A cut with a word between two of its units is searched whole
//! by each way.
//!
//! # A word searched by a cut's units
//!
//! A raw search of one word, `\bW\b`, is searched the first way too: the
//! units the word's marks keep are searched, each run of them from its start,
//! the search reading on past the run's end, from the kept readings to the
//! spans, held to the raw search's spans and then timed in the same rounds as
//! the raw search over the whole file, the raw search again and one copy of
//! the bytes. The first raw word of each sort of a reading is timed so.
//!
//! # The answer's cut
//!
//! An answer given in lines, in records, or as a yes or a no needs one match a
//! unit and no spans. For an answer cut and a cut a search is split against, an
//! answer unit holding a match is proved where one of its matches is `whole
//! units` against the split cut, and is found by other matches alone
//! otherwise. Against `tokens`, a raw search's other matches are the hidden
//! ones, inside a token or across a joint, and the bytes of the tokens that can
//! hide a word are counted, with those among them in proved units, which the
//! answer need not search. A token can hide a word where it has a word
//! character and either another character or a word character touching it.
//! The bytes of each proved unit after its first proving match are counted
//! too: an answer in that cut need not read them. The answer cuts of the
//! `scan` reading are the lines, the paragraphs, each run of paragraphs and
//! the document, the last for a yes or a no.
//!
//! # The rows
//!
//! Tab-separated, the first cell naming the row; each is counted over the
//! files of a genre, which `--genre` names for the files after it and which is
//! a file's name up to its first `_` otherwise. `--corpus DIR` reads every file
//! tools/corpus.tsv lists in its text category under `DIR`. Such a file's genre
//! is its type where the corpus has 16 files of the type or more, and `other`
//! where it has fewer.
//!
//! - `reading`: how many files of a genre each lens read, by the path it took
//!   or why it refused.
//! - `cut`: a cut's units, those with no byte, those inside another and those
//!   overlapping another without being inside it; the bytes in its units and
//!   the bytes outside them that are no whitespace; the significant tokens in a
//!   unit, outside every unit and across a unit's edge; the units holding a
//!   line feed; its roles and its folds; and the 2 KiB chunks a unit of each
//!   role starts in.
//! - `size`: a cut's units beside the significant tokens; the bytes kept for
//!   them, a token and a role unit at the size the crate keeps one, a line at
//!   the 8 bytes of its start, and a paragraph, a run of paragraphs and the
//!   document at the 16 bytes of a start and an end; its fold records; and the
//!   milliseconds to build it beside a lex's: the lex for a scan's tokens, the
//!   role unit pass, the pass that finds the line feeds, the pass that cuts
//!   the paragraphs, the pass that groups them into runs, for a lens reading
//!   the whole reading at its `tokens`, and for the reading `slices` the pass
//!   that slices the tokens at its `slices`.
//! - `kept`: the readings a scan makes below every layer, each with its bytes
//!   and the milliseconds to make it: the token column out of the lexed
//!   tokens, and the scan's token reading, the byte values and the trigram
//!   sketch, each by the function an input's lattice makes it with.
//! - `sliced`: what the reading `slices` makes below every layer: the tokens,
//!   their slices, the bytes of the slices' column, and the milliseconds of
//!   the pass that slices the tokens every search reads whole and of the pass
//!   that makes the column out of the slices, beside a lex's.
//! - `join` and `joins`: for each cut of the `scan` reading above the tokens
//!   and each cut of the reading `slices` above the slices, what joining the
//!   column's marks over each unit's tokens keeps and costs, by genre and
//!   then over every genre: the units, the token places read, the
//!   distinct marks kept over every unit, the bytes they take at two bytes a
//!   mark and four a unit, the units holding a token with the mark 0, which no
//!   search rules out by its marks, and the milliseconds one pass takes that
//!   finds each unit's tokens and gathers their distinct marks, beside a
//!   lex's. Then the units with a whole chunk inside them, the whole chunks
//!   inside them, and over those units the mean share of the bits set in the
//!   join of those chunks' text filters and the mean chance that the joined
//!   filter passes a text it was not given, which is that share to the power
//!   of the filter's probes.
//! - `class`, `share` and `genre`: the matches in each class, by cut, genre,
//!   family and sort; then by family and sort over every genre; then by genre
//!   over the raw searches and over the token patterns.
//! - `example`: the bytes around the first match of each class.
//! - `held`: for each role of a cut, its units and those holding a match.
//! - `rule` and `rules`: for each ruling, the units, those ruled out, those
//!   holding no match, the ruled out that hold a match, and, over the units
//!   with no unit around them, the bytes in units, in units ruled out and in
//!   units holding no match. Then, for a ruling of the kept readings, the
//!   units no match starts in, the units no match has a byte in, the ruled
//!   out that a match starts in and the ruled out that a match has a byte in.
//! - `joint` and `joints`: for a run of two words and each cut of the `scan`
//!   reading and of the reading `slices`, the units, those both words' marks
//!   rule out and those among them that hold a whole match; the joints, those
//!   the check passes to the token cut, those a match is at and those among
//!   them that the check rules out; the matches, with those at a joint; and
//!   the joints with room, those among them the check passes, and the matches
//!   at a joint that are at no joint with room that passes.
//! - `jointcost`: for each cut and for the four runs of a file that the
//!   `form` rows take, named there: the joints, the tokens that are
//!   a whole word or one every search reads, and the milliseconds of one pass
//!   of the check over every joint, of one pass of the check over the joints
//!   with room, and of one pass that rules the units by both words' marks,
//!   beside the pass that joins the marks, a lex, and the raw search of the
//!   run over the file's bytes.
//! - `form` and `forms`: for each cut above the tokens and for four runs of
//!   a file, its first, its first of a common word before a rare one, its
//!   first of a rare word before a common one and its first of two common
//!   words: the spans, the cut's gaps that hold a word, and the milliseconds
//!   of the raw search, of the raw search again, of one copy of the bytes, of
//!   the search by each of the three ways, and of the raw search waiting and
//!   looking for every run, by genre and then over every genre.
//! - `word` and `words`: for each cut above the tokens and for the first raw
//!   word of each sort of a file: the spans, and the milliseconds of the raw
//!   search, of the raw search again, of one copy of the bytes, and of the
//!   search by the units the word's marks keep, by genre and then over every
//!   genre.
//! - `counts`: for each reading, the marks of its column, the bytes a count
//!   for each of the 65,536 marks takes, and the milliseconds of one pass
//!   that counts them, beside the lexes'.
//! - `answer` and `answers`: the answer units, those holding a match, those
//!   proved, those found by other matches alone, the matches in no one answer
//!   unit, the bytes that can hide a word, and the bytes after a unit's first
//!   proving match.
//! - `checked`: the searches equal to their split, those the split leaves to
//!   the bytes, the word pairs equal on the token cut, the matches with no
//!   byte, the rule rows with the units ruled out that hold a match over all
//!   of them, the units ruled out that a match starts in over the rulings but
//!   those by both words of a run, the joint rows with the units both words'
//!   marks rule out that hold a whole match, the joints a match is at that
//!   the check rules out and the matches of a run whose separator holds a
//!   byte other than the bytes read for it, the matches at a joint that are
//!   at no joint with room that passes, the searches of a run by a cut's
//!   units that give the raw search's spans and each that differs, the raw
//!   searches of one word whose
//!   spans by the column are their split's, for the reading `slices` the
//!   searches equal to their split read over the slices, those the split
//!   leaves to the bytes and those of one word whose spans by the slices'
//!   column are their split's, each pattern a reading refused, the
//!   searches whose spans came out of order, the spans that start before the
//!   span before them ends, which are counted as the engine gives them, each
//!   raw search whose split differs, and each word pair that differs on the
//!   token cut.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use trex::byte_search::{GramSketch, RawRegex};
use trex::json::{Fold as JsonFold, Kind as JsonKind};
use trex::lattice::tokens::{TEXT_BITS, TEXT_PROBES, TokenPresence};
use trex::lattice::{CHUNK, Present, Pyramid};
use trex::records::RecordUnit;
use trex::route_table::ScanRoute;
use trex::split::{Column, Split, WordTest};
use trex::supertoken::{Folds, Role, SuperToken, UnitFold};
use trex::token::{Token, TokenKind};

/// How many words of each sort a file gives where `--words` names no count.
const WORDS: usize = 8;

/// How many paragraphs each run of paragraphs holds, a cut for each count.
const RUNS: [usize; 4] = [2, 4, 8, 16];

/// The rulings the kept readings give a raw search of one word.
const JOINED: [&str; 4] = ["marks", "chunks", "marks and chunks", "marks or chunks"];

/// The rulings the one-word readings of its two words give a raw search of a
/// run of two words: three by the first word alone, then three by both.
const RUN_OF_TWO: [&str; 6] =
    ["first word marks", "first word chunks", "first word marks or chunks", "both words marks", "both words chunks", "both words marks or chunks"];

/// The mark the token column gives a token with no word character.
const WORDLESS: u16 = 1;

/// How many times a build is timed where `--rounds` names no count.
const ROUNDS: usize = 3;

/// How many bytes either side of a match an example shows.
const AROUND: usize = 24;

/// The mark of a unit with no unit around it, and of a member with no name read.
const NONE: u32 = u32::MAX;

/// One more than the largest role code, so an array has a place for each role
/// and one for no role.
const ROLES: usize = 42;

/// What each corpus file is, as the corpus sources say.
const MANIFEST: &str = include_str!("../tools/corpus.tsv");

/// The fewest files of one type the corpus holds for the type to be a genre of
/// its own; the files of every other type are counted together.
const GENRE_FILES: usize = 16;

/// The class of a match against a cut.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Class {
    Whole,
    Inside,
    Joint,
    Edge,
    Outside,
}

impl Class {
    const ALL: [Class; 5] = [Class::Whole, Class::Inside, Class::Joint, Class::Edge, Class::Outside];

    fn name(self) -> &'static str {
        match self {
            Class::Whole => "whole units",
            Class::Inside => "inside one unit",
            Class::Joint => "across a joint",
            Class::Edge => "over an edge",
            Class::Outside => "outside every unit",
        }
    }
}

/// Say `why` on the standard error and end with exit status 2.
fn stop(why: &str) -> ! {
    eprintln!("where_a_match_is_against_each_coarser_cut: {why}");
    std::process::exit(2);
}

/// The first of `count` places, in order, where `before` does not hold.
fn first_not(count: usize, before: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = low + (high - low) / 2;
        if before(middle) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

/// The character whose UTF-8 form starts at `at` of `bytes`, and how many bytes
/// it takes, where a whole well-formed one starts there.
fn char_at(bytes: &[u8], at: usize) -> Option<(char, usize)> {
    let lead = *bytes.get(at)?;
    let (width, bits) = match lead {
        0x00..=0x7F => return Some((char::from(lead), 1)),
        0xC2..=0xDF => (2, u32::from(lead & 0x1F)),
        0xE0..=0xEF => (3, u32::from(lead & 0x0F)),
        0xF0..=0xF4 => (4, u32::from(lead & 0x07)),
        _not_a_lead_byte => return None,
    };
    let tail = bytes.get(at + 1..at + width)?;
    if !tail.iter().all(|&byte| byte & 0xC0 == 0x80) {
        return None;
    }
    let point = tail.iter().fold(bits, |point, &byte| (point << 6) | u32::from(byte & 0x3F));
    char::from_u32(point).filter(|c| c.len_utf8() == width).map(|c| (c, width))
}

/// The character whose UTF-8 form ends at `at` of `bytes`, where a whole one does.
fn char_before(bytes: &[u8], at: usize) -> Option<char> {
    (1..=4.min(at)).find_map(|width| match char_at(bytes, at - width) {
        Some((c, taken)) if taken == width => Some(c),
        _no_character_ends_here => None,
    })
}

/// Whether `c` is a word character to a raw search's `\b`.
fn word_char(c: char) -> bool {
    WordTest::Boundary.holds(c)
}

/// Whether `text` is well-formed and every character of it is a word character.
fn is_word(text: &[u8]) -> bool {
    let mut at = 0;
    while at < text.len() {
        match char_at(text, at) {
            Some((c, width)) if word_char(c) => at += width,
            _not_a_word_character => return false,
        }
    }
    !text.is_empty()
}

/// Whether a word character touches `start..end` of `bytes` on either side.
fn touched(bytes: &[u8], start: usize, end: usize) -> bool {
    char_before(bytes, start).is_some_and(word_char) || char_at(bytes, end).is_some_and(|(c, _width)| word_char(c))
}

/// Whether the token `start..end` can hide a word of a raw search: it has a
/// word character, and another character too or a word character touching it.
fn hides(bytes: &[u8], start: usize, end: usize) -> bool {
    let (mut word, mut other) = (false, false);
    let mut at = start;
    while at < end {
        match char_at(bytes, at) {
            Some((c, width)) if at + width <= end => {
                if word_char(c) {
                    word = true;
                } else {
                    other = true;
                }
                at += width;
            }
            Some(_cut_by_the_edge) => {
                other = true;
                at = end;
            }
            None => {
                other = true;
                at += 1;
            }
        }
    }
    word && (other || touched(bytes, start, end))
}

/// The bytes around `start..end` of `bytes`, the span itself in brackets.
fn around(bytes: &[u8], start: usize, end: usize) -> String {
    let low = start.saturating_sub(AROUND);
    let high = (end + AROUND).min(bytes.len());
    let shown = (end - start).min(4 * AROUND);
    format!(
        "{:?} [{:?}] {:?}",
        String::from_utf8_lossy(&bytes[low..start]),
        String::from_utf8_lossy(&bytes[start..start + shown]),
        String::from_utf8_lossy(&bytes[end..high])
    )
}

/// The label of the role with code `code`, `none` for 0.
fn role_label(code: usize) -> &'static str {
    Role::ALL.iter().find(|role| role.code() as usize == code).map_or("none", |role| role.label())
}

/// A cut of an input: its units that hold a byte, ordered by where they start,
/// a unit before every unit inside it.
struct Cut {
    name: String,
    units: Vec<(usize, usize)>,
    /// Each unit's role as [`Role::code`] gives it, 0 for a unit with none.
    roles: Vec<u8>,
    /// Each unit's place among the units the cut was made from, which is its
    /// fold's place too.
    source: Vec<u32>,
    /// The unit around each unit, `NONE` where there is none. Empty for a cut
    /// whose units do not nest.
    around: Vec<u32>,
    /// For a cut whose units nest: where each unit's parts are in `parts`, and
    /// the whole input's parts last.
    ranges: Vec<(u32, u32)>,
    parts: Vec<u32>,
    /// The units' byte counts, ascending.
    lengths: Vec<u32>,
    /// The byte counts of the units with no unit around them, ascending, and
    /// for each count of them the bytes of that many of the shortest.
    outer_lengths: Vec<u32>,
    outer_sums: Vec<u64>,
    /// How many units of each role there are, and the bytes of those with no
    /// unit around them.
    by_role: [u64; ROLES],
    role_bytes: [u64; ROLES],
    /// The units made with no byte, the units inside another, and the units
    /// that overlap one before them without being inside it.
    empty: usize,
    nested: usize,
    crossing: usize,
    /// The search that last counted each unit as holding a match.
    stamp: Vec<u32>,
    /// The search that last had a match start in each unit, and the search
    /// that last had a match with a byte in it, in a cut whose units are apart.
    begun: Vec<u32>,
    entered: Vec<u32>,
    /// The search that last had a match at each joint, in a cut whose units
    /// are apart. Joint `k` is the place between unit `k - 1` and unit `k`
    /// with the bytes between them: before unit 0 the input's start, after
    /// the last unit its end.
    crossed: Vec<u32>,
}

impl Cut {
    /// The cut `name` of the units `made`, each its start, its end and its role.
    fn of(name: &str, made: &[(usize, usize, u8)]) -> Cut {
        let mut order: Vec<u32> = (0..made.len()).filter(|&k| made[k].0 < made[k].1).map(|k| k as u32).collect();
        let empty = made.len() - order.len();
        order.sort_by(|&a, &b| {
            let (a, b) = (made[a as usize], made[b as usize]);
            a.0.cmp(&b.0).then(b.1.cmp(&a.1))
        });
        let units: Vec<(usize, usize)> = order.iter().map(|&k| (made[k as usize].0, made[k as usize].1)).collect();
        let roles: Vec<u8> = order.iter().map(|&k| made[k as usize].2).collect();
        let mut around = vec![NONE; units.len()];
        let mut open: Vec<u32> = Vec::new();
        let (mut nested, mut crossing) = (0, 0);
        for (unit, &(start, end)) in units.iter().enumerate() {
            let mut crossed = false;
            while let Some(&last) = open.last() {
                let last_end = units[last as usize].1;
                if last_end <= start {
                    open.pop();
                } else if end > last_end {
                    crossed = true;
                    open.pop();
                } else {
                    break;
                }
            }
            crossing += usize::from(crossed);
            if let Some(&last) = open.last() {
                around[unit] = last;
                nested += 1;
            }
            open.push(unit as u32);
        }
        let mut outer_lengths = Vec::new();
        let mut role_bytes = [0u64; ROLES];
        for (unit, &(start, end)) in units.iter().enumerate().filter(|&(unit, _span)| around[unit] == NONE) {
            outer_lengths.push((end - start) as u32);
            role_bytes[usize::from(roles[unit])] += (end - start) as u64;
        }
        outer_lengths.sort_unstable();
        let mut outer_sums = Vec::with_capacity(outer_lengths.len() + 1);
        let mut sum = 0u64;
        outer_sums.push(sum);
        for &length in &outer_lengths {
            sum += u64::from(length);
            outer_sums.push(sum);
        }
        let (mut ranges, mut parts) = (Vec::new(), Vec::new());
        if nested == 0 {
            around = Vec::new();
        } else {
            let whole = units.len();
            let place = |unit: u32| if unit == NONE { whole } else { unit as usize };
            let mut counts = vec![0u32; whole + 1];
            for &unit in &around {
                counts[place(unit)] += 1;
            }
            let mut at = 0u32;
            ranges = counts
                .iter()
                .map(|&count| {
                    let range = (at, at + count);
                    at += count;
                    range
                })
                .collect();
            let mut next: Vec<u32> = ranges.iter().map(|&(from, _to)| from).collect();
            parts = vec![0u32; whole];
            for (unit, &outer) in around.iter().enumerate() {
                let slot = &mut next[place(outer)];
                parts[*slot as usize] = unit as u32;
                *slot += 1;
            }
        }
        let mut lengths: Vec<u32> = units.iter().map(|&(start, end)| (end - start) as u32).collect();
        lengths.sort_unstable();
        let mut by_role = [0u64; ROLES];
        for &role in &roles {
            by_role[usize::from(role)] += 1;
        }
        let stamp = vec![0u32; units.len()];
        let (begun, entered) = (stamp.clone(), stamp.clone());
        let crossed = vec![0u32; units.len() + 1];
        Cut { name: name.to_string(), units, roles, source: order, around, ranges, parts, lengths, outer_lengths, outer_sums, by_role, role_bytes, empty, nested, crossing, stamp, begun, entered, crossed }
    }

    /// The bytes of the units shorter than `least` bytes, among the units with
    /// no unit around them.
    fn short_bytes(&self, least: usize) -> u64 {
        self.outer_sums[self.outer_lengths.partition_point(|&length| (length as usize) < least)]
    }

    /// Whether no unit has a unit around it and none overlaps another.
    fn flat(&self) -> bool {
        self.around.is_empty() && self.crossing == 0
    }

    /// The place that names the whole input where a unit is named.
    fn whole(&self) -> usize {
        self.units.len()
    }

    /// The unit around `unit`, or the whole input.
    fn outer(&self, unit: usize) -> usize {
        match self.around.get(unit) {
            Some(&outer) if outer != NONE => outer as usize,
            _no_unit_around_it => self.whole(),
        }
    }

    /// The smallest unit with every byte of `start..end` in it, or the whole
    /// input.
    fn around_of(&self, start: usize, end: usize) -> usize {
        let after = self.units.partition_point(|&(from, _to)| from <= start);
        if after == 0 {
            return self.whole();
        }
        let mut unit = after - 1;
        while unit < self.whole() && self.units[unit].1 < end {
            unit = self.outer(unit);
        }
        unit
    }

    /// How many parts `outer` has.
    fn part_count(&self, outer: usize) -> usize {
        if self.around.is_empty() {
            return if outer == self.whole() { self.units.len() } else { 0 };
        }
        let (from, to) = self.ranges[outer];
        (to - from) as usize
    }

    /// The unit that is part `k` of `outer`.
    fn part_unit(&self, outer: usize, k: usize) -> usize {
        if self.around.is_empty() {
            return k;
        }
        self.parts[self.ranges[outer].0 as usize + k] as usize
    }

    /// Part `k` of `outer`.
    fn part(&self, outer: usize, k: usize) -> (usize, usize) {
        self.units[self.part_unit(outer, k)]
    }

    /// The class of the match `start..end` against this cut, and the unit
    /// around it.
    fn class_of(&self, start: usize, end: usize) -> (Class, usize) {
        let outer = self.around_of(start, end);
        if outer < self.whole() && self.units[outer] == (start, end) {
            return (Class::Whole, outer);
        }
        let count = self.part_count(outer);
        let first = first_not(count, |k| self.part(outer, k).1 <= start);
        let after = first_not(count, |k| self.part(outer, k).0 < end);
        let class = if first >= after {
            if outer < self.whole() { Class::Inside } else { Class::Outside }
        } else if self.part(outer, first).0 == start && self.part(outer, after - 1).1 == end {
            Class::Whole
        } else if after - first >= 2 {
            Class::Joint
        } else {
            Class::Edge
        };
        (class, outer)
    }

    /// Count `unit`, and each unit around it, as holding a match of search
    /// `id`, and add those not yet counted for it to `newly`.
    fn hold(&mut self, unit: usize, id: u32, newly: &mut Vec<usize>) {
        let mut unit = unit;
        while unit < self.whole() && self.stamp[unit] != id {
            self.stamp[unit] = id;
            newly.push(unit);
            unit = self.outer(unit);
        }
    }

    /// Count the unit the match `start..end` of search `id` starts in, and
    /// each unit the match has a byte in, where the units are apart: how many
    /// of each were not yet counted for the search.
    fn enter(&mut self, start: usize, end: usize, id: u32) -> (u64, u64) {
        if !self.flat() {
            return (0, 0);
        }
        let (mut begun, mut entered) = (0, 0);
        let mut unit = self.units.partition_point(|&(_from, to)| to <= start);
        if self.units.get(unit).is_some_and(|&(from, _to)| from <= start) && self.begun[unit] != id {
            self.begun[unit] = id;
            begun = 1;
        }
        while self.units.get(unit).is_some_and(|&(from, _to)| from < end) {
            if self.entered[unit] != id {
                self.entered[unit] = id;
                entered += 1;
            }
            unit += 1;
        }
        (begun, entered)
    }

    /// The bytes between the two units of joint `k`, in an input of `len`
    /// bytes: where the unit before it ends and where the unit after it
    /// starts.
    fn joint(&self, k: usize, len: usize) -> (usize, usize) {
        let left = if k == 0 { 0 } else { self.units[k - 1].1 };
        let right = self.units.get(k).map_or(len, |&(from, _to)| from);
        (left, right)
    }

    /// Whether joint `k` is between two units, or has a byte of an input of
    /// `len` bytes.
    fn is_joint(&self, k: usize, len: usize) -> bool {
        let (left, right) = self.joint(k, len);
        (k > 0 && k < self.units.len()) || left < right
    }

    /// Count for search `id` each joint its match `start..end` is at, where
    /// the units are apart: each joint the match has a byte between the two
    /// units of, or a byte in each unit of. Returns the joints it is at, from
    /// the first up to the one before the second, which are the same where it
    /// is at none.
    fn cross(&mut self, start: usize, end: usize, id: u32) -> (usize, usize) {
        if !self.flat() {
            return (0, 0);
        }
        let first = self.units.partition_point(|&(_from, to)| to <= start);
        // A match that starts between two units is at the joint before unit
        // `first`. One that starts inside unit `first` is at the joint after
        // it where it ends past the unit.
        let between = self.units.get(first).is_none_or(|&(from, _to)| start < from);
        let from = if between { first } else { first + 1 };
        let mut joint = from;
        while joint <= self.units.len() && ((between && joint == first) || (joint > 0 && self.units[joint - 1].1 < end)) {
            self.crossed[joint] = id;
            joint += 1;
        }
        (from, joint)
    }

    /// The bytes in the units with no unit around them, and the bytes outside
    /// them that are no whitespace.
    fn covered(&self, bytes: &[u8]) -> (u64, u64) {
        let bare = |part: &[u8]| part.iter().filter(|byte| !byte.is_ascii_whitespace()).count() as u64;
        let (mut inside, mut outside, mut at) = (0u64, 0u64, 0usize);
        for k in 0..self.part_count(self.whole()) {
            let (start, end) = self.part(self.whole(), k);
            if start > at {
                outside += bare(&bytes[at..start]);
            }
            inside += (end.max(at) - start.max(at)) as u64;
            at = at.max(end);
        }
        (inside, outside + bare(&bytes[at.min(bytes.len())..]))
    }
}

/// What a member's fold says of each unit of a cut whose units are the members
/// of a JSON text.
struct Members<'r> {
    /// Each unit's value: 0 a string or a container, 1 a number, 2 `true` or
    /// `false`, 3 `null`.
    kind: Vec<u8>,
    /// Each unit's name among `names`, where the unit starts with its name in
    /// quotes as its fold gives it; `NONE` otherwise.
    name: Vec<u32>,
    /// The distinct names, each in its quotes as written.
    names: Vec<&'r [u8]>,
}

impl<'r> Members<'r> {
    /// The members of `cut`, whose folds are `folds`, over `bytes`; `None`
    /// where a unit's fold is no member's.
    fn of(cut: &Cut, folds: &Folds, bytes: &'r [u8]) -> Option<Members<'r>> {
        let mut members = Members { kind: Vec::with_capacity(cut.units.len()), name: Vec::with_capacity(cut.units.len()), names: Vec::new() };
        let mut seen: HashMap<&[u8], u32> = HashMap::new();
        for (unit, &(start, end)) in cut.units.iter().enumerate() {
            let Some(UnitFold::Json(JsonFold::Member(member))) = folds.get(cut.source[unit] as usize, bytes) else {
                return None;
            };
            members.kind.push(match member.kind {
                JsonKind::Number => 1,
                JsonKind::Bool => 2,
                JsonKind::Null => 3,
                JsonKind::Object | JsonKind::Array | JsonKind::String | JsonKind::Text => 0,
            });
            let quoted = start + member.name.len() + 2;
            let written = quoted <= end && bytes[start] == b'"' && bytes[quoted - 1] == b'"' && &bytes[start + 1..quoted - 1] == member.name.as_bytes();
            if written {
                let next = members.names.len() as u32;
                let at = *seen.entry(&bytes[start..quoted]).or_insert(next);
                if at == next {
                    members.names.push(&bytes[start..quoted]);
                }
                members.name.push(at);
            } else {
                members.name.push(NONE);
            }
        }
        Some(members)
    }

    /// Which units the `kind` ruling rules out for `search`; `None` for a
    /// search that is no raw search of whole words.
    fn ruled_out(&self, search: &Search) -> Option<Vec<bool>> {
        let (_pattern, regex) = search.raw.as_ref()?;
        if search.words.is_empty() {
            return None;
        }
        let found_in = |text: &[u8]| regex.find_at(text, 0).is_some();
        // A number is written in digits, a sign, a point, an exponent, a radix
        // mark with hex digits, or as an infinity or a not-a-number.
        let in_a_number = |word: &String| word.chars().all(|c| c.is_ascii() && b"0123456789abcdefxoin_.+-".contains(&(c as u8).to_ascii_lowercase()));
        let room = [true, search.words.iter().any(in_a_number), found_in(b"true false True False TRUE FALSE"), found_in(b"null Null NULL")];
        let named: Vec<bool> = self.names.iter().map(|name| found_in(name)).collect();
        Some(self.kind.iter().zip(&self.name).map(|(&kind, &name)| !room[usize::from(kind)] && name != NONE && !named[name as usize]).collect())
    }
}

/// The chunk readings a scan makes of a file: the scan's token reading, the
/// byte values and the trigram sketch, as an input's lattice makes them, with
/// the bytes each takes and the milliseconds each took to make.
struct Chunked {
    scan: Pyramid<TokenPresence>,
    present: Pyramid<Present>,
    sketch: GramSketch,
    sizes: [usize; 3],
    made_ms: [f64; 3],
}

impl Chunked {
    /// The chunk readings of `bytes`, each timed over `rounds`.
    fn of(bytes: &[u8], rounds: usize) -> Chunked {
        let scan = trex::lattice::tokens::scan_reading(bytes);
        let present: Pyramid<Present> = Pyramid::of(bytes);
        let sketch = GramSketch::of(bytes);
        let made_ms = [
            median_ms(rounds, || {
                std::hint::black_box(trex::lattice::tokens::scan_reading(bytes));
            }),
            median_ms(rounds, || {
                std::hint::black_box(Pyramid::<Present>::of(bytes));
            }),
            median_ms(rounds, || {
                std::hint::black_box(GramSketch::of(bytes));
            }),
        ];
        let sizes = [scan.size(), present.size(), sketch.size()];
        Chunked { scan, present, sketch, sizes, made_ms }
    }
}

/// The readings a scan makes of a file below every layer, which a unit's
/// reading is joined from: a column of marks, over the tokens or over their
/// slices, and the chunk readings.
struct Kept<'k> {
    /// The column: a mark for each token it is of, in the tokens' order.
    column: Column,
    /// Where each token ends. A token's reach is the bytes from the end of
    /// the token before it to its own end.
    ends: Vec<u32>,
    /// The places after the last token of a word character or of a byte past
    /// ASCII, in order.
    loose: Vec<u32>,
    /// The places of the tokens whose mark is not that of a token with no
    /// word character, in order: each is a whole word or a token every search
    /// reads.
    bearing: Vec<u32>,
    /// For each place, how many of the tokens before it are in `bearing`, and
    /// last how many there are.
    rank: Vec<u32>,
    /// For each place, how many of the tokens before it hold a byte that is
    /// no whitespace, and last how many there are.
    solid: Vec<u32>,
    /// Whether every byte of the input is in a token.
    whole: bool,
    /// The milliseconds one pass over the column took that counts how many
    /// tokens have each mark, which says how common a word is before any
    /// unit is ruled on.
    count_ms: f64,
    /// The chunk readings, which are of the bytes and the same for every
    /// column.
    chunked: &'k Chunked,
    /// The bytes each of the four takes, the column first, and the
    /// milliseconds each took to make.
    sizes: [usize; 4],
    made_ms: [f64; 4],
}

impl<'k> Kept<'k> {
    /// The readings of `bytes`: the column of `tokens`, which are its tokens
    /// or a finer cut of them in order, timed over `rounds`, and the chunk
    /// readings `chunked`. `space` says which bytes are whitespace.
    fn of(bytes: &[u8], tokens: &[Token], chunked: &'k Chunked, space: &[bool; 256], rounds: usize) -> Kept<'k> {
        if u32::try_from(bytes.len()).is_err() {
            stop("an input of 4 GiB or more has ends past the 32 bits a token's end is counted in here");
        }
        if !tokens.windows(2).all(|pair| pair[0].end() <= pair[1].start()) {
            stop("the tokens of the lex are out of order or overlap");
        }
        let column = Column::of(bytes, tokens);
        let ends: Vec<u32> = tokens.iter().map(|token| token.end() as u32).collect();
        let after = tokens.last().map_or(0, Token::end);
        let loose: Vec<u32> = (after..bytes.len()).filter(|&at| bytes[at] >= 0x80 || bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_').map(|at| at as u32).collect();
        let column_ms = median_ms(rounds, || {
            std::hint::black_box(Column::of(bytes, tokens));
        });
        let made_ms = [column_ms, chunked.made_ms[0], chunked.made_ms[1], chunked.made_ms[2]];
        let sizes = [column.bytes(), chunked.sizes[0], chunked.sizes[1], chunked.sizes[2]];
        let bearing: Vec<u32> = column.marks().iter().enumerate().filter(|&(_place, &mark)| mark != WORDLESS).map(|(place, _mark)| place as u32).collect();
        let mut rank = Vec::with_capacity(tokens.len() + 1);
        let mut before = 0u32;
        for &mark in column.marks() {
            rank.push(before);
            before += u32::from(mark != WORDLESS);
        }
        rank.push(before);
        let mut solid = Vec::with_capacity(tokens.len() + 1);
        let mut before = 0u32;
        for token in tokens {
            solid.push(before);
            before += u32::from(bytes[token.start()..token.end()].iter().any(|&byte| !space[usize::from(byte)]));
        }
        solid.push(before);
        let whole = tokens.first().map_or(0, Token::start) == 0 && after == bytes.len() && tokens.windows(2).all(|pair| pair[0].end() == pair[1].start());
        let count_ms = median_ms(rounds, || {
            let mut counts = vec![0u32; 1 << 16];
            for &mark in column.marks() {
                counts[usize::from(mark)] += 1;
            }
            std::hint::black_box(counts);
        });
        Kept { column, ends, loose, bearing, rank, solid, whole, count_ms, chunked, sizes, made_ms }
    }

    /// The places of the tokens whose reach has a byte in `start..end`.
    fn reach(&self, start: usize, end: usize) -> (u32, u32) {
        if start >= end {
            return (0, 0);
        }
        let first = self.ends.partition_point(|&at| at as usize <= start);
        let after = (self.ends.partition_point(|&at| (at as usize) < end) + 1).min(self.ends.len());
        (first as u32, after.max(first) as u32)
    }

    /// Whether `start..end` holds, after the last token, a word character or a
    /// byte past ASCII.
    fn loose_in(&self, start: usize, end: usize) -> bool {
        let first = self.loose.partition_point(|&at| (at as usize) < start);
        self.loose.get(first).is_some_and(|&at| (at as usize) < end)
    }
}

/// The whole chunks inside `start..end` of an input of `len` bytes, the bytes
/// past its last whole chunk a chunk too: the first of them and the one after
/// the last, the same where there is none.
fn whole_chunks(start: usize, end: usize, len: usize) -> (usize, usize) {
    let low = start.div_ceil(CHUNK);
    let high = if end == len { len.div_ceil(CHUNK) } else { end / CHUNK };
    (low, high.max(low))
}

/// The places of the tokens of each of `units`, which are in order and apart:
/// those whose reach has a byte in the unit, by `ends`, where each token ends.
fn token_ranges(units: &[(usize, usize)], ends: &[u32]) -> Vec<(u32, u32)> {
    let mut ranges = Vec::with_capacity(units.len());
    let (mut first, mut before) = (0usize, 0usize);
    for &(start, end) in units {
        while first < ends.len() && ends[first] as usize <= start {
            first += 1;
        }
        // `before` counts the tokens that end before the unit does; the reach
        // of the token after them starts inside the unit too.
        before = before.max(first);
        while before < ends.len() && (ends[before] as usize) < end {
            before += 1;
        }
        ranges.push((first as u32, (before + 1).min(ends.len()) as u32));
    }
    ranges
}

/// The distinct marks of each unit's tokens, the units' tokens at the places
/// `ranges` gives: where each unit's marks start among them all, and the marks.
fn joined_marks(marks: &[u16], ranges: &[(u32, u32)]) -> (Vec<u32>, Vec<u16>) {
    let mut last = vec![u32::MAX; 1 << 16];
    let mut starts = Vec::with_capacity(ranges.len() + 1);
    let mut kept = Vec::new();
    for (unit, &(first, after)) in ranges.iter().enumerate() {
        starts.push(kept.len() as u32);
        for &mark in &marks[first as usize..after as usize] {
            let seen = &mut last[usize::from(mark)];
            if *seen != unit as u32 {
                *seen = unit as u32;
                kept.push(mark);
            }
        }
    }
    starts.push(kept.len() as u32);
    (starts, kept)
}

/// What joining the kept readings over each unit of a cut keeps and costs.
struct Join {
    /// For each unit, the places of the tokens whose reach has a byte in it.
    ranges: Vec<(u32, u32)>,
    /// The distinct marks of each unit's tokens: those of the unit at a place
    /// are `each[starts[place]..starts[place + 1]]`.
    starts: Vec<u32>,
    each: Vec<u16>,
    /// The gaps between two units, with the bytes before the first unit and
    /// after the last, that hold a token with a word character whole.
    worded_gaps: u64,
    /// The token places read, the distinct marks kept over every unit, and the
    /// units holding a token with the mark 0.
    places: u64,
    marks: u64,
    zero: u64,
    /// The units with a whole chunk inside them, the whole chunks inside them,
    /// and over those units the sum of the share of the joined text filter's
    /// bits that are set and the sum of that share to the power of the
    /// filter's probes.
    whole: u64,
    chunks: u64,
    filled: f64,
    passed: f64,
    /// The milliseconds one pass took that found each unit's tokens and
    /// gathered their distinct marks.
    build_ms: f64,
}

impl Join {
    /// The join over `cut`, a cut of an input of `len` bytes whose kept
    /// readings are `kept`, its pass timed over `rounds`.
    fn of(cut: &Cut, kept: &Kept<'_>, len: usize, rounds: usize) -> Join {
        if !cut.flat() {
            stop(&format!("the units of {} nest or overlap, and a join is counted over units that are apart", cut.name));
        }
        let ranges = token_ranges(&cut.units, &kept.ends);
        for (&(start, end), &range) in cut.units.iter().zip(&ranges) {
            assert_eq!(kept.reach(start, end), range, "the tokens of the unit {start}..{end} of {}", cut.name);
        }
        let marks = kept.column.marks();
        let (starts, joined) = joined_marks(marks, &ranges);
        let build_ms = median_ms(rounds, || {
            std::hint::black_box(joined_marks(marks, &token_ranges(&cut.units, &kept.ends)));
        });
        let zero = starts.windows(2).filter(|pair| joined[pair[0] as usize..pair[1] as usize].contains(&0)).count() as u64;
        let places = ranges.iter().map(|&(first, after)| u64::from(after - first)).sum();
        let (mut whole, mut chunks, mut filled, mut passed) = (0u64, 0u64, 0f64, 0f64);
        for &(start, end) in &cut.units {
            let (low, high) = whole_chunks(start, end, len);
            if low < high {
                let set: u32 = kept.chunked.scan.run(low, high).texts.iter().map(|word| word.count_ones()).sum();
                let share = f64::from(set) / TEXT_BITS as f64;
                whole += 1;
                chunks += (high - low) as u64;
                filled += share;
                passed += share.powi(TEXT_PROBES as i32);
            }
        }
        // A token wholly between two units is of no unit, so no unit's marks
        // read it.
        let worded = |from: usize, to: usize| from < to && kept.rank[to] != kept.rank[from];
        let mut worded_gaps = 0u64;
        let mut from = 0usize;
        for &(first, after) in &ranges {
            worded_gaps += u64::from(worded(from, first as usize));
            from = after as usize;
        }
        worded_gaps += u64::from(worded(from, kept.ends.len()));
        Join { ranges, starts, worded_gaps, places, marks: joined.len() as u64, each: joined, zero, whole, chunks, filled, passed, build_ms }
    }
}

/// What the kept readings say of one raw search of one word, or of one of
/// several.
struct Asked {
    /// How many of the tokens before each place the search reads by their
    /// marks.
    read: Vec<u32>,
    /// How many of the chunks before each chunk the split keeps; `None` where
    /// the split names no chunks for the search.
    held: Option<Vec<u32>>,
}

impl Asked {
    /// What `kept`, the readings of an input of `len` bytes whose lex is
    /// `tokens`, say of the search `split` is of; `None` for a run of words.
    /// The marks are read at the places of `kept`'s column. The chunks are
    /// named with the lex's tokens, which say what unit runs over a chunk's
    /// start.
    fn of(split: &Split, kept: &Kept<'_>, tokens: &[Token], len: usize) -> Option<Asked> {
        let reads = split.column_reads(&kept.column)?;
        let places = kept.ends.len();
        let mut read = vec![0u32; places + 1];
        for place in reads {
            read[place + 1] = 1;
        }
        for place in 0..places {
            read[place + 1] += read[place];
        }
        let chunked = kept.chunked;
        let held = split.chunks(tokens, &chunked.scan, &chunked.present, &chunked.sketch, len).map(|chunks| {
            let mut held = vec![0u32; len.div_ceil(CHUNK) + 1];
            for chunk in chunks {
                held[chunk + 1] = 1;
            }
            for chunk in 0..held.len() - 1 {
                held[chunk + 1] += held[chunk];
            }
            held
        });
        Some(Asked { read, held })
    }

    /// Whether each ruling of [`JOINED`] rules out the unit `start..end`,
    /// whose tokens are at the places `range`, of an input of `len` bytes
    /// whose kept readings are `kept`.
    fn rules_out(&self, kept: &Kept<'_>, (start, end): (usize, usize), range: (u32, u32), len: usize) -> [bool; 4] {
        let unread = |(first, after): (u32, u32)| self.read[after as usize] == self.read[first as usize];
        let by_marks = unread(range) && !kept.loose_in(start, end);
        let mut rulings = [by_marks, false, by_marks, by_marks];
        if let Some(held) = &self.held {
            rulings[1] = held[(end - 1) / CHUNK + 1] == held[start / CHUNK];
            let (low, high) = whole_chunks(start, end, len);
            if low < high {
                let outside = [(start, low * CHUNK), ((high * CHUNK).min(len), end)];
                rulings[2] = held[high] == held[low] && outside.iter().all(|&(from, to)| unread(kept.reach(from, to)) && !kept.loose_in(from, to));
            }
            rulings[3] = by_marks || rulings[1];
        }
        rulings
    }
}

/// What one ruling rules out of a cut for one search: the units, their bytes,
/// and those among them that hold a match, that a match starts in, and that a
/// match has a byte in.
#[derive(Clone, Copy, Default)]
struct Out {
    units: u64,
    bytes: u64,
    holding: u64,
    begun: u64,
    entered: u64,
}

/// What each of `N` rulings rules out of `cut` for the search numbered `id`,
/// `rulings` saying which of them rule out the unit at a place.
fn ruled_out<const N: usize>(cut: &Cut, id: u32, rulings: impl Fn(usize) -> [bool; N]) -> [Out; N] {
    let mut counts = [Out::default(); N];
    for (unit, &(start, end)) in cut.units.iter().enumerate() {
        for (count, ruled) in counts.iter_mut().zip(rulings(unit)) {
            if ruled {
                count.units += 1;
                count.bytes += (end - start) as u64;
                count.holding += u64::from(cut.stamp[unit] == id);
                count.begun += u64::from(cut.begun[unit] == id);
                count.entered += u64::from(cut.entered[unit] == id);
            }
        }
    }
    counts
}

/// Whether only bytes of the separator `gap` are in the tokens between the
/// places `earlier` and `later` of `tokens`. A byte in no token that is no
/// separator byte passes too, since no mark says what it is.
fn only_gap_between(tokens: &[Token], bytes: &[u8], earlier: usize, later: usize, gap: &[bool; 256]) -> bool {
    let mut at = tokens[earlier].end();
    for token in &tokens[earlier + 1..later] {
        if bytes[at..token.start()].iter().any(|&byte| !gap[usize::from(byte)]) {
            return true;
        }
        if bytes[token.start()..token.end()].iter().any(|&byte| !gap[usize::from(byte)]) {
            return false;
        }
        at = token.end();
    }
    true
}

/// What the check of a joint reads from the one-word searches of a run's two
/// words, the first numbered 0 and the second 1.
trait Reads {
    /// Whether the word's search reads the token at `place`.
    fn token(&self, word: usize, place: usize) -> bool;
    /// Whether it reads one of the tokens from `from` up to `to`.
    fn between(&self, word: usize, from: usize, to: usize) -> bool;
    /// Whether it reads one of the tokens of the unit at `unit`.
    fn unit(&self, word: usize, unit: usize) -> bool;
}

/// The two searches as counts over the tokens, with each unit's tokens.
struct ByCounts<'c> {
    words: [&'c Asked; 2],
    ranges: &'c [(u32, u32)],
}

impl Reads for ByCounts<'_> {
    fn token(&self, word: usize, place: usize) -> bool {
        self.between(word, place, place + 1)
    }

    fn between(&self, word: usize, from: usize, to: usize) -> bool {
        let read = &self.words[word].read;
        from < to && read[to] != read[from]
    }

    fn unit(&self, word: usize, unit: usize) -> bool {
        let (from, to) = self.ranges[unit];
        self.between(word, from as usize, to as usize)
    }
}

/// The two searches as the marks themselves: the column's marks, the marks
/// each word's search reads, and for each unit whether its joined marks hold
/// one of them.
struct Marked<'m> {
    marks: &'m [u16],
    wanted: [&'m [u16]; 2],
    keeps: [Vec<bool>; 2],
}

impl Reads for Marked<'_> {
    fn token(&self, word: usize, place: usize) -> bool {
        self.wanted[word].contains(&self.marks[place])
    }

    fn between(&self, word: usize, from: usize, to: usize) -> bool {
        from < to && self.marks[from..to].iter().any(|mark| self.wanted[word].contains(mark))
    }

    fn unit(&self, word: usize, unit: usize) -> bool {
        self.keeps[word][unit]
    }
}

/// The check of a cut's joints for one run of two words, at the token cut.
struct Check<'c, R: Reads> {
    cut: &'c Cut,
    /// The places of each unit's tokens among `tokens`, as the join over the
    /// cut has them.
    ranges: &'c [(u32, u32)],
    kept: &'c Kept<'c>,
    /// The tokens `kept`'s column is of.
    tokens: &'c [Token],
    bytes: &'c [u8],
    /// What the kept readings say of the one-word searches of the run's two
    /// words.
    words: R,
    /// The bytes the run's separator takes.
    gap: &'c [bool; 256],
}

impl<R: Reads> Check<'_, R> {
    /// Whether a match of the run may be at joint `joint`, by the marks of
    /// the tokens at it: the check of one joint. The tokens at a joint are
    /// read off the ranges of its two units, so the check reads no token away
    /// from the joint. A joint passes where a token every search reads has a
    /// byte between the joint's two units or a byte in each. It passes too
    /// where two tokens next to each other, among those that are a whole word
    /// or one every search reads, have such bytes between them, the earlier
    /// read by the first word's search and the later by the second's, with
    /// only separator bytes in the tokens between the two. And it passes
    /// where a word character or a byte past ASCII after the last token is
    /// between its two units or in the unit after it, which no mark reads.
    fn passes(&self, joint: usize) -> bool {
        let (kept, tokens) = (self.kept, self.tokens);
        let marks = kept.column.marks();
        let bearing = &kept.bearing;
        let (left, right) = self.cut.joint(joint, self.bytes.len());
        // The tokens that end at or before the joint's left side: those
        // before the last token of the unit before it, and that one where it
        // ends with the unit.
        let mut ended = match joint.checked_sub(1).map(|before| self.ranges[before].1 as usize) {
            Some(after) if after > 0 => after - 1,
            _no_token_before => 0,
        };
        while ended < tokens.len() && tokens[ended].end() <= left {
            ended += 1;
        }
        // The tokens that start before its right side: those that end at or
        // before the start of the unit after it, and the next where it starts
        // before the unit does.
        let mut begun = self.ranges.get(joint).map_or(tokens.len(), |&(next, _after)| next as usize);
        while begun < tokens.len() && tokens[begun].start() < right {
            begun += 1;
        }
        // The tokens of `bearing` from `low` up to `high` are at the joint.
        let (low, high) = (kept.rank[ended] as usize, kept.rank[begun] as usize);
        let read_whole = (low..high).any(|at| marks[bearing[at] as usize] == 0);
        let pair = (low.saturating_sub(1)..high).filter(|&at| at + 1 < bearing.len()).any(|at| {
            let (earlier, later) = (bearing[at], bearing[at + 1]);
            self.words.token(0, earlier as usize) && self.words.token(1, later as usize) && only_gap_between(tokens, self.bytes, earlier as usize, later as usize, self.gap)
        });
        let loose = kept.loose_in(left, self.cut.units.get(joint).map_or(self.bytes.len(), |&(_from, to)| to));
        read_whole || pair || loose
    }

    /// Which joints pass: one pass of the check over every joint.
    fn every(&self) -> Vec<bool> {
        (0..=self.cut.units.len()).map(|joint| self.passes(joint)).collect()
    }

    /// Whether the units beside joint `joint` leave room for a match of the
    /// run at it, by what the join keeps of them, with no token read but one
    /// that reaches into the bytes between the two units. A match at a joint
    /// has its first word's last token before the second word's first, with
    /// whitespace alone between. So there is room where a token between the
    /// two units is read by either word's search. Where a token between them
    /// holds another byte than whitespace and neither search reads it, no
    /// match goes over it, and there is room only where a token the first
    /// word's search reads reaches back into those bytes from the unit after,
    /// or one the second word's search reads reaches on into them from the
    /// unit before. Otherwise there is room where the unit before holds a
    /// token the first word's search reads, or whitespace alone, which a run
    /// may go over whole, and the unit after one the second word's search
    /// reads, or whitespace alone. Where the tokens leave a byte of the input
    /// out, every joint has room.
    fn has_room(&self, joint: usize) -> bool {
        let (kept, tokens) = (self.kept, self.tokens);
        if !kept.whole {
            return true;
        }
        let words = &self.words;
        let solid = |from: usize, to: usize| from < to && kept.solid[to] != kept.solid[from];
        let before = joint.checked_sub(1).map(|unit| (unit, self.ranges[unit].0 as usize, self.ranges[unit].1 as usize));
        let after = self.ranges.get(joint).map(|&(from, to)| (joint, from as usize, to as usize));
        // The tokens wholly between the two units: those after the last of
        // the unit before and before the first of the unit after.
        let from = before.map_or(0, |(_unit, _first, after)| after);
        let to = after.map_or(tokens.len(), |(_unit, first, _after)| first);
        if words.between(0, from, to) || words.between(1, from, to) {
            return true;
        }
        let (left, right) = self.cut.joint(joint, self.bytes.len());
        let reaches_back = to < tokens.len() && words.token(0, to) && tokens[to].start() < right;
        let reaches_on = from > 0 && words.token(1, from - 1) && tokens[from - 1].end() > left;
        if solid(from, to) {
            return reaches_back || reaches_on;
        }
        let room = |word: usize, side: Option<(usize, usize, usize)>| side.is_some_and(|(unit, from, to)| words.unit(word, unit) || !solid(from, to));
        (room(0, before) || reaches_back) && (room(1, after) || reaches_on)
    }

    /// Which joints pass among those the units beside them leave room at: one
    /// pass of the check that reads the tokens at those joints and at no
    /// other.
    fn where_room(&self) -> Vec<bool> {
        (0..=self.cut.units.len()).map(|joint| self.has_room(joint) && self.passes(joint)).collect()
    }

    /// How many units both words' marks rule out: one pass over the units
    /// that reads no joint.
    fn ruled(&self) -> u64 {
        let words = &self.words;
        self.cut.units.iter().enumerate().filter(|&(unit, &(start, end))| !self.kept.loose_in(start, end) && !(words.unit(0, unit) && words.unit(1, unit))).count() as u64
    }
}

/// A run of two words searched by a cut's units, each way from the kept
/// readings to the spans: the join's marks rule the units, the column's marks
/// check the joints, and the raw search reads what is left.
struct Hunt<'h> {
    cut: &'h Cut,
    join: &'h Join,
    kept: &'h Kept<'h>,
    /// The tokens `kept`'s column is of.
    tokens: &'h [Token],
    bytes: &'h [u8],
    regex: &'h RawRegex,
    /// The marks the one-word search of each of the two words reads.
    wanted: [&'h [u16]; 2],
    /// The bytes the run's separator takes, and the whitespace bytes.
    gap: &'h [bool; 256],
    space: &'h [bool; 256],
}

impl Hunt<'_> {
    /// For each unit, whether its joined marks hold a mark the search of the
    /// word numbered `word` reads, or its bytes one no mark reads.
    fn keeps(&self, word: usize) -> Vec<bool> {
        let (starts, each) = (&self.join.starts, &self.join.each);
        let wanted = self.wanted[word];
        self.cut.units.iter().enumerate().map(|(unit, &(start, end))| each[starts[unit] as usize..starts[unit + 1] as usize].iter().any(|mark| wanted.contains(mark)) || self.kept.loose_in(start, end)).collect()
    }

    /// Whether `byte` is read here as a byte of a word: an ASCII word
    /// character, or a byte past ASCII.
    fn word_byte(byte: u8) -> bool {
        byte >= 0x80 || byte.is_ascii_alphanumeric() || byte == b'_'
    }

    /// Where the word bytes at `end` stop, so an input cut there ends inside
    /// no word.
    fn word_end(&self, end: usize) -> usize {
        let mut at = end;
        while at < self.bytes.len() && Hunt::word_byte(self.bytes[at]) {
            at += 1;
        }
        at
    }

    /// Where a search that reads on from `end` stops: after the word bytes at
    /// `end`, the whitespace after them and the word bytes after that, which
    /// is as far as a match that starts before `end` can go.
    fn read_on(&self, end: usize) -> usize {
        let mut at = self.word_end(end);
        while at < self.bytes.len() && self.space[usize::from(self.bytes[at])] {
            at += 1;
        }
        self.word_end(at)
    }

    /// Where the last word before `end` starts, not before `start`: back over
    /// whitespace and then over word bytes.
    fn last_word(&self, start: usize, end: usize) -> usize {
        let mut at = end;
        while at > start && self.space[usize::from(self.bytes[at - 1])] {
            at -= 1;
        }
        while at > start && Hunt::word_byte(self.bytes[at - 1]) {
            at -= 1;
        }
        at
    }

    /// Add to `found` the matches that start from `from` up to `limit`, read
    /// in the input cut at `stop`, each after the one before it: `at` is where
    /// the last match found ended.
    fn search(&self, at: &mut usize, from: usize, limit: usize, stop: usize, found: &mut Vec<(usize, usize)>) {
        let mut next = (*at).max(from);
        while next < limit {
            match self.regex.find_at(&self.bytes[..stop], next) {
                Some(hit) if hit.start < limit => {
                    found.push((hit.start, hit.end));
                    next = hit.end.max(hit.start + 1);
                    *at = hit.end;
                }
                _none_starts_before_the_limit => break,
            }
        }
    }

    /// The spans by the first word alone: each run of units its marks keep is
    /// searched from its start, the search reading on past the run's end. A
    /// cut with a word between two units is searched whole.
    fn first_word(&self) -> Vec<(usize, usize)> {
        let (mut found, mut at) = (Vec::new(), 0usize);
        if self.join.worded_gaps > 0 || !self.kept.whole {
            self.search(&mut at, 0, self.bytes.len(), self.bytes.len(), &mut found);
            return found;
        }
        let keeps = self.keeps(0);
        let units = &self.cut.units;
        let mut unit = 0;
        while unit < units.len() {
            if keeps[unit] {
                let from = units[unit].0;
                while unit + 1 < units.len() && keeps[unit + 1] {
                    unit += 1;
                }
                let end = units[unit].1;
                self.search(&mut at, from, end, self.read_on(end), &mut found);
            }
            unit += 1;
        }
        found
    }

    /// The spans by the record's form: each unit both words' marks keep is
    /// searched inside itself, and a search reads on through each joint the
    /// check passes, from the last word before it where the unit before is
    /// not kept. The check is made at every joint, or with `room_only` at the
    /// joints with room. A cut with a word between two units is searched
    /// whole.
    fn form(&self, room_only: bool) -> Vec<(usize, usize)> {
        let (mut found, mut at) = (Vec::new(), 0usize);
        if self.join.worded_gaps > 0 || !self.kept.whole {
            self.search(&mut at, 0, self.bytes.len(), self.bytes.len(), &mut found);
            return found;
        }
        let words = Marked { marks: self.kept.column.marks(), wanted: self.wanted, keeps: [self.keeps(0), self.keeps(1)] };
        let check = Check { cut: self.cut, ranges: &self.join.ranges, kept: self.kept, tokens: self.tokens, bytes: self.bytes, words, gap: self.gap };
        for (unit, &(start, end)) in self.cut.units.iter().enumerate() {
            let on = (!room_only || check.has_room(unit + 1)) && check.passes(unit + 1);
            let stop = if on { self.read_on(end) } else { self.word_end(end) };
            if check.words.keeps[0][unit] && check.words.keeps[1][unit] {
                self.search(&mut at, start, end, stop, &mut found);
            } else if on {
                self.search(&mut at, self.last_word(start, end), end, stop, &mut found);
            }
        }
        found
    }
}

/// The milliseconds each of `arms` takes, the median over `rounds` rounds. In
/// a round every arm runs once, and the arm a round starts with moves on by
/// one each round, so no arm is always the first or the last.
fn rounds_ms(rounds: usize, arms: &mut [&mut dyn FnMut()]) -> Vec<f64> {
    let mut times: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); arms.len()];
    for round in 0..rounds {
        for turn in 0..arms.len() {
            let arm = (round + turn) % arms.len();
            let clock = Instant::now();
            arms[arm]();
            times[arm].push(clock.elapsed().as_secs_f64() * 1e3);
        }
    }
    times
        .iter_mut()
        .map(|taken| {
            taken.sort_by(f64::total_cmp);
            if taken.is_empty() { 0.0 } else { taken[taken.len() / 2] }
        })
        .collect()
}

/// One cut of a reading, with what it is counted as.
struct Rung<'r> {
    cut: Cut,
    /// The folds the cut's layer keeps, one for each unit it was made from.
    folds: Option<&'r Folds>,
    /// The bytes the reading keeps for each unit of the cut.
    kept: usize,
    /// The milliseconds the cut took to build.
    build_ms: f64,
    /// Whether an answer unit is proved by a match of whole units of it: the
    /// tokens and each grouping of them.
    splits: bool,
    /// Whether an answer is given in its units.
    answers: bool,
    /// The join of the kept readings over its units, in the `scan` reading.
    join: Option<Join>,
}

impl<'r> Rung<'r> {
    fn new(cut: Cut, kept: usize, build_ms: f64) -> Rung<'r> {
        Rung { cut, folds: None, kept, build_ms, splits: false, answers: false, join: None }
    }

    fn splits(mut self) -> Rung<'r> {
        self.splits = true;
        self
    }

    fn answers(mut self) -> Rung<'r> {
        self.answers = true;
        self
    }

    fn with_folds(mut self, folds: &'r Folds) -> Rung<'r> {
        if !folds.is_empty() {
            self.folds = Some(folds);
        }
        self
    }

    /// The cut `document` of `bytes`, the whole input as one unit, which an
    /// answer of a yes or a no is given in.
    fn document(bytes: &[u8]) -> Rung<'r> {
        Rung::new(Cut::of("document", &records_of(&RecordUnit::File, bytes)), 2 * std::mem::size_of::<usize>(), 0.0).answers()
    }
}

/// One reading of a file.
struct Reading<'r> {
    file: &'r str,
    genre: &'r str,
    /// `scan`, or the lens cut's name.
    label: String,
    bytes: &'r [u8],
    /// Its cuts, the tokens first.
    rungs: Vec<Rung<'r>>,
    /// Its significant tokens.
    significant: Vec<(usize, usize)>,
    /// The lens reading, where this is one.
    lens: Option<&'r trex::lens::Reading>,
    /// The tokens the reading's column is of, where it has one: the scan's
    /// tokens, or in the reading `slices` their slices.
    lexed: Option<&'r [Token]>,
    /// The scan's own tokens, where the reading has a column.
    lex: Option<&'r [Token]>,
    /// The readings a scan makes below every layer, where the reading has a
    /// column.
    kept: Option<&'r Kept<'r>>,
    /// In the reading `slices`, how many tokens the scan has and the
    /// milliseconds the pass that slices them took.
    sliced: Option<(usize, f64)>,
    /// Whether a member's fold is a JSON member's, whose value is written as
    /// JSON writes one.
    json: bool,
    /// How many times a pass over it is timed, and the milliseconds a lex of
    /// the file took.
    rounds: usize,
    lex_ms: f64,
}

/// The bytes the raw pattern `source`, of one character, takes as single
/// bytes: each byte the raw search of it finds whole, alone in an input.
fn bytes_of(source: &str) -> [bool; 256] {
    let pattern = match trex::bytepat::parse_raw(source.as_bytes()) {
        Ok(pattern) => pattern,
        Err(why) => stop(&format!("{source}: {why}")),
    };
    let regex = RawRegex::compile(&pattern);
    std::array::from_fn(|byte| regex.find_at(&[byte as u8], 0).is_some_and(|hit| hit.start == 0 && hit.end == 1))
}

/// One search over an input.
struct Search {
    /// The family the search is counted under, and the sort of its word where
    /// it has one.
    family: String,
    sort: &'static str,
    /// The pattern as written.
    source: String,
    /// A raw search over the bytes, parsed and compiled; `None` for a token
    /// pattern.
    raw: Option<(trex::bytepat::BytePat, RawRegex)>,
    /// A token pattern over the tokens; `None` for a raw search.
    pattern: Option<trex::ast::Pattern>,
    /// The fewest bytes a match of it takes.
    least: usize,
    /// The role it names, where it names one.
    role: Option<Role>,
    /// For a raw search of whole words, the words.
    words: Vec<String>,
    /// For a search of one whole word: the word and whether its letters fold,
    /// which the search of the other grain for the same word has too.
    twin: Option<(String, bool)>,
    /// For a raw search of a run of two words: the bytes its separator takes.
    gap: Option<[bool; 256]>,
}

impl Search {
    fn raw(family: &str, sort: &'static str, source: String, least: usize, words: &[&String], twin: Option<(String, bool)>) -> Search {
        let pattern = match trex::bytepat::parse_raw(source.as_bytes()) {
            Ok(pattern) => pattern,
            Err(why) => stop(&format!("{source}: {why}")),
        };
        let regex = RawRegex::compile(&pattern);
        Search { family: family.to_string(), sort, source, raw: Some((pattern, regex)), pattern: None, least, role: None, words: words.iter().map(|word| (*word).clone()).collect(), twin, gap: None }
    }

    /// The raw search of the run of the two words `pair` under `flags`, with
    /// the separator `between`, a raw pattern of one character, taken once or
    /// more where `more` says so.
    fn run(family: &str, sort: &'static str, flags: &str, pair: [&String; 2], between: &str, more: bool) -> Search {
        let [first, second] = pair;
        let times = if more { "+" } else { "" };
        let least = first.len() + 1 + second.len();
        let mut search = Search::raw(family, sort, format!(r"{flags}\b{first}{between}{times}{second}\b"), least, &pair, None);
        search.gap = Some(bytes_of(between));
        search
    }

    fn token(family: &str, sort: &'static str, source: String, least: usize, role: Option<Role>, twin: Option<(String, bool)>) -> Search {
        let pattern = match trex::parse(&source) {
            Ok(pattern) => pattern,
            Err(why) => stop(&format!("{source}: {}", why.msg)),
        };
        Search { family: family.to_string(), sort, source, raw: None, pattern: Some(pattern), least, role, words: Vec::new(), twin, gap: None }
    }

    /// The spans of the search over `reading`, or why the reading refuses it.
    fn spans(&self, reading: &Reading<'_>) -> Result<Vec<(usize, usize)>, String> {
        if let Some((_pattern, regex)) = &self.raw {
            return Ok(regex.find_iter(reading.bytes).map(|hit| (hit.start, hit.end)).collect());
        }
        let Some(pattern) = &self.pattern else {
            return Err("a search with no pattern".to_string());
        };
        let read = |spans: Vec<trex::engine::Span>| spans.iter().map(|span| (span.start(), span.end())).collect();
        match reading.lens {
            Some(lens) => trex::engine::scan_reading(pattern, lens).map(read),
            None => Ok(read(trex::scan(pattern, reading.bytes))),
        }
    }
}

/// The words and the runs of two a file's searches are made of.
struct Words {
    /// The words of each sort: common, middle, rare, hidden and absent.
    sorts: [(&'static str, Vec<String>); 5],
    /// A run of two words of each sort the file has one of, and a common word
    /// with a rare one in both orders.
    pairs: Vec<(&'static str, String, String)>,
}

/// A word no file read here has, for a search that finds nothing.
const ABSENT: &str = "zqxjkvwyzq";

/// The texts of two word tokens with one space between.
type Run<'a> = (&'a [u8], &'a [u8]);

/// The runs of word characters in `start..end` of `bytes`.
fn word_runs(bytes: &[u8], start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut open: Option<usize> = None;
    let mut at = start;
    while at < end {
        let (word, width) = match char_at(bytes, at) {
            Some((c, width)) if at + width <= end => (word_char(c), width),
            _no_whole_character => (false, 1),
        };
        match (word, open) {
            (true, None) => open = Some(at),
            (false, Some(from)) => {
                runs.push((from, at));
                open = None;
            }
            (true, Some(_)) | (false, None) => {}
        }
        at += width;
    }
    if let Some(from) = open {
        runs.push((from, end));
    }
    runs
}

/// Up to `each` of the texts `from` gives that `seen` does not hold yet.
fn unseen<'a>(from: impl Iterator<Item = &'a [u8]>, seen: &mut HashSet<&'a [u8]>, each: usize) -> Vec<String> {
    let mut words = Vec::new();
    for word in from {
        if words.len() == each {
            break;
        }
        if seen.insert(word) {
            words.push(String::from_utf8_lossy(word).into_owned());
        }
    }
    words
}

/// The words to search `bytes` for, read off `tokens`, its lex: `each` of the
/// most common texts made of word characters, `each` from the middle of that
/// list, and the first `each` seen once or twice; the `each` most common runs
/// of word characters inside a token that can hide a word, among those that
/// are no token's text; and a word the input does not have. And the runs of
/// two word tokens of three ASCII letters or more with one space between, the
/// most common, one from the middle of the list and one seen once; and the
/// first common word and the first rare word of three ASCII letters or more
/// as a pair in each order, whether or not the input has them side by side.
fn words_of(bytes: &[u8], tokens: &[Token], each: usize) -> Words {
    let mut counts: HashMap<&[u8], usize> = HashMap::new();
    let mut order: Vec<&[u8]> = Vec::new();
    let mut inner: HashMap<&[u8], usize> = HashMap::new();
    for token in tokens.iter().filter(|token| token.is_significant()) {
        let text = &bytes[token.start()..token.end()];
        if !is_word(text) {
            if hides(bytes, token.start(), token.end()) {
                for (from, to) in word_runs(bytes, token.start(), token.end()) {
                    *inner.entry(&bytes[from..to]).or_insert(0) += 1;
                }
            }
            continue;
        }
        let count = counts.entry(text).or_insert(0);
        if *count == 0 {
            order.push(text);
        }
        *count += 1;
    }
    let mut ranked: Vec<(&[u8], usize)> = counts.iter().map(|(&word, &count)| (word, count)).collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut seen = HashSet::new();
    let common = unseen(ranked.iter().map(|&(word, _count)| word), &mut seen, each);
    let middle = unseen(ranked.iter().skip(ranked.len() / 2).map(|&(word, _count)| word), &mut seen, each);
    let rare = unseen(order.iter().copied().filter(|word| counts[word] <= 2), &mut seen, each);
    let mut inside: Vec<(&[u8], usize)> = inner.iter().filter(|(word, _count)| !counts.contains_key(*word)).map(|(&word, &count)| (word, count)).collect();
    inside.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let hidden = unseen(inside.iter().map(|&(word, _count)| word), &mut seen, each);
    if bytes.windows(ABSENT.len()).any(|window| window == ABSENT.as_bytes()) {
        stop(&format!("the input has {ABSENT}, the word searched for as one it does not have"));
    }

    let plain = |text: &[u8]| text.len() >= 3 && text.iter().all(u8::is_ascii_alphabetic);
    let words: Vec<&Token> = tokens.iter().filter(|token| token.kind == TokenKind::Word).collect();
    let mut runs: HashMap<Run<'_>, usize> = HashMap::new();
    for pair in words.windows(2) {
        let (first, second) = (&bytes[pair[0].start()..pair[0].end()], &bytes[pair[1].start()..pair[1].end()]);
        if &bytes[pair[0].end()..pair[1].start()] == b" " && plain(first) && plain(second) {
            *runs.entry((first, second)).or_insert(0) += 1;
        }
    }
    let mut by_count: Vec<(Run<'_>, usize)> = runs.into_iter().collect();
    by_count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let once = by_count.iter().find(|(_run, count)| *count == 1);
    let mut pairs: Vec<(&'static str, String, String)> = Vec::new();
    for (sort, picked) in [("common", by_count.first()), ("middle", by_count.get(by_count.len() / 2)), ("rare", once)] {
        if let Some(&((first, second), _count)) = picked {
            let (first, second) = (String::from_utf8_lossy(first).into_owned(), String::from_utf8_lossy(second).into_owned());
            if !pairs.iter().any(|(_sort, a, b)| *a == first && *b == second) {
                pairs.push((sort, first, second));
            }
        }
    }
    // Words that are not picked for being next to each other: the first
    // common word and the first rare word of ASCII letters, in both orders,
    // and the first two common words of ASCII letters.
    let lettered = |list: &[String]| list.iter().find(|word| plain(word.as_bytes())).cloned();
    if let (Some(often), Some(seldom)) = (lettered(&common), lettered(&rare)) {
        pairs.push(("common then rare", often.clone(), seldom.clone()));
        pairs.push(("rare then common", seldom, often));
    }
    let mut commonest = common.iter().filter(|word| plain(word.as_bytes()));
    if let (Some(first), Some(second)) = (commonest.next(), commonest.next()) {
        pairs.push(("common then common", first.clone(), second.clone()));
    }
    Words { sorts: [("common", common), ("middle", middle), ("rare", rare), ("hidden", hidden), ("absent", vec![ABSENT.to_string()])], pairs }
}

/// The searches over a file whose words are `words`.
fn searches_of(words: &Words) -> Vec<Search> {
    let mut all = Vec::new();
    let letters = |word: &String| word.chars().count();
    for (sort, list) in &words.sorts {
        for word in list {
            all.push(Search::raw("raw word", sort, format!(r"\b{word}\b"), word.len(), &[word], Some((word.clone(), false))));
            all.push(Search::token("token word", sort, format!("\"{word}\""), word.len(), None, Some((word.clone(), false))));
            all.push(Search::raw("raw word (?i)", sort, format!(r"(?i)\b{word}\b"), letters(word), &[word], Some((word.clone(), true))));
            all.push(Search::token("token case orbit", sort, format!("(?orbit:case \"{word}\")"), letters(word), None, Some((word.clone(), true))));
        }
        if let [first, second, third, ..] = list.as_slice() {
            let three = [first, second, third];
            let least = first.len().min(second.len()).min(third.len());
            let fewest = letters(first).min(letters(second)).min(letters(third));
            all.push(Search::raw("raw one of three", sort, format!(r"\b(?:{first}|{second}|{third})\b"), least, &three, None));
            all.push(Search::raw("raw one of three (?i)", sort, format!(r"(?i)\b(?:{first}|{second}|{third})\b"), fewest, &three, None));
        }
    }
    for (sort, first, second) in &words.pairs {
        all.push(Search::run("raw run of two", sort, "", [first, second], r"\s", true));
        all.push(Search::run("raw run of two (?i)", sort, "(?i)", [first, second], r"\s", true));
        all.push(Search::run("raw run of two, one space", sort, "", [first, second], " ", false));
        all.push(Search::token("token run of two", sort, format!("\"{first}\" \"{second}\""), first.len() + second.len(), None, None));
    }
    for (family, source, least) in [(r"kind \W", r"\W", 1), (r"kind \N", r"\N", 1), (r"kind \Q", r"\Q", 2), (r"kind \P", r"\P", 1), (r"group \B", r"\B", 2)] {
        all.push(Search::token(family, "", source.to_string(), least, None, None));
    }
    all.push(Search::token(r"@super \W", "", r"@super \W".to_string(), 1, None, None));
    for role in [Role::Call, Role::Assign, Role::KeyValue, Role::List, Role::Numeric, Role::Plain] {
        let label = role.label();
        all.push(Search::token(&format!(r"@super:{label} \W"), "", format!(r"@super:{label} \W"), 1, Some(role), None));
        all.push(Search::token(&format!(r"@super:{label} \N"), "", format!(r"@super:{label} \N"), 1, Some(role), None));
        if let Some(word) = words.sorts[0].1.first() {
            all.push(Search::token(&format!("@super:{label} word"), "common", format!("@super:{label} \"{word}\""), word.len(), Some(role), None));
        }
    }
    all
}

/// The searches a lens reading adds for the roles its cuts have: each of a
/// record and a member as a unit atom and under its anchor.
fn lens_searches(rungs: &[Rung<'_>]) -> Vec<Search> {
    let mut all = Vec::new();
    for role in [Role::Record, Role::Member] {
        if !rungs.iter().any(|rung| rung.cut.by_role[role.code() as usize] > 0) {
            continue;
        }
        let label = role.label();
        all.push(Search::token(&format!(r"unit \{{{label}}}"), "", format!(r"\{{{label}}}"), 1, Some(role), None));
        all.push(Search::token(&format!(r"@super:{label} \W"), "", format!(r"@super:{label} \W"), 1, Some(role), None));
    }
    all
}

/// The matches of one search in each class of one cut, and what its rulings
/// got wrong.
#[derive(Clone)]
struct Tally {
    class: [u64; 5],
    first: [Option<(usize, usize)>; 5],
    /// The units holding a match, by role, and the bytes of those with no unit
    /// around them.
    holding: u64,
    holding_by_role: [u64; ROLES],
    holding_bytes: u64,
    /// The units a ruling rules out that hold a match.
    wrong_length: u64,
    wrong_role: u64,
    wrong_kind: u64,
    /// The units a match starts in and the units a match has a byte in, in a
    /// cut whose units are apart, for a search the kept readings rule on;
    /// the matches at a joint of it; and those among them at no joint that
    /// has room and passes the check.
    begun: u64,
    entered: u64,
    crossing: u64,
    unfound: u64,
}

impl Tally {
    fn new() -> Tally {
        Tally { class: [0; 5], first: [None; 5], holding: 0, holding_by_role: [0; ROLES], holding_bytes: 0, wrong_length: 0, wrong_role: 0, wrong_kind: 0, begun: 0, entered: 0, crossing: 0, unfound: 0 }
    }
}

/// What the check says of each joint of a cut for one run of two words:
/// whether the joint passes, and whether the units beside it leave room at it.
struct Passed {
    every: Vec<bool>,
    room: Vec<bool>,
}

/// An answer cut beside a cut a search is split against, while one search is
/// counted.
struct Pair {
    answer: usize,
    split: usize,
    /// The answer unit the matches being read are in, whether one of them is
    /// of whole units of the split cut, and where the first such match ends.
    unit: usize,
    proved: bool,
    proof_end: usize,
    count: Answered,
}

/// The matches counted by class.
#[derive(Clone, Default)]
struct Counted {
    searches: u64,
    matches: u64,
    class: [u64; 5],
}

/// What a cut is, counted over files.
#[derive(Clone, Default)]
struct Described {
    files: u64,
    bytes: u64,
    units: u64,
    empty: u64,
    nested: u64,
    crossing: u64,
    inside: u64,
    bare: u64,
    tokens: u64,
    tokens_in: u64,
    tokens_out: u64,
    tokens_across: u64,
    with_feed: u64,
    roles: BTreeMap<&'static str, u64>,
    folds: BTreeMap<&'static str, u64>,
    /// The 2 KiB chunks of the files, and for each role those a unit of the
    /// role starts in.
    chunks: u64,
    role_chunks: BTreeMap<&'static str, u64>,
}

/// What a cut keeps and costs, counted over files.
#[derive(Clone, Default)]
struct Sized {
    files: u64,
    bytes: u64,
    tokens: u64,
    units: u64,
    kept: u64,
    folds: u64,
    build_ms: f64,
    lex_ms: f64,
}

/// What a ruling rules out, counted over searches.
#[derive(Clone, Default)]
struct Ruled {
    searches: u64,
    units: u64,
    ruled: u64,
    clear: u64,
    wrong: u64,
    bytes: u64,
    ruled_bytes: u64,
    clear_bytes: u64,
    /// Whether the ruling is one of the kept readings, counted too by where a
    /// match starts, and then: the units no match starts in, the units no
    /// match has a byte in, and the ruled out that a match starts in and that
    /// a match has a byte in.
    by_start: bool,
    unbegun: u64,
    unentered: u64,
    wrong_begun: u64,
    wrong_entered: u64,
}

/// What the ruling of the units by both words and the check of the joints
/// rule out for a run of two words, counted over searches: the units, those
/// ruled out by both words' marks and those among them that hold a whole
/// match; the joints, those the check passes to the token cut, those a match
/// is at and those among them that the check rules out; the matches, with
/// those at a joint; and the joints the units beside them leave room at,
/// those among them the check passes, and the matches at a joint that are at
/// none of those.
#[derive(Clone, Default)]
struct Jointed {
    searches: u64,
    units: u64,
    ruled: u64,
    wrong_whole: u64,
    joints: u64,
    passed: u64,
    crossed: u64,
    wrong_crossed: u64,
    matches: u64,
    crossing: u64,
    room: u64,
    room_passed: u64,
    unfound: u64,
}

/// What the passes of a cut take for one run of two words, in milliseconds
/// and counted over files: the check over every joint, the check at the
/// joints with room, and the ruling of the units by both words' marks, beside
/// the pass that joins the marks, a lex, and the raw search of the run over
/// the file's bytes.
#[derive(Clone, Default)]
struct JointCost {
    files: u64,
    joints: u64,
    bearing: u64,
    check_ms: f64,
    room_ms: f64,
    units_ms: f64,
    join_ms: f64,
    lex_ms: f64,
    search_ms: f64,
}

/// What each way of searching a run of two words by a cut's units takes,
/// counted over files: the spans found, the gaps of the cut that hold a
/// word, and the milliseconds of the raw search, of the raw search again, of
/// one copy of the bytes, of the search by the first word alone, of the
/// search by the record's form with every joint checked and with the joints
/// with room, and of the raw search in its two other forms, waiting for a
/// run behind a wide part and looking for every run from the first start,
/// with the files where each of those forms reads apart from the plain one.
#[derive(Clone, Default)]
struct Formed {
    files: u64,
    spans: u64,
    worded: u64,
    ms: [f64; 8],
    apart: [u64; 2],
}

/// What searching one word by a cut's units takes, counted over files: the
/// spans found and the milliseconds of the raw search, of the raw search
/// again, of one copy of the bytes, and of the search of the units the
/// word's marks keep.
#[derive(Clone, Default)]
struct Worded {
    files: u64,
    spans: u64,
    ms: [f64; 4],
}

/// The readings a scan makes below every layer, counted over files: the bytes
/// each takes and the milliseconds each took to make, the column first, then
/// the scan's token reading, the byte values and the trigram sketch.
#[derive(Clone, Default)]
struct KeptSized {
    files: u64,
    bytes: u64,
    tokens: u64,
    sizes: [u64; 4],
    made_ms: [f64; 4],
    lex_ms: f64,
}

/// What joining the kept readings over a cut's units keeps and costs, counted
/// over files.
#[derive(Clone, Default)]
struct Joined {
    files: u64,
    bytes: u64,
    units: u64,
    places: u64,
    marks: u64,
    zero: u64,
    whole: u64,
    chunks: u64,
    filled: f64,
    passed: f64,
    build_ms: f64,
    lex_ms: f64,
}

/// What an answer cut needs of a search, counted over searches.
#[derive(Clone, Default)]
struct Answered {
    searches: u64,
    units: u64,
    holding: u64,
    proved: u64,
    unheld: u64,
    /// Whether the bytes that can hide a word are counted, and those bytes: all
    /// of them, and those in proved units.
    hides: bool,
    hiding: u64,
    hiding_proved: u64,
    /// The bytes in the answer units, and those after the first proving match
    /// of each proved unit, to the unit's end.
    unit_bytes: u64,
    after_proof: u64,
}

/// Everything counted, each row under its cells before the counts.
#[derive(Default)]
struct Totals {
    readings: BTreeMap<Vec<String>, (u64, u64)>,
    cuts: BTreeMap<Vec<String>, Described>,
    sizes: BTreeMap<Vec<String>, Sized>,
    kept: BTreeMap<Vec<String>, KeptSized>,
    sliced: BTreeMap<Vec<String>, Sliced>,
    joins: BTreeMap<Vec<String>, Joined>,
    joints: BTreeMap<Vec<String>, Jointed>,
    joint_costs: BTreeMap<Vec<String>, JointCost>,
    /// For each reading and genre: the files, the marks of their columns, and
    /// the milliseconds of one pass that counts the tokens of each mark,
    /// beside the lexes'.
    counts: BTreeMap<Vec<String>, (u64, u64, f64, f64)>,
    /// What each way of searching a run of two words by a cut's units takes.
    forms: BTreeMap<Vec<String>, Formed>,
    /// The searches of a run by a cut's units that give the raw search's
    /// spans, and each that differs, by reading, cut, file, pattern and way:
    /// the spans it gives and the raw search's.
    forms_held: u64,
    forms_differ: BTreeMap<Vec<String>, (u64, u64)>,
    /// What searching one word by a cut's units takes beside the raw search,
    /// by reading, cut, genre and the word's sort.
    words: BTreeMap<Vec<String>, Worded>,
    /// The searches of one word by a cut's units that give the raw search's
    /// spans, and each that differs, by reading, cut, file and pattern: the
    /// spans it gives and the raw search's.
    words_held: u64,
    words_differ: BTreeMap<Vec<String>, (u64, u64)>,
    /// The matches of a run of two words whose separator holds a byte that
    /// is none of the bytes read for it.
    off_gap: u64,
    classes: BTreeMap<Vec<String>, Counted>,
    examples: BTreeMap<(Vec<String>, Class), String>,
    held: BTreeMap<Vec<String>, (u64, u64)>,
    rules: BTreeMap<Vec<String>, Ruled>,
    answers: BTreeMap<Vec<String>, Answered>,
    refused: BTreeMap<Vec<String>, u64>,
    /// The searches whose spans came out of the order of their starts.
    unordered: BTreeMap<Vec<String>, u64>,
    /// The spans that start before the span before them ends, and the first.
    overlapping: BTreeMap<Vec<String>, (u64, String)>,
    /// The word pairs that differ on the token cut, by file and token pattern:
    /// the raw matches that are one whole token, the token pattern's matches
    /// that no word character touches, the spans one of the two has alone,
    /// and the first of those.
    twins_differ: BTreeMap<Vec<String>, (u64, u64, u64, String)>,
    /// The raw searches whose split gives other spans than the search, by file
    /// and pattern: the split's spans, the search's, and the first that differ.
    split_differ: BTreeMap<Vec<String>, (u64, u64, String)>,
    /// Each raw search of one word whose spans by the column are not the
    /// split's spans, by file and pattern: the spans by the column and the
    /// split's. One of the reading `slices` has that name before its file.
    column_differ: BTreeMap<Vec<String>, (u64, u64)>,
    /// The raw searches held to their split and to the column, in the scan's
    /// reading and in the reading `slices`.
    scan_held: Held,
    slices_held: Held,
    twins_held: u64,
    empty_matches: u64,
}

/// The raw searches of a reading that are held: those whose split gives the
/// search's spans from the reading's tokens, those the split leaves to the
/// bytes, and those of one word whose spans by the column are the split's.
#[derive(Default)]
struct Held {
    split: u64,
    left: u64,
    column: u64,
}

/// What slicing a scan's tokens makes and costs, counted over files: the
/// tokens, their slices, the bytes of the slices' column, and the
/// milliseconds the pass that slices the tokens and the pass that makes the
/// column took, beside a lex's.
#[derive(Clone, Default)]
struct Sliced {
    files: u64,
    bytes: u64,
    tokens: u64,
    slices: u64,
    column_bytes: u64,
    slicing_ms: f64,
    column_ms: f64,
    lex_ms: f64,
}

/// The cells `parts` as a row's key.
fn key(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_string()).collect()
}

/// `part` as a share of `of`, in percent; `-` where `of` is 0.
fn share(part: u64, of: u64) -> String {
    if of == 0 { "-".to_string() } else { format!("{:.2}%", 100.0 * part as f64 / of as f64) }
}

/// The milliseconds `run` takes, the median of `rounds` runs; 0 with no round.
fn median_ms(rounds: usize, mut run: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = Vec::with_capacity(rounds);
    for _round in 0..rounds {
        let clock = Instant::now();
        run();
        times.push(clock.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    if times.is_empty() { 0.0 } else { times[times.len() / 2] }
}

/// The lines of `bytes` as units, each without its line feed.
fn lines_of(bytes: &[u8]) -> Vec<(usize, usize, u8)> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (at, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' {
            lines.push((start, at, 0));
            start = at + 1;
        }
    }
    if start < bytes.len() {
        lines.push((start, bytes.len(), 0));
    }
    lines
}

/// The 2 KiB chunks of an input of `len` bytes as units.
fn chunks_of(len: usize) -> Vec<(usize, usize, u8)> {
    (0..len.div_ceil(CHUNK)).map(|chunk| (chunk * CHUNK, ((chunk + 1) * CHUNK).min(len), 0)).collect()
}

/// `tokens` as units.
fn token_units(tokens: &[Token]) -> Vec<(usize, usize, u8)> {
    tokens.iter().map(|token| (token.start(), token.end(), 0)).collect()
}

/// `units` as units, each with its role.
fn role_units(units: &[SuperToken]) -> Vec<(usize, usize, u8)> {
    units.iter().map(|unit| (unit.start, unit.end, unit.role.code() as u8)).collect()
}

/// The records of `bytes` under `unit`, as units with no role.
fn records_of(unit: &RecordUnit, bytes: &[u8]) -> Vec<(usize, usize, u8)> {
    match unit.records(bytes) {
        Ok(records) => records.into_iter().map(|(start, end)| (start, end, 0)).collect(),
        Err(why) => stop(&format!("the record unit {unit:?}: {why}")),
    }
}

/// Each run of `count` of `units` in order, from the first's start to the
/// last's end, the last run shorter where the units do not divide.
fn runs_of(units: &[(usize, usize, u8)], count: usize) -> Vec<(usize, usize, u8)> {
    units.chunks(count).map(|run| (run[0].0, run[run.len() - 1].1, 0)).collect()
}

/// The spans of the significant tokens among `tokens`.
fn significant(tokens: &[Token]) -> Vec<(usize, usize)> {
    tokens.iter().filter(|token| token.is_significant()).map(|token| (token.start(), token.end())).collect()
}

/// What a fold holds, by the unit it is of.
fn fold_name(fold: &UnitFold<'_>) -> &'static str {
    match fold {
        UnitFold::None => "none",
        UnitFold::Pixels(_) => "pixels",
        UnitFold::Wave(_) => "wave",
        UnitFold::Code(_) => "code",
        UnitFold::Rows(_) => "rows",
        UnitFold::Events(_) => "events",
        UnitFold::Json(JsonFold::Object(_)) => "object: len, keys, depth, bytes, path",
        UnitFold::Json(JsonFold::Array(_)) => "array: len, depth, bytes, path",
        UnitFold::Json(JsonFold::Member(_)) => "member: name, type, depth, bytes, path",
        UnitFold::Json(JsonFold::Record(_)) => "record: line, type, len, bytes, path",
        UnitFold::Xml(_) => "xml",
        UnitFold::Yaml(_) => "yaml",
        UnitFold::Mesh(_) => "mesh: index, corners, its file's own fields",
        UnitFold::Dicom(_) => "dicom: path, name, type, len, depth, bytes",
    }
}

impl Totals {
    /// Count one file of `genre` read through `lens` with the outcome `how`.
    fn reading(&mut self, genre: &str, lens: &str, how: &str, bytes: usize) {
        let entry = self.readings.entry(key(&[genre, lens, how])).or_default();
        entry.0 += 1;
        entry.1 += bytes as u64;
    }

    /// Count what each cut of `reading` is and keeps.
    fn describe(&mut self, reading: &Reading<'_>, lex_ms: f64) {
        let bytes = reading.bytes;
        if let Some(kept) = reading.kept {
            let counted = self.counts.entry(key(&[&reading.label, reading.genre])).or_default();
            counted.0 += 1;
            counted.1 += kept.ends.len() as u64;
            counted.2 += kept.count_ms;
            counted.3 += lex_ms;
        }
        match (reading.kept, reading.sliced) {
            (Some(kept), None) => {
                let entry = self.kept.entry(key(&[reading.genre])).or_default();
                entry.files += 1;
                entry.bytes += bytes.len() as u64;
                entry.tokens += kept.ends.len() as u64;
                for (sum, &size) in entry.sizes.iter_mut().zip(&kept.sizes) {
                    *sum += size as u64;
                }
                for (sum, &ms) in entry.made_ms.iter_mut().zip(&kept.made_ms) {
                    *sum += ms;
                }
                entry.lex_ms += lex_ms;
            }
            (Some(kept), Some((tokens, slicing_ms))) => {
                let entry = self.sliced.entry(key(&[reading.genre])).or_default();
                entry.files += 1;
                entry.bytes += bytes.len() as u64;
                entry.tokens += tokens as u64;
                entry.slices += kept.ends.len() as u64;
                entry.column_bytes += kept.sizes[0] as u64;
                entry.slicing_ms += slicing_ms;
                entry.column_ms += kept.made_ms[0];
                entry.lex_ms += lex_ms;
            }
            (None, _no_column) => {}
        }
        for (at, rung) in reading.rungs.iter().enumerate() {
            let cut = &rung.cut;
            let cells = key(&[&reading.label, &cut.name, reading.genre]);
            // The tokens' own marks are the column, which the `kept` rows size.
            if let Some(join) = rung.join.as_ref().filter(|_join| at > 0) {
                let entry = self.joins.entry(cells.clone()).or_default();
                entry.files += 1;
                entry.bytes += bytes.len() as u64;
                entry.units += cut.units.len() as u64;
                entry.places += join.places;
                entry.marks += join.marks;
                entry.zero += join.zero;
                entry.whole += join.whole;
                entry.chunks += join.chunks;
                entry.filled += join.filled;
                entry.passed += join.passed;
                entry.build_ms += join.build_ms;
                entry.lex_ms += lex_ms;
            }
            let entry = self.cuts.entry(cells.clone()).or_default();
            entry.files += 1;
            entry.bytes += bytes.len() as u64;
            entry.units += cut.units.len() as u64;
            entry.empty += cut.empty as u64;
            entry.nested += cut.nested as u64;
            entry.crossing += cut.crossing as u64;
            let (inside, bare) = cut.covered(bytes);
            entry.inside += inside;
            entry.bare += bare;
            entry.tokens += reading.significant.len() as u64;
            // A reading's first cut is its tokens, each a unit, but in the
            // reading `slices`, whose first cut is finer than the tokens.
            if at == 0 && reading.sliced.is_none() {
                entry.tokens_in += reading.significant.len() as u64;
            } else {
                for &(start, end) in reading.significant.iter().filter(|(start, end)| start < end) {
                    match cut.class_of(start, end).0 {
                        Class::Whole | Class::Inside => entry.tokens_in += 1,
                        Class::Outside => entry.tokens_out += 1,
                        Class::Joint | Class::Edge => entry.tokens_across += 1,
                    }
                }
            }
            entry.with_feed += cut.units.iter().filter(|&&(start, end)| bytes[start..end].contains(&b'\n')).count() as u64;
            for (code, &count) in cut.by_role.iter().enumerate().filter(|(_code, count)| **count > 0) {
                *entry.roles.entry(role_label(code)).or_insert(0) += count;
            }
            entry.chunks += bytes.len().div_ceil(CHUNK) as u64;
            let mut last = [usize::MAX; ROLES];
            for (&(start, _end), &role) in cut.units.iter().zip(&cut.roles).filter(|(_unit, role)| **role != 0) {
                let chunk = start / CHUNK;
                if last[usize::from(role)] != chunk {
                    last[usize::from(role)] = chunk;
                    *entry.role_chunks.entry(role_label(usize::from(role))).or_insert(0) += 1;
                }
            }
            match rung.folds {
                Some(folds) => {
                    for fold in folds.iter(bytes) {
                        *entry.folds.entry(fold_name(&fold)).or_insert(0) += 1;
                    }
                }
                None => *entry.folds.entry("none").or_insert(0) += cut.units.len() as u64,
            }
            let size = self.sizes.entry(cells).or_default();
            size.files += 1;
            size.bytes += bytes.len() as u64;
            size.tokens += reading.significant.len() as u64;
            size.units += cut.units.len() as u64;
            size.kept += (cut.units.len() * rung.kept) as u64;
            size.folds += rung.folds.map_or(0, Folds::len) as u64;
            size.build_ms += rung.build_ms;
            size.lex_ms += lex_ms;
        }
    }
}

/// Count `searches` over `reading`: each match's class against each cut, what
/// each ruling rules out, and what each answer cut needs.
fn count(reading: &mut Reading<'_>, searches: &[Search], totals: &mut Totals) {
    let bytes = reading.bytes;
    let label = reading.label.clone();
    let genre = reading.genre;

    // The cuts each role is found in, among those a search is split against.
    let mut homes: Vec<Vec<usize>> = vec![Vec::new(); ROLES];
    for (at, rung) in reading.rungs.iter().enumerate().filter(|(_at, rung)| rung.splits) {
        for (code, home) in homes.iter_mut().enumerate().skip(1) {
            if rung.cut.by_role[code] > 0 {
                home.push(at);
            }
        }
    }
    let members: Vec<Option<Members<'_>>> = reading
        .rungs
        .iter()
        .map(|rung| match rung.folds {
            Some(folds) if reading.json => Members::of(&rung.cut, folds, bytes),
            _no_member_folds => None,
        })
        .collect();

    // The bytes of the tokens that can hide a word, in each unit of each answer
    // cut, and last those in no one unit of it.
    let tokens = &reading.rungs[0].cut;
    let hiding_tokens: Vec<(usize, usize)> =
        tokens.units.iter().enumerate().filter(|&(unit, &(start, end))| tokens.part_count(unit) == 0 && hides(bytes, start, end)).map(|(_unit, &span)| span).collect();
    let hiding: Vec<Vec<u64>> = reading
        .rungs
        .iter()
        .map(|rung| {
            if !rung.answers {
                return Vec::new();
            }
            let mut held = vec![0u64; rung.cut.units.len() + 1];
            for &(start, end) in &hiding_tokens {
                held[rung.cut.around_of(start, end)] += (end - start) as u64;
            }
            held
        })
        .collect();
    let covered: Vec<u64> = reading.rungs.iter().map(|rung| rung.cut.covered(bytes).0).collect();
    let pairs: Vec<(usize, usize)> = (0..reading.rungs.len())
        .filter(|&answer| reading.rungs[answer].answers)
        .flat_map(|answer| (0..reading.rungs.len()).map(move |split| (answer, split)))
        .filter(|&(answer, split)| reading.rungs[split].splits && answer != split)
        .collect();

    // The raw matches of each word that are one whole token, for its token
    // pattern to be held to.
    let mut one_token: HashMap<(String, bool), Vec<(usize, usize)>> = HashMap::new();
    let mut newly: Vec<usize> = Vec::new();
    // Whether the passes over the joints are timed already: by the first run
    // of two words of the reading, by its first run of a common word before a
    // rare one, and by its first of a rare word before a common one.
    let mut joints_timed = [false; 4];
    // The sorts whose search of one word is timed already by the units its
    // marks keep: the first search of a word of each sort of the reading.
    let mut words_timed: HashSet<&'static str> = HashSet::new();
    let space = bytes_of(r"\s");
    // The reading `slices` counts the raw searches alone, and what it checks
    // is counted apart from what the scan's reading checks.
    let sliced = reading.sliced.is_some();
    let file = reading.file;
    let named = |source: &str| if sliced { key(&[&label, file, source]) } else { key(&[file, source]) };
    for (at, search) in searches.iter().enumerate() {
        if sliced && search.raw.is_none() {
            continue;
        }
        let mut spans = match search.spans(reading) {
            Ok(spans) => spans,
            Err(why) => {
                *totals.refused.entry(key(&[&label, &search.family, &why])).or_insert(0) += 1;
                continue;
            }
        };
        // The counts below read the spans in order of their starts.
        if !spans.windows(2).all(|pair| pair[0].0 <= pair[1].0) {
            *totals.unordered.entry(key(&[&label, &search.family])).or_insert(0) += 1;
            spans.sort_unstable();
        }
        for pair in spans.windows(2).filter(|pair| pair[1].0 < pair[0].1) {
            let entry = totals.overlapping.entry(key(&[&label, &search.family])).or_insert_with(|| (0, format!("{}\t{}\t{}", reading.file, search.source, around(bytes, pair[1].0, pair[1].1))));
            entry.0 += 1;
        }
        // What the kept readings say of a raw search of one word.
        let mut asked: Option<Asked> = None;
        // The marks the search of one word reads, as the column holds them:
        // 0 and the word's own.
        let mut one_marks: Option<Vec<u16>> = None;
        if let (Some(lexed), Some(lex), Some((pattern, _regex))) = (reading.lexed, reading.lex, &search.raw) {
            // The searches held, those the split leaves to the bytes, and
            // those of one word held by the column, of this reading.
            let held = if sliced { &mut totals.slices_held } else { &mut totals.scan_held };
            match Split::of(pattern) {
                Some(split) => {
                    asked = reading.kept.and_then(|kept| Asked::of(&split, kept, lex, bytes.len()));
                    if let Some(kept) = reading.kept
                        && let Some(places) = split.column_reads(&kept.column)
                    {
                        let mut marks: Vec<u16> = places.iter().map(|&place| kept.column.marks()[place]).collect();
                        marks.push(0);
                        marks.sort_unstable();
                        marks.dedup();
                        one_marks = Some(marks);
                    }
                    let by_tokens: Vec<(usize, usize)> = split.spans(bytes, lexed).iter().map(|span| (span.start(), span.end())).collect();
                    // The `marks` ruling is sound where the column gives the split's spans.
                    if let Some(by_column) = reading.kept.and_then(|kept| split.spans_by_column(bytes, lexed, &kept.column)) {
                        let same = by_column.len() == by_tokens.len() && by_column.iter().zip(&by_tokens).all(|(one, other)| (one.start(), one.end()) == *other);
                        if same {
                            held.column += 1;
                        } else {
                            totals.column_differ.insert(named(&search.source), (by_column.len() as u64, by_tokens.len() as u64));
                        }
                    }
                    let same = by_tokens.iter().zip(&spans).take_while(|(one, other)| one == other).count();
                    match by_tokens.get(same).or(spans.get(same)) {
                        Some(&(start, end)) => {
                            totals.split_differ.insert(named(&search.source), (by_tokens.len() as u64, spans.len() as u64, around(bytes, start, end)));
                        }
                        None => held.split += 1,
                    }
                }
                None => held.left += 1,
            }
        }
        // What the kept readings say of each word of a raw search of a run of
        // two words: of the one-word search of that word under the run's flags.
        // And the marks each of those one-word searches reads, as the column
        // holds them: 0 and the word's own.
        let (run, wanted): (Option<[Asked; 2]>, Option<[Vec<u16>; 2]>) = match (reading.lex, reading.kept, search.words.as_slice()) {
            (Some(lex), Some(kept), [first, second]) if asked.is_none() && search.family.starts_with("raw run of two") => {
                let flags = if search.source.starts_with("(?i)") { "(?i)" } else { "" };
                let one = |word: &String| {
                    let source = format!(r"{flags}\b{word}\b");
                    let pattern = match trex::bytepat::parse_raw(source.as_bytes()) {
                        Ok(pattern) => pattern,
                        Err(why) => stop(&format!("{source}: {why}")),
                    };
                    let split = Split::of(&pattern)?;
                    let asked = Asked::of(&split, kept, lex, bytes.len())?;
                    let mut marks: Vec<u16> = split.column_reads(&kept.column)?.iter().map(|&place| kept.column.marks()[place]).collect();
                    marks.push(0);
                    marks.sort_unstable();
                    marks.dedup();
                    Some((asked, marks))
                };
                one(first).zip(one(second)).map(|((first, first_marks), (second, second_marks))| ([first, second], [first_marks, second_marks])).unzip()
            }
            _no_run_of_two => (None, None),
        };
        if let (Some(_lexed), Some(twin), false) = (reading.lexed, &search.twin, sliced) {
            let tokens = &reading.rungs[0].cut;
            if search.raw.is_some() {
                let whole: Vec<(usize, usize)> = spans.iter().copied().filter(|&(start, end)| start < end && tokens.units.get(tokens.around_of(start, end)) == Some(&(start, end))).collect();
                one_token.insert(twin.clone(), whole);
            } else {
                let free: Vec<(usize, usize)> = spans.iter().copied().filter(|&(start, end)| !touched(bytes, start, end)).collect();
                match one_token.get(twin) {
                    Some(whole) => {
                        // Both are in order, so the first place they differ has a span one of them has alone.
                        let same = whole.iter().zip(&free).take_while(|(one, other)| one == other).count();
                        let differ = match (whole.get(same), free.get(same)) {
                            (Some(one), Some(other)) => Some(if one.0 <= other.0 { one } else { other }),
                            (Some(one), None) | (None, Some(one)) => Some(one),
                            (None, None) => None,
                        };
                        match differ {
                            Some(&(start, end)) => {
                                let alone = whole.iter().filter(|span| free.binary_search(span).is_err()).count() + free.iter().filter(|span| whole.binary_search(span).is_err()).count();
                                let entry = totals.twins_differ.entry(key(&[reading.file, &search.source])).or_insert_with(|| (0, 0, 0, around(bytes, start, end)));
                                entry.0 += whole.len() as u64;
                                entry.1 += free.len() as u64;
                                entry.2 += alone as u64;
                            }
                            None => totals.twins_held += 1,
                        }
                    }
                    None => panic!("{}: the raw search of the same word is counted first", search.source),
                }
            }
        }

        // Which units each ruling rules out for this search, in each cut.
        let role_rule: Vec<Option<u8>> = reading
            .rungs
            .iter()
            .enumerate()
            .map(|(rung_at, rung)| {
                let code = search.role?.code() as usize;
                let has_roles = rung.cut.by_role.iter().skip(1).any(|&count| count > 0);
                let elsewhere = homes[code].iter().any(|&home| home != rung_at);
                let one_role = rung.cut.around.is_empty() || rung.cut.by_role[code] == rung.cut.units.len() as u64;
                (rung.splits && has_roles && !elsewhere && one_role).then_some(code as u8)
            })
            .collect();
        let kind_rule: Vec<Option<Vec<bool>>> = members.iter().map(|members| members.as_ref().and_then(|members| members.ruled_out(search))).collect();
        // For a run of two words, what the check says of each joint of each
        // cut the kept readings are joined over.
        let checks: Vec<Option<Passed>> = reading
            .rungs
            .iter()
            .map(|rung| {
                let (join, kept, lexed, gap) = (rung.join.as_ref()?, reading.kept?, reading.lexed?, search.gap.as_ref()?);
                let [first, second] = run.as_ref()?;
                let check = Check { cut: &rung.cut, ranges: &join.ranges, kept, tokens: lexed, bytes, words: ByCounts { words: [first, second], ranges: &join.ranges }, gap };
                let room = (0..=rung.cut.units.len()).map(|joint| check.has_room(joint)).collect();
                Some(Passed { every: check.every(), room })
            })
            .collect();

        let id = (at + 1) as u32;
        let mut tallies: Vec<Tally> = vec![Tally::new(); reading.rungs.len()];
        let mut found: Vec<(Class, usize)> = vec![(Class::Outside, 0); reading.rungs.len()];
        let mut answered: Vec<Pair> = pairs.iter().map(|&(answer, split)| Pair { answer, split, unit: usize::MAX, proved: false, proof_end: 0, count: Answered::default() }).collect();
        let mut counted = 0u64;
        for &(start, end) in &spans {
            if start >= end {
                totals.empty_matches += u64::from(!sliced);
                continue;
            }
            counted += 1;
            for (rung_at, rung) in reading.rungs.iter_mut().enumerate() {
                let (class, outer) = rung.cut.class_of(start, end);
                found[rung_at] = (class, outer);
                let tally = &mut tallies[rung_at];
                tally.class[class as usize] += 1;
                if tally.first[class as usize].is_none() {
                    tally.first[class as usize] = Some((start, end));
                }
                newly.clear();
                rung.cut.hold(outer, id, &mut newly);
                for &unit in &newly {
                    let (from, to) = rung.cut.units[unit];
                    tally.holding += 1;
                    tally.holding_by_role[usize::from(rung.cut.roles[unit])] += 1;
                    if rung.cut.outer(unit) == rung.cut.whole() {
                        tally.holding_bytes += (to - from) as u64;
                    }
                    tally.wrong_length += u64::from(to - from < search.least);
                    if let Some(role) = role_rule[rung_at] {
                        tally.wrong_role += u64::from(rung.cut.roles[unit] != role);
                    }
                    if let Some(ruled) = &kind_rule[rung_at] {
                        tally.wrong_kind += u64::from(ruled[unit]);
                    }
                }
                // The kept readings rule on a raw search, in a cut they are joined over.
                if search.raw.is_some() && rung.join.is_some() {
                    let (begun, entered) = rung.cut.enter(start, end, id);
                    tally.begun += begun;
                    tally.entered += entered;
                    let (from, to) = rung.cut.cross(start, end, id);
                    tally.crossing += u64::from(from < to);
                    if let Some(passed) = &checks[rung_at] {
                        tally.unfound += u64::from(from < to && !(from..to).any(|joint| passed.room[joint] && passed.every[joint]));
                    }
                }
            }
            // A match of a run is its first word, bytes of its separator, and
            // its second word. The scan's reading counts each match once.
            if let (Some(gap), [first, second], false) = (&search.gap, search.words.as_slice(), sliced) {
                let between = match end.checked_sub(second.len()) {
                    Some(to) if start + first.len() <= to => bytes[start + first.len()..to].iter().all(|&byte| gap[usize::from(byte)]),
                    _shorter_than_its_words => false,
                };
                totals.off_gap += u64::from(!between);
            }
            for pair in &mut answered {
                let (_class, unit) = found[pair.answer];
                let whole = found[pair.split].0 == Class::Whole;
                let answer = &reading.rungs[pair.answer].cut;
                if unit == answer.whole() {
                    pair.count.unheld += 1;
                    continue;
                }
                if unit != pair.unit {
                    pair.close(&hiding[pair.answer], &answer.units);
                    pair.unit = unit;
                }
                if whole && !pair.proved {
                    pair.proved = true;
                    pair.proof_end = end;
                }
            }
        }

        let cells = |cut: &str| key(&[&label, cut, genre, &search.family, search.sort]);
        // The passes are timed for four runs of a reading: its first, and its
        // first of each of the three pairs not picked for being side by side.
        let slot = match search.sort {
            "common then rare" => 1,
            "rare then common" => 2,
            "common then common" => 3,
            _a_pair_found_side_by_side => 0,
        };
        let time_joints = !joints_timed[slot] && run.is_some() && search.gap.is_some();
        joints_timed[slot] |= time_joints;
        // The search of one word is timed by the units its marks keep for the
        // first raw word of each sort of the reading.
        let time_words = search.family == "raw word" && one_marks.is_some() && words_timed.insert(search.sort);
        let search_ms = if time_joints {
            median_ms(reading.rounds, || match search.spans(reading) {
                Ok(again) => {
                    std::hint::black_box(again);
                }
                Err(why) => stop(&format!("{} over {}: a search that ran once and then refused: {why}", search.source, reading.file)),
            })
        } else {
            0.0
        };
        for (rung_at, rung) in reading.rungs.iter().enumerate() {
            let (cut, tally) = (&rung.cut, &tallies[rung_at]);
            assert_eq!(tally.class.iter().sum::<u64>(), counted, "{} over {}: the classes of {} do not add up to its matches", search.source, reading.file, cut.name);
            let entry = totals.classes.entry(cells(&cut.name)).or_default();
            entry.searches += 1;
            entry.matches += counted;
            for (class, count) in entry.class.iter_mut().zip(tally.class) {
                *class += count;
            }
            for class in Class::ALL {
                if let Some((start, end)) = tally.first[class as usize] {
                    totals.examples.entry((key(&[&label, &cut.name, &search.family]), class)).or_insert_with(|| format!("{}\t{}\t{}", reading.file, search.source, around(bytes, start, end)));
                }
            }
            let units = cut.units.len() as u64;
            if cut.by_role.iter().skip(1).any(|&count| count > 0) {
                for (code, &count) in cut.by_role.iter().enumerate().filter(|(_code, count)| **count > 0) {
                    let mut held = cells(&cut.name);
                    held.push(role_label(code).to_string());
                    let entry = totals.held.entry(held).or_insert((0, 0));
                    entry.0 += count;
                    entry.1 += tally.holding_by_role[code];
                }
            }
            // A ruling's units ruled out, those among them that hold a match,
            // and the bytes of those ruled out with no unit around them; and,
            // for a ruling of the kept readings, the ruled out that a match
            // starts in and that a match has a byte in.
            let mut rule = |ruling: &str, ruled: u64, wrong: u64, ruled_bytes: u64, by_start: Option<(u64, u64)>| {
                let mut cells = cells(&cut.name);
                cells.push(ruling.to_string());
                let entry = totals.rules.entry(cells).or_default();
                entry.searches += 1;
                entry.units += units;
                entry.ruled += ruled;
                entry.clear += units - tally.holding;
                entry.wrong += wrong;
                entry.bytes += covered[rung_at];
                entry.ruled_bytes += ruled_bytes;
                entry.clear_bytes += covered[rung_at] - tally.holding_bytes;
                if let Some((begun, entered)) = by_start {
                    entry.by_start = true;
                    entry.unbegun += units - tally.begun;
                    entry.unentered += units - tally.entered;
                    entry.wrong_begun += begun;
                    entry.wrong_entered += entered;
                }
            };
            rule("length", cut.lengths.partition_point(|&length| (length as usize) < search.least) as u64, tally.wrong_length, cut.short_bytes(search.least), None);
            if cut.by_role.iter().skip(1).any(|&count| count > 0) {
                match (search.role, role_rule[rung_at]) {
                    (Some(_role), Some(code)) => {
                        let others = cut.role_bytes.iter().sum::<u64>() - cut.role_bytes[usize::from(code)];
                        rule("role", units - cut.by_role[usize::from(code)], tally.wrong_role, others, None);
                    }
                    (Some(_role_of_another_cut), None) => {}
                    (None, _no_ruling) => rule("role", 0, 0, 0, None),
                }
            }
            if rung.folds.is_some() {
                match &kind_rule[rung_at] {
                    Some(ruled) => {
                        let outer = |unit: usize| cut.outer(unit) == cut.whole();
                        let ruled_bytes: u64 = cut.units.iter().enumerate().filter(|&(unit, _span)| ruled[unit] && outer(unit)).map(|(_unit, &(start, end))| (end - start) as u64).sum();
                        rule("fold", ruled.iter().filter(|&&out| out).count() as u64, tally.wrong_kind, ruled_bytes, None);
                    }
                    None => rule("fold", 0, 0, 0, None),
                }
            }
            if let (Some(join), Some(kept), true) = (&rung.join, reading.kept, search.raw.is_some()) {
                let len = bytes.len();
                match (&asked, &run) {
                    (Some(asked), _no_run) => {
                        let counts = ruled_out(cut, id, |unit| asked.rules_out(kept, cut.units[unit], join.ranges[unit], len));
                        // A token is its own unit and a chunk its own, so the
                        // tokens the marks leave are those the search reads
                        // that hold a byte, and the chunks the chunk readings
                        // leave are those the split keeps.
                        if rung_at == 0 {
                            let read = u64::from(asked.read[asked.read.len() - 1]);
                            assert_eq!(units - counts[0].units, read - cut.empty as u64, "{} over {}: the tokens its marks leave", search.source, reading.file);
                        }
                        if let (Some(held), "chunks") = (&asked.held, cut.name.as_str()) {
                            assert_eq!(units - counts[1].units, u64::from(held[held.len() - 1]), "{} over {}: the chunks its chunk readings leave", search.source, reading.file);
                        }
                        for (ruling, out) in JOINED.iter().zip(counts) {
                            if asked.held.is_some() || *ruling == "marks" {
                                rule(ruling, out.units, out.holding, out.bytes, Some((out.begun, out.entered)));
                            }
                        }
                        // The word searched by the units its marks keep, held
                        // to the raw search's spans and then timed beside it.
                        // The cuts above the tokens alone.
                        if let (true, Some(marks), Some((_pattern, regex)), Some(lexed), true) = (time_words, &one_marks, &search.raw, reading.lexed, rung_at > 0 && cut.name != "tokens") {
                            let hunt = Hunt { cut, join, kept, tokens: lexed, bytes, regex, wanted: [marks, marks], gap: &space, space: &space };
                            let found = hunt.first_word();
                            if found == spans {
                                totals.words_held += 1;
                            } else {
                                totals.words_differ.insert(key(&[&label, &cut.name, reading.file, &search.source]), (found.len() as u64, spans.len() as u64));
                            }
                            let raw = || regex.find_iter(bytes).map(|hit| (hit.start, hit.end)).collect::<Vec<(usize, usize)>>();
                            let ms = rounds_ms(
                                reading.rounds,
                                &mut [
                                    &mut || {
                                        std::hint::black_box(raw());
                                    },
                                    &mut || {
                                        std::hint::black_box(raw());
                                    },
                                    &mut || {
                                        std::hint::black_box(bytes.to_vec());
                                    },
                                    &mut || {
                                        std::hint::black_box(hunt.first_word());
                                    },
                                ],
                            );
                            let worded = totals.words.entry(key(&[&label, &cut.name, genre, search.sort])).or_default();
                            worded.files += 1;
                            worded.spans += spans.len() as u64;
                            for (sum, taken) in worded.ms.iter_mut().zip(ms) {
                                *sum += taken;
                            }
                        }
                    }
                    (None, Some([first, second])) => {
                        rule("no reading", 0, 0, 0, Some((0, 0)));
                        // A match of the run begins with a match of its first
                        // word and ends with a match of its second.
                        let counts = ruled_out(cut, id, |unit| {
                            let one = first.rules_out(kept, cut.units[unit], join.ranges[unit], len);
                            let other = second.rules_out(kept, cut.units[unit], join.ranges[unit], len);
                            [one[0], one[1], one[3], one[0] || other[0], one[1] || other[1], one[3] || other[3]]
                        });
                        let by_chunks = first.held.is_some() && second.held.is_some();
                        for (ruling, out) in RUN_OF_TWO.iter().zip(counts) {
                            if by_chunks || ruling.ends_with(" marks") {
                                rule(ruling, out.units, out.holding, out.bytes, Some((out.begun, out.entered)));
                            }
                        }
                        // The units by both words' marks, and each joint by
                        // its check at the token cut.
                        if let (Some(passed), Some(lexed), Some(gap)) = (&checks[rung_at], reading.lexed, &search.gap) {
                            let check = Check { cut, ranges: &join.ranges, kept, tokens: lexed, bytes, words: ByCounts { words: [first, second], ranges: &join.ranges }, gap };
                            let both = counts[3];
                            assert_eq!(check.ruled(), both.units, "{} over {}: the units of {} both words' marks rule out", search.source, reading.file, cut.name);
                            let entry = totals.joints.entry(cells(&cut.name)).or_default();
                            entry.searches += 1;
                            entry.units += units;
                            entry.ruled += both.units;
                            entry.wrong_whole += both.holding;
                            entry.matches += counted;
                            entry.crossing += tally.crossing;
                            entry.unfound += tally.unfound;
                            let mut joints = 0;
                            for joint in (0..=cut.units.len()).filter(|&joint| cut.is_joint(joint, len)) {
                                let (at, passes, room) = (cut.crossed[joint] == id, passed.every[joint], passed.room[joint]);
                                joints += 1;
                                entry.passed += u64::from(passes);
                                entry.crossed += u64::from(at);
                                entry.wrong_crossed += u64::from(at && !passes);
                                entry.room += u64::from(room);
                                entry.room_passed += u64::from(room && passes);
                            }
                            entry.joints += joints;
                            if time_joints {
                                let check_ms = median_ms(reading.rounds, || {
                                    std::hint::black_box(check.every());
                                });
                                let room_ms = median_ms(reading.rounds, || {
                                    std::hint::black_box(check.where_room());
                                });
                                let units_ms = median_ms(reading.rounds, || {
                                    std::hint::black_box(check.ruled());
                                });
                                let cost = totals.joint_costs.entry(key(&[&label, &cut.name, genre, search.sort])).or_default();
                                cost.files += 1;
                                cost.joints += joints;
                                cost.bearing += kept.bearing.len() as u64;
                                cost.check_ms += check_ms;
                                cost.room_ms += room_ms;
                                cost.units_ms += units_ms;
                                cost.join_ms += join.build_ms;
                                cost.lex_ms += reading.lex_ms;
                                cost.search_ms += search_ms;
                            }
                        }
                        // The run searched by the cut's units, three ways,
                        // each held to the raw search's spans and then timed
                        // beside it. The cuts above the tokens alone.
                        if let (Some([first_marks, second_marks]), Some((_pattern, regex)), Some(lexed), Some(gap), true) = (&wanted, &search.raw, reading.lexed, &search.gap, rung_at > 0 && cut.name != "tokens") {
                            let hunt = Hunt { cut, join, kept, tokens: lexed, bytes, regex, wanted: [first_marks, second_marks], gap, space: &space };
                            let ways = [("first word", hunt.first_word()), ("form, every joint", hunt.form(false)), ("form, joints with room", hunt.form(true))];
                            for (way, found) in &ways {
                                if *found == spans {
                                    totals.forms_held += 1;
                                } else {
                                    totals.forms_differ.insert(key(&[&label, &cut.name, reading.file, &search.source, way]), (found.len() as u64, spans.len() as u64));
                                }
                            }
                            if time_joints {
                                let raw = || regex.find_iter(bytes).map(|hit| (hit.start, hit.end)).collect::<Vec<(usize, usize)>>();
                                // The raw search in the two other forms a scan's
                                // table can choose for it, each held to the raw
                                // search's spans before it is timed.
                                let routed = match trex::parse_bytes(&search.source) {
                                    Ok(routed) => routed,
                                    Err(why) => stop(&format!("{}: {}", search.source, why.msg)),
                                };
                                let input = trex::lattice::Input::new(bytes);
                                // A form that reads as the plain search does is
                                // the plain search, and is timed as it.
                                let by_route = |route: ScanRoute| match trex::engine::scan_by_route(route, &routed, &input) {
                                    Some(found) => found.iter().map(|span| (span.start(), span.end())).collect::<Vec<(usize, usize)>>(),
                                    None => raw(),
                                };
                                let mut apart = [0_u64; 2];
                                for (slot, (way, route)) in [("raw search waiting", ScanRoute::Waiting), ("raw search every run", ScanRoute::EveryRun)].into_iter().enumerate() {
                                    apart[slot] = u64::from(trex::engine::scan_by_route(route, &routed, &input).is_some());
                                    let found = by_route(route);
                                    if found == spans {
                                        totals.forms_held += 1;
                                    } else {
                                        totals.forms_differ.insert(key(&[&label, &cut.name, reading.file, &search.source, way]), (found.len() as u64, spans.len() as u64));
                                    }
                                }
                                let ms = rounds_ms(
                                    reading.rounds,
                                    &mut [
                                        &mut || {
                                            std::hint::black_box(raw());
                                        },
                                        &mut || {
                                            std::hint::black_box(raw());
                                        },
                                        &mut || {
                                            std::hint::black_box(bytes.to_vec());
                                        },
                                        &mut || {
                                            std::hint::black_box(hunt.first_word());
                                        },
                                        &mut || {
                                            std::hint::black_box(hunt.form(false));
                                        },
                                        &mut || {
                                            std::hint::black_box(hunt.form(true));
                                        },
                                        &mut || {
                                            std::hint::black_box(by_route(ScanRoute::Waiting));
                                        },
                                        &mut || {
                                            std::hint::black_box(by_route(ScanRoute::EveryRun));
                                        },
                                    ],
                                );
                                let formed = totals.forms.entry(key(&[&label, &cut.name, genre, search.sort])).or_default();
                                formed.files += 1;
                                formed.spans += spans.len() as u64;
                                formed.worded += join.worded_gaps;
                                for (sum, read_apart) in formed.apart.iter_mut().zip(apart) {
                                    *sum += read_apart;
                                }
                                for (sum, taken) in formed.ms.iter_mut().zip(ms) {
                                    *sum += taken;
                                }
                            }
                        }
                    }
                    (None, None) => {
                        for ruling in JOINED {
                            rule(ruling, 0, 0, 0, None);
                        }
                    }
                }
            }
        }
        for mut pair in answered {
            pair.close(&hiding[pair.answer], &reading.rungs[pair.answer].cut.units);
            let (answer, split) = (&reading.rungs[pair.answer].cut, &reading.rungs[pair.split].cut);
            let entry = totals.answers.entry(key(&[&label, &answer.name, &split.name, genre, &search.family, search.sort])).or_default();
            entry.searches += 1;
            entry.units += answer.units.len() as u64;
            entry.holding += pair.count.holding;
            entry.proved += pair.count.proved;
            entry.unheld += pair.count.unheld;
            entry.unit_bytes += covered[pair.answer];
            entry.after_proof += pair.count.after_proof;
            if pair.split == 0 && search.raw.is_some() {
                entry.hides = true;
                entry.hiding += hiding[pair.answer][..answer.units.len()].iter().sum::<u64>();
                entry.hiding_proved += pair.count.hiding_proved;
            }
        }
    }
}

impl Pair {
    /// Count the answer unit whose matches were read, with `hiding` the bytes
    /// that can hide a word in each unit of the answer cut and `units` its
    /// units.
    fn close(&mut self, hiding: &[u64], units: &[(usize, usize)]) {
        if self.unit == usize::MAX {
            return;
        }
        self.count.holding += 1;
        if self.proved {
            self.count.proved += 1;
            self.count.hiding_proved += hiding[self.unit];
            self.count.after_proof += (units[self.unit].1 - self.proof_end) as u64;
        }
        self.unit = usize::MAX;
        self.proved = false;
    }
}

/// What to read: a file, the genre it is counted under, and the lens
/// expression it is read through beside the scan.
struct Input {
    path: PathBuf,
    genre: String,
    lens: String,
}

/// Read one file as a scan reads it and through its lens, and count both.
fn measure(input: &Input, each: usize, rounds: usize, totals: &mut Totals) {
    let file = input.path.file_name().map_or_else(|| input.path.display().to_string(), |name| name.to_string_lossy().into_owned());
    let genre = input.genre.as_str();
    let bytes = match std::fs::read(&input.path) {
        Ok(bytes) => bytes,
        Err(why) => stop(&format!("{}: {why}", input.path.display())),
    };
    if bytes.is_empty() {
        totals.reading(genre, "scan", "no bytes", 0);
        return;
    }
    totals.reading(genre, "scan", "scan", bytes.len());
    let tokens = trex::lexer::lex(&bytes);
    let lex_ms = median_ms(rounds, || {
        std::hint::black_box(trex::lexer::lex(&bytes));
    });
    let units = trex::supertoken::supertokens_from(&tokens, &bytes);
    let units_ms = median_ms(rounds, || {
        std::hint::black_box(trex::supertoken::supertokens_from(&tokens, &bytes));
    });
    let lines = lines_of(&bytes);
    let lines_ms = median_ms(rounds, || {
        std::hint::black_box(lines_of(&bytes));
    });
    if lines != records_of(&RecordUnit::Line, &bytes) {
        stop(&format!("{}: the lines read here are not the record unit `line`'s", input.path.display()));
    }
    let paragraphs = records_of(&RecordUnit::Paragraph, &bytes);
    let paragraphs_ms = median_ms(rounds, || {
        std::hint::black_box(records_of(&RecordUnit::Paragraph, &bytes));
    });
    let apart = 2 * std::mem::size_of::<usize>();
    let mut rungs = vec![
        Rung::new(Cut::of("tokens", &token_units(&tokens)), std::mem::size_of::<Token>(), lex_ms).splits(),
        Rung::new(Cut::of("role units", &role_units(&units)), std::mem::size_of::<SuperToken>(), units_ms).splits(),
        Rung::new(Cut::of("lines", &lines), std::mem::size_of::<usize>(), lines_ms).answers(),
        Rung::new(Cut::of("paragraphs", &paragraphs), apart, paragraphs_ms).answers(),
    ];
    for count in RUNS {
        let runs_ms = median_ms(rounds, || {
            std::hint::black_box(runs_of(&paragraphs, count));
        });
        rungs.push(Rung::new(Cut::of(&format!("{count} paragraphs"), &runs_of(&paragraphs, count)), apart, runs_ms).answers());
    }
    rungs.push(Rung::document(&bytes));
    rungs.push(Rung::new(Cut::of("chunks", &chunks_of(bytes.len())), 0, 0.0));
    let chunked = Chunked::of(&bytes, rounds);
    let space = bytes_of(r"\s");
    let kept = Kept::of(&bytes, &tokens, &chunked, &space, rounds);
    for (at, rung) in rungs.iter_mut().enumerate() {
        // The tokens' own marks are the column, so no pass over them is timed.
        rung.join = Some(Join::of(&rung.cut, &kept, bytes.len(), if at == 0 { 0 } else { rounds }));
    }
    let words = words_of(&bytes, &tokens, each);
    let searches = searches_of(&words);
    let mut scan = Reading {
        file: &file,
        genre,
        label: "scan".to_string(),
        bytes: &bytes,
        rungs,
        significant: significant(&tokens),
        lens: None,
        lexed: Some(&tokens),
        lex: Some(&tokens),
        kept: Some(&kept),
        sliced: None,
        json: false,
        rounds,
        lex_ms,
    };
    totals.describe(&scan, lex_ms);
    count(&mut scan, &searches, totals);
    drop(scan);

    // The reading `slices`: each token every search reads whole cut into its
    // token slices, a column over the slices, and the scan's layers above
    // them, the tokens the first.
    let whole = |place: usize, _token: &Token| kept.column.reads_whole(place);
    let slices = trex::split::sliced(&bytes, &tokens, whole);
    let slicing_ms = median_ms(rounds, || {
        std::hint::black_box(trex::split::sliced(&bytes, &tokens, whole));
    });
    drop(kept);
    let kept = Kept::of(&bytes, &slices, &chunked, &space, rounds);
    let mut rungs = vec![
        Rung::new(Cut::of("slices", &token_units(&slices)), std::mem::size_of::<Token>(), slicing_ms),
        Rung::new(Cut::of("tokens", &token_units(&tokens)), std::mem::size_of::<Token>(), 0.0),
        Rung::new(Cut::of("role units", &role_units(&units)), std::mem::size_of::<SuperToken>(), 0.0),
        Rung::new(Cut::of("lines", &lines), std::mem::size_of::<usize>(), 0.0),
        Rung::new(Cut::of("paragraphs", &paragraphs), apart, 0.0),
    ];
    for count in RUNS {
        rungs.push(Rung::new(Cut::of(&format!("{count} paragraphs"), &runs_of(&paragraphs, count)), apart, 0.0));
    }
    rungs.push(Rung::new(Cut::of("document", &records_of(&RecordUnit::File, &bytes)), apart, 0.0));
    rungs.push(Rung::new(Cut::of("chunks", &chunks_of(bytes.len())), 0, 0.0));
    for (at, rung) in rungs.iter_mut().enumerate() {
        // The slices' own marks are the column, so no pass over them is timed.
        rung.join = Some(Join::of(&rung.cut, &kept, bytes.len(), if at == 0 { 0 } else { rounds }));
    }
    let mut over_slices = Reading {
        file: &file,
        genre,
        label: "slices".to_string(),
        bytes: &bytes,
        rungs,
        significant: significant(&tokens),
        lens: None,
        lexed: Some(&slices),
        lex: Some(&tokens),
        kept: Some(&kept),
        sliced: Some((tokens.len(), slicing_ms)),
        json: false,
        rounds,
        lex_ms,
    };
    totals.describe(&over_slices, lex_ms);
    count(&mut over_slices, &searches, totals);
    drop(over_slices);
    drop(kept);

    let expr = match trex::lens::parse(&input.lens) {
        Ok(expr) => expr,
        Err(why) => stop(&format!("--lens {}: {why}", input.lens)),
    };
    let read = match trex::lens::read(&bytes, &expr) {
        Ok(read) => read,
        Err(why) => {
            totals.reading(genre, &input.lens, &format!("refused: {why}"), bytes.len());
            return;
        }
    };
    let path = read.path.join(" ");
    totals.reading(genre, &input.lens, &path, bytes.len());
    if path == "standard" {
        return;
    }
    let read_ms = median_ms(rounds, || match trex::lens::read(&bytes, &expr) {
        Ok(again) => {
            std::hint::black_box(again);
        }
        Err(why) => stop(&format!("{}: {} read once and then refused: {why}", input.path.display(), input.lens)),
    });
    let own = read.bytes.as_slice();
    let cut_tokens = read.flat_tokens();
    let mut rungs = vec![
        Rung::new(Cut::of("tokens", &token_units(cut_tokens)), std::mem::size_of::<Token>(), read_ms).splits(),
        Rung::new(Cut::of("partition", &role_units(&read.supertokens)), std::mem::size_of::<SuperToken>(), 0.0).splits().with_folds(&read.folds),
    ];
    for layer in &read.layers {
        rungs.push(Rung::new(Cut::of(&layer.name, &role_units(&layer.units)), std::mem::size_of::<SuperToken>(), 0.0).splits().with_folds(&layer.folds));
    }
    // A cut of records alone, none inside another, is one an answer is given in.
    for rung in rungs.iter_mut().skip(1) {
        let records = rung.cut.by_role[Role::Record.code() as usize];
        rung.answers = records > 0 && records == rung.cut.units.len() as u64 && rung.cut.around.is_empty();
    }
    rungs.push(Rung::new(Cut::of("lines", &lines_of(own)), std::mem::size_of::<usize>(), 0.0).answers());
    rungs.push(Rung::document(own));
    rungs.push(Rung::new(Cut::of("chunks", &chunks_of(own.len())), 0, 0.0));
    let own_words;
    let mut lens_all = if own == bytes.as_slice() {
        searches
    } else {
        own_words = words_of(own, &trex::lexer::lex(own), each);
        searches_of(&own_words)
    };
    lens_all.extend(lens_searches(&rungs));
    let cut_name = read.path.last().map_or("lens", |name| *name);
    let mut lens = Reading {
        file: &file,
        genre,
        label: cut_name.to_string(),
        bytes: own,
        rungs,
        significant: significant(cut_tokens),
        lens: Some(&read),
        lexed: None,
        lex: None,
        kept: None,
        sliced: None,
        json: matches!(cut_name, "json" | "jsonl"),
        rounds,
        lex_ms,
    };
    totals.describe(&lens, lex_ms);
    count(&mut lens, &lens_all, totals);
}

/// The genre of a file named with no `--genre` before it: its name up to its
/// first `_`.
fn genre_of(path: &Path) -> String {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
    name.split('_').next().map_or_else(|| name.clone(), str::to_string)
}

/// Every file the corpus manifest lists in its text category under `dir`, each
/// read through `lens`, its type its genre where the corpus holds `GENRE_FILES`
/// of the type or more, and `other` otherwise.
fn corpus_files(dir: &Path, lens: &str) -> Vec<Input> {
    let mut folders: HashMap<&str, &str> = HashMap::new();
    let mut listed: Vec<(PathBuf, &str)> = Vec::new();
    for line in MANIFEST.lines() {
        if let Some(rest) = line.strip_prefix("#dir\t") {
            match rest.split_once('\t') {
                Some((source, folder)) => folders.insert(source, folder),
                None => stop(&format!("tools/corpus.tsv: {line:?} names no folder")),
            };
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if let [source, path, kind, "text", ..] = fields.as_slice() {
            match folders.get(source) {
                Some(folder) => listed.push((dir.join(folder).join(path), if *kind == "-" { "untyped" } else { kind })),
                None => stop(&format!("tools/corpus.tsv names no folder for {source}")),
            }
        }
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (_path, kind) in &listed {
        *counts.entry(kind).or_insert(0) += 1;
    }
    listed.into_iter().map(|(path, kind)| Input { path, genre: if counts[kind] >= GENRE_FILES { kind.to_string() } else { "other".to_string() }, lens: lens.to_string() }).collect()
}

/// The value the option `name` takes.
fn value_of(name: &str, value: Option<String>) -> String {
    match value {
        Some(value) => value,
        None => stop(&format!("{name} takes a value")),
    }
}

/// The count the option `name` takes.
fn count_of(name: &str, value: Option<String>) -> usize {
    let value = value_of(name, value);
    match value.parse() {
        Ok(count) => count,
        Err(why) => stop(&format!("{name} {value}: {why}")),
    }
}

/// The counts of `rows` added together under the cells `keep` picks of each
/// row's cells.
fn gathered<T: Clone>(rows: &BTreeMap<Vec<String>, T>, keep: &[usize], add: impl Fn(&mut T, &T)) -> BTreeMap<Vec<String>, T> {
    let mut all: BTreeMap<Vec<String>, T> = BTreeMap::new();
    for (cells, counts) in rows {
        let kept: Vec<String> = keep.iter().map(|&at| cells[at].clone()).collect();
        match all.get_mut(&kept) {
            Some(sum) => add(sum, counts),
            None => {
                all.insert(kept, counts.clone());
            }
        }
    }
    all
}

/// The shares of a row's matches in each class.
fn class_shares(counts: &Counted) -> String {
    counts.class.iter().map(|&count| share(count, counts.matches)).collect::<Vec<_>>().join("\t")
}

impl Totals {
    fn print(&self) {
        println!("reading\tgenre\tlens\tread as\tfiles\tbytes");
        for (cells, (files, bytes)) in &self.readings {
            println!("reading\t{}\t{files}\t{bytes}", cells.join("\t"));
        }
        println!("cut\treading\tcut\tgenre\tfiles\tbytes\tunits\twith no byte\tinside another\toverlapping another\tbytes in units\tbytes outside units, no whitespace\ttokens\ttokens in a unit\ttokens outside every unit\ttokens across a unit's edge\tunits with a line feed\troles\tfolds\tchunks\tchunks a unit of each role starts in");
        for (cells, cut) in &self.cuts {
            let listed = |counts: &BTreeMap<&'static str, u64>| counts.iter().map(|(name, count)| format!("{name}={count}")).collect::<Vec<_>>().join(", ");
            println!(
                "cut\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                cells.join("\t"),
                cut.files,
                cut.bytes,
                cut.units,
                cut.empty,
                cut.nested,
                cut.crossing,
                cut.inside,
                cut.bare,
                cut.tokens,
                cut.tokens_in,
                cut.tokens_out,
                cut.tokens_across,
                cut.with_feed,
                listed(&cut.roles),
                listed(&cut.folds),
                cut.chunks,
                listed(&cut.role_chunks)
            );
        }
        let per = |part: f64, of: f64| if of == 0.0 { "-".to_string() } else { format!("{:.4}", part / of) };
        println!("size\treading\tcut\tgenre\tfiles\tbytes\ttokens\tunits\tunits a token\tbytes kept\tbytes kept a byte\tfold records\tbuild ms\tlex ms\tbuild in lexes");
        for (cells, size) in &self.sizes {
            println!(
                "size\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{}",
                cells.join("\t"),
                size.files,
                size.bytes,
                size.tokens,
                size.units,
                per(size.units as f64, size.tokens as f64),
                size.kept,
                per(size.kept as f64, size.bytes as f64),
                size.folds,
                size.build_ms,
                size.lex_ms,
                per(size.build_ms, size.lex_ms)
            );
        }
        println!("kept\tgenre\tfiles\tbytes\ttokens\tcolumn bytes\tcolumn ms\tscan reading bytes\tscan reading ms\tbyte values bytes\tbyte values ms\tsketch bytes\tsketch ms\tlex ms");
        for (cells, kept) in &self.kept {
            let each: Vec<String> = kept.sizes.iter().zip(&kept.made_ms).map(|(size, ms)| format!("{size}\t{ms:.3}")).collect();
            println!("kept\t{}\t{}\t{}\t{}\t{}\t{:.3}", cells.join("\t"), kept.files, kept.bytes, kept.tokens, each.join("\t"), kept.lex_ms);
        }
        println!("sliced\tgenre\tfiles\tbytes\ttokens\tslices\tslices a token\tslice column bytes\tslice column bytes a byte\tslicing ms\tslice column ms\tlex ms\tslicing in lexes\tslice column in lexes");
        for (cells, sliced) in &self.sliced {
            println!(
                "sliced\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{:.3}\t{}\t{}",
                cells.join("\t"),
                sliced.files,
                sliced.bytes,
                sliced.tokens,
                sliced.slices,
                per(sliced.slices as f64, sliced.tokens as f64),
                sliced.column_bytes,
                per(sliced.column_bytes as f64, sliced.bytes as f64),
                sliced.slicing_ms,
                sliced.column_ms,
                sliced.lex_ms,
                per(sliced.slicing_ms, sliced.lex_ms),
                per(sliced.column_ms, sliced.lex_ms)
            );
        }
        let join_cells = |join: &Joined| {
            let bytes_kept = 2 * join.marks + 4 * (join.units + join.files);
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{}\t{}\t{}\t{}\t{}",
                join.files,
                join.bytes,
                join.units,
                join.places,
                join.marks,
                bytes_kept,
                per(bytes_kept as f64, join.bytes as f64),
                join.zero,
                share(join.zero, join.units),
                join.build_ms,
                join.lex_ms,
                per(join.build_ms, join.lex_ms),
                join.whole,
                join.chunks,
                per(join.filled, join.whole as f64),
                per(join.passed, join.whole as f64)
            )
        };
        let add_joined = |sum: &mut Joined, more: &Joined| {
            sum.files += more.files;
            sum.bytes += more.bytes;
            sum.units += more.units;
            sum.places += more.places;
            sum.marks += more.marks;
            sum.zero += more.zero;
            sum.whole += more.whole;
            sum.chunks += more.chunks;
            sum.filled += more.filled;
            sum.passed += more.passed;
            sum.build_ms += more.build_ms;
            sum.lex_ms += more.lex_ms;
        };
        let joined = "files\tbytes\tunits\ttoken places\tmarks kept\tbytes kept\tbytes kept a byte\tunits with the mark 0\tshare\tbuild ms\tlex ms\tbuild in lexes\tunits with a whole chunk inside\twhole chunks inside them\tmean share of the joined filter's bits set\tmean chance the joined filter passes a text";
        println!("join\treading\tcut\tgenre\t{joined}");
        for (cells, join) in &self.joins {
            println!("join\t{}\t{}", cells.join("\t"), join_cells(join));
        }
        println!("joins\treading\tcut\t{joined}");
        for (cells, join) in &gathered(&self.joins, &[0, 1], add_joined) {
            println!("joins\t{}\t{}", cells.join("\t"), join_cells(join));
        }
        let add_counted = |sum: &mut Counted, more: &Counted| {
            sum.searches += more.searches;
            sum.matches += more.matches;
            for (class, count) in sum.class.iter_mut().zip(more.class) {
                *class += count;
            }
        };
        let names: Vec<&str> = Class::ALL.iter().map(|class| class.name()).collect();
        println!("class\treading\tcut\tgenre\tfamily\tsort\tsearches\tmatches\t{}", names.join("\t"));
        for (cells, counts) in &self.classes {
            let each: Vec<String> = counts.class.iter().map(u64::to_string).collect();
            println!("class\t{}\t{}\t{}\t{}", cells.join("\t"), counts.searches, counts.matches, each.join("\t"));
        }
        println!("share\treading\tcut\tfamily\tsort\tsearches\tmatches\t{}", names.join("\t"));
        for (cells, counts) in &gathered(&self.classes, &[0, 1, 3, 4], add_counted) {
            println!("share\t{}\t{}\t{}\t{}", cells.join("\t"), counts.searches, counts.matches, class_shares(counts));
        }
        println!("genre\treading\tcut\tgenre\tgrain\tsearches\tmatches\t{}", names.join("\t"));
        let mut by_grain: BTreeMap<Vec<String>, Counted> = BTreeMap::new();
        for (cells, counts) in &self.classes {
            let grain = if cells[3].starts_with("raw ") { "raw searches" } else { "token patterns" };
            add_counted(by_grain.entry(key(&[&cells[0], &cells[1], &cells[2], grain])).or_default(), counts);
        }
        for (cells, counts) in &by_grain {
            println!("genre\t{}\t{}\t{}\t{}", cells.join("\t"), counts.searches, counts.matches, class_shares(counts));
        }
        println!("example\treading\tcut\tfamily\tclass\tfile\tpattern\tbytes around");
        for ((cells, class), example) in &self.examples {
            println!("example\t{}\t{}\t{example}", cells.join("\t"), class.name());
        }
        println!("held\treading\tcut\tgenre\tfamily\tsort\trole\tunits\tunits holding a match");
        for (cells, (units, holding)) in &self.held {
            println!("held\t{}\t{units}\t{holding}", cells.join("\t"));
        }
        let add_ruled = |sum: &mut Ruled, more: &Ruled| {
            sum.searches += more.searches;
            sum.units += more.units;
            sum.ruled += more.ruled;
            sum.clear += more.clear;
            sum.wrong += more.wrong;
            sum.bytes += more.bytes;
            sum.ruled_bytes += more.ruled_bytes;
            sum.clear_bytes += more.clear_bytes;
            sum.by_start |= more.by_start;
            sum.unbegun += more.unbegun;
            sum.unentered += more.unentered;
            sum.wrong_begun += more.wrong_begun;
            sum.wrong_entered += more.wrong_entered;
        };
        // The cells counted by where a match starts, for a ruling of the kept
        // readings: the units no match starts in and no match has a byte in,
        // as counts or as shares of the units, then the two counts of ruled-out
        // units.
        let by_start = |ruled: &Ruled, shares: bool| {
            if !ruled.by_start {
                return "-\t-\t-\t-".to_string();
            }
            let of_units = |count: u64| if shares { share(count, ruled.units) } else { count.to_string() };
            format!("{}\t{}\t{}\t{}", of_units(ruled.unbegun), of_units(ruled.unentered), ruled.wrong_begun, ruled.wrong_entered)
        };
        let starts = "no match starts in\tno match has a byte in\truled out that a match starts in\truled out that a match has a byte in";
        println!(
            "rule\treading\tcut\tgenre\tfamily\tsort\truling\tsearches\tunits\truled out\tholding no match\truled out and holding a match\tbytes in units\tbytes in units ruled out\tbytes in units holding no match\t{starts}"
        );
        for (cells, ruled) in &self.rules {
            println!(
                "rule\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                cells.join("\t"),
                ruled.searches,
                ruled.units,
                ruled.ruled,
                ruled.clear,
                ruled.wrong,
                ruled.bytes,
                ruled.ruled_bytes,
                ruled.clear_bytes,
                by_start(ruled, false)
            );
        }
        println!("rules\treading\tcut\tfamily\tsort\truling\tsearches\tunits\truled out\tholding no match\truled out and holding a match\tbytes in units ruled out\tbytes in units holding no match\t{starts}");
        for (cells, ruled) in &gathered(&self.rules, &[0, 1, 3, 4, 5], add_ruled) {
            println!(
                "rules\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                cells.join("\t"),
                ruled.searches,
                ruled.units,
                share(ruled.ruled, ruled.units),
                share(ruled.clear, ruled.units),
                ruled.wrong,
                share(ruled.ruled_bytes, ruled.bytes),
                share(ruled.clear_bytes, ruled.bytes),
                by_start(ruled, true)
            );
        }
        let add_jointed = |sum: &mut Jointed, more: &Jointed| {
            sum.searches += more.searches;
            sum.units += more.units;
            sum.ruled += more.ruled;
            sum.wrong_whole += more.wrong_whole;
            sum.joints += more.joints;
            sum.passed += more.passed;
            sum.crossed += more.crossed;
            sum.wrong_crossed += more.wrong_crossed;
            sum.matches += more.matches;
            sum.crossing += more.crossing;
            sum.room += more.room;
            sum.room_passed += more.room_passed;
            sum.unfound += more.unfound;
        };
        let jointed = "searches\tunits\truled out by both words' marks\tof them holding a whole match\tjoints\tpassed to the token cut\tjoints a match is at\tof them ruled out\tmatches\tmatches at a joint\tjoints with room\tof them passed\tmatches at a joint and at none with room that passes";
        println!("joint\treading\tcut\tgenre\tfamily\tsort\t{jointed}");
        for (cells, joint) in &self.joints {
            println!(
                "joint\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                cells.join("\t"),
                joint.searches,
                joint.units,
                joint.ruled,
                joint.wrong_whole,
                joint.joints,
                joint.passed,
                joint.crossed,
                joint.wrong_crossed,
                joint.matches,
                joint.crossing,
                joint.room,
                joint.room_passed,
                joint.unfound
            );
        }
        println!("joints\treading\tcut\tfamily\tsort\t{jointed}");
        for (cells, joint) in &gathered(&self.joints, &[0, 1, 3, 4], add_jointed) {
            println!(
                "joints\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                cells.join("\t"),
                joint.searches,
                joint.units,
                share(joint.ruled, joint.units),
                joint.wrong_whole,
                joint.joints,
                share(joint.passed, joint.joints),
                joint.crossed,
                joint.wrong_crossed,
                joint.matches,
                joint.crossing,
                share(joint.room, joint.joints),
                joint.room_passed,
                joint.unfound
            );
        }
        println!(
            "jointcost\treading\tcut\tgenre\tpair\tfiles\tjoints\ttokens that are a word or read by every search\tcheck ms\tcheck where room ms\tunits ms\tjoin ms\tlex ms\tsearch ms\tcheck in lexes\tcheck where room in lexes"
        );
        for (cells, cost) in &self.joint_costs {
            println!(
                "jointcost\t{}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{}\t{}",
                cells.join("\t"),
                cost.files,
                cost.joints,
                cost.bearing,
                cost.check_ms,
                cost.room_ms,
                cost.units_ms,
                cost.join_ms,
                cost.lex_ms,
                cost.search_ms,
                per(cost.check_ms, cost.lex_ms),
                per(cost.room_ms, cost.lex_ms)
            );
        }
        let add_formed = |sum: &mut Formed, more: &Formed| {
            sum.files += more.files;
            sum.spans += more.spans;
            sum.worded += more.worded;
            for (taken, added) in sum.ms.iter_mut().zip(more.ms) {
                *taken += added;
            }
            for (taken, added) in sum.apart.iter_mut().zip(more.apart) {
                *taken += added;
            }
        };
        let formed_cells = |formed: &Formed| {
            let each: Vec<String> = formed.ms.iter().map(|ms| format!("{ms:.3}")).collect();
            format!("{}\t{}\t{}\t{}\t{}\t{}", formed.files, formed.spans, formed.worded, each.join("\t"), formed.apart[0], formed.apart[1])
        };
        let ways = "files\tspans\tgaps holding a word\traw search ms\traw search again ms\tbytes copied ms\tfirst word ms\tform, every joint ms\tform, joints with room ms\traw search waiting ms\traw search every run ms\tfiles waiting reads apart\tfiles every run reads apart";
        println!("form\treading\tcut\tgenre\tpair\t{ways}");
        for (cells, formed) in &self.forms {
            println!("form\t{}\t{}", cells.join("\t"), formed_cells(formed));
        }
        println!("forms\treading\tcut\tpair\t{ways}");
        for (cells, formed) in &gathered(&self.forms, &[0, 1, 3], add_formed) {
            println!("forms\t{}\t{}", cells.join("\t"), formed_cells(formed));
        }
        let add_worded = |sum: &mut Worded, more: &Worded| {
            sum.files += more.files;
            sum.spans += more.spans;
            for (taken, added) in sum.ms.iter_mut().zip(more.ms) {
                *taken += added;
            }
        };
        let worded_cells = |worded: &Worded| {
            let each: Vec<String> = worded.ms.iter().map(|ms| format!("{ms:.3}")).collect();
            format!("{}\t{}\t{}", worded.files, worded.spans, each.join("\t"))
        };
        let word_ways = "files\tspans\traw search ms\traw search again ms\tbytes copied ms\tby the units the word's marks keep ms";
        println!("word\treading\tcut\tgenre\tsort\t{word_ways}");
        for (cells, worded) in &self.words {
            println!("word\t{}\t{}", cells.join("\t"), worded_cells(worded));
        }
        println!("words\treading\tcut\tsort\t{word_ways}");
        for (cells, worded) in &gathered(&self.words, &[0, 1, 3], add_worded) {
            println!("words\t{}\t{}", cells.join("\t"), worded_cells(worded));
        }
        println!("counts\treading\tgenre\tfiles\tmarks\tbytes of a count for each mark\tcounting ms\tlex ms\tcounting in lexes");
        for (cells, (files, marks, count_ms, lex_ms)) in &self.counts {
            println!("counts\t{}\t{files}\t{marks}\t{}\t{count_ms:.3}\t{lex_ms:.3}\t{}", cells.join("\t"), files * (4 << 16), per(*count_ms, *lex_ms));
        }
        let add_answered = |sum: &mut Answered, more: &Answered| {
            sum.searches += more.searches;
            sum.units += more.units;
            sum.holding += more.holding;
            sum.proved += more.proved;
            sum.unheld += more.unheld;
            sum.hides |= more.hides;
            sum.hiding += more.hiding;
            sum.hiding_proved += more.hiding_proved;
            sum.unit_bytes += more.unit_bytes;
            sum.after_proof += more.after_proof;
        };
        let answer_cells = |answered: &Answered| {
            let hidden = if answered.hides { format!("{}\t{}\t{}", answered.hiding, answered.hiding_proved, share(answered.hiding_proved, answered.hiding)) } else { "-\t-\t-".to_string() };
            format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{hidden}\t{}\t{}\t{}",
                answered.searches,
                answered.units,
                answered.holding,
                answered.proved,
                answered.holding - answered.proved,
                share(answered.holding - answered.proved, answered.holding),
                answered.unheld,
                answered.unit_bytes,
                answered.after_proof,
                share(answered.after_proof, answered.unit_bytes)
            )
        };
        let counts = "searches\tunits\tholding a match\tproved\tby other matches alone\tshare of the holding\tmatches in no one unit\tbytes that can hide a word\tof them in proved units\tshare\tbytes in units\tof them after a unit's first proving match\tshare";
        println!("answer\treading\tanswer cut\tsplit cut\tgenre\tfamily\tsort\t{counts}");
        for (cells, answered) in &self.answers {
            println!("answer\t{}\t{}", cells.join("\t"), answer_cells(answered));
        }
        println!("answers\treading\tanswer cut\tsplit cut\tfamily\tsort\t{counts}");
        for (cells, answered) in &gathered(&self.answers, &[0, 1, 2, 4, 5], add_answered) {
            println!("answers\t{}\t{}", cells.join("\t"), answer_cells(answered));
        }
        println!(
            "checked\t{} raw searches held to their split\t{} left to the bytes\t{} word pairs held on the token cut\t{} matches with no byte",
            self.scan_held.split, self.scan_held.left, self.twins_held, self.empty_matches
        );
        let wrong: u64 = self.rules.values().map(|ruled| ruled.wrong).sum();
        println!("checked\t{} rule rows\t{wrong} units ruled out that hold a match", self.rules.len());
        // A ruling by both words of a run is of the units that hold a whole
        // match, so a match may start in a unit it rules out.
        let begun: u64 = self.rules.iter().filter(|(cells, _ruled)| !cells[5].starts_with("both words")).map(|(_cells, ruled)| ruled.wrong_begun).sum();
        println!("checked\t{begun} units ruled out that a match starts in, the rulings by both words of a run left out");
        let (whole, crossed): (u64, u64) = self.joints.values().fold((0, 0), |(whole, crossed), joint| (whole + joint.wrong_whole, crossed + joint.wrong_crossed));
        println!(
            "checked\t{} joint rows\t{whole} units ruled out by both words' marks that hold a whole match\t{crossed} joints a match is at that the check rules out\t{} matches of a run whose separator holds another byte",
            self.joints.len(),
            self.off_gap
        );
        let unfound: u64 = self.joints.values().map(|joint| joint.unfound).sum();
        println!("checked\t{unfound} matches at a joint that are at no joint with room that passes");
        println!("checked\t{} searches of a run by a cut's units or by the raw search's other forms that give the raw search's spans\t{} that differ", self.forms_held, self.forms_differ.len());
        for (cells, (found, raw)) in &self.forms_differ {
            println!("checked\ta search of a run by a cut's units that differs\t{}\t{found} spans\t{raw} by the raw search", cells.join("\t"));
        }
        println!("checked\t{} searches of one word by a cut's units that give the raw search's spans\t{} that differ", self.words_held, self.words_differ.len());
        for (cells, (found, raw)) in &self.words_differ {
            println!("checked\ta search of one word by a cut's units that differs\t{}\t{found} spans\t{raw} by the raw search", cells.join("\t"));
        }
        println!("checked\t{} raw searches of one word whose spans by the column are their split's", self.scan_held.column);
        println!(
            "checked\t{} raw searches held to their split over the slices\t{} left to the bytes\t{} of one word whose spans by the slices' column are their split's",
            self.slices_held.split, self.slices_held.left, self.slices_held.column
        );
        for (cells, (by_column, by_tokens)) in &self.column_differ {
            println!("checked\ta raw search whose spans by the column differ\t{}\t{by_column} spans by the column\t{by_tokens} by the split", cells.join("\t"));
        }
        for (cells, count) in &self.refused {
            println!("checked\trefused\t{}\t{count}", cells.join("\t"));
        }
        for (cells, count) in &self.unordered {
            println!("checked\tsearches whose spans were out of order and were sorted\t{}\t{count}", cells.join("\t"));
        }
        for (cells, (count, first)) in &self.overlapping {
            println!("checked\tspans starting before the span before them ends\t{}\t{count}\t{first}", cells.join("\t"));
        }
        for (cells, (by_tokens, by_bytes, first)) in &self.split_differ {
            println!("checked\ta raw search whose split differs\t{}\t{by_tokens} spans by the split\t{by_bytes} by the search\t{first}", cells.join("\t"));
        }
        for (cells, (whole, free, alone, first)) in &self.twins_differ {
            println!(
                "checked\ta word pair that differs on the token cut\t{}\t{whole} raw matches that are one whole token\t{free} token pattern matches no word character touches\t{alone} spans one of them has alone\t{first}",
                cells.join("\t")
            );
        }
    }
}

fn main() {
    assert!(Role::ALL.iter().all(|role| (role.code() as usize) < ROLES), "a role's code has a place in the counts");
    let mut inputs: Vec<Input> = Vec::new();
    let (mut each, mut rounds) = (WORDS, ROUNDS);
    let (mut genre, mut lens): (Option<String>, String) = (None, "detect".to_string());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--words" => each = count_of(&arg, args.next()),
            "--rounds" => rounds = count_of(&arg, args.next()),
            "--genre" => genre = Some(value_of(&arg, args.next())),
            "--lens" => lens = value_of(&arg, args.next()),
            "--corpus" => inputs.extend(corpus_files(Path::new(&value_of(&arg, args.next())), &lens)),
            _a_file => {
                let path = PathBuf::from(&arg);
                let genre = genre.as_deref().map_or_else(|| genre_of(&path), str::to_string);
                inputs.push(Input { path, genre, lens: lens.clone() });
            }
        }
    }
    if inputs.is_empty() {
        stop("usage: where_a_match_is_against_each_coarser_cut [--genre NAME] [--lens EXPR] <file>... [--corpus DIR] [--words N] [--rounds N]");
    }
    println!("trex {}", trex::version());
    let mut totals = Totals::default();
    let clock = Instant::now();
    for (at, input) in inputs.iter().enumerate() {
        measure(input, each, rounds, &mut totals);
        if inputs.len() < 40 || (at + 1) % 100 == 0 || at + 1 == inputs.len() {
            eprintln!("read {} of {}: {}, {:.1} s in all", at + 1, inputs.len(), input.path.display(), clock.elapsed().as_secs_f64());
        }
    }
    totals.print();
}
