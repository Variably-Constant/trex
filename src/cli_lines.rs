//! `trex head`, `trex tail` and `trex lines`: an input's first records, its
//! last, or a range of them, found with the vector newline search from the
//! end nearest them and read no further; numbered as the input numbers them
//! where `-n` asks; and, for a tail or a range that runs to the end,
//! followed as each file grows (`-f`).
//!
//! The text printed is the input's own, decoded where a byte order mark
//! declares UTF-16 or UTF-32. Several inputs are headed `==> name <==` as the
//! coreutils head and tail head them.

use std::io::Write;
use std::process::ExitCode;

use trex::encoding::Incremental;
use trex::files::{LineIndex, Source, Walk, WalkOptions};
use trex::follow::{Followed as Change, Follower};
use trex::window::{Asked, Select};

use crate::cli_files::{RecordSpec, painter_for, record_unit_of, take_record};
use crate::cli_window::read_part;

/// Which part of each input a listing prints.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Listing {
    /// `trex head`: the first records.
    Head,
    /// `trex tail`: the last records.
    Tail,
    /// `trex lines`: a range of them.
    Lines,
}

impl Listing {
    fn name(self) -> &'static str {
        match self {
            Listing::Head => "head",
            Listing::Tail => "tail",
            Listing::Lines => "lines",
        }
    }

    /// The listing the command `name` gives, where it gives one.
    pub(crate) fn named(name: &str) -> Option<Listing> {
        [Listing::Head, Listing::Tail, Listing::Lines].into_iter().find(|which| which.name() == name)
    }
}

/// The usage of a listing: on the standard output when `asked`, as `--help`
/// asks, and on the standard error otherwise.
fn usage(which: Listing, asked: bool) {
    let name = which.name();
    let selects = match which {
        Listing::Head | Listing::Tail => "N",
        Listing::Lines => "A..B",
    };
    let mut text = format!(
        "usage: trex {name} {selects} [FILE|DIR|-]... [-n] [--record UNIT|--record-start PATTERN|--record-span PATTERN] [-H|--no-filename] [--binary] [--hidden] [--no-ignore] [--no-open] [--color WHEN] [--colors SPEC]...\n"
    );
    match which {
        Listing::Head => {
            text.push_str("  the first N lines of each input, or records of the --record unit; --lines A..B in place of N reads a range\n");
        }
        Listing::Tail => {
            text.push_str("  the last N lines of each input, or records of the --record unit; --lines A..B in place of N reads a range\n");
            text.push_str("  -f, --follow     print what each file gains as it grows, through truncation and rotation\n");
        }
        Listing::Lines => {
            text.push_str("  lines A through B of each input, A.. to its end, ..B from its start, or A alone\n");
            text.push_str("  -f, --follow     for A.., print what each file gains as it grows\n");
        }
    }
    text.push_str("  -n, --line-number  each line after its number in the input, as N:text\n");
    text.push_str("  a FILE that begins with a dash goes after --\n");
    if asked {
        print!("{text}");
    } else {
        eprint!("{text}");
    }
}

/// A count of records, as a listing takes it.
fn count_of(name: &str, value: &str) -> Result<usize, String> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("trex {name}: the number of records comes first, as in `trex {name} 10 FILE`, not '{value}'"));
    }
    value.parse::<usize>().map_err(|e| format!("trex {name}: {value}: {e}"))
}

/// What a listing's words ask for, as [`read_words`] reads them.
struct Words {
    /// What each input is cut to.
    select: Select,
    /// The inputs named, in order; the standard input where none is.
    inputs: Vec<String>,
    record: Option<RecordSpec>,
    numbered: bool,
    follow: bool,
    with_filename: Option<bool>,
    binary: bool,
    walk: WalkOptions,
    color: Option<String>,
    colors: Vec<String>,
}

