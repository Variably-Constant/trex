//! What holding one input saves a script that runs several operations on it.
//!
//! Usage: `what_a_held_input_saves_a_script <file>... [--rounds N] [--only NAME]... [--without NAME]...`
//!
//! `--only` runs the operations whose names start with a `NAME` given and no
//! other. `--without` leaves out each operation whose name starts with `NAME`.
//!
//! A script scans one input with two patterns, counts a table, takes a few
//! lines and reads an axis. Each operation here runs over each file five ways,
//! five calls a way, and each call is timed alone.
//!
//! "today" is the call the Python package and the PowerShell module make over
//! plain bytes: a scan through `trex::scan_with_backend` with its registers
//! resolved by `trex::captures_with_lists`, a table counted one match at a
//! time, a window cut by `trex::window::window_of`, and an axis read by the
//! serial lexer and one walk. "copy" is the same call under a second name,
//! which shows how far apart two timings of one call are. "plain" is the
//! library's own function for the operation over plain bytes: `trex::scan`,
//! which notes the buffer and keeps its lex from the second call, and the `_in`
//! function of every other operation, given bytes. "input" is the operation
//! through one [`trex::lattice::Input`], made new before the first of the five
//! calls, so the first call makes the readings and the next four read the kept
//! ones. "path" keeps one lattice for the file and nothing of its bytes: each
//! call opens and maps the file again and reads it through that lattice, as a
//! keeper of a file does between two calls.
//!
//! The echo field, the relation field, the gravity readings at the token grain,
//! the contexts and the orbit tokens are read today over the serial lexer's
//! tokens; through an input, the first three are kept, and the contexts and
//! the orbit tokens are read over the lex the lattice keeps.
//!
//! An operation the library has no `_in` function for runs the first two ways
//! alone. The row named "script" runs two scans, the table, the lines and the
//! magnitude axis one after another as one call. Through an input, those five
//! share one lattice.
//!
//! Before its rows, each file's line gives what the parts of a call take
//! alone: a copy of the bytes, a check that they are UTF-8, a decode of the
//! same text from UTF-16, the key of the bytes, the lex across the cores, the
//! serial lex, a read of the file, a decode of what was read, and opening and
//! mapping the file.
//!
//! Every way runs in this process and the order of the ways turns each round.
//! Before the rounds, one call of each way is checked against one of today's.
//! A way that makes another result voids the row, and a line starting `void`
//! says so. Every timed call is checked against that same result too, outside
//! its time, and a line starting `differs` names each call of a way that made
//! another result and in how many rounds. A row gives the median over the
//! rounds of each of the five calls in milliseconds, then the same for the part
//! of the call named beside it: resolving the registers of a scan, or counting
//! the table. Before a row, a line of rounds for each call gives its
//! milliseconds round by round. A line of steps follows for each way: the rungs
//! each of the first three calls took and the tokens it lexed.

use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use trex::ast::Pattern;
use trex::lattice::Input;
use trex::records::RecordUnit;
use trex::window::Select;

/// The ways an operation runs, by the names the report gives them.
const WAYS: [&str; 5] = ["today", "copy", "plain", "input", "path"];

/// How many calls of one operation are timed in a row.
const CALLS: usize = 5;

/// The patterns scanned. The kind route reads the first and the single-pass
/// engine the second. The third binds two registers. A route reads the fourth
/// from the bytes around its literal.
const SCANS: [&str; 4] = [r"\W \N", r"\W+ \N", r"\W:w \N:n", "\"the\" \\W"];

/// The pattern whose matches the table counts.
const COUNTED: &str = r"\W:w \N:n";

/// The key the table counts them under.
const KEY: &str = "${w}";

/// How many rows of the table a call takes, the most frequent first.
const ROWS: usize = 10;

/// The lines the range takes.
const RANGE: &str = "1000..1010";

/// One operation of the report.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Scan(usize),
    Table,
    Lines,
    Tail,
    Magnitude,
    Observation,
    Detect,
    Script,
    Find,
    IsMatch,
    Set,
    Rewrite,
    Split,
    Query,
    Echo,
    Relation,
    Gravity,
    Contexts,
    Orbit,
    CpuScan,
}

/// The operations a script's row runs, in order.
const SCRIPT: [Op; 5] = [Op::Scan(0), Op::Scan(1), Op::Table, Op::Lines, Op::Magnitude];

