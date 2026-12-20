//! What one input keeps: the bytes its lattice holds after each operation of a
//! script and after each axis that keeps a field, and what each operation
//! keeps when it runs alone.
//!
//! Usage: `what_an_input_keeps <file>...`
//!
//! For each file, one [`trex::lattice::Input`] runs the script
//! `what_a_held_input_saves_a_script` times: two scans, a table of the matches
//! of a third pattern, ten lines and the magnitude axis. Then it reads the six
//! other axes that keep a field, stress, flow, shape, observation, spectral and
//! seam, and detection. After each step a line gives what
//! [`trex::lattice::Lattice::size`] counts, in bytes and as a multiple of the
//! file's length. Then each operation runs alone, through an input of its own,
//! and its line gives what that input keeps.

use trex::ast::Pattern;
use trex::lattice::Input;
use trex::records::RecordUnit;
use trex::window::Select;

/// The two patterns the script scans for.
const SCANS: [&str; 2] = [r"\W \N", r"\W+ \N"];

/// The pattern whose matches the table counts, and the key it counts them
/// under.
const COUNTED: &str = r"\W:w \N:n";
const KEY: &str = "${w}";

/// The lines the script takes.
const RANGE: &str = "1000..1010";

/// Every step, in the order one input runs them.
const STEPS: [&str; 13] = ["scan 1", "scan 2", "table", "lines", "magnitude", "stress", "flow", "shape", "observation", "spectral", "seam", "detect", "scan 1 again"];

/// What the steps ask.
struct Asks {
    scans: Vec<Pattern>,
    counted: Pattern,
    key: trex::Template,
    range: Select,
}

/// `source` parsed as a pattern.
fn parsed(source: &str) -> Pattern {
    match trex::parse(source) {
        Ok(pattern) => pattern,
        Err(why) => panic!("{source:?} does not parse: {why:?}"),
    }
}

/// One step through `input`, whose bytes are `bytes`; what it made, counted,
/// so the step is not left out.
fn run(step: &str, asks: &Asks, input: &Input<'_>, bytes: &[u8]) -> usize {
    match step {
        "scan 1" | "scan 1 again" => trex::scan_in(&asks.scans[0], input).len(),
        "scan 2" => trex::scan_in(&asks.scans[1], input).len(),
        "table" => {
            let spans = trex::scan_in(&asks.counted, input);
            let matches = trex::captures_with_lists(&asks.counted, bytes, &spans);
            let place = trex::ReportAt { path: "", line: 0, col: 0, offsets: None, longest_end: None, pattern: None, rule: None };
            let mut table = trex::aggregate::Table::new(Vec::new());
            table.tally_in(input, &matches, |_k: usize, m: &trex::Match| asks.key.render_report_bytes(m, bytes, &place));
            table.rows(trex::aggregate::Order::Count).len()
        }
        "lines" => match trex::window::window_in(input, asks.range, &RecordUnit::Line) {
            Ok(window) => window.bytes.len(),
            Err(why) => panic!("the lines were not cut: {why}"),
        },
        "magnitude" => trex::magnitude::analyze_in(input, &trex::magnitude::MagnitudeConfig::default()).frames.len(),
        "stress" => trex::stress::analyze_in(input, &trex::stress::StressConfig::default()).frames.len(),
        "flow" => trex::flow::analyze_in(input, trex::flow::Signal::Magnitude, &trex::flow::FlowConfig::default()).frames.len(),
        "shape" => trex::shape::analyze_in(input, &trex::shape::ShapeConfig::default()).frames.len(),
        "observation" => trex::observation::analyze_in(input, &trex::observation::ObservationConfig::default()).frames.len(),
        "spectral" => trex::spectral::analyze_in(input, &trex::spectral::SpectralConfig::default()).frames.len(),
        "seam" => trex::seam::analyze_in(input, &trex::seam::SeamConfig::default()).cuts.len(),
        "detect" => trex::detect::detect_in(input).types.len(),
        other => panic!("no step {other:?}"),
    }
}

/// The line of one step: its name, what the input keeps in bytes, and that
/// over the length of the file.
fn line(file: &str, step: &str, kept: usize, len: usize, made: usize) -> String {
    format!("{file}\t{step}\t{kept}\t{:.2}\t{made}", kept as f64 / len.max(1) as f64)
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    assert!(!files.is_empty(), "usage: what_an_input_keeps <file>...");
    let counted = parsed(COUNTED);
    let asks = Asks {
        scans: SCANS.iter().map(|source| parsed(source)).collect(),
        key: match trex::Template::parse_report(KEY, &counted.capture_names()) {
            Ok(key) => key,
            Err(why) => panic!("{KEY:?} is no key at byte {}: {}", why.pos, why.msg),
        },
        counted,
        range: match Select::parse_range(RANGE) {
            Ok(range) => range,
            Err(why) => panic!("{RANGE:?} is no range: {why}"),
        },
    };
    println!("file\tstep\tkept bytes\tkept / text\tmade");
    for file in &files {
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(why) => panic!("{file} was not read: {why}"),
        };
        let name = std::path::Path::new(file).file_name().map_or_else(|| file.clone(), |n| n.to_string_lossy().into_owned());
        let input = Input::new(&bytes);
        for step in STEPS {
            let made = run(step, &asks, &input, &bytes);
            println!("{}", line(&name, step, input.lattice().size(), bytes.len(), made));
        }
        for step in STEPS.iter().filter(|step| !step.ends_with("again")) {
            let alone = Input::new(&bytes);
            let made = run(step, &asks, &alone, &bytes);
            println!("{}", line(&name, &format!("{step} alone"), alone.lattice().size(), bytes.len(), made));
        }
    }
}