/// Why a listing's words ask for no listing.
#[derive(Debug)]
enum Unread {
    /// `-h` or `--help`: the usage, on the standard output, and the run ends well.
    Help,
    /// No words, or none naming the count where it comes first: the usage, on the
    /// standard error.
    Usage,
    /// A flag the listing does not take.
    Unknown(String),
    /// What is wrong with a word, as the run says it on the standard error.
    Said(String),
}

/// A listing a resident may run for its asker, as [`a_resident_may_list`] reads it.
pub(crate) struct MayList {
    /// The inputs it names.
    pub(crate) inputs: Vec<String>,
    /// Whether it reads a window a held file's lattice cuts faster than the disk
    /// does: a tail whose lines are numbered, which a read from the disk counts
    /// the lines ahead of, or a range, which a read from the disk reads up to;
    /// each of lines.
    pub(crate) gains: bool,
}

/// The listing `which` of `args`, where a resident may run it for its asker: its
/// words ask for a listing that follows nothing and names inputs, none of them the
/// standard input. `None` leaves the run to itself; words that ask for no listing
/// are said in the trace, and the run says what is wrong with them.
pub(crate) fn a_resident_may_list(which: Listing, args: &[String]) -> Option<MayList> {
    let words = match read_words(which, args) {
        Ok(words) => words,
        Err(unread) => {
            trex::trace::event(format_args!("the words of trex {} ask for no listing ({unread:?}); the run says why", which.name()));
            return None;
        }
    };
    if words.follow || words.inputs.is_empty() || words.inputs.iter().any(|input| input == "-") {
        return None;
    }
    let gains = words.record.is_none()
        && match words.select {
            Select::Tail(_) => words.numbered,
            Select::Range { .. } => true,
            Select::Head(_) => false,
        };
    Some(MayList { inputs: words.inputs, gains })
}

/// `trex head`, `trex tail` or `trex lines` over `args`.
pub fn run_listing(which: Listing, args: &[String]) -> ExitCode {
    run_listing_cut(which, args, None)
}

