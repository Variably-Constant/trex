//! A raw search answered at a coarser cut by the step each unit makes on the
//! search's automaton.
//!
//! The search automaton of a pattern is the pattern's position automaton
//! started afresh at every byte. Its state between two bytes is the set of
//! positions alive there: those a match that has begun can take its next
//! byte at. A match ends at a byte that a position able to close the pattern
//! took. Where no position is alive, no match that has begun is still
//! running: an idle place, which no match crosses.
//!
//! A unit, a token or the bytes between two tokens, changes the state by its
//! bytes alone. From an idle place what it does depends on its text and on
//! nothing else, so it is made once for a text and looked up after: the
//! positions alive at its end, and whether a match ends in it. That is the
//! text's idle step. A unit met with positions alive is read by its bytes.
//!
//! [`Stepper::spans`] runs the automaton over an input's tokens by their
//! steps. The idle places at the units' edges cut the input into regions. A
//! region in which no step marked an end holds no match, and the search reads
//! none of its bytes. A region in which one did is read by the search itself,
//! which finds there what it finds over the whole input, since every match
//! is inside one region.
//!
//! The automaton is made from the pattern with the assertions that take no
//! byte left out, `\b`, `^` and `$` among them. It then matches wherever the
//! pattern does, so a region holds every match of the pattern, and the search
//! reads the assertions.

use std::collections::HashMap;

use crate::byte_search::RawRegex;
use crate::bytepat::{ByteAutomaton, BytePat};
use crate::engine::Span;
use crate::token::Token;

/// What a unit's bytes do to a search automaton from an idle place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// The positions alive at the unit's end.
    pub alive: u64,
    /// Whether a match ends in the unit or at its end.
    pub ends: bool,
}

/// What a stretch of bytes does to a search automaton whatever is alive at
/// its start: the positions alive at its end from the starts inside it and
/// from each position alive at its start, and which of those end a match in
/// it. Relations compose in order, the empty stretch being the identity, so a
/// stretch's relation is the composition of its parts' relations, and the
/// parts can be read apart from each other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relation {
    /// The positions alive at the end where none is alive at the start.
    fresh: u64,
    /// For each position, the positions alive at the end where it alone is
    /// alive at the start.
    rows: Vec<u64>,
    /// Whether a match ends in the stretch where no position is alive at its
    /// start.
    ends_fresh: bool,
    /// The positions that, alone alive at the start, see a match end in the
    /// stretch.
    ends_from: u64,
}

impl Relation {
    /// The relation of the empty stretch, for an automaton of `positions`
    /// positions.
    #[must_use]
    pub fn identity(positions: usize) -> Relation {
        Relation { fresh: 0, rows: (0..positions).map(|position| 1 << position).collect(), ends_fresh: false, ends_from: 0 }
    }

    /// What the stretch does to the positions `alive`.
    #[must_use]
    pub fn apply(&self, alive: u64) -> Step {
        let (mut out, mut left) = (self.fresh, alive);
        while left != 0 {
            out |= self.rows[left.trailing_zeros() as usize];
            left &= left - 1;
        }
        Step { alive: out, ends: self.ends_fresh || alive & self.ends_from != 0 }
    }

    /// The relation of this stretch and then `later`.
    #[must_use]
    pub fn then(&self, later: &Relation) -> Relation {
        let fresh = later.apply(self.fresh);
        let mut ends_from = self.ends_from;
        let mut rows = Vec::with_capacity(self.rows.len());
        for (position, &row) in self.rows.iter().enumerate() {
            let step = later.apply(row);
            ends_from |= u64::from(step.ends) << position;
            rows.push(step.alive);
        }
        Relation { fresh: fresh.alive, rows, ends_fresh: self.ends_fresh || fresh.ends, ends_from }
    }
}

/// A number for each distinct text among an input's tokens, from 0 up, the
/// same for two tokens of one text.
pub struct Texts {
    /// Each token's text, by number.
    ids: Vec<u32>,
    /// For each text, a token that holds it.
    holders: Vec<u32>,
}

