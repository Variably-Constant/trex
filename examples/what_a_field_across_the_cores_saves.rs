//! What building an axis's field in chunks across the cores saves against
//! building it in one walk, as the axis commands build it today.
//!
//! Usage: `what_a_field_across_the_cores_saves <file>... [--rounds N] [--fields NAME,...]`
//!
//! Each field of each file is built in several ways. "serial" is the command's
//! own path today: for a field of tokens, the lexer's walk over the bytes and
//! then the axis's walk over the significant tokens; for a field of bytes, the
//! axis's walk alone. "again" runs the same path a second time; set beside
//! "serial", it shows how far apart two timings of the same code fall.
//! "across" asks a fresh [`trex::lattice::Input`] for the field, which its
//! lattice builds across the cores, the lex too where the field reads tokens.
//! "walk-only", for a field of tokens, is the axis's walk over a lex made
//! before the timing, which shows what the field itself costs serially, and
//! "field-across", for the magnitude, stress and flow fields, is the field read
//! across the cores over that same lex. Each arm's field is checked against the
//! serial field first, bit for bit; an arm that reads another field voids the
//! row, and the row says so.
//!
//! Every arm runs in this process. Each is timed alone, over as many passes as
//! [`INNER_TARGET_MS`] needs, and the order of the arms turns each round. The
//! report gives the median time of the serial path in milliseconds, and for
//! each other arm the median, over the rounds, of its time divided by the
//! serial path's in the same round. Under 1 is faster than today's path.

use std::hint::black_box;
use std::time::Instant;

use trex::lattice::Input;
use trex::token::Token;

/// How long one arm is timed for, in milliseconds.
const INNER_TARGET_MS: f64 = 100.0;

/// The fields timed, by the names the report gives them.
const FIELDS: [&str; 7] = ["observation", "shape", "magnitude", "stress", "flow", "seam", "detect"];

/// The arms, by the names the report gives them.
const ARMS: [&str; 5] = ["serial", "again", "across", "walk-only", "field-across"];

/// Milliseconds one pass takes, read from as many passes as
/// [`INNER_TARGET_MS`] needs, with the first discarded.
fn timed_ms(run: &mut dyn FnMut() -> usize) -> f64 {
    black_box(run());
    let mut reps: u32 = 0;
    let t0 = Instant::now();
    let ms = loop {
        black_box(run());
        reps += 1;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if ms >= INNER_TARGET_MS {
            break ms;
        }
    };
    ms / f64::from(reps)
}

/// The middle of `values`, the mean of the two middle ones where they number
/// even.
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n % 2 == 1 { values[n / 2] } else { f64::midpoint(values[n / 2 - 1], values[n / 2]) }
}

/// What two equal fields share, as bits.
#[derive(PartialEq)]
enum Bits {
    /// Each frame's four readings, and the contested points.
    Observation(Vec<[u32; 4]>, Vec<usize>),
    /// Each frame's class, period, strength and novelty, the token count, and
    /// the change points.
    Shape(Vec<(u32, u16, u32, u32)>, usize, Vec<usize>),
    /// Each frame's magnitude, gradient and energy, the token count, the
    /// jumps, the total energy and the outliers.
    Magnitude(Vec<[u32; 3]>, usize, Vec<usize>, u32, Vec<usize>),
    /// Each frame's depth, strain and load, the token count, the peaks, the
    /// fractures and the deepest level.
    Stress(Vec<(u16, u32, u32)>, usize, Vec<usize>, Vec<usize>, u16),
    /// Each frame's slope, direction and momentum, the token count, and the
    /// reversals.
    Flow(Vec<(u32, i8, u16)>, usize, Vec<usize>),
    /// Each byte's forward entropy, backward entropy and boundary, and the
    /// cuts.
    Seam(Vec<u32>, Vec<u32>, Vec<u32>, Vec<usize>),
    /// A detection, as its JSON says it.
    Detection(String),
}

