//! What the relations between a layer's units cost beside the layer's own
//! cut, over real files: each unit's echo under each key and its shape among
//! the units before it ([`trex::supertoken::unit_echoes`],
//! [`trex::supertoken::unit_shapes`]), the binding of the cut after it in the
//! pair field over the units ([`trex::gravity::unit_bindings`], beside the
//! same bindings read with every other reading of the field,
//! [`trex::gravity::Readings::read_units`]), what it holds of the layer below
//! ([`trex::supertoken::unit_composition`]), and all of them read together
//! ([`trex::supertoken::unit_relations`]), over the role cut's units and the
//! lines, sentences, clauses and paragraphs under the default rules.
//!
//! Each file is lexed once, its seam field read once and each layer cut once
//! before the clock starts. Then, in each round, each arm runs once, in the
//! order of a Williams square over the arms, so each arm comes right after
//! every other arm equally often over the square's period, and the cycles a
//! pool's workers spin after one arm are charged to every arm alike. Each arm is
//! timed by the clock and by the processor cycles every thread of the process
//! used across it: each layer's cut and its copy
//! arm, which shows what two runs of one arm differ by; each relation over
//! each layer's units; the relations together, reading the seam strengths
//! from the field made before the clock started, and again reading them at
//! the units' starts alone ([`trex::seam::boundaries_at`]); those strengths
//! alone; and the whole seam field. After the rounds, the relations read
//! together are held to the relations read one by one, and the strengths read
//! at each layer's starts to the field's values there, bit for bit.
//!
//! A tab-separated line under a header gives, for each file, layer and arm:
//! the layer's units; what the arm found, the units with an earlier unit of
//! their key or shape, the units with a bound after them, or the units below
//! inside them, and the units below crossing an end; and the arm's
//! milliseconds, the median and quartiles of the rounds, with the median over
//! the layer's cut's; and its millions of cycles the same way. A round count
//! that is not a whole period of the square is said on the error output.
//!
//!     cargo run --release --example what_the_unit_relations_cost -- <file>... [--rounds <count>]

use std::time::Instant;

use trex::orbit::{CaseFold, OrbitGroup};
use trex::seam::{SeamConfig, SeamField};
use trex::supertoken::{CLAUSE_RULE, SENTENCE_RULE, SuperToken, TextLayer, UnitKey, UnitLayer, unit_composition, unit_echoes, unit_relations, unit_shapes};
use trex::token::Token;

/// The layers timed, each by its name, with the index of the layer whose
/// units it holds.
const LAYERS: [(&str, Option<usize>); 5] = [("role", None), ("lines", Some(0)), ("sentences", Some(3)), ("clauses", Some(0)), ("paragraphs", Some(2))];

/// The keys an echo is timed under, each by its name.
const KEYS: [(&str, UnitKey); 4] = [
    ("echo_text", UnitKey::Text),
    ("echo_folded", UnitKey::Folded),
    ("echo_tokens", UnitKey::Orbit(OrbitGroup::Identity)),
    ("echo_case", UnitKey::Orbit(OrbitGroup::Case(CaseFold::Simple))),
];

/// The layer named `name`, under the default rules.
fn layer(name: &str) -> UnitLayer {
    match name {
        "role" => UnitLayer::Role,
        "lines" => UnitLayer::Text(TextLayer::Lines),
        "sentences" => UnitLayer::Text(TextLayer::Sentences(SENTENCE_RULE)),
        "clauses" => UnitLayer::Text(TextLayer::Clauses(SENTENCE_RULE, CLAUSE_RULE)),
        "paragraphs" => UnitLayer::Text(TextLayer::Paragraphs),
        other => panic!("no layer is named {other}"),
    }
}

/// One arm: what it reads, over which layer by index.
#[derive(Clone, Copy)]
enum Arm {
    /// The layer's cut.
    Cut(usize),
    /// The layer's cut again, its copy arm.
    CutCopy(usize),
    /// The echoes under the key of [`KEYS`] at the index.
    Echo(usize, usize),
    /// The shapes.
    Shape(usize),
    /// The bindings of the pair field over the units.
    Bound(usize),
    /// The same bindings, read with the field's strain, classes and
    /// percentiles.
    BoundReadings(usize),
    /// What each unit holds of the layer below.
    Holds(usize, usize),
    /// Every relation together, the seam strengths read from the field made
    /// before the clock started.
    Relations(usize),
    /// Every relation together, the seam strengths read at the units' starts.
    RelationsAtStarts(usize),
    /// The seam strengths at the units' starts alone.
    SeamAtStarts(usize),
    /// The seam field over the bytes.
    SeamField,
}

