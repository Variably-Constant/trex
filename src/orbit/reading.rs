//! The orbits of an input's tokens, with each distinct text folded once.
//!
//! A token's orbit is a function of its text, and an input has far fewer distinct
//! texts than tokens, so the texts are found first and each is folded once. Every
//! occurrence of a text is in one partition, named by the text's hash, so the
//! partitions find the texts on their own across the cores. The texts are numbered
//! in the order they first come, whatever the partitions are.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf;

use super::{OrbitGroup, canonical};
use crate::echo::{Repeats, RunKeys, partitions_for};
use crate::filled::{filled_by_lengths, filled_in_runs_taking, filled_taking, plan_taking};
use crate::fxhash::FxFinalBuild;
use crate::token::Token;

/// From this many tokens the texts are found across the cores.
const ACROSS_FROM: usize = 1 << 16;

/// The tokens of one run of the reading across the cores.
const LEAF: usize = 1 << 14;

/// How many texts one leaf folds, at the least.
const TEXTS_LEAF: usize = 1 << 8;

/// About how many nanoseconds a pass takes an item, which only says how the work is
/// shared: one that looks a token's text up, one that reads or copies a number, one
/// that folds a text, and a comparison of two orbits.
const TEXT_NS: usize = 40;
const NUMBER_NS: usize = 3;
const FOLD_NS: usize = 200;
const COMPARE_NS: usize = 50;

/// The orbits of an input's tokens under a group.
///
/// ```
/// use trex::orbit::{OrbitGroup, OrbitReading};
///
/// let input = b"cat dog cat bat";
/// let tokens: Vec<_> = trex::lexer::lex(input).into_iter().filter(|t| t.is_significant()).collect();
/// let reading = OrbitReading::of(&tokens, input, OrbitGroup::Shape);
/// assert_eq!((reading.tokens(), reading.texts()), (4, 3));
/// assert_eq!(reading.orbit_of(1), "CVC");
/// assert_eq!(reading.in_orbit("CVC"), [0, 1, 2, 3]);
/// let classes = reading.classes(input);
/// assert_eq!(classes.len(), 1);
/// let (orbit, texts) = classes.class(0);
/// assert_eq!((orbit, reading.forms(input, texts)), ("CVC", vec!["bat".to_string(), "cat".into(), "dog".into()]));
/// ```
#[derive(Clone, Debug)]
pub struct OrbitReading {
    /// The number of each token's text.
    numbers: Vec<u32>,
    /// Where each text first is.
    texts: Vec<(usize, usize)>,
    /// Each text's orbit.
    orbits: Vec<String>,
}

impl OrbitReading {
    /// The orbits of `tokens`, the significant tokens of a lex of `input`, under
    /// `group`. A long stream is read across the cores.
    #[must_use]
    pub fn of(tokens: &[Token], input: &[u8], group: OrbitGroup) -> OrbitReading {
        let (numbers, texts) = if tokens.len() < ACROSS_FROM {
            in_one_walk(tokens, input)
        } else {
            in_partitions(tokens, input, LEAF, partitions_for(tokens.len()))
        };
        let orbits = filled_taking(texts.len(), TEXTS_LEAF, FOLD_NS, |first, slots| {
            for &(start, end) in &texts[first..first + slots.len()] {
                slots.push(canonical(&input[start..end], group));
            }
        });
        OrbitReading { numbers, texts, orbits }
    }

    /// How many tokens were read.
    #[must_use]
    pub fn tokens(&self) -> usize {
        self.numbers.len()
    }

    /// How many distinct texts they have.
    #[must_use]
    pub fn texts(&self) -> usize {
        self.texts.len()
    }

    /// The orbit of token `k`.
    #[must_use]
    pub fn orbit_of(&self, k: usize) -> &str {
        &self.orbits[self.numbers[k] as usize]
    }

    /// Where the text numbered `text` first is, as byte offsets. The texts are
    /// numbered in the order they first come.
    #[must_use]
    pub fn text_at(&self, text: u32) -> (usize, usize) {
        self.texts[text as usize]
    }