/// `count` as a text's number or a token's place, which are 32 bits.
///
/// # Errors
///
/// A count past 4,294,967,295, which no number holds.
fn numbered(count: usize) -> Result<u32, &'static str> {
    if count > u32::MAX as usize {
        return Err("an input of more than 4,294,967,295 tokens has no text numbers");
    }
    Ok(count as u32)
}

impl Texts {
    /// The texts of `tokens`, `input`'s tokens in order: one pass that looks
    /// each token's text up in a table of the texts met.
    ///
    /// # Errors
    ///
    /// An input of more tokens than a number holds, which has no text
    /// numbers.
    pub fn of(input: &[u8], tokens: &[Token]) -> Result<Texts, &'static str> {
        let mut met: HashMap<&[u8], u32> = HashMap::new();
        let mut ids = Vec::with_capacity(tokens.len());
        let mut holders = Vec::new();
        for (at, token) in tokens.iter().enumerate() {
            let next = numbered(holders.len())?;
            let id = *met.entry(&input[token.start()..token.end()]).or_insert(next);
            if id == next {
                holders.push(numbered(at)?);
            }
            ids.push(id);
        }
        Ok(Texts { ids, holders })
    }

    /// How many distinct texts the tokens have.
    #[must_use]
    pub fn distinct(&self) -> usize {
        self.holders.len()
    }

    /// The bytes the numbers keep.
    #[must_use]
    pub fn bytes(&self) -> usize {
        (self.ids.len() + self.holders.len()) * std::mem::size_of::<u32>()
    }
}

/// What a run over an input found, and what it read to find it.
#[derive(Debug, Default)]
pub struct Found {
    /// The spans of the search, in order.
    pub spans: Vec<Span>,
    /// How many regions the search read.
    pub regions: usize,
    /// How many bytes those regions hold.
    pub region_bytes: usize,
    /// How many tokens were read by their bytes, positions being alive.
    pub carried: usize,
}

/// Where a run is between two units: the positions alive, and the region
/// open there, by where it starts and whether a match ends in it.
#[derive(Default)]
struct Walk {
    alive: u64,
    region: Option<(usize, bool)>,
}

/// A raw search with its search automaton.
pub struct Stepper {
    machine: ByteAutomaton,
    raw: RawRegex,
}

