//! A bag of records inside one input, measured: the members of a JSON Lines
//! file's records, read whatever order the records come in.
//!
//! A bag's index space is the free commutative monoid on its records: a part
//! is any set of them, and a reading keeps the bag's law when the readings of
//! any two parts with no record in common join to the reading of both, for
//! any split of the bag, not only a run and the run after it. Its join
//! commutes, so the reading is the same in whatever order the records are
//! read in or joined.
//!
//! [`Fields`] is such a reading: which members with which values the records
//! starting in a chunk hold, a Bloom filter of each pair's hash as the token
//! reading keeps token texts, joined by union. It is timed against that
//! token reading of the same lines, [`crate::lattice::tokens::lines_reading`],
//! which holds each value's words under no member, so a question for a value
//! of one member keeps every chunk that holds the word under any member.
//!
//! A question's [`answer`] parses the records starting in the chunks a
//! reading kept. The router answers from the tokens, which the lattice
//! already keeps, until the time spent reading chunks that held no answer
//! passes what making the pairs is measured to cost, and from the pairs
//! after that.

use crate::lattice::tokens::{Required, TEXT_BITS, TEXT_PROBES, probes, text_hash};
use crate::lattice::{CHUNK, Commutative, Monoid, Pyramid};
use crate::spill::Placement;

/// The words of a filter of [`TEXT_BITS`] bits.
const WORDS: usize = TEXT_BITS / 64;

/// Which members with which values the records of a part hold, each pair's
/// hash a Bloom filter's [`TEXT_PROBES`] bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fields {
    bits: [u64; WORDS],
}

impl Monoid for Fields {
    fn identity() -> Self {
        Fields { bits: [0; WORDS] }
    }

    fn join(&self, later: &Self) -> Self {
        Fields { bits: std::array::from_fn(|word| self.bits[word] | later.bits[word]) }
    }
}

impl Commutative for Fields {}

impl Fields {
    /// Reads the pair whose hash is `pair`.
    fn add(&mut self, pair: u64) {
        for bit in probes(pair, TEXT_BITS, TEXT_PROBES) {
            self.bits[bit >> 6] |= 1 << (bit & 63);
        }
    }

    /// Whether a record holding the pair whose hash is `pair` may be here.
    fn may_hold(&self, pair: u64) -> bool {
        probes(pair, TEXT_BITS, TEXT_PROBES).all(|bit| (self.bits[bit >> 6] >> (bit & 63)) & 1 == 1)
    }
}

/// The hash a member `name` and its value `value` are kept under, the bytes
/// as written: FNV-1a over the name, a zero byte and the value, then a
/// finalizer, so both halves of the hash the probes take apart depend on
/// every byte.
fn pair_hash(name: &str, value: &str) -> u64 {
    let bytes = name.as_bytes().iter().chain(&[0]).chain(value.as_bytes());
    let mut hash = bytes.fold(0xCBF2_9CE4_8422_2325_u64, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3));
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    hash ^ (hash >> 33)
}

/// For each chunk of `bytes`, a JSON Lines file `doc` read, the reading of
/// the records that start in it: each member of a record's root whose value
/// is a scalar, a string by its text and any other by its literal. The last
/// chunk is the bytes past the last whole one where there are any.
fn fields_of(doc: &crate::json::Document, bytes: &[u8]) -> Vec<Fields> {
    let mut first = vec![Fields::identity(); bytes.len().div_ceil(CHUNK)];
    let mut chunk = 0;
    for node in doc.nodes(bytes) {
        match node.parent() {
            None => chunk = node.start() / CHUNK,
            Some(parent) if doc.node(parent, bytes).parent().is_none() => {
                if let (Some(name), Some(value)) = (node.name(), scalar(&node, bytes)) {
                    first[chunk].add(pair_hash(&name, &value));
                }
            }
            Some(_deeper) => {}
        }
    }
    first
}

/// A member's value as the readings here keep it: a string by its text, any
/// other scalar by its literal, and none for an object or an array.
fn scalar(node: &crate::json::Node<'_>, bytes: &[u8]) -> Option<String> {
    match node.kind() {
        crate::json::Kind::String => node.text().map(std::borrow::Cow::into_owned),
        crate::json::Kind::Number | crate::json::Kind::Bool | crate::json::Kind::Null => Some(String::from_utf8_lossy(&bytes[node.start()..node.end()]).into_owned()),
        crate::json::Kind::Object | crate::json::Kind::Array | crate::json::Kind::Text => None,
    }
}

