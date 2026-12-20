//! Where the pattern readings run out of stack.
//!
//! The parsers, the raw search's compiler and the matchers descend a pattern
//! recursively, so nesting depth is stack depth, and
//! [`trex::parser::NEST_LIMIT`] is the depth past which a pattern is refused
//! rather than allowed to overflow. This reports the depth at which an
//! unguarded reading actually dies, for each reading the limit guards: a
//! token pattern, parsed; a byte-pattern between backticks, parsed by the
//! token parser and scanned, so its matchers descend the tree too; a raw
//! search, parsed, compiled and run; and a raw search of nested lookaheads,
//! where each level the set engine runs is a search inside a search. So the
//! limit can be set from these frames rather than from another crate's
//! default.
//!
//! Each depth is read by a fresh copy of this program and the parent reads
//! its exit status. That is the only way to ask: a stack overflow aborts the
//! process rather than unwinding, so it is not a panic a thread can fail to
//! join on and not something `catch_unwind` sees. A child that exits cleanly
//! survived the depth, whether the reading succeeded or was refused; a child
//! that dies did not.
//!
//! With a reading (`token`, `backticks`, `raw` or `lookahead`) and a depth,
//! read at that depth and exit, on a spawned thread where `thread` follows.
//! With none, drive the search for every reading.

use std::env;
use std::hint::black_box;
use std::process::Command;

/// The deepest nesting to try before giving up on finding an edge at all.
const DEEPEST: u32 = 1 << 22;

/// What a child reads at a depth.
#[derive(Clone, Copy)]
enum Reading {
    /// A token pattern, `(((..."a"...)))`, parsed.
    Token,
    /// A byte-pattern between backticks, `` `(((...a...)))` ``, parsed by
    /// the token parser and scanned.
    Backticks,
    /// A raw search, `(((...a...)))`, parsed, compiled and run.
    Raw,
    /// A raw search, `(?=(?=(?=...a...)))`, parsed, compiled and run on the
    /// set engine.
    Lookahead,
}

impl Reading {
    const ALL: [Reading; 4] = [Reading::Token, Reading::Backticks, Reading::Raw, Reading::Lookahead];

    fn name(self) -> &'static str {
        match self {
            Reading::Token => "token",
            Reading::Backticks => "backticks",
            Reading::Raw => "raw",
            Reading::Lookahead => "lookahead",
        }
    }

    fn what(self) -> &'static str {
        match self {
            Reading::Token => "a token pattern, parsed",
            Reading::Backticks => "a byte-pattern between backticks, parsed and scanned",
            Reading::Raw => "a raw search, parsed, compiled and run",
            Reading::Lookahead => "a raw search of nested lookaheads, parsed, compiled and run",
        }
    }

    fn named(name: &str) -> Option<Reading> {
        Reading::ALL.into_iter().find(|r| r.name() == name)
    }
}

/// Read at `depth` with the guard raised past anything under test, so the
/// reading recurses rather than refusing: this measures the stack, not the
/// guard. A refusal is a return, and returning at all is the answer being
/// sought.
fn read_at(reading: Reading, depth: u32) {
    let (open, close) = ("(".repeat(depth as usize), ")".repeat(depth as usize));
    let shapes = trex::custom::ShapeSet::new();
    match reading {
        Reading::Token => {
            let parsed = trex::parser::parse_with_shapes_to_depth(&format!("{open}\"a\"{close}"), &shapes, u32::MAX);
            black_box(parsed.is_ok());
        }
        Reading::Backticks => match trex::parser::parse_with_shapes_to_depth(&format!("`{open}a{close}`"), &shapes, u32::MAX) {
            Ok(pattern) => {
                black_box(trex::scan(&pattern, b"a b a"));
            }
            Err(refused) => {
                black_box(refused);
            }
        },
        Reading::Raw => read_raw(&format!("{open}a{close}")),
        Reading::Lookahead => read_raw(&format!("{}a{close}", "(?=".repeat(depth as usize))),
    }
}

/// Parses, compiles and runs the raw search `src` with no limit on its depth.
fn read_raw(src: &str) {
    match trex::bytepat::parse_in_to_depth(src.as_bytes(), trex::bytepat::Mode::Raw, u32::MAX) {
        Ok(pattern) => {
            let raw = trex::byte_search::RawRegex::compile(&pattern);
            black_box(raw.find_iter(b"a b a").count());
        }
        Err(refused) => {
            black_box(refused);
        }
    }
}