/// Every operation timed, in the order of the report.
const OPS: [Op; 23] = [
    Op::Scan(0),
    Op::Scan(1),
    Op::Scan(2),
    Op::Scan(3),
    Op::Table,
    Op::Lines,
    Op::Tail,
    Op::Magnitude,
    Op::Observation,
    Op::Detect,
    Op::Script,
    Op::Find,
    Op::IsMatch,
    Op::Set,
    Op::Rewrite,
    Op::Split,
    Op::Query,
    Op::Echo,
    Op::Relation,
    Op::Gravity,
    Op::Contexts,
    Op::Orbit,
    Op::CpuScan,
];

impl Op {
    /// The operation's name in the report, and the part of it timed apart.
    fn named(self) -> (String, &'static str) {
        match self {
            Op::Scan(k) => (format!("scan {}", SCANS[k]), "registers"),
            Op::Table => (format!("table {COUNTED} by {KEY}"), "counting"),
            Op::Lines => (format!("lines {RANGE}"), "none"),
            Op::Tail => ("tail 10".to_string(), "none"),
            Op::Magnitude => ("magnitude".to_string(), "none"),
            Op::Observation => ("observation".to_string(), "none"),
            Op::Detect => ("detect".to_string(), "none"),
            Op::Script => ("script".to_string(), "registers and counting"),
            Op::Find => (format!("find {}", SCANS[2]), "none"),
            Op::IsMatch => (format!("is_match {}", SCANS[3]), "none"),
            Op::Set => (format!("set {} and {}", SCANS[0], SCANS[1]), "none"),
            Op::Rewrite => (format!("rewrite {}", SCANS[0]), "none"),
            Op::Split => (format!("split {}", SCANS[3]), "none"),
            Op::Query => (format!("query {}", SCANS[2]), "none"),
            Op::Echo => ("echo".to_string(), "none"),
            Op::Relation => ("relation".to_string(), "none"),
            Op::Gravity => ("gravity at the token grain".to_string(), "none"),
            Op::Contexts => ("contexts".to_string(), "none"),
            Op::Orbit => ("orbit tokens under the shape group".to_string(), "none"),
            Op::CpuScan => (format!("scan {} on the CPU backend", SCANS[0]), "registers"),
        }
    }

    /// Whether the library has a function that runs it through an input.
    fn takes_an_input(self) -> bool {
        !matches!(self, Op::Find | Op::IsMatch | Op::Set | Op::Rewrite | Op::Split | Op::Query | Op::CpuScan)
    }
}

/// What the operations read besides the input, made once.
struct Asks {
    scans: Vec<Pattern>,
    counted: Pattern,
    key: trex::Template,
    replacement: trex::Template,
    set: trex::PatternSet,
    query: trex::records::Query,
    range: Select,
}

/// How one call reads its input.
#[derive(Clone, Copy)]
enum Way<'i, 'b> {
    /// As the surfaces call the library over plain bytes.
    Today,
    /// By the library's own function for plain bytes.
    Plain,
    /// Through an input the caller holds.
    Held(&'i Input<'b>),
}

/// What one call made.
enum Made {
    Matches(Vec<trex::Match>),
    Rows(Vec<(Vec<u8>, u64)>),
    Window(trex::window::Window),
    Magnitude(Arc<trex::magnitude::MagnitudeField>),
    Observation(Arc<trex::observation::ObservationField>),
    Detection(trex::detect::Detection),
    Count(usize),
    /// How many things a reading holds and a sum over them.
    Marked(usize, u64),
    Several(Vec<Made>),
}

/// The milliseconds since `clock` was read.
fn ms_since(clock: Instant) -> f64 {
    clock.elapsed().as_secs_f64() * 1000.0
}

/// The middle of `values`, the mean of the two middle ones where they number
/// even.
fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n % 2 == 1 { values[n / 2] } else { f64::midpoint(values[n / 2 - 1], values[n / 2]) }
}

/// The matches of `pattern` in `bytes` with their registers resolved, and the
/// milliseconds resolving them took.
fn found(pattern: &Pattern, bytes: &[u8], way: Way<'_, '_>) -> (Vec<trex::Match>, f64) {
    let spans = match way {
        Way::Today => trex::scan_with_backend(pattern, bytes, trex::Backend::Auto).0,
        Way::Plain => trex::scan(pattern, bytes),
        Way::Held(input) => trex::scan_in(pattern, input),
    };
    let clock = Instant::now();
    let matches = trex::captures_with_lists(pattern, bytes, &spans);
    (matches, ms_since(clock))
}