/// [`run_listing`], each input's part then cut to the first or last N lines
/// `cut` names, where it names them, as the one search's `--first N` and
/// `--last N` select inside its `--lines A..B`.
pub fn run_listing_cut(which: Listing, args: &[String], cut: Option<Select>) -> ExitCode {
    let name = which.name();
    let words = match read_words(which, args) {
        Ok(words) => words,
        Err(Unread::Help) => {
            usage(which, true);
            return ExitCode::SUCCESS;
        }
        Err(Unread::Usage) => {
            usage(which, false);
            return ExitCode::FAILURE;
        }
        Err(Unread::Unknown(flag)) => return crate::unknown_flag(name, &flag),
        Err(Unread::Said(why)) => {
            crate::out::say!("{why}");
            return ExitCode::FAILURE;
        }
    };
    let unit = match record_unit_of(words.record.as_ref(), &trex::ShapeSet::new()) {
        Ok(unit) => unit,
        Err(e) => {
            crate::out::say!("trex {name}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let painter = match painter_for(words.color.as_deref(), &words.colors) {
        Ok(p) => p,
        Err(e) => {
            crate::out::say!("trex: {e}");
            return ExitCode::FAILURE;
        }
    };
    list(which, words, &unit, &painter, cut)
}

/// The words `args` of the listing `which`, read, or why they ask for no listing.
/// Nothing is said here: the run says it.
fn read_words(which: Listing, args: &[String]) -> Result<Words, Unread> {
    let name = which.name();
    if args.is_empty() {
        return Err(Unread::Usage);
    }
    let mut positionals: Vec<String> = Vec::new();
    let mut count: Option<usize> = None;
    let mut range: Option<Select> = None;
    let mut record: Option<RecordSpec> = None;
    let mut numbered = false;
    let mut follow = false;
    let mut with_filename: Option<bool> = None;
    let mut binary = false;
    let mut walk = WalkOptions::default();
    let mut color: Option<String> = None;
    let mut colors: Vec<String> = Vec::new();
    let mut i = 0;
    let mut paths_only = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if paths_only || !crate::is_flag(arg) {
            positionals.push(arg.to_string());
            i += 1;
            continue;
        }
        if arg == "--" {
            paths_only = true;
            i += 1;
            continue;
        }
        let (flag, attached) = match arg.split_once('=') {
            Some((f, v)) if matches!(f, "--lines" | "--color" | "--colors") => (f, Some(v.to_string())),
            _ => (arg, None),
        };
        let mut value = |what: &str| -> Result<String, String> {
            if let Some(v) = &attached {
                return Ok(v.clone());
            }
            i += 1;
            args.get(i).cloned().ok_or_else(|| format!("trex {name}: {flag} needs {what}"))
        };
        let taken = match flag {
            "-n" | "--line-number" => {
                numbered = true;
                Ok(())
            }
            "-f" | "--follow" => {
                follow = true;
                Ok(())
            }
            "-H" | "--with-filename" => {
                with_filename = Some(true);
                Ok(())
            }
            "--no-filename" => {
                with_filename = Some(false);
                Ok(())
            }
            "--binary" => {
                binary = true;
                Ok(())
            }
            "--hidden" => {
                walk.hidden = true;
                Ok(())
            }
            "--no-ignore" => {
                walk.no_ignore = true;
                Ok(())
            }
            "--no-open" => {
                walk.no_open = true;
                Ok(())
            }
            "--color" => value("always, never, auto, 16, 256 or truecolor").map(|v| color = Some(v)),
            "--colors" => value("a spec, as in line:fg:green").map(|v| colors.push(v)),
            "--lines" if which != Listing::Lines => value("a range, as in 100..200, 100.. or ..200").and_then(|v| {
                Select::parse_range(&v).map(|s| range = Some(s)).map_err(|e| format!("trex {name}: --lines {e}"))
            }),
            "--record" | "--record-start" | "--record-span" => {
                take_record(flag, args, &mut i, &mut record).map_err(|e| format!("trex {name}: {e}"))
            }
            "-h" | "--help" => return Err(Unread::Help),
            // The coreutils spelling of a count, `-20`.
            _ if which != Listing::Lines
                && count.is_none()
                && positionals.is_empty()
                && arg.len() > 1
                && arg.starts_with('-')
                && arg[1..].bytes().all(|b| b.is_ascii_digit()) =>
            {
                count_of(name, &arg[1..]).map(|n| count = Some(n))
            }
            _ => return Err(Unread::Unknown(arg.to_string())),
        };
        if let Err(e) = taken {
            return Err(Unread::Said(e));
        }
        i += 1;
    }

    // What each input is cut to: the range for `lines` and for `--lines`,
    // the count otherwise, each the first argument that is not a flag.
    let select = match (which, range, count) {
        (Listing::Lines, ..) => {
            if positionals.is_empty() {
                return Err(Unread::Said("trex lines: a range comes first, as in `trex lines 100..200 FILE`".to_string()));
            }
            Select::parse_range(&positionals.remove(0)).map_err(|e| Unread::Said(format!("trex lines: {e}")))?
        }
        (_, Some(r), None) => r,
        (_, Some(_), Some(_)) => {
            return Err(Unread::Said(format!("trex {name}: --lines names the range in place of the number of records; give one")));
        }
        (_, None, given) => {
            let n = match given {
                Some(n) => n,
                None => {
                    if positionals.is_empty() {
                        return Err(Unread::Usage);
                    }
                    count_of(name, &positionals.remove(0)).map_err(Unread::Said)?
                }
            };
            if which == Listing::Head { Select::Head(n) } else { Select::Tail(n) }
        }
    };
    if follow && !select.runs_to_end() {
        return Err(Unread::Said(format!(
            "trex {name}: -f reads on as a file grows, past the end of what is printed, and a head or a range with a last record ends before the file does; follow a tail or a range A.."
        )));
    }
    walk.contents = trex::files::Contents::for_search(binary);
    Ok(Words { select, inputs: positionals, record, numbered, follow, with_filename, binary, walk, color, colors })
}

/// The listing `which` of the inputs `words` names, each cut to the records of
/// `unit` the words select and then to the first or last lines `cut` names,
/// painted by `painter`, and followed where they ask.
fn list(which: Listing, words: Words, unit: &trex::records::RecordUnit, painter: &trex::paint::Painter, cut: Option<Select>) -> ExitCode {
    let Words { select, inputs: positionals, numbered, follow, with_filename, binary, walk, .. } = words;
    let name = which.name();
    // A resident running this listing for its asker holds the files grep and scan
    // read, each with its lattice, and cuts a window of lines of one through the
    // line feeds the lattice keeps, where that reads what the disk does.
    let held = crate::cli_grep::held_for_this_ask();
    let a_directory = positionals.iter().any(|p| std::path::Path::new(p).is_dir());
    // With no path named, the input is the standard input. Each input is
    // printed when the walk hands it over, and a container's members are
    // dropped before the next container is opened.
    let named = if positionals.is_empty() { vec!["-".to_string()] } else { positionals };
    let mut inputs = Walk::new(&named, &walk);
    let walk_errors = inputs.errors_found();
    for e in &walk_errors {
        crate::out::say!("trex: {e}");
    }
    if follow && inputs.has_stdin() {
        crate::out::say!(
            "trex {name}: -f follows a file by name, and the standard input is read as it arrives already; name the file"
        );
        return ExitCode::FAILURE;
    }
    let headed = with_filename.unwrap_or_else(|| a_directory || inputs.several());
    // Lines print with their numbers where -n asks and never with offsets,
    // so a tail is not placed.
    let asked = Asked { numbers: numbered, binary, growing: follow, ..Asked::default() };
    let mut failed = !walk_errors.is_empty();
    let mut printed_any = false;
    let mut followees: Vec<Followee> = Vec::new();
    let mut archives_listed: Vec<std::path::PathBuf> = Vec::new();
    for found in inputs {
        let src = match found {
            Ok(src) => src,
            Err(e) => {
                crate::out::say!("trex: {e}");
                failed = true;
                continue;
            }
        };
        let src = &src;
        let label = src.name();
        let read = match held.as_ref().and_then(|held| held_window(held, src, select, unit, name)) {
            Some(part) => Ok(part),
            None => read_part(src, Some(select), unit, asked),
        };
        let part = match read {
            Ok(part) => part,
            Err(e) => {
                crate::out::say!("trex: cannot read {label}: {e}");
                failed = true;
                continue;
            }
        };
        let part = match cut {
            Some(cut) => cut_part(part, cut),
            None => part,
        };
        if part.binary && !binary {
            crate::out::say!("trex: {label} holds a NUL byte and is binary; --binary prints it");
            failed = true;
            continue;
        }
        if headed {
            if printed_any {
                crate::out::line("");
            }
            crate::out::line(&trex::report::listing_header(&label, painter));
        }
        printed_any = true;
        // A line the window ends in the middle of is still being written
        // where the file is followed; numbered, it waits for its newline so
        // it prints under one number.
        let complete = if follow && numbered {
            part.text.iter().rposition(|&b| b == b'\n').map_or(0, |at| at + 1)
        } else {
            part.text.len()
        };
        let shown = &part.text[..complete];
        if numbered {
            let index = LineIndex::new(shown).within(part.byte_base, part.line_base);
            trex::report::numbered_lines(shown, &index, painter, &mut |l| crate::out::line(l));
        } else if let Err(e) = write_raw(shown) {
            crate::out::say!("trex: cannot write the standard output: {e}");
            return ExitCode::FAILURE;
        }
        if follow && let Source::File(path) = src {
            let printed_lines = trex::byte_simd::count_byte(shown, b'\n');
            followees.push(Followee {
                path: path.clone(),
                label,
                offset: part.input_len,
                decoder: part.decoder(),
                next_line: part.line_base.map(|before| before + printed_lines + 1),
                pending: part.text[complete..].to_vec(),
            });
        }
        // The members of an archive are listed once, since the file that can
        // change is the archive; said once for each archive.
        if follow
            && let Source::Member { container, path, .. } = src
            && !archives_listed.contains(container)
        {
            let what = if path.is_empty() { "a compressed file is" } else { "the members of an archive are" };
            crate::out::say!("trex: {}: {what} listed once and not followed", container.display());
            archives_listed.push(container.clone());
        }
    }
    if !follow || followees.is_empty() {
        return if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    }
    follow_listing(followees, numbered, headed, painter)
}

/// `part` cut to its first or last `n` lines as `cut` names them, its place in
/// the input moved past the lines dropped ahead of them; a range, or a count
/// at least the part's lines, leaves it whole.
fn cut_part(mut part: crate::cli_window::Part, cut: Select) -> crate::cli_window::Part {
    let ends: Vec<usize> = part.text.iter().enumerate().filter(|&(_, &b)| b == b'\n').map(|(at, _)| at + 1).collect();
    let lines = ends.len() + usize::from(part.text.last().is_some_and(|&b| b != b'\n'));
    let (from, to) = match cut {
        Select::Head(0) => (0, 0),
        Select::Tail(0) => (part.text.len(), part.text.len()),
        Select::Head(n) if n < lines => (0, ends[n - 1]),
        Select::Tail(n) if n < lines => (ends[lines - n - 1], part.text.len()),
        Select::Head(_) | Select::Tail(_) | Select::Range { .. } => return part,
    };
    let dropped = ends.iter().take_while(|&&end| end <= from).count();
    part.text.truncate(to);
    part.text.drain(..from);
    part.byte_base = part.byte_base.map(|base| base + from);
    part.line_base = part.line_base.map(|before| before + dropped);
    part
}

/// The window `select` names of `src` under `unit`, cut through the lattice the
/// resident running this listing holds of it, by the line feeds the lattice
/// keeps, rather than read from the disk: where `src` is a file the resident holds
/// as it is now, the records are lines, the file's opening declares no mark, and
/// the window holds no NUL byte, so it is the window read_part reads from the
/// disk. `None` leaves the file to read_part; what kept a held file from being
/// mapped or cut is said in the trace, and read_part reads it.
fn held_window(held: &crate::cli_grep::HeldReadings, src: &Source, select: Select, unit: &trex::records::RecordUnit, command: &str) -> Option<crate::cli_window::Part> {
    let Source::File(path) = src else {
        return None;
    };
    if *unit != trex::records::RecordUnit::Line {
        return None;
    }
    let (lattice, len) = held.held_lattice(path)?;
    let from_the_disk = |why: &dyn std::fmt::Display| trex::trace::event(format_args!("{}: {why}; its window is read from the disk", path.display()));
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(why) => {
            from_the_disk(&why);
            return None;
        }
    };
    // SAFETY: the file is mapped for as long as its window is cut, as it is while
    // the resident sketches it.
    let bytes = match unsafe { memmap2::Mmap::map(&file) } {
        Ok(bytes) => bytes,
        Err(why) => {
            from_the_disk(&why);
            return None;
        }
    };
    if bytes.len() as u64 != len || trex::encoding::Encoding::declared(&bytes).1 != 0 {
        return None;
    }
    let window = match trex::window::window_in(&trex::lattice::Input::with(&bytes[..], lattice), select, unit) {
        Ok(window) => window,
        Err(why) => {
            from_the_disk(&why);
            return None;
        }
    };
    if window.bytes.contains(&0) {
        return None;
    }
    trex::trace::rung(command, "the file's lattice", bytes.len());
    Some(crate::cli_window::Part::from(window))
}

