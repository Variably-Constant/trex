//! The default command, `trex PATTERN [FILE]...`: a pattern of words without
//! quotes, and the table options, which count the matches that the lines of the
//! same command show.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const LOG: &str = "2026-03-02T09:00:01Z user=ann msg=\"login ok\" ms=12 status 200\n\
                   2026-03-02T09:00:02Z user=bob msg=\"login failed\" ms=340 status 404\n\
                   2026-03-02T09:00:03Z ERROR disk full on 10.0.0.7\n\
                   2026-03-02T10:00:04Z user=ann msg='the \"disk full\" login' ms=9 status 200\n\
                   2026-03-02T10:00:05Z ERRORS counted: 1000057, status 404\n";

/// What a run printed, and its exit status.
struct Ran {
    out: String,
    err: String,
    status: Option<i32>,
}

/// A folder of one test, removed on drop.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("trex/default-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Dir(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> &Dir {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().expect("a file has a folder")).expect("create the folder");
        std::fs::write(path, bytes).expect("write input");
        self
    }

    /// `trex ARGS` in this folder, with `stdin` piped in, or no standard input.
    fn trex(&self, args: &[&str], stdin: Option<&str>) -> Ran {
        let mut child = Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(args)
            .current_dir(&self.0)
            .env("TREX_RESIDENT", "off")
            .env_remove("NO_COLOR")
            .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run trex");
        if let Some(text) = stdin {
            match child.stdin.take().expect("a pipe").write_all(text.as_bytes()) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::BrokenPipe => {}
                Err(e) => panic!("writing the standard input: {e}"),
            }
        }
        let done = child.wait_with_output().expect("trex finishes");
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
        Ran { out: text(&done.stdout), err: text(&done.stderr), status: done.status.code() }
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("remove temp dir");
    }
}

/// The CRC-32 of `bytes` that a zip and a gzip file have.
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &b| {
        (0..8).fold(crc ^ u32::from(b), |crc, _| if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 })
    })
}

/// `bytes` as a gzip file with one stored block.
fn gzip(bytes: &[u8]) -> Vec<u8> {
    let len = u16::try_from(bytes.len()).expect("short");
    let head = [0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 0xFF, 1];
    [&head[..], &len.to_le_bytes(), &(!len).to_le_bytes(), bytes, &crc32(bytes).to_le_bytes(), &u32::from(len).to_le_bytes()].concat()
}

/// The file `name` of the documentation's examples.
fn documented(name: &str) -> Vec<u8> {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/documented");
    std::fs::read(folder.join(name)).expect("a file of the documentation's examples")
}

/// A zip archive with the one stored file `name`.
fn archive(name: &str, bytes: &[u8]) -> Vec<u8> {
    let crc = crc32(bytes);
    let (len, name_len) = (u32::try_from(bytes.len()).expect("short"), u16::try_from(name.len()).expect("short"));
    let mut fields = Vec::new();
    for two in [20u16, 0, 0, 0, 0x5A21] {
        fields.extend(two.to_le_bytes());
    }
    for four in [crc, len, len] {
        fields.extend(four.to_le_bytes());
    }
    fields.extend(name_len.to_le_bytes());
    fields.extend(0u16.to_le_bytes());
    let mut zip = [b"PK\x03\x04", &fields[..], name.as_bytes(), bytes].concat();
    let directory = u32::try_from(zip.len()).expect("short");
    zip.extend(b"PK\x01\x02\x14\x00");
    zip.extend(&fields);
    zip.extend([0u8; 14]);
    zip.extend(name.as_bytes());
    let size = u32::try_from(zip.len()).expect("short") - directory;
    zip.extend(b"PK\x05\x06\x00\x00\x00\x00\x01\x00\x01\x00");
    zip.extend(size.to_le_bytes());
    zip.extend(directory.to_le_bytes());
    zip.extend([0u8; 2]);
    zip
}