/// The first rows of the table of the counted pattern's matches, and the
/// milliseconds counting them took.
fn counted(asks: &Asks, bytes: &[u8], way: Way<'_, '_>) -> (Vec<(Vec<u8>, u64)>, f64) {
    let (matches, _registers) = found(&asks.counted, bytes, way);
    let clock = Instant::now();
    let place = trex::ReportAt { path: "", line: 0, col: 0, offsets: None, longest_end: None, pattern: None, rule: None };
    let key = |_k: usize, m: &trex::Match| asks.key.render_report_bytes(m, bytes, &place);
    let mut table = trex::aggregate::Table::new(Vec::new());
    match way {
        Way::Today => {
            for (k, m) in matches.iter().enumerate() {
                table.add(key(k, m), m, bytes);
            }
        }
        Way::Plain => table.tally_in(bytes, &matches, key),
        Way::Held(input) => table.tally_in(input, &matches, key),
    }
    let rows = table.rows(trex::aggregate::Order::Count).into_iter().take(ROWS).map(|row| (row.key.to_vec(), row.count)).collect();
    (rows, ms_since(clock))
}

/// The lines `select` names of `bytes`.
fn window(select: Select, bytes: &[u8], way: Way<'_, '_>) -> trex::window::Window {
    let cut = match way {
        Way::Today => trex::window::window_of(bytes, select, &RecordUnit::Line),
        Way::Plain => trex::window::window_in(bytes, select, &RecordUnit::Line),
        Way::Held(input) => trex::window::window_in(input, select, &RecordUnit::Line),
    };
    match cut {
        Ok(window) => window,
        Err(why) => panic!("the lines were not cut: {why}"),
    }
}

/// The magnitude field of `bytes` under the default settings.
fn magnitude(bytes: &[u8], way: Way<'_, '_>) -> Arc<trex::magnitude::MagnitudeField> {
    let cfg = trex::magnitude::MagnitudeConfig::default();
    match way {
        Way::Today => {
            let tokens: Vec<trex::token::Token> = trex::lexer::lex(bytes).into_iter().filter(trex::token::Token::is_significant).collect();
            Arc::new(trex::magnitude::analyze_with(&tokens, bytes, &cfg))
        }
        Way::Plain => trex::magnitude::analyze_in(bytes, &cfg),
        Way::Held(input) => trex::magnitude::analyze_in(input, &cfg),
    }
}

/// The observation field of `bytes` under the default settings.
fn observation(bytes: &[u8], way: Way<'_, '_>) -> Arc<trex::observation::ObservationField> {
    let cfg = trex::observation::ObservationConfig::default();
    match way {
        Way::Today => Arc::new(trex::observation::analyze_with(bytes, &cfg)),
        Way::Plain => trex::observation::analyze_in(bytes, &cfg),
        Way::Held(input) => trex::observation::analyze_in(input, &cfg),
    }
}

/// What `bytes` are.
fn detection(bytes: &[u8], way: Way<'_, '_>) -> trex::detect::Detection {
    match way {
        Way::Today => trex::detect::detect(bytes),
        Way::Plain => trex::detect::detect_in(bytes),
        Way::Held(input) => trex::detect::detect_in(input),
    }
}

/// The echo field of `bytes` under the default settings: its frames, and a sum
/// over their spans and counts.
fn echo(bytes: &[u8], way: Way<'_, '_>) -> Made {
    let cfg = trex::echo::EchoConfig::default();
    let field = match way {
        Way::Today => Arc::new(trex::echo::analyze_with(&trex::lexer::lex(bytes), bytes, &cfg)),
        Way::Plain => trex::echo::analyze_in(bytes, &cfg),
        Way::Held(input) => trex::echo::analyze_in(input, &cfg),
    };
    let sum = field.frames.iter().fold(0u64, |sum, frame| {
        sum.wrapping_mul(31).wrapping_add(u64::from(frame.start) + (u64::from(frame.end) << 1) + u64::from(frame.count))
    });
    Made::Marked(field.frames.len(), sum)
}