impl Stepper {
    /// The stepper of `pattern`.
    ///
    /// # Errors
    ///
    /// Why the pattern has none: its automaton would hold a leaf that reads a
    /// character, a look-around that reads bytes, a reference, an atomic
    /// group or more positions than one word of state holds; or it matches
    /// the empty string, so no place is idle.
    pub fn of(pattern: &BytePat) -> Result<Stepper, &'static str> {
        let Some(machine) = without_assertions(pattern).automaton() else {
            return Err("its automaton would hold a leaf that reads a character, a look-around that reads bytes, a reference, an atomic group or more positions than one word of state holds");
        };
        if machine.is_nullable() {
            return Err("it matches the empty string, so no place is idle");
        }
        Ok(Stepper { machine, raw: RawRegex::compile(pattern) })
    }

    /// What `text` does to the automaton from the positions `alive`.
    fn carry(&self, mut alive: u64, text: &[u8]) -> Step {
        let mut ends = false;
        for &byte in text {
            let (next, ended) = self.machine.advance(alive, byte);
            alive = next;
            ends |= ended;
        }
        Step { alive, ends }
    }

    /// The idle step of `text`.
    #[must_use]
    pub fn idle_step(&self, text: &[u8]) -> Step {
        self.carry(0, text)
    }

    /// The idle step of each text of `texts`, by the text's number, `texts`
    /// being of `tokens`, which are `input`'s.
    #[must_use]
    pub fn idle_steps(&self, input: &[u8], tokens: &[Token], texts: &Texts) -> Vec<Step> {
        texts.holders.iter().map(|&at| self.idle_step(&input[tokens[at as usize].start()..tokens[at as usize].end()])).collect()
    }

    /// The spans of the search in `input`, those the search finds over the
    /// bytes, by the steps of `tokens`: `texts` is of `tokens`, and `steps`
    /// holds the idle step of each of its texts. A token met with positions
    /// alive is read by its bytes.
    #[must_use]
    pub fn spans(&self, input: &[u8], tokens: &[Token], texts: &Texts, steps: &[Step]) -> Found {
        self.run(input, tokens, |at| steps[texts.ids[at] as usize], |alive, at| self.carry(alive, &input[tokens[at].start()..tokens[at].end()]))
    }

    /// The relation of `text`: what its bytes do from no position alive and
    /// from each position alone.
    #[must_use]
    pub fn relation(&self, text: &[u8]) -> Relation {
        let fresh = self.carry(0, text);
        let mut relation = Relation { fresh: fresh.alive, rows: Vec::with_capacity(self.machine.positions()), ends_fresh: fresh.ends, ends_from: 0 };
        for position in 0..self.machine.positions() {
            let step = self.carry(1 << position, text);
            relation.ends_from |= u64::from(step.ends) << position;
            relation.rows.push(step.alive);
        }
        relation
    }

    /// The spans of the search in `input` by the relation of each whole
    /// chunk, made across the cores with no chunk waiting for the one
    /// before it, and by the bytes past the last whole chunk. The relations
    /// applied in order give the positions alive at each chunk's start and
    /// whether a match ends in it, so a chunk is a unit here as a token is
    /// in [`Self::spans`].
    #[must_use]
    pub fn spans_by_chunks(&self, input: &[u8]) -> Found {
        use crate::lattice::CHUNK;
        let relations = crate::lattice::per_chunk(input, |chunk| self.relation(chunk), Relation::identity(self.machine.positions()));
        let mut found = Found::default();
        let mut walk = Walk::default();
        for (chunk, relation) in relations.iter().enumerate() {
            let step = relation.apply(walk.alive);
            self.pass(input, chunk * CHUNK, (chunk + 1) * CHUNK, step, &mut walk, &mut found);
        }
        let past = relations.len() * CHUNK;
        if past < input.len() {
            let step = self.carry(walk.alive, &input[past..]);
            self.pass(input, past, input.len(), step, &mut walk, &mut found);
        }
        if let Some((start, true)) = walk.region {
            self.search(input, start, input.len(), &mut found);
        }
        found
    }

    /// The spans of the search in `input` by the automaton over every byte,
    /// with no cut: each byte is a unit read by itself.
    #[must_use]
    pub fn spans_by_bytes(&self, input: &[u8]) -> Found {
        let mut found = Found::default();
        let mut walk = Walk::default();
        for (at, &byte) in input.iter().enumerate() {
            let (alive, ends) = self.machine.advance(walk.alive, byte);
            self.pass(input, at, at + 1, Step { alive, ends }, &mut walk, &mut found);
        }
        if let Some((start, true)) = walk.region {
            self.search(input, start, input.len(), &mut found);
        }
        found
    }

    /// The run over `tokens`, which are `input`'s: `idle` gives the step of
    /// the token at a place met at an idle place, and `carried` the step of
    /// one met with positions alive. The bytes between two tokens are read
    /// by themselves.
    fn run(&self, input: &[u8], tokens: &[Token], idle: impl Fn(usize) -> Step, mut carried: impl FnMut(u64, usize) -> Step) -> Found {
        let mut found = Found::default();
        let mut walk = Walk::default();
        let mut before = 0;
        for (at, token) in tokens.iter().enumerate() {
            let (start, end) = (token.start(), token.end());
            if before < start {
                let step = self.carry(walk.alive, &input[before..start]);
                self.pass(input, before, start, step, &mut walk, &mut found);
            }
            let step = if walk.alive == 0 {
                idle(at)
            } else {
                found.carried += 1;
                carried(walk.alive, at)
            };
            self.pass(input, start, end, step, &mut walk, &mut found);
            before = end;
        }
        if before < input.len() {
            let step = self.carry(walk.alive, &input[before..]);
            self.pass(input, before, input.len(), step, &mut walk, &mut found);
        }
        // The input's end closes a region still open.
        if let Some((start, true)) = walk.region {
            self.search(input, start, input.len(), &mut found);
        }
        found
    }

    /// Pass the unit `input[start..end]`, whose bytes did `step` to the
    /// automaton: it opens a region where none is open and it leaves a
    /// position alive or ends a match, and it closes the open region where it
    /// leaves none alive, the search reading that region where a match ends
    /// in it.
    fn pass(&self, input: &[u8], start: usize, end: usize, step: Step, walk: &mut Walk, found: &mut Found) {
        walk.alive = step.alive;
        let (from, ended) = match walk.region {
            Some((from, ended)) => (from, ended || step.ends),
            None if step.alive != 0 || step.ends => (start, step.ends),
            None => return,
        };
        if step.alive != 0 {
            walk.region = Some((from, ended));
            return;
        }
        walk.region = None;
        if ended {
            self.search(input, from, end, found);
        }
    }

    /// The search's own matches that start in `from..to`, leftmost first,
    /// each from where the one before it ended, into `found`. No match is
    /// empty, since the pattern matches no empty string.
    fn search(&self, input: &[u8], from: usize, to: usize, found: &mut Found) {
        found.regions += 1;
        found.region_bytes += to - from;
        let mut at = from;
        while at < to {
            let Some(hit) = self.raw.find_starting(input, at, to - 1) else {
                break;
            };
            found.spans.push(crate::byte_search::span(hit.start, hit.end));
            at = hit.end;
        }
    }
}