fn seam_bits(field: &trex::seam::SeamField) -> Bits {
    let bits = |values: &[f32]| values.iter().map(|v| v.to_bits()).collect();
    Bits::Seam(bits(&field.fwd_entropy), bits(&field.bwd_entropy), bits(&field.boundary), field.cuts.clone())
}

fn flow_bits(field: &trex::flow::FlowField) -> Bits {
    let frames = field.frames.iter().map(|f| (f.slope.to_bits(), f.direction, f.momentum)).collect();
    Bits::Flow(frames, field.n_tokens, field.reversals.clone())
}

fn magnitude_bits(field: &trex::magnitude::MagnitudeField) -> Bits {
    let frames = field.frames.iter().map(|f| [f.magnitude.to_bits(), f.gradient.to_bits(), f.energy.to_bits()]).collect();
    Bits::Magnitude(frames, field.n_tokens, field.jumps.clone(), field.total_energy.to_bits(), field.outliers())
}

fn stress_bits(field: &trex::stress::StressField) -> Bits {
    let frames = field.frames.iter().map(|f| (f.depth, f.strain.to_bits(), f.load.to_bits())).collect();
    Bits::Stress(frames, field.n_tokens, field.peaks.clone(), field.fractures.clone(), field.max_depth)
}

fn observation_bits(field: &trex::observation::ObservationField) -> Bits {
    let frames = field
        .frames
        .iter()
        .map(|f| [f.causal.to_bits(), f.anticausal.to_bits(), f.centered.to_bits(), f.disagreement.to_bits()])
        .collect();
    Bits::Observation(frames, field.contested.clone())
}

fn shape_bits(field: &trex::shape::ShapeField) -> Bits {
    let frames = field.frames.iter().map(|f| (f.class, f.period, f.period_strength.to_bits(), f.novelty.to_bits())).collect();
    Bits::Shape(frames, field.n_tokens, field.boundaries.clone())
}

/// The significant tokens of the default lex of `bytes`, as the commands read
/// them.
fn significant(bytes: &[u8]) -> Vec<Token> {
    trex::lexer::lex(bytes).into_iter().filter(Token::is_significant).collect()
}

/// Whether arm `arm` applies to field `field`: the walk alone is timed only
/// for a field of tokens, and the field across the cores alone for those with
/// a public reading of it.
fn applies(field: usize, arm: usize) -> bool {
    match arm {
        3 => field != 0 && field < 5,
        4 => (2..=4).contains(&field),
        _ => true,
    }
}

/// Field `field` of `bytes`, whose significant tokens are `sig`, built by arm
/// `arm`, as bits two equal fields share.
fn build(field: usize, arm: usize, bytes: &[u8], sig: &[Token]) -> Bits {
    match (field, arm) {
        (0, 0 | 1) => observation_bits(&trex::observation::analyze(bytes)),
        (0, _) => observation_bits(Input::new(bytes).read().observation_field()),
        (1, 0 | 1) => shape_bits(&trex::shape::analyze(&significant(bytes), bytes)),
        (1, 2) => shape_bits(Input::new(bytes).read().shape_field()),
        (1, _) => shape_bits(&trex::shape::analyze(sig, bytes)),
        (2, 0 | 1) => magnitude_bits(&trex::magnitude::analyze(&significant(bytes), bytes)),
        (2, 2) => magnitude_bits(Input::new(bytes).read().magnitude_field()),
        (2, 3) => magnitude_bits(&trex::magnitude::analyze(sig, bytes)),
        (2, _) => magnitude_bits(&trex::magnitude::analyze_across_cores(sig, bytes)),
        (3, 0 | 1) => stress_bits(&trex::stress::analyze(&significant(bytes), bytes)),
        (3, 2) => stress_bits(Input::new(bytes).read().stress_field()),
        (3, 3) => stress_bits(&trex::stress::analyze(sig, bytes)),
        (3, _) => stress_bits(&trex::stress::analyze_across_cores(sig, bytes)),
        (5, 0 | 1) => seam_bits(&trex::seam::analyze(bytes)),
        (5, _) => seam_bits(Input::new(bytes).read().seam_field()),
        (6, 0 | 1) => Bits::Detection(trex::detect::detect(bytes).json()),
        (6, _) => Bits::Detection(trex::detect::detect_in(&Input::new(bytes)).json()),
        (_, 0 | 1) => flow_bits(&trex::flow::analyze(&significant(bytes), bytes, trex::flow::Signal::Magnitude)),
        (_, 2) => flow_bits(Input::new(bytes).read().flow_field()),
        (_, 3) => flow_bits(&trex::flow::analyze(sig, bytes, trex::flow::Signal::Magnitude)),
        _ => flow_bits(&trex::flow::analyze_across_cores(sig, bytes)),
    }
}