/// Write `bytes` to the standard output as they are, after the header and the
/// lines this thread holds to print before them.
fn write_raw(bytes: &[u8]) -> std::io::Result<()> {
    crate::out::flush();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    out.write_all(bytes)?;
    out.flush()
}

/// One file a listing follows: its name as given, where following it picks
/// up, how its bytes decode, and, numbered, the number its next line takes,
/// which an unnumbered listing never counted, and the line it is still
/// receiving.
struct Followee {
    path: std::path::PathBuf,
    label: String,
    offset: usize,
    decoder: Incremental,
    next_line: Option<usize>,
    pending: Vec<u8>,
}

impl Followee {
    /// What there is to print once `text`, the next of the file's text, has
    /// arrived: the text as it is, or, where the lines are numbered, the lines
    /// whose ends are here.
    fn ready(&mut self, text: Vec<u8>, numbered: bool) -> Vec<u8> {
        if !numbered {
            return text;
        }
        self.pending.extend_from_slice(&text);
        let ended = self.pending.iter().rposition(|&b| b == b'\n').map_or(0, |last| last + 1);
        self.pending.drain(..ended).collect()
    }

    /// What there is still to print of a file that was truncated, replaced or
    /// removed, the line it was receiving among it. What arrives next begins the
    /// file then under its name.
    fn rest(&mut self, numbered: bool) -> Vec<u8> {
        let cut_short = std::mem::replace(&mut self.decoder, Incremental::from_start()).finish();
        let mut rest = self.ready(cut_short, numbered);
        rest.append(&mut self.pending);
        rest
    }

