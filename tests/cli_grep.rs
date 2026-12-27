//! What `trex grep` does past what GNU grep can check: tests/grep_oracle.rs
//! checks it against grep where the two mean to agree, and these check it where
//! the owner's rulings or grep 3.0's own faults make them differ, and over what
//! grep lacks: the walk, the marks, and token patterns.

use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A folder of this test's own.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("trex-cli-grep-{name}-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("a leftover test folder can be cleared");
        }
        std::fs::create_dir_all(&dir).expect("a test folder can be made");
        Self(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().expect("a file has a folder")).expect("its folder can be made");
        std::fs::write(&path, bytes).expect("the file can be written");
    }

    /// `trex grep ARGS` in this folder, with `stdin` piped in or a closed
    /// standard input, answering its exit status and standard output. The
    /// input is written on a thread of its own while the output is read, so a
    /// run that prints as it reads a large input never waits on a full pipe.
    fn grep(&self, args: &[&str], stdin: Option<&[u8]>) -> (i32, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_trex"));
        command.arg("grep").args(args).current_dir(&self.0).env_remove("GREP_COLORS").env("TREX_RESIDENT", "off");
        command.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().expect("run trex");
        let input = stdin.map(|bytes| (child.stdin.take().expect("the pipe was asked for"), bytes));
        let done = std::thread::scope(|scope| {
            if let Some((mut pipe, bytes)) = input {
                scope.spawn(move || match pipe.write_all(bytes) {
                    Ok(()) => {}
                    Err(e) if e.kind() == ErrorKind::BrokenPipe => {}
                    Err(e) => panic!("writing the standard input: {e}"),
                });
            }
            child.wait_with_output().expect("trex finishes")
        });
        let status = done.status.code().expect("trex exits with a status");
        (status, String::from_utf8_lossy(&done.stdout).into_owned())
    }

    /// `trex grep ARGS` in this folder with the file `name` as its standard input,
    /// which it reads as a redirected file is read, a block at a time.
    fn grep_reading(&self, args: &[&str], name: &str) -> (i32, String) {
        let input = std::fs::File::open(self.0.join(name)).expect("the file opens");
        let done = Command::new(env!("CARGO_BIN_EXE_trex"))
            .arg("grep")
            .args(args)
            .current_dir(&self.0)
            .env_remove("GREP_COLORS")
            .env("TREX_RESIDENT", "off")
            .stdin(input)
            .output()
            .expect("run trex");
        (done.status.code().expect("trex exits with a status"), String::from_utf8_lossy(&done.stdout).into_owned())
    }

    /// `trex grep ARGS` in this folder, with the file `reading` as its standard
    /// input where one is named and a closed standard input where none is,
    /// answering its exit status, standard output and standard error.
    fn grep_said(&self, args: &[&str], reading: Option<&str>) -> (i32, String, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_trex"));
        command.arg("grep").args(args).current_dir(&self.0).env_remove("GREP_COLORS").env("TREX_RESIDENT", "off");
        match reading {
            Some(name) => command.stdin(std::fs::File::open(self.0.join(name)).expect("the file opens")),
            None => command.stdin(Stdio::null()),
        };
        let done = command.output().expect("run trex");
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (done.status.code().expect("trex exits with a status"), text(&done.stdout), text(&done.stderr))
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("the test folder {} stayed: {e}", self.0.display());
        }
    }
}

/// A file past the size whose lines are found across the cores answers what its
/// lines say, in order, by each way of finding them: the bytes every match
/// contains, those kept to whole words, the line search, and each line alone
/// where a stray byte reaches a pattern that can take it. Line numbers and inverted
/// counts read the lines between the matches.
#[test]
fn a_file_searched_across_the_cores_answers_what_its_lines_say() {
    let tag = |k: usize| ["needle", "needles", "a needle here", "plain", "plain", "plain", "plain"][k % 7];
    let tail = |k: usize| k % 1000;
    let lines = 800_000;
    let mut text = Vec::new();
    for k in 0..lines {
        text.extend_from_slice(format!("row {k:06} {} {}x\n", tag(k), tail(k)).as_bytes());
        if k == 400_000 {
            text.extend_from_slice(b"stray \xFFx here\n");
        }
    }
    assert!(text.len() > 16 << 20, "{} bytes", text.len());
    let dir = Dir::new("across");
    dir.write("big.txt", &text);
    let count = |want: fn(usize) -> bool| (0..lines).filter(|&k| want(k)).count();
    let shown = |args: &[&str]| {
        let (status, out) = dir.grep(args, None);
        assert_eq!(status, 0, "{args:?}");
        out
    };
    let holds_bytes = count(|k| k % 7 < 3);
    assert_eq!(shown(&["-c", "needle", "big.txt"]).trim(), holds_bytes.to_string());
    let whole_word = count(|k| k % 7 == 0 || k % 7 == 2);
    assert_eq!(shown(&["-c", "-w", "needle", "big.txt"]).trim(), whole_word.to_string());
    let three_digits = count(|k| k % 1000 >= 100);
    assert_eq!(shown(&["-c", "-E", "[0-9]{3}x", "big.txt"]).trim(), three_digits.to_string());
    assert_eq!(shown(&["-c", "-v", "needle", "big.txt"]).trim(), (lines + 1 - holds_bytes).to_string());
    let numbered = shown(&["-n", "-E", "row 79999[0-9] (a|needle)", "big.txt"]);
    let expected: String = (799_990..lines)
        .filter(|&k| k % 7 < 3)
        .map(|k| format!("{}:row {k:06} {} {}x\n", k + 2, tag(k), tail(k)))
        .collect();
    assert_eq!(numbered, expected, "a line's number counts the stray line before it");
    assert_eq!(shown(&["-c", "-P", "[^a-z0-9 ]x", "big.txt"]).trim(), "1", "the bytes every match contains, then each such line alone");
    assert_eq!(shown(&["-c", "-P", "[^a-z0-9 ]x|[^a-z0-9 ]q", "big.txt"]).trim(), "1", "the line search gives way where a stray byte is");
}

/// A file large enough to stream across the cores prints what the same file read
/// whole prints, which `-m` asks for, and what it prints read in as the standard
/// input: lines that run through several pieces, a last line with no feed, a
/// NUL deep in the file, a mark at its head, a line with bytes that make no
/// character, and lines that end in a carriage return.
#[test]
fn a_file_streamed_across_the_cores_prints_what_a_whole_read_prints() {
    let filler = |text: &mut Vec<u8>, until: usize| {
        let mut line = 0u32;
        while text.len() < until {
            if line.is_multiple_of(613) {
                text.extend_from_slice(format!("{line} a needle here\n").as_bytes());
            } else {
                text.extend_from_slice(b"the quick brown fox jumps over the lazy dog\n");
            }
            line += 1;
        }
    };
    let mut long_lines = Vec::new();
    filler(&mut long_lines, 5 << 20);
    for _line in 0..3 {
        long_lines.extend_from_slice(&b"x".repeat(3 << 20));
        long_lines.extend_from_slice(b" needle at the end of a long line\n");
    }
    filler(&mut long_lines, 18 << 20);
    let mut unfinished = Vec::new();
    filler(&mut unfinished, 17 << 20);
    unfinished.extend_from_slice(b"a last needle with no feed");
    let mut late_nul = Vec::new();
    filler(&mut late_nul, 9 << 20);
    late_nul.extend_from_slice(b"a needle \0 beside a NUL\n");
    filler(&mut late_nul, 17 << 20);
    let mut marked = b"\xEF\xBB\xBF".to_vec();
    filler(&mut marked, 17 << 20);
    let mut stray = Vec::new();
    filler(&mut stray, 9 << 20);
    stray.extend_from_slice(b"a needle \xFF\xFE stray\n");
    filler(&mut stray, 17 << 20);
    let mut feeds = Vec::new();
    filler(&mut feeds, 17 << 20);
    let returns: Vec<u8> =
        feeds.split_inclusive(|&b| b == b'\n').flat_map(|line| [&line[..line.len() - 1], &b"\r\n"[..]].concat()).collect();
    let dir = Dir::new("streamed");
    let cases = [
        ("long.txt", &long_lines),
        ("unfinished.txt", &unfinished),
        ("nul.txt", &late_nul),
        ("marked.txt", &marked),
        ("stray.txt", &stray),
        ("returns.txt", &returns),
    ];
    for (name, bytes) in cases {
        assert!(bytes.len() > 16 << 20, "{name} is past the size that streams");
        dir.write(name, bytes);
        for args in [&["-n", "needle"][..], &["-c", "needle"], &["-b", "-o", "needle"], &["-n", "--color=always", "needle"], &["needle"]] {
            let file: Vec<&str> = args.iter().copied().chain([name]).collect();
            let whole: Vec<&str> = ["-m", "1000000000"].into_iter().chain(file.iter().copied()).collect();
            let read_in: Vec<&str> = args.iter().copied().chain(["--label", name]).collect();
            let streamed = dir.grep(&file, None);
            assert_eq!(streamed, dir.grep(&whole, None), "{name} {args:?} against a whole read");
            assert_eq!(streamed, dir.grep_reading(&read_in, name), "{name} {args:?} against the standard input");
        }
    }
}

/// A NUL turns a file binary where GNU grep 3.12 turns it. Grep reads 96 KiB at a
/// time, rounded up to whole pages of the host's memory, and prints the lines
/// that end before the read in which a NUL comes, a line crossing into that read
/// going with it. Past there it selects quietly, and once it has selected a line there
/// it says on its standard error that the file is a binary file that matches:
/// under -m too, which counts on to its limit, and never under -c, -l or -q. The
/// file named, read in as the standard input and streamed across the cores
/// print the same.
#[test]
fn a_nul_turns_a_file_binary_at_the_read_in_which_it_comes() {
    /// Lines naming the byte at which each starts, each containing the word
    /// needle, to `until` bytes.
    fn fill(text: &mut Vec<u8>, until: usize) {
        while text.len() < until {
            let at = text.len();
            text.extend_from_slice(format!("{at} a needle\n").as_bytes());
        }
    }
    let page = trex::host::page_size().expect("the host's page size");
    let read = (96 * 1024usize).next_multiple_of(page);
    let mut small = Vec::new();
    fill(&mut small, 2 * read + read / 3);
    small.extend_from_slice(b"a needle \0 beside a NUL\n");
    fill(&mut small, 4 * read);
    let mut large = Vec::new();
    fill(&mut large, 9 << 20);
    large.extend_from_slice(b"a needle \0 beside a NUL\n");
    fill(&mut large, 17 << 20);
    let dir = Dir::new("nul-read");
    for (name, bytes) in [("small.txt", &small), ("large.txt", &large)] {
        dir.write(name, bytes);
        let nul = bytes.iter().position(|&b| b == 0).expect("the file holds a NUL");
        let start = nul - nul % read;
        // The lines whose feed comes before the read in which the NUL comes,
        // numbered.
        let printed: String = bytes
            .split_inclusive(|&b| b == b'\n')
            .scan(0, |end, line| {
                *end += line.len();
                Some((*end, line))
            })
            .take_while(|&(end, _line)| end <= start)
            .enumerate()
            .map(|(k, (_end, line))| format!("{}:{}", k + 1, String::from_utf8_lossy(line)))
            .collect();
        let shown = printed.lines().count();
        assert!(shown > 1000, "{name}: {shown} lines before the read in which the NUL comes");
        let said = format!("trex grep: {name}: binary file matches\n");
        assert_eq!(dir.grep_said(&["-n", "needle", name], None), (0, printed.clone(), said.clone()), "{name} named");
        assert_eq!(dir.grep_said(&["-n", "needle", "--label", name], Some(name)), (0, printed.clone(), said.clone()), "{name} read in");
        let most = (shown + 2).to_string();
        assert_eq!(dir.grep_said(&["-n", "-m", &most, "needle", name], None), (0, printed.clone(), said.clone()), "{name} under -m");
        let first = (0, "1:0 a needle\n".to_string(), String::new());
        assert_eq!(dir.grep_said(&["-n", "^0 a needle$", name], None), first, "{name}, no line past the NUL selected");
        let counted = bytes.split(|&b| b == b'\n' || b == 0).filter(|line| line.windows(6).any(|w| w == b"needle")).count();
        assert_eq!(dir.grep_said(&["-c", "needle", name], None), (0, format!("{counted}\n"), String::new()), "{name} counted");
        assert_eq!(dir.grep_said(&["-l", "needle", name], None), (0, format!("{name}\n"), String::new()), "{name} listed");
        assert_eq!(dir.grep_said(&["-q", "needle", name], None), (0, String::new(), String::new()), "{name} quiet");
    }
}

/// A count reads a NUL as GNU grep 3.12 reads it, wherever it comes: before the
/// lines that match, between them, after them and inside one. With no flag the
/// NUL ends a line, so `-c -v` counts the pieces into which it cuts a line; under
/// `-a` it is a byte of its line; under `-I` the file selects nothing and the run
/// exits 1. Each count is what grep 3.12 prints for the same bytes and flags.
#[test]
fn a_count_reads_a_nul_as_grep_does_wherever_it_comes() {
    let files: [(&str, &[u8]); 4] = [
        ("before.bin", b"x\0y\nneedle a\nplain\nneedle b\n"),
        ("between.bin", b"needle a\nx\0y\nplain\nneedle b\n"),
        ("after.bin", b"needle a\nplain\nneedle b\nx\0y\n"),
        ("inside.bin", b"needle\0needle\nplain\n"),
    ];
    // For each file, what `-c` and `-c -v` print with no flag, under -a and
    // under -I.
    let counts = [[(2, 3), (2, 2), (0, 0)], [(2, 3), (2, 2), (0, 0)], [(2, 3), (2, 2), (0, 0)], [(2, 1), (1, 1), (0, 0)]];
    let dir = Dir::new("nul-counts");
    for ((name, bytes), by_flag) in files.into_iter().zip(counts) {
        dir.write(name, bytes);
        for (flag, (matching, others)) in [None, Some("-a"), Some("-I")].into_iter().zip(by_flag) {
            for (inverted, count) in [(false, matching), (true, others)] {
                let args: Vec<&str> = flag.into_iter().chain(["-c"]).chain(inverted.then_some("-v")).chain(["needle", name]).collect();
                let wanted = (i32::from(count == 0), format!("{count}\n"), String::new());
                assert_eq!(dir.grep_said(&args, None), wanted, "{args:?}");
            }
        }
    }
}

/// A count past a NUL is the same count however the file is read, with the NUL
/// before the lines that match, between them and after them, at three sizes:
/// four of grep's reads, read whole in one piece; 17 MB, which a plain count
/// streams; and 20 MB with the NUL past 16 MiB, where a count asked with `-A`
/// reads the file whole and finds its lines across the cores. With no flag a
/// NUL ends a line from the read in which it comes, and no NUL comes before the
/// first, so the count is of the pieces into which line feeds and NULs cut the
/// file; under `-a` it is of the lines; under `-I` the file selects nothing and
/// the run exits 1.
#[test]
fn a_count_past_a_nul_is_the_same_however_the_file_is_read() {
    /// Lines naming the byte at which each starts and ending in `word`, to
    /// `until` bytes.
    fn fill(text: &mut Vec<u8>, until: usize, word: &str) {
        while text.len() < until {
            let at = text.len();
            text.extend_from_slice(format!("{at} a {word}\n").as_bytes());
        }
    }
    /// How many of `pieces` contain the word needle, and how many do not.
    fn counted<'a>(pieces: impl Iterator<Item = &'a [u8]>) -> (usize, usize) {
        let (mut holding, mut others) = (0, 0);
        for piece in pieces {
            if piece.windows(6).any(|w| w == b"needle") {
                holding += 1;
            } else {
                others += 1;
            }
        }
        (holding, others)
    }
    let page = trex::host::page_size().expect("the host's page size");
    let read = (96 * 1024usize).next_multiple_of(page);
    let sizes = [("four reads", 2 * read + read / 3, 4 * read), ("17 MB", 9 << 20, 17 << 20), ("20 MB", 17 << 20, 20 << 20)];
    let places: [(&str, &str, &[u8], &str); 3] = [
        ("before", "plain line", b"a line \0 beside a NUL\n", "needle"),
        ("between", "needle", b"a needle \0 and a needle\n", "needle"),
        ("after", "needle", b"a line \0 beside a NUL\n", "plain line"),
    ];
    let dir = Dir::new("nul-count-reads");
    for (size, to_nul, to_end) in sizes {
        for (place, first, with_nul, last) in places {
            let mut bytes = Vec::new();
            fill(&mut bytes, to_nul, first);
            bytes.extend_from_slice(with_nul);
            fill(&mut bytes, to_end, last);
            let name = format!("{place}-{}k.txt", to_end >> 10);
            dir.write(&name, &bytes);
            let text = &bytes[..bytes.len() - 1];
            let lines = counted(text.split(|&b| b == b'\n'));
            let cut = counted(text.split(|&b| b == b'\n' || b == 0));
            for (flag, (holding, others)) in [(None, cut), (Some("-a"), lines), (Some("-I"), (0, 0))] {
                let asks: [(&[&str], usize); 3] = [(&["-c"], holding), (&["-c", "-v"], others), (&["-c", "-A", "1"], holding)];
                for (asked, count) in asks {
                    let args: Vec<&str> = flag.into_iter().chain(asked.iter().copied()).chain(["needle", &name]).collect();
                    let wanted = (i32::from(count == 0), format!("{count}\n"), String::new());
                    assert_eq!(dir.grep_said(&args, None), wanted, "{size}, the NUL {place} the lines that match: {args:?}");
                }
            }
        }
    }
}

