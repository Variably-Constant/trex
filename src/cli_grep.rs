//! `trex grep`: the lines of its inputs a pattern finds, printed as GNU grep
//! prints them.
//!
//! A pattern reads as grep's basic regular expression unless a flag says
//! otherwise: `-E` extended, `-F` plain text, `-P` the raw search's own syntax
//! and `-t` a token pattern. [`trex::posix`] turns the first three into one raw
//! search. Each line is an input of its own, so a match never runs across a
//! line's end, and under `-t` each line is lexed alone, with a quoted string's
//! inside lexed too.
//!
//! The report is grep's, byte for byte: the prefixes, the context groups, the
//! colors, and the exit status of 0 for a selected line, 1 for none and 2 for
//! an error. The walk is `trex scan`'s: a directory walks through the ignore
//! crate, skipping hidden and ignored files, with or without a flag, `-r`
//! reads everything, and a file with a UTF-16 or UTF-32 mark is decoded. With
//! no path, what is piped or redirected in is read, and with neither the
//! current folder walks.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use trex::ast::{Atom, Pattern};
use trex::byte_search::{EndSearch, GramSketch, LineSearch, PlaceMap, RawMatch, RawRegex, Scout};
use trex::lattice::tokens::{RequiredTokens, TokenPresence};
use trex::lattice::words::WordPresence;
use trex::lattice::{Feeds, Monoid, Pyramid};
use trex::byte_simd::{Finder, PRINT_WIDTH};
use trex::encoding::{Encoding, Incremental};
use trex::files::{Source, Walk, WalkOptions};
use trex::orbit::{CaseFold, OrbitGroup};
use trex::posix::{self, Syntax};
use trex::resident::{Answering, Ask, Asked, AskerGone};
use trex::route_table::SKETCH_FROM;
use trex::window::Select;

mod routes;
use routes::{Meet, Route, RouteSet};

/// The least GNU grep 3.12 reads of an input at a time, before it rounds the
/// read up to whole pages of the host's memory.
const READ_LEAST: usize = 96 * 1024;

/// How much of an input is read at a time, as GNU grep 3.12 reads it on this
/// host: [`READ_LEAST`] rounded up to whole pages, the page size read the first
/// time it is asked for. It is also how far a NUL reaches back: the lines that
/// end before the read in which a NUL comes print as text, and the rest of the
/// input is binary.
fn read_size() -> usize {
    // 0 until a caller has read the page size. Callers that race each read it,
    // and each stores the same size.
    static READ_SIZE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    match READ_SIZE.load(Ordering::Relaxed) {
        0 => {
            let size = match trex::host::page_size() {
                Ok(page) => match READ_LEAST.checked_next_multiple_of(page) {
                    Some(size) => size,
                    None => {
                        trex::trace::event(format_args!("grep: no read of {READ_LEAST} bytes is whole pages of {page}; reading {READ_LEAST}"));
                        READ_LEAST
                    }
                },
                Err(why) => {
                    trex::trace::event(format_args!("grep: the host's page size: {why}; reading {READ_LEAST} bytes at a time"));
                    READ_LEAST
                }
            };
            READ_SIZE.store(size, Ordering::Relaxed);
            size
        }
        size => size,
    }
}

/// How many bytes buffer the standard output, or a resident's answer.
const OUTPUT_BUFFER: usize = 64 * 1024;

/// How many files are searched across the cores before their reports print.
const CHUNK: usize = 256;

/// How many bytes on the disk the archives and compressed files that are opened at
/// once across the cores take at most, one larger file being opened alone. What is
/// inside them stays in memory until it is searched.
const OPENED_TOGETHER: u64 = 16 * 1024 * 1024;

/// The size from which a buffer's lines are found across the cores where a
/// search for bytes finds them.
const ACROSS_CORES: usize = 16 * 1024 * 1024;

/// The size from which a line search finds them across the cores.
const STATES_ACROSS_CORES: usize = 4 * 1024 * 1024;

/// About how much of a buffer one core takes at a time.
const PIECE: usize = 1024 * 1024;
/// About how long a [`PIECE`] takes one core, in ns, which only says how the
/// pieces are shared: searched for a NUL, its lines holding a place counted, its
/// lines found, and read from a file with its lines found.
const NUL_PIECE_NS: u32 = 30_000;
const COUNTED_PIECE_NS: u32 = 60_000;
const LINES_PIECE_NS: u32 = 100_000;
const STREAMED_PIECE_NS: u32 = 300_000;
/// The size from which a resident, whose pool is running, finds a buffer's lines
/// across the cores.
const WARM_ACROSS_CORES: usize = 1024 * 1024;
/// How many of the pieces that decide a tie are compared together at the most,
/// which bounds what is read past the one that decides.
const TIE_PIECES: usize = 256;
/// About how long one of them takes one core, in ns, which only says how they
/// are shared.
const TIE_PIECE_NS: u32 = 100_000;
/// How many bytes of named files make it worth asking a resident to answer a run,
/// past what a line through it costs.
pub(crate) const WORTH_ASKING: u64 = 1024 * 1024;
/// The share of a file's slots its sketch leaves in past which the cores stream
/// the file with no places ahead: over the 330 MB test tree with no device,
/// reading by a sketch took 0.79 of the cores' time where it left 7% of the slots
/// and 1.03 where it left 12%.
const MOST_SKETCHED: f64 = 1.0 / 12.0;
/// The bytes from which a file goes to the device.
#[cfg(feature = "gpu")]
const DEVICE_FROM: u64 = 8 * 1024 * 1024;
/// The share of a file's blocks holding a place past which the cores, streaming
/// the file, answer sooner than the device does going by its places: over a kept
/// 94 MiB file the device took 0.97 of the cores' time at 1.3% of the blocks and
/// 1.07 at 2.6%.
#[cfg(feature = "gpu")]
const MOST_PLACES: f64 = 1.0 / 64.0;
/// How many times over the tries of an [`EndSearch`] read a line before the
/// program takes it.
const TABLE_READS: usize = 8;
/// A place this few bytes past the point from which a scout looked is close.
const CLOSE_PLACE: usize = 128;
/// How many close places running hand a stretch to the line search.
const CLOSE_PLACES: usize = 8;
/// About how many bytes the line search takes over at a time.
const STRETCH: usize = 64 * 1024;
/// How many pieces of a streamed file are read before the lines in them print,
/// which bounds how many of its lines a file of any length keeps in memory at once.
const STREAM_WINDOW: u64 = 256;
/// How far past its piece a core first reads for the line feed that closes the
/// piece, a reach that doubles while the line goes on.
const LINE_REACH: u64 = 64 * 1024;
/// The size past which a core's stream buffer, grown for a long line, is given
/// back once its piece is read.
const STREAM_BUFFER_KEPT: usize = 4 * PIECE;

/// How many runs this process has searched, which numbers each. A resident runs
/// many, each with a pattern of its own.
static RUNS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// This thread's line searches, each with the run it is for: those of two
    /// runs, since one can read an input beside another. The states one input
    /// builds serve every input of that run the thread reads after it.
    static LINE_SEARCHES: RefCell<Vec<(u64, LineSearch)>> = const { RefCell::new(Vec::new()) };
    /// This thread's end search and the run it is for.
    static END_SEARCH: RefCell<Option<(u64, EndSearch)>> = const { RefCell::new(None) };
    /// Whether this thread is answering for a resident, where a write that fails
    /// ends the ask and not the process.
    static ANSWERING: Cell<bool> = const { Cell::new(false) };
    /// The buffer this core reads the pieces of a streamed file into, kept from
    /// piece to piece so a piece touches no memory a piece before it did not.
    static STREAM_BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// The handle this core reads a streamed file's pieces through, by the
    /// streamed search it is for: weak, since the search holds the handle and
    /// closes it at its end.
    static STREAM_FILE: RefCell<Option<(u64, std::sync::Weak<std::fs::File>)>> = const { RefCell::new(None) };
}

/// How many streamed searches this process has begun, which tells one search's
/// handles from another's.
static STREAMS: AtomicU64 = AtomicU64::new(0);

/// A request from a resident's thread to the thread that holds the device.
#[cfg(feature = "gpu")]
enum DeviceAsk {
    /// Find where `prints` can start in each kept file of `files` and set it in
    /// the file's screen, where no more than `most_places` of its blocks hold a
    /// place and the file holds no NUL or `text` reads every file as text, then
    /// map each file screened. A file that is not on the device is passed over.
    Screen { files: Vec<(std::path::PathBuf, Arc<Screen>)>, prints: trex::byte_simd::Prints, text: bool, most_places: f64 },
    /// Where `prints` can start in the file at `path`, over the whole file, for a
    /// search that does not stream, answered on `reply`.
    Find {
        path: std::path::PathBuf,
        prints: trex::byte_simd::Prints,
        reply: std::sync::mpsc::Sender<Result<Option<trex::gpu::places::Found>, String>>,
    },
    /// Take onto the device the files `noted`, and those its searches noted, now
    /// that the ask is answered.
    Take { noted: Vec<std::path::PathBuf> },
}

/// The share of a kept file's blocks in which the device found a pattern's places,
/// by the file's path and the pattern's prints, as the thread that holds the
/// device tells it to the resident's answering thread.
#[cfg(feature = "gpu")]
type Share = ((std::path::PathBuf, u64), f64);

/// The shares the device last found, as the resident's answering thread keeps
/// them: a later search of a pattern in a file alone goes the way that answers it
/// fastest, waiting for the places where they were rare, as a rare word is
/// answered fastest by its places alone.
#[cfg(feature = "gpu")]
#[derive(Default)]
struct Shares {
    found: std::collections::HashMap<(std::path::PathBuf, u64), f64>,
    /// What the thread that holds the device says, taken at each ask's start.
    told: Option<std::sync::mpsc::Receiver<Share>>,
}

#[cfg(feature = "gpu")]
thread_local! {
    /// The shares the device found, on the resident's answering thread.
    static SHARES: RefCell<Shares> = RefCell::new(Shares::default());
}

/// How many shares a resident keeps before it forgets them all and learns again.
#[cfg(feature = "gpu")]
const ROUTES_KEPT: usize = 4096;

/// What tells one pattern's prints from another's among the shares.
#[cfg(feature = "gpu")]
fn prints_key(prints: &trex::byte_simd::Prints) -> u64 {
    prints.table().iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

/// Tell the resident's answering thread, through `tell`, the share of the file at
/// `path` in which the device found `prints`'s places.
#[cfg(feature = "gpu")]
fn learn_route(tell: &std::sync::mpsc::Sender<Share>, path: &Path, prints: &trex::byte_simd::Prints, share: f64) {
    if let Err(_answering_thread_gone) = tell.send(((path.to_path_buf(), prints_key(prints)), share)) {
        trex::trace::rung("grep", "the resident's answering thread is gone", 0);
    }
}

/// Take the shares the device found since the last ask, on the resident's
/// answering thread.
#[cfg(feature = "gpu")]
fn take_shares() {
    SHARES.with_borrow_mut(|shares| {
        let Some(told) = &shares.told else { return };
        let taken: Vec<Share> = told.try_iter().collect();
        for (key, share) in taken {
            if shares.found.len() >= ROUTES_KEPT {
                shares.found.clear();
            }
            shares.found.insert(key, share);
        }
    });
}

/// Whether the device last found `prints`'s places rare in the file at `path`, as
/// the resident's answering thread keeps it.
#[cfg(feature = "gpu")]
fn was_rare(path: &Path, prints: &trex::byte_simd::Prints) -> bool {
    SHARES.with_borrow(|shares| shares.found.get(&(path.to_path_buf(), prints_key(prints))).is_some_and(|&share| share <= MOST_PLACES))
}

/// Whether the resident is answering an ask, during which no file is taken onto
/// the device or sketched.
static ASKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// An ask being answered, for as long as this lives.
pub(crate) struct Asking;

impl Asking {
    pub(crate) fn begin() -> Asking {
        ASKING.store(true, Ordering::Release);
        trex::trace::event(format_args!("an ask begins"));
        Asking
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        ASKING.store(false, Ordering::Release);
        trex::trace::event(format_args!("an ask ends"));
    }
}

thread_local! {
    /// What the thread that sketches files last told the resident's answering
    /// thread.
    static CHOICES: RefCell<Choices> = RefCell::new(Choices::default());
    /// Whether an input before the file this thread searches printed a group. A
    /// search that writes its report to the output as it makes it separates its
    /// first group from that one itself; a report kept until its file is done is
    /// separated by what prints it.
    static GROUPED_BEFORE: Cell<bool> = const { Cell::new(false) };
}

/// What the thread that sketches files has told the resident's answering thread.
#[derive(Default)]
struct Choices {
    /// The sketches the resident keeps, which each run reads.
    sketches: Arc<SketchView>,
    /// What the thread that sketches files says, taken at each ask's start.
    told: Option<std::sync::mpsc::Receiver<Choice>>,
}

/// What the thread that sketches files tells the resident's answering thread.
enum Choice {
    /// The sketches the resident keeps now.
    Sketches(Arc<SketchView>),
}

/// Take what the thread that sketches files has said since the last ask, on the
/// resident's answering thread.
fn take_choices() {
    CHOICES.with_borrow_mut(|choices| {
        let Some(told) = &choices.told else { return };
        let mut taken = Vec::new();
        let mut gone = false;
        loop {
            match told.try_recv() {
                Ok(choice) => taken.push(choice),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    gone = true;
                    break;
                }
            }
        }
        if gone {
            eprintln!("trex resident: the thread that sketches files is gone; the sketches stay as they were");
            choices.told = None;
        }
        for choice in taken {
            match choice {
                Choice::Sketches(sketches) => choices.sketches = sketches,
            }
        }
    });
}

/// A file the resident keeps: the file as it was when its readings were taken,
/// and its lattice, which keeps the readings themselves (its trigram sketch, the
/// line feeds a search by the sketch reads, and its token readings once a token
/// search or a scan asked for one) under the process's memory limit.
struct Sketched {
    /// The file's length when its readings were taken.
    len: u64,
    /// When the file was last written, in ns since the epoch, when its readings
    /// were taken.
    modified: u128,
    first_nul: Option<u64>,
    /// Whether the file's head marks an encoding other than UTF-8, which a search
    /// of its own bytes alone does not decode.
    marked: bool,
    /// The file's first 512 bytes, which say whether a run opens it.
    head: Vec<u8>,
    /// The slots of the sketch across which a line runs with two others or more, as
    /// [`GramSketch::lines_across`] gives them, which a meet of the sketch's
    /// places leaves in for every clause.
    across: Vec<u64>,
    lattice: Arc<trex::lattice::Lattice>,
}

/// The files a resident keeps, each with its lattice. The process's memory limit
/// decides what each lattice keeps, the readings of the files read least recently
/// giving way first, so the store needs no budget of its own.
struct Sketches {
    files: std::collections::HashMap<std::path::PathBuf, Arc<Sketched>>,
}

impl Sketches {
    /// A store of no files.
    fn new() -> Sketches {
        Sketches { files: std::collections::HashMap::new() }
    }

    /// Whether the file at `path` is kept as it is now, `len` bytes long and last
    /// written at `modified`, with its sketch still kept. A search noted the
    /// file, so the look counts as a read of its lattice, which keeps the files
    /// searched most recently longest.
    fn holds(&self, path: &Path, len: u64, modified: u128) -> bool {
        self.files
            .get(path)
            .is_some_and(|sketched| sketched.len == len && sketched.modified == modified && sketched.lattice.kept().sketch().is_some())
    }

    /// Every file kept, by its path, as a search reads them.
    fn view(&self) -> SketchView {
        self.files.iter().map(|(path, sketched)| (path.clone(), Arc::clone(sketched))).collect()
    }

    /// Keep `sketched` for the file at `path`, and give the files whose lattices
    /// the memory limit has left with no sketch, which are let go.
    fn keep(&mut self, path: std::path::PathBuf, sketched: Sketched) -> Vec<std::path::PathBuf> {
        self.files.insert(path, Arc::new(sketched));
        self.let_go_unkept()
    }

    /// Let go of the files whose lattices the memory limit has left with no
    /// sketch, and give them. Looking at every kept file's lattice here is not a
    /// read, so it leaves the order in which they give way as the searches left it.
    fn let_go_unkept(&mut self) -> Vec<std::path::PathBuf> {
        let gone: Vec<std::path::PathBuf> = self
            .files
            .iter()
            .filter(|(_path, sketched)| !sketched.lattice.keeps().sketch)
            .map(|(path, _sketched)| path.clone())
            .collect();
        for path in &gone {
            self.files.remove(path);
        }
        gone
    }
}

/// The files a resident keeps, by their paths, as the thread that sketches files
/// last told them: what a search finds them by.
type SketchView = std::collections::HashMap<std::path::PathBuf, Arc<Sketched>>;

/// The doorbell of the thread that sketches files once an ask is answered,
/// where a resident started one.
static SKETCH_BELL: trex::set_once::SetOnce<std::sync::mpsc::Sender<ToKeeper>> = trex::set_once::SetOnce::new();

/// What the thread that sketches files is told.
enum ToKeeper {
    /// A large file an ask's cores searched, to sketch once the ask is answered.
    Noted(std::path::PathBuf),
    /// A large file a token search read, whose token reading to make once it is
    /// sketched and no ask is answered.
    ForTokens(std::path::PathBuf),
    /// A large file a scan read whole, whose scan's token reading to make once it is
    /// sketched and no ask is answered.
    ForScan(std::path::PathBuf),
    /// A large file a search under `-w` read, whose word reading to make once it
    /// is sketched and no ask is answered.
    ForWords(std::path::PathBuf),
    /// A large file an ask's cores searched, for the device to take once the
    /// files waiting are sketched.
    #[cfg(feature = "gpu")]
    ForTheDevice(std::path::PathBuf),
    /// The answer of an ask is sent.
    Answered,
}

/// Tell the thread that sketches files `message`, where a resident started one.
fn tell_the_keeper(message: ToKeeper) {
    if let Some(bell) = SKETCH_BELL.get()
        && let Err(_keeper_gone) = bell.send(message)
    {
        trex::trace::rung("grep", "the thread that sketches files is gone", 0);
    }
}

/// The doorbell of the thread that holds the device, where a resident started
/// one: the thread waits on it between asks, so no ask starts a thread.
#[cfg(feature = "gpu")]
static DOORBELL: trex::set_once::SetOnce<std::sync::mpsc::Sender<DeviceAsk>> = trex::set_once::SetOnce::new();

/// Whether this process's answering thread holds a device, which a core reads to
/// note the large files it searches for the device to take.
#[cfg(feature = "gpu")]
static DEVICE_UP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

const HELP: &str = "\
Usage: trex grep [OPTION]... PATTERN [FILE]...
Search for PATTERN in each FILE, one line at a time.

Reading the pattern:
  -G, --basic-regexp        a basic regular expression, the default
  -E, --extended-regexp     an extended regular expression
  -F, --fixed-strings       plain text
  -P, --perl-regexp         a regular expression with lookaround and references
  -t, --tokens              a TREX pattern, with each line read alone
  -e, --regexp=PATTERN      a pattern, given again for more
  -f, --file=FILE           patterns from FILE, one per line
  -i, -y, --ignore-case     fold case, by Unicode simple case folding
      --no-ignore-case      do not
  -w, --word-regexp         a match has no word character beside it
  -x, --line-regexp         a match is the whole line

Names of your own for a TREX pattern, read in the order given:
      --lib=FILE|FOLDER     the names that a pattern file, or each one in a
                            folder, declares
      --shape='NAME = `REGEX`'        a token of your own
      --shape-after='NAME = `REGEX`'  one that TREX's own tokens come before
      --kind='NAME = PATTERN'         several tokens as one
      --let='NAME = PATTERN'          a part of a pattern
      --declare=LINE        any line that a pattern file can have

Selecting and reporting:
  -v, --invert-match        the lines that do not match
  -c, --count               how many lines each file has selected
  -l, --files-with-matches  the files with a selected line
  -L, --files-without-match the files with none
  -m, --max-count=NUM       stop after NUM selected lines
  -o, --only-matching       each match on a line of its own
  -q, --quiet, --silent     print nothing, and stop at the first selected line
  -s, --no-messages         say nothing about a file that cannot be read
  -b, --byte-offset         the byte offset of each line
  -n, --line-number         the line number of each line
  -H, --with-filename       the file name of each line
  -h, --no-filename         no file name
      --label=NAME          the name of the standard input
  -T, --initial-tab         line the text up with a tab
  -Z, --null                a NUL after each file name
  -A, --after-context=NUM   NUM lines after each group
  -B, --before-context=NUM  NUM lines before each group
  -C, --context=NUM, -NUM   NUM lines either side
      --group-separator=SEP what separates the groups, -- unless given
      --no-group-separator  nothing separates them
      --color[=WHEN]        color the matches: always, never or auto
      --line-buffered       write each line as it is found

Choosing what is read:
  -a, --text                read a binary file as text
  -I                        treat a binary file as having no match
      --binary-files=TYPE   binary, text or without-match
  -U, --binary              read every byte as it is, a line's final \\r too
  -z, --null-data           a line ends at a NUL, and a line feed is a byte
      --decode              decode text in every encoding that trex scan reads
  -r, --recursive           read everything: hidden and ignored files too
  -R, --dereference-recursive   and follow symbolic links
      --hidden              read hidden files
      --no-ignore           read ignored files
      --include=GLOB        only files whose name GLOB matches
      --exclude=GLOB        no file whose name GLOB matches
      --exclude-from=FILE   the globs of --exclude from FILE
      --exclude-dir=GLOB    no directory whose name GLOB matches
  -d, --directories=ACTION  read, recurse or skip
  -D, --devices=ACTION      read or skip
      --route=ROUTE         read each file by ROUTE where it can be, else on the
                            cores: unread, sketch-whole, sketch-ahead,
                            device-first, device-ahead, streamed, whole, walk
                            or column

A directory walks, skipping hidden and ignored files. With no FILE, what is
piped or redirected in is read, and with neither the current folder walks.
The exit status is 0 if a line is selected, 1 if none is, 2 on an error.
";

/// How a pattern is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reading {
    Basic,
    Extended,
    Fixed,
    Perl,
}

/// What a binary file is taken to be.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Binary {
    /// Its matching is reported in one line.
    Reported,
    /// Text.
    Text,
    /// A file with no match.
    WithoutMatch,
}

/// What a directory named on the command line is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Directories {
    Walk,
    Read,
    Skip,
}

/// Which files are listed in place of their lines.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Listing {
    Neither,
    Matching,
    NotMatching,
}

/// The command line, read.
#[derive(Clone)]
struct Options {
    /// The command as its messages name it, `trex` or `trex grep`.
    command: &'static str,
    reading: Reading,
    tokens: bool,
    /// Whether a switch named the patterns' grammar (-G, -E, -F, -P, -t).
    grammar_named: bool,
    patterns: Vec<Vec<u8>>,
    /// The positions in `patterns` of the lines read from `-f` files.
    file_lines: Vec<usize>,
    pattern_given: bool,
    /// The first operand, where it was taken as the pattern for want of -e
    /// and -f.
    pattern_operand: Option<String>,
    fold: bool,
    invert: bool,
    word: bool,
    whole_line: bool,
    count: bool,
    listing: Listing,
    max_count: Option<u64>,
    only_matching: bool,
    quiet: bool,
    no_messages: bool,
    byte_offset: bool,
    line_number: bool,
    with_name: Option<bool>,
    label: String,
    initial_tab: bool,
    null_after_name: bool,
    after: Option<u64>,
    before: Option<u64>,
    context: Option<u64>,
    group_separator: Option<Vec<u8>>,
    binary: Binary,
    directories: Directories,
    everything: bool,
    follow: bool,
    hidden: bool,
    no_ignore: bool,
    globs: Vec<String>,
    color: bool,
    own_bytes: bool,
    decode: bool,
    /// A line ends at a NUL, and a line feed is a byte like any other.
    null_data: bool,
    line_buffered: bool,
    /// The route `--route` names, which each file takes where it can.
    route: Option<Route>,
    operands: Vec<String>,
    /// Whether `--color=auto` colors the report where this run was asked from.
    colors_by_default: bool,
    /// Whether a pattern file was read from the standard input.
    patterns_piped: bool,
    /// Each switch in the order given, with the option it names and as it was
    /// written.
    given: Vec<(Flag, String)>,
    /// The window `--lines` names in the one search: the part of each input
    /// searched, its lines and offsets numbered as in the whole input.
    window: Option<Select>,
    /// How many of the last lines of each input's report print, where `--last`
    /// says so in the one search.
    last: Option<usize>,
    /// The byte searches among the one search's patterns where they read in
    /// two grammars: `patterns` then holds the token patterns, and a line holds
    /// a match where either finds one.
    byte_patterns: Vec<Vec<u8>>,
    /// The names that `--lib`, `--shape` and the other switches of
    /// [`DECLARING`] declare for the TREX patterns.
    declared: trex::Declarations,
    /// The patterns of the one search as the texts that were typed, where no
    /// switch names their kind.
    typed: Option<Typed>,
    /// Whether the files in an archive, the text in a compressed file and the parts
    /// of a program are searched, as the one search does without `--no-open`.
    opens: bool,
}

/// The patterns of a run as the texts that were typed. The run searches for these
/// where the patterns find nothing.
#[derive(Clone)]
struct Typed {
    /// The run's patterns as regular expressions, each text in the place of the
    /// pattern that it was read as.
    patterns: Vec<Vec<u8>>,
    /// Whether the run searches for just these already.
    searched: bool,
    /// The mistakes in each text that is no pattern of either kind.
    refused: Vec<String>,
    /// What a message says of patterns that find nothing: "'mirror' is not here as
    /// a whole word".
    nothing: String,
}

impl Typed {
    /// The message before a search for the texts where the patterns find nothing.
    fn message(&self) -> String {
        searched_as_typed(&self.nothing, self.patterns.len())
    }

    /// The message after a report without a match, which no second search replaces,
    /// where the input has the texts. `invert` says that the report printed every
    /// line under `-v`.
    fn message_after(&self, invert: bool) -> String {
        let (here, their, them) = if self.patterns.len() == 1 {
            ("the text as typed is here", "its", "it")
        } else {
            ("their texts as typed are here", "their", "them")
        };
        if invert {
            format!("trex: {}, so every line is printed; {here}, and -F leaves out {their} lines", self.nothing)
        } else {
            format!("trex: {}; {here}, and -F searches for {them}", self.nothing)
        }
    }
}

/// The message before a search for a text as typed, `why` saying what its pattern
/// lacks. `texts` is how many texts it is about.
fn searched_as_typed(why: &str, texts: usize) -> String {
    let what = if texts == 1 { "the text as typed" } else { "their texts as typed" };
    format!("trex: {why}, so this searches for {what}; -F does so without this message")
}

impl Default for Options {
    fn default() -> Self {
        Options {
            command: Form::Grep.command(),
            reading: Reading::Basic,
            tokens: false,
            grammar_named: false,
            patterns: Vec::new(),
            file_lines: Vec::new(),
            pattern_given: false,
            pattern_operand: None,
            fold: false,
            invert: false,
            word: false,
            whole_line: false,
            count: false,
            listing: Listing::Neither,
            max_count: None,
            only_matching: false,
            quiet: false,
            no_messages: false,
            byte_offset: false,
            line_number: false,
            with_name: None,
            label: "(standard input)".to_string(),
            initial_tab: false,
            null_after_name: false,
            after: None,
            before: None,
            context: None,
            group_separator: Some(b"--".to_vec()),
            binary: Binary::Reported,
            directories: Directories::Walk,
            everything: false,
            follow: false,
            hidden: false,
            no_ignore: false,
            globs: Vec::new(),
            color: false,
            own_bytes: false,
            decode: false,
            null_data: false,
            line_buffered: false,
            route: None,
            operands: Vec::new(),
            colors_by_default: false,
            patterns_piped: false,
            given: Vec::new(),
            window: None,
            last: None,
            byte_patterns: Vec::new(),
            declared: trex::Declarations::new(),
            typed: None,
            opens: false,
        }
    }
}

impl Options {
    /// The first switch given that declares a name, as written.
    fn declaring(&self) -> Option<&str> {
        self.given.iter().find(|(flag, _written)| *flag == Flag::Declares).map(|(_flag, written)| written.as_str())
    }

    /// What is wrong where a switch declares a name and every pattern is a
    /// regular expression, which takes none.
    fn names_for_none(&self) -> Option<String> {
        let switch = self.declaring().filter(|_| !self.tokens)?;
        Some(format!("{switch} is for a TREX pattern, and every pattern here is read as a regular expression; for TREX patterns, give -t"))
    }

    /// This run with the texts of `typed` in place of its patterns. The search for
    /// the patterns has said which input cannot be read, so this one does not.
    fn for_texts(&self, typed: &Typed) -> Options {
        Options {
            patterns: typed.patterns.clone(),
            byte_patterns: Vec::new(),
            tokens: false,
            reading: Reading::Perl,
            typed: None,
            no_messages: true,
            ..self.clone()
        }
    }

    /// This run as a search that prints nothing and stops at the first line with a
    /// match, whatever its switches select.
    fn for_any_match(&self) -> Options {
        Options {
            quiet: true,
            invert: false,
            count: false,
            listing: Listing::Neither,
            max_count: None,
            color: false,
            typed: None,
            ..self.clone()
        }
    }

    /// Lines of trailing context.
    fn after(&self) -> u64 {
        self.after.or(self.context).unwrap_or(0)
    }

    /// Lines of leading context.
    fn before(&self) -> u64 {
        self.before.or(self.context).unwrap_or(0)
    }

    /// Whether any context was asked for: if so, a separator goes between the
    /// groups even at a context of 0.
    fn context_asked(&self) -> bool {
        self.after.is_some() || self.before.is_some() || self.context.is_some()
    }

    /// Whether the report has no lines at all.
    fn stops_at_first(&self) -> bool {
        self.quiet || self.listing != Listing::Neither
    }

    /// The byte at which a line ends: a NUL under `-z`, else a line feed.
    fn line_end(&self) -> u8 {
        if self.null_data { 0 } else { b'\n' }
    }

    /// The part of an input's `report` that prints: its last lines where
    /// `--last` says how many, and otherwise all of it.
    fn shown<'r>(&self, report: &'r [u8]) -> &'r [u8] {
        let end = self.line_end();
        match self.last {
            None => report,
            Some(0) => &[],
            Some(lines) => {
                let closed = usize::from(report.last() == Some(&end));
                match report[..report.len() - closed].iter().rev().enumerate().filter(|&(_, &b)| b == end).nth(lines - 1) {
                    Some((after, _)) => &report[report.len() - closed - after..],
                    None => report,
                }
            }
        }
    }
}

/// An option, as the two tables name it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flag {
    Basic,
    Extended,
    Fixed,
    Perl,
    Tokens,
    Regexp,
    File,
    IgnoreCase,
    NoIgnoreCase,
    Word,
    WholeLine,
    Invert,
    Count,
    FilesWith,
    FilesWithout,
    MaxCount,
    OnlyMatching,
    Quiet,
    NoMessages,
    ByteOffset,
    LineNumber,
    WithName,
    NoName,
    Label,
    InitialTab,
    Null,
    After,
    Before,
    Context,
    GroupSeparator,
    NoGroupSeparator,
    Color,
    LineBuffered,
    Text,
    NoBinaryMatches,
    BinaryFiles,
    OwnBytes,
    Decode,
    Recursive,
    Dereference,
    Hidden,
    NoIgnore,
    Include,
    Exclude,
    ExcludeFrom,
    ExcludeDir,
    Directories,
    Devices,
    UnixOffsets,
    NullData,
    Route,
    NoOpen,
    /// One of [`DECLARING`].
    Declares,
    Help,
    Version,
}

/// The switches that declare names for a TREX pattern, as every command that
/// reads one has them. Each is read only as its whole name, so the short forms
/// of grep's own options stay as they are in GNU grep.
const DECLARING: [&str; 6] = ["lib", "shape", "shape-after", "kind", "let", "declare"];

/// Whether an option takes a value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Takes {
    Nothing,
    Value,
    Maybe,
}

/// The long options.
const LONG: &[(&str, Flag, Takes)] = &[
    ("basic-regexp", Flag::Basic, Takes::Nothing),
    ("extended-regexp", Flag::Extended, Takes::Nothing),
    ("fixed-strings", Flag::Fixed, Takes::Nothing),
    ("perl-regexp", Flag::Perl, Takes::Nothing),
    ("tokens", Flag::Tokens, Takes::Nothing),
    ("regexp", Flag::Regexp, Takes::Value),
    ("file", Flag::File, Takes::Value),
    ("ignore-case", Flag::IgnoreCase, Takes::Nothing),
    ("no-ignore-case", Flag::NoIgnoreCase, Takes::Nothing),
    ("word-regexp", Flag::Word, Takes::Nothing),
    ("line-regexp", Flag::WholeLine, Takes::Nothing),
    ("invert-match", Flag::Invert, Takes::Nothing),
    ("count", Flag::Count, Takes::Nothing),
    ("files-with-matches", Flag::FilesWith, Takes::Nothing),
    ("files-without-match", Flag::FilesWithout, Takes::Nothing),
    ("max-count", Flag::MaxCount, Takes::Value),
    ("only-matching", Flag::OnlyMatching, Takes::Nothing),
    ("quiet", Flag::Quiet, Takes::Nothing),
    ("silent", Flag::Quiet, Takes::Nothing),
    ("no-messages", Flag::NoMessages, Takes::Nothing),
    ("byte-offset", Flag::ByteOffset, Takes::Nothing),
    ("line-number", Flag::LineNumber, Takes::Nothing),
    ("with-filename", Flag::WithName, Takes::Nothing),
    ("no-filename", Flag::NoName, Takes::Nothing),
    ("label", Flag::Label, Takes::Value),
    ("initial-tab", Flag::InitialTab, Takes::Nothing),
    ("null", Flag::Null, Takes::Nothing),
    ("after-context", Flag::After, Takes::Value),
    ("before-context", Flag::Before, Takes::Value),
    ("context", Flag::Context, Takes::Value),
    ("group-separator", Flag::GroupSeparator, Takes::Value),
    ("no-group-separator", Flag::NoGroupSeparator, Takes::Nothing),
    ("color", Flag::Color, Takes::Maybe),
    ("colour", Flag::Color, Takes::Maybe),
    ("line-buffered", Flag::LineBuffered, Takes::Nothing),
    ("text", Flag::Text, Takes::Nothing),
    ("binary-files", Flag::BinaryFiles, Takes::Value),
    ("binary", Flag::OwnBytes, Takes::Nothing),
    ("decode", Flag::Decode, Takes::Nothing),
    ("recursive", Flag::Recursive, Takes::Nothing),
    ("dereference-recursive", Flag::Dereference, Takes::Nothing),
    ("hidden", Flag::Hidden, Takes::Nothing),
    ("no-ignore", Flag::NoIgnore, Takes::Nothing),
    ("include", Flag::Include, Takes::Value),
    ("exclude", Flag::Exclude, Takes::Value),
    ("exclude-from", Flag::ExcludeFrom, Takes::Value),
    ("exclude-dir", Flag::ExcludeDir, Takes::Value),
    ("directories", Flag::Directories, Takes::Value),
    ("devices", Flag::Devices, Takes::Value),
    ("unix-byte-offsets", Flag::UnixOffsets, Takes::Nothing),
    ("null-data", Flag::NullData, Takes::Nothing),
    ("route", Flag::Route, Takes::Value),
    ("help", Flag::Help, Takes::Nothing),
    ("version", Flag::Version, Takes::Nothing),
];

/// The long options that the one search has and trex grep has not.
const LONG_OF_THE_ONE_SEARCH: &[(&str, Flag, Takes)] = &[("no-open", Flag::NoOpen, Takes::Nothing)];

/// The option `name` names, whole or by a prefix only one option has, in the
/// command line of `form`.
fn long_option(name: &str, form: Form) -> Result<(Flag, Takes), String> {
    let own: &[_] = if form == Form::Bare { LONG_OF_THE_ONE_SEARCH } else { &[] };
    let options = || LONG.iter().chain(own);
    if let Some(&(_, flag, takes)) = options().find(|(long, ..)| *long == name) {
        return Ok((flag, takes));
    }
    if DECLARING.contains(&name) {
        return Ok((Flag::Declares, Takes::Value));
    }
    let mut found = options().filter(|(long, ..)| long.starts_with(name));
    let Some(&(_, flag, takes)) = found.next() else {
        return Err(format!("unrecognized option '--{name}'\n{}", form.usage()));
    };
    if found.any(|&(_, other, _)| other != flag) {
        return Err(format!("option '--{name}' is ambiguous\n{}", form.usage()));
    }
    Ok((flag, takes))
}

/// The option the letter `c` names in the command line of `form`.
fn short_option(c: char, form: Form) -> Result<(Flag, Takes), String> {
    Ok(match c {
        'G' => (Flag::Basic, Takes::Nothing),
        'E' => (Flag::Extended, Takes::Nothing),
        'F' => (Flag::Fixed, Takes::Nothing),
        'P' => (Flag::Perl, Takes::Nothing),
        't' => (Flag::Tokens, Takes::Nothing),
        'e' => (Flag::Regexp, Takes::Value),
        'f' => (Flag::File, Takes::Value),
        'i' | 'y' => (Flag::IgnoreCase, Takes::Nothing),
        'w' => (Flag::Word, Takes::Nothing),
        'x' => (Flag::WholeLine, Takes::Nothing),
        'v' => (Flag::Invert, Takes::Nothing),
        'c' => (Flag::Count, Takes::Nothing),
        'l' => (Flag::FilesWith, Takes::Nothing),
        'L' => (Flag::FilesWithout, Takes::Nothing),
        'm' => (Flag::MaxCount, Takes::Value),
        'o' => (Flag::OnlyMatching, Takes::Nothing),
        'q' => (Flag::Quiet, Takes::Nothing),
        's' => (Flag::NoMessages, Takes::Nothing),
        'b' => (Flag::ByteOffset, Takes::Nothing),
        'n' => (Flag::LineNumber, Takes::Nothing),
        'H' => (Flag::WithName, Takes::Nothing),
        'h' => (Flag::NoName, Takes::Nothing),
        'T' => (Flag::InitialTab, Takes::Nothing),
        'Z' => (Flag::Null, Takes::Nothing),
        'A' => (Flag::After, Takes::Value),
        'B' => (Flag::Before, Takes::Value),
        'C' => (Flag::Context, Takes::Value),
        'a' => (Flag::Text, Takes::Nothing),
        'I' => (Flag::NoBinaryMatches, Takes::Nothing),
        'U' => (Flag::OwnBytes, Takes::Nothing),
        'r' => (Flag::Recursive, Takes::Nothing),
        'R' => (Flag::Dereference, Takes::Nothing),
        'd' => (Flag::Directories, Takes::Value),
        'D' => (Flag::Devices, Takes::Value),
        'u' => (Flag::UnixOffsets, Takes::Nothing),
        'z' => (Flag::NullData, Takes::Nothing),
        'V' => (Flag::Version, Takes::Nothing),
        other => return Err(format!("invalid option -- '{other}'\n{}", form.usage())),
    })
}

/// Whose command line is read: trex grep's, or the one search's, where `-h`
/// and `--help` are help, as in every trex command.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Grep,
    Bare,
}

impl Form {
    /// The command as its messages name it.
    fn command(self) -> &'static str {
        match self {
            Form::Grep => "trex grep",
            Form::Bare => "trex",
        }
    }

    /// The usage lines that follow a message about the command's switches.
    fn usage(self) -> &'static str {
        match self {
            Form::Grep => "Usage: trex grep [OPTION]... PATTERN [FILE]...\nTry 'trex grep --help' for more information.",
            Form::Bare => "Usage: trex [OPTION]... PATTERN [FILE]...\nTry 'trex --help' for more information.",
        }
    }
}

/// What reading the command line came to.
enum Parsed {
    /// A search to run.
    Run(Box<Options>),
    /// Text to print, and nothing to search.
    Said(String),
    /// The one search's help, which `-h` and `--help` ask for there.
    Help,
}

/// The value of an option the table says takes one.
fn value_of(value: Option<String>) -> String {
    value.expect("the option table says this option takes a value")
}

/// A count of lines.
fn number(value: &str, what: &str) -> Result<u64, String> {
    value.parse::<u64>().map_err(|e| format!("{value}: {what} ({e})"))
}

/// `bytes` as grep's patterns: one per line.
fn add_patterns(o: &mut Options, bytes: &[u8]) {
    o.pattern_given = true;
    o.patterns.extend(bytes.split(|&b| b == b'\n').map(<[u8]>::to_vec));
}

/// The contents of `path`, the standard input for `-`: as UTF-8 where they
/// begin with a byte order mark, which is left out, and else the bytes that
/// they are.
fn read_named(o: &mut Options, path: &str) -> Result<Vec<u8>, String> {
    let read = if path == "-" {
        o.patterns_piped = true;
        let mut held = Vec::new();
        io::stdin().lock().read_to_end(&mut held).map(|_count| held)
    } else {
        std::fs::read(path)
    };
    let bytes = read.map_err(|e| format!("{path}: {e}"))?;
    Ok(match trex::encoding::Encoding::declared(&bytes) {
        (_no_mark, 0) => bytes,
        (encoding, mark) => trex::encoding::decode_units(&bytes[mark..], encoding),
    })
}

/// Apply one option, answering what to print where it asks for that.
fn apply(o: &mut Options, flag: Flag, value: Option<String>) -> Result<Option<String>, String> {
    if matches!(flag, Flag::Basic | Flag::Extended | Flag::Fixed | Flag::Perl | Flag::Tokens) {
        o.grammar_named = true;
    }
    match flag {
        Flag::Basic => o.reading = Reading::Basic,
        Flag::Extended => o.reading = Reading::Extended,
        Flag::Fixed => o.reading = Reading::Fixed,
        Flag::Perl => o.reading = Reading::Perl,
        Flag::Tokens => o.tokens = true,
        Flag::Regexp => add_patterns(o, value_of(value).as_bytes()),
        Flag::File => {
            let bytes = read_named(o, &value_of(value))?;
            o.pattern_given = true;
            let body = bytes.strip_suffix(b"\n").map_or(bytes.as_slice(), |b| b);
            if !bytes.is_empty() {
                let first = o.patterns.len();
                add_patterns(o, body);
                o.file_lines.extend(first..o.patterns.len());
            }
        }
        Flag::IgnoreCase => o.fold = true,
        Flag::NoIgnoreCase => o.fold = false,
        Flag::Word => o.word = true,
        Flag::WholeLine => o.whole_line = true,
        Flag::Invert => o.invert = true,
        Flag::Count => o.count = true,
        Flag::FilesWith => o.listing = Listing::Matching,
        Flag::FilesWithout => o.listing = Listing::NotMatching,
        Flag::MaxCount => o.max_count = Some(number(&value_of(value), "invalid max count")?),
        Flag::OnlyMatching => o.only_matching = true,
        Flag::Quiet => o.quiet = true,
        Flag::NoMessages => o.no_messages = true,
        Flag::ByteOffset => o.byte_offset = true,
        Flag::LineNumber => o.line_number = true,
        Flag::WithName => o.with_name = Some(true),
        Flag::NoName => o.with_name = Some(false),
        Flag::Label => o.label = value_of(value),
        Flag::InitialTab => o.initial_tab = true,
        Flag::Null => o.null_after_name = true,
        Flag::After => o.after = Some(number(&value_of(value), "invalid context length argument")?),
        Flag::Before => o.before = Some(number(&value_of(value), "invalid context length argument")?),
        Flag::Context => o.context = Some(number(&value_of(value), "invalid context length argument")?),
        Flag::GroupSeparator => o.group_separator = Some(value_of(value).into_bytes()),
        Flag::NoGroupSeparator => o.group_separator = None,
        Flag::Color => o.color = color_wanted(value.as_deref(), o.colors_by_default)?,
        Flag::LineBuffered => o.line_buffered = true,
        Flag::Text => o.binary = Binary::Text,
        Flag::NoBinaryMatches => o.binary = Binary::WithoutMatch,
        Flag::BinaryFiles => {
            o.binary = match value_of(value).as_str() {
                "binary" => Binary::Reported,
                "text" => Binary::Text,
                "without-match" => Binary::WithoutMatch,
                other => return Err(format!("invalid argument '{other}' for '--binary-files'")),
            };
        }
        Flag::OwnBytes => o.own_bytes = true,
        Flag::Decode => o.decode = true,
        Flag::Recursive => o.everything = true,
        Flag::Dereference => {
            o.everything = true;
            o.follow = true;
        }
        Flag::Hidden => o.hidden = true,
        Flag::NoIgnore => o.no_ignore = true,
        Flag::NoOpen => o.opens = false,
        Flag::Include => o.globs.push(value_of(value)),
        Flag::Exclude => o.globs.push(format!("!{}", value_of(value))),
        Flag::ExcludeFrom => {
            let bytes = read_named(o, &value_of(value))?;
            let text = String::from_utf8_lossy(&bytes);
            o.globs.extend(text.lines().filter(|l| !l.is_empty()).map(|l| format!("!{l}")));
        }
        Flag::ExcludeDir => o.globs.push(format!("!{}/", value_of(value))),
        Flag::Directories => {
            o.directories = match value_of(value).as_str() {
                "read" => Directories::Read,
                "recurse" => {
                    o.everything = true;
                    Directories::Walk
                }
                "skip" => Directories::Skip,
                other => return Err(format!("invalid argument '{other}' for '--directories'")),
            };
        }
        Flag::Devices => {
            let action = value_of(value);
            if !matches!(action.as_str(), "read" | "skip") {
                return Err(format!("unknown devices method '{action}'"));
            }
        }
        Flag::UnixOffsets => {}
        Flag::NullData => o.null_data = true,
        Flag::Route => {
            let name = value_of(value);
            o.route = match Route::named(&name) {
                Some(route) => Some(route),
                None => {
                    let names: Vec<&str> = Route::ALL.iter().map(|route| route.name()).collect();
                    return Err(format!("invalid argument '{name}' for '--route': the routes are {}", names.join(", ")));
                }
            };
        }
        Flag::Declares => {
            let value = value_of(value);
            let (_flag, switch) = o.given.last().cloned().expect("a switch is put in `given` before it is applied");
            if switch == "--lib" {
                crate::cli_files::declare_file(&mut o.declared, &value)?;
            } else {
                crate::cli_files::declare_flag(&mut o.declared, &switch, Some(&value))?;
            }
        }
        Flag::Help => return Ok(Some(HELP.to_string())),
        Flag::Version => return Ok(Some(format!("trex grep {}\n", trex::version()))),
    }
    Ok(None)
}

/// Whether `--color` with `when` colors the report, `by_default` saying what
/// `auto` comes to.
fn color_wanted(when: Option<&str>, by_default: bool) -> Result<bool, String> {
    match when {
        Some("always" | "yes" | "force") => Ok(true),
        Some("never" | "no" | "none") => Ok(false),
        None | Some("auto" | "tty" | "if-tty") => Ok(by_default),
        Some(other) => Err(format!("invalid argument '{other}' for '--color'")),
    }
}

/// What a run reads about the place from which it was asked, which a resident is
/// told, since its own standard output and environment are not the asker's.
struct Place {
    /// Whether the standard output is a terminal.
    terminal: bool,
    /// Whether the terminal gets no colors by default, as [`without_colors`]
    /// reads `TERM` and `NO_COLOR`.
    dumb: bool,
    /// `GREP_COLORS`.
    grep_colors: Option<String>,
}

impl Place {
    /// Where this process was started.
    fn here() -> Place {
        let grep_colors = match std::env::var("GREP_COLORS") {
            Ok(setting) => Some(setting),
            Err(std::env::VarError::NotPresent) => None,
            Err(std::env::VarError::NotUnicode(setting)) => Some(setting.to_string_lossy().into_owned()),
        };
        let dumb = without_colors(std::env::var_os("TERM").as_deref(), std::env::var_os("NO_COLOR").as_deref());
        Place { terminal: io::stdout().is_terminal(), dumb, grep_colors }
    }
}

/// Whether a terminal gets no colors by default: `TERM` is `dumb`, or
/// `NO_COLOR` has a value.
fn without_colors(term: Option<&std::ffi::OsStr>, no_color: Option<&std::ffi::OsStr>) -> bool {
    term.is_some_and(|term| term == "dumb") || no_color.is_some_and(|value| !value.is_empty())
}

/// Read trex grep's command line, given at `place`.
fn parsed(args: &[String], place: &Place) -> Result<Parsed, String> {
    parsed_as(args, place, Form::Grep)
}

/// Read the command line of `form`, given at `place`, each switch kept in
/// [`Options::given`] as written. The one search's `-h`, alone or in a run of
/// letters, and its `--help` are help; its `--version` names trex.
fn parsed_as(args: &[String], place: &Place, form: Form) -> Result<Parsed, String> {
    let usage = form.usage();
    let mut o = Options {
        command: form.command(),
        colors_by_default: place.terminal && !place.dumb,
        opens: form == Form::Bare,
        ..Options::default()
    };
    let mut plain: Vec<String> = Vec::new();
    let mut operands_only = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if operands_only || arg == "-" || !arg.starts_with('-') {
            plain.push(arg.clone());
        } else if arg == "--" {
            operands_only = true;
        } else if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (long, None),
            };
            let (flag, takes) = long_option(name, form)?;
            if form == Form::Bare {
                match flag {
                    Flag::Help => return Ok(Parsed::Help),
                    Flag::Version => return Ok(Parsed::Said(format!("trex {}\n", trex::version()))),
                    _ => {}
                }
            }
            o.given.push((flag, format!("--{name}")));
            let value = match (takes, inline) {
                (Takes::Nothing, Some(_given)) => {
                    return Err(format!("option '--{name}' doesn't allow an argument\n{usage}"));
                }
                (Takes::Value, None) => {
                    let Some(next) = args.get(i) else {
                        return Err(format!("option '--{name}' requires an argument\n{usage}"));
                    };
                    i += 1;
                    Some(next.clone())
                }
                (_, inline) => inline,
            };
            if let Some(text) = apply(&mut o, flag, value)? {
                return Ok(Parsed::Said(text));
            }
        } else {
            let cluster: Vec<char> = arg[1..].chars().collect();
            let mut digits = String::new();
            let mut k = 0;
            while k < cluster.len() {
                let c = cluster[k];
                k += 1;
                if c.is_ascii_digit() {
                    digits.push(c);
                    o.context = Some(number(&digits, "invalid context length argument")?);
                    continue;
                }
                if form == Form::Bare && c == 'h' {
                    return Ok(Parsed::Help);
                }
                let (flag, takes) = short_option(c, form)?;
                if form == Form::Bare && flag == Flag::Version {
                    return Ok(Parsed::Said(format!("trex {}\n", trex::version())));
                }
                o.given.push((flag, format!("-{c}")));
                let value = if takes == Takes::Value {
                    if k < cluster.len() {
                        let rest: String = cluster[k..].iter().collect();
                        k = cluster.len();
                        Some(rest)
                    } else {
                        let Some(next) = args.get(i) else {
                            return Err(format!("option requires an argument -- '{c}'\n{usage}"));
                        };
                        i += 1;
                        Some(next.clone())
                    }
                } else {
                    None
                };
                if let Some(text) = apply(&mut o, flag, value)? {
                    return Ok(Parsed::Said(text));
                }
            }
            if !digits.is_empty() {
                o.given.push((Flag::Context, format!("-{digits}")));
            }
        }
    }
    // A pattern file written on Windows ends each line with a carriage return
    // before its line feed. Each line of a pattern file drops one final carriage
    // return, as an input line does, unless -U keeps every byte as it is; -U
    // may come after -f, so this waits for every option.
    if !o.own_bytes {
        for &at in &o.file_lines {
            if o.patterns[at].last() == Some(&b'\r') {
                o.patterns[at].pop();
            }
        }
    }
    let mut plain = plain.into_iter();
    if !o.pattern_given {
        let Some(pattern) = plain.next() else {
            return Err(usage.to_string());
        };
        add_patterns(&mut o, pattern.as_bytes());
        o.pattern_operand = Some(pattern.to_string());
    }
    o.operands = plain.collect();
    if o.reading == Reading::Perl && !o.tokens && o.patterns.len() > 1 {
        return Err("the -P option only supports a single pattern".to_string());
    }
    // trex grep reads a pattern as a regular expression where no switch names a
    // kind, and the one search reads it by its form.
    if (form == Form::Grep || o.grammar_named)
        && let Some(why) = o.names_for_none()
    {
        return Err(why);
    }
    Ok(Parsed::Run(Box::new(o)))
}

/// What an occurrence of the bytes every match contains has still to show.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holding {
    /// Nothing: the bytes are the whole pattern.
    Enough,
    /// That no word character touches it: the bytes are the whole pattern, kept
    /// to whole words.
    ClearOfWords,
    /// That the search finds a match in its line.
    Asked,
}

impl Holding {
    /// What an occurrence of plain bytes has to show, kept to whole words where
    /// `words` says.
    fn of_literal(words: bool) -> Holding {
        if words { Holding::ClearOfWords } else { Holding::Enough }
    }
}

/// What goes from one line that can hold a match to the next, so the lines
/// between cost a search for bytes.
enum Lead {
    /// Bytes every match contains, with what an occurrence of them has still to show.
    Bytes(Finder, Holding),
    /// The places a match can be, each for the search to ask about.
    Places(Scout),
}

impl Lead {
    /// The next place in `bytes` from `at` on that can show a match.
    fn next(&self, bytes: &[u8], at: usize) -> Option<usize> {
        match self {
            Lead::Bytes(needed, holding) => next_occurrence(bytes, at, needed, *holding),
            Lead::Places(scout) => scout.find(bytes, at),
        }
    }

    /// Whether a place found leaves the search to say if its line holds a match.
    fn asks(&self) -> bool {
        matches!(self, Lead::Places(_) | Lead::Bytes(_, Holding::Asked))
    }
}

/// A raw search's pattern as it was parsed, with what the search is against the
/// token cut and the words a kept file's word reading tests, each made from it
/// on the first ask.
struct AgainstTheCut {
    parsed: trex::bytepat::BytePat,
    split: trex::set_once::SetOnce<Option<trex::split::Split>>,
    words: trex::set_once::SetOnce<Option<WordClause>>,
}

/// What a command that reads each line alone says of a pattern with `what`, a
/// condition that depends on other lines; `whole` says how whole files are read.
pub(crate) fn on_other_lines(what: &str, whole: &str) -> String {
    format!("each line is read alone here, and {what} depends on other lines; to read whole files, {whole}")
}

/// What a command that reads each line alone says where it found none, and a
/// match can cover several lines; `whole` says how whole files are read.
pub(crate) fn on_no_line(whole: &str) -> String {
    format!("no line has a match; to find a match that covers several lines, {whole}")
}

/// What finds a line.
enum Searcher {
    /// No pattern at all, as `-f` over an empty file gives.
    Nothing,
    /// Plain bytes, kept to whole words where `words` says, which take no search
    /// at all: every match is where they occur, and no word table is built for
    /// a word no other character touches. `scout` is what the device looks for.
    /// `clause` is the word for a kept file's word reading to test, where it is
    /// kept to whole words and every character of it is a word character.
    Literal { needed: Finder, words: bool, scout: Option<Scout>, clause: Option<WordClause> },
    /// A raw search; `longest` says a match runs to its longest end, as grep's
    /// own two syntaxes and plain text read one. `opening` finds the places a
    /// match can open, where they are few enough to look at one by one, and
    /// `by_table` says an [`EndSearch`] can read a match's end from any of them.
    /// `word` says the search is kept to whole words, which the table asks about
    /// at each edge. `run` numbers the run, so a thread's searches are its own.
    /// `scout` finds the places a match can be. `cut` is the pattern from which
    /// `regex` was compiled, with what the search is against the token cut.
    Raw { regex: Arc<RawRegex>, longest: bool, opening: Option<Scout>, scout: Option<Scout>, by_table: bool, word: bool, run: u64, cut: Box<AgainstTheCut> },
    /// A token pattern, kept to whole words or a whole line, over lines cut into
    /// tokens under `shapes`, the names the run declares. `required` are the
    /// tokens a line must contain for a match there, which a kept file's token
    /// reading tests chunk by chunk.
    Tokens { pattern: Pattern, shapes: trex::ShapeSet, word: bool, whole_line: bool, required: RequiredTokens },
    /// A token search and a raw search, for patterns read in two grammars: a
    /// line holds a match where either finds one.
    Both(Box<Searcher>, Box<Searcher>),
}

impl Searcher {
    /// What `o` asks to find.
    fn of(o: &Options) -> Result<Searcher, String> {
        if o.patterns.is_empty() {
            return Ok(Searcher::Nothing);
        }
        if o.tokens {
            let tokens = Searcher::of_tokens(o)?;
            if o.byte_patterns.is_empty() {
                return Ok(tokens);
            }
            let bytes = Searcher::of_raw(o, &o.byte_patterns, Reading::Perl)?;
            return Ok(Searcher::Both(Box::new(tokens), Box::new(bytes)));
        }
        Searcher::of_raw(o, &o.patterns, o.reading)
    }

    /// A raw search for `patterns` read in `reading`, under the rest of `o`.
    fn of_raw(o: &Options, patterns: &[Vec<u8>], reading: Reading) -> Result<Searcher, String> {
        let mut groups = 0;
        let mut sources = Vec::with_capacity(patterns.len());
        for pattern in patterns {
            sources.push(match reading {
                Reading::Fixed => posix::literal(pattern),
                Reading::Perl => {
                    // Read alone first, so one whose brackets only close in the
                    // join is refused, and the place of a mistake is a place in it.
                    if let Err(why) = trex::bytepat::parse_raw(pattern) {
                        let written = String::from_utf8_lossy(pattern);
                        return Err(match trex::parser::parse_bytes(&written) {
                            Err(e) => crate::out::pattern_error(&written, &e),
                            Ok(_only_as_text) => why,
                        });
                    }
                    pattern.clone()
                }
                Reading::Basic | Reading::Extended => {
                    let syntax = if reading == Reading::Basic { Syntax::Basic } else { Syntax::Extended };
                    let translated = posix::translate(pattern, syntax, o.fold, groups)?;
                    groups += translated.groups;
                    translated.source
                }
            });
        }
        let joined = posix::any_of(&sources);
        if !o.fold && !o.whole_line {
            let plain = RawRegex::new(&joined)?;
            let bytes = plain.required_bytes();
            if plain.is_literal() && !bytes.is_empty() && !bytes.contains(&b'\n') && !bytes.contains(&o.line_end()) {
                let clause = if o.word { WordClause::of_literal(bytes) } else { None };
                return Ok(Searcher::Literal { needed: Finder::new(bytes), words: o.word, scout: Scout::of(&plain), clause });
            }
        }
        let held = if o.whole_line { posix::whole_line(&joined) } else { joined };
        let source = if o.fold { [b"(?i)".as_slice(), &held].concat() } else { held };
        let pattern = trex::bytepat::parse_raw(&source)?;
        let pattern = if o.word && !o.whole_line { posix::whole_word(pattern) } else { pattern };
        let regex = Arc::new(RawRegex::compile(&pattern));
        // A scout's classes and an end search read a line feed as a line's end,
        // and under -z a line feed is a byte inside the line, so a search there
        // takes no scout, tries each place and has the program read each end.
        let opening = if o.null_data { None } else { Scout::opening(&regex) };
        let longest = reading != Reading::Perl;
        let by_table = longest && !o.null_data && EndSearch::new(Arc::clone(&regex)).is_some();
        let scout = if o.null_data { None } else { Scout::of(&regex) };
        let run = RUNS.fetch_add(1, Ordering::Relaxed);
        let cut = Box::new(AgainstTheCut { parsed: pattern, split: trex::set_once::SetOnce::new(), words: trex::set_once::SetOnce::new() });
        Ok(Searcher::Raw { regex, longest, opening, scout, by_table, word: o.word && !o.whole_line, run, cut })
    }

    /// What the search is against the token cut, where it is a raw search of one
    /// of the shapes the split reads: a whole word under `-w` or between two `\b`,
    /// one of several, a run of them, and each of those under `-i`. Made on the
    /// first ask, which only a route the split reads makes.
    fn split(&self) -> Option<&trex::split::Split> {
        match self {
            Searcher::Raw { regex, cut, .. } => cut.split.get_or_build(|| trex::split::Split::of_search(&cut.parsed, regex)).as_ref(),
            Searcher::Nothing | Searcher::Literal { .. } | Searcher::Tokens { .. } | Searcher::Both(..) => None,
        }
    }

    /// What finds the places a match can be, where this search has one.
    fn scout(&self) -> Option<&Scout> {
        match self {
            Searcher::Literal { scout, .. } | Searcher::Raw { scout, .. } => scout.as_ref(),
            Searcher::Nothing | Searcher::Tokens { .. } | Searcher::Both(..) => None,
        }
    }

    fn of_tokens(o: &Options) -> Result<Searcher, String> {
        let shapes = o.declared.set();
        let mut texts = Vec::with_capacity(o.patterns.len());
        for pattern in &o.patterns {
            let text = std::str::from_utf8(pattern).map_err(|e| format!("a TREX pattern is UTF-8 text: {e}"))?;
            // Read alone first, as each regular expression of a raw search is.
            trex::parser::parse_with_shapes(text, shapes).map_err(|e| crate::out::pattern_error(text, &e))?;
            texts.push(text);
        }
        let mut source = match texts.as_slice() {
            [one] => (*one).to_string(),
            several => several.iter().map(|text| format!("({text})")).collect::<Vec<_>>().join("|"),
        };
        if o.fold {
            source = format!("(?orbit:case {source})");
        }
        let pattern = trex::parser::parse_with_shapes(&source, shapes).map_err(|e| crate::out::pattern_error(&source, &e))?;
        // Each line is read as text, so a pattern for another kind of file is
        // refused.
        if let Some(why) = crate::out::refusal_over_text(&pattern) {
            return Err(why);
        }
        // A kept file's token reading is cut without the declared names, so it
        // cannot say which lines have the tokens of the pattern.
        let required = if shapes.is_empty() { RequiredTokens::of(&pattern) } else { RequiredTokens::default() };
        Ok(Searcher::Tokens { pattern, shapes: shapes.clone(), word: o.word, whole_line: o.whole_line, required })
    }

    /// The TREX pattern of the search, where it has one.
    fn token_pattern(&self) -> Option<&Pattern> {
        match self {
            Searcher::Tokens { pattern, .. } => Some(pattern),
            Searcher::Both(tokens, _) => tokens.token_pattern(),
            Searcher::Nothing | Searcher::Literal { .. } | Searcher::Raw { .. } => None,
        }
    }

    /// Whether a match can cover several lines: a TREX pattern that does not
    /// bound it, or a regular expression whose every match has a line feed.
    fn can_cover_lines(&self) -> bool {
        match self {
            Searcher::Tokens { pattern, .. } => pattern.can_cover_lines(),
            Searcher::Raw { regex, .. } => regex.required_bytes().contains(&b'\n'),
            Searcher::Both(tokens, bytes) => tokens.can_cover_lines() || bytes.can_cover_lines(),
            Searcher::Nothing | Searcher::Literal { .. } => false,
        }
    }

    /// The note before a search under `o` whose TREX pattern is empty, or has a
    /// condition that depends on other lines; `whole` says how whole files are
    /// read. None under `-s`, and for the condition none under `-z`, where a
    /// line ends at a NUL.
    fn note_before(&self, o: &Options, whole: &str) -> Option<String> {
        if o.no_messages {
            return None;
        }
        let pattern = self.token_pattern()?;
        if let Some(note) = crate::out::note_on_empty(pattern) {
            return Some(format!("{}: {note}", o.command));
        }
        if o.null_data {
            return None;
        }
        let what = pattern.reads_other_lines()?;
        Some(format!("{}: {}", o.command, on_other_lines(what, whole)))
    }

    /// The note after a search under `o` that found no line, by its `tally`,
    /// where a match can cover several; `whole` says how whole files are read.
    /// None under `-s`, `-q` and `-z`, where the lines or files without a match
    /// were searched for, and after a note of [`Self::note_before`].
    fn note_after(&self, o: &Options, tally: &Tally, whole: &str) -> Option<String> {
        let unwanted = o.no_messages || o.quiet || o.null_data || o.invert || o.listing == Listing::NotMatching;
        let noted = self.token_pattern().is_some_and(|pattern| pattern.reads_other_lines().is_some());
        if unwanted || noted || tally.selected || tally.failed || !self.can_cover_lines() {
            return None;
        }
        Some(format!("{}: {}", o.command, on_no_line(whole)))
    }

    /// The tokens a line must contain for a match there, where this is a token
    /// search whose pattern requires any that a token reading can rule out.
    fn required_tokens(&self) -> Option<&RequiredTokens> {
        match self {
            Searcher::Tokens { required, .. } if !required.is_empty() => Some(required),
            Searcher::Tokens { .. } | Searcher::Nothing | Searcher::Literal { .. } | Searcher::Raw { .. } | Searcher::Both(..) => None,
        }
    }

    /// The literal texts a trigram sketch can place, where this is a token
    /// search: every clause, and in a clause any one of its texts.
    fn placed_texts(&self) -> Vec<Vec<&str>> {
        match self {
            Searcher::Tokens { pattern, .. } => trex::lattice::tokens::placed_texts(pattern),
            Searcher::Nothing | Searcher::Literal { .. } | Searcher::Raw { .. } | Searcher::Both(..) => Vec::new(),
        }
    }

    /// The words of which every match has one at some place, for a kept file's
    /// word reading to test, where this is a search under `-w` whose every match
    /// is a run of whole words: a literal of word characters, or a raw search the
    /// split reads with grep's own word test.
    fn word_clause(&self) -> Option<&WordClause> {
        match self {
            Searcher::Literal { clause, .. } => clause.as_ref(),
            Searcher::Raw { word: true, cut, .. } => cut.words.get_or_build(|| self.split().and_then(WordClause::of_split)).as_ref(),
            Searcher::Raw { .. } | Searcher::Nothing | Searcher::Tokens { .. } | Searcher::Both(..) => None,
        }
    }

    /// What goes from one line that can hold a match to the next. A [`Scout`] the
    /// line search can follow reads the least, since it never reads a whole line
    /// for a place that comes to nothing. Past that, the bytes every match contains
    /// where they run as long as a scout's prints, then a scout, then whatever
    /// bytes there are. Bytes that would run over a line's end are no use, since
    /// no match does.
    fn lead(&self) -> Option<Lead> {
        match self {
            Searcher::Literal { needed, words, .. } => Some(Lead::Bytes(needed.clone(), Holding::of_literal(*words))),
            Searcher::Raw { regex, scout, .. } => {
                let bytes = regex.required_bytes();
                let needed = (!bytes.is_empty() && !bytes.contains(&b'\n')).then(|| Lead::Bytes(Finder::new(bytes), Holding::Asked));
                let followed = scout.as_ref().is_some_and(|scout| scout.reach().is_some()) && !regex.takes_stray_bytes();
                match (needed, scout) {
                    (Some(needed), Some(_short_of_it)) if !followed && bytes.len() >= PRINT_WIDTH => Some(needed),
                    (needed, scout) => scout.clone().map(Lead::Places).or(needed),
                }
            }
            Searcher::Tokens { pattern, .. } => match required_text(pattern) {
                Some((text, false)) if !text.contains('\n') => Some(Lead::Bytes(Finder::new(text.as_bytes()), Holding::Asked)),
                Some((text, true)) if !text.contains('\n') => folded_lead(text),
                Some(_text_over_lines) => None,
                None => None,
            },
            Searcher::Nothing | Searcher::Both(..) => None,
        }
    }

    /// Runs of bytes, one of which every match contains, folded to ASCII lower
    /// case for a raw search, where the search knows such runs of three or more
    /// bytes inside one line, whose slots a file's sketch can say: one for a
    /// literal, one for each branch of an alternation.
    fn required_runs(&self) -> Option<Vec<&[u8]>> {
        let runs: Vec<&[u8]> = match self {
            Searcher::Literal { needed, .. } => vec![needed.needle()],
            Searcher::Raw { regex, .. } => regex.folded_runs().iter().map(Vec::as_slice).collect(),
            Searcher::Nothing | Searcher::Tokens { .. } | Searcher::Both(..) => return None,
        };
        (!runs.is_empty() && runs.iter().all(|run| run.len() >= 3 && !run.contains(&b'\n'))).then_some(runs)
    }

    /// Whether a [`LineSearch`] can say which lines hold a match.
    fn has_line_search(&self) -> bool {
        matches!(self, Searcher::Raw { regex, .. } if LineSearch::new(Arc::clone(regex)).is_some())
    }

    /// Whether `line` holds a match.
    fn finds(&self, line: &[u8]) -> bool {
        match self {
            Searcher::Nothing => false,
            Searcher::Literal { needed, words, .. } => next_occurrence(line, 0, needed, Holding::of_literal(*words)).is_some(),
            Searcher::Raw { regex, opening, by_table, word, run, .. } => {
                if *by_table {
                    return table_spans(regex, opening.as_ref(), *word, *run, line, |_start, _end| false);
                }
                first_match(regex, opening.as_ref(), line, 0, false).is_some()
            }
            Searcher::Tokens { pattern, shapes, word, whole_line, .. } => {
                holds_token_match(pattern, shapes, line, line, 0, &|line: &[u8], start, end| token_span_kept(line, start, end, *word, *whole_line))
            }
            Searcher::Both(tokens, bytes) => tokens.finds(line) || bytes.finds(line),
        }
    }

    /// Put in `spans` the matches of `line` that take a byte, in order, none
    /// overlapping.
    fn spans(&self, line: &[u8], spans: &mut Vec<(usize, usize)>) {
        spans.clear();
        match self {
            Searcher::Nothing => {}
            Searcher::Literal { needed, words, .. } => {
                let width = needed.needle().len();
                let mut at = 0;
                while let Some(hit) = next_occurrence(line, at, needed, Holding::of_literal(*words)) {
                    spans.push((hit, hit + width));
                    at = hit + width;
                }
            }
            Searcher::Raw { regex, opening, by_table: true, word, run, .. } => {
                table_spans(regex, opening.as_ref(), *word, *run, line, |start, end| {
                    spans.push((start, end));
                    true
                });
            }
            Searcher::Raw { regex, longest, opening, .. } => {
                let mut at = 0;
                while at < line.len() {
                    let Some(found) = first_match(regex, opening.as_ref(), line, at, *longest) else { break };
                    if found.start == line.len() {
                        break;
                    }
                    let end = if *longest { found.longest_end.max(found.end) } else { found.end };
                    if end == found.start {
                        at = found.start + 1;
                    } else {
                        spans.push((found.start, end));
                        at = end;
                    }
                }
            }
            Searcher::Tokens { .. } => {
                let mut reached = 0;
                for (start, end) in self.token_spans(line) {
                    if start >= reached && end > start {
                        spans.push((start, end));
                        reached = end;
                    }
                }
            }
            Searcher::Both(tokens, bytes) => {
                let mut theirs = Vec::new();
                tokens.spans(line, spans);
                bytes.spans(line, &mut theirs);
                spans.extend(theirs);
                spans.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
                let mut reached = 0;
                spans.retain(|&(start, end)| {
                    let kept = start >= reached && end > start;
                    if kept {
                        reached = end;
                    }
                    kept
                });
            }
        }
    }

    /// The token matches of `line`, sorted, the ones a whole-word or
    /// whole-line reading refuses left out.
    fn token_spans(&self, line: &[u8]) -> Vec<(usize, usize)> {
        let Searcher::Tokens { pattern, shapes, word, whole_line, .. } = self else {
            return Vec::new();
        };
        let mut spans = Vec::new();
        spans_of_tokens(pattern, shapes, line, 0, &mut spans);
        spans.retain(|&(start, end)| token_span_kept(line, start, end, *word, *whole_line));
        spans.sort_unstable();
        spans
    }
}

/// The first match of `regex` in `line` from `at` on, trying only the places
/// `opening` finds where it has one, its longest end read where `longest`
/// asks for it.
fn first_match(regex: &RawRegex, opening: Option<&Scout>, line: &[u8], at: usize, longest: bool) -> Option<RawMatch> {
    let Some(opening) = opening else {
        return regex.find_starting_reading(line, at, line.len(), longest);
    };
    let mut from = at;
    loop {
        let place = opening.find(line, from)?;
        if let Some(found) = regex.find_starting_reading(line, place, place, longest) {
            return Some(found);
        }
        from = place + 1;
    }
}

/// Hand `each` the matches of `line` that run to their longest ends, in order, none
/// overlapping, each read by this thread's [`EndSearch`] from the places `opening`
/// finds, or from every byte with none, until `each` answers false. Answers
/// whether a match was found. Starting from every byte can read a line many times
/// over, so past [`TABLE_READS`] a line's bytes the program takes the rest of the
/// line, reading it once.
fn table_spans(regex: &Arc<RawRegex>, opening: Option<&Scout>, word: bool, run: u64, line: &[u8], mut each: impl FnMut(usize, usize) -> bool) -> bool {
    END_SEARCH.with_borrow_mut(|held| {
        if !held.as_ref().is_some_and(|(its_run, _search)| *its_run == run) {
            *held = Some((run, EndSearch::new(Arc::clone(regex)).expect("the search saw it has one")));
        }
        let (_its_run, search) = held.as_mut().expect("set just above");
        let mut budget = line.len().saturating_mul(TABLE_READS).saturating_add(1024);
        let mut found = false;
        let mut at = 0;
        while at < line.len() {
            let place = match opening {
                Some(opening) => match opening.find(line, at) {
                    Some(place) => place,
                    None => return found,
                },
                None => at,
            };
            let end = if word && posix::word_character_before(line, place) {
                None
            } else if word {
                search.longest_end(line, place, &mut budget, |end| !posix::word_character_at(line, end))
            } else {
                search.longest_end(line, place, &mut budget, |_end| true)
            };
            if budget == 0 {
                break;
            }
            match end {
                Some(end) => {
                    found = true;
                    if !each(place, end) {
                        return true;
                    }
                    at = end;
                }
                None => at = place + 1,
            }
        }
        while at < line.len() {
            let Some(match_found) = first_match(regex, opening, line, at, true) else { break };
            let end = match_found.longest_end.max(match_found.end);
            if end == match_found.start {
                at = match_found.start + 1;
                continue;
            }
            found = true;
            if !each(match_found.start, end) {
                return true;
            }
            at = end;
        }
        found
    })
}

/// The matches of `pattern` in `text`, which is cut into tokens under `shapes`,
/// the names the run declares.
fn token_matches(pattern: &Pattern, shapes: &trex::ShapeSet, text: &[u8]) -> Vec<trex::Span> {
    if shapes.is_empty() { trex::scan(pattern, text) } else { trex::scan_with_shapes(pattern, text, shapes) }
}

/// Add the token matches of `text`, which starts at `base` of its line, and
/// the matches inside each of its quoted strings.
fn spans_of_tokens(pattern: &Pattern, shapes: &trex::ShapeSet, text: &[u8], base: usize, spans: &mut Vec<(usize, usize)>) {
    // A line's scans are the search's own work, which names its route once
    // for the file, so under TREX_TRACE they print none of their own.
    let _quiet = trex::trace::Quiet::start();
    each_token_text(text, base, &mut |text, base| {
        spans.extend(token_matches(pattern, shapes, text).iter().map(|span| (base + span.start as usize, base + span.end as usize)));
    });
}

/// `line`, a line's bytes without its line feed, without the carriage return
/// that ends it, as GNU grep reads a text file on Windows.
pub(crate) fn text_of_line(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

/// Hand `each` every text a token pattern is compared with in `text`, which
/// starts at `base` of its line, and where that text starts: `text` itself, then
/// the inside of each of its quoted strings, to every depth, which lexes for
/// itself.
pub(crate) fn each_token_text(text: &[u8], base: usize, each: &mut impl FnMut(&[u8], usize)) {
    each(text, base);
    if !holds_quote(text) {
        return;
    }
    trex::lexer::lex_nested(text, base, &mut |lexed, at, token| {
        if let Some(inside) = trex::lexer::quoted_inside(token) {
            each(&lexed[inside.clone()], at + inside.start);
        }
    });
}

/// Whether `text` holds a quote, `"` or `'`, which every quoted string opens
/// with: a text with neither holds no quoted string's inside to read.
fn holds_quote(text: &[u8]) -> bool {
    trex::byte_simd::contains(text, b"\"") || trex::byte_simd::contains(text, b"'")
}

/// Whether `text`, which starts at `base` of `line`, holds a token match that
/// `kept` keeps, given the line and the match's bounds in it: one of its own
/// first, then one inside each of its quoted strings in turn, each inside lexed
/// as an input of its own to every depth. These are the matches
/// [`spans_of_tokens`] gives, and the reading ends at the first one kept.
fn holds_token_match(pattern: &Pattern, shapes: &trex::ShapeSet, line: &[u8], text: &[u8], base: usize, kept: &impl Fn(&[u8], usize, usize) -> bool) -> bool {
    // A line's scans are the search's own work, which names its route once
    // for the file, so under TREX_TRACE they print none of their own.
    let _quiet = trex::trace::Quiet::start();
    if token_matches(pattern, shapes, text).iter().any(|span| kept(line, base + span.start as usize, base + span.end as usize)) {
        return true;
    }
    holds_quote(text)
        && trex::lexer::lex(text).iter().any(|token| {
            trex::lexer::quoted_inside(token).is_some_and(|inside| holds_token_match(pattern, shapes, line, &text[inside.clone()], base + inside.start, kept))
        })
}

/// Whether a token match from `start` to `end` of `line` is one the search keeps:
/// any match, a match no word character touches under `word`, or the whole line
/// under `whole_line`.
fn token_span_kept(line: &[u8], start: usize, end: usize, word: bool, whole_line: bool) -> bool {
    if whole_line { start == 0 && end == line.len() } else { !word || posix::word_edges(line, start, end) }
}

/// The longest text every match of the token pattern `pattern` contains, where
/// there is one, and whether it contains it with its case folded: a literal that no
/// match can pass by, as a part of a sequence, of a repetition of one or more, of
/// a binding, a bracket group, a field or an assertion that it occurs, compared as
/// bytes or under the case orbit at its ASCII or simple width. A literal under any
/// other orbit, a part a match may leave out and a branch of an alternation give
/// none. A line without the text holds no match, nor do its quoted strings'
/// insides, which are parts of it.
pub(crate) fn required_text(pattern: &Pattern) -> Option<(&str, bool)> {
    match pattern {
        Pattern::Atom(Atom::Literal(text, OrbitGroup::Identity) | Atom::Text(text, OrbitGroup::Identity)) if !text.is_empty() => {
            Some((text.as_str(), false))
        }
        Pattern::Atom(
            Atom::Literal(text, OrbitGroup::Case(CaseFold::Ascii | CaseFold::Simple))
            | Atom::Text(text, OrbitGroup::Case(CaseFold::Ascii | CaseFold::Simple)),
        ) if !text.is_empty() => Some((text.as_str(), true)),
        Pattern::Assert(inner, false, look) if !look.satisfied_by_absence() => required_text(inner),
        Pattern::Plus(inner, _) | Pattern::Bind(_, _, inner) | Pattern::Balanced(_, inner) | Pattern::Field(_, inner) | Pattern::Atomic(inner) => {
            required_text(inner)
        }
        Pattern::Concat(parts) => parts.iter().filter_map(required_text).max_by_key(|(text, _folded)| text.len()),
        Pattern::Atom(_)
        | Pattern::Assert(..)
        | Pattern::Alt(..)
        | Pattern::Guard(..)
        | Pattern::Within(..)
        | Pattern::Star(..)
        | Pattern::Opt(..)
        | Pattern::Repeat(..)
        | Pattern::Empty
        | Pattern::Anchor(_)
        | Pattern::Raw(_)
        | Pattern::ByteSpan(_) => None,
    }
}

/// A lead over the places `text` can occur with its case folded: those a raw
/// search of it under `(?i)` finds, which folds by Unicode simple case folding as
/// the case orbit at its simple width does, and so finds every place the orbit at
/// its ASCII width finds too. `None` where that search has no scout.
fn folded_lead(text: &str) -> Option<Lead> {
    let source = [b"(?i)".as_slice(), &posix::literal(text.as_bytes())].concat();
    let pattern = match trex::bytepat::parse_raw(&source) {
        Ok(pattern) => pattern,
        Err(why) => {
            trex::trace::event(format_args!("grep: a token search's folded text made no raw search: {why}"));
            return None;
        }
    };
    Scout::of(&RawRegex::compile(&pattern)).map(Lead::Places)
}

/// The colors of a report, each an SGR sequence, as `GREP_COLORS` names them.
#[derive(Clone)]
struct Colors {
    selected_match: String,
    context_match: String,
    selected_line: String,
    context_line: String,
    file: String,
    line: String,
    byte: String,
    separator: String,
    reverse: bool,
    erase: bool,
}

impl Colors {
    /// Grep's colors, with what `setting`, a `GREP_COLORS`, sets over them. An
    /// item that is not an SGR sequence ends the reading, as it does for grep.
    fn of(setting: Option<&str>) -> Colors {
        let mut colors = Colors {
            selected_match: "01;31".to_string(),
            context_match: "01;31".to_string(),
            selected_line: String::new(),
            context_line: String::new(),
            file: "35".to_string(),
            line: "32".to_string(),
            byte: "32".to_string(),
            separator: "36".to_string(),
            reverse: false,
            erase: true,
        };
        let Some(setting) = setting else {
            return colors;
        };
        for item in setting.split(':') {
            let (name, value) = match item.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (item, None),
            };
            if value.is_some_and(|v| !v.bytes().all(|b| b.is_ascii_digit() || b == b';')) {
                break;
            }
            match (name, value) {
                ("mt", Some(v)) => {
                    colors.selected_match = v.to_string();
                    colors.context_match = v.to_string();
                }
                ("ms", Some(v)) => colors.selected_match = v.to_string(),
                ("mc", Some(v)) => colors.context_match = v.to_string(),
                ("sl", Some(v)) => colors.selected_line = v.to_string(),
                ("cx", Some(v)) => colors.context_line = v.to_string(),
                ("fn", Some(v)) => colors.file = v.to_string(),
                ("ln", Some(v)) => colors.line = v.to_string(),
                ("bn", Some(v)) => colors.byte = v.to_string(),
                ("se", Some(v)) => colors.separator = v.to_string(),
                ("rv", None) => colors.reverse = true,
                ("ne", None) => colors.erase = false,
                _ => {}
            }
        }
        colors
    }
}

/// What every input's report shares.
struct Run<'o> {
    opts: &'o Options,
    search: &'o Searcher,
    /// Whether the run opens containers, as [`Run::opens_file`] says which.
    opens: bool,
    /// What [`Searcher::lead`] answers, made ready once for every input.
    lead: Option<Lead>,
    /// What [`Searcher::has_line_search`] answers, where lines end at a line
    /// feed: a [`LineSearch`] reads a line feed as the end of every line, so a
    /// run under `-z` has none.
    line_search: bool,
    colors: Option<Colors>,
    show_name: bool,
    flush_each: bool,
    /// Whether the pool is running already, as a resident's is.
    warm: bool,
    /// How many bytes the run has read, which says whether a resident is worth
    /// leaving behind it.
    read: AtomicU64,
    /// Whether the run leaves a resident behind it once it has read enough.
    leaves_a_resident: bool,
    /// The start of that resident, on a thread of its own from the read that made
    /// the run worth one, so the start goes on beside the search.
    starting: trex::set_once::SetOnce<std::thread::JoinHandle<io::Result<()>>>,
    /// The sketches the resident keeps, as the run reads them.
    sketches: Arc<SketchView>,
}

impl Run<'_> {
    /// Count `bytes` more read. The read that takes the run past the size that
    /// makes a later run worth a resident starts one on a thread of its own.
    fn read_more(&self, bytes: u64) {
        let before = self.read.fetch_add(bytes, Ordering::Relaxed);
        let enough = ACROSS_CORES as u64;
        if self.leaves_a_resident && before < enough && before + bytes >= enough {
            // One read takes the count past the size, so one start is set here.
            let start = std::thread::spawn(|| match trex::resident::alive() {
                Some(_running) => Ok(()),
                None => trex::resident::start(),
            });
            self.starting.set(start).expect("only the read that takes the count past the size starts a resident");
        }
    }

    /// Whether the run opens the file at `path`, which begins with `head`, its first
    /// 512 bytes or all of a shorter one: an archive or a compressed file, and any
    /// other container that was given by name. In a folder a program or a database is
    /// one binary file.
    fn opens_file(&self, path: &Path, head: &[u8]) -> bool {
        let head = &head[..head.len().min(512)];
        self.opens && (trex::archive::may_be_archive(head) || (trex::archive::may_be_container(head) && self.is_given(path)))
    }

    /// Whether the file at `path` was given by name, and not only found in a folder.
    fn is_given(&self, path: &Path) -> bool {
        self.opts.operands.iter().any(|operand| Path::new(operand) == path)
    }

    /// The inputs inside the file at `path`, which this run opens and its report calls
    /// `name`, and the errors met.
    fn opened(&self, path: &Path, name: &[u8]) -> (Vec<Source>, Vec<String>) {
        let contents = trex::files::Contents::for_search(self.opts.binary == Binary::Text);
        let options = WalkOptions { archives_only: !self.is_given(path), contents, ..WalkOptions::default() };
        let (inputs, errors) = trex::files::open_file(path, &options);
        // Each error begins with the path of the file.
        let (path, name) = (path.to_string_lossy(), String::from_utf8_lossy(name));
        let as_named = |why: String| match why.strip_prefix(&*path) {
            Some(rest) => format!("{name}{rest}"),
            None => why,
        };
        (inputs, errors.into_iter().map(as_named).collect())
    }

    /// Whether the lines holding a match can be found across a buffer, without
    /// reading each line alone.
    fn finds_lines(&self) -> bool {
        self.lead.is_some() || self.line_search
    }

    /// The size from which a buffer's lines are found across the cores: starting
    /// the pool costs what it costs, and a search for bytes earns that back over
    /// many more of them than a table read a byte does. A pool that is running
    /// costs a dispatch.
    fn across_cores_from(&self) -> usize {
        if self.warm {
            WARM_ACROSS_CORES
        } else if self.lead.is_some() {
            ACROSS_CORES
        } else {
            STATES_ACROSS_CORES
        }
    }

    /// The text of `line`, a line's bytes without its line feed, as the search
    /// reads it, [`text_of_line`]. `-U` keeps every byte, and so does `-z`, whose
    /// lines end at a NUL, not at a carriage return and a line feed.
    fn text_of<'b>(&self, line: &'b [u8]) -> &'b [u8] {
        if self.opts.own_bytes || self.opts.null_data { line } else { text_of_line(line) }
    }

    /// Hand `work` this thread's line search, where the run has one.
    fn with_search<R>(&self, work: impl FnOnce(Option<&mut LineSearch>) -> R) -> R {
        match self.search {
            Searcher::Raw { regex, run, .. } if self.line_search => LINE_SEARCHES.with_borrow_mut(|held| {
                let at = match held.iter().position(|(its_run, _search)| its_run == run) {
                    Some(at) => at,
                    None => {
                        let made = if self.opts.own_bytes { LineSearch::new(Arc::clone(regex)) } else { LineSearch::text(Arc::clone(regex)) };
                        if held.len() == 2 {
                            held.remove(0);
                        }
                        held.push((*run, made.expect("the run saw it has one")));
                        held.len() - 1
                    }
                };
                work(Some(&mut held[at].1))
            }),
            _no_line_search => work(None),
        }
    }

    /// This run with every file searched as it is.
    fn opening_none(&self) -> Run<'_> {
        Run { flush_each: self.flush_each, ..self.beside(self.opts, self.search) }
    }

    /// The run of `search` under `opts`, which reads the same input beside this
    /// one and prints as this one does.
    fn beside<'t>(&self, opts: &'t Options, search: &'t Searcher) -> Run<'t> {
        Run {
            opts,
            search,
            opens: false,
            lead: search.lead(),
            line_search: search.has_line_search() && !opts.null_data,
            colors: self.colors.clone(),
            show_name: self.show_name,
            flush_each: false,
            warm: self.warm,
            read: AtomicU64::new(0),
            leaves_a_resident: false,
            starting: trex::set_once::SetOnce::new(),
            sketches: Arc::default(),
        }
    }
}

/// Stop for good on a write that failed: quietly where the reader closed the
/// pipe, as `trex ... | head` does. Answering for a resident it ends the ask.
fn write_failed(e: &io::Error) -> ! {
    if ANSWERING.get() {
        std::panic::resume_unwind(Box::new(AskerGone));
    }
    if e.kind() == io::ErrorKind::BrokenPipe {
        std::process::exit(0);
    }
    eprintln!("trex: write error: {e}");
    std::process::exit(2);
}

/// Where `needed` next occurs in `bytes` from `at` on, one kept to whole words
/// passing over an occurrence a word character touches.
fn next_occurrence(bytes: &[u8], at: usize, needed: &Finder, holding: Holding) -> Option<usize> {
    let width = needed.needle().len();
    let mut from = at;
    loop {
        let hit = from + needed.find(&bytes[from..])?;
        if holding != Holding::ClearOfWords || posix::clear_of_words(bytes, hit, hit + width) {
            return Some(hit);
        }
        from = hit + 1;
    }
}

/// Whether `text`, a line containing the bytes every match contains, holds a
/// match.
fn holds_match(run: &Run<'_>, search: &mut Option<&mut LineSearch>, text: &[u8]) -> bool {
    let text = run.text_of(text);
    match search {
        Some(search) if !text.is_empty() && !(search.reads_stray_bytes() && std::str::from_utf8(text).is_err()) => {
            search.next_line(text, 0).is_some()
        }
        _no_line_search => run.search.finds(text),
    }
}

/// Where the device found a match of a piece of an input can be: the input's map,
/// and where the piece starts in the input, so each core can walk the places of
/// its own piece.
#[derive(Clone, Copy)]
struct Placed<'p> {
    places: &'p PlaceMap,
    base: usize,
    /// Each line holding a place is read whole, as for a sketch's places.
    whole_lines: bool,
}

impl Placed<'_> {
    /// The first place at or after `from` in a piece of `len` bytes, counted from
    /// the piece's start. A place in the map past the piece's end is the next
    /// piece's, so this piece has none left.
    fn next(self, from: usize, len: usize) -> Option<usize> {
        let end = self.base + len;
        self.places.next(self.base + from, end).filter(|&place| place < end).map(|place| place - self.base)
    }
}

/// The bounds of the first line of `bytes` from `at`, a line's start, on that
/// holds a match, its line feed left out. A line search that cannot be sure of a
/// line leaves it to the search itself. `places` is where the device found a
/// match can be, which goes in place of any search for them here.
fn next_line_holding(run: &Run<'_>, search: &mut Option<&mut LineSearch>, places: Option<Placed<'_>>, bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let mut from = at;
    loop {
        let found = match places {
            Some(places) => next_line_placed(run, search, places, bytes, from),
            None => next_line_found(run, search, bytes, from),
        };
        let (start, end) = found?;
        if search.as_deref().is_none_or(LineSearch::is_exact) || run.search.finds(run.text_of(&bytes[start..end])) {
            return Some((start, end));
        }
        from = end + 1;
    }
}

/// [`next_line_found`] going by the places in `places`.
fn next_line_placed(run: &Run<'_>, search: &mut Option<&mut LineSearch>, places: Placed<'_>, bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let len = bytes.len();
    if !places.whole_lines
        && let (Some(search), Some(reach)) = (search.as_deref_mut(), run.search.scout().and_then(Scout::reach))
        && !search.reads_stray_bytes()
    {
        return search.next_line_led(bytes, at, |from| places.next(from, len), reach);
    }
    let eol = run.opts.line_end();
    let mut from = at;
    while from < len {
        let hit = places.next(from, len)?;
        let start = trex::byte_simd::nth_byte_back(&bytes[from..hit], eol, 1).map_or(from, |k| from + k + 1);
        let end = trex::byte_simd::find(&bytes[hit..], &[eol]).map_or(len, |k| hit + k);
        if holds_match(run, search, &bytes[start..end]) {
            return Some((start, end));
        }
        from = end + 1;
    }
    None
}

/// The first line of `bytes` from `at`, a line's start, on, in which the search can
/// see a match. A [`Lead`] goes from one line that can match to the next, so the
/// lines between cost what its search costs; with no lead the line search goes
/// through all of them once. A scout that says how far before a place a match
/// starts leaves the line search reading only around its places. One that cannot
/// asks about the whole of each line that contains its places, and the line
/// search takes a [`STRETCH`] from it where those places have come
/// [`CLOSE_PLACES`] lines running, as a table read a byte then costs less.
fn next_line_found(run: &Run<'_>, search: &mut Option<&mut LineSearch>, bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let Some(lead) = &run.lead else {
        return search.as_deref_mut().and_then(|search| search.next_line(bytes, at));
    };
    if let (Lead::Places(scout), Some(search)) = (lead, search.as_deref_mut())
        && !search.reads_stray_bytes()
        && let Some(reach) = scout.reach()
    {
        return search.next_line_led(bytes, at, |from| scout.find(bytes, from), reach);
    }
    let mut from = at;
    let mut close = 0;
    while from < bytes.len() {
        let hit = lead.next(bytes, from)?;
        close = if hit - from < CLOSE_PLACE { close + 1 } else { 0 };
        if close == CLOSE_PLACES
            && matches!(lead, Lead::Places(_))
            && let Some(search) = search.as_deref_mut().filter(|search| !search.reads_stray_bytes())
        {
            let wanted = (from + STRETCH).min(bytes.len());
            let stop = trex::byte_simd::find(&bytes[wanted..], b"\n").map_or(bytes.len(), |k| wanted + k + 1);
            if let Some(line) = search.next_line(&bytes[..stop], from) {
                return Some(line);
            }
            from = stop;
            close = 0;
            continue;
        }
        let eol = run.opts.line_end();
        let start = trex::byte_simd::nth_byte_back(&bytes[from..hit], eol, 1).map_or(from, |k| from + k + 1);
        let end = trex::byte_simd::find(&bytes[hit..], &[eol]).map_or(bytes.len(), |k| hit + k);
        if !lead.asks() || holds_match(run, search, &bytes[start..end]) {
            return Some((start, end));
        }
        from = end + 1;
    }
    None
}

/// Whether the lines of `bytes` have to be read one at a time: where the run has
/// no lead and no line search, and where a line search is all it has but the
/// pattern can take a stray byte and the bytes are not all valid text, since a
/// line search answers for valid text and bytes that make no character go to the
/// search itself.
fn reads_each_line_alone(run: &Run<'_>, search: Option<&LineSearch>, bytes: &[u8]) -> bool {
    run.lead.is_none()
        && match search {
            Some(search) => search.reads_stray_bytes() && std::str::from_utf8(bytes).is_err(),
            None => !run.line_search,
        }
}

/// Where the first NUL of `bytes` is, a buffer of `across` bytes or more searched
/// across the cores.
fn first_nul(bytes: &[u8], across: usize) -> Option<usize> {
    if bytes.len() < across {
        return trex::byte_simd::find(bytes, &[0]);
    }
    let mut pieces: Vec<(usize, Option<usize>)> = (0..bytes.len()).step_by(PIECE).map(|from| (from, None)).collect();
    crate::cli_files::across_cores(&mut pieces, NUL_PIECE_NS, |_piece, (from, found)| {
        let to = (*from + PIECE).min(bytes.len());
        *found = trex::byte_simd::find(&bytes[*from..to], &[0]).map(|k| *from + k);
    });
    pieces.into_iter().find_map(|(_from, found)| found)
}

/// A stretch of a buffer that starts and ends at a line's edge, and the lines in
/// it that hold a match, as bounds within it.
struct Piece {
    from: usize,
    to: usize,
    lines: Vec<(usize, usize)>,
}

/// `bytes` cut into pieces of about `size` bytes at the line ends after each,
/// a line ending at `eol`.
fn pieces_of(bytes: &[u8], size: usize, eol: u8) -> Vec<Piece> {
    let mut pieces = Vec::with_capacity(bytes.len() / size + 1);
    let mut from = 0;
    while from < bytes.len() {
        let wanted = (from + size).min(bytes.len());
        let to = trex::byte_simd::find(&bytes[wanted..], &[eol]).map_or(bytes.len(), |k| wanted + k + 1);
        pieces.push(Piece { from, to, lines: Vec::new() });
        from = to;
    }
    pieces
}

/// The bounds of the lines of `piece` that hold a match, going by the places the
/// device found in it where `places` gives them.
fn lines_holding(run: &Run<'_>, mut search: Option<&mut LineSearch>, piece: &[u8], places: Option<Placed<'_>>) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let mut at = 0;
    if places.is_none() && reads_each_line_alone(run, search.as_deref(), piece) {
        let eol = run.opts.line_end();
        while at < piece.len() {
            let end = trex::byte_simd::find(&piece[at..], &[eol]).map_or(piece.len(), |k| at + k);
            if run.search.finds(run.text_of(&piece[at..end])) {
                lines.push((at, end));
            }
            at = end + 1;
        }
        return lines;
    }
    while let Some((start, end)) = next_line_holding(run, &mut search, places, piece, at) {
        lines.push((start, end));
        at = end + 1;
    }
    lines
}

/// How many lines of `bytes`, each ending at `eol`, hold a place of `lead`: from
/// a place the count goes on at the start of the next line.
fn lines_led(lead: &Lead, bytes: &[u8], eol: u8) -> u64 {
    let mut found = 0;
    let mut from = 0;
    while from < bytes.len() {
        let Some(hit) = lead.next(bytes, from) else {
            break;
        };
        found += 1;
        from = trex::byte_simd::find(&bytes[hit..], &[eol]).map_or(bytes.len(), |k| hit + k + 1);
    }
    found
}

/// A line kept in case a selected line follows it.
struct Held {
    number: u64,
    offset: u64,
    text: Vec<u8>,
}

/// The report of one input.
struct Report<'r, W: Write> {
    run: &'r Run<'r>,
    name: &'r [u8],
    /// Whether the name goes before each line.
    show_name: bool,
    /// The input is a part of a program or of another binary file that was given by
    /// name. A line of it prints with each control character and each byte of no
    /// character as its escape.
    escapes: bool,
    out: &'r mut W,
    /// The number of the line last read, where the report numbers its lines:
    /// the lines passed over between two groups are counted only then.
    number: u64,
    /// Where the next line starts.
    offset: u64,
    selected: u64,
    /// A line read has a match, which `-v` does not select.
    matched: bool,
    /// Where the line after the last line printed starts.
    printed_to: Option<u64>,
    /// Lines of trailing context still to print.
    pending: u64,
    leading: VecDeque<Held>,
    /// The buffers of kept lines since printed, which the next kept lines take.
    spare: Vec<Vec<u8>>,
    /// Print no line.
    silent: bool,
    /// The input is finished with at its next selected line.
    stop_at_selected: bool,
    /// The selected lines before a NUL showed the input is binary.
    selected_before_nul: Option<u64>,
    /// A line had bytes that make no character, and was not printed.
    encoding_error: bool,
    /// A NUL ends a line too, as it does for grep in a binary input.
    nul_ends_lines: bool,
    /// The input has given its last selected line, and only context is left.
    past_max: bool,
    /// Where each line's matches are kept while they print, from line to line,
    /// so no line allocates.
    spans: Vec<(usize, usize)>,
    /// Where the device found a match of the input being read can be.
    places: Option<&'r PlaceMap>,
    /// The places are where bytes every match contains can start, as a sketch
    /// gives them, so each line holding one is read whole.
    whole_lines: bool,
    /// The line feeds of every run of the input's chunks, as the device or the
    /// sketch keeper read them, so the lines passed over between two selected
    /// lines are counted from the kept readings and the bytes of at most two
    /// chunks, not from every byte.
    feeds: Option<&'r Pyramid<Feeds>>,
    /// The input is well-formed text from its start to its end, as the device
    /// read it, so a whole line, which starts and ends between characters, has no
    /// byte outside a character. A match under `-o` can still end
    /// inside a character, so it is read as it prints.
    whole_text: bool,
    /// A group has been printed, in this input or one before it.
    used: bool,
    /// How wide `-T` prints a number, as wide as the input's size.
    width: usize,
}

impl<'r, W: Write> Report<'r, W> {
    /// The report of an input of `size` bytes, `None` where it cannot be
    /// known; `used` says an input before this one printed a group.
    fn new(run: &'r Run<'r>, name: &'r [u8], size: Option<u64>, used: bool, out: &'r mut W) -> Self {
        let o = run.opts;
        let widest = size.map_or(u64::MAX, |size| size + u64::from(o.line_number));
        Report {
            run,
            name,
            show_name: run.show_name,
            escapes: false,
            out,
            used,
            width: if o.initial_tab { widest.to_string().len() } else { 0 },
            number: 0,
            offset: 0,
            selected: 0,
            matched: false,
            printed_to: None,
            pending: 0,
            leading: VecDeque::new(),
            spare: Vec::new(),
            silent: o.stops_at_first() || o.count,
            stop_at_selected: o.stops_at_first(),
            selected_before_nul: None,
            encoding_error: false,
            nul_ends_lines: false,
            past_max: false,
            spans: Vec::new(),
            places: None,
            whole_lines: false,
            feeds: None,
            whole_text: false,
        }
    }

    fn put(&mut self, bytes: &[u8]) {
        if let Err(e) = self.out.write_all(bytes) {
            write_failed(&e);
        }
    }

    fn end_of_print(&mut self) {
        if self.run.flush_each {
            self.flush();
        }
    }

    /// Hand the output what the report has so far.
    fn flush(&mut self) {
        if let Err(e) = self.out.flush() {
            write_failed(&e);
        }
    }

    fn sgr_start(&mut self, sgr: &str) {
        if !sgr.is_empty() {
            let erase = self.run.colors.as_ref().is_some_and(|c| c.erase);
            let text = format!("\x1b[{sgr}m{}", if erase { "\x1b[K" } else { "" });
            self.put(text.as_bytes());
        }
    }

    fn sgr_end(&mut self, sgr: &str) {
        if !sgr.is_empty() {
            let erase = self.run.colors.as_ref().is_some_and(|c| c.erase);
            self.put(if erase { b"\x1b[m\x1b[K" } else { b"\x1b[m" });
        }
    }

    /// Write `bytes` in the color `pick` chooses from the report's, where it
    /// has any.
    fn painted(&mut self, pick: fn(&Colors) -> &str, bytes: &[u8]) {
        let run = self.run;
        let sgr = run.colors.as_ref().map_or("", pick);
        self.sgr_start(sgr);
        self.put(bytes);
        self.sgr_end(sgr);
    }

    fn file_name(&mut self) {
        let name = self.name;
        self.painted(|c| c.file.as_str(), name);
    }

    fn separator(&mut self, sep: u8) {
        self.painted(|c| c.separator.as_str(), &[sep]);
    }

    /// What opens a printed line or match, which starts at `offset`, in the
    /// separator `sep`.
    fn head(&mut self, number: u64, offset: u64, sep: u8, takes_bytes: bool) {
        let o = self.run.opts;
        if self.show_name {
            self.file_name();
            if o.null_after_name {
                self.put(&[0]);
            } else {
                self.separator(sep);
            }
        }
        let width = self.width;
        if o.line_number {
            let text = format!("{number:>width$}");
            self.painted(|c| c.line.as_str(), text.as_bytes());
            self.separator(sep);
        }
        if o.byte_offset {
            let text = format!("{offset:>width$}");
            self.painted(|c| c.byte.as_str(), text.as_bytes());
            self.separator(sep);
        }
        if o.initial_tab && (self.show_name || o.line_number || o.byte_offset) && takes_bytes {
            self.put(b"\t");
        }
    }

    /// Write a piece of the input's text.
    fn text(&mut self, text: &[u8]) {
        if self.escapes {
            self.put(crate::out::token_text(text).as_bytes());
        } else {
            self.put(text);
        }
    }

    /// Whether `printed` can print. A line with bytes that make no character is
    /// left out, and the report ends by saying the file is binary.
    fn printable(&mut self, printed: &[u8]) -> bool {
        if self.escapes || self.run.opts.binary == Binary::Text {
            return true;
        }
        match std::str::from_utf8(printed) {
            Ok(_text) => true,
            Err(_stray_bytes) => {
                self.encoding_error = true;
                false
            }
        }
    }

    /// Print one line, as selected or as context. Answers whether it printed.
    fn print_line(&mut self, text: &[u8], number: u64, offset: u64, selected: bool) -> bool {
        let run = self.run;
        let o = run.opts;
        if !o.only_matching {
            if !self.whole_text && !self.printable(text) {
                return false;
            }
            self.head(number, offset, if selected { b':' } else { b'-' }, !text.is_empty());
        }
        let matching = selected != o.invert;
        let (line_color, match_color) = match &run.colors {
            Some(c) => {
                let line = if selected != (o.invert && c.reverse) { &c.selected_line } else { &c.context_line };
                let found = if selected { &c.selected_match } else { &c.context_match };
                (line.as_str(), found.as_str())
            }
            None => ("", ""),
        };
        let mut from = 0;
        if matching && (o.only_matching || !match_color.is_empty()) {
            match self.middle(text, number, offset, line_color, match_color) {
                Some(reached) => from = reached,
                None => return false,
            }
        }
        if !o.only_matching {
            if !line_color.is_empty() && from < text.len() {
                let tail = text.strip_suffix(b"\r").map_or(text.len(), <[u8]>::len);
                if from < tail {
                    self.sgr_start(line_color);
                    self.text(&text[from..tail]);
                    self.sgr_end(line_color);
                    from = tail;
                }
            }
            self.text(&text[from..]);
            self.put(&[o.line_end()]);
        }
        self.end_of_print();
        true
    }

    /// Print the matches of `text`, colored within the line or each on its
    /// own under `-o`. Answers how far the line is printed, or `None` where
    /// a match had bytes that make no character.
    fn middle(&mut self, text: &[u8], number: u64, offset: u64, line_color: &str, match_color: &str) -> Option<usize> {
        let o = self.run.opts;
        let mut spans = std::mem::take(&mut self.spans);
        self.run.search.spans(self.run.text_of(text), &mut spans);
        let mut reached = 0;
        let mut printed = true;
        for &(start, end) in &spans {
            if o.only_matching {
                printed = self.printable(&text[start..end]);
                if !printed {
                    break;
                }
                self.head(number, offset + start as u64, if o.invert { b'-' } else { b':' }, true);
            } else {
                self.sgr_start(line_color);
                self.text(&text[reached..start]);
            }
            self.sgr_start(match_color);
            self.text(&text[start..end]);
            self.sgr_end(match_color);
            if o.only_matching {
                self.put(&[o.line_end()]);
            }
            reached = end;
        }
        self.spans = spans;
        printed.then_some(if o.only_matching { text.len() } else { reached })
    }

    /// Print a selected line with its leading context, and what separates it
    /// from the group before.
    fn print_selected(&mut self, text: &[u8], offset: u64) {
        let o = self.run.opts;
        let first = self.leading.front().map_or(offset, |held| held.offset);
        if o.context_asked()
            && self.used
            && self.printed_to.is_none_or(|next| next != first)
            && let Some(separator) = &o.group_separator
        {
            self.painted(|c| c.separator.as_str(), separator);
            self.put(b"\n");
        }
        while let Some(held) = self.leading.pop_front() {
            if self.print_line(&held.text, held.number, held.offset, false) {
                self.printed_to = Some(held.offset + held.text.len() as u64 + 1);
            }
            self.spare.push(held.text);
        }
        if self.print_line(text, self.number, offset, true) {
            self.printed_to = Some(offset + text.len() as u64 + 1);
        }
        self.used = true;
        self.pending = o.after();
    }

    /// Take a selected line. Answers whether the input is finished with.
    fn select(&mut self, text: &[u8], offset: u64) -> bool {
        self.selected += 1;
        if self.stop_at_selected {
            return true;
        }
        let run_out = self.run.opts.max_count.is_some_and(|most| self.selected >= most);
        if self.silent {
            return run_out;
        }
        self.print_selected(text, offset);
        if run_out {
            self.past_max = true;
            return self.pending == 0;
        }
        false
    }

    /// Take a line that is not selected.
    fn pass(&mut self, text: &[u8], offset: u64) {
        if self.silent {
            return;
        }
        if self.pending > 0 {
            self.pending -= 1;
            if self.print_line(text, self.number, offset, false) {
                self.printed_to = Some(offset + text.len() as u64 + 1);
            }
            return;
        }
        let keep = self.run.opts.before();
        if keep > 0 {
            // The line takes the buffer of the line it pushes out, or one a
            // printed line left, so a kept line is copied and allocates nothing
            // once the buffers are there.
            let full = self.leading.len() as u64 == keep;
            let left = if full { self.leading.pop_front().map(|oldest| oldest.text) } else { self.spare.pop() };
            let mut kept = Vec::new();
            if let Some(buffer) = left {
                kept = buffer;
                kept.clear();
            }
            kept.extend_from_slice(text);
            self.leading.push_back(Held { number: self.number, offset, text: kept });
        }
    }

    /// Go to a line of a streamed input that starts at `offset`, with `number`
    /// lines before it where lines are numbered. A streamed report asks no
    /// context and selects no line that holds no match, so the lines passed
    /// over print nothing.
    fn at_line(&mut self, number: Option<u64>, offset: u64) {
        if let Some(number) = number {
            self.number = number;
        }
        self.offset = offset;
    }

    /// Take `lines` selected lines of a silent report, which prints none of them.
    fn take_silent(&mut self, lines: u64) {
        self.selected += lines;
    }

    /// Read one line, which holds a match where `matched` says. Answers whether
    /// the input is finished with.
    fn line(&mut self, text: &[u8], matched: bool) -> bool {
        self.number += 1;
        let offset = self.offset;
        self.offset += text.len() as u64 + 1;
        self.matched |= matched;
        let selected = matched != self.run.opts.invert;
        if self.past_max {
            // The trailing context ends at a line that would have been selected.
            if selected {
                return true;
            }
            self.pass(text, offset);
            return self.pending == 0;
        }
        if selected {
            return self.select(text, offset);
        }
        self.pass(text, offset);
        false
    }

    /// Read every line of `bytes`, the last with or without its ending.
    /// Answers whether the input is finished with.
    fn lines(&mut self, bytes: &[u8]) -> bool {
        let run = self.run;
        // A search that cannot find lines across a buffer reads each line alone,
        // a token search on the cores where the buffer is worth them, or, where a
        // kept file's token reading gave it places, only the lines holding one,
        // each read whole.
        if self.nul_ends_lines {
            return self.each_line(bytes, true);
        }
        if !run.finds_lines() && !(self.whole_lines && self.places.is_some()) {
            if matches!(run.search, Searcher::Tokens { .. })
                && bytes.len() >= run.across_cores_from()
                && !run.opts.stops_at_first()
                && run.opts.max_count.is_none()
            {
                return self.lines_across_cores(bytes, None);
            }
            return self.each_line(bytes, true);
        }
        let places = self.places;
        let whole_lines = self.whole_lines;
        if places.is_none()
            && let Some(lead) = self.counted_by()
        {
            self.count_led(bytes, lead);
            return false;
        }
        if bytes.len() >= run.across_cores_from() && !run.opts.stops_at_first() && run.opts.max_count.is_none() {
            return self.lines_across_cores(bytes, places);
        }
        run.with_search(|mut search| {
            if places.is_none() && reads_each_line_alone(run, search.as_deref(), bytes) {
                return self.each_line(bytes, true);
            }
            let placed = places.map(|places| Placed { places, base: 0, whole_lines });
            let mut at = 0;
            while let Some((start, end)) = next_line_holding(run, &mut search, placed, bytes, at) {
                // Two lines holding a match, one right after the other, have no
                // line between them to read.
                if (at < start && self.plain_lines(&bytes[at..start])) || self.line(&bytes[start..end], true) {
                    return true;
                }
                at = end + 1;
            }
            at < bytes.len() && self.plain_lines(&bytes[at..])
        })
    }

    /// [`Self::lines`] for a buffer worth the cores: the lines holding a match
    /// are found piece by piece, each piece cut at a line's end and each on the
    /// core that takes it, going by the places the device found in it where
    /// `places` gives them, and read here in order.
    fn lines_across_cores(&mut self, bytes: &[u8], places: Option<&PlaceMap>) -> bool {
        let run = self.run;
        let whole_lines = self.whole_lines;
        let mut pieces = pieces_of(bytes, PIECE, run.opts.line_end());
        crate::cli_files::across_cores(&mut pieces, LINES_PIECE_NS, |_piece, piece| {
            let placed = places.map(|places| Placed { places, base: piece.from, whole_lines });
            piece.lines = run.with_search(|search| lines_holding(run, search, &bytes[piece.from..piece.to], placed));
        });
        let mut at = 0;
        for piece in &pieces {
            for &(start, end) in &piece.lines {
                let (start, end) = (piece.from + start, piece.from + end);
                // Two lines holding a match, one right after the other, have no
                // line between them to read.
                if (at < start && self.plain_lines(&bytes[at..start])) || self.line(&bytes[start..end], true) {
                    return true;
                }
                at = end + 1;
            }
        }
        at < bytes.len() && self.plain_lines(&bytes[at..])
    }

    /// Whether a selected line is only counted: the report prints no line, reads
    /// on to the input's end whatever it selects, and a line ends at one byte
    /// alone, a line feed, or a NUL under `-z`.
    fn only_counts(&self) -> bool {
        self.silent && !self.stop_at_selected && !self.nul_ends_lines && self.run.opts.max_count.is_none()
    }

    /// The lead whose places alone say how many lines the report selects: one
    /// whose every place is a match, where the report only counts the lines
    /// holding one.
    fn counted_by(&self) -> Option<&'r Lead> {
        let run = self.run;
        if run.opts.invert || !self.only_counts() {
            return None;
        }
        run.lead.as_ref().filter(|lead| !lead.asks())
    }

    /// Select the lines of `bytes` that hold a place of `lead`, each of which is
    /// a match, by their count, with no line's bounds looked for. A buffer worth
    /// the cores is counted piece by piece, each piece cut at a line's end and
    /// each on the core that takes it.
    fn count_led(&mut self, bytes: &[u8], lead: &Lead) {
        let run = self.run;
        let eol = run.opts.line_end();
        let found = if bytes.len() >= run.across_cores_from() {
            let mut pieces: Vec<(usize, usize, u64)> = pieces_of(bytes, PIECE, eol).into_iter().map(|piece| (piece.from, piece.to, 0)).collect();
            crate::cli_files::across_cores(&mut pieces, COUNTED_PIECE_NS, |_piece, (from, to, found)| {
                *found = lines_led(lead, &bytes[*from..*to], eol);
            });
            pieces.iter().map(|&(_from, _to, found)| found).sum()
        } else {
            lines_led(lead, bytes, eol)
        };
        self.selected += found;
        let open = u64::from(bytes.last().is_some_and(|&last| last != eol));
        self.offset += bytes.len() as u64 + open;
    }

    /// Select every line of `bytes`, which start at a line's start, by the count
    /// of their line ends, taken from the kept line feeds where the input has
    /// them. A last line with no end counts as one more.
    fn count_selected(&mut self, bytes: &[u8]) {
        let eol = self.run.opts.line_end();
        let feeds = match self.feeds {
            Some(feeds) => feeds.span(bytes, self.offset as usize).0,
            None => trex::byte_simd::count_byte(bytes, eol) as u64,
        };
        let open = u64::from(bytes.last().is_some_and(|&last| last != eol));
        self.number += feeds + open;
        self.selected += feeds + open;
        self.offset += bytes.len() as u64 + open;
    }

    /// Read the lines of `bytes`, none of which holds a match. Under `-v` each is
    /// selected, by a count of line feeds where the report only counts them.
    /// Otherwise the first print as what follows a selected line, the
    /// last are kept for what comes before the next, and those between print
    /// nothing and select nothing: they are counted where lines are numbered,
    /// and only stepped over where they are not.
    fn plain_lines(&mut self, bytes: &[u8]) -> bool {
        let o = self.run.opts;
        if o.invert {
            if self.only_counts() {
                self.count_selected(bytes);
                return false;
            }
            return self.each_line(bytes, false);
        }
        let eol = o.line_end();
        let mut at = 0;
        while self.pending > 0 && at < bytes.len() {
            let end = trex::byte_simd::find(&bytes[at..], &[eol]).map_or(bytes.len(), |k| at + k);
            if self.line(&bytes[at..end], false) {
                return true;
            }
            at = end + 1;
        }
        let rest = &bytes[at.min(bytes.len())..];
        let kept = if self.silent { 0 } else { o.before() as usize };
        let from = if kept == 0 {
            rest.len()
        } else {
            trex::byte_simd::nth_byte_back(rest, eol, kept + 1).map_or(0, |k| k + 1)
        };
        if o.line_number {
            self.number += match self.feeds {
                Some(feeds) => feeds.span(&rest[..from], self.offset as usize).0,
                None => trex::byte_simd::count_byte(&rest[..from], eol) as u64,
            };
        }
        self.offset += from as u64;
        self.each_line(&rest[from..], false)
    }

    /// Read each line of `bytes` alone, asking whether it contains a match where
    /// `ask` says, and taking it to contain none where it does not.
    fn each_line(&mut self, bytes: &[u8], ask: bool) -> bool {
        let mut at = 0;
        while at < bytes.len() {
            let rest = &bytes[at..];
            let found = if self.nul_ends_lines {
                rest.iter().position(|&b| b == b'\n' || b == 0)
            } else {
                trex::byte_simd::find(rest, &[self.run.opts.line_end()])
            };
            let end = found.map_or(bytes.len(), |k| at + k);
            let text = &bytes[at..end];
            if self.line(text, ask && self.run.search.finds(self.run.text_of(text))) {
                return true;
            }
            at = end + 1;
        }
        false
    }

    /// A NUL shows the input is binary. Answers whether to go on reading it.
    /// Past it a count reads on to the input's end; any other search prints
    /// nothing more and is finished with the input at its next selected line,
    /// or under `-m` once the lines selected reach the limit, as GNU grep 3.12
    /// counts on.
    fn turn_binary(&mut self) -> bool {
        let o = self.run.opts;
        if o.binary == Binary::WithoutMatch {
            self.selected = 0;
            self.matched = false;
            return false;
        }
        self.nul_ends_lines = true;
        self.selected_before_nul = Some(self.selected);
        if !o.count {
            self.silent = true;
            self.stop_at_selected = o.max_count.is_none();
        }
        true
    }

    /// Read `bytes`, the whole of `source`. The name of an input inside a container
    /// goes before its lines, unless it is the one input that was given.
    fn read(&mut self, source: &Source, bytes: &[u8]) {
        let o = self.run.opts;
        if let Source::Member { path, .. } = source {
            let is_the_one = matches!(o.operands.as_slice(), [one] if source.is_at(Path::new(one)));
            self.show_name |= o.with_name.is_none() && !path.is_empty() && !is_the_one;
        }
        self.whole(bytes);
    }

    /// Read a whole input. The lines that end before the read in which a NUL
    /// comes are text. Under `-z` a NUL ends a line, so no NUL makes an input binary.
    fn whole(&mut self, bytes: &[u8]) {
        let across = if self.run.warm { WARM_ACROSS_CORES } else { ACROSS_CORES };
        let o = self.run.opts;
        let nul = if o.binary == Binary::Text || o.null_data { None } else { first_nul(bytes, across) };
        self.whole_up_to(bytes, nul);
    }

    /// [`Self::whole`] for an input whose first NUL is `nul`. Past the start of
    /// that read the lines are read from where they start, since a map of the
    /// whole input does not number lines from there.
    fn whole_up_to(&mut self, bytes: &[u8], nul: Option<usize>) {
        let Some(nul) = nul else {
            self.lines(bytes);
            return;
        };
        let read = nul - nul % read_size();
        let text = bytes[..read].iter().rposition(|&b| b == b'\n').map_or(0, |at| at + 1);
        if !self.lines(&bytes[..text]) && self.turn_binary() {
            self.places = None;
            self.feeds = None;
            self.lines(&bytes[text..]);
        }
    }

    /// Print what follows the lines, and answer what the input came to.
    fn finish(mut self) -> Searched {
        let o = self.run.opts;
        let binary = o.binary != Binary::Text
            && !(o.stops_at_first() || o.count)
            && (self.encoding_error || self.selected_before_nul.is_some_and(|before| before < self.selected));
        if o.count && !o.stops_at_first() {
            if self.show_name {
                self.file_name();
                if o.null_after_name {
                    self.put(&[0]);
                } else {
                    self.separator(b':');
                }
            }
            let count = format!("{}\n", self.selected);
            self.put(count.as_bytes());
        }
        let wanted = if self.selected > 0 { Listing::Matching } else { Listing::NotMatching };
        if o.listing == wanted && !o.quiet {
            self.file_name();
            self.put(if o.null_after_name { &[0] } else { b"\n" });
        }
        self.end_of_print();
        Searched { selected: self.selected > 0, matched: self.has_match(), grouped: self.used, binary, container: None }
    }

    /// Whether a line read so far has a match, selected or not.
    fn has_match(&self) -> bool {
        if self.run.opts.invert { self.matched } else { self.selected > 0 }
    }
}

/// What searching one input came to.
struct Searched {
    /// A line was selected.
    selected: bool,
    /// A line has a match, which `-v` does not select.
    matched: bool,
    /// A group was printed, here or in an input before this one.
    grouped: bool,
    /// The input is a binary file that matches, as GNU grep 3.12 says on its
    /// standard error: a line past its first NUL, or one holding a byte its
    /// encoding does not take, was selected and not printed.
    binary: bool,
    /// The input is a file that the run opens. Nothing of it was searched: the inputs
    /// inside it are.
    container: Option<Container>,
}

/// A file that a run opens, to search the inputs inside it.
struct Container {
    path: std::path::PathBuf,
    /// How many bytes it takes on the disk.
    size: u64,
}

impl Searched {
    /// What the file at `path`, of `size` bytes, comes to where the run opens it.
    fn a_container(path: &Path, size: u64) -> Searched {
        let container = Some(Container { path: path.to_path_buf(), size });
        Searched { selected: false, matched: false, grouped: false, binary: false, container }
    }
}

/// The text of `raw` as the options read it: its own bytes, unless a UTF-16 or
/// UTF-32 mark opens it or `--decode` asks.
fn text_of<'b>(o: &Options, raw: &'b [u8]) -> Cow<'b, [u8]> {
    if o.own_bytes {
        return Cow::Borrowed(raw);
    }
    if o.decode {
        return trex::encoding::text_of(raw);
    }
    // No mark in the first bytes means none at all, which saves reading the
    // whole input for what the rest of it could say with no mark to go on.
    if Encoding::declared(raw).1 == 0 {
        return Cow::Borrowed(raw);
    }
    let (encoding, mark) = trex::encoding::read_as(raw);
    if mark > 0 && encoding != Encoding::Utf8 { trex::encoding::text_of(raw) } else { Cow::Borrowed(raw) }
}

/// Search `source` on the device, where this thread holds one and the file is for
/// it: long enough to outweigh a launch, its own bytes, and with few enough places
/// that going by them reads less than the cores would. `None` leaves it to the
/// cores, including where the device fails, which they answer for just the same.
#[cfg(feature = "gpu")]
fn search_on_device(run: &Run<'_>, source: &Source, name: &[u8], out: &mut impl Write) -> Option<Searched> {
    let Source::File(path) = source else { return None };
    let prints = run.search.scout()?.prints().clone();
    if run.opts.decode || !std::fs::metadata(path).is_ok_and(|about| about.len() >= DEVICE_FROM) {
        return None;
    }
    let (reply, answer) = std::sync::mpsc::channel();
    ring(DeviceAsk::Find { path: absolute(path)?, prints, reply })?;
    let found = match answer.recv() {
        Ok(Ok(Some(found))) => found,
        Ok(Ok(None)) => return None,
        Ok(Err(why)) => {
            trex::trace::rung("grep", "the device could not take it", why.len());
            return None;
        }
        Err(_device_gone) => {
            trex::trace::rung("grep", "the device thread is gone", 0);
            return None;
        }
    };
    let (encoding, mark) = Encoding::declared(&found.bytes);
    if found.places.share_set() > MOST_PLACES || (!run.opts.own_bytes && mark > 0 && encoding != Encoding::Utf8) || run.opens_file(path, &found.bytes) {
        return None;
    }
    trex::trace::rung("grep", "the device", found.bytes.len());
    let nul = if run.opts.binary == Binary::Text { None } else { found.first_nul };
    let mut report = Report::new(run, name, Some(found.bytes.len() as u64), GROUPED_BEFORE.get(), out);
    report.places = Some(&found.places);
    report.feeds = Some(&found.cuts.feeds);
    report.whole_text = found.cuts.utf8.span(&found.bytes, 0).whole();
    report.whole_up_to(&found.bytes, nul);
    Some(report.finish())
}

/// Ring the doorbell of the thread that holds the device with `ask`, where a
/// resident started one and it still answers. `None` where there is none.
#[cfg(feature = "gpu")]
fn ring(ask: DeviceAsk) -> Option<()> {
    let doorbell = DOORBELL.get()?;
    match doorbell.send(ask) {
        Ok(()) => Some(()),
        Err(_device_gone) => {
            trex::trace::rung("grep", "the device thread is gone", 0);
            None
        }
    }
}

/// The thread that holds the device: it starts the device, says on `started`
/// whether it could, and then answers what is asked on `asks` until the resident
/// ends.
#[cfg(feature = "gpu")]
fn hold_the_device(asks: std::sync::mpsc::Receiver<DeviceAsk>, started: std::sync::mpsc::Sender<Result<(), String>>, tell: std::sync::mpsc::Sender<Share>) {
    let mut device = match trex::gpu::places::Device::start() {
        Ok(device) => device,
        Err(why) => {
            if let Err(unsent) = started.send(Err(why)) {
                eprintln!("trex resident: the device did not start, and nothing waited to hear it: {:?}", unsent.0);
            }
            return;
        }
    };
    if let Err(_starter_gone) = started.send(Ok(())) {
        eprintln!("trex resident: the device started, and nothing waited to hear it");
        return;
    }
    loop {
        let ask = match asks.recv() {
            Ok(ask) => ask,
            Err(_every_doorbell_gone) => return,
        };
        match ask {
            DeviceAsk::Screen { files, prints, text, most_places } => {
                trex::trace::event(format_args!("the device screens {} files", files.len()));
                for (path, screen) in files {
                    // A screen that only this thread still has belongs to a search
                    // that has ended, and one set already came from the file's
                    // sketch, so neither file is screened here.
                    if Arc::strong_count(&screen) > 1 && screen.get().is_none() && device.holds(&path) {
                        screen_held_file(&mut device, &tell, &path, &screen, &prints, text, most_places);
                    }
                }
            }
            DeviceAsk::Find { path, prints, reply } => {
                let found = device.find(&path, &prints);
                match &found {
                    Ok(Some(found)) => learn_route(&tell, &path, &prints, found.places.share_set()),
                    Ok(None) => {}
                    Err(_said_to_the_asker) => {}
                }
                if let Err(_asker_gone) = reply.send(found) {
                    trex::trace::rung("grep", "the asker of the device left", 0);
                }
            }
            DeviceAsk::Take { noted } => {
                for path in &noted {
                    device.note(path);
                }
                // A file goes onto the device only while no ask is being answered,
                // so a copy onto it never takes the memory through which a search reads;
                // the thread that sketches files rings for this once no file waits
                // to be sketched, and what is left waits for the next pause.
                while !ASKING.load(Ordering::Acquire) {
                    let began = std::time::Instant::now();
                    match device.take_next() {
                        None => break,
                        Some(Ok(())) => trex::trace::event(format_args!("the device took a file in {} us", began.elapsed().as_micros())),
                        Some(Err(why)) => eprintln!("trex resident: taking a file onto the device: {why}"),
                    }
                }
            }
        }
    }
}

/// A positioned read of `file` into `buf` from byte `at`.
#[cfg(windows)]
fn read_at(file: &std::fs::File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, at)
}

/// A positioned read of `file` into `buf` from byte `at`.
#[cfg(unix)]
fn read_at(file: &std::fs::File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, at)
}

/// A target with no positioned read, where no file streams.
#[cfg(not(any(unix, windows)))]
fn read_at(_file: &std::fs::File, _buf: &mut [u8], _at: u64) -> io::Result<usize> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "no positioned read on this target"))
}

/// Fill `buf` from `file` at byte `at`, to its end or the file's. Gives how many
/// bytes came.
fn read_full(file: &std::fs::File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    let mut done = 0;
    while done < buf.len() {
        match read_at(file, &mut buf[done..], at + done as u64) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(done)
}

/// Fill `buf` from `input`, to its end or the input's. Gives how many bytes came.
fn read_whole(input: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut done = 0;
    while done < buf.len() {
        match input.read(&mut buf[done..]) {
            Ok(0) => break,
            Ok(n) => done += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(done)
}

/// Whether the standard input is a regular file, which GNU grep reads a whole
/// read at a time; anything else, a pipe among them, answers no. A pipe's
/// metadata on Windows is that of a file, so the type of its handle answers
/// there.
#[cfg(windows)]
fn standard_input_is_a_file() -> bool {
    use std::os::windows::io::AsRawHandle;
    handle_type(io::stdin().as_raw_handle()) == Some(FILE_TYPE_DISK)
}

/// Whether the standard input is a regular file, which GNU grep reads a whole
/// read at a time; anything else, a pipe among them, answers no, and one whose
/// kind cannot be read is taken for a pipe, the trace naming why.
#[cfg(not(windows))]
fn standard_input_is_a_file() -> bool {
    #[cfg(unix)]
    let owned = std::os::fd::AsFd::as_fd(&io::stdin()).try_clone_to_owned();
    #[cfg(not(unix))]
    let owned: io::Result<std::fs::File> = Err(io::Error::new(io::ErrorKind::Unsupported, "no handle to the standard input on this target"));
    match owned.and_then(|owned| std::fs::File::from(owned).metadata()) {
        Ok(about) => about.is_file(),
        Err(why) => {
            trex::trace::event(format_args!("grep: the standard input's kind: {why}; its reads are taken as they come"));
            false
        }
    }
}

/// Make `buf`, which has the bytes of `file` from byte `base` up to `held`, have
/// them up to `upto` or the file's end. Gives how far it has them.
fn fill(file: &std::fs::File, buf: &mut Vec<u8>, base: u64, held: u64, upto: u64) -> io::Result<u64> {
    let want = usize::try_from(upto - base).expect("a piece's reach fits in memory");
    if buf.len() < want {
        buf.resize(want, 0);
    }
    let from = usize::try_from(held - base).expect("a piece's reach fits in memory");
    let came = read_full(file, &mut buf[from..want], held)?;
    Ok(held + came as u64)
}

/// Where a match can be in a file a search streams, and its line feeds, as the
/// device or the file's sketch gave them, and the file mapped for the ask, so a
/// piece is searched by its places and reads only the pages around them.
struct Ahead {
    places: PlaceMap,
    feeds: Arc<Pyramid<Feeds>>,
    bytes: Box<dyn std::ops::Deref<Target = [u8]> + Send + Sync>,
    /// The places are where bytes every match contains can start, as a sketch
    /// gives them, or where a match starts, as the split gives them, and not where
    /// a print can, so each line holding one is read whole.
    whole_lines: bool,
}

/// The share of a walked file's blocks holding a place past which the cores
/// stream it with no places ahead: many files' mappings searched at once take
/// longer to fault in than one file's does, so a walk goes by places only where
/// they are rarer than for a file named alone.
#[cfg(feature = "gpu")]
const MOST_PLACES_IN_A_WALK: f64 = 1.0 / 256.0;

/// What the device found ahead of a streamed search of one file, set once by the
/// thread that holds the device, and only for a file whose places are rare and
/// that holds no NUL: a piece read after it is set skips itself where it holds no
/// place, and every piece's lines are numbered from its line feeds.
type Screen = trex::set_once::SetOnce<Ahead>;

/// What every piece of one streamed file is read for.
#[derive(Clone, Copy)]
struct Streaming<'s> {
    /// The file's length when the search began.
    len: u64,
    /// The report prints the lines, which a piece then keeps.
    keeps: bool,
    /// The report numbers the lines.
    numbering: bool,
    /// What the device found ahead of the pieces, where the file is on the device.
    screen: Option<&'s Screen>,
    /// Which streamed search this is, by [`STREAMS`].
    stream: u64,
    /// Where a core hands the search a handle of the file it opens, which the
    /// search holds until its end.
    keep: &'s std::sync::mpsc::Sender<Arc<std::fs::File>>,
}

/// The handle through which this core reads the file at `path` in the streamed
/// search `streaming` is for: the one it opened for that search, or one opened now and
/// handed to the search to hold. Two reads through one handle take turns on
/// Windows, so each core reads through one of its own, and the search closes
/// them all at its end.
fn handle_for(path: &Path, streaming: Streaming<'_>) -> io::Result<Arc<std::fs::File>> {
    let held = STREAM_FILE.with_borrow(|held| match held {
        Some((stream, file)) if *stream == streaming.stream => file.upgrade(),
        Some(_another_search) => None,
        None => None,
    });
    if let Some(file) = held {
        return Ok(file);
    }
    let file = Arc::new(std::fs::File::open(path)?);
    if let Err(_search_ended) = streaming.keep.send(Arc::clone(&file)) {
        trex::trace::rung("grep", "a piece outlived its streamed search", 0);
    }
    STREAM_FILE.with_borrow_mut(|held| *held = Some((streaming.stream, Arc::downgrade(&file))));
    Ok(file)
}

/// Whether a search streams a large file across the cores: it finds lines across
/// a buffer, reads no line between those holding a match, and reads to the end.
fn streams(run: &Run<'_>) -> bool {
    streams_for(run.opts, run.finds_lines())
}

/// [`streams`] for a search under `o`, where `finds_lines` says it finds the lines
/// holding a match across a buffer. A stream cuts its pieces at line feeds and
/// counts them, so a search under `-z` reads the file whole.
fn streams_for(o: &Options, finds_lines: bool) -> bool {
    cfg!(any(unix, windows)) && finds_lines && !o.stops_at_first() && o.max_count.is_none() && !o.invert && !o.context_asked() && !o.decode && !o.null_data
}

/// Whether piece `k` of a file of `len` bytes can hold a line with a match by the
/// places ahead of it: its lines start at or past `k * PIECE`, and the line feed
/// that closes it is no further than the end of the first slot from
/// `(k + 1) * PIECE` on that holds a line feed.
fn piece_can_hold_a_match(ahead: &Ahead, k: u64, len: u64) -> bool {
    let piece = PIECE as u64;
    let slot = PlaceMap::SLOT_BYTES as u64;
    let mut at = (k + 1) * piece / slot;
    let reach = loop {
        match ahead.feeds.chunk(at as usize).map(|feeds| feeds.0 > 0) {
            Some(true) => break ((at + 1) * slot).min(len),
            Some(false) => at += 1,
            None => break len,
        }
    };
    ahead.places.any_in((k * piece) as usize, reach as usize, len as usize)
}

/// What a piece of a streamed file leaves for its lines to be read in order.
#[derive(Default)]
struct Streamed {
    /// Where the piece ends in the file: past the line feed that closes it, or at
    /// the file's end. A piece in which no line starts ends at 0.
    to: u64,
    /// How many of its lines hold a match.
    holding: u64,
    /// Each line holding a match, where the report prints them: where it starts
    /// in the file, where its bytes end in `bytes`, and how many line feeds are in
    /// the piece before it, where lines are numbered.
    lines: Vec<(u64, usize, u64)>,
    /// The bytes of those lines, one after another.
    bytes: Vec<u8>,
    /// How many line feeds are in the piece, where lines are numbered.
    feeds: u64,
    /// Where the piece's first NUL is, looked for unless every file is text.
    first_nul: Option<u64>,
    /// Where the piece's first line starts in the file.
    start: u64,
    /// How many line feeds come before it in the slot in which the piece's first
    /// line starts, where lines are numbered, which with the device's line feeds
    /// numbers the piece's lines without the pieces before it.
    head_feeds: u64,
}

/// Piece `k` of a file of `len` bytes, read through this core's buffer and
/// searched there. It holds the lines from the first that starts past byte
/// `k * PIECE - 1` up to the first that starts past byte `(k + 1) * PIECE - 1`,
/// so each piece finds its own edges and every line is in one piece. A piece the
/// places ahead of it show to contain no match is not read at all; one that is
/// read goes through this core's handle of the file at `path`.
fn stream_piece(run: &Run<'_>, path: &Path, k: u64, streaming: Streaming<'_>) -> io::Result<Streamed> {
    let Streaming { len, keeps, numbering, screen, .. } = streaming;
    if let Some(ahead) = screen.and_then(trex::set_once::SetOnce::get) {
        if !piece_can_hold_a_match(ahead, k, len) {
            return Ok(Streamed::default());
        }
        return Ok(search_mapped_piece(run, k, streaming, ahead));
    }
    let handle = handle_for(path, streaming)?;
    let file: &std::fs::File = &handle;
    let piece = PIECE as u64;
    let base = (k * piece).saturating_sub(1);
    // The line feed at or past this byte closes the piece.
    let closing = ((k + 1) * piece - 1).min(len);
    STREAM_BUFFER.with_borrow_mut(|buf| {
        let mut held = fill(file, buf, base, base, (closing + LINE_REACH).min(len))?;
        let near = (closing.min(held) - base) as usize;
        let start = if k == 0 {
            0
        } else {
            match trex::byte_simd::find(&buf[..near], b"\n") {
                Some(at) => at + 1,
                // The line running through the piece starts in a piece before it.
                None => return Ok(Streamed::default()),
            }
        };
        let mut looked = near;
        let end = loop {
            let have = (held - base) as usize;
            match trex::byte_simd::find(&buf[looked..have], b"\n") {
                Some(at) => break looked + at + 1,
                None if held < len => {
                    looked = have;
                    let further = (held + (held - base).max(LINE_REACH)).min(len);
                    let now = fill(file, buf, base, held, further)?;
                    // A file cut short since its length was read ends where it ends.
                    if now == held {
                        break have;
                    }
                    held = now;
                }
                None => break have,
            }
        };
        let text = &buf[start..end];
        let lines = run.with_search(|search| lines_holding(run, search, text, None));
        let first_nul = if run.opts.binary == Binary::Text { None } else { trex::byte_simd::find(text, &[0]) };
        // The slot in which the first line starts opens at or past the byte at
        // which the buffer starts, since a piece starts on a slot's edge.
        let first = base + start as u64;
        let slot = PlaceMap::SLOT_BYTES as u64;
        let opens = (first / slot * slot - base) as usize;
        let mut streamed = Streamed {
            to: base + end as u64,
            holding: lines.len() as u64,
            first_nul: first_nul.map(|at| base + (start + at) as u64),
            start: first,
            head_feeds: if numbering { trex::byte_simd::count_byte(&buf[opens..start], b'\n') as u64 } else { 0 },
            ..Streamed::default()
        };
        if keeps {
            let mut counted = 0;
            let mut feeds = 0;
            streamed.lines.reserve_exact(lines.len());
            for &(from, to) in &lines {
                if numbering {
                    feeds += trex::byte_simd::count_byte(&text[counted..from], b'\n') as u64;
                    counted = from;
                }
                streamed.bytes.extend_from_slice(&text[from..to]);
                streamed.lines.push((base + (start + from) as u64, streamed.bytes.len(), feeds));
            }
            if numbering {
                streamed.feeds = feeds + trex::byte_simd::count_byte(&text[counted..], b'\n') as u64;
            }
        }
        if buf.len() > STREAM_BUFFER_KEPT {
            *buf = Vec::new();
        }
        Ok(streamed)
    })
}

/// Piece `k` searched by the places ahead of it, through the mapping of the file
/// with which they came, so only the pages around its places and its two edges are
/// read. Each of its lines is numbered from the device's line feeds and the slot
/// in which it starts, not from the lines before it in the piece, which are not
/// read.
fn search_mapped_piece(run: &Run<'_>, k: u64, streaming: Streaming<'_>, ahead: &Ahead) -> Streamed {
    let bytes: &[u8] = &ahead.bytes;
    let len = bytes.len();
    let base = (k as usize * PIECE).saturating_sub(1);
    let closing = ((k as usize + 1) * PIECE - 1).min(len);
    let start = if k == 0 {
        0
    } else {
        match trex::byte_simd::find(&bytes[base.min(closing)..closing], b"\n") {
            Some(at) => base + at + 1,
            // The line running through the piece starts in a piece before it.
            None => return Streamed::default(),
        }
    };
    let end = match trex::byte_simd::find(&bytes[closing..], b"\n") {
        Some(at) => closing + at + 1,
        None => len,
    };
    let text = &bytes[start..end];
    let placed = Placed { places: &ahead.places, base: start, whole_lines: ahead.whole_lines };
    let lines = run.with_search(|search| lines_holding(run, search, text, Some(placed)));
    let mut streamed = Streamed { holding: lines.len() as u64, ..Streamed::default() };
    if streaming.keeps {
        let slot = PlaceMap::SLOT_BYTES;
        streamed.lines.reserve_exact(lines.len());
        for &(from, to) in &lines {
            let at = start + from;
            let number = if streaming.numbering {
                ahead.feeds.prefix(at / slot).0 + trex::byte_simd::count_byte(&bytes[at / slot * slot..at], b'\n') as u64
            } else {
                0
            };
            streamed.bytes.extend_from_slice(&text[from..to]);
            streamed.lines.push((at as u64, streamed.bytes.len(), number));
        }
    }
    streamed
}

/// Read here, in order, the lines in the pending pieces, each with the lines
/// before it and the first of its lines still to read, up to the first line
/// whose feed `prints` does not take. Answers whether the input is finished with.
fn print_streamed<W: Write>(
    report: &mut Report<'_, W>,
    pending: &mut VecDeque<(Streamed, u64, usize)>,
    numbering: bool,
    prints: impl Fn(u64) -> bool,
) -> bool {
    while let Some((piece, before, next)) = pending.front_mut() {
        while let Some(&(start, end, feeds)) = piece.lines.get(*next) {
            let from = if *next == 0 { 0 } else { piece.lines[*next - 1].1 };
            let text = &piece.bytes[from..end];
            if !prints(start + text.len() as u64) {
                return false;
            }
            report.at_line(numbering.then_some(*before + feeds), start);
            *next += 1;
            if report.line(text, true) {
                return true;
            }
        }
        pending.pop_front();
    }
    false
}

/// The rest of a streamed file once a NUL at `nul` shows it binary: the lines
/// whose feed comes before the read in which the NUL comes print as text, and from
/// the line in which that read starts, the file reads as a whole read reads it past
/// a NUL.
fn streamed_binary<W: Write>(
    report: &mut Report<'_, W>,
    pending: &mut VecDeque<(Streamed, u64, usize)>,
    numbering: bool,
    nul: u64,
    path: &Path,
) -> Result<(), String> {
    let read = nul - nul % read_size() as u64;
    if print_streamed(report, pending, numbering, |feed| feed < read) {
        return Ok(());
    }
    let raw = trex::files::read_bytes(&Source::File(path.to_path_buf()))?;
    let read = usize::try_from(read).expect("a NUL's read is inside the file").min(raw.len());
    let text = raw[..read].iter().rposition(|&b| b == b'\n').map_or(0, |at| at + 1);
    if report.turn_binary() {
        report.lines(&raw[text..]);
    }
    Ok(())
}

/// Search a large file streamed across the cores: each core reads pieces of it
/// through a buffer of its own and searches each where it was read, and the
/// lines in them are read here in order, so the file is read once and never
/// kept whole. Where `screen` gets the device's places, the pieces read after
/// them skip those without a place. `None` leaves `file`, open at its first byte,
/// to be read whole: one too small to share out, one whose head holds a mark or a
/// NUL, or a search whose report reads the lines between those containing a match
/// or stops before the file's end.
fn search_streamed(
    run: &Run<'_>,
    file: &std::fs::File,
    path: &Path,
    name: &[u8],
    out: &mut impl Write,
    screen: Option<&Screen>,
) -> Option<Result<Searched, String>> {
    let o = run.opts;
    if !streams(run) {
        return None;
    }
    let failed = |e: io::Error| format!("{}: {e}", String::from_utf8_lossy(name));
    let len = match file.metadata() {
        Ok(about) if about.is_file() => about.len(),
        Ok(_not_a_file) => return None,
        Err(_the_whole_read_says_why) => return None,
    };
    if len < run.across_cores_from() as u64 || len <= PIECE as u64 {
        return None;
    }
    // The head, the file's first read, says whether the file reads as its own
    // bytes, and a NUL in it makes the file binary from its first line, as a
    // whole read finds it.
    let mut head = vec![0; read_size()];
    let came = match read_full(file, &mut head, 0) {
        Ok(came) => came,
        Err(e) => return Some(Err(failed(e))),
    };
    // A positioned read moves the file's position on Windows, and a whole read,
    // to which the file is left, starts from the position.
    match std::io::Seek::seek(&mut &*file, std::io::SeekFrom::Start(0)) {
        Ok(_first_byte) => {}
        Err(e) => return Some(Err(failed(e))),
    }
    let head = &head[..came];
    if run.opens_file(path, head) {
        return Some(Ok(Searched::a_container(path, len)));
    }
    if (!o.own_bytes && Encoding::declared(head).1 > 0) || (o.binary != Binary::Text && trex::byte_simd::find(head, &[0]).is_some()) {
        return None;
    }
    run.read_more(len);
    note_for_the_device(run, path, len);
    note_for_the_sketches(run, path, len);
    let pieces = len.div_ceil(PIECE as u64);
    trex::trace::rung("grep", "streamed across the cores", len as usize);
    let keeps = !o.count;
    let numbering = o.line_number;
    let stream = STREAMS.fetch_add(1, Ordering::Relaxed);
    // The handles the cores open of the file for this search, which close when
    // it ends.
    let (keep, _open) = std::sync::mpsc::channel::<Arc<std::fs::File>>();
    let streaming = Streaming { len, keeps, numbering, screen, stream, keep: &keep };
    let mut report = Report::new(run, name, Some(len), GROUPED_BEFORE.get(), out);
    // The pieces read and not yet printed from, each with the lines before it and
    // the first of its lines still to read.
    let mut pending: VecDeque<(Streamed, u64, usize)> = VecDeque::new();
    let mut lines_before = 0;
    let mut holding = 0;
    let mut checked_to = 0;
    let mut window = 0;
    while window < pieces {
        let last = (window + STREAM_WINDOW).min(pieces);
        let mut read: Vec<(u64, Option<io::Result<Streamed>>)> = (window..last).map(|k| (k, None)).collect();
        crate::cli_files::across_cores(&mut read, STREAMED_PIECE_NS, |_at, (k, piece)| {
            *piece = Some(stream_piece(run, path, *k, streaming));
        });
        window = last;
        for (_k, piece) in read {
            let piece = match piece {
                Some(Ok(piece)) => piece,
                Some(Err(e)) => return Some(Err(failed(e))),
                None => unreachable!("every piece of the window was read"),
            };
            if !keeps {
                // A count prints after the last line, so a NUL anywhere leaves the
                // file to the whole read with nothing printed.
                if piece.first_nul.is_some() {
                    return None;
                }
                holding += piece.holding;
                continue;
            }
            let (feeds, to, nul) = (piece.feeds, piece.to, piece.first_nul);
            // Once the device's line feeds are here a piece is numbered from them,
            // the pieces skipped before it holding lines no piece counted.
            let first_line = match screen.and_then(trex::set_once::SetOnce::get) {
                Some(ahead) => ahead.feeds.prefix((piece.start / PlaceMap::SLOT_BYTES as u64) as usize).0 + piece.head_feeds,
                None => lines_before,
            };
            pending.push_back((piece, first_line, 0));
            lines_before += feeds;
            if let Some(nul) = nul {
                return Some(streamed_binary(&mut report, &mut pending, numbering, nul, path).map(|()| report.finish()));
            }
            if to > 0 {
                checked_to = to;
            }
        }
        // A line prints once no NUL can be in the read that contains its feed,
        // since one there would leave the line to the binary reading; the device's places
        // are set only for a file that holds no NUL.
        let all = window == pieces || screen.is_some_and(|screen| screen.get().is_some());
        let size = read_size() as u64;
        if print_streamed(&mut report, &mut pending, numbering, |feed| all || (feed / size + 1) * size <= checked_to) {
            return Some(Ok(report.finish()));
        }
    }
    report.take_silent(holding);
    Some(Ok(report.finish()))
}

/// Note a file of `len` bytes an ask searched for the device to take once the ask
/// is answered, where a resident's device is up and the file is long enough to go
/// to it: the cores search a walk's files, and only the answering thread meets the
/// device.
#[cfg(feature = "gpu")]
fn note_for_the_device(run: &Run<'_>, path: &Path, len: u64) {
    if run.warm
        && len >= DEVICE_FROM
        && DEVICE_UP.load(Ordering::Acquire)
        && let Some(path) = absolute(path)
    {
        tell_the_keeper(ToKeeper::ForTheDevice(path));
    }
}

/// Without the device no file is noted for it.
#[cfg(not(feature = "gpu"))]
fn note_for_the_device(_run: &Run<'_>, _path: &Path, _len: u64) {}

/// Note a file of `len` bytes an ask searched for the resident to sketch once the
/// ask is answered, where this process is a resident that keeps sketches and the
/// file is long enough to be worth one.
fn note_for_the_sketches(run: &Run<'_>, path: &Path, len: u64) {
    if run.warm
        && len >= SKETCH_FROM
        && SKETCH_BELL.get().is_some()
        && let Some(path) = absolute(path)
    {
        if run.search.required_tokens().is_some() {
            tell_the_keeper(ToKeeper::ForTokens(path.clone()));
        }
        if run.search.word_clause().is_some() {
            tell_the_keeper(ToKeeper::ForWords(path.clone()));
        }
        tell_the_keeper(ToKeeper::Noted(path));
    }
}

/// `path` made absolute against this process's folder, which while an ask is
/// answered is the asker's, so that what the resident keeps for a file named in
/// one folder is never taken for a file of that name in another. `None` where it
/// cannot be, said on the route trace, which leaves the file to the cores.
fn absolute(path: &Path) -> Option<std::path::PathBuf> {
    match std::path::absolute(path) {
        Ok(absolute) => Some(absolute),
        Err(why) => {
            trex::trace::rung("grep", "a path with no absolute form, left to the cores", why.to_string().len());
            None
        }
    }
}

/// Find on the device where a print can start in the kept file at `path`, and set
/// `screen` with it for the pieces of the file not yet read, where no more than
/// `most_places` of its blocks hold a place and the file holds no NUL or `text`
/// reads every file as text, with the file mapped, so a piece read after the
/// screen goes by its places. Where the screen is not set, the cores read every
/// piece, as they do with no device.
#[cfg(feature = "gpu")]
fn screen_held_file(device: &mut trex::gpu::places::Device, tell: &std::sync::mpsc::Sender<Share>, path: &Path, screen: &Screen, prints: &trex::byte_simd::Prints, text: bool, most_places: f64) {
    let found = match device.find(path, prints) {
        Ok(Some(found)) => found,
        Ok(None) => return,
        Err(why) => {
            trex::trace::rung("grep", "the device could not take it", why.len());
            return;
        }
    };
    let share = found.places.share_set();
    learn_route(tell, path, prints, share);
    if share > most_places || !(text || found.first_nul.is_none()) {
        return;
    }
    let len = found.bytes.len();
    match screen.set(Ahead { places: found.places, feeds: Arc::clone(&found.cuts.feeds), bytes: Box::new(found.bytes), whole_lines: false }) {
        Ok(()) => trex::trace::rung("grep", "the device's places ahead of the cores", len),
        // The file's sketch set it first.
        Err(_sketched_first) => {}
    }
}

/// Search the file at `source` beside the device, on the resident's answering
/// thread. A search that streams rings the device to set the file's places ahead
/// of its pieces and runs on the cores at once, never waiting on the device; any
/// other search goes by the device's places over the whole file where the file is
/// on the device and they are rare. `None` leaves the file to the cores.
#[cfg(feature = "gpu")]
fn search_held(run: &Run<'_>, source: &Source, name: &[u8], out: &mut impl Write) -> Option<Result<Searched, String>> {
    let Source::File(path) = source else { return None };
    if streams(run)
        && let Some(scout) = run.search.scout()
    {
        // Where this pattern's places were rare in this file last time, waiting for
        // them reads the least; where the device now finds them too many, the
        // cores stream the file beside it after all.
        let path = absolute(path)?;
        if was_rare(&path, scout.prints())
            && let Some(searched) = search_on_device(run, source, name, out)
        {
            return Some(Ok(searched));
        }
        let screen = Arc::new(Screen::new());
        let text = run.opts.binary == Binary::Text;
        ring(DeviceAsk::Screen { files: vec![(path, Arc::clone(&screen))], prints: scout.prints().clone(), text, most_places: MOST_PLACES })?;
        return Some(search_on_cores(run, source, name, out, Some(&screen)));
    }
    search_on_device(run, source, name, out).map(Ok)
}

/// Search a chunk's files on the cores, from this thread, as a walk with no device
/// is searched, having rung the device to set ahead of each kept file's pieces
/// where a print can start in it. Answers whether it searched the chunk, which it
/// does only for a search that streams, on the resident's answering thread,
/// where the resident has a device.
#[cfg(feature = "gpu")]
fn search_beside_the_device(run: &Run<'_>, slots: &mut [Slot], search: &(impl Fn(&mut Slot, Option<&Screen>) + Sync)) -> bool {
    if !ANSWERING.get() || !streams(run) {
        return false;
    }
    let Some(scout) = run.search.scout() else { return false };
    let screens: Vec<Arc<Screen>> = slots.iter().map(|_slot| Arc::new(Screen::new())).collect();
    let mut files = Vec::new();
    for (slot, screen) in slots.iter().zip(&screens) {
        // A file whose route is another's gets no places from the device.
        if run.opts.route.is_some_and(|route| route != Route::DeviceAhead) {
            continue;
        }
        match &slot.found {
            Ok(Source::File(path)) => {
                if let Some(path) = absolute(path) {
                    files.push((path, Arc::clone(screen)));
                }
            }
            Ok(_not_a_file) => {}
            Err(_reported_in_order) => {}
        }
    }
    let text = run.opts.binary == Binary::Text;
    if ring(DeviceAsk::Screen { files, prints: scout.prints().clone(), text, most_places: MOST_PLACES_IN_A_WALK }).is_none() {
        return false;
    }
    crate::cli_files::across_cores(slots, crate::cli_files::FILE_NS, |at, slot| search(slot, Some(screens[at].as_ref())));
    true
}

/// Without the device every chunk is the cores'.
#[cfg(not(feature = "gpu"))]
fn search_beside_the_device(_run: &Run<'_>, _slots: &mut [Slot], _search: &(impl Fn(&mut Slot, Option<&Screen>) + Sync)) -> bool {
    false
}

/// Search one file, whole, or streamed across the cores where it is large, with
/// the device beside the cores on the thread that holds it, in the fixed order of
/// routes, or by the route `--route` names, which the trace names where it takes
/// the file. Where that route declines, the cores search the file.
fn search_file(run: &Run<'_>, source: &Source, name: &[u8], out: &mut impl Write, screen: Option<&Screen>) -> Result<Searched, String> {
    // Unless a switch says how binary input is read, each text in a part of a program
    // that was given by name is a line.
    if run.opts.binary == Binary::Reported
        && !run.opts.null_data
        && let Some(texts) = source.by_texts()
    {
        return search_texts(run, &texts, name, out);
    }
    if let Some(select) = run.opts.window {
        // A window is of the text inside a compressed file, and of each input in an
        // archive.
        if run.opens
            && let Source::File(path) = source
        {
            let mut head = [0; 512];
            let read = std::fs::File::open(path).and_then(|mut file| Ok((file.metadata()?.len(), read_whole(&mut file, &mut head)?)));
            let (size, came) = read.map_err(|e| format!("{}: {e}", String::from_utf8_lossy(name)))?;
            if run.opens_file(path, &head[..came]) {
                return Ok(Searched::a_container(path, size));
            }
        }
        return search_window(run, source, name, GROUPED_BEFORE.get(), out, select, None).map(|(searched, _nothing_beside)| searched);
    }
    // A kept file's sketch, its kept line feeds and the device's places all
    // read lines that end at line feeds, so under -z the cores read the file.
    if run.opts.null_data {
        return search_on_cores(run, source, name, out, None);
    }
    if let Some(route) = run.opts.route {
        if let Some(searched) = search_by(route, run, source, name, out, screen) {
            trex::trace::event(format_args!("{} took {route:?}", String::from_utf8_lossy(name)));
            return searched;
        }
        return search_on_cores(run, source, name, out, None);
    }
    if let Source::File(path) = source
        && let Some(searched) = sketched_absent(run, path, name, out)
    {
        return Ok(searched);
    }
    if let Source::File(path) = source
        && let Some(searched) = sketched_whole(run, path, name, out, Meet::Alone)
    {
        return Ok(searched);
    }
    // A kept file named alone whose pattern's places were rare in it last time
    // reads the least by waiting for the device's places, ahead of its sketch,
    // where the search keeps case: over a kept 94 MB file named alone the device
    // took 11.2 ms for two words where the sketch took 12.2, and 14.3 ms for a
    // word under -i where the sketch took 12.3.
    #[cfg(feature = "gpu")]
    if screen.is_none()
        && !run.opts.fold
        && ANSWERING.get()
        && let Source::File(path) = source
        && streams(run)
        && let Some(scout) = run.search.scout()
        && absolute(path).is_some_and(|key| was_rare(&key, scout.prints()))
        && let Some(searched) = search_on_device(run, source, name, out)
    {
        return Ok(searched);
    }
    if let Source::File(path) = source
        && let Some(ahead) = sketched_ahead(run, path, Meet::Alone)
    {
        let own = Screen::new();
        let screen = match screen {
            Some(walked) => walked,
            None => &own,
        };
        let len = ahead.bytes.len();
        match screen.set(ahead) {
            Ok(()) => trex::trace::rung("grep", "the sketch's slots ahead of the cores", len),
            // The device's places came first.
            Err(_placed_first) => {}
        }
        return search_on_cores(run, source, name, out, Some(screen));
    }
    #[cfg(feature = "gpu")]
    if ANSWERING.get()
        && let Some(searched) = search_held(run, source, name, out)
    {
        return searched;
    }
    search_on_cores(run, source, name, out, screen)
}

/// The words of which every match of a `-w` search has one at some place, a
/// whole run of word characters equal to one of them, for a kept file's word
/// reading to test: the hashes under which the reading keeps runs, and the words
/// as a trigram sketch takes them where it places every spelling of each.
struct WordClause {
    hashes: Vec<u64>,
    texts: Option<Vec<Vec<u8>>>,
}

impl WordClause {
    /// The clause of `word`, a literal kept to whole words and compared as
    /// written, where every character of it is a word character.
    fn of_literal(word: &[u8]) -> Option<WordClause> {
        let hash = trex::lattice::words::word_hash(word)?;
        Some(WordClause { hashes: vec![hash], texts: Some(vec![word.to_vec()]) })
    }

    /// The clause of a search the split reads with grep's own word test: of the
    /// places of its matches, the one whose shortest word is longest, the
    /// likeliest to be rare.
    fn of_split(split: &trex::split::Split) -> Option<WordClause> {
        let place = split.whole_words()?.into_iter().max_by_key(|any| any.iter().map(|(word, _placed)| word.len()).fold(usize::MAX, usize::min))?;
        let hashes = place.iter().map(|(word, _placed)| trex::lattice::words::word_hash(word.as_bytes())).collect::<Option<Vec<u64>>>()?;
        let texts = place.iter().all(|(_word, placed)| *placed).then(|| place.into_iter().map(|(word, _placed)| word.into_bytes()).collect());
        Some(WordClause { hashes, texts })
    }
}

/// What a search wants from a kept file's sketch: byte runs, one of which every
/// match has, for its trigrams to place, with a `-w` search's words for the
/// file's word reading to test; or the tokens a token pattern requires, for its
/// token reading to test, with the literal texts among them for its trigrams to
/// place.
enum SketchAsk<'s> {
    Bytes(Option<Vec<&'s [u8]>>, Option<&'s WordClause>),
    Tokens(&'s RequiredTokens, Vec<Vec<&'s str>>),
}

impl<'s> SketchAsk<'s> {
    /// What `search` asks, where it asks anything a sketch or a reading answers.
    fn of(search: &'s Searcher) -> Option<SketchAsk<'s>> {
        if let Some(required) = search.required_tokens() {
            return Some(SketchAsk::Tokens(required, search.placed_texts()));
        }
        match (search.required_runs(), search.word_clause()) {
            (None, None) => None,
            (runs, words) => Some(SketchAsk::Bytes(runs, words)),
        }
    }

    /// Whether the ask has something to meet the places with under `meet`: a
    /// token search's literal texts the sketch can place, or a `-w` search's
    /// words.
    fn meets(&self, meet: Meet) -> bool {
        match (self, meet) {
            (_, Meet::Alone) => true,
            (SketchAsk::Tokens(_, texts), Meet::Texts) => !texts.is_empty(),
            (SketchAsk::Bytes(_, words), Meet::Words) => words.is_some(),
            (SketchAsk::Tokens(..), Meet::Words) | (SketchAsk::Bytes(..), Meet::Texts) => false,
        }
    }

    /// The places `sketched` gives the ask under `meet`. Alone: every block of
    /// each slot in which a run can start by the trigrams, and for a token search
    /// of each chunk the token reading keeps where it is made. [`Meet::Texts`]: a
    /// token search's chunks met in one reading of the sketch with the slots the
    /// trigrams leave for its literal texts, the parts of the sketch of which the
    /// token reading keeps nothing left unread. [`Meet::Words`]: every block of
    /// each chunk in which a run of one of a `-w` search's words can start by the
    /// file's word reading, met with the slots the trigrams leave for those words
    /// where the sketch places every spelling of them. `None` where more than
    /// `most` of the slots are left in, and where the ask has nothing to read under
    /// `meet`.
    fn places(&self, sketched: &Sketched, most: f64, meet: Meet) -> Option<PlaceMap> {
        let kept = sketched.lattice.kept();
        match (self, meet) {
            (SketchAsk::Bytes(runs, _words), Meet::Alone) => kept.sketch()?.places_of_any(runs.as_ref()?, most),
            (SketchAsk::Bytes(_runs, Some(words)), Meet::Words) => {
                let reading = kept.words()?;
                let may_have = |read: &WordPresence| read.may_have_any(&words.hashes);
                match (&words.texts, kept.sketch()) {
                    (Some(texts), Some(sketch)) => {
                        // A word map that keeps every block narrows nothing, and the
                        // sketch is read alone. The map and the slots both keep a
                        // word where it starts, so they meet with no line between.
                        let by_words = chunk_places(reading, may_have, sketched.len, 1.0).filter(|places| places.share_set() < 1.0);
                        let clause: Vec<&[u8]> = texts.iter().map(Vec::as_slice).collect();
                        sketch.places_within(&[clause], by_words.as_ref(), &[], most)
                    }
                    (None, _) | (Some(_), None) => chunk_places(reading, may_have, sketched.len, most),
                }
            }
            (SketchAsk::Tokens(required, _texts), Meet::Alone) => chunk_places(kept.line_tokens()?, |read| required.may_match(read), sketched.len, most),
            (SketchAsk::Tokens(required, texts), Meet::Texts) => {
                let may_match = |read: &TokenPresence| required.may_match(read);
                let sketch = match kept.sketch() {
                    Some(sketch) if !texts.is_empty() => sketch,
                    Some(_) | None => return chunk_places(kept.line_tokens()?, may_match, sketched.len, most),
                };
                // A token reading that keeps every block narrows nothing, and the
                // sketch is read alone.
                let by_tokens = kept.line_tokens().and_then(|lines| chunk_places(lines, may_match, sketched.len, 1.0)).filter(|places| places.share_set() < 1.0);
                let clauses: Vec<Vec<&[u8]>> = texts.iter().map(|clause| clause.iter().map(|text| text.as_bytes()).collect()).collect();
                sketch.places_within(&clauses, by_tokens.as_ref(), &sketched.across, most)
            }
            (SketchAsk::Bytes(_, None), Meet::Words) | (SketchAsk::Bytes(..), Meet::Texts) | (SketchAsk::Tokens(..), Meet::Words) => None,
        }
    }

    /// What shows that no match can start in `sketched`, as the trace says it:
    /// the sketch, where it leaves no slot for a run; a `-w` search's word
    /// reading, where it leaves no chunk for the words, read from the top down
    /// and stopped at the first chunk left; or a token search's token reading,
    /// read the same way, and where it leaves a chunk, the search's places with
    /// its literal texts, as [`Self::places`] gives them. `None` where nothing
    /// shows it.
    fn absent(&self, sketched: &Sketched) -> Option<&'static str> {
        let kept = sketched.lattice.kept();
        match self {
            SketchAsk::Bytes(runs, words) => {
                if runs.as_ref().zip(kept.sketch()).is_some_and(|(runs, sketch)| sketch.places_of_any(runs, 0.0).is_some()) {
                    return Some("the sketch shows no line holds a match");
                }
                let none = (*words).zip(kept.words()).is_some_and(|(words, reading)| reading.first_chunk_where(|read| read.may_have_any(&words.hashes), |_chunk| true).is_none());
                none.then_some("the word reading shows no line has a match")
            }
            SketchAsk::Tokens(required, texts) => {
                if let Some(lines) = kept.line_tokens() {
                    if lines.first_chunk_where(|read| required.may_match(read), |_chunk| true).is_none() {
                        return Some("the token reading shows no line holds a match");
                    }
                    // A chunk is left, and without literal texts for the sketch to
                    // place nothing narrows it.
                    if texts.is_empty() {
                        return None;
                    }
                }
                self.places(sketched, 0.0, Meet::Texts).map(|_none_left| "the token reading shows no line holds a match")
            }
        }
    }
}

/// The places a kept file's reading of chunks gives a search: every block of
/// each chunk whose reading `keep` admits, found from the top of the reading
/// down, so a line starting in one, or a word, is read whole. `None` where more
/// than `most` of the chunks are kept.
fn chunk_places<C: Monoid>(reading: &Pyramid<C>, keep: impl Fn(&C) -> bool, len: u64, most: f64) -> Option<PlaceMap> {
    let kept = reading.chunks_where(keep);
    if kept.len() as f64 > reading.chunks() as f64 * most {
        return None;
    }
    let mut words = vec![0u32; reading.chunks()];
    for k in kept {
        words[k] = u32::MAX;
    }
    Some(PlaceMap::new(words, len as usize))
}



/// Whether every line that a search under `o` reads of the file from which
/// `sketched` was taken ends at a line feed: the file holds no NUL, or the search
/// reads it as text.
fn lines_end_at_feeds(sketched: &Sketched, o: &Options) -> bool {
    sketched.first_nul.is_none() || o.binary == Binary::Text
}

/// The report of the file at `path` where what the resident keeps of it as it
/// is now leaves no place in which any match could start, so no line of it has a
/// match: the report of a file with no line to select, made without reading
/// the file. `None` where the search selects lines that have no match, where it
/// decodes the file or the file's head marks an encoding to decode, or where
/// what is kept leaves a place in, which leaves the file to be searched.
fn sketched_absent(run: &Run<'_>, path: &Path, name: &[u8], out: &mut impl Write) -> Option<Searched> {
    let o = run.opts;
    if SKETCH_BELL.get().is_none() || o.invert || o.decode {
        return None;
    }
    let ask = SketchAsk::of(run.search)?;
    let sketched = sketched_now(run, path)?;
    let len = sketched.len;
    // A token reading reads lines that end at line feeds, and a NUL ends one too in
    // a search that reads the file as binary.
    if matches!(ask, SketchAsk::Tokens(..)) && !lines_end_at_feeds(&sketched, o) {
        return None;
    }
    let said = ask.absent(&sketched)?;
    if !o.own_bytes && sketched.marked {
        return None;
    }
    trex::trace::rung("grep", said, len as usize);
    let mut report = Report::new(run, name, Some(len), GROUPED_BEFORE.get(), out);
    report.whole(&[]);
    Some(report.finish())
}

/// The places the resident's sketch of the file at `path` sets ahead of the pieces
/// of a streamed search: where this process keeps a sketch of the file as it is
/// now, every match contains three bytes or more the sketch can place, the slots
/// in which those can start are few, and the file reads as text or holds no NUL. The
/// file is mapped for the ask. `meet` says what the places are met with: a
/// token search's literal texts placed by the sketch, or a `-w` search's words
/// by the file's word reading. `None` leaves the file to be searched as one
/// with no sketch is, which opens it again and says what fails.
fn sketched_ahead(run: &Run<'_>, path: &Path, meet: Meet) -> Option<Ahead> {
    if !streams(run) {
        return None;
    }
    sketched_places(run, path, meet)
}

/// A search that does not stream, or a token search, of the file at `path`, by
/// the places its sketch gives, as the device's whole read goes by its places:
/// each line holding a place read whole, through the file mapped for the ask,
/// the lines between counted from the sketch's line feeds, `meet` saying what the
/// places are met with, as for [`sketched_ahead`]. `None` under `-v`, which
/// selects the lines that contain no place, where the search decodes the file or
/// its head marks an encoding to decode, and where the sketch gives no places.
fn sketched_whole(run: &Run<'_>, path: &Path, name: &[u8], out: &mut impl Write, meet: Meet) -> Option<Searched> {
    let o = run.opts;
    // A token search reads the chunks its file's token reading keeps whether or
    // not it streams, this route first.
    if (streams(run) && run.search.required_tokens().is_none()) || o.invert || o.decode {
        return None;
    }
    let ahead = sketched_places(run, path, meet)?;
    let (encoding, mark) = Encoding::declared(&ahead.bytes[..ahead.bytes.len().min(4)]);
    if !o.own_bytes && mark > 0 && encoding != Encoding::Utf8 {
        return None;
    }
    let said = match (run.search.required_tokens(), meet) {
        (Some(_required), _meet) => "the token reading's chunks read whole",
        (None, Meet::Words) => "the word reading's chunks read whole",
        (None, Meet::Alone | Meet::Texts) => "the sketch's slots read whole",
    };
    trex::trace::rung("grep", said, ahead.bytes.len());
    let mut report = Report::new(run, name, Some(ahead.bytes.len() as u64), GROUPED_BEFORE.get(), out);
    report.places = Some(&ahead.places);
    report.whole_lines = true;
    report.feeds = Some(ahead.feeds.as_ref());
    report.whole_up_to(&ahead.bytes, None);
    Some(report.finish())
}

/// The sketch `run` reads of the file at `path`, where it was taken of the file
/// as it is now. `None` for a file that the run opens, whose own bytes it does not
/// search.
fn sketched_now(run: &Run<'_>, path: &Path) -> Option<Arc<Sketched>> {
    if run.sketches.is_empty() {
        return None;
    }
    let sketched = run.sketches.get(&absolute(path)?)?;
    let about = match std::fs::metadata(path) {
        Ok(about) => about,
        Err(_said_by_the_search) => return None,
    };
    let (len, modified) = stamp(&about);
    let is_current = sketched.len == len && sketched.modified == modified;
    (is_current && !run.opens_file(path, &sketched.head)).then(|| Arc::clone(sketched))
}

/// The places the resident's sketch of the file at `path` gives a search, with
/// the file mapped for the ask, as [`sketched_ahead`] sets them for a streamed
/// one and [`sketched_whole`] reads by them, met as `meet` says; `None` for a
/// search with nothing to meet them with.
fn sketched_places(run: &Run<'_>, path: &Path, meet: Meet) -> Option<Ahead> {
    SKETCH_BELL.get()?;
    let ask = SketchAsk::of(run.search)?;
    if !ask.meets(meet) {
        return None;
    }
    let sketched = sketched_now(run, path)?;
    let len = sketched.len;
    if !lines_end_at_feeds(&sketched, run.opts) {
        return None;
    }
    let places = ask.places(&sketched, MOST_SKETCHED, meet)?;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(_said_by_the_search) => return None,
    };
    // SAFETY: the file is mapped for the length of the ask, as the device's files
    // are.
    let bytes = match unsafe { memmap2::Mmap::map(&file) } {
        Ok(bytes) => bytes,
        Err(_streamed_instead) => return None,
    };
    if bytes.len() as u64 != len {
        return None;
    }
    let feeds = Arc::clone(sketched.lattice.kept().feeds()?);
    Some(Ahead { places, feeds, bytes: Box::new(bytes), whole_lines: true })
}

/// The places of the matches the split finds in the kept file at `path`, with
/// the file mapped for the ask: by the column over the file's tokens where
/// `route` is [`Route::Column`], and by the walk of every token where it is
/// [`Route::Walk`]. The tokens and the column are read from the file's lattice,
/// made on the first ask and kept there where they fit the memory limit, and a
/// match's line is read whole and searched as any line is, so what prints is
/// what the search prints by any route. `None` where the search is not a raw
/// search the split reads, by the column for a run of words, where the resident
/// no longer keeps the file as it is now, where its lines do not all end at line
/// feeds, where its head marks an encoding the search decodes or the search
/// decodes it, and under `-v`, which selects the lines that contain no match.
fn split_places(run: &Run<'_>, path: &Path, route: Route) -> Option<Ahead> {
    SKETCH_BELL.get()?;
    let o = run.opts;
    if o.invert || o.decode {
        return None;
    }
    let split = run.search.split()?;
    let by_column = route == Route::Column;
    if by_column && !split.one_word() {
        return None;
    }
    let sketched = sketched_now(run, path)?;
    if !lines_end_at_feeds(&sketched, o) || (!o.own_bytes && sketched.marked) {
        return None;
    }
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(_said_by_the_search) => return None,
    };
    // SAFETY: the file is mapped for the length of the ask, as a sketched file's
    // places are read.
    let bytes = match unsafe { memmap2::Mmap::map(&file) } {
        Ok(bytes) => bytes,
        Err(_searched_another_way) => return None,
    };
    if bytes.len() as u64 != sketched.len {
        return None;
    }
    let places = {
        let input = trex::lattice::Input::with(&bytes, Arc::clone(&sketched.lattice));
        let read = input.read();
        let spans = if by_column { split.spans_by_column(&bytes, read.tokens(), read.column())? } else { split.spans(&bytes, read.tokens()) };
        let mut words = vec![0u32; bytes.len().div_ceil(PlaceMap::SLOT_BYTES)];
        for span in &spans {
            let block = span.start as usize / PlaceMap::BLOCK_BYTES;
            words[block / 32] |= 1 << (block % 32);
        }
        PlaceMap::new(words, bytes.len())
    };
    let feeds = Arc::clone(sketched.lattice.kept().feeds()?);
    Some(Ahead { places, feeds, bytes: Box::new(bytes), whole_lines: true })
}

/// Search the file at `source` by the places of the matches the split finds in
/// it ([`split_places`]): a streamed search with them set ahead of its pieces, in
/// a walk's `screen` where it has one, and any other search through the file
/// mapped, each line holding a place read whole and the lines between counted
/// from the file's line feeds. `None` where the split gives no places, and where
/// a walk's screen has the device's places already.
fn search_by_split(route: Route, run: &Run<'_>, source: &Source, name: &[u8], out: &mut impl Write, screen: Option<&Screen>) -> Option<Result<Searched, String>> {
    let Source::File(path) = source else { return None };
    let ahead = split_places(run, path, route)?;
    let len = ahead.bytes.len();
    let said = if route == Route::Column { "the split's column over the file's tokens" } else { "the split's walk of the file's tokens" };
    if streams(run) {
        let own = Screen::new();
        let screen = match screen {
            Some(walked) => walked,
            None => &own,
        };
        if let Err(_placed_first) = screen.set(ahead) {
            return None;
        }
        trex::trace::rung("grep", said, len);
        return Some(search_on_cores(run, source, name, out, Some(screen)));
    }
    trex::trace::rung("grep", said, len);
    let mut report = Report::new(run, name, Some(len as u64), GROUPED_BEFORE.get(), out);
    report.places = Some(&ahead.places);
    report.whole_lines = true;
    report.feeds = Some(ahead.feeds.as_ref());
    report.whole_up_to(&ahead.bytes, None);
    Some(Ok(report.finish()))
}

// A sketch and a reading stamp a file alike: its length, and when it was last
// written, each case without a write time said in the trace.
use trex::route_table::stamp;

/// Search one file on the cores, whole, or streamed across them where it is
/// large, the device's places ahead of the pieces where `screen` gets them.
fn search_on_cores(run: &Run<'_>, source: &Source, name: &[u8], out: &mut impl Write, screen: Option<&Screen>) -> Result<Searched, String> {
    let failed = |e: String| format!("{}: {e}", String::from_utf8_lossy(name));
    if let Source::File(path) = source {
        let file = std::fs::File::open(path).map_err(|e| failed(e.to_string()))?;
        if let Some(searched) = search_streamed(run, &file, path, name, out, screen) {
            return searched;
        }
        return search_whole_file(run, file, path, name, out);
    }
    let raw = trex::files::read_bytes(source).map_err(failed)?;
    search_read(run, Some(source), &raw, name, out)
}

/// Search the file at `path`, open as `file`, read whole.
fn search_whole_file(run: &Run<'_>, file: std::fs::File, path: &Path, name: &[u8], out: &mut impl Write) -> Result<Searched, String> {
    let raw = trex::files::read_file(file).map_err(|e| format!("{}: {e}", String::from_utf8_lossy(name)))?;
    if run.opens_file(path, &raw) {
        return Ok(Searched::a_container(path, raw.len() as u64));
    }
    note_for_the_device(run, path, raw.len() as u64);
    note_for_the_sketches(run, path, raw.len() as u64);
    search_read(run, None, &raw, name, out)
}

/// Search the window `select` names of `source`, its lines and offsets
/// numbered as in the whole input; `used` says an input before it printed a
/// group. Where that finds nothing, `beside` searches the same window.
fn search_window(
    run: &Run<'_>,
    source: &Source,
    name: &[u8],
    used: bool,
    out: &mut impl Write,
    select: Select,
    beside: Option<&Run<'_>>,
) -> Result<(Searched, Option<KeptInput>), String> {
    let (part, before) = read_window(run, source, name, select)?;
    let size = Some(part.input_len as u64);
    let mut report = Report::new(run, name, size, used, out);
    (report.number, report.offset) = before;
    report.read(source, &part.text);
    let kept = beside.filter(|_texts| !report.has_match()).map(|texts| {
        let mut lines = Vec::new();
        let mut report = Report::new(texts, name, size, false, &mut lines);
        (report.number, report.offset) = before;
        report.read(source, &part.text);
        let searched = report.finish();
        KeptInput { lines, searched }
    });
    Ok((report.finish(), kept))
}

/// The window `select` of `source`, and how many lines and bytes of the input come
/// before it.
fn read_window(run: &Run<'_>, source: &Source, name: &[u8], select: Select) -> Result<(crate::cli_window::Part, (u64, u64)), String> {
    let asked = trex::window::Asked { numbers: true, offsets: true, binary: true, undecoded: run.opts.own_bytes, ..trex::window::Asked::default() };
    let shown = String::from_utf8_lossy(name);
    let part = crate::cli_window::read_part(source, Some(select), &trex::records::RecordUnit::Line, asked).map_err(|why| format!("{shown}: {why}"))?;
    let (Some(lines_before), Some(bytes_before)) = (part.line_base, part.byte_base) else {
        return Err(format!("{shown}: the window's position in the input was not counted"));
    };
    run.read_more(part.text.len() as u64);
    Ok((part, (lines_before as u64, bytes_before as u64)))
}

/// Search `texts`, a binary part of a program with each of its texts on a line, as
/// [`Source::by_texts`] gives it, or the window of it that the run names. A text prints
/// with its control characters as escapes.
fn search_texts(run: &Run<'_>, texts: &Source, name: &[u8], out: &mut impl Write) -> Result<Searched, String> {
    let (part, before) = read_window(run, texts, name, run.opts.window.unwrap_or(Select::WHOLE))?;
    let mut report = Report::new(run, name, Some(part.input_len as u64), GROUPED_BEFORE.get(), out);
    (report.number, report.offset) = before;
    report.escapes = true;
    report.read(texts, &part.text);
    Ok(report.finish())
}

/// Search `raw`, an input read whole, which is `member` where a container has it.
fn search_read(run: &Run<'_>, member: Option<&Source>, raw: &[u8], name: &[u8], out: &mut impl Write) -> Result<Searched, String> {
    run.read_more(raw.len() as u64);
    let text = text_of(run.opts, raw);
    let mut report = Report::new(run, name, Some(raw.len() as u64), GROUPED_BEFORE.get(), out);
    match member {
        Some(member) => report.read(member, &text),
        None => report.whole(&text),
    }
    Ok(report.finish())
}

/// Search the file at `source` by `route` alone, `screen` the places for which a
/// walk rang the device: `None` where the route is not open to the search, which leaves
/// the file to be searched another way.
fn search_by(route: Route, run: &Run<'_>, source: &Source, name: &[u8], out: &mut impl Write, screen: Option<&Screen>) -> Option<Result<Searched, String>> {
    let Source::File(path) = source else { return None };
    match route {
        Route::Unread => sketched_absent(run, path, name, out).map(Ok),
        Route::SketchWhole | Route::SketchTextsWhole | Route::SketchWordsWhole => sketched_whole(run, path, name, out, route.meet()).map(Ok),
        Route::SketchAhead | Route::SketchTextsAhead | Route::SketchWordsAhead => {
            let ahead = sketched_ahead(run, path, route.meet())?;
            let own = Screen::new();
            let screen = match screen {
                Some(walked) => walked,
                None => &own,
            };
            match screen.set(ahead) {
                Ok(()) => Some(search_on_cores(run, source, name, out, Some(screen))),
                Err(_placed_first) => None,
            }
        }
        Route::DeviceFirst => search_device_first(run, source, name, out),
        Route::DeviceAhead => search_device_ahead(run, source, name, out, screen),
        Route::Streamed => {
            let file = match std::fs::File::open(path) {
                Ok(file) => file,
                Err(_said_by_the_cores) => return None,
            };
            search_streamed(run, &file, path, name, out, None)
        }
        Route::Whole => {
            let file = match std::fs::File::open(path) {
                Ok(file) => file,
                Err(_said_by_the_cores) => return None,
            };
            Some(search_whole_file(run, file, path, name, out))
        }
        Route::Walk | Route::Column => search_by_split(route, run, source, name, out, screen),
    }
}

/// [`search_on_device`], on the resident's answering thread, which waits for
/// the device.
#[cfg(feature = "gpu")]
fn search_device_first(run: &Run<'_>, source: &Source, name: &[u8], out: &mut impl Write) -> Option<Result<Searched, String>> {
    if !ANSWERING.get() {
        return None;
    }
    search_on_device(run, source, name, out).map(Ok)
}

/// Without the device no search goes by its places.
#[cfg(not(feature = "gpu"))]
fn search_device_first(_run: &Run<'_>, _source: &Source, _name: &[u8], _out: &mut impl Write) -> Option<Result<Searched, String>> {
    None
}

/// A streamed search of the file at `source` with the device's places set ahead
/// of its pieces: in a walk's `screen`, for which the walk rang the device, or in
/// one rung here on the resident's answering thread.
#[cfg(feature = "gpu")]
fn search_device_ahead(run: &Run<'_>, source: &Source, name: &[u8], out: &mut impl Write, screen: Option<&Screen>) -> Option<Result<Searched, String>> {
    if !streams(run) {
        return None;
    }
    if let Some(walked) = screen {
        return Some(search_on_cores(run, source, name, out, Some(walked)));
    }
    let Source::File(path) = source else { return None };
    if !ANSWERING.get() {
        return None;
    }
    let scout = run.search.scout()?;
    let own = Arc::new(Screen::new());
    let text = run.opts.binary == Binary::Text;
    ring(DeviceAsk::Screen { files: vec![(absolute(path)?, Arc::clone(&own))], prints: scout.prints().clone(), text, most_places: MOST_PLACES })?;
    Some(search_on_cores(run, source, name, out, Some(&own)))
}

/// Without the device no search has its places ahead.
#[cfg(not(feature = "gpu"))]
fn search_device_ahead(_run: &Run<'_>, _source: &Source, _name: &[u8], _out: &mut impl Write, _screen: Option<&Screen>) -> Option<Result<Searched, String>> {
    None
}

/// Search the standard input as it arrives, so a followed pipe prints each
/// line as it comes. A regular file redirected in is read a whole read at a
/// time, as GNU grep's reads of one come back whole, so its reads start where a
/// named file's do whatever an earlier look at the input took in; a pipe's
/// reads are taken as they come, and the lines each read gives reach the output
/// before the next one waits. `used` says an input before it printed a group. As
/// long as the search finds nothing, `beside` searches the same bytes, and where
/// the input ends without a match, what that found is given too.
fn search_stream(
    run: &Run<'_>,
    input: &mut impl Read,
    name: &[u8],
    used: bool,
    out: &mut impl Write,
    beside: Option<&Run<'_>>,
) -> Result<(Searched, Option<KeptInput>), String> {
    let o = run.opts;
    let mut report = Report::new(run, name, None, used, out);
    let mut lines = Vec::new();
    // The search for the texts as typed goes on until the patterns have a match,
    // and reads no further than it needs to.
    let mut texts = beside.map(|texts| (Report::new(texts, name, None, false, &mut lines), false));
    let mut chunk = vec![0u8; read_size()];
    let mut held: Vec<u8> = Vec::new();
    let mut decoder: Option<Incremental> = None;
    let mut opened = false;
    let mut finished = false;
    let whole_reads = standard_input_is_a_file();
    loop {
        let came = if whole_reads { read_whole(input, &mut chunk) } else { input.read(&mut chunk) };
        let n = came.map_err(|e| format!("{}: {e}", String::from_utf8_lossy(name)))?;
        if n == 0 {
            break;
        }
        if !opened {
            opened = true;
            let (encoding, mark) = Encoding::declared(&chunk[..n]);
            if !o.own_bytes && (o.decode || (mark > 0 && encoding != Encoding::Utf8)) {
                decoder = Some(Incremental::from_start());
            }
        }
        match &mut decoder {
            Some(decoder) => held.extend(decoder.decode(&chunk[..n])),
            None => held.extend_from_slice(&chunk[..n]),
        }
        if !report.nul_ends_lines && !o.null_data && o.binary != Binary::Text && held.contains(&0) {
            if let Some((texts, _done)) = &mut texts {
                texts.turn_binary();
            }
            if !report.turn_binary() {
                finished = true;
                break;
            }
        }
        let (eol, nul_too) = (o.line_end(), report.nul_ends_lines);
        if let Some(cut) = held.iter().rposition(|&b| b == eol || (nul_too && b == 0)) {
            finished = report.lines(&held[..=cut]);
            texts = read_beside(&report, texts, &held[..=cut]);
            if finished {
                break;
            }
            held.drain(..=cut);
            if !whole_reads {
                report.flush();
            }
        }
    }
    if !finished {
        if let Some(decoder) = &mut decoder {
            held.extend(decoder.finish());
        }
        report.lines(&held);
        texts = read_beside(&report, texts, &held);
    }
    // A search that ends before the input does cannot say that the patterns have
    // no match in it.
    let of_texts = texts.filter(|_texts| !finished).map(|(texts, _done)| texts.finish());
    let kept = of_texts.map(|searched| KeptInput { lines, searched });
    Ok((report.finish(), kept))
}

/// The search `texts` beside `report`, with whether it reads no more, once both
/// have read `bytes`. `None` where the patterns have a match.
fn read_beside<'r, W: Write>(report: &Report<'_, W>, texts: Option<(Report<'r, Vec<u8>>, bool)>, bytes: &[u8]) -> Option<(Report<'r, Vec<u8>>, bool)> {
    let (mut texts, done) = texts.filter(|_texts| !report.has_match())?;
    let done = done || texts.lines(bytes);
    Some((texts, done))
}

/// The standard input as an earlier search read it for the texts as typed, since
/// it can be read only once: the lines printed, and what the search came to.
struct KeptInput {
    lines: Vec<u8>,
    searched: Searched,
}

/// The name a report gives `path`: as named on the command line, or under the
/// directory from which it was walked, with grep's slashes. A walk of the current
/// folder with no path named gives names with no folder at all.
pub(crate) fn shown_name(path: &Path, operands: &[String]) -> String {
    let shown = path.to_string_lossy().into_owned();
    if operands.is_empty() {
        return match path.strip_prefix(".") {
            Ok(under) => slashes(under),
            Err(_outside) => shown,
        };
    }
    for operand in operands {
        match path.strip_prefix(operand) {
            Ok(under) if under.as_os_str().is_empty() => return operand.clone(),
            Ok(under) => return format!("{}/{}", operand.trim_end_matches(['/', '\\']), slashes(under)),
            Err(_another_operand) => {}
        }
    }
    shown
}

/// The name a report gives `source`: that of a file is [`shown_name`]'s, and an input
/// inside a container has its path there after the name of the container.
pub(crate) fn shown_source(source: &Source, operands: &[String]) -> String {
    match source {
        Source::Stdin => source.name(),
        Source::File(path) => shown_name(path, operands),
        Source::Member { container, path, .. } if path.is_empty() => shown_name(container, operands),
        Source::Member { container, path, .. } => format!("{}/{path}", shown_name(container, operands)),
    }
}

/// The walks of a table of the one search over `paths`, in their order: the files
/// given by name open as containers of every kind, and of the files in a folder only
/// archives and compressed files do, as in a search that prints lines.
pub(crate) fn walks_of(paths: &[String], options: &WalkOptions) -> Vec<Walk> {
    let is_folder = |path: &String| Path::new(path).is_dir();
    let groups = paths.chunk_by(|one, next| is_folder(one) == is_folder(next));
    groups
        .map(|group| {
            let archives_only = options.archives_only || group.first().is_some_and(is_folder);
            Walk::new(group, &WalkOptions { archives_only, ..options.clone() })
        })
        .collect()
}

/// `path` with `/` between its parts.
fn slashes(path: &Path) -> String {
    let parts: Vec<_> = path.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
    parts.join("/")
}

/// Of `operands`, those the options read, and what they refuse: a directory
/// dropped by `-d skip` or refused by `-d read`, and a named file `--include` or
/// `--exclude` drops.
fn operands_read(o: &Options, operands: &[String]) -> Result<(Vec<String>, Vec<String>), String> {
    let mut filter = ignore::overrides::OverrideBuilder::new(".");
    for glob in &o.globs {
        filter.add(glob).map_err(|e| format!("glob {glob:?}: {e}"))?;
    }
    let filter = filter.build().map_err(|e| format!("globs: {e}"))?;
    let (mut kept, mut refused) = (Vec::new(), Vec::new());
    for operand in operands {
        let path = Path::new(operand);
        if path.is_dir() {
            match o.directories {
                Directories::Walk => kept.push(operand.clone()),
                Directories::Skip => {}
                Directories::Read => refused.push(format!("{operand}: Is a directory")),
            }
        } else if operand == "-" || !path.file_name().is_some_and(|name| filter.matched(name, false).is_ignore()) {
            kept.push(operand.clone());
        }
    }
    Ok((kept, refused))
}

/// One file's slot in a chunk: what came of searching it.
struct Slot {
    found: Result<Source, String>,
    name: Vec<u8>,
    output: Vec<u8>,
    result: Option<Result<Searched, String>>,
    /// The inputs inside the file and the errors met, once the run has opened it.
    opened: Option<(Vec<Source>, Vec<String>)>,
}

impl Slot {
    /// The file, where the run opens it. A file whose search failed is not opened, and
    /// its error is reported in its place.
    fn container(&self) -> Option<&Container> {
        if let Some(Ok(searched)) = &self.result { searched.container.as_ref() } else { None }
    }
}

/// What searching came to.
#[derive(Default)]
struct Tally {
    selected: bool,
    /// A line has a match, which `-v` does not select.
    matched: bool,
    /// What the search beside this one, or before it, found in the standard input
    /// for the texts as typed.
    kept: Option<KeptInput>,
    grouped: bool,
    failed: bool,
    /// Whether what there is to say waits in `told` and is not said at once. A
    /// resident hands it to its asker; the searches that settle a tie leave it,
    /// since the run says the same.
    holds_messages: bool,
    /// What there is to say, under `holds_messages`.
    told: Vec<String>,
    /// The start of a resident the run began, which it waits for before it exits.
    starting: Option<std::thread::JoinHandle<io::Result<()>>>,
}

impl Tally {
    /// Take what searching the input `name` came to. A binary file that matches
    /// is said so after what it printed, `out` flushed first, as GNU grep 3.12
    /// says it on its standard error whatever -s asks.
    fn add(&mut self, result: Result<Searched, String>, name: &[u8], out: &mut Output<'_>, o: &Options) {
        match result {
            Ok(searched) => {
                self.selected |= searched.selected;
                self.matched |= searched.matched;
                self.grouped |= searched.grouped;
                if searched.binary {
                    if let Err(e) = out.flush() {
                        write_failed(&e);
                    }
                    self.say(format!("{}: {}: binary file matches", o.command, String::from_utf8_lossy(name)));
                }
            }
            Err(why) => self.fail(&why, o),
        }
    }

    fn fail(&mut self, why: &str, o: &Options) {
        self.failed = true;
        if !o.no_messages {
            self.say(format!("{}: {why}", o.command));
        }
    }

    fn say(&mut self, text: String) {
        if self.holds_messages {
            self.told.push(text);
        } else {
            eprintln!("{text}");
        }
    }

    /// The exit status under `o`.
    fn status(&self, o: &Options) -> u8 {
        if o.quiet && self.selected {
            0
        } else if self.failed {
            2
        } else {
            u8::from(!self.selected)
        }
    }
}

/// What separates a file's first group from the group of a file before it.
fn parting(run: &Run<'_>) -> Vec<u8> {
    let mut text = Vec::new();
    if let Some(separator) = &run.opts.group_separator {
        let mut report = Report::new(run, b"", None, false, &mut text);
        report.painted(|c| c.separator.as_str(), separator);
        report.put(b"\n");
    }
    text
}

/// Open the first of `slots`, a file that the run opens, and across the cores with it
/// the next ones that it opens too, as many as take [`OPENED_TOGETHER`] bytes on the
/// disk with it.
fn open_containers(run: &Run<'_>, slots: &mut [Slot]) {
    let mut bytes = 0;
    let mut together: Vec<&mut Slot> = Vec::new();
    for slot in slots {
        let Some(container) = slot.container() else { continue };
        bytes += container.size;
        if !together.is_empty() && bytes > OPENED_TOGETHER {
            break;
        }
        together.push(slot);
    }
    crate::cli_files::across_cores(&mut together, crate::cli_files::FILE_NS, |_at, slot| {
        let opened = slot.container().map(|container| run.opened(&container.path, &slot.name));
        slot.opened = opened;
    });
}

/// Search `inputs`, what a file that the run opened has inside it. `errors` says what
/// could not be read there.
fn search_opened(run: &Run<'_>, inputs: Vec<Source>, errors: &[String], operands: &[String], out: &mut Output<'_>, tally: &mut Tally) {
    for why in errors {
        tally.fail(why, run.opts);
    }
    // A file that is no container after all is searched as it is.
    let as_it_is = matches!(inputs.as_slice(), [Source::File(_)]).then(|| run.opening_none());
    let run = as_it_is.as_ref().unwrap_or(run);
    let mut inputs = inputs.into_iter().map(Ok);
    loop {
        let batch: Vec<_> = inputs.by_ref().take(CHUNK).collect();
        if batch.is_empty() || (run.opts.quiet && tally.selected) {
            return;
        }
        search_chunk(run, batch, operands, out, tally);
    }
}

/// Search one chunk of a walk across the cores and print its reports in order.
/// A chunk of more than one file is a walk's, each file searched beside the others.
/// The inputs inside a file that the run opens are searched in the file's place.
fn search_chunk(run: &Run<'_>, found: Vec<Result<Source, String>>, operands: &[String], out: &mut Output<'_>, tally: &mut Tally) {
    let mut slots: Vec<Slot> = found
        .into_iter()
        .map(|found| {
            let name = match &found {
                Ok(Source::Stdin) => run.opts.label.clone().into_bytes(),
                Ok(source) => shown_source(source, operands).into_bytes(),
                Err(_reported_in_order) => Vec::new(),
            };
            Slot { found, name, output: Vec::new(), result: None, opened: None }
        })
        .collect();
    let search = |slot: &mut Slot, screen: Option<&Screen>| match &slot.found {
        Ok(source @ (Source::File(_) | Source::Member { .. })) => {
            slot.result = Some(search_file(run, source, &slot.name, &mut slot.output, screen));
        }
        Ok(Source::Stdin) => {}
        Err(_reported_in_order) => {}
    };
    // No other file's report waits on the report of a file searched alone, so a
    // run with no resident writes the lines it prints to the output as it makes
    // them. A report that prints no line is a line long and is kept like any
    // other, and one of which `--last` prints a part is kept until it is whole. A
    // resident keeps every report until its file is done.
    let prints_lines = !(run.opts.count || run.opts.stops_at_first() || run.opts.last.is_some());
    let written_as_made = match slots.as_slice() {
        [only] if !run.warm && prints_lines => match &only.found {
            Ok(source @ (Source::File(_) | Source::Member { .. })) => Some((source, only)),
            Ok(Source::Stdin) => None,
            Err(_reported_in_order) => None,
        },
        _several_or_a_residents => None,
    };
    if let Some((source, only)) = written_as_made {
        GROUPED_BEFORE.set(tally.grouped);
        // The report goes through a buffer of this search's own, so a line it
        // prints is copied there with no call into `out`, which is handed
        // the buffer's contents each time it fills.
        let mut made = io::BufWriter::with_capacity(OUTPUT_BUFFER, &mut *out);
        let searched = search_file(run, source, &only.name, &mut made, None);
        GROUPED_BEFORE.set(false);
        if let Err(e) = made.into_inner() {
            write_failed(e.error());
        }
        if run.flush_each
            && let Err(e) = out.flush()
        {
            write_failed(&e);
        }
        if !searched.as_ref().is_ok_and(|searched| searched.container.is_some()) {
            tally.add(searched, &only.name, out, run.opts);
            return;
        }
        slots[0].result = Some(searched);
    } else if let [only] = slots.as_mut_slice() {
        // One file has nothing to share out, and starting the pool costs more than
        // most files take to search.
        search(only, None);
    } else if !search_beside_the_device(run, &mut slots, &search) {
        // In a resident whose device has some of the chunk's files, the device works
        // beside the cores.
        crate::cli_files::across_cores(&mut slots, crate::cli_files::FILE_NS, |_at, slot| search(slot, None));
    }
    let mut slots = slots.into_iter();
    loop {
        if slots.as_slice().first().is_some_and(|slot| slot.container().is_some() && slot.opened.is_none()) {
            if run.opts.quiet && tally.selected {
                return;
            }
            open_containers(run, slots.as_mut_slice());
        }
        let Some(slot) = slots.next() else { return };
        if let Some((inputs, errors)) = slot.opened {
            search_opened(run, inputs, &errors, operands, out, tally);
            continue;
        }
        // Only this loop knows a file before this one printed a group.
        let groups = matches!(&slot.result, Some(Ok(searched)) if searched.grouped);
        let parted = if groups && tally.grouped && run.opts.context_asked() { parting(run) } else { Vec::new() };
        if let Err(e) = out.write_all(&parted).and_then(|()| out.write_all(run.opts.shown(&slot.output))) {
            write_failed(&e);
        }
        if run.flush_each
            && let Err(e) = out.flush()
        {
            write_failed(&e);
        }
        match (slot.found, slot.result) {
            (Err(why), _) => tally.fail(&why, run.opts),
            (Ok(Source::Stdin), _) => {
                let searched = search_standard_input(run, &slot.name, tally.grouped, out, &mut tally.kept);
                tally.add(searched, &slot.name, out, run.opts);
            }
            (Ok(_searched), Some(result)) => tally.add(result, &slot.name, out, run.opts),
            (Ok(_searched), None) => unreachable!("every file in a chunk is searched"),
        }
    }
}

/// Search the standard input, `name` in the report, which goes to `out` as it is
/// made, or once it is whole where `--last` prints a part of it. `used` says that
/// an input before this one printed a group. The input can be read only once, so a
/// run whose patterns can give way to their texts as typed searches for those too:
/// `kept` takes what that finds, and the search for the texts prints it from there.
/// Under `-v` it takes only whether the input has the texts.
fn search_standard_input(run: &Run<'_>, name: &[u8], used: bool, out: &mut Output<'_>, kept: &mut Option<KeptInput>) -> Result<Searched, String> {
    if let Some(KeptInput { lines, searched }) = kept.take() {
        let parted = if used && searched.grouped && run.opts.context_asked() { parting(run) } else { Vec::new() };
        if let Err(e) = out.write_all(&parted).and_then(|()| out.write_all(run.opts.shown(&lines))) {
            write_failed(&e);
        }
        return Ok(searched);
    }
    let texts = run.opts.typed.as_ref().filter(|typed| !typed.searched).map(|typed| {
        let texts = run.opts.for_texts(typed);
        if run.opts.invert { texts.for_any_match() } else { texts }
    });
    let by_text = texts.as_ref().map(Searcher::of).transpose()?;
    let beside = texts.as_ref().zip(by_text.as_ref()).map(|(texts, search)| run.beside(texts, search));
    let search = |out: &mut Output<'_>| match run.opts.window {
        Some(select) => search_window(run, &Source::Stdin, name, used, out, select, beside.as_ref()),
        None => search_stream(run, &mut io::stdin().lock(), name, used, out, beside.as_ref()),
    };
    if run.opts.last.is_none() {
        let (searched, found) = search(out)?;
        *kept = found;
        return Ok(searched);
    }
    let mut report = Vec::new();
    let (searched, found) = search(&mut Output { out: Box::new(&mut report), console: false })?;
    *kept = found;
    if let Err(e) = out.write_all(run.opts.shown(&report)) {
        write_failed(&e);
    }
    Ok(searched)
}

/// The standard output of a run, or a resident's asker's. A Windows console takes
/// UTF-8 alone, so bytes that are not print there as text, each ill-formed part
/// U+FFFD.
struct Output<'w> {
    out: Box<dyn Write + 'w>,
    console: bool,
}

impl Output<'_> {
    /// This process's standard output, `terminal` saying whether it is one.
    fn standard(terminal: bool) -> Output<'static> {
        Output { out: Box::new(io::BufWriter::with_capacity(OUTPUT_BUFFER, io::stdout())), console: cfg!(windows) && terminal }
    }
}

impl Write for Output<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.console {
            self.out.write_all(String::from_utf8_lossy(bytes).as_bytes())?;
            Ok(bytes.len())
        } else {
            self.out.write(bytes)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Whether the standard input is read in place of files: a pipe or a
/// redirected file is, an empty one too, as grep reads it. A terminal, a
/// device such as NUL or /dev/null, and a closed handle are no input, and the
/// working folder is searched instead: a tool call runs with NUL.
fn input_is_waiting(input: &mut io::StdinLock<'_>) -> Result<bool, String> {
    is_a_pipe_or_a_file(input)
}

/// The type GetFileType gives a file on disk.
#[cfg(windows)]
const FILE_TYPE_DISK: u32 = 1;

/// The type GetFileType gives a pipe.
#[cfg(windows)]
const FILE_TYPE_PIPE: u32 = 3;

/// The type GetFileType gives `handle`, and none where it is null.
#[cfg(windows)]
fn handle_type(handle: std::os::windows::io::RawHandle) -> Option<u32> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileType(file: *mut std::ffi::c_void) -> u32;
    }
    if handle.is_null() {
        return None;
    }
    // SAFETY: GetFileType reads only the type of the handle it is given, and
    // answers FILE_TYPE_UNKNOWN for a handle that is invalid or closed.
    Some(unsafe { GetFileType(handle) })
}

/// Whether `input` is a pipe or a file on disk, by the handle's type.
#[cfg(windows)]
fn is_a_pipe_or_a_file(input: &io::StdinLock<'_>) -> Result<bool, String> {
    use std::os::windows::io::AsRawHandle;
    Ok(matches!(handle_type(input.as_raw_handle()), Some(FILE_TYPE_DISK | FILE_TYPE_PIPE)))
}

/// Whether `input` is a FIFO, a regular file or a socket, by the mode its
/// descriptor's fstat gives; a closed descriptor is none of them.
#[cfg(unix)]
fn is_a_pipe_or_a_file(input: &io::StdinLock<'_>) -> Result<bool, String> {
    use std::os::fd::AsRawFd;
    // SAFETY: a stat of zeros is a value fstat may write over.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: fstat writes the stat of the descriptor it is given into `stat`,
    // which lives through the call.
    if unsafe { libc::fstat(input.as_raw_fd(), &mut stat) } != 0 {
        let why = io::Error::last_os_error();
        if why.raw_os_error() == Some(libc::EBADF) {
            return Ok(false);
        }
        return Err(format!("standard input: {why}"));
    }
    let kind = stat.st_mode & libc::S_IFMT;
    Ok(kind == libc::S_IFIFO || kind == libc::S_IFREG || kind == libc::S_IFSOCK)
}

/// Whether `input` is anything but a terminal, where no handle type is read.
#[cfg(not(any(unix, windows)))]
fn is_a_pipe_or_a_file(input: &io::StdinLock<'_>) -> Result<bool, String> {
    Ok(!input.is_terminal())
}

/// Run `trex grep`.
pub(crate) fn run_grep(args: &[String]) -> ExitCode {
    let place = Place::here();
    let o = match parsed(args, &place) {
        Ok(Parsed::Run(o)) => o,
        Ok(Parsed::Said(text)) => {
            print!("{text}");
            return ExitCode::SUCCESS;
        }
        Ok(Parsed::Help) => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Err(why) => {
            eprintln!("trex grep: {why}");
            return ExitCode::from(2);
        }
    };
    if o.max_count == Some(0) {
        return ExitCode::from(1);
    }
    if let Some(status) = through_a_resident(args, &o, &place) {
        return ExitCode::from(status);
    }
    let search = match Searcher::of(&o) {
        Ok(search) => search,
        Err(why) => {
            eprintln!("trex grep: {why}");
            return ExitCode::from(2);
        }
    };
    if let Some(note) = search.note_before(&o, scan_reads_whole_files(&o)) {
        eprintln!("{note}");
    }
    let mut tally = match search_inputs(&o, &search, &place, Output::standard(place.terminal), Tally::default(), false) {
        Ok(tally) => tally,
        Err(why) => {
            eprintln!("trex grep: {why}");
            return ExitCode::from(2);
        }
    };
    leave_a_resident(tally.starting.take());
    if let Some(note) = search.note_after(&o, &tally, scan_reads_whole_files(&o)) {
        eprintln!("{note}");
    }
    ExitCode::from(tally.status(&o))
}

/// How whole files are read for the pattern of a trex grep run, as a note says it.
fn scan_reads_whole_files(o: &Options) -> &'static str {
    if o.tokens { "use trex scan" } else { "use trex scan --bytes" }
}

/// How the one search reads whole files, as a note says it.
const SPANS_READS_WHOLE_FILES: &str = "give --spans";

/// `trex PATTERN [FILE...]`, the one search: trex grep's switches and report,
/// each pattern read by trex's inference where no switch names a grammar (a
/// byte search in the raw search's syntax, a token pattern as -t reads one);
/// `-h` is help, as in every trex command. A run trex grep's fixed rule would
/// send to a resident, with none of the one search's own switches, asks a live
/// one to run it as trex grep's run does, and otherwise runs here. `--first N` and
/// `--last N` select lines, and `--lines A..B` is the window of each input
/// searched: where every operand names an existing path there is no pattern,
/// and the lines are trex head's, trex tail's or trex lines'; with a pattern,
/// `--first N` keeps a file's first N matching lines, as -m does, and
/// `--last N` its last N.
pub(crate) fn run_one_search(args: &[String]) -> ExitCode {
    let words = args;
    let (own, args) = match take_own(args) {
        Ok(taken) => taken,
        Err(why) => {
            eprintln!("trex: {why}");
            return ExitCode::from(2);
        }
    };
    let place = Place::here();
    let mut o = match parsed_as(&args, &place, Form::Bare) {
        Ok(Parsed::Run(o)) => o,
        Ok(Parsed::Said(text)) => {
            print!("{text}");
            return ExitCode::SUCCESS;
        }
        Ok(Parsed::Help) => {
            crate::print_usage();
            return ExitCode::SUCCESS;
        }
        Err(why) => {
            eprintln!("trex: {why}");
            return ExitCode::from(2);
        }
    };
    if let Some(code) = one_search_through_a_resident(words, &own, &o, &place) {
        return code;
    }
    o.window = own.window.as_ref().map(|(_range, select)| *select);
    if own.spans {
        return run_spans(&own, o);
    }
    if let Some((verb, key)) = &own.table {
        return run_table(&own, verb, key, o);
    }
    if (own.selection.is_some() || own.window.is_some())
        && let Some(operand) = &o.pattern_operand
        && std::iter::once(operand).chain(&o.operands).all(|path| trex::files::names_an_input(Path::new(path)))
    {
        return list_lines(&own, &o, operand);
    }
    if let Err(why) = select_lines(&own, &mut o) {
        eprintln!("trex: {why}");
        return ExitCode::from(2);
    }
    if o.grammar_named {
        if own.explain {
            eprintln!("{}", named_grammar(&o));
        }
    } else if let Err(why) = read_for_lines(&mut o, own.explain, &mut |note| eprintln!("{note}")) {
        eprintln!("trex: {why}");
        return ExitCode::from(2);
    }
    if o.max_count == Some(0) {
        return ExitCode::from(1);
    }
    match run_lines(&o, &place, &mut io::stdout(), false, &mut |note| eprintln!("{note}")) {
        Ok(status) => ExitCode::from(status),
        Err(why) => {
            eprintln!("trex: {why}");
            ExitCode::from(2)
        }
    }
}

/// Write the lines that the one search `o` finds to `out`. Where the patterns
/// find nothing in the input and their texts as typed are in it, the lines are
/// those with the texts, after a message that says so. `say` takes the messages. A
/// resident, `warm`, hands them to its asker after the lines. Gives the exit
/// status, and an error where the patterns cannot be searched for.
fn run_lines(o: &Options, place: &Place, out: &mut dyn Write, warm: bool, say: &mut dyn FnMut(String)) -> Result<u8, String> {
    let search = Searcher::of(o)?;
    if let Some(note) = search.note_before(o, SPANS_READS_WHOLE_FILES) {
        say(note);
    }
    let refused = o.typed.as_ref().map_or(&[][..], |typed| &typed.refused);
    let typed = o.typed.as_ref().filter(|typed| !typed.searched);
    let texts = typed.map(|typed| o.for_texts(typed));
    // -v prints the lines without a match as they come, so whether there is a match
    // is found out before, where the input can be read again.
    if o.invert && (typed.is_some() || !refused.is_empty()) && !reads_piped_input(o)? && !finds_a_match(o)? {
        if let (Some(typed), Some(texts)) = (typed, &texts)
            && finds_a_match(texts)?
        {
            say(typed.message());
            let texts = Options { no_messages: o.no_messages, ..texts.clone() };
            let search = Searcher::of(&texts)?;
            let tally = one_pass(&texts, &search, place, out, warm, Tally { holds_messages: warm, ..Tally::default() })?;
            let status = tally.status(o);
            tally.told.into_iter().for_each(say);
            return Ok(status);
        }
        if !refused.is_empty() {
            return Ok(say_refused(refused, say));
        }
    }
    // A count, and a list of the files without a match, print for an input without
    // one too, so they wait until there is a match.
    let waits = !o.invert && (typed.is_some() || !refused.is_empty()) && (o.count || o.listing == Listing::NotMatching);
    let mut waiting = Vec::new();
    let first: &mut dyn Write = if waits { &mut waiting } else { &mut *out };
    let mut tally = one_pass(o, &search, place, first, warm, Tally { holds_messages: warm, ..Tally::default() })?;
    tally.told.drain(..).for_each(&mut *say);
    if !tally.matched
        && !o.invert
        && let (Some(typed), Some(texts)) = (typed, &texts)
    {
        let search = Searcher::of(texts)?;
        let asked = Tally { holds_messages: true, kept: tally.kept.take(), ..Tally::default() };
        let mut message = Some(typed.message());
        let mut lines = Vec::new();
        let mut by_text = if waits {
            one_pass(texts, &search, place, &mut lines, warm, asked)?
        } else if warm {
            one_pass(texts, &search, place, &mut *out, warm, asked)?
        } else {
            let mut after = MessageFirst { out: &mut *out, message };
            let by_text = one_pass(texts, &search, place, &mut after, warm, asked)?;
            message = after.message;
            by_text
        };
        if by_text.matched {
            message.into_iter().for_each(&mut *say);
            write_lines(out, &lines);
            by_text.told.drain(..).for_each(say);
            by_text.failed |= tally.failed;
            return Ok(by_text.status(o));
        }
    }
    if !tally.matched && !refused.is_empty() {
        return Ok(say_refused(refused, say));
    }
    write_lines(out, &waiting);
    if o.invert
        && !tally.matched
        && let (Some(typed), Some(texts)) = (typed, &texts)
        && texts_are_here(texts, &tally)?
    {
        say(typed.message_after(true));
    }
    if let Some(note) = search.note_after(o, &tally, SPANS_READS_WHOLE_FILES) {
        say(note);
    }
    Ok(tally.status(o))
}

/// One search of the inputs of `o` by `search`, whose report goes to `out`. `tally`
/// says how it begins, and what it comes to is given back.
fn one_pass(o: &Options, search: &Searcher, place: &Place, out: &mut dyn Write, warm: bool, tally: Tally) -> Result<Tally, String> {
    let output = Output { out: Box::new(io::BufWriter::with_capacity(OUTPUT_BUFFER, out)), console: cfg!(windows) && place.terminal && !warm };
    let mut tally = search_inputs(o, search, place, output, tally, warm)?;
    leave_a_resident(tally.starting.take());
    Ok(tally)
}

/// Write `lines`, a report that was kept, to `out`.
fn write_lines(out: &mut dyn Write, lines: &[u8]) {
    if let Err(e) = out.write_all(lines).and_then(|()| out.flush()) {
        write_failed(&e);
    }
}

/// An output with a message on the standard error before its first byte. The
/// message is still there where nothing was written.
struct MessageFirst<'w> {
    out: &'w mut dyn Write,
    message: Option<String>,
}

impl Write for MessageFirst<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !bytes.is_empty()
            && let Some(message) = self.message.take()
        {
            eprintln!("{message}");
        }
        self.out.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Say of the texts that are no patterns, `refused` with the mistakes in each,
/// that the input does not have them either. Gives the exit status.
fn say_refused(refused: &[String], say: &mut dyn FnMut(String)) -> u8 {
    let not_here = if refused.len() == 1 { "the text is not here either" } else { "the texts are not here either" };
    for (k, mistakes) in refused.iter().enumerate() {
        say(if k == 0 { format!("trex: {not_here}; {mistakes}") } else { format!("trex: {mistakes}") });
    }
    2
}

/// Whether the run `o` reads the standard input, which can be read only once.
fn reads_piped_input(o: &Options) -> Result<bool, String> {
    if o.operands.iter().any(|operand| operand == "-") {
        return Ok(true);
    }
    Ok(o.operands.is_empty() && !o.everything && input_is_waiting(&mut io::stdin().lock())?)
}

/// Whether the patterns of `o` have a match in its inputs, which are read as far as
/// the first one. An input that cannot be read is passed over, since the run says
/// so itself.
fn finds_a_match(o: &Options) -> Result<bool, String> {
    let any = o.for_any_match();
    let search = Searcher::of(&any)?;
    let place = Place { terminal: false, dumb: true, grep_colors: None };
    let unsaid = Tally { holds_messages: true, ..Tally::default() };
    let tally = one_pass(&any, &search, &place, &mut io::sink(), trex::resident::serving(), unsaid)?;
    Ok(tally.selected)
}

/// Whether the inputs of a run have the texts that `texts` searches for: the
/// standard input as `tally` kept what its search found, and any file by a search of
/// its own.
fn texts_are_here(texts: &Options, tally: &Tally) -> Result<bool, String> {
    if tally.kept.as_ref().is_some_and(|kept| kept.searched.matched) {
        return Ok(true);
    }
    let files: Vec<String> = texts.operands.iter().filter(|operand| *operand != "-").cloned().collect();
    Ok(!files.is_empty() && finds_a_match(&Options { operands: files, ..texts.clone() })?)
}

/// Set in `o` which lines `--first N` or `--last N` of a run with a pattern print:
/// the first or the last N of each input. `--last` is refused beside a context,
/// count or file listing switch.
fn select_lines(own: &OwnFlags, o: &mut Options) -> Result<(), String> {
    let Some(Selection { last, count }) = &own.selection else {
        return Ok(());
    };
    if !*last {
        o.max_count = Some(count.parse().map_err(|why| format!("--first {count}: {why}"))?);
        return Ok(());
    }
    if o.context_asked() || o.count || o.listing != Listing::Neither {
        return Err("--last N with a pattern takes no context, count or file listing switch".to_string());
    }
    o.last = Some(count.parse().map_err(|why| format!("--last {count}: {why}"))?);
    Ok(())
}

/// The switch trex head and trex tail read as trex grep reads `flag`, given
/// in `o`; none where they have no such switch.
fn listing_switch(flag: Flag, o: &Options) -> Option<String> {
    Some(match flag {
        Flag::LineNumber => "-n".to_string(),
        Flag::WithName => "-H".to_string(),
        Flag::NoName => "--no-filename".to_string(),
        Flag::Hidden => "--hidden".to_string(),
        Flag::NoIgnore => "--no-ignore".to_string(),
        Flag::NoOpen => "--no-open".to_string(),
        Flag::Color => format!("--color={}", if o.color { "always" } else { "never" }),
        _ => return None,
    })
}

/// Whether trex grep reads the word after `arg` as the value of the switch with
/// which `arg` ends: a long option that takes one and has no `=`, or a run of
/// letters whose last letter takes one.
fn takes_the_next_word(arg: &str) -> bool {
    if arg == "-" || arg == "--" || !arg.starts_with('-') {
        return false;
    }
    if let Some(long) = arg.strip_prefix("--") {
        if long.contains('=') {
            return false;
        }
        return match long_option(long, Form::Bare) {
            Ok((_, takes)) => takes == Takes::Value,
            Err(_the_parse_says_it) => false,
        };
    }
    for (at, c) in arg.char_indices().skip(1) {
        if c.is_ascii_digit() {
            continue;
        }
        match short_option(c, Form::Bare) {
            Ok((_, Takes::Value)) => return at + c.len_utf8() == arg.len(),
            Ok(_) => {}
            Err(_the_parse_says_it) => return false,
        }
    }
    false
}

/// The lines `--first N` or `--last N` select.
#[derive(Debug, PartialEq, Eq)]
struct Selection {
    /// Whether the last lines are selected, not the first.
    last: bool,
    /// How many, as written.
    count: String,
}

/// The one search's own flags, taken out of the arguments before trex grep's
/// parser reads them.
#[derive(Debug, Default, PartialEq, Eq)]
struct OwnFlags {
    /// `--first N` or `--last N`.
    selection: Option<Selection>,
    /// `--lines A..B` as written, with the window it names.
    window: Option<(String, Select)>,
    /// `--explain`: each choice the one search makes is named on the error
    /// output.
    explain: bool,
    /// `--spans`: the matches print as trex scan's report.
    spans: bool,
    /// Under `--spans` or a table flag, that verb's own long options in the
    /// order given. The value of one that takes a value is the next word, also
    /// where it was given after `=`.
    scan_args: Vec<String>,
    /// `--top KEY`, `--count-by KEY` or `--uniq KEY`: the table verb's name
    /// and the key template.
    table: Option<(String, String)>,
}

impl OwnFlags {
    /// The text that `--text` gives a report or a table in place of files.
    fn text(&self) -> Option<&str> {
        let at = self.scan_args.iter().position(|arg| arg == "--text")?;
        self.scan_args.get(at + 1).map(String::as_str)
    }
}

/// The one search's own flags taken out of `args` before any `--`, beside the
/// arguments left, the value of a switch that takes one left as it is: one
/// selection, `--first N` or `--last N` with a count of digits, one window,
/// `--lines A..B`, and `--explain`.
fn take_own(args: &[String]) -> Result<(OwnFlags, Vec<String>), String> {
    let mut rest = Vec::with_capacity(args.len());
    let tables = names_flag(args, &["--top", "--count-by", "--uniq"]);
    let mut own = OwnFlags { spans: names_flag(args, &["--spans"]), ..OwnFlags::default() };
    if own.spans && tables {
        return Err("--spans and a table flag name two reports; give one".to_string());
    }
    let verb_option: Option<fn(&str) -> Option<bool>> = if own.spans {
        Some(scan_option)
    } else if tables {
        Some(table_option)
    } else {
        None
    };
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if arg == "--" {
            rest.push(arg.clone());
            rest.extend(words.cloned());
            break;
        }
        if let Some(option) = verb_option {
            let (flag, attached) = match arg.split_once('=') {
                Some((flag, value)) => (flag, Some(value)),
                None => (arg.as_str(), None),
            };
            match option(flag) {
                Some(true) => {
                    let Some(value) = attached.or_else(|| words.next().map(String::as_str)) else {
                        return Err(format!("{flag} needs a value"));
                    };
                    own.scan_args.extend([flag.to_string(), value.to_string()]);
                    continue;
                }
                Some(false) => {
                    own.scan_args.push(arg.clone());
                    continue;
                }
                None => {}
            }
        }
        if takes_the_next_word(arg) {
            rest.push(arg.clone());
            rest.extend(words.next().cloned());
            continue;
        }
        let (flag, attached) = match arg.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        match flag {
            "--first" | "--last" => {
                let count = own_value(flag, attached, &mut words, "a count of lines")?;
                if count.is_empty() || !count.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(format!("{flag} takes a count of lines, not {count:?}"));
                }
                if own.selection.is_some() {
                    return Err(format!("{flag} names a second selection; --first and --last name one between them"));
                }
                own.selection = Some(Selection { last: flag == "--last", count });
            }
            "--lines" => {
                let range = own_value(flag, attached, &mut words, "a range, as in 100..200, 100.. or ..200")?;
                let select = Select::parse_range(&range).map_err(|why| format!("--lines {why}"))?;
                if own.window.is_some() {
                    return Err("--lines names a second window".to_string());
                }
                own.window = Some((range, select));
            }
            "--explain" if attached.is_none() => own.explain = true,
            "--explain" => return Err("--explain takes no value".to_string()),
            "--spans" if attached.is_none() => {}
            "--spans" => return Err("--spans takes no value".to_string()),
            "--top" | "--count-by" | "--uniq" => {
                let key = own_value(flag, attached, &mut words, "a key template, as in '${0}'")?;
                if own.table.is_some() {
                    return Err(format!("{flag} names a second table; --top, --count-by and --uniq name one between them"));
                }
                own.table = Some((flag[2..].to_string(), key));
            }
            _ => rest.push(arg.clone()),
        }
    }
    Ok((own, rest))
}

/// Whether `args` give one of the flags `names` before any `--`, alone or with
/// its value after `=`, the value of a switch that takes one passed over.
fn names_flag(args: &[String], names: &[&str]) -> bool {
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if arg == "--" {
            return false;
        }
        let flag = arg.split_once('=').map_or(arg.as_str(), |(flag, _value)| flag);
        if names.contains(&flag) {
            return true;
        }
        if takes_the_next_word(arg) {
            words.next();
        }
    }
    false
}

/// Whether `flag` is one of the table verbs' long options that the one search
/// hands to them under a table flag, and whether it takes the next word as its
/// value: the columns, `--pN` included, the declarations, the record and the
/// input options, and those the tables and trex grep both spell with different
/// meanings (`--text`, `--binary`), which take the tables' meaning there.
fn table_option(flag: &str) -> Option<bool> {
    if let Some(digits) = flag.strip_prefix("--p")
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(true);
    }
    Some(match flag {
        "--sum" | "--avg" | "--min" | "--max" | "--record" | "--record-start" | "--record-span" | "--patterns" | "--shape"
        | "--shape-after" | "--kind" | "--let" | "--declare" | "--lib" | "--text" | "--percentile" | "--avg-form" | "--values"
        | "--duration-unit" | "--head" | "--tail" => true,
        "--json" | "--no-open" | "--binary" | "--bytes" | "--decode" => false,
        _ => return None,
    })
}

/// Whether `flag` is one of trex scan's long options that the one search hands
/// to scan under `--spans`, and whether it takes the next word as its value:
/// scan's own options, and those scan and trex grep both spell with different
/// meanings (`--text`, `--binary`, `--color`), which take scan's meaning there.
fn scan_option(flag: &str) -> Option<bool> {
    Some(match flag {
        "--shape" | "--shape-after" | "--kind" | "--let" | "--declare" | "--lib" | "--format" | "--duration-unit" | "--values"
        | "--chunk-size" | "--text" | "--type" | "--type-not" | "--glob" | "--sort" | "--sortr" | "--at-least" | "--not" | "--record"
        | "--record-start" | "--record-span" | "--patterns" | "--rules" | "--head" | "--tail" | "--color" | "--colors" => true,
        "--json" | "--require-match" | "--dual-grain" | "--gpu" | "--cpu" | "--nogpu" | "--count-matches" | "--no-open" | "--binary"
        | "--bytes" | "--decode" | "--longest-end" | "--fields" | "--passthru" | "--files" | "--type-list" | "--keep-count" | "--all"
        | "--any" | "--none" | "--single-match" | "--index" | "--no-index" | "--sarif" | "--github" | "--fix" | "--dry-run"
        | "--interactive" | "--update-all" | "--follow" | "--stats" => false,
        _ => return None,
    })
}

/// `trex --spans ...`: the matches printed as trex scan's report. Scan's own
/// long options go to it as given; the patterns are read by inference against
/// the declarations those options make, each switch only one grammar takes
/// counted as a sign for it; trex grep's switches that scan reads the same way
/// go on as scan spells them, and any other is refused by name.
fn run_spans(own: &OwnFlags, mut o: Box<Options>) -> ExitCode {
    let declared = match declared_by(&own.scan_args, scan_option) {
        Ok(declared) => declared,
        Err(why) => {
            eprintln!("trex: {why}");
            return ExitCode::from(2);
        }
    };
    if let Err(why) = read_for_a_verb(own, &mut o, &declared) {
        eprintln!("trex: {why}");
        return ExitCode::from(2);
    }
    let report = |o: &Options| {
        let mut args = scan_arguments(own, o, declared.bytes_named)?;
        args.extend(searches_here(own, o)?.then(|| ".".to_string()));
        Ok(crate::cli_files::run_scan(&args))
    };
    match run_report(own, &o, &report) {
        Ok(status) => status,
        Err(why) => {
            eprintln!("trex: {why}");
            ExitCode::from(2)
        }
    }
}

/// Run `report`, the matches of `--spans` or a table, for the patterns of `o`.
/// Where they find nothing and the input has their texts as typed, the report is of
/// those, after a message that says so. Piped input can be read only once, and `-v`
/// and `--passthru` print each line as it comes, so there a message names `-F` in
/// place of a second report. A file under `--follow` has no end at which nothing is
/// found.
fn run_report(own: &OwnFlags, o: &Options, report: &dyn Fn(&Options) -> Result<ExitCode, String>) -> Result<ExitCode, String> {
    let given = |switch: &str| own.scan_args.iter().any(|arg| arg == switch);
    let Some(typed) = o.typed.as_ref().filter(|_typed| !given("--follow")) else {
        return report(o);
    };
    let texts = o.for_texts(typed);
    let piped = own.text().is_none() && reads_piped_input(o)?;
    if piped && !typed.searched {
        WATCH.set(Some(Watch { search: Searcher::of(&texts)?, rest: Vec::new(), seen: false }));
    }
    let prints_every_line = o.invert || given("--passthru");
    if !prints_every_line {
        crate::out::wait_for_a_match(None);
    }
    let status = report(o);
    let printed = crate::out::without_a_match();
    let status = status?;
    if crate::out::had_a_match() {
        return Ok(status);
    }
    if !typed.searched && !piped && !prints_every_line {
        crate::out::wait_for_a_match(Some(typed.message()));
        let by_text = report(&texts);
        if crate::out::without_a_match().is_none() {
            return by_text;
        }
    }
    if !typed.refused.is_empty() {
        return Ok(ExitCode::from(say_refused(&typed.refused, &mut |note| crate::out::say_text(&note))));
    }
    if let Some(printed) = printed {
        crate::out::print_kept(&printed);
    }
    let here = !typed.searched
        && match own.text() {
            _ if piped => WATCH.take().is_some_and(Watch::ended),
            Some(text) => prints_every_line && Searcher::of(&texts)?.finds(text.as_bytes()),
            None => prints_every_line && finds_a_match(&texts)?,
        };
    if here {
        crate::out::say_text(&typed.message_after(o.invert));
    }
    Ok(status)
}

/// A search for the texts as typed in piped input that a report reads, which cannot
/// be read again after it.
struct Watch {
    search: Searcher,
    /// The start of a line whose end has not come.
    rest: Vec<u8>,
    /// A line has one of the texts.
    seen: bool,
}

thread_local! {
    /// The search beside this thread's report of piped input, where there is one.
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

impl Watch {
    /// Look at the lines that end in `bytes`, the next of the input.
    fn look(&mut self, bytes: &[u8]) {
        if self.seen {
            return;
        }
        self.rest.extend_from_slice(bytes);
        let end = self.rest.iter().rposition(|&b| b == b'\n').map_or(0, |at| at + 1);
        self.seen = self.has_text(end);
        self.rest.drain(..end);
    }

    /// Whether a line of the first `end` bytes of what is left has one of the texts.
    fn has_text(&self, end: usize) -> bool {
        self.rest[..end].split(|&b| b == b'\n').any(|line| self.search.finds(line))
    }

    /// Whether a line of the whole input has one of the texts, the input being at
    /// its end.
    fn ended(self) -> bool {
        self.seen || self.has_text(self.rest.len())
    }
}

/// Look for the texts as typed in `bytes`, the next of piped input that a report
/// reads, where the report has a search for them beside it.
pub(crate) fn watch(bytes: &[u8]) {
    WATCH.with_borrow_mut(|watch| {
        if let Some(watch) = watch {
            watch.look(bytes);
        }
    });
}

/// trex scan's arguments for the one search under `--spans`: scan's own
/// options, the window and selection, `--bytes` for a byte search, trex grep's
/// switches as scan spells them, each pattern as read (folded under `-i` as
/// trex grep folds it), then the operands.
fn scan_arguments(own: &OwnFlags, o: &Options, bytes_named: bool) -> Result<Vec<String>, String> {
    let mut args = own.scan_args.clone();
    if let Some((range, _select)) = &own.window {
        args.extend(["--lines".to_string(), range.clone()]);
    }
    match &own.selection {
        Some(Selection { last: false, count }) => args.extend(["-m".to_string(), count.clone()]),
        Some(Selection { last: true, .. }) => return Err("--last N takes no --spans: trex scan's report keeps no last N".to_string()),
        None => {}
    }
    if own.explain {
        args.push("--explain".to_string());
    }
    let bytes = bytes_named || (!o.tokens && o.reading == Reading::Perl);
    if bytes && !bytes_named {
        args.extend(["--bytes".to_string(), "--decode".to_string()]);
    }
    for (flag, written) in &o.given {
        let number =|n: Option<u64>| n.map(|n| n.to_string()).ok_or_else(|| format!("{written} names no count"));
        match flag {
            Flag::After => args.extend(["-A".to_string(), number(o.after)?]),
            Flag::Before => args.extend(["-B".to_string(), number(o.before)?]),
            Flag::Context => args.extend(["-C".to_string(), number(o.context)?]),
            Flag::MaxCount => args.extend(["-m".to_string(), number(o.max_count)?]),
            Flag::Invert => args.push("-v".to_string()),
            Flag::WholeLine => args.push("-x".to_string()),
            Flag::OnlyMatching => args.push("-o".to_string()),
            Flag::FilesWith => args.push("-l".to_string()),
            Flag::FilesWithout => args.push("-L".to_string()),
            Flag::WithName => args.push("-H".to_string()),
            Flag::NoName => args.push("--no-filename".to_string()),
            Flag::Count => args.push("--count".to_string()),
            Flag::Hidden => args.push("--hidden".to_string()),
            Flag::NoIgnore => args.push("--no-ignore".to_string()),
            Flag::Include | Flag::Exclude | Flag::ExcludeDir | Flag::Regexp | Flag::File | Flag::Tokens | Flag::Perl | Flag::Fixed | Flag::IgnoreCase | Flag::Recursive | Flag::Dereference => {}
            Flag::Basic | Flag::Extended => {
                return Err(format!("--spans takes no {written}, which names a pattern syntax of grep; for a regular expression, give -P or write it /PATTERN/"));
            }
            _ => return Err(format!("--spans takes no {written}")),
        }
    }
    for glob in &o.globs {
        args.extend(["-g".to_string(), glob.clone()]);
    }
    for pattern in &o.patterns {
        let text = std::str::from_utf8(pattern).map_err(|why| format!("a pattern that is not UTF-8 ({why}) goes to no report"))?;
        let text = match (o.fold, bytes) {
            (false, _) => text.to_string(),
            (true, false) => format!("(?orbit:case {text})"),
            (true, true) => format!("(?i){text}"),
        };
        args.extend(["-e".to_string(), text]);
    }
    args.push("--".to_string());
    args.extend(o.operands.iter().cloned());
    Ok(args)
}

/// What a verb's own options declare for the inference.
struct Declared {
    /// The shapes, kinds and sub-patterns the options declare.
    decls: trex::Declarations,
    /// One token sign for each switch only a token pattern takes, one byte sign
    /// for each only a byte search takes.
    signs: trex::pattern_reading::SwitchSigns,
    /// `--bytes` names the byte grammar.
    bytes_named: bool,
    /// The switches given that only a token pattern takes, as written.
    token_only: Vec<String>,
    /// The switches given that only a byte search takes, as written.
    byte_only: Vec<String>,
}

impl Declared {
    /// Why the switches given do not fit the patterns' reading, `bytes` saying
    /// whether they read as byte searches: a switch no pattern takes is named.
    fn refusal(&self, bytes: bool) -> Option<String> {
        if bytes && let Some(switch) = self.token_only.first() {
            return Some(format!("{switch} is for a TREX pattern, and every pattern here is read as a regular expression; for TREX patterns, give -t"));
        }
        if !bytes && let Some(switch) = self.byte_only.first() {
            return Some(format!("{switch} is for a regular expression, and every pattern here is read as a TREX pattern; for regular expressions, give -P or write /PATTERN/"));
        }
        None
    }
}

/// The patterns of `o` read for a verb under `--spans` or a table flag: by
/// inference against what `declared` declares, with its switch signs, unless a
/// switch names the grammar. Two switches that name two grammars are refused, and
/// so is a switch that no pattern's reading takes.
fn read_for_a_verb(own: &OwnFlags, o: &mut Options, declared: &Declared) -> Result<(), String> {
    if o.tokens && declared.bytes_named {
        return Err("-t and --bytes name two kinds of pattern; give one of them".to_string());
    }
    o.opens &= !own.scan_args.iter().any(|arg| arg == "--no-open");
    if o.grammar_named || declared.bytes_named {
        if own.explain {
            eprintln!("{}", named_grammar(o));
        }
        // A plain text goes to the verb as the regular expression for just it.
        if o.reading == Reading::Fixed && !o.tokens {
            o.patterns.iter_mut().for_each(|text| *text = posix::literal(text));
            o.reading = Reading::Perl;
        }
    } else {
        let how = Inference {
            explain: own.explain,
            shapes: declared.decls.set(),
            switches: declared.signs,
            both_kinds: false,
            by_line: !own.spans,
            text: own.text(),
        };
        read_by_inference(o, &how, &mut |note| eprintln!("{note}"))?;
    }
    let bytes = declared.bytes_named || (!o.tokens && o.reading == Reading::Perl);
    match declared.refusal(bytes) {
        Some(why) => Err(why),
        None => Ok(()),
    }
}

/// What the verb options `args` declare; `option` says which of them take a
/// value, which is passed over.
fn declared_by(args: &[String], option: fn(&str) -> Option<bool>) -> Result<Declared, String> {
    let mut declared = Declared {
        decls: trex::Declarations::new(),
        signs: trex::pattern_reading::SwitchSigns::default(),
        bytes_named: false,
        token_only: Vec::new(),
        byte_only: Vec::new(),
    };
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        let flag = arg.split_once('=').map_or(arg.as_str(), |(flag, _value)| flag);
        match flag {
            "--shape" | "--shape-after" | "--kind" | "--let" | "--declare" => {
                declared.signs.tokens += 1;
                declared.token_only.push(flag.to_string());
                crate::cli_files::declare_flag(&mut declared.decls, flag, words.next())?;
            }
            "--lib" => {
                declared.signs.tokens += 1;
                declared.token_only.push(flag.to_string());
                match words.next() {
                    Some(path) => crate::cli_files::declare_file(&mut declared.decls, path)?,
                    None => return Err("--lib needs a pattern file, or a directory of .trex files".to_string()),
                }
            }
            "--fields" => {
                declared.signs.tokens += 1;
                declared.token_only.push(flag.to_string());
            }
            "--decode" => {
                declared.signs.bytes += 1;
                declared.byte_only.push(flag.to_string());
            }
            "--bytes" => declared.bytes_named = true,
            other => {
                if option(other) == Some(true) && !arg.contains('=') {
                    words.next();
                }
            }
        }
    }
    Ok(declared)
}

/// `trex --top KEY ...`, `--count-by KEY` or `--uniq KEY`: the matches grouped
/// as that table verb, `verb`, prints them under the key template `key`. The
/// verb's own long options go to it as given; the pattern is read by inference
/// as under `--spans`; `--first N` is the table's `-n N` rows and
/// `--lines A..B` its window; trex grep's switches a table reads the same way
/// go on, and any other is refused by name.
fn run_table(own: &OwnFlags, verb: &str, key: &str, mut o: Box<Options>) -> ExitCode {
    let which = match verb {
        "top" => crate::cli_files::Aggregate::Top,
        "count-by" => crate::cli_files::Aggregate::CountBy,
        "uniq" => crate::cli_files::Aggregate::Uniq,
        other => {
            eprintln!("trex: --{other} names no table");
            return ExitCode::from(2);
        }
    };
    let declared = match declared_by(&own.scan_args, table_option) {
        Ok(declared) => declared,
        Err(why) => {
            eprintln!("trex: {why}");
            return ExitCode::from(2);
        }
    };
    if let Err(why) = read_for_a_verb(own, &mut o, &declared) {
        eprintln!("trex: {why}");
        return ExitCode::from(2);
    }
    let table = |o: &Options| {
        let mut args = table_arguments(own, o, verb, key, declared.bytes_named)?;
        let here = searches_here(own, o)?;
        args.extend(here.then(|| ".".to_string()));
        Ok(crate::cli_files::run_table(which, &args, crate::cli_files::Compared::Lines { here }))
    };
    match run_report(own, &o, &table) {
        Ok(status) => status,
        Err(why) => {
            eprintln!("trex: {why}");
            ExitCode::from(2)
        }
    }
}

/// Whether a run under `--spans` or a table flag searches the working folder, as
/// the one search does without them: it names no path, gives no `--text`, and no
/// standard input waits.
fn searches_here(own: &OwnFlags, o: &Options) -> Result<bool, String> {
    if !o.operands.is_empty() || own.text().is_some() {
        return Ok(false);
    }
    Ok(!input_is_waiting(&mut io::stdin().lock())?)
}

/// The table verb `verb`'s arguments for the one search: its own options, the
/// window and the rows, `--bytes` for a byte search, trex grep's switches a
/// table reads the same way, then the pattern as read (folded under `-i` as
/// trex grep folds it), the key and the operands.
fn table_arguments(own: &OwnFlags, o: &Options, verb: &str, key: &str, bytes_named: bool) -> Result<Vec<String>, String> {
    if own.scan_args.iter().any(|arg| arg == "--patterns") {
        return Err(format!("--patterns names a set the one search does not read; give it to trex {verb} itself"));
    }
    let mut args = own.scan_args.clone();
    if let Some((range, _select)) = &own.window {
        args.extend(["--lines".to_string(), range.clone()]);
    }
    match &own.selection {
        Some(Selection { last: false, count }) => args.extend(["-n".to_string(), count.clone()]),
        Some(Selection { last: true, .. }) => return Err(format!("--last N takes no table: trex {verb} prints its first rows, with --first N")),
        None => {}
    }
    let bytes = bytes_named || (!o.tokens && o.reading == Reading::Perl);
    if bytes && !bytes_named {
        args.extend(["--bytes".to_string(), "--decode".to_string()]);
    }
    for (flag, written) in &o.given {
        match flag {
            Flag::Hidden => args.push("--hidden".to_string()),
            Flag::NoIgnore => args.push("--no-ignore".to_string()),
            Flag::Regexp | Flag::File | Flag::Tokens | Flag::Perl | Flag::Fixed | Flag::IgnoreCase | Flag::Recursive | Flag::Dereference => {}
            Flag::Basic | Flag::Extended => {
                return Err(format!("--{verb} takes no {written}, which names a pattern syntax of grep; for a regular expression, give -P or write it /PATTERN/"));
            }
            _ => return Err(format!("--{verb} takes no {written}")),
        }
    }
    let [pattern] = o.patterns.as_slice() else {
        return Err(format!("trex {verb}'s table takes one pattern, not {}", o.patterns.len()));
    };
    let text = std::str::from_utf8(pattern).map_err(|why| format!("a pattern that is not UTF-8 ({why}) goes to no table"))?;
    let text = match (o.fold, bytes) {
        (false, _) => text.to_string(),
        (true, false) => format!("(?orbit:case {text})"),
        (true, true) => format!("(?i){text}"),
    };
    args.extend(["--".to_string(), text, key.to_string()]);
    args.extend(o.operands.iter().cloned());
    Ok(args)
}

/// The value of the one search's flag `flag`: what follows its `=`, or the
/// next word.
fn own_value(flag: &str, attached: Option<String>, words: &mut std::slice::Iter<'_, String>, what: &str) -> Result<String, String> {
    match attached {
        Some(value) => Ok(value),
        None => words.next().cloned().ok_or_else(|| format!("{flag} needs {what}")),
    }
}

/// What trex lines, trex head or trex tail prints of the paths `o` names,
/// `first` the operand read first, for the window and the selection `own`
/// names where there is no pattern: a window alone is trex lines', a
/// selection alone trex head's or trex tail's, and a selection with a window
/// the first or last lines of each input's window. The switches those read as
/// trex grep does are passed on, and any other is refused by name.
fn list_lines(own: &OwnFlags, o: &Options, first: &str) -> ExitCode {
    use crate::cli_lines::Listing;
    let (which, verb, mut listing, cut) = match (&own.window, &own.selection) {
        (Some((range, _select)), selection) => {
            let cut = match selection {
                Some(Selection { last, count }) => match count.parse::<usize>() {
                    Ok(n) => Some(if *last { Select::Tail(n) } else { Select::Head(n) }),
                    Err(why) => {
                        eprintln!("trex: --{} {count}: {why}", if *last { "last" } else { "first" });
                        return ExitCode::from(2);
                    }
                },
                None => None,
            };
            (Listing::Lines, "lines", vec![range.clone()], cut)
        }
        (None, Some(Selection { last: true, count })) => (Listing::Tail, "tail", vec![count.clone()], None),
        (None, Some(Selection { last: false, count })) => (Listing::Head, "head", vec![count.clone()], None),
        (None, None) => (Listing::Lines, "lines", vec!["1..".to_string()], None),
    };
    for (flag, written) in &o.given {
        match listing_switch(*flag, o) {
            Some(switch) => listing.push(switch),
            None => {
                eprintln!("trex: every operand names a path, so there is no pattern: the lines are as trex {verb} prints them, and it takes no {written}; a pattern spelled like a path is given with -e");
                return ExitCode::from(2);
            }
        }
    }
    if own.explain {
        eprintln!("trex: every operand names a path, so there is no pattern: the lines are as trex {verb} prints them");
    }
    listing.push("--".to_string());
    listing.push(first.to_string());
    listing.extend(o.operands.iter().cloned());
    crate::cli_lines::run_listing_cut(which, &listing, cut)
}

/// How the patterns of a run are read where no switch says what kind each is.
struct Inference<'a> {
    /// Every reading is named, and not only one that the pattern leaves open.
    explain: bool,
    /// The declarations a TREX pattern can name.
    shapes: &'a trex::ShapeSet,
    /// The signs the command's switches give.
    switches: trex::pattern_reading::SwitchSigns,
    /// Patterns of both kinds run together; they are refused otherwise.
    both_kinds: bool,
    /// The run reads each line of an input alone, and not the whole input, so
    /// lines decide a tie.
    by_line: bool,
    /// The text of `--text`, which is then the one input.
    text: Option<&'a str>,
}

/// Read the patterns of `o`, a search that prints lines, by inference, naming
/// every reading where `explain` says so. A TREX pattern can name what the run
/// declares, and each switch that declares a name is a sign of one. Names for
/// regular expressions alone are refused.
fn read_for_lines(o: &mut Options, explain: bool, say: &mut dyn FnMut(String)) -> Result<(), String> {
    let declared = o.declared.clone();
    let declaring = o.given.iter().filter(|(flag, _written)| *flag == Flag::Declares).count();
    let how = Inference {
        explain,
        shapes: declared.set(),
        switches: trex::pattern_reading::SwitchSigns { tokens: declaring, bytes: 0 },
        both_kinds: true,
        by_line: true,
        text: None,
    };
    read_by_inference(o, &how, say)?;
    o.names_for_none().map_or(Ok(()), Err)
}

/// The input that decides how a tie is read, a pattern that both kinds read and
/// whose form names neither.
enum TieInput {
    /// The one file named, with the content key of its bytes in text.
    File { name: String, bytes: Vec<u8>, key: String },
    /// The text of `--text`.
    Text(String),
    /// A folder, a file with inputs inside it, or several inputs, by the words that
    /// name them in a message.
    Inputs(String),
    /// The standard input, which can be read only once, or a file that cannot be
    /// read.
    Unread,
}

impl TieInput {
    /// The input of the run `o`: `text` where `--text` gives one.
    fn of(o: &Options, text: Option<&str>) -> TieInput {
        let here = || TieInput::Inputs("this folder".to_string());
        if let Some(text) = text {
            return TieInput::Text(text.to_string());
        }
        match o.operands.as_slice() {
            [] if o.everything => here(),
            [] => match input_is_waiting(&mut io::stdin().lock()) {
                Ok(false) => here(),
                Ok(true) => TieInput::Unread,
                Err(_the_run_reports_it) => TieInput::Unread,
            },
            operands if operands.iter().any(|operand| operand == "-") => TieInput::Unread,
            [one] if Path::new(one).is_dir() || Path::new(one).ancestors().skip(1).any(Path::is_file) => TieInput::Inputs(one.clone()),
            [one] => match std::fs::read(one) {
                Ok(bytes) if o.opens && trex::archive::may_be_container(&bytes[..bytes.len().min(512)]) => TieInput::Inputs(one.clone()),
                Ok(bytes) => {
                    let key = trex::lattice::key::ContentKey::of(&bytes).to_text();
                    TieInput::File { name: one.clone(), bytes, key }
                }
                Err(_the_run_reports_it) => TieInput::Unread,
            },
            _several => TieInput::Inputs("these inputs".to_string()),
        }
    }

    /// What a message calls the input, where it decides.
    fn name(&self) -> Option<&str> {
        match self {
            TieInput::File { name, .. } | TieInput::Inputs(name) => Some(name),
            TieInput::Text(_) => Some("the text"),
            TieInput::Unread => None,
        }
    }

    /// `open`, the reading of the tie `src`, as this input of the run `o` decides
    /// it, and whether a resident had kept that from an earlier search.
    fn decided(&self, src: &str, open: trex::pattern_reading::Reading, o: &Options, how: &Inference<'_>) -> Result<(trex::pattern_reading::Reading, bool), String> {
        use trex::pattern_reading::{TIE_PIECE, TieOver, read_against};
        // A table's own options declare its names, and the lines that decide a tie
        // are compared without them. So a pattern that has one of those names
        // stays the TREX pattern it is.
        if !how.shapes.is_empty() && trex::parser::parse_with_shapes(src, o.declared.set()).is_err() {
            return Ok((open, false));
        }
        let over = |raw: &[u8]| -> Result<trex::pattern_reading::Reading, String> {
            let text = if how.by_line { text_of(o, raw) } else { trex::encoding::text_of(raw) };
            let text = match o.window {
                Some(select) => &text[trex::window::range_of(&text, select, &trex::records::RecordUnit::Line)?],
                None => &text[..],
            };
            if how.by_line {
                let tie = tie_over_lines(src, o, text)?;
                return Ok(held_reading(src, &open, tie).unwrap_or_else(|| open.clone()));
            }
            read_against(src, None, how.shapes, how.switches, Some((text, TieOver::Pieces(TIE_PIECE)))).map_err(|why| refusal(src, &why))
        };
        match self {
            TieInput::Unread => Ok((open, false)),
            TieInput::Text(text) => Ok((over(text.as_bytes())?, false)),
            TieInput::Inputs(_) => {
                let tie = tie_over_inputs(src, o)?;
                Ok((held_reading(src, &open, tie).unwrap_or(open), false))
            }
            // The key of a kept reading does not have the names declared.
            TieInput::File { bytes, .. } if !how.shapes.is_empty() => Ok((over(bytes)?, false)),
            TieInput::File { bytes, key, .. } => {
                let key = &kept_under(key, o, how.by_line);
                let look = look_for_tie(key, src);
                if let TieLook::Held(tie) = look
                    && let Some(kept) = held_reading(src, &open, tie)
                {
                    return Ok((kept, true));
                }
                let read = over(bytes)?;
                if matches!(look, TieLook::Missing) {
                    keep_tie(key, src, &read);
                }
                Ok((read, false))
            }
        }
    }
}

/// What the inputs of `o` say of the tie `src`, by two searches of their lines
/// that stop at the first match: one for `src` as a TREX pattern, and one for it
/// as a regular expression.
fn tie_over_inputs(src: &str, o: &Options) -> Result<Tie, String> {
    use trex::pattern_reading::Grammar;
    let finds = |grammar: Grammar| finds_a_match(&quiet_search(src, grammar, o));
    Ok(tie_by_finds(finds(Grammar::Tokens)?, finds(Grammar::Bytes)?))
}

/// What the lines of `text` say of the tie `src`. They are compared with `src` as
/// a TREX pattern and as a regular expression, as the run `o` compares lines, and
/// the first piece of about [`trex::pattern_reading::TIE_PIECE`] bytes where the
/// two find different matches decides.
fn tie_over_lines(src: &str, o: &Options, text: &[u8]) -> Result<Tie, String> {
    use trex::pattern_reading::{Grammar, TIE_PIECE, Why};
    let tokens = Searcher::of(&quiet_search(src, Grammar::Tokens, o))?;
    let bytes = Searcher::of(&quiet_search(src, Grammar::Bytes, o))?;
    let (to_tokens, to_bytes) = (tokens.lead(), bytes.lead());
    let line_end = [o.line_end()];
    // In a binary file a NUL ends a line too.
    let is_binary = !o.null_data && o.binary != Binary::Text && trex::byte_simd::find(text, &[0]).is_some();
    let ends: &[u8] = if is_binary { b"\n\0" } else { &line_end };
    let compare = |_piece: usize, (from, to, differ): &mut (usize, usize, Option<(bool, bool)>)| {
        let piece = &text[*from..*to];
        let by_tokens = matches_by_line(&tokens, to_tokens.as_ref(), o, piece, ends);
        let by_bytes = matches_by_line(&bytes, to_bytes.as_ref(), o, piece, ends);
        *differ = (by_tokens != by_bytes).then_some((!by_tokens.is_empty(), !by_bytes.is_empty()));
    };
    let mut pieces: Vec<_> = pieces_of(text, TIE_PIECE, o.line_end()).into_iter().map(|piece| (piece.from, piece.to, None)).collect();
    let mut rest = pieces.as_mut_slice();
    let mut together = 1;
    while !rest.is_empty() {
        let (now, later) = rest.split_at_mut(together.min(rest.len()));
        if now.len() * TIE_PIECE < STATES_ACROSS_CORES {
            now.iter_mut().enumerate().for_each(|(at, piece)| compare(at, piece));
        } else {
            crate::cli_files::across_cores(now, TIE_PIECE_NS, compare);
        }
        if let Some((by_tokens, by_bytes)) = now.iter().find_map(|&(_from, _to, differ)| differ) {
            return Ok(tie_by_finds(by_tokens, by_bytes));
        }
        rest = later;
        together = (together * 2).min(TIE_PIECES);
    }
    Ok((Grammar::Tokens, Why::SameSpans))
}

/// The matches of `search` in each line of `text`, their bounds counted from the
/// text's start: those that take a byte, or one of no bytes at the line's start
/// where a regular expression has only such matches in the line. A line ends at
/// each byte of `ends`, and `lead` goes from one line that can have a match to the
/// next.
fn matches_by_line(search: &Searcher, lead: Option<&Lead>, o: &Options, text: &[u8], ends: &[u8]) -> Vec<(usize, usize)> {
    let (mut found, mut of_line) = (Vec::new(), Vec::new());
    let mut at = 0;
    while at < text.len() {
        let place = match lead {
            Some(lead) => match lead.next(text, at) {
                Some(place) => place,
                None => break,
            },
            None => at,
        };
        let start = ends.iter().filter_map(|&end| trex::byte_simd::nth_byte_back(&text[at..place], end, 1)).max().map_or(at, |k| at + k + 1);
        let end = ends.iter().filter_map(|&end| trex::byte_simd::find(&text[place..], &[end])).min().map_or(text.len(), |k| place + k);
        let line = if o.own_bytes || o.null_data { &text[start..end] } else { text_of_line(&text[start..end]) };
        search.spans(line, &mut of_line);
        if of_line.is_empty() && matches!(search, Searcher::Raw { .. }) && search.finds(line) {
            of_line.push((0, 0));
        }
        found.extend(of_line.iter().map(|&(from, to)| (start + from, start + to)));
        at = end + 1;
    }
    found
}

/// The options of a search for the tie `src` read as `grammar`, under the
/// switches of `o`: it prints nothing and stops at the first match.
fn quiet_search(src: &str, grammar: trex::pattern_reading::Grammar, o: &Options) -> Options {
    Options {
        patterns: vec![src.as_bytes().to_vec()],
        byte_patterns: Vec::new(),
        tokens: grammar == trex::pattern_reading::Grammar::Tokens,
        reading: Reading::Perl,
        ..o.for_any_match()
    }
}

/// How a tie is read where `by_tokens` says whether the TREX pattern finds a
/// match, and `by_bytes` whether the regular expression does.
fn tie_by_finds(by_tokens: bool, by_bytes: bool) -> Tie {
    use trex::pattern_reading::{Grammar, Why};
    match (by_tokens, by_bytes) {
        (true, true) => (Grammar::Tokens, Why::Even),
        (true, false) => (Grammar::Tokens, Why::OnlyOneFinds),
        (false, true) => (Grammar::Bytes, Why::OnlyOneFinds),
        (false, false) => (Grammar::Tokens, Why::SameSpans),
    }
}

/// The key under which a resident keeps how an input decides a tie in the run
/// `o`: `key`, the input's content key in text, then whether lines decide, the
/// switches that change which lines a pattern finds, and the window.
fn kept_under(key: &str, o: &Options, by_line: bool) -> String {
    let switches = [
        (o.fold, 'i'),
        (o.word, 'w'),
        (o.whole_line, 'x'),
        (o.null_data, 'z'),
        (o.binary == Binary::Text, 'a'),
        (o.own_bytes, 'U'),
        (o.decode, 'd'),
    ];
    let given: String = switches.iter().filter(|(on, _letter)| *on).map(|(_on, letter)| letter).collect();
    format!("{key} {} -{given} {:?}", if by_line { "lines" } else { "whole" }, o.window)
}

/// Read each pattern of `o` by inference, as `how` says, and set the run to the
/// kinds they are: a pattern is rewritten as the text its reading runs, and where
/// both kinds are there the regular expressions go to
/// [`Options::byte_patterns`]. A tie is decided by the input. A line that names
/// the reading goes to `say` for a tie that both kinds find or only one does, and
/// for every pattern where `how` says to explain.
///
/// A text that neither kind takes, or whose regular expression can never match, is
/// searched for as typed, and `say` gets the reason. [`Options::typed`] is set to
/// the texts of all patterns, for the search after one that finds nothing. Where a
/// switch that only one kind of pattern takes says the kind, there is no such
/// search, and a text that is no pattern is an error.
fn read_by_inference(o: &mut Options, how: &Inference<'_>, say: &mut dyn FnMut(String)) -> Result<(), String> {
    use trex::pattern_reading::{Grammar, SwitchSigns, Why, read_against};
    let takes_texts = how.switches == SwitchSigns::default();
    let mut input: Option<TieInput> = None;
    let mut readings = Vec::with_capacity(o.patterns.len());
    for pattern in &o.patterns {
        let src = std::str::from_utf8(pattern)
            .map_err(|why| format!("a pattern that is not UTF-8 text has no form to tell its kind by ({why}); for a regular expression, give -P"))?;
        let read = match read_against(src, None, how.shapes, how.switches, None) {
            Ok(open) if open.why == Why::Even => {
                let input = input.get_or_insert_with(|| TieInput::of(o, how.text));
                let (reading, from_resident) = input.decided(src, open, o, how)?;
                ReadAs::Pattern(Box::new(reading), from_resident)
            }
            Ok(reading) => match never_matches(src, &reading)? {
                Some(why) if takes_texts => ReadAs::NeverMatches(why),
                Some(_) | None => ReadAs::Pattern(Box::new(reading), false),
            },
            Err(why) if takes_texts && why.refused_by_both(src) => ReadAs::Invalid(refusal(src, &why)),
            Err(why) => return Err(refusal(src, &why)),
        };
        readings.push((src.to_string(), read));
    }
    let is_tokens = |read: &ReadAs| read.grammar() == Grammar::Tokens;
    let tokens = readings.iter().filter(|(_src, read)| is_tokens(read)).count();
    let mixed = tokens > 0 && tokens < readings.len();
    let first = |tokens: bool| readings.iter().find(|(_src, read)| is_tokens(read) == tokens);
    if !how.both_kinds && let (Some((of_tokens, _)), Some((of_bytes, read))) = (first(true), first(false)) {
        return Err(format!(
            "'{of_tokens}' is {} and '{of_bytes}' is {}, and --spans and the tables take one kind of pattern in a run; give -t or -P for all of them",
            Grammar::Tokens.described(),
            read.described()
        ));
    }
    let over = input.as_ref().and_then(TieInput::name);
    for (src, read) in &readings {
        if let ReadAs::Pattern(reading, from_resident) = read
            && (how.explain || reading.close)
        {
            say(explanation(src, reading, over, how.explain && *from_resident));
        }
    }
    texts_searched(&readings).into_iter().for_each(say);
    let as_typed = readings.iter().map(|(src, read)| read.text(src)).collect::<Vec<_>>();
    for (pattern, (src, read)) in o.patterns.iter_mut().zip(&readings) {
        *pattern = read.source(src);
    }
    if takes_texts {
        let nothing = match readings.as_slice() {
            [(src, ReadAs::Pattern(reading, _))] if reading.why == Why::BareWord => format!("'{src}' is not here as a whole word"),
            [(src, read)] => format!("'{src}' as {} finds nothing here", read.described()),
            _several => "the patterns find nothing here".to_string(),
        };
        let refused = readings.iter().filter_map(|(_src, read)| read.mistakes()).map(str::to_string).collect();
        o.typed = Some(Typed { searched: tokens == 0 && as_typed == o.patterns, patterns: as_typed, refused, nothing });
    }
    if mixed {
        let (as_tokens, as_bytes): (Vec<_>, Vec<_>) = o.patterns.drain(..).zip(&readings).partition(|(_, (_src, read))| is_tokens(read));
        o.patterns = as_tokens.into_iter().map(|(pattern, _)| pattern).collect();
        o.byte_patterns = as_bytes.into_iter().map(|(pattern, _)| pattern).collect();
    }
    if tokens > 0 {
        o.tokens = true;
    } else {
        o.reading = Reading::Perl;
    }
    Ok(())
}

/// What a pattern whose kind no switch names is read as.
enum ReadAs {
    /// A pattern of one kind, and whether a resident had kept that from an earlier
    /// search.
    Pattern(Box<trex::pattern_reading::Reading>, bool),
    /// The text as typed, which is no pattern of either kind, with its mistakes.
    Invalid(String),
    /// The text as typed, whose regular expression can never match, with the
    /// reason.
    NeverMatches(&'static str),
}

impl ReadAs {
    /// The grammar of the pattern that runs. A text runs as a regular expression.
    fn grammar(&self) -> trex::pattern_reading::Grammar {
        match self {
            ReadAs::Pattern(reading, _) => reading.grammar,
            ReadAs::Invalid(_) | ReadAs::NeverMatches(_) => trex::pattern_reading::Grammar::Bytes,
        }
    }

    /// What a message calls it.
    fn described(&self) -> &'static str {
        match self {
            ReadAs::Pattern(reading, _) => reading.grammar.described(),
            ReadAs::Invalid(_) | ReadAs::NeverMatches(_) => "a text",
        }
    }

    /// The mistakes in a text that is no pattern.
    fn mistakes(&self) -> Option<&str> {
        match self {
            ReadAs::Invalid(mistakes) => Some(mistakes),
            ReadAs::Pattern(..) | ReadAs::NeverMatches(_) => None,
        }
    }

    /// Why a text that is a regular expression can never match as one.
    fn never(&self) -> Option<&'static str> {
        match self {
            ReadAs::NeverMatches(why) => Some(why),
            ReadAs::Pattern(..) | ReadAs::Invalid(_) => None,
        }
    }

    /// What runs for `src`, in the syntax of [`Self::grammar`].
    fn source(&self, src: &str) -> Vec<u8> {
        match self {
            ReadAs::Pattern(reading, _) => trex::pattern_reading::source_of(src, reading).into_bytes(),
            ReadAs::Invalid(_) | ReadAs::NeverMatches(_) => posix::literal(src.as_bytes()),
        }
    }

    /// The regular expression for `src` as typed. Text between slashes is a regular
    /// expression by its form, so it stays one.
    fn text(&self, src: &str) -> Vec<u8> {
        match self {
            ReadAs::Pattern(reading, _) if reading.why == trex::pattern_reading::Why::Sigil => self.source(src),
            ReadAs::Pattern(..) | ReadAs::Invalid(_) | ReadAs::NeverMatches(_) => posix::literal(src.as_bytes()),
        }
    }
}

/// Why `reading` of `src` finds nothing in any text, where it is a regular
/// expression that its form does not name.
fn never_matches(src: &str, reading: &trex::pattern_reading::Reading) -> Result<Option<&'static str>, String> {
    use trex::pattern_reading::{Grammar, Why};
    if reading.grammar != Grammar::Bytes || reading.why == Why::Sigil {
        return Ok(None);
    }
    Ok(trex::bytepat::parse_raw(src.as_bytes())?.never_matches())
}

/// The messages before a search for the patterns of `readings` that are searched
/// for as typed at once: one for the texts that are no patterns, and one for those
/// that can never match.
fn texts_searched(readings: &[(String, ReadAs)]) -> Vec<String> {
    let all = readings.len();
    let invalid: Vec<&str> = readings.iter().filter(|(_src, read)| read.mistakes().is_some()).map(|(src, _read)| src.as_str()).collect();
    let never: Vec<(&str, &str)> = readings.iter().filter_map(|(src, read)| read.never().map(|why| (src.as_str(), why))).collect();
    let mut said = Vec::new();
    match invalid.as_slice() {
        [] => {}
        [text] => said.push(searched_as_typed(&format!("'{text}' is not a valid pattern of either kind"), 1)),
        [text, ..] => {
            let count = invalid.len();
            said.push(searched_as_typed(&format!("{count} of the {all} patterns, such as '{text}', are not valid patterns of either kind"), count));
        }
    }
    match never.as_slice() {
        [] => {}
        [(text, why)] => said.push(searched_as_typed(&format!("'{text}' as a regular expression never matches, since {why}"), 1)),
        [(text, _why), ..] => {
            let count = never.len();
            said.push(searched_as_typed(&format!("{count} of the {all} patterns, such as '{text}', never match as regular expressions"), count));
        }
    }
    said
}

/// The command of a run's ask for the reading a resident keeps of a tie: its key
/// from [`kept_under`], then the pattern's source.
pub(crate) const TIE_READING: &str = "tie-reading";

/// The command of a run's ask that a resident keep the reading a tie read
/// settled: its key from [`kept_under`], the pattern's source, then the grammar
/// and why in [`tie_words`].
pub(crate) const TIE_KEEP: &str = "tie-keep";

/// The command of a one search's ask that a resident run it, every word of the
/// run after `trex` in the ask's arguments.
pub(crate) const ONE_SEARCH: &str = "one-search";

/// Answer a one search's ask, [`ONE_SEARCH`], as [`answer`] answers trex grep's:
/// the words read as the run reads them, each pattern by inference where no
/// switch names a grammar, the inference's notes handed back as the run's first
/// messages, and the search made over this resident's kept files, routes and
/// readings, its report written to the asker as it goes. The asker sends only a
/// run with none of the one search's own switches (spans, the tables, a selection
/// or a window of lines).
pub(crate) fn answer_one_search(ask: Ask, out: &mut Answering<'_>) -> (u8, Vec<String>) {
    let _answering = Asking::begin();
    let failed = |mut said: Vec<String>, why: String| {
        said.push(format!("trex: {why}"));
        (2, said)
    };
    if let Err(why) = std::env::set_current_dir(&ask.folder) {
        return failed(Vec::new(), format!("{}: {why}", ask.folder));
    }
    let place = Place { terminal: ask.terminal, dumb: ask.dumb, grep_colors: ask.grep_colors };
    let (own, args) = match take_own(&ask.args) {
        Ok(taken) => taken,
        Err(why) => return failed(Vec::new(), why),
    };
    let mut o = match parsed_as(&args, &place, Form::Bare) {
        Ok(Parsed::Run(o)) => o,
        Ok(Parsed::Said(_a_run_says_this_itself)) => return (0, Vec::new()),
        Ok(Parsed::Help) => return (0, Vec::new()),
        Err(why) => return failed(Vec::new(), why),
    };
    let mut said = Vec::new();
    let read = if o.grammar_named {
        if own.explain {
            said.push(named_grammar(&o));
        }
        Ok(())
    } else {
        read_for_lines(&mut o, own.explain, &mut |note| said.push(note))
    };
    if let Err(why) = read {
        return failed(said, why);
    }
    if o.max_count == Some(0) {
        return (1, said);
    }
    take_choices();
    #[cfg(feature = "gpu")]
    take_shares();
    ANSWERING.set(true);
    let answered = run_lines(&o, &place, out, true, &mut |note| said.push(note));
    ANSWERING.set(false);
    match answered {
        Ok(status) => (status, said),
        Err(why) => failed(said, why),
    }
}

/// How many readings a resident keeps before it lets them all go and starts
/// again.
const HELD_TIES_MOST: usize = 1 << 16;

/// The grammar and why a tie read settled.
type Tie = (trex::pattern_reading::Grammar, trex::pattern_reading::Why);

/// The readings ties settled, kept in a resident: each by its key from
/// [`kept_under`] and the pattern's source.
static HELD_TIES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<(String, String), Tie>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// The words in which a tie read's grammar and why travel between a run and a
/// resident; `None` for a why no tie read gives.
fn tie_words(tie: Tie) -> Option<[&'static str; 2]> {
    use trex::pattern_reading::{Grammar, Why};
    let grammar = match tie.0 {
        Grammar::Tokens => "tokens",
        Grammar::Bytes => "bytes",
    };
    let why = match tie.1 {
        Why::SameSpans => "same-spans",
        Why::OnlyOneFinds => "only-one-finds",
        Why::Even => "even",
        Why::Hint | Why::Sigil | Why::OnlyOneParses | Why::BareWord | Why::Signs { .. } | Why::NoToken => return None,
    };
    Some([grammar, why])
}

/// The grammar and why [`tie_words`] wrote as `grammar` and `why`.
fn tie_of(grammar: &str, why: &str) -> Option<Tie> {
    use trex::pattern_reading::{Grammar, Why};
    let grammar = match grammar {
        "tokens" => Grammar::Tokens,
        "bytes" => Grammar::Bytes,
        _other => return None,
    };
    let why = match why {
        "same-spans" => Why::SameSpans,
        "only-one-finds" => Why::OnlyOneFinds,
        "even" => Why::Even,
        _other => return None,
    };
    Some((grammar, why))
}

/// `held` with `tie` kept for `key`, every reading let go first where it has
/// `most` already.
fn hold_in(held: &mut std::collections::HashMap<(String, String), Tie>, key: (String, String), tie: Tie, most: usize) {
    if held.len() >= most && !held.contains_key(&key) {
        held.clear();
    }
    held.insert(key, tie);
}

/// The readings this process keeps, taken whole where a thread that had the
/// lock panicked, since each entry is put in by one insert.
fn held_ties() -> std::sync::MutexGuard<'static, std::collections::HashMap<(String, String), Tie>> {
    match HELD_TIES.lock() {
        Ok(held) => held,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Answer a run's ask for a tie's reading: [`TIE_READING`] writes the grammar
/// and why kept for the input's key and the pattern, and nothing where none is
/// kept; [`TIE_KEEP`] keeps the reading the ask names.
pub(crate) fn answer_tie(ask: &Ask, out: &mut Answering<'_>) -> (u8, Vec<String>) {
    match (ask.command.as_str(), ask.args.as_slice()) {
        (TIE_READING, [key, src]) => {
            let held = held_ties().get(&(key.clone(), src.clone())).copied();
            let Some(tie) = held else {
                return (0, Vec::new());
            };
            let Some(words) = tie_words(tie) else {
                return (2, vec!["trex resident: a kept reading no tie read gives".to_string()]);
            };
            match out.write_all(words.join(" ").as_bytes()) {
                Ok(()) => (0, Vec::new()),
                Err(why) => (2, vec![format!("trex resident: the kept reading was not sent: {why}")]),
            }
        }
        (TIE_KEEP, [key, src, grammar, why]) => match tie_of(grammar, why) {
            Some(tie) => {
                hold_in(&mut held_ties(), (key.clone(), src.clone()), tie, HELD_TIES_MOST);
                (0, Vec::new())
            }
            None => (2, vec![format!("trex resident: no tie read gives {grammar} {why}")]),
        },
        (command, words) => (2, vec![format!("trex resident: {command} with {} words asks for no tie's reading", words.len())]),
    }
}

/// Where a tie's reading was looked for.
enum TieLook {
    /// The reading kept.
    Held(Tie),
    /// None kept, where one can be: in this resident, or in the resident that
    /// took the ask.
    Missing,
    /// No resident to keep one: TREX_RESIDENT=off, or none took the ask.
    NoResident,
}

/// The reading a resident keeps of the tie `src` under `key`, from
/// [`kept_under`]: looked up in place inside a resident, and otherwise got by
/// asking this build's resident.
fn look_for_tie(key: &str, src: &str) -> TieLook {
    if trex::resident::serving() {
        return match held_ties().get(&(key.to_string(), src.to_string())) {
            Some(tie) => TieLook::Held(*tie),
            None => TieLook::Missing,
        };
    }
    if trex::resident::turned_off() {
        return TieLook::NoResident;
    }
    let ask = Ask { command: TIE_READING.to_string(), folder: String::new(), args: vec![key.to_string(), src.to_string()], terminal: false, dumb: false, grep_colors: None };
    let (mut answer, mut said) = (Vec::new(), Vec::new());
    match trex::resident::ask(&ask, |text: &[u8]| answer.extend_from_slice(text), |message: &[u8]| said.extend_from_slice(message)) {
        Asked::Done(0) => {
            let text = String::from_utf8_lossy(&answer);
            match text.split_once(' ').and_then(|(grammar, why)| tie_of(grammar, why)) {
                Some(tie) => TieLook::Held(tie),
                None => TieLook::Missing,
            }
        }
        Asked::Done(status) => {
            trex::trace::event(format_args!("the resident did not look up a tie's reading, status {status}: {}", String::from_utf8_lossy(&said).trim_end()));
            TieLook::NoResident
        }
        Asked::NotTaken => TieLook::NoResident,
    }
}

/// Have the reading a tie read settled of `src` kept under `key`, from
/// [`kept_under`]: in place inside a resident, and otherwise by asking this
/// build's resident to keep it.
fn keep_tie(key: &str, src: &str, reading: &trex::pattern_reading::Reading) {
    let Some([grammar, why]) = tie_words((reading.grammar, reading.why)) else {
        return;
    };
    if trex::resident::serving() {
        hold_in(&mut held_ties(), (key.to_string(), src.to_string()), (reading.grammar, reading.why), HELD_TIES_MOST);
        return;
    }
    let ask = Ask {
        command: TIE_KEEP.to_string(),
        folder: String::new(),
        args: vec![key.to_string(), src.to_string(), grammar.to_string(), why.to_string()],
        terminal: false,
        dumb: false,
        grep_colors: None,
    };
    let mut said = Vec::new();
    match trex::resident::ask(&ask, |_text: &[u8]| {}, |message: &[u8]| said.extend_from_slice(message)) {
        Asked::Done(0) => {}
        Asked::Done(status) => trex::trace::event(format_args!("the resident did not keep a tie's reading, status {status}: {}", String::from_utf8_lossy(&said).trim_end())),
        Asked::NotTaken => trex::trace::event(format_args!("no resident took a tie's reading to keep")),
    }
}

/// The reading `tie` names of `src`, whose token reading is `as_tokens`: the
/// byte reading parsed again where the tie took it; `None` where it does not
/// parse.
fn held_reading(src: &str, as_tokens: &trex::pattern_reading::Reading, tie: Tie) -> Option<trex::pattern_reading::Reading> {
    use trex::pattern_reading::{Grammar, Reading, Why};
    let pattern = match tie.0 {
        Grammar::Tokens => as_tokens.pattern.clone(),
        Grammar::Bytes => match trex::parser::parse_bytes(src) {
            Ok(pattern) => pattern,
            Err(why) => {
                trex::trace::event(format_args!("{src:?} kept as a byte search does not parse: {}; the tie is read", why.msg));
                return None;
            }
        },
    };
    Some(Reading { grammar: tie.0, pattern, why: tie.1, close: tie.1 != Why::SameSpans, other_refused: None })
}

/// The switch that reads a pattern as the kind that `grammar` is not.
fn switch_for_the_other(grammar: trex::pattern_reading::Grammar) -> &'static str {
    match grammar {
        trex::pattern_reading::Grammar::Tokens => "for a regular expression, give -P or write it /PATTERN/",
        trex::pattern_reading::Grammar::Bytes => "for a TREX pattern, give -t",
    }
}

/// Why `src` is no pattern: the mistake, with a mark under its place. A string
/// neither kind takes gets both reasons where they differ, and a mistake in a
/// TREX pattern that is a valid regular expression gets the switch for one.
fn refusal(src: &str, why: &trex::pattern_reading::ReadError) -> String {
    use crate::out::pattern_error;
    use trex::pattern_reading::ReadError;
    let mistake = match why {
        ReadError::Hinted(_, e) | ReadError::Signed(_, e) => pattern_error(src, e),
        ReadError::Neither { tokens, bytes } if tokens == bytes => pattern_error(src, tokens),
        ReadError::Neither { tokens, bytes } => {
            format!("as a TREX pattern: {}\ntrex: as a regular expression: {}", pattern_error(src, tokens), pattern_error(src, bytes))
        }
    };
    match why.only_one_refused(src) {
        Some(grammar) => format!("{mistake}\nThis is read as {}; {}", grammar.described(), switch_for_the_other(grammar)),
        None => mistake,
    }
}

/// The line naming how the pattern `src` was read as `reading`: the kind of
/// pattern, why, and the switch for the other kind. `over` names the input over
/// which a tie was read, where one was, and `held` says the reading is what a
/// resident kept from a tie read over it before.
fn explanation(src: &str, reading: &trex::pattern_reading::Reading, over: Option<&str>, held: bool) -> String {
    let (taken, because, other) = (reading.grammar.described(), reading.reason(src, over), switch_for_the_other(reading.grammar));
    let kept = if held { ", as a search before this one found" } else { "" };
    format!("trex: read '{src}' as {taken}: {because}{kept}; {other}")
}

/// The line naming the switch that says what kind of pattern each one is, so
/// none is read by its form: one of `o`, and where it has none, the `--bytes` of
/// a report or a table.
fn named_grammar(o: &Options) -> String {
    let named = if o.tokens {
        o.given.iter().find(|(flag, _)| *flag == Flag::Tokens)
    } else {
        o.given.iter().rev().find(|(flag, _)| matches!(flag, Flag::Basic | Flag::Extended | Flag::Fixed | Flag::Perl))
    };
    let Some((flag, written)) = named else {
        return "trex: --bytes is given, so each pattern is read as a regular expression".to_string();
    };
    let kind = match flag {
        Flag::Tokens => "a TREX pattern",
        Flag::Perl => "a regular expression",
        Flag::Extended => "an extended regular expression, as grep reads one",
        Flag::Fixed => "plain text",
        _ => "a basic regular expression, as grep reads one",
    };
    format!("trex: {written} is given, so each pattern is read as {kind}")
}

#[cfg(test)]
mod one_search_tests {
    use super::*;

    fn inferred(words: &[&str]) -> Result<Options, String> {
        let args: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
        let mut o = match parsed_as(&args, &Place::here(), Form::Bare) {
            Ok(Parsed::Run(o)) => o,
            Ok(Parsed::Said(text)) => return Err(text),
            Ok(Parsed::Help) => return Err("help".to_string()),
            Err(why) => return Err(why),
        };
        read_for_lines(&mut o, false, &mut |_note| {})?;
        Ok(*o)
    }

    #[test]
    fn under_spans_scan_s_own_options_are_taken_with_their_values() {
        let words = |list: &[&str]| list.iter().map(|word| (*word).to_string()).collect::<Vec<String>>();
        let taken = take_own(&words(&["--spans", "--json", "--format", "${0}", "--text", "abc", "-c", "P"]));
        let (own, rest) = match taken {
            Ok(taken) => taken,
            Err(why) => panic!("{why}"),
        };
        assert!(own.spans);
        assert_eq!(own.scan_args, words(&["--json", "--format", "${0}", "--text", "abc"]));
        assert_eq!(rest, words(&["-c", "P"]));
        let attached = ["--spans", "--json", "--format=${0}=x", "--text=abc", "--shape=t = `a`", "--stats=line", "-c", "P"];
        let (own, rest) = match take_own(&words(&attached)) {
            Ok(taken) => taken,
            Err(why) => panic!("{why}"),
        };
        let given = ["--json", "--format", "${0}=x", "--text", "abc", "--shape", "t = `a`", "--stats=line"];
        assert_eq!((own.scan_args.clone(), rest), (words(&given), words(&["-c", "P"])));
        assert_eq!(own.text(), Some("abc"));
        let (plain, rest) = match take_own(&words(&["--json", "P"])) {
            Ok(taken) => taken,
            Err(why) => panic!("{why}"),
        };
        assert!(!plain.spans && plain.scan_args.is_empty(), "without --spans scan's options stay for trex grep's parser");
        assert_eq!(rest, words(&["--json", "P"]));
        assert!(!names_flag(&words(&["-e", "--spans", "f"]), &["--spans"]), "a pattern spelled --spans is not a flag");
        assert!(take_own(&words(&["--spans", "--format"])).is_err());
        let (table, rest) = match take_own(&words(&["--top", "${k}", "--sum", "${n}", "-i", "P", "f"])) {
            Ok(taken) => taken,
            Err(why) => panic!("{why}"),
        };
        assert_eq!(table.table, Some(("top".to_string(), "${k}".to_string())));
        assert_eq!(table.scan_args, words(&["--sum", "${n}"]));
        assert_eq!(rest, words(&["-i", "P", "f"]));
        assert!(table_option("--p99") == Some(true) && table_option("--p").is_none());
        for refused in [&["--spans", "--top", "${k}"][..], &["--top", "${a}", "--uniq", "${b}"]] {
            assert!(take_own(&words(refused)).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn an_explanation_names_the_grammar_taken_and_why() {
        use trex::pattern_reading::{Grammar, read, read_over};
        let said = |src: &str, hint: Option<Grammar>, over: Option<(&[u8], &str)>| {
            let reading = match over {
                Some((input, _name)) => read_over(src, hint, input),
                None => read(src, hint),
            };
            match reading {
                Ok(reading) => explanation(src, &reading, over.map(|(_input, name)| name), false),
                Err(why) => panic!("{src}: {why:?}"),
            }
        };
        let cases = [
            (said("alpha", None, None), "read 'alpha' as a TREX pattern: one word matches that whole word, \"alpha\"; for a regular expression, give -P"),
            (said("/ab/i", None, None), "as a regular expression: text between slashes, /PATTERN/FLAGS, is a regular expression; for a TREX pattern, give -t"),
            (said("[a-z]+x", None, None), "as a regular expression: it has 0 signs of a TREX pattern and 1 of a regular expression; for a TREX pattern"),
            (said("\\W \\N", None, None), "read '\\W \\N' as a TREX pattern: it is not valid as a regular expression: \\N is not"),
            (said("x", Some(Grammar::Bytes), None), "as a regular expression: an option names it"),
            (said("a b", None, None), "it can be read as both kinds, and a TREX pattern is the default"),
            (said("a b", None, Some((b"a b\n", "notes.txt"))), "both kinds find the same matches in notes.txt"),
            (said("a b", None, Some((b"a b, a  b\n", "notes.txt"))), "both kinds find matches in notes.txt, and a TREX pattern is the default"),
            (said("a b", None, Some((b"xa by\n", "notes.txt"))), "as a regular expression: this kind finds a match in notes.txt where the other finds none; for a TREX pattern, give -t"),
        ];
        for (line, expected) in cases {
            assert!(line.starts_with("trex: read "), "{line}");
            assert!(line.contains(expected), "{line}\nshould contain: {expected}");
        }
        let held = match read_over("a b", None, b"a b\n") {
            Ok(reading) => explanation("a b", &reading, Some("notes.txt"), true),
            Err(why) => panic!("a b: {why:?}"),
        };
        assert!(held.contains("both kinds find the same matches in notes.txt, as a search before this one found; for a regular expression"), "{held}");
    }

    /// Each line is compared alone and under the run's switches, and the first
    /// piece where the two kinds find different matches decides, however far into
    /// the input it is.
    #[test]
    fn a_tie_is_decided_by_the_first_piece_whose_lines_differ() {
        use trex::pattern_reading::{Grammar, TIE_PIECE, Why};
        let under = |o: &Options, text: &str| match tie_over_lines("a b", o, text.as_bytes()) {
            Ok(tie) => tie,
            Err(why) => panic!("{why}"),
        };
        let plain = Options::default();
        let (same, other) = ("a b\n".repeat(TIE_PIECE), "zz\n".repeat(TIE_PIECE));
        let far = "zz\n".repeat(STATES_ACROSS_CORES);
        for (text, tie) in [
            (String::new(), (Grammar::Tokens, Why::SameSpans)),
            (same.clone(), (Grammar::Tokens, Why::SameSpans)),
            ("a\nb\n".to_string(), (Grammar::Tokens, Why::SameSpans)),
            ("a b, a  b\n".to_string(), (Grammar::Tokens, Why::Even)),
            (format!("{same}{other}xa by\n{other}a  b\n"), (Grammar::Bytes, Why::OnlyOneFinds)),
            (format!("{same}{other}a  b\n{other}xa by\n"), (Grammar::Tokens, Why::OnlyOneFinds)),
            (format!("{far}xa by\n{other}a  b\n"), (Grammar::Bytes, Why::OnlyOneFinds)),
            (format!("{far}{far}"), (Grammar::Tokens, Why::SameSpans)),
            ("a\0b\nxa by\0".to_string(), (Grammar::Bytes, Why::OnlyOneFinds)),
        ] {
            assert_eq!(under(&plain, &text), tie, "{} bytes that end in {:?}", text.len(), &text[text.len().saturating_sub(20)..]);
        }
        assert_eq!(under(&plain, "A  B\n"), (Grammar::Tokens, Why::SameSpans));
        assert_eq!(under(&Options { fold: true, ..Options::default() }, "A  B\n"), (Grammar::Tokens, Why::OnlyOneFinds));
        assert_eq!(under(&Options { word: true, ..Options::default() }, "xa by\n"), (Grammar::Tokens, Why::SameSpans));
        assert_eq!(under(&Options { null_data: true, ..Options::default() }, "xa by\nx\0"), (Grammar::Bytes, Why::OnlyOneFinds));
        let with_no_bytes = tie_over_lines("(|\"x\")", &plain, b"a b\n\nc\n");
        assert_eq!(with_no_bytes, Ok((Grammar::Bytes, Why::OnlyOneFinds)), "a match of no bytes selects its line");
    }

    #[test]
    fn a_refusal_says_what_is_wrong_once_where_both_kinds_agree() {
        let said = |src: &str| match trex::pattern_reading::read(src, None) {
            Ok(reading) => panic!("{src} is read as {:?}", reading.grammar),
            Err(why) => refusal(src, &why),
        };
        assert_eq!(said("(a"), "pattern error at byte 2: expected ')'\n  (a\n    ^");
        assert_eq!(
            said("\\R{>1000}"),
            "pattern error at byte 3: \"1000\" is not a duration; write the unit: 500ms, 2s, 3h20m\n  \\R{>1000}\n     ^",
            "the condition is TREX's alone, so its message is"
        );
        let mistyped = said("@shpe:rare");
        assert!(mistyped.contains("did you mean @shape?"), "{mistyped}");
        assert!(mistyped.ends_with("\nThis is read as a TREX pattern; for a regular expression, give -P or write it /PATTERN/"), "{mistyped}");
        let both = said("* @return");
        assert!(both.starts_with("as a TREX pattern: pattern error at byte 3: @return is no name in a TREX pattern"), "{both}");
        assert!(both.contains("\ntrex: as a regular expression: pattern error at byte 0: `*` has nothing before it to repeat"), "{both}");
    }

    #[test]
    fn a_tie_s_reading_travels_as_two_words_and_only_a_tie_read_s_does() {
        use trex::pattern_reading::{Grammar, Why};
        for grammar in [Grammar::Tokens, Grammar::Bytes] {
            for why in [Why::SameSpans, Why::OnlyOneFinds, Why::Even] {
                let Some([written_grammar, written_why]) = tie_words((grammar, why)) else {
                    panic!("{grammar:?} {why:?} is what a tie read gives");
                };
                assert_eq!(tie_of(written_grammar, written_why), Some((grammar, why)), "{written_grammar} {written_why}");
            }
        }
        for why in [Why::Hint, Why::Sigil, Why::OnlyOneParses, Why::BareWord, Why::Signs { tokens: 1, bytes: 0 }] {
            assert_eq!(tie_words((Grammar::Tokens, why)), None, "{why:?}");
        }
        assert_eq!(tie_of("tokens", "hint"), None);
        assert_eq!(tie_of("words", "even"), None);
    }

    #[test]
    fn the_kept_readings_are_let_go_together_once_they_reach_the_bound() {
        use trex::pattern_reading::{Grammar, Why};
        let key = |text: &str| (text.to_string(), "a b".to_string());
        let mut held = std::collections::HashMap::new();
        hold_in(&mut held, key("one"), (Grammar::Tokens, Why::Even), 2);
        hold_in(&mut held, key("two"), (Grammar::Bytes, Why::OnlyOneFinds), 2);
        hold_in(&mut held, key("two"), (Grammar::Tokens, Why::SameSpans), 2);
        assert_eq!(held.len(), 2, "a key kept again replaces its reading and lets none go");
        assert_eq!(held.get(&key("two")), Some(&(Grammar::Tokens, Why::SameSpans)));
        hold_in(&mut held, key("three"), (Grammar::Bytes, Why::Even), 2);
        assert_eq!(held.len(), 1, "a new key at the bound lets the rest go");
        assert_eq!(held.get(&key("three")), Some(&(Grammar::Bytes, Why::Even)));
    }

    /// What the command line `words` of `form` comes to: the search's options,
    /// or `Err` with "help", the text it says, or why it is refused.
    fn read(words: &[&str], form: Form) -> Result<Options, String> {
        let args: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
        match parsed_as(&args, &Place::here(), form) {
            Ok(Parsed::Run(o)) => Ok(*o),
            Ok(Parsed::Said(text)) => Err(text),
            Ok(Parsed::Help) => Err("help".to_string()),
            Err(why) => Err(why),
        }
    }

    #[test]
    fn the_one_search_reads_h_as_help_and_trex_grep_as_no_filename() {
        for words in [&["-h"][..], &["-nh", "x", "-"], &["x", "-", "--help"], &["x", "--he"]] {
            assert_eq!(read(words, Form::Bare).err().as_deref(), Some("help"), "{words:?}");
        }
        let named = read(&["-e", "-h", "-"], Form::Bare).expect("-e takes -h as its pattern");
        assert_eq!(named.patterns, [b"-h".to_vec()]);
        let grep = read(&["-nh", "x", "-"], Form::Grep).expect("trex grep's -h");
        assert_eq!(grep.with_name, Some(false));
        assert!(grep.line_number);
        let version = read(&["x", "-V"], Form::Bare).err().expect("the one search's version");
        assert!(version.starts_with("trex ") && !version.starts_with("trex grep"), "{version}");
    }

    #[test]
    fn each_switch_is_kept_as_written() {
        let o = read(&["-n5", "--with-f", "-e", "x", "-"], Form::Bare).expect("a search");
        let given: Vec<&str> = o.given.iter().map(|(_, written)| written.as_str()).collect();
        assert_eq!(given, ["-n", "-5", "--with-f", "-e"]);
        assert!(o.given[0].0 == Flag::LineNumber && o.given[1].0 == Flag::Context && o.given[2].0 == Flag::WithName);
    }

    #[test]
    fn a_switch_s_value_is_never_taken_for_a_selection() {
        let words = |list: &[&str]| list.iter().map(|word| (*word).to_string()).collect::<Vec<String>>();
        for switch in ["-e", "--regexp", "-ie", "-A", "--max-count"] {
            assert!(takes_the_next_word(switch), "{switch}");
            let args = words(&[switch, "--first", "app.log"]);
            assert_eq!(take_own(&args), Ok((OwnFlags::default(), args.clone())), "{switch}");
        }
        for switch in ["-e5", "--regexp=x", "-n", "--count", "-", "--", "word", "-q7"] {
            assert!(!takes_the_next_word(switch), "{switch}");
        }
    }

    #[test]
    fn the_one_search_reads_each_pattern_by_inference() {
        let tokens = inferred(&["\\N", "-"]).expect("a token pattern");
        assert!(tokens.tokens);
        let bytes = inferred(&["[a-z]+x", "-"]).expect("a byte search");
        assert!(!bytes.tokens && bytes.reading == Reading::Perl);
        let sigil = inferred(&["/ab/i", "-"]).expect("a sigil");
        assert_eq!(sigil.patterns, [b"(?i)ab".to_vec()]);
        let word = inferred(&["alpha", "-"]).expect("a bare word");
        assert!(word.tokens);
        assert_eq!(word.patterns, [b"\"alpha\"".to_vec()], "a bare word runs as the token equal to it");
        let mixed = inferred(&["-e", "\\N", "-e", "[a-z]+x", "-"]).expect("patterns of two grammars run together");
        assert!(mixed.tokens);
        assert_eq!(mixed.patterns, [b"\\N".to_vec()]);
        assert_eq!(mixed.byte_patterns, [b"[a-z]+x".to_vec()]);
    }

    #[test]
    fn the_one_search_s_own_flags_are_taken_out_of_the_arguments() {
        let words = |list: &[&str]| list.iter().map(|word| (*word).to_string()).collect::<Vec<String>>();
        let first = OwnFlags { selection: Some(Selection { last: false, count: "10".to_string() }), ..OwnFlags::default() };
        assert_eq!(take_own(&words(&["--first", "10", "app.log"])), Ok((first, words(&["app.log"]))));
        let last = OwnFlags { selection: Some(Selection { last: true, count: "3".to_string() }), ..OwnFlags::default() };
        assert_eq!(take_own(&words(&["x", "--last=3", "f"])), Ok((last, words(&["x", "f"]))));
        let window = OwnFlags { window: Some(("5..9".to_string(), Select::Range { from: Some(5), to: Some(9) })), ..OwnFlags::default() };
        assert_eq!(take_own(&words(&["--lines", "5..9", "f"])), Ok((window, words(&["f"]))));
        assert_eq!(take_own(&words(&["--", "--first", "1"])), Ok((OwnFlags::default(), words(&["--", "--first", "1"]))));
        let explained = OwnFlags { explain: true, ..OwnFlags::default() };
        assert_eq!(take_own(&words(&["x", "--explain", "f"])), Ok((explained, words(&["x", "f"]))));
        for refused in [&["--first", "ten"][..], &["--last"], &["--first", "1", "--last", "2"], &["--lines", "9..5"], &["--lines=1..2", "--lines", "3"], &["--explain=yes"]] {
            assert!(take_own(&words(refused)).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn a_switch_naming_a_grammar_is_seen_and_the_inference_left_out() {
        for (switch, named) in [("-t", true), ("-P", true), ("-E", true), ("-F", true), ("-G", true), ("-i", false)] {
            let args: Vec<String> = [switch, "x", "-"].iter().map(|word| (*word).to_string()).collect();
            match parsed(&args, &Place::here()) {
                Ok(Parsed::Run(o)) => assert_eq!(o.grammar_named, named, "{switch}"),
                Ok(Parsed::Said(text)) => panic!("{switch} said {text}"),
                Ok(Parsed::Help) => panic!("{switch} asked for help"),
                Err(why) => panic!("{switch}: {why}"),
            }
        }
    }
}

/// Whether this run reads its patterns or an input from the standard input, which
/// stays here, since a resident has none of it.
fn reads_the_standard_input(o: &Options) -> bool {
    o.patterns_piped || o.operands.iter().any(|operand| operand == "-")
}

/// Whether this run's inputs are worth a line to a resident by the fixed rule: a
/// walk, or files enough that the search outweighs the line, and nothing read
/// from the standard input.
fn worth_asking(o: &Options) -> bool {
    if reads_the_standard_input(o) {
        return false;
    }
    let mut total = 0;
    for operand in &o.operands {
        match std::fs::metadata(operand) {
            Ok(about) if about.is_dir() => return true,
            Ok(about) => total += about.len(),
            Err(_the_run_reports_it) => {}
        }
        if total >= WORTH_ASKING {
            return true;
        }
    }
    o.operands.is_empty()
}

/// Whether a run of the one search is one trex grep's fixed rule sends to a
/// resident: [`worth_asking`], where a run that names no input has nothing
/// waiting on its standard input, as trex grep's run checks.
fn worth_a_resident(o: &Options) -> bool {
    if o.operands.is_empty() && !o.everything {
        let mut input = io::stdin().lock();
        match input_is_waiting(&mut input) {
            Ok(false) => {}
            Ok(true) => return false,
            Err(why) => {
                trex::trace::event(format_args!("whether the standard input waits: {why}; the search runs here"));
                return false;
            }
        }
    }
    worth_asking(o)
}

/// Have a live resident run the one search `words`, the words after `trex`, where
/// trex grep's fixed rule would send the run to one, showing what it shows and
/// giving its exit status, as trex grep's run asks ([`answer_one_search`]): a run
/// with none of the one search's own switches (`own`: spans, the tables, a
/// selection or a window of lines), whose patterns the resident reads as the run
/// reads them, its terminal's colors carried in the ask. `None` leaves the run to
/// search for itself.
fn one_search_through_a_resident(words: &[String], own: &OwnFlags, o: &Options, place: &Place) -> Option<ExitCode> {
    let own_switch = own.spans || own.table.is_some() || own.selection.is_some() || own.window.is_some();
    if own_switch || trex::resident::turned_off() || trex::resident::serving() || !worth_a_resident(o) {
        return None;
    }
    trex::resident::alive()?;
    let folder = match std::env::current_dir() {
        Ok(folder) => folder.to_str()?.to_string(),
        Err(why) => {
            trex::trace::event(format_args!("this run's folder: {why}; the search runs here"));
            return None;
        }
    };
    let ask = Ask { command: ONE_SEARCH.to_string(), folder, args: words.to_vec(), terminal: place.terminal, dumb: place.dumb, grep_colors: place.grep_colors.clone() };
    let mut out = Output::standard(place.terminal);
    let text = |text: &[u8]| {
        if let Err(e) = out.write_all(text).and_then(|()| out.flush()) {
            write_failed(&e);
        }
    };
    let message = |message: &[u8]| {
        if let Err(e) = io::stderr().write_all(message) {
            write_failed(&e);
        }
    };
    match trex::resident::ask(&ask, text, message) {
        trex::resident::Asked::NotTaken => None,
        trex::resident::Asked::Done(status) => {
            trex::trace::rung("search", "the resident", 0);
            Some(ExitCode::from(status))
        }
    }
}

/// Have a resident run this, where one is alive and takes it, showing what it
/// shows, and give its exit status. `None` leaves the run to search for itself.
/// The fixed rule ([`worth_asking`]) decides which way the run goes.
fn through_a_resident(args: &[String], o: &Options, place: &Place) -> Option<u8> {
    if trex::resident::turned_off() || reads_the_standard_input(o) {
        return None;
    }
    if o.operands.is_empty() && !o.everything {
        let mut input = io::stdin().lock();
        match input_is_waiting(&mut input) {
            Ok(false) => {}
            Ok(true) => return None,
            Err(_the_run_reports_it) => return None,
        }
    }
    let folder = match std::env::current_dir() {
        Ok(folder) => folder.to_str().map(str::to_string)?,
        Err(_the_run_reports_what_it_cannot_read) => return None,
    };
    if !worth_asking(o) {
        return None;
    }
    let ask = Ask { command: "grep".to_string(), folder, args: args.to_vec(), terminal: place.terminal, dumb: place.dumb, grep_colors: place.grep_colors.clone() };
    let mut out = Output::standard(place.terminal);
    let text = |text: &[u8]| {
        if let Err(e) = out.write_all(text).and_then(|()| out.flush()) {
            write_failed(&e);
        }
    };
    let message = |message: &[u8]| {
        let mut stderr = io::stderr();
        if let Err(e) = stderr.write_all(message) {
            write_failed(&e);
        }
    };
    match trex::resident::ask(&ask, text, message) {
        Asked::NotTaken => None,
        Asked::Done(status) => {
            trex::trace::rung("grep", "the resident", 0);
            finish_output(&mut out);
            Some(status)
        }
    }
}

/// Wait for the start of the resident this run began, where it began one, and say
/// what kept it from starting. A failure to start one costs a later run nothing but
/// its warmth.
fn leave_a_resident(starting: Option<std::thread::JoinHandle<io::Result<()>>>) {
    let Some(starting) = starting else {
        return;
    };
    match starting.join() {
        Ok(Ok(())) => {}
        Ok(Err(why)) => eprintln!("trex: starting the resident: {why}"),
        Err(_panicked) => eprintln!("trex: starting the resident: the thread starting it panicked"),
    }
}

/// Start the device on this thread, which is the resident's answering thread. A host
/// with no device answers from the cores.
pub(crate) fn start_device() {
    #[cfg(feature = "gpu")]
    {
        let (doorbell, asks) = std::sync::mpsc::channel();
        let (started, start) = std::sync::mpsc::channel();
        let (tell, told) = std::sync::mpsc::channel();
        SHARES.with_borrow_mut(|shares| shares.told = Some(told));
        if let Err(e) = std::thread::Builder::new().name("trex device".to_string()).spawn(move || hold_the_device(asks, started, tell)) {
            trex::trace::rung("grep", "no device thread", e.to_string().len());
            return;
        }
        match start.recv() {
            Ok(Ok(())) => {
                match DOORBELL.set(doorbell) {
                    Ok(()) => {}
                    Err(_rung_before) => unreachable!("a resident starts its device once"),
                }
                DEVICE_UP.store(true, Ordering::Release);
            }
            Ok(Err(why)) => trex::trace::rung("grep", "no device", why.len()),
            Err(_device_thread_gone) => trex::trace::rung("grep", "no device", 0),
        }
    }
}

/// Start the thread that sketches the large files searches note, on any host, so
/// a later search of one of them reads only the slots its sketch leaves in, and
/// makes the token and word readings and the device's files the asks note. The
/// sketches it makes come to this thread, the resident's answering thread.
pub(crate) fn start_sketches() {
    let (bell, inbox) = std::sync::mpsc::channel();
    if let Err(_started_before) = SKETCH_BELL.set(bell) {
        return;
    }
    let (tell, told) = std::sync::mpsc::channel();
    CHOICES.with_borrow_mut(|choices| choices.told = Some(told));
    if let Err(why) = std::thread::Builder::new().name("trex sketches".to_string()).spawn(move || keep_sketches(&inbox, tell)) {
        eprintln!("trex resident: the thread that sketches files did not start: {why}");
    }
}

/// Sketch the files the asks note, and make the readings and the device's files
/// they note, while no ask is answered, until the resident ends. A file still
/// waiting when an ask comes is sketched in the next pause, which the end of every
/// answer rings in.
fn keep_sketches(inbox: &std::sync::mpsc::Receiver<ToKeeper>, tell: std::sync::mpsc::Sender<Choice>) {
    let mut keeper = Keeper::new(tell);
    let mut wait: Option<std::time::Duration> = None;
    loop {
        let came = match wait {
            None => match inbox.recv() {
                Ok(message) => Some(message),
                Err(_every_bell_gone) => break,
            },
            Some(gap) => match inbox.recv_timeout(gap) {
                Ok(message) => Some(message),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            },
        };
        // What comes during an ask waits for the ask's end: a message to a thread
        // waiting on its inbox wakes it, which costs the sender a call into the
        // host, so this thread waits here instead, where the ask's notes reach the
        // inbox without waking anything, and it takes no core from the ask.
        while ASKING.load(Ordering::Acquire) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        if let Some(message) = came {
            keeper.take(message);
        }
        loop {
            match inbox.try_recv() {
                Ok(message) => keeper.take(message),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            }
        }
        wait = keeper.pause();
    }
}

/// What the thread that sketches files keeps between asks.
struct Keeper {
    /// Files waiting to be sketched.
    pending: Vec<std::path::PathBuf>,
    /// The sketch pass an ask put off, with the parts it read, which the next
    /// pause takes on from where it stopped.
    put_off: Option<SketchParts>,
    /// The pass of a file's token reading an ask put off, with the parts it read,
    /// which the next pause takes on from where it stopped.
    lines_put_off: Option<ReadingParts>,
    /// The pass of a file's scan's token reading an ask put off, as above.
    scan_put_off: Option<ReadingParts>,
    /// The pass of a file's word reading an ask put off, as above.
    words_put_off: Option<ReadingParts>,
    /// Files a token search read, waiting for their token readings.
    for_tokens: Vec<std::path::PathBuf>,
    /// Files a scan read whole, waiting for their scan's token readings.
    for_scans: Vec<std::path::PathBuf>,
    /// Files a search under `-w` read, waiting for their word readings.
    for_words: Vec<std::path::PathBuf>,
    /// The sketches the resident keeps.
    sketches: Sketches,
    /// Those sketches as a search reads them, as last told to the resident's
    /// answering thread.
    view: Arc<SketchView>,
    /// Where the sketches made go.
    tell: std::sync::mpsc::Sender<Choice>,
    /// The files the asks noted for the device, which it takes once no file
    /// waits to be sketched.
    #[cfg(feature = "gpu")]
    for_the_device: Vec<std::path::PathBuf>,
    /// Whether an ask was answered since the device was last rung to take files.
    #[cfg(feature = "gpu")]
    take_due: bool,
}

impl Keeper {
    /// A keeper that tells the resident's answering thread through `tell`.
    fn new(tell: std::sync::mpsc::Sender<Choice>) -> Keeper {
        Keeper {
            pending: Vec::new(),
            put_off: None,
            lines_put_off: None,
            scan_put_off: None,
            words_put_off: None,
            for_tokens: Vec::new(),
            for_scans: Vec::new(),
            for_words: Vec::new(),
            sketches: Sketches::new(),
            view: Arc::default(),
            tell,
            #[cfg(feature = "gpu")]
            for_the_device: Vec::new(),
            #[cfg(feature = "gpu")]
            take_due: false,
        }
    }

    /// Take `message`.
    fn take(&mut self, message: ToKeeper) {
        match message {
            ToKeeper::Noted(path) => self.pending.push(path),
            ToKeeper::ForScan(path) => self.for_scans.push(path),
            ToKeeper::ForTokens(path) => self.for_tokens.push(path),
            ToKeeper::ForWords(path) => self.for_words.push(path),
            #[cfg(feature = "gpu")]
            ToKeeper::ForTheDevice(path) => self.for_the_device.push(path),
            ToKeeper::Answered => {
                #[cfg(feature = "gpu")]
                {
                    self.take_due = true;
                }
            }
        }
    }

    /// Sketch the files waiting, while no ask is answered.
    fn sketch_pending(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.pending.retain(|path| seen.insert(path.clone()));
        let mut touched = Vec::new();
        while !ASKING.load(Ordering::Acquire) && !self.pending.is_empty() {
            let path = self.pending.remove(0);
            match sketch_file(&mut self.sketches, &path, &mut self.put_off) {
                Ok(Sketching::Done { touched: changed }) => touched.extend(changed),
                Ok(Sketching::PutOff) => {
                    self.pending.insert(0, path);
                    break;
                }
                Err(why) => eprintln!("trex resident: sketching {}: {why}", path.display()),
            }
        }
        self.publish(&touched);
    }

    /// Make the readings of the files token searches, scans and searches under
    /// `-w` read, while no ask is answered, each kept with its file's sketch: a
    /// file with no sketch, or one whose sketch is of the file as it was, gets
    /// its reading once a search or a scan notes it again.
    fn make_pending_readings(&mut self) {
        let mut touched = Vec::new();
        for which in [HeldReading::Lines, HeldReading::Scan, HeldReading::Words] {
            let mut waiting = std::mem::take(match which {
                HeldReading::Lines => &mut self.for_tokens,
                HeldReading::Scan => &mut self.for_scans,
                HeldReading::Words => &mut self.for_words,
            });
            let mut seen = std::collections::HashSet::new();
            waiting.retain(|path| seen.insert(path.clone()));
            let put_off = match which {
                HeldReading::Lines => &mut self.lines_put_off,
                HeldReading::Scan => &mut self.scan_put_off,
                HeldReading::Words => &mut self.words_put_off,
            };
            while !ASKING.load(Ordering::Acquire) && !waiting.is_empty() {
                let path = waiting.remove(0);
                match make_reading(&mut self.sketches, &path, which, put_off) {
                    Ok(Sketching::Done { touched: changed }) => touched.extend(changed),
                    Ok(Sketching::PutOff) => {
                        waiting.insert(0, path);
                        break;
                    }
                    Err(why) => eprintln!("trex resident: the {} of {}: {why}", which.name(), path.display()),
                }
            }
            match which {
                HeldReading::Lines => self.for_tokens = waiting,
                HeldReading::Scan => self.for_scans = waiting,
                HeldReading::Words => self.for_words = waiting,
            }
        }
        self.publish(&touched);
    }

    /// Tell the resident's answering thread the sketches as they are now, where
    /// those of the files of `touched` changed.
    fn publish(&mut self, touched: &[std::path::PathBuf]) {
        if touched.is_empty() {
            return;
        }
        self.view = Arc::new(self.sketches.view());
        if let Err(_answering_thread_gone) = self.tell.send(Choice::Sketches(Arc::clone(&self.view))) {
            trex::trace::rung("grep", "the resident's answering thread is gone", 0);
        }
    }

    /// Do what this pause allows while no ask is answered: sketch the files
    /// waiting, make the readings they want, and ring the device to take the files
    /// the asks noted. Gives how long to wait for a message before looking again,
    /// `None` to wait for one.
    fn pause(&mut self) -> Option<std::time::Duration> {
        if ASKING.load(Ordering::Acquire) {
            return Some(std::time::Duration::ZERO);
        }
        self.sketch_pending();
        if !self.pending.is_empty() {
            return None;
        }
        self.make_pending_readings();
        if !self.for_tokens.is_empty() || !self.for_words.is_empty() {
            return None;
        }
        // A sketch narrows a search before its first byte and a file on the device
        // does not, and the two read the memory a pause has between them, so the
        // device takes the files the asks noted only once none waits to be sketched.
        #[cfg(feature = "gpu")]
        if std::mem::take(&mut self.take_due) {
            let noted = std::mem::take(&mut self.for_the_device);
            if ring(DeviceAsk::Take { noted }).is_none() && DEVICE_UP.load(Ordering::Acquire) {
                trex::trace::rung("grep", "no device to take the files", 0);
            }
        }
        None
    }
}

/// How far the sketching of a file got.
enum Sketching {
    /// The file is kept as it is now with the readings asked for, or needs none.
    /// `touched` has the files whose readings changed: this one where it gained
    /// one, and those let go once the memory limit left them no sketch.
    Done { touched: Vec<std::path::PathBuf> },
    /// An ask came before the file's every part was read, and the file waits for
    /// the next pause.
    PutOff,
}

/// Sketch the file at `path` as it is now, where it is large enough for one and
/// the resident keeps none of it as it is now. A pass an ask put off is kept in
/// `put_off`, and the next pass of the same file as it is now reads only the
/// parts that one left.
fn sketch_file(sketches: &mut Sketches, path: &Path, put_off: &mut Option<SketchParts>) -> Result<Sketching, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let (len, modified) = stamp(&file.metadata().map_err(|e| e.to_string())?);
    if len < SKETCH_FROM || sketches.holds(path, len, modified) {
        return Ok(Sketching::Done { touched: Vec::new() });
    }
    // SAFETY: the file is mapped for the length of its sketching, as the device's
    // files are while it takes them.
    let bytes = unsafe { memmap2::Mmap::map(&file) }.map_err(|e| e.to_string())?;
    if bytes.len() as u64 != len {
        // Written since its length was read: sketched once a search notes it again.
        return Ok(Sketching::Done { touched: Vec::new() });
    }
    let resumed = match put_off.take() {
        Some(kept) if kept.path == path && kept.len == len && kept.modified == modified => Some(kept),
        _none_of_this_file => None,
    };
    let mut parts = match resumed {
        Some(kept) => kept,
        None => {
            // A pass's parts count against the memory limit from before it reads any
            // part until they are made a sketch, as the readings the pass makes will:
            // where they do not fit, the pass does not begin, and the file is
            // sketched once an ask notes it again and they fit.
            let size = SketchParts::bytes_for(bytes.len());
            let Some(counted) = trex::lattice::memory::Held::admit(size) else {
                trex::trace::event(format_args!("sketching {} does not begin: its parts' {size} bytes do not fit the memory limit", path.display()));
                return Ok(Sketching::Done { touched: Vec::new() });
            };
            let mut parts = SketchParts::new(path, len, modified, bytes.len());
            parts.counted = Some(counted);
            parts
        }
    };
    trex::trace::event(format_args!("sketching {} ({len} bytes), {} of {} parts read before", path.display(), parts.read_whole(), parts.read.len()));
    if !sketch_parts(&bytes, &mut parts, &|| ASKING.load(Ordering::Acquire)) {
        trex::trace::event(format_args!("sketching {} put off for an ask, {} of {} parts read", path.display(), parts.read_whole(), parts.read.len()));
        *put_off = Some(parts);
        return Ok(Sketching::PutOff);
    }
    let (sketch, feeds, across, first_nul) = parts.into_sketch(bytes.len());
    let head = bytes[..bytes.len().min(512)].to_vec();
    let (encoding, mark) = Encoding::declared(&head);
    let marked = mark > 0 && encoding != Encoding::Utf8;
    drop(bytes);
    let lattice = Arc::new(trex::lattice::Lattice::new());
    if lattice.keep_sketch(sketch).is_err() || lattice.keep_feeds(Arc::new(feeds)).is_err() {
        trex::trace::event(format_args!("{} is not kept: its sketch does not fit the memory limit", path.display()));
        return Ok(Sketching::Done { touched: Vec::new() });
    }
    let mut touched = sketches.keep(path.to_path_buf(), Sketched { len, modified, first_nul, marked, head, across, lattice });
    touched.push(path.to_path_buf());
    trex::trace::event(format_args!("sketched {}", path.display()));
    Ok(Sketching::Done { touched })
}

/// A file's sketch as far as its passes have read it: the file as it was when the
/// first pass began, the words of its sketch and the line-feed counts of its slots,
/// and for each part of the sketch whether it was read whole and the first NUL in
/// it. A pass an ask put off is kept so, and the next pass reads only the parts it
/// left. A part left partway has bits of the trigrams read in it, which reading
/// the part whole sets again, so only a part read whole counts as read.
struct SketchParts {
    path: std::path::PathBuf,
    len: u64,
    modified: u128,
    words: Vec<u64>,
    feeds: Vec<u32>,
    read: Vec<bool>,
    nul: Vec<Option<usize>>,
    /// The parts' bytes counted against the memory limit from before the pass
    /// read any part, given back once the parts are made a sketch or let go.
    counted: Option<trex::lattice::memory::Held>,
}

impl SketchParts {
    /// No part read yet of the file at `path`, `len` bytes long and last written at
    /// `modified`, mapped as a buffer of `bytes` bytes.
    fn new(path: &Path, len: u64, modified: u128, bytes: usize) -> SketchParts {
        let words = vec![0u64; GramSketch::words_for(bytes)];
        let parts = words.len() / GramSketch::PART_WORDS;
        SketchParts {
            path: path.to_path_buf(),
            len,
            modified,
            words,
            feeds: vec![0u32; bytes.div_ceil(PlaceMap::SLOT_BYTES)],
            read: vec![false; parts],
            nul: vec![None; parts],
            counted: None,
        }
    }

    /// How many parts were read whole.
    fn read_whole(&self) -> usize {
        self.read.iter().filter(|&&read| read).count()
    }

    /// The bytes the parts of a buffer of `bytes` bytes take, known before any
    /// is made: the sketch's words, the slots' line feeds, and for each part,
    /// whether it was read and its first NUL.
    fn bytes_for(bytes: usize) -> usize {
        let words = GramSketch::words_for(bytes);
        let parts = words / GramSketch::PART_WORDS;
        words * std::mem::size_of::<u64>()
            + bytes.div_ceil(PlaceMap::SLOT_BYTES) * std::mem::size_of::<u32>()
            + parts * (std::mem::size_of::<bool>() + std::mem::size_of::<Option<usize>>())
    }

    /// The sketch of a buffer of `bytes` bytes whose every part was read, the
    /// pyramid of the line feeds of its whole slots, the slots across which a line
    /// runs with two others or more, and where its first NUL is.
    fn into_sketch(self, bytes: usize) -> (GramSketch, Pyramid<Feeds>, Vec<u64>, Option<u64>) {
        let first_nul = self.nul.iter().find_map(|&nul| nul).map(|at| at as u64);
        let whole = bytes / PlaceMap::SLOT_BYTES;
        let feeds = Pyramid::over(self.feeds[..whole].iter().map(|&count| Feeds(u64::from(count))).collect());
        let across = GramSketch::lines_across(&self.feeds);
        (GramSketch::from_words(self.words, bytes), feeds, across, first_nul)
    }
}

/// Read into `parts` the parts of the sketch of `bytes` it has not read whole, a
/// part at a time, by threads of their own at the host's background priority, one
/// per core, which give way to any search and to a run starting up. Answers whether
/// every part is read: a thread leaves a part within a [`GramSketch::STRETCH`] of
/// `stop` saying so, and takes no other.
fn sketch_parts(bytes: &[u8], parts: &mut SketchParts, stop: &(dyn Fn() -> bool + Sync)) -> bool {
    /// What one core reads of a part of the buffer: the part, its words of the
    /// sketch and the line-feed counts of its slots, the first NUL in it, and
    /// whether it was read whole.
    struct Part<'w> {
        part: usize,
        words: &'w mut [u64],
        feeds: &'w mut [u32],
        nul: &'w mut Option<usize>,
        read: &'w mut bool,
    }
    let slot = PlaceMap::SLOT_BYTES;
    let mut left: Vec<Part<'_>> = parts
        .words
        .chunks_mut(GramSketch::PART_WORDS)
        .zip(parts.feeds.chunks_mut(GramSketch::PART_SLOTS))
        .zip(parts.nul.iter_mut().zip(parts.read.iter_mut()))
        .enumerate()
        .filter(|(_part, (_readings, (_nul, read)))| !**read)
        .map(|(part, ((words, feeds), (nul, read)))| Part { part, words, feeds, nul, read })
        .collect();
    let threads = trex::cores::count();
    // Each thread reads every `threads`th part left, so no two read one part and
    // none waits on another for its next.
    let mut shares: Vec<Vec<&mut Part<'_>>> = (0..threads).map(|_thread| Vec::new()).collect();
    for (k, part) in left.iter_mut().enumerate() {
        shares[k % threads].push(part);
    }
    std::thread::scope(|scope| {
        for share in shares {
            scope.spawn(move || {
                if let Err(why) = trex::host::this_thread_in_the_background() {
                    trex::trace::rung("grep", "a thread sketching at the usual priority", why.len());
                }
                for part in share {
                    if !GramSketch::fill_until(bytes, part.part, part.words, stop) {
                        return;
                    }
                    let from = part.part * GramSketch::PART_SLOTS * slot;
                    for (k, count) in part.feeds.iter_mut().enumerate() {
                        let at = from + k * slot;
                        *count = trex::byte_simd::count_byte(&bytes[at..(at + slot).min(bytes.len())], b'\n') as u32;
                    }
                    let to = (from + part.feeds.len() * slot).min(bytes.len());
                    *part.nul = trex::byte_simd::find(&bytes[from..to], &[0]).map(|at| from + at);
                    *part.read = true;
                }
            });
        }
    });
    drop(left);
    parts.read.iter().all(|&read| read)
}

/// How many chunks a thread making a reading of chunks, the lines' token
/// reading or the word reading, reads before it takes its next part: a
/// mebibyte, as many bytes as a part of a sketch covers.
const READING_PART_CHUNKS: usize = (1 << 20) / trex::lattice::CHUNK;

/// About how many bytes a thread making a scan's token reading lexes before it
/// takes its next part: a mebibyte, the part ending at the next boundary across
/// which the lexer reads as a whole-input lex does.
const SCAN_PART_BYTES: usize = 1 << 20;

/// Make the reading `which` of the file at `path` and keep it in the file's
/// lattice, where the resident keeps the file as it is now and its lattice
/// keeps no such reading. A reading that does not fit the memory limit is not
/// kept, which leaves the file as it was. A pass an ask put off is kept in
/// `put_off`, and the next pass of the same file as it is now reads only the
/// parts that one left; a pass of any other file, or none, lets it go.
fn make_reading(sketches: &mut Sketches, path: &Path, which: HeldReading, put_off: &mut Option<ReadingParts>) -> Result<Sketching, String> {
    let kept_parts = put_off.take();
    let Some(sketched) = sketches.files.get(path) else {
        return Ok(Sketching::Done { touched: Vec::new() });
    };
    if which.made(sketched) {
        return Ok(Sketching::Done { touched: Vec::new() });
    }
    // A scan reads its regions out of a whole lex kept in the file's lattice, at
    // less than a lex of the chunks its token reading keeps; the reading is made
    // where a whole lex of the file cannot fit the memory limit, once one did not
    // fit, and once a scan read the file with no whole lex offered, as a raw
    // search reads it.
    if matches!(which, HeldReading::Scan) {
        let keeps = sketched.lattice.keeps();
        if keeps.parts || keeps.tokens {
            trex::trace::event(format_args!("the {} of {} is not made: a scan reads the whole lex kept", which.name(), path.display()));
            return Ok(Sketching::Done { touched: Vec::new() });
        }
        if !sketched.lattice.refused_a_whole_lex() && !sketched.lattice.whole_lex_cannot_fit(sketched.len) && !sketched.lattice.scanned_without_a_whole_lex() {
            trex::trace::event(format_args!("the {} of {} waits for a whole lex of it not to fit the memory limit", which.name(), path.display()));
            return Ok(Sketching::Done { touched: Vec::new() });
        }
    }
    let sketched = Arc::clone(sketched);
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let (len, modified) = stamp(&file.metadata().map_err(|e| e.to_string())?);
    if len != sketched.len || modified != sketched.modified {
        // Written since it was sketched: sketched again, and its reading made,
        // once a search notes it again.
        return Ok(Sketching::Done { touched: Vec::new() });
    }
    // SAFETY: the file is mapped for the length of its reading's making, as it is
    // while it is sketched.
    let bytes = unsafe { memmap2::Mmap::map(&file) }.map_err(|e| e.to_string())?;
    if bytes.len() as u64 != len {
        return Ok(Sketching::Done { touched: Vec::new() });
    }
    let mut parts = match kept_parts {
        Some(kept) if kept.path == path && kept.len == len && kept.modified == modified => kept,
        _none_of_this_file => ReadingParts::new(which, path, len, modified, &bytes),
    };
    // A pass's parts count against the memory limit from before it reads any
    // part until they are made the reading, as the reading will: where they do
    // not fit, the pass does not begin, and the reading is made once a search or
    // a scan notes the file again and they fit.
    if parts.counted.is_none() {
        parts.counted = trex::lattice::memory::Held::admit(parts.bytes());
        if parts.counted.is_none() {
            trex::trace::event(format_args!("the {} of {} does not begin: its parts' {} bytes do not fit the memory limit", which.name(), path.display(), parts.bytes()));
            return Ok(Sketching::Done { touched: Vec::new() });
        }
    }
    trex::trace::event(format_args!("making the {} of {} ({len} bytes), {} of {} parts read before", which.name(), path.display(), parts.read_whole(), parts.parts()));
    if !parts.read_left(&bytes, &|| ASKING.load(Ordering::Acquire)) {
        trex::trace::event(format_args!("the {} of {} put off for an ask, {} of {} parts read", which.name(), path.display(), parts.read_whole(), parts.parts()));
        *put_off = Some(parts);
        return Ok(Sketching::PutOff);
    }
    let read = bytes.len();
    drop(bytes);
    if !parts.keep_in(&sketched.lattice, read) {
        trex::trace::event(format_args!("the {} of {} does not fit the memory limit", which.name(), path.display()));
        return Ok(Sketching::Done { touched: Vec::new() });
    }
    let mut touched = sketches.let_go_unkept();
    touched.push(path.to_path_buf());
    trex::trace::event(format_args!("made the {} of {}", which.name(), path.display()));
    Ok(Sketching::Done { touched })
}

/// Which reading of a kept file the thread that sketches files makes.
#[derive(Clone, Copy)]
enum HeldReading {
    /// The token reading a token search reads, each line lexed alone.
    Lines,
    /// The token reading a scan reads, the whole file in one lex.
    Scan,
    /// The word reading a search under `-w` reads, each run of word characters
    /// read into the chunk in which it starts.
    Words,
}

impl HeldReading {
    /// What the resident's log calls it.
    fn name(self) -> &'static str {
        match self {
            HeldReading::Lines => "token reading",
            HeldReading::Scan => "scan's token reading",
            HeldReading::Words => "word reading",
        }
    }

    /// Whether the lattice of `sketched` keeps this reading.
    fn made(self, sketched: &Sketched) -> bool {
        let kept = sketched.lattice.kept();
        match self {
            HeldReading::Lines => kept.line_tokens().is_some(),
            HeldReading::Scan => kept.scan_tokens().is_some(),
            HeldReading::Words => kept.words().is_some(),
        }
    }
}

/// What a thread made of one part of a scan's token reading: the first chunk in
/// which the part's tokens start and a reading for each chunk from it on, `None` until
/// the part is read.
type PartRead = Option<(usize, Vec<TokenPresence>)>;

/// A file's reading as far as its passes have made it: the file as it was when
/// the first pass began, and what each part of the reading came to. A pass an
/// ask put off is kept so, and the next pass reads only the parts it left.
struct ReadingParts {
    path: std::path::PathBuf,
    len: u64,
    modified: u128,
    made: PartsMade,
    /// The bytes the parts take, counted against the memory limit from before
    /// the pass read any part, given back once the parts are made the reading or
    /// let go.
    counted: Option<trex::lattice::memory::Held>,
}

/// What the parts of a reading came to, by the reading.
enum PartsMade {
    /// The lines' token reading: each chunk's reading, and for each part of
    /// [`READING_PART_CHUNKS`] chunks whether it was read whole. A part left
    /// partway has the readings of the chunks read before the ask, which
    /// reading the part whole writes again.
    Lines { readings: Vec<TokenPresence>, read: Vec<bool> },
    /// The scan's reading: each part's bounds, on boundaries across which the
    /// lexer reads as a whole-input lex does, and what each part read whole came to.
    Scan { bounds: Vec<(usize, usize)>, read: Vec<PartRead> },
    /// The word reading, its parts kept as the lines' are.
    Words { readings: Vec<WordPresence>, read: Vec<bool> },
}

impl ReadingParts {
    /// No part read yet of the reading `which` of `bytes`, the file at `path`,
    /// `len` bytes long and last written at `modified`.
    fn new(which: HeldReading, path: &Path, len: u64, modified: u128, bytes: &[u8]) -> ReadingParts {
        let chunks = bytes.len().div_ceil(trex::lattice::CHUNK);
        let parts = chunks.div_ceil(READING_PART_CHUNKS);
        let made = match which {
            HeldReading::Lines => PartsMade::Lines { readings: vec![TokenPresence::identity(); chunks], read: vec![false; parts] },
            HeldReading::Words => PartsMade::Words { readings: vec![WordPresence::identity(); chunks], read: vec![false; parts] },
            HeldReading::Scan => {
                let cuts = trex::parallel_lex::safe_boundaries(bytes, bytes.len().div_ceil(SCAN_PART_BYTES).max(1));
                let bounds: Vec<(usize, usize)> = cuts.windows(2).map(|pair| (pair[0], pair[1])).collect();
                let read = vec![None; bounds.len()];
                PartsMade::Scan { bounds, read }
            }
        };
        ReadingParts { path: path.to_path_buf(), len, modified, made, counted: None }
    }

    /// How many bytes the parts take once every part is read: a reading per chunk
    /// of the file, and what says which parts are read.
    fn bytes(&self) -> usize {
        let reading = std::mem::size_of::<TokenPresence>();
        match &self.made {
            PartsMade::Lines { readings, read } => readings.len() * reading + read.len(),
            PartsMade::Words { readings, read } => readings.len() * std::mem::size_of::<WordPresence>() + read.len(),
            PartsMade::Scan { bounds, read } => {
                let chunks = bounds.last().map_or(0, |&(_start, end)| end).div_ceil(trex::lattice::CHUNK);
                chunks * reading + bounds.len() * std::mem::size_of::<(usize, usize)>() + read.len() * std::mem::size_of::<PartRead>()
            }
        }
    }

    /// How many parts the reading has.
    fn parts(&self) -> usize {
        match &self.made {
            PartsMade::Lines { read, .. } | PartsMade::Words { read, .. } => read.len(),
            PartsMade::Scan { read, .. } => read.len(),
        }
    }

    /// How many parts were read whole.
    fn read_whole(&self) -> usize {
        match &self.made {
            PartsMade::Lines { read, .. } | PartsMade::Words { read, .. } => read.iter().filter(|&&read| read).count(),
            PartsMade::Scan { read, .. } => read.iter().filter(|part| part.is_some()).count(),
        }
    }

    /// Read the parts of `bytes` not yet read whole, as [`chunk_reading_parts`]
    /// and [`scan_reading_parts`] read them: whether every part is read.
    fn read_left(&mut self, bytes: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> bool {
        match &mut self.made {
            PartsMade::Lines { readings, read } => chunk_reading_parts(bytes, readings, read, stop, trex::lattice::tokens::reading_of_chunk),
            PartsMade::Words { readings, read } => chunk_reading_parts(bytes, readings, read, stop, trex::lattice::words::reading_of_chunk),
            PartsMade::Scan { bounds, read } => scan_reading_parts(bytes, bounds, read, stop),
        }
    }

    /// Keep the reading the parts of a buffer of `bytes` bytes came to, every
    /// part read, in `lattice`: whether it fits the memory limit. The parts'
    /// count goes back to the limit once the reading is made of them, before
    /// the reading is kept, so the two are not counted at once.
    fn keep_in(self, lattice: &Arc<trex::lattice::Lattice>, bytes: usize) -> bool {
        let ReadingParts { made, counted, .. } = self;
        match made {
            PartsMade::Lines { readings, .. } => {
                let reading = Pyramid::over(readings);
                drop(counted);
                lattice.keep_line_tokens(reading).is_ok()
            }
            PartsMade::Words { readings, .. } => {
                let reading = Pyramid::over(readings);
                drop(counted);
                lattice.keep_words(reading).is_ok()
            }
            PartsMade::Scan { read, .. } => {
                let mut readings = vec![TokenPresence::identity(); bytes.div_ceil(trex::lattice::CHUNK)];
                for (first, theirs) in read.into_iter().flatten() {
                    for (k, reading) in theirs.iter().enumerate() {
                        readings[first + k] = readings[first + k].join(reading);
                    }
                }
                let reading = Pyramid::over(readings);
                drop(counted);
                lattice.keep_scan_tokens(reading).is_ok()
            }
        }
    }
}

/// Lex into `read` the parts of the scan's token reading of `bytes` it has not
/// read, each of `bounds` a part, by threads of their own at the host's
/// background priority, one per core, as [`chunk_reading_parts`] reads a token
/// search's. Answers whether every part is read: a thread asks `stop` before
/// each part, and where it says so takes no other.
fn scan_reading_parts(bytes: &[u8], bounds: &[(usize, usize)], read: &mut [PartRead], stop: &(dyn Fn() -> bool + Sync)) -> bool {
    let threads = trex::cores::count();
    // Each thread reads every `threads`th part left, so no two read one part and
    // none waits on another for its next.
    let mut shares: Vec<Vec<(usize, &mut PartRead)>> = (0..threads).map(|_thread| Vec::new()).collect();
    let left = read.iter_mut().enumerate().filter(|(_k, slot)| slot.is_none());
    for (at, part) in left.enumerate() {
        shares[at % threads].push(part);
    }
    std::thread::scope(|scope| {
        for share in shares {
            scope.spawn(move || {
                if let Err(why) = trex::host::this_thread_in_the_background() {
                    trex::trace::rung("scan", "a thread making a scan's token reading at the usual priority", why.len());
                }
                for (k, slot) in share {
                    if stop() {
                        return;
                    }
                    let (from, to) = bounds[k];
                    *slot = Some(trex::lattice::tokens::scan_readings_of_part(bytes, from, to));
                }
            });
        }
    });
    read.iter().all(Option::is_some)
}

/// Read into `readings` the parts of a reading of `bytes` a chunk at a time,
/// each chunk's by `reading_of_chunk`, that `read` does not have as read whole,
/// a part of [`READING_PART_CHUNKS`] chunks at a time, by threads of their own
/// at the host's background priority, one per core, which give way to any search
/// as the threads making a sketch do. Answers whether every part is read: a
/// thread asks `stop` before each chunk, and where it says so leaves its part
/// and takes no other.
fn chunk_reading_parts<R: Send>(bytes: &[u8], readings: &mut [R], read: &mut [bool], stop: &(dyn Fn() -> bool + Sync), reading_of_chunk: fn(&[u8], usize) -> R) -> bool {
    /// What one core reads of the reading: the part, its chunks' readings, and
    /// whether they were read whole.
    struct Part<'r, R> {
        part: usize,
        readings: &'r mut [R],
        read: &'r mut bool,
    }
    let mut left: Vec<Part<'_, R>> = readings
        .chunks_mut(READING_PART_CHUNKS)
        .zip(read.iter_mut())
        .enumerate()
        .filter(|(_part, (_readings, read))| !**read)
        .map(|(part, (readings, read))| Part { part, readings, read })
        .collect();
    let threads = trex::cores::count();
    // Each thread reads every `threads`th part left, so no two read one part and
    // none waits on another for its next.
    let mut shares: Vec<Vec<&mut Part<'_, R>>> = (0..threads).map(|_thread| Vec::new()).collect();
    for (k, part) in left.iter_mut().enumerate() {
        shares[k % threads].push(part);
    }
    std::thread::scope(|scope| {
        for share in shares {
            scope.spawn(move || {
                if let Err(why) = trex::host::this_thread_in_the_background() {
                    trex::trace::rung("grep", "a thread making a reading at the usual priority", why.len());
                }
                for part in share {
                    let first = part.part * READING_PART_CHUNKS;
                    for (k, reading) in part.readings.iter_mut().enumerate() {
                        if stop() {
                            return;
                        }
                        *reading = reading_of_chunk(bytes, first + k);
                    }
                    *part.read = true;
                }
            });
        }
    });
    drop(left);
    read.iter().all(|&read| read)
}

/// Tell the thread that sketches files that the ask's answer is sent: it sketches
/// the large files the ask noted, then rings the device to take the files that ask
/// found were not on it, so the next search of them finds them there.
pub(crate) fn between_asks() {
    tell_the_keeper(ToKeeper::Answered);
}

/// The sketches a resident keeps, as the ask being answered reads them, handed to
/// a command the resident runs for an asker, which reads from them the token
/// readings of the files it scans.
#[derive(Clone)]
pub(crate) struct HeldReadings {
    sketches: Arc<SketchView>,
}

impl HeldReadings {
    /// The sketches as this thread, the resident's answering thread, has them now,
    /// where it keeps any.
    pub(crate) fn now() -> Option<HeldReadings> {
        take_choices();
        CHOICES.with_borrow(|choices| (!choices.sketches.is_empty()).then(|| HeldReadings { sketches: Arc::clone(&choices.sketches) }))
    }

    /// The lattice of the file at `path`, where the resident keeps the file as it
    /// is now, `len` bytes long, and its head marks no encoding a scan decodes. A
    /// scan reads the file's token reading through the lattice, and scans through
    /// it.
    pub(crate) fn lattice(&self, path: &Path, len: u64) -> Option<Arc<trex::lattice::Lattice>> {
        let sketched = self.sketches.get(&absolute(path)?)?;
        let about = match std::fs::metadata(path) {
            Ok(about) => about,
            Err(_said_by_the_scan) => return None,
        };
        let (now, modified) = stamp(&about);
        if sketched.len != len || now != len || sketched.modified != modified || sketched.marked {
            return None;
        }
        Some(Arc::clone(&sketched.lattice))
    }

    /// The lattice of the file at `path` and the file's length, where the resident
    /// keeps the file as it is now, by its length and write time, and its head
    /// marks no encoding other than UTF-8: that through which a listing reads a
    /// window of the file. A file whose stamp cannot be read is said in the trace,
    /// and the listing reads it as it reads one the resident does not keep.
    pub(crate) fn held_lattice(&self, path: &Path) -> Option<(Arc<trex::lattice::Lattice>, u64)> {
        let sketched = self.sketches.get(&absolute(path)?)?;
        let about = match std::fs::metadata(path) {
            Ok(about) => about,
            Err(why) => {
                trex::trace::event(format_args!("{}: {why}; read as a file the resident does not keep", path.display()));
                return None;
            }
        };
        let (now, modified) = stamp(&about);
        if sketched.len != now || sketched.modified != modified || sketched.marked {
            return None;
        }
        Some((Arc::clone(&sketched.lattice), now))
    }
}

thread_local! {
    /// The sketches of the ask whose command this thread runs, where it runs one.
    static ASK_HELD: std::cell::RefCell<Option<HeldReadings>> = const { std::cell::RefCell::new(None) };
}

/// Run `command` on this thread with `held` as the sketches of the ask for which
/// it runs, which [`held_for_this_ask`] gives while it runs.
pub(crate) fn answering_with<R>(held: Option<HeldReadings>, command: impl FnOnce() -> R) -> R {
    ASK_HELD.with_borrow_mut(|slot| *slot = held);
    let ran = command();
    ASK_HELD.with_borrow_mut(|slot| *slot = None);
    ran
}

/// The sketches of the ask for which this thread runs a command, where it runs one
/// in a resident that keeps any.
pub(crate) fn held_for_this_ask() -> Option<HeldReadings> {
    ASK_HELD.with_borrow(Clone::clone)
}

/// Note the file at `path`, `len` bytes long, which a scan in a resident read
/// whole, for the resident to sketch, and to make its scan's token reading, once
/// the ask is answered, where it is long enough to be worth one.
pub(crate) fn note_for_a_scan_reading(path: &Path, len: u64) {
    if len >= SKETCH_FROM
        && SKETCH_BELL.get().is_some()
        && let Some(path) = absolute(path)
    {
        tell_the_keeper(ToKeeper::ForScan(path.clone()));
        tell_the_keeper(ToKeeper::Noted(path));
    }
}

/// Note the file at `path`, `len` bytes long, which a listing in a resident named,
/// for the resident to sketch once the ask is answered, where it is long enough to
/// be worth one.
pub(crate) fn note_for_a_listing(path: &Path, len: u64) {
    if len >= SKETCH_FROM
        && SKETCH_BELL.get().is_some()
        && let Some(path) = absolute(path)
    {
        tell_the_keeper(ToKeeper::Noted(path));
    }
}

/// Answer `ask` for a resident, writing its report to `out`: the exit status, and
/// what there is to say on its standard error.
pub(crate) fn answer(ask: Ask, out: &mut Answering<'_>) -> (u8, Vec<String>) {
    let _answering = Asking::begin();
    let failed = |why: String| (2, vec![format!("trex grep: {why}")]);
    if let Err(why) = std::env::set_current_dir(&ask.folder) {
        return failed(format!("{}: {why}", ask.folder));
    }
    let place = Place { terminal: ask.terminal, dumb: ask.dumb, grep_colors: ask.grep_colors };
    let o = match parsed(&ask.args, &place) {
        Ok(Parsed::Run(o)) => o,
        Ok(Parsed::Said(_a_run_says_this_itself)) => return (0, Vec::new()),
        Ok(Parsed::Help) => return (0, Vec::new()),
        Err(why) => return failed(why),
    };
    let search = match Searcher::of(&o) {
        Ok(search) => search,
        Err(why) => return failed(why),
    };
    take_choices();
    #[cfg(feature = "gpu")]
    take_shares();
    let tally = Tally { holds_messages: true, ..Tally::default() };
    let output = Output { out: Box::new(io::BufWriter::with_capacity(OUTPUT_BUFFER, out)), console: false };
    ANSWERING.set(true);
    let answered = search_inputs(&o, &search, &place, output, tally, true);
    ANSWERING.set(false);
    match answered {
        Ok(tally) => {
            let whole = scan_reads_whole_files(&o);
            let (status, after) = (tally.status(&o), search.note_after(&o, &tally, whole));
            let said = search.note_before(&o, whole).into_iter().chain(tally.told).chain(after).collect();
            (status, said)
        }
        Err(why) => failed(why),
    }
}

/// Search everything the options name, writing the reports to `out`, with the
/// pool running already where `warm` says.
fn search_inputs(o: &Options, search: &Searcher, place: &Place, mut out: Output<'_>, mut tally: Tally, warm: bool) -> Result<Tally, String> {
    let (operands, refused) = operands_read(o, &o.operands)?;
    for why in &refused {
        tally.fail(why, o);
    }
    let reads_stdin_alone = o.operands.is_empty() && !o.everything && {
        let mut input = io::stdin().lock();
        input_is_waiting(&mut input)?
    };
    let flush_each = o.line_buffered || place.terminal;
    let colors = o.color.then(|| Colors::of(place.grep_colors.as_deref()));
    if reads_stdin_alone {
        let run = Run {
            opts: o,
            search,
            opens: false,
            lead: search.lead(),
            line_search: search.has_line_search() && !o.null_data,
            colors,
            show_name: o.with_name == Some(true),
            flush_each,
            warm,
            read: AtomicU64::new(0),
            leaves_a_resident: false,
            starting: trex::set_once::SetOnce::new(),
            sketches: Arc::default(),
        };
        let searched = search_standard_input(&run, o.label.as_bytes(), false, &mut out, &mut tally.kept)?;
        tally.add(Ok(searched), o.label.as_bytes(), &mut out, o);
        finish_output(&mut out);
        return Ok(tally);
    }
    let walked_here = o.operands.is_empty();
    let roots: Vec<String> = if walked_here { vec![".".to_string()] } else { operands.clone() };
    let several = o.operands.len() > 1 || roots.first().is_some_and(|root| Path::new(root).is_dir());
    let run = Run {
        opts: o,
        search,
        opens: o.opens,
        lead: search.lead(),
        line_search: search.has_line_search() && !o.null_data,
        colors,
        show_name: o.with_name.unwrap_or(several),
        flush_each,
        warm,
        read: AtomicU64::new(0),
        leaves_a_resident: !warm && !trex::resident::turned_off(),
        starting: trex::set_once::SetOnce::new(),
        sketches: CHOICES.with_borrow(|choices| Arc::clone(&choices.sketches)),
    };
    let options = WalkOptions {
        hidden: o.hidden || o.everything,
        no_ignore: o.no_ignore || o.everything,
        follow: o.follow,
        no_open: true,
        globs: o.globs.clone(),
        ..WalkOptions::default()
    };
    let mut walk = Walk::new(&roots, &options);
    for why in walk.errors_found() {
        tally.fail(&why, o);
    }
    let names: &[String] = if walked_here { &[] } else { &operands };
    'walk: while let Some(mut batch) = walk.next_batch() {
        while !batch.is_empty() {
            let rest = batch.split_off(batch.len().min(CHUNK));
            search_chunk(&run, batch, names, &mut out, &mut tally);
            batch = rest;
            if o.quiet && tally.selected {
                break 'walk;
            }
        }
    }
    finish_output(&mut out);
    tally.starting = run.starting.into_inner();
    Ok(tally)
}

fn finish_output(out: &mut Output<'_>) {
    if let Err(e) = out.flush() {
        write_failed(&e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines of words, sixteen parts of a sketch long and a little over, with a NUL
    /// in the sixth part.
    fn sixteen_parts() -> Vec<u8> {
        let part = GramSketch::PART_SLOTS * PlaceMap::SLOT_BYTES;
        let mut text = Vec::with_capacity(16 * part + 4096);
        let mut line = 0u32;
        while text.len() < 16 * part + 3000 {
            text.extend_from_slice(format!("the whale {line} sailed on, said Bulkington\n").as_bytes());
            line += 1;
        }
        text[5 * part + 1234] = 0;
        text
    }

    /// A sketch pass an ask put off, half its parts read whole and the rest
    /// partway, reads no part while it is told to stop, and once taken on reads
    /// only the parts left, giving the sketch, the line feeds and the first NUL a
    /// pass that was never put off gives.
    #[test]
    fn a_sketch_pass_put_off_takes_on_where_it_stopped() {
        let bytes = sixteen_parts();
        let path = Path::new("held.txt");
        let len = bytes.len() as u64;
        let mut whole = SketchParts::new(path, len, 0, bytes.len());
        assert!(sketch_parts(&bytes, &mut whole, &|| false), "a pass never stopped reads every part");
        assert_eq!(whole.read_whole(), whole.read.len());
        assert!(whole.read.len() >= 16, "{} parts", whole.read.len());
        let mut parts = SketchParts::new(path, len, 0, bytes.len());
        let per_part = GramSketch::PART_SLOTS;
        for (k, words) in parts.words.chunks_mut(GramSketch::PART_WORDS).enumerate() {
            let theirs = &whole.words[k * GramSketch::PART_WORDS..][..words.len()];
            if k % 2 == 0 {
                words.copy_from_slice(theirs);
                let feeds = per_part.min(parts.feeds.len() - k * per_part);
                parts.feeds[k * per_part..][..feeds].copy_from_slice(&whole.feeds[k * per_part..][..feeds]);
                parts.nul[k] = whole.nul[k];
                parts.read[k] = true;
            } else {
                // Left partway: some of the part's bits set, as the trigrams read
                // before the ask set them.
                for (word, its) in words.iter_mut().zip(theirs).step_by(3) {
                    *word = *its;
                }
            }
        }
        let before = parts.read_whole();
        assert!(before > 0 && before < parts.read.len(), "{before} of {} parts read before", parts.read.len());
        assert!(!sketch_parts(&bytes, &mut parts, &|| true), "a pass told to stop leaves the parts it has not read");
        assert_eq!(parts.read_whole(), before, "a pass told to stop reads no part");
        assert!(sketch_parts(&bytes, &mut parts, &|| false), "the pass taken on reads every part left");
        assert_eq!(parts.words, whole.words, "the sketch");
        assert_eq!(parts.feeds, whole.feeds, "the line feeds");
        assert_eq!(parts.nul, whole.nul, "the NULs");
        assert_eq!(parts.nul.iter().find_map(|&nul| nul), Some(5 * per_part * PlaceMap::SLOT_BYTES + 1234), "the first NUL");
    }

    /// The bytes at which a pass admits its parts, known from the file's length
    /// before any part is made, are the bytes the parts take.
    #[test]
    fn a_pass_admits_its_parts_at_the_bytes_they_take() {
        for bytes in [8 << 20, 17 << 20, (17 << 20) + 12345] {
            let parts = SketchParts::new(Path::new("held.txt"), bytes as u64, 0, bytes);
            let taken = parts.words.len() * std::mem::size_of::<u64>()
                + parts.feeds.len() * std::mem::size_of::<u32>()
                + parts.read.len() * std::mem::size_of::<bool>()
                + parts.nul.len() * std::mem::size_of::<Option<usize>>();
            assert_eq!(SketchParts::bytes_for(bytes), taken, "{bytes} bytes");
        }
    }

    /// A reading's pass admits its parts at bytes known before it reads any:
    /// the bytes it counts do not change as the pass reads every part, and they
    /// cover what the read parts have, a scan's parts but for the chunk a part
    /// may share with the part before it.
    #[test]
    fn a_reading_pass_admits_its_parts_before_it_reads_any() {
        let bytes = sixteen_parts();
        let reading = std::mem::size_of::<TokenPresence>();
        for which in [HeldReading::Lines, HeldReading::Scan, HeldReading::Words] {
            let mut parts = ReadingParts::new(which, Path::new("held.txt"), bytes.len() as u64, 0, &bytes);
            let before = parts.bytes();
            assert!(parts.read_left(&bytes, &|| false), "{}: a pass never stopped reads every part", which.name());
            assert_eq!(parts.bytes(), before, "{}: the bytes counted before the pass read any part", which.name());
            match &parts.made {
                PartsMade::Lines { readings, read } => {
                    assert_eq!(before, readings.len() * reading + read.len(), "the lines' parts have what they are counted at");
                }
                PartsMade::Words { readings, read } => {
                    assert_eq!(before, readings.len() * std::mem::size_of::<WordPresence>() + read.len(), "the words' parts have what they are counted at");
                }
                PartsMade::Scan { bounds, read } => {
                    let held: usize = read.iter().flatten().map(|(_first, part)| part.len() * reading).sum::<usize>()
                        + bounds.len() * std::mem::size_of::<(usize, usize)>()
                        + read.len() * std::mem::size_of::<PartRead>();
                    assert!(held <= before + read.len() * reading, "the scan's parts hold {held} bytes, counted at {before}");
                }
            }
        }
    }

    /// `readings` and `read` as a pass an ask put off leaves them, made from
    /// `theirs`, the readings of a pass never put off: every other part read
    /// whole, and each part between left partway, with the chunks read before
    /// the ask.
    fn half_read<R: Copy>(readings: &mut [R], read: &mut [bool], theirs: &[R]) {
        for (k, (chunks, its)) in readings.chunks_mut(READING_PART_CHUNKS).zip(theirs.chunks(READING_PART_CHUNKS)).enumerate() {
            if k % 2 == 0 {
                chunks.copy_from_slice(its);
                read[k] = true;
            } else {
                let half = chunks.len() / 2;
                chunks[..half].copy_from_slice(&its[..half]);
            }
        }
    }

    /// The words a `-w` search's word reading tests: a literal's word, placed by
    /// the sketch as written; several words at one place, each placed; a word
    /// under `-i` placed in its two ASCII cases, and one with a k or an s, which
    /// simple folding matches to the Kelvin sign and the long s, tested by its
    /// hash alone; of a run of words, the place whose shortest word is longest;
    /// and none for a word with another character, a search between two `\b`,
    /// and a search not kept to whole words.
    #[test]
    fn a_word_search_s_clause_is_one_place_of_whole_words() {
        let clause = |words: &[&str]| -> Option<(Vec<u64>, Option<Vec<String>>)> {
            let args: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
            let o = match parsed(&args, &Place::here()) {
                Ok(Parsed::Run(o)) => o,
                Ok(Parsed::Said(_) | Parsed::Help) => panic!("{words:?} is not a search"),
                Err(why) => panic!("{words:?}: {why}"),
            };
            let search = match Searcher::of(&o) {
                Ok(search) => search,
                Err(why) => panic!("{words:?}: {why}"),
            };
            search.word_clause().map(|clause| (clause.hashes.clone(), clause.texts.as_ref().map(|texts| texts.iter().map(|text| String::from_utf8_lossy(text).into_owned()).collect())))
        };
        let hash = |word: &str| trex::lattice::words::word_hash(word.as_bytes()).expect("a word of word characters");
        let texts = |words: &[&str]| Some(words.iter().map(|word| (*word).to_string()).collect::<Vec<String>>());
        assert_eq!(clause(&["-w", "Bildad", "x"]), Some((vec![hash("Bildad")], texts(&["Bildad"]))));
        assert_eq!(clause(&["-w", "-e", "walked", "-e", "deck", "x"]), Some((vec![hash("walked"), hash("deck")], texts(&["walked", "deck"]))));
        assert_eq!(clause(&["-w", "-i", "bildad", "x"]), Some((vec![hash("bildad")], texts(&["BILDAD"]))));
        assert_eq!(clause(&["-w", "-i", "Starbuck", "x"]), Some((vec![hash("starbuck")], None)));
        assert_eq!(clause(&["-w", "-E", "walked +the +deck", "x"]), Some((vec![hash("walked")], texts(&["walked"]))));
        assert_eq!(clause(&["-w", "a-b", "x"]), None, "a word with a character no word has");
        assert_eq!(clause(&["-P", r"\bwalked\b", "x"]), None, "a search between two \\b");
        assert_eq!(clause(&["walked", "x"]), None, "a search not kept to whole words");
    }

    /// `--color` prints colors on a terminal, unless `TERM` is `dumb` or
    /// `NO_COLOR` has a value. `--color=always` prints them in every case.
    #[test]
    fn no_color_turns_off_the_colors_of_a_terminal() {
        let set = |value: &'static str| Some(std::ffi::OsStr::new(value));
        for (term, no_color, without) in [(None, None, false), (set("xterm"), set(""), false), (set("xterm"), set("1"), true), (None, set("0"), true), (set("dumb"), None, true)] {
            let place = Place { terminal: true, dumb: without_colors(term, no_color), grep_colors: None };
            let colors = |switch: &str| match parsed(&[switch.to_string(), "word".to_string()], &place) {
                Ok(Parsed::Run(o)) => o.color,
                Ok(Parsed::Said(_) | Parsed::Help) => panic!("{switch} is not a search"),
                Err(why) => panic!("{switch}: {why}"),
            };
            let printed = ["--color", "--color=auto", "--color=always", "--color=never"].map(colors);
            assert_eq!(printed, [!without, !without, true, false], "TERM {term:?}, NO_COLOR {no_color:?}");
        }
    }

    /// A reading put off, half its parts read whole and the rest partway or not
    /// at all, reads no part while it is told to stop, and once taken on reads
    /// only the parts left, giving what a pass never put off gives: the lines'
    /// token reading, the scan's and the word reading.
    #[test]
    fn a_reading_put_off_takes_on_where_it_stopped() {
        let bytes = sixteen_parts();
        let path = Path::new("held.txt");
        let len = bytes.len() as u64;
        for which in [HeldReading::Lines, HeldReading::Scan, HeldReading::Words] {
            let mut whole = ReadingParts::new(which, path, len, 0, &bytes);
            assert!(whole.read_left(&bytes, &|| false), "{}: a pass never stopped reads every part", which.name());
            assert!(whole.parts() >= 16, "{}: {} parts", which.name(), whole.parts());
            let reading = match which {
                HeldReading::Words => std::mem::size_of::<WordPresence>(),
                HeldReading::Lines | HeldReading::Scan => std::mem::size_of::<TokenPresence>(),
            };
            let readings = bytes.len().div_ceil(trex::lattice::CHUNK) * reading;
            assert!(whole.bytes() >= readings, "{}: the parts count a reading a chunk, {} bytes against {readings}", which.name(), whole.bytes());
            let mut parts = ReadingParts::new(which, path, len, 0, &bytes);
            match (&mut parts.made, &whole.made) {
                (PartsMade::Lines { readings, read }, PartsMade::Lines { readings: theirs, .. }) => half_read(readings, read, theirs),
                (PartsMade::Words { readings, read }, PartsMade::Words { readings: theirs, .. }) => half_read(readings, read, theirs),
                (PartsMade::Scan { read, .. }, PartsMade::Scan { read: theirs, .. }) => {
                    for (k, (part, its)) in read.iter_mut().zip(theirs).enumerate() {
                        if k % 2 == 0 {
                            part.clone_from(its);
                        }
                    }
                }
                (mine, its) => panic!("{}: both passes make one reading, not {} and {}", which.name(), made_name(mine), made_name(its)),
            }
            let before = parts.read_whole();
            assert!(before > 0 && before < parts.parts(), "{}: {before} of {} parts read before", which.name(), parts.parts());
            assert!(!parts.read_left(&bytes, &|| true), "{}: a pass told to stop leaves the parts it has not read", which.name());
            assert_eq!(parts.read_whole(), before, "{}: a pass told to stop reads no part", which.name());
            assert!(parts.read_left(&bytes, &|| false), "{}: the pass taken on reads every part left", which.name());
            match (&parts.made, &whole.made) {
                (PartsMade::Lines { readings, read }, PartsMade::Lines { readings: theirs, read: their_read }) => {
                    assert_eq!(readings, theirs, "the lines' reading");
                    assert_eq!(read, their_read);
                }
                (PartsMade::Words { readings, read }, PartsMade::Words { readings: theirs, read: their_read }) => {
                    assert_eq!(readings, theirs, "the word reading");
                    assert_eq!(read, their_read);
                }
                (PartsMade::Scan { bounds, read }, PartsMade::Scan { bounds: their_bounds, read: theirs }) => {
                    assert_eq!(bounds, their_bounds, "the scan's parts");
                    assert_eq!(read, theirs, "the scan's reading");
                }
                (mine, its) => panic!("{}: both passes make one reading, not {} and {}", which.name(), made_name(mine), made_name(its)),
            }
        }
    }

    /// The reading of which `made` has the parts.
    fn made_name(made: &PartsMade) -> &'static str {
        match made {
            PartsMade::Lines { .. } => "the lines'",
            PartsMade::Words { .. } => "the words'",
            PartsMade::Scan { .. } => "the scan's",
        }
    }
}
