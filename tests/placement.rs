//! Where a plain `trex scan` of a pattern that reads only token kinds runs,
//! over the separate processes that repeated commands are.
//!
//! Each run here is a process of its own with one scan to make, as a command
//! is, and all of a test's runs share one calibration folder, as the runs on a
//! host do. The automatic backend runs a command's scan on the CPU engine, the
//! library's rule for a scan of bytes, so no run races the cores against the
//! device or starts it, at any size and however many runs came before; `--gpu`
//! forces the device and finds the same matches.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A folder of this test's own, holding the input and the calibration table.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("trex-placement-{name}-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("a leftover test folder can be cleared");
        }
        std::fs::create_dir_all(&dir).expect("a test folder can be made");
        Self(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).expect("the input can be written");
        path
    }

    /// `trex scan PATTERN FILE --count --stats FLAGS`, tracing its route.
    fn scan(&self, pattern: &str, file: &Path, flags: &[&str]) -> Output {
        let path = file.to_str().expect("a test path is text");
        Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(["scan", pattern, path, "--count", "--stats"])
            .args(flags)
            .env("TREX_TRACE", "1")
            .env("FLYNNEL_CALIBRATION_DIR", &self.0)
            .output()
            .expect("run trex")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("the test folder {} stayed: {e}", self.0.display());
        }
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The tokens a run lexed, as `--stats` counts them.
fn tokens_lexed(out: &Output) -> u64 {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout.lines().find(|l| l.ends_with(" tokens lexed"));
    let line = line.unwrap_or_else(|| panic!("no count of tokens lexed in:\n{stdout}"));
    let count = line.split(' ').next().expect("a split yields a first piece");
    count.parse().unwrap_or_else(|e| panic!("{line:?} opens with no count: {e}"))
}

/// Whether a run started the device, as the trace says.
fn started_the_device(out: &Output) -> bool {
    stderr(out).contains("the device started")
}

/// The count a run printed on its first line.
fn count_printed(out: &Output) -> Option<String> {
    String::from_utf8_lossy(&out.stdout).lines().next().map(str::to_string)
}

#[test]
fn an_automatic_scan_lexes_once_and_never_starts_the_device() {
    let dir = Dir::new("runs");
    let pattern = r"\N \W \N";
    for (name, lines) in [("small.txt", 40), ("large.txt", 4000)] {
        let file = dir.write(name, "1 a 2\n".repeat(lines).as_bytes());
        let once = tokens_lexed(&dir.scan(pattern, &file, &["--cpu"]));
        for run in 1..=3 {
            let out = dir.scan(pattern, &file, &[]);
            assert!(out.status.success(), "{}", stderr(&out));
            assert_eq!(tokens_lexed(&out), once, "run {run} over {name} lexes as the CPU engine alone does: {}", stderr(&out));
            assert!(!started_the_device(&out), "run {run} over {name}: {}", stderr(&out));
            assert_eq!(count_printed(&out), Some(lines.to_string()), "run {run} over {name} finds every match");
        }
    }
}

#[test]
fn a_forced_device_scan_finds_what_an_automatic_one_finds() {
    let dir = Dir::new("forced");
    let file = dir.write("input.txt", "1 a 2\n".repeat(4000).as_bytes());
    let pattern = r"\N \W \N";
    let automatic = dir.scan(pattern, &file, &[]);
    let forced = dir.scan(pattern, &file, &["--gpu"]);
    assert!(forced.status.success(), "{}", stderr(&forced));
    let said = stderr(&forced);
    assert!(said.contains("gpu: device scan") || said.contains("gpu: not applicable"), "a forced scan says where it ran: {said}");
    assert_eq!(count_printed(&forced), count_printed(&automatic), "the backend changes where a scan runs and never what it finds");
}

#[test]
fn a_pattern_the_device_does_not_take_never_starts_it() {
    let dir = Dir::new("property");
    let file = dir.write("input.txt", "1 a 2\n".repeat(400).as_bytes());
    for pattern in [r"\N{>=2}", r"\I{v4}"] {
        let out = dir.scan(pattern, &file, &[]);
        assert!(!started_the_device(&out), "{pattern}: {}", stderr(&out));
    }
}

#[test]
fn a_record_query_says_it_takes_no_device() {
    let dir = Dir::new("record");
    let file = dir.write("input.txt", b"1 a 2\n");
    for flags in [["--gpu", ""], ["--dual-grain", ""], ["--chunk-size", "4"]] {
        let given: Vec<&str> = flags.iter().copied().filter(|f| !f.is_empty()).collect();
        let args = [["--record", "line"].as_slice(), given.as_slice()].concat();
        let out = dir.scan(r"\N", &file, &args);
        assert!(!out.status.success(), "{args:?}");
        assert!(stderr(&out).contains("a record query reads its records on the CPU engines"), "{}", stderr(&out));
    }
}
