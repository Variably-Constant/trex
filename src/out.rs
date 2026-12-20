//! The standard output as the commands write it, with the bytes written
//! counted, so `--stats` can say how many were printed.
//!
//! On a console each line is written as it is printed, so a person reads it as
//! it comes. Anywhere else, a pipe or a file, what a thread prints is held in a
//! block of its own and written when the block reaches [`BLOCK`] bytes, at
//! [`flush`], and when the thread ends, as GNU grep and ripgrep hold theirs: a
//! long listing then makes a write and a console check a block, not a line.
//! Whether the output is a console is read once.
//!
//! Whether a thread's own values are dropped as the process ends is the
//! platform's to decide, so a command writes its main thread's block before
//! every way it ends, and so does every wait for more input (`--follow`,
//! `tail -f`) and the end of each command a resident runs. A thread of
//! Flynnel's pool lives as long as the process, so a block it held would
//! wait on the process's end: no pool thread prints through this module, and
//! one that did is written through at once and fails a debug build.

use std::cell::{Cell, RefCell};
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

static PRINTED: AtomicU64 = AtomicU64::new(0);

/// How many bytes a thread holds before it writes them: 64 KiB, the block
/// GNU grep and ripgrep write a pipe or a file in.
const BLOCK: usize = 64 * 1024;

/// Whether the standard output is a console: [`UNREAD`] until it is first
/// asked, then [`CONSOLE`] or [`NOT_CONSOLE`].
static WHERE: AtomicU8 = AtomicU8::new(UNREAD);
const UNREAD: u8 = 0;
const CONSOLE: u8 = 1;
const NOT_CONSOLE: u8 = 2;

/// What a thread printed and has not written yet, written as the thread ends.
struct Held(RefCell<Vec<u8>>);

impl Drop for Held {
    fn drop(&mut self) {
        let held = self.0.get_mut();
        if !held.is_empty() {
            write_out(held);
        }
    }
}