/// The lines of `text`, sorted, since a walk's order is the walk's.
fn sorted(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.lines().collect();
    lines.sort_unstable();
    lines
}

fn tree(name: &str) -> Dir {
    let dir = Dir::new(name);
    dir.write(".ignore", b"skipped.txt\n");
    dir.write("seen.txt", b"needle seen\n");
    dir.write("skipped.txt", b"needle skipped\n");
    dir.write(".hidden.txt", b"needle hidden\n");
    dir.write("sub/low.txt", b"needle low\n");
    dir
}

#[test]
fn a_walk_skips_hidden_and_ignored_files_with_no_flag() {
    let dir = tree("walk");
    let (status, out) = dir.grep(&["needle", "."], None);
    assert_eq!(status, 0);
    assert_eq!(sorted(&out), ["./seen.txt:needle seen", "./sub/low.txt:needle low"]);
    let (_, out) = dir.grep(&["needle", "sub"], None);
    assert_eq!(out, "sub/low.txt:needle low\n");
}

#[test]
fn each_widening_flag_adds_what_it_names_and_r_reads_everything() {
    let dir = tree("widen");
    let (_, out) = dir.grep(&["--hidden", "needle", "seen.txt", "."], None);
    assert!(out.contains("./.hidden.txt:needle hidden"), "{out}");
    assert!(!out.contains("skipped"), "{out}");
    let (_, out) = dir.grep(&["--no-ignore", "needle", "."], None);
    assert!(out.contains("./skipped.txt:needle skipped"), "{out}");
    assert!(!out.contains("hidden"), "{out}");
    let (_, out) = dir.grep(&["-r", "-h", "needle", "."], None);
    assert_eq!(sorted(&out), ["needle hidden", "needle low", "needle seen", "needle skipped"]);
}

/// With no path, a pipe or a redirected file on the standard input is read, an
/// empty one too, which has no match, as grep reads it; NUL, which a closed
/// standard input and a tool call give, is no input, and the folder is walked.
#[test]
fn no_path_reads_what_is_piped_and_else_walks_here() {
    let dir = tree("no-path");
    let (status, out) = dir.grep(&["needle"], Some(b"x\nneedle piped\n"));
    assert_eq!((status, out.as_str()), (0, "needle piped\n"));
    let (status, out) = dir.grep(&["needle"], None);
    assert_eq!(status, 0, "a closed standard input is not an input");
    assert_eq!(sorted(&out), ["seen.txt:needle seen", "sub/low.txt:needle low"]);
    let (status, out) = dir.grep(&["needle"], Some(b""));
    assert_eq!((status, out.as_str()), (1, ""), "an empty pipe is read, and has no match");
    dir.write("empty.txt", b"");
    let (status, out) = dir.grep_reading(&["needle"], "empty.txt");
    assert_eq!((status, out.as_str()), (1, ""), "an empty redirected file is read too");
    let (_, out) = dir.grep(&["-r", "-c", "needle"], Some(b"needle piped\n"));
    assert!(out.contains("seen.txt:1"), "-r walks whatever is piped: {out}");
}

/// `text` in UTF-16 LE behind its mark.
fn utf16(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

/// `text` in UTF-32 LE behind its mark.
fn utf32(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE, 0, 0];
    bytes.extend(text.chars().flat_map(|c| u32::from(c).to_le_bytes()));
    bytes
}

#[test]
fn a_utf16_or_utf32_mark_is_decoded_and_every_other_file_is_its_own_bytes() {
    let dir = Dir::new("marks");
    dir.write("wide.txt", &utf16("needle wide\nother\n"));
    dir.write("wider.txt", &utf32("needle wider\nother\n"));
    dir.write("bom.txt", b"\xEF\xBB\xBFneedle\n");
    assert_eq!(dir.grep(&["needle", "wide.txt"], None), (0, "needle wide\n".to_string()));
    assert_eq!(dir.grep(&["needle", "wider.txt"], None), (0, "needle wider\n".to_string()));
    assert_eq!(dir.grep(&["-c", "needle", "wide.txt"], None), (0, "1\n".to_string()));
    let (status, out) = dir.grep(&["-U", "needle", "wide.txt"], None);
    assert_eq!((status, out.as_str()), (1, ""), "-U reads the file's own bytes");
    assert_eq!(dir.grep(&["-c", "^needle", "bom.txt"], None).1, "0\n", "a UTF-8 mark stays in its line");
    assert_eq!(dir.grep(&["-c", "--decode", "^needle", "bom.txt"], None).1, "1\n", "--decode reads past it");
}

#[test]
fn a_mark_is_decoded_from_a_pipe_too() {
    let dir = Dir::new("pipe-marks");
    assert_eq!(dir.grep(&["needle"], Some(&utf16("needle wide\nother\n"))), (0, "needle wide\n".to_string()));
}

#[test]
fn a_token_pattern_reads_each_line_alone() {
    let dir = Dir::new("tokens");
    dir.write("mail.txt", b"write to amy@x.com now\nnothing here\nhe said \"hi\nmail bob@y.org\n");
    let (status, out) = dir.grep(&["-t", r"\E", "mail.txt"], None);
    assert_eq!(status, 0);
    assert_eq!(out, "write to amy@x.com now\nmail bob@y.org\n", "the odd quote reaches no further than its line");
    assert_eq!(dir.grep(&["-tc", r"\E", "mail.txt"], None).1, "2\n");
    assert_eq!(dir.grep(&["-to", r"\E", "mail.txt"], None).1, "amy@x.com\nbob@y.org\n");
    assert_eq!(dir.grep(&["-tn", r"\E", "mail.txt"], None).1, "1:write to amy@x.com now\n4:mail bob@y.org\n");
    assert_eq!(dir.grep(&["-tv", r"\E", "mail.txt"], None).1, "nothing here\nhe said \"hi\n");
    assert_eq!(dir.grep(&["-t", r"\N{>=500}"], Some(b"10\n500\n499 501\n")).1, "500\n499 501\n");
}

#[test]
fn a_token_pattern_reads_inside_a_quoted_string() {
    let dir = Dir::new("quoted");
    dir.write("code.txt", b"send(\"amy@x.com\");\nlet x = 1;\n");
    assert_eq!(dir.grep(&["-to", r"\E", "code.txt"], None).1, "amy@x.com\n");
    assert_eq!(dir.grep(&["-tc", r"\E", "code.txt"], None).1, "1\n");
    assert_eq!(dir.grep(&["-to", r"\{quoted}", "code.txt"], None).1, "\"amy@x.com\"\n", "the quoted token still matches");
}

#[test]
fn a_token_pattern_takes_the_flags_that_narrow_a_match() {
    let dir = Dir::new("token-flags");
    dir.write("mail.txt", b"amy@x.com\nwrite amy@x.com\n");
    assert_eq!(dir.grep(&["-tx", r"\E", "mail.txt"], None).1, "amy@x.com\n");
    assert_eq!(dir.grep(&["-t", "-e", "\"write\"", "-e", "\"absent\"", "mail.txt"], None).1, "write amy@x.com\n");
    assert_eq!(dir.grep(&["-ti", "\"WRITE\"", "mail.txt"], None).1, "write amy@x.com\n");
}

/// A token search of a file past the size whose lines are found across the cores
/// answers what its lines say: led from line to line by the text its pattern
/// requires where it requires one, with its case folded under -i, and reading
/// each line alone where it requires none. The word as a token, the same letters
/// inside a longer word, the word in a quoted string, the word as a whole line,
/// the word in capitals and with a Kelvin sign for its k, a word with a long s,
/// and mail addresses, by counts, whole words, whole lines, inverted counts and
/// line numbers, each as the same file read whole and read in as the standard
/// input prints it.
#[test]
fn a_token_search_across_the_cores_answers_what_its_lines_say() {
    let lines = 700_000;
    let line = |k: usize| match k % 11 {
        0 => format!("row {k} Bulkington sailed\n"),
        1 => format!("row {k} Bulkingtons sailed\n"),
        2 => format!("row {k} said \"Bulkington\" then\n"),
        3 => format!("row {k} mail amy{k}@x.com\n"),
        4 => "Bulkington\n".to_string(),
        5 => format!("row {k} BULKINGTON shouted\n"),
        6 => format!("row {k} BUL\u{212A}INGTON with a Kelvin sign\n"),
        7 => format!("row {k} \u{17F}ailed long\n"),
        _ => format!("row {k} plain words here\n"),
    };
    let text: Vec<u8> = (0..lines).flat_map(|k| line(k).into_bytes()).collect();
    assert!(text.len() > 16 << 20, "{} bytes", text.len());
    let dir = Dir::new("token-across");
    dir.write("big.txt", &text);
    let of = |kinds: &[usize]| (0..lines).filter(|k| kinds.contains(&(k % 11))).count();
    let count = |kinds: &[usize]| of(kinds).to_string();
    let cases: [(&[&str], String); 9] = [
        (&["-t", "-c", "\"Bulkington\""], count(&[0, 2, 4])),
        (&["-t", "-c", "-w", "\"Bulkington\""], count(&[0, 2, 4])),
        (&["-t", "-c", "-x", "\"Bulkington\""], count(&[4])),
        (&["-t", "-c", "-v", "\"Bulkington\""], (lines - of(&[0, 2, 4])).to_string()),
        (&["-t", "-c", "\"sailed\""], count(&[0, 1])),
        (&["-t", "-c", "-i", "\"BULKINGTON\""], count(&[0, 2, 4, 5, 6])),
        (&["-t", "-c", "-i", "\"SAILED\""], count(&[0, 1, 7])),
        (&["-t", "-c", r"\E"], count(&[3])),
        (&["-t", "-c", "-v", r"\E"], (lines - of(&[3])).to_string()),
    ];
    for (args, want) in &cases {
        let file: Vec<&str> = args.iter().copied().chain(["big.txt"]).collect();
        let (status, out) = dir.grep(&file, None);
        assert_eq!((status, out.trim()), (0, want.as_str()), "{args:?}");
    }
    for args in [
        &["-t", "-n", "\"Bulkington\""][..],
        &["-t", "-n", "-w", "\"sailed\""],
        &["-t", "-n", "-i", "\"BULKINGTON\""],
        &["-t", "-n", r"\E"],
        &["-t", "-b", "-o", "\"Bulkington\""],
    ] {
        let file: Vec<&str> = args.iter().copied().chain(["big.txt"]).collect();
        let whole: Vec<&str> = ["-m", "1000000000"].into_iter().chain(file.iter().copied()).collect();
        let read_in: Vec<&str> = args.iter().copied().chain(["--label", "big.txt"]).collect();
        let found = dir.grep(&file, None);
        assert_eq!(found.0, 0, "{args:?}");
        assert_eq!(found, dir.grep(&whole, None), "{args:?} against a whole read");
        assert_eq!(found, dir.grep_reading(&read_in, "big.txt"), "{args:?} against the standard input");
    }
    let numbered = dir.grep(&["-t", "-n", "\"Bulkington\"", "big.txt"], None).1;
    let expected: String = (0..lines).filter(|k| [0, 2, 4].contains(&(k % 11))).map(|k| format!("{}:{}", k + 1, line(k))).collect();
    assert_eq!(numbered, expected, "every line containing the word as a token, numbered");
}

#[test]
fn a_url_leaves_out_a_closing_backtick() {
    let dir = Dir::new("url");
    assert_eq!(dir.grep(&["-to", r"\U"], Some(b"see `https://a.com/x` now\n")).1, "https://a.com/x\n");
}

#[test]
fn a_character_past_ascii_beside_a_match_is_a_word_character_to_w() {
    let dir = Dir::new("word");
    dir.write("words.txt", "\u{e9}foo\nfoo\u{e9}\nfoo\n".as_bytes());
    assert_eq!(dir.grep(&["-w", "foo", "words.txt"], None).1, "foo\n");
    assert_eq!(dir.grep(&["-Fw", "foo", "words.txt"], None).1, "foo\n");
}

#[test]
fn a_reference_in_a_second_pattern_names_that_patterns_group() {
    let dir = Dir::new("refs");
    dir.write("refs.txt", b"aa\nbb\nab\n");
    assert_eq!(dir.grep(&["-E", "-e", r"(a)\1", "-e", r"(b)\1", "refs.txt"], None).1, "aa\nbb\n");
}

#[test]
fn p_reads_the_raw_search_and_takes_one_pattern() {
    let dir = Dir::new("perl");
    dir.write("raw.txt", b"foobar\nbar\nfoo 42\n");
    assert_eq!(dir.grep(&["-P", r"(?<=foo)bar", "raw.txt"], None).1, "foobar\n");
    assert_eq!(dir.grep(&["-Po", r"\d+", "raw.txt"], None).1, "42\n");
    assert_eq!(dir.grep(&["-P", "-e", "a", "-e", "b", "raw.txt"], None).0, 2);
}

/// A pattern file written on Windows ends each line with a carriage return
/// before its line feed. Each line drops it, as an input line drops its own, so
/// the file finds what its copy with plain line feeds finds, under every
/// grammar and from the standard input too; -U, before -f or after it, keeps
/// every byte of a pattern line as it keeps every byte of an input line.
#[test]
fn a_pattern_file_s_carriage_returns_end_its_lines() {
    let dir = Dir::new("crlf-patterns");
    dir.write("text.txt", b"x abc y\nzzz\nnone\n");
    dir.write("crlf.txt", b"abc\r\nzzz\r\n");
    dir.write("lf.txt", b"abc\nzzz\n");
    dir.write("one.txt", b"abc\r\n");
    dir.write("tokens.txt", b"\"abc\"\r\n\"zzz\"\r\n");
    for grammar in ["-F", "-G", "-E"] {
        assert_eq!(dir.grep(&[grammar, "-f", "crlf.txt", "text.txt"], None), (0, "x abc y\nzzz\n".to_string()), "{grammar}");
        assert_eq!(dir.grep(&[grammar, "-f", "crlf.txt", "text.txt"], None), dir.grep(&[grammar, "-f", "lf.txt", "text.txt"], None), "{grammar}");
    }
    assert_eq!(dir.grep(&["-P", "-f", "one.txt", "text.txt"], None), (0, "x abc y\n".to_string()));
    assert_eq!(dir.grep(&["-t", "-f", "tokens.txt", "text.txt"], None), (0, "x abc y\nzzz\n".to_string()));
    assert_eq!(dir.grep(&["-F", "-f", "-", "text.txt"], Some(b"abc\r\n")), (0, "x abc y\n".to_string()));
    assert_eq!(dir.grep(&["-U", "-F", "-f", "crlf.txt", "text.txt"], None).0, 1);
    assert_eq!(dir.grep(&["-F", "-f", "crlf.txt", "-U", "text.txt"], None).0, 1);
    dir.write("cr.txt", b"x abc\r y\n");
    assert_eq!(dir.grep(&["-U", "-F", "-f", "one.txt", "cr.txt"], None), (0, "x abc\r y\n".to_string()));
}