    /// The tokens in `orbit`, in order.
    #[must_use]
    pub fn in_orbit(&self, orbit: &str) -> Vec<usize> {
        let inside = filled_taking(self.orbits.len(), LEAF, NUMBER_NS, |first, slots| {
            for of_text in &self.orbits[first..first + slots.len()] {
                slots.push(of_text == orbit);
            }
        });
        if !inside.contains(&true) {
            return Vec::new();
        }
        let runs = filled_taking(self.numbers.len().div_ceil(LEAF), 1, LEAF * NUMBER_NS, |first, slots| {
            for r in first..first + slots.len() {
                let from = r * LEAF;
                let run = &self.numbers[from..self.numbers.len().min(from + LEAF)];
                slots.push(run.iter().enumerate().filter(|&(_, &text)| inside[text as usize]).map(|(k, _)| from + k).collect::<Vec<usize>>());
            }
        });
        runs.concat()
    }

    /// Each orbit with the texts that fold onto it.
    #[must_use]
    pub fn classes(&self, input: &[u8]) -> OrbitClasses<'_> {
        let text = |number: u32| {
            let (start, end) = self.text_at(number);
            &input[start..end]
        };
        let order = crate::sorted::sorted_by((0..stored(self.texts.len())).collect(), COMPARE_NS, |&a, &b| {
            self.orbits[a as usize].cmp(&self.orbits[b as usize]).then_with(|| text(a).cmp(text(b)))
        });
        let mut starts: Vec<usize> = Vec::new();
        for (k, &number) in order.iter().enumerate() {
            if k == 0 || self.orbits[number as usize] != self.orbits[order[k - 1] as usize] {
                starts.push(k);
            }
        }
        OrbitClasses { reading: self, order, starts }
    }

    /// The texts numbered `texts` as text, each once and in order: bytes that are
    /// not UTF-8 read as U+FFFD, so two of them can be one text.
    #[must_use]
    pub fn forms(&self, input: &[u8], texts: &[u32]) -> Vec<String> {
        let mut forms: Vec<String> = texts
            .iter()
            .map(|&text| {
                let (start, end) = self.text_at(text);
                String::from_utf8_lossy(&input[start..end]).into_owned()
            })
            .collect();
        forms.sort_unstable();
        forms.dedup();
        forms
    }

    /// How many distinct texts the tokens have once bytes that are not UTF-8 are
    /// read as U+FFFD.
    #[must_use]
    pub fn distinct_forms(&self, input: &[u8]) -> usize {
        let text = |&(start, end): &(usize, usize)| String::from_utf8_lossy(&input[start..end]);
        let mut replaced: HashSet<String, FxFinalBuild> = HashSet::default();
        // A text that is UTF-8 reads as itself and as no other text that is UTF-8,
        // so only a text with bytes replaced can read as another.
        for at in &self.texts {
            if let Cow::Owned(form) = text(at) {
                replaced.insert(form);
            }
        }
        if replaced.is_empty() {
            return self.texts.len();
        }
        let (mut whole, mut also_whole) = (0, 0);
        for at in &self.texts {
            if let Cow::Borrowed(form) = text(at) {
                whole += 1;
                also_whole += usize::from(replaced.contains(form));
            }
        }
        whole + replaced.len() - also_whole
    }
}

/// Each orbit of a reading with the texts that fold onto it, the orbits in order.
#[derive(Clone, Debug)]
pub struct OrbitClasses<'r> {
    reading: &'r OrbitReading,
    /// The texts' numbers, by orbit and then by the texts' bytes.
    order: Vec<u32>,
    /// Where each orbit's texts start in `order`.
    starts: Vec<usize>,
}

impl OrbitClasses<'_> {
    /// How many orbits there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.starts.len()
    }

    /// Whether there is none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }

    /// Orbit `k`'s representative and the numbers of the texts that fold onto it,
    /// in order of the texts' bytes.
    #[must_use]
    pub fn class(&self, k: usize) -> (&str, &[u32]) {
        let end = self.starts.get(k + 1).map_or(self.order.len(), |&next| next);
        let texts = &self.order[self.starts[k]..end];
        (&self.reading.orbits[texts[0] as usize], texts)
    }
}

/// A token's or a text's index as the width it is stored in.
fn stored(i: usize) -> u32 {
    u32::try_from(i).expect("an index within the stored width")
}

/// The number of each token's text and where each text first is, read in one walk.
fn in_one_walk(tokens: &[Token], input: &[u8]) -> (Vec<u32>, Vec<(usize, usize)>) {
    let mut numbers = Vec::with_capacity(tokens.len());
    let mut texts: Vec<(usize, usize)> = Vec::new();
    let mut seen: HashMap<&[u8], u32, FxFinalBuild> = HashMap::default();
    for t in tokens {
        numbers.push(*seen.entry(&input[t.span()]).or_insert_with(|| {
            texts.push((t.start(), t.end()));
            stored(texts.len() - 1)
        }));
    }
    (numbers, texts)
}

