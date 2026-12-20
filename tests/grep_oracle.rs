//! `trex grep` against what GNU grep prints, as tools/grep_oracle.py records
//! it: each case's command line runs here over the same files, and the
//! standard output and the exit status are held to grep's, byte for byte.

use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Where tools/grep_oracle.py wrote the files and the table: the folder of the
/// table whose cases with a binary input GNU grep 3.12 answers, as trex grep
/// follows 3.12 for a binary file.
fn oracle_dir() -> PathBuf {
    let corpus = match std::env::var_os("TREX_CORPUS") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
    };
    corpus.join("oracle").join("grep-3.12")
}

fn hex(h: &str) -> Vec<u8> {
    (0..h.len()).step_by(2).map(|k| u8::from_str_radix(&h[k..k + 2], 16).expect("two hex digits")).collect()
}

/// A field that is `-` where there is nothing to give.
fn given(field: &str) -> Option<Vec<u8>> {
    (field != "-").then(|| hex(field))
}

fn sorted_lines(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut lines: Vec<Vec<u8>> = bytes.split(|&b| b == b'\n').map(<[u8]>::to_vec).collect();
    lines.sort();
    lines
}

/// Run one case in `files`, answering its exit status and standard output.
fn run(files: &PathBuf, flags: &[String], pattern: Option<&[u8]>, stdin: Option<&[u8]>) -> (i32, Vec<u8>) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_trex"));
    command.arg("grep").current_dir(files).env_remove("GREP_COLORS").env("TREX_RESIDENT", "off");
    if let Some(pattern) = pattern {
        command.arg("-e").arg(String::from_utf8(pattern.to_vec()).expect("a case's pattern is text"));
    }
    command.args(flags);
    command.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().expect("run trex");
    if let Some(bytes) = stdin {
        let mut pipe = child.stdin.take().expect("the pipe was asked for");
        match pipe.write_all(bytes) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::BrokenPipe => {}
            Err(e) => panic!("writing the case's standard input: {e}"),
        }
    }
    let done = child.wait_with_output().expect("trex finishes");
    (done.status.code().expect("trex exits with a status"), done.stdout)
}

#[test]
fn every_case_prints_what_grep_prints() {
    let dir = oracle_dir();
    let path = dir.join("grep.tsv");
    let table = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/fetch_corpus.py`", path.display()));
    let files = dir.join("files");
    let (mut cases, mut wrong) = (0, Vec::new());
    for line in table.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [flags, pattern, stdin, sorted, status, stdout] = fields[..] else {
            panic!("a line of six fields: {line}");
        };
        let flags: Vec<String> = match given(flags) {
            Some(bytes) => String::from_utf8(bytes).expect("a case's flags are text").split('\0').map(str::to_string).collect(),
            None => Vec::new(),
        };
        let pattern = given(pattern);
        let stdin = given(stdin);
        let status: i32 = status.parse().expect("an exit status");
        let stdout = hex(stdout);
        let (our_status, ours) = run(&files, &flags, pattern.as_deref(), stdin.as_deref());
        let same = if sorted == "1" { sorted_lines(&ours) == sorted_lines(&stdout) } else { ours == stdout };
        if our_status != status || !same {
            let shown = pattern.as_deref().map_or(String::new(), |p| String::from_utf8_lossy(p).into_owned());
            wrong.push(format!(
                "{flags:?} pattern {shown:?}: grep exit {status} {:?}\n  trex exit {our_status} {:?}",
                String::from_utf8_lossy(&stdout),
                String::from_utf8_lossy(&ours)
            ));
        }
        cases += 1;
    }
    assert!(cases > 500, "only {cases} cases: run `python tools/fetch_corpus.py`");
    assert!(wrong.is_empty(), "{} of {cases} cases differ:\n{}", wrong.len(), wrong.join("\n"));
}
