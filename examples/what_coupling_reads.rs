//! What coupling the axes' readings of a token carry on real files.
//!
//! For every pair of eight readings each significant token has: how closely
//! they move together, Pearson's r; whether one leads the other, r with the
//! second reading shifted by -8 to 8 tokens and the shift where it peaks; and
//! whether their phases lock, the length of the mean unit vector of their
//! phase difference, the phases from the analytic signal the flow axis reads.
//! Each is read again with the second token stream shuffled in a fixed order,
//! which gives what chance gives.
//!
//! And what content keys give gravity: the pair field over each significant
//! token's text, the 255 commonest kept and every other text one type more,
//! beside the field over its kind as gravity keys it today. For each, how
//! many cells clear chance, and for the content field the pairs of texts
//! whose order is most one-sided, a before b against b before a summed over
//! the gaps, which a precedence reading would read.
//!
//! The eight readings, each at the token's first byte where it is a byte's:
//!
//!   magnitude    the magnitude field's order of magnitude
//!   depth        the stress field's bracket depth
//!   length       the token's bytes
//!   strength     seam's strength of a cut before the token
//!   lean         seam's forward entropy less its backward entropy
//!   entropy      the spectral frame's entropy
//!   novelty      the spectral frame's novelty
//!   recurrence   the log2 of how many times the token's key occurs
//!
//! The sums here are f64, which a study of 5 million tokens reads to well
//! under the differences it reports; a coupling reading would hold them
//! exactly.
//!
//! usage: cargo run --release --example what_coupling_reads -- FILE...

use std::collections::HashMap;
use std::path::Path;

/// The shifts, in tokens, lead and lag are read at, either way.
const LAGS: isize = 8;

/// The texts the content field keeps by frequency.
const KEPT: usize = 255;

/// The gaps the token fields read to, as gravity's token grain does.
const REACH: usize = trex::gravity::TOKEN_REACH;

/// A fixed shuffle of `0..n`, so every run reads the same control.
fn shuffled(n: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n).collect();
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    for i in (1..n).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let j = (state % (i as u64 + 1)) as usize;
        order.swap(i, j);
    }
    order
}

/// Pearson's r of `a[t]` beside `b[t + lag]` over the places both hold;
/// `None` where either is constant there.
fn r_at(a: &[f32], b: &[f32], lag: isize) -> Option<f64> {
    let n = a.len().min(b.len());
    let shift = lag.unsigned_abs();
    if n <= shift + 2 {
        return None;
    }
    let (xs, ys) = if lag >= 0 { (&a[..n - shift], &b[shift..n]) } else { (&a[shift..n], &b[..n - shift]) };
    let (mut sa, mut sb, mut saa, mut sbb, mut sab) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for (&x, &y) in xs.iter().zip(ys) {
        let (x, y) = (f64::from(x), f64::from(y));
        sa += x;
        sb += y;
        saa += x * x;
        sbb += y * y;
        sab += x * y;
    }
    let m = xs.len() as f64;
    let va = saa - sa * sa / m;
    let vb = sbb - sb * sb / m;
    (va > 0.0 && vb > 0.0).then(|| (sab - sa * sb / m) / (va * vb).sqrt())
}

/// How far two phase series lock: the length of the mean unit vector of
/// their difference, 1 where the difference never moves and near 0 where it
/// takes every value alike.
fn locking(pa: &[f32], pb: &[f32]) -> f64 {
    let n = pa.len().min(pb.len());
    if n == 0 {
        return 0.0;
    }
    let (mut c, mut s) = (0.0f64, 0.0f64);
    for (&x, &y) in pa.iter().zip(pb) {
        let d = f64::from(x - y);
        c += d.cos();
        s += d.sin();
    }
    (c * c + s * s).sqrt() / n as f64
}

/// `keys` numbered by frequency, the commonest [`KEPT`] first and every other
/// key the one type after them: the numbers, the type count, and the kept
/// keys by number.
fn dense(keys: &[String]) -> (Vec<u32>, usize, Vec<String>) {
    let mut counts: HashMap<&str, u32> = HashMap::new();
    for key in keys {
        *counts.entry(key.as_str()).or_insert(0) += 1;
    }
    let mut ranked: Vec<(&str, u32)> = counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let kept = ranked.len().min(KEPT);
    let index: HashMap<&str, u32> =
        ranked[..kept].iter().enumerate().map(|(i, (k, _))| (*k, u32::try_from(i).expect("fewer than KEPT"))).collect();
    let rest = u32::try_from(kept).expect("fewer than KEPT");
    let seq = keys
        .iter()
        .map(|k| match index.get(k.as_str()) {
            Some(&t) => t,
            None => rest,
        })
        .collect();
    let types = if ranked.len() > kept { kept + 1 } else { kept.max(1) };
    (seq, types, ranked[..kept].iter().map(|(k, _)| (*k).to_string()).collect())
}

