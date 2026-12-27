//! A head, a tail and a range of an input: `trex head`, `trex tail` and
//! `trex lines` listing them, `--head`, `--tail` and `--lines` restricting a
//! scan, a rewrite, a redaction, the rules and a table to them with the
//! input's own offsets and line numbers, and `-f` / `--follow` reading on as
//! a file grows, through truncation and rotation.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

/// How long a test waits for a line that must come, or for quiet where none
/// may; a follower wakes on the operating system's notification or within a
/// second without one.
const WAIT: Duration = Duration::from_secs(30);
const QUIET: Duration = Duration::from_secs(3);

/// A directory of inputs under the temp directory, removed on drop, that
/// commands run inside so their reports name files by their bare names.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("trex/windows-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Dir(dir)
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) -> &Dir {
        std::fs::write(self.0.join(name), text).expect("write input");
        self
    }

    fn append(&self, name: &str, text: impl AsRef<[u8]>) {
        let mut f = std::fs::OpenOptions::new().append(true).open(self.0.join(name)).expect("open to append");
        f.write_all(text.as_ref()).expect("append");
    }

    fn read(&self, name: &str) -> String {
        String::from_utf8_lossy(&self.bytes(name)).into_owned()
    }

    fn bytes(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.0.join(name)).expect("read the file")
    }

    fn trex(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(args)
            .current_dir(&self.0)
            .env_remove("NO_COLOR")
            .output()
            .expect("run trex")
    }

    /// Run with `input` written to the standard input.
    fn trex_stdin(&self, args: &[&str], input: impl AsRef<[u8]>) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(args)
            .current_dir(&self.0)
            .env_remove("NO_COLOR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn trex");
        let mut stdin = child.stdin.take().expect("a piped stdin");
        stdin.write_all(input.as_ref()).expect("write the stream");
        drop(stdin);
        child.wait_with_output().expect("wait for trex")
    }

    /// A command that follows files, its output lines delivered as printed.
    fn follow(&self, args: &[&str]) -> Following {
        let mut child = Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(args)
            .current_dir(&self.0)
            .env_remove("NO_COLOR")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn trex");
        let out = lines_of(child.stdout.take().expect("a piped stdout"));
        let err = lines_of(child.stderr.take().expect("a piped stderr"));
        Following { child, out, err }
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("remove temp dir");
    }
}

/// The lines of a child's output, delivered as it prints them.
fn lines_of(stream: impl std::io::Read + Send + 'static) -> Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines() {
            match line {
                Ok(text) => {
                    if let Err(e) = tx.send(text) {
                        eprintln!("the test stopped listening: {e}");
                        break;
                    }
                }
                Err(e) => {
                    eprintln!("the output ended: {e}");
                    break;
                }
            }
        }
    });
    rx
}

/// A running follow, killed when the test is done with it.
struct Following {
    child: Child,
    out: Receiver<String>,
    err: Receiver<String>,
}

impl Following {
    #[track_caller]
    fn line(&self) -> String {
        self.out.recv_timeout(WAIT).expect("a line the follow must print")
    }

    fn note(&self) -> String {
        self.err.recv_timeout(WAIT).expect("a note the follow must write")
    }

