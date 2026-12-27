//! The `trex` command-line entry point.
//!
//! `trex scan PATTERN (FILE | --text STRING)` tokenizes the input,
//! compiles the pattern, runs the engine, and prints each match
//! span with its captured registers. `--json` emits machine
//! output; `--require-match` makes a no-match run exit non-zero.

use std::process::ExitCode;
use std::sync::Arc;

pub(crate) use trex::report::{ValueView, json_escape, match_json as json_match_full};

thread_local! {
    /// Whether the command on this thread reads a compressed file as its own bytes, as
    /// `--no-open` has it.
    static AS_STORED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Read the input file at `path`, which can go on after a file to what the file has
/// inside ([`trex::files::input_at`]), in any UTF encoding (see
/// [`trex::encoding::decode`]): a BOM selects UTF-32 LE/BE, UTF-16 LE/BE, or UTF-8;
/// BOM-less UTF-16 is detected only on strict, unambiguous evidence; everything else -
/// valid UTF-8, ASCII, binary - passes through unchanged. A compressed file is the text
/// inside it, unless the command has `--no-open`.
///
/// # Errors
///
/// What is wrong, with the path in it.
fn read_input<P: AsRef<std::path::Path>>(path: P) -> Result<Vec<u8>, String> {
    read_undecoded(path.as_ref()).map(trex::encoding::decode)
}

/// [`read_input`] for the bytes before they are decoded.
fn read_undecoded(path: &std::path::Path) -> Result<Vec<u8>, String> {
    use trex::files::{Contents, input_at, read_source};
    let source = input_at(path, if AS_STORED.get() { Contents::Stored } else { Contents::Text })?;
    read_source(&source).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// Run `run`, a command that reads its files through [`read_input`], with `args`.
/// `--no-open` is a switch of every such command.
fn run_opening(run: Run, args: &[String]) -> ExitCode {
    let (switches, paths) = args.split_at(args.iter().position(|arg| arg == "--").unwrap_or(args.len()));
    let rest: Vec<String> = switches.iter().filter(|arg| *arg != "--no-open").chain(paths).cloned().collect();
    AS_STORED.set(rest.len() < args.len());
    let status = run(&rest);
    AS_STORED.set(false);
    status
}

/// Whether `arg` reads as a flag: a dash with something after it. A lone `-`
/// names the standard input.
pub(crate) fn is_flag(arg: &str) -> bool {
    arg.len() > 1 && arg.starts_with('-')
}

/// Refuse `flag`, which `command` does not take, naming where its flags are
/// listed and how a path that begins with a dash is given.
pub(crate) fn unknown_flag(command: &str, flag: &str) -> ExitCode {
    out::say!("trex {command}: unknown flag {flag}");
    out::say!("run `trex {command} --help` for its flags; a path that begins with a dash goes after --");
    ExitCode::FAILURE
}

/// Refuse `given`, a file or the flag of a text, for `command`, which reads
/// one input and has one.
fn second_input(command: &str, given: &str) -> ExitCode {
    out::say!("trex {command}: reads one input, and {given} is a second one");
    ExitCode::FAILURE
}

/// The file at `path` as the one input of `command`, which `has_one` where it
/// was given an input before.
///
/// # Errors
///
/// The exit status of a command that has an input, and of one whose file
/// cannot be read, with the reason printed.
fn one_input(command: &str, has_one: bool, path: &str) -> Result<Vec<u8>, ExitCode> {
    if has_one {
        return Err(second_input(command, path));
    }
    read_input(path).map_err(|why| {
        out::say!("trex: {why}");
        ExitCode::FAILURE
    })
}

/// The bytes of `--text STRING` for `command`, which `has_one` where it was
/// given a text before. `given` is the argument after the flag.
///
/// # Errors
///
/// The exit status of a command that has a text, and of one where nothing
/// follows the flag, with the reason printed.
pub(crate) fn text_arg(command: &str, given: Option<&String>, has_one: bool) -> Result<Vec<u8>, ExitCode> {
    match given {
        None => out::say!("trex: --text needs a value"),
        Some(_) if has_one => out::say!("trex {command}: --text is given twice, and only one text is read"),
        Some(text) => return Ok(text.clone().into_bytes()),
    }
    Err(ExitCode::FAILURE)
}

/// Refuse a text and a path together for `command`, which reads one or the
/// other.
pub(crate) fn text_and_path(command: &str) -> ExitCode {
    out::say!("trex {command}: --text and a path cannot both be given");
    ExitCode::FAILURE
}

/// Whether the arguments open with `-h` or `--help`: the check a command
/// makes before it reads the positional arguments it needs first.
pub(crate) fn opens_with_help(args: &[String]) -> bool {
    matches!(args.first().map(String::as_str), Some("-h" | "--help"))
}

mod cli_by_line;
mod cli_files;
mod cli_follow;
mod cli_detect;
mod cli_grep;
mod cli_lenses;
mod cli_lines;
mod cli_resident;
mod cli_rules;
mod cli_tokens;
mod cli_window;
mod out;

use out::{line_to, outln};

/// About how many nanoseconds a line of a listing takes to write, which only says
/// how the lines are shared.
const LINE_NS: usize = 500;

/// The most characters of the token with the largest magnitude that its report
/// shows: a program can have a token of twenty thousand.
const PEAK_SHOWN: usize = 60;

/// Where Flynnel's notes go: nowhere, since the console carries only what a
/// command prints and TREX keeps no log to write them to.
fn flynnel_note(_note: &str) {}

/// How many rounds an idle worker of a one-command run's pool spins, after
/// Flynnel's first 32, before it parks.
const ONE_RUN_SPIN_ROUNDS: u32 = 8;

fn main() -> ExitCode {
    let code = run();
    // The output the main thread still buffers is written here: whether a thread's own
    // values are dropped as the process ends is the platform's to decide.
    out::flush();
    // Every status trex gives fits a byte, and one that does ends the process
    // through std::process::exit, which flushes the standard output and calls
    // ExitProcess. A return from main goes through the C runtime's exit()
    // instead, which maps kernel.appcore.dll and msvcrt.dll to ask how a
    // packaged app ends. Nothing in trex is left to that exit(): a trex run
    // registers no C atexit handler, nothing uses the C stdio streams, and
    // what run() owned is dropped by now. Thread-local values are dropped by
    // ExitProcess on either path.
    #[cfg(windows)]
    if let Some(status) = (0..=u8::MAX).find(|&status| ExitCode::from(status) == code) {
        std::process::exit(i32::from(status));
    }
    code
}

/// Run the command the arguments name, with Flynnel's notes going nowhere
/// and a closed standard output ending the process quietly.
fn run() -> ExitCode {
    // The sink is installed before any command runs, so it receives the
    // notes of the first parallel run, a calibration Flynnel measured among
    // them.
    trex::notice::set_sink(Some(flynnel_note));
    // The library's own messages, a device call that failed among them, are
    // said after the lines the command has printed.
    trex::message::set_sink(out::say_text).expect("the library's message sink is set here alone, once a process");
    // println! panics when the output cannot be written. A reader closing the
    // pipe early (`trex ... | head`) is normal use, so that run exits 0
    // quietly; any other failure, a full disk or a handle that takes no
    // writes, leaves the output cut short, so that run exits 1 with the
    // reason. One hook here covers every command.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied());
        if let Some(why) = message.and_then(|m| m.strip_prefix("failed printing to stdout: ")) {
            out::unwritten_as_printed(why);
        }
        out::flush_after_panic();
        default_hook(info);
    }));

    let mut args: Vec<String> = Vec::new();
    for arg in std::env::args_os().skip(1) {
        match arg.into_string() {
            Ok(arg) => args.push(arg),
            Err(arg) => return not_run(&args, &format!("the argument {arg:?} is not valid Unicode")),
        }
    }
    let given = args.len();
    if let Err(why) = take_clock_args(&mut args) {
        return not_run(&args, &why);
    }
    // The version and the help need no setting, and show under any environment.
    let reads_settings = !matches!(args.first().map(String::as_str), None | Some("--version" | "-V" | "--help" | "-h"));
    if reads_settings && let Err(why) = trex::environment::check() {
        return not_run(&args, &why);
    }
    // The clock flags set how every scan in this process reads a timestamp, which a
    // resident's asks share, so a run that gives them runs alone.
    if args.len() == given
        && let Some(code) = cli_resident::through_a_resident(&args)
    {
        return code;
    }
    // This process runs one command, so its pool's idle workers park after a
    // short window rather than Flynnel's fixed one. The resident turns on its
    // own adaptive window, and FLYNNEL_SPIN_WINDOW_ROUNDS, where the caller
    // gives it, sets the window instead.
    if args.first().map(String::as_str) != Some("resident") && std::env::var_os("FLYNNEL_SPIN_WINDOW_ROUNDS").is_none() {
        flynnel::set_spin_window(ONE_RUN_SPIN_ROUNDS);
    }
    run_command(&args)
}

/// What runs a command, given the words after its name.
type Run = fn(&[String]) -> ExitCode;

/// Every command and what runs it. Any other first word is a pattern that
/// [`cli_grep::run_one_search`] searches for.
const COMMANDS: &[(&str, Run)] = &[
    ("scan", cli_files::run_scan),
    ("grep", cli_grep::run_grep),
    ("resident", cli_resident::run_resident),
    ("head", |args| cli_lines::run_listing(cli_lines::Listing::Head, args)),
    ("tail", |args| cli_lines::run_listing(cli_lines::Listing::Tail, args)),
    ("lines", |args| cli_lines::run_listing(cli_lines::Listing::Lines, args)),
    ("rewrite", cli_files::run_rewrite),
    ("redact", cli_files::run_redact),
    ("templates", cli_files::run_templates),
    ("infer", cli_files::run_infer),
    ("count-by", |args| cli_files::run_aggregate(cli_files::Aggregate::CountBy, args)),
    ("top", |args| cli_files::run_aggregate(cli_files::Aggregate::Top, args)),
    ("uniq", |args| cli_files::run_aggregate(cli_files::Aggregate::Uniq, args)),
    ("index", cli_files::run_index),
    ("detect", cli_detect::run_detect),
    ("tokens", cli_tokens::run_tokens),
    ("lenses", cli_lenses::run_lenses),
    ("escape", cli_tokens::run_escape),
    ("lib", run_lib),
    ("grammar", run_grammar),
    ("bpe", run_bpe),
    ("prefilter", run_prefilter),
    ("spectral", |args| run_opening(run_spectral, args)),
    ("shape", |args| run_opening(run_shape, args)),
    ("magnitude", |args| run_opening(run_magnitude, args)),
    ("stress", |args| run_opening(run_stress, args)),
    ("echo", |args| run_opening(run_echo, args)),
    ("relation", |args| run_opening(run_relation, args)),
    ("memory", |args| run_opening(run_memory, args)),
    ("redundancy", |args| run_opening(run_redundancy, args)),
    ("flow", |args| run_opening(run_flow, args)),
    ("clock", |args| run_opening(run_clock, args)),
    ("observe", |args| run_opening(run_observe, args)),
    ("gravity", |args| run_opening(run_gravity, args)),
    ("context", |args| run_opening(run_context, args)),
    ("units", |args| run_opening(run_units, args)),
    ("seam", |args| run_opening(run_seam, args)),
    ("orbit", |args| run_opening(run_orbit, args)),
    ("siblings", |args| run_opening(run_siblings, args)),
    ("compress", |args| run_opening(run_compress, args)),
];

/// What runs the command called `name`, `None` where no command has the name.
fn command_named(name: &str) -> Option<Run> {
    COMMANDS.iter().find(|(command, _run)| *command == name).map(|&(_command, run)| run)
}

/// Run the command `args` name, the words after `trex`: what `main` runs, and what a
/// resident runs for an asker with its output pointed at the asker.
pub(crate) fn run_command(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            outln!("trex {}", trex::version());
            ExitCode::SUCCESS
        }
        Some("--help" | "-h") | None => {
            print_usage();
            ExitCode::SUCCESS
        }
        Some(word) => match command_named(word) {
            Some(run) => run(&args[1..]),
            None => cli_grep::run_one_search(args),
        },
    }
}

/// Say `why` the command `args` name did not run, and give the status an error
/// of that command ends with: 2 for `trex grep` and for a search that names no
/// command, as GNU grep has it, and 1 for every other command.
fn not_run(args: &[String], why: &str) -> ExitCode {
    out::say!("trex: {why}");
    match args.first() {
        Some(word) if word == "grep" || command_named(word).is_none() => ExitCode::from(2),
        _ => ExitCode::FAILURE,
    }
}

/// Take `--now VALUE`, `--tz VALUE` and `--date-order VALUE` out of the
/// arguments, wherever they are, and set how every scan in this process
/// reads a timestamp. `--now` is a timestamp with a date in any form the
/// lexer recognizes or seconds since the epoch; `--tz` is the offset given to
/// a timestamp written with no zone; `--date-order` says which of the two
/// leading fields of an all-numeric slash date is the day where both
/// readings are valid dates.
fn take_clock_args(args: &mut Vec<String>) -> Result<(), String> {
    let mut i = 0;
    while i < args.len() {
        // What follows `--` is a path or a value, whatever it spells.
        if args[i] == "--" {
            break;
        }
        if !matches!(args[i].as_str(), "--now" | "--tz" | "--date-order") {
            i += 1;
            continue;
        }
        let flag = args.remove(i);
        if i >= args.len() {
            return Err(format!("{flag} needs a value"));
        }
        let value = args.remove(i);
        match flag.as_str() {
            "--now" => {
                let secs = trex::typed::parse_now_arg(&value).ok_or_else(|| {
                    format!("--now {value:?} is neither a timestamp with a date nor seconds since the epoch")
                })?;
                trex::set_now(Some(secs));
            }
            "--tz" => {
                let offset = trex::typed::parse_tz_arg(&value).ok_or_else(|| {
                    format!("--tz {value:?} is not a zone offset (+02:00, -0530, Z)")
                })?;
                trex::set_tz_offset(offset);
            }
            _ => {
                let day_first = trex::typed::parse_date_order_arg(&value).ok_or_else(|| {
                    format!("--date-order {value:?} is neither dmy nor mdy")
                })?;
                trex::set_date_order_day_first(day_first);
            }
        }
    }
    Ok(())
}

/// The value of the flag at `args[i - 1]`, which is `args[i]`, read as a `T`.
///
/// A value missing or unreadable is an error naming the flag and what it was
/// given. One that fell back to a default would run a different command from
/// the one typed and say nothing: `--limit 1O` would scan with no limit.
fn flag_value<T>(args: &[String], i: usize, flag: &str) -> Result<T, String>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    let Some(v) = args.get(i) else {
        return Err(format!("{flag} needs a value"));
    };
    v.parse().map_err(|e| format!("{flag} {v:?} is not a value it takes: {e}"))
}

/// [`flag_value`], or the command named `$command` failing with its message.
macro_rules! flag_value_or_fail {
    ($command:expr, $args:expr, $i:expr, $flag:expr) => {
        match flag_value($args, $i, $flag) {
            Ok(v) => v,
            Err(e) => {
                out::say!("trex {}: {e}", $command);
                return ExitCode::FAILURE;
            }
        }
    };
}

/// Reads the declaration at `args[$i]`, `--lib` or one of the inline flags a
/// scan takes, into `$decls` and moves on to the next argument; the command
/// fails on a refused one, and any other argument falls through.
macro_rules! take_declaration_or_fail {
    ($args:expr, $i:ident, $decls:ident) => {
        let read = match $args[$i].as_str() {
            "--lib" => {
                $i += 1;
                Some(match $args.get($i) {
                    Some(path) => cli_files::declare_file(&mut $decls, path).map_err(|e| e.to_string()),
                    None => Err("--lib needs a pattern file, or a directory of .trex files".to_string()),
                })
            }
            flag @ ("--shape" | "--shape-after" | "--kind" | "--let" | "--declare") => {
                $i += 1;
                Some(cli_files::declare_flag(&mut $decls, flag, $args.get($i)))
            }
            _ => None,
        };
        match read {
            Some(Ok(())) => {
                $i += 1;
                continue;
            }
            Some(Err(e)) => {
                out::say!("trex: {e}");
                return ExitCode::FAILURE;
            }
            None => {}
        }
    };
}

/// The flags naming the units a command reads at the supertoken grain, as
/// given: `--layer`, `--sentence-marks`, `--line-ends`, `--clause-marks` and
/// `--partition`.
#[derive(Default)]
pub(crate) struct LayerFlags {
    layer: Option<String>,
    sentence_marks: Option<String>,
    line_ends: Option<String>,
    clause_marks: Option<String>,
    partition: Option<String>,
}

impl LayerFlags {
    /// Reads the layer flag at `args[*i]` and the value after it, `i` left at
    /// the value; `None` where `args[*i]` is no layer flag.
    pub(crate) fn take(&mut self, args: &[String], i: &mut usize) -> Option<Result<(), String>> {
        let flag = args[*i].as_str();
        let given = match flag {
            "--layer" => &mut self.layer,
            "--sentence-marks" => &mut self.sentence_marks,
            "--line-ends" => &mut self.line_ends,
            "--clause-marks" => &mut self.clause_marks,
            "--partition" => &mut self.partition,
            _ => return None,
        };
        *i += 1;
        Some(match args.get(*i) {
            Some(value) => {
                *given = Some(value.clone());
                Ok(())
            }
            None => Err(format!("{flag} needs a value")),
        })
    }

    /// Whether any layer flag was given.
    pub(crate) fn given(&self) -> bool {
        self.layer.is_some() || self.sentence_marks.is_some() || self.line_ends.is_some() || self.clause_marks.is_some() || self.partition.is_some()
    }

    /// Whether `--partition` was given.
    pub(crate) fn partitioned(&self) -> bool {
        self.partition.is_some()
    }

    /// Whether `--layer` names the layer `name`.
    pub(crate) fn names_layer(&self, name: &str) -> bool {
        self.layer.as_deref() == Some(name)
    }

    /// The layer the flags name, read at `grain` over `input`: at the
    /// supertoken grain with no flag given, the layer
    /// [`trex::supertoken::UnitLayer::by_what_is_read_over`] reads `input` at
    /// over its default lex, kept for the command's own lex of `input`; a
    /// text layer by the rules named, the records of the cut detection reads
    /// `input` through, or the spans the partition file holds, a unit a
    /// line, its start and its end in bytes, apart by a space, a tab or a
    /// comma, with blank lines and lines starting `#` passed over; and the
    /// role cut at every other grain.
    ///
    /// # Errors
    ///
    /// A flag given at a grain other than the supertoken grain, a name that
    /// is no layer's or rule's, a rule given for a layer that reads no unit
    /// by it, the record layer for an input a lens decodes, a partition beside a
    /// layer other than `partition`, a rule beside a partition, and a
    /// partition file that cannot be read, holds a line that is no two byte
    /// offsets, or spans out of order or past the input.
    pub(crate) fn layer(&self, grain: trex::ast::Grain, input: &[u8]) -> Result<trex::supertoken::UnitLayer, String> {
        let rules = self.sentence_marks.is_some() || self.line_ends.is_some() || self.clause_marks.is_some();
        if self.given() && grain != trex::ast::Grain::Super {
            return Err("--layer, --partition and the layers' rules read the supertoken grain: give --grain super".to_string());
        }
        if grain != trex::ast::Grain::Super {
            return Ok(trex::supertoken::UnitLayer::Role);
        }
        if !self.given() {
            let toks = lex_declared(input, &trex::Declarations::new(), false);
            let layer = trex::supertoken::UnitLayer::by_what_is_read_over(input, &toks);
            keep_default_lex(input, toks);
            return layer;
        }
        let Some(path) = &self.partition else {
            return trex::supertoken::UnitLayer::named_over(
                self.layer.as_deref(),
                self.sentence_marks.as_deref(),
                self.line_ends.as_deref(),
                self.clause_marks.as_deref(),
                input,
            );
        };
        if self.layer.as_deref().is_some_and(|name| name != "partition") {
            return Err("--partition gives the caller's own units: give --layer partition or no --layer".to_string());
        }
        if rules {
            return Err("a partition's units are the caller's own: the layers' rules read none of them".to_string());
        }
        trex::supertoken::UnitLayer::partition(partition_spans(path)?, input.len())
    }

    /// The layer the flags name over `input` and the layer `below` names, as
    /// [`trex::supertoken::UnitLayer::named_with_below`] reads the two: each
    /// by the rules named that it reads its units by, the layer the spans
    /// the partition file holds where one is given.
    ///
    /// # Errors
    ///
    /// As `named_with_below`, and a partition file that cannot be read or
    /// holds a line that is no two byte offsets.
    pub(crate) fn with_below(
        &self,
        below: Option<&str>,
        input: &[u8],
    ) -> Result<(trex::supertoken::UnitLayer, Option<trex::supertoken::UnitLayer>), String> {
        let spans = match &self.partition {
            Some(path) => Some(partition_spans(path)?),
            None => None,
        };
        trex::supertoken::UnitLayer::named_with_below(
            self.layer.as_deref(),
            below,
            self.sentence_marks.as_deref(),
            self.line_ends.as_deref(),
            self.clause_marks.as_deref(),
            spans,
            input,
        )
    }
}

/// The spans the partition file at `path` holds, a unit a line, its start
/// and its end in bytes, apart by a space, a tab or a comma, with blank lines
/// and lines starting `#` passed over.
///
/// # Errors
///
/// A file that cannot be read, and a line that is no two byte offsets.
fn partition_spans(path: &str) -> Result<Vec<(usize, usize)>, String> {
    let text = trex::encoding::read_text(path).map_err(|e| format!("cannot read the partition {path}: {e}"))?;
    let mut spans = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let ends: Vec<&str> = line.split(|c: char| c == ',' || c.is_whitespace()).filter(|end| !end.is_empty()).collect();
        let [start, end] = ends[..] else {
            return Err(format!("{path}, line {}: a unit is its start and its end in bytes, not {line:?}", n + 1));
        };
        let offset = |end: &str| end.parse::<usize>().map_err(|e| format!("{path}, line {}: {end:?} is no byte offset: {e}", n + 1));
        spans.push((offset(start)?, offset(end)?));
    }
    Ok(spans)
}

/// What a command's first line says after the grain of the layer `layer`:
/// nothing for the role cut, the layer's name for another.
fn layer_said(layer: &trex::supertoken::UnitLayer) -> String {
    match layer {
        trex::supertoken::UnitLayer::Role => String::new(),
        other => format!(", {} layer", other.name()),
    }
}

/// Reads the layer flag at `args[$i]` and its value into `$layers` and moves
/// on to the next argument; the command named `$command` fails on a flag
/// with no value, and any other argument falls through.
macro_rules! take_layer_or_fail {
    ($command:expr, $args:expr, $i:ident, $layers:ident) => {
        match $layers.take($args, &mut $i) {
            Some(Ok(())) => {
                $i += 1;
                continue;
            }
            Some(Err(e)) => {
                out::say!("trex {}: {e}", $command);
                return ExitCode::FAILURE;
            }
            None => {}
        }
    };
}

/// [`LayerFlags::layer`], or the command named `$command` failing with its
/// message.
macro_rules! layer_or_fail {
    ($command:expr, $layers:expr, $grain:expr, $input:expr) => {
        match $layers.layer($grain, $input) {
            Ok(layer) => layer,
            Err(e) => {
                out::say!("trex {}: {e}", $command);
                return ExitCode::FAILURE;
            }
        }
    };
}

thread_local! {
    /// The default lex the no-layer default read an input over, by the
    /// input's address and length, for the command's own lex of that input.
    static DEFAULT_LEX: std::cell::RefCell<Option<(usize, usize, Vec<trex::token::Token>)>> = const { std::cell::RefCell::new(None) };
}

/// Keeps `toks`, the default lex of `input`, for [`lex_declared`].
fn keep_default_lex(input: &[u8], toks: Vec<trex::token::Token>) {
    DEFAULT_LEX.with(|kept| *kept.borrow_mut() = Some((input.as_ptr() as usize, input.len(), toks)));
}

/// The default lex kept for `input`, taken; `None` where the one kept is
/// another input's, which stays kept, or none is.
fn kept_default_lex(input: &[u8]) -> Option<Vec<trex::token::Token>> {
    DEFAULT_LEX.with(|kept| {
        let mut kept = kept.borrow_mut();
        match kept.take() {
            Some((at, len, toks)) if at == input.as_ptr() as usize && len == input.len() => Some(toks),
            other => {
                *kept = other;
                None
            }
        }
    })
}

/// The tokens of `input` as the declarations `decls` lex them: every token,
/// or only the significant ones, which leaves out whitespace. With no
/// declaration, the default lex the no-layer default kept for `input` where
/// it kept one.
fn lex_declared(input: &[u8], decls: &trex::Declarations, significant: bool) -> Vec<trex::token::Token> {
    let shapes = decls.set();
    let toks = if !shapes.is_empty() {
        trex::lexer::lex_with_shapes(input, &trex::lexer::blob_runs(input), shapes, 0)
    } else if let Some(kept) = kept_default_lex(input) {
        kept
    } else if input.len() < ACROSS_FROM {
        trex::lexer::lex(input)
    } else {
        trex::lattice::whole_lex(input)
    };
    if significant { toks.into_iter().filter(|t| t.is_significant()).collect() } else { toks }
}

/// The numbers of the file at `path`, its own bytes, or of `input` where the
/// input is not a file, read through the lens `src` names, or through the one the
/// numbers reading takes where no lens is named; `None` where neither names
/// one.
fn numbers_through_lens(
    command: &str,
    path: Option<&str>,
    input: &[u8],
    src: Option<&str>,
    decls: &trex::Declarations,
    tiles: bool,
) -> Result<Option<trex::numbers::LensNumbers>, ExitCode> {
    let Some(src) = src.or(trex::numbers::NUMBERS_LENS) else {
        return Ok(None);
    };
    let expr = match trex::lens::parse_with(src, decls.set()) {
        Ok(expr) => expr,
        Err(e) => {
            out::say!("trex {command}: {e}");
            return Err(ExitCode::FAILURE);
        }
    };
    let stored = |path: &str| -> Result<(trex::spill::Bytes, Vec<trex::detect::Field>), String> {
        use trex::files::{Contents, Source, input_at, read_bytes};
        let source = input_at(std::path::Path::new(path), Contents::Stored)?;
        let bytes = read_bytes(&source).map_err(|e| format!("cannot read {path}: {e}"))?;
        let fields = match source {
            Source::Member { fields, .. } => fields,
            Source::File(_) | Source::Stdin => Vec::new(),
        };
        Ok((bytes, fields))
    };
    let (bytes, fields) = match path.map(stored) {
        Some(Ok(read)) => read,
        Some(Err(why)) => {
            eprintln!("trex: {why}");
            return Err(ExitCode::FAILURE);
        }
        None => (input.to_vec().into(), Vec::new()),
    };
    match trex::numbers::of_lens(&bytes, &expr, decls.set(), &fields, tiles) {
        Ok(read) => Ok(Some(read)),
        Err(e) => {
            out::say!("trex {command}: --lens {src}: {e}");
            Err(ExitCode::FAILURE)
        }
    }
}

/// From this many bytes a command reads its lex and the magnitude, stress and
/// flow fields across the cores. A command's process starts the pool of workers
/// at its first dispatch, which takes a few milliseconds whatever the input. Timed
/// from outside with a binary on the serial path taking turns, those commands read
/// across the cores took 1.13 to 1.29 of its time at 64 and 256 KB, 0.87 to 1.12 at
/// 1 MB, 0.53 to 0.79 at 4 MB, and 0.33 to 0.63 at 16 MB.
const ACROSS_FROM: usize = 1 << 20;

/// From this many bytes a command reads the shape, observation and seam fields
/// across the cores: they read more of each token or byte, so the pool's start is
/// a smaller share of their time at a smaller size. Timed as [`ACROSS_FROM`] says,
/// they took 1.13 to 1.25 of the serial path's time at 32 and 64 KB, 0.66 to 0.91
/// at 256 KB, and 0.31 to 0.72 at 1 MB.
const HEAVY_FIELD_ACROSS_FROM: usize = 1 << 18;

/// [`flag_value`] read as a finite `f32` cut, or the command failing: a cut
/// of `NaN` would pass no point and an infinite one every point or none.
macro_rules! cut_value_or_fail {
    ($command:expr, $args:expr, $i:expr, $flag:expr) => {{
        let v: f32 = flag_value_or_fail!($command, $args, $i, $flag);
        if !v.is_finite() {
            out::say!("trex {}: {} takes a finite number, not {v}", $command, $flag);
            return ExitCode::FAILURE;
        }
        v
    }};
}