/// A folder with a log, the same log with Windows line ends, one in UTF-16, a
/// binary file and an archive, a word of the log in each of them.
fn logs(tag: &str) -> Dir {
    let dir = Dir::new(tag);
    let wide: Vec<u8> = [0xFFu8, 0xFE].into_iter().chain(LOG.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    dir.write("app.log", LOG.as_bytes())
        .write("old/windows.log", LOG.replace('\n', "\r\n").as_bytes())
        .write("old/wide.log", &wide)
        .write("old/raw.dat", b"ERROR disk\0 full login\n")
        .write("old/last.zip", &archive("last.log", LOG.as_bytes()));
    dir
}

/// The table a run of `--count-by '${0}'` prints for the matches `lines` gives,
/// one a line.
fn table_of(lines: &str) -> String {
    let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
    for line in lines.lines() {
        *counts.entry(line).or_default() += 1;
    }
    let width = counts.keys().map(|key| key.chars().count()).max().unwrap_or(3).max(3);
    counts.iter().map(|(key, count)| format!("{key}{}  {count}\n", " ".repeat(width - key.chars().count()))).collect()
}

const PATTERNS: [&[&str]; 14] = [
    &["ERROR"],
    &["login"],
    &["disk full"],
    &["10.0.0.7"],
    &["-i", "error"],
    &["-t", "\\W"],
    &["-t", "\\N"],
    &["\\W:w \"=\" \\N:n"],
    &["\\W:w \"=\" ."],
    &["\\T:time .* \\N{>=400}"],
    &["\\T:time .*? \\N{>=400}"],
    &["-P", "ERR[A-Z]+"],
    &["-P", "[a-z]+=[^ ]*"],
    &["-P", "l*"],
];

/// Over a folder, a file, the working folder and a pipe, the table of the whole
/// matches is the table of what `-o` prints.
#[test]
fn a_table_counts_the_matches_that_o_prints() {
    let dir = logs("tables");
    let everywhere: [(&[&str], Option<&str>); 6] =
        [(&["."], None), (&["old"], None), (&["app.log"], None), (&["app.log", "old/wide.log"], None), (&[], None), (&[], Some(LOG))];
    for pattern in PATTERNS {
        for (paths, piped) in everywhere {
            let shown = dir.trex(&[&["-o", "--no-filename"], pattern, paths].concat(), piped);
            let counted = dir.trex(&[pattern, &["--count-by", "${0}"], paths].concat(), piped);
            assert_eq!(counted.out, table_of(&shown.out), "{pattern:?} over {paths:?}: {}{}", shown.err, counted.err);
        }
    }
}

/// A file's name and a match's line in a table are those of the lines.
#[test]
fn a_table_names_the_files_and_lines_as_the_lines_do() {
    let dir = logs("names");
    for paths in [&["."][..], &["old"], &["app.log", "old/windows.log"], &[]] {
        let shown = dir.trex(&[&["-o", "-n", "login"], paths].concat(), None);
        let places: Vec<&str> = shown.out.lines().filter_map(|line| line.strip_suffix(":login")).collect();
        assert!(!places.is_empty(), "{paths:?}: {}", shown.err);
        let counted = dir.trex(&[&["login", "--count-by", "${path}:${line}"], paths].concat(), None);
        assert_eq!(counted.out, table_of(&places.join("\n")), "{paths:?}");
    }
    let window = dir.trex(&["login", "--lines", "2..4", "--count-by", "${line}", "app.log"], None);
    assert_eq!(window.out, table_of("2\n4"));
}

/// The table commands compare each input whole, so a match can cover lines.
#[test]
fn the_table_commands_compare_each_input_whole() {
    let dir = logs("whole");
    let pattern = "\\T:time .* \\N{>=400}";
    assert_eq!(dir.trex(&["count-by", pattern, "${time:hour}", "app.log"], None).out, table_of("09"));
    assert_eq!(dir.trex(&[pattern, "--count-by", "${time:hour}", "app.log"], None).out, table_of("09\n10"));
}

/// A binary file with a match is named where the default command names one. The
/// file in an archive is an input of its own, and with `--no-open` the archive is
/// one binary file.
#[test]
fn a_table_names_a_binary_file_that_it_leaves_out() {
    let dir = logs("binary");
    let both: [(&[&str], &[&str]); 2] = [(&[], &["old/raw.dat"]), (&["--no-open"], &["old/last.zip", "old/raw.dat"])];
    for pattern in ["ERROR", "ERR[A-Z]+"] {
        for (switches, binary) in both {
            let lines = dir.trex(&[&[pattern], switches, &["old"]].concat(), None);
            let named: Vec<&str> = lines.err.lines().filter_map(|line| line.strip_suffix(": binary file matches")?.split(": ").nth(1)).collect();
            assert_eq!(named, binary, "{pattern}: {}", lines.err);
            let table = dir.trex(&[&[pattern, "--count-by", "${path}"], switches, &["old"]].concat(), None);
            let notes: String = named.iter().map(|name| format!("trex: {name}: binary file matches, so the table leaves it out; --binary counts it\n")).collect();
            assert_eq!(table.err, notes, "{pattern}");
            assert!(table.out.contains("old/wide.log") && !table.out.contains("raw.dat"), "{pattern}: {}", table.out);
            assert_eq!(table.out.contains("old/last.zip/last.log"), switches.is_empty(), "{pattern}: {}", table.out);
        }
    }
    let ran = dir.trex(&["ERROR", "--binary", "--count-by", "${path}", "old"], None);
    assert!(ran.out.contains("old/raw.dat") && ran.err.is_empty(), "{}{}", ran.out, ran.err);
    let ran = dir.trex(&["ERROR", "--count-by", "${path}", "old/raw.dat"], None);
    assert_eq!((ran.status, ran.err.as_str()), (Some(1), "trex: old/raw.dat holds a NUL byte and is binary; --binary scans it\n"));
}

/// Three lines of the day `n`.
fn day(n: u32) -> String {
    format!("day {n} start\nday {n} ERROR disk {n}\nday {n} end\n")
}

/// The inputs of [`four_days`], the first with the lines of day 1.
const DAYS: [&str; 4] = ["logs/app.log", "logs/app.log.1.gz", "logs/old.zip/sub/b.log", "logs/older.zip/c.log.gz"];

/// A folder with a log of each of four days: plain, compressed, in an archive, and
/// compressed in an archive.
fn four_days(tag: &str) -> Dir {
    let dir = Dir::new(tag);
    dir.write("logs/app.log", day(1).as_bytes())
        .write("logs/app.log.1.gz", &gzip(day(2).as_bytes()))
        .write("logs/old.zip", &archive("sub/b.log", day(3).as_bytes()))
        .write("logs/older.zip", &archive("c.log.gz", &gzip(day(4).as_bytes())));
    dir
}

/// A compressed file is searched as the text in it, under its own name, and an
/// archive as the files in it, in a folder and where the command names them.
#[test]
fn a_compressed_file_and_an_archive_are_searched_inside() {
    let dir = four_days("inside");
    let run = |args: &[&str]| {
        let ran = dir.trex(args, None);
        assert_eq!((ran.err.as_str(), ran.status), ("", Some(0)), "{args:?}: {}", ran.out);
        ran.out
    };
    let each = |line: &dyn Fn(&str, u32) -> String| -> String { DAYS.iter().zip(1..).map(|(name, n)| line(name, n)).collect() };
    let lines = each(&|name, n| format!("{name}:2:day {n} ERROR disk {n}\n"));
    for paths in [&["logs"][..], &[], &["logs/app.log", "logs/app.log.1.gz", "logs/old.zip", "logs/older.zip"]] {
        assert_eq!(run(&[&["-n", "ERROR"], paths].concat()), lines, "{paths:?}");
    }
    assert_eq!(run(&["-c", "day", "logs"]), each(&|name, _n| format!("{name}:3\n")));
    assert_eq!(run(&["-l", "ERROR", "logs"]), each(&|name, _n| format!("{name}\n")));
    assert_eq!(run(&["-C1", "--no-filename", "ERROR", "logs"]), (1..=4).map(day).collect::<Vec<_>>().join("--\n"));
    assert_eq!(run(&["--last", "1", "-n", "day", "logs"]), each(&|name, n| format!("{name}:3:day {n} end\n")));
    assert_eq!(run(&["--lines", "2..2", "-n", "day", "logs"]), lines);
    assert_eq!(run(&["-q", "disk 4", "logs"]), "");
    assert_eq!(run(&["ERROR", "--count-by", "${path}", "logs"]), table_of(&DAYS.join("\n")));
    // The one input that the command names has no name before its lines, and a file
    // in an archive or a folder that it names does.
    assert_eq!(run(&["-n", "ERROR", "logs/app.log.1.gz"]), "2:day 2 ERROR disk 2\n");
    assert_eq!(run(&["-n", "ERROR", "logs/old.zip/sub/b.log"]), "2:day 3 ERROR disk 3\n");
    for path in ["logs/old.zip", "logs/old.zip/sub"] {
        assert_eq!(run(&["-n", "ERROR", path]), "logs/old.zip/sub/b.log:2:day 3 ERROR disk 3\n", "{path}");
    }
}

/// With `--no-open` a compressed file and an archive are the binary files that they
/// are. One that cannot be read is named in a message, and the rest are searched.
/// The files in an archive decide how a pattern of both kinds is read.
#[test]
fn an_archive_is_kept_whole_or_named_where_it_is_broken() {
    let dir = four_days("whole-or-broken");
    let whole = dir.trex(&["--no-open", "ERROR", "logs"], None);
    let binary: String = ["logs/app.log.1.gz", "logs/old.zip", "logs/older.zip"].map(|name| format!("trex: {name}: binary file matches\n")).concat();
    assert_eq!((whole.out.as_str(), whole.err.as_str(), whole.status), ("logs/app.log:day 1 ERROR disk 1\n", binary.as_str(), Some(0)));
    let tie = dir.trex(&["-o", "y 3", "logs/old.zip"], None);
    assert_eq!(tie.out, "logs/old.zip/sub/b.log:y 3\n".repeat(3), "{}", tie.err);
    assert!(tie.err.contains("this kind finds a match in logs/old.zip where the other finds none"), "{}", tie.err);
    dir.write("logs/broken.gz", &gzip(day(5).as_bytes())[..30]);
    let broken = dir.trex(&["-c", "ERROR", "logs"], None);
    assert!(broken.err.starts_with("trex: logs/broken.gz: ") && broken.err.lines().count() == 1, "{}", broken.err);
    assert_eq!(broken.status, Some(2));
    assert!(DAYS.iter().all(|name| broken.out.contains(&format!("{name}:1\n"))), "{}", broken.out);
}

/// Every command that reads text reads a compressed file as the text in it, and
/// one that writes says that it does not write there.
#[test]
fn every_command_reads_a_compressed_file_as_its_text() {
    let dir = Dir::new("compressed");
    dir.write("a.log", day(1).as_bytes()).write("b.log.gz", &gzip(day(1).as_bytes()));
    let commands: [&[&str]; 10] = [
        &["scan", "ERROR"],
        &["scan", "--count", "\\N"],
        &["count-by", "\\W", "${0}"],
        &["redact", "\\N"],
        &["rewrite", "ERROR", "WARN"],
        &["templates"],
        &["head", "2"],
        &["tail", "1"],
        &["lines", "2..2"],
        &["--spans", "ERROR"],
    ];
    for command in commands {
        let read = |name: &str| dir.trex(&[command, &[name]].concat(), None);
        let (plain, compressed) = (read("a.log"), read("b.log.gz"));
        assert!(!plain.out.is_empty(), "{command:?}: {}", plain.err);
        assert_eq!((compressed.out, compressed.err, compressed.status), (plain.out, plain.err, plain.status), "{command:?}");
    }
    // The commands that measure a text, too. With --no-open they measure the bytes of
    // the compressed file.
    dir.write("c/old.zip", &archive("a.log", day(1).as_bytes()));
    for command in ["context", "magnitude", "spectral", "memory", "observe", "seam", "echo"] {
        let measured = dir.trex(&[command, "a.log"], None);
        assert!(measured.out.starts_with(&format!("trex {command}")) && measured.err.is_empty(), "{command}: {}{}", measured.out, measured.err);
        for path in ["b.log.gz", "c/old.zip/a.log"] {
            assert_eq!(dir.trex(&[command, path], None).out, measured.out, "{command} {path}");
        }
        assert_ne!(dir.trex(&[command, "b.log.gz", "--no-open"], None).out, measured.out, "{command}");
    }
    assert_eq!(dir.trex(&["context", "c"], None).err, "trex: c: a folder, not a file\n");
    assert_eq!(dir.trex(&["scan", "--files", ".", "-g", "!c"], None).out.replace('\\', "/"), "./a.log\n./b.log.gz\n");
    let written = dir.trex(&["redact", "ERROR", "b.log.gz", "--in-place"], None);
    assert_eq!((written.status, written.err.as_str()), (Some(1), "trex: b.log.gz: a compressed file is read, not written\n"));
    // A match is there, so no line says that there is none.
    dir.write("c.zip", &archive("c.log", day(3).as_bytes())).write("d.log", b"day 4\n");
    let written = dir.trex(&["rewrite", "ERROR", "WARN", "c.zip", "d.log", "--in-place"], None);
    assert_eq!((written.status, written.err.as_str()), (Some(1), "trex: c.zip/c.log: a member of an archive is read, not written\n"));
    let followed = dir.trex(&["tail", "1", "-f", "b.log.gz"], None);
    assert_eq!(followed.err, "trex: b.log.gz: a compressed file is listed once and not followed\n");
}

/// A program and a database that the command names are searched part by part, the
/// part's name before each line: a line of a program ends at a NUL byte too, and a
/// row of a table is a line. In a folder, and with `--no-open`, each is one binary
/// file. An edit of a binary part is refused.
#[test]
fn a_program_and_a_database_that_are_named_are_searched_by_their_parts() {
    let dir = Dir::new("parts");
    dir.write("libreport.so", &documented("libreport.so")).write("shop.db", &documented("shop.db"));
    let run = |args: &[&str]| {
        let ran = dir.trex(args, None);
        assert_eq!((ran.err.as_str(), ran.status), ("", Some(0)), "{args:?}: {}", ran.out);
        ran.out
    };
    assert_eq!(run(&["-n", "connection", "libreport.so"]), "libreport.so/.rodata:6:connection to 192.0.2.15:9100 failed\n");
    let line = "6:connection to 192.0.2.15:9100 failed\n";
    let around = format!("5-cannot open the settings file\n{line}");
    let of_part: [(&[&str], &str); 5] = [
        (&["-n"], line),
        (&["-n", "--lines", "6..6"], line),
        (&["-n", "--lines", "2.."], line),
        (&["-n", "-B1", "--lines", "4..7"], &around),
        (&["-b", "-o"], "152:connection\n"),
    ];
    for (switches, want) in of_part {
        assert_eq!(run(&[switches, &["connection", "libreport.so/.rodata"]].concat()), want, "{switches:?}");
    }
    assert_eq!(dir.trex(&["--lines", "1..5", "connection", "libreport.so/.rodata"], None).status, Some(1));
    assert_eq!(run(&["--first", "1", "shop.db/orders"]), run(&["head", "1", "shop.db/orders"]));
    assert_eq!(dir.trex(&["--last", "1", "libreport.so/.rodata"], None).err, "trex: libreport.so/.rodata holds a NUL byte and is binary; --binary prints it\n");
    assert_eq!(run(&["refunded", "shop.db"]), "shop.db/orders:4411\t2\t120\trefunded\tdamaged in transit\n");
    assert_eq!(run(&["-o", "\\{email}", "shop.db/customers"]), "anna@example.com\nben@example.com\ncarla@example.org\n");
    assert_eq!(run(&["\\{email}", "--count-by", "${path}", "shop.db"]), table_of(&["shop.db/customers"; 3].join("\n")));
    assert_eq!(run(&["scan", "refunded", "shop.db"]), "shop.db/orders:2:12: \"refunded\"\n");
    assert_eq!(run(&["scan", "--count", "connection", "libreport.so"]), "libreport.so/.rodata:1\n");
    for args in [&["connection"][..], &["--no-open", "connection", "libreport.so"]] {
        let ran = dir.trex(args, None);
        assert_eq!((ran.out.as_str(), ran.err.as_str()), ("", "trex: libreport.so: binary file matches\n"), "{args:?}");
    }
    assert_eq!(run(&["scan", "connection", "."]), "", "a scan of a folder passes over a program");
    let refused = dir.trex(&["redact", "connection", "libreport.so/.rodata"], None);
    assert_eq!(refused.err, "trex: libreport.so/.rodata holds a NUL byte and is binary; --binary redacts it\n");
}

/// Without a path the reports search the working folder, or what is piped in.
#[test]
fn the_reports_search_the_working_folder_where_no_path_is_named() {
    let dir = Dir::new("here");
    dir.write("app.log", LOG.as_bytes());
    let spans = dir.trex(&["--spans", "ERROR"], None);
    assert!(spans.out.contains("app.log:3:22: \"ERROR\""), "{}{}", spans.out, spans.err);
    let text = dir.trex(&["--spans", "ERROR", "--text", "an ERROR"], None);
    assert_eq!(text.out, "[3..8] \"ERROR\"\n");
    let piped = dir.trex(&["ERROR", "--count-by", "${path}"], Some("ERROR\n"));
    assert_eq!(piped.out, table_of("-"));
}

/// A pattern of words alone finds their text wherever the command reads it, and
/// a word finds the whole word.
#[test]
fn words_without_quotes_are_found_in_a_file_a_folder_and_a_pipe() {
    let dir = Dir::new("words");
    dir.write("app.log", LOG.as_bytes());
    for (pattern, lines) in [("ERROR", &[3][..]), ("disk full", &[3, 4]), ("10.0.0.7", &[3]), ("status 404", &[2, 5]), ("404", &[2, 5])] {
        let want: String = lines.iter().map(|&n: &usize| format!("{n}\n")).collect();
        for (paths, piped) in [(&["app.log"][..], None), (&["."], None), (&[], None), (&[], Some(LOG))] {
            let ran = dir.trex(&[&["-n", "-o", "--no-filename", pattern], paths].concat(), piped);
            let found: String = ran.out.lines().filter_map(|line| line.split_once(':')).map(|(n, _text)| format!("{n}\n")).collect();
            assert_eq!(found, want, "{pattern} over {paths:?}: {}{}", ran.out, ran.err);
        }
    }
}

/// A pattern without a token selects every line, as an empty pattern does in
/// grep, and prints no message about how it was read.
#[test]
fn an_empty_pattern_selects_every_line() {
    let dir = Dir::new("empty");
    let text = "one\n\nthree 3\n";
    dir.write("a.txt", text.as_bytes());
    for args in [&["", "a.txt"][..], &["-e", "", "a.txt"], &["()", "a.txt"], &["-e", "", "-e", "\\N", "a.txt"]] {
        let ran = dir.trex(args, None);
        assert_eq!((ran.out.as_str(), ran.err.as_str(), ran.status), (text, "", Some(0)), "{args:?}");
    }
    assert_eq!(dir.trex(&["-n", "", "a.txt"], None).out, "1:one\n2:\n3:three 3\n");
    assert_eq!(dir.trex(&["-c", ""], Some(text)).out, "3\n");
    let explained = dir.trex(&["--explain", "", "a.txt"], None).err;
    assert!(explained.contains("read '' as a regular expression: a TREX pattern without a token finds nothing"), "{explained}");
}

/// In a token pattern a word without quotes is the one word, in every command.
#[test]
fn a_word_without_quotes_is_that_word_in_every_command() {
    let dir = Dir::new("commands");
    let text = "ERROR 7 ERRORS ERROR 8";
    let run = |args: &[&str]| dir.trex(&[args, &["--text", text]].concat(), None).out;
    assert_eq!(run(&["scan", "ERROR"]), "[0..5] \"ERROR\"\n[15..20] \"ERROR\"\n");
    assert_eq!(run(&["scan", "ERROR \\N"]), run(&["scan", "\"ERROR\" \\N"]));
    assert_eq!(run(&["count-by", "ERROR", "${0}"]), table_of("ERROR\nERROR"));
    assert_eq!(run(&["redact", "ERROR"]), "***** 7 ERRORS ***** 8");
    assert_eq!(run(&["rewrite", "ERROR", "warning"]), "warning 7 ERRORS warning 8");
    assert_eq!(dir.trex(&["scan", "ab+", "--text", "ab ab abb"], None).out, "[0..5] \"ab ab\"\n");
}

/// A text in quotes that is several tokens is found as it is written, with its
/// spaces, and not as a part of a longer word, also inside a quoted string.
#[test]
fn a_quoted_text_of_several_tokens_is_found_as_written() {
    let dir = Dir::new("quoted");
    let text = "map a -> b, order=7 border=8\n\
                note=\"disk full now\" disk  full mydisk full\n\
                note='x -> y' DISK FULL\n";
    dir.write("a.log", text.as_bytes());
    let found = |args: &[&str]| dir.trex(&[&["-o", "-n"], args, &["a.log"]].concat(), None).out;
    assert_eq!(found(&["\"->\""]), "1:->\n3:->\n");
    assert_eq!(found(&["\"order=\""]), "1:order=\n");
    assert_eq!(found(&["\"disk full\""]), "2:disk full\n");
    assert_eq!(found(&["-i", "\"disk full\""]), "2:disk full\n3:DISK FULL\n");
    assert_eq!(found(&["[\"->\" \"order=\"]"]), "1:->\n1:order=\n3:->\n");
    let given = |args: &[&str]| dir.trex(&[args, &["--text", "x = 5, y  = 6"]].concat(), None).out;
    assert_eq!(given(&["scan", "\"x = \":left \\N"]), "[0..5] \"x = 5\"  captures: left=\"x = \"\n");
    assert_eq!(given(&["rewrite", "\" = \"", ": "]), "x: 5, y  = 6");
    let refused = dir.trex(&["scan", "\"disk full\"~1", "a.log"], None);
    assert!(refused.err.contains("takes no ~ with a number"), "{}", refused.err);
}

/// Lines with everyday text that is no pattern, or a pattern of something else.
const TYPED: &str = "echo $HOME\nif foo() {\nprice $100 or $1000\nhello {{ user }}\npath C:\\Users\\ann\n * @return the value\n\
                     run ${HOME}\ntwo mirrors\narr[a-z\nMIRRORS\n";

/// What the command says before it searches for a text as typed.
fn typed_instead(why: &str) -> String {
    format!("trex: {why}, so this searches for the text as typed; -F does so without this message\n")
}

/// A text that neither kind of pattern takes, one whose pattern can never
/// match, and one whose pattern finds nothing are searched for as typed, in a
/// file, in a folder and in piped input, and a message says why.
#[test]
fn a_text_is_searched_for_as_typed_where_its_pattern_finds_nothing() {
    let dir = Dir::new("typed");
    dir.write("a.txt", TYPED.as_bytes());
    let invalid = |text: &str| typed_instead(&format!("'{text}' is not a valid pattern of either kind"));
    let never = |text: &str| typed_instead(&format!("'{text}' as a regular expression never matches, since $ is the end of a line"));
    let cases = [
        ("{{ user }}", 4, invalid("{{ user }}")),
        ("C:\\Users", 5, invalid("C:\\Users")),
        ("* @return", 6, invalid("* @return")),
        ("${HOME}", 7, invalid("${HOME}")),
        ("[a-z", 9, invalid("[a-z")),
        ("$HOME", 1, never("$HOME")),
        ("$100", 3, never("$100")),
        ("foo() {", 2, typed_instead("'foo() {' as a TREX pattern finds nothing here")),
        ("mirror", 8, typed_instead("'mirror' is not here as a whole word")),
    ];
    for (text, line, said) in &cases {
        let want = format!("{line}:{}\n", TYPED.lines().nth(line - 1).expect("a line of the text"));
        for (paths, piped) in [(&["a.txt"][..], None), (&["--no-filename", "."], None), (&["--no-filename"], None), (&[], Some(TYPED))] {
            let ran = dir.trex(&[&["-n", *text], paths].concat(), piped);
            assert_eq!((ran.out.as_str(), ran.err.as_str(), ran.status), (want.as_str(), said.as_str(), Some(0)), "{text} over {paths:?}");
        }
        let named = dir.trex(&["-n", "-F", *text, "a.txt"], None);
        assert_eq!((named.out.as_str(), named.err.as_str()), (want.as_str(), ""), "{text}");
    }
}

/// A text that is not there either gives what the pattern alone gives: status 1
/// for a pattern without a match, and the mistakes with status 2 for a text that
/// is no pattern. A switch that names the kind keeps to it.
#[test]
fn a_text_that_is_not_there_as_typed_either_is_reported_as_its_pattern_is() {
    let dir = Dir::new("typed-absent");
    dir.write("a.txt", TYPED.as_bytes());
    for (paths, piped) in [(&["a.txt"][..], None), (&[], Some(TYPED))] {
        let run = |text: &str| dir.trex(&[&[text], paths].concat(), piped);
        for text in ["nobody", "bar() {", "no such text", "\\E"] {
            let ran = run(text);
            assert_eq!((ran.out.as_str(), ran.err.as_str(), ran.status), ("", "", Some(1)), "{text} over {paths:?}");
        }
        let ran = run("$NOBODY");
        assert_eq!((ran.out.as_str(), ran.status), ("", Some(1)));
        assert_eq!(ran.err, typed_instead("'$NOBODY' as a regular expression never matches, since $ is the end of a line"));
        let ran = run("{{ nobody }}");
        assert_eq!((ran.out.as_str(), ran.status), ("", Some(2)));
        let said = typed_instead("'{{ nobody }}' is not a valid pattern of either kind");
        assert!(ran.err.starts_with(&format!("{said}trex: the text is not here either; as a TREX pattern: pattern error at byte 2: ")), "{}", ran.err);
        assert!(ran.err.contains("trex: as a regular expression: pattern error at byte 2: "), "{}", ran.err);
        for args in [&["-t", "mirror"][..], &["-P", "$HOME"], &["-P", "mirrored"]] {
            let ran = dir.trex(&[args, paths].concat(), piped);
            assert_eq!((ran.out.as_str(), ran.err.as_str(), ran.status), ("", "", Some(1)), "{args:?} over {paths:?}");
        }
    }
}

/// The text as typed is searched for under every switch as `-F` searches for
/// it, the switches that print without a match among them, and what a file
/// cannot give is said once.
#[test]
fn the_text_as_typed_is_searched_for_under_every_switch() {
    let dir = Dir::new("typed-switches");
    dir.write("a.txt", TYPED.as_bytes()).write("sub/b.txt", b"nothing of it\n");
    let word = typed_instead("'mirror' is not here as a whole word");
    let patterns = [("mirror", word.clone()), ("$HOME", typed_instead("'$HOME' as a regular expression never matches, since $ is the end of a line"))];
    for (text, said) in &patterns {
        for switches in [&["-c"][..], &["-l"], &["-L"], &["-q"], &["-o", "-b"], &["-i", "-n"], &["-v", "-n"], &["-A", "1"], &["--first", "1"], &["--last", "1"], &["--color=always"]] {
            for (paths, piped) in [(&["."][..], None), (&["a.txt", "sub/b.txt"], None), (&[], Some(TYPED))] {
                if switches == ["-v", "-n"] && piped.is_some() && *text == "mirror" {
                    continue;
                }
                let ran = dir.trex(&[switches, &[*text], paths].concat(), piped);
                let named = dir.trex(&[switches, &["-F", *text], paths].concat(), piped);
                assert_eq!((&ran.out, ran.status), (&named.out, named.status), "{switches:?} {text} over {paths:?}");
                assert_eq!(&ran.err, said, "{switches:?} {text} over {paths:?}");
            }
        }
    }
    // The lines of piped input under -v are printed before its end says that the
    // word is not in it.
    let ran = dir.trex(&["-v", "mirror"], Some(TYPED));
    assert_eq!((ran.out.as_str(), ran.status), (TYPED, Some(0)));
    assert_eq!(ran.err, "trex: 'mirror' is not here as a whole word, so every line is printed; the text as typed is here, and -F leaves out its lines\n");
    let ran = dir.trex(&["-n", "-e", "mirror", "-e", "{{ user }}", "-e", "nobody", "a.txt"], None);
    assert_eq!(ran.out, "4:hello {{ user }}\n");
    assert_eq!(ran.err, typed_instead("'{{ user }}' is not a valid pattern of either kind"));
    let ran = dir.trex(&["-n", "-e", "mirror", "-e", "foo() {", "a.txt"], None);
    assert_eq!(ran.out, "2:if foo() {\n8:two mirrors\n");
    assert_eq!(ran.err, "trex: the patterns find nothing here, so this searches for their texts as typed; -F does so without this message\n");
    let ran = dir.trex(&["mirror", "a.txt", "gone.txt"], None);
    assert_eq!((ran.out.as_str(), ran.status), ("a.txt:two mirrors\n", Some(2)));
    assert_eq!(ran.err.matches("gone.txt").count(), 1, "{}", ran.err);
    assert!(ran.err.ends_with(&word), "{}", ran.err);
}

/// The reports of `--spans` and the tables search for the text as typed too,
/// and take `-F` for it.
#[test]
fn a_report_and_a_table_search_for_the_text_as_typed() {
    let dir = Dir::new("typed-reports");
    dir.write("a.txt", TYPED.as_bytes());
    let word = typed_instead("'mirror' is not here as a whole word");
    let never = typed_instead("'$HOME' as a regular expression never matches, since $ is the end of a line");
    let invalid = typed_instead("'{{ user }}' is not a valid pattern of either kind");
    for (text, start, said) in [("mirror", 114, &word),("$HOME", 5, &never), ("{{ user }}", 48, &invalid)] {
        let end = start + text.len();
        for (args, want) in [
            (&["--spans"][..], format!("[{start}..{end}] \"{text}\"\n")),
            (&["--spans", "--json"], format!("[{{\"start\":{start},\"end\":{end},\"text\":\"{text}\",\"captures\":{{}}}}]\n")),
            (&["--spans", "-c"], "1\n".to_string()),
            (&["--spans", "-l"], "a.txt\n".to_string()),
            (&["--spans", "-L"], String::new()),
            (&["--spans", "--format", "${0}!"], format!("{text}!\n")),
            (&["--count-by", "${0}"], table_of(text)),
            (&["--top", "${0}"], table_of(text)),
        ] {
            let ran = dir.trex(&[args, &[text, "a.txt"]].concat(), None);
            assert_eq!((ran.out.as_str(), ran.err.as_str()), (want.as_str(), said.as_str()), "{args:?} {text}");
            let named = dir.trex(&[args, &["-F", text, "a.txt"]].concat(), None);
            assert_eq!((named.out.as_str(), named.err.as_str()), (want.as_str(), ""), "{args:?} -F {text}");
        }
        let given = dir.trex(&["--spans", text, "--text", &format!("an x{text}s")], None);
        assert_eq!((given.out, given.err.as_str()), (format!("[4..{}] \"{text}\"\n", 4 + text.len()), said.as_str()));
    }
    let ran = dir.trex(&["--spans", "nobody", "a.txt"], None);
    assert_eq!((ran.out.as_str(), ran.err.as_str(), ran.status), ("no match\n", "", Some(0)));
    let ran = dir.trex(&["--spans", "{{ nobody }}", "a.txt"], None);
    assert_eq!((ran.out.as_str(), ran.status), ("", Some(2)));
    assert!(ran.err.contains("trex: the text is not here either; as a TREX pattern: "), "{}", ran.err);
    // Piped input is read once, so the message names the switch in place of a
    // second search.
    let ran = dir.trex(&["--spans", "mirror"], Some(TYPED));
    assert_eq!(ran.out, "no match\n");
    assert_eq!(ran.err, "trex: 'mirror' is not here as a whole word; the text as typed is here, and -F searches for it\n");
}

/// A pattern can have the names that the run declares, in the default command
/// and in `trex grep -t`: from a pattern file, from a folder of them, and from
/// each switch that declares one.
#[test]
fn a_pattern_has_the_names_that_the_run_declares() {
    let dir = Dir::new("declared");
    let log = "OPS-4711 opened for C-12\nnothing here\nmsg=\"OPS-9 closed\" status 1\n";
    dir.write("support.log", log.as_bytes()).write("names/support.trex", b"shape ticket = `OPS-\\d{1,6}`\nshape customer = `C-\\d{1,6}`\n");
    let (opened, closed) = ("OPS-4711 opened for C-12\n", "msg=\"OPS-9 closed\" status 1\n");
    let both = format!("{opened}{closed}");
    let shape = "ticket = `OPS-\\d{1,6}`";
    let cases: [(&[&str], &str); 14] = [
        (&["\\{ticket}", "--lib", "names/support.trex"], &both),
        (&["\\{ticket}", "--lib=names"], &both),
        (&["--shape", shape, "\\{ticket}"], &both),
        (&["--shape-after", shape, "\\{ticket}"], &both),
        (&["--shape=ticket = `OPS-\\d{1,6}`", "\\{ticket}"], &both),
        (&["--declare", "shape ticket = `OPS-\\d{1,6}`", "\\{ticket} opened"], opened),
        (&["--lib", "names", "--kind", "visit = \\{ticket} \"closed\"", "\\{visit}"], closed),
        (&["--lib", "names", "--let", "who = \"for\" \\{customer}", "\\{who}"], opened),
        (&["--lib", "names", "-o", "\\{ticket}"], "OPS-4711\nOPS-9\n"),
        (&["--lib", "names", "-c", "\\{ticket}"], "2\n"),
        (&["--lib", "names", "-v", "\\{ticket}"], "nothing here\n"),
        (&["--lib", "names", "\\{ticket}", "--last", "1"], closed),
        (&["--lib", "names", "-e", "\\{customer}", "-e", "/status/"], &both),
        (&["grep", "-t", "--lib", "names", "\\{ticket}"], &both),
    ];
    for (args, out) in cases {
        let ran = dir.trex(&[args, &["support.log"]].concat(), None);
        assert_eq!((ran.out.as_str(), ran.err.as_str(), ran.status), (out, "", Some(0)), "{args:?}");
    }
    assert_eq!(dir.trex(&["\\{ticket}", "--lib", "names"], Some(log)).out, both, "a pipe");
    let here = dir.trex(&["\\{ticket}", "--shape", shape, "-l"], None);
    assert_eq!(here.out, "support.log\n", "the working folder: {}", here.err);
    let given = format!("--shape={shape}");
    for declared in [&["--lib", "names"][..], &["--lib=names"], &["--shape", shape], &[&given]] {
        for (report, out) in [
            (&["--spans", "\\{ticket}"][..], "[0..8] \"OPS-4711\"\n"),
            (&["--spans", "--json", "\\{ticket}"], "[{\"start\":0,\"end\":8,\"text\":\"OPS-4711\",\"captures\":{}}]\n"),
            (&["--count-by", "${0}", "\\{ticket}"], "OPS-4711  1\nOPS-9     1\n"),
            (&["--uniq=${0}", "\\{ticket}"], "OPS-4711\nOPS-9\n"),
        ] {
            let ran = dir.trex(&[declared, report, &["support.log"]].concat(), None);
            assert_eq!((ran.out.as_str(), ran.err.as_str(), ran.status), (out, "", Some(0)), "{declared:?} {report:?}");
        }
    }

    let none = "--lib is for a TREX pattern, and every pattern here is read as a regular expression; for TREX patterns, give -t\n";
    for (args, says) in [
        (&["/OPS/", "--lib", "names", "support.log"][..], format!("trex: {none}")),
        (&["-P", "OPS", "--lib", "names", "support.log"], format!("trex: {none}")),
        (&["grep", "OPS", "--lib", "names", "support.log"], format!("trex grep: {none}")),
    ] {
        let ran = dir.trex(args, None);
        assert_eq!((ran.out.as_str(), ran.err, ran.status), ("", says, Some(2)), "{args:?}");
    }
    for (args, part) in [
        (&["\\{nowhere}", "--lib", "names", "support.log"][..], "\\{nowhere}"),
        (&["\\{ticket}", "--lib", "missing.trex", "support.log"], "missing.trex"),
        (&["\\{ticket}", "support.log", "--lib"], "'--lib' requires an argument"),
        (&["\\{ticket}", "--shape", "ticket", "support.log"], "a shape is a name, = and a regular expression between backticks"),
        (&["\\{ticket}", "--spans", "support.log", "--lib"], "--lib needs a value"),
    ] {
        let ran = dir.trex(args, None);
        assert_eq!((ran.out.as_str(), ran.status), ("", Some(2)), "{args:?}: {}", ran.err);
        assert!(ran.err.contains(part), "{args:?}: {}", ran.err);
    }
}

/// Where both kinds read a pattern and its form names neither, the run's inputs
/// decide: every file of a folder, every file named, or the text given.
#[test]
fn a_pattern_that_both_kinds_read_is_decided_by_all_the_inputs() {
    let dir = Dir::new("ties");
    dir.write("bytes/a.txt", b"xa by\n").write("tokens/a.txt", b"x a  b y\n").write("both/a.txt", b"a b, a  b\n").write("none/a.txt", b"zzz\n");
    dir.write("lines/a.txt", b"x a\nb y\n").write("lines/b.txt", b"x a\nb y\nxa by\nx a  b y\n");
    let expression = |over: &str| format!("trex: read 'a b' as a regular expression: this kind finds a match in {over} where the other finds none; for a TREX pattern, give -t\n");
    let pattern = |why: &str| format!("trex: read 'a b' as a TREX pattern: {why}; for a regular expression, give -P or write it /PATTERN/\n");
    let cases: [(&[&str], &str, String); 13] = [
        (&["bytes"], "bytes/a.txt:xa by\n", expression("bytes")),
        (&["bytes/a.txt"], "xa by\n", expression("bytes/a.txt")),
        (&["none/a.txt", "bytes/a.txt"], "bytes/a.txt:xa by\n", expression("these inputs")),
        (&["tokens"], "tokens/a.txt:x a  b y\n", pattern("this kind finds a match in tokens where the other finds none")),
        (&["both"], "both/a.txt:a b, a  b\n", pattern("both kinds find matches in both, and a TREX pattern is the default")),
        (&["both/a.txt"], "a b, a  b\n", pattern("both kinds find matches in both/a.txt, and a TREX pattern is the default")),
        (&["none"], "", String::new()),
        // The words are on two lines here, and each line is read alone.
        (&["lines/a.txt"], "", String::new()),
        (&["--lines", "1..2", "lines/b.txt"], "", String::new()),
        (&["--lines", "2..3", "lines/b.txt"], "xa by\n", expression("lines/b.txt")),
        (&["--lines", "4..", "lines/b.txt"], "x a  b y\n", pattern("this kind finds a match in lines/b.txt where the other finds none")),
        (&["-w", "bytes/a.txt"], "", String::new()),
        (&["-i", "both/a.txt"], "a b, a  b\n", pattern("both kinds find matches in both/a.txt, and a TREX pattern is the default")),
    ];
    for (paths, out, err) in cases {
        let ran = dir.trex(&[&["a b"], paths].concat(), None);
        assert_eq!((ran.out.as_str(), ran.err, ran.status), (out, err, Some(i32::from(out.is_empty()))), "{paths:?}");
    }
    let table = dir.trex(&["a b", "--count-by", "${0}", "bytes"], None);
    assert_eq!((table.out, table.err), (table_of("a b"), expression("bytes")));
    let text = dir.trex(&["--spans", "a b", "--text", "xa by"], None);
    assert_eq!((text.out.as_str(), text.err), ("[1..4] \"a b\"\n", expression("the text")));
    let whole = dir.trex(&["--spans", "a b", "lines/a.txt"], None);
    assert_eq!(whole.err, pattern("this kind finds a match in lines/a.txt where the other finds none"), "{}", whole.out);
    assert!(whole.out.contains("\"a\\nb\""), "{}", whole.out);
    // A pipe is read once, so it is a TREX pattern there. That finds nothing, and
    // the text itself is searched for.
    let piped = dir.trex(&["a b"], Some("xa by\n"));
    let said = pattern("it can be read as both kinds, and a TREX pattern is the default") + &typed_instead("'a b' as a TREX pattern finds nothing here");
    assert_eq!((piped.out.as_str(), piped.err), ("xa by\n", said));
    let here = Dir::new("ties-here");
    here.write("a.txt", b"xa by\n");
    let ran = here.trex(&["a b"], None);
    assert_eq!((ran.out.as_str(), ran.err), ("a.txt:xa by\n", expression("this folder")));
}

/// A condition that depends on other lines is named before the lines, with the
/// command that reads whole files, and a condition on the line alone is not.
#[test]
fn a_condition_on_other_lines_is_named() {
    let dir = logs("other-lines");
    let note = |command: &str, what: &str, whole: &str| format!("{command}: each line is read alone here, and {what} depends on other lines; to read whole files, {whole}\n");
    for (pattern, what) in [
        ("@novel \\W", "@novel"),
        ("^ @echoed \\T", "@echoed"),
        ("@nested>=2 \\W", "@nested"),
        ("\\A \\T", "\\A"),
        ("\\F{texture:code}", "\\F"),
        ("\\N{>+1:phase}", "a condition with :phase"),
    ] {
        assert_eq!(dir.trex(&[pattern, "app.log"], None).err, note("trex", what, "give --spans"), "{pattern}");
        assert_eq!(dir.trex(&["grep", "-t", pattern, "app.log"], None).err, note("trex grep", what, "use trex scan"), "{pattern}");
        assert_eq!(dir.trex(&[pattern, "--count-by", "${0}", "app.log"], None).err, note("trex", what, "use trex count-by"), "{pattern}");
        for quiet in [&["--spans", pattern][..], &["-s", pattern], &["-z", pattern], &["scan", pattern]] {
            assert_eq!(dir.trex(&[quiet, &["app.log"]].concat(), None).err, "", "{quiet:?}");
        }
    }
    for pattern in ["ERROR", "^ \\T", "\\N{>=400}", "\\I{in:10.0.0.0/8}", "\"ERROR\" ~\"full\"", "\\W:w \"=\" \\N"] {
        assert_eq!(dir.trex(&[pattern, "app.log"], None).err, "", "{pattern}");
    }
}

/// A search that finds no line says so where a match can cover several lines,
/// and only there.
#[test]
fn an_empty_result_names_the_search_that_covers_lines() {
    let dir = logs("covers");
    let note = |command: &str, whole: &str| format!("{command}: no line has a match; to find a match that covers several lines, {whole}\n");
    let over_lines = "\"full\" .*? \"ERRORS\"";
    let ran = dir.trex(&[over_lines, "app.log"], None);
    assert_eq!((ran.out.as_str(), ran.err, ran.status), ("", note("trex", "give --spans"), Some(1)));
    assert!(dir.trex(&["--spans", over_lines, "app.log"], None).out.starts_with('['), "the match is there");
    assert_eq!(dir.trex(&["grep", "-t", over_lines, "app.log"], None).err, note("trex grep", "use trex scan"));
    assert_eq!(dir.trex(&[over_lines, "--count-by", "${0}", "app.log"], None).err, note("trex", "use trex count-by"));
    assert_eq!(dir.trex(&["-P", "404\\n2026", "app.log"], None).err, note("trex", "give --spans"));
    for unwanted in [&["-q", over_lines][..], &["-s", over_lines], &["-v", "\\W:w .*"], &["-L", over_lines], &["\"full\" \"ERRORS\""], &["nowhere"], &["-t", "\"login\" .*"]] {
        assert_eq!(dir.trex(&[unwanted, &["app.log"]].concat(), None).err, "", "{unwanted:?}");
    }
}

/// `--last N` prints the end of what each input prints without it.
#[test]
fn the_last_lines_are_the_end_of_each_input_s_lines() {
    let dir = logs("last");
    for (paths, piped, named) in [
        (&["app.log"][..], None, false),
        (&["app.log", "old/windows.log"], None, true),
        (&["."], None, true),
        (&["old"], None, true),
        (&[], None, true),
        (&[], Some(LOG), false),
        (&["-"], Some(LOG), false),
    ] {
        let all = dir.trex(&[&["-n", "login"], paths].concat(), piped);
        assert!(all.out.lines().count() > 2, "{paths:?}: {}{}", all.out, all.err);
        for count in [0, 1, 2, 50] {
            let mut inputs: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            for line in all.out.lines() {
                let input = if named { line.split_once(':').expect("a name").0 } else { "" };
                inputs.entry(input).or_default().push(line);
            }
            let mut want: Vec<&str> = inputs.values().flat_map(|lines| lines[lines.len().saturating_sub(count)..].iter().copied()).collect();
            let ran = dir.trex(&[&["-n", "login", "--last", &count.to_string()], paths].concat(), piped);
            let mut found: Vec<&str> = ran.out.lines().collect();
            want.sort_unstable();
            found.sort_unstable();
            assert_eq!(found, want, "--last {count} over {paths:?}: {}", ran.err);
            assert_eq!(ran.status, all.status, "--last {count} over {paths:?}");
        }
    }
}

/// A message begins with the command that was typed, and a mistake in a switch
/// shows that command's usage.
#[test]
fn a_message_names_the_command_that_was_typed() {
    let dir = logs("messages");
    for (command, words) in [("trex", &[][..]), ("trex grep", &["grep"])] {
        let missing = dir.trex(&[words, &["ERROR", "nosuch.log"]].concat(), None);
        assert!(missing.err.starts_with(&format!("{command}: nosuch.log: ")), "{}", missing.err);
        assert_eq!(missing.status, Some(2));
        let binary = dir.trex(&[words, &["ERROR", "old/raw.dat"]].concat(), None);
        assert_eq!(binary.err, format!("{command}: old/raw.dat: binary file matches\n"));
        let switch = dir.trex(&[words, &["--nosuch", "ERROR"]].concat(), None);
        assert_eq!(switch.err, format!("{command}: unrecognized option '--nosuch'\nUsage: {command} [OPTION]... PATTERN [FILE]...\nTry '{command} --help' for more information.\n"));
    }
}

/// A mistake in a pattern is shown with a mark under its place, by whatever
/// switch the pattern is read.
#[test]
fn a_mistake_in_a_pattern_is_marked() {
    let dir = Dir::new("mistakes");
    // Where no switch names the kind, the text itself is searched for first.
    let mistake = |text: &str, named: bool, error: &str| {
        let typed = typed_instead(&format!("'{text}' is not a valid pattern of either kind"));
        if named { format!("trex: {error}") } else { format!("{typed}trex: the text is not here either; {error}") }
    };
    let unclosed = "pattern error at byte 2: expected ')'\n  (a\n    ^\n";
    for (words, named) in [
        (&["(a"][..], false),
        (&["-t", "(a"], true),
        (&["-P", "(a"], true),
        (&["-P", "-i", "-w", "(a"], true),
        (&["--spans", "(a"], false),
        (&["-e", "x", "-e", "(a"], false),
    ] {
        let ran = dir.trex(words, Some("a\n"));
        assert_eq!((ran.out.as_str(), ran.err, ran.status), ("", mistake("(a", named, unclosed), Some(2)), "{words:?}");
    }
    let closes_nothing = "pattern error at byte 1: the ')' here closes nothing; for the character, write \\)\n";
    for (words, text, error) in [
        (&["-P", "a)"][..], "a)", format!("{closes_nothing}  a)\n   ^\n")),
        (&["-P", "a)|(b"], "a)|(b", format!("{closes_nothing}  a)|(b\n   ^\n")),
        (&["\\R{>1000}"], "\\R{>1000}", "pattern error at byte 3: \"1000\" is not a duration; write the unit: 500ms, 2s, 3h20m\n  \\R{>1000}\n     ^\n".to_string()),
    ] {
        assert_eq!(dir.trex(words, Some("a\n")).err, mistake(text, words.len() > 1, &error), "{words:?}");
    }
}

/// A search that cannot find anything and a value that a command cannot take
/// are said in one plain line, with the pattern as it was typed.
#[test]
fn a_message_says_why_nothing_can_be_found_or_computed() {
    const EMPTY: &str = "the TREX pattern is empty, so it matches nothing; the regular expression '^' matches every line\n";
    let dir = Dir::new("reasons");
    dir.write("sizes.txt", b"web 5 kg\ndb 80MB\n").write("logs/old/a.log", b"x 1\n");
    for (args, message, status) in [
        (&["-t", "", "sizes.txt"][..], format!("trex: {EMPTY}"), 1),
        (&["grep", "-t", "", "sizes.txt"], format!("trex grep: {EMPTY}"), 1),
        (&["scan", "", "sizes.txt"], format!("trex: {EMPTY}"), 0),
        (&["head", "\\{member}", "sizes.txt"], "trex head: the number of records comes first, as in `trex head 10 FILE`, not '\\{member}'\n".to_string(), 1),
        (&["-t", "\\P{!=\",\"}", "sizes.txt"], "trex: pattern error at byte 3: a token of this kind has no value to compare, so it takes no condition in braces\n  \\P{!=\",\"}\n     ^\n".to_string(), 2),
    ] {
        let ran = dir.trex(args, None);
        assert_eq!((ran.err, ran.status), (message, Some(status)), "{args:?}");
    }
    let table = dir.trex(&["count-by", "\\W:n \\{qty}:q", "${n}", "--sum", "${q}", "sizes.txt"], None);
    assert!(table.err.starts_with("trex: --sum q is not possible: it can have values of several kinds") && table.err.contains("such as \\{qty} and"), "{}", table.err);
    assert_eq!(table.status, Some(1));
    // The parts of an amount of money, and one kind of slash in a path.
    let money = dir.trex(&["scan", "\\{money}:amount", "--format", "${amount:value} ${amount:unit}", "--text", "paid $1,234.56"], None);
    assert_eq!((money.out.as_str(), money.err.as_str()), ("1,234.56 $\n", ""));
    assert_eq!(dir.trex(&["scan", "--files", "logs/old"], None).out, "logs/old/a.log\n");
    assert_eq!(dir.trex(&["scan", "--files", "./logs"], None).out, "./logs/old/a.log\n");
}

/// A line that matches is printed as soon as the pipe brings it, while the pipe
/// stays open.
#[test]
fn a_line_from_a_pipe_is_printed_before_the_pipe_ends() {
    use std::io::{BufRead, BufReader};
    for words in [&["ERROR"][..], &["-t", "\"ERROR\""], &["-P", "ERR.R"], &["grep", "ERROR"], &["grep", "--line-buffered", "ERROR"], &["-n", "disk full|ERROR"]] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_trex"))
            .args(words)
            .env("TREX_RESIDENT", "off")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("run trex");
        let mut pipe = child.stdin.take().expect("a pipe");
        let printed = BufReader::new(child.stdout.take().expect("a pipe"));
        let (tell, told) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in printed.lines() {
                tell.send(line.expect("a line of text")).expect("the test waits");
            }
        });
        for n in 1..=2 {
            pipe.write_all(format!("an ERROR {n}\nno match\n").as_bytes()).and_then(|()| pipe.flush()).expect("the pipe is open");
            let line = told.recv_timeout(std::time::Duration::from_secs(60));
            assert!(line.as_ref().is_ok_and(|line| line.ends_with(&format!("an ERROR {n}"))), "{words:?}: {line:?}");
        }
        drop(pipe);
        assert!(child.wait().expect("trex finishes").success(), "{words:?}");
        reader.join().expect("the reader finishes");
    }
}

