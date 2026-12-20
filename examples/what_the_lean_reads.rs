//! What the lean reads at the byte and token rungs and over a cut's units, on
//! real files: how many units lean ahead, behind or even, how often the lean
//! turns from one unit to the next, and its persistence, the turns over what
//! leans drawn independently with the same shares would give. Under 1 the
//! lean holds for runs; over 1 it alternates.
//!
//! The byte rung reads each byte's lean from the input's seam field; the
//! token rung reads each significant token's at its first byte, as the lattice
//! keeps it; the cut rung reads each significant token's lean at its place in
//! seam's field over the tokens' types as symbols, as any cut's units are read.
//!
//! usage: cargo run --release --example what_the_lean_reads -- FILE...

use std::collections::HashMap;
use std::path::Path;

use trex::profile::{AxisCtx, LeanProfile, fold_tokens};

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    assert!(!files.is_empty(), "usage: what_the_lean_reads FILE...");
    println!("file\trung\tunits\tahead\tbehind\teven\tturns\tpersistence");
    for path in &files {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => panic!("{path}: {e}"),
        };
        let name = match Path::new(path).file_name() {
            Some(n) => n.to_string_lossy().into_owned(),
            None => path.clone(),
        };
        let field = trex::seam::analyze_across_cores(&bytes);
        let byte_rung = LeanProfile::of_field(&field, 0, bytes.len());
        let significant: Vec<trex::token::Token> =
            trex::lexer::lex(&bytes).into_iter().filter(trex::token::Token::is_significant).collect();
        let ctx = AxisCtx { seam: Some(&field), ..AxisCtx::new(&bytes) };
        let token_rung: LeanProfile = fold_tokens(0, &significant, &ctx);
        let mut types: HashMap<String, u32> = HashMap::new();
        let symbols: Vec<u32> = significant
            .iter()
            .map(|t| {
                let next = u32::try_from(types.len()).expect("fewer types than u32 holds");
                *types.entry(trex::gravity::token_key(t.kind, &bytes[t.span()])).or_insert(next)
            })
            .collect();
        let units = trex::seam::analyze_symbols(&symbols, &trex::seam::SeamConfig::default());
        let cut_rung = LeanProfile::of_field(&units, 0, symbols.len());
        for (rung, lean) in [("bytes", byte_rung), ("tokens", token_rung), ("token types", cut_rung)] {
            let persistence = match lean.persistence() {
                Some(p) => format!("{p:.4}"),
                None => "none".to_string(),
            };
            println!(
                "{name}\t{rung}\t{}\t{}\t{}\t{}\t{}\t{persistence}",
                lean.units(),
                lean.ahead,
                lean.behind,
                lean.even,
                lean.turns
            );
        }
    }
}