/// Whether the JSON record `line` holds member `member` with value `value`
/// at its root.
fn record_holds(line: &[u8], member: &str, value: &str) -> bool {
    let doc = crate::json::parse_with(line, false, &Placement::Measured).expect("a record of the file parses");
    doc.nodes(line).any(|node| {
        matches!(node.parent(), Some(parent) if doc.node(parent, line).parent().is_none())
            && node.name().as_deref() == Some(member)
            && scalar(&node, line).as_deref() == Some(value)
    })
}

/// The answer to the question for `member` and `value`, read from the
/// chunks `chunks` of `bytes`, a JSON Lines file, that a reading kept: how
/// many records starting in them hold the member with the value, each record
/// parsed, and how many of the chunks held none.
fn answer(bytes: &[u8], chunks: &[usize], member: &str, value: &str) -> (u64, usize) {
    let (mut found, mut idle) = (0, 0);
    for &chunk in chunks {
        let (from, to) = (chunk * CHUNK, ((chunk + 1) * CHUNK).min(bytes.len()));
        // The first line starting in the chunk: at its start, or after its first
        // line feed.
        let mut at = if from == 0 || bytes[from - 1] == b'\n' {
            from
        } else {
            match bytes[from..to].iter().position(|&byte| byte == b'\n') {
                Some(feed) => from + feed + 1,
                None => to,
            }
        };
        let mut held = 0;
        while at < to {
            let end = match bytes[at..].iter().position(|&byte| byte == b'\n') {
                Some(feed) => at + feed,
                None => bytes.len(),
            };
            if end > at && record_holds(&bytes[at..end], member, value) {
                held += 1;
            }
            at = end + 1;
        }
        found += held;
        idle += usize::from(held == 0);
    }
    (found, idle)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::lattice::spaces::best;

    /// The records of a small JSON Lines file, a line each.
    fn records() -> Vec<String> {
        (0..3000)
            .map(|k| format!(r#"{{"Level": "{}", "Id": {k}, "Content": "the error word in text {}", "Deep": {{"Level": "ERROR"}}}}"#, ["INFO", "WARN", "ERROR"][k % 7 % 3], k % 11))
            .collect()
    }

    /// The reading of every record is the same whatever order the records
    /// are in, and a chunk holding a record with a member and value is one the
    /// reading keeps for them.
    #[test]
    fn fields_read_a_bag_whatever_its_order() {
        let lines = records();
        let mut shuffled = lines.clone();
        let mut state = 5u64;
        for k in (1..shuffled.len()).rev() {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            shuffled.swap(k, (state >> 33) as usize % (k + 1));
        }
        let (bytes, other) = (lines.join("\n").into_bytes(), shuffled.join("\n").into_bytes());
        let read = |bytes: &[u8]| fields_of(&crate::json::parse_with(bytes, true, &Placement::Measured).expect("a JSON Lines text"), bytes);
        let whole = |bytes: &[u8]| read(bytes).iter().fold(Fields::identity(), |joined, part| joined.join(part));
        assert_eq!(whole(&bytes), whole(&other), "the whole bag reads the same in any order");
        let chunks = read(&bytes);
        let error = pair_hash("Level", "ERROR");
        let mut at = 0;
        for line in &lines {
            if line.contains(r#""Level": "ERROR", "Id""#) {
                assert!(chunks[at / CHUNK].may_hold(error), "the chunk at {at} holds an error record");
            }
            at += line.len() + 1;
        }
        let missing = pair_hash("Level", "FATAL");
        assert!(chunks.iter().filter(|chunk| chunk.may_hold(missing)).count() * 10 < chunks.len(), "a value absent from every record keeps few chunks");
        crate::lattice::assert_commutes(&chunks[..8], 3);
        crate::lattice::assert_commutes(&chunks, 4);
    }

    /// The answer read from the chunks a reading keeps counts the records
    /// that hold a member with a value at their root, and no record whose
    /// value is deeper or under another member.
    #[test]
    fn an_answer_counts_the_records_holding_the_pair() {
        let lines = records();
        let bytes = lines.join("\n").into_bytes();
        let every: Vec<usize> = (0..bytes.len().div_ceil(CHUNK)).collect();
        let want = (0..lines.len()).filter(|&k| k % 7 % 3 == 2).count() as u64;
        assert_eq!(answer(&bytes, &every, "Level", "ERROR").0, want);
        assert_eq!(answer(&bytes, &every, "Level", "FATAL"), (0, every.len()));
        assert_eq!(answer(&bytes, &every, "Id", "17").0, 1);
    }

    /// Where the readings of a JSON Lines file's records spend their time,
    /// and how many chunks each keeps for a member and its value, over the
    /// fixtures the list `TREX_T470_BAGS` names, a line each (a JSON Lines
    /// file, its oracle's chunks beside it in a `.chunks` file: a member, a
    /// value, the file's chunks and the chunks a record holding them starts
    /// in, as Python's json reads the lines): the parse and the fields'
    /// reading of the parsed records, the token reading of the lines and of a
    /// scan; for each question the chunks the fields keep, read from the
    /// pyramid's top down, and those the token reading keeps for every token
    /// of the value's lex, and the answer read from the chunks each keeps; and
    /// the questions asked over three times and ten times, answered from the
    /// tokens, from the pairs made first, and routed. It asserts that neither
    /// reading misses a chunk the oracle names and that every way answers
    /// alike, and prints the answers for the oracle.
    #[test]
    #[ignore = "a timing over the fixtures TREX_T470_BAGS lists"]
    fn where_bag_readings_spend_their_time() {
        let list = std::env::var("TREX_T470_BAGS").expect("TREX_T470_BAGS names the list of bag fixtures");
        let text = std::fs::read_to_string(&list).expect("the list reads");
        for fixture in text.lines().filter(|line| !line.trim().is_empty() && !line.starts_with('#')) {
            let name = std::path::Path::new(fixture).file_stem().expect("a fixture has a name").to_string_lossy().to_string();
            let bytes = std::fs::read(fixture).expect("the fixture reads");
            println!("bag\t{name}\t{} bytes\t{} chunks", bytes.len(), bytes.len().div_ceil(CHUNK));
            let (parse_ms, doc) = best(|| crate::json::parse_with(&bytes, true, &Placement::Measured).expect("a JSON Lines file"));
            let (fields_ms, fields) = best(|| Pyramid::over(fields_of(&doc, &bytes)));
            let (lines_ms, lines) = best(|| crate::lattice::tokens::lines_reading(&bytes));
            let (scan_ms, _scan) = best(|| crate::lattice::tokens::scan_reading(&bytes));
            println!("arm\t{name}|parse\t{parse_ms:.3}");
            println!("arm\t{name}|fields\t{fields_ms:.3}");
            println!("arm\t{name}|line_tokens\t{lines_ms:.3}");
            println!("arm\t{name}|scan_tokens\t{scan_ms:.3}");
            println!("size\t{name}|fields_bytes\t{}", fields.size());
            println!("size\t{name}|line_tokens_bytes\t{}", lines.size());
            let oracle = std::fs::read_to_string(format!("{fixture}.chunks")).expect("the oracle's chunks read");
            let mut questions: Vec<(String, String, Vec<Required>)> = Vec::new();
            for line in oracle.lines() {
                let parts: Vec<&str> = line.split('\t').collect();
                let (member, value) = (parts[0], parts[1]);
                let truth: Vec<usize> = parts[3].split_whitespace().map(|k| k.parse().expect("a chunk number")).collect();
                let pair = pair_hash(member, value);
                let (fields_query_ms, by_fields) = best(|| fields.chunks_where(|read| read.may_hold(pair)));
                let words: Vec<Required> = crate::lexer::lex(value.as_bytes())
                    .iter()
                    .filter(|token| token.is_significant())
                    .map(|token| Required::Text(text_hash(&value.as_bytes()[token.start()..token.end()])))
                    .collect();
                let (tokens_query_ms, by_tokens) = best(|| lines.chunks_where(|read| words.iter().all(|word| word.may_be_in(read))));
                for chunk in &truth {
                    assert!(by_fields.binary_search(chunk).is_ok(), "{name}: the fields miss chunk {chunk} for {member}={value}");
                    assert!(by_tokens.binary_search(chunk).is_ok(), "{name}: the tokens miss chunk {chunk} for {member}={value}");
                }
                let label = format!("{name}|{member}={value}");
                println!("arm\t{label}|fields_query\t{fields_query_ms:.3}");
                println!("arm\t{label}|tokens_query\t{tokens_query_ms:.3}");
                println!("kept\t{label}\ttruth {}\tfields {}\ttokens {}", truth.len(), by_fields.len(), by_tokens.len());
                let (from_fields_ms, from_fields) = best(|| answer(&bytes, &fields.chunks_where(|read| read.may_hold(pair)), member, value));
                let (from_tokens_ms, from_tokens) = best(|| answer(&bytes, &lines.chunks_where(|read| words.iter().all(|word| word.may_be_in(read))), member, value));
                assert_eq!(from_fields.0, from_tokens.0, "{label}: the answer from either reading");
                println!("arm\t{label}|answer_from_fields\t{from_fields_ms:.3}");
                println!("arm\t{label}|answer_from_tokens\t{from_tokens_ms:.3}");
                println!("idle\t{label}\tfields {}\ttokens {}", from_fields.1, from_tokens.1);
                println!("answer\t{fixture}\t{member}\t{value}\t{}", from_fields.0);
                questions.push((member.to_string(), value.to_string(), words));
            }
            // The questions asked over, three times and ten times, each answered from
            // the chunks a reading kept: by the tokens alone; by the pairs, made
            // first; and routed, the tokens until the time they spent reading chunks
            // that held no answer passes what making the pairs is measured to cost,
            // then the pairs.
            let by_tokens = |(member, value, words): &(String, String, Vec<Required>)| answer(&bytes, &lines.chunks_where(|read| words.iter().all(|word| word.may_be_in(read))), member, value);
            let by_fields = |fields: &Pyramid<Fields>, (member, value, _words): &(String, String, Vec<Required>)| {
                let pair = pair_hash(member, value);
                answer(&bytes, &fields.chunks_where(|read| read.may_hold(pair)), member, value)
            };
            let make = |bytes: &[u8]| Pyramid::over(fields_of(&crate::json::parse_with(bytes, true, &Placement::Measured).expect("a JSON Lines file"), bytes));
            for passes in [3, 10] {
                let asked: Vec<usize> = (0..passes).flat_map(|_pass| 0..questions.len()).collect();
                let (tokens_all_ms, tokens_all) = best(|| asked.iter().map(|&question| by_tokens(&questions[question]).0).collect::<Vec<_>>());
                let (fields_all_ms, fields_all) = best(|| {
                    let made = make(&bytes);
                    asked.iter().map(|&question| by_fields(&made, &questions[question]).0).collect::<Vec<_>>()
                });
                assert_eq!(fields_all, tokens_all, "{name}: the answers asked over");
                let mut routed_after = None;
                let (routed_ms, routed) = best(|| {
                    routed_after = None;
                    // What making the pairs costs, measured on the lines of the first MiB.
                    let probe = match bytes[..bytes.len().min(1 << 20)].iter().rposition(|&byte| byte == b'\n') {
                        Some(feed) => feed + 1,
                        None => bytes.len(),
                    };
                    let clock = Instant::now();
                    let _probe = make(&bytes[..probe]);
                    let budget = clock.elapsed().as_secs_f64() * bytes.len() as f64 / probe as f64;
                    let (mut idle, mut made, mut answers) = (0.0, None, Vec::with_capacity(asked.len()));
                    for (place, &question) in asked.iter().enumerate() {
                        if let Some(made) = made.as_ref() {
                            answers.push(by_fields(made, &questions[question]).0);
                            continue;
                        }
                        let started = Instant::now();
                        let words = &questions[question].2;
                        let chunks = lines.chunks_where(|read| words.iter().all(|word| word.may_be_in(read)));
                        let (found, empty) = answer(&bytes, &chunks, &questions[question].0, &questions[question].1);
                        idle += started.elapsed().as_secs_f64() * empty as f64 / chunks.len().max(1) as f64;
                        answers.push(found);
                        if idle >= budget {
                            made = Some(make(&bytes));
                            routed_after = Some(place + 1);
                        }
                    }
                    answers
                });
                assert_eq!(routed, tokens_all, "{name}: the answers routed");
                let at = format!("{name}|asked_{passes}");
                println!("arm\t{at}|answers_from_tokens\t{tokens_all_ms:.3}");
                println!("arm\t{at}|answers_from_fields\t{fields_all_ms:.3}");
                println!("arm\t{at}|answers_routed\t{routed_ms:.3}");
                let made = match routed_after {
                    Some(place) => format!("the pairs made after question {place}"),
                    None => "the pairs never made".to_string(),
                };
                println!("route\t{at}|answers_routed\t{} questions\t{made}", asked.len());
            }
        }
    }
}