/// Print what `trex COMMAND --help` shows for an axis command: its usage,
/// what it reads, and each flag with the default a setting takes, then the
/// declarations a command that reads tokens takes.
fn print_axis_help(command: &str) {
    let text = match command {
        "magnitude" => "\
usage: trex magnitude (FILE | --text STRING) [--field] [--jumps] [--outliers] [--energy] [--top K]
                      [--numbers [--lens EXPR]] [--jump-threshold K] [--outlier-sigma S]
                      [--grain byte|token|super] [--limit N] [DECLARATIONS]
  each token's order of magnitude, its change from the token before, and its local energy: the
  power of ten of a number and of a value with a unit (a duration in ms, a size in bytes), and
  log2 of the length of any other token
  --field                every token's reading
  --jumps                the scale discontinuities: a change of at least K orders of magnitude from
                         the token before, K being --jump-threshold (3 by default)
  --outliers             the tokens at least S standard deviations from the mean magnitude, S being
                         --outlier-sigma (2.5 by default)
  --energy               the heaviest points by local energy, the sum of squared magnitudes over
                         the 16 tokens before; --top K of them (3 by default)
  --numbers              what the numbers share below their values: the finest place a digit is
                         written at, the step every value is a whole multiple of, and how often
                         each digit leads one, against the leading-digit law
  --lens EXPR            with --numbers, the lens the numbers are read through in place of the
                         default lex, such as detect, samples or rows: the values its cut's units
                         carry, of the file's own bytes; at super, each supertoken of its reading
                         with the numbers of its tile
  --grain G              token (the default), byte, or super: at super, each supertoken's tokens,
                         mean and peak magnitude and energy, and its numbers read with --numbers,
                         read over its tile, the supertoken and the bytes back to the one before
                         it; about 24 spread evenly, or the first N with --limit N
",
        "stress" => "\
usage: trex stress (FILE | --text STRING) [--field] [--peaks] [--fractures] [--peak-min-depth D]
                   [--fracture-min-depth D] [--indentation] [--unpaired] [--grain byte|token|super]
                   [--limit N] [DECLARATIONS]
  each token's bracket depth, the strain of the brackets held open around it, and their load
  --field                every token's reading
  --peaks                the stress peaks: local maxima of depth at least --peak-min-depth deep
                         (2 by default)
  --fractures            where a run of closing brackets releases from a level at least
                         --fracture-min-depth deep (2 by default)
  --indentation          the nesting the lines' indentation writes: the lines, how many are
                         indented and with what, the step every width is a multiple of, the
                         widest, and how far the indentation rises and falls line to line
  --unpaired             the brackets the lexer left unpaired, which no level is read from: each
                         kind's opens and closes, its unpaired ones, the closes and opens it
                         leaves unmet read on its own, and the byte each unpaired bracket is at
  --grain G              token (the default), byte, or super: at super, each supertoken's tokens
                         and deepest and mean depth, its lines with --indentation and its unpaired
                         brackets with --unpaired, read over its tile, the supertoken and the bytes
                         back to the one before it; about 24 spread evenly, or the first N with
                         --limit N
",
        "flow" => "\
usage: trex flow (FILE | --text STRING) [--signal magnitude|stress|length] [--grain token|super]
                 [--field] [--reversals] [--analytic] [--window N] [--steady-band B] [--limit N]
                 [DECLARATIONS]
  the trend of a signal along the input: its slope, direction, momentum and reversals
  --signal S             the signal followed: magnitude (the default), stress, or token length
  --grain G              token (the default) or super, a reading per supertoken
  --window N             the trailing units the slope is averaged over (4 by default)
  --steady-band B        a slope within B of zero reads as steady (0.05 by default)
  --field                every unit's slope, direction and momentum
  --reversals            where the direction turns
  --analytic             every unit's amplitude, phase and frequency, the signal's analytic reading
",
        "clock" => "\
usage: trex clock (FILE | --text STRING) [--spans N] [--grain G] [--limit N]
  how the timestamps of the input's lines move, in the order the file writes them: how many steps
  from one timestamp to the next go forward, to the same time and back; the average of the steps
  forward, their variation (near 0 for a steady beat, near 1 for gaps at random, above 1 for
  bursts) and the longest; the largest step back; and the timestamps a second from the earliest
  to the latest. A line's first timestamp counts, and one with no date is counted separately.
  --now, --tz and --date-order set how a timestamp is turned into a date and time
  --spans N              the same counts over each of N equal spans of the input's bytes
  --grain G              byte (the default), token, or super: at super, each supertoken's dated
                         timestamps and its steps forward, at the same time and back, read over its
                         tile, the supertoken and the bytes back to the one before it; about 24
                         spread evenly, or the first N with --limit N
",
        "context" => "\
usage: trex context (FILE | --text STRING) [--fold F] [--field] [--period] [--agreement]
                    [--token-window N] [--unit-window N] [--limit N] [DECLARATIONS]
  what each token is read against: the window before it, the supertokens around it, the
  brackets enclosing it, its key's earlier occurrences and values, the stretch since the
  texture last changed, and its column of the record period
  --fold F               the context read: window (the default), unit, units, enclosing, echo,
                         regime, phase or key, as \\N{>+1:F} names it
  --field                every token's context: how many tokens it folds and each axis's
                         reading over them
  --period               every token's column of the record period
  --agreement            every supertoken's role and how far from its start, in tokens, the
                         nearest spectral change point, shape change point and seam cut are
  --token-window N       the significant tokens a window folds (32 by default); the window
                         before a token is the one ending at the token before it
  --unit-window N        the supertokens the unit window folds (8 by default)
",
        "units" => "\
usage: trex units (FILE | --text STRING) [--layer NAME] [--below NAME] [--key text|folded|orbit]
                  [--group G] [--limit N] [DECLARATIONS]
  each unit of a layer read against the others: the nearest earlier unit of its key and how many
  earlier units have it, the same of its tokens' shape classes, the seam strength of the cut
  before it, and the binding of the cut after it in the pair field over the layer's units
  --below NAME           a layer whose units each unit holds, named as --layer names one but
                         partition: the units inside it, those crossing its end, and the fewest,
                         most and mean significant tokens of those inside
  --key K                what two units of one key share: text (the default), their bytes as
                         written; folded, their bytes case folded; or orbit, their significant
                         tokens, each under --group
  --group G              with --key orbit, the symmetry each token is read under: identity (the
                         default), case, shape, notation, e8, ip, url, time, path, fold, numeric,
                         or a typed relation such as subnet/24, domain or day
",
        "gravity" => "\
usage: trex gravity (FILE | --text STRING) [--grain byte|token|super] [--group G] [--field] [--strain]
                    [--bound] [--classes] [--top K] [--limit N] [DECLARATIONS]
  the pair field: how each unit's past pushes it away, how strongly the input holds together
  across the cut before it, and which types the field places together
  --grain G              token (the default), byte, or super, a reading per supertoken
  --group G              at the token grain, each token typed by its text up to a symmetry in place
                         of its kind: identity, case, shape, notation, e8, ip, url, time, path, fold,
                         numeric, or a typed relation such as subnet/24, domain or day; the 255
                         commonest are kept and every other is one type more
  --field                every unit's strain in bits and bound in bits per pair, each with its
                         percentile among the input's readings, and its gravity class; the first
                         unit reads neither
  --strain               the units under the most strain, --top K of them (8 by default)
  --bound                the cuts held together least, --top K of them
  --classes              each gravity class with its types and how many units are of them
  declarations are read at the token and super grains; the byte grain reads no tokens
",
        "observe" => "\
usage: trex observe (FILE | --text STRING) [--grain byte|token|super] [--field] [--contested]
                    [--contested-threshold T] [--contested-min-gap N] [DECLARATIONS]
  where the reading of what comes before a point and of what comes after it disagree
  --grain G              byte (the default), token, or super, a reading per supertoken
  --contested-threshold T  a contested point's disagreement reaches T, from 0 to 1 (0.2 by default)
  --contested-min-gap N  at the byte grain, of two contested points closer than N bytes the stronger
                         is kept (8 by default)
  --field                every unit's three readings and their disagreement
  --contested            the contested points
  declarations are read at the token and super grains; the byte grain reads no tokens
",
        "spectral" => "\
usage: trex spectral (FILE | --text STRING) [--segment] [--bands] [--timeline] [--classify]
                     [--cp-threshold K] [--cp-floor F] [--cp-min-gap N] [--json]
                     [--grain byte|token|super] [--limit N]
  the bytes as a signal: entropy, period, novelty and texture, and where they change
  --segment              the change points: where the reading moves more than K spreads past its
                         mean, K being --cp-threshold (4 by default), and where it then comes
                         back to the texture it left
  --cp-floor F           the threshold stays at least F of the mean above it (0.05 by default)
  --cp-min-gap N         two change points are at least N bytes apart (4 by default)
  --bands                one row a frame: the class mix, entropy, period, novelty and texture
  --timeline             the texture timeline beside --segment or --bands; shown by default otherwise
  --classify             the regions read by texture and token shape together: table, code, prose,
                         blob, numeric or mixed
  --json                 the frames and change points as JSON
  --grain G              byte (the default), token, or super: at super, each supertoken's tokens,
                         their mean entropy and the strongest period among them, read over its
                         tile, the supertoken and the bytes back to the one before it; about 24
                         spread evenly, or the first N with --limit N
",
        "shape" => "\
usage: trex shape (FILE | --text STRING) [--classes] [--period] [--segment] [--group G]
                  [--template-strength S] [--json] [--grain byte|token|super] [--limit N]
                  [DECLARATIONS]
  each token's silhouette, the period the silhouettes repeat at, and the template regions
  --classes              every token's shape class, period, period strength and novelty
  --period               the dominant shape period and the template regions: runs whose period
                         strength reaches --template-strength (0.6 by default)
  --segment              the shape change points
  --group G              read the silhouettes under an orbit group: identity, case, notation,
                         shape, e8, ip, url, time, path, fold, numeric, or a typed relation such
                         as subnet/24, domain or day; case folds by Unicode simple case folding,
                         and case/ascii, case/full and case/lower name its other widths
  --json                 the field as JSON: the dominant period, the change points, the template
                         regions and every token's frame
  --grain G              token (the default), byte, or super: at super, each supertoken's tokens
                         and their shape classes in order, read over its tile, the supertoken and
                         the bytes back to the one before it; about 24 spread evenly, or the first
                         N with --limit N
",
        "echo" => "\
usage: trex echo (FILE | --text STRING) [--field] [--group G] [--structure] [--top K]
                 [--max-period-cv C] [--grain byte|token|super] [--limit N] [DECLARATIONS]
  how often each token's content recurs, at what spacing, and what is new
  --group G              the key read up to a symmetry or a representation: identity (the default),
                         case, shape, notation, e8, ip, url, time, path, fold, numeric, or a typed
                         relation such as subnet/24, domain or day; case folds by Unicode simple
                         case folding, and case/ascii, case/full and case/lower name its other
                         widths
  --structure            the recurring supertoken structures, keyed by role and token-kind silhouette
  --top K                the size of each ranked list (8 by default)
  --max-period-cv C      a recurrence is periodic when its spacings vary by at most C of their
                         mean (0.3 by default)
  --field                every token's count, lag and period
  --grain G              token (the default), byte, or super: at super, each supertoken's tokens,
                         how many are first occurrences and how many recur, read over its tile,
                         the supertoken and the bytes back to the one before it; about 24 spread
                         evenly, or the first N with --limit N
",
        "relation" => "\
usage: trex relation (FILE | --text STRING) [--edges] [--field] [--canonical] [--references]
                     [--grain byte|token|super] [--limit N] [DECLARATIONS]
  the graph the brackets and names make: enclosure, operator and adjacency edges, the reuse chords
  between scopes, and the readings of that graph
  --edges                every edge, then every reuse chord with its residual
  --field                every enclosed token's depth and enclosing heads
  --canonical            the alpha-equivalence form: binders as #, bound uses as ^k
  --references           the numbers that name a length, an offset or a count elsewhere in the
                         input, each kind beside what chance matches, and the chains of records
                         their lengths make
  --grain G              token (the default), byte, or super: at super, with --references, each
                         supertoken's numbers and the lengths, offsets and counts among them that
                         match, read over its tile, the supertoken and the bytes back to the one
                         before it; about 24 spread evenly, or the first N with --limit N
",
        "orbit" => "\
usage: trex orbit (FILE | --text STRING) [--group G] [--collapse] [--boundary] [--same-as TEXT]
                  [--fields] [--grain G] [--limit N] [DECLARATIONS]
  each token under a symmetry group, and what the group folds together
  --group G              identity, case, notation, shape (the default), e8, ip, url, time, path,
                         fold, numeric, or a typed relation such as subnet/24, domain or day; case
                         folds by Unicode simple case folding, and case/ascii, case/full and
                         case/lower name its other widths
  --collapse             the orbits and the forms each folds, with the vocabulary reduction
  --boundary             the spans of one kind of character
  --same-as TEXT         every span in the orbit of TEXT
  --fields               each line read as a record of fields under the group: how many records
                         are distinct as written, by their fields in order and by their fields in
                         any order, and how many are the same as another except for the order of
                         their fields
  --grain G              byte (the default), token, or super: with --fields, at super, each
                         supertoken read over its tile, the supertoken and the bytes back to the
                         one before it: the records whose line starts in it, so the tiles add up
                         to the whole input's counts; about 24 spread evenly, or the first N with
                         --limit N
",
        "siblings" => "\
usage: trex siblings FILE FILE... [--by position|content] [--exact] [--grain G] [--limit N]
  compares two files or more position by position, at each byte offset, line number and
  significant token number, and prints one row for each kind of position:
  positions          the positions, up to the longest file's
  in 2+ files        the positions in two files or more
  match, differ      of those, the positions where every file has the same value, and the rest
  match %            match as a share of in 2+ files
  match from start   the positions from the start where every file matches
  longest run        the longest run of matching positions
  The token kinds row compares each token's kind, such as a word or a number, not its text.
  --by content           pairs the lines, tokens and supertokens of each file with the first
                         file's, in order, where their text is the same apart from digits, and
                         compares each pair: an inserted line does not shift the lines after it,
                         and an unpaired one counts as in one file. The supertokens pair first,
                         and the tokens then within each run of paired supertokens and each
                         stretch between two. --by position (the default) compares them by number
  --exact                with --by content, pairs the tokens over the whole streams, as many as
                         any pairing in order gives, in place of within the paired supertokens
  --grain G              byte (the default), token, or super: at super, each supertoken of the
                         first file read over its tile, the supertoken and the bytes back to the
                         one before it, its token positions compared by text and by kind; the
                         last tile also reads the positions past the first file's last token, so
                         the tiles add up to the tokens rows; about 24 spread evenly, or the
                         first N with --limit N
",
        "seam" => "\
usage: trex seam (FILE | --text STRING) [--order K] [--passes N] [--english] [--cut-threshold K]
                 [--field] [--segment] [--json] [--grain byte|token|super] [--limit N]
       trex seam --recover [FILE] [--compare-bpe] [--words N] [--seed N] [--max-bytes N]
       trex seam --grain-separation [--words N] [--seed N]
  bidirectional predictive segmentation: a cut where the past stops predicting the future,
  and the lean over bytes and over tokens: which side of each unit is the harder to predict,
  how often that side turns, and the turns over what chance gives
  --order K              the longest context, in bytes (3 by default)
  --passes N             the confidence passes (1 by default)
  --english              score the seams against the built-in English letter model
  --cut-threshold K      a cut's strength is at least K standard deviations above the mean
                         strength (0.6 by default)
  --field                the forward and backward branching entropy at every byte, and the
                         strength of a cut before it
  --segment              the segments, which are printed by default
  --json                 the cuts, both entropies and the strengths as JSON
  --grain G              byte (the default), token, or super: at super, each supertoken's tokens,
                         their mean forward and backward entropy, the cuts among them and the
                         strongest seam, read over its tile, the supertoken and the bytes back to
                         the one before it; about 24 spread evenly, or the first N with --limit N
  --recover              word-boundary recovery on despaced text, against a count BPE with
                         --compare-bpe; a synthetic corpus where no FILE is named
  --grain-separation     function and block grain on a synthetic instruction stream
",
        "memory" => "\
usage: trex memory (FILE | --text STRING) [--grain G] [--limit N] [DECLARATIONS]
  how far the input's bytes and tokens depend on the ones before them: I(d), the bits a unit tells
  of the unit d places on, at d = 1, 2, 4, ... up to a quarter of the units, beside chance, the
  farthest d it stays above twice chance, its decay fitted as a power and as an exponential, and
  the Hurst exponent of the units' values by detrended fluctuation
  --grain G              byte (the default), token, or super: at super, each supertoken's bytes and
                         significant tokens, their I(1) and their Hurst exponent, read over its
                         tile, the supertoken and the bytes back to the one before it; about 24
                         spread evenly, or the first N with --limit N
",
        "redundancy" => "\
usage: trex redundancy (FILE | --text STRING) [--copies] [--surprisal] [--grain byte|token|super] [--limit N]
  how much of the input repeats bytes before it: each byte's longest earlier copy, and the greedy
  parse that copies every run of 4 bytes or more seen before and writes the other bytes as they are
  --copies               every copy of the parse: the byte it starts at, its bytes, and the byte it
                         copies from
  --surprisal            what the bytes cost in bits, each byte predicted from the two bytes before
                         it by the whole input's counts less that byte
  --grain G              byte (the default), token, or super: at super, each supertoken's copies,
                         and its bits a byte with --surprisal, read over its tile, the supertoken and
                         the bytes back to the one before it; about 24 spread evenly, or the first N
                         with --limit N
",
        _ => "",
    };
    out::write(text);
    if command != "observe" {
        outln!("  --limit N              at most N rows of a listing");
    }
    if !matches!(command, "spectral" | "seam" | "redundancy" | "siblings") {
        outln!("  DECLARATIONS           --lib FILE|DIR, --shape DECL, --shape-after DECL, --kind DECL,");
        outln!("                         --let DECL and --declare LINE, read in order: the input is");
        outln!("                         lexed as a scan with them would lex it");
    }
    let grain = if matches!(command, "context" | "units") { "the supertokens" } else { "at --grain super, the supertokens" };
    outln!("  --layer NAME           {grain}: role, the role cut's units; line, sentence, clause,");
    outln!("                         paragraph or document, the text's; record, the records of the");
    outln!("                         cut detection reads the input through; or partition, the units");
    outln!("                         --partition gives. With no layer named: line where detection");
    outln!("                         reads the input as a log, sentence where it reads prose, and");
    outln!("                         role otherwise");
    outln!("  --sentence-marks RULE  the marks a sentence or clause ends at: marks, every run of . ! ?");
    outln!("                         where space follows; no_lowercase (the default), such a run before");
    outln!("                         a word not in lowercase; not_abbreviated, as no_lowercase but no");
    outln!("                         . after a single capital or an abbreviation");
    outln!("  --line-ends RULE       whether a line end ends a sentence or clause: no_lowercase (the");
    outln!("                         default), before a line not starting in lowercase, or never");
    outln!("  --clause-marks RULE    the marks a clause ends at beside its sentence's end: every (the");
    outln!("                         default), a , ; : or dash; or strong, every one but a comma");
    outln!("  --partition FILE       the caller's own units, one a line: its start and end in bytes");
    outln!("  --no-open              read a compressed file as the bytes it is, and not as the text in it");
    outln!("  a FILE can be inside an archive, as release.zip/app.log; one that begins with a dash");
    outln!("  goes after --");
}

