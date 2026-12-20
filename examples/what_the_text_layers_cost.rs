//! What each form of a text layer reads over real files, and what it costs:
//! the units the role cut makes ([`trex::supertoken::supertokens_from`], the
//! units every axis reads at the supertoken grain), and the lines,
//! paragraphs, sentences under each rule of their marks and of line ends,
//! clauses under each rule and the whole document of
//! [`trex::supertoken::text_units`].
//!
//! Each file is lexed once before the clock starts. Then, in each round, each
//! form cuts the lex once, in the order of a Williams square over the forms,
//! so each form comes right after every other form equally often over the
//! square's period, and the cycles a pool's workers spin after one cut are
//! charged to every form alike; each cut is timed by the clock and by the processor
//! cycles every thread of the process used across it. The role cut is read
//! twice a round, once as its copy arm, which shows what two reads of one
//! form differ by. A round count that is not a whole period of the square is
//! said on the error output. After the rounds, each
//! text form's units are held to the units one walk on one thread reads, unit,
//! depth and role, and each form's units are folded once into the magnitude
//! reading at the supertoken grain across the cores, as an axis reads its
//! units, and that fold is timed.
//!
//! A tab-separated line under a header gives, for each file and form: the
//! units; the significant tokens a unit holds, on average; the cut's
//! milliseconds, the median and quartiles of the rounds, and its millions of
//! cycles the same way; the fold's
//! milliseconds; and the units' ends no other sentence or clause rule ends at,
//! counted against the form beside it. With `--show <count>`, the first units
//! of each sentence and clause form go to the error output; with `--differ
//! <count>`, the first ends each form makes and the form beside it does not,
//! each with the text around it.
//!
//!     cargo run --release --example what_the_text_layers_cost -- <file>... [--rounds <count>] [--show <count>] [--differ <count>]

use std::collections::HashSet;
use std::time::Instant;

use trex::profile::{AxisCtx, MagnitudeProfile, fold_tiles_across_cores};
use trex::supertoken::{ClauseEnd, LineEnd, SentenceEnd, SentenceRule, SuperToken, TextLayer, supertokens_from, text_units, text_units_walked};
use trex::token::Token;

/// One form a layer is cut by: its name and the cut.
struct Form {
    name: &'static str,
    cut: Option<TextLayer>,
}

/// The forms, the role cut first and its copy second.
fn forms() -> Vec<Form> {
    let by = |marks| SentenceRule { marks, line_ends: LineEnd::Never };
    let lower = by(SentenceEnd::MarksThenNoLowercase);
    let lower_lines = SentenceRule { marks: SentenceEnd::MarksThenNoLowercase, line_ends: LineEnd::BeforeNoLowercase };
    vec![
        Form { name: "role", cut: None },
        Form { name: "role_copy", cut: None },
        Form { name: "lines", cut: Some(TextLayer::Lines) },
        Form { name: "paragraphs", cut: Some(TextLayer::Paragraphs) },
        Form { name: "document", cut: Some(TextLayer::Document) },
        Form { name: "sentences_marks", cut: Some(TextLayer::Sentences(by(SentenceEnd::Marks))) },
        Form { name: "sentences_no_lowercase", cut: Some(TextLayer::Sentences(lower)) },
        Form { name: "sentences_not_abbreviated", cut: Some(TextLayer::Sentences(by(SentenceEnd::MarksNotAbbreviated))) },
        Form { name: "sentences_line_ends", cut: Some(TextLayer::Sentences(lower_lines)) },
        Form { name: "clauses_every_mark", cut: Some(TextLayer::Clauses(lower, ClauseEnd::EveryMark)) },
        Form { name: "clauses_strong_marks", cut: Some(TextLayer::Clauses(lower, ClauseEnd::StrongMarks)) },
    ]
}

/// The pairs of forms whose units' ends are counted against each other.
const AGAINST: [(&str, &str); 4] = [
    ("sentences_marks", "sentences_no_lowercase"),
    ("sentences_no_lowercase", "sentences_not_abbreviated"),
    ("sentences_line_ends", "sentences_no_lowercase"),
    ("clauses_strong_marks", "clauses_every_mark"),
];

/// The units `form` cuts `toks` into.
fn cut(form: &Form, toks: &[Token], bytes: &[u8]) -> Vec<SuperToken> {
    match form.cut {
        None => supertokens_from(toks, bytes),
        Some(layer) => text_units(toks, bytes, layer),
    }
}

