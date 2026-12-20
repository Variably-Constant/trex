//! What reading a log's stamps in the order the file writes them makes of
//! real logs, and what it costs, before any of it is built into the lattice.
//!
//! For each file named, the lines with a dated timestamp as
//! [`trex::timeline::stamps`] finds them, each timestamp its instant in
//! nanoseconds, in the file's order:
//! - how many lines have a dated timestamp, and how many have a timestamp
//!   with no date;
//! - from each stamp to the next: how many steps go to the same time, how
//!   many go forward and how many go back; the forward gaps' mean and their
//!   coefficient of variation from exact sums, a beat near 0, random near 1
//!   and bursts above 1; the longest gap and the byte where the stamp after it
//!   starts; the largest step back and the byte where the stamp it reaches
//!   starts;
//! - the stamps a second, over the time from the earliest stamp to the latest;
//! - the same reading folded over each 64 KiB chunk of the file and the
//!   chunks' readings joined in order, which must equal the whole file's: the
//!   check that the reading is a monoid on real logs;
//! - the milliseconds reading the stamps took, and the fold.
//!
//! One tab-separated `time` row a file under a header line, or an `error` row
//! where the stamps do not read. Each file's end is noted on standard error.
//!
//!     cargo run --release --example what_event_time_reads -- <file>...

use std::cmp::Ordering;
use std::time::Instant;

/// The bytes of each chunk the fold is taken over: larger than the lattice's
/// 2 KB chunks, so the check joins fewer runs; the module's own tests join a
/// run cut at every stamp.
const CHUNK: usize = 64 * 1024;

/// A run of stamps read in order: how many, the first and the last, the
/// earliest and the latest, and every step from one stamp to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EventTime {
    stamps: u64,
    first: i64,
    last: i64,
    earliest: i64,
    latest: i64,
    zero: u64,
    forward: u64,
    back: u64,
    forward_sum: u128,
    forward_squares: u128,
    /// The longest forward gap, and the number of the stamp after it; the
    /// first such stamp where two gaps are as long.
    longest: (u64, u64),
    /// The largest step back, and the number of the stamp the step reaches;
    /// the first such stamp where two steps are as large.
    back_most: (u64, u64),
}

impl EventTime {
    /// No stamps: the identity of [`EventTime::then`].
    const EMPTY: EventTime = EventTime {
        stamps: 0,
        first: 0,
        last: 0,
        earliest: i64::MAX,
        latest: i64::MIN,
        zero: 0,
        forward: 0,
        back: 0,
        forward_sum: 0,
        forward_squares: 0,
        longest: (0, 0),
        back_most: (0, 0),
    };

    /// One stamp at `at`.
    fn of(at: i64) -> EventTime {
        EventTime { stamps: 1, first: at, last: at, earliest: at, latest: at, ..EventTime::EMPTY }
    }

    /// `self` then `next`: the step from `self`'s last stamp to `next`'s first
    /// is counted with the steps inside each, and `next`'s stamps are
    /// numbered after `self`'s.
    fn then(&self, next: &EventTime) -> EventTime {
        if self.stamps == 0 {
            return *next;
        }
        if next.stamps == 0 {
            return *self;
        }
        let mut out = EventTime {
            stamps: self.stamps + next.stamps,
            first: self.first,
            last: next.last,
            earliest: self.earliest.min(next.earliest),
            latest: self.latest.max(next.latest),
            zero: self.zero + next.zero,
            forward: self.forward + next.forward,
            back: self.back + next.back,
            forward_sum: self.forward_sum + next.forward_sum,
            forward_squares: self.forward_squares + next.forward_squares,
            longest: self.longest,
            back_most: self.back_most,
        };
        // The steps in the order of the stamps they reach: `self`'s own, the
        // join, then `next`'s own, each taking the place only where it is
        // larger, so the first of equal steps is the one kept.
        let join = i128::from(next.first) - i128::from(self.last);
        let at = self.stamps;
        match join.cmp(&0) {
            Ordering::Equal => out.zero += 1,
            Ordering::Greater => {
                let gap = u64::try_from(join).expect("a step between two 64-bit instants fits 64 bits");
                out.forward += 1;
                out.forward_sum += u128::from(gap);
                out.forward_squares += u128::from(gap) * u128::from(gap);
                if gap > out.longest.0 {
                    out.longest = (gap, at);
                }
            }
            Ordering::Less => {
                let gap = u64::try_from(-join).expect("a step between two 64-bit instants fits 64 bits");
                out.back += 1;
                if gap > out.back_most.0 {
                    out.back_most = (gap, at);
                }
            }
        }
        if next.longest.0 > out.longest.0 {
            out.longest = (next.longest.0, next.longest.1 + at);
        }
        if next.back_most.0 > out.back_most.0 {
            out.back_most = (next.back_most.0, next.back_most.1 + at);
        }
        out
    }
}