thread_local! {
    static HELD: Held = const { Held(RefCell::new(Vec::new())) };
    /// Whether this thread is one of Flynnel's, which live as long as the
    /// process: read from its name the first time it prints.
    static POOLED: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Whether the standard output is a console, read the first time it is asked.
fn to_console() -> bool {
    match WHERE.load(Ordering::Relaxed) {
        CONSOLE => true,
        NOT_CONSOLE => false,
        _unread => {
            let console = std::io::stdout().is_terminal();
            WHERE.store(if console { CONSOLE } else { NOT_CONSOLE }, Ordering::Relaxed);
            console
        }
    }
}

/// Whether this thread is one of Flynnel's, whose names all open `flynnel-`.
fn pooled() -> bool {
    POOLED.with(|pooled| match pooled.get() {
        Some(known) => known,
        None => {
            let known = std::thread::current().name().is_some_and(|name| name.starts_with("flynnel-"));
            pooled.set(Some(known));
            known
        }
    })
}

/// Write `bytes` to the standard output now, ending the run as [`unwritten`]
/// says where it cannot be written, and empty it.
fn write_out(bytes: &mut Vec<u8>) {
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(bytes).and_then(|()| out.flush()) {
        unwritten(&e);
    }
    bytes.clear();
}

/// Print `parts` one after another: at once on a console or on a thread of
/// Flynnel's, into this thread's block anywhere else.
fn put(parts: &[&[u8]]) {
    let pooled = pooled();
    debug_assert!(!pooled, "a thread of Flynnel's printed through crate::out, whose block would outlive it");
    if pooled || to_console() {
        let mut out = std::io::stdout().lock();
        for part in parts {
            if let Err(e) = out.write_all(part) {
                unwritten(&e);
            }
        }
        return;
    }
    HELD.with(|held| {
        let mut held = held.0.borrow_mut();
        for part in parts {
            held.extend_from_slice(part);
        }
        if held.len() >= BLOCK {
            write_out(&mut held);
        }
    });
}

/// Write what this thread holds to the standard output now: before the
/// process ends, before a wait for more input, and before what goes to the
/// standard error must follow the lines already printed.
pub fn flush() {
    HELD.with(|held| {
        let mut held = held.0.borrow_mut();
        if !held.is_empty() {
            write_out(&mut held);
        }
    });
    if let Err(e) = std::io::stdout().lock().flush() {
        unwritten(&e);
    }
}

/// [`flush`] for a panic's hook, so the lines printed before a panic come
/// before its message. A panic that came while this thread's block was being
/// written, or after the thread's values were dropped, leaves a block that
/// cannot be written now, and that is said on the standard error.
pub fn flush_after_panic() {
    let written = HELD.try_with(|held| match held.0.try_borrow_mut() {
        Ok(mut held) => {
            if !held.is_empty() {
                write_out(&mut held);
            }
        }
        Err(busy) => eprintln!("trex: the lines held when the panic came are not written: {busy}"),
    });
    if let Err(gone) = written {
        eprintln!("trex: the lines held when the panic came are not written: {gone}");
    }
}

/// Say `message` and a newline on the standard error once what this thread
/// holds is written, so it reads after every line printed before it where
/// both streams go to one place. [`say!`] is how a command calls it.
pub fn say_line(message: std::fmt::Arguments<'_>) {
    flush();
    eprintln!("{message}");
}

/// [`say_line`] for a message of the library's, handed over as its text: the
/// sink the command sets for them with [`trex::message::set_sink`].
pub fn say_text(message: &str) {
    say_line(format_args!("{message}"));
}

/// Say a line on the standard error as `eprintln!` says one, after the lines
/// already printed: every line a command that prints through this module says
/// there goes this way.
macro_rules! say {
    ($($arg:tt)*) => {
        $crate::out::say_line(format_args!($($arg)*))
    };
}
pub(crate) use say;

/// Print `s` and a newline.
pub fn line(s: &str) {
    put(&[s.as_bytes(), b"\n"]);
    PRINTED.fetch_add(s.len() as u64 + 1, Ordering::Relaxed);
}

/// Print what `args` format and a newline. [`outln!`] is how a command calls it.
pub fn line_of(args: std::fmt::Arguments<'_>) {
    match args.as_str() {
        Some(text) => line(text),
        None => line(&args.to_string()),
    }
}

/// Print a line as `println!` prints one, through this module: every line a
/// command that prints through it writes goes this way, so the lines keep their
/// order.
macro_rules! outln {
    () => {
        $crate::out::line("")
    };
    ($($arg:tt)*) => {
        $crate::out::line_of(format_args!($($arg)*))
    };
}
pub(crate) use outln;

/// Ends the run after a write to the standard output failed: quietly with
/// status 0 where its reader closed the pipe, as `trex ... | head` does, and
/// otherwise with the error on the standard error and status 1, since the
/// output is cut short.
pub fn unwritten(e: &std::io::Error) -> ! {
    if e.kind() == std::io::ErrorKind::BrokenPipe {
        std::process::exit(0);
    }
    cut_short(&e.to_string())
}

/// [`unwritten`] for an error known only as printed, as a panic of `println!`
/// gives it. A closed pipe is told by the operating system's code at its
/// end: the codes the standard library reads as a broken pipe.
pub fn unwritten_as_printed(why: &str) -> ! {
    const CLOSED: &[&str] = if cfg!(windows) { &["(os error 109)", "(os error 232)"] } else { &["(os error 32)"] };
    if CLOSED.iter().any(|code| why.ends_with(code)) {
        std::process::exit(0);
    }
    cut_short(why)
}

/// Ends the run with status 1 after saying why its output could not be
/// written.
fn cut_short(why: &str) -> ! {
    eprintln!("trex: the output could not be written: {why}");
    std::process::exit(1);
}

/// Print `bytes` as they are and a newline. A Windows console takes UTF-8
/// alone, so bytes that are not are printed there as text, each ill-formed
/// part U+FFFD; a file or a pipe takes them all.
pub fn bytes_line(bytes: &[u8]) {
    if cfg!(windows) && to_console() {
        let text = String::from_utf8_lossy(bytes);
        put(&[text.as_bytes(), b"\n"]);
    } else {
        put(&[bytes, b"\n"]);
    }
    PRINTED.fetch_add(bytes.len() as u64 + 1, Ordering::Relaxed);
}

/// Print `s` with no newline after it.
pub fn write(s: &str) {
    put(&[s.as_bytes()]);
    PRINTED.fetch_add(s.len() as u64, Ordering::Relaxed);
}

/// How many bytes the reports have printed so far.
pub fn printed() -> u64 {
    PRINTED.load(Ordering::Relaxed)
}

/// How many items one chunk of a listing has.
const LISTED_A_CHUNK: usize = 1 << 10;

/// About how many nanoseconds a listing takes one core to write from which its
/// chunks are written across the cores.
const LISTED_ACROSS_NS: usize = 4_000_000;

/// Prints items `0..n` of a listing: `item` writes item `k`'s part of it to the end
/// of a text, in about `ns` nanoseconds. See [`listed_to`].
pub fn listed(n: usize, ns: usize, item: impl Fn(usize, &mut String) + Sync) {
    listed_to(n, ns, item, write);
}

/// Prints items `0..n` of a JSON array, a comma between each two: `item` writes item
/// `k` to the end of a text, in about `ns` nanoseconds.
pub fn joined(n: usize, ns: usize, item: impl Fn(usize, &mut String) + Sync) {
    listed(n, ns, |k, text| {
        if k > 0 {
            text.push(',');
        }
        item(k, text);
    });
}

/// Lists items `0..n`: `item` writes item `k`'s part of the listing to the end of a
/// text, in about `ns` nanoseconds, which only says how the work is shared, and
/// `print` prints the texts in the items' order. Each text is a chunk's. From
/// [`LISTED_ACROSS_NS`] a batch of chunks, four a core, is written across the cores
/// and then printed, so what is kept is a batch's.
pub fn listed_to(n: usize, ns: usize, item: impl Fn(usize, &mut String) + Sync, mut print: impl FnMut(&str)) {
    let chunks = n.div_ceil(LISTED_A_CHUNK);
    let chunk = |c: usize, text: &mut String| {
        text.clear();
        for k in c * LISTED_A_CHUNK..((c + 1) * LISTED_A_CHUNK).min(n) {
            item(k, text);
        }
    };
    if n.saturating_mul(ns) < LISTED_ACROSS_NS {
        let mut text = String::new();
        for c in 0..chunks {
            chunk(c, &mut text);
            print(&text);
        }
        return;
    }
    let batch = 4 * trex::cores::count();
    let mut texts = vec![String::new(); batch.min(chunks)];
    for first in (0..chunks).step_by(batch) {
        let texts = &mut texts[..batch.min(chunks - first)];
        let plan = flynnel::JobPlan::set_profile(0, texts.len().min(u32::MAX as usize) as u32, flynnel::DispatchProfile::Streaming)
            .with_cost_ns_per_elem(LISTED_A_CHUNK.saturating_mul(ns).min(u32::MAX as usize) as u32);
        flynnel::sched::par_iter::for_each_chunk_indexed_min_leaf(&plan, texts, 1, |from, part| {
            for (k, text) in part.iter_mut().enumerate() {
                chunk(first + from + k, text);
            }
        });
        for text in &*texts {
            print(text);
        }
    }
}

/// Writes `args` to the end of `text`.
pub fn append(text: &mut String, args: std::fmt::Arguments<'_>) {
    std::fmt::Write::write_fmt(text, args).expect("a String takes every write");
}

/// `text` with spaces added to make it `width` characters, before it where
/// `right`, after it otherwise; a text of `width` characters or more is given
/// as it is. A format's width is at most `u16::MAX`, and a table's cell can be
/// longer.
#[must_use]
pub fn padded(text: &str, width: usize, right: bool) -> String {
    let pad = width.saturating_sub(text.chars().count());
    let mut out = String::with_capacity(text.len() + pad);
    if !right {
        out.push_str(text);
    }
    out.extend(std::iter::repeat_n(' ', pad));
    if right {
        out.push_str(text);
    }
    out
}

/// Write a line to the end of a text, as [`outln!`] prints one.
macro_rules! line_to {
    ($text:expr, $($arg:tt)*) => {{
        $crate::out::append($text, format_args!($($arg)*));
        $text.push('\n');
    }};
}
pub(crate) use line_to;

#[cfg(test)]
mod tests {
    use super::{LISTED_A_CHUNK, LISTED_ACROSS_NS, append, listed_to};

    /// A listing is its items' parts in order, whether its chunks are written
    /// across the cores or not, at counts on both sides of a chunk's and of a
    /// batch's, items that write nothing among them.
    #[test]
    fn a_listing_is_its_items_in_order() {
        let part = |k: usize, text: &mut String| {
            if !k.is_multiple_of(7) {
                append(text, format_args!("{k} {}\n", "x".repeat(k % 5)));
            }
        };
        let batch = 4 * trex::cores::count() * LISTED_A_CHUNK;
        for n in [0, 1, 6, LISTED_A_CHUNK - 1, LISTED_A_CHUNK, LISTED_A_CHUNK + 1, batch, batch + 1, 2 * batch + 777] {
            let mut want = String::new();
            for k in 0..n {
                part(k, &mut want);
            }
            for ns in [0, 1, LISTED_ACROSS_NS] {
                let mut got = String::new();
                listed_to(n, ns, part, |text| got.push_str(text));
                assert!(got == want, "{n} items of {ns} ns");
            }
        }
    }

    /// Whether a thread of the given name, `None` for one with no name, reads
    /// as one of Flynnel's.
    fn pooled_as(name: Option<&str>) -> bool {
        let builder = match name {
            Some(name) => std::thread::Builder::new().name(name.to_string()),
            None => std::thread::Builder::new(),
        };
        builder.spawn(super::pooled).expect("a thread starts").join().expect("the thread ends")
    }

    #[test]
    fn a_thread_named_as_flynnel_names_its_own_is_pooled_and_no_other_is() {
        assert!(pooled_as(Some("flynnel-sched-0")));
        assert!(!pooled_as(Some("trex-command")));
        assert!(!pooled_as(Some("sched-flynnel")));
        assert!(!pooled_as(None));
    }
}
