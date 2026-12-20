//! What the prose floor's blocks, lists and sections cost, and where their
//! units are, over real files: each file is read, decoded and lexed once,
//! then in each round its blocks are read ([`trex::supertoken::prose_blocks`])
//! and its lists and sections joined from them
//! ([`trex::supertoken::prose_lists`], [`trex::supertoken::prose_sections`]),
//! each step timed by the clock.
//!
//! A tab-separated line under a header gives, for each file, its bytes, its
//! blocks, lists and sections, and each step's milliseconds, the median and
//! quartiles of the rounds. With `--units <file>`, every unit of each layer
//! goes to that file as a JSON line: the file, the layer, the block's kind
//! where the layer is the blocks, the unit's start and end in bytes and its
//! depth, for holding the floor to CommonMark's blocks as
//! `tools/agent-scratch/trex-lead/t638/commonmark_blocks.py` reads them.
//!
//!     cargo run --release --example what_the_prose_layers_cost -- <file>... [--rounds <count>] [--units <file>]

use std::io::Write;
use std::time::Instant;

use trex::supertoken::{Block, BlockKind, SuperToken, prose_blocks, prose_lists, prose_sections};

/// The median and the two quartiles of `times`, in milliseconds.
fn quartiles(times: &mut [f64]) -> (f64, f64, f64) {
    times.sort_by(f64::total_cmp);
    let at = |q: usize| times[(times.len() - 1) * q / 4];
    (at(2), at(1), at(3))
}

/// The count after `flag`, the next of `words`.
fn count_after(words: &mut impl Iterator<Item = String>, flag: &str) -> usize {
    let word = words.next().unwrap_or_else(|| panic!("{flag} takes a count"));
    word.parse().unwrap_or_else(|e| panic!("{flag} takes a count, not {word:?}: {e}"))
}

/// `text` as a JSON string.
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The name a block's kind is written under.
fn kind_name(kind: BlockKind) -> String {
    match kind {
        BlockKind::Paragraph => "paragraph".to_string(),
        BlockKind::Item => "list_item".to_string(),
        BlockKind::Heading(level) => format!("heading{level}"),
        BlockKind::Rule => "rule".to_string(),
        BlockKind::Code => "code".to_string(),
    }
}

/// One JSON line for `unit` of `layer` over the file `file`, with `kind`
/// where the layer has one.
fn unit_line(file: &str, layer: &str, kind: Option<String>, unit: &SuperToken) -> String {
    let kind = kind.map_or_else(String::new, |kind| format!(", \"kind\": {}", json_string(&kind)));
    format!(
        "{{\"file\": {}, \"layer\": {}{kind}, \"start\": {}, \"end\": {}, \"depth\": {}}}",
        json_string(file),
        json_string(layer),
        unit.start,
        unit.end,
        unit.depth
    )
}

fn main() {
    let mut words = std::env::args().skip(1);
    let (mut files, mut rounds, mut units_to) = (Vec::new(), 15, None);
    while let Some(word) = words.next() {
        match word.as_str() {
            "--rounds" => rounds = count_after(&mut words, "--rounds"),
            "--units" => units_to = Some(words.next().expect("--units takes a file")),
            _ => files.push(word),
        }
    }
    assert!(!files.is_empty(), "usage: what_the_prose_layers_cost <file>... [--rounds <count>] [--units <file>]");
    assert!(rounds > 0, "--rounds takes a count of one or more");
    let mut units_out = units_to.map(|path| std::io::BufWriter::new(std::fs::File::create(&path).unwrap_or_else(|e| panic!("{path}: {e}"))));
    println!("file\tbytes\tblocks\tlists\tsections\tblocks_ms\tblocks_q1\tblocks_q3\tlists_ms\tsections_ms");
    for file in &files {
        let bytes = trex::encoding::decode(std::fs::read(file).unwrap_or_else(|e| panic!("{file}: {e}")));
        let toks = trex::lattice::whole_lex(&bytes);
        let (mut cut, mut listed, mut sectioned) = (Vec::with_capacity(rounds), Vec::with_capacity(rounds), Vec::with_capacity(rounds));
        let mut kept: Option<(Vec<Block>, Vec<SuperToken>, Vec<SuperToken>)> = None;
        for _ in 0..rounds {
            let clock = Instant::now();
            let blocks = prose_blocks(&toks, &bytes);
            cut.push(clock.elapsed().as_secs_f64() * 1e3);
            let clock = Instant::now();
            let lists = prose_lists(&blocks);
            listed.push(clock.elapsed().as_secs_f64() * 1e3);
            let clock = Instant::now();
            let sections = prose_sections(&blocks);
            sectioned.push(clock.elapsed().as_secs_f64() * 1e3);
            if let Some((held, _, _)) = &kept {
                assert_eq!(held, &blocks, "{file}: every round reads the same blocks");
            }
            kept = Some((blocks, lists, sections));
        }
        let (blocks, lists, sections) = kept.expect("one round or more");
        let ((b, b1, b3), (l, _, _), (s, _, _)) = (quartiles(&mut cut), quartiles(&mut listed), quartiles(&mut sectioned));
        println!("{file}\t{}\t{}\t{}\t{}\t{b:.3}\t{b1:.3}\t{b3:.3}\t{l:.3}\t{s:.3}", bytes.len(), blocks.len(), lists.len(), sections.len());
        if let Some(out) = units_out.as_mut() {
            let lines = blocks
                .iter()
                .map(|block| unit_line(file, "block", Some(kind_name(block.kind)), &block.unit))
                .chain(lists.iter().map(|unit| unit_line(file, "list", None, unit)))
                .chain(sections.iter().map(|unit| unit_line(file, "section", None, unit)));
            for line in lines {
                writeln!(out, "{line}").unwrap_or_else(|e| panic!("writing the units: {e}"));
            }
        }
    }
    if let Some(mut out) = units_out {
        out.flush().unwrap_or_else(|e| panic!("writing the units: {e}"));
    }
}