/// The relation field of `bytes`: its edges and chords, and a sum over its
/// spans.
fn relation(bytes: &[u8], way: Way<'_, '_>) -> Made {
    let field = match way {
        Way::Today => Arc::new(trex::relation::analyze(&trex::lexer::lex(bytes), bytes)),
        Way::Plain => trex::relation::analyze_in(bytes),
        Way::Held(input) => trex::relation::analyze_in(input),
    };
    let sum = field.spans.iter().fold(0u64, |sum, &(start, end)| sum.wrapping_mul(31).wrapping_add(start as u64 + ((end as u64) << 1)));
    Made::Marked(field.edges.len() + field.chords.len(), sum)
}

/// The gravity readings of `bytes` at the token grain: their units, and a sum
/// over the bits of every strain and binding.
fn gravity(bytes: &[u8], way: Way<'_, '_>) -> Made {
    let grain = trex::ast::Grain::Token;
    let readings = match way {
        Way::Today => Arc::new(trex::gravity::Readings::read(grain, bytes, &trex::lexer::lex(bytes))),
        Way::Plain => trex::gravity::Readings::read_in(bytes, grain),
        Way::Held(input) => trex::gravity::Readings::read_in(input, grain),
    };
    let bits = |value: &Option<f32>| value.map_or(0, |value| u64::from(value.to_bits()));
    let sum = readings.strain.iter().chain(&readings.binding).fold(0u64, |sum, value| sum.wrapping_mul(31).wrapping_add(bits(value)));
    Made::Marked(readings.strain.len(), sum)
}

/// Every context of `bytes` under the default settings: the readings at the
/// tokens, and a sum over the live periods.
fn contexts(bytes: &[u8], way: Way<'_, '_>) -> Made {
    let cfg = trex::context::ContextConfig::default();
    let read = match way {
        Way::Today => trex::context::Contexts::read(&trex::lexer::lex(bytes), bytes, &cfg),
        Way::Plain => trex::context::Contexts::read_in(bytes, &cfg),
        Way::Held(input) => trex::context::Contexts::read_in(input, &cfg),
    };
    Made::Marked(read.field.at_token.len(), read.live_periods.iter().fold(0u64, |sum, lag| sum.wrapping_mul(31).wrapping_add(u64::from(*lag))))
}

/// The orbit tokens of `bytes` under the shape group, counted.
fn orbit(bytes: &[u8], way: Way<'_, '_>) -> Made {
    let group = trex::orbit::OrbitGroup::Shape;
    let tokens = match way {
        Way::Today => trex::orbit::tokenize(bytes, group),
        Way::Plain => trex::orbit::tokenize_in(bytes, group),
        Way::Held(input) => trex::orbit::tokenize_in(input, group),
    };
    Made::Count(tokens.len())
}

/// One call of `op` over `bytes` the `way` named, and the milliseconds the part
/// of it [`Op::named`] names took.
fn run(op: Op, way: Way<'_, '_>, asks: &Asks, bytes: &[u8]) -> (Made, f64) {
    match op {
        Op::Scan(k) => {
            let (matches, part) = found(&asks.scans[k], bytes, way);
            (Made::Matches(matches), part)
        }
        Op::Table => {
            let (rows, part) = counted(asks, bytes, way);
            (Made::Rows(rows), part)
        }
        Op::Lines => (Made::Window(window(asks.range, bytes, way)), 0.0),
        Op::Tail => (Made::Window(window(Select::Tail(10), bytes, way)), 0.0),
        Op::Magnitude => (Made::Magnitude(magnitude(bytes, way)), 0.0),
        Op::Observation => (Made::Observation(observation(bytes, way)), 0.0),
        Op::Detect => (Made::Detection(detection(bytes, way)), 0.0),
        Op::Script => {
            let mut made = Vec::with_capacity(SCRIPT.len());
            let mut part = 0.0;
            for step in SCRIPT {
                let (one, took) = run(step, way, asks, bytes);
                made.push(one);
                part += took;
            }
            (Made::Several(made), part)
        }
        Op::Find => (Made::Count(trex::find(&asks.scans[2], bytes).map_or(0, |span| span.end())), 0.0),
        Op::IsMatch => (Made::Count(usize::from(trex::is_match(&asks.scans[3], bytes))), 0.0),
        Op::Set => (Made::Count(asks.set.scan_matches(bytes, false).len()), 0.0),
        Op::Rewrite => (Made::Count(trex::rewrite(&asks.scans[0], &asks.replacement, bytes).len()), 0.0),
        Op::Split => (Made::Count(trex::split(&asks.scans[3], bytes).count()), 0.0),
        Op::Query => match asks.query.hits(bytes, &trex::ShapeSet::new(), false) {
            Ok(hits) => (Made::Count(hits.len()), 0.0),
            Err(why) => panic!("the query read no records: {why}"),
        },
        Op::Echo => (echo(bytes, way), 0.0),
        Op::Relation => (relation(bytes, way), 0.0),
        Op::Gravity => (gravity(bytes, way), 0.0),
        Op::Contexts => (contexts(bytes, way), 0.0),
        Op::Orbit => (orbit(bytes, way), 0.0),
        Op::CpuScan => {
            let cpu = trex::Engine { backend: trex::Backend::Cpu, dual_grain: false, chunk_size: None };
            let spans = trex::scan_engine(&asks.scans[0], bytes, &cpu).0;
            let clock = Instant::now();
            let matches = trex::captures_with_lists(&asks.scans[0], bytes, &spans);
            (Made::Matches(matches), ms_since(clock))
        }
    }
}

