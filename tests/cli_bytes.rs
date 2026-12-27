//! `--bytes`: every pattern a command takes read as a raw search over the
//! input's own bytes, on `scan`, `rewrite`, `redact`, `top`, `count-by` and
//! `uniq`, and `--decode`, the same search over the input a scan would read.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

/// A directory of inputs under the temp directory, removed on drop, that
/// commands run inside so their reports name files by their bare names.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("trex/bytes-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Dir(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> &Dir {
        std::fs::write(self.0.join(name), bytes).expect("write input");
        self
    }

    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.0.join(name)).expect("read the file back")
    }

    fn trex(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(args)
            .current_dir(&self.0)
            .env_remove("NO_COLOR")
            .output()
            .expect("run trex")
    }

    /// `trex args` run here with `input` on its standard input.
    fn piped(&self, args: &[&str], input: &[u8]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(args)
            .current_dir(&self.0)
            .env_remove("NO_COLOR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn trex");
        child.stdin.take().expect("a piped stdin").write_all(input).expect("write the standard input");
        child.wait_with_output().expect("wait for trex")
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

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// What a run printed, once it has been shown to succeed.
fn printed(out: &Output) -> String {
    assert!(out.status.success(), "{}", stderr(out));
    stdout(out)
}

/// What a run wrote to the standard error, once it has been shown to fail.
fn refused(out: &Output) -> String {
    assert!(!out.status.success(), "{}", stdout(out));
    stderr(out)
}

/// A report's paths with forward slashes, as a test writes them.
fn slashed(text: &str) -> String {
    text.replace('\\', "/")
}

/// A ustar tar of `entries`, each a name and its bytes.
fn tar_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, data) in entries {
        let mut header = vec![0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000644\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        header[156] = b'0';
        header[257..265].copy_from_slice(b"ustar\x0000");
        let sum: usize =
            header.iter().enumerate().map(|(i, &c)| if (148..156).contains(&i) { 32 } else { usize::from(c) }).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    out.extend_from_slice(&[0u8; 1024]);
    out
}

/// A text a UTF-8 byte order mark opens.
const MARKED: &[u8] = b"\xEF\xBB\xBFhi there\n";
/// A text a UTF-16 byte order mark opens.
const UTF16: &[u8] = b"\xFF\xFEh\0i\0";
/// Bytes that open as UTF-16 does and hold no such text.
const OPENS_AS_UTF16: &[u8] = b"\xFF\xFE\x00\xD8\x41\x00 abc\n";

/// Every command that takes a pattern, as far as its pattern and key.
const COMMANDS: [&[&str]; 6] = [
    &["scan", "x"],
    &["rewrite", "x", "y"],
    &["redact", "x"],
    &["top", "x", "${0}"],
    &["count-by", "x", "${0}"],
    &["uniq", "x", "${0}"],
];

/// An input holding stray bytes, for what a report writes of them.
const STRAY: &[u8] = b"ab\xFFcd ef\nplain\n\xFEx\n";

#[test]
fn the_plain_report_writes_a_stray_byte_by_its_value() {
    let dir = Dir::new("plain");
    dir.write("a.bin", STRAY);
    let out = dir.trex(&["scan", "--bytes", r"ab\xFFcd", "a.bin"]);
    assert_eq!(printed(&out), "[0..5] \"ab\\xFFcd\"\n");
    let out = dir.trex(&["scan", "--bytes", r"(?<b>\xFF)c", "a.bin"]);
    assert_eq!(printed(&out), "[2..4] \"\\xFFc\"  captures: b=\"\\xFF\"\n");
    let out = dir.trex(&["scan", "--bytes", "(?-s).+", "-H", "a.bin", "-m", "1", "--color", "never"]);
    assert_eq!(printed(&out), "a.bin:1:1: \"ab\\xFFcd ef\"\n");
    // For a token pattern too.
    let out = dir.trex(&["scan", ".+", "--binary", "a.bin", "-m", "1", "--color", "never"]);
    assert!(printed(&out).contains("\\xFF"), "{}", stdout(&out));
}

#[test]
fn a_format_copies_a_bare_reference_and_an_accessor_stays_text() {
    let dir = Dir::new("format");
    dir.write("a.bin", STRAY);
    let bare = dir.trex(&["scan", "--bytes", r"ab\xFFcd", "a.bin", "--format", "<${0}>"]);
    assert_eq!(bare.stdout, b"<ab\xFFcd>\n");
    let named = dir.trex(&["scan", "--bytes", r"a(?<x>b\xFF)c", "a.bin", "--format", "${x}|${1}"]);
    assert_eq!(named.stdout, b"b\xFF|b\xFF\n");
    let accessor = dir.trex(&["scan", "--bytes", r"ab\xFFcd", "a.bin", "--format", "${0:upper}"]);
    assert_eq!(printed(&accessor), "AB\u{fffd}CD\n");
    let piped = dir.piped(&["scan", "--bytes", r"\xFF", "--format", "<${0}>"], STRAY);
    assert_eq!(piped.stdout, b"<\xFF>\n");
    let token = dir.trex(&["scan", ".+", "--binary", "a.bin", "--format", "${0}"]);
    assert_eq!(token.stdout, STRAY, "a token pattern's too");
    dir.write("r.trex", b"rule stray note \"m\" = \\xFF\n");
    let rule = dir.trex(&["scan", "--bytes", "--rules", "r.trex", "a.bin", "--format", "<${0}>"]);
    assert_eq!(rule.stdout, b"<\xFF>\n");
}

#[test]
fn json_gives_the_bytes_of_a_match_or_capture_that_is_not_utf8() {
    let dir = Dir::new("json");
    dir.write("a.bin", STRAY);
    let out = printed(&dir.trex(&["scan", "--bytes", r"ab\xFFcd", "a.bin", "--json"]));
    assert!(out.contains("\"text\":\"ab\u{fffd}cd\",\"bytes\":\"YWL/Y2Q=\""), "{out}");
    let out = printed(&dir.trex(&["scan", "--bytes", r"(?<b>\xFF)(c)", "a.bin", "--json"]));
    assert!(out.contains("\"captures\":{\"2\":\"c\",\"b\":{\"text\":\"\u{fffd}\",\"bytes\":\"/w==\"}}"), "{out}");
    let out = printed(&dir.trex(&["scan", "--bytes", "plain", "a.bin", "--json"]));
    assert!(!out.contains("bytes"), "text that is UTF-8 carries no bytes: {out}");
    let out = printed(&dir.trex(&["scan", ".+", "--binary", "a.bin", "--json", "-m", "1"]));
    assert!(out.contains("\"bytes\":\""), "a token pattern's too: {out}");

    dir.write("r.trex", b"rule stray note \"m\" = \\xFF\n");
    let out = printed(&dir.trex(&["scan", "--bytes", "--rules", "r.trex", "a.bin", "--json"]));
    assert!(out.contains("\"text\":\"\u{fffd}\",\"bytes\":\"/w==\""), "{out}");
    let out = printed(&dir.trex(&["scan", "--bytes", "x", "--record-start", r"\xFE", "--all", "a.bin", "--json"]));
    assert!(out.contains("\"bytes\":\"/ngK\""), "{out}");
}

#[test]
fn a_whole_line_is_written_as_the_bytes_it_is() {
    let dir = Dir::new("whole-lines");
    dir.write("a.bin", STRAY);
    let inverted = dir.trex(&["scan", "--bytes", "plain", "a.bin", "-v", "--color", "never"]);
    assert_eq!(inverted.stdout, b"ab\xFFcd ef\n\xFEx\n");
    let passed = dir.trex(&["scan", "--bytes", "plain", "a.bin", "--passthru", "--color", "never"]);
    assert_eq!(passed.stdout, STRAY);
    let around = dir.trex(&["scan", "--bytes", "plain", "a.bin", "-C", "1", "--color", "never"]);
    assert_eq!(around.stdout, b"1-ab\xFFcd ef\n2:1: \"plain\"\n3-\xFEx\n");
    let record = dir.trex(&["scan", "--bytes", "x", "--record-start", r"\xFE", "--all", "a.bin", "--color", "never"]);
    assert_eq!(record.stdout, b"\xFEx\n");
    let painted = dir.trex(&["scan", "--bytes", "x", "a.bin", "--passthru", "--color", "always"]);
    let out = &painted.stdout;
    assert!(out.windows(2).any(|w| w == b"\xFF"[..].iter().chain(b"c").copied().collect::<Vec<u8>>()), "{out:?}");
}

#[test]
fn a_table_keeps_stray_bytes_apart() {
    let dir = Dir::new("keys");
    let input = b"\xFE\xFF\xFE";
    let uniq = dir.piped(&["uniq", "--bytes", r"[\x80-\xFF]", "${0}"], input);
    assert_eq!(uniq.stdout, b"\xFE\n\xFF\n");
    let top = dir.piped(&["top", "--bytes", r"[\x80-\xFF]", "${0}"], input);
    assert_eq!(top.stdout, b"\xFE    2\n\xFF    1\n");
    let json = dir.piped(&["count-by", "--bytes", r"[\x80-\xFF]", "${0}", "--json"], input);
    assert_eq!(
        printed(&json),
        "[{\"key\":\"\u{fffd}\",\"bytes\":\"/g==\",\"count\":2},{\"key\":\"\u{fffd}\",\"bytes\":\"/w==\",\"count\":1}]\n"
    );
}

#[test]
fn a_group_that_took_no_part_is_left_out_of_the_text_and_null_in_json() {
    // The first group of (a)|(b) takes no part in a match of b; the group of
    // (a*)b takes part and matches nothing.
    let found = |args: &[&str]| printed(&trex(args));
    assert_eq!(found(&["scan", "--bytes", "(a)|(b)", "--text", "b"]), "[0..1] \"b\"  captures: 2=\"b\"\n");
    assert_eq!(found(&["scan", "--bytes", "(a*)b", "--text", "b"]), "[0..1] \"b\"  captures: 1=\"\"\n");
    let json = found(&["scan", "--bytes", "(a)|(b)", "--text", "b", "--json"]);
    assert!(json.contains("\"captures\":{\"1\":null,\"2\":\"b\"}"), "{json}");
    let json = found(&["scan", "--bytes", "(a*)b", "--text", "b", "--json"]);
    assert!(json.contains("\"captures\":{\"1\":\"\"}"), "{json}");
    // A token pattern's branch the match does not take, the same way.
    assert_eq!(found(&["scan", "\\W:k | \\N:v", "--text", "abc"]), "[0..3] \"abc\"  captures: k=\"abc\"\n");
    let json = found(&["scan", "\\W:k | \\N:v", "--text", "abc", "--json"]);
    assert!(json.contains("\"captures\":{\"k\":\"abc\",\"v\":null}"), "{json}");
    // A rule's finding, which writes its captures the same way.
    let dir = Dir::new("no-part");
    dir.write("a.txt", b"b\n");
    dir.write("r.trex", b"rule either note \"m\" = (a)|(b)\n");
    let json = printed(&dir.trex(&["scan", "--bytes", "--rules", "r.trex", "a.txt", "--json"]));
    assert!(json.contains("\"captures\":{\"1\":null,\"2\":\"b\"}"), "{json}");
}

#[test]
fn a_raw_search_finds_a_pattern_inside_a_token() {
    let out = trex(&["scan", "--bytes", "rror", "--text", "ERROR error terror"]);
    assert_eq!(printed(&out), "[7..11] \"rror\"\n[14..18] \"rror\"\n");
    let out = trex(&["scan", "rror", "--text", "ERROR error terror"]);
    assert_eq!(printed(&out), "no match\n");
}

#[test]
fn a_raw_search_takes_lookaround_references_and_atomic_groups() {
    let found = |pattern: &str, input: &str| printed(&trex(&["scan", "--bytes", pattern, "--text", input]));
    assert_eq!(found("foo(?=bar)", "foobaz foobar"), "[7..10] \"foo\"\n");
    assert_eq!(found("(?<=x)y", "ay xy"), "[4..5] \"y\"\n");
    assert_eq!(found(r"(\w)\1", "abba"), "[1..3] \"bb\"  captures: 1=\"b\"\n");
    assert_eq!(found(r"(?<c>\w)\k'c'", "abba"), "[1..3] \"bb\"  captures: c=\"b\"\n");
    assert_eq!(found("(?>a|ab)c", "abc ac"), "[4..6] \"ac\"\n");
    assert_eq!(found("a++a", "aaa"), "no match\n");

    let dir = Dir::new("set");
    let stream = dir.piped(&["scan", "--bytes", r"(?<=\xFF)rror(?= )"], b"a\xFFrror b\n");
    assert_eq!(printed(&stream), "[2..6] \"rror\"\n");
    let rewritten = trex(&["rewrite", r"(\w)\1", "<${1}>", "--bytes", "--text", "abba"]);
    assert_eq!(printed(&rewritten), "a<b>a");
    let refused = refused(&trex(&["scan", "--bytes", r"\123", "--text", "S"]));
    assert!(refused.contains("octal"), "{refused}");
}

#[test]
fn a_file_is_read_as_its_own_bytes_and_decode_reads_it_as_a_scan_does() {
    let dir = Dir::new("own");
    dir.write("utf8.txt", MARKED).write("utf16.txt", UTF16).write("short.bin", OPENS_AS_UTF16);
    let scan = |args: &[&str]| printed(&dir.trex(&[&["scan", "--bytes"], args].concat()));

    assert_eq!(scan(&["hi", "utf8.txt"]), "[3..5] \"hi\"\n");
    assert_eq!(scan(&["--decode", "hi", "utf8.txt"]), "[0..2] \"hi\"\n");
    assert_eq!(scan(&["hi", "utf16.txt"]), "no match\n");
    assert_eq!(scan(&[r"h\x00i\x00", "utf16.txt"]), "[2..6] \"h\\0i\\0\"\n");
    assert_eq!(scan(&["--decode", "hi", "utf16.txt"]), "[0..2] \"hi\"\n");
    assert_eq!(scan(&["abc", "short.bin"]), "[7..10] \"abc\"\n");

    // The mark is three bytes of the input, so `\A` is ahead of it.
    assert_eq!(scan(&["--count-matches", r"\A\xEF\xBB\xBF", "utf8.txt"]), "1\n");
    assert_eq!(scan(&[r"\Ahi", "utf8.txt"]), "no match\n");
    assert_eq!(scan(&["--decode", r"\Ahi", "utf8.txt"]), "[0..2] \"hi\"\n");
}

#[test]
fn the_standard_input_is_read_as_its_own_bytes() {
    let dir = Dir::new("stdin");
    let scan = |args: &[&str], input: &[u8]| printed(&dir.piped(&[&["scan", "--bytes"], args].concat(), input));

    assert_eq!(scan(&["hi"], MARKED), "[3..5] \"hi\"\n");
    assert_eq!(scan(&["--decode", "hi"], MARKED), "[0..2] \"hi\"\n");
    assert_eq!(scan(&["hi"], UTF16), "no match\n");
    assert_eq!(scan(&["--decode", "hi"], UTF16), "[0..2] \"hi\"\n");
    assert_eq!(scan(&["abc"], OPENS_AS_UTF16), "[7..10] \"abc\"\n");
    // Input shorter than a mark.
    assert_eq!(scan(&[r"a\x00"], b"a\0"), "[0..2] \"a\\0\"\n");
}

#[test]
fn a_window_counts_the_input_s_own_bytes() {
    let dir = Dir::new("window");
    dir.write("m.txt", b"\xEF\xBB\xBFa\nb\nc\n").write("n.bin", b"\xFF\xFEa\0\nb\0\n");
    let scan = |args: &[&str]| printed(&dir.trex(&[&["scan", "--bytes", "[a-c]"], args].concat()));

    assert_eq!(scan(&["m.txt", "--head", "1"]), "[3..4] \"a\"\n");
    assert_eq!(scan(&["m.txt", "--lines", "2..2"]), "[5..6] \"b\"\n");
    assert_eq!(scan(&["m.txt", "--tail", "1"]), "[7..8] \"c\"\n");
    assert_eq!(scan(&["m.txt", "--tail", "1", "--decode"]), "[4..5] \"c\"\n");
    // A window holding a NUL byte, which no mark declares text here.
    assert_eq!(scan(&["n.bin", "--tail", "1"]), "[5..6] \"b\"\n");
    // A unit found from the whole input.
    let starts = dir.trex(&["uniq", "--bytes", "[a-c]", "${start}", "m.txt", "--tail", "1", "--record", "file"]);
    assert_eq!(printed(&starts).lines().collect::<Vec<_>>(), ["3", "5", "7"]);
    // A stream, whose window is cut as it goes by.
    let tail = dir.piped(&["scan", "--bytes", "[a-c]", "--tail", "1"], b"\xEF\xBB\xBFa\nb\nc\n");
    assert_eq!(printed(&tail), "[7..8] \"c\"\n");
    let tail = dir.piped(&["scan", "--bytes", "[a-c]", "--tail", "1", "--decode"], b"\xEF\xBB\xBFa\nb\nc\n");
    assert_eq!(printed(&tail), "[4..5] \"c\"\n");
    let tail = dir.piped(&["scan", "--bytes", "b", "--tail", "1"], b"\xFF\xFEa\0\nb\0\n");
    assert_eq!(printed(&tail), "[5..6] \"b\"\n");
}

#[test]
fn a_walk_reads_binary_files_and_a_listing_names_them() {
    let dir = Dir::new("walk");
    dir.write("data.bin", b"\0needle\n").write("text.txt", b"needle\n");
    let listed = |args: &[&str]| slashed(&printed(&dir.trex(&[args, &[".", "--sort", "path"]].concat())));
    assert_eq!(listed(&["scan", "\"needle\"", "-l"]), "./text.txt\n");
    assert_eq!(listed(&["scan", "--bytes", "needle", "-l"]), "./data.bin\n./text.txt\n");
    assert_eq!(listed(&["scan", "--files"]), "./text.txt\n");
    assert_eq!(listed(&["scan", "--bytes", "--files"]), "./data.bin\n./text.txt\n");
    // A file named alone is read too.
    assert_eq!(printed(&dir.trex(&["scan", "--bytes", "needle", "data.bin"])), "[1..7] \"needle\"\n");
}

#[test]
fn an_executable_stays_whole_and_naming_a_section_reads_it_alone() {
    let exe = env!("CARGO_BIN_EXE_trex");
    let parts = printed(&trex(&["scan", "--files", "--binary", exe]));
    assert!(parts.lines().count() > 1, "a plain scan reads the sections: {parts}");
    assert_eq!(printed(&trex(&["scan", "--files", "--bytes", exe])).lines().count(), 1);

    // The header is in no section, so only the whole file holds it.
    let opening = r"\A(?:MZ|\x7FELF)";
    assert_eq!(printed(&trex(&["scan", "--bytes", opening, exe, "--format", "${start}"])), "0\n");
    let section = parts.lines().next().expect("a section");
    assert_eq!(printed(&trex(&["scan", "--bytes", opening, section])), "no match\n");
    assert_eq!(printed(&trex(&["scan", "--bytes", "--decode", opening, exe, "--format", "${start}"])), "0\n");
}

#[test]
fn only_a_file_archive_opens_under_bytes() {
    let dir = Dir::new("containers");
    let heads: [(&str, &[u8]); 7] = [
        ("a.sqlite", b"SQLite format 3\0"),
        ("a.doc", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"),
        ("a.gif", b"GIF89a"),
        ("a.avi", b"RIFF\0\0\0\0AVI "),
        ("a.flv", b"FLV\x01"),
        ("a.mkv", b"\x1A\x45\xDF\xA3"),
        ("a.ogg", b"OggS"),
    ];
    for (name, head) in heads {
        dir.write(name, &[head, b" needle\n"].concat());
        let out = dir.trex(&["scan", "--bytes", "needle", name, "--format", "${path} ${start}"]);
        assert_eq!(printed(&out), format!("{name} {}\n", head.len() + 1));
    }

    let held: &[u8] = b"\x7FELF..needle\n";
    dir.write("t.tar", &tar_of(&[("a.bin", held)]));
    // A member that is an executable stays whole inside the archive too.
    let out = dir.trex(&["scan", "--bytes", "needle", "t.tar", "--format", "${path} ${start}"]);
    assert_eq!(slashed(&printed(&out)), "t.tar/a.bin 6\n");
    let out = dir.trex(&["scan", "--bytes", "--no-open", "needle", "t.tar", "--format", "${path} ${start}"]);
    assert_eq!(printed(&out), "t.tar 518\n");
}

#[test]
fn every_declaration_flag_is_refused_beside_bytes_by_name() {
    let dir = Dir::new("declared");
    dir.write("lib.trex", b"let l = \"a\"\n");
    let declarations = [
        ("--shape", "s = `a`"),
        ("--shape-after", "s = `a`"),
        ("--kind", "k = \"a\""),
        ("--let", "l = \"a\""),
        ("--declare", "let l = \"a\""),
        ("--lib", "lib.trex"),
    ];
    for command in COMMANDS {
        for (flag, value) in declarations {
            let after = dir.trex(&[command, &["--bytes", flag, value, "--text", "x"]].concat());
            let why = refused(&after);
            assert!(why.contains(&format!("--bytes takes no {flag}")), "{command:?}: {why}");
            assert!(why.contains("reads bytes, not tokens"), "{why}");
            let before = dir.trex(&[command, &[flag, value, "--bytes", "--text", "x"]].concat());
            assert!(refused(&before).contains(&format!("--bytes takes no {flag}")), "{command:?}");
        }
    }
}

#[test]
fn decode_takes_bytes_and_a_raw_scan_takes_no_fields_or_index() {
    for command in COMMANDS {
        let why = refused(&trex(&[command, &["--decode", "--text", "x"]].concat()));
        assert!(why.contains("--decode goes with --bytes"), "{command:?}: {why}");
    }
    let why = refused(&trex(&["scan", "--bytes", "x", "--fields", "--text", "x"]));
    assert!(why.contains("--bytes takes no --fields"), "{why}");
    let why = refused(&trex(&["scan", "--bytes", "x", "--index", "."]));
    assert!(why.contains("--bytes takes no --index"), "{why}");
}

#[test]
fn a_pattern_file_holds_raw_searches_under_its_names() {
    let dir = Dir::new("patterns");
    dir.write("sigs.trex", b"# byte signatures\nlet elf = \\x7FELF\nlet pk = PK\\x03\\x04\n\\xDE\\xAD\n")
        .write("one.bin", b"\x7FELF..PK\x03\x04..\xDE\xAD\n");
    let out = dir.trex(&["scan", "--bytes", "--patterns", "sigs.trex", "one.bin", "--format", "${pattern} ${start}"]);
    assert_eq!(printed(&out), "elf 0\npk 6\n4 12\n");
    let out = dir.trex(&["uniq", "--bytes", "--patterns", "sigs.trex", "${pattern}", "one.bin"]);
    assert_eq!(printed(&out), "4\nelf\npk\n");
}

#[test]
fn a_file_s_token_declarations_are_refused_naming_the_line() {
    let dir = Dir::new("lines");
    dir.write("kind.trex", b"let a = x\nkind k = \"y\"\n")
        .write("shape.trex", b"\nshape s = `y`\n")
        .write("after.trex", b"shape-after s = `y`\n")
        .write("lens.trex", b"let a = x\n\nlens l = b64\n")
        .write("rule.trex", b"kind k = \"y\"\nrule r \"m\" = x\n");
    for (file, line, what) in [
        ("kind.trex", 2, "a kind"),
        ("shape.trex", 2, "a shape"),
        ("after.trex", 1, "a shape"),
        ("lens.trex", 3, "a lens"),
    ] {
        let why = refused(&dir.trex(&["scan", "--bytes", "--patterns", file, "--text", "x"]));
        assert!(why.contains(&format!("line {line}:")), "{file}: {why}");
        assert!(why.contains(&format!("it cannot use {what}")), "{file}: {why}");
    }
    let why = refused(&dir.trex(&["scan", "--bytes", "--rules", "rule.trex", "--text", "x"]));
    assert!(why.contains("line 1:") && why.contains("it cannot use a kind"), "{why}");
}

#[test]
fn a_rule_is_a_raw_search_and_its_fix_edits_bytes() {
    let dir = Dir::new("rules");
    dir.write("r.trex", b"rule dead error \"dead here\" = \\xDE\\xAD\nfix dead = <${0}>\nrule pk note \"pk here\" = PK\n")
        .write("a.bin", b"\xEF\xBB\xBFxx\xDE\xADyyPK\n");
    let report = dir.trex(&["scan", "--bytes", "--rules", "r.trex", "a.bin", "--format", "${rule} ${severity} ${start}"]);
    assert!(!report.status.success(), "an error finding fails the run");
    assert_eq!(stdout(&report), "dead error 5\npk note 9\n");

    let fixed = dir.trex(&["scan", "--bytes", "--rules", "r.trex", "--fix", "a.bin"]);
    assert!(fixed.status.success(), "{}", stderr(&fixed));
    assert_eq!(dir.read("a.bin"), b"\xEF\xBB\xBFxx<\xDE\xAD>yyPK\n");
}

#[test]
fn a_rule_s_unless_and_record_patterns_are_raw_searches() {
    let dir = Dir::new("unless");
    dir.write("r.trex", b"rule r warning \"m\" = rror\nunless r = fatal\nrule s warning \"n\" = xy\nrecord-start s = BEGIN\n");
    let input = "a rror\nfatal rror\n";
    let out = dir.trex(&["scan", "--bytes", "--rules", "r.trex", "--text", input, "--format", "${rule} ${line}"]);
    assert_eq!(printed(&out), "r 1\n");
    let input = "BEGIN one xy\ntwo\nBEGIN three\n";
    let out = dir.trex(&["scan", "--bytes", "--rules", "r.trex", "--text", input, "--format", "${rule} ${line}"]);
    assert_eq!(printed(&out), "s 1\n");
}

#[test]
fn every_other_pattern_on_the_command_line_is_a_raw_search() {
    let out = trex(&["scan", "--bytes", "rror", "--not", "fatal", "--text", "a rror\nfatal rror\nb rror\n"]);
    assert_eq!(printed(&out), "a rror\n--\nb rror\n");
    let out = trex(&["scan", "--bytes", "rror", "--record-start", "BEGIN", "--all", "--text", "BEGIN rror\nx\nBEGIN y\n"]);
    assert_eq!(printed(&out), "BEGIN rror\nx\n");
    let out = trex(&["scan", "--bytes", "rror", "--record-span", "<[^>]*>", "--all", "--text", "<b rror>\nc\n<d>\n"]);
    assert_eq!(printed(&out), "<b rror>\n");
    let out = trex(&["rewrite", "x", "y", "--bytes", "--head", "1", "--record-start", "BEGIN", "--text", "BEGIN x\nBEGIN x\n"]);
    assert_eq!(printed(&out), "BEGIN y\n");
    let out = trex(&["scan", "--bytes", "x", "-C", "record", "--record-start", "BEGIN", "-H", "--text", "BEGIN x\nmore\nBEGIN y\n"]);
    assert!(printed(&out).contains("more"), "{}", stdout(&out));
}

#[test]
fn e_patterns_join_with_no_group_of_their_own() {
    let out = trex(&["scan", "--bytes", "-e", "ab", "-e", "cd", "--text", "ab cd ef"]);
    assert_eq!(printed(&out), "[0..2] \"ab\"\n[3..5] \"cd\"\n");
    let out = trex(&["scan", "--bytes", "-e", "(a)b", "-e", "(c)d", "--format", "[${1}|${2}]", "--text", "ab cd"]);
    assert_eq!(printed(&out), "[a|]\n[|c]\n");
    // A flag holds inside the pattern that wrote it.
    let out = trex(&["scan", "--bytes", "-e", "(?i)ab", "-e", "cd", "--text", "AB CD cd"]);
    assert_eq!(printed(&out), "[0..2] \"AB\"\n[6..8] \"cd\"\n");
    // Brackets closing only in the join are refused.
    let why = refused(&trex(&["scan", "--bytes", "-e", "a)", "-e", "(b", "--text", "ab"]));
    assert!(why.contains("the ')' here closes nothing") && why.contains("\n  a)\n   ^"), "{why}");
    let dir = Dir::new("e");
    dir.write("pats.txt", b"ab\n(c)d\n");
    let out = dir.trex(&["scan", "--bytes", "-f", "pats.txt", "--format", "${0}=${1}", "--text", "ab cd"]);
    assert_eq!(printed(&out), "ab=\ncd=c\n");
}

#[test]
fn a_rewrite_writes_the_file_s_own_bytes_around_its_change() {
    let dir = Dir::new("rewrite");
    dir.write("m.txt", MARKED);
    assert_eq!(printed(&dir.trex(&["rewrite", "hi", "yo", "m.txt", "--bytes"])).as_bytes(), b"\xEF\xBB\xBFyo there\n");

    let out = printed(&dir.trex(&["rewrite", "hi", "yo", "m.txt", "--bytes", "--dry-run"]));
    assert!(out.contains("+\u{feff}yo there"), "{out}");
    assert_eq!(dir.read("m.txt"), MARKED);

    printed(&dir.trex(&["rewrite", "hi", "yo", "m.txt", "--bytes", "--in-place"]));
    assert_eq!(dir.read("m.txt"), b"\xEF\xBB\xBFyo there\n");
    printed(&dir.trex(&["rewrite", r"\xEF\xBB\xBF", "", "m.txt", "--bytes", "--in-place"]));
    assert_eq!(dir.read("m.txt"), b"yo there\n");

    // Under its own bytes a replacement is written as it is; decoded, it is
    // written in the file's encoding.
    dir.write("u.txt", UTF16);
    printed(&dir.trex(&["rewrite", r"h\x00i\x00", "yo", "u.txt", "--bytes", "--in-place"]));
    assert_eq!(dir.read("u.txt"), b"\xFF\xFEyo");
    dir.write("u.txt", UTF16);
    printed(&dir.trex(&["rewrite", "hi", "yo", "u.txt", "--bytes", "--decode", "--in-place"]));
    assert_eq!(dir.read("u.txt"), b"\xFF\xFEy\0o\0");

    // A confined edit counts the file's own lines.
    dir.write("w.txt", b"\xEF\xBB\xBFhi\nhi\n");
    printed(&dir.trex(&["rewrite", "hi", "yo", "w.txt", "--bytes", "--in-place", "--head", "1"]));
    assert_eq!(dir.read("w.txt"), b"\xEF\xBB\xBFyo\nhi\n");

    // A review writes what it accepts.
    dir.write("r.txt", MARKED);
    let reviewed = dir.piped(&["rewrite", "hi", "yo", "r.txt", "--bytes", "-i"], b"y\n");
    assert!(reviewed.status.success(), "{}", stderr(&reviewed));
    assert_eq!(dir.read("r.txt"), b"\xEF\xBB\xBFyo there\n");
}

#[test]
fn a_redaction_masks_what_a_raw_search_finds() {
    let out = trex(&["redact", r"\d{4}", "--bytes", "--text", "pin1234ok"]);
    assert_eq!(printed(&out), "pin****ok");
    let dir = Dir::new("redact");
    dir.write("m.txt", b"\xEF\xBB\xBFpin1234\n");
    printed(&dir.trex(&["redact", r"\d{4}", "m.txt", "--bytes", "--in-place"]));
    assert_eq!(dir.read("m.txt"), b"\xEF\xBB\xBFpin****\n");
}

#[test]
fn a_table_counts_what_a_raw_search_finds() {
    let input = "xaay xbby xaay";
    let count = printed(&trex(&["count-by", "--bytes", "[a-b]+", "${0}", "--text", input]));
    assert_eq!(count.lines().collect::<Vec<_>>(), ["aa   2", "bb   1"]);
    let top = printed(&trex(&["top", "--bytes", "[a-b]+", "${0}", "--text", input]));
    assert_eq!(top.lines().collect::<Vec<_>>(), ["aa   2", "bb   1"]);
    let uniq = printed(&trex(&["uniq", "--bytes", "[a-b]+", "${0}", "--text", input]));
    assert_eq!(uniq.lines().collect::<Vec<_>>(), ["aa", "bb"]);
    let dir = Dir::new("tables");
    dir.write("m.txt", MARKED);
    let at = printed(&dir.trex(&["uniq", "--bytes", "hi", "${start}", "m.txt"]));
    assert_eq!(at, "3\n");
}

#[test]
fn the_grep_flags_read_a_raw_search() {
    let input = "x rror\ny\nz rror rror\n";
    let run = |args: &[&str]| printed(&trex(&[&["scan", "--bytes", "rror"], args, &["--text", input]].concat()));
    assert_eq!(run(&["--count"]), "2\n");
    assert_eq!(run(&["--count-matches"]), "3\n");
    assert_eq!(run(&["-v"]), "y\n");
    assert_eq!(run(&["-m", "1"]), "[2..6] \"rror\"\n");
    assert_eq!(run(&["--passthru", "--color", "never"]), "x rror\ny\nz rror rror\n");
    assert_eq!(run(&["-A", "1", "--color", "never", "-H"]), "1:3: \"rror\"\n2-y\n3:3: \"rror\"\n3:8: \"rror\"\n");
    let line = printed(&trex(&["scan", "--bytes", "rror", "-x", "--text", "a rror\nrror\n"]));
    assert_eq!(line, "[7..11] \"rror\"\n");
    let dir = Dir::new("grep");
    dir.write("a.txt", b"terror\n").write("b.txt", b"none\n");
    assert_eq!(printed(&dir.trex(&["scan", "--bytes", "rror", "-l", "a.txt", "b.txt"])), "a.txt\n");
    assert_eq!(printed(&dir.trex(&["scan", "--bytes", "rror", "-L", "a.txt", "b.txt"])), "b.txt\n");
}

#[test]
fn every_engine_flag_gives_the_search_s_matches() {
    let input = "a needle b needle c";
    let want = "[2..8] \"needle\"\n[11..17] \"needle\"\n";
    for flags in [&["--chunk-size", "3"][..], &["--dual-grain"], &["--cpu"], &["--gpu"]] {
        let out = trex(&[&["scan", "--bytes", "needle", "--text", input], flags].concat());
        assert_eq!(printed(&out), want, "{flags:?}");
    }
}

#[test]
fn an_index_refuses_no_file_for_a_raw_search() {
    let dir = Dir::new("index");
    dir.write("a.txt", b"ERROR\n");
    assert!(dir.trex(&["index", "."]).status.success());
    assert_eq!(printed(&dir.trex(&["scan", "\"RRO\"", "-l", ".", "--sort", "path"])), "");
    let listed = printed(&dir.trex(&["scan", "--bytes", "RRO", "-l", ".", "--sort", "path"]));
    assert_eq!(slashed(&listed), "./a.txt\n");
}

#[test]
fn an_explanation_names_the_raw_search() {
    let out = printed(&trex(&["scan", "--bytes", "ab", "--explain", "--text", "abc"]));
    assert!(out.contains("route: a raw search"), "{out}");
}