/// How many cells of `field` over `types` types clear chance, of how many.
fn significant_cells(field: &trex::gravity::Field, types: usize) -> (usize, usize) {
    let mut hits = 0usize;
    for d in 1..=field.reach() {
        for a in 0..types {
            for b in 0..types {
                if field.significant(a, b, d) {
                    hits += 1;
                }
            }
        }
    }
    (hits, field.reach() * types * types)
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    assert!(!files.is_empty(), "usage: what_coupling_reads FILE...");
    println!("file\tpair\tr\tr_shuffled\tpeak_lag\tr_at_peak\tlocking\tlocking_shuffled");
    for path in &files {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => panic!("{path}: {e}"),
        };
        let name = match Path::new(path).file_name() {
            Some(n) => n.to_string_lossy().into_owned(),
            None => path.clone(),
        };
        let sig: Vec<trex::token::Token> =
            trex::lexer::lex(&bytes).into_iter().filter(trex::token::Token::is_significant).collect();
        let magnitude = trex::magnitude::analyze(&sig, &bytes);
        let stress = trex::stress::analyze(&sig, &bytes);
        let seam = trex::seam::analyze_across_cores(&bytes);
        let spectral = trex::spectral::analyze(&bytes);
        let echo = trex::echo::analyze(&sig, &bytes);
        assert_eq!(magnitude.frames.len(), sig.len(), "a magnitude frame a token");
        assert_eq!(stress.frames.len(), sig.len(), "a stress frame a token");
        assert_eq!(echo.frames.len(), sig.len(), "an echo frame a token");
        let readings: Vec<(&str, Vec<f32>)> = vec![
            ("magnitude", magnitude.frames.iter().map(|f| f.magnitude).collect()),
            ("depth", stress.frames.iter().map(|f| f32::from(f.depth)).collect()),
            ("length", sig.iter().map(|t| (t.end() - t.start()) as f32).collect()),
            ("strength", sig.iter().map(|t| seam.strength_at(t.start())).collect()),
            ("lean", sig.iter().map(|t| seam.fwd_at(t.start()) - seam.bwd_at(t.start())).collect()),
            ("entropy", sig.iter().map(|t| spectral.frame_at(t.start()).entropy).collect()),
            ("novelty", sig.iter().map(|t| spectral.frame_at(t.start()).novelty).collect()),
            ("recurrence", echo.frames.iter().map(|f| (f.count.max(1) as f32).log2()).collect()),
        ];
        let order = shuffled(sig.len());
        let cfg = trex::flow::AnalyticConfig::default();
        let phases: Vec<Vec<f32>> = readings.iter().map(|(_, r)| trex::flow::analytic_signal(r, &cfg).phase).collect();
        let shuffled_readings: Vec<Vec<f32>> = readings.iter().map(|(_, r)| order.iter().map(|&i| r[i]).collect()).collect();
        let shuffled_phases: Vec<Vec<f32>> =
            shuffled_readings.iter().map(|r| trex::flow::analytic_signal(r, &cfg).phase).collect();
        let show = |r: Option<f64>| match r {
            Some(r) => format!("{r:.4}"),
            None => "none".to_string(),
        };
        for (i, (first, a)) in readings.iter().enumerate() {
            for (j, (second, b)) in readings.iter().enumerate().skip(i + 1) {
                let mut peak: (isize, Option<f64>) = (0, r_at(a, b, 0));
                for lag in -LAGS..=LAGS {
                    let r = r_at(a, b, lag);
                    if let (Some(now), Some(best)) = (r, peak.1)
                        && now.abs() > best.abs()
                    {
                        peak = (lag, r);
                    }
                }
                println!(
                    "{name}\t{first}~{second}\t{}\t{}\t{}\t{}\t{:.4}\t{:.4}",
                    show(r_at(a, b, 0)),
                    show(r_at(a, &shuffled_readings[j], 0)),
                    peak.0,
                    show(peak.1),
                    locking(&phases[i], &phases[j]),
                    locking(&phases[i], &shuffled_phases[j]),
                );
            }
        }

        let kinds: Vec<String> = sig.iter().map(|t| trex::gravity::token_key(t.kind, &bytes[t.span()])).collect();
        let (kind_seq, kind_types, _) = dense(&kinds);
        let kind_field = trex::gravity::Field::learn(&kind_seq, kind_types, REACH);
        let (kind_hits, kind_cells) = significant_cells(&kind_field, kind_types);
        let texts: Vec<String> = sig.iter().map(|t| String::from_utf8_lossy(&bytes[t.span()]).into_owned()).collect();
        let (text_seq, text_types, names) = dense(&texts);
        let text_field = trex::gravity::Field::learn(&text_seq, text_types, REACH);
        let (text_hits, text_cells) = significant_cells(&text_field, text_types);
        println!(
            "{name}\tgravity\tkinds: {kind_types} types, {kind_hits} of {kind_cells} cells clear chance\ttexts: {text_types} types, {text_hits} of {text_cells} cells clear chance"
        );
        let mut one_sided: Vec<(f64, usize, usize, f64, f64)> = Vec::new();
        for a in 0..names.len() {
            for b in a + 1..names.len() {
                let ahead: f64 = (1..=REACH).map(|d| text_field.count(a, b, d)).sum();
                let behind: f64 = (1..=REACH).map(|d| text_field.count(b, a, d)).sum();
                let n = ahead + behind;
                if n >= 20.0 {
                    let z = (ahead - behind) / n.sqrt();
                    one_sided.push((z, a, b, ahead, behind));
                }
            }
        }
        one_sided.sort_by(|x, y| y.0.abs().total_cmp(&x.0.abs()));
        for (z, a, b, ahead, behind) in one_sided.into_iter().take(10) {
            let (first, then, before, after) = if z >= 0.0 { (a, b, ahead, behind) } else { (b, a, behind, ahead) };
            println!(
                "{name}\tprecedes\t{:?} before {:?}: {before} times, after it {after}; z {:.1}",
                names[first],
                names[then],
                z.abs()
            );
        }
    }
}