/// The median and the quartiles of `times`, none of them a number where it
/// holds none.
fn quartiles(times: &mut [f64]) -> (f64, f64, f64) {
    if times.is_empty() {
        return (f64::NAN, f64::NAN, f64::NAN);
    }
    times.sort_by(f64::total_cmp);
    let at = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize];
    (at(0.5), at(0.25), at(0.75))
}

/// The rounds after which a Williams square over `n` forms has put each form
/// right after every other form equally often: `n` for an even `n`, `2n` for
/// an odd one.
fn williams_period(n: usize) -> usize {
    if n.is_multiple_of(2) { n } else { 2 * n }
}

/// The order of `n` forms in round `round` of a Williams square: place `j`
/// holds the form `(round mod n + c_j) mod n`, `c` being 0, 1, n - 1, 2,
/// n - 2 and so on; for an odd `n` the period's second `n` rounds are its
/// first `n` reversed.
fn williams(n: usize, round: usize) -> Vec<usize> {
    let offset = |j: usize| {
        if j == 0 {
            0
        } else if !j.is_multiple_of(2) {
            j.div_ceil(2)
        } else {
            n - j / 2
        }
    };
    let row = round % n;
    let reversed = !n.is_multiple_of(2) && !(round / n).is_multiple_of(2);
    (0..n).map(|j| (row + offset(if reversed { n - 1 - j } else { j })) % n).collect()
}

/// The processor cycles every thread of this process has used, as Windows
/// counts them; none on another system.
#[cfg(windows)]
fn process_cycles() -> Option<u64> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn QueryProcessCycleTime(process: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
    }
    let mut cycles = 0u64;
    // SAFETY: the pseudo handle GetCurrentProcess gives names this process and
    // needs no closing; `cycles` is the count the call writes.
    let read = unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut cycles) };
    (read != 0).then_some(cycles)
}

/// The processor cycles every thread of this process has used, as Windows
/// counts them; none on another system.
#[cfg(not(windows))]
fn process_cycles() -> Option<u64> {
    None
}

/// How many significant tokens of `toks` are inside one of `units`, the
/// units in stream order and apart, read in one walk of both.
fn tokens_held(units: &[SuperToken], toks: &[Token]) -> usize {
    let mut held = 0;
    let mut u = 0;
    for t in toks.iter().filter(|t| t.is_significant()) {
        while u < units.len() && units[u].end <= t.start() {
            u += 1;
        }
        if u < units.len() && t.start() >= units[u].start && t.end() <= units[u].end {
            held += 1;
        }
    }
    held
}

/// The index of the form named `name`.
fn position(forms: &[Form], name: &str) -> usize {
    match forms.iter().position(|f| f.name == name) {
        Some(k) => k,
        None => panic!("no form is named {name}"),
    }
}