/// How many things `made` holds and a sum over them, which two ways that made
/// the same result share.
fn mark(made: &Made) -> (usize, u64) {
    let of = |n: usize| n as u64;
    match made {
        Made::Matches(matches) => {
            let sum = matches.iter().fold(0u64, |sum, m| {
                let registers = m.captures().iter().fold(0u64, |held, span| held.wrapping_add(of(span.start()) + of(span.end())));
                sum.wrapping_mul(31).wrapping_add(of(m.start)).wrapping_add(of(m.end) << 1).wrapping_add(registers)
            });
            (matches.len(), sum)
        }
        Made::Rows(rows) => {
            let sum = rows.iter().fold(0u64, |sum, (key, count)| {
                sum.wrapping_mul(31).wrapping_add(*count).wrapping_add(key.iter().map(|b| u64::from(*b)).sum::<u64>())
            });
            (rows.len(), sum)
        }
        Made::Window(window) => {
            let place = |at: Option<usize>| at.map_or(0, |at| of(at) + 1);
            (window.bytes.len(), place(window.byte_base) + 3 * place(window.line_base) + 7 * place(window.unit_base))
        }
        Made::Magnitude(field) => (field.n_tokens, of(field.frames.len()) + field.jumps.iter().map(|at| of(*at)).sum::<u64>()),
        Made::Observation(field) => (field.len, of(field.frames.len()) + field.contested.iter().map(|at| of(*at)).sum::<u64>()),
        Made::Detection(found) => (found.types.len() + found.regions.len(), of(found.len) + found.lines().iter().map(|line| of(line.len())).sum::<u64>()),
        Made::Count(n) => (*n, 0),
        Made::Marked(n, sum) => (*n, *sum),
        Made::Several(all) => all.iter().map(mark).fold((0, 0), |(n, sum), (m, part)| (n + m, sum.wrapping_mul(31).wrapping_add(part))),
    }
}

/// One call of an operation, the way [`with_way`] set up.
type Call<'c> = &'c mut dyn FnMut(Op) -> (Made, f64);