/// A pattern file with a byte order mark, as Windows PowerShell 5.1 writes one
/// with `>`, finds what its copy in plain UTF-8 finds. One with no mark is read
/// as the bytes that it has.
#[test]
fn a_pattern_file_with_a_byte_order_mark_is_read_in_its_encoding() {
    let dir = Dir::new("marked-patterns");
    dir.write("text.txt", "x abc y\nzzz\nprix: 5 €\nnone\n".as_bytes());
    let marked = "\u{feff}abc\r\n5 €\r\n";
    dir.write("le.txt", &marked.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    dir.write("be.txt", &marked.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>());
    dir.write("utf8.txt", marked.as_bytes());
    for patterns in ["le.txt", "be.txt", "utf8.txt"] {
        for grammar in ["-F", "-G", "-E"] {
            let found = dir.grep(&[grammar, "-f", patterns, "text.txt"], None);
            assert_eq!(found, (0, "x abc y\nprix: 5 €\n".to_string()), "{grammar} {patterns}");
        }
    }
    dir.write("latin1.txt", b"caf\xE9\n");
    dir.write("latin1_text.txt", b"un caf\xE9 noir\nun th\xE9\n");
    assert_eq!(dir.grep(&["-a", "-c", "-f", "latin1.txt", "latin1_text.txt"], None), (0, "1\n".to_string()));
}

#[test]
fn a_later_flag_turns_case_folding_off() {
    let dir = Dir::new("fold");
    dir.write("cases.txt", b"Needle\nneedle\n");
    assert_eq!(dir.grep(&["-i", "--no-ignore-case", "needle", "cases.txt"], None).1, "needle\n");
}

#[test]
fn a_bad_color_is_an_error() {
    let dir = Dir::new("refused");
    dir.write("a.txt", b"needle\n");
    assert_eq!(dir.grep(&["--color=x", "needle", "a.txt"], None).0, 2);
}

/// Under -z a line ends at a NUL and a line feed is a byte like any other, so
/// records each closed by a NUL answer what the same records closed by line
/// feeds answer: a few of them, past the 4 MiB from which the lines a search
/// reads one by one are found across the cores, and past the 16 MiB from which
/// a plain word's lines are counted across them, named and read in as the
/// standard input. A printed record ends at a NUL where its line ends at a line
/// feed, and a count ends at a line feed either way.
#[test]
fn records_closed_by_a_nul_answer_what_the_same_lines_answer() {
    let dir = Dir::new("null-data");
    let printing: [&[&str]; 5] = [&["-n", "needle"], &["-o", "-b", "-E", "ne+dle"], &["-m3", "needle"], &["-x", "[0-9]* has none"], &["-v", "-n", "none"]];
    let counting: [&[&str]; 4] = [&["-c", "needle"], &["-c", "-v", "needle"], &["-c", "-t", r"\N"], &["-c", "-i", "NEEDLE"]];
    for (name, count) in [("few", 40), ("cores", 300_000), ("counted", 1_100_000)] {
        let records: Vec<String> = (0..count).map(|k| if k % 7 == 0 { format!("{k} has a needle") } else { format!("{k} has none") }).collect();
        let fed: String = records.iter().map(|record| format!("{record}\n")).collect();
        let closed: String = records.iter().map(|record| format!("{record}\0")).collect();
        let (lines, nulled) = (format!("{name}.txt"), format!("{name}.z"));
        dir.write(&lines, fed.as_bytes());
        dir.write(&nulled, closed.as_bytes());
        for (flags, prints) in printing.iter().map(|flags| (flags, true)).chain(counting.iter().map(|flags| (flags, false))) {
            let mut fed_args = flags.to_vec();
            fed_args.push(&lines);
            let (status, out) = dir.grep(&fed_args, None);
            let wanted = (status, if prints { out.replace('\n', "\0") } else { out });
            let mut nulled_args = vec!["-z"];
            nulled_args.extend_from_slice(flags);
            assert_eq!(dir.grep(&nulled_args, Some(closed.as_bytes())), wanted, "{name} {flags:?} read in");
            nulled_args.push(&nulled);
            assert_eq!(dir.grep(&nulled_args, None), wanted, "{name} {flags:?}");
        }
    }
}

/// A run under -z that a resident answers prints what the run alone prints: the
/// resident reads each file on the cores, since its sketches, its kept line
/// feeds and the device read lines that end at line feeds.
#[test]
fn a_resident_answers_a_run_under_z_as_the_run_alone_does() {
    let residents = Residents::new("null-data-resident");
    let text = big_text();
    residents.dir.write("big.txt", &text);
    let nulled: Vec<u8> = text.iter().map(|&byte| if byte == b'\n' { 0 } else { byte }).collect();
    residents.dir.write("big.z", &nulled);
    let started = residents.command(&["grep", "-c", "needle", "big.txt"]).output().expect("run trex");
    assert_eq!(started.status.code(), Some(0), "the run that leaves a resident behind");
    residents.wait_for_one();
    for args in [&["-z", "-c", "needle", "big.z"][..], &["-z", "-n", "needle", "big.z"], &["-z", "-o", "-i", "needle", "big.z"]] {
        let (status, out, answered) = residents.grep(args);
        assert_eq!((status, out), residents.dir.grep(args, None), "{args:?}");
        assert!(answered, "the resident answered {args:?}");
    }
}

#[test]
fn a_named_file_answers_to_include_and_exclude() {
    let dir = Dir::new("globs");
    dir.write("a.txt", b"needle\n");
    dir.write("b.md", b"needle\n");
    assert_eq!(dir.grep(&["-l", "--include=*.txt", "needle", "a.txt", "b.md"], None).1, "a.txt\n");
    assert_eq!(dir.grep(&["-l", "--exclude=*.txt", "needle", "a.txt", "b.md"], None).1, "b.md\n");
}

#[test]
fn colors_come_from_the_environment() {
    let dir = Dir::new("colors");
    dir.write("a.txt", b"a needle\n");
    let output = Command::new(env!("CARGO_BIN_EXE_trex"))
        .args(["grep", "--color=always", "-H", "needle", "a.txt"])
        .current_dir(&dir.0)
        .env("GREP_COLORS", "mt=01;32:fn=34:ne")
        .output()
        .expect("run trex");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "\x1b[34ma.txt\x1b[m\x1b[36m:\x1b[ma \x1b[01;32mneedle\x1b[m\n"
    );
}

#[test]
fn lines_survive_a_read_that_ends_inside_them() {
    let dir = Dir::new("long");
    let line = format!("{} needle\n", "x".repeat(40_000));
    let piped = line.repeat(5);
    assert_eq!(dir.grep(&["-c", "needle"], Some(piped.as_bytes())).1, "5\n");
    assert_eq!(dir.grep(&["-c", "^$"], Some(b"a\n\n\nb\n")).1, "2\n");
}

/// Runs of `trex` whose residents keep their files under a folder of the test's
/// own in place of the user's, so a test reaches only the resident it starts. The
/// folder's name contains a space, which the command line that starts a resident has
/// to carry whole.
struct Residents {
    dir: Dir,
    home: PathBuf,
}

impl Residents {
    fn new(name: &str) -> Self {
        let dir = Dir::new(name);
        let home = dir.0.join("local data");
        std::fs::create_dir_all(&home).expect("the residents' folder can be made");
        Self { dir, home }
    }

    /// `trex ARGS` in the test's folder, reaching the test's residents alone.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_trex"));
        command.args(args).current_dir(&self.dir.0).env_remove("GREP_COLORS").env_remove("TREX_RESIDENT");
        command.env(if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_RUNTIME_DIR" }, &self.home);
        if !cfg!(windows) {
            command.env("XDG_CONFIG_HOME", &self.home);
        }
        command.stdin(Stdio::null());
        command
    }

    /// `trex grep ARGS`, answering its exit status, its standard output, and
    /// whether a resident answered it.
    fn grep(&self, args: &[&str]) -> (i32, String, bool) {
        let mut command = self.command(&["grep"]);
        command.args(args).env("TREX_TRACE", "1");
        let done = command.output().expect("run trex");
        let answered = String::from_utf8_lossy(&done.stderr).contains("-> the resident");
        (done.status.code().expect("trex exits with a status"), String::from_utf8_lossy(&done.stdout).into_owned(), answered)
    }

    /// Wait as long as half a minute for `trex resident status` to find one running.
    fn wait_for_one(&self) {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let done = self.command(&["resident", "status"]).output().expect("run trex resident status");
            if done.stdout.starts_with(b"running") {
                return;
            }
            assert!(Instant::now() < until, "no resident started under {}", self.home.display());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// What the test's resident has written to its log, the routes it took among
    /// them where the run that started it traced its routes.
    fn log(&self) -> String {
        let done = self.command(&["resident", "status"]).output().expect("run trex resident status");
        let status = String::from_utf8_lossy(&done.stdout).into_owned();
        let path = status.lines().find_map(|line| line.strip_prefix("its messages go to ")).expect("the status names the resident's log");
        std::fs::read_to_string(path.trim()).expect("the resident's log reads")
    }

    /// The id of the test's running resident.
    fn pid(&self) -> u32 {
        let done = self.command(&["resident", "status"]).output().expect("run trex resident status");
        let status = String::from_utf8_lossy(&done.stdout).into_owned();
        let words = status.strip_prefix("running as process ").expect("the status names the resident's process");
        words.split_whitespace().next().expect("an id").parse().expect("the id is a number")
    }

    /// `trex grep ARGS` with nothing reading its standard output yet.
    fn grep_unread(&self, args: &[&str]) -> UnreadRun {
        let mut command = self.command(&["grep"]);
        command.args(args).env("TREX_TRACE", "1").stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut run = command.spawn().expect("run trex");
        let out = run.stdout.take().expect("its output is piped");
        let mut errors = run.stderr.take().expect("its error is piped");
        let said = std::thread::spawn(move || {
            let mut said = Vec::new();
            errors.read_to_end(&mut said).expect("its error reads");
            String::from_utf8_lossy(&said).into_owned()
        });
        UnreadRun { run, out, said }
    }
}

/// A run with nothing reading its standard output, as a pager that has stopped
/// reading leaves one.
struct UnreadRun {
    run: std::process::Child,
    out: std::process::ChildStdout,
    said: std::thread::JoinHandle<String>,
}

impl UnreadRun {
    /// Read the run's output to its end, giving its exit status, its output and what
    /// it said on its standard error. A run that does not end fails the test, whose
    /// resident then stops, which frees the run.
    fn read_to_its_end(mut self) -> (i32, Vec<u8>, String) {
        let (sent, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut text = Vec::new();
            self.out.read_to_end(&mut text).expect("its output reads");
            let status = self.run.wait().expect("wait for the run");
            sent.send((status, text, self.said.join().expect("the thread reading its error"))).expect("the test waits");
        });
        let (status, text, said) = ended.recv_timeout(Duration::from_secs(120)).expect("a run whose reader came back ends");
        (status.code().expect("trex exits with a status"), text, said)
    }
}