fn print_usage() {
    outln!("trex {}", trex::version());
    outln!("Token-Regular EXpression: regex-shaped patterns over typed tokens.");
    outln!();
    outln!("USAGE:");
    outln!("    trex PATTERN [FILE]...            the one search: the lines a pattern finds, as trex grep prints them,");
    outln!("                                      the pattern read as a TREX pattern or as a regular expression, by its");
    outln!("                                      form; a tie or a close call is named with the switch for the other;");
    outln!("                                      every trex grep switch, and -h alone for this help. A pattern that");
    outln!("                                      finds nothing is searched for as the text you typed, and a message");
    outln!("                                      says so");
    outln!("      -t  -P  -F                      read it as a TREX pattern, as a regular expression or as plain text,");
    outln!("                                      whatever its form");
    outln!("      /PATTERN/FLAGS                  a regular expression, FLAGS from a i m s x U (in Git Bash, set");
    outln!("                                      MSYS_NO_PATHCONV=1)");
    outln!("      --no-open                       search an archive or a compressed file as the bytes it is. Without");
    outln!("                                      it, the files in an archive and the text in a compressed file are");
    outln!("                                      searched, and in a program or a database that you name, its parts");
    outln!("      --lib --shape --shape-after --kind --let --declare");
    outln!("                                      names of your own for a TREX pattern, as trex scan reads them");
    outln!("      --first N  --last N             the first or last N lines; where every operand names a path there is");
    outln!("                                      no pattern, and the lines are trex head's or trex tail's");
    outln!("      --lines A..B                    search lines A through B of each input alone, numbered as in the");
    outln!("                                      input; with no pattern, the lines are trex lines'");
    outln!("      --explain                       name on the error output how each pattern was read, and why");
    outln!("      --spans                         the matches as trex scan reports them, each input compared whole,");
    outln!("                                      so a match can cover several lines; scan's own options by their");
    outln!("                                      long names, trex grep's letters as scan spells them");
    outln!("      --top KEY  --count-by KEY  --uniq KEY");
    outln!("                                      the matches that -o prints, grouped by a key template; --first N");
    outln!("                                      the rows. trex top, trex count-by and trex uniq compare each input");
    outln!("                                      whole, so a match there can cover several lines");
    outln!("    trex grep PATTERN [FILE]...       the lines a pattern finds, as GNU grep prints them; see trex grep --help");
    outln!("    trex resident [stop | status]     the process a large grep leaves, so the next ones start warm");
    outln!("    trex scan PATTERN FILE            scan a file for a pattern");
    outln!("    trex scan PATTERN DIR             scan a tree: .gitignore, .ignore and hidden");
    outln!("                                      entries skipped, binary files skipped, an archive");
    outln!("                                      read as its members, each named a.zip/dir/file");
    outln!("      [FILE|DIR|-]...                 any number of inputs; `-` or none is stdin");
    outln!("      -A N -B N -C N                  lines after, before, around each match");
    outln!("      --count --count-matches -l      lines holding a match, or matches, per file;");
    outln!("                                      files with a match");
    outln!("      -H  --no-filename               prefix path:line:col:, or never");
    outln!("      --hidden --no-ignore --binary   read what the walk skips");
    outln!("      --no-open                       read an archive, a compressed file, a program or a database whole,");
    outln!("                                      not the inputs inside it");
    outln!("    trex scan PATTERN --text STRING   scan an inline string");
    outln!("      --shape 'name = `regex`'        declare a token shape, tried before the");
    outln!("                                      built-in recognizers; match it as \\{{name}}");
    outln!("      --shape-after 'name = `pat`'    the same, tried only where no built-in matched");
    outln!("      --kind 'name = PATTERN'         declare a kind: each match of PATTERN, after the");
    outln!("                                      lex, is one token \\{{name}} matches");
    outln!("      --let 'name = PATTERN'          declare a sub-pattern \\{{name}} reads in place");
    outln!("      --declare LINE                  declare any line a pattern file can have");
    outln!("      --now TIMESTAMP                 the instant a \\T{{age<24h}} or \\T{{<now}} clause reads");
    outln!("      --tz OFFSET                     the zone a timestamp written with none is read in");
    outln!("      --explain                       under each match: the kinds it spans, the guard each");
    outln!("                                      passed, every axis value read there, the route that answered");
    outln!("      --format TEMPLATE               one line per match from a template: ${{0}}, ${{name:acc}},");
    outln!("                                      ${{path}}, ${{line}}, ${{col}}, ${{start}}, ${{end}}; \\t and \\n");
    outln!("      --head N --tail N --lines A..B  scan only those records of each input, lines unless");
    outln!("                                      --record names another unit; the input's own line numbers");
    outln!("      --follow                        then scan what each file gains as it grows; a file");
    outln!("                                      truncated or replaced starts its -m count again");
    outln!("      --keep-count                    unless this keeps counting it");
    outln!("    trex head N [INPUT]...            the first N lines of each input; -n numbers them");
    outln!("    trex tail N [INPUT]... [-f]       the last N lines, read backward from the end; -f follows");
    outln!("                                      each file as it grows, through truncation and rotation");
    outln!("    trex lines A..B [INPUT]...        lines A through B; A.. to the end, ..B from the start");
    outln!("      --record UNIT                   count paragraphs, blocks or another record unit instead");
    outln!("    trex rewrite PATTERN TEMPLATE (FILE | --text STRING)");
    outln!("                                      replace each match with a rendered template");
    outln!("    trex rewrite PATTERN TEMPLATE [FILE|DIR]... --in-place [--dry-run] [-C N]");
    outln!("                                      rewrite every file with a match in place, or");
    outln!("                                      print the unified diff that would");
    outln!("      --head N --tail N --lines A..B  rewrite only there; printed, the window alone,");
    outln!("                                      in place, the file keeping every other line");
    outln!("      --lib FILE|DIR                  declarations for \\{{name}}: let, kind, shape, test lines;");
    outln!("                                      a directory reads as every .trex file under it");
    outln!("      --shape --kind --let --declare  the declarations scan takes, read in order with --lib");
    outln!("      -m N                            the first N matches of each input alone");
    outln!("      -i [--explain] [--show-skipped] put each change to you first; -U applies every one");
    outln!("      --require-match                 exit non-zero when nothing matches");
    outln!("    trex redact PATTERN [INPUT]...    mask every match, one * per character");
    outln!("      --keep 'card:last4, ip:octet1-2' leave the named fields unmasked");
    outln!("      --mask C                        another character, or a token per masked run");
    outln!("      -i [--explain] [--show-skipped] put each masking to you first; -U applies every one");
    outln!("      --require-match                 exit non-zero when nothing matches");
    outln!("    trex templates [INPUT]...         each distinct record shape once with its count,");
    outln!("                                      varying positions as <kind>; --pattern spells");
    outln!("                                      it as a pattern; --rare [--cut N|P%] the rare ones");
    outln!("      --record UNIT                   group records rather than lines, as a query does");
    outln!("      --lib FILE|DIR                  declarations a --record-start or --record-span");
    outln!("                                      pattern reads, with the ones scan takes inline");
    outln!("      --against FILE [--novel]        mark each shape shared or novel against another");
    outln!("                                      input, or print only the novel ones");
    outln!("    trex infer EXAMPLE EXAMPLE...     the most specific pattern every example matches,");
    outln!("                                      verified against each; -f FILE reads examples");
    outln!("                                      one per line; --anchored adds ^ and $");
    outln!("    trex top PATTERN KEY [INPUT]...   group the matches by a rendered key, most");
    outln!("                                      frequent first; KEY is a rewrite template");
    outln!("    trex count-by PATTERN KEY ...     the same table, ordered by key");
    outln!("    trex uniq PATTERN KEY ...         the distinct keys alone");
    outln!("      -n N                            show only the first N rows");
    outln!("      --hidden --no-ignore --binary   read what the walk skips, as a scan does");
    outln!("      --no-open                       read an archive or an executable whole, as a scan does");
    outln!("      --sum C --avg C --min C --max C a column of the saved name C, each repeatable");
    outln!("      --pN C                          the Nth percentile of C, N from 0 to 100: --p50, --p99");
    outln!("      --percentile METHOD             nearest (the default), linear, lower or hybrid");
    outln!("    trex index DIR...                 index a tree so a later scan opens only the");
    outln!("                                      files that can match; --list reports one");
    outln!("    trex detect [INPUT]...            what each input is: its types, strongest first, each");
    outln!("                                      with its evidence, and the regions inside it; --text");
    outln!("                                      STRING, --json, --hidden --no-ignore --no-open");
    outln!("    trex tokens (FILE | --text STRING) each token as [start..end] kind \"text\", the input");
    outln!("                                      read through detection; --whitespace --lens EXPR");
    outln!("                                      --verbose --json --binary; --lib FILE|DIR and the");
    outln!("                                      declarations scan takes");
    outln!("    trex lenses                       the lenses a lens expression can name, each with its");
    outln!("                                      kind, source and what it reads; --json, --lib FILE|DIR");
    outln!("                                      and the declarations scan takes");
    outln!("    trex escape TEXT                  the pattern that matches TEXT literally");
    outln!("    trex lib [--json]                 the shipped library of named patterns");
    outln!("    trex lib --test [FILE|DIR...]     run the test lines of pattern files, a directory");
    outln!("                                      read as its .trex files, or the shipped library's");
    outln!("                                      own where none is named");
    outln!("    trex prefilter (FILE | --text STRING) [--literal L]...");
    outln!("                                      report which literals might occur");
    outln!("    trex grammar GRAMMAR (FILE | --text STRING) [--start RULE]");
    outln!("                                      parse input against a token grammar");
    outln!("                                      [--count|--best|--prob] semiring values");
    outln!("                                      [--segment TEXT --dict FILE] parse over a");
    outln!("                                      segmentation lattice of run-together text;");
    outln!("                                      --list prints each tiling it accepts");
    outln!("    trex bpe train CORPUS [--merges K] [--max-bytes N]");
    outln!("                                      learn a subword (BPE) tokenizer from a corpus");
    outln!("    trex bpe encode (FILE | --text S) --model M");
    outln!("                                      segment text into learned subwords");
    outln!();
    outln!("AXES - one reading at every position of the input:");
    outln!("    trex spectral (FILE | --text STRING)  filterbank/entropy/period/novelty + change-points");
    outln!("                                      [--segment] change-point boundaries (the spectral subtokens)");
    outln!("                                      [--bands] per-hop band table   [--timeline] texture timeline");
    outln!("                                      [--classify] regions by texture and shape");
    outln!("                                      [--json] machine-readable frames + boundaries");
    outln!("                                      [--cp-threshold K] [--cp-floor F] [--cp-min-gap N]");
    outln!("                                      [--grain byte|token|super]");
    outln!("    trex seam (FILE | --text STRING)  bidirectional predictive segmentation: cut where the past");
    outln!("                                      stops predicting the future; [--order K] [--field] [--segment]");
    outln!("                                      [--english] [--passes N] [--cut-threshold K] [--json]");
    outln!("                                      [--grain byte|token|super]");
    outln!("                                      [--recover [FILE] [--compare-bpe]] word-boundary recovery vs count-BPE");
    outln!("                                      [--grain-separation] function and block grain, synthetic stream");
    outln!("    trex shape (FILE | --text STRING) token silhouettes, their period and template regions;");
    outln!("                                      [--classes] [--period] [--segment] [--group G] [--json]");
    outln!("                                      [--template-strength S] [--grain byte|token|super]");
    outln!("    trex orbit (FILE | --text STRING) each token under a symmetry group: [--group G]");
    outln!("                                      [--collapse] [--boundary] [--same-as TEXT] [--fields]");
    outln!("                                      [--grain byte|token|super]");
    outln!("    trex siblings FILE FILE...        compares two files or more position by position;");
    outln!("                                      [--grain byte|token|super] [--limit N]");
    outln!("    trex magnitude (FILE | --text STRING)  each token's order of magnitude, change and energy;");
    outln!("                                      [--field] [--jumps] [--energy] [--top K] [--outliers]");
    outln!("                                      [--numbers [--lens EXPR]] [--jump-threshold K]");
    outln!("                                      [--outlier-sigma S] [--grain byte|token|super]");
    outln!("    trex stress (FILE | --text STRING)  bracket depth, strain and load; [--field] [--peaks]");
    outln!("                                      [--fractures] [--peak-min-depth D] [--fracture-min-depth D]");
    outln!("                                      [--indentation] lines' nesting  [--unpaired] unpaired brackets");
    outln!("                                      [--grain byte|token|super]");
    outln!("    trex flow (FILE | --text STRING)  a signal's slope, direction, momentum and reversals;");
    outln!("                                      [--signal magnitude|stress|length] [--grain token|super]");
    outln!("                                      [--field] [--reversals] [--analytic] [--window N] [--steady-band B]");
    outln!("    trex clock (FILE | --text STRING)  how the timestamps of the input's lines move; [--spans N]");
    outln!("                                      [--grain byte|token|super] [--limit N]");
    outln!("    trex observe (FILE | --text STRING)  where the reading behind a point and ahead of it disagree;");
    outln!("                                      [--grain byte|token|super] [--field] [--contested]");
    outln!("                                      [--contested-threshold T] [--contested-min-gap N]");
    outln!("    trex gravity (FILE | --text STRING)  the pair field: each unit's strain, the bound of the");
    outln!("                                      cut before it, and the gravity classes;");
    outln!("                                      [--grain byte|token|super] [--field] [--strain] [--bound]");
    outln!("                                      [--classes] [--top K]");
    outln!("    trex context (FILE | --text STRING)  what each token is read against, as \\N{{>+1:F}} reads it;");
    outln!("                                      [--fold window|unit|units|enclosing|echo|regime|phase|key]");
    outln!("                                      [--field] [--period] [--agreement] [--token-window N]");
    outln!("                                      [--unit-window N]");
    outln!("    trex units (FILE | --text STRING)  each unit of a layer against the earlier units, the cuts on");
    outln!("                                      either side and the layer below; [--layer NAME]");
    outln!("                                      [--below NAME] [--key text|folded|orbit] [--group G]");
    outln!("    trex compress (FILE | --text STRING)  report achieved compression of the default coder");
    outln!("                                      (logistic mix + orbit, auto-using the baked prior);");
    outln!("                                      [--compare] full coder table  [--no-baked] corpus-free");
    outln!("                                      [--chunks N] N-core chunked (0 = all cores)");
    outln!("                                      [--gpu] the device coder  [--hybrid] CPU + GPU concurrent");
    outln!("                                      in a build with the compress feature only:");
    outln!("                                      cargo build --release --features compress");
    outln!("    trex echo (FILE | --text STRING)  the recurrence axis: per-token echo count/lag/period,");
    outln!("                                      novelty + echo rate; [--field] per-token detail");
    outln!("                                      [--group case|shape|notation|ip|url|time|path|fold|numeric]");
    outln!("                                      recurrence up to a symmetry or a representation");
    outln!("                                      [--structure] recurring supertoken structures (structural rhyme)");
    outln!("                                      [--top K] [--max-period-cv C] [--grain byte|token|super]");
    outln!("    trex relation (FILE | --text STRING)  the geometric tier: directed relations (encloses /");
    outln!("                                      operator / adjacent), nesting load, holonomy, holography");
    outln!("                                      (boundary reconstructs bulk), Ricci curvature, topology");
    outln!("                                      (Betti numbers), geodesic shortcuts, entanglement min-cut;");
    outln!("                                      [--edges] edges + chords  [--field] enclosure  [--canonical] canonical form");
    outln!("                                      [--references] numbers that name a length, an offset or a count");
    outln!("                                      [--grain byte|token|super] each supertoken's, with --references");
    outln!("    trex memory (FILE | --text STRING)  how far the bytes and tokens depend on the ones before");
    outln!("                                      them: I(d) at d = 1, 2, 4, ..., its decay, and the Hurst");
    outln!("                                      exponent");
    outln!("    trex redundancy (FILE | --text STRING)  how much of the input repeats bytes before it: the");
    outln!("                                      longest earlier copy and the greedy copy parse;");
    outln!("                                      [--copies] every copy; [--grain byte|token|super]");
    outln!("    (every listing prints in full; --limit N bounds one, and anything cut is marked '+N more')");
    outln!("    (every axis but spectral, seam and redundancy reads tokens, and takes [--lib FILE|DIR]");
    outln!("     [--shape|--shape-after|--kind|--let DECL] [--declare LINE]; observe and gravity at --grain");
    outln!("     token or super)");
    outln!();
    outln!();
    outln!("    trex --version                    print the version");
    outln!("    trex --help                       print this message");
    outln!();
    outln!("SCAN FLAGS:");
    outln!("    --json            emit matches as JSON");
    outln!("    --require-match   exit non-zero when nothing matches");
    outln!("    -v -x -o -m N     the lines no match touches; whole-line matches only;");
    outln!("                      the matched text (the default); at most N matches an input");
    outln!("    -e P -f FILE      patterns to join as an alternation; a file of them, one a line");
    outln!("    -g GLOB -t TYPE   keep walked files by glob (`!` drops) or type; -T drops a type;");
    outln!("                      --type-list names the types");
    outln!("    -L --files        the inputs with no match; the files a scan reads, unscanned");
    outln!("    --sort KEY        path, modified, accessed or created; --sortr reverses");
    outln!("    --color WHEN      always, never, auto, or 16, 256, truecolor; --colors ROLE:fg:COLOR");
    outln!("    --stats[=line]    counts and times after the report, in eight lines or one");
    outln!("    --passthru        every line, the matches painted");
    outln!("    --all --any --none --at-least N   a record query over the -e patterns; --not P must be absent");
    outln!("    --record UNIT     line, paragraph, file, period, seam, bind[:Q], auto, texture, shape,");
    outln!("                      block, unit[:ROLE], entry; with no --record, -v, -A -B -C,");
    outln!("                      --passthru and --count take a log's entries for its lines");
    outln!("                      where its entries run several lines;");
    outln!("                      --record-start P runs a record match to match, --record-span P is each match");
    outln!("    --chunk-size N    feed the input in N-byte chunks (streaming scan)");
    outln!("    --dual-grain      run the byte grain and token grain as a pipeline");
    outln!("    (backend)         default: auto-route a large eligible scan to a present device");
    outln!("    --gpu             force the SIMT device backend (warns and falls back to CPU)");
    outln!("    --cpu, --nogpu    force the CPU engine (never probe the device)");
    outln!();
    outln!("PREFILTER FLAGS:");
    outln!("    --literal L       a literal to test (repeatable)");
    outln!("    --filter NAME     bloom (default), cuckoo, or xor");
    outln!("    --verify          run a zero-false-negative check over the corpus");
    outln!();
    outln!("SAVED NAMES:");
    outln!("    P:name            save the text of P as name");
    outln!("    =name             the same text again");
    outln!("    ::name            save it only inside the enclosing \\B(...)");
    outln!("    =case name, =shape name, =notation name  the text in another case, shape or notation");
    outln!();
    outln!("REWRITE TEMPLATE:");
    outln!("    ${{name}}          the text saved as name; ${{0}} the whole match");
    outln!("    ${{name:upper}}    the text changed (upper, lower, trim)");
    outln!("    ${{pair.k}}        the text saved as k inside the text saved as pair");
    outln!("    ${{k[0]}}          the first text that a repetition saves as k");
    outln!("    $$               a literal dollar sign");
    outln!();
    outln!("STRUCTURAL LENSES (language-agnostic pattern macros):");
    outln!("    @call @block @nesting @string @number @ident @assignment");
    outln!("    @kv @flag @list @range");
    outln!();
    outln!("TYPED ATOMS (lexer-recognized alphabet):");
    outln!("    \\N num \\W word \\Q quoted \\I ip \\U url \\E email \\T time \\P punct");
    outln!("    \\V semver \\{{uuid}} uuid \\{{mac}} mac \\H hexcolor \\C cidr \\% percent \\Z bytesize \\$ money");
    outln!("    \\D hash \\R duration \\L path");
    outln!("    \\{{jwt}} \\{{creditcard}} \\{{base64}} \\{{hex}} \\{{geo}} \\{{phone}} \\{{quantity}}  by name only");
    outln!("    anchors: ^ $ line start/end, \\A \\z input start/end, \\G where the previous match ended");
    outln!();
    outln!("AXIS PREDICATES & ANCHORS (match by computed property, not content):");
    outln!("    \\M{{>6}}  magnitude (scale)        \\N{{>6}}  a number of that scale");
    outln!("    \\N{{>+1}}  an order above the window before it   \\N{{>+2s}}  two sigmas above");
    outln!("    \\N{{>+1:phase}}  above its column   \"key\":k \"=\" \\N{{>+1:k}}  above the key's history");
    outln!("    \\F{{entropy>0.8}} \\F{{period}} \\F{{texture:code}}  spectral");
    outln!("    =shape x  =case x  =notation x   fuzzy backreference (orbit)");
    outln!("    #\"W(W,W)\"  silhouette (structural form)   !~\"lit\"  negative lookahead");
    outln!("    @seam (predictive break)  @nested>k (deep nesting)  @ambiguous (vantage)");
    outln!("    @seam:byte>1.5  @ambiguous>0.3  a cut of your own on either");
    outln!("    @phase:k (column k of a periodic record)");
    outln!();
    outln!("EXAMPLES:");
    outln!("    trex scan '<\\W:t>.*</=t>' --text '<div>hi</div>'");
    outln!("    trex rewrite '\\E:e' '[redacted]' --text 'ping bob@x.com'");
    outln!("    trex rewrite '<\\W:t>(.*):b</=t>' '<${{t}}>${{b:upper}}</${{t}}>' page.html");
    outln!("    trex scan '\\W:x =x' --text 'the the cat'");
    outln!("    trex scan '\\W\\B(.*)' --text 'call f(g(x))'");
    outln!("    trex prefilter access.log --literal ERROR --literal CRITICAL");
    outln!("    trex prefilter access.log --verify");
    outln!("    trex compress big.log --chunks 0");
    outln!("    trex echo server.log --structure");
}

/// List the shipped library: each entry's name, whether it is a kind the
/// lexer produces or a sub-pattern the parser inlines, whether a check
/// guards it, and what it matches. With `--test`, run the `test` lines of
/// the pattern files named instead, or the shipped library's own where no
/// file is named.
fn run_lib(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut test = false;
    let mut tests: Vec<String> = Vec::new();
    let mut paths_only = false;
    for arg in args {
        match arg.as_str() {
            path if paths_only || !is_flag(path) => tests.push(path.to_string()),
            "--" => paths_only = true,
            "-h" | "--help" => {
                outln!("usage: trex lib [--json]");
                outln!("       trex lib --test [FILE|DIR]...");
                outln!("  the shipped library of named patterns: each entry's name, form, guard and what it matches");
                outln!("  --json                 the entries as JSON");
                outln!("  --test                 run the test lines of the pattern files named, a directory read as");
                outln!("                         its .trex files, or the shipped library's own where none is named");
                outln!("  a FILE that begins with a dash goes after --");
                return ExitCode::SUCCESS;
            }
            "--json" => json = true,
            "--test" => test = true,
            flag => return unknown_flag("lib", flag),
        }
    }
    if !test && !tests.is_empty() {
        out::say!("trex lib: {} names declarations; --test runs its test lines", tests[0]);
        return ExitCode::FAILURE;
    }
    if test {
        if json {
            out::say!("trex lib: --test prints each failure as a file:line: line and takes no --json");
            return ExitCode::FAILURE;
        }
        return if tests.is_empty() { run_library_tests() } else { run_lib_tests(&tests) };
    }
    let entries = trex::library::entries();
    if json {
        let mut out = String::from("[");
        for (i, e) in entries.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!(
                "{{\"name\":\"{}\",\"form\":\"{}\",\"guarded\":{},\"what\":\"{}\"}}",
                json_escape(e.name),
                if e.is_kind() { "kind" } else { "pattern" },
                e.is_guarded(),
                json_escape(e.what)
            ));
        }
        out.push(']');
        outln!("{out}");
        return ExitCode::SUCCESS;
    }
    outln!("{:<14} {:<8} {:<8} what", "name", "form", "guard");
    for e in entries {
        let guard = if e.reads_context() {
            "context"
        } else if e.is_guarded() {
            "checked"
        } else {
            "shape"
        };
        outln!(
            "{:<14} {:<8} {:<8} {}",
            e.name,
            if e.is_kind() { "kind" } else { "pattern" },
            guard,
            e.what
        );
    }
    ExitCode::SUCCESS
}

/// Run the shipped library's own `test` lines, through the parser and the
/// checker a user's file goes through, and report them in that report's
/// form. It tells whether this build's kinds and their checks work, which a
/// user of a binary they did not build has no other way to check.
fn run_library_tests() -> ExitCode {
    let mut shapes = trex::ShapeSet::new();
    for (n, line) in trex::library::TESTS.iter().enumerate() {
        if let Err(e) = shapes.declare_test(line, n + 1) {
            out::say!("trex lib: the library's own test line {}: {}", n + 1, e.msg);
            return ExitCode::FAILURE;
        }
    }
    let failures = shapes.run_tests();
    for failure in &failures {
        outln!("{failure}");
    }
    let total = shapes.tests().len();
    let failed: std::collections::BTreeSet<usize> = failures.iter().map(|f| f.line).collect();
    let plural = if total == 1 { "" } else { "s" };
    if failed.is_empty() {
        outln!("the library: {total} test{plural} passed");
        ExitCode::SUCCESS
    } else {
        outln!("the library: {} of {total} test{plural} failed", failed.len());
        ExitCode::FAILURE
    }
}