/// The count given after `flag`, the next of `words`.
fn count_after<'a>(words: &mut impl Iterator<Item = &'a String>, flag: &str) -> usize {
    let Some(word) = words.next() else {
        panic!("{flag} takes a count");
    };
    match word.parse() {
        Ok(count) => count,
        Err(e) => panic!("{flag} takes a count, not {word:?}: {e}"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut files = Vec::new();
    let (mut rounds, mut show, mut differ) = (15usize, 0usize, 0usize);
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--rounds" => rounds = count_after(&mut words, "--rounds"),
            "--show" => show = count_after(&mut words, "--show"),
            "--differ" => differ = count_after(&mut words, "--differ"),
            file => files.push(file.to_string()),
        }
    }
    assert!(!files.is_empty(), "usage: what_the_text_layers_cost <file>... [--rounds <count>] [--show <count>] [--differ <count>]");
    assert!(rounds > 0, "--rounds takes a count of one or more");
    println!(
        "file\tbytes\ttokens\tform\tunits\ttokens_a_unit\tcut_ms\tcut_q1_ms\tcut_q3_ms\tcut_mcycles\tcut_q1_mcycles\tcut_q3_mcycles\tfold_ms\tagainst\tends_only_here\tends_only_there"
    );
    let forms = forms();
    let period = williams_period(forms.len());
    if rounds > 1 && !rounds.is_multiple_of(period) {
        eprintln!("{rounds} rounds over a Williams period of {period}: the last {} repeat the square's first rows", rounds % period);
    }
    for file in &files {
        let bytes = trex::encoding::decode(std::fs::read(file).expect("the file reads"));
        let toks = trex::lattice::whole_lex(&bytes);
        let significant = toks.iter().filter(|t| t.is_significant()).count();
        let mut times: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); forms.len()];
        let mut cycles: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); forms.len()];
        let mut units: Vec<Vec<SuperToken>> = vec![Vec::new(); forms.len()];
        for round in 0..rounds {
            for k in williams(forms.len(), round) {
                let (before, began) = (process_cycles(), Instant::now());
                let made = cut(&forms[k], &toks, &bytes);
                let ms = began.elapsed().as_secs_f64() * 1e3;
                let after = process_cycles();
                times[k].push(ms);
                if let (Some(before), Some(after)) = (before, after) {
                    cycles[k].push(after.saturating_sub(before) as f64 / 1e6);
                }
                if round == 0 {
                    units[k] = made;
                }
            }
        }
        for (k, form) in forms.iter().enumerate() {
            if let Some(layer) = form.cut {
                assert_eq!(units[k], text_units_walked(&toks, &bytes, layer), "{file}: {} across the cores reads one walk's units", form.name);
            }
        }
        let ends: Vec<HashSet<usize>> = units.iter().map(|us| us.iter().map(|u| u.end).collect()).collect();
        let ctx = AxisCtx::new(&bytes);
        for (k, form) in forms.iter().enumerate() {
            let began = Instant::now();
            let folded: Vec<MagnitudeProfile> = fold_tiles_across_cores(&units[k], &toks, bytes.len(), &ctx);
            let fold_ms = began.elapsed().as_secs_f64() * 1e3;
            assert_eq!(folded.len(), units[k].len(), "a reading for each unit");
            let (median, q1, q3) = quartiles(&mut times[k]);
            let (mc, mc_q1, mc_q3) = quartiles(&mut cycles[k]);
            let held = tokens_held(&units[k], &toks);
            let (against, here, there) = match AGAINST.iter().find(|(this, _)| *this == form.name) {
                Some((_, other)) => {
                    let o = forms.iter().position(|f| f.name == *other).expect("a form of that name");
                    (*other, ends[k].difference(&ends[o]).count(), ends[o].difference(&ends[k]).count())
                }
                None => ("-", 0, 0),
            };
            let a_unit = if units[k].is_empty() { 0.0 } else { held as f64 / units[k].len() as f64 };
            println!(
                "{file}\t{}\t{significant}\t{}\t{}\t{a_unit:.2}\t{median:.3}\t{q1:.3}\t{q3:.3}\t{mc:.3}\t{mc_q1:.3}\t{mc_q3:.3}\t{fold_ms:.3}\t{against}\t{here}\t{there}",
                bytes.len(),
                form.name,
                units[k].len()
            );
        }
        if show > 0 {
            for (k, form) in forms.iter().enumerate().filter(|(_, f)| f.name.starts_with("sentences") || f.name.starts_with("clauses")) {
                eprintln!("== {file} {}", form.name);
                for u in units[k].iter().take(show) {
                    eprintln!("  [{}] {}", u.end - u.start, String::from_utf8_lossy(&bytes[u.start..u.end]).replace('\n', " "));
                }
            }
        }
        if differ > 0 {
            for (this, other) in AGAINST {
                let (k, o) = (position(&forms, this), position(&forms, other));
                for (from, to, of, over) in [(k, o, this, other), (o, k, other, this)] {
                    let mut only: Vec<usize> = ends[from].difference(&ends[to]).copied().collect();
                    only.sort_unstable();
                    eprintln!("== {file} ends {of} makes and {over} does not: {}", only.len());
                    for &end in only.iter().take(differ) {
                        let before = trex::encoding::char_start(&bytes, end.saturating_sub(70));
                        let after = trex::encoding::char_start(&bytes, (end + 40).min(bytes.len()));
                        let (said, next) = (String::from_utf8_lossy(&bytes[before..end]), String::from_utf8_lossy(&bytes[end..after]));
                        eprintln!("  ...{} | {}...", said.replace('\n', " "), next.replace('\n', " "));
                    }
                }
            }
        }
    }
}