/// Stop every thread of process `pid`, or set them going again.
#[cfg(windows)]
#[allow(unsafe_code)]
fn set_paused(pid: u32, paused: bool) -> Result<(), String> {
    use core::ffi::c_void;
    const PROCESS_SUSPEND_RESUME: u32 = 0x0800;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSuspendProcess(process: *mut c_void) -> i32;
        fn NtResumeProcess(process: *mut c_void) -> i32;
    }
    // SAFETY: the call takes a process id and gives a handle of this process's own,
    // or none.
    let process = unsafe { OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid) };
    if process.is_null() {
        return Err(format!("opening process {pid}: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: `process` is this process's own handle, from the call above, opened for
    // this and closed once.
    let status = unsafe { if paused { NtSuspendProcess(process) } else { NtResumeProcess(process) } };
    // SAFETY: as above.
    let closed = unsafe { CloseHandle(process) };
    if status != 0 {
        return Err(format!("process {pid}: status {status:#x}"));
    }
    if closed == 0 {
        return Err(format!("closing process {pid}: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

/// Stop process `pid`, or set it going again.
#[cfg(unix)]
#[allow(unsafe_code)]
fn set_paused(pid: u32, paused: bool) -> Result<(), String> {
    let pid = libc::pid_t::try_from(pid).map_err(|why| why.to_string())?;
    // SAFETY: the call takes a process id and a signal, and touches no memory here.
    if unsafe { libc::kill(pid, if paused { libc::SIGSTOP } else { libc::SIGCONT }) } != 0 {
        return Err(format!("process {pid}: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

/// A process kept stopped for as long as this lives, whatever ends the test.
#[cfg(any(windows, unix))]
struct Paused(u32);

#[cfg(any(windows, unix))]
impl Paused {
    fn new(pid: u32) -> Paused {
        set_paused(pid, true).expect("the process stops");
        Paused(pid)
    }
}

#[cfg(any(windows, unix))]
impl Drop for Paused {
    fn drop(&mut self) {
        if let Err(why) = set_paused(self.0, false) {
            eprintln!("setting the paused process going again: {why}");
        }
    }
}

impl Drop for Residents {
    /// Stop the test's resident and wait for its folder to come free, so the
    /// test's folder can go.
    fn drop(&mut self) {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            match self.command(&["resident", "stop"]).output() {
                Ok(done) if done.stdout.starts_with(b"no resident") => match std::fs::remove_dir_all(&self.home) {
                    Ok(()) => return,
                    Err(e) if Instant::now() >= until => {
                        eprintln!("the residents' folder {} stayed: {e}", self.home.display());
                        return;
                    }
                    Err(_still_in_use) => {}
                },
                Ok(_asked_to_stop) => {}
                Err(e) => {
                    eprintln!("stopping the test's resident: {e}");
                    return;
                }
            }
            if Instant::now() >= until {
                eprintln!("the resident under {} did not stop", self.home.display());
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// More than a run reads before it leaves a resident behind: lines of filler with
/// a numbered needle on every 997th.
fn big_text() -> Vec<u8> {
    let mut text = Vec::with_capacity(17 << 20);
    let mut line = 0u32;
    while text.len() < 17 << 20 {
        if line.is_multiple_of(997) {
            text.extend_from_slice(format!("{line} a needle and a NEEDLE\n").as_bytes());
        } else {
            text.extend_from_slice(b"the quick brown fox jumps over the lazy dog\n");
        }
        line += 1;
    }
    text
}

/// A run over a large input leaves a resident and ends without waiting for it, and
/// the resident answers each job after it as a run alone does: a pattern after a
/// different one, and several runs at once, where a run that finds the line busy
/// searches for itself.
#[test]
fn a_resident_answers_what_a_run_alone_answers() {
    let residents = Residents::new("resident");
    residents.dir.write("big.txt", &big_text());
    let alone = |args: &[&str]| residents.dir.grep(args, None);
    let mut first = residents.command(&["grep", "-c", "needle", "big.txt"]);
    let (sent, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || sent.send(first.output()).expect("the test waits for the run"));
    let done = ended
        .recv_timeout(Duration::from_secs(120))
        .expect("the run that leaves a resident ends without waiting for it")
        .expect("run trex");
    let first_answer = (done.status.code().expect("trex exits with a status"), String::from_utf8_lossy(&done.stdout).into_owned());
    assert_eq!(first_answer, alone(&["-c", "needle", "big.txt"]));
    residents.wait_for_one();
    for args in [
        &["-c", "needle", "big.txt"][..],
        &["-n", "needle", "big.txt"],
        &["-o", "-n", "ne*dle", "big.txt"],
        &["-i", "-c", "NEEDLE", "big.txt"],
        &["-w", "-c", "a", "big.txt"],
        &["-v", "-c", "fox", "big.txt"],
        &["-E", "-o", "^[0-9]+ a", "big.txt"],
        &["-l", "needle", "big.txt"],
        &["-c", "no such words", "big.txt"],
    ] {
        let (status, out, answered) = residents.grep(args);
        assert_eq!((status, out), alone(args), "{args:?}");
        assert!(answered, "the resident answered {args:?}");
    }
    // A walk the resident answers prints what a run alone prints, for the large
    // file in it as for the small one.
    residents.dir.write("walk/big.txt", &big_text());
    residents.dir.write("walk/small.txt", b"a needle\nno match here\nneedle again\n");
    for args in [&["-c", "needle", "walk"][..], &["-n", "needle", "walk"], &["-o", "-n", "ne*dle", "walk"]] {
        let (status, out, answered) = residents.grep(args);
        assert_eq!((status, out), alone(args), "{args:?}");
        assert!(answered, "the resident answered {args:?}");
    }
    let expected = alone(&["-n", "needle", "big.txt"]);
    std::thread::scope(|scope| {
        let runs: Vec<_> = (0..4).map(|_run| scope.spawn(|| residents.grep(&["-n", "needle", "big.txt"]))).collect();
        for run in runs {
            let (status, out, _answered_or_alone) = run.join().expect("a run's thread");
            assert_eq!((status, out), expected);
        }
    });
}

/// `trex resident off` keeps every run from asking or starting a resident,
/// whatever its environment, and `trex resident status` says what keeps it;
/// `trex resident on` takes it back, and the next large run leaves a resident
/// again.
#[test]
fn the_switch_keeps_every_run_from_a_resident_until_it_is_turned_on() {
    let residents = Residents::new("switched off");
    residents.dir.write("big.txt", &big_text());
    let said = |args: &[&str]| {
        let done = residents.command(args).output().expect("run trex");
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        String::from_utf8_lossy(&done.stdout).replace("\r\n", "\n")
    };
    let off = said(&["resident", "off"]);
    assert!(off.starts_with("turned off for every run, by ") && off.contains("resident.off"), "{off}");
    let status = said(&["resident", "status"]);
    assert!(status.starts_with("not running\nturned off by "), "{status}");
    let (code, out, answered) = residents.grep(&["-c", "needle", "big.txt"]);
    assert_eq!((code, out), residents.dir.grep(&["-c", "needle", "big.txt"], None));
    assert!(!answered, "no resident answered");
    std::thread::sleep(Duration::from_secs(2));
    assert!(said(&["resident", "status"]).starts_with("not running"), "the run left no resident");
    let on = said(&["resident", "on"]);
    assert!(on.starts_with("turned on: "), "{on}");
    assert!(!said(&["resident", "status"]).contains("turned off by"), "the switch is gone");
    let (code, out, _left_one) = residents.grep(&["-c", "needle", "big.txt"]);
    assert_eq!((code, out), residents.dir.grep(&["-c", "needle", "big.txt"], None));
    residents.wait_for_one();
}

/// A resident runs no rounds of its own: after it has answered a search and a
/// scan and has been idle, its log names no round, and its folder has no table
/// of route times, no choices and no seen file.
#[test]
fn a_resident_runs_no_rounds_between_asks() {
    let residents = Residents::new("no rounds");
    residents.dir.write("big.txt", &sparse_text());
    let started = residents.command(&["grep", "-c", "Bulkington", "big.txt"]).env("TREX_TRACE", "1").output().expect("run trex");
    assert!(started.status.success(), "the grep that starts the resident ran");
    residents.wait_for_one();
    let (code, _out, answered) = residents.grep(&["-n", "Bulkington", "big.txt"]);
    assert!(code == 0 && answered, "the resident answered the search:\n{}", residents.log());
    let scan = residents.command(&["scan", "(?orbit:case \"BULKINGTON\") \\W", "big.txt"]).output().expect("run trex scan");
    assert!(scan.status.success(), "the scan ran: {}", String::from_utf8_lossy(&scan.stderr));
    std::thread::sleep(Duration::from_secs(5));
    let log = residents.log();
    for mark in [" alone: [(", "a round of the scan of", "a round of a walk", "a mode round"] {
        assert!(!log.contains(mark), "the resident ran a round ({mark:?}):\n{log}");
    }
    let status = said_status(&residents);
    let log_path = status.lines().find_map(|line| line.strip_prefix("its messages go to ")).expect("the status names the resident's log");
    let folder = Path::new(log_path.trim()).parent().expect("the log is in the resident's folder").to_path_buf();
    for name in ["routes.tsv", "modes.tsv", "choices", "seen"] {
        assert!(!folder.join(name).exists(), "{name} in the resident's folder {}", folder.display());
    }
}

/// What `trex resident status` says for the test's residents.
fn said_status(residents: &Residents) -> String {
    let done = residents.command(&["resident", "status"]).output().expect("run trex resident status");
    String::from_utf8_lossy(&done.stdout).replace("\r\n", "\n")
}

/// The one search asks a live resident where trex grep's run would, and the
/// resident's answer is the run alone's: the bare form, a count and line numbers;
/// a run with one of the one search's own switches, the first and the last lines,
/// a window of lines or the spans report, searches for itself and prints the same.
#[test]
fn the_one_search_asks_a_resident_and_answers_what_a_run_alone_answers() {
    let residents = Residents::new("one search");
    residents.dir.write("big.txt", &big_text());
    let started = residents.command(&["grep", "-c", "needle", "big.txt"]).output().expect("run trex");
    assert!(started.status.success(), "the run that leaves a resident: {}", String::from_utf8_lossy(&started.stderr));
    residents.wait_for_one();
    let run = |args: &[&str], ask: bool| {
        let mut command = residents.command(args);
        command.env("TREX_TRACE", "1");
        if !ask {
            command.env("TREX_RESIDENT", "off");
        }
        let done = command.output().expect("run trex");
        let answered = String::from_utf8_lossy(&done.stderr).contains("-> the resident");
        (done.status.code().expect("trex exits with a status"), String::from_utf8_lossy(&done.stdout).into_owned(), answered)
    };
    for (args, asks) in [
        (&["needle", "big.txt"][..], true),
        (&["-c", "needle", "big.txt"], true),
        (&["-n", "needle", "big.txt"], true),
        (&["--first", "3", "needle", "big.txt"], false),
        (&["--last", "2", "needle", "big.txt"], false),
        (&["--lines", "2..40", "needle", "big.txt"], false),
        (&["--spans", "needle", "big.txt"], false),
    ] {
        let (status, out, answered) = run(args, true);
        let (alone_status, alone_out, _alone_never_asks) = run(args, false);
        assert_eq!((status, out), (alone_status, alone_out), "{args:?}");
        assert_eq!(answered, asks, "whether the resident answered {args:?}");
    }
}

/// The one search asks the resident for the reading a tie over its input
/// settled before: the first run reads the tie and has the resident keep its
/// reading, and the second takes the reading and says so under --explain,
/// both printing the same lines; with TREX_RESIDENT=off no resident is asked
/// and the tie is read again.
#[test]
fn the_resident_keeps_a_tie_s_reading_and_a_repeat_takes_it() {
    let residents = Residents::new("held tie");
    residents.dir.write("big.txt", &big_text());
    residents.dir.write("tie.txt", b"xa by\nx a  b y\n");
    let started = residents.command(&["grep", "-c", "needle", "big.txt"]).output().expect("run trex");
    assert!(started.status.success(), "the run that leaves a resident: {}", String::from_utf8_lossy(&started.stderr));
    residents.wait_for_one();
    let explain_under = |switches: &[&str], alone: bool| {
        let mut command = residents.command(&[switches, &["--explain", "a b", "tie.txt"]].concat());
        if alone {
            command.env("TREX_RESIDENT", "off");
        }
        let done = command.output().expect("run trex");
        (done.status.code().expect("trex exits with a status"), String::from_utf8_lossy(&done.stdout).into_owned(), String::from_utf8_lossy(&done.stderr).into_owned())
    };
    let explain = |alone: bool| explain_under(&[], alone);
    let held = "tie.txt, and a TREX pattern is the default, as a search before this one found; ";
    let first = explain(false);
    let second = explain(false);
    assert!(!first.2.contains(held), "the first run reads the tie: {}", first.2);
    assert!(second.2.contains(held), "the second run takes the reading the resident kept: {}", second.2);
    assert_eq!((first.0, &first.1), (second.0, &second.1), "the kept reading prints the lines that reading the tie printed");
    let alone = explain(true);
    assert!(!alone.2.contains(held), "with TREX_RESIDENT=off no resident is asked: {}", alone.2);
    assert_eq!((alone.0, &alone.1), (first.0, &first.1));
    // Under -w only the trex pattern finds a line, so the reading kept without
    // it does not serve.
    let whole_words = explain_under(&["-w"], false);
    assert!(whole_words.2.contains("this kind finds a match in tie.txt where the other finds none; "), "{}", whole_words.2);
    assert_eq!(whole_words.1.replace('\r', ""), "x a  b y\n");
}

/// Lines of filler with a rare word on every 3001st, in upper case on every fifth
/// such line, starting four bytes before a 2 KB slot's edge on one in three, right
/// at an edge on the next, and wherever its line puts it on the third.
fn sparse_text() -> Vec<u8> {
    const SLOT: usize = 2048;
    let mut text = Vec::with_capacity(17 << 20);
    let mut line = 0u32;
    while text.len() < 17 << 20 {
        if line.is_multiple_of(3001) {
            let nth = line / 3001;
            let word: &[u8] = if nth.is_multiple_of(5) { b"BULKINGTON" } else { b"Bulkington" };
            let head = format!("{line} ");
            let start = text.len() + head.len();
            let pad = match nth % 3 {
                0 => (SLOT - 4 + SLOT - start % SLOT) % SLOT,
                1 => (SLOT - start % SLOT) % SLOT,
                _ => line as usize % 61,
            };
            text.extend_from_slice(head.as_bytes());
            text.extend(std::iter::repeat_n(b'x', pad));
            text.extend_from_slice(word);
            text.extend_from_slice(b" walked the deck\n");
        } else {
            text.extend_from_slice(b"the quick brown fox jumps over the lazy dog\n");
        }
        line += 1;
    }
    text
}

/// The route a resident's log names for a file searched by its sketch's slots.
const SKETCHED: &str = "-> the sketch's slots ahead of the cores";

/// A large file the resident has sketched is searched, in the fixed order of
/// routes, by the slots its sketch leaves in and prints what a run alone prints, a
/// match across a slot's edge and one in another case among them; a search the
/// sketch cannot place prints what a run alone prints too.
#[test]
fn a_sketched_file_answers_what_a_run_alone_answers() {
    let residents = Residents::new("sketched");
    residents.dir.write("big.txt", &sparse_text());
    let alone = |args: &[&str]| residents.dir.grep(args, None);
    let started = residents.command(&["grep", "-c", "Bulkington", "big.txt"]).env("TREX_TRACE", "1").output().expect("run trex");
    assert_eq!((started.status.code().expect("trex exits with a status"), String::from_utf8_lossy(&started.stdout).into_owned()), alone(&["-c", "Bulkington", "big.txt"]));
    residents.wait_for_one();
    let until = Instant::now() + Duration::from_secs(60);
    while !residents.log().contains(SKETCHED) {
        let (status, out, answered) = residents.grep(&["-c", "Bulkington", "big.txt"]);
        assert_eq!((status, out), alone(&["-c", "Bulkington", "big.txt"]));
        assert!(answered, "the resident answered");
        assert!(Instant::now() < until, "no search went by the sketch:\n{}", residents.log());
        std::thread::sleep(Duration::from_millis(100));
    }
    for (args, sketched) in [
        (&["-c", "Bulkington", "big.txt"][..], true),
        (&["-n", "Bulkington", "big.txt"], true),
        (&["-b", "-o", "Bulkington", "big.txt"], true),
        (&["-n", "-w", "Bulkington", "big.txt"], true),
        (&["-E", "-n", "Bulk[a-z]+ton walked", "big.txt"], true),
        (&["-i", "-n", "bulkington", "big.txt"], true),
        (&["-n", "-e", "Bulkington", "-e", "BULKINGTON", "big.txt"], true),
        (&["-n", "-E", "Bulkington|xx", "big.txt"], false),
        (&["-v", "-c", "fox", "big.txt"], false),
        (&["-c", "no such words", "big.txt"], false),
    ] {
        let before = residents.log().matches(SKETCHED).count();
        let (status, out, answered) = residents.grep(args);
        assert_eq!((status, out), alone(args), "{args:?}");
        assert!(answered, "the resident answered {args:?}");
        if sketched {
            assert!(residents.log().matches(SKETCHED).count() > before, "{args:?} went by the sketch:\n{}", residents.log());
        }
    }
    // Words that are nowhere in the file leave no slot in, and the search,
    // whatever it prints, answers from the sketch alone as a run alone answers.
    for args in [
        &["-c", "xyzzy", "big.txt"][..],
        &["-l", "xyzzy", "big.txt"],
        &["-L", "xyzzy", "big.txt"],
        &["-q", "xyzzy", "big.txt"],
        &["-c", "-i", "-e", "XYZZY", "-e", "plugh", "big.txt"],
    ] {
        let before = residents.log().matches(ABSENT).count();
        let (status, out, answered) = residents.grep(args);
        assert_eq!((status, out), alone(args), "{args:?}");
        assert!(answered, "the resident answered {args:?}");
        assert!(residents.log().matches(ABSENT).count() > before, "{args:?} went by the sketch's proof");
    }
    // A search that does not stream reads only the lines through the slots the
    // sketch leaves, its context and its first or first few lines among them.
    for args in [
        &["-l", "Bulkington", "big.txt"][..],
        &["-q", "Bulkington", "big.txt"],
        &["-m", "2", "-n", "Bulkington", "big.txt"],
        &["-C", "1", "-n", "Bulkington", "big.txt"],
        &["-A", "2", "-b", "Bulkington", "big.txt"],
        &["-i", "-c", "-m", "3", "-e", "bulkington", "-e", "plugh", "big.txt"],
    ] {
        let before = residents.log().matches(WHOLE).count();
        let (status, out, answered) = residents.grep(args);
        assert_eq!((status, out), alone(args), "{args:?}");
        assert!(answered, "the resident answered {args:?}");
        assert!(residents.log().matches(WHOLE).count() > before, "{args:?} read the sketch's slots whole");
    }
}

/// The route a resident's log names for a token search read by a token reading.
const TOKEN_WHOLE: &str = "-> the token reading's chunks read whole";
/// The route a resident's log names for a token search a token reading answers.
const TOKEN_ABSENT: &str = "-> the token reading shows no line holds a match";

/// A large file a token search reads gets a token reading once the resident has
/// sketched it, and a token search of it then reads only the lines through the
/// chunks the reading keeps, printing what a run alone prints: a literal, one
/// under -i, one among others, with numbers, offsets and context. A kind of token
/// that is nowhere in the file is answered from the reading alone.
#[test]
fn a_token_search_of_a_kept_file_reads_only_chunks_that_can_match() {
    let residents = Residents::new("token-reading");
    residents.dir.write("big.txt", &sparse_text());
    let alone = |args: &[&str]| residents.dir.grep(args, None);
    let first = ["-t", "-c", "\"Bulkington\"", "big.txt"];
    let started = residents.command(&["grep", "-t", "-c", "\"Bulkington\"", "big.txt"]).env("TREX_TRACE", "1").output().expect("run trex");
    assert_eq!((started.status.code().expect("trex exits with a status"), String::from_utf8_lossy(&started.stdout).into_owned()), alone(&first));
    residents.wait_for_one();
    let until = Instant::now() + Duration::from_secs(60);
    while !residents.log().contains(TOKEN_WHOLE) {
        let (status, out, answered) = residents.grep(&first);
        assert_eq!((status, out), alone(&first));
        assert!(answered, "the resident answered");
        assert!(Instant::now() < until, "no token search went by the token reading:\n{}", residents.log());
        std::thread::sleep(Duration::from_millis(100));
    }
    for args in [
        &["-t", "-n", "\"Bulkington\"", "big.txt"][..],
        &["-t", "-o", "-b", "\"Bulkington\"", "big.txt"],
        &["-ti", "-c", "\"BULKINGTON\"", "big.txt"],
        &["-t", "-l", "\"Bulkington\"", "big.txt"],
        &["-t", "-C", "1", "-n", "\"Bulkington\"", "big.txt"],
        &["-t", "-n", "-e", "\"Bulkington\"", "-e", "\"plugh\"", "big.txt"],
    ] {
        let before = residents.log().matches(TOKEN_WHOLE).count();
        let (status, out, answered) = residents.grep(args);
        assert_eq!((status, out), alone(args), "{args:?}");
        assert!(answered, "the resident answered {args:?}");
        assert!(residents.log().matches(TOKEN_WHOLE).count() > before, "{args:?} went by the token reading:\n{}", residents.log());
    }
    for args in [&["-t", "-c", r"\{uuid}", "big.txt"][..], &["-t", "-l", r"\{uuid}", "big.txt"], &["-t", "-q", r"\{jwt}", "big.txt"]] {
        let before = residents.log().matches(TOKEN_ABSENT).count();
        let (status, out, answered) = residents.grep(args);
        assert_eq!((status, out), alone(args), "{args:?}");
        assert!(answered, "the resident answered {args:?}");
        assert!(residents.log().matches(TOKEN_ABSENT).count() > before, "{args:?} went by the token reading's proof:\n{}", residents.log());
    }
}

/// The words a resident's log says where a kept file's readings answered a scan:
/// the regions around the chunks they keep, or no match at all, or, for a scan that
/// asks only whether a file matches, the windows around those chunks.
const BY_THE_READINGS: [&str; 3] = ["chunks that may match", "hold nothing every match needs", "-> the scan's token reading's windows"];

/// How many lines of `log` say a kept file's readings answered a scan.
fn by_the_readings(log: &str) -> usize {
    log.lines().filter(|line| BY_THE_READINGS.iter().any(|words| line.contains(words))).count()
}

/// A large file a scan reads through a resident gets a scan's token reading once
/// the resident has sketched it, and a scan of it by a case-folded word, which
/// has no literal on which the literal windows could anchor, then reads only
/// around the chunks the reading keeps, printing what a scan alone prints:
/// matches, a word that is in no line, and the names of files that match. A count
/// of a word in no line has its answer from the reading with no record read; a
/// count of a word in the file, the records no match touches and the lines around
/// each match print what a scan alone prints. A scan by a literal and a count of
/// it also print what a scan alone prints.
#[test]
fn a_scan_of_a_kept_file_reads_only_around_the_chunks_its_readings_keep() {
    let residents = Residents::new("scan-reading");
    residents.dir.write("big.txt", &sparse_text());
    let started = residents.command(&["grep", "-c", "Bulkington", "big.txt"]).env("TREX_TRACE", "1").output().expect("run trex");
    assert!(started.status.success(), "the grep that starts the resident ran");
    residents.wait_for_one();
    let scan = |args: &[&str], alone: bool| {
        let mut command = residents.command(&[&["scan"][..], args].concat());
        if alone {
            command.env("TREX_RESIDENT", "off");
        }
        let done = command.output().expect("run trex scan");
        (done.status.code().expect("trex exits with a status"), String::from_utf8_lossy(&done.stdout).into_owned())
    };
    let first = ["(?orbit:case \"BULKINGTON\")", "big.txt"];
    let until = Instant::now() + Duration::from_secs(60);
    while by_the_readings(&residents.log()) == 0 {
        assert_eq!(scan(&first, false), scan(&first, true));
        assert!(Instant::now() < until, "no scan went by the readings:\n{}", residents.log());
        std::thread::sleep(Duration::from_millis(100));
    }
    for args in [&["(?orbit:case \"XYZZY\")", "big.txt"][..], &["-l", "(?orbit:case \"bulkington\")", "big.txt"]] {
        let before = by_the_readings(&residents.log());
        assert_eq!(scan(args, false), scan(args, true), "{args:?}");
        assert!(by_the_readings(&residents.log()) > before, "{args:?} went by the readings:\n{}", residents.log());
    }
    // A count reads the records of an input containing a match, so the reading
    // answers whether the file contains one: a count of a word in no line goes
    // by the reading, with no record read.
    let none: &[&str] = &["--count", "(?orbit:case \"XYZZY\")", "big.txt"];
    let before = by_the_readings(&residents.log());
    assert_eq!(scan(none, false), scan(none, true), "{none:?}");
    assert!(by_the_readings(&residents.log()) > before, "{none:?} went by the readings:\n{}", residents.log());
    // Where the file contains a match, or every record is read, the records
    // come in the scan's own pass: a count of a word in the file, the records no
    // match touches, and the lines around each match.
    let reading_records: [&[&str]; 3] = [
        &["--count", "(?orbit:case \"bulkington\")", "big.txt"],
        &["-v", "--count", "(?orbit:case \"bulkington\")", "big.txt"],
        &["-C", "1", "(?orbit:case \"bulkington\")", "big.txt"],
    ];
    for args in reading_records {
        assert_eq!(scan(args, false), scan(args, true), "{args:?}");
    }
    for args in [&["\"Bulkington\"", "big.txt"][..], &["\"Bulkington\"", "big.txt", "--count"]] {
        assert_eq!(scan(args, false), scan(args, true), "{args:?}");
    }
}

/// A scan of a large file through a resident that a grep started prints what a
/// scan alone prints, with the same status, and the resident answers it: matches,
/// a count, a kind, and a pattern with no match.
#[test]
fn a_scan_through_a_resident_prints_what_a_scan_alone_prints() {
    let residents = Residents::new("scan-resident");
    residents.dir.write("big.txt", &sparse_text());
    let started = residents.command(&["grep", "-c", "Bulkington", "big.txt"]).output().expect("run trex");
    assert!(started.status.success(), "the grep that starts the resident ran");
    residents.wait_for_one();
    let scan = |args: &[&str], alone: bool| {
        let mut command = residents.command(&[&["scan"][..], args].concat());
        if alone {
            command.env("TREX_RESIDENT", "off");
        } else {
            command.env("TREX_TRACE", "1");
        }
        let done = command.output().expect("run trex scan");
        let answered = String::from_utf8_lossy(&done.stderr).contains("-> the resident");
        (done.status.code().expect("trex exits with a status"), String::from_utf8_lossy(&done.stdout).into_owned(), answered)
    };
    for args in [&["\"Bulkington\"", "big.txt"][..], &["\"Bulkington\"", "big.txt", "--count"], &[r"\N", "big.txt", "--count"], &["\"xyzzy\"", "big.txt"]] {
        let (status, out, answered) = scan(args, false);
        let (alone_status, alone_out, _alone) = scan(args, true);
        assert_eq!((status, out), (alone_status, alone_out), "{args:?}");
        assert!(answered, "the resident answered {args:?}");
    }
}

/// Every route `--route` names answers what a run alone answers, through a
/// resident that keeps a sketch of the file, its word reading and its token
/// reading, and in a run alone, the route taken where it is open and the cores
/// where it is not; where the sketch opens a route, the search goes by it, as do
/// the split's walk and column for a search of whole words, the routes placing a
/// token search's literal texts by the sketch for a token search, and the routes
/// reading the word reading for a search under `-w`; the word reading shows that
/// a word of two letters is not in the file, and the token reading shows the same
/// about a token, which the sketch cannot place; and a name that is not a route
/// is an error.
#[test]
fn every_route_answers_what_a_run_alone_answers() {
    const ROUTES: [&str; 13] = [
        "unread",
        "sketch-whole",
        "sketch-ahead",
        "sketch-texts-whole",
        "sketch-texts-ahead",
        "sketch-words-whole",
        "sketch-words-ahead",
        "device-first",
        "device-ahead",
        "streamed",
        "whole",
        "walk",
        "column",
    ];
    let residents = Residents::new("routes");
    residents.dir.write("big.txt", &sparse_text());
    let alone = |args: &[&str]| residents.dir.grep(args, None);
    let routed = |route: &'static str, args: &[&'static str]| -> Vec<&'static str> { ["--route", route].into_iter().chain(args.iter().copied()).collect() };
    let started = residents.command(&["grep", "-c", "Bulkington", "big.txt"]).env("TREX_TRACE", "1").output().expect("run trex");
    assert_eq!((started.status.code().expect("trex exits with a status"), String::from_utf8_lossy(&started.stdout).into_owned()), alone(&["-c", "Bulkington", "big.txt"]));
    residents.wait_for_one();
    let until = Instant::now() + Duration::from_secs(60);
    while !residents.log().contains(SKETCHED) {
        let (status, out, answered) = residents.grep(&["-c", "Bulkington", "big.txt"]);
        assert_eq!((status, out), alone(&["-c", "Bulkington", "big.txt"]));
        assert!(answered, "the resident answered");
        assert!(Instant::now() < until, "no search went by the sketch:\n{}", residents.log());
        std::thread::sleep(Duration::from_millis(100));
    }
    // A search under -w has the resident make the file's word reading while no
    // ask is answered.
    while !residents.log().contains("made the word reading of") {
        let (status, out, answered) = residents.grep(&["-w", "-c", "Bulkington", "big.txt"]);
        assert_eq!((status, out), alone(&["-w", "-c", "Bulkington", "big.txt"]));
        assert!(answered, "the resident answered");
        assert!(Instant::now() < until, "no word reading was made:\n{}", residents.log());
        std::thread::sleep(Duration::from_millis(100));
    }
    // And a token search has it make the file's token reading.
    while !residents.log().contains("made the token reading of") {
        let (status, out, answered) = residents.grep(&["-t", "-c", "\"Bulkington\"", "big.txt"]);
        assert_eq!((status, out), alone(&["-t", "-c", "\"Bulkington\"", "big.txt"]));
        assert!(answered, "the resident answered");
        assert!(Instant::now() < until, "no token reading was made:\n{}", residents.log());
        std::thread::sleep(Duration::from_millis(100));
    }
    let queries: [&[&'static str]; 25] = [
        &["-t", "-c", "\"Bulkington\"", "big.txt"],
        &["-t", "-n", "\"Bulkington\"", "big.txt"],
        &["-t", "-i", "-c", "\"bulkington\"", "big.txt"],
        &["-t", "-l", "\"Bulkington\"", "big.txt"],
        &["-t", "-c", "\"xyzzy\"", "big.txt"],
        &["-t", "-c", "\"zq\"", "big.txt"],
        &["-c", "Bulkington", "big.txt"],
        &["-n", "-i", "bulkington", "big.txt"],
        &["-b", "-o", "Bulkington", "big.txt"],
        &["-v", "-c", "fox", "big.txt"],
        &["-l", "Bulkington", "big.txt"],
        &["-m", "2", "-n", "Bulkington", "big.txt"],
        &["-C", "1", "-n", "Bulkington", "big.txt"],
        &["-c", "xyzzy", "big.txt"],
        &["-L", "xyzzy", "big.txt"],
        &["-w", "-c", "-i", "bulkington", "big.txt"],
        &["-w", "-n", "-i", "bulkington", "big.txt"],
        &["-w", "-b", "-o", "-i", "BULKINGTON", "big.txt"],
        &["-w", "-c", "-e", "walked", "-e", "deck", "big.txt"],
        &["-c", "-P", r"\bwalked\s+the\s+deck\b", "big.txt"],
        &["-w", "-C", "1", "-n", "-i", "bulkington", "big.txt"],
        &["-w", "-m", "2", "-n", "-i", "bulkington", "big.txt"],
        &["-w", "-v", "-c", "-i", "fox", "big.txt"],
        &["-w", "-L", "-i", "xyzzy", "big.txt"],
        &["-w", "-c", "zq", "big.txt"],
    ];
    for args in queries {
        let expected = alone(args);
        for route in ROUTES {
            let routed = routed(route, args);
            let (status, out, answered) = residents.grep(&routed);
            assert_eq!((status, out), expected, "{routed:?} through the resident");
            assert!(answered, "the resident answered {routed:?}");
            assert_eq!(alone(&routed), expected, "{routed:?} alone");
        }
    }
    for (route, args, took) in [
        ("sketch-ahead", &["-c", "Bulkington", "big.txt"][..], "took SketchAhead"),
        ("streamed", &["-c", "Bulkington", "big.txt"], "took Streamed"),
        ("whole", &["-c", "Bulkington", "big.txt"], "took Whole"),
        ("sketch-whole", &["-l", "Bulkington", "big.txt"], "took SketchWhole"),
        ("sketch-texts-ahead", &["-t", "-c", "\"Bulkington\"", "big.txt"], "took SketchTextsAhead"),
        ("sketch-texts-whole", &["-t", "-l", "\"Bulkington\"", "big.txt"], "took SketchTextsWhole"),
        ("sketch-words-ahead", &["-w", "-c", "Bulkington", "big.txt"], "took SketchWordsAhead"),
        ("sketch-words-whole", &["-w", "-l", "Bulkington", "big.txt"], "took SketchWordsWhole"),
        ("unread", &["-c", "xyzzy", "big.txt"], "took Unread"),
        ("unread", &["-w", "-c", "zq", "big.txt"], "took Unread"),
        ("unread", &["-t", "-c", "\"zq\"", "big.txt"], "took Unread"),
        ("walk", &["-w", "-c", "-i", "bulkington", "big.txt"], "took Walk"),
        ("walk", &["-c", "-P", r"\bwalked\s+the\s+deck\b", "big.txt"], "took Walk"),
        ("walk", &["-w", "-l", "-i", "bulkington", "big.txt"], "took Walk"),
        ("column", &["-w", "-c", "-i", "bulkington", "big.txt"], "took Column"),
        ("column", &["-w", "-c", "-e", "walked", "-e", "deck", "big.txt"], "took Column"),
        ("column", &["-w", "-l", "-i", "bulkington", "big.txt"], "took Column"),
    ] {
        let before = residents.log().matches(took).count();
        let routed = routed(route, args);
        let (_status, _out, answered) = residents.grep(&routed);
        assert!(answered, "the resident answered {routed:?}");
        assert!(residents.log().matches(took).count() > before, "{routed:?} {took}:\n{}", residents.log());
    }
    let (status, _out, _answered) = residents.grep(&["--route", "sideways", "-c", "fox", "big.txt"]);
    assert_eq!(status, 2, "a name that is not a route is an error");
}

/// A traced token search prints no route for the scan it makes of each line or
/// of a quoted string inside one, under -c, which only checks whether each line
/// contains a match, and under -o, which prints every match: its trace names the
/// search's own routes alone, a few lines whatever the file's length, where
/// each line's two scans would print six.
#[test]
fn a_traced_token_search_prints_no_route_for_each_line_it_scans() {
    let dir = Dir::new("traced-token-search");
    let text: String = (0..3_000).map(|i| format!("line {i} has the word needle and a \"quoted needle\" too\n")).collect();
    dir.write("lines.txt", text.as_bytes());
    for (flag, printed) in [("-c", "3000\n".to_string()), ("-o", "needle\n".repeat(6_000))] {
        let done = Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(["grep", "-t", flag, "\"needle\"", "lines.txt"])
            .current_dir(&dir.0)
            .env_remove("GREP_COLORS")
            .env("TREX_RESIDENT", "off")
            .env("TREX_TRACE", "1")
            .stdin(Stdio::null())
            .output()
            .expect("run trex");
        assert!(done.status.code() == Some(0) && done.stdout == printed.as_bytes(), "{flag}: status {:?} with {} bytes out", done.status.code(), done.stdout.len());
        let said = String::from_utf8_lossy(&done.stderr);
        let routes: Vec<&str> = said.lines().filter(|line| line.starts_with("trex route:")).collect();
        assert!(routes.len() <= 8, "{flag}: {} route lines for 3,000 lines, the first:\n{}", routes.len(), routes.iter().take(12).copied().collect::<Vec<_>>().join("\n"));
        assert!(routes.iter().all(|line| line.starts_with("trex route: grep over")), "{flag}: the search's own routes alone:\n{}", routes.join("\n"));
    }
}

/// A file whose lines end in a carriage return and a line feed is searched by
/// every route as the same lines ending in a line feed alone are: `$`, `-x` and
/// `-w` under -E, -G, -F and -P, and a token pattern's `$`, match before the
/// carriage return, as GNU grep reads a text file on Windows. A printed line
/// keeps its carriage return, a match printed alone contains none, and -U reads
/// every byte, so there `$` does not match before a carriage return.
#[test]
fn a_crlf_file_is_searched_by_every_route_as_its_lines_without_carriage_returns() {
    const ROUTES: [&str; 13] = [
        "unread",
        "sketch-whole",
        "sketch-ahead",
        "sketch-texts-whole",
        "sketch-texts-ahead",
        "sketch-words-whole",
        "sketch-words-ahead",
        "device-first",
        "device-ahead",
        "streamed",
        "whole",
        "walk",
        "column",
    ];
    let residents = Residents::new("crlf");
    let lf = sparse_text();
    let mut crlf = Vec::with_capacity(lf.len() + lf.len() / 32);
    for &byte in &lf {
        if byte == b'\n' {
            crlf.push(b'\r');
        }
        crlf.push(byte);
    }
    residents.dir.write("lf.txt", &lf);
    residents.dir.write("crlf.txt", &crlf);
    let alone = |args: &[&str]| residents.dir.grep(args, None);
    let started = residents.command(&["grep", "-c", "Bulkington", "crlf.txt"]).env("TREX_TRACE", "1").output().expect("run trex");
    assert_eq!(started.status.code(), Some(0), "{}", String::from_utf8_lossy(&started.stderr));
    residents.wait_for_one();
    let until = Instant::now() + Duration::from_secs(60);
    while !residents.log().contains(SKETCHED) {
        let (_status, _out, answered) = residents.grep(&["-c", "Bulkington", "crlf.txt"]);
        assert!(answered, "the resident answered");
        assert!(Instant::now() < until, "no search went by the sketch:\n{}", residents.log());
        std::thread::sleep(Duration::from_millis(100));
    }
    let queries: [&[&str]; 10] = [
        &["-c", "-E", "deck$"],
        &["-c", "-G", "dog$"],
        &["-c", "-P", "deck$"],
        &["-c", "-x", "the quick brown fox jumps over the lazy dog"],
        &["-c", "-F", "-x", "the quick brown fox jumps over the lazy dog"],
        &["-c", "-w", "-i", "bulkington"],
        &["-c", "-v", "-E", "dog$"],
        &["-o", "-E", "walked the deck$"],
        &["-c", "-E", "^[0-9]+ x*BULKINGTON walked the deck$"],
        &["-t", "-c", "\"deck\" $"],
    ];
    for query in queries {
        let on = |file: &'static str| -> Vec<&str> { query.iter().copied().chain([file]).collect() };
        let expected = alone(&on("lf.txt"));
        assert_ne!(expected.0, 2, "{query:?} over the line feeds");
        assert_eq!(alone(&on("crlf.txt")), expected, "{query:?} alone");
        for route in ROUTES {
            let routed: Vec<&str> = ["--route", route].into_iter().chain(on("crlf.txt")).collect();
            let (status, out, answered) = residents.grep(&routed);
            assert_eq!((status, out), expected, "{routed:?} through the resident");
            assert!(answered, "the resident answered {routed:?}");
            assert_eq!(alone(&routed), expected, "{routed:?} alone");
        }
    }
    let (lf_status, lf_out) = alone(&["-n", "-E", "deck$", "lf.txt"]);
    assert_eq!(alone(&["-n", "-E", "deck$", "crlf.txt"]), (lf_status, lf_out.replace('\n', "\r\n")), "a printed line keeps its carriage return");
    assert_eq!(alone(&["-U", "-c", "-E", "deck$", "crlf.txt"]), (1, "0\n".to_string()), "-U reads every byte");
    assert_eq!(alone(&["-U", "-c", "-P", "deck\\r$", "crlf.txt"]), alone(&["-c", "-E", "deck$", "lf.txt"]), "-U finds the carriage return");
}

/// A run gets its whole answer however long its reader stops reading, as a pager
/// does: an answer that fits the line's ring waits there with the run still holding
/// the line, and one that does not has the resident wait for room. Each is through the
/// resident, as a run alone prints it, and the next run finds the line free.
#[test]
fn a_reader_that_stops_reading_still_gets_the_whole_answer() {
    let residents = Residents::new("slow reader");
    residents.dir.write("big.txt", &big_text());
    residents.dir.write("fits.txt", &b"wanted line of the kind a search prints\n".repeat(75_000));
    let started = residents.command(&["grep", "-c", "needle", "big.txt"]).output().expect("run trex");
    assert!(started.status.success(), "the grep that starts the resident ran");
    residents.wait_for_one();
    for args in [&["-n", "wanted", "fits.txt"][..], &["-n", "fox", "big.txt"]] {
        let (status, alone) = residents.dir.grep(args, None);
        let unread = residents.grep_unread(args);
        std::thread::sleep(Duration::from_secs(3));
        let (status_read_late, out, said) = unread.read_to_its_end();
        assert_eq!(status_read_late, status, "{args:?}: {said}");
        assert!(out == alone.as_bytes(), "{args:?}: {} bytes where a run alone prints {}", out.len(), alone.len());
        assert!(said.contains("-> the resident"), "the resident answered {args:?}: {said}");
    }
    let args = ["-c", "needle", "big.txt"];
    let (status, out, answered) = residents.grep(&args);
    assert_eq!((status, out), residents.dir.grep(&args, None));
    assert!(answered, "the line is free again");
}

/// A resident that stops for longer than its beat allows is still running: the run
/// waiting on it waits the pause out and is answered, and each run after it prints
/// its own answer, the one thing a run that took the resident for gone would leave
/// wrong, each later run reading the answer to the run before.
#[cfg(any(windows, unix))]
#[test]
fn every_run_after_a_paused_resident_prints_its_own_answer() {
    let residents = Residents::new("paused");
    residents.dir.write("big.txt", &big_text());
    let started = residents.command(&["grep", "-c", "needle", "big.txt"]).output().expect("run trex");
    assert!(started.status.success(), "the grep that starts the resident ran");
    residents.wait_for_one();
    let during: &[&str] = &["-c", "fox", "big.txt"];
    let expected = residents.dir.grep(during, None);
    let paused = Paused::new(residents.pid());
    let mut command = residents.command(&["grep"]);
    command.args(during).env("TREX_TRACE", "1");
    let (sent, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || sent.send(command.output()).expect("the test waits for the run"));
    std::thread::sleep(Duration::from_secs(3));
    drop(paused);
    let done = ended.recv_timeout(Duration::from_secs(120)).expect("a run waiting on a paused resident ends").expect("run trex");
    let said = String::from_utf8_lossy(&done.stderr).into_owned();
    assert_eq!((done.status.code().expect("trex exits with a status"), String::from_utf8_lossy(&done.stdout).into_owned()), expected, "{said}");
    assert!(said.contains("-> the resident"), "the run waited the pause out: {said}");

    let after: [&[&str]; 5] = [&["-c", "needle", "big.txt"], &["-l", "needle", "big.txt"], &["-c", "^1", "big.txt"], &["-n", "^1", "big.txt"], &["-c", "needle", "big.txt"]];
    let alone: Vec<(i32, String)> = after.iter().map(|args| residents.dir.grep(args, None)).collect();
    assert_ne!(alone[0], alone[1]);
    assert_ne!(alone[1], alone[2]);
    assert_ne!(alone[2], alone[3]);
    assert_ne!(alone[0], expected);
    for (args, alone) in after.iter().zip(&alone) {
        let (status, out, answered) = residents.grep(args);
        assert_eq!(&(status, out), alone, "{args:?}");
        assert!(answered, "the resident answered {args:?}");
    }
}

/// A resident asked to stop waits on no reader. A run it stopped answering says so
/// and fails, with what it was shown a true start of the answer, and one it had not
/// begun to answer searches for itself.
#[test]
fn a_resident_asked_to_stop_waits_on_no_reader() {
    let residents = Residents::new("stop with a reader");
    residents.dir.write("big.txt", &big_text());
    let started = residents.command(&["grep", "-c", "needle", "big.txt"]).output().expect("run trex");
    assert!(started.status.success(), "the grep that starts the resident ran");
    residents.wait_for_one();
    let args: &[&str] = &["-n", "fox", "big.txt"];
    let (status, alone) = residents.dir.grep(args, None);
    let unread = residents.grep_unread(args);
    std::thread::sleep(Duration::from_secs(1));
    let stopping = residents.command(&["resident", "stop"]).output().expect("run trex resident stop");
    assert!(stopping.status.success(), "the stop was asked");
    let until = Instant::now() + Duration::from_secs(30);
    while residents.command(&["resident", "status"]).output().expect("run trex resident status").stdout.starts_with(b"running") {
        assert!(Instant::now() < until, "the resident is waiting on a reader that stopped");
        std::thread::sleep(Duration::from_millis(50));
    }
    let (status_read_late, out, said) = unread.read_to_its_end();
    if status_read_late == 2 {
        assert!(said.contains("the resident stopped before it finished"), "{said}");
        assert!(alone.as_bytes().starts_with(&out), "{} bytes that are not a start of the answer", out.len());
    } else {
        assert_eq!(status_read_late, status, "{said}");
        assert!(out == alone.as_bytes(), "{} bytes where a run alone prints {}", out.len(), alone.len());
    }
}

/// What a resident's log says where a listing cut its window through the lattice
/// the resident keeps of the file.
const BY_THE_LATTICE: &str = "-> the file's lattice";

/// A listing run through `residents`, or alone where `alone` says: its exit
/// status and its standard output, and whether a resident answered it.
fn listed(residents: &Residents, args: &[&str], alone: bool) -> ((i32, Vec<u8>), bool) {
    let mut command = residents.command(args);
    if alone {
        command.env("TREX_RESIDENT", "off");
    } else {
        command.env("TREX_TRACE", "1");
    }
    let done = command.output().expect("run trex");
    let answered = String::from_utf8_lossy(&done.stderr).contains("-> the resident");
    ((done.status.code().expect("trex exits with a status"), done.stdout), answered)
}

/// A numbered tail or a range of lines of a large file a resident keeps goes
/// through the resident, which cuts each window through the file's lattice, and
/// prints what a listing alone prints, with the same status: a numbered tail, a
/// range from the middle, `--lines` in place of a count, a range past the file's
/// end, and two files headed. A file that opens with a byte order mark and one
/// whose window holds a NUL byte are read through the resident as a listing alone
/// reads them, from the disk.
#[test]
fn a_numbered_tail_or_a_range_of_a_kept_file_prints_what_a_listing_alone_prints() {
    let residents = Residents::new("listing held");
    let text = sparse_text();
    residents.dir.write("big.txt", &text);
    residents.dir.write("marked.txt", &[&[0xEF, 0xBB, 0xBF][..], &text].concat());
    let mut nul = text.clone();
    nul[text.len() - 10] = 0;
    residents.dir.write("nul.txt", &nul);
    let started = residents.command(&["grep", "-c", "Bulkington", "big.txt"]).env("TREX_TRACE", "1").output().expect("run trex");
    assert!(started.status.success(), "the grep that starts the resident ran");
    residents.wait_for_one();
    let tail: &[&str] = &["tail", "-n", "10", "big.txt"];
    let alone_tail = listed(&residents, tail, true).0;
    let until = Instant::now() + Duration::from_secs(60);
    while !residents.log().contains(BY_THE_LATTICE) {
        let (_status, _out, answered) = residents.grep(&["-c", "Bulkington", "big.txt"]);
        assert!(answered, "the resident answered the search");
        let (through, answered) = listed(&residents, tail, false);
        assert_eq!(through, alone_tail, "a numbered tail before the file is kept");
        assert!(answered, "the resident answered the numbered tail");
        assert!(Instant::now() < until, "no listing went through a kept file's lattice:\n{}", residents.log());
        std::thread::sleep(Duration::from_millis(100));
    }
    let lines = text.iter().filter(|&&b| b == b'\n').count();
    let middle = format!("{}..{}", lines / 2, lines / 2 + 20);
    let past = format!("{}..", lines + 5);
    let windows: [&[&str]; 5] = [
        tail,
        &["lines", middle.as_str(), "big.txt"],
        &["head", "--lines", "5..9", "big.txt"],
        &["lines", past.as_str(), "big.txt"],
        &["tail", "-n", "3", "big.txt", "big.txt"],
    ];
    for args in windows {
        let before = residents.log().matches(BY_THE_LATTICE).count();
        let (through, answered) = listed(&residents, args, false);
        assert_eq!(through, listed(&residents, args, true).0, "{args:?}");
        assert!(answered, "the resident answered {args:?}");
        assert!(residents.log().matches(BY_THE_LATTICE).count() > before, "{args:?} cut its window through the lattice:\n{}", residents.log());
    }
    for args in [&["tail", "-n", "3", "marked.txt"][..], &["tail", "-n", "3", "nul.txt"], &["tail", "-n", "3", "--binary", "nul.txt"]] {
        let before = residents.log().matches(BY_THE_LATTICE).count();
        let (through, answered) = listed(&residents, args, false);
        assert_eq!(through, listed(&residents, args, true).0, "{args:?}");
        assert!(answered, "the resident answered {args:?}");
        assert_eq!(residents.log().matches(BY_THE_LATTICE).count(), before, "{args:?} was read from the disk:\n{}", residents.log());
    }
}

/// With a resident running, a listing asks it only for a numbered tail or a range
/// of lines where every input is a file large enough for the resident to keep,
/// and each listing prints what it prints alone: a head and a plain tail never ask, nor
/// does a numbered tail or a range of a small file, of a folder, or of a large
/// file beside a small one.
#[test]
fn a_listing_asks_a_resident_only_for_a_numbered_tail_or_a_range_of_large_files() {
    let residents = Residents::new("listing rule");
    residents.dir.write("big.txt", &sparse_text());
    residents.dir.write("small.txt", b"alpha\nbeta\ngamma\n");
    residents.dir.write("folder/inside.txt", &sparse_text());
    let started = residents.command(&["grep", "-c", "Bulkington", "big.txt"]).output().expect("run trex");
    assert!(started.status.success(), "the grep that starts the resident ran");
    residents.wait_for_one();
    let alone: [&[&str]; 7] = [
        &["head", "10", "big.txt"],
        &["tail", "10", "big.txt"],
        &["tail", "-n", "2", "small.txt"],
        &["lines", "1..2", "small.txt"],
        &["tail", "-n", "2", "folder"],
        &["lines", "2..3", "folder"],
        &["tail", "-n", "2", "big.txt", "small.txt"],
    ];
    for args in alone {
        let (through, answered) = listed(&residents, args, false);
        assert_eq!(through, listed(&residents, args, true).0, "{args:?}");
        assert!(!answered, "{args:?} asked the resident");
    }
    for args in [&["tail", "-n", "2", "big.txt"][..], &["lines", "3..4", "big.txt"], &["tail", "--lines", "3..4", "big.txt", "folder/inside.txt"]] {
        let (through, answered) = listed(&residents, args, false);
        assert_eq!(through, listed(&residents, args, true).0, "{args:?}");
        assert!(answered, "{args:?} did not ask the resident");
    }
}

/// A numbered tail of a large file the resident does not keep is answered from the
/// disk and has the resident keep the file, so a later one is cut through the
/// file's lattice, each printing what a listing alone prints.
#[test]
fn a_listing_has_the_resident_keep_its_large_file() {
    let residents = Residents::new("listing hold");
    residents.dir.write("big.txt", &sparse_text());
    residents.dir.write("other.txt", &sparse_text());
    let started = residents.command(&["grep", "-c", "Bulkington", "big.txt"]).env("TREX_TRACE", "1").output().expect("run trex");
    assert!(started.status.success(), "the grep that starts the resident ran");
    residents.wait_for_one();
    let tail: &[&str] = &["tail", "-n", "5", "other.txt"];
    let expected = listed(&residents, tail, true).0;
    let before = residents.log().matches(BY_THE_LATTICE).count();
    let until = Instant::now() + Duration::from_secs(60);
    while residents.log().matches(BY_THE_LATTICE).count() <= before {
        let (through, answered) = listed(&residents, tail, false);
        assert_eq!(through, expected);
        assert!(answered, "the resident answered");
        assert!(Instant::now() < until, "no listing of the file went through its lattice:\n{}", residents.log());
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A listing that a resident answers into a file has every line a listing alone
/// writes there, more lines than fit in one block of output: what the command
/// still had as it ended goes to the asker before the resident points its output
/// back.
#[test]
fn a_listing_through_a_resident_into_a_file_has_every_line() {
    let residents = Residents::new("listing into a file");
    residents.dir.write("big.txt", &sparse_text());
    let started = residents.command(&["grep", "-c", "Bulkington", "big.txt"]).output().expect("run trex");
    assert!(started.status.success(), "the grep that starts the resident ran");
    residents.wait_for_one();
    let into_a_file = |name: &str, alone: bool| -> (Vec<u8>, bool) {
        let path = residents.dir.0.join(name);
        let file = std::fs::File::create(&path).expect("the output file can be made");
        let mut command = residents.command(&["lines", "1..4000", "-n", "big.txt", "--color", "never"]);
        command.stdout(file);
        if alone {
            command.env("TREX_RESIDENT", "off");
        } else {
            command.env("TREX_TRACE", "1");
        }
        let done = command.output().expect("run trex lines");
        let said = String::from_utf8_lossy(&done.stderr).into_owned();
        assert!(done.status.success(), "{said}");
        (std::fs::read(&path).expect("the output file reads"), said.contains("-> the resident"))
    };
    let (through, answered) = into_a_file("through.txt", false);
    let (alone, _alone) = into_a_file("alone.txt", true);
    assert!(answered, "the resident answered the listing");
    assert_eq!(alone.iter().filter(|&&b| b == b'\n').count(), 4000);
    assert!(through == alone, "through the resident the file has {} bytes, alone {}", through.len(), alone.len());
}

/// A listing of the standard input never asks a resident, though one is running.
#[test]
fn a_listing_of_the_standard_input_never_asks_a_resident() {
    let residents = Residents::new("listing a pipe");
    residents.dir.write("big.txt", &sparse_text());
    let started = residents.command(&["grep", "-c", "Bulkington", "big.txt"]).output().expect("run trex");
    assert_eq!(started.status.code(), Some(0));
    residents.wait_for_one();
    let mut piped = residents.command(&["head", "2"]);
    piped.env("TREX_TRACE", "1").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = piped.spawn().expect("run trex head");
    match child.stdin.take().expect("the pipe was asked for").write_all(b"one\ntwo\nthree\n") {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::BrokenPipe => {}
        Err(e) => panic!("writing the standard input: {e}"),
    }
    let done = child.wait_with_output().expect("trex head ends");
    assert_eq!(String::from_utf8_lossy(&done.stdout), "one\ntwo\n");
    assert!(!String::from_utf8_lossy(&done.stderr).contains("-> the resident"), "a listing of the standard input asked the resident");
}

/// The route a resident's log names for a search that does not stream, read by
/// its file's sketch.
const WHOLE: &str = "-> the sketch's slots read whole";

/// The route a resident's log names for a file its sketch shows to contain no
/// match.
const ABSENT: &str = "-> the sketch shows no line holds a match";

/// What a run of the `trex` binary maps before `main`: the binary delay-loads
/// advapi32.dll and userenv.dll, so a run maps neither until it calls into
/// one, and a call into one maps it then and answers as before. Built with
/// the C runtime in itself, as .cargo/config.toml builds it, it maps no C
/// runtime library either. Each run is watched from outside: it walks a
/// folder, prints the count of the folder's one file, and waits on its
/// standard input while tasklist lists the modules it has mapped.
#[cfg(all(windows, target_env = "msvc"))]
mod start {
    use std::io::{BufRead, BufReader, Read};
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::Dir;

    /// The modules the running process `pid` has mapped, in lower case, as
    /// tasklist lists them.
    fn modules_of(pid: u32) -> Vec<String> {
        let listed = Command::new("tasklist").args(["/m", "/fi", &format!("PID eq {pid}"), "/fo", "csv", "/nh"]).output().expect("run tasklist");
        let text = String::from_utf8_lossy(&listed.stdout);
        assert!(listed.status.success(), "tasklist failed: {text} {}", String::from_utf8_lossy(&listed.stderr));
        let quoted = format!("\"{pid}\"");
        let row = match text.lines().find(|line| line.contains(&quoted)) {
            Some(row) => row,
            None => panic!("tasklist lists no process {pid}: {text}"),
        };
        // A row reads "trex.exe","1234","ntdll.dll,kernel32.dll,...".
        let modules = match row.rsplit_once("\",\"") {
            Some((_name_and_pid, modules)) => modules.trim_end_matches('"'),
            None => panic!("a tasklist row with no modules: {row}"),
        };
        modules.split(',').map(|module| module.trim().to_ascii_lowercase()).collect()
    }

    /// The modules `trex grep --line-buffered -c needle . -` has mapped once it
    /// has walked `dir`, printed the count of its one file and waits on its
    /// standard input, `profile` the USERPROFILE it is given, none where it is
    /// `None`. The standard input is then closed, and the run answers as one
    /// with nothing on it does.
    fn mapped_by_a_walk(dir: &Dir, profile: Option<&Path>) -> Vec<String> {
        let mut command = Command::new(env!("CARGO_BIN_EXE_trex"));
        command.args(["grep", "--line-buffered", "-c", "needle", ".", "-"]).current_dir(&dir.0);
        command.env("TREX_RESIDENT", "off").env_remove("HOME").env_remove("GREP_COLORS");
        match profile {
            Some(folder) => command.env("USERPROFILE", folder),
            None => command.env_remove("USERPROFILE"),
        };
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().expect("run trex");
        let stdout = child.stdout.take().expect("a piped standard output");
        let (came, comes) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut out = BufReader::new(stdout);
            let mut first = String::new();
            let first = out.read_line(&mut first).map(|_bytes| first);
            came.send(()).expect("the test keeps the receiving end until this thread is joined");
            let mut rest = String::new();
            let rest = out.read_to_string(&mut rest).map(|_bytes| rest);
            (first, rest)
        });
        let modules = comes.recv_timeout(Duration::from_secs(60)).map(|()| modules_of(child.id()));
        drop(child.stdin.take());
        let (first, rest) = reader.join().expect("the thread reading the report ends");
        let done = child.wait_with_output().expect("trex finishes");
        let said = String::from_utf8_lossy(&done.stderr);
        let first = first.expect("the report's first line reads");
        let rest = rest.expect("the rest of the report reads");
        let modules = match modules {
            Ok(modules) => modules,
            Err(why) => panic!("trex printed no line within a minute ({why}); it printed {first:?} {rest:?} and said {said}"),
        };
        assert_eq!(done.status.code(), Some(0), "{said}");
        assert_eq!((first.as_str(), rest.as_str()), ("./a.txt:1\n", "(standard input):0\n"), "{said}");
        modules
    }

    #[test]
    fn a_walk_maps_neither_delay_loaded_library_until_it_calls_into_one() {
        let dir = Dir::new("maps-at-start");
        dir.write("a.txt", b"one needle\ntwo\n");
        // With USERPROFILE set, std's home folder lookup asks the system
        // nothing, so the walk's ignore rules map neither library.
        let modules = mapped_by_a_walk(&dir, Some(dir.0.as_path()));
        assert!(modules.iter().any(|module| module == "kernel32.dll"), "tasklist lists the run's modules: {modules:?}");
        for library in ["advapi32.dll", "userenv.dll"] {
            assert!(!modules.iter().any(|module| module == library), "{library} is mapped: {modules:?}");
        }
        // A binary built with the C runtime in itself maps no C runtime
        // library.
        if cfg!(target_feature = "crt-static") {
            for library in ["vcruntime140.dll", "ucrtbase.dll"] {
                assert!(!modules.iter().any(|module| module == library), "{library} is mapped: {modules:?}");
            }
        }
        // Without USERPROFILE the lookup calls into userenv.dll, which is
        // mapped at that call, and the walk answers as before.
        let modules = mapped_by_a_walk(&dir, None);
        assert!(modules.iter().any(|module| module == "userenv.dll"), "userenv.dll is not mapped: {modules:?}");
    }

    /// The binary carries trex.manifest: it asks for the caller's rights and
    /// names the four versions of Windows the binary supports, and it changes
    /// nothing else about a run, neither the paths it takes nor its code page.
    #[test]
    fn the_binary_carries_the_manifest_naming_the_windows_it_supports() {
        let binary = std::fs::read(env!("CARGO_BIN_EXE_trex")).expect("the binary reads");
        let holds = |text: &str| binary.windows(text.len()).any(|bytes| bytes == text.as_bytes());
        assert!(holds("level=\"asInvoker\""), "the binary carries no manifest asking for the caller's rights");
        for version in [
            "{35138b9a-5d96-4fbd-8e2d-a2440225f93a}",
            "{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}",
            "{1f676c76-80e1-4239-95bb-83d0f6d0da78}",
            "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}",
        ] {
            assert!(holds(version), "the manifest names no supported version {version}");
        }
        for setting in ["longPathAware", "activeCodePage"] {
            assert!(!holds(setting), "the manifest sets {setting}");
        }
    }
}

/// A search under `(?i)` finds a word written in the longest forms of its
/// letters by every way a search can go. Each word has letters whose forms
/// under simple case folding differ in length, and the input writes them in
/// their longest forms: `k` as the Kelvin sign, `s` as the long s, `ß` as
/// its capital, `å` as the Angstrom sign, `ω` as the Ohm sign, `ι` as the
/// prosgegrammeni, and `Ⱥ`, `ɫ` and `ɐ` in their forms of three bytes; each
/// word is written once as the search writes it too. The input has them
/// among lines of plain words and a number, inside a chunk, from two bytes
/// before a chunk's edge across it, and past the last whole chunk. For each
/// word alone and for one of them all, the raw search finds every one, and
/// these give its spans: `trex grep -i -P -o -b`; a scan of the bytes; a scan through an
/// input of the bytes and of the file; each route of the scans' table that
/// takes the search, the jump's forms and the split's walk and column among
/// them, the walk first and then the column first; the split over every
/// token, by the column of the tokens and by the column with their slices;
/// and the split over the chunks its readings keep and the bytes of those
/// chunks. For each word, its case orbit as a token pattern gives the same
/// spans by a scan through an input, and by the chunk route through an input
/// that keeps the scan's token reading, which is what that route reads.
#[test]
fn a_search_under_i_finds_the_longest_forms_by_every_route() {
    use trex::lattice::{CHUNK, Input, Present, Pyramid};
    use trex::route_table::ScanRoute;
    let words = [
        ("kiosk", "\u{212A}io\u{17F}\u{212A}"),
        ("kiss", "\u{212A}i\u{17F}\u{17F}"),
        ("stra\u{DF}e", "\u{17F}tra\u{1E9E}e"),
        ("\u{E5}ngstr\u{F6}m", "\u{212B}ng\u{17F}tr\u{F6}m"),
        ("\u{3C9}\u{3BC}\u{3AD}\u{3B3}\u{3B1}", "\u{2126}\u{3BC}\u{3AD}\u{3B3}\u{3B1}"),
        ("\u{3B9}\u{3B4}\u{3AD}\u{3B1}", "\u{1FBE}\u{3B4}\u{3AD}\u{3B1}"),
        ("\u{23A}\u{26B}\u{250}k", "\u{2C65}\u{2C62}\u{2C6F}\u{212A}"),
    ];
    let line = b"the quick brown fox 42 jumps over the lazy dog\n";
    let mut bytes: Vec<u8> = Vec::new();
    let fill_to = |bytes: &mut Vec<u8>, at: usize| {
        while bytes.len() < at {
            bytes.push(line[bytes.len() % line.len()]);
        }
    };
    let plant = |bytes: &mut Vec<u8>, word: &str| {
        bytes.push(b' ');
        bytes.extend_from_slice(word.as_bytes());
        bytes.push(b' ');
    };
    for (k, &(written, longest)) in words.iter().enumerate() {
        fill_to(&mut bytes, (1 + 2 * k) * CHUNK + 300);
        plant(&mut bytes, longest);
        fill_to(&mut bytes, (2 + 2 * k) * CHUNK + 900);
        plant(&mut bytes, written);
    }
    for (k, &(_written, longest)) in words.iter().enumerate() {
        fill_to(&mut bytes, (20 + k) * CHUNK - 3);
        plant(&mut bytes, longest);
    }
    fill_to(&mut bytes, 30 * CHUNK + 100);
    for &(_written, longest) in &words {
        plant(&mut bytes, longest);
    }
    bytes.push(b'\n');
    assert!(!bytes.len().is_multiple_of(CHUNK), "the input ends past its last whole chunk");
    let dir = Dir::new("longest-forms");
    dir.write("forms.txt", &bytes);
    let pairs = |spans: Vec<trex::engine::Span>| spans.iter().map(|span| (span.start(), span.end())).collect::<Vec<_>>();
    let raw_of = |source: &str| -> (trex::bytepat::BytePat, Vec<(usize, usize)>) {
        let bytepat = match trex::bytepat::parse_raw(source.as_bytes()) {
            Ok(bytepat) => bytepat,
            Err(why) => panic!("{source}: {why}"),
        };
        let regex = trex::byte_search::RawRegex::compile(&bytepat);
        let spans = trex::byte_search::RawMatches::new(&regex, &bytes, 0, None).map(|hit| (hit.start, hit.end)).collect();
        (bytepat, spans)
    };
    let mut searches: Vec<(String, usize)> = words.iter().map(|&(written, _longest)| (format!(r"\b{written}\b"), 4)).collect();
    let every: Vec<&str> = words.iter().map(|&(written, _longest)| written).collect();
    searches.push((format!(r"\b(?:{})\b", every.join("|")), 4 * words.len()));
    for (body, planted) in &searches {
        let source = format!("(?i){body}");
        let (bytepat, raw) = raw_of(&source);
        assert_eq!(raw.len(), *planted, "{source}: the raw search finds each word planted, in each form");
        let (status, out) = dir.grep(&["-i", "-P", "-o", "-b", body.as_str(), "forms.txt"], None);
        assert_eq!(status, 0, "{source}: grep finds the words");
        let by_grep: Vec<(usize, usize)> = out
            .lines()
            .map(|printed| match printed.split_once(':') {
                Some((at, text)) => match at.parse::<usize>() {
                    Ok(at) => (at, at + text.len()),
                    Err(why) => panic!("{source}: grep printed {printed:?}: {why}"),
                },
                None => panic!("{source}: grep printed {printed:?}"),
            })
            .collect();
        assert_eq!(by_grep, raw, "{source}: trex grep -i -P -o -b");
        let pattern = match trex::parse_bytes(&source) {
            Ok(pattern) => pattern,
            Err(why) => panic!("{source}: {why:?}"),
        };
        assert_eq!(pairs(trex::scan(&pattern, &bytes)), raw, "{source}: a scan of the bytes");
        assert_eq!(pairs(trex::scan_in(&pattern, &Input::new(&bytes))), raw, "{source}: a scan through an input");
        let from_file = match Input::from_file(dir.0.join("forms.txt")) {
            Ok(input) => input,
            Err(why) => panic!("forms.txt: {why}"),
        };
        assert_eq!(pairs(trex::scan_in(&pattern, &from_file)), raw, "{source}: a scan through an input from the file");
        drop(from_file);
        for first in [ScanRoute::Walk, ScanRoute::Column] {
            let input = Input::new(&bytes);
            let mut taken = Vec::new();
            for route in std::iter::once(first).chain(ScanRoute::ALL) {
                if let Some(found) = trex::engine::scan_by_route(route, &pattern, &input) {
                    assert_eq!(pairs(found), raw, "{source}: the route {route:?}, {first:?} first");
                    taken.push(route);
                }
            }
            assert!(taken.contains(&ScanRoute::Walk) && taken.contains(&ScanRoute::Column), "{source}: the split's routes take it: {taken:?}");
        }
        let Some(split) = trex::split::Split::of(&bytepat) else {
            panic!("{source}: the split reads it");
        };
        let tokens = trex::lexer::lex(&bytes);
        assert_eq!(pairs(split.spans(&bytes, &tokens)), raw, "{source}: the split over every token");
        for column in [trex::split::Column::of(&bytes, &tokens), trex::split::Column::with_slices(&bytes, &tokens)] {
            match split.spans_by_column(&bytes, &tokens, &column) {
                Some(found) => assert_eq!(pairs(found), raw, "{source}: the split's column"),
                None => panic!("{source}: a one-word search reads by the column"),
            }
        }
        let scan = trex::lattice::tokens::scan_reading(&bytes);
        let present: Pyramid<Present> = Pyramid::of(&bytes);
        let sketch = trex::byte_search::GramSketch::of(&bytes);
        let Some(chunks) = split.chunks(&tokens, &scan, &present, &sketch, bytes.len()) else {
            panic!("{source}: a one-word search no longer than a chunk has chunks");
        };
        assert_eq!(pairs(split.spans_in(&bytes, &tokens, &chunks)), raw, "{source}: the split over the chunks kept");
        assert_eq!(pairs(split.bytes_in(&bytes, &chunks)), raw, "{source}: the bytes of the chunks kept");
    }
    for &(written, _longest) in &words {
        let source = format!(r#"(?orbit:case "{written}")"#);
        let token = match trex::parse(&source) {
            Ok(token) => token,
            Err(why) => panic!("{source}: {why:?}"),
        };
        let (_bytepat, raw) = raw_of(&format!(r"(?i)\b{written}\b"));
        assert_eq!(pairs(trex::scan_in(&token, &Input::new(&bytes))), raw, "{source}: a scan through an input");
        let input = Input::new(&bytes);
        assert!(input.read().scan_tokens().chunks() > 0, "{source}: the input keeps its scan's token reading");
        match trex::engine::scan_by_route(ScanRoute::Chunks, &token, &input) {
            Some(found) => assert_eq!(pairs(found), raw, "{source}: the chunk route"),
            None => panic!("{source}: the chunk route takes a token pattern of a word where the scan's token reading is kept"),
        }
    }
}

mod one_search {
    //! The one search, `trex PATTERN [FILE]...`, against the verbs it replaces:
    //! trex head, trex tail and trex lines through `--first N`, `--last N` and
    //! `--lines A..B` where every operand names a path, and trex grep through the
    //! one search with a switch naming the grammar, each giving the verb's output
    //! and status byte for byte over the parallel corpus; with a pattern,
    //! `--lines A..B` is the window in which each input is searched. A first argument
    //! naming a verb is the verb, and a pattern spelled like one is given with -e
    //! or after --.

    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};

    /// `trex` run with `args` in `dir`, its standard input empty, no resident
    /// asked or left, and no colors from the environment.
    fn trex_in(dir: &Path, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(args)
            .current_dir(dir)
            .env("TREX_RESIDENT", "off")
            .env_remove("GREP_COLORS")
            .env_remove("NO_COLOR")
            .stdin(Stdio::null())
            .output()
            .expect("run trex")
    }

    /// `trex` run with `args` in `dir`, `input` on its standard input, no
    /// resident asked or left, and no colors from the environment.
    fn trex_fed(dir: &Path, args: &[&str], input: &[u8]) -> Output {
        use std::io::Write;
        let mut child = Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(args)
            .current_dir(dir)
            .env("TREX_RESIDENT", "off")
            .env_remove("GREP_COLORS")
            .env_remove("NO_COLOR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start trex");
        child.stdin.take().expect("trex's standard input").write_all(input).expect("feed trex");
        child.wait_with_output().expect("run trex")
    }

    /// The parallel corpus's folder and its files by their names under it,
    /// sorted.
    fn corpus() -> (PathBuf, Vec<String>) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("_corpus").join("parallel");
        let mut names = Vec::new();
        for set in ["code", "prose", "sql"] {
            for entry in std::fs::read_dir(root.join(set)).expect("read a corpus folder") {
                let entry = entry.expect("a corpus entry");
                names.push(format!("{set}/{}", entry.file_name().to_string_lossy()));
            }
        }
        names.sort();
        (root, names)
    }

    /// Assert that `verb` and `alias`, run in `dir`, print the same bytes with
    /// the same status and say nothing on their error output.
    fn same(dir: &Path, verb: &[&str], alias: &[&str]) {
        let (by_verb, by_alias) = (trex_in(dir, verb), trex_in(dir, alias));
        assert_eq!(String::from_utf8_lossy(&by_verb.stderr), "", "{verb:?} says something");
        assert_eq!(String::from_utf8_lossy(&by_alias.stderr), "", "{alias:?} says something");
        assert_eq!(by_verb.status.code(), by_alias.status.code(), "the status of {verb:?} and of {alias:?}");
        assert!(
            by_verb.stdout == by_alias.stdout,
            "{verb:?} printed {} bytes and {alias:?} {} bytes, not the same",
            by_verb.stdout.len(),
            by_alias.stdout.len()
        );
    }

    /// `head` followed by `tail`.
    fn joined<'a>(head: &[&'a str], tail: &[&'a str]) -> Vec<&'a str> {
        let mut words = head.to_vec();
        words.extend_from_slice(tail);
        words
    }

    /// Whether the report line `line` opens with a line number from `from`
    /// through `to`, as -n prints it.
    fn numbered_within(line: &[u8], from: u64, to: u64) -> bool {
        let digits: Vec<u8> = line.iter().copied().take_while(u8::is_ascii_digit).collect();
        if digits.is_empty() || line.get(digits.len()) != Some(&b':') {
            return false;
        }
        match String::from_utf8_lossy(&digits).parse::<u64>() {
            Ok(number) => (from..=to).contains(&number),
            Err(why) => panic!("{digits:?} is digits: {why}"),
        }
    }

    /// `count` numbered lines, `line 1` on.
    fn numbered_lines(count: usize) -> String {
        (1..=count).map(|n| format!("line {n}\n")).collect()
    }

    /// A folder of inputs under the temp directory, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("trex/one-search-{tag}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("create the temp folder");
            Dir(dir)
        }

        fn write(&self, name: &str, text: &str) -> &Dir {
            std::fs::write(self.0.join(name), text).expect("write an input");
            self
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).expect("remove the temp folder");
        }
    }

    #[test]
    fn head_and_tail_are_first_and_last_where_every_operand_names_a_path() {
        let (root, names) = corpus();
        let files: Vec<&str> = names.iter().map(String::as_str).collect();
        assert!(files.len() >= 100, "{} corpus files", files.len());
        for (verb, flag) in [("head", "--first"), ("tail", "--last")] {
            for n in ["0", "1", "7", "100000"] {
                same(&root, &joined(&[verb, n], &files), &joined(&[flag, n], &files));
            }
            same(&root, &joined(&[verb, "-n", "5"], &files), &joined(&[flag, "5", "-n"], &files));
            same(&root, &joined(&[verb, "--no-filename", "3"], &files[..9]), &joined(&[flag, "3", "--no-filename"], &files[..9]));
            for one in files.iter().step_by(37) {
                same(&root, &[verb, "7", one], &[flag, "7", one]);
                same(&root, &[verb, "-H", "2", one], &[one, flag, "2", "-H"]);
            }
        }
    }

    #[test]
    fn trex_grep_is_the_one_search_with_its_grammar_named() {
        let (root, names) = corpus();
        let files: Vec<&str> = names.iter().map(String::as_str).collect();
        let cases: &[&[&str]] = &[
            &["-t", "\\N"],
            &["-t", "-n", "\\W \\N"],
            &["-t", "-c", "\"the\""],
            &["-t", "-o", "-i", "\"article\""],
            &["-t", "-l", "-w", "\\N \\N"],
            &["-P", "[0-9]{3,}"],
            &["-P", "-n", "-o", "(?i)return\\s+\\w+"],
            &["-E", "-n", "-w", "(fn|def|function)"],
            &["-F", "-l", "return"],
            &["-G", "-v", "-c", "a"],
            &["-E", "-m", "2", "-A", "1", "print"],
            &["-E", "-c", "-i", "^[[:space:]]*(//|#|--)"],
        ];
        for case in cases {
            same(&root, &joined(&joined(&["grep"], case), &files), &joined(case, &files));
        }
        same(&root, &joined(&["grep", "-c", "Article"], &files), &joined(&["-G", "-c", "Article"], &files));
    }

    #[test]
    fn a_verb_named_first_is_the_verb_and_a_pattern_spelled_as_one_is_given_with_e_or_after_two_dashes() {
        let dir = Dir::new("verb-or-pattern");
        dir.write("notes.txt", "grep the logs\nhead of the queue\nnothing here\n");
        let verb = trex_in(&dir.0, &["grep", "notes.txt"]);
        assert_eq!(verb.status.code(), Some(1), "trex grep reads notes.txt as its pattern, over the empty standard input");
        assert!(verb.stdout.is_empty());
        for (words, line) in [
            (&["-e", "grep", "notes.txt"][..], "grep the logs\n"),
            (&["--", "grep", "notes.txt"], "grep the logs\n"),
            (&["-e", "head", "notes.txt"], "head of the queue\n"),
            (&["--", "head", "notes.txt"], "head of the queue\n"),
        ] {
            let found = trex_in(&dir.0, words);
            assert_eq!(String::from_utf8_lossy(&found.stdout).replace("\r\n", "\n"), line, "{words:?}");
            assert_eq!(found.status.code(), Some(0), "{words:?}");
        }
    }

    #[test]
    fn h_alone_or_among_letters_and_help_are_the_one_search_s_help() {
        let dir = Dir::new("help");
        for words in [&["-h"][..], &["x", "-nh"], &["x", "--help"], &["-in", "x", "-h"]] {
            let out = trex_in(&dir.0, words);
            assert_eq!(out.status.code(), Some(0), "{words:?}");
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(text.contains("trex PATTERN [FILE]..."), "{words:?} printed {text}");
        }
        dir.write("dash.txt", "a -h here\nnone\n");
        let found = trex_in(&dir.0, &["-F", "-e", "-h", "dash.txt"]);
        assert_eq!(String::from_utf8_lossy(&found.stdout).replace("\r\n", "\n"), "a -h here\n", "-e takes -h as its pattern");
    }

    #[test]
    fn lines_is_the_window_where_every_operand_names_a_path() {
        let (root, names) = corpus();
        let files: Vec<&str> = names.iter().map(String::as_str).collect();
        for range in ["3..9", "5..", "..4", "2", "40..41"] {
            same(&root, &joined(&["lines", range], &files), &joined(&["--lines", range], &files));
        }
        same(&root, &joined(&["lines", "-n", "6..12"], &files[..5]), &joined(&["--lines=6..12", "-n"], &files[..5]));
    }

    #[test]
    fn a_selection_inside_a_window_is_the_first_or_last_lines_of_each_input_s_window() {
        let dir = Dir::new("window-selection");
        dir.write("long.txt", &numbered_lines(100)).write("short.txt", &numbered_lines(20));
        for (verb, alias) in [
            (&["lines", "10..12", "long.txt"][..], &["--lines", "10..40", "--first", "3", "long.txt"][..]),
            (&["lines", "38..40", "long.txt"], &["--lines", "10..40", "--last", "3", "long.txt"]),
            (&["lines", "98..100", "long.txt"], &["--lines", "10..", "--last", "3", "long.txt"]),
            (&["lines", "18..20", "short.txt"], &["--lines", "10..40", "--last", "3", "short.txt"]),
            (&["lines", "95..100", "long.txt"], &["--lines", "95..", "--last", "10", "long.txt"]),
            (&["lines", "-n", "38..40", "long.txt"], &["--lines", "10..40", "--last", "3", "-n", "long.txt"]),
            (&["lines", "10..11", "long.txt", "short.txt"], &["--lines", "10..40", "--first", "2", "long.txt", "short.txt"]),
        ] {
            same(&dir.0, verb, alias);
        }
        let none = trex_in(&dir.0, &["--lines", "10..40", "--first", "0", "long.txt"]);
        assert!(none.stdout.is_empty(), "--first 0 inside a window prints no line");
        assert_eq!(none.status.code(), Some(0));
    }

    #[test]
    fn with_a_pattern_lines_is_the_window_in_which_each_input_is_searched() {
        let (root, names) = corpus();
        for name in names.iter().step_by(29) {
            let whole = trex_in(&root, &["grep", "-n", "-b", "-t", "\\N", name]);
            let kept: Vec<u8> = whole.stdout.split_inclusive(|&b| b == b'\n').filter(|line| numbered_within(line, 20, 60)).flatten().copied().collect();
            let window = trex_in(&root, &["--lines", "20..60", "-n", "-b", "-t", "\\N", name]);
            assert_eq!(String::from_utf8_lossy(&window.stderr), "", "{name}");
            assert!(window.stdout == kept, "{name}: the window's report is the whole report's lines 20 to 60");
            assert_eq!(window.status.code(), Some(if kept.is_empty() { 1 } else { 0 }), "{name}");
            let counted = trex_in(&root, &["--lines", "20..60", "-c", "-t", "\\N", name]);
            let lines = kept.iter().filter(|&&b| b == b'\n').count();
            assert_eq!(String::from_utf8_lossy(&counted.stdout).trim_end(), lines.to_string(), "{name}");
        }
        let dir = Dir::new("window-stdin");
        let fed = trex_fed(&dir.0, &["--lines", "2..3", "-n", "-F", "x"], b"a x\nb x\nc x\nd x\n");
        assert_eq!(String::from_utf8_lossy(&fed.stdout), "2:b x\n3:c x\n", "the standard input's window");
    }

    #[test]
    fn a_search_switch_beside_a_selection_with_no_pattern_is_refused_by_name() {
        let (root, names) = corpus();
        for (switch, selection) in [("-c", "--first"), ("-i", "--last"), ("--count", "--first")] {
            let out = trex_in(&root, &[selection, "2", switch, &names[0]]);
            assert_eq!(out.status.code(), Some(2), "{switch}");
            let why = String::from_utf8_lossy(&out.stderr);
            assert!(why.contains(switch) && why.contains("-e"), "{switch}: {why}");
            assert!(out.stdout.is_empty(), "{switch}");
        }
    }

    #[test]
    fn explain_names_each_choice_on_the_error_output_and_leaves_the_report_as_it_is() {
        let dir = Dir::new("explain");
        dir.write("words.txt", "alpha beta\ngamma 42\n");
        let plain = trex_in(&dir.0, &["alpha", "words.txt"]);
        let explained = trex_in(&dir.0, &["--explain", "alpha", "words.txt"]);
        assert_eq!(String::from_utf8_lossy(&plain.stdout).replace("\r\n", "\n"), "alpha beta\n");
        assert!(explained.stdout == plain.stdout, "--explain leaves the report as it is");
        assert_eq!(explained.status.code(), plain.status.code());
        assert_eq!(String::from_utf8_lossy(&plain.stderr), "", "with no --explain a bare word is named nowhere");
        let said = String::from_utf8_lossy(&explained.stderr);
        assert!(said.contains("trex: read 'alpha' as a TREX pattern: one word matches that whole word, \"alpha\"; for a regular expression, give -P"), "{said}");
        for (switch, pattern, line, kind) in [
            ("-t", "\\N", "gamma 42\n", "a TREX pattern"),
            ("-P", "\\d+", "gamma 42\n", "a regular expression"),
            ("-F", "ha be", "alpha beta\n", "plain text"),
        ] {
            let named = trex_in(&dir.0, &["--explain", switch, pattern, "words.txt"]);
            assert_eq!(String::from_utf8_lossy(&named.stdout).replace("\r\n", "\n"), line);
            let said = String::from_utf8_lossy(&named.stderr);
            assert!(said.contains(&format!("{switch} is given, so each pattern is read as {kind}")), "{said}");
        }
        let listed = trex_in(&dir.0, &["--explain", "--first", "1", "words.txt"]);
        assert_eq!(String::from_utf8_lossy(&listed.stdout).replace("\r\n", "\n"), "alpha beta\n");
        let said = String::from_utf8_lossy(&listed.stderr);
        assert!(said.contains("every operand names a path, so there is no pattern"), "{said}");
    }

    #[test]
    fn spans_is_trex_scan_s_report_for_each_pattern_as_read() {
        let dir = Dir::new("spans");
        dir.write("words.txt", "alpha 42\nbeta 7 gamma\nalpha again\nTAG-12 done\n");
        let code = "code = `[A-Z]{3}-[0-9]{2}`";
        for (scan, spans) in [
            (&["scan", "\\N", "words.txt"][..], &["--spans", "\\N", "words.txt"][..]),
            (&["scan", "\"alpha\"", "words.txt"], &["--spans", "alpha", "words.txt"]),
            (&["scan", "--bytes", "[a-z]+a\\b", "words.txt"], &["--spans", "[a-z]+a\\b", "words.txt"]),
            (&["scan", "--count", "\\N", "words.txt"], &["--spans", "-c", "\\N", "words.txt"]),
            (&["scan", "-v", "\\N", "words.txt"], &["--spans", "-v", "\\N", "words.txt"]),
            (&["scan", "-l", "\\N", "words.txt"], &["--spans", "-l", "\\N", "words.txt"]),
            (&["scan", "--json", "\\N", "words.txt"], &["--spans", "--json", "\\N", "words.txt"]),
            (&["scan", "(?orbit:case \"ALPHA\")", "words.txt"], &["--spans", "-i", "ALPHA", "words.txt"]),
            (&["scan", "--shape", code, "\\{code}", "words.txt"], &["--spans", "--shape", code, "\\{code}", "words.txt"]),
            (&["scan", "-m", "1", "\\N", "words.txt"], &["--spans", "--first", "1", "\\N", "words.txt"]),
        ] {
            same(&dir.0, scan, spans);
        }
        let found = trex_in(&dir.0, &["--spans", "--shape", code, "\\{code}", "words.txt"]);
        assert!(String::from_utf8_lossy(&found.stdout).contains("TAG-12"), "{}", String::from_utf8_lossy(&found.stderr));
        for switch in ["-n", "-b", "-E"] {
            let out = trex_in(&dir.0, &["--spans", switch, "\\N", "words.txt"]);
            assert_eq!(out.status.code(), Some(2), "{switch}");
            let why = String::from_utf8_lossy(&out.stderr);
            assert!(why.contains(switch), "{switch}: {why}");
        }
    }

    #[test]
    fn a_table_flag_is_trex_top_count_by_or_uniq_for_the_pattern_as_read() {
        let dir = Dir::new("tables");
        dir.write("words.txt", "alpha 42\nbeta 7\nalpha 9\ngamma 42\n");
        let pattern = "\\W:k \\N:n";
        for (verb, table) in [
            (&["top", pattern, "${k}", "words.txt"][..], &["--top", "${k}", pattern, "words.txt"][..]),
            (&["count-by", pattern, "${k}", "words.txt"], &["--count-by", "${k}", pattern, "words.txt"]),
            (&["uniq", pattern, "${k}", "words.txt"], &["--uniq", "${k}", pattern, "words.txt"]),
            (&["top", "-n", "1", pattern, "${k}", "words.txt"], &["--top", "${k}", "--first", "1", pattern, "words.txt"]),
            (&["count-by", "--sum", "${n}", pattern, "${k}", "words.txt"], &["--count-by", "${k}", "--sum", "${n}", pattern, "words.txt"]),
        ] {
            same(&dir.0, verb, table);
        }
        for switch in ["-n", "-c", "-v"] {
            let out = trex_in(&dir.0, &["--top", "${k}", switch, pattern, "words.txt"]);
            assert_eq!(out.status.code(), Some(2), "{switch}");
            let why = String::from_utf8_lossy(&out.stderr);
            assert!(why.contains(switch), "{switch}: {why}");
        }
    }

    #[test]
    fn a_switch_that_no_pattern_s_reading_takes_is_refused_by_name() {
        let dir = Dir::new("switch-fit");
        dir.write("words.txt", "alpha 42\n");
        for (words, named) in [
            (&["--spans", "-P", "--shape", "code = `[A-Z]{3}`", "x", "words.txt"][..], "--shape is for a TREX pattern"),
            (&["--spans", "-t", "--decode", "\\N", "words.txt"], "--decode is for a regular expression"),
            (&["--top", "${0}", "-P", "--kind", "k = \\N", "x", "words.txt"], "--kind is for a TREX pattern"),
        ] {
            let out = trex_in(&dir.0, words);
            assert_eq!(out.status.code(), Some(2), "{words:?}");
            let why = String::from_utf8_lossy(&out.stderr);
            assert!(why.contains(named) && why.contains("every pattern here is read as"), "{words:?}: {why}");
            assert!(out.stdout.is_empty(), "{words:?}");
        }
    }

    #[test]
    fn patterns_of_two_readings_find_the_lines_either_finds() {
        let dir = Dir::new("two-readings");
        dir.write("mixed.txt", "a 42\nbbbx\nnone\n");
        let both = ["-e", "\\N", "-e", "[a-z]+x", "mixed.txt"];
        let lines = trex_in(&dir.0, &both);
        assert_eq!(String::from_utf8_lossy(&lines.stdout).replace("\r\n", "\n"), "a 42\nbbbx\n");
        assert_eq!(lines.status.code(), Some(0));
        let only = trex_in(&dir.0, &[&["-o"][..], &both[..]].concat());
        assert_eq!(String::from_utf8_lossy(&only.stdout).replace("\r\n", "\n"), "42\nbbbx\n");
        let counted = trex_in(&dir.0, &[&["-c"][..], &both[..]].concat());
        assert_eq!(String::from_utf8_lossy(&counted.stdout).trim_end(), "2");
        let spans = trex_in(&dir.0, &[&["--spans"][..], &both[..]].concat());
        assert_eq!(spans.status.code(), Some(2), "--spans takes one kind of pattern in a run");
        let why = String::from_utf8_lossy(&spans.stderr);
        assert!(why.contains("'\\N' is a TREX pattern and '[a-z]+x' is a regular expression"), "{why}");
    }

    /// A pattern for another kind of file, here for the members and strings of
    /// structured data, is refused by every command that reads its inputs as
    /// text, where it would find nothing: the one search, a token grep, scan and
    /// its record patterns, a table of matches, redact and rewrite. The error
    /// names that kind of file and the command that lists such a file. A pattern
    /// of words still reads the same file.
    #[test]
    fn a_pattern_for_another_kind_of_file_is_refused_by_every_command_that_reads_text() {
        let dir = Dir::new("layout-refused");
        dir.write("m.json", "{\"user\": {\"age\": 30}}\n");
        let said = "the pattern is for structured data, such as JSON, and the input is read as text; trex tokens lists the contents of such a file";
        for pattern in [r"\{member}{name=age}", r"\{string}", r"@super:member \N"] {
            for args in [
                &["-c", pattern, "m.json"][..],
                &["grep", "-c", "-t", "-e", pattern, "m.json"],
                &["scan", pattern, "m.json"],
                &["scan", "--record-start", pattern, "\"age\"", "m.json"],
                &["count-by", pattern, "${0}", "m.json"],
                &["redact", pattern, "m.json"],
                &["rewrite", pattern, "x", "m.json"],
            ] {
                let out = trex_in(&dir.0, args);
                assert_ne!(out.status.code(), Some(0), "{args:?} is refused");
                let why = String::from_utf8_lossy(&out.stderr);
                assert!(why.contains(said), "{args:?} names the kind of file: {why}");
                assert!(out.stdout.is_empty(), "{args:?}");
            }
        }
        let words = trex_in(&dir.0, &["scan", "\"age\"", "m.json"]);
        assert_eq!(words.status.code(), Some(0), "{}", String::from_utf8_lossy(&words.stderr));
    }

    /// A pattern written as a token pattern, which the token grammar refuses,
    /// is refused with the token grammar's words, where the byte grammar's
    /// reading would search for its text; -P reads it as that search.
    #[test]
    fn a_token_pattern_the_token_grammar_refuses_is_refused_and_not_searched_as_bytes() {
        let dir = Dir::new("token-refused");
        dir.write("t.txt", "see {ticket} here\n");
        let out = trex_in(&dir.0, &["-c", r"\{ticket}", "t.txt"]);
        assert_eq!(out.status.code(), Some(2), "{}", String::from_utf8_lossy(&out.stderr));
        let why = String::from_utf8_lossy(&out.stderr);
        assert!(why.contains(r"unknown name \{ticket}; TREX has no kind or unit of this name") && why.trim_end().ends_with("\nThis is read as a TREX pattern; for a regular expression, give -P or write it /PATTERN/"), "{why}");
        assert!(out.stdout.is_empty());
        let raw = trex_in(&dir.0, &["-c", "-P", r"\{ticket}", "t.txt"]);
        assert_eq!(String::from_utf8_lossy(&raw.stdout), "1\n", "{}", String::from_utf8_lossy(&raw.stderr));
    }
}