/// [`in_one_walk`] in runs of `leaf` tokens and `partitions` partitions, a power of
/// two, across the cores.
fn in_partitions(tokens: &[Token], input: &[u8], leaf: usize, partitions: usize) -> (Vec<u32>, Vec<(usize, usize)>) {
    let n = tokens.len();
    let text = |s: usize| &input[tokens[s].span()];
    let (mut firsts, runs) = filled_in_runs_taking(n, leaf, TEXT_NS, |first, slots| {
        let mut keyed: Vec<(u32, u32)> = Vec::with_capacity(slots.len());
        for s in first..first + slots.len() {
            keyed.push((stored(s), Repeats::index_of(&text(s))));
            slots.push(0u32);
        }
        RunKeys::split(&keyed, partitions)
    });

    // The first token with each one's text, by partition.
    let mut read: Vec<Option<Partition>> = (0..partitions).map(|_| None).collect();
    let plan = plan_taking(partitions, n / partitions * TEXT_NS);
    for_each_chunk_indexed_min_leaf(&plan, &mut read, 1, |first, out| {
        for (k, slot) in out.iter_mut().enumerate() {
            *slot = Some(read_partition(&runs, first + k, &text));
        }
    });
    let read: Vec<Partition> = read.into_iter().map(|partition| partition.expect("every partition is read")).collect();
    let mut of_runs: Vec<&mut [u32]> = firsts.chunks_mut(leaf).collect();
    let plan = plan_taking(of_runs.len(), leaf.saturating_mul(NUMBER_NS));
    for_each_chunk_indexed_min_leaf(&plan, &mut of_runs, 1, |first, out| {
        for (k, of_run) in out.iter_mut().enumerate() {
            let r = first + k;
            for (p, partition) in read.iter().enumerate() {
                let members = runs[r].of(p);
                let found = &partition.firsts[partition.from[r] as usize..][..members.len()];
                for (&(s, _hash), &of_text) in members.iter().zip(found) {
                    of_run[s as usize - r * leaf] = of_text;
                }
            }
        }
    });
    drop((read, runs));

    // The texts are numbered by where they first are.
    let is_first = |s: usize| firsts[s] as usize == s;
    let of_run = |r: usize| r * leaf..n.min((r + 1) * leaf);
    let counts = filled_taking(n.div_ceil(leaf), 1, leaf.saturating_mul(NUMBER_NS), |first, slots| {
        for r in first..first + slots.len() {
            slots.push(of_run(r).filter(|&s| is_first(s)).count());
        }
    });
    let mut before = Vec::with_capacity(counts.len());
    let mut texts = 0;
    for count in &counts {
        before.push(texts);
        texts += count;
    }
    let (of_firsts, _ran) = filled_in_runs_taking(n, leaf, NUMBER_NS, |first, slots| {
        let mut next = before[first / leaf];
        for s in first..first + slots.len() {
            slots.push(stored(next));
            next += usize::from(is_first(s));
        }
    });
    let (numbers, _ran) = filled_in_runs_taking(n, leaf, NUMBER_NS, |first, slots| {
        for s in first..first + slots.len() {
            slots.push(of_firsts[firsts[s] as usize]);
        }
    });
    let spans = filled_by_lengths(&counts, leaf.saturating_mul(NUMBER_NS), |r, slots| {
        for s in of_run(r).filter(|&s| is_first(s)) {
            slots.push((tokens[s].start(), tokens[s].end()));
        }
    });
    (numbers, spans)
}

/// The first token with the text of each token of a partition.
struct Partition {
    /// In stream order.
    firsts: Vec<u32>,
    /// Where each run's tokens start in `firsts`.
    from: Vec<u32>,
}