/// Field `field` of `bytes` built by arm `arm`, and a number from it so the
/// work is not dropped.
fn run(field: usize, arm: usize, bytes: &[u8], sig: &[Token]) -> usize {
    match (field, arm) {
        (0, 0 | 1) => trex::observation::analyze(bytes).contested.len(),
        (0, _) => Input::new(bytes).read().observation_field().contested.len(),
        (1, 0 | 1) => trex::shape::analyze(&significant(bytes), bytes).boundaries.len(),
        (1, 2) => Input::new(bytes).read().shape_field().boundaries.len(),
        (1, _) => trex::shape::analyze(sig, bytes).boundaries.len(),
        (2, 0 | 1) => trex::magnitude::analyze(&significant(bytes), bytes).jumps.len(),
        (2, 2) => Input::new(bytes).read().magnitude_field().jumps.len(),
        (2, 3) => trex::magnitude::analyze(sig, bytes).jumps.len(),
        (2, _) => trex::magnitude::analyze_across_cores(sig, bytes).jumps.len(),
        (3, 0 | 1) => trex::stress::analyze(&significant(bytes), bytes).peaks.len(),
        (3, 2) => Input::new(bytes).read().stress_field().peaks.len(),
        (3, 3) => trex::stress::analyze(sig, bytes).peaks.len(),
        (3, _) => trex::stress::analyze_across_cores(sig, bytes).peaks.len(),
        (5, 0 | 1) => trex::seam::analyze(bytes).cuts.len(),
        (5, _) => Input::new(bytes).read().seam_field().cuts.len(),
        (6, 0 | 1) => trex::detect::detect(bytes).types.len(),
        (6, _) => trex::detect::detect_in(&Input::new(bytes)).types.len(),
        (_, 0 | 1) => trex::flow::analyze(&significant(bytes), bytes, trex::flow::Signal::Magnitude).reversals.len(),
        (_, 2) => Input::new(bytes).read().flow_field().reversals.len(),
        (_, 3) => trex::flow::analyze(sig, bytes, trex::flow::Signal::Magnitude).reversals.len(),
        _ => trex::flow::analyze_across_cores(sig, bytes).reversals.len(),
    }
}