    fn quiet(&self) {
        match self.out.recv_timeout(QUIET) {
            Ok(line) => panic!("printed {line:?} before a line of it had ended"),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => panic!("the follow's output ended"),
        }
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        if let Err(e) = self.child.kill() {
            eprintln!("the follow had already ended: {e}");
        }
        if let Err(e) = self.child.wait() {
            eprintln!("cannot wait for the follow: {e}");
        }
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n")
}

/// Five lines, each a word and a number; the line starts are 0, 6, 12, 20
/// and 27, and the input is 34 bytes long.
const FIVE: &str = "one 1\ntwo 2\nthree 3\nfour 4\nfive 5\n";

#[test]
fn head_tail_and_lines_print_what_they_select() {
    let dir = Dir::new("list");
    dir.write("f.txt", FIVE);
    assert_eq!(stdout(&dir.trex(&["head", "2", "f.txt"])), "one 1\ntwo 2\n");
    assert_eq!(stdout(&dir.trex(&["tail", "2", "f.txt"])), "four 4\nfive 5\n");
    assert_eq!(stdout(&dir.trex(&["tail", "-2", "f.txt"])), "four 4\nfive 5\n");
    assert_eq!(stdout(&dir.trex(&["lines", "2..3", "f.txt"])), "two 2\nthree 3\n");
    assert_eq!(stdout(&dir.trex(&["lines", "4..", "f.txt"])), "four 4\nfive 5\n");
    assert_eq!(stdout(&dir.trex(&["head", "--lines", "..2", "f.txt"])), "one 1\ntwo 2\n");
    assert_eq!(stdout(&dir.trex(&["tail", "9", "f.txt"])), FIVE);
    // Numbered, a tail's lines carry the file's own numbers.
    let out = dir.trex(&["tail", "2", "-n", "f.txt", "--color", "never"]);
    assert_eq!(stdout(&out), "4:four 4\n5:five 5\n");
    let out = dir.trex(&["lines", "2..3", "-n", "f.txt", "--color", "never"]);
    assert_eq!(stdout(&out), "2:two 2\n3:three 3\n");
    // A last line with no newline is printed as the file holds it.
    dir.write("g.txt", "x\ny");
    assert_eq!(stdout(&dir.trex(&["tail", "1", "g.txt"])), "y");
}

#[test]
fn several_inputs_are_headed_and_the_standard_input_is_read() {
    let dir = Dir::new("heads");
    dir.write("a.txt", "a1\na2\n").write("b.txt", "b1\nb2\n");
    let out = dir.trex(&["head", "1", "a.txt", "b.txt", "--color", "never"]);
    assert_eq!(stdout(&out), "==> a.txt <==\na1\n\n==> b.txt <==\nb1\n");
    let out = dir.trex_stdin(&["tail", "2"], "s1\ns2\ns3\ns4\n");
    assert_eq!(stdout(&out), "s3\ns4\n");
    let out = dir.trex_stdin(&["head", "1", "-n", "--color", "never"], "s1\ns2\n");
    assert_eq!(stdout(&out), "1:s1\n");
}

/// A run writing to a file holds every line it printed there, many blocks of
/// output and what it still held as it ended: a numbered listing, a listing as
/// the file holds it, and a scan's report.
#[test]
fn a_run_into_a_file_holds_every_line_it_printed() {
    let dir = Dir::new("into-a-file");
    let text: String = (1..=30_000).map(|n| format!("line {n}\n")).collect();
    dir.write("many.txt", &text);
    let numbered: String = (1..=30_000).map(|n| format!("{n}:line {n}\n")).collect();
    let into_a_file = |args: &[&str]| -> String {
        let file = std::fs::File::create(dir.0.join("out.txt")).expect("the output file can be made");
        let done = Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(args)
            .current_dir(&dir.0)
            .env_remove("NO_COLOR")
            .stdin(Stdio::null())
            .stdout(file)
            .output()
            .expect("run trex");
        assert!(done.status.success(), "{args:?}: {}", stderr(&done));
        dir.read("out.txt")
    };
    assert_eq!(into_a_file(&["lines", "1..", "-n", "many.txt", "--color", "never"]), numbered);
    assert_eq!(into_a_file(&["head", "30000", "many.txt"]), text);
    let report = into_a_file(&["scan", "\"line\"", "many.txt", "--color", "never"]);
    assert_eq!(report.lines().count(), 30_000);
    assert!(report.lines().all(|line| line.ends_with("] \"line\"")), "each line reports one match");
    assert_eq!(report, stdout(&dir.trex(&["scan", "\"line\"", "many.txt", "--color", "never"])));
}

/// A listing that refuses a file between two it prints, its standard output
/// and its standard error going to one file, holds the refusal where the run
/// came to it: after the lines printed before it and before those after it.
#[test]
fn a_refusal_in_one_file_with_the_listing_comes_where_the_run_came_to_it() {
    let dir = Dir::new("one-file");
    dir.write("a.txt", "a1\na2\n").write("bin.dat", b"x\0y\n").write("c.txt", "c1\nc2\n");
    let file = std::fs::File::create(dir.0.join("both.txt")).expect("the output file can be made");
    let errors = file.try_clone().expect("the file's handle can be shared");
    let done = Command::new(env!("CARGO_BIN_EXE_trex"))
        .args(["head", "1", "-n", "a.txt", "bin.dat", "c.txt", "--color", "never"])
        .current_dir(&dir.0)
        .env_remove("NO_COLOR")
        .stdin(Stdio::null())
        .stdout(file)
        .stderr(errors)
        .status()
        .expect("run trex");
    assert_eq!(done.code(), Some(1), "a refused input fails the run");
    assert_eq!(
        dir.read("both.txt"),
        "==> a.txt <==\n1:a1\ntrex: bin.dat holds a NUL byte and is binary; --binary prints it\n\n==> c.txt <==\n1:c1\n"
    );
}

#[test]
fn a_record_unit_selects_whole_records() {
    let dir = Dir::new("records");
    dir.write("p.txt", "a one\na two\n\nb one\n\nc one\nc two\n");
    assert_eq!(stdout(&dir.trex(&["head", "1", "p.txt", "--record", "paragraph"])), "a one\na two\n");
    assert_eq!(stdout(&dir.trex(&["tail", "1", "p.txt", "--record", "paragraph"])), "c one\nc two\n");
    let out = dir.trex(&["tail", "1", "-n", "p.txt", "--record", "paragraph", "--color", "never"]);
    assert_eq!(stdout(&out), "6:c one\n7:c two\n");
}

#[test]
fn the_entry_unit_selects_a_logs_entries_and_the_lines_of_other_text() {
    let dir = Dir::new("entries");
    let mut log = String::from("=== container log ===\n");
    for i in 0..30 {
        log.push_str(&format!("2015-10-17 16:52:{:02},{:03} INFO [main] Task {i} started\n", i / 3, (i % 3) * 300));
        if i % 7 == 0 {
            log.push_str("java.io.IOException: retry\n\tat org.example.Task.run(Task.java:42)\n");
        }
    }
    dir.write("container.log", &log).write("f.txt", FIVE);
    // The banner line is a record of its own, and an entry runs over the
    // trace below its stamped line.
    let first = "=== container log ===\n2015-10-17 16:52:00,000 INFO [main] Task 0 started\njava.io.IOException: retry\n\tat org.example.Task.run(Task.java:42)\n";
    assert_eq!(stdout(&dir.trex(&["head", "2", "container.log", "--record", "entry"])), first);
    let last = "2015-10-17 16:52:09,300 INFO [main] Task 28 started\njava.io.IOException: retry\n\tat org.example.Task.run(Task.java:42)\n2015-10-17 16:52:09,600 INFO [main] Task 29 started\n";
    assert_eq!(stdout(&dir.trex(&["tail", "2", "container.log", "--record", "entry"])), last);
    // A window counts lines where no unit is named, and other text keeps
    // its lines under the entry unit.
    assert_eq!(
        stdout(&dir.trex(&["head", "2", "container.log"])),
        "=== container log ===\n2015-10-17 16:52:00,000 INFO [main] Task 0 started\n"
    );
    assert_eq!(stdout(&dir.trex(&["head", "2", "f.txt", "--record", "entry"])), "one 1\ntwo 2\n");
}

#[test]
fn a_restricted_scan_reports_the_input_s_own_offsets_and_lines() {
    let dir = Dir::new("scan");
    dir.write("f.txt", FIVE);
    let out = dir.trex(&["scan", "\\N", "f.txt", "--tail", "2", "--color", "never"]);
    assert_eq!(stdout(&out), "[25..26] \"4\"\n[32..33] \"5\"\n");
    let out = dir.trex(&["scan", "\\N", "f.txt", "--lines", "2..3", "-H", "--color", "never"]);
    assert_eq!(stdout(&out), "f.txt:2:5: \"2\"\nf.txt:3:7: \"3\"\n");
    let out = dir.trex(&["scan", "\\N", "f.txt", "--tail", "1", "-H", "--color", "never"]);
    assert_eq!(stdout(&out), "f.txt:5:6: \"5\"\n");
    let out = dir.trex(&["scan", "\\N", "f.txt", "--head", "3", "--count"]);
    assert_eq!(stdout(&out), "3\n");
    let out = dir.trex(&["scan", "\\N", "f.txt", "--tail", "1", "-H", "--json"]);
    let json = stdout(&out);
    assert!(json.contains("\"line\":5") && json.contains("\"start\":32"), "{json}");
    let out = dir.trex(&["scan", "\\N", "f.txt", "--tail", "1", "--format", "${line}:${start} ${0}"]);
    assert_eq!(stdout(&out), "5:32 5\n");
    let out = dir.trex(&["scan", "\\N", "--text", "a 1\nb 2\nc 3\n", "--tail", "1", "--color", "never"]);
    assert_eq!(stdout(&out), "[10..11] \"3\"\n");
    let out = dir.trex_stdin(&["scan", "\\N", "--head", "2", "--color", "never"], "a 1\nb 2\nc 3\n");
    assert_eq!(stdout(&out), "[2..3] \"1\"\n[6..7] \"2\"\n");
}

#[test]
fn a_match_counts_only_when_it_is_wholly_inside_the_window() {
    let dir = Dir::new("edges");
    dir.write("c.txt", "call(a,\nb)\nnext(c)\n");
    let whole = stdout(&dir.trex(&["scan", "\\W\\B(.*)", "c.txt", "--count-matches"]));
    assert_eq!(whole, "2\n");
    let out = dir.trex(&["scan", "\\W\\B(.*)", "c.txt", "--lines", "2..", "--color", "never"]);
    assert_eq!(stdout(&out), "[11..18] \"next(c)\"\n");
}

#[test]
fn a_restricted_rewrite_prints_its_window_and_edits_only_it_in_place() {
    let dir = Dir::new("rewrite");
    dir.write("f.txt", FIVE).write("g.txt", FIVE);
    let out = dir.trex(&["rewrite", "\\N:n", "<${n}>", "f.txt", "--tail", "1"]);
    assert_eq!(stdout(&out), "five <5>\n");
    let out = dir.trex(&["rewrite", "\\N:n", "<${n}>", "g.txt", "--in-place", "--lines", "2..2"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(dir.read("g.txt"), "one 1\ntwo <2>\nthree 3\nfour 4\nfive 5\n");
    let out = dir.trex(&["rewrite", "\\N:n", "<${n}>", "f.txt", "--dry-run", "--head", "1"]);
    let diff = stdout(&out);
    assert!(diff.contains("-one 1") && diff.contains("+one <1>"), "{diff}");
    assert!(!diff.contains("<2>") && !diff.contains("<5>"), "{diff}");
    // Printed, a redaction prints its window alone, so nothing outside it
    // reaches the output unredacted.
    let out = dir.trex(&["redact", "\\N", "f.txt", "--head", "1"]);
    assert_eq!(stdout(&out), "one *\n");
    let out = dir.trex(&["redact", "\\N", "g.txt", "--in-place", "--tail", "1"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(dir.read("g.txt"), "one 1\ntwo <2>\nthree 3\nfour 4\nfive *\n");
}

/// `text` behind a byte order mark: `mark`, then `text` in the encoding the
/// mark declares.
fn marked(mark: &[u8], text: &str) -> Vec<u8> {
    let body: Vec<u8> = match mark {
        [0xEF, 0xBB, 0xBF] => text.as_bytes().to_vec(),
        [0xFF, 0xFE] => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        [0xFE, 0xFF] => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        [0xFF, 0xFE, 0, 0] => text.chars().flat_map(|c| u32::from(c).to_le_bytes()).collect(),
        other => panic!("{other:02X?} is not a mark these tests write"),
    };
    [mark, body.as_slice()].concat()
}

/// The marks a marked input is written under: UTF-8, UTF-16 either way
/// round, and UTF-32.
const MARKS: [&[u8]; 4] = [&[0xEF, 0xBB, 0xBF], &[0xFF, 0xFE], &[0xFE, 0xFF], &[0xFF, 0xFE, 0, 0]];

#[test]
fn a_marked_file_is_read_at_the_places_its_text_holds_unmarked() {
    let dir = Dir::new("marked");
    dir.write("f.txt", FIVE);
    let names = ["u8.txt", "le16.txt", "be16.txt", "le32.txt"];
    for (name, mark) in names.into_iter().zip(MARKS) {
        dir.write(name, marked(mark, FIVE));
    }
    // `F` stands for the file each command reads.
    let commands: [&[&str]; 12] = [
        &["head", "2", "F"],
        &["tail", "2", "F"],
        &["lines", "2..3", "F"],
        &["tail", "2", "-n", "F", "--color", "never"],
        &["lines", "4..", "-n", "F", "--color", "never"],
        &["scan", "\\N", "F", "--tail", "2", "--color", "never"],
        &["scan", "\\N", "F", "--lines", "2..3", "--format", "${line}:${start}..${end} ${0}"],
        &["scan", "\\N", "F", "--tail", "1", "--format", "${line}:${start}..${end} ${0}"],
        &["scan", "\\N", "F", "--head", "3", "--count"],
        &["rewrite", "\\N:n", "<${n}>", "F", "--tail", "1"],
        &["rewrite", "\\N:n", "<${n}>", "F", "--dry-run", "--lines", "2..2"],
        &["redact", "\\N", "F", "--head", "1"],
    ];
    for command in commands {
        let run = |file: &str| {
            let args: Vec<&str> = command.iter().map(|a| if *a == "F" { file } else { *a }).collect();
            let out = dir.trex(&args);
            assert!(out.status.success(), "{args:?}: {}", stderr(&out));
            stdout(&out)
        };
        let want = run("f.txt");
        assert!(!want.is_empty(), "{command:?} prints nothing");
        for name in names {
            // A diff names its file, which is the one difference allowed.
            assert_eq!(run(name).replace(name, "f.txt"), want, "{command:?} on {name}");
        }
    }
    // A window edited in place is written back in the file's own encoding,
    // behind its own mark, every byte outside the window as it was.
    for (name, mark) in names.into_iter().zip(MARKS) {
        let out = dir.trex(&["rewrite", "\\N:n", "<${n}>", name, "--in-place", "--tail", "1"]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(dir.bytes(name), marked(mark, "one 1\ntwo 2\nthree 3\nfour 4\nfive <5>\n"), "{name}");
        let out = dir.trex(&["redact", "\\N", name, "--in-place", "--head", "1"]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(dir.bytes(name), marked(mark, "one *\ntwo 2\nthree 3\nfour 4\nfive <5>\n"), "{name}");
    }
    // Read from the standard input, a marked stream holds the same lines.
    for mark in MARKS {
        let stream = marked(mark, FIVE);
        assert_eq!(stdout(&dir.trex_stdin(&["head", "1"], &stream)), "one 1\n", "{mark:02X?}");
        let out = dir.trex_stdin(&["tail", "2", "-n", "--color", "never"], &stream);
        assert_eq!(stdout(&out), "4:four 4\n5:five 5\n", "{mark:02X?}");
        let out = dir.trex_stdin(&["scan", "\\N", "--tail", "1", "--color", "never"], &stream);
        assert_eq!(stdout(&out), "[32..33] \"5\"\n", "{mark:02X?}");
    }
}

/// A marked stream scanned with no window, which streams the text after a
/// UTF-8 mark and reads the stream whole behind a wider one, reports the
/// places the same text holds in a file, and a mark alone holds no token.
#[test]
fn a_marked_stream_is_scanned_at_the_places_its_text_holds() {
    let dir = Dir::new("marked-stream");
    dir.write("f.txt", FIVE);
    let format = "${line}:${col}:${start}..${end} ${0}";
    let want = stdout(&dir.trex(&["scan", "\\N", "f.txt", "--format", format]));
    assert_eq!(want.lines().count(), 5, "{want}");
    for mark in MARKS {
        let out = dir.trex_stdin(&["scan", "\\N", "--format", format], marked(mark, FIVE));
        assert!(out.status.success(), "{mark:02X?}: {}", stderr(&out));
        assert_eq!(stdout(&out), want, "{mark:02X?}");
        let out = dir.trex_stdin(&["scan", ".", "--format", "${start}..${end}"], mark);
        assert_eq!(stdout(&out), "", "{mark:02X?} alone");
    }
}

/// An empty file has no lines, so no form lists one and a count is 0, while
/// a file holding one newline has one blank line in every form.
#[test]
fn an_empty_file_has_no_lines_and_a_newline_has_one() {
    let dir = Dir::new("empty");
    dir.write("e.txt", "").write("n.txt", "\n");
    for (name, listed, count, numbered) in [("e.txt", "", "0\n", ""), ("n.txt", "\n", "1\n", "1:\n")] {
        let run = |args: &[&str]| stdout(&dir.trex(args));
        assert_eq!(run(&["scan", "\"x\"", name, "-v", "--color", "never"]), listed, "{name}");
        assert_eq!(run(&["scan", "\"x\"", name, "-v", "--count"]), count, "{name}");
        assert_eq!(run(&["scan", "\"x\"", name, "--passthru", "--color", "never"]), listed, "{name}");
        assert_eq!(run(&["head", "3", name]), listed, "{name}");
        assert_eq!(run(&["tail", "3", "-n", name, "--color", "never"]), numbered, "{name}");
    }
}

#[test]
fn rules_and_tables_read_the_window_at_the_input_s_own_lines() {
    let dir = Dir::new("rules");
    dir.write("rules.trex", "rule todo note \"a TODO left\" = \"TODO\"\n");
    dir.write("app.conf", "TODO one\nfine\nTODO two\n");
    let out = dir.trex(&["scan", "--rules", "rules.trex", "app.conf", "--tail", "1", "--color", "never"]);
    assert_eq!(stdout(&out), "app.conf:3:1: note: a TODO left [todo]\n");
    dir.write("f.txt", FIVE);
    let out = dir.trex(&["count-by", "\\W:w \\N", "${line}", "f.txt", "--lines", "2..3", "--json"]);
    assert_eq!(stdout(&out), "[{\"key\":\"2\",\"count\":1},{\"key\":\"3\",\"count\":1}]\n");
    let out = dir.trex(&["templates", "f.txt", "--head", "2", "--json"]);
    assert!(stdout(&out).contains("\"count\":2"), "{}", stdout(&out));
}

/// A table of more matches than are counted in order is counted across the cores,
/// and each key still reads its own match's place: its line under a window, its
/// member's name in a set of patterns, and the end of its longest reading.
#[test]
fn a_table_counted_across_the_cores_keys_each_match_by_its_own_place() {
    let dir = Dir::new("table across the cores");
    let lines = 60_000;
    let text: String = (1..=lines).map(|n| if n % 2 == 0 { format!("a b {n}\n") } else { format!("a c {n}\n") }).collect();
    dir.write("f.txt", &text);
    dir.write("rules.trex", "let even = \"a\" \"b\" \\N\nlet odd = \"a\" \"c\" \\N\n");
    let in_order = |mut keys: Vec<String>| {
        keys.sort();
        keys.iter().map(|key| format!("{key}\n")).collect::<String>()
    };
    let out = dir.trex(&["uniq", "\\W \\W \\N", "${line}", "f.txt", "--lines", "3.."]);
    assert_eq!(stdout(&out), in_order((3..=lines).map(|n| n.to_string()).collect()), "the window's own line numbers: {}", stderr(&out));
    let out = dir.trex(&["uniq", "--patterns", "rules.trex", "${pattern}:${line}", "f.txt"]);
    let members = (1..=lines).map(|n| format!("{}:{n}", if n % 2 == 0 { "even" } else { "odd" })).collect();
    assert_eq!(stdout(&out), in_order(members), "each match's member: {}", stderr(&out));
    let out = dir.trex(&["uniq", "\"a\" | \"a\" \"b\"", "${line}:${0:longest}", "f.txt"]);
    let longest = (1..=lines).map(|n| format!("{n}:{}", if n % 2 == 0 { "a b" } else { "a" })).collect();
    assert_eq!(stdout(&out), in_order(longest), "each match's longest reading: {}", stderr(&out));
}

/// The corpus TREX_CORPUS names, else the one under target/corpus, where
/// tools/fetch_corpus.py fetches it.
fn corpus() -> PathBuf {
    std::env::var_os("TREX_CORPUS").map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"), PathBuf::from)
}

/// Every file under `dir`, in the order of their paths.
fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|entry| entry.unwrap_or_else(|e| panic!("read an entry of {}: {e}", dir.display())).path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The parts of a window two ways of reading it must agree on: its bytes, where
/// they begin in the input, and how many lines come before them where both
/// ways counted those.
fn same_window(a: &trex::window::Window, b: &trex::window::Window) -> bool {
    a.bytes == b.bytes && a.byte_base == b.byte_base && (a.line_base.is_none() || b.line_base.is_none() || a.line_base == b.line_base)
}

/// The readings the line commands make agree over the corpus's files, as
/// examples/what_the_line_commands_save.rs checks them before it times them.
/// Over each file of up to 16 MB whose opening declares no mark, a head, a tail,
/// a numbered tail and ten lines from the middle read from the disk are the
/// windows cut from the file's bytes and read through its lattice. Over each such
/// file that holds no NUL byte, a count-by table counted through `tally_in` is
/// the table counted match by match, and the line feeds place every match of a
/// pattern where the line index places it. The corpus's oracle tables and its
/// tools are not among the files.
#[test]
fn the_readings_the_line_commands_make_agree_over_the_corpus() {
    use trex::window::{Asked, Select};
    let corpus = corpus();
    assert!(corpus.is_dir(), "{} holds no corpus; run `python tools/fetch_corpus.py`", corpus.display());
    let mut files = Vec::new();
    files_under(&corpus, &mut files);
    let line = trex::records::RecordUnit::Line;
    let counted = trex::parse(r"\W:k \N:n").expect("the count-by's pattern parses");
    let columns = trex::aggregate::columns(&[(trex::typed::Agg::Sum, "n".to_string())], &counted.capture_kinds(), trex::typed::Percentile::Nearest)
        .expect("n sums");
    let keyed = trex::parse(r"\W:k \W:v").expect("the placed pattern parses");
    let (mut windows, mut binary, mut tables, mut placed) = (0usize, 0usize, 0usize, 0usize);
    for path in files {
        let rel = path.strip_prefix(&corpus).expect("a file under the corpus");
        if rel.starts_with("oracle") || rel.starts_with("tools") {
            continue;
        }
        let len = std::fs::metadata(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).len();
        if len > 16 << 20 {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if trex::encoding::Encoding::declared(&bytes).1 != 0 {
            continue;
        }
        let held = trex::lattice::Input::new(&bytes);
        let lines = trex::byte_simd::count_byte(&bytes, b'\n');
        let middle = Select::Range { from: Some(lines / 2 + 1), to: Some(lines / 2 + 10) };
        for (name, select, numbers) in [
            ("head 10", Select::Head(10), false),
            ("tail 10", Select::Tail(10), false),
            ("tail 10, numbered", Select::Tail(10), true),
            ("10 lines in the middle", middle, false),
        ] {
            let disk = trex::window::read_file(&path, select, &line, Asked { numbers, ..Asked::default() })
                .unwrap_or_else(|e| panic!("{}: {name}: {e}", path.display()));
            let place = |w: &trex::window::Window| (w.bytes.len(), w.byte_base, w.line_base);
            let cut = trex::window::window_of(&bytes, select, &line).unwrap_or_else(|e| panic!("{}: {name}: {e}", path.display()));
            assert!(same_window(&cut, &disk), "{}: {name}: the bytes' window {:?} is not the disk's {:?}", path.display(), place(&cut), place(&disk));
            let through = trex::window::window_in(&held, select, &line).unwrap_or_else(|e| panic!("{}: {name}: {e}", path.display()));
            assert!(same_window(&through, &disk), "{}: {name}: the lattice's window {:?} is not the disk's {:?}", path.display(), place(&through), place(&disk));
            windows += 1;
        }
        if bytes.contains(&0) {
            binary += 1;
            continue;
        }
        let matches = trex::captures(&counted, &bytes, &trex::scan(&counted, &bytes));
        let key = |m: &trex::Match| m.group("k", &bytes).expect("every match of the pattern binds k").to_vec();
        let mut in_order = trex::aggregate::Table::new(columns.clone());
        for m in &matches {
            in_order.add(key(m), m, &bytes);
        }
        let mut in_runs = trex::aggregate::Table::new(columns.clone());
        in_runs.tally_in(&held, &matches, |_k, m| key(m));
        assert_eq!(
            format!("{:?}", in_runs.rows(trex::aggregate::Order::Key)),
            format!("{:?}", in_order.rows(trex::aggregate::Order::Key)),
            "{}: the table of {} matches counted through tally_in",
            path.display(),
            matches.len()
        );
        tables += 1;
        let index = trex::files::LineIndex::new(&bytes);
        let pyramid = trex::lattice::Pyramid::<trex::lattice::Feeds>::of(&bytes);
        let feeds = trex::lattice::Lines::new(&bytes, &pyramid);
        for m in trex::captures(&keyed, &bytes, &trex::scan(&keyed, &bytes)) {
            assert_eq!(feeds.line_col(m.start), index.line_col(&bytes, m.start), "{}: the place of the match at byte {}", path.display(), m.start);
            placed += 1;
        }
    }
    assert!(windows >= 4 * 5_000 && binary >= 100 && tables >= 5_000 && placed >= 100_000, "{windows} windows, {binary} files with a NUL byte, {tables} tables, {placed} matches placed");
}

#[test]
fn what_cannot_be_followed_is_refused_with_the_reason() {
    let dir = Dir::new("refused");
    dir.write("f.txt", FIVE);
    let out = dir.trex(&["head", "3", "-f", "f.txt"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("ends before the file does"), "{}", stderr(&out));
    let out = dir.trex(&["scan", "\\N", "f.txt", "--head", "3", "--follow"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--follow reads on as a file grows"), "{}", stderr(&out));
    let out = dir.trex(&["scan", "\\N", "f.txt", "--follow", "--count"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("a followed file never ends"), "{}", stderr(&out));
    let out = dir.trex_stdin(&["tail", "3", "-f"], "a\n");
    assert!(!out.status.success());
    assert!(stderr(&out).contains("follows a file by name"), "{}", stderr(&out));
    let out = dir.trex(&["scan", "\\N", ".", "--index", "--tail", "2"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--index summarizes whole files"), "{}", stderr(&out));
}

#[test]
fn tail_follows_appends_truncation_and_rotation() {
    let dir = Dir::new("tail-f");
    dir.write("app.log", "a 1\nb 2\n");
    let f = dir.follow(&["tail", "1", "-f", "app.log"]);
    assert_eq!(f.line(), "b 2");
    dir.append("app.log", "c 3\n");
    assert_eq!(f.line(), "c 3");
    dir.write("app.log", "d 4\n");
    assert!(f.note().contains("app.log: truncated"));
    assert_eq!(f.line(), "d 4");
    std::fs::rename(dir.0.join("app.log"), dir.0.join("app.log.1")).expect("rotate the log");
    dir.write("app.log", "e 5\n");
    let note = f.note();
    assert!(note.contains("app.log: replaced") || note.contains("app.log: removed"), "{note}");
    assert_eq!(f.line(), "e 5");
}

#[test]
fn a_numbered_tail_numbers_each_line_once_it_ends() {
    let dir = Dir::new("tail-n");
    dir.write("app.log", "x\ny\n");
    let f = dir.follow(&["tail", "1", "-n", "-f", "app.log", "--color", "never"]);
    assert_eq!(f.line(), "2:y");
    dir.append("app.log", "z\n");
    assert_eq!(f.line(), "3:z");
    dir.append("app.log", "w");
    f.quiet();
    dir.append("app.log", "\n");
    assert_eq!(f.line(), "4:w");
}

#[test]
fn a_followed_scan_prints_each_match_at_the_file_s_own_place() {
    let dir = Dir::new("scan-f");
    dir.write("app.log", "a 1\n");
    let f = dir.follow(&["scan", "\\N", "app.log", "--tail", "1", "--follow", "-H", "--color", "never"]);
    assert_eq!(f.line(), "app.log:1:3: \"1\"");
    dir.append("app.log", "b 22\n");
    assert_eq!(f.line(), "app.log:2:3: \"22\"");
    let g = dir.follow(&["scan", "\\N", "app.log", "--follow", "--json"]);
    assert_eq!(g.line(), "{\"start\":2,\"end\":3,\"text\":\"1\",\"captures\":{}}");
    assert_eq!(g.line(), "{\"start\":6,\"end\":8,\"text\":\"22\",\"captures\":{}}");
}

/// The mark a file opens with says how its text is read, also where the file
/// was still empty when the follow began, and a code unit that the end of the
/// file cuts is read whole once the rest of it arrives.
#[test]
fn a_followed_file_is_read_in_the_encoding_its_mark_declares() {
    let marked = |text: &str| -> Vec<u8> { std::iter::once(0xFEFF).chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect() };
    let at = |start: usize, text: &str| format!("{{\"start\":{start},\"end\":{},\"text\":\"{text}\",\"captures\":{{}}}}", start + text.len());
    let dir = Dir::new("utf16-f");
    dir.write("new.log", "");
    let f = dir.follow(&["scan", "\\N", "new.log", "--follow", "--json"]);
    let g = dir.follow(&["tail", "5", "-n", "-f", "new.log", "--color", "never"]);
    f.quiet();
    dir.append("new.log", marked("code 41 \u{1F600}\r\n"));
    assert_eq!(f.line(), at(5, "41"));
    assert_eq!(g.line(), "1:code 41 \u{1F600}");

    let text = marked("code 41\ncode 42\n");
    let (first, rest) = text.split_at(text.len() - 3);
    dir.write("cut.log", first);
    let f = dir.follow(&["scan", "\\N", "cut.log", "--follow", "--json"]);
    assert_eq!(f.line(), at(5, "41"));
    dir.append("cut.log", rest);
    assert_eq!(f.line(), at(13, "42"));
}

#[test]
fn a_followed_raw_search_reads_the_file_s_own_bytes() {
    let at = |start: usize| format!("{{\"start\":{start},\"end\":{},\"text\":\"rror\",\"captures\":{{}}}}", start + 4);
    let dir = Dir::new("bytes-f");
    dir.write("app.log", "\u{feff}a rror\n");
    let f = dir.follow(&["scan", "--bytes", "rror", "app.log", "--follow", "--json"]);
    assert_eq!(f.line(), at(5));
    dir.append("app.log", "b rror\n");
    assert_eq!(f.line(), at(12));
    // The file under the name is read from its first byte, its mark among
    // the bytes.
    dir.write("app.log", "\u{feff}rror\n");
    assert!(f.note().contains("app.log: truncated"));
    assert_eq!(f.line(), at(3));
}

#[test]
fn a_followed_raw_search_reports_each_line_as_it_ends() {
    let dir = Dir::new("bytes-lines-f");
    dir.write("app.log", "x\n");
    let f = dir.follow(&["scan", "--bytes", "\\bb\\b", "app.log", "--follow", "--format", "${start}"]);
    let g = dir.follow(&["scan", "--bytes", "(?=b)b$", "app.log", "--follow", "--format", "${start}"]);
    let h = dir.follow(&["rewrite", "b", "#", "--bytes", "app.log", "--follow"]);
    assert_eq!(h.line(), "x");
    dir.append("app.log", "b\n");
    assert_eq!(f.line(), "2");
    assert_eq!(g.line(), "2");
    assert_eq!(h.line(), "#");
    dir.append("app.log", "c\n");
    assert_eq!(h.line(), "c");
}

/// A span's match is reported once no later byte can change it: at the next
/// line where the span keeps to a line, and at its first end where it is lazy.
#[test]
fn a_followed_span_reports_a_match_once_it_is_final() {
    let dir = Dir::new("span-f");
    dir.write("app.log", "x\n");
    let f = dir.follow(&["scan", "\\{bytes:(?-s)a.*}", "app.log", "--follow", "--format", "${start}"]);
    let g = dir.follow(&["scan", "\"a\" \\{bytes:.*?} \"z\"", "app.log", "--follow", "--format", "${start}"]);
    let h = dir.follow(&["rewrite", "\\{bytes:(?-s)a.*}", "#", "app.log", "--follow"]);
    dir.append("app.log", "a 1\nb 2\n");
    assert_eq!(f.line(), "2");
    assert_eq!(h.line(), "x");
    assert_eq!(h.line(), "#");
    dir.append("app.log", "z\nc\n");
    assert_eq!(g.line(), "2");
}

/// A rule file of raw searches and a set beside a span follow as one pattern does.
#[test]
fn a_followed_set_holds_a_raw_search_or_a_span() {
    let dir = Dir::new("set-f");
    dir.write("app.log", "a 1\n").write("r.trex", "rule stray note \"m\" = rr\n");
    let f = dir.follow(&["scan", "--bytes", "--rules", "r.trex", "app.log", "--follow", "--format", "${start}"]);
    let g = dir.follow(&["scan", "-e", "\\{bytes:\\d}", "-e", "\\W", "app.log", "--follow", "--format", "${start}"]);
    dir.append("app.log", "err\nb\n");
    assert_eq!(f.line(), "5");
    assert_eq!(g.line(), "0");
    assert_eq!(g.line(), "2");
    assert_eq!(g.line(), "4");
}

#[test]
fn a_span_beside_a_token_assertion_refuses_to_follow() {
    let dir = Dir::new("span-refused");
    dir.write("app.log", "a 1\n");
    let out = dir.trex(&["scan", "\\{bytes:a} ~>2(\\N)", "app.log", "--follow"]);
    let said = "trex scan: a condition on the text around a match needs the whole input, and a followed file has no end; run it without --follow";
    assert!(stderr(&out).contains(said), "{}", stderr(&out));
}

#[test]
fn a_truncated_file_starts_its_count_again_unless_keep_count_keeps_it() {
    let dir = Dir::new("keep-count");
    dir.write("a.log", "x 11\n").write("b.log", "none\n").write("r.trex", "rule num note \"n\" = \\N\n");
    // b.log, with no match yet, keeps each follow going once a.log has
    // given its one match.
    let f = dir.follow(&["scan", "\\N", "a.log", "b.log", "--follow", "-m", "1", "--color", "never"]);
    assert_eq!(f.line(), "a.log:1:3: \"11\"");
    dir.write("a.log", "y 2\n");
    assert!(f.note().contains("a.log: truncated"));
    // The file under the name is a new input, and may give its own match.
    assert_eq!(f.line(), "a.log:1:3: \"2\"");
    let r = dir.follow(&["scan", "--rules", "r.trex", "a.log", "b.log", "--follow", "-m", "1", "--color", "never"]);
    assert_eq!(r.line(), "a.log:1:3: note: n [num]");
    dir.write("a.log", "z\n");
    assert!(r.note().contains("a.log: truncated"));
    dir.append("a.log", "w 3\n");
    assert_eq!(r.line(), "a.log:2:3: note: n [num]");

    dir.write("a.log", "x 11\n");
    let g = dir.follow(&["scan", "\\N", "a.log", "b.log", "--follow", "-m", "1", "--keep-count", "--color", "never"]);
    assert_eq!(g.line(), "a.log:1:3: \"11\"");
    dir.write("a.log", "y 2\n");
    assert!(g.note().contains("a.log: truncated"));
    g.quiet();
    // b.log's one match is all the follow has left to give.
    dir.append("b.log", "z 3\n");
    assert_eq!(g.line(), "b.log:2:3: \"3\"");
    dir.write("b.log", "none\n");
    let k = dir.follow(&[
        "scan", "--rules", "r.trex", "a.log", "b.log", "--follow", "-m", "1", "--keep-count", "--color", "never",
    ]);
    assert_eq!(k.line(), "a.log:1:3: note: n [num]");
    dir.write("a.log", "z\n");
    assert!(k.note().contains("a.log: truncated"));
    dir.append("a.log", "w 4\n");
    k.quiet();

    let out = dir.trex(&["scan", "\\N", "a.log", "-m", "1", "--keep-count"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("takes --follow"), "{}", stderr(&out));
    let out = dir.trex(&["scan", "\\N", "a.log", "--follow", "--keep-count"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no -m was given"), "{}", stderr(&out));
}

#[test]
fn a_followed_rewrite_and_redaction_write_what_the_file_gains() {
    let dir = Dir::new("edit-f");
    dir.write("app.log", "a 1\n");
    let f = dir.follow(&["rewrite", "\\N:n", "<${n}>", "app.log", "--follow"]);
    assert_eq!(f.line(), "a <1>");
    dir.append("app.log", "b 2\n");
    assert_eq!(f.line(), "b <2>");
    let g = dir.follow(&["redact", "\\N", "app.log", "--tail", "1", "--follow"]);
    assert_eq!(g.line(), "b *");
    dir.append("app.log", "c 33\n");
    assert_eq!(g.line(), "c **");
}

#[test]
fn a_followed_rewrite_starts_its_count_again_on_a_new_file_unless_kept() {
    let dir = Dir::new("edit-count-f");
    dir.write("app.log", "a 1 2\n");
    let f = dir.follow(&["rewrite", "\\N", "#", "app.log", "--follow", "-m", "1"]);
    assert_eq!(f.line(), "a # 2");
    dir.append("app.log", "b 3\n");
    assert_eq!(f.line(), "b 3");
    dir.write("app.log", "c 4 5\n");
    assert!(f.note().contains("app.log: truncated"));
    // The file under the name is a new input, and gets its own first match.
    assert_eq!(f.line(), "c # 5");

    let g = dir.follow(&["rewrite", "\\N", "#", "app.log", "--follow", "-m", "1", "--keep-count"]);
    assert_eq!(g.line(), "c # 5");
    dir.write("app.log", "d 6\n");
    assert!(g.note().contains("app.log: truncated"));
    assert_eq!(g.line(), "d 6");

    let out = dir.trex(&["rewrite", "\\N", "#", "app.log", "-m", "1", "--keep-count"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("takes --follow"), "{}", stderr(&out));
    let out = dir.trex(&["rewrite", "\\N", "#", "app.log", "--follow", "--keep-count"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("no -m was given"), "{}", stderr(&out));
}