/// `pattern` with each assertion that takes no byte left out: it matches at
/// least where `pattern` does.
fn without_assertions(pattern: &BytePat) -> BytePat {
    let each = |parts: &[BytePat]| parts.iter().map(without_assertions).collect();
    let inner = |part: &BytePat| Box::new(without_assertions(part));
    match pattern {
        BytePat::Look(_) => BytePat::Empty,
        BytePat::Concat(parts) => BytePat::Concat(each(parts)),
        BytePat::Alt(parts) => BytePat::Alt(each(parts)),
        BytePat::Star(part) => BytePat::Star(inner(part)),
        BytePat::Plus(part) => BytePat::Plus(inner(part)),
        BytePat::Opt(part) => BytePat::Opt(inner(part)),
        BytePat::Repeat(part, least, most) => BytePat::Repeat(inner(part), *least, *most),
        BytePat::Group(part, capture) => BytePat::Group(inner(part), capture.clone()),
        BytePat::Lazy(part) => BytePat::Lazy(inner(part)),
        _a_leaf_or_one_the_automaton_refuses => pattern.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::byte_search::RawMatches;

    fn pattern(source: &str) -> BytePat {
        match crate::bytepat::parse_raw(source.as_bytes()) {
            Ok(pattern) => pattern,
            Err(why) => panic!("{source}: {why}"),
        }
    }

    /// The spans the search finds over the bytes.
    fn by_the_bytes(pattern: &BytePat, input: &[u8]) -> Vec<(usize, usize)> {
        RawMatches::new(&RawRegex::compile(pattern), input, 0, None).map(|hit| (hit.start, hit.end)).collect()
    }

    /// The numbers of the texts of `tokens`, which are `input`'s.
    fn texts_of(input: &[u8], tokens: &[Token]) -> Texts {
        match Texts::of(input, tokens) {
            Ok(texts) => texts,
            Err(why) => panic!("{} tokens: {why}", tokens.len()),
        }
    }

    /// What the run by the tokens' steps finds, and what it read.
    fn by_the_steps(stepper: &Stepper, input: &[u8]) -> Found {
        let tokens = crate::lexer::lex(input);
        let texts = texts_of(input, &tokens);
        let steps = stepper.idle_steps(input, &tokens, &texts);
        stepper.spans(input, &tokens, &texts, &steps)
    }

    /// A text's idle step holds the positions alive at its end and whether a
    /// match ends in it: for `ab+c`, `xab` leaves the search open, `abbc`
    /// ends a match and leaves none open, `abcab` does both, and `xyz` does
    /// neither. A token's text has one number however often it comes.
    #[test]
    fn an_idle_step_is_what_a_text_does_from_an_idle_place() {
        let stepper = match Stepper::of(&pattern("ab+c")) {
            Ok(stepper) => stepper,
            Err(why) => panic!("ab+c has a stepper: {why}"),
        };
        let open = stepper.idle_step(b"xab");
        assert!(open.alive != 0 && !open.ends, "{open:?}");
        assert_eq!(stepper.idle_step(b"abbc"), Step { alive: 0, ends: true });
        let both = stepper.idle_step(b"abcab");
        assert!(both.alive == open.alive && both.ends, "{both:?}");
        assert_eq!(stepper.idle_step(b"xyz"), Step::default());
        assert_eq!(stepper.idle_step(b""), Step::default());
        let line = b"foo bar foo  bar";
        let tokens = crate::lexer::lex(line);
        let texts = texts_of(line, &tokens);
        assert_eq!(texts.ids, [0, 1, 2, 1, 0, 3, 2], "foo, a space, bar, a space, foo, two spaces, bar");
        assert_eq!(texts.distinct(), 4);
        assert_eq!(stepper.idle_steps(line, &tokens, &texts), [Step::default(); 4]);
    }

    /// A stretch's relation does to any positions what its bytes do, the
    /// empty stretch's changes nothing, and the relation of two stretches in
    /// order is the composition of theirs, wherever the stretch is cut.
    #[test]
    fn a_relation_is_what_the_bytes_do_and_composes() {
        for source in ["ab+c", r"\d+(?:ms|MB)", "foo|bar", "[0-9a-f]{8,}", r"\bfoo\s+bar\b"] {
            let stepper = match Stepper::of(&pattern(source)) {
                Ok(stepper) => stepper,
                Err(why) => panic!("{source} has a stepper: {why}"),
            };
            let positions = stepper.machine.positions();
            let identity = Relation::identity(positions);
            let every = (0..positions).fold(0u64, |set, position| set | 1 << position);
            for text in ["", "a", "ab", "abbc", "abcab", "12ms 3MB", "foobar foo  bar", "deadbeef01 0123456789abcdef", "xyz"] {
                let bytes = text.as_bytes();
                let whole = stepper.relation(bytes);
                assert_eq!(identity.then(&whole), whole, "{source}: nothing, then {text:?}");
                assert_eq!(whole.then(&identity), whole, "{source}: {text:?}, then nothing");
                for alive in (0..positions).map(|position| 1u64 << position).chain([0, every, every & 0x5555_5555_5555_5555]) {
                    assert_eq!(whole.apply(alive), stepper.carry(alive, bytes), "{source} over {text:?} from {alive:#b}");
                }
                for cut in 0..=bytes.len() {
                    assert_eq!(stepper.relation(&bytes[..cut]).then(&stepper.relation(&bytes[cut..])), whole, "{source} over {text:?} cut at {cut}");
                }
            }
        }
    }

    /// A pattern with no stepper says why: one that matches the empty
    /// string, and one whose leaf reads a character. Under `(?i)` a word
    /// that holds an s or a k is one of the second kind, since the long s
    /// and the Kelvin sign fold with them and are past ASCII; under `(?ia)`
    /// it has a stepper.
    #[test]
    fn a_pattern_with_no_stepper_says_why() {
        for (source, why) in [
            ("a*", "empty"),
            ("(?:foo)?", "empty"),
            (".+x", "automaton"),
            ("[^a]b", "automaton"),
            (r"(a)\1", "automaton"),
            (r"(?<=a)b", "automaton"),
            (r"(?i)\bis\b", "automaton"),
            ("(?i)key", "automaton"),
        ] {
            match Stepper::of(&pattern(source)) {
                Ok(_stepper) => panic!("{source} has no stepper"),
                Err(said) => assert!(said.contains(why), "{source}: {said}"),
            }
        }
        for source in [r"\bfoo\b", "^foo$", r"(?ia)\bFOO\b", r"(?i)\bdie\b", r"(?ia)\bis\b", "(?ia)key", r"\d+(?:ms|MB)", "[A-Za-z_]+[0-9]+", "[0-9a-f]{8,}"] {
            assert!(Stepper::of(&pattern(source)).is_ok(), "{source} has a stepper");
        }
    }

    /// A text's number and a token's position are 32 bits: the last count
    /// that fits has a number, and the count after it has none and says so.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn a_count_past_the_largest_number_has_none() {
        for count in [0, 1, u32::MAX as usize] {
            match numbered(count) {
                Ok(number) => assert_eq!(number as usize, count),
                Err(why) => panic!("{count} has a number: {why}"),
            }
        }
        match numbered(u32::MAX as usize + 1) {
            Ok(number) => panic!("4,294,967,296 has the number {number}"),
            Err(why) => assert!(why.contains("4,294,967,295"), "{why}"),
        }
    }

    /// Over the tokens' steps a search finds what it finds over the bytes:
    /// for words, whole words, alternatives, runs of a class, repeats and
    /// patterns across several tokens, over lines where a match is a whole
    /// token, inside one, across two and at the input's two ends, and over
    /// each of Loghub's logs. A search that finds nothing reads no region.
    #[test]
    fn over_the_tokens_steps_a_search_finds_what_the_bytes_find() {
        let mut inputs: Vec<Vec<u8>> = [
            "foo bar foo",
            "say \"foo bar\" and foo",
            "foofoo foo.foo afoo foob",
            "10ms 250MB 3 ms 7MB",
            "v1.0.2 deadbeef01 0123456789abcdef x9 _y42",
            "error: foo failed after 12ms",
            "foo",
            "",
            "a foo",
            "foo a",
        ]
        .iter()
        .map(|text| text.as_bytes().to_vec())
        .chain([b"foo \xFF foo\xFFbar \xC3 foo".to_vec()])
        .collect();
        inputs.extend(crate::split::tests::loghub_logs().into_iter().map(|(_path, bytes)| bytes));
        let sources = [
            "foo",
            r"\bfoo\b",
            r"(?ia)\bFOO\b",
            "foo|bar",
            r"\b(?:foo|bar|error)\b",
            r"foo\s+bar",
            r"\d+(?:ms|MB)",
            "[A-Za-z_]+[0-9]+",
            "[0-9a-f]{8,}",
            r"\berror\b",
            r"(?ia)\bERROR\b",
            "e[a-z]+r",
            r"^[A-Za-z]+\b",
            "zqxjkvwyzq",
        ];
        let (mut searches, mut regions, mut unread) = (0, 0, 0);
        for source in sources {
            let pattern = pattern(source);
            let stepper = match Stepper::of(&pattern) {
                Ok(stepper) => stepper,
                Err(why) => panic!("{source} has a stepper: {why}"),
            };
            for input in &inputs {
                let expected = by_the_bytes(&pattern, input);
                let shown = String::from_utf8_lossy(&input[..input.len().min(80)]);
                let read = |found: &Found| found.spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
                let tokens = crate::lexer::lex(input);
                let texts = texts_of(input, &tokens);
                let steps = stepper.idle_steps(input, &tokens, &texts);
                let found = stepper.spans(input, &tokens, &texts, &steps);
                assert_eq!(read(&found), expected, "{source} by the tokens' steps over {shown:?}");
                assert!(found.region_bytes <= input.len(), "{source}: the regions are inside the input");
                assert_eq!(read(&stepper.spans_by_chunks(input)), expected, "{source} by the chunks' relations over {shown:?}");
                assert_eq!(read(&stepper.spans_by_bytes(input)), expected, "{source} by every byte over {shown:?}");
                searches += 1;
                regions += found.regions;
                unread += usize::from(found.regions == 0);
            }
        }
        let absent = match Stepper::of(&pattern("zqxjkvwyzq")) {
            Ok(stepper) => stepper,
            Err(why) => panic!("a word has a stepper: {why}"),
        };
        assert_eq!(by_the_steps(&absent, b"foo bar baz").regions, 0, "a search that finds nothing reads no region");
        println!("{searches} searches, {regions} regions read, {unread} searches that read none");
        assert!(searches > 300, "{searches} searches");
    }
}
