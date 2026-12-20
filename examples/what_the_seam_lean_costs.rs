//! What the seam reading's lean costs over a file, against the seam field read
//! without it, timed inside the process as the bindings' seam call is timed: one
//! call, its milliseconds, the process's processor time across it, and the
//! processor cycles every thread of the process took for it.
//!
//! The mode names what the clock covers:
//! - `base`: the field as [`trex::seam::analyze_in`] reads a file's bytes, with
//!   a lex of its own, and no lean;
//! - `field`: the field and its lex as [`trex::seam::analyze_lexed`] reads them,
//!   the field the bindings read the lean over, and no lean;
//! - `current`: that field and lex and the lean over the bytes and the tokens,
//!   as `trex.axes.seam` and `Measure-TrexSeam` read a file;
//! - `folded`: the field, its lex and the lean read together by
//!   [`trex::seam::analyze_leaned`], the bytes' lean counted in the pass that
//!   reads the boundaries;
//! - `lean`: the lean alone, [`trex::profile::LeanProfile::of_seam`], over a field
//!   and a lex read before the clock starts.
//!
//! Standard output gets the field's cuts and a digest of them, alike in every
//! mode. The error output gets `call ms <ms>`, `cpu ms <ms>` and `cycles m
//! <millions>`, which the lane's rows runner reads with -CallTime, and in the
//! modes that read the lean its units leaning ahead, behind and neither way over
//! the bytes and over the tokens, as `lean <ahead> <behind> <even> ...`.
//!
//!     cargo run --release --example what_the_seam_lean_costs -- <base|field|current|folded|lean> <file>

use std::hash::{Hash, Hasher};
use std::time::Instant;

use trex::profile::LeanProfile;
use trex::seam::{SeamConfig, SeamField};

/// The processor time and cycles of this process so far.
#[cfg(windows)]
mod clock {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn QueryProcessCycleTime(process: isize, cycles: *mut u64) -> i32;
        fn GetProcessTimes(process: isize, creation: *mut u64, exit: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    }

    /// The processor cycles every thread of this process has taken so far.
    pub fn cycles() -> u64 {
        let mut count = 0u64;
        // SAFETY: the handle is this process's own pseudo handle, and the call
        // writes the count into a local.
        unsafe { QueryProcessCycleTime(GetCurrentProcess(), &raw mut count) };
        count
    }

    /// The processor time this process has taken so far, user and kernel, in
    /// steps of 100 nanoseconds.
    pub fn cpu() -> u64 {
        let (mut creation, mut exit, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
        // SAFETY: as in `cycles`, each pointer is a local the call writes.
        unsafe { GetProcessTimes(GetCurrentProcess(), &raw mut creation, &raw mut exit, &raw mut kernel, &raw mut user) };
        kernel + user
    }
}

/// The processor time and cycles of this process so far, none where the
/// platform does not count them.
#[cfg(not(windows))]
mod clock {
    pub fn cycles() -> u64 {
        0
    }

    pub fn cpu() -> u64 {
        0
    }
}

/// What a mode read: the field's cuts, and the lean over the bytes and over the
/// tokens where the mode reads it. The field and the lex are dropped inside the
/// call, as the bindings drop them inside theirs.
struct Read {
    cuts: Vec<usize>,
    lean: Option<(LeanProfile, LeanProfile)>,
}

/// The cuts of `field`, taken out of it.
fn cuts_of(mut field: SeamField) -> Vec<usize> {
    std::mem::take(&mut field.cuts)
}

/// Runs `call`, printing its milliseconds, the processor time and the cycles it
/// took on the error output, and gives what it read.
fn timed(call: impl FnOnce() -> Read) -> Read {
    let (cycles_began, cpu_began, began) = (clock::cycles(), clock::cpu(), Instant::now());
    let read = call();
    let ms = began.elapsed().as_secs_f64() * 1e3;
    let cpu_ms = (clock::cpu() - cpu_began) as f64 / 1e4;
    let cycles_m = (clock::cycles() - cycles_began) as f64 / 1e6;
    eprintln!("call ms {ms:.3}");
    eprintln!("cpu ms {cpu_ms:.3}");
    eprintln!("cycles m {cycles_m:.3}");
    read
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(mode), Some(path)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: what_the_seam_lean_costs <base|field|current|folded|lean> <file>");
        std::process::exit(2);
    };
    let bytes = trex::encoding::decode(std::fs::read(path).expect("the file"));
    let cfg = SeamConfig::default();
    let read = match mode.as_str() {
        "base" => timed(|| Read { cuts: trex::seam::analyze_in(&bytes[..], &cfg).cuts.clone(), lean: None }),
        "field" => timed(|| Read { cuts: cuts_of(trex::seam::analyze_lexed(&bytes, &cfg).0), lean: None }),
        "current" => timed(|| {
            let (field, tokens) = trex::seam::analyze_lexed(&bytes, &cfg);
            let lean = LeanProfile::of_seam(&bytes, &tokens, &field);
            Read { cuts: cuts_of(field), lean: Some(lean) }
        }),
        "folded" => timed(|| {
            let (field, _tokens, lean) = trex::seam::analyze_leaned(&bytes, &cfg);
            Read { cuts: cuts_of(field), lean: Some(lean) }
        }),
        "lean" => {
            let (field, tokens) = trex::seam::analyze_lexed(&bytes, &cfg);
            let lean = timed(|| Read { cuts: Vec::new(), lean: Some(LeanProfile::of_seam(&bytes, &tokens, &field)) }).lean;
            Read { cuts: cuts_of(field), lean }
        }
        other => {
            eprintln!("what_the_seam_lean_costs: unknown mode '{other}' (base|field|current|folded|lean)");
            std::process::exit(2);
        }
    };
    let mut digest = std::collections::hash_map::DefaultHasher::new();
    read.cuts.hash(&mut digest);
    println!("cuts {} digest {:016x}", read.cuts.len(), digest.finish());
    if let Some((on_bytes, on_tokens)) = read.lean {
        eprintln!(
            "lean {} {} {} {} over the bytes, {} {} {} {} over the tokens",
            on_bytes.ahead, on_bytes.behind, on_bytes.even, on_bytes.turns, on_tokens.ahead, on_tokens.behind, on_tokens.even, on_tokens.turns
        );
    }
}