/// What partition `p` of `runs` reads. `text` is a token's text.
fn read_partition<'b>(runs: &[RunKeys], p: usize, text: &(impl Fn(usize) -> &'b [u8] + Sync)) -> Partition {
    let mut from = Vec::with_capacity(runs.len());
    let mut members = 0;
    for run in runs {
        from.push(stored(members));
        members += run.of(p).len();
    }
    // A text counted once is no other token's, so its token is read with no
    // lookup.
    let seen = Repeats::over(members, |table| {
        for run in runs {
            for &(_, hash) in run.of(p) {
                table.saw(hash);
            }
        }
    });
    let mut of_text: HashMap<&[u8], u32, FxFinalBuild> = HashMap::default();
    let mut firsts: Vec<u32> = Vec::with_capacity(members);
    for run in runs {
        for &(s, hash) in run.of(p) {
            firsts.push(if seen.once(hash) { s } else { *of_text.entry(text(s as usize)).or_insert(s) });
        }
    }
    Partition { firsts, from }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::lexer::lex;

    fn significant(input: &[u8]) -> Vec<Token> {
        lex(input).into_iter().filter(Token::is_significant).collect()
    }

    /// Pieces drawn from a few, with bytes that are not UTF-8 among them.
    fn drawn(seed: u64, count: usize) -> Vec<u8> {
        const PIECES: [&[u8]; 12] = [b"cat ", b"dog ", b"Cat ", b"(", b") ", b"12 ", b"a1 ", b"\xff ", b"\xe2\x82 ", b"\xef\xbf\xbd ", b"the ", b"THE\n"];
        let mut state = seed;
        let mut text = Vec::new();
        for _ in 0..count {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            text.extend_from_slice(PIECES[(state >> 33) as usize % PIECES.len()]);
        }
        text
    }

    /// The numbers and the texts are one walk's, at any run length and any count of
    /// partitions.
    #[test]
    fn the_texts_in_partitions_are_one_walks() {
        for seed in 0..40u64 {
            let input = drawn(seed, (seed as usize * 13) % 200);
            let tokens = significant(&input);
            let want = in_one_walk(&tokens, &input);
            if tokens.is_empty() {
                continue;
            }
            for (leaf, partitions) in [(1, 1), (2, 2), (3, 16), (7, 4), (64, 1), (1000, 8)] {
                assert_eq!(in_partitions(&tokens, &input, leaf, partitions), want, "{input:?} in runs of {leaf}, {partitions} partitions");
            }
        }
    }

    /// A reading's orbits, classes and tokens in an orbit are those of each token's
    /// own canonical form, over short streams and one read across the cores.
    #[test]
    fn a_reading_is_each_tokens_own_orbit() {
        let long = drawn(99, 70_000);
        let inputs: Vec<Vec<u8>> = (0..12u64).map(|seed| drawn(seed, 40)).chain([Vec::new(), long]).collect();
        for input in &inputs {
            let tokens = significant(input);
            for group in [OrbitGroup::Identity, OrbitGroup::Shape, OrbitGroup::Notation, OrbitGroup::Numeric] {
                let reading = OrbitReading::of(&tokens, input, group);
                assert_eq!(reading.tokens(), tokens.len());
                let mut table: BTreeMap<String, BTreeSet<&[u8]>> = BTreeMap::new();
                let mut texts: BTreeSet<&[u8]> = BTreeSet::new();
                for (k, t) in tokens.iter().enumerate() {
                    let text = &input[t.span()];
                    let orbit = canonical(text, group);
                    assert_eq!(reading.orbit_of(k), orbit);
                    texts.insert(text);
                    table.entry(orbit).or_default().insert(text);
                }
                assert_eq!(reading.texts(), texts.len());
                let lossy: BTreeSet<String> = texts.iter().map(|text| String::from_utf8_lossy(text).into_owned()).collect();
                assert_eq!(reading.distinct_forms(input), lossy.len());
                let classes = reading.classes(input);
                assert_eq!((classes.len(), classes.is_empty()), (table.len(), table.is_empty()));
                for (k, (orbit, texts)) in table.iter().enumerate() {
                    let (got, numbers) = classes.class(k);
                    let of_numbers: Vec<&[u8]> = numbers.iter().map(|&text| &input[reading.text_at(text).0..reading.text_at(text).1]).collect();
                    assert_eq!((got, of_numbers), (orbit.as_str(), texts.iter().copied().collect::<Vec<&[u8]>>()));
                    let forms: BTreeSet<String> = texts.iter().map(|text| String::from_utf8_lossy(text).into_owned()).collect();
                    assert_eq!(reading.forms(input, numbers), forms.into_iter().collect::<Vec<String>>());
                    let inside: Vec<usize> = (0..tokens.len()).filter(|&t| reading.orbit_of(t) == orbit).collect();
                    assert_eq!(reading.in_orbit(orbit), inside);
                }
                assert_eq!(reading.in_orbit("no orbit of these"), Vec::<usize>::new());
            }
        }
    }
}