/// `trex ARGS` in `dir` with the variable `name` set to `value`.
fn with_variable(dir: &Dir, name: &str, value: &str, args: &[&std::ffi::OsStr]) -> Ran {
    let done = Command::new(env!("CARGO_BIN_EXE_trex"))
        .args(args)
        .current_dir(&dir.0)
        .env("TREX_RESIDENT", "off")
        .env_remove("TREX_TRACE")
        .env(name, value)
        .stdin(Stdio::null())
        .output()
        .expect("run trex");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    Ran { out: text(&done.stdout), err: text(&done.stderr), status: done.status.code() }
}

/// A variable with a value it does not take ends every command, before any
/// search, with one line that names the variable, the value and what it takes.
/// The version still prints, and a blank variable counts as one not set.
#[test]
fn a_wrong_environment_variable_is_one_plain_line() {
    let dir = Dir::new("variables");
    dir.write("app.log", LOG.as_bytes());
    let run = |name: &str, value: &str, args: &[&str]| {
        let args: Vec<&std::ffi::OsStr> = args.iter().map(std::ffi::OsStr::new).collect();
        with_variable(&dir, name, value, &args)
    };
    let search = &["ERROR", "app.log"][..];
    for (name, value, message) in [
        ("TREX_CPU_MAX", "fast", "trex: TREX_CPU_MAX is \"fast\"; it takes scalar"),
        ("TREX_CPU_EXTRAS", "some", "trex: TREX_CPU_EXTRAS is \"some\"; it takes none or native\n"),
        ("TREX_LATTICE_MEMORY", "lots", "trex: TREX_LATTICE_MEMORY: \"lots\" is not a size; it takes a size such as 2GB or 512MiB, a share such as 1/16, or 0\n"),
        ("TREX_PARALLEL_LEX_THRESHOLD", "big", "trex: TREX_PARALLEL_LEX_THRESHOLD is \"big\"; it takes a number of bytes ("),
        ("TREX_LEX_ROUTE", "0", "trex: TREX_LEX_ROUTE is \"0\"; it takes plain, spans, input, or the bytes of a chunk"),
        ("TREX_RESIDENT", "no", "trex: TREX_RESIDENT is \"no\"; it takes off or no value\n"),
    ] {
        for (args, status) in [(search, 2), (&["grep", "ERROR", "app.log"], 2), (&["scan", "\\N", "app.log"], 1), (&["spectral", "app.log"], 1)] {
            let ran = run(name, value, args);
            assert!(ran.err.starts_with(message) && ran.err.lines().count() == 1, "{name} {args:?}: {}", ran.err);
            assert_eq!((ran.out.as_str(), ran.status), ("", Some(status)), "{name} {args:?}");
        }
        assert_eq!(run(name, value, &["--version"]).status, Some(0), "{name}");
        if name != "TREX_RESIDENT" {
            let blank = run(name, " ", search);
            assert_eq!((blank.err.as_str(), blank.status), ("", Some(0)), "{name}");
        }
    }
    for size in ["2GB", "512MiB", "1/16", "0"] {
        let ran = run("TREX_LATTICE_MEMORY", size, search);
        assert_eq!((ran.err.as_str(), ran.status), ("", Some(0)), "{size}");
    }
    for off in ["0", ""] {
        assert_eq!(run("TREX_TRACE", off, search).err, "", "{off:?}");
    }
    let traced = run("TREX_TRACE", "1", &["scan", "ERROR", "app.log"]).err;
    assert!(traced.starts_with("trex route: "), "{traced}");
}

