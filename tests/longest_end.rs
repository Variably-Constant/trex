//! `--longest-end`, `${longest_end}` and `${0:longest}`: where a match's
//! longest reading ends, on every report that writes a match, in a table's key
//! and a rewrite's template, in a rule's message and fix, and refused where a
//! report prints no match or a followed file holds the answer back.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

/// A directory of inputs under the temp directory, removed on drop, that
/// commands run inside so their reports name files by their bare names.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("trex/longest-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Dir(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> &Dir {
        std::fs::write(self.0.join(name), bytes).expect("write input");
        self
    }

    fn trex(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(args)
            .current_dir(&self.0)
            .env_remove("NO_COLOR")
            .output()
            .expect("run trex")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("remove temp dir");
    }
}

fn trex(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_trex")).args(args).env_remove("NO_COLOR").output().expect("run trex")
}

/// `trex args` with `input` on its standard input.
fn piped(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_trex"))
        .args(args)
        .env_remove("NO_COLOR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn trex");
    child.stdin.take().expect("a piped stdin").write_all(input).expect("write the standard input");
    child.wait_with_output().expect("wait for trex")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// What a run printed, once it has been shown to succeed.
fn printed(out: &Output) -> String {
    assert!(out.status.success(), "{}", stderr(out));
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

/// What a run wrote to the standard error, once it has been shown to fail.
fn refused(out: &Output) -> String {
    assert!(!out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    stderr(out)
}

/// A pattern that prefers `a` where `a b` also reads.
const SHORT_FIRST: &str = r#""a" | "a" "b""#;

#[test]
fn the_plain_report_writes_the_longest_end_after_the_text() {
    let out = trex(&["scan", SHORT_FIRST, "--longest-end", "--text", "a b a c"]);
    assert_eq!(printed(&out), "[0..1] \"a\" longest_end=3\n[4..5] \"a\" longest_end=5\n");
    let out = trex(&["scan", "(?<x>a)|ab", "--bytes", "--longest-end", "--text", "abc"]);
    assert_eq!(printed(&out), "[0..1] \"a\" longest_end=2  captures: x=\"a\"\n");
    let plain = trex(&["scan", SHORT_FIRST, "--text", "a b"]);
    assert_eq!(printed(&plain), "[0..1] \"a\"\n", "a scan asked for nothing writes nothing");
}

#[test]
fn every_report_of_a_match_carries_it() {
    let dir = Dir::new("reports");
    dir.write("a.txt", b"x a b\n").write("b.txt", b"a c\n");
    let one = dir.trex(&["scan", SHORT_FIRST, "--longest-end", "--json", "a.txt"]);
    assert_eq!(printed(&one), "[{\"start\":2,\"end\":3,\"text\":\"a\",\"captures\":{},\"longest_end\":5}]\n");
    let context = dir.trex(&["scan", SHORT_FIRST, "--longest-end", "-A", "1", "a.txt"]);
    assert_eq!(printed(&context), "1:3: \"a\" longest_end=5\n");
    let several = dir.trex(&["scan", SHORT_FIRST, "--longest-end", "--sort", "path", "a.txt", "b.txt"]);
    assert_eq!(printed(&several), "a.txt:1:3: \"a\" longest_end=5\nb.txt:1:1: \"a\" longest_end=1\n");
    let json = dir.trex(&["scan", SHORT_FIRST, "--longest-end", "--json", "--sort", "path", "a.txt", "b.txt"]);
    assert_eq!(
        printed(&json),
        "[{\"path\":\"a.txt\",\"line\":1,\"col\":3,\"start\":2,\"end\":3,\"text\":\"a\",\"captures\":{},\"longest_end\":5},{\"path\":\"b.txt\",\"line\":1,\"col\":1,\"start\":0,\"end\":1,\"text\":\"a\",\"captures\":{},\"longest_end\":1}]\n"
    );
}

#[test]
fn a_template_asks_for_it_by_itself() {
    let out = trex(&["scan", SHORT_FIRST, "--format", "${start}..${end}..${longest_end} ${0:longest} ${0:longest:upper}", "--text", "a b"]);
    assert_eq!(printed(&out), "0..1..3 a b A B\n");
    let bytes = trex(&["scan", "a|ab", "--bytes", "--longest-end", "--format", "${0}", "--text", "ab"]);
    assert_eq!(printed(&bytes), "a\n", "the flag beside a template that writes no end adds nothing");
}

#[test]
fn a_window_places_the_end_at_the_inputs_own_offset() {
    let dir = Dir::new("window");
    dir.write("log.txt", b"zzz\na b\n");
    let out = dir.trex(&["scan", SHORT_FIRST, "--tail", "1", "--format", "${start} ${longest_end}", "log.txt"]);
    assert_eq!(printed(&out), "4 7\n");
    let plain = dir.trex(&["scan", SHORT_FIRST, "--tail", "1", "--longest-end", "log.txt"]);
    assert_eq!(printed(&plain), "[4..5] \"a\" longest_end=7\n");
    let json = dir.trex(&["scan", SHORT_FIRST, "--tail", "1", "--longest-end", "--json", "log.txt"]);
    assert_eq!(printed(&json), "[{\"start\":4,\"end\":5,\"text\":\"a\",\"captures\":{},\"longest_end\":7}]\n");
}

/// A tail's lines ahead of it are not counted for a report that numbers no
/// line, so a template writing only offsets reads no number.
#[test]
fn a_template_writing_only_offsets_reads_a_tail() {
    let dir = Dir::new("offsets");
    dir.write("log.txt", b"zzz\na b\n");
    let out = dir.trex(&["scan", SHORT_FIRST, "--tail", "1", "--format", "${start}..${end}", "log.txt"]);
    assert_eq!(printed(&out), "4..5\n");
    let out = dir.trex(&["scan", SHORT_FIRST, "--tail", "1", "--format", "${line}:${start}", "log.txt"]);
    assert_eq!(printed(&out), "2:4\n", "a template writing a line has it counted");
}

/// A scan the flags narrow leaves each kept match its own end, under `\K`
/// too, whose attempts come from a walk of the input.
#[test]
fn a_flag_that_drops_matches_keeps_each_kept_matchs_end() {
    let out = trex(&["scan", SHORT_FIRST, "--longest-end", "-x", "--text", "a b\nc\na\nd\n"]);
    assert_eq!(printed(&out), "[6..7] \"a\" longest_end=7\n", "-x drops the first");
    let out = trex(&["scan", SHORT_FIRST, "--longest-end", "-m", "1", "--text", "a b a b"]);
    assert_eq!(printed(&out), "[0..1] \"a\" longest_end=3\n", "-m keeps the first");
    let reset = r#""k" \K \W+?"#;
    let input = "k a\nb\nk c\nk d e\n";
    let all = trex(&["scan", reset, "--longest-end", "--text", input]);
    let every = printed(&all);
    let lines: Vec<&str> = every.lines().collect();
    assert_eq!(lines.len(), 3, "{every}");
    let capped = trex(&["scan", reset, "--longest-end", "-m", "2", "--text", input]);
    assert_eq!(printed(&capped), format!("{}\n{}\n", lines[0], lines[1]));
}

#[test]
fn a_sets_members_each_read_their_own() {
    let dir = Dir::new("set");
    dir.write("set.trex", b"let short = \"a\" | \"a\" \"b\"\nlet other = \"c\"\n");
    let out = dir.trex(&["scan", "--patterns", "set.trex", "--longest-end", "--text", "c a b"]);
    assert_eq!(printed(&out), "[0..1] \"c\" longest_end=1  pattern: other\n[2..3] \"a\" longest_end=5  pattern: short\n");
    let out = dir.trex(&["scan", "--patterns", "set.trex", "--single-match", "--longest-end", "--text", "a a b c"]);
    assert_eq!(printed(&out), "[0..1] \"a\" longest_end=1  pattern: short\n[6..7] \"c\" longest_end=7  pattern: other\n");
    let out = dir.trex(&["scan", "--patterns", "set.trex", "--format", "${pattern} ${0:longest}", "--text", "c a b"]);
    assert_eq!(printed(&out), "other c\nshort a b\n");
}

#[test]
fn the_standard_input_reads_as_a_file_does() {
    let out = piped(&["scan", SHORT_FIRST, "--longest-end"], b"a b\n");
    assert_eq!(printed(&out), "[0..1] \"a\" longest_end=3\n");
    let out = piped(&["scan", SHORT_FIRST, "--json", "--longest-end"], b"a b\n");
    assert_eq!(printed(&out), "[{\"start\":0,\"end\":1,\"text\":\"a\",\"captures\":{},\"longest_end\":3}]\n");
    let out = piped(&["scan", SHORT_FIRST, "--format", "${longest_end}"], b"a b\n");
    assert_eq!(printed(&out), "3\n");
}

#[test]
fn an_explanation_keeps_the_route_of_the_scan() {
    let bare = trex(&["scan", SHORT_FIRST, "--explain", "--text", "a b"]);
    let asked = trex(&["scan", SHORT_FIRST, "--explain", "--longest-end", "--text", "a b"]);
    assert_eq!(printed(&asked), printed(&bare).replacen("\"a\"", "\"a\" longest_end=3", 1));
}

#[test]
fn a_tables_key_and_a_rewrite_read_it() {
    let key = trex(&["count-by", SHORT_FIRST, "${0:longest}", "--text", "a b a c a b"]);
    assert_eq!(printed(&key), "a    1\na b  2\n");
    let place = trex(&["uniq", SHORT_FIRST, "${longest_end}", "--text", "a b"]);
    assert_eq!(printed(&place), "3\n");
    let rewritten = trex(&["rewrite", SHORT_FIRST, "<${0:longest}>", "--text", "a b a c"]);
    assert_eq!(printed(&rewritten), "<a b> b <a> c");
    let first = trex(&["rewrite", SHORT_FIRST, "<${0:longest}>", "-m", "1", "--text", "a b a c"]);
    assert_eq!(printed(&first), "<a b> b a c");
    let bytes = trex(&["rewrite", "a|ab", "<${0:longest}>", "--bytes", "--text", "ab"]);
    assert_eq!(printed(&bytes), "<ab>b");
}

#[test]
fn a_rewrite_copies_what_the_longest_end_reaches_as_it_is() {
    let dir = Dir::new("verbatim");
    dir.write("a.bin", b"a\xFFb c\n");
    let out = dir.trex(&["rewrite", r"a|a\xFFb", "<${0:longest}>", "--bytes", "a.bin"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(out.stdout, b"<a\xFFb>\xFFb c\n");
}

#[test]
fn a_rule_reads_it_in_its_message_and_its_fix() {
    let dir = Dir::new("rules");
    dir.write(
        "rules.trex",
        b"rule reach note \"to ${longest_end}: ${0:longest}\" = \"a\" | \"a\" \"b\"\nfix reach = <${0:longest}>\n",
    )
    .write("plain.trex", b"rule plain note \"seen\" = \"a\" | \"a\" \"b\"\n")
    .write("f.txt", b"a b\n");
    let out = dir.trex(&["scan", "--rules", "rules.trex", "f.txt"]);
    assert_eq!(printed(&out), "f.txt:1:1: note: to 3: a b [reach]\n  fix: \"<a b>\"\n");
    let out = dir.trex(&["scan", "--rules", "rules.trex", "--json", "f.txt"]);
    assert!(!printed(&out).contains("\"longest_end\""), "a message's reading is no report's: {}", stderr(&out));
    let out = dir.trex(&["scan", "--rules", "rules.trex", "--fix", "--dry-run", "f.txt"]);
    assert!(printed(&out).contains("+<a b> b"), "{}", stderr(&out));
    let out = dir.trex(&["scan", "--rules", "plain.trex", "--longest-end", "f.txt"]);
    assert_eq!(printed(&out), "f.txt:1:1: note: seen [plain] longest_end=3\n");
    let out = dir.trex(&["scan", "--rules", "plain.trex", "--longest-end", "--json", "f.txt"]);
    assert!(printed(&out).contains("\"captures\":{},\"longest_end\":3}"), "{}", stderr(&out));
    let out = dir.trex(&["scan", "--rules", "plain.trex", "--format", "${rule} ${longest_end} ${0:longest}", "f.txt"]);
    assert_eq!(printed(&out), "plain 3 a b\n");
    let bare = dir.trex(&["scan", "--rules", "plain.trex", "f.txt"]);
    assert_eq!(printed(&bare), "f.txt:1:1: note: seen [plain]\n", "a scan asked for nothing writes nothing");
}

#[test]
fn a_report_that_prints_no_match_refuses_the_flag() {
    for flag in ["--count", "--count-matches", "-l", "-L", "-v", "--passthru", "--all"] {
        let out = trex(&["scan", SHORT_FIRST, "--longest-end", flag, "--text", "a b"]);
        let said = if flag == "-l" || flag == "-L" { "--longest-end" } else { "takes no" };
        assert!(refused(&out).contains(said), "{flag}: {}", stderr(&out));
    }
    let out = trex(&["scan", SHORT_FIRST, "--longest-end", "--fields", "--text", "a b"]);
    assert!(refused(&out).contains("--longest-end"), "{}", stderr(&out));
    let dir = Dir::new("refused");
    dir.write("r.trex", b"rule r note \"m\" = \"a\"\n").write("f.txt", b"a\n");
    for flag in ["--count", "--count-matches", "-l", "-L", "--sarif", "--github", "--fix"] {
        let out = dir.trex(&["scan", "--rules", "r.trex", "--longest-end", flag, "f.txt"]);
        assert!(refused(&out).contains("--longest-end writes each finding's"), "{flag}: {}", stderr(&out));
    }
}

#[test]
fn a_followed_file_refuses_a_longest_end() {
    let dir = Dir::new("follow");
    dir.write("f.txt", b"a b\n")
        .write("said.trex", b"rule said note \"${longest_end}\" = \"a\"\n")
        .write("fixed.trex", b"rule fixed note \"m\" = \"a\"\nfix fixed = ${0:longest}\n")
        .write("plain.trex", b"rule plain note \"m\" = \"a\"\n");
    let said = "no match's longest end is ever known";
    for args in [
        &["scan", SHORT_FIRST, "--longest-end", "--follow", "f.txt"][..],
        &["scan", SHORT_FIRST, "--format", "${longest_end}", "--follow", "f.txt"][..],
        &["scan", SHORT_FIRST, "--format", "${0:longest}", "--follow", "f.txt"][..],
        &["rewrite", SHORT_FIRST, "${0:longest}", "--follow", "f.txt"][..],
        &["scan", "--rules", "said.trex", "--follow", "f.txt"][..],
        &["scan", "--rules", "fixed.trex", "--follow", "f.txt"][..],
        &["scan", "--rules", "plain.trex", "--longest-end", "--follow", "f.txt"][..],
        &["scan", "--rules", "plain.trex", "--format", "${0:longest}", "--follow", "f.txt"][..],
    ] {
        assert!(refused(&dir.trex(args)).contains(said), "{args:?}");
    }
}

#[test]
fn the_help_names_the_flag() {
    assert!(printed(&trex(&["scan", "--help"])).contains("--longest-end"));
}