/// How `run` spreads over `passes` passes, the least, the median and the most
/// in milliseconds, with how many passes took over ten times the median: a
/// mean hides one stall in many passes as it hides many small ones.
fn spread(passes: usize, run: &mut dyn FnMut() -> usize) -> String {
    let mut ms: Vec<f64> = (0..passes)
        .map(|_| {
            let t0 = Instant::now();
            black_box(run());
            t0.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    let least = ms.iter().copied().fold(f64::INFINITY, f64::min);
    let most = ms.iter().copied().fold(0.0f64, f64::max);
    let middle = median(&mut ms);
    let stalls = ms.iter().filter(|&&m| m > middle * 10.0).count();
    format!("{least:.3} / {middle:.3} / {most:.3} ms, {stalls} of {passes} over ten times the median")
}

fn main() {
    let mut files = Vec::new();
    let mut rounds: usize = 7;
    let mut only: Option<Vec<String>> = None;
    let mut passes: Option<usize> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--rounds" => {
                let given = args.next().expect("--rounds takes a count");
                rounds = given.parse().unwrap_or_else(|why| panic!("--rounds takes a count, not {given:?}: {why}"));
            }
            "--fields" => only = Some(args.next().expect("--fields takes names").split(',').map(str::to_string).collect()),
            "--spread" => {
                let given = args.next().expect("--spread takes a count");
                passes = Some(given.parse().unwrap_or_else(|why| panic!("--spread takes a count, not {given:?}: {why}")));
            }
            _ => files.push(arg),
        }
    }
    assert!(!files.is_empty(), "usage: what_a_field_across_the_cores_saves <file>... [--rounds N] [--fields NAME,...] [--spread PASSES]");
    if let Some(passes) = passes {
        for file in &files {
            let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
            let sig = significant(&bytes);
            println!("{file}  {} bytes, {} significant tokens", bytes.len(), sig.len());
            for (f, name) in FIELDS.iter().enumerate() {
                if only.as_ref().is_some_and(|names| !names.iter().any(|n| n == name)) {
                    continue;
                }
                for (arm, arm_name) in ARMS.iter().enumerate() {
                    if applies(f, arm) {
                        println!("    {name:<12} {arm_name:<13} {}", spread(passes, &mut || run(f, arm, &bytes, &sig)));
                    }
                }
            }
        }
        return;
    }
    println!("{rounds} rounds a row; each arm's median ratio to today's serial path, round by round");
    for file in &files {
        let bytes = std::fs::read(file).unwrap_or_else(|why| panic!("cannot read {file}: {why}"));
        let sig = significant(&bytes);
        for (f, name) in FIELDS.iter().enumerate() {
            if only.as_ref().is_some_and(|names| !names.iter().any(|n| n == name)) {
                continue;
            }
            let want = build(f, 0, &bytes, &sig);
            let disagreeing: Vec<&str> =
                (1..ARMS.len()).filter(|&arm| applies(f, arm) && build(f, arm, &bytes, &sig) != want).map(|arm| ARMS[arm]).collect();
            if !disagreeing.is_empty() {
                println!("{file}  {name:<12}  VOID: {} read another field than the serial path", disagreeing.join(", "));
                continue;
            }
            let mut ms: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); ARMS.len()];
            for round in 0..rounds {
                for k in 0..ARMS.len() {
                    let arm = (k + round) % ARMS.len();
                    if applies(f, arm) {
                        ms[arm].push(timed_ms(&mut || run(f, arm, &bytes, &sig)));
                    }
                }
            }
            let serial_ms = median(&mut ms[0].clone());
            let mut row = format!("{file}  {name:<12}  {} bytes  serial {serial_ms:9.3} ms", bytes.len());
            for arm in 1..ARMS.len() {
                if applies(f, arm) {
                    let mut ratios: Vec<f64> = ms[arm].iter().zip(&ms[0]).map(|(a, b)| a / b).collect();
                    row.push_str(&format!("  {} {:.3}", ARMS[arm], median(&mut ratios)));
                }
            }
            println!("{row}");
            if *name == "detect" {
                let input = Input::new(&bytes);
                black_box(trex::detect::detect_in(&input).types.len());
                let kept_ms = timed_ms(&mut || trex::detect::detect_in(&input).types.len());
                println!("    read again through what the lattice kept: {kept_ms:.3} ms, {:.3} of the serial path", kept_ms / serial_ms);
            }
            // The phases one build across the cores names, each with its time.
            let recording = trex::trace::Recording::start();
            trex::trace::clear();
            black_box(run(f, 2, &bytes, &sig));
            let phases = trex::trace::take_phases();
            drop(recording);
            let times: Vec<String> =
                phases.iter().map(|(phase, calls, took)| format!("{phase} = {:.3} ms in {calls}", took.as_secs_f64() * 1000.0)).collect();
            if !times.is_empty() {
                println!("    phases: {}", times.join("; "));
            }
        }
    }
}