/// Declare the pattern files in order into one set, as repeated `--lib`
/// flags do, a directory as every `.trex` file under it in path order and a
/// file named twice read once, and run every `test` line in them against
/// what the set finally declares. Each failure prints as a `FILE:LINE:`
/// line, then one line per file counts its tests; the exit status is a
/// failure when any test fails.
fn run_lib_tests(paths: &[String]) -> ExitCode {
    let mut decls = trex::Declarations::new();
    if let Err(e) = decls.include(paths) {
        out::say!("trex lib: {e}");
        return ExitCode::FAILURE;
    }
    let shapes = decls.set();
    let failures = shapes.run_tests();
    for failure in &failures {
        outln!("{failure}");
    }
    let mut any_failed = false;
    for file in &decls.files() {
        let path = file.display();
        let file = Some(file.as_path());
        let total = shapes.tests().iter().filter(|t| t.file.as_deref() == file).count()
            + shapes.lens_tests().iter().filter(|t| t.file.as_deref() == file).count();
        let failed: std::collections::BTreeSet<usize> =
            failures.iter().filter(|f| f.file.as_deref() == file).map(|f| f.line).collect();
        let plural = if total == 1 { "" } else { "s" };
        if total == 0 {
            outln!("{path}: no test lines");
        } else if failed.is_empty() {
            outln!("{path}: {total} test{plural} passed");
        } else {
            outln!("{path}: {} of {total} test{plural} failed", failed.len());
            any_failed = true;
        }
    }
    if any_failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

fn run_grammar(args: &[String]) -> ExitCode {
    const COMMAND: &str = "grammar";
    const USAGE: &str = "usage: trex grammar (GRAMMAR | --grammar-text SRC) (FILE | --text STRING | --segment TEXT --dict FILE) [--start RULE] [--count | --best | --prob | --list]";
    if args.is_empty() {
        out::say!("{USAGE}");
        return ExitCode::FAILURE;
    }
    let mut grammar_src: Option<String> = None;
    let mut text: Option<String> = None;
    let mut start: Option<String> = None;
    let mut count = false;
    let mut best = false;
    let mut prob = false;
    let mut list = false;
    let mut segment: Option<String> = None;
    let mut dict_path: Option<String> = None;
    let mut paths: Vec<&str> = Vec::new();

    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        match args[i].as_str() {
            path if paths_only || !is_flag(path) => paths.push(path),
            "--" => paths_only = true,
            "-h" | "--help" => {
                outln!("{USAGE}");
                outln!("  parse the input with a grammar over tokens and print its parse tree");
                outln!("  --grammar-text SRC     the grammar itself, in place of a GRAMMAR file");
                outln!("  --start RULE           the rule the input is parsed as; the first rule by default");
                outln!("  --count                print the number of derivations");
                outln!("  --best                 print the most probable derivation's probability");
                outln!("  --prob                 print the total probability over every derivation");
                outln!("  --segment TEXT --dict FILE  parse over the segmentations of run-together text;");
                outln!("                         --list prints each tiling the grammar accepts");
                outln!("  a FILE that begins with a dash goes after --");
                return ExitCode::SUCCESS;
            }
            flag @ ("--grammar-text" | "--text" | "--start" | "--segment" | "--dict") => {
                i += 1;
                let Some(value) = args.get(i).cloned() else {
                    out::say!("trex: {flag} needs a value");
                    return ExitCode::FAILURE;
                };
                match flag {
                    "--grammar-text" => grammar_src = Some(value),
                    "--text" if text.is_some() => return second_input(COMMAND, flag),
                    "--text" => text = Some(value),
                    "--start" => start = Some(value),
                    "--segment" => segment = Some(value),
                    _ => dict_path = Some(value),
                }
            }
            "--count" => count = true,
            "--best" => best = true,
            "--prob" => prob = true,
            "--list" => list = true,
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }

    // Without --grammar-text the first file is the grammar, and the next one
    // the input.
    let mut paths = paths.into_iter();
    let grammar_src = match grammar_src {
        Some(src) => src,
        None => {
            let Some(path) = paths.next() else {
                out::say!("trex grammar: no grammar given (pass a GRAMMAR file or --grammar-text SRC)");
                return ExitCode::FAILURE;
            };
            match trex::encoding::read_text(path) {
                Ok(src) => src,
                Err(e) => {
                    out::say!("trex: cannot read grammar {path}: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
    };
    let path = paths.next();
    let texts = [segment.as_ref().map(|_text| "--segment"), text.as_ref().map(|_text| "--text")];
    if let Some(second) = texts.into_iter().chain([path, paths.next()]).flatten().nth(1) {
        return second_input(COMMAND, second);
    }
    let mut grammar = match trex::Grammar::parse(&grammar_src) {
        Ok(g) => g,
        Err(e) => {
            out::say!("trex: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(s) = start {
        if !grammar.rule_names().contains(&s.as_str()) {
            out::say!("trex: the grammar declares no rule {s:?}");
            return ExitCode::FAILURE;
        }
        grammar = grammar.with_start(&s);
    }
    if [count, best, prob, list].into_iter().filter(|given| *given).count() > 1 {
        out::say!("trex grammar: --list, --count, --best and --prob each say what is printed; give one");
        return ExitCode::FAILURE;
    }
    if list && segment.is_none() {
        out::say!("trex grammar: --list lists the tilings --segment reads; give --segment TEXT --dict FILE");
        return ExitCode::FAILURE;
    }
    if prob && segment.is_some() {
        out::say!("trex grammar: --segment takes --count, --best or --list; --prob is for a FILE or --text");
        return ExitCode::FAILURE;
    }

    // Segmentation lattice: parse a run-together string over a dictionary,
    // so the grammar disambiguates the tokenization. --count reports the
    // segmentations the grammar accepts, --best the most probable, and --list
    // each tiling with its best parse's probability and its parse count.
    if let Some(seg) = segment {
        let Some(dpath) = dict_path else {
            out::say!("trex grammar: --segment needs --dict FILE");
            return ExitCode::FAILURE;
        };
        let dict_src = match trex::encoding::read_text(&dpath) {
            Ok(s) => s,
            Err(e) => {
                out::say!("trex: cannot read dict {dpath}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let dict: Vec<String> = dict_src.split_whitespace().map(String::from).collect();
        if list {
            let tilings = grammar.segment(&seg, &dict);
            for t in &tilings {
                outln!("{}\t{}\t{}", t.words.join(" "), t.probability, t.parses);
            }
            return if tilings.is_empty() { ExitCode::FAILURE } else { ExitCode::SUCCESS };
        }
        if best {
            let p = grammar.best_segmentation_prob(&seg, &dict);
            outln!("{p}");
            return if p > 0.0 { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        let n = grammar.count_segmentations(&seg, &dict);
        outln!("{n}");
        return if n > 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    if dict_path.is_some() {
        out::say!("trex grammar: --dict gives the words that --segment TEXT is cut into; give --segment TEXT");
        return ExitCode::FAILURE;
    }

    let input = match (text, path) {
        (Some(text), _) => text.into_bytes(),
        (None, Some(path)) => match one_input(COMMAND, false, path) {
            Ok(bytes) => bytes,
            Err(failed) => return failed,
        },
        (None, None) => {
            out::say!("trex grammar: no input given (pass a FILE or --text STRING)");
            return ExitCode::FAILURE;
        }
    };

    // A value over every derivation of the input: `--count` is how many there
    // are, `--best` the greatest probability that one of them has under the
    // grammar's `@p` weights, and `--prob` the sum of their probabilities.
    if count {
        let n = grammar.count_parses(&input);
        outln!("{n}");
        return if n > 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    if best || prob {
        let p = if best { grammar.best_parse_prob(&input) } else { grammar.total_prob(&input) };
        outln!("{p}");
        return if p > 0.0 { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }

    match grammar.parse_input(&input) {
        Some(node) => {
            outln!("{}", node.sexpr());
            ExitCode::SUCCESS
        }
        None => {
            outln!("no parse");
            ExitCode::FAILURE
        }
    }
}

/// The usage `trex bpe` prints.
const BPE_USAGE: &str =
    "usage: trex bpe (train CORPUS [--merges K] [--max-bytes N] | encode (--text STRING | FILE) --model MODEL)";

/// Print what `trex bpe --help` shows.
fn print_bpe_help() {
    outln!("{BPE_USAGE}");
    outln!("  train learns a subword (BPE) tokenizer from a corpus and prints its merges:");
    outln!("        --merges K of them (1000 by default), from the first N bytes with --max-bytes N");
    outln!("  encode segments text into the subwords of a learned --model");
    outln!("  a FILE that begins with a dash goes after --");
}

fn run_bpe(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("train") => run_bpe_train(&args[1..]),
        Some("encode") => run_bpe_encode(&args[1..]),
        Some("-h" | "--help") => {
            print_bpe_help();
            ExitCode::SUCCESS
        }
        _ => {
            out::say!("{BPE_USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn run_bpe_train(args: &[String]) -> ExitCode {
    let mut corpus_path: Option<String> = None;
    let mut merges = 1000usize;
    let mut max_bytes: Option<usize> = None;
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        match args[i].as_str() {
            path if paths_only || !is_flag(path) => {
                if corpus_path.is_some() {
                    return second_input("bpe train", path);
                }
                corpus_path = Some(path.to_string());
            }
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_bpe_help();
                return ExitCode::SUCCESS;
            }
            "--merges" => {
                i += 1;
                merges = flag_value_or_fail!("bpe train", args, i, "--merges");
            }
            "--max-bytes" => {
                i += 1;
                max_bytes = Some(flag_value_or_fail!("bpe train", args, i, "--max-bytes"));
            }
            flag => return unknown_flag("bpe train", flag),
        }
        i += 1;
    }
    let Some(path) = corpus_path else {
        out::say!("trex bpe train: no corpus given");
        return ExitCode::FAILURE;
    };
    let corpus = match read_input(&path) {
        Ok(b) => b,
        Err(why) => {
            out::say!("trex: {why}");
            return ExitCode::FAILURE;
        }
    };
    let bytes = match max_bytes {
        Some(cap) => trex::bpe::sample(&corpus, cap),
        None => &corpus[..],
    };
    let t = std::time::Instant::now();
    let bpe = trex::bpe::Bpe::train(bytes, merges);
    out::say!(
        "trex bpe: learned {} merges from {} bytes in {:.1}s",
        bpe.len(),
        bytes.len(),
        t.elapsed().as_secs_f64()
    );
    out::write(&bpe.to_lines());
    ExitCode::SUCCESS
}

fn run_bpe_encode(args: &[String]) -> ExitCode {
    const COMMAND: &str = "bpe encode";
    let mut text: Option<Vec<u8>> = None;
    let mut model_path: Option<String> = None;
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        match args[i].as_str() {
            path if paths_only || !is_flag(path) => match one_input(COMMAND, text.is_some(), path) {
                Ok(b) => text = Some(b),
                Err(failed) => return failed,
            },
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_bpe_help();
                return ExitCode::SUCCESS;
            }
            flag @ ("--text" | "--model") => {
                i += 1;
                let Some(value) = args.get(i).cloned() else {
                    out::say!("trex: {flag} needs a value");
                    return ExitCode::FAILURE;
                };
                match flag {
                    "--model" => model_path = Some(value),
                    _ if text.is_some() => return second_input(COMMAND, flag),
                    _ => text = Some(value.into_bytes()),
                }
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let (Some(text), Some(model_path)) = (text, model_path) else {
        out::say!("trex bpe encode: needs (--text STRING | FILE) and --model MODEL");
        return ExitCode::FAILURE;
    };
    let model = match trex::encoding::read_text(&model_path) {
        Ok(s) => s,
        Err(e) => {
            out::say!("trex: cannot read model {model_path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let bpe = match trex::bpe::Bpe::parse(&model) {
        Ok(bpe) => bpe,
        Err(e) => {
            out::say!("trex bpe encode: {model_path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    outln!("{}", bpe.encode(&text).join(" "));
    ExitCode::SUCCESS
}

fn run_observe(args: &[String]) -> ExitCode {
    const COMMAND: &str = "observe";
    let mut input: Option<Vec<u8>> = None;
    let mut show_field = false;
    let mut show_contested = false;
    let mut grain = trex::ast::Grain::Byte;
    let mut cfg = trex::observation::ObservationConfig::default();
    let mut gap_given = false;
    let mut decls = trex::Declarations::new();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--field" => show_field = true,
            "--contested" => show_contested = true,
            "--contested-threshold" => {
                i += 1;
                cfg.contested_threshold = cut_value_or_fail!("observe", args, i, "--contested-threshold");
                if !(0.0..=1.0).contains(&cfg.contested_threshold) {
                    out::say!(
                        "trex observe: --contested-threshold {} names no disagreement: a disagreement runs 0 to 1",
                        cfg.contested_threshold
                    );
                    return ExitCode::FAILURE;
                }
            }
            "--contested-min-gap" => {
                i += 1;
                cfg.contested_min_gap = flag_value_or_fail!("observe", args, i, "--contested-min-gap");
                gap_given = true;
            }
            "--grain" => {
                i += 1;
                grain = match args.get(i).map(String::as_str).map(trex::ast::Grain::parse) {
                    Some(Some(g)) => g,
                    Some(None) => {
                        out::say!("trex observe: unknown grain '{}' (byte|token|super)", args[i]);
                        return ExitCode::FAILURE;
                    }
                    None => {
                        out::say!("trex observe: --grain needs a grain (byte|token|super)");
                        return ExitCode::FAILURE;
                    }
                };
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex observe: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    use trex::ast::Grain;
    use trex::observation;
    if gap_given && grain != Grain::Byte {
        out::say!(
            "trex observe: --contested-min-gap spaces the byte grain's contested points; the token and super grains keep every local maximum"
        );
        return ExitCode::FAILURE;
    }
    if grain == Grain::Byte && !decls.set().is_empty() {
        out::say!("trex observe: declarations decide how tokens are read, and the byte grain reads bytes; --grain token or super reads them");
        return ExitCode::FAILURE;
    }
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);
    // Each unit's byte span: one byte, one significant token or one supertoken.
    let (f, spans, unit): (Arc<observation::ObservationField>, Vec<(usize, usize)>, &str) = match grain {
        Grain::Byte => {
            let field = if input.len() < HEAVY_FIELD_ACROSS_FROM {
                Arc::new(observation::analyze_with(&input, &cfg))
            } else {
                observation::analyze_in(input.as_slice(), &cfg)
            };
            (field, (0..input.len()).map(|b| (b, b + 1)).collect(), "byte")
        }
        Grain::Token => {
            let sig = lex_declared(&input, &decls, true);
            (Arc::new(observation::analyze_tokens(&sig, &cfg)), sig.iter().map(|t| (t.start(), t.end())).collect(), "token")
        }
        Grain::Super => {
            let units = layered.units(&lex_declared(&input, &decls, false), &input);
            (Arc::new(observation::analyze_supertokens(&units, &cfg)), units.iter().map(|u| (u.start, u.end)).collect(), "supertoken")
        }
    };
    match grain {
        Grain::Byte => outln!("trex observe: {} bytes, {} contested point(s)", input.len(), f.contested.len()),
        Grain::Token | Grain::Super => outln!(
            "trex observe ({} grain{}): {} bytes, {} {unit}s, {} contested point(s)",
            grain.name(),
            layer_said(&layered),
            input.len(),
            spans.len(),
            f.contested.len()
        ),
    }
    if let Some(&idx) = f.contested.iter().max_by(|&&a, &&b| {
        f.frames[a]
            .disagreement
            .partial_cmp(&f.frames[b].disagreement)
            .unwrap_or(std::cmp::Ordering::Equal)
    }) {
        outln!(
            "  peak observer-dependence: {:.2} at byte {}",
            f.frames[idx].disagreement,
            spans[idx].0
        );
    }
    if show_contested {
        outln!("  contested points ({}):", f.contested.len());
        out::listed(f.contested.len(), LINE_NS, |k, text| {
            let b = spans[f.contested[k]].0;
            let lo = b.saturating_sub(10);
            let preview = out::preview(&input[lo..(b + 14).min(input.len())]);
            line_to!(text, "    @{b:>6}  ...{preview}...");
        });
    }
    if show_field {
        let n = f.frames.len();
        let hop = (n / 24).max(1);
        outln!("  vantage (causal | anticausal | centered | disagree), {} {unit}s:", every(hop, n));
        let mut t = 0;
        while t < n {
            let fr = &f.frames[t];
            let (s, e) = spans[t];
            match grain {
                Grain::Byte => outln!(
                    "    @{s:>6}  c={:.2} a={:.2} m={:.2} |d|={:.2}",
                    fr.causal, fr.anticausal, fr.centered, fr.disagreement
                ),
                Grain::Token | Grain::Super => {
                    let w = out::preview(&input[s..e]);
                    outln!(
                        "    @{s:>6}  {:<14} c={:.2} a={:.2} m={:.2} |d|={:.2}",
                        format!("{w:.14}"),
                        fr.causal,
                        fr.anticausal,
                        fr.centered,
                        fr.disagreement
                    );
                }
            }
            t += hop;
        }
    }
    ExitCode::SUCCESS
}

fn run_gravity(args: &[String]) -> ExitCode {
    const COMMAND: &str = "gravity";
    let mut input: Option<Vec<u8>> = None;
    let mut grain = trex::ast::Grain::Token;
    let mut group: Option<trex::orbit::OrbitGroup> = None;
    let mut show_field = false;
    let mut show_strain = false;
    let mut show_bound = false;
    let mut show_classes = false;
    let mut top = 8usize;
    let mut limit = usize::MAX;
    let mut decls = trex::Declarations::new();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--field" => show_field = true,
            "--strain" => show_strain = true,
            "--bound" => show_bound = true,
            "--classes" => show_classes = true,
            "--top" => {
                i += 1;
                top = flag_value_or_fail!("gravity", args, i, "--top");
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("gravity", args, i, "--limit");
            }
            "--grain" => {
                i += 1;
                grain = match args.get(i).map(String::as_str).map(trex::ast::Grain::parse) {
                    Some(Some(g)) => g,
                    Some(None) => {
                        out::say!("trex gravity: unknown grain '{}' (byte|token|super)", args[i]);
                        return ExitCode::FAILURE;
                    }
                    None => {
                        out::say!("trex gravity: --grain needs a grain (byte|token|super)");
                        return ExitCode::FAILURE;
                    }
                };
            }
            "--group" => {
                i += 1;
                let Some(name) = args.get(i) else {
                    out::say!("trex gravity: --group needs a value");
                    return ExitCode::FAILURE;
                };
                let Some(g) = trex::orbit::OrbitGroup::parse(name) else {
                    out::say!(
                        "trex gravity: unknown group '{name}' (use identity, case, case/ascii, case/full, case/lower, shape, notation, e8, ip, url, time, path, fold, numeric, or a typed relation such as subnet/24, domain or day)"
                    );
                    return ExitCode::FAILURE;
                };
                group = Some(g);
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex gravity: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    use trex::ast::Grain;
    if grain == Grain::Byte && !decls.set().is_empty() {
        out::say!(
            "trex gravity: declarations decide how tokens are read, and the byte grain reads bytes; --grain token or super reads them"
        );
        return ExitCode::FAILURE;
    }
    if group.is_some() && grain != Grain::Token {
        out::say!("trex gravity: --group types tokens by their text, which the token grain reads; --grain token reads them");
        return ExitCode::FAILURE;
    }
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);
    let toks = if grain == Grain::Byte { Vec::new() } else { lex_declared(&input, &decls, false) };
    let r = match group {
        Some(g) => trex::gravity::Readings::read_orbits(g, &input, &toks),
        None if grain == Grain::Super => trex::gravity::Readings::read_units(&layered.units(&toks, &input), &toks),
        None => trex::gravity::Readings::read(grain, &input, &toks),
    };
    let unit = match grain {
        Grain::Byte => "byte",
        Grain::Token => "token",
        Grain::Super => "supertoken",
    };
    // A unit as a reader would name it: a byte by its label, a token or a
    // supertoken by its text on one line.
    let named = |u: usize| -> String {
        match grain {
            Grain::Byte => r.type_label(r.type_of(u)),
            Grain::Token | Grain::Super => {
                let (s, e) = r.span_of(u);
                out::preview(&input[s..e])
            }
        }
    };
    // A type named in a sentence or a list, in quotes: a byte as a character
    // literal, escaped as `u8::escape_ascii` escapes it with a double quote
    // left bare, and a token's or a supertoken's key by its label.
    let quoted_type = |ty: u32| -> String {
        match grain {
            Grain::Byte => match u8::try_from(ty).expect("a byte-grain type is a byte") {
                b'"' => "'\"'".to_string(),
                b => format!("'{}'", b.escape_ascii()),
            },
            Grain::Token | Grain::Super => format!("'{}'", r.type_label(ty)),
        }
    };
    // A unit named in a sentence: a byte as its quoted type, and a token's or
    // a supertoken's text in quotes.
    let quoted = |u: usize| -> String {
        match grain {
            Grain::Byte => quoted_type(r.type_of(u)),
            Grain::Token | Grain::Super => format!("'{}'", named(u)),
        }
    };
    let classes = r.classes();
    let strained = r.most_strained(top);
    let weakest = r.weakest_cuts(top);
    match grain {
        Grain::Byte => outln!(
            "trex gravity (byte grain): {} bytes, {} types, {} gravity class(es)",
            input.len(),
            r.types(),
            classes.len()
        ),
        Grain::Token | Grain::Super => match group {
            Some(g) => outln!(
                "trex gravity ({} grain, typed by {}): {} bytes, {} {unit}s, {} types, {} gravity class(es)",
                grain.name(),
                g.label(),
                input.len(),
                r.len(),
                r.types(),
                classes.len()
            ),
            None => outln!(
                "trex gravity ({} grain{}): {} bytes, {} {unit}s, {} types, {} gravity class(es)",
                grain.name(),
                layer_said(&layered),
                input.len(),
                r.len(),
                r.types(),
                classes.len()
            ),
        },
    }
    if let Some(&u) = strained.first() {
        let reading = r.reading_of(u);
        if let (Some(s), Some(p)) = (reading.strain, reading.strain_percentile) {
            outln!("  most strain: {s:.2} bits at {} (byte {}, percentile {p:.0})", quoted(u), r.start_of(u));
        }
    }
    if let Some(&u) = weakest.first() {
        let reading = r.reading_of(u);
        if let (Some(b), Some(p)) = (reading.bound, reading.bound_percentile) {
            outln!(
                "  weakest cut: {b:.2} bits per pair before {} (byte {}, percentile {p:.0})",
                quoted(u),
                r.start_of(u)
            );
        }
    }
    let with_reading = r.len().saturating_sub(1);
    if show_strain {
        outln!("  most strained ({} of {with_reading} {unit}s with a reading):", strained.len());
        for &u in &strained {
            let reading = r.reading_of(u);
            if let (Some(s), Some(p)) = (reading.strain, reading.strain_percentile) {
                outln!("    @{:>6}  {:<14} {s:>7.2} bits  percentile {p:>3.0}", r.start_of(u), format!("{:.14}", named(u)));
            }
        }
    }
    if show_bound {
        outln!("  weakest cuts ({} of {with_reading}), each before the {unit} named:", weakest.len());
        for &u in &weakest {
            let reading = r.reading_of(u);
            if let (Some(b), Some(p)) = (reading.bound, reading.bound_percentile) {
                outln!(
                    "    @{:>6}  {:<14} {b:>7.2} bits per pair  percentile {p:>3.0}",
                    r.start_of(u),
                    format!("{:.14}", named(u))
                );
            }
        }
    }
    if show_classes {
        outln!("  gravity classes ({}):", classes.len());
        for g in &classes {
            let types: Vec<String> = g.types.iter().map(|&t| quoted_type(t)).collect();
            outln!("    class {:>2}: {} {unit}s of {}", g.class, g.units, types.join(", "));
        }
    }
    if show_field {
        outln!(
            "  per-{unit} (offset, {unit}, strain in bits and its percentile, bound in bits per pair and its percentile, class):"
        );
        let shown = r.len().min(limit);
        out::listed(shown, 3 * LINE_NS, |u, text| {
            let reading = r.reading_of(u);
            let pair = |v: Option<f32>, p: Option<f64>| match (v, p) {
                (Some(v), Some(p)) => format!("{v:>7.2} {p:>5.0}"),
                _ => format!("{:>7} {:>5}", "-", "-"),
            };
            let class = match r.class_of(r.type_of(u)) {
                Some(c) => c.to_string(),
                None => "-".to_string(),
            };
            line_to!(
                text,
                "    @{:>6}  {:<14} {}  {}  {class:>2}",
                r.start_of(u),
                format!("{:.14}", named(u)),
                pair(reading.strain, reading.strain_percentile),
                pair(reading.bound, reading.bound_percentile)
            );
        });
        if r.len() > shown {
            outln!("    ... (+{} more {unit}s; raise --limit)", r.len() - shown);
        }
    }
    ExitCode::SUCCESS
}

fn run_context(args: &[String]) -> ExitCode {
    const COMMAND: &str = "context";
    let mut input: Option<Vec<u8>> = None;
    let mut fold = trex::context::Fold::Window;
    let mut show_field = false;
    let mut show_period = false;
    let mut show_agreement = false;
    let mut cfg = trex::context::ContextConfig::default();
    let mut limit = usize::MAX;
    let mut decls = trex::Declarations::new();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--field" => show_field = true,
            "--period" => show_period = true,
            "--agreement" => show_agreement = true,
            "--fold" => {
                i += 1;
                let names = trex::context::Fold::NAMES.join("|");
                fold = match args.get(i).map(String::as_str).map(trex::context::Fold::parse) {
                    Some(Some(f)) => f,
                    Some(None) => {
                        out::say!("trex context: unknown fold '{}' ({names})", args[i]);
                        return ExitCode::FAILURE;
                    }
                    None => {
                        out::say!("trex context: --fold needs a fold ({names})");
                        return ExitCode::FAILURE;
                    }
                };
            }
            "--token-window" => {
                i += 1;
                cfg.token_window = flag_value_or_fail!("context", args, i, "--token-window");
            }
            "--unit-window" => {
                i += 1;
                cfg.unit_window = flag_value_or_fail!("context", args, i, "--unit-window");
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("context", args, i, "--limit");
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex context: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    if cfg.token_window == 0 || cfg.unit_window == 0 {
        out::say!("trex context: a window folds at least one unit; --token-window and --unit-window take 1 or more");
        return ExitCode::FAILURE;
    }
    use trex::context::Fold;
    // The context always reads the supertoken grain: its unit folds.
    let layered = layer_or_fail!(COMMAND, layers, trex::ast::Grain::Super, &input);
    let toks = lex_declared(&input, &decls, false);
    // The folds are read only for what --field and --period print: each
    // token's context and its column of the record period.
    let c = if show_field || show_period {
        trex::context::Contexts::read_layered(&toks, &input, &cfg, &layered)
    } else {
        trex::context::Contexts::read_layered_without_folds(&toks, &input, &layered)
    };
    let sig: Vec<usize> = (0..toks.len()).filter(|&i| toks[i].is_significant()).collect();
    let text_of = |s: usize, e: usize| out::preview(&input[s..e]);
    outln!(
        "trex context ({} fold{}): {} bytes, {} tokens, {} supertokens",
        fold.name(),
        layer_said(&layered),
        input.len(),
        sig.len(),
        c.supers.units.len()
    );
    match c.related.period {
        Some(p) => {
            let live: Vec<String> = c.live_periods.iter().map(u16::to_string).collect();
            outln!("  record period: {p} tokens (live periods {})", live.join(", "));
        }
        None => outln!("  record period: none"),
    }
    let (regime, shape, seam) = c.field.alignment();
    outln!(
        "  alignment: regime {regime:.2}, shape {shape:.2}, seam {seam:.2} of supertokens at their role's usual offset"
    );
    if show_period {
        outln!("  per-token column of the record period:");
        let shown = sig.len().min(limit);
        out::listed(shown, LINE_NS, |k, text| {
            let t = sig[k];
            let column = match c.phase_of(t) {
                Some(p) => p.to_string(),
                None => "-".to_string(),
            };
            line_to!(text, "    @{:>6}  {:<14} {column:>3}", toks[t].start(), format!("{:.14}", text_of(toks[t].start(), toks[t].end())));
        });
        if sig.len() > shown {
            outln!("    ... (+{} more tokens; raise --limit)", sig.len() - shown);
        }
    }
    if show_agreement {
        outln!(
            "  per-supertoken (role, then the nearest spectral change point, shape change point and seam cut, in tokens from its start):"
        );
        let shown = c.field.agreement.len().min(limit);
        out::listed(shown, 2 * LINE_NS, |u, text| {
            let (unit, a) = (&c.supers.units[u], &c.field.agreement[u]);
            let off = |o: Option<i32>| match o {
                Some(o) => format!("{o:>4}"),
                None => format!("{:>4}", "-"),
            };
            line_to!(
                text,
                "    @{:>6}  {:<14} {:<8} {} {} {}",
                unit.start,
                format!("{:.14}", text_of(unit.start, unit.end)),
                a.role.label(),
                off(a.regime),
                off(a.shape),
                off(a.seam)
            );
        });
        if c.field.agreement.len() > shown {
            outln!("    ... (+{} more supertokens; raise --limit)", c.field.agreement.len() - shown);
        }
    }
    if show_field {
        let what = match fold {
            Fold::Window => "the window of tokens before each",
            Fold::Unit => "the supertoken holding each",
            Fold::Units => "the window of supertokens ending at the one holding each",
            Fold::Enclosing => "the heads of the brackets enclosing each",
            Fold::Echo => "the earlier occurrences of each one's key",
            Fold::Regime => "the tokens since the last spectral change point",
            Fold::Phase => "the earlier tokens at each one's column of the record period",
            Fold::Key => "the values each one's key was bound to before",
        };
        outln!("  per-token context, {what}:");
        let shown = sig.len().min(limit);
        out::listed(shown, 10 * LINE_NS, |k, text| {
            let t = sig[k];
            let p = c.at(fold, t);
            let over = p.magnitude.count;
            line_to!(
                text,
                "    @{:>6}  {:<14} over {over}",
                toks[t].start(),
                format!("{:.14}", text_of(toks[t].start(), toks[t].end()))
            );
            if over == 0 {
                return;
            }
            line_to!(
                text,
                "        magnitude: mean {:.2}, spread {:.2}, max {:.2}",
                p.magnitude.mean(),
                p.magnitude.std_dev(),
                p.magnitude.max
            );
            line_to!(text, "        stress: mean {:.2}, max {}", p.stress.mean_depth(), p.stress.max_depth);
            line_to!(
                text,
                "        spectral: entropy {:.2}, period {}, strength {:.2}",
                p.spectral.mean_entropy(),
                p.spectral.period,
                p.spectral.period_strength
            );
            line_to!(text, "        echo: novel {}, echoed {}", p.echo.novel, p.echo.echoed);
            line_to!(
                text,
                "        observation: causal {:.2}, anticausal {:.2}, centered {:.2}, disagreement {:.2}, disagreement max {:.2}, contested {}",
                p.observation.mean_causal(),
                p.observation.mean_anticausal(),
                p.observation.mean_centered(),
                p.observation.mean_disagreement(),
                p.observation.disagreement_max,
                p.observation.contested
            );
            line_to!(
                text,
                "        seam: forward {:.2}, backward {:.2}, strength {:.2}, strength max {:.2}, cuts {}",
                p.seam.mean_fwd(),
                p.seam.mean_bwd(),
                p.seam.mean_strength(),
                p.seam.strength_max,
                p.seam.cuts
            );
            line_to!(
                text,
                "        flow: slope {:.2}, rising {}, falling {}, steady {}, momentum {}, reversals {}",
                p.flow.mean_slope(),
                p.flow.rising,
                p.flow.falling,
                p.flow.steady,
                p.flow.momentum_max,
                p.flow.reversals
            );
        });
        if sig.len() > shown {
            outln!("    ... (+{} more tokens; raise --limit)", sig.len() - shown);
        }
    }
    ExitCode::SUCCESS
}

fn run_clock(args: &[String]) -> ExitCode {
    const COMMAND: &str = "clock";
    let mut input: Option<Vec<u8>> = None;
    let mut spans = 0usize;
    let mut grain = trex::ast::Grain::Byte;
    let mut limit = usize::MAX;
    let mut limit_given = false;
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--spans" => {
                i += 1;
                spans = flag_value_or_fail!(COMMAND, args, i, "--spans");
            }
            "--grain" => {
                i += 1;
                grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!(COMMAND, args, i, "--limit");
                limit_given = true;
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex clock: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);
    let times = match trex::event_time::EventTimes::read(&input, trex::typed::Clock::current()) {
        Ok(times) => times,
        Err(why) => {
            out::say!("trex clock: {why}");
            return ExitCode::FAILURE;
        }
    };
    // The supertokens, at the supertoken grain.
    let units = (grain == trex::ast::Grain::Super).then(|| layered.units(&lex_declared(&input, &trex::Declarations::new(), false), &input));
    let units_said = units.as_ref().map_or_else(String::new, |units| format!(", {} supertokens", units.len()));
    outln!(
        "trex clock{}: {} bytes{units_said}, dated timestamps: {}, timestamps with no date: {}",
        if units.is_some() { format!(" (super grain{})", layer_said(&layered)) } else { String::new() },
        input.len(),
        times.instants.len(),
        times.undated
    );
    print_clock(&input, &times, 0, &times.whole(), "  ");
    if spans > 0 {
        outln!("  spans:");
        let len = input.len() as u128;
        for k in 0..spans as u128 {
            let (start, end) = ((len * k / spans as u128) as usize, (len * (k + 1) / spans as u128) as usize);
            outln!("    bytes {start}..{end}:");
            print_clock(&input, &times, start, &times.span(start, end), "      ");
        }
    }
    if let Some(units) = &units {
        let what = "dated timestamps; steps forward, at the same time and back";
        list_units(&input, units, limit_given.then_some(limit), what, |_, (start, end)| {
            let run = times.span(start, end);
            format!("n={:<4} fwd={:<4} same={:<4} back={}", run.stamps, run.forward, run.same_time, run.back)
        });
    }
    ExitCode::SUCCESS
}

/// The lines `trex clock` prints of `run`, the reading of the stamps of the
/// lines of `input` that start at byte `from` or after it, each line opened
/// by `indent`.
fn print_clock(
    input: &[u8],
    times: &trex::event_time::EventTimes,
    from: usize,
    run: &trex::event_time::EventTime,
    indent: &str,
) {
    if run.stamps == 0 {
        outln!("{indent}no dated timestamp");
        return;
    }
    // The line, from 1, of the run's stamp numbered `k` from its first, 0.
    let first = times.starts.partition_point(|&s| s < from);
    let line_of = |k: u64| trex::byte_simd::count_byte(&input[..times.starts[first + k as usize]], b'\n') + 1;
    let ms = |ns: f64| ns / 1e6;
    outln!("{indent}from each timestamp to the next: forward {}, same time {}, back {}", run.forward, run.same_time, run.back);
    match run.mean_gap() {
        Some(mean) => {
            let variation = match run.gap_variation() {
                Some(cv) => format!(", variation {cv:.3}"),
                None => String::new(),
            };
            outln!(
                "{indent}steps forward: average {:.3} ms{variation}, longest {:.3} ms, ending at line {}",
                ms(mean),
                ms(run.longest_gap.0 as f64),
                line_of(run.longest_gap.1)
            );
        }
        None => outln!("{indent}steps forward: none"),
    }
    if run.back > 0 {
        outln!("{indent}largest step back: {:.3} ms, back to line {}", ms(run.largest_back.0 as f64), line_of(run.largest_back.1));
    }
    if let Some(span) = run.span_seconds() {
        let rate = match run.per_second() {
            Some(rate) => format!(", {rate:.3} timestamps a second"),
            None => String::new(),
        };
        outln!("{indent}earliest to latest timestamp: {span:.3} s{rate}");
    }
}

fn run_units(args: &[String]) -> ExitCode {
    const COMMAND: &str = "units";
    let mut input: Option<Vec<u8>> = None;
    let mut below: Option<String> = None;
    let mut key: Option<String> = None;
    let mut group: Option<trex::orbit::OrbitGroup> = None;
    let mut limit = usize::MAX;
    let mut decls = trex::Declarations::new();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--below" | "--key" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex units: {arg} needs a value");
                    return ExitCode::FAILURE;
                };
                if arg == "--below" {
                    below = Some(v.clone());
                } else {
                    key = Some(v.clone());
                }
            }
            "--group" => {
                i += 1;
                let Some(name) = args.get(i) else {
                    out::say!("trex units: --group needs a value");
                    return ExitCode::FAILURE;
                };
                let Some(g) = trex::orbit::OrbitGroup::parse(name) else {
                    out::say!(
                        "trex units: unknown group '{name}' (use identity, case, case/ascii, case/full, case/lower, shape, notation, e8, ip, url, time, path, fold, numeric, or a typed relation such as subnet/24, domain or day)"
                    );
                    return ExitCode::FAILURE;
                };
                group = Some(g);
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("units", args, i, "--limit");
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex units: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    use trex::supertoken::UnitKey;
    let key = match (key.as_deref(), group) {
        (None | Some("text"), None) => UnitKey::Text,
        (Some("folded"), None) => UnitKey::Folded,
        (Some("orbit"), Some(g)) => UnitKey::Orbit(g),
        (Some("orbit"), None) => UnitKey::Orbit(trex::orbit::OrbitGroup::Identity),
        (None | Some("text" | "folded"), Some(_)) => {
            out::say!("trex units: --group names the group --key orbit reads each token under; give --key orbit");
            return ExitCode::FAILURE;
        }
        (Some(other), _) => {
            out::say!("trex units: --key takes text, folded or orbit, not '{other}'");
            return ExitCode::FAILURE;
        }
    };
    let (layered, under) = match layers.with_below(below.as_deref(), &input) {
        Ok(pair) => pair,
        Err(e) => {
            out::say!("trex units: {e}");
            return ExitCode::FAILURE;
        }
    };
    let toks = lex_declared(&input, &decls, false);
    let units = layered.units(&toks, &input);
    let lower = under.as_ref().map(|l| l.units(&toks, &input));
    let relations = match trex::supertoken::unit_relations(&units, &toks, &input, None, key, lower.as_deref()) {
        Ok(r) => r,
        Err(e) => {
            out::say!("trex units: {e}");
            return ExitCode::FAILURE;
        }
    };
    let keyed = match key {
        UnitKey::Text => "text".to_string(),
        UnitKey::Folded => "folded text".to_string(),
        UnitKey::Orbit(g) => format!("tokens under {}", g.label()),
    };
    let held = match &under {
        Some(l) => format!(", holding the {} layer's units", l.name()),
        None => String::new(),
    };
    let echoed = relations.iter().filter(|r| r.echo.nearest.is_some()).count();
    let shaped = relations.iter().filter(|r| r.shape.nearest.is_some()).count();
    outln!(
        "trex units ({} layer{held}, keyed by {keyed}): {} bytes, {} units, {echoed} after one of their key, {shaped} after one of their shape",
        layered.name(),
        input.len(),
        units.len()
    );
    let holding = if under.is_some() { "; the units below inside it and crossing its end, and the fewest, most and mean tokens of those inside" } else { "" };
    outln!(
        "  each unit (index, offset and text; the nearest earlier unit of its key and how many earlier units have it; the same of its shape; the seam before it; the bound after it{holding}):"
    );
    let text_of = |s: usize, e: usize| out::preview(&input[s..e]);
    let earlier = |e: &trex::supertoken::Earlier| match e.nearest {
        Some(n) => format!("{n:>5} {:>3}", e.count),
        None => format!("{:>5} {:>3}", "-", e.count),
    };
    let reading = |v: Option<f32>| match v {
        Some(v) => format!("{v:>6.2}"),
        None => format!("{:>6}", "-"),
    };
    let shown = relations.len().min(limit);
    out::listed(shown, 3 * LINE_NS, |k, text| {
        let (r, u) = (&relations[k], &units[k]);
        let holds = match r.holds {
            Some(c) => match c.sizes {
                Some(s) => format!("  holds {:>3} crossing {:>2}  tokens {}-{} mean {:.2}", c.units, c.crossing, s.fewest, s.most, s.mean),
                None => format!("  holds {:>3} crossing {:>2}", c.units, c.crossing),
            },
            None => String::new(),
        };
        line_to!(
            text,
            "    #{k:<5} @{:>6}  {:<14}  echo {}  shape {}  seam {}  bound {}{holds}",
            u.start,
            format!("{:.14}", text_of(u.start, u.end)),
            earlier(&r.echo),
            earlier(&r.shape),
            reading(r.seam),
            reading(r.bound)
        );
    });
    if relations.len() > shown {
        outln!("    ... (+{} more units; raise --limit)", relations.len() - shown);
    }
    ExitCode::SUCCESS
}

fn run_flow(args: &[String]) -> ExitCode {
    const COMMAND: &str = "flow";
    let mut input: Option<Vec<u8>> = None;
    let mut over = trex::flow::Signal::Magnitude;
    let mut show_field = false;
    let mut show_reversals = false;
    let mut show_analytic = false;
    let mut by_super = false;
    let mut cfg = trex::flow::FlowConfig::default();
    let mut limit = usize::MAX;
    let mut decls = trex::Declarations::new();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--field" => show_field = true,
            "--reversals" => show_reversals = true,
            "--analytic" => show_analytic = true,
            "--steady-band" => {
                i += 1;
                cfg.steady_band = cut_value_or_fail!("flow", args, i, "--steady-band");
            }
            "--window" => {
                i += 1;
                cfg.window = flag_value_or_fail!("flow", args, i, "--window");
            }
            "--grain" => {
                i += 1;
                by_super = match args.get(i).map(String::as_str) {
                    Some("token") => false,
                    Some("super") => true,
                    Some(other) => {
                        out::say!("trex flow: unknown grain '{other}' (token|super)");
                        return ExitCode::FAILURE;
                    }
                    None => {
                        out::say!("trex flow: --grain needs a grain (token|super)");
                        return ExitCode::FAILURE;
                    }
                };
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("flow", args, i, "--limit");
            }
            "--signal" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --signal needs a signal (magnitude|stress|length)");
                    return ExitCode::FAILURE;
                };
                match trex::flow::Signal::parse(v) {
                    Some(s) => over = s,
                    None => {
                        out::say!("trex: unknown flow signal '{v}' (magnitude|stress|length)");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex flow: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    use trex::flow;
    let grain = if by_super { trex::ast::Grain::Super } else { trex::ast::Grain::Token };
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);
    let (toks, units, f, analytic, unit) = if by_super {
        let toks = lex_declared(&input, &decls, false);
        let units = layered.units(&toks, &input);
        let f = flow::analyze_supertokens_with(&toks, &units, &input, over, &cfg);
        let analytic = show_analytic.then(|| flow::analytic_supertokens(&toks, &units, &input, over));
        (Vec::new(), units, f, analytic, "supertoken")
    } else {
        let toks = lex_declared(&input, &decls, true);
        let f = if over == flow::Signal::Magnitude && input.len() >= ACROSS_FROM {
            flow::analyze_across_cores_with(&toks, &input, &cfg)
        } else {
            flow::analyze_with(&toks, &input, over, &cfg)
        };
        let analytic = show_analytic.then(|| flow::analytic(&toks, &input, over));
        (toks, Vec::new(), f, analytic, "token")
    };
    // Where unit `k` is: the supertoken's span at that grain, else the token's.
    let span = |k: usize| if by_super { (units[k].start, units[k].end) } else { (toks[k].start(), toks[k].end()) };
    outln!(
        "trex flow (signal {}{}): {} bytes, {} {unit}s, {} reversal(s)",
        over.label(),
        layer_said(&layered),
        input.len(),
        f.n_tokens,
        f.reversals.len()
    );
    if let Some(fr) = f.frames.iter().max_by_key(|fr| fr.momentum) {
        let dir = match fr.direction {
            1 => "rising",
            -1 => "falling",
            _ => "steady",
        };
        outln!("  peak momentum: {} ({dir})", fr.momentum);
    }
    if show_field {
        outln!("  per-{unit} ({unit} -> slope | direction | momentum):");
        out::listed(f.frames.len().min(limit), LINE_NS, |k, text| {
            let fr = &f.frames[k];
            let (s, e) = span(k);
            let w = out::token_text(&input[s..e]);
            let arrow = match fr.direction {
                1 => "up",
                -1 => "down",
                _ => "--",
            };
            line_to!(
                text,
                "    {:<14} slope={:>+7.2} {:<4} mom={}",
                format!("{w:.14}"),
                fr.slope,
                arrow,
                fr.momentum
            );
        });
        if f.frames.len() > limit {
            outln!("    ... (+{} more {unit}s; raise --limit)", f.frames.len() - limit);
        }
    }
    if let Some(a) = &analytic {
        // A unit reads the signal `latency` units past it, so the last
        // `latency` units have no full reading and print a dash.
        let read = f.n_tokens.saturating_sub(a.latency);
        outln!("  analytic ({unit} -> amplitude | phase | frequency), latency {} {unit}s:", a.latency);
        out::listed(f.n_tokens.min(limit), 2 * LINE_NS, |k, text| {
            let (s, e) = span(k);
            let w = out::token_text(&input[s..e]);
            if k < read {
                line_to!(
                    text,
                    "    {:<14} amp={:>6.2} phase={:>+6.2} freq={:>+6.2}",
                    format!("{w:.14}"),
                    a.amplitude[k],
                    a.phase[k],
                    a.frequency[k]
                );
            } else {
                line_to!(text, "    {:<14} amp={:>6} phase={:>6} freq={:>6}", format!("{w:.14}"), "-", "-", "-");
            }
        });
        if f.n_tokens > limit {
            outln!("    ... (+{} more {unit}s; raise --limit)", f.n_tokens - limit);
        }
    }
    if show_reversals {
        outln!("  reversals ({}):", f.reversals.len());
        list_places(&input, &f.reversals, limit, "reversals");
    }
    ExitCode::SUCCESS
}

fn run_echo(args: &[String]) -> ExitCode {
    const COMMAND: &str = "echo";
    let mut input: Option<Vec<u8>> = None;
    let mut show_field = false;
    let mut show_structure = false;
    let mut orbit = trex::OrbitGroup::Identity;
    let mut max_period_cv = trex::echo::EchoConfig::default().max_period_cv;
    let mut top = 8usize;
    // --field prints the whole field, and only --limit N bounds it.
    let mut limit = usize::MAX;
    let mut limit_given = false;
    let mut grain = trex::ast::Grain::Token;
    let mut decls = trex::Declarations::new();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--field" => show_field = true,
            "--structure" => show_structure = true,
            "--grain" => {
                i += 1;
                grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--max-period-cv" => {
                i += 1;
                max_period_cv = cut_value_or_fail!("echo", args, i, "--max-period-cv");
            }
            "--top" => {
                i += 1;
                top = flag_value_or_fail!("echo", args, i, "--top");
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("echo", args, i, "--limit");
                limit_given = true;
            }
            "--group" => {
                i += 1;
                let Some(name) = args.get(i) else {
                    out::say!("trex echo: --group needs a value");
                    return ExitCode::FAILURE;
                };
                let Some(g) = trex::OrbitGroup::parse(name) else {
                    out::say!(
                        "trex echo: unknown group '{name}' (use identity, case, case/ascii, case/full, case/lower, shape, notation, e8, ip, url, time, path, fold, numeric, or a typed relation such as subnet/24, domain or day)"
                    );
                    return ExitCode::FAILURE;
                };
                orbit = g;
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex echo: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    use trex::echo;
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);
    let toks = lex_declared(&input, &decls, false);
    let cfg = echo::EchoConfig { orbit, max_period_cv, ..Default::default() };
    let f = if input.len() < HEAVY_FIELD_ACROSS_FROM {
        echo::analyze_with(&toks, &input, &cfg)
    } else {
        echo::analyze_across_cores_with(&toks, &input, &cfg)
    };
    let units = (grain == trex::ast::Grain::Super).then(|| layered.units(&toks, &input));
    let units_said = units.as_ref().map_or_else(String::new, |units| format!(", {} supertokens", units.len()));
    outln!(
        "trex echo{}: {} bytes, {} tokens ({} keyed, {} distinct){units_said}, novelty {:.1}%, echo rate {:.1}%",
        if units.is_some() { format!(" (super grain{})", layer_said(&layered)) } else { String::new() },
        input.len(),
        toks.len(),
        f.keyed,
        f.distinct,
        f.novelty() * 100.0,
        f.echo_rate() * 100.0
    );
    // The strongest echoes: one line per recurring key, most occurrences first.
    let mut best: Vec<&echo::EchoFrame> = f
        .frames
        .iter()
        .filter(|fr| fr.echoed() && fr.back_lag.is_none())
        .collect();
    let recurring = best.len();
    let strongest = |a: &&echo::EchoFrame, b: &&echo::EchoFrame| b.count.cmp(&a.count).then(a.start.cmp(&b.start));
    if top < recurring {
        // Only the top ones are put in order.
        best.select_nth_unstable_by(top, strongest);
        best.truncate(top);
    }
    best.sort_by(strongest);
    if recurring > 0 {
        outln!("  strongest echoes (top {} of {recurring}; first occurrence, count, period, gaps):", best.len());
        for fr in &best {
            let w = out::token_text(&input[fr.start as usize..fr.end as usize]);
            let gaps = match (fr.recurrence(), fr.dispersion()) {
                (Some(recurrence), Some(cv)) => format!("  {} (spread {cv:.3})", recurrence.name()),
                _ => String::new(),
            };
            if fr.period > 0.0 {
                let p = fr.period;
                outln!("    {:<20} x{:<5} period ~{p:.0} B{gaps}", format!("{w:.20}"), fr.count);
            } else {
                outln!("    {:<20} x{:<5}{gaps}", format!("{w:.20}"), fr.count);
            }
        }
    }
    if show_field {
        outln!("  per-token (token -> count | back-lag | novel):");
        let keyed: Vec<_> = f.frames.iter().filter(|fr| fr.keyed).collect();
        out::listed(keyed.len().min(limit), LINE_NS, |k, text| {
            let fr = keyed[k];
            let w = out::token_text(&input[fr.start as usize..fr.end as usize]);
            let lag = fr.back_lag.map_or("-".to_string(), |l| l.to_string());
            line_to!(
                text,
                "    {:<20} x{:<4} back={:>7} {}",
                format!("{w:.20}"),
                fr.count,
                lag,
                if fr.novel() { "novel" } else { "" }
            );
        });
        if keyed.len() > limit {
            outln!("    ... (+{} more tokens; raise --limit)", keyed.len() - limit);
        }
    }
    if show_structure {
        let rhymes = echo::analyze_super_tokens(&toks, &input, &cfg);
        outln!(
            "  structural rhyme (top {} of {} recurring supertoken structures):",
            top.min(rhymes.len()),
            rhymes.len()
        );
        for r in rhymes.iter().take(top) {
            match r.period {
                Some(p) => outln!("    {:<28} x{:<4} period ~{p:.0} B", format!("{:.28}", r.key), r.count),
                None => outln!("    {:<28} x{:<4}", format!("{:.28}", r.key), r.count),
            }
        }
    }
    if let Some(units) = &units {
        let ctx = trex::profile::AxisCtx { echo: Some(&f), ..trex::profile::AxisCtx::new(&input) };
        let tiles: Vec<trex::profile::EchoProfile> = trex::profile::fold_tiles_across_cores(units, &toks, input.len(), &ctx);
        list_units(&input, units, limit_given.then_some(limit), "tokens, first occurrences, echoed", |k, _| {
            let p = &tiles[k];
            format!("n={:<4} novel={:<4} echoed={}", p.count, p.novel, p.echoed)
        });
    }
    ExitCode::SUCCESS
}

fn run_relation(args: &[String]) -> ExitCode {
    const COMMAND: &str = "relation";
    let mut input: Option<Vec<u8>> = None;
    let mut show_edges = false;
    let mut show_field = false;
    let mut show_canonical = false;
    let mut show_references = false;
    let mut limit = usize::MAX;
    let mut limit_given = false;
    let mut grain = trex::ast::Grain::Token;
    let mut decls = trex::Declarations::new();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--edges" => show_edges = true,
            "--field" => show_field = true,
            "--canonical" => show_canonical = true,
            "--references" => show_references = true,
            "--grain" => {
                i += 1;
                grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("relation", args, i, "--limit");
                limit_given = true;
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex relation: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    if grain == trex::ast::Grain::Super && !show_references {
        out::say!("trex relation: --grain super lists each supertoken's references; add --references");
        return ExitCode::FAILURE;
    }
    use trex::relation::{self, RelationKind};
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);
    let toks = lex_declared(&input, &decls, false);
    let r = relation::report(&toks, &input);
    let units = (grain == trex::ast::Grain::Super).then(|| layered.units(&toks, &input));
    let units_said = units.as_ref().map_or_else(String::new, |units| format!(", {} supertokens", units.len()));
    outln!(
        "trex relation{}: {} bytes, {} tokens{units_said}, max depth {}, nesting load {}",
        if units.is_some() { format!(" (super grain{})", layer_said(&layered)) } else { String::new() },
        input.len(),
        r.tokens,
        r.max_depth,
        r.nesting_load
    );
    outln!("  edges: {} encloses, {} operator, {} adjacent", r.encloses, r.operators, r.adjacencies);
    outln!(
        "  holonomy: {} ({} reuse chord(s), {} scope-crossing), net {:+} ({})",
        r.holonomy,
        r.reuse_chords,
        r.scope_crossing_chords,
        r.net_holonomy,
        match r.net_holonomy.signum() {
            1 => "reuse flows inward",
            -1 => "reuse flows outward",
            _ => "balanced",
        }
    );
    outln!(
        "  holography: {} boundary events, {} bulk node(s), holographic defect {} (= reuse chords){}",
        r.boundary_events,
        r.bulk_nodes,
        r.reuse_chords,
        if r.boundary_closed { "" } else { "; boundary NOT closed" }
    );
    outln!(
        "  bulk = {} enclosure edge(s) rebuilt from the boundary + {} holonomy chord(s)",
        r.rebuilt_edges,
        r.reuse_chords
    );
    outln!(
        "  curvature: min {} (sharpest bottleneck), mean {:.2}, {} bridge edge(s)",
        r.min_ricci,
        r.mean_ricci,
        r.bridges
    );
    outln!(
        "  topology: {} nodes, {} edges, b0 {} component(s), b1 {} independent loop(s), euler {}",
        r.topology.nodes,
        r.topology.edges,
        r.topology.components,
        r.topology.cycle_rank,
        r.topology.euler()
    );
    outln!(
        "  geodesic: longest reuse shortcut collapses a {}-token span to one hop",
        r.max_shortcut
    );
    match r.minimal_cut {
        Some(cut) => outln!(
            "  entanglement: peak {}, minimal cut {} crossing(s) before token {}",
            r.peak_entanglement,
            cut.crossings,
            cut.token
        ),
        None => outln!("  entanglement: peak {}", r.peak_entanglement),
    }
    if show_canonical {
        outln!("  canonical form (alpha-equivalence):");
        outln!("    {}", trex::gauge::canonicalize(&toks, &input));
    }
    // The listings read the field; the numbers above are read without it.
    let listed = (show_edges || show_field).then(|| relation::analyze_across_cores(&toks, &input));
    let word = |i: usize| out::token_text(&input[toks[i].span()]);
    if let Some(f) = listed.as_ref().filter(|_| show_edges) {
        let named = |k: RelationKind, label: &str| {
            let edges: Vec<_> = f.edges_of(k).collect();
            out::listed(edges.len().min(limit), LINE_NS, |i, text| {
                let e = edges[i];
                line_to!(text, "    {label:<9} {:>10} -> {}", word(e.from), word(e.to));
            });
            if edges.len() > limit {
                outln!("    ... (+{} more {label} edges; raise --limit)", edges.len() - limit);
            }
        };
        outln!("  directed relations (from -> to):");
        named(RelationKind::Encloses, "encloses");
        named(RelationKind::Operator, "operator");
        named(RelationKind::Adjacent, "adjacent");
        if !f.chords.is_empty() {
            outln!("  reuse chords (from -> to, residual = scope jump):");
            out::listed(f.chords.len().min(limit), LINE_NS, |i, text| {
                let c = &f.chords[i];
                line_to!(text, "    {:>10} -> {:<10} residual {:+}", word(c.from), word(c.to), c.residual);
            });
            if f.chords.len() > limit {
                outln!("    ... (+{} more chords; raise --limit)", f.chords.len() - limit);
            }
        }
    }
    if let Some(f) = listed.as_ref().filter(|_| show_field) {
        outln!("  per-token (token -> depth | enclosing heads, outer first):");
        let enclosed: Vec<usize> = (0..f.frames.len()).filter(|&i| f.frames[i].depth > 0).collect();
        out::listed(enclosed.len().min(limit), 2 * LINE_NS, |k, text| {
            let i = enclosed[k];
            let fr = &f.frames[i];
            let heads: Vec<String> = fr.enclosure.iter().map(|&h| word(h)).collect();
            line_to!(text, "    {:<14} d={:>2}  [{}]", format!("{:.14}", word(i)), fr.depth, heads.join(" > "));
        });
        if enclosed.len() > limit {
            outln!("    ... (+{} more tokens; raise --limit)", enclosed.len() - limit);
        }
    }
    if show_references {
        let refs = trex::selfref::analyze(&toks, &input);
        let p = refs.profile();
        outln!("  references: {} numbers", p.numbers);
        outln!("    lengths: {} matched, {:.1} by chance", p.lengths, p.numbers as f64 * refs.boundary_share());
        outln!(
            "    offsets: {} matched of {}, {:.1} by chance",
            p.offsets,
            p.offsets_made,
            p.offsets_made as f64 * refs.start_share()
        );
        outln!("    links: {}, counts: {}", p.links, p.counts);
        match refs.chains().into_iter().max_by_key(|&(start, records)| (records, std::cmp::Reverse(start))) {
            Some((start, records)) => outln!("    longest chain: {records} records from byte {start}"),
            None => outln!("    no chain of two records or more"),
        }
        if let Some(units) = &units {
            let ctx = trex::profile::AxisCtx { selfref: Some(&refs), ..trex::profile::AxisCtx::new(&input) };
            let tiles: Vec<trex::selfref::SelfRefProfile> = trex::profile::fold_tiles_across_cores(units, &toks, input.len(), &ctx);
            let what = "numbers, lengths, offsets and counts matched";
            list_units(&input, units, limit_given.then_some(limit), what, |k, _| {
                let p = &tiles[k];
                format!("numbers={:<3} lengths={:<3} offsets={:<3} counts={}", p.numbers, p.lengths, p.offsets, p.counts)
            });
        }
    }
    ExitCode::SUCCESS
}

fn run_stress(args: &[String]) -> ExitCode {
    const COMMAND: &str = "stress";
    let mut input: Option<Vec<u8>> = None;
    let mut show_field = false;
    let mut show_peaks = false;
    let mut show_fractures = false;
    let mut show_indentation = false;
    let mut show_unpaired = false;
    let mut limit = usize::MAX;
    let mut limit_given = false;
    let mut grain = trex::ast::Grain::Token;
    let mut cfg = trex::stress::StressConfig::default();
    let mut decls = trex::Declarations::new();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--field" => show_field = true,
            "--peaks" => show_peaks = true,
            "--fractures" => show_fractures = true,
            "--indentation" => show_indentation = true,
            "--unpaired" => show_unpaired = true,
            "--peak-min-depth" => {
                i += 1;
                cfg.peak_min_depth = flag_value_or_fail!("stress", args, i, "--peak-min-depth");
            }
            "--fracture-min-depth" => {
                i += 1;
                cfg.fracture_min_depth = flag_value_or_fail!("stress", args, i, "--fracture-min-depth");
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("stress", args, i, "--limit");
                limit_given = true;
            }
            "--grain" => {
                i += 1;
                grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex stress: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    use trex::stress;
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);
    let toks = lex_declared(&input, &decls, true);
    let f = if input.len() < ACROSS_FROM {
        stress::analyze_with(&toks, &input, &cfg)
    } else {
        stress::analyze_across_cores_with(&toks, &input, &cfg)
    };
    // The whole lex and its supertokens, at the supertoken grain.
    let supers = (grain == trex::ast::Grain::Super).then(|| {
        let full = lex_declared(&input, &decls, false);
        let units = layered.units(&full, &input);
        (full, units)
    });
    let units_said = supers.as_ref().map_or_else(String::new, |(_, units)| format!(", {} supertokens", units.len()));
    outln!(
        "trex stress{}: {} bytes, {} tokens{units_said}, max depth {}, {} peak(s), {} fracture(s)",
        if supers.is_some() { format!(" (super grain{})", layer_said(&layered)) } else { String::new() },
        input.len(),
        f.n_tokens,
        f.max_depth,
        f.peaks.len(),
        f.fractures.len()
    );
    if let Some(fr) = f
        .frames
        .iter()
        .max_by(|a, b| a.load.partial_cmp(&b.load).unwrap_or(std::cmp::Ordering::Equal))
    {
        outln!(
            "  peak load: {:.0} (depth {}, strain {:.0})",
            fr.load, fr.depth, fr.strain
        );
    }
    if show_field {
        outln!("  per-token (token -> depth | strain | load):");
        out::listed(f.frames.len().min(toks.len()).min(limit), LINE_NS, |k, text| {
            let (fr, t) = (&f.frames[k], &toks[k]);
            let (s, e) = (t.start(), t.end());
            let w = out::token_text(&input[s..e]);
            line_to!(
                text,
                "    {:<14} d={:>3} strain={:>5.0} load={:>6.0}",
                format!("{w:.14}"),
                fr.depth,
                fr.strain,
                fr.load
            );
        });
        if f.frames.len() > limit {
            outln!("    ... (+{} more tokens; raise --limit)", f.frames.len() - limit);
        }
    }
    if show_peaks {
        outln!("  stress peaks ({}):", f.peaks.len());
        list_places(&input, &f.peaks, limit, "peaks");
    }
    if show_fractures {
        outln!("  fractures ({}):", f.fractures.len());
        list_places(&input, &f.fractures, limit, "fractures");
    }
    if show_indentation {
        let p = trex::nesting::IndentProfile::of_lines(&input, 0, input.len());
        outln!("  indentation: {} lines, {} blank, {} indented, {} with tabs, {} mixed", p.lines, p.blank, p.indented, p.tabbed, p.mixed);
        if p.step == 0 {
            outln!("    no line is indented");
        } else {
            outln!("    step {} bytes, widest {} ({} steps), rise {}, fall {}", p.step, p.widest, p.depth_of(p.widest), p.rise, p.fall);
        }
    }
    if show_unpaired {
        let p: trex::nesting::BracketProfile = trex::profile::fold_tokens(0, &toks, &trex::profile::AxisCtx::new(&input));
        let brackets: u64 = p.opens.iter().chain(&p.closes).sum();
        outln!("  unpaired brackets: {} of {brackets}", p.unpaired());
        outln!("    kind  opens  closes  unpaired opens  unpaired closes  unmet closes  unmet opens");
        for (k, kind) in ["()", "[]", "{}"].iter().enumerate() {
            let met = p.balance[k];
            outln!(
                "    {kind:<4}  {:>5}  {:>6}  {:>14}  {:>15}  {:>12}  {:>11}",
                p.opens[k], p.closes[k], p.unpaired_opens[k], p.unpaired_closes[k], met.closes, met.opens
            );
        }
        let at: Vec<usize> = trex::nesting::unpaired(&toks).map(|k| toks[k].start()).collect();
        list_places(&input, &at, limit, "brackets");
    }
    if let Some((full, units)) = &supers {
        let ctx = trex::profile::AxisCtx { stress: Some((&f, &toks)), ..trex::profile::AxisCtx::new(&input) };
        let depths: Vec<trex::profile::StressProfile> = trex::profile::fold_tiles_across_cores(units, full, input.len(), &ctx);
        let unpaired: Option<Vec<trex::nesting::BracketProfile>> =
            show_unpaired.then(|| trex::profile::fold_tiles_across_cores(units, full, input.len(), &trex::profile::AxisCtx::new(&input)));
        let mut what = String::from("tokens, deepest and mean depth");
        if show_indentation {
            what.push_str(", lines, indented, widest");
        }
        if show_unpaired {
            what.push_str(", unpaired brackets");
        }
        list_units(&input, units, limit_given.then_some(limit), &what, |k, (start, end)| {
            let p = &depths[k];
            let mut line = format!("n={:<4} d={:>3} mean={:>5.2}", p.count, p.max_depth, p.mean_depth());
            if show_indentation {
                let lines = trex::nesting::IndentProfile::of_lines(&input, start, end);
                line.push_str(&format!(" lines={} indented={} widest={}", lines.lines, lines.indented, lines.widest));
            }
            if let Some(unpaired) = &unpaired {
                line.push_str(&format!(" unpaired={}", unpaired[k].unpaired()));
            }
            line
        });
    }
    ExitCode::SUCCESS
}

fn run_magnitude(args: &[String]) -> ExitCode {
    const COMMAND: &str = "magnitude";
    let mut input: Option<Vec<u8>> = None;
    // The file the input was read from, where it was read from one.
    let mut path: Option<&str> = None;
    let mut show_field = false;
    let mut show_jumps = false;
    let mut show_energy = false;
    let mut show_outliers = false;
    let mut show_numbers = false;
    let mut lens: Option<String> = None;
    let mut limit = usize::MAX;
    let mut limit_given = false;
    let mut grain = trex::ast::Grain::Token;
    let mut top = 3usize;
    let mut cfg = trex::magnitude::MagnitudeConfig::default();
    let mut decls = trex::Declarations::new();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => (input, path) = (Some(b), Some(arg)),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--field" => show_field = true,
            "--jumps" => show_jumps = true,
            "--energy" => show_energy = true,
            "--outliers" => show_outliers = true,
            "--numbers" => show_numbers = true,
            "--lens" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --lens needs a lens expression");
                    return ExitCode::FAILURE;
                };
                lens = Some(v.clone());
            }
            "--jump-threshold" => {
                i += 1;
                cfg.jump_threshold = cut_value_or_fail!("magnitude", args, i, "--jump-threshold");
            }
            "--outlier-sigma" => {
                i += 1;
                cfg.outlier_sigma = cut_value_or_fail!("magnitude", args, i, "--outlier-sigma");
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("magnitude", args, i, "--limit");
                limit_given = true;
            }
            "--grain" => {
                i += 1;
                grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--top" => {
                i += 1;
                top = flag_value_or_fail!("magnitude", args, i, "--top");
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex magnitude: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    if lens.is_some() && !show_numbers {
        out::say!("trex magnitude: --lens reads the numbers, which --numbers asks for");
        return ExitCode::FAILURE;
    }
    use trex::magnitude;
    let lensed = if show_numbers {
        match numbers_through_lens(COMMAND, path, &input, lens.as_deref(), &decls, grain == trex::ast::Grain::Super) {
            Ok(lensed) => lensed,
            Err(code) => return code,
        }
    } else {
        None
    };
    if let Some(read) = &lensed
        && grain == trex::ast::Grain::Super
        && read.tiles.is_none()
    {
        let cut = read.path.last().copied().unwrap_or("cut");
        out::say!("trex magnitude: the {cut} cut makes no supertokens, so --grain super has none to read; --grain byte or token reads it");
        return ExitCode::FAILURE;
    }
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);
    let toks = lex_declared(&input, &decls, true);
    let f = if input.len() < ACROSS_FROM {
        magnitude::analyze_with(&toks, &input, &cfg)
    } else {
        magnitude::analyze_across_cores_with(&toks, &input, &cfg)
    };
    let cmp = |a: &f32, b: &f32| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
    // The whole lex and its supertokens, at the supertoken grain.
    let supers = (grain == trex::ast::Grain::Super).then(|| {
        let full = lex_declared(&input, &decls, false);
        let units = layered.units(&full, &input);
        (full, units)
    });
    match &supers {
        Some((_, units)) => outln!(
            "trex magnitude (super grain{}): {} bytes, {} tokens, {} supertokens, total energy {:.1}, {} scale-jump(s)",
            layer_said(&layered),
            input.len(),
            f.n_tokens,
            units.len(),
            f.total_energy,
            f.jumps.len()
        ),
        None => outln!(
            "trex magnitude: {} bytes, {} tokens, total energy {:.1}, {} scale-jump(s)",
            input.len(),
            f.n_tokens,
            f.total_energy,
            f.jumps.len()
        ),
    }
    if let Some((idx, fr)) = f
        .frames
        .iter()
        .enumerate()
        .max_by(|a, b| cmp(&a.1.magnitude, &b.1.magnitude))
    {
        let token = out::token_text(&input[toks[idx].span()]);
        let length = token.chars().count();
        if length > PEAK_SHOWN {
            let first: String = token.chars().take(PEAK_SHOWN).collect();
            outln!("  peak magnitude: {:.2} at '{first}', the first {PEAK_SHOWN} of the token's {length} characters", fr.magnitude);
        } else {
            outln!("  peak magnitude: {:.2} at '{token}'", fr.magnitude);
        }
    }
    if show_field {
        outln!("  per-token (token -> magnitude | gradient | energy):");
        out::listed(f.frames.len().min(toks.len()).min(limit), LINE_NS, |k, text| {
            let (fr, t) = (&f.frames[k], &toks[k]);
            let (s, e) = (t.start(), t.end());
            let w = out::token_text(&input[s..e]);
            line_to!(
                text,
                "    {:<14} m={:>6.2} dm={:>+6.2} E={:>7.1}",
                format!("{w:.14}"),
                fr.magnitude,
                fr.gradient,
                fr.energy
            );
        });
        if f.frames.len() > limit {
            outln!("    ... (+{} more tokens; raise --limit)", f.frames.len() - limit);
        }
    }
    if show_jumps {
        outln!("  scale discontinuities ({} jump(s)):", f.jumps.len());
        list_places(&input, &f.jumps, limit, "jumps");
    }
    if show_outliers {
        let o = f.outliers();
        outln!("  scale outliers ({}):", o.len());
        out::listed(o.len().min(limit), LINE_NS, |k, text| {
            let idx = o[k];
            line_to!(text, "    '{}'  m={:.2}", out::token_text(&input[toks[idx].span()]), f.frames[idx].magnitude);
        });
        if o.len() > limit {
            outln!("    ... (+{} more outliers; raise --limit)", o.len() - limit);
        }
    }
    if show_energy {
        let mut idx: Vec<usize> = (0..f.frames.len()).collect();
        let of = idx.len();
        let heaviest = |&a: &usize, &b: &usize| f.frames[b].energy.total_cmp(&f.frames[a].energy).then(a.cmp(&b));
        if top < of {
            // Only the top ones are put in order.
            idx.select_nth_unstable_by(top, heaviest);
            idx.truncate(top);
        }
        idx.sort_by(heaviest);
        // A ranked list: the header names its length, set by --top, and the
        // total.
        outln!("  heaviest points (top {} of {of} by local energy):", idx.len());
        for &k in &idx {
            outln!("    '{}'  E={:.1}", out::token_text(&input[toks[k].span()]), f.frames[k].energy);
        }
    }
    if show_numbers {
        let (n, width) = match &lensed {
            Some(read) => (read.profile.clone(), read.width),
            None => (trex::numbers::of_tokens(&input, &toks), None),
        };
        outln!("  numbers: {} read, {} unread, {} zero", n.read(), n.unread, n.zeros());
        if let Some(read) = &lensed {
            outln!("    read through {}", read.path.join(" "));
        }
        if let Some(place) = n.finest {
            let places = n.decimals();
            let step = n.step.as_ref().map_or_else(|| "none, every number is zero".to_string(), trex::numbers::Step::to_text);
            outln!("    finest digit 10^{place} ({places} decimal place{}), step {step}", if places == 1 { "" } else { "s" });
        }
        if let Some(distance) = n.leading_law_distance() {
            let counts: Vec<String> = n.leading.iter().map(u64::to_string).collect();
            outln!("    leading digits 1-9: {}", counts.join(" "));
            outln!("    distance from the leading-digit law {distance:.4}");
        }
        if let Some(line) = n.kind_line() {
            outln!("    {line}");
        }
        if let Some(line) = n.integer_line(width) {
            outln!("    {line}");
        }
        if let Some(read) = &lensed
            && let Some(tiles) = &read.tiles
        {
            list_number_tiles(read, tiles, limit_given.then_some(limit));
        }
    }
    if let Some((full, units)) = &supers {
        let ctx = trex::profile::AxisCtx::new(&input);
        let tiles: Vec<trex::profile::MagnitudeProfile> = trex::profile::fold_tiles_across_cores(units, full, input.len(), &ctx);
        let numbers: Option<Vec<trex::numbers::NumberProfile>> = show_numbers.then(|| trex::profile::fold_tiles_across_cores(units, full, input.len(), &ctx));
        let what = if show_numbers { "tokens, mean and peak magnitude, energy, numbers read" } else { "tokens, mean and peak magnitude, energy" };
        list_units(&input, units, limit_given.then_some(limit), what, |k, _| {
            let p = &tiles[k];
            let mut line = if p.count == 0 {
                format!("n={:<4}", 0)
            } else {
                format!("n={:<4} m={:>6.2} max={:>6.2} E={:>7.1}", p.count, p.mean(), p.max, p.energy())
            };
            if let Some(numbers) = &numbers {
                line.push_str(&format!(" numbers={}", numbers[k].read()));
            }
            line
        });
    }
    ExitCode::SUCCESS
}

fn run_shape(args: &[String]) -> ExitCode {
    const COMMAND: &str = "shape";
    let mut input: Option<Vec<u8>> = None;
    let mut classes = false;
    let mut period = false;
    let mut segment = false;
    let mut json = false;
    let mut orbit_group: Option<trex::orbit::OrbitGroup> = None;
    let mut limit = usize::MAX;
    let mut limit_given = false;
    let mut grain = trex::ast::Grain::Token;
    let mut cfg = trex::shape::ShapeConfig::default();
    let mut decls = trex::Declarations::new();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--classes" => classes = true,
            "--period" => period = true,
            "--segment" => segment = true,
            "--json" => json = true,
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("shape", args, i, "--limit");
                limit_given = true;
            }
            "--grain" => {
                i += 1;
                grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--template-strength" => {
                i += 1;
                cfg.template_strength = cut_value_or_fail!("shape", args, i, "--template-strength");
            }
            "--group" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --group needs a group (identity|case|case/ascii|case/full|case/lower|notation|shape|e8|ip|url|time|path|fold|numeric, or a typed relation such as subnet/24)");
                    return ExitCode::FAILURE;
                };
                match trex::orbit::OrbitGroup::parse(v) {
                    Some(g) => orbit_group = Some(g),
                    None => {
                        out::say!("trex: unknown orbit group '{v}' (identity|case|case/ascii|case/full|case/lower|notation|shape|e8|ip|url|time|path|fold|numeric, or a typed relation such as subnet/24)");
                        return ExitCode::FAILURE;
                    }
                }
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex shape: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    use trex::shape;
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);
    // Across the cores with no declaration the lex is the lattice's, as a read
    // through an input takes it.
    let toks = if orbit_group.is_none() && input.len() >= HEAVY_FIELD_ACROSS_FROM && decls.set().is_empty() {
        trex::lattice::significant_lex(&input)
    } else {
        lex_declared(&input, &decls, true)
    };
    let field = match orbit_group {
        Some(g) => shape::analyze_over_with(&toks, &input, g, &cfg),
        None if input.len() < HEAVY_FIELD_ACROSS_FROM => shape::analyze_with(&toks, &input, &cfg),
        None => shape::analyze_across_cores_with(&toks, &input, &cfg),
    };
    let regions = field.shape_regions(&toks);
    let dom = field
        .frames
        .iter()
        .filter(|f| f.period > 0)
        .max_by(|a, b| a.period_strength.total_cmp(&b.period_strength))
        .map(|f| (f.period, f.period_strength));

    if json {
        let (dominant_period, dominant_strength) = dom.unwrap_or((0, 0.0));
        out::write(&format!(
            "{{\"n_tokens\":{},\"dominant_period\":{dominant_period},\"dominant_strength\":{dominant_strength:.4},\"boundaries\":[",
            field.n_tokens
        ));
        out::joined(field.boundaries.len(), LINE_NS / 4, |k, text| out::append(text, format_args!("{}", field.boundaries[k])));
        out::write("],\"regions\":[");
        out::joined(regions.len(), LINE_NS, |k, text| {
            let (s, e, p) = regions[k];
            out::append(text, format_args!("{{\"start\":{s},\"end\":{e},\"period\":{p}}}"));
        });
        out::write("],\"frames\":[");
        out::joined(field.frames.len().min(toks.len()), 2 * LINE_NS, |k, text| {
            let (f, t) = (&field.frames[k], &toks[k]);
            let (s, e) = (t.start(), t.end());
            out::append(
                text,
                format_args!(
                    "{{\"start\":{s},\"end\":{e},\"class\":{},\"period\":{},\"period_strength\":{:.4},\"novelty\":{:.4}}}",
                    f.class, f.period, f.period_strength, f.novelty
                ),
            );
        });
        outln!("]}}");
        return ExitCode::SUCCESS;
    }

    // The whole lex and its supertokens, at the supertoken grain.
    let supers = (grain == trex::ast::Grain::Super).then(|| {
        let full = lex_declared(&input, &decls, false);
        let units = layered.units(&full, &input);
        (full, units)
    });
    let units_said = supers.as_ref().map_or_else(String::new, |(_, units)| format!(", {} supertokens", units.len()));
    outln!(
        "trex shape{}: {} bytes, {} tokens{units_said}, {} template region(s), {} change-point(s)",
        if supers.is_some() { format!(" (super grain{})", layer_said(&layered)) } else { String::new() },
        input.len(),
        field.n_tokens,
        regions.len(),
        field.boundaries.len()
    );
    match dom {
        Some((p, s)) => outln!("  dominant shape-period: {p} tokens  (strength {s:.2})"),
        None => outln!("  dominant shape-period: none (no structural repetition)"),
    }

    if period {
        outln!("  template regions (byte span -> shape-period):");
        out::listed(regions.len(), LINE_NS, |k, text| {
            let (s, e, p) = regions[k];
            let preview = out::preview(&input[s..(s + 28).min(e)]);
            line_to!(text, "    [{s:>8}..{e:<8}] period {p:<4} {preview}");
        });
    }
    if segment {
        let b: Vec<String> = field.boundaries.iter().map(usize::to_string).collect();
        outln!("  shape change-points ({}):  {}", b.len(), b.join(" "));
    }
    if classes {
        outln!("  per-token (token -> class | period | strength | novelty):");
        out::listed(field.frames.len().min(toks.len()).min(limit), LINE_NS, |k, text| {
            let (f, t) = (&field.frames[k], &toks[k]);
            let (s, e) = (t.start(), t.end());
            let w = out::token_text(&input[s..e]);
            line_to!(
                text,
                "    {:<14} cls={:08x} per={:<3} str={:.2} nov={:.2}",
                format!("{w:.14}"),
                f.class,
                f.period,
                f.period_strength,
                f.novelty
            );
        });
        if field.frames.len() > limit {
            outln!("    ... (+{} more tokens; raise --limit)", field.frames.len() - limit);
        }
    }
    if let Some((full, units)) = &supers {
        let ctx = trex::profile::AxisCtx::new(&input);
        let tiles: Vec<trex::profile::ShapeProfile> = trex::profile::fold_tiles_across_cores(units, full, input.len(), &ctx);
        list_units(&input, units, limit_given.then_some(limit), "tokens, their shape classes in order", |k, _| {
            let classes = &tiles[k].silhouette;
            let mut line = format!("n={:<4}", classes.len());
            for class in classes.iter().take(4) {
                line.push_str(&format!(" {class:08x}"));
            }
            if classes.len() > 4 {
                line.push_str(&format!(" (+{})", classes.len() - 4));
            }
            line
        });
    }
    ExitCode::SUCCESS
}

fn run_spectral(args: &[String]) -> ExitCode {
    const COMMAND: &str = "spectral";
    let mut input: Option<Vec<u8>> = None;
    let mut segment = false;
    let mut bands = false;
    let mut timeline = false;
    let mut classify = false;
    let mut json = false;
    let mut limit = usize::MAX;
    let mut limit_given = false;
    let mut grain = trex::ast::Grain::Byte;
    let mut cfg = trex::spectral::SpectralConfig::default();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--segment" => segment = true,
            "--bands" => bands = true,
            "--timeline" => timeline = true,
            "--classify" => classify = true,
            "--json" => json = true,
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("spectral", args, i, "--limit");
                limit_given = true;
            }
            "--grain" => {
                i += 1;
                grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--cp-threshold" => {
                i += 1;
                cfg.cp_threshold = cut_value_or_fail!("spectral", args, i, "--cp-threshold");
            }
            "--cp-floor" => {
                i += 1;
                cfg.cp_floor = cut_value_or_fail!("spectral", args, i, "--cp-floor");
            }
            "--cp-min-gap" => {
                i += 1;
                cfg.cp_min_gap = flag_value_or_fail!("spectral", args, i, "--cp-min-gap");
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex spectral: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);

    use trex::spectral;
    // The code-texture axis: split the input at spectral change-points and label
    // each region by its code-tuned texture (code / blob / prose / numeric) - the
    // grammar-free region map the construct / disasm layers read, each region's
    // texture read from a fresh pass over its own bytes so one region's bytes
    // do not change another's label.
    if classify {
        // Fused region classification: spectral texture x shape period. A
        // tabular block reads as one `table` region (the shape axis), where the
        // byte-period alone reads only "data".
        let regions = trex::shape::classified_regions_with(&input, &cfg);
        outln!(
            "trex spectral (region classification: shape x spectral): {} bytes, {} regions",
            input.len(),
            regions.len()
        );
        out::listed(regions.len(), 2 * LINE_NS, |k, text| {
            let (s, e, kind) = (regions[k].0, regions[k].1, &regions[k].2);
            // The preview starts at the start of the character holding the
            // region's first byte, as the other surfaces place a point inside
            // a character, and runs for up to 28 bytes, ending before a
            // character the cut would split.
            let mut start = s;
            while start > 0 && s - start < 3 && input[start] & 0xC0 == 0x80 {
                start -= 1;
            }
            let mut end = (start + 28).min(e);
            while end > start && end < input.len() && input[end] & 0xC0 == 0x80 {
                end -= 1;
            }
            let preview = out::preview(&input[start..end]);
            let label = match kind {
                trex::shape::RegionKind::Table(p) => format!("table(p{p})"),
                other => format!("{other:?}").to_lowercase(),
            };
            line_to!(text, "    [{s:>8}..{e:<8}] {label:<10} {preview}");
        });
        return ExitCode::SUCCESS;
    }
    let field = spectral::analyze_in(input.as_slice(), &cfg);

    if json {
        print_spectral_json(&field);
        return ExitCode::SUCCESS;
    }

    // The lex and its supertokens, at the supertoken grain.
    let supers = (grain == trex::ast::Grain::Super).then(|| {
        let full = lex_declared(&input, &trex::Declarations::new(), false);
        let units = layered.units(&full, &input);
        (full, units)
    });
    match &supers {
        Some((_, units)) => outln!(
            "trex spectral (super grain{}): {} bytes, {} supertokens, {} frames (hop {}), {} change-points",
            layer_said(&layered),
            field.len,
            units.len(),
            field.frames.len(),
            field.hop,
            field.boundaries.len()
        ),
        None => outln!(
            "trex spectral: {} bytes, {} frames (hop {}), {} change-points",
            field.len,
            field.frames.len(),
            field.hop,
            field.boundaries.len()
        ),
    }

    if !field.frames.is_empty() {
        let (mut emin, mut emax, mut esum) = (1.0f32, 0.0f32, trex::profile::UnitSum::default());
        for f in &field.frames {
            emin = emin.min(f.entropy);
            emax = emax.max(f.entropy);
            esum.add(f.entropy);
        }
        let emean = (esum.value() / field.frames.len() as f64) as f32;
        outln!("  entropy   min {emin:.2}  mean {emean:.2}  max {emax:.2}  (normalized bits/byte)");

        // Distinct dominant periods, strongest first.
        let mut periods: Vec<(u16, f32)> = Vec::new();
        // Where each period is among them, as long as the longest period the
        // frames give, so a small input fills a small table.
        let longest = field.frames.iter().map(|f| f.period).max().map_or(0, usize::from);
        let mut at = vec![usize::MAX; longest + 1];
        for f in &field.frames {
            if f.period != 0 {
                let place = &mut at[usize::from(f.period)];
                if let Some(e) = periods.get_mut(*place) {
                    e.1 = e.1.max(f.period_strength);
                } else {
                    *place = periods.len();
                    periods.push((f.period, f.period_strength));
                }
            }
        }
        periods.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        if periods.is_empty() {
            outln!("  period    none detected (no strong byte-periodicity)");
        } else {
            let shown: Vec<String> =
                periods.iter().map(|(p, s)| format!("{p}@{s:.2}")).collect();
            outln!("  period    {}", shown.join("  "));
        }
    }

    // Texture timeline: the intrinsic region split (the default view).
    if timeline || (!segment && !bands) {
        outln!("  texture timeline (merged regions, cut at change-points):");
        for (s, e, tex) in spectral::regions(&field) {
            let sig = field.signature(s, e);
            outln!(
                "    [{s:>8}..{e:<8}] {:<5}  H={:.2} per={} nov={:.2}",
                tex.label(),
                sig.entropy,
                sig.period,
                sig.novelty
            );
        }
    }

    if segment {
        outln!("  change-points ({}):", field.boundaries.len());
        let shown: Vec<String> =
            field.boundaries.iter().take(limit).map(usize::to_string).collect();
        outln!("    {}", shown.join(" "));
        if field.boundaries.len() > limit {
            outln!("    ... (+{} more; raise --limit)", field.boundaries.len() - limit);
        }
    }

    if bands {
        outln!("  per-hop frames (medium-clock mix [digit alpha space punct high]):");
        out::listed(field.frames.len().min(limit), 2 * LINE_NS, |j, text| {
            let f = &field.frames[j];
            let off = ((j + 1) * field.hop).min(field.len).saturating_sub(1);
            let m = f.texture_mix();
            line_to!(
                text,
                "    @{off:>8}  [{:.2} {:.2} {:.2} {:.2} {:.2}]  H={:.2} per={:>3} nov={:.2} {}",
                m[0],
                m[1],
                m[2],
                m[3],
                m[4],
                f.entropy,
                f.period,
                f.novelty,
                spectral::texture_of(f).label()
            );
        });
        if field.frames.len() > limit {
            outln!("    ... (+{} more frames; raise --limit)", field.frames.len() - limit);
        }
    }

    if let Some((full, units)) = &supers {
        let ctx = trex::profile::AxisCtx { spectral: Some(&*field), ..trex::profile::AxisCtx::new(&input) };
        let tiles: Vec<trex::profile::SpectralProfile> = trex::profile::fold_tiles_across_cores(units, full, input.len(), &ctx);
        list_units(&input, units, limit_given.then_some(limit), "tokens, mean entropy, strongest period", |k, _| {
            let p = &tiles[k];
            format!("n={:<4} H={:.2} per={:>3} strength={:.2}", p.count, p.mean_entropy(), p.period, p.period_strength)
        });
    }

    ExitCode::SUCCESS
}

/// Emit a [`trex::spectral::SpectralField`] as a single JSON object.
fn print_spectral_json(field: &trex::spectral::SpectralField) {
    out::write(&format!("{{\"len\":{},\"hop\":{},\"boundaries\":[", field.len, field.hop));
    out::joined(field.boundaries.len(), LINE_NS / 4, |k, text| out::append(text, format_args!("{}", field.boundaries[k])));
    out::write("],\"frames\":[");
    out::joined(field.frames.len(), 6 * LINE_NS, |k, text| {
        let f = &field.frames[k];
        out::append(
            text,
            format_args!(
                "{{\"entropy\":{:.4},\"period\":{},\"period_strength\":{:.4},\"novelty\":{:.4},\"bands\":[",
                f.entropy, f.period, f.period_strength, f.novelty
            ),
        );
        for (m, v) in f.bands.iter().enumerate() {
            if m > 0 {
                text.push(',');
            }
            out::append(text, format_args!("{v:.4}"));
        }
        text.push_str("]}");
    });
    outln!("]}}");
}

/// What a build without the `compress` feature says when asked for the coder:
/// the command exists only where the coder was compiled in, so this names the
/// flag that builds it rather than failing as an unknown command.
#[cfg(not(feature = "compress"))]
fn compress_absent(what: &str) -> String {
    format!(
        "{what}: this binary was built without the compress feature; \
         build one with: cargo build --release --features compress"
    )
}

/// Print the full coder comparison table - bits/byte and model encode speed for
/// every coder - shared by `seam --compress` and `compress --compare`.
#[cfg(feature = "compress")]
fn print_compress_table(label: &str, bytes: &[u8], warm_seed: &[u8]) {
    use trex::seam;
    let n = bytes.len();
    let nf = n as f64;
    let num_merges = (n / 16).clamp(64, 2000);
    macro_rules! timed {
        ($e:expr) => {{
            let t = std::time::Instant::now();
            let v = $e;
            (v, t.elapsed().as_secs_f64())
        }};
    }
    let ((bstream, bdict), bpe_s) = timed!(seam::bpe_total_bits(bytes, num_merges));
    let bpe_total = bstream + bdict;
    let (o0, o0_s) = timed!(seam::adaptive_byte_bits(bytes, 0, false));
    let (mix4, mix4_s) = timed!(seam::adaptive_byte_bits(bytes, 4, false));
    let (ppm3, ppm3_s) = timed!(seam::ppm_byte_bits(bytes, 3, false));
    let (ppm8, ppm8_s) = timed!(seam::ppm_byte_bits(bytes, 8, false));
    let (ppm16, ppm16_s) = timed!(seam::ppm_byte_bits(bytes, 16, false));
    let (ppm16o, ppm16o_s) = timed!(seam::ppm_byte_bits(bytes, 16, true));
    let (lm, lm_s) = timed!(seam::logistic_mix_bits(bytes, false, &[], None));
    let (lmo, lmo_s) = timed!(seam::logistic_mix_bits(bytes, true, &[], None));
    let (lmb, lmb_s) = timed!(seam::logistic_mix_bits(bytes, true, &[], Some(seam::baked_model())));
    let (lmw, lmw_s) = if warm_seed.is_empty() {
        (lmo, lmo_s)
    } else {
        timed!(seam::logistic_mix_bits(bytes, true, warm_seed, None))
    };
    let (ctw, ctw_s) = timed!(seam::ctw_bits(bytes, 24));
    let bpb = |bits: f64| bits / nf;
    let mbps = |secs: f64| (nf / 1e6) / secs.max(1e-9);
    outln!("{label}: {n} bytes (bits/byte, lower is better; MB/s = model encode speed)");
    outln!("  raw                            : {:.3}", bpb(nf * 8.0));
    outln!("  adaptive order-0               : {:.3}   {:>7.2} MB/s", bpb(o0), mbps(o0_s));
    outln!("  multi-scale mix, order-4       : {:.3}   {:>7.2} MB/s", bpb(mix4), mbps(mix4_s));
    outln!("  BPE stream alone               : {:.3}   {:>7.2} MB/s   (codebook-free target)", bpb(bstream), mbps(bpe_s));
    outln!(
        "  BPE stream + codebook          : {:.3}   {:>7.2} MB/s   (= {:.3} + {:.3}; {num_merges} merges)",
        bpb(bpe_total),
        mbps(bpe_s),
        bpb(bstream),
        bpb(bdict)
    );
    outln!("  PPM order-3  (ours)            : {:.3}   {:>7.2} MB/s", bpb(ppm3), mbps(ppm3_s));
    outln!("  PPM order-8  (ours)            : {:.3}   {:>7.2} MB/s", bpb(ppm8), mbps(ppm8_s));
    outln!("  PPM order-16 (ours)            : {:.3}   {:>7.2} MB/s", bpb(ppm16), mbps(ppm16_s));
    outln!("  PPM order-16 + orbit context   : {:.3}   {:>7.2} MB/s   (corpus-free, no codebook)", bpb(ppm16o), mbps(ppm16o_s));
    outln!("  logistic mix (ours)            : {:.3}   {:>7.2} MB/s   (PAQ-style, literal orders)", bpb(lm), mbps(lm_s));
    outln!("  logistic mix + orbit models    : {:.3}   {:>7.2} MB/s   (+ case/shape quotient contexts)", bpb(lmo), mbps(lmo_s));
    outln!("  + baked model (instant)        : {:.3}   {:>7.2} MB/s   (byte n-gram integer prior, no warm)", bpb(lmb), mbps(lmb_s));
    if !warm_seed.is_empty() {
        outln!(
            "  + warm seed {:>8}B (prior)  : {:.3}   {:>7.2} MB/s   (E8/online warm-start, shared)",
            warm_seed.len(),
            bpb(lmw),
            mbps(lmw_s)
        );
    }
    outln!("  CTW depth-24 (ours)            : {:.3}   {:>7.2} MB/s   (Bayesian context-tree mixture)", bpb(ctw), mbps(ctw_s));
    let best = lmw.min(lmb).min(lmo).min(lm).min(ppm16o).min(ppm16).min(ppm8).min(ctw);
    outln!(
        "  best ours vs BPE stream        : {:+.3}   ({})",
        bpb(best) - bpb(bstream),
        if best < bstream { "ours wins" } else { "BPE stream wins" }
    );
    outln!(
        "  best ours vs BPE stream+codebk : {:+.3}   ({})",
        bpb(best) - bpb(bpe_total),
        if best < bpe_total { "ours wins" } else { "BPE wins" }
    );
}

fn run_memory(args: &[String]) -> ExitCode {
    const COMMAND: &str = "memory";
    let mut input: Option<Vec<u8>> = None;
    let mut limit = usize::MAX;
    let mut limit_given = false;
    let mut grain = trex::ast::Grain::Byte;
    let mut layers = LayerFlags::default();
    let mut decls = trex::Declarations::new();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!(COMMAND, args, i, "--limit");
                limit_given = true;
            }
            "--grain" => {
                i += 1;
                grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex memory: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);
    let toks = lex_declared(&input, &decls, false);
    let memory = trex::dependence::read(&input, &toks);
    let units = (grain == trex::ast::Grain::Super).then(|| layered.units(&toks, &input));
    match &units {
        Some(units) => outln!(
            "trex memory (super grain{}): {} bytes, {} tokens, {} supertokens",
            layer_said(&layered),
            memory.bytes.units,
            memory.tokens.units,
            units.len()
        ),
        None => outln!("trex memory: {} bytes, {} tokens", memory.bytes.units, memory.tokens.units),
    }
    print_dependence("bytes", "byte", &memory.bytes, trex::dependence::BYTE_DECAY_FROM, limit);
    print_dependence("tokens", "token", &memory.tokens, trex::dependence::TOKEN_DECAY_FROM, limit);
    if let Some(units) = &units {
        let token_units = trex::dependence::TokenUnits::read(&toks, &input);
        let what = "bytes and significant tokens: units, I(1) in bits and the Hurst exponent";
        list_units(&input, units, limit_given.then_some(limit), what, |_, (start, end)| {
            let tile = trex::dependence::read_span(&input, &token_units, start, end);
            let ((bytes, bytes_i1, bytes_hurst), (tokens, tokens_i1, tokens_hurst)) = (memory_figures(&tile.bytes), memory_figures(&tile.tokens));
            format!("bytes n={bytes:<5} i1={bytes_i1:<6} hurst={bytes_hurst:<6} tokens n={tokens:<5} i1={tokens_i1:<6} hurst={tokens_hurst}")
        });
    }
    ExitCode::SUCCESS
}

/// One kind of unit's memory over a supertoken's tile as `trex memory --grain
/// super` lists it: its units, I(1) and the Hurst exponent, each of the last two
/// `none` where the tile has too few units for it.
fn memory_figures(reading: &trex::dependence::Dependence) -> (u64, String, String) {
    let first = match reading.information.first() {
        Some(&(1, bits)) => format!("{bits:.3}"),
        _ => "none".to_string(),
    };
    let hurst = reading.hurst.map_or_else(|| "none".to_string(), |h| format!("{:.3}", h.exponent));
    (reading.units, first, hurst)
}

/// The lines `trex memory` prints of what one kind of unit remembers.
fn print_dependence(heading: &str, unit: &str, reading: &trex::dependence::Dependence, decay_from: u64, limit: usize) {
    outln!("  {heading}:");
    if reading.information.is_empty() {
        outln!("    I(d): too few {unit}s for a distance");
    } else {
        outln!("    I(d), the bits a {unit} tells of the {unit} d places on:");
        for &(d, bits) in reading.information.iter().take(limit) {
            outln!("      d = {d:>10}  {bits:.6}");
        }
        if reading.information.len() > limit {
            outln!("      ... (+{} more distances; raise --limit)", reading.information.len() - limit);
        }
    }
    outln!("    chance: {:.6} bits, I(1) of the {unit}s in a shuffled order", reading.chance);
    match reading.remembers {
        Some(d) => outln!("    remembers: {d} {unit}s back, the farthest d where I(d) is more than twice chance"),
        None => outln!("    remembers: no d where I(d) is more than twice chance"),
    }
    match reading.decay {
        Some(decay) => outln!(
            "    decay from d = {}: as a power of d, slope {:.3} (fits {:.2}); as an exponential, slope {:.3e} (fits {:.2}); {} distances",
            decay.from, decay.power.slope, decay.power.share, decay.exponential.slope, decay.exponential.share, decay.distances
        ),
        None => outln!("    decay: fewer than two distances from d = {decay_from} with I(d) above zero"),
    }
    match reading.hurst {
        Some(h) => outln!("    Hurst exponent: {:.3} over windows of {} to {} {unit}s (fits {:.2}; {} sizes)", h.exponent, h.smallest, h.largest, h.share, h.sizes),
        None => outln!("    Hurst exponent: too few {unit}s for two window sizes"),
    }
}

/// The top-level `compress` command in a build without the `compress` feature:
/// `--help` prints the usage and how to build the command, and anything else
/// fails with a message saying so.
#[cfg(not(feature = "compress"))]
fn run_compress(args: &[String]) -> ExitCode {
    if opens_with_help(args) {
        outln!("usage: trex compress (FILE | --text STRING) [--compare] [--no-baked] [--prior-cache DIR] [--max-bytes N] [--chunks N] [--gpu | --hybrid] [--second-mixer]");
        outln!("  {}", compress_absent("trex compress"));
        return ExitCode::SUCCESS;
    }
    out::say!("{}", compress_absent("trex compress"));
    ExitCode::FAILURE
}

/// The top-level `compress` command: run the coder and report the compression
/// it achieves (size, ratio, bits/byte), with the default logistic-mix + orbit
/// coder using the baked prior. `--compare` prints the full coder table.
#[cfg(feature = "compress")]
fn run_compress(args: &[String]) -> ExitCode {
    use trex::seam;
    let mut file: Option<String> = None;
    let mut text: Option<String> = None;
    let mut compare = false;
    let mut no_baked = false;
    let mut max_bytes: Option<usize> = None;
    let mut chunks: usize = 1;
    let mut use_gpu = false;
    let mut use_hybrid = false;
    let mut second_mixer = false;
    let mut prior_cache: Option<String> = None;
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        match args[i].as_str() {
            path if paths_only || !is_flag(path) => {
                if file.is_some() || text.is_some() {
                    return second_input("compress", path);
                }
                file = Some(path.to_string());
            }
            "--" => paths_only = true,
            "--compare" => compare = true,
            "--no-baked" => no_baked = true,
            // The prior is compiled into every build that has this command, so
            // asking for it asks for the default, and `--no-baked` still wins.
            "--baked" => {}
            "--gpu" => use_gpu = true,
            "--hybrid" => use_hybrid = true,
            "--second-mixer" => second_mixer = true,
            "--prior-cache" => {
                i += 1;
                let Some(dir) = args.get(i) else {
                    out::say!("trex compress: --prior-cache needs a directory");
                    return ExitCode::FAILURE;
                };
                prior_cache = Some(dir.clone());
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if file.is_some() || text.is_some() {
                    return second_input("compress", "--text");
                }
                text = Some(v.clone());
            }
            "--max-bytes" => {
                i += 1;
                max_bytes = Some(flag_value_or_fail!("compress", args, i, "--max-bytes"));
            }
            "--chunks" => {
                // N independent chunks across cores (0 = all logical cores). Each
                // chunk seeds from the baked prior, so the ratio cost is bounded.
                i += 1;
                chunks = flag_value_or_fail!("compress", args, i, "--chunks");
            }
            "-h" | "--help" => {
                outln!(
                    "usage: trex compress (FILE | --text STRING) [--compare] [--no-baked] [--prior-cache DIR] [--max-bytes N] [--chunks N] [--gpu | --hybrid] [--second-mixer]"
                );
                outln!("  the achieved compression of the default coder: the logistic mix with the orbit");
                outln!("  context, over the baked prior");
                outln!("  --compare              every coder's bits per byte and speed");
                outln!("  --no-baked             code with no prior");
                outln!("  --prior-cache DIR      map the baked prior from DIR, writing it there on the first");
                outln!("                         run, instead of decoding it every run");
                outln!("  --max-bytes N          code the first N bytes");
                outln!("  --no-open              read a compressed file as the bytes it is, and not as the text in it");
                outln!("  --chunks N            code N slices across the cores, 0 for every core (1 by default)");
                outln!("  --gpu, --hybrid        code on the device, or on the device and the CPU at once");
                outln!("  --second-mixer         a second mixer beside the shipped one, its weights chosen by");
                outln!("                         the stream's rhythm (the power and the group delay of a");
                outln!("                         resonator bank over the token kinds), the side information a");
                outln!("                         decoder would need counted in; a code length 0.06-4.5% shorter");
                outln!("                         on each of seven measured files, for up to 24% more time");
                outln!("  a FILE that begins with a dash goes after --");
                return ExitCode::SUCCESS;
            }
            flag => return unknown_flag("compress", flag),
        }
        i += 1;
    }
    let owned: Vec<u8> = if let Some(t) = &text {
        t.clone().into_bytes()
    } else if let Some(f) = &file {
        match read_input(f) {
            Ok(b) => b,
            Err(why) => {
                out::say!("trex compress: {why}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        out::say!("trex compress: no input (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    let bytes = match max_bytes {
        Some(k) => &owned[..k.min(owned.len())],
        None => &owned[..],
    };
    let n = bytes.len();
    if n == 0 {
        out::say!("trex compress: empty input");
        return ExitCode::FAILURE;
    }
    if compare {
        print_compress_table("trex compress --compare", bytes, &[]);
        return ExitCode::SUCCESS;
    }
    // The second mixer is a CPU coder's; the device coders have none, and a run
    // that asked for it and coded without it would report the wrong coder.
    if second_mixer && (use_gpu || use_hybrid) {
        out::say!("trex compress: --second-mixer runs on the CPU coder and cannot combine with --gpu or --hybrid");
        return ExitCode::FAILURE;
    }
    // Default coder: logistic mix + orbit over the baked prior; `--no-baked`
    // runs corpus-free.
    let use_baked = !no_baked;
    // The device coder's default prior is projected from the same baked blob,
    // so switching the baked prior off codes the device side with no prior.
    fn gpu_compress(bytes: &[u8], prior: bool) -> Option<f64> {
        if prior { trex::gpu::compress_gpu(bytes) } else { trex::gpu::compress_gpu_with_prior(bytes, &[0u16; 3], 0, false) }
    }
    let device_prior = use_baked;
    // The CPU coder reads the prior mapped from the cache directory when one is
    // named, and decoded otherwise; both code to the same bits.
    let mapped: Option<trex::prior_cache::MappedPrior> = match (&prior_cache, use_baked) {
        (Some(dir), true) => {
            let blob = seam::baked_model_blob();
            let t = std::time::Instant::now();
            match trex::prior_cache::MappedPrior::open_or_build(std::path::Path::new(dir), blob) {
                Ok((prior, built)) => {
                    let ms = t.elapsed().as_secs_f64() * 1e3;
                    if built {
                        out::say!(
                            "trex compress: wrote the prior cache to {dir} ({} bytes) in {ms:.0} ms",
                            prior.bytes_on_disk()
                        );
                    } else {
                        out::say!("trex compress: mapped the prior cache in {dir} in {ms:.2} ms");
                    }
                    Some(prior)
                }
                Err(e) => {
                    out::say!("trex compress: cannot use the prior cache in {dir}: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
        (Some(dir), false) => {
            out::say!("trex compress: --prior-cache {dir} has no prior to cache without the baked model");
            None
        }
        (None, _) => None,
    };
    let baked = if use_baked && mapped.is_none() { Some(seam::baked_model()) } else { None };
    let prior_name = match (&mapped, &baked) {
        (Some(_), _) => " + mapped prior",
        (None, Some(_)) => " + baked prior",
        (None, None) => " (corpus-free)",
    };
    let cpu_bits = |input: &[u8], n_chunks: usize| -> f64 {
        match (&mapped, n_chunks, second_mixer) {
            (Some(p), 1, false) => seam::logistic_mix_bits_with(input, true, &[], Some(p)),
            (Some(p), n, false) => seam::compress_chunks_with(input, n, Some(p)),
            (None, 1, false) => seam::logistic_mix_bits(input, true, &[], baked),
            (None, n, false) => seam::compress_chunks(input, n, baked),
            (Some(p), 1, true) => seam::second_mixer_bits_with(input, Some(p)),
            (Some(p), n, true) => seam::compress_chunks_second_mixer_with(input, n, Some(p)),
            (None, 1, true) => seam::second_mixer_bits_with(input, baked),
            (None, n, true) => seam::compress_chunks_second_mixer_with(input, n, baked),
        }
    };
    let second_name = if second_mixer { " + a second mixer by rhythm" } else { "" };
    let t0 = std::time::Instant::now();
    let (bits, coder) = if use_hybrid {
        // MIMT: the GPU codes the tail on its own thread while the CPU (Flynnel,
        // full model) codes the head concurrently; the GPU thread mostly waits
        // on the device, so the CPU cores stay busy. The CPU takes the smaller
        // share since the device is the faster of the two.
        let cpu_len = (n / 8).clamp(1, n);
        let gpu_part = bytes[cpu_len..].to_vec();
        let cpu_part = &bytes[..cpu_len];
        let gpu_handle = std::thread::spawn(move || gpu_compress(&gpu_part, device_prior));
        let head_bits = cpu_bits(cpu_part, 0);
        let device_bits = match gpu_handle.join() {
            Ok(b) => b,
            Err(panic) => {
                out::say!("trex compress: the device thread panicked: {panic:?}");
                return ExitCode::FAILURE;
            }
        };
        match device_bits {
            Some(gb) => (
                head_bits + gb,
                format!("hybrid MIMT (CPU {cpu_len} B + GPU {} B, concurrent)", n - cpu_len),
            ),
            None => {
                out::say!("trex compress: --hybrid but no device is available; CPU only");
                (head_bits + cpu_bits(&bytes[cpu_len..], 0), "CPU only (no device)".to_string())
            }
        }
    } else if use_gpu {
        match gpu_compress(bytes, device_prior) {
            Some(b) => (b, "GPU chunked coder (context + orbit + match)".to_string()),
            None => {
                out::say!("trex compress: --gpu requested but no device is available; using the CPU coder");
                (cpu_bits(bytes, 1), format!("logistic mix + orbit{prior_name}"))
            }
        }
    } else if chunks == 1 {
        (cpu_bits(bytes, 1), format!("logistic mix + orbit{second_name}{prior_name}"))
    } else {
        (cpu_bits(bytes, chunks), format!("logistic mix + orbit{second_name}{prior_name}, {chunks} chunks"))
    };
    let secs = t0.elapsed().as_secs_f64();
    let out = (bits / 8.0).ceil() as u64;
    let bpb = bits / n as f64;
    let pct = 100.0 * out as f64 / n as f64;
    let mbps = (n as f64 / 1e6) / secs.max(1e-9);
    outln!("trex compress: {n} bytes -> {out} bytes  ({bpb:.3} bits/byte, {pct:.1}% of original)");
    outln!("  coder: {coder}   {mbps:.2} MB/s   (--compare for the full table)");
    ExitCode::SUCCESS
}

/// Which of `n` entries a list with a step of `hop` shows: `all 9`, or
/// `every 10 of 249`.
fn every(hop: usize, n: usize) -> String {
    if hop == 1 { format!("all {n}") } else { format!("every {hop} of {n}") }
}

/// Which of `n` entries a list of at most `limit` shows: `all 9`, or
/// `the first 3 of 9`.
fn first(limit: usize, n: usize) -> String {
    if limit >= n { format!("all {n}") } else { format!("the first {limit} of {n}") }
}

/// List the supertokens `units` of `input` at the supertoken grain, each read
/// over its tile by `figures`, given the unit's index and its tile: about 24
/// spread evenly, or the first `limit`, under a line naming what the figures
/// are. Each line gives the supertoken's offset and text as observe gives a
/// unit's.
fn list_units(
    input: &[u8],
    units: &[trex::supertoken::SuperToken],
    limit: Option<usize>,
    what: &str,
    figures: impl Fn(usize, (usize, usize)) -> String + Sync,
) {
    let n = units.len();
    let tiles = trex::supertoken::tile_spans(units, input.len()).enumerate();
    let shown: Vec<(usize, (usize, usize))> = match limit {
        Some(limit) => {
            outln!("  each supertoken over its tile ({what}), {}:", first(limit, n));
            tiles.take(limit).collect()
        }
        None => {
            let hop = (n / 24).max(1);
            outln!("  each supertoken over its tile ({what}), {}:", every(hop, n));
            tiles.step_by(hop).collect()
        }
    };
    out::listed(shown.len(), 2 * LINE_NS, |i, text| {
        let (k, tile) = shown[i];
        let u = &units[k];
        let w = out::preview(&input[u.start..u.end]);
        line_to!(text, "    @{:>6}  {:<14} {}", u.start, format!("{w:.14}"), figures(k, tile));
    });
    if let Some(limit) = limit
        && n > limit
    {
        outln!("    ... (+{} more supertokens; raise --limit)", n - limit);
    }
}

/// List the tiles of a lens's reading with the numbers of each, as
/// [`list_units`] lists a lex's supertokens: about 24 spread evenly, or the
/// first `limit`.
fn list_number_tiles(read: &trex::numbers::LensNumbers, tiles: &[trex::numbers::LensTile], limit: Option<usize>) {
    let n = tiles.len();
    let through = read.path.join(" ");
    let shown: Vec<usize> = match limit {
        Some(limit) => {
            outln!("  each supertoken's numbers over its tile (read through {through}), {}:", first(limit, n));
            (0..n.min(limit)).collect()
        }
        None => {
            let hop = (n / 24).max(1);
            outln!("  each supertoken's numbers over its tile (read through {through}), {}:", every(hop, n));
            (0..n).step_by(hop).collect()
        }
    };
    for k in shown {
        let tile = &tiles[k];
        let line = tile.numbers.integer_line(read.width).map_or(String::new(), |line| format!(", {line}"));
        outln!("    @{:>6}..{:<6} {} read, {} zero{line}", tile.start, tile.end, tile.numbers.read(), tile.numbers.zeros());
    }
    if let Some(limit) = limit
        && n > limit
    {
        outln!("    ... (+{} more supertokens; raise --limit)", n - limit);
    }
}

/// Lists `n` places of `input`, place `k` at byte `at(k)`, each with the text from
/// it on.
fn list_previews(input: &[u8], n: usize, at: impl Fn(usize) -> usize + Sync) {
    out::listed(n, LINE_NS, |k, text| {
        let b = at(k);
        let preview = out::preview(&input[b..(b + 24).min(input.len())]);
        line_to!(text, "    @{b:>6}  {preview}");
    });
}

/// Lists the first `limit` of `places`, byte offsets of `input`, as
/// [`list_previews`] does, and says how many more of `what` there are.
fn list_places(input: &[u8], places: &[usize], limit: usize, what: &str) {
    list_previews(input, places.len().min(limit), |k| places[k]);
    if places.len() > limit {
        outln!("    ... (+{} more {what}; raise --limit)", places.len() - limit);
    }
}

/// The grain a `--grain` flag at `args[i]` names, for `command`'s messages.
fn grain_arg(command: &str, args: &[String], i: usize) -> Result<trex::ast::Grain, ExitCode> {
    match args.get(i).map(String::as_str).map(trex::ast::Grain::parse) {
        Some(Some(g)) => Ok(g),
        Some(None) => {
            out::say!("trex {command}: unknown grain '{}' (byte|token|super)", args[i]);
            Err(ExitCode::FAILURE)
        }
        None => {
            out::say!("trex {command}: --grain needs a grain (byte|token|super)");
            Err(ExitCode::FAILURE)
        }
    }
}

fn run_redundancy(args: &[String]) -> ExitCode {
    const COMMAND: &str = "redundancy";
    let mut input: Option<Vec<u8>> = None;
    let mut show_copies = false;
    let mut show_surprisal = false;
    let mut limit = usize::MAX;
    let mut limit_given = false;
    let mut grain = trex::ast::Grain::Byte;
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--copies" => show_copies = true,
            "--surprisal" => show_surprisal = true,
            "--grain" => {
                i += 1;
                grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!(COMMAND, args, i, "--limit");
                limit_given = true;
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex redundancy: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);
    let units = (grain == trex::ast::Grain::Super).then(|| layered.units(&lex_declared(&input, &trex::Declarations::new(), false), &input));
    match &units {
        Some(units) => {
            outln!("trex redundancy (super grain{}): {} bytes, {} supertokens", layer_said(&layered), input.len(), units.len());
        }
        None => outln!("trex redundancy: {} bytes", input.len()),
    }
    let Some(field) = trex::redundancy::copies(&input) else {
        outln!("  copies: not read, since a suffix array of 32-bit entries indexes fewer than 4 GiB");
        return ExitCode::SUCCESS;
    };
    let p = field.profile(0, input.len());
    let share = if p.bytes == 0 { 0.0 } else { 100.0 * p.copied as f64 / p.bytes as f64 };
    outln!("  copied: {} bytes ({share:.1}%)", p.copied);
    outln!("    copies: {}, phrases: {}, literal bytes: {}", p.copies, p.phrases, p.phrases - p.copies);
    if p.copies > 0 {
        outln!("    distance: {:.1} bits a copy on average", p.distance_bits as f64 / p.copies as f64);
    }
    match (0..field.lengths.len()).max_by_key(|&at| (field.lengths[at], std::cmp::Reverse(at))) {
        Some(at) if field.lengths[at] > 0 => {
            outln!("    longest earlier copy: {} bytes at byte {at}, from byte {}", field.lengths[at], field.sources[at]);
        }
        _ => outln!("    longest earlier copy: none"),
    }
    if show_copies {
        let copies: Vec<usize> =
            field.phrases.iter().map(|&at| at as usize).filter(|&at| field.lengths[at] >= trex::redundancy::COPY_FROM).collect();
        outln!("  every copy (byte, bytes, from byte):");
        out::listed(copies.len().min(limit), LINE_NS / 2, |k, text| {
            let at = copies[k];
            line_to!(text, "    {at:>10} {:>8} {:>10}", field.lengths[at], field.sources[at]);
        });
        if copies.len() > limit {
            outln!("    ... (+{} more copies; raise --limit)", copies.len() - limit);
        }
    }
    let costs = if show_surprisal { trex::surprisal::surprisal(&input) } else { None };
    if show_surprisal {
        match &costs {
            Some(costs) => match costs.profile(0, input.len()) {
                read if read.bytes > 0 => outln!(
                    "  surprisal: {:.1} bits, {:.3} bits a byte, each byte predicted from the two before it",
                    read.bits(),
                    read.bits() / read.bytes as f64
                ),
                _ => outln!("  surprisal: no bytes"),
            },
            None => outln!("  surprisal: not read, since the input is 4 GiB or more"),
        }
    }
    if let Some(units) = &units {
        let what = if costs.is_some() { "copied bytes of its bytes, bits a byte" } else { "copied bytes of its bytes" };
        list_units(&input, units, limit_given.then_some(limit), what, |_, (start, end)| {
            let p = field.profile(start, end);
            match costs.as_ref().and_then(|costs| costs.profile(start, end).bits_a_byte()) {
                Some(bits) => format!("{:>6} of {:<6} {bits:.3}", p.copied, p.bytes),
                None => format!("{:>6} of {}", p.copied, p.bytes),
            }
        });
    }
    ExitCode::SUCCESS
}

fn run_seam(args: &[String]) -> ExitCode {
    const COMMAND: &str = "seam";
    let mut input: Option<Vec<u8>> = None;
    let mut order: usize = 3;
    let mut show_field = false;
    let mut show_segment = false;
    let mut limit = usize::MAX;
    let mut recover = false;
    let mut compare_bpe = false;
    let mut json = false;
    let mut words: usize = 400;
    let mut passes_override: Option<usize> = None;
    let mut corpus_seed: u64 = 0x5eed_1234;
    let mut english = false;
    let mut grain = false;
    let mut at_grain = trex::ast::Grain::Byte;
    let mut limit_given = false;
    let mut cut_threshold = trex::seam::SeamConfig::default().cut_threshold;
    let mut max_bytes: Option<usize> = None;
    // The coder's options, which only a build with the `compress` feature has.
    #[cfg(feature = "compress")]
    let mut compress = false;
    #[cfg(feature = "compress")]
    let mut warm_file: Option<String> = None;
    #[cfg(feature = "compress")]
    let mut warm_bytes: Option<usize> = None;
    #[cfg(feature = "compress")]
    let mut build_model: Option<(String, String)> = None;
    #[cfg(feature = "compress")]
    let mut prune_model: Option<(String, String, f32)> = None;
    #[cfg(feature = "compress")]
    let mut model_vigilance: Option<f32> = None;
    #[cfg(feature = "compress")]
    let mut merge_model: Option<(String, String, f32, String)> = None;
    #[cfg(feature = "compress")]
    let mut model_topk: usize = 600_000;
    #[cfg(feature = "compress")]
    let mut bench_coder = false;
    #[cfg(feature = "compress")]
    let mut chunks: usize = 0; // 0 = all logical cores (the production default)
    #[cfg(feature = "compress")]
    let mut archive_dir: Option<String> = None;
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--order" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --order needs a value");
                    return ExitCode::FAILURE;
                };
                let Ok(k) = v.parse::<usize>() else {
                    out::say!("trex: --order needs a number");
                    return ExitCode::FAILURE;
                };
                order = k.max(1);
            }
            "--field" => show_field = true,
            "--segment" => show_segment = true,
            "--recover" => recover = true,
            "--compare-bpe" => compare_bpe = true,
            "--english" => english = true,
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("seam", args, i, "--limit");
                limit_given = true;
            }
            "--grain" => {
                i += 1;
                at_grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--grain-separation" => grain = true,
            "--cut-threshold" => {
                i += 1;
                cut_threshold = cut_value_or_fail!("seam", args, i, "--cut-threshold");
            }
            #[cfg(not(feature = "compress"))]
            flag @ ("--compress" | "--warm-file" | "--warm-bytes" | "--build-model" | "--merge-model"
            | "--model-vigilance" | "--prune-model" | "--model-topk" | "--bench-coder"
            | "--archive-dir" | "--chunks") => {
                out::say!("{}", compress_absent(&format!("trex seam {flag}")));
                return ExitCode::FAILURE;
            }
            #[cfg(feature = "compress")]
            "--compress" => compress = true,
            "--bytes" => {
                i += 1;
                max_bytes = Some(flag_value_or_fail!("seam", args, i, "--bytes"));
            }
            #[cfg(feature = "compress")]
            "--warm-file" => {
                i += 1;
                warm_file = Some(flag_value_or_fail!("seam", args, i, "--warm-file"));
            }
            #[cfg(feature = "compress")]
            "--warm-bytes" => {
                i += 1;
                warm_bytes = Some(flag_value_or_fail!("seam", args, i, "--warm-bytes"));
            }
            #[cfg(feature = "compress")]
            "--build-model" => {
                let inp = args.get(i + 1).cloned();
                let outp = args.get(i + 2).cloned();
                i += 2;
                let (Some(a), Some(b)) = (inp, outp) else {
                    out::say!("trex seam: --build-model needs CORPUS OUT");
                    return ExitCode::FAILURE;
                };
                build_model = Some((a, b));
            }
            #[cfg(feature = "compress")]
            "--merge-model" => {
                let a = args.get(i + 1).cloned();
                let b = args.get(i + 2).cloned();
                let w = args.get(i + 3).cloned();
                let o = args.get(i + 4).cloned();
                i += 4;
                let (Some(a), Some(b), Some(w), Some(o)) = (a, b, w, o) else {
                    out::say!("trex seam: --merge-model needs A B WEIGHT OUT");
                    return ExitCode::FAILURE;
                };
                let w = match w.parse::<f32>() {
                    Ok(v) => v,
                    Err(e) => {
                        out::say!("trex seam: --merge-model weight {w:?} is not a number: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                merge_model = Some((a, b, w, o));
            }
            #[cfg(feature = "compress")]
            "--model-vigilance" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex seam: --model-vigilance needs a value");
                    return ExitCode::FAILURE;
                };
                match v.parse::<f32>() {
                    Ok(r) => model_vigilance = Some(r),
                    Err(e) => {
                        out::say!("trex seam: --model-vigilance {v:?} is not a number: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            #[cfg(feature = "compress")]
            "--prune-model" => {
                let inp = args.get(i + 1).cloned();
                let outp = args.get(i + 2).cloned();
                let rho = args.get(i + 3).cloned();
                i += 3;
                let (Some(a), Some(b), Some(r)) = (inp, outp, rho) else {
                    out::say!("trex: --prune-model needs IN OUT RHO");
                    return ExitCode::FAILURE;
                };
                let r = match r.parse::<f32>() {
                    Ok(v) => v,
                    Err(e) => {
                        out::say!("trex: --prune-model vigilance {r:?} is not a number: {e}");
                        return ExitCode::FAILURE;
                    }
                };
                prune_model = Some((a, b, r));
            }
            #[cfg(feature = "compress")]
            "--model-topk" => {
                i += 1;
                model_topk = flag_value_or_fail!("seam", args, i, "--model-topk");
            }
            #[cfg(feature = "compress")]
            "--bench-coder" => bench_coder = true,
            #[cfg(feature = "compress")]
            "--archive-dir" => {
                i += 1;
                archive_dir = Some(flag_value_or_fail!("seam", args, i, "--archive-dir"));
            }
            #[cfg(feature = "compress")]
            "--chunks" => {
                i += 1;
                chunks = flag_value_or_fail!("seam", args, i, "--chunks");
            }
            "--json" => json = true,
            "--words" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --words needs a value");
                    return ExitCode::FAILURE;
                };
                let Ok(w) = v.parse::<usize>() else {
                    out::say!("trex: --words needs a number");
                    return ExitCode::FAILURE;
                };
                words = w.max(1);
            }
            "--max-bytes" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<usize>().ok()) else {
                    out::say!("trex seam: --max-bytes needs a number");
                    return ExitCode::FAILURE;
                };
                max_bytes = Some(v);
            }
            "--seed" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|v| v.parse::<u64>().ok()) else {
                    out::say!("trex seam: --seed needs a number");
                    return ExitCode::FAILURE;
                };
                corpus_seed = v;
            }
            "--passes" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --passes needs a value");
                    return ExitCode::FAILURE;
                };
                let Ok(p) = v.parse::<usize>() else {
                    out::say!("trex: --passes needs a number");
                    return ExitCode::FAILURE;
                };
                passes_override = Some(p);
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }

    use trex::seam::{self, SeamConfig};

    // Train the baked byte-level integer model from a corpus and write the
    // brotli blob (run once offline; the result is then `include_bytes!`d).
    #[cfg(feature = "compress")]
    if let Some((corpus_path, out_path)) = build_model {
        let corpus = match read_input(&corpus_path) {
            Ok(b) => b,
            Err(why) => {
                out::say!("trex: {why}");
                return ExitCode::FAILURE;
            }
        };
        out::say!("trex: training byte n-gram model on {} corpus bytes ...", corpus.len());
        let mut model = seam::byte_ngram_train(&corpus);
        // Vigilance before top-k, so the row budget is spent on rows that
        // predict something their backoff parent does not. top-k ranks by total count,
        // which is frequency and not information.
        if let Some(rho) = model_vigilance {
            let (before, after) = seam::prune_counts(&mut model, rho);
            out::say!("trex: vigilance {rho} kept {after} of {before} rows");
        }
        let blob = seam::serialize_byte_ngram(&model, model_topk);
        if let Err(e) = std::fs::write(&out_path, &blob) {
            out::say!("trex: cannot write {out_path}: {e}");
            return ExitCode::FAILURE;
        }
        outln!("trex: wrote {out_path} ({} bytes)", blob.len());
        return ExitCode::SUCCESS;
    }

    // Add one trained blob's counts into another's, scaling the second, and
    // write the result. Counts are observation tallies, so the sum is what
    // training on both corpora at once would have given.
    #[cfg(feature = "compress")]
    if let Some((a_path, b_path, weight, out_path)) = merge_model {
        let a = match std::fs::read(&a_path) {
            Ok(v) => v,
            Err(e) => {
                out::say!("trex: cannot read {a_path}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let b = match std::fs::read(&b_path) {
            Ok(v) => v,
            Err(e) => {
                out::say!("trex: cannot read {b_path}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let (blob, rows_a, rows_b, rows_out, saturated) = seam::merge_baked(&a, &b, weight);
        if let Err(e) = std::fs::write(&out_path, &blob) {
            out::say!("trex: cannot write {out_path}: {e}");
            return ExitCode::FAILURE;
        }
        outln!(
            "trex: wrote {out_path} ({} bytes), rows {rows_a} + {rows_b} -> {rows_out} \
             at weight {weight}",
            blob.len()
        );
        if saturated > 0 {
            outln!(
                "trex: {saturated} symbol counts reached the format's ceiling and were clamped"
            );
        }
        return ExitCode::SUCCESS;
    }

    // Drop rows of a trained blob that predict what their backoff parent already
    // predicts, and write the thinner blob (run once offline, like --build-model;
    // the result is then `include_bytes!`d).
    //
    // A vigilance above one cannot be reached by an overlap, so it drops nothing
    // and round-trips the input: that is how a run of this can be checked against
    // the blob it started from.
    #[cfg(feature = "compress")]
    if let Some((in_path, out_path, rho)) = prune_model {
        let blob = match std::fs::read(&in_path) {
            Ok(b) => b,
            Err(e) => {
                out::say!("trex: cannot read {in_path}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let (out, before, after) = seam::prune_baked(&blob, rho);
        if let Err(e) = std::fs::write(&out_path, &out) {
            out::say!("trex: cannot write {out_path}: {e}");
            return ExitCode::FAILURE;
        }
        outln!(
            "trex: wrote {out_path} ({} bytes from {}), rows {before} -> {after} at vigilance {rho}",
            out.len(),
            blob.len()
        );
        return ExitCode::SUCCESS;
    }

    // Hierarchical grain separation on a synthetic instruction-class stream:
    // multi-scale persistence and prologue-orbit recognition versus the flat
    // single-threshold pass that cannot separate function grain from block
    // grain. `--words` scales the function count.
    if grain {
        let p = seam::synth_program(words.max(8), 0x6a11_5eed);
        let r_flat = seam::recovery(
            &seam::boundaries_at_tier(&seam::persistence(&p.classes, &[4.0], 0.3), 1),
            &p.func_starts,
            1,
        );
        let taus = [4.0, 12.0, 32.0];
        let pers = seam::persistence(&p.classes, &taus, 1.0);
        let r_func =
            seam::recovery(&seam::boundaries_at_tier(&pers, taus.len() as u8), &p.func_starts, 1);
        let r_block = seam::recovery(&seam::boundaries_at_tier(&pers, 1), &p.block_starts, 1);
        let r_pro =
            seam::recovery(&seam::prologue_starts(&p.classes, &seam::PROLOGUE), &p.func_starts, 0);
        outln!(
            "trex seam --grain-separation: {} instructions, {} functions, {} blocks (synthetic)",
            p.classes.len(),
            p.func_starts.len(),
            p.block_starts.len()
        );
        outln!(
            "  flat single-threshold  (function): P={:.3} R={:.3} F1={:.3}  <- the conflation",
            r_flat.precision, r_flat.recall, r_flat.f1
        );
        outln!(
            "  multi-scale coarse tier(function): P={:.3} R={:.3} F1={:.3}",
            r_func.precision, r_func.recall, r_func.f1
        );
        outln!(
            "  multi-scale fine tier  (block)   : P={:.3} R={:.3} F1={:.3}",
            r_block.precision, r_block.recall, r_block.f1
        );
        outln!(
            "  prologue-orbit         (function): P={:.3} R={:.3} F1={:.3}",
            r_pro.precision, r_pro.recall, r_pro.f1
        );
        // Unified: texture discovers the marker, the marker completes the
        // coarse grain, fine texture fills the inner grain - both axes, no
        // marker known in advance.
        let ug = seam::unified_grain(&p.classes, &taus, 1.0, seam::PROLOGUE.len());
        let r_uf = seam::recovery(&ug.func_starts, &p.func_starts, 1);
        let r_ub = seam::recovery(&ug.block_starts, &p.block_starts, 1);
        outln!(
            "  UNIFIED  discovered coarse marker {:?} (the recurring inter-function transition):",
            ug.marker
        );
        outln!(
            "    function (texture discovers, marker completes, +/-1): P={:.3} R={:.3} F1={:.3}",
            r_uf.precision, r_uf.recall, r_uf.f1
        );
        outln!(
            "    block    (function anchors + texture)  : P={:.3} R={:.3} F1={:.3}",
            r_ub.precision, r_ub.recall, r_ub.f1
        );
        return ExitCode::SUCCESS;
    }

    // Cross-file dedup probe: compress every file in a directory two ways - each
    // file independently (no cross-file sharing) versus the concatenation coded
    // as one stream, where the match model spans file boundaries and dedupes
    // shared content. The "ladder" to split the stream back into files is just
    // the per-file lengths (8 bytes each, counted below). On a corpus with
    // cross-file redundancy the concatenated cost is far lower; on unique files
    // the two tie - the empirical test of the slice-and-connect idea.
    #[cfg(feature = "compress")]
    if let Some(dir) = &archive_dir {
        let baked = seam::baked_model();
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        match std::fs::read_dir(dir) {
            Ok(rd) => {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if !p.is_file() {
                        continue;
                    }
                    match read_input(&p) {
                        Ok(b) if b.is_empty() => {}
                        Ok(b) => files.push((p.display().to_string(), b)),
                        Err(why) => out::say!("trex seam: {why}"),
                    }
                }
            }
            Err(e) => {
                out::say!("trex seam --archive-dir: cannot read {dir}: {e}");
                return ExitCode::FAILURE;
            }
        }
        if files.is_empty() {
            out::say!("trex seam --archive-dir: no readable files in {dir}");
            return ExitCode::FAILURE;
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let mut indep_bits = 0.0f64;
        let mut concat: Vec<u8> = Vec::new();
        let mut total = 0usize;
        for (_, b) in &files {
            indep_bits += seam::logistic_mix_bits(b, true, &[], Some(baked));
            concat.extend_from_slice(b);
            total += b.len();
        }
        let concat_bits = seam::logistic_mix_bits(&concat, true, &[], Some(baked));
        let ladder_bits = files.len() as f64 * 64.0; // one u64 length per boundary
        let tf = total as f64;
        outln!("archive: {} files, {total} bytes", files.len());
        outln!("  independent per-file: {:.4} bpb  ({indep_bits:.0} bits)", indep_bits / tf);
        outln!(
            "  concatenated stream : {:.4} bpb  ({concat_bits:.0} bits + {ladder_bits:.0} ladder)  [match model dedupes cross-file]",
            (concat_bits + ladder_bits) / tf
        );
        let saving = (1.0 - (concat_bits + ladder_bits) / indep_bits) * 100.0;
        outln!("  cross-file dedup saving: {saving:.1}%");
        return ExitCode::SUCCESS;
    }

    // Predictive compression: corpus-free, adaptive, multi-scale (and
    // orbit-context) bits/byte versus BPE tokens plus codebook.
    #[cfg(feature = "compress")]
    if compress {
        let Some(full) = input.as_deref() else {
            out::say!("trex seam --compress: no input (pass a FILE or --text STRING)");
            return ExitCode::FAILURE;
        };
        let bytes = match max_bytes {
            Some(k) => &full[..k.min(full.len())],
            None => full,
        };
        let n = bytes.len();
        if n == 0 {
            out::say!("trex seam --compress: empty input");
            return ExitCode::FAILURE;
        }
        let nf = n as f64;
        if bench_coder {
            // Time only the shipped coder. With --chunks N
            // it slices the input across N cores (each from the baked prior).
            let t0 = std::time::Instant::now();
            let bits = if chunks == 1 {
                seam::logistic_mix_bits(bytes, true, &[], Some(seam::baked_model()))
            } else {
                seam::compress_chunks(bytes, chunks, Some(seam::baked_model()))
            };
            let dt = t0.elapsed().as_secs_f64();
            outln!(
                "bench-coder: {n} bytes  {chunks} chunks  {:.4} bpb  {dt:.3} s  {:.1} ns/byte",
                bits / nf,
                dt * 1e9 / nf
            );
            return ExitCode::SUCCESS;
        }
        let warm_seed: Vec<u8> = match &warm_file {
            Some(p) => {
                let mut s = match read_input(p) {
                    Ok(text) => text,
                    Err(why) => {
                        out::say!("trex seam: {why}");
                        return ExitCode::FAILURE;
                    }
                };
                if let Some(k) = warm_bytes {
                    s.truncate(k);
                }
                s
            }
            None => Vec::new(),
        };
        print_compress_table("trex seam --compress", bytes, &warm_seed);
        return ExitCode::SUCCESS;
    }

    // The boundary-recovery benchmark: segment spaceless text with no
    // dictionary and score against the known word boundaries, optionally
    // against the count-BPE baseline.
    if recover {
        const VOCAB: &[&str] = &[
            "data", "stream", "model", "token", "signal", "past", "future", "read", "byte",
            "scale", "field", "probe", "cortex", "lattice", "vector",
        ];
        // With a file, the corpus is that file's real words with the spaces removed, the fairer
        // test, because the synthetic vocabulary below is 15 words that recur constantly and
        // favors any recurrence rule. Without one, the synthetic corpus is used, and its seed is a flag
        // rather than a constant so a comparison can be run over a spread rather than one draw.
        let (bytes, truth) = match &input {
            Some(text) => seam::despaced_text(text, max_bytes.unwrap_or(1 << 17)),
            None => seam::spaceless_corpus(VOCAB, words, corpus_seed),
        };
        let cfg = SeamConfig { order, cut_threshold, passes: passes_override.unwrap_or(0), ..SeamConfig::default() };
        let used_passes = if cfg.passes == 0 { seam::auto_passes(bytes.len()) } else { cfg.passes };
        let field = seam::analyze_with(&bytes, &cfg);
        let rs = seam::recovery(&field.internal_cuts(), &truth, 1);
        // `--words` sizes the synthetic corpus only.
        let corpus = if input.is_some() { String::new() } else { format!(" ({words} words)") };
        outln!(
            "trex seam --recover: {} bytes{corpus}, {} true boundaries, order {order}, passes {used_passes}",
            bytes.len(),
            truth.len()
        );
        outln!(
            "  seam (no dictionary):   P={:.3} R={:.3} F1={:.3}  ({} cuts, {} hit)",
            rs.precision, rs.recall, rs.f1, rs.predicted, rs.hit
        );
        if compare_bpe {
            let bcuts = seam::bpe_boundaries(&bytes, 200);
            let rb = seam::recovery(&bcuts, &truth, 1);
            outln!(
                "  count-BPE (200 merges): P={:.3} R={:.3} F1={:.3}  ({} piece boundaries)",
                rb.precision, rb.recall, rb.f1, rb.predicted
            );
            outln!(
                "  -> seam recovers word boundaries {:+.3} F1 over count-BPE: the bidirectional",
                rs.f1 - rb.f1
            );
            outln!("     predictive signal (past<->future branching entropy) BPE has no access to.");
        }
        return ExitCode::SUCCESS;
    }

    let Some(input) = input else {
        out::say!("trex seam: no input given (pass a FILE, --text STRING, or --recover)");
        return ExitCode::FAILURE;
    };
    let layered = layer_or_fail!(COMMAND, layers, at_grain, &input);
    let cfg = SeamConfig { order, cut_threshold, passes: passes_override.unwrap_or(0), ..SeamConfig::default() };
    // The lex the field was read over is kept for the lean and the supertokens,
    // and where the field is read across the cores the lean is read with it.
    // The model of English reads a lex of its own, so those take one made for
    // them.
    let (field, lexed, leaned) = if english {
        (seam::analyze_with_model(&input, &seam::english_model(), &cfg), None, None)
    } else if input.len() < HEAVY_FIELD_ACROSS_FROM {
        let tokens = trex::lexer::lex(&input);
        (seam::analyze_over(&input, &tokens, &cfg), Some(tokens), None)
    } else if json {
        let (field, tokens) = seam::analyze_lexed(&input, &cfg);
        (field, Some(tokens), None)
    } else {
        let (field, tokens, lean) = seam::analyze_leaned(&input, &cfg);
        (field, Some(tokens), Some(lean))
    };

    if json {
        let values = |values: &[f32]| out::joined(values.len(), LINE_NS / 2, |k, text| out::append(text, format_args!("{:.3}", values[k])));
        out::write(&format!("{{\"len\":{},\"cuts\":[", field.len));
        out::joined(field.cuts.len(), LINE_NS / 4, |k, text| out::append(text, format_args!("{}", field.cuts[k])));
        out::write("],\"fwd\":[");
        values(&field.fwd_entropy);
        out::write("],\"bwd\":[");
        values(&field.bwd_entropy);
        out::write("],\"boundary\":[");
        values(&field.boundary);
        outln!("]}}");
        return ExitCode::SUCCESS;
    }

    let segs = field.segments();
    let tokens = match lexed {
        Some(tokens) => tokens,
        None if input.len() < HEAVY_FIELD_ACROSS_FROM => trex::lexer::lex(&input),
        None => trex::lattice::whole_lex(&input),
    };
    // The supertokens of the lex, at the supertoken grain.
    let supers = (at_grain == trex::ast::Grain::Super).then(|| layered.units(&tokens, &input));
    match &supers {
        Some(units) => out::line(&format!(
            "trex seam (super grain{}): {} bytes, {} supertokens, order {order}, {} segments (bidirectional branching entropy)",
            layer_said(&layered),
            field.len,
            units.len(),
            segs.len()
        )),
        None => out::line(&format!(
            "trex seam: {} bytes, order {order}, {} segments (bidirectional branching entropy)",
            field.len,
            segs.len()
        )),
    }
    let (byte_lean, token_lean) = match leaned {
        Some(lean) => lean,
        None => trex::profile::LeanProfile::of_seam(&input, &tokens, &field),
    };
    out::line(&lean_line("bytes", &byte_lean));
    out::line(&lean_line("tokens", &token_lean));

    if show_field {
        out::line("  per-byte branching entropy, and the strength of a cut before the byte:");
        out::listed(input.len().min(limit), 2 * LINE_NS, |t, text| {
            let b = input[t];
            let c = if b.is_ascii_graphic() { b as char } else { '.' };
            line_to!(
                text,
                "    {t:>6} {c}  fwd={:.2} bwd={:.2} str={:.2}",
                field.fwd_entropy[t],
                field.bwd_entropy[t],
                field.boundary[t]
            );
        });
        if input.len() > limit {
            outln!("    ... (+{} more bytes; raise --limit)", input.len() - limit);
        }
    }

    if show_segment || !show_field {
        outln!("  segments:");
        out::listed(segs.len().min(limit), LINE_NS, |k, text| {
            let (s, e) = segs[k];
            let shown = String::from_utf8_lossy(&input[s..e]);
            let shown = &shown[..shown.char_indices().nth(40).map_or(shown.len(), |(at, _)| at)];
            line_to!(text, "    [{s:>6}..{e:<6}] {shown:?}");
        });
        if segs.len() > limit {
            outln!("    ... (+{} more segments; raise --limit)", segs.len() - limit);
        }
    }

    if let Some(units) = &supers {
        let ctx = trex::profile::AxisCtx { seam: Some(&field), ..trex::profile::AxisCtx::new(&input) };
        let tiles: Vec<trex::profile::SeamProfile> = trex::profile::fold_tiles_across_cores(units, &tokens, input.len(), &ctx);
        let what = "tokens, mean forward and backward entropy, cuts, strongest seam";
        list_units(&input, units, limit_given.then_some(limit), what, |k, _| {
            let p = &tiles[k];
            if p.count == 0 {
                return format!("n={:<4}", 0);
            }
            format!("n={:<4} fwd={:.2} bwd={:.2} cuts={:<3} strongest={:.2}", p.count, p.mean_fwd(), p.mean_bwd(), p.cuts, p.strength_max)
        });
    }

    ExitCode::SUCCESS
}

/// One rung's lean as `trex seam` prints it: the shares of its units leaning
/// ahead, behind and neither way, its turns, and its persistence, the turns
/// over what leans drawn on their own with the same shares would give.
fn lean_line(rung: &str, lean: &trex::profile::LeanProfile) -> String {
    let units = lean.units();
    let share = |count: u64| if units == 0 { 0.0 } else { 100.0 * count as f64 / units as f64 };
    let persistence = match lean.persistence() {
        Some(p) => format!("{p:.3}"),
        None => "none".to_string(),
    };
    format!(
        "  lean over {rung}: {units} units, ahead {:.1}%, behind {:.1}%, even {:.1}%; {} turns, persistence {persistence}",
        share(lean.ahead),
        share(lean.behind),
        share(lean.even),
        lean.turns
    )
}

fn run_siblings(args: &[String]) -> ExitCode {
    const COMMAND: &str = "siblings";
    let mut inputs: Vec<Vec<u8>> = Vec::new();
    let mut grain = trex::ast::Grain::Byte;
    let mut limit = usize::MAX;
    let mut limit_given = false;
    let mut by_content = false;
    let mut pairing = trex::siblings::TokenPairing::TopDown;
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            // Each file is decoded the way a scan decodes a file, and a binary
            // file is refused by name, since siblings compares text files.
            match read_undecoded(std::path::Path::new(arg)) {
                Ok(raw) if trex::files::is_binary(&raw) => {
                    out::say!("trex siblings: {arg} holds a NUL byte and is binary; siblings compares text files");
                    return ExitCode::FAILURE;
                }
                Ok(raw) => inputs.push(trex::encoding::decode(raw)),
                Err(why) => {
                    out::say!("trex: {why}");
                    return ExitCode::FAILURE;
                }
            }
            i += 1;
            continue;
        }
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--grain" => {
                i += 1;
                grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!(COMMAND, args, i, "--limit");
                limit_given = true;
            }
            "--by" => {
                i += 1;
                by_content = match args.get(i).map(String::as_str) {
                    Some("position") => false,
                    Some("content") => true,
                    Some(other) => {
                        out::say!("trex siblings: unknown way to compare '{other}' (position|content)");
                        return ExitCode::FAILURE;
                    }
                    None => {
                        out::say!("trex siblings: --by needs a way to compare (position|content)");
                        return ExitCode::FAILURE;
                    }
                };
            }
            "--exact" => pairing = trex::siblings::TokenPairing::Exact,
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    if pairing == trex::siblings::TokenPairing::Exact && !by_content {
        out::say!("trex siblings: --exact pairs by content: give --by content");
        return ExitCode::FAILURE;
    }
    if inputs.len() < 2 {
        out::say!("trex siblings: give two files or more to compare");
        return ExitCode::FAILURE;
    }
    // A partition and the records are read in the first file's bytes.
    let layered = layer_or_fail!(COMMAND, layers, grain, &inputs[0]);
    let views: Vec<&[u8]> = inputs.iter().map(Vec::as_slice).collect();
    if by_content {
        // Pairing reads each file's own units, so the layer is one cut from
        // each file's bytes: the role cut or a text layer.
        let layer = match &layered {
            trex::supertoken::UnitLayer::Role => None,
            trex::supertoken::UnitLayer::Text(layer) => Some(*layer),
            _ => {
                out::say!(
                    "trex siblings: --by content pairs each file's own units, and a partition or a lens's records are units of the first file alone; name a text layer, or compare them --by position"
                );
                return ExitCode::FAILURE;
            }
        };
        let read = trex::siblings::read_paired_layered(&views, grain, pairing, layer);
        return print_paired_siblings(&read, &layered, &inputs[0], limit_given.then_some(limit));
    }
    let read = trex::siblings::read_layered(&views, grain, &layered);
    if read.grain == trex::ast::Grain::Super {
        out::line(&format!(
            "trex siblings (super grain{}): {} files, {} supertokens in the first, compared position by position",
            layer_said(&layered),
            read.siblings,
            read.supertokens.len()
        ));
    } else {
        out::line(&format!("trex siblings: {} files, compared position by position", read.siblings));
    }
    out::line("");
    print_agreements(&[("bytes", &read.bytes), ("lines", &read.lines), ("tokens", &read.tokens), ("token kinds", &read.kinds)]);
    if read.grain == trex::ast::Grain::Super {
        let units: Vec<trex::supertoken::SuperToken> = read.supertokens.iter().map(|s| s.unit.clone()).collect();
        let what = "token positions: by text n, match and differ, then by kind match and differ";
        out::line("");
        list_units(&inputs[0], &units, limit_given.then_some(limit), what, |k, _| {
            let (text, kinds) = (&read.supertokens[k].tokens, &read.supertokens[k].kinds);
            format!(
                "n={:<4} match={:<4} differ={:<4} kinds match={:<4} differ={}",
                text.positions, text.matching, text.differing, kinds.matching, kinds.differing
            )
        });
    }
    ExitCode::SUCCESS
}

/// Prints how a set's files compare where their units are paired by content
/// with those of the first file, `first`: a row a kind of unit, and at the
/// supertoken grain the first file's supertokens, `limit` of them.
fn print_paired_siblings(read: &trex::siblings::PairedReading, layer: &trex::supertoken::UnitLayer, first: &[u8], limit: Option<usize>) -> ExitCode {
    let tokens = match read.pairing {
        trex::siblings::TokenPairing::TopDown => "its tokens within paired supertokens",
        trex::siblings::TokenPairing::Exact => "its tokens over the whole streams",
    };
    if read.grain == trex::ast::Grain::Super {
        out::line(&format!(
            "trex siblings (super grain{}): {} files, {} supertokens in the first, paired by content with the first file, {tokens}",
            layer_said(layer),
            read.siblings,
            read.tiles.len()
        ));
    } else {
        out::line(&format!("trex siblings: {} files, paired by content with the first file, {tokens}", read.siblings));
    }
    out::line("");
    print_agreements(&[("lines", &read.lines), ("tokens", &read.tokens), ("supertokens", &read.supertokens)]);
    if read.grain == trex::ast::Grain::Super {
        let units: Vec<trex::supertoken::SuperToken> = read.tiles.iter().map(|tile| tile.unit.clone()).collect();
        let what = "token positions: n, match and differ, then line positions n, match and differ";
        out::line("");
        list_units(first, &units, limit, what, |k, _| {
            let (tokens, lines) = (&read.tiles[k].tokens, &read.tiles[k].lines);
            format!(
                "n={:<4} match={:<4} differ={:<4} lines n={:<4} match={:<4} differ={}",
                tokens.positions, tokens.matching, tokens.differing, lines.positions, lines.matching, lines.differing
            )
        });
    }
    ExitCode::SUCCESS
}

/// Prints one row a kind of position, each column as wide as its widest entry.
fn print_agreements(kinds: &[(&str, &trex::siblings::Agreement)]) {
    const HEADS: [&str; 7] = ["positions", "in 2+ files", "match", "differ", "match %", "match from start", "longest run"];
    let rows: Vec<(&str, [String; 7])> = kinds
        .iter()
        .map(|&(kind, counts)| {
            let share = match counts.matching_share() {
                Some(share) => format!("{:.1}%", share * 100.0),
                None => "-".to_string(),
            };
            let cells = [
                counts.positions.to_string(),
                counts.in_two_or_more.to_string(),
                counts.matching.to_string(),
                counts.differing.to_string(),
                share,
                counts.matching_from_start.to_string(),
                counts.longest_run.to_string(),
            ];
            (kind, cells)
        })
        .collect();
    let widths: Vec<usize> = (0..HEADS.len()).map(|c| rows.iter().map(|(_, cells)| cells[c].len()).fold(HEADS[c].len(), usize::max)).collect();
    let joined = |cells: &mut dyn Iterator<Item = &str>| -> String {
        cells.zip(&widths).map(|(cell, &width)| format!("{cell:>width$}")).collect::<Vec<_>>().join("  ")
    };
    out::line(&format!("{:13}{}", "", joined(&mut HEADS.iter().copied())));
    for (kind, cells) in &rows {
        out::line(&format!("{kind:<13}{}", joined(&mut cells.iter().map(String::as_str))));
    }
}

fn run_orbit(args: &[String]) -> ExitCode {
    const COMMAND: &str = "orbit";
    use trex::orbit::{self, OrbitGroup};
    let mut input: Option<Vec<u8>> = None;
    let mut group = OrbitGroup::Shape;
    let mut collapse = false;
    let mut boundary = false;
    let mut fields = false;
    let mut query: Option<Vec<u8>> = None;
    let mut limit = usize::MAX;
    let mut limit_given = false;
    let mut grain = trex::ast::Grain::Byte;
    let mut decls = trex::Declarations::new();
    let mut layers = LayerFlags::default();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !is_flag(arg) {
            match one_input(COMMAND, input.is_some(), arg) {
                Ok(b) => input = Some(b),
                Err(failed) => return failed,
            }
            i += 1;
            continue;
        }
        take_declaration_or_fail!(args, i, decls);
        take_layer_or_fail!(COMMAND, args, i, layers);
        match arg {
            "--" => paths_only = true,
            "-h" | "--help" => {
                print_axis_help(COMMAND);
                return ExitCode::SUCCESS;
            }
            "--group" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --group needs a value");
                    return ExitCode::FAILURE;
                };
                let Some(g) = OrbitGroup::parse(v) else {
                    out::say!("trex: unknown group {v:?} (identity|case|case/ascii|case/full|case/lower|notation|shape|e8|ip|url|time|path|fold|numeric, or a typed relation such as subnet/24)");
                    return ExitCode::FAILURE;
                };
                group = g;
            }
            "--collapse" => collapse = true,
            "--boundary" => boundary = true,
            "--fields" => fields = true,
            "--limit" => {
                i += 1;
                limit = flag_value_or_fail!("orbit", args, i, "--limit");
                limit_given = true;
            }
            "--grain" => {
                i += 1;
                grain = match grain_arg(COMMAND, args, i) {
                    Ok(g) => g,
                    Err(code) => return code,
                };
            }
            "--same-as" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --same-as needs a text");
                    return ExitCode::FAILURE;
                };
                query = Some(v.clone().into_bytes());
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if input.is_some() {
                    return second_input(COMMAND, "--text");
                }
                input = Some(v.clone().into_bytes());
            }
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    let Some(input) = input else {
        out::say!("trex orbit: no input given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };
    if grain == trex::ast::Grain::Super && !fields {
        out::say!("trex orbit: --grain super lists each supertoken's records, which --fields reads; add --fields");
        return ExitCode::FAILURE;
    }
    let layered = layer_or_fail!(COMMAND, layers, grain, &input);

    // Equivariant match: every span in the query's orbit (matches up to the group).
    if let Some(q) = query {
        let key = orbit::canonical(&q, group);
        let toks = lex_declared(&input, &decls, true);
        let hits = orbit::OrbitReading::of(&toks, &input, group).in_orbit(&key);
        outln!(
            "trex orbit --same-as {:?} (group {}): {} spans in the same orbit",
            String::from_utf8_lossy(&q),
            group.label(),
            hits.len()
        );
        out::listed(hits.len().min(limit), LINE_NS, |k, text| {
            let t = &toks[hits[k]];
            line_to!(text, "    [{:>6}..{:<6}] {:?}", t.start(), t.end(), String::from_utf8_lossy(&input[t.span()]));
        });
        if hits.len() > limit {
            outln!("    ... (+{} more spans; raise --limit)", hits.len() - limit);
        }
        return ExitCode::SUCCESS;
    }

    // Orbit-change boundary: cut where the symbol kind changes.
    if boundary {
        let cuts = orbit::shape_boundaries(&input);
        outln!("trex orbit --boundary: {} symbol-kind transitions", cuts.len());
        let segments = cuts.len() + 1;
        out::listed(segments.min(limit), LINE_NS, |k, text| {
            let s = if k == 0 { 0 } else { cuts[k - 1] };
            let e = cuts.get(k).map_or(input.len(), |&cut| cut);
            line_to!(text, "    [{s:>6}..{e:<6}] {:?}", String::from_utf8_lossy(&input[s..e]));
        });
        if segments > limit {
            outln!("    ... (+{} more segments; raise --limit)", segments - limit);
        }
        return ExitCode::SUCCESS;
    }

    // Records by their fields: each line folded field by field under the
    // group, in order and in any order.
    if fields {
        let o = trex::record_orbit::read_lines_with(&input, group, decls.set());
        // The lex and its supertokens, at the supertoken grain.
        let supers = (grain == trex::ast::Grain::Super).then(|| {
            let toks = lex_declared(&input, &decls, false);
            let units = layered.units(&toks, &input);
            (toks, units)
        });
        let units_said = match &supers {
            Some((_, units)) => format!(", {} supertokens", units.len()),
            None => String::new(),
        };
        out::line(&format!(
            "trex orbit --fields (group {}{}): {} records, {} with two fields or more{units_said}",
            group.label(),
            if supers.is_some() { format!(", super grain{}", layer_said(&layered)) } else { String::new() },
            o.records,
            o.multi_field
        ));
        out::line(&format!("    distinct as written: {}", o.distinct_written()));
        out::line(&format!("    distinct by their fields in order: {}", o.distinct_in_order()));
        out::line(&format!("    distinct by their fields in any order: {}", o.distinct_in_any_order()));
        out::line(&format!("    the same as another except for the order of their fields: {}", o.order_only()));
        if let Some((toks, units)) = &supers {
            let field = trex::record_orbit::RecordField::new(&input, toks, group, decls.set());
            let ctx = trex::profile::AxisCtx { records: Some(&field), ..trex::profile::AxisCtx::new(&input) };
            let tiles: Vec<trex::record_orbit::RecordOrbits> = trex::profile::fold_tiles_across_cores(units, toks, input.len(), &ctx);
            let what = "records whose line starts in it: with two fields or more, distinct as written, by fields in order and in any order";
            list_units(&input, units, limit_given.then_some(limit), what, |k, _| {
                let r = &tiles[k];
                format!(
                    "records={:<3} two+={:<3} written={:<3} in order={:<3} any order={}",
                    r.records,
                    r.multi_field,
                    r.distinct_written(),
                    r.distinct_in_order(),
                    r.distinct_in_any_order()
                )
            });
        }
        return ExitCode::SUCCESS;
    }

    // Orbit-collapse: distinct raw forms folding onto each orbit representative.
    if collapse {
        let reading = orbit::OrbitReading::of(&lex_declared(&input, &decls, true), &input, group);
        let classes = reading.classes(&input);
        let (raw, orb) = (reading.distinct_forms(&input), classes.len());
        outln!(
            "trex orbit --collapse (group {}): {raw} raw forms -> {orb} orbits ({}x reduction)",
            group.label(),
            if orb > 0 { raw as f32 / orb as f32 } else { 1.0 }
        );
        out::listed(orb.min(limit), LINE_NS, |k, text| {
            let (o, texts) = classes.class(k);
            let forms = reading.forms(&input, texts);
            if forms.len() > 1 {
                line_to!(text, "    {o:?}  <-  {forms:?}");
            } else {
                line_to!(text, "    {o:?}");
            }
        });
        if orb > limit {
            outln!("    ... (+{} more orbits; raise --limit)", orb - limit);
        }
        return ExitCode::SUCCESS;
    }

    // Default: list each token with its orbit representative.
    let toks = lex_declared(&input, &decls, true);
    outln!("trex orbit (group {}): {} tokens", group.label(), toks.len());
    let shown = &toks[..toks.len().min(limit)];
    let reading = orbit::OrbitReading::of(shown, &input, group);
    out::listed(shown.len(), LINE_NS, |k, text| {
        let t = &shown[k];
        line_to!(
            text,
            "    [{:>6}..{:<6}] {:?} -> {:?}",
            t.start(),
            t.end(),
            String::from_utf8_lossy(&input[t.span()]),
            reading.orbit_of(k)
        );
    });
    if toks.len() > limit {
        outln!("    ... (+{} more tokens; raise --limit)", toks.len() - limit);
    }
    ExitCode::SUCCESS
}

fn run_prefilter(args: &[String]) -> ExitCode {
    use trex::prefilter::{BloomFilter, CuckooFilter, Membership, XorFilter};
    const COMMAND: &str = "prefilter";

    let mut corpus: Option<Vec<u8>> = None;
    let mut literals: Vec<Vec<u8>> = Vec::new();
    let mut which = String::from("bloom");
    let mut verify = false;

    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        match args[i].as_str() {
            path if paths_only || !is_flag(path) => match one_input(COMMAND, corpus.is_some(), path) {
                Ok(b) => corpus = Some(b),
                Err(failed) => return failed,
            },
            "--" => paths_only = true,
            "-h" | "--help" => {
                outln!("usage: trex prefilter (FILE | --text STRING) [--literal L]... [--filter bloom|cuckoo|xor] [--verify]");
                outln!("  which literals might occur in the input, by a filter over its n-grams that never");
                outln!("  answers no for a literal that occurs");
                outln!("  --literal L            a literal to test, repeatable");
                outln!("  --filter NAME          bloom (the default), cuckoo or xor");
                outln!("  --verify               check every literal that occurs reads as a possible match in all three");
                outln!("  a FILE that begins with a dash goes after --");
                return ExitCode::SUCCESS;
            }
            "--text" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --text needs a value");
                    return ExitCode::FAILURE;
                };
                if corpus.is_some() {
                    return second_input(COMMAND, "--text");
                }
                corpus = Some(v.clone().into_bytes());
            }
            "--literal" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --literal needs a value");
                    return ExitCode::FAILURE;
                };
                literals.push(v.clone().into_bytes());
            }
            "--filter" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    out::say!("trex: --filter needs a value");
                    return ExitCode::FAILURE;
                };
                which = v.clone();
            }
            "--verify" => verify = true,
            flag => return unknown_flag(COMMAND, flag),
        }
        i += 1;
    }
    if literals.is_empty() && !verify {
        out::say!("trex prefilter: nothing to check; give --literal TEXT or --verify");
        return ExitCode::FAILURE;
    }

    let Some(corpus) = corpus else {
        out::say!("trex prefilter: no corpus given (pass a FILE or --text STRING)");
        return ExitCode::FAILURE;
    };

    let filter: Box<dyn Membership> = match which.as_str() {
        "bloom" => Box::new(BloomFilter::build(&corpus)),
        "cuckoo" => Box::new(CuckooFilter::build(&corpus)),
        "xor" => Box::new(XorFilter::build(&corpus)),
        other => {
            out::say!("trex: unknown filter {other:?} (use bloom, cuckoo, or xor)");
            return ExitCode::FAILURE;
        }
    };

    for lit in &literals {
        let shown = String::from_utf8_lossy(lit);
        if filter.might_contain(lit) {
            // An approximate yes; confirm with an exact search so the
            // report separates a true hit from a filter false positive.
            let exact = trex::byte_simd::contains(&corpus, lit);
            let verdict = if exact { "present (confirmed)" } else { "filter false positive" };
            outln!("{}: {shown:?} -> might occur; {verdict}", filter.name());
        } else {
            outln!("{}: {shown:?} -> ABSENT (rejected with no corpus scan)", filter.name());
        }
    }

    if verify {
        return run_prefilter_verify(&corpus);
    }
    ExitCode::SUCCESS
}

/// Verify the no-false-negative contract over a corpus: every literal
/// that truly occurs must be reported as a possible match by all three
/// filters. Also report how many genuinely-absent probes each filter
/// rejects, which is the scanning the prefilter saves.
fn run_prefilter_verify(corpus: &[u8]) -> ExitCode {
    let checks = trex::prefilter::verify(corpus);
    outln!("verification over a {} byte corpus", corpus.len());
    if let Some(first) = checks.first() {
        outln!("  present probes: {}   absent probes: {}", first.present, first.absent);
    }
    let mut all_ok = true;
    for c in &checks {
        let reject_pct = 100.0 * c.rejected as f64 / c.absent as f64;
        outln!(
            "  {:>6}: {} false negatives, {}/{} absent rejected ({reject_pct:.1}% scans saved)",
            c.name, c.false_negatives, c.rejected, c.absent
        );
        if c.false_negatives != 0 {
            all_ok = false;
        }
    }
    if all_ok {
        outln!("zero false negatives across all filters: the contract holds.");
        ExitCode::SUCCESS
    } else {
        out::say!("FALSE NEGATIVE DETECTED: a present literal was reported absent.");
        ExitCode::FAILURE
    }
}