/// `read` handed the call of the way numbered `way` in [`WAYS`], with nothing
/// kept before its first call: no buffer noted for the plain way, a new input
/// for the held one, and a new lattice for the file at `file`, which holds
/// `bytes`.
fn with_way<R>(way: usize, file: &str, bytes: &[u8], asks: &Asks, read: impl FnOnce(Call<'_>) -> R) -> R {
    match way {
        0 | 1 => read(&mut |op| run(op, Way::Today, asks, bytes)),
        2 => {
            trex::lattice::plain::forget_all();
            let out = read(&mut |op| run(op, Way::Plain, asks, bytes));
            trex::lattice::plain::forget_all();
            out
        }
        3 => {
            let input = Input::new(bytes);
            read(&mut |op| run(op, Way::Held(&input), asks, bytes))
        }
        _ => {
            let lattice = Arc::new(trex::lattice::Lattice::new());
            read(&mut |op| {
                let mapped = match Input::from_file(file) {
                    Ok(mapped) => mapped,
                    Err(why) => panic!("cannot map {file}: {why}"),
                };
                let input = Input::with(mapped.bytes(), Arc::clone(&lattice));
                run(op, Way::Held(&input), asks, mapped.bytes())
            })
        }
    }
}

/// The rungs each of three calls of `op` took and the tokens it lexed, the
/// trace kept for these calls alone.
fn steps(op: Op, call_of: Call<'_>) -> String {
    let recording = trex::trace::Recording::start();
    let mut told = Vec::with_capacity(3);
    for call in 1..=3 {
        trex::trace::clear();
        black_box(call_of(op));
        let rungs: Vec<String> = trex::trace::take_recorded().iter().map(|rung| format!("{}: {}", rung.ladder, rung.rung)).collect();
        let (tokens, _lexing) = trex::trace::take_lexing();
        told.push(format!("call {call} lexed {tokens} tokens by {}", rungs.join(" / ")));
    }
    drop(recording);
    told.join("; ")
}

/// The median of five timings of `run`, in milliseconds.
fn alone(run: &mut dyn FnMut() -> usize) -> f64 {
    let mut ms = Vec::with_capacity(5);
    for _sample in 0..5 {
        let clock = Instant::now();
        black_box(run());
        ms.push(ms_since(clock));
    }
    median(&mut ms)
}

/// The median over the rounds of each call's milliseconds, a tab between two.
fn calls_row(ms: &mut [Vec<f64>]) -> String {
    ms.iter_mut().map(|call| format!("{:.3}", median(call))).collect::<Vec<_>>().join("\t")
}

/// `source` parsed as a pattern.
fn parsed(source: &str) -> Pattern {
    match trex::parse(source) {
        Ok(pattern) => pattern,
        Err(why) => panic!("{source:?} does not parse: {why:?}"),
    }
}

fn main() {
    let mut files = Vec::new();
    let mut rounds: usize = 7;
    let mut only: Vec<String> = Vec::new();
    let mut without: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--rounds" {
            let given = args.next().expect("--rounds takes a count");
            rounds = match given.parse() {
                Ok(count) => count,
                Err(why) => panic!("--rounds takes a count, not {given:?}: {why}"),
            };
        } else if arg == "--only" {
            only.push(args.next().expect("--only takes the start of an operation's name"));
        } else if arg == "--without" {
            without.push(args.next().expect("--without takes the start of an operation's name"));
        } else {
            files.push(arg);
        }
    }
    assert!(!files.is_empty(), "usage: what_a_held_input_saves_a_script <file>... [--rounds N] [--only NAME]... [--without NAME]...");
    let scans: Vec<Pattern> = SCANS.iter().map(|source| parsed(source)).collect();
    let counted = parsed(COUNTED);
    let key = match trex::Template::parse_report(KEY, &counted.capture_names()) {
        Ok(key) => key,
        Err(why) => panic!("{KEY:?} is no key at byte {}: {}", why.pos, why.msg),
    };
    let replacement = match trex::Template::parse("<${0}>", &scans[0].capture_names()) {
        Ok(template) => template,
        Err(why) => panic!("the replacement is no template at byte {}: {}", why.pos, why.msg),
    };
    let asks = Asks {
        set: trex::PatternSet::new(vec![scans[0].clone(), scans[1].clone()]),
        query: trex::records::Query {
            quantifier: trex::records::Quantifier::Any,
            positives: vec![scans[2].clone()],
            set: None,
            negatives: Vec::new(),
            unit: RecordUnit::Line,
        },
        range: match Select::parse_range(RANGE) {
            Ok(range) => range,
            Err(why) => panic!("{RANGE:?} is no range: {why}"),
        },
        scans,
        counted,
        key,
        replacement,
    };
    let cores = match std::thread::available_parallelism() {
        Ok(cores) => cores.get(),
        Err(why) => panic!("the cores were not counted: {why}"),
    };
    println!("trex {}; device present: {}; {cores} cores; {rounds} rounds; {CALLS} calls a way", trex::version(), trex::device_available());
    for file in &files {
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(why) => panic!("cannot read {file}: {why}"),
        };
        let units: Vec<u16> = String::from_utf8_lossy(&bytes).encode_utf16().collect();
        // One copy of the bytes for each timing of the decode, which takes its
        // bytes whole, so no copy is in the time.
        let mut read_before: Vec<Vec<u8>> = (0..5).map(|_copy| bytes.clone()).collect();
        println!(
            "alone\t{file}\t{}\tcopy {:.3}\tutf8 check {:.3}\tutf16 decode {:.3}\tkey {:.3}\tlex across the cores {:.3}\tserial lex {:.3}\tread the file {:.3}\tdecode what was read {:.3}\topen and map {:.3}",
            bytes.len(),
            alone(&mut || black_box(bytes.to_vec()).len()),
            alone(&mut || usize::from(std::str::from_utf8(&bytes).is_ok())),
            alone(&mut || black_box(String::from_utf16_lossy(&units)).len()),
            alone(&mut || usize::from(trex::lattice::ContentKey::of(&bytes) == trex::lattice::ContentKey::of(&[]))),
            alone(&mut || trex::lattice::whole_lex(&bytes).len()),
            alone(&mut || trex::lexer::lex(&bytes).len()),
            alone(&mut || match std::fs::read(file) {
                Ok(read) => read.len(),
                Err(why) => panic!("cannot read {file}: {why}"),
            }),
            alone(&mut || trex::encoding::decode(read_before.pop().expect("a copy for each timing")).len()),
            alone(&mut || match Input::from_file(file) {
                Ok(mapped) => mapped.bytes().len(),
                Err(why) => panic!("cannot map {file}: {why}"),
            }),
        );
        for op in OPS {
            let (name, part_name) = op.named();
            let asked = only.is_empty() || only.iter().any(|start| name.starts_with(start.as_str()));
            if !asked || without.iter().any(|start| name.starts_with(start.as_str())) {
                continue;
            }
            let ways = if op.takes_an_input() { WAYS.len() } else { 2 };
            let want = mark(&run(op, Way::Today, &asks, &bytes).0);
            let other: Vec<&str> =
                (2..ways).filter(|way| with_way(*way, file, &bytes, &asks, |call_of| mark(&call_of(op).0)) != want).map(|way| WAYS[way]).collect();
            // A void operation still runs its rounds, for the lines that say which
            // calls differ, and gives no row.
            let void = !other.is_empty();
            if void {
                println!("void\t{file}\t{name}\t{} made another result than today's call", other.join(", "));
            }
            let mut ms: Vec<Vec<Vec<f64>>> = vec![vec![Vec::new(); CALLS]; ways];
            let mut parts: Vec<Vec<Vec<f64>>> = vec![vec![Vec::new(); CALLS]; ways];
            // In how many rounds each call of each way made another result than
            // today's call before the rounds.
            let mut differing: Vec<Vec<usize>> = vec![vec![0; CALLS]; ways];
            for round in 0..rounds {
                for turn in 0..ways {
                    let way = (turn + round) % ways;
                    let timed: Vec<(f64, f64, bool)> = with_way(way, file, &bytes, &asks, |call_of| {
                        (0..CALLS)
                            .map(|_call| {
                                let clock = Instant::now();
                                let (made, part) = call_of(op);
                                let took = ms_since(clock);
                                let same = mark(&made) == want;
                                drop(black_box(made));
                                (took, part, same)
                            })
                            .collect()
                    });
                    for (call, (took, part, same)) in timed.into_iter().enumerate() {
                        ms[way][call].push(took);
                        parts[way][call].push(part);
                        differing[way][call] += usize::from(!same);
                    }
                }
            }
            for (way, calls) in differing.iter().enumerate() {
                for (call, count) in calls.iter().enumerate() {
                    if *count > 0 {
                        println!(
                            "differs\t{file}\t{name}\t{}\tcall {} made another result than today's call in {count} of {rounds} rounds",
                            WAYS[way],
                            call + 1
                        );
                    }
                }
            }
            if void {
                continue;
            }
            for way in 0..ways {
                // Each call's milliseconds round by round, before the medians
                // sort them.
                for (call, held) in ms[way].iter().enumerate() {
                    let each: Vec<String> = held.iter().map(|took| format!("{took:.4}")).collect();
                    println!("rounds\t{file}\t{name}\t{}\t{}\t{}", WAYS[way], call + 1, each.join("\t"));
                }
                println!(
                    "row\t{file}\t{}\t{name}\t{}\t{}\t{part_name}\t{}\t{} made",
                    bytes.len(),
                    WAYS[way],
                    calls_row(&mut ms[way]),
                    calls_row(&mut parts[way]),
                    want.0
                );
            }
            for way in [0, 2, 3, 4] {
                if way < ways {
                    println!("steps\t{file}\t{name}\t{}\t{}", WAYS[way], with_way(way, file, &bytes, &asks, |call_of| steps(op, call_of)));
                }
            }
        }
    }
}