impl Arm {
    /// The arm's name in the rows.
    fn name(self) -> &'static str {
        match self {
            Arm::Cut(_) => "cut",
            Arm::CutCopy(_) => "cut_copy",
            Arm::Echo(_, key) => KEYS[key].0,
            Arm::Shape(_) => "shape",
            Arm::Bound(_) => "bound",
            Arm::BoundReadings(_) => "bound_readings",
            Arm::Holds(..) => "holds",
            Arm::Relations(_) => "relations",
            Arm::RelationsAtStarts(_) => "relations_at_starts",
            Arm::SeamAtStarts(_) => "seam_at_starts",
            Arm::SeamField => "seam_field",
        }
    }

    /// The index of the layer the arm reads, none for the seam field.
    fn layer(self) -> Option<usize> {
        match self {
            Arm::Cut(l)
            | Arm::CutCopy(l)
            | Arm::Echo(l, _)
            | Arm::Shape(l)
            | Arm::Bound(l)
            | Arm::BoundReadings(l)
            | Arm::Holds(l, _)
            | Arm::Relations(l)
            | Arm::RelationsAtStarts(l)
            | Arm::SeamAtStarts(l) => Some(l),
            Arm::SeamField => None,
        }
    }
}

/// The arms over every layer, then the seam field.
fn arms() -> Vec<Arm> {
    let mut out = Vec::new();
    for (l, &(_, below)) in LAYERS.iter().enumerate() {
        out.extend([Arm::Cut(l), Arm::CutCopy(l)]);
        out.extend((0..KEYS.len()).map(|key| Arm::Echo(l, key)));
        out.extend([Arm::Shape(l), Arm::Bound(l), Arm::BoundReadings(l)]);
        if let Some(b) = below {
            out.push(Arm::Holds(l, b));
        }
        out.extend([Arm::Relations(l), Arm::RelationsAtStarts(l), Arm::SeamAtStarts(l)]);
    }
    out.push(Arm::SeamField);
    out
}

/// The starts of `units`.
fn starts(units: &[SuperToken]) -> Vec<usize> {
    units.iter().map(|u| u.start).collect()
}

/// What one input holds for the arms: its bytes, its lex, its seam field and
/// each layer's units.
struct Read {
    bytes: Vec<u8>,
    toks: Vec<Token>,
    seam: SeamField,
    units: Vec<Vec<SuperToken>>,
}