/// The stack a spawned thread is given when nothing asks for one, which is
/// what a test harness thread runs on: `RUST_MIN_STACK` where it is set, as
/// the standard library reads it, else 2 MiB. The search reports the size it
/// used, so a reading taken under a different one is not mistaken for this.
///
/// # Errors
///
/// `RUST_MIN_STACK` set to something that is no byte count.
fn spawned_stack() -> Result<usize, String> {
    match env::var("RUST_MIN_STACK") {
        Ok(v) => v.parse::<usize>().map_err(|e| format!("RUST_MIN_STACK={v} is not a byte count: {e}")),
        Err(env::VarError::NotPresent) => Ok(2 * 1024 * 1024),
        Err(env::VarError::NotUnicode(v)) => Err(format!("RUST_MIN_STACK={v:?} is not a byte count")),
    }
}

/// [`read_at`] on a spawned thread of `stack` bytes rather than the
/// process's first one.
///
/// The two differ and the difference is the whole point of asking: on Windows
/// the main thread's stack is fixed by the linker at a megabyte, while a
/// spawned thread takes [`spawned_stack`]. A limit read off the main thread
/// alone describes neither the threads a test harness runs on nor the ones a
/// caller spawns.
fn read_at_on_thread(reading: Reading, depth: u32, stack: usize) {
    let handle = std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || read_at(reading, depth))
        .expect("spawn a thread to read on");
    // An overflow aborts the process, so this join only returns when the depth
    // was survivable.
    handle.join().expect("the reading thread to finish");
}

/// Whether a fresh copy of this program survives `reading` at `depth`, on the
/// main thread or on a spawned one.
fn survives(exe: &str, reading: Reading, depth: u32, on_thread: bool) -> bool {
    let mut cmd = Command::new(exe);
    cmd.arg(reading.name()).arg(depth.to_string());
    if on_thread {
        cmd.arg("thread");
    }
    match cmd.status() {
        Ok(status) => status.success(),
        Err(e) => {
            println!("    could not run {exe} at depth {depth}: {e}");
            false
        }
    }
}

/// The deepest depth that lived and the shallowest that died, by doubling to
/// find an edge and bisecting to place it.
fn ceiling(exe: &str, reading: Reading, on_thread: bool) -> Option<(u32, u32)> {
    let mut ok = 1u32;
    let mut dead = 0u32;
    let mut probe = 16u32;
    while probe < DEEPEST {
        if survives(exe, reading, probe, on_thread) {
            ok = probe;
            probe *= 2;
        } else {
            dead = probe;
            break;
        }
    }
    if dead == 0 {
        println!("    no depth up to {DEEPEST} killed a child; deepest tried {ok}");
        return None;
    }
    let (mut lo, mut hi) = (ok, dead);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if survives(exe, reading, mid, on_thread) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some((lo, hi))
}

/// Find and print each reading's ceilings, and say so where the limit is at
/// or past one, which would leave the guard unreachable.
fn drive(exe: &str, stack: usize) {
    let limit = trex::parser::NEST_LIMIT;
    println!("trex {}", trex::version());
    println!("the crate refuses past {limit} groups");
    println!("a child reads at each depth; the parent reads whether it lived");
    println!(
        "profile: {}",
        if cfg!(debug_assertions) { "debug, larger frames" } else { "release" }
    );
    let places = [(false, "on the process's first thread".to_string()), (true, format!("on a spawned thread of {stack} bytes"))];
    for reading in Reading::ALL {
        println!("\n{}:", reading.what());
        for (on_thread, place) in &places {
            println!("  {place}:");
            if let Some((lo, hi)) = ceiling(exe, reading, *on_thread) {
                println!("    deepest that lived: {lo}");
                println!("    first that died:    {hi}");
                if limit >= lo {
                    println!(
                        "    NEST_LIMIT is {limit}, at or past the {lo} this stack holds, so the\n    \
                         guard is never reached and a deep pattern takes the process down"
                    );
                }
            }
        }
    }
    println!("\nDONE");
}

fn main() {
    let stack = match spawned_stack() {
        Ok(bytes) => bytes,
        Err(why) => {
            println!("{why}");
            std::process::exit(2);
        }
    };
    let args: Vec<String> = env::args().collect();
    match args.as_slice() {
        [exe] => drive(exe, stack),
        [_, name, depth, rest @ ..] if rest.len() <= 1 => {
            let Some(reading) = Reading::named(name) else {
                println!("`{name}` is not a reading; the readings are token, backticks, raw and lookahead");
                std::process::exit(2);
            };
            let on_thread = rest.first().is_some_and(|a| a == "thread");
            match depth.parse::<u32>() {
                Ok(d) if on_thread => read_at_on_thread(reading, d, stack),
                Ok(d) => read_at(reading, d),
                Err(e) => {
                    println!("depth `{depth}` is not a number: {e}");
                    std::process::exit(2);
                }
            }
        }
        _ => {
            println!("usage: nest_ceiling [token|backticks|raw|lookahead DEPTH [thread]]");
            std::process::exit(2);
        }
    }
}