/// An argument that is no text, such as a file name of another encoding, and a
/// clock option with a wrong value are one plain line too, with the exit status
/// of the command that did not run.
#[test]
fn an_argument_that_cannot_be_read_is_one_plain_line() {
    use std::ffi::{OsStr, OsString};
    #[cfg(windows)]
    let broken: OsString = std::os::windows::ffi::OsStringExt::from_wide(&[0x61, 0xD800]);
    #[cfg(unix)]
    let broken: OsString = std::os::unix::ffi::OsStringExt::from_vec(vec![0x61, 0xFF]);
    let dir = Dir::new("arguments");
    dir.write("app.log", LOG.as_bytes());
    for (command, status) in [("ERROR", 2), ("grep", 2), ("lines", 1)] {
        let ran = with_variable(&dir, "TREX_RESIDENT", "off", &[OsStr::new(command), &broken]);
        assert!(ran.err.starts_with("trex: the argument \"a") && ran.err.ends_with(" is not valid Unicode\n"), "{command}: {}", ran.err);
        assert_eq!((ran.out.as_str(), ran.err.lines().count(), ran.status), ("", 1, Some(status)), "{command}");
    }
    for (args, status) in [(&["--now", "soon", "ERROR", "app.log"][..], 2), (&["--now", "soon", "scan", "\\N", "app.log"], 1)] {
        let ran = dir.trex(args, None);
        assert_eq!((ran.err.lines().count(), ran.status), (1, Some(status)), "{args:?}: {}", ran.err);
    }
}