/// Runs `arm` once over `read` and gives what it found: the count the rows
/// show, and the units below crossing an end for the arm that holds them.
fn run(arm: Arm, read: &Read) -> (usize, usize) {
    let (bytes, toks) = (&read.bytes[..], &read.toks[..]);
    match arm {
        Arm::Cut(l) | Arm::CutCopy(l) => (layer(LAYERS[l].0).units(toks, bytes).len(), 0),
        Arm::Echo(l, key) => {
            let echoes = unit_echoes(&read.units[l], toks, bytes, KEYS[key].1).expect("room for the keys");
            (echoes.iter().filter(|e| e.nearest.is_some()).count(), 0)
        }
        Arm::Shape(l) => (unit_shapes(&read.units[l], toks, bytes).expect("room for the classes").iter().filter(|e| e.nearest.is_some()).count(), 0),
        Arm::Bound(l) => (trex::gravity::unit_bindings(&read.units[l], toks).iter().filter(|b| b.is_some()).count(), 0),
        Arm::BoundReadings(l) => (trex::gravity::Readings::read_units(&read.units[l], toks).binding.iter().filter(|b| b.is_some()).count(), 0),
        Arm::Holds(l, b) => {
            let held = unit_composition(&read.units[l], &read.units[b], toks).expect("room for the result");
            (held.iter().map(|c| c.units).sum(), held.iter().map(|c| c.crossing).sum())
        }
        Arm::Relations(l) => {
            let below = LAYERS[l].1.map(|b| &read.units[b][..]);
            (unit_relations(&read.units[l], toks, bytes, Some(&read.seam), UnitKey::Text, below).expect("room for the relations").len(), 0)
        }
        Arm::RelationsAtStarts(l) => {
            let below = LAYERS[l].1.map(|b| &read.units[b][..]);
            (unit_relations(&read.units[l], toks, bytes, None, UnitKey::Text, below).expect("room for the relations").len(), 0)
        }
        Arm::SeamAtStarts(l) => {
            let at = trex::seam::boundaries_at(bytes, &SeamConfig::default(), &starts(&read.units[l])).expect("room for the strengths");
            (at.iter().filter(|s| s.is_some()).count(), 0)
        }
        Arm::SeamField => (trex::seam::analyze_across_cores_with(bytes, &SeamConfig::default()).cuts.len(), 0),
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

/// The rounds after which a Williams square over `n` arms has put each arm
/// right after every other arm equally often: `n` for an even `n`, `2n` for
/// an odd one.
fn williams_period(n: usize) -> usize {
    if n.is_multiple_of(2) { n } else { 2 * n }
}

/// The order of `n` arms in round `round` of a Williams square: place `j`
/// holds the arm `(round mod n + c_j) mod n`, `c` being 0, 1, n - 1, 2,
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
    let mut rounds = 15usize;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--rounds" => rounds = count_after(&mut words, "--rounds"),
            file => files.push(file.to_string()),
        }
    }
    assert!(!files.is_empty(), "usage: what_the_unit_relations_cost <file>... [--rounds <count>]");
    assert!(rounds > 0, "--rounds takes a count of one or more");
    println!("file\tbytes\ttokens\tlayer\tarm\tunits\tfound\tcrossing\tms\tq1_ms\tq3_ms\tof_cut\tmcycles\tq1_mcycles\tq3_mcycles\tcycles_of_cut");
    let arms = arms();
    let period = williams_period(arms.len());
    if !rounds.is_multiple_of(period) {
        eprintln!("{rounds} rounds over a Williams period of {period}: the last {} repeat the square's first rows", rounds % period);
    }
    for file in &files {
        let bytes = trex::encoding::decode(std::fs::read(file).expect("the file reads"));
        let toks = trex::lattice::whole_lex(&bytes);
        let seam = trex::seam::analyze_across_cores_with(&bytes, &SeamConfig::default());
        let units: Vec<Vec<SuperToken>> = LAYERS.iter().map(|(name, _)| layer(name).units(&toks, &bytes)).collect();
        let read = Read { bytes, toks, seam, units };
        let significant = read.toks.iter().filter(|t| t.is_significant()).count();
        let mut times: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); arms.len()];
        let mut cycles: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); arms.len()];
        let mut found = vec![(0, 0); arms.len()];
        for round in 0..rounds {
            for k in williams(arms.len(), round) {
                let (before, began) = (process_cycles(), Instant::now());
                let made = run(arms[k], &read);
                let ms = began.elapsed().as_secs_f64() * 1e3;
                let after = process_cycles();
                times[k].push(ms);
                if let (Some(before), Some(after)) = (before, after) {
                    cycles[k].push(after.saturating_sub(before) as f64 / 1e6);
                }
                if round == 0 {
                    found[k] = made;
                }
            }
        }
        for (l, (name, below)) in LAYERS.iter().enumerate() {
            let (bytes, toks, units) = (&read.bytes[..], &read.toks[..], &read.units[l]);
            let together = unit_relations(units, toks, bytes, Some(&read.seam), UnitKey::Text, below.map(|b| &read.units[b][..])).expect("room for the relations");
            let at_starts = unit_relations(units, toks, bytes, None, UnitKey::Text, below.map(|b| &read.units[b][..])).expect("room for the relations");
            assert_eq!(at_starts, together, "{file}: {name} reads its relations alike with the field and with the strengths at its starts");
            let echoes = unit_echoes(units, toks, bytes, UnitKey::Text).expect("room for the keys");
            let shapes = unit_shapes(units, toks, bytes).expect("room for the classes");
            let held = below.map(|b| unit_composition(units, &read.units[b], toks).expect("room for the result"));
            for (k, r) in together.iter().enumerate() {
                assert_eq!((r.echo, r.shape), (echoes[k], shapes[k]), "{file}: {name} unit {k} reads its echo and shape alike together and alone");
                assert_eq!(r.holds, held.as_ref().map(|h| h[k]), "{file}: {name} unit {k} holds alike together and alone");
            }
            let read_at = trex::seam::boundaries_at(bytes, &SeamConfig::default(), &starts(units)).expect("room for the strengths");
            for (u, s) in units.iter().zip(&read_at) {
                let in_field = (u.start > 0 && u.start < bytes.len()).then(|| read.seam.boundary[u.start].to_bits());
                assert_eq!(s.map(f32::to_bits), in_field, "{file}: {name} reads the field's strength at {}", u.start);
            }
        }
        let medians: Vec<f64> = times.iter_mut().map(|t| quartiles(t).0).collect();
        let cycle_medians: Vec<f64> = cycles.iter_mut().map(|c| quartiles(c).0).collect();
        for (k, arm) in arms.iter().enumerate() {
            let (median, q1, q3) = quartiles(&mut times[k]);
            let (mc, mc_q1, mc_q3) = quartiles(&mut cycles[k]);
            let (name, units, cut) = match arm.layer() {
                Some(l) => (LAYERS[l].0, read.units[l].len(), arms.iter().position(|a| matches!(a, Arm::Cut(c) if *c == l)).expect("each layer has its cut")),
                None => ("-", 0, 0),
            };
            let (found, crossing) = found[k];
            println!(
                "{file}\t{}\t{significant}\t{name}\t{}\t{units}\t{found}\t{crossing}\t{median:.3}\t{q1:.3}\t{q3:.3}\t{:.2}\t{mc:.3}\t{mc_q1:.3}\t{mc_q3:.3}\t{:.2}",
                read.bytes.len(),
                arm.name(),
                median / medians[cut],
                mc / cycle_medians[cut]
            );
        }
    }
}