    /// Print `text`, its lines numbered from the file's next line where the
    /// lines are numbered.
    fn print(&mut self, text: &[u8], numbered: bool, painter: &trex::paint::Painter) -> std::io::Result<()> {
        if !numbered {
            return write_raw(text);
        }
        let index = LineIndex::new(text).within(Some(0), self.next_line.map(|next| next - 1));
        trex::report::numbered_lines(text, &index, painter, &mut |l| crate::out::line(l));
        self.next_line = self.next_line.map(|next| next + index.lines());
        Ok(())
    }
}

/// Follow `files` as they grow, printing what each gains, a header before a
/// file whose output follows another's where the listing heads its inputs.
/// A file truncated, replaced or removed is said so on the standard error
/// and read again from its start. Runs until it is interrupted.
fn follow_listing(mut files: Vec<Followee>, numbered: bool, headed: bool, painter: &trex::paint::Painter) -> ExitCode {
    let watched: Vec<(std::path::PathBuf, usize)> = files.iter().map(|f| (f.path.clone(), f.offset)).collect();
    let mut follower = match Follower::new(&watched) {
        Ok(follower) => follower,
        Err(e) => {
            crate::out::say!("trex: cannot follow: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(why) = follower.unnotified() {
        crate::out::say!("trex: no change notifications ({why}); looking at the files once a second");
    }
    // The file whose lines were printed last, so a header marks a change.
    let mut last = files.len().saturating_sub(1);
    loop {
        // What the files have printed so far is written before the wait for
        // what they gain next.
        crate::out::flush();
        let (i, change) = match follower.wait() {
            Ok(next) => next,
            Err(e) => {
                crate::out::say!("trex: cannot follow {e}");
                return ExitCode::FAILURE;
            }
        };
        let f = &mut files[i];
        let grew = matches!(change, Change::Appended { .. });
        let text = match change {
            Change::Appended { bytes, .. } => {
                let text = f.decoder.decode(&bytes);
                f.ready(text, numbered)
            }
            Change::Truncated => {
                crate::out::say!("trex: {}: truncated; printing it from its start", f.label);
                f.rest(numbered)
            }
            Change::Replaced => {
                crate::out::say!("trex: {}: replaced by another file; printing that from its start", f.label);
                f.rest(numbered)
            }
            Change::Gone => {
                crate::out::say!("trex: {}: removed; waiting for a file under its name", f.label);
                f.rest(numbered)
            }
        };
        if !text.is_empty() {
            if headed && last != i {
                crate::out::line("");
                crate::out::line(&trex::report::listing_header(&f.label, painter));
                last = i;
            }
            if let Err(e) = f.print(&text, numbered, painter) {
                crate::out::say!("trex: cannot write the standard output: {e}");
                return ExitCode::FAILURE;
            }
        }
        if !grew {
            f.next_line = Some(1);
        }
    }
}