/// The reading of `instants` in order, one stamp after another.
fn fold(instants: impl Iterator<Item = i64>) -> EventTime {
    instants.fold(EventTime::EMPTY, |run, at| run.then(&EventTime::of(at)))
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    assert!(!paths.is_empty(), "usage: what_event_time_reads <file>...");
    println!(
        "row\tfile\tlines\tstamped\tunread\tzoneless\tyearless\tzero\tforward\tback\tmean_gap_ms\tcv\tlongest_ms\tlongest_at_byte\tback_most_ms\tback_at_byte\tspan_s\tper_second\tchunks\tchunks_join_whole\tread_ms\tfold_ms"
    );
    let clock = trex::typed::Clock::current();
    for (k, path) in paths.iter().enumerate() {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let name = std::path::Path::new(path).file_name().and_then(std::ffi::OsStr::to_str).expect("a file name");
        let lines = bytes.iter().filter(|&&b| b == b'\n').count() + usize::from(!bytes.ends_with(b"\n") && !bytes.is_empty());
        let started = Instant::now();
        let read = match trex::timeline::stamps(&bytes, clock) {
            Ok(read) => read,
            Err(why) => {
                println!("error\t{name}\t{lines}\t{why}");
                eprintln!("{name}: {why}, {} of {}", k + 1, paths.len());
                continue;
            }
        };
        let read_ms = started.elapsed().as_secs_f64() * 1e3;
        let started = Instant::now();
        let whole = fold(read.timed.spans.iter().map(|span| span.start));
        let fold_ms = started.elapsed().as_secs_f64() * 1e3;
        // Each chunk's stamps are those of the lines that start in it.
        let mut chunks: Vec<EventTime> = vec![EventTime::EMPTY; bytes.len().div_ceil(CHUNK).max(1)];
        for (&(from, _to), span) in read.lines.iter().zip(&read.timed.spans) {
            let chunk = &mut chunks[from / CHUNK];
            *chunk = chunk.then(&EventTime::of(span.start));
        }
        let joined = chunks.iter().fold(EventTime::EMPTY, |run, chunk| run.then(chunk));
        let byte_of = |stamp: u64| -> String {
            let i = usize::try_from(stamp).expect("a stamp's number counts lines held in memory");
            read.lines.get(i).map_or_else(|| "-".to_string(), |&(from, _to)| from.to_string())
        };
        let (mean_ms, cv) = if whole.forward == 0 {
            (f64::NAN, f64::NAN)
        } else {
            let (n, sum, squares) = (whole.forward as f64, whole.forward_sum as f64, whole.forward_squares as f64);
            (sum / n / 1e6, (n * squares / (sum * sum) - 1.0).max(0.0).sqrt())
        };
        let span_s = if whole.stamps == 0 { 0.0 } else { (i128::from(whole.latest) - i128::from(whole.earliest)) as f64 / 1e9 };
        let per_second = if span_s > 0.0 { whole.stamps as f64 / span_s } else { f64::NAN };
        let longest_at = if whole.forward == 0 { "-".to_string() } else { byte_of(whole.longest.1) };
        let back_at = if whole.back == 0 { "-".to_string() } else { byte_of(whole.back_most.1) };
        println!(
            "time\t{name}\t{lines}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{mean_ms:.6}\t{cv:.4}\t{:.6}\t{longest_at}\t{:.6}\t{back_at}\t{span_s:.3}\t{per_second:.3}\t{}\t{}\t{read_ms:.2}\t{fold_ms:.3}",
            whole.stamps,
            read.unread,
            read.zoneless,
            read.yearless,
            whole.zero,
            whole.forward,
            whole.back,
            whole.longest.0 as f64 / 1e6,
            whole.back_most.0 as f64 / 1e6,
            chunks.len(),
            joined == whole,
        );
        eprintln!("{name} read, {} of {}", k + 1, paths.len());
    }
}
