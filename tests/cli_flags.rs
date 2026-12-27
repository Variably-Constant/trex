//! Every command answers `-h` and `--help` with its own usage on the standard
//! output and succeeds, refuses a flag it does not take by name, and reads
//! what follows `--` as a path or a value whatever it begins with; every axis
//! listing `--limit` cuts says how much it cut, and one printed in full
//! claims no cut; and every reading with a `--group` takes every orbit group,
//! says so in its help, and refuses the flag with no group after it.

use std::process::{Command, Output};

/// Every command the binary dispatches.
const COMMANDS: [&str; 36] = [
    "scan", "head", "tail", "lines", "rewrite", "redact", "templates", "infer", "count-by", "top", "uniq", "index",
    "tokens", "escape", "lib", "grammar", "bpe", "prefilter", "spectral", "shape", "magnitude", "stress", "echo",
    "relation", "flow", "observe", "gravity", "context", "seam", "orbit", "compress", "memory", "siblings",
    "redundancy", "clock", "units",
];

fn trex(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_trex")).args(args).output().expect("run trex")
}

#[test]
fn every_command_answers_help_with_its_own_usage() {
    for command in COMMANDS {
        for flag in ["-h", "--help"] {
            let out = trex(&[command, flag]);
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "trex {command} {flag} failed: {}", String::from_utf8_lossy(&out.stderr));
            assert!(
                stdout.starts_with(&format!("usage: trex {command}")),
                "trex {command} {flag} printed no usage of its own: {stdout}"
            );
        }
    }
}

#[test]
fn a_flag_no_command_takes_is_refused_by_name() {
    // Each command is given the arguments it needs, so it refuses the flag
    // and not a missing argument.
    let runs: [&[&str]; 29] = [
        &["scan", "\\W", "--bogus", "--text", "a"],
        &["head", "1", "--bogus"],
        &["tail", "1", "--bogus"],
        &["lines", "1..2", "--bogus"],
        &["templates", "--bogus", "--text", "a"],
        &["infer", "a1", "b2", "--bogus"],
        &["count-by", "\\W", "${0}", "--bogus", "--text", "a"],
        &["index", "--bogus"],
        &["tokens", "--bogus", "--text", "a"],
        &["escape", "--bogus"],
        &["lib", "--bogus"],
        &["prefilter", "--bogus", "--text", "a"],
        &["spectral", "--bogus", "--text", "a"],
        &["shape", "--bogus", "--text", "a"],
        &["magnitude", "--bogus", "--text", "a"],
        &["stress", "--bogus", "--text", "a"],
        &["echo", "--bogus", "--text", "a"],
        &["relation", "--bogus", "--text", "a"],
        &["flow", "--bogus", "--text", "a"],
        &["observe", "--bogus", "--text", "a"],
        &["gravity", "--bogus", "--text", "a"],
        &["context", "--bogus", "--text", "a"],
        &["seam", "--bogus", "--text", "a"],
        &["orbit", "--bogus", "--text", "a"],
        &["memory", "--bogus", "--text", "a"],
        &["siblings", "--bogus"],
        &["redundancy", "--bogus", "--text", "a"],
        &["clock", "--bogus", "--text", "a"],
        &["units", "--bogus", "--text", "a"],
    ];
    for args in runs {
        let out = trex(args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{args:?} was accepted");
        assert!(
            stderr.contains(&format!("trex {}: unknown flag --bogus", args[0])),
            "{args:?} did not name the flag it refused: {stderr}"
        );
    }
    // A command whose PATTERN comes first refuses a flag in its place.
    for args in [["redact", "--bogus", "a.txt"], ["rewrite", "--bogus", "x"]] {
        let stderr = String::from_utf8_lossy(&trex(&args).stderr).into_owned();
        assert!(stderr.contains("a PATTERN comes first, not --bogus"), "{args:?}: {stderr}");
    }
}

#[test]
fn what_follows_two_dashes_is_read_whatever_it_begins_with() {
    let dir = std::env::temp_dir().join(format!("trex-dashes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    std::fs::write(dir.join("-notes.txt"), "alpha -beta 12\n").expect("written");
    let run = |args: &[&str]| -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_trex")).args(args).current_dir(&dir).output().expect("run trex");
        assert!(out.status.success(), "{args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
    };
    assert_eq!(run(&["escape", "--", "-x"]), "\"-x\"\n");
    assert_eq!(
        run(&["tokens", "--", "-notes.txt"]),
        "[0..5] word \"alpha\"\n[6..7] punct \"-\"\n[7..11] word \"beta\"\n[12..14] number \"12\"\n"
    );
    assert_eq!(run(&["head", "1", "--", "-notes.txt"]), "alpha -beta 12\n");
    assert_eq!(run(&["rewrite", "--", "\\N", "<n>", "-notes.txt"]), "alpha -beta <n>\n");
    assert!(run(&["magnitude", "--", "-notes.txt"]).starts_with("trex magnitude: 15 bytes, 4 tokens"));
    // The clock flags are taken anywhere in the arguments, but not after `--`.
    let out = Command::new(env!("CARGO_BIN_EXE_trex"))
        .args(["scan", "\\W", "--", "--now"])
        .current_dir(&dir)
        .output()
        .expect("run trex");
    assert!(String::from_utf8_lossy(&out.stderr).contains("--now"), "--now after -- is a path");
    std::fs::remove_dir_all(&dir).expect("the temporary directory is removed");
}

#[test]
fn a_command_that_reads_one_input_refuses_a_second_one() {
    let dir = std::env::temp_dir().join(format!("trex-one-input-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let commands: [&[&str]; 18] = [
        &["prefilter", "--literal", "1"], &["spectral"], &["shape"], &["magnitude"], &["stress"], &["echo"],
        &["relation"], &["flow"], &["observe"], &["gravity"], &["context"], &["seam"], &["orbit"], &["memory"],
        &["redundancy"], &["clock"], &["units"], &["bpe", "encode", "--model", "words.bpe"],
    ];
    let given: [(&[&str], &str); 4] = [
        (&["a.txt", "b.txt"], "b.txt"),
        (&["a.txt", "--text", "7"], "--text"),
        (&["--text", "7", "b.txt"], "b.txt"),
        (&["--text", "7", "--text", "8"], "--text"),
    ];
    std::fs::write(dir.join("a.txt"), "1 + 2\n").expect("written");
    std::fs::write(dir.join("b.txt"), "3 + 4\n").expect("written");
    let refused = |args: &[&str], second: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_trex")).args(args).current_dir(&dir).output().expect("run trex");
        let stderr = String::from_utf8_lossy(&out.stderr);
        let said = format!(": reads one input, and {second} is a second one\n");
        assert!(!out.status.success() && stderr.replace("\r\n", "\n").ends_with(&said), "{args:?}: {stderr}");
    };
    for command in commands {
        for (inputs, second) in given {
            refused(&[command, inputs].concat(), second);
        }
    }
    refused(&["bpe", "train", "a.txt", "b.txt"], "b.txt");
    std::fs::remove_dir_all(&dir).expect("the temporary directory is removed");
}

#[test]
fn a_command_that_reads_several_files_refuses_a_second_text_and_a_text_beside_a_file() {
    let commands: [&[&str]; 9] = [
        &["scan", "\\N"], &["rewrite", "\\N", "9"], &["redact", "\\N"], &["count-by", "\\N", "${0}"], &["top", "\\N", "${0}"],
        &["uniq", "\\N", "${0}"], &["templates"], &["tokens"], &["detect"],
    ];
    for command in commands {
        let refused = |inputs: &[&str], said: &str| {
            let out = trex(&[command, inputs].concat());
            let stderr = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
            assert!(!out.status.success() && out.stdout.is_empty(), "{command:?} {inputs:?}");
            assert_eq!(stderr, format!("trex {}: {said}\n", command[0]), "{command:?} {inputs:?}");
        };
        refused(&["--text", "7", "--text", "8"], "--text is given twice, and only one text is read");
        refused(&["--text", "7", "Cargo.toml"], "--text and a path cannot both be given");
        refused(&["Cargo.toml", "--text", "7"], "--text and a path cannot both be given");
    }
}

#[test]
fn grammar_says_what_is_wrong_with_its_arguments() {
    let sum = ["grammar", "--grammar-text", "sum := <sum> \"+\" number | number"];
    let refused = |args: &[&str], said: &str| {
        let args = [&sum[..], args].concat();
        let out = trex(&args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && stderr.contains(said), "{args:?}: {stderr}");
    };
    refused(&["--text", "1", "--start", "total"], "trex: the grammar declares no rule \"total\"");
    refused(&["--text", "1", "--count", "--best"], "trex grammar: --list, --count, --best and --prob each say what is printed; give one");
    refused(&["--segment", "12", "--dict", "words.txt", "--prob"], "--prob is for a FILE or --text");
    refused(&["--text", "1", "--dict", "words.txt"], "trex grammar: --dict gives the words that --segment TEXT is cut into");
    refused(&["--text", "1", "--segment", "12"], "trex grammar: reads one input, and --text is a second one");
    refused(&["--text", "1", "Cargo.toml"], "trex grammar: reads one input, and Cargo.toml is a second one");
    refused(&["--text", "1", "--grammar-text", "sum := <total>"], "trex: grammar error at line 1: <total> names no rule of this grammar\n");
    refused(&["--count"], "trex grammar: no input given (pass a FILE or --text STRING)");
    for flag in ["--grammar-text", "--text", "--start", "--segment", "--dict"] {
        refused(&[flag], &format!("trex: {flag} needs a value"));
    }
}

#[test]
fn grammar_and_bpe_read_files_in_utf_16_and_utf_8_alike() {
    let dir = std::env::temp_dir().join(format!("trex-tool-files-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let write = |name: &str, text: &str| {
        std::fs::write(dir.join(name), text).expect("written");
        let utf16: Vec<u8> = format!("\u{feff}{}", text.replace('\n', "\r\n")).encode_utf16().flat_map(u16::to_le_bytes).collect();
        std::fs::write(dir.join(format!("utf16-{name}")), utf16).expect("written");
    };
    write("pair.grammar", "pair := number | number \",\" number\n");
    write("words.txt", "note\nbook\nnotebook\n");
    write("low.bpe", "l\to\nlo\tw\nlow\t</w>\n");
    write("numbers.txt", "1, 2\n");
    let run = |args: &[&str]| -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_trex")).args(args).current_dir(&dir).output().expect("run trex");
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
    };
    for encoding in ["", "utf16-"] {
        let file = |name: &str| format!("{encoding}{name}");
        // The shorter alternative is written first, and the text has a tree
        // all the same.
        assert_eq!(run(&["grammar", &file("pair.grammar"), &file("numbers.txt")]), "(pair 1 , 2)\n");
        let words = run(&["grammar", "--segment", "notebook", "--dict", &file("words.txt"), "--count", "--grammar-text", "name := ident+"]);
        assert_eq!(words, "2\n");
        assert_eq!(run(&["bpe", "encode", "--text", "low", "--model", &file("low.bpe")]), "low</w>\n");
    }
    // The input can come before the grammar's text.
    assert_eq!(run(&["grammar", "numbers.txt", "--grammar-text", "pair := number \",\" number"]), "(pair 1 , 2)\n");
    std::fs::remove_dir_all(&dir).expect("the temporary directory is removed");
}

#[test]
fn relation_reads_the_numbers_that_name_a_length_with_references() {
    let out = trex(&["relation", "--references", "--text", "5:hello,5:world,"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("\n  references: 2 numbers\n"), "{text}");
    assert!(text.contains("\n    lengths: 2 matched, 1.1 by chance\n"), "{text}");
    assert!(text.contains("\n    offsets: 0 matched of 2, 1.0 by chance\n"), "{text}");
    assert!(text.contains("\n    links: 1, counts: 0\n"), "{text}");
    assert!(text.contains("\n    longest chain: 2 records from byte 0\n"), "{text}");
    let plain = trex(&["relation", "--text", "5:hello,5:world,"]);
    assert!(!String::from_utf8_lossy(&plain.stdout).contains("references:"), "made only when asked");
}

#[test]
fn magnitude_reads_what_the_numbers_share_with_numbers() {
    let out = trex(&["magnitude", "--numbers", "--text", "price 0.05 then 1.00 and 2.35"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("\n  numbers: 3 read, 0 unread, 0 zero\n"), "{text}");
    assert!(text.contains("\n    finest digit 10^-2 (2 decimal places), step 0.05\n"), "{text}");
    assert!(text.contains("\n    leading digits 1-9: 1 1 0 0 1 0 0 0 0\n"), "{text}");
    assert!(text.contains("\n    distance from the leading-digit law 0.0986\n"), "{text}");
    let plain = trex(&["magnitude", "--text", "price 0.05"]);
    assert!(!String::from_utf8_lossy(&plain.stdout).contains("numbers:"), "made only when asked");
    let zeros = trex(&["magnitude", "--numbers", "--text", "0.0 0.00"]);
    assert!(String::from_utf8_lossy(&zeros.stdout).contains("step none, every number is zero"));
}

#[test]
fn magnitude_reads_the_numbers_of_a_lens_with_numbers() {
    let dir = std::env::temp_dir().join(format!("trex-magnitude-lens-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let pcm = |name: &str, samples: &[i16]| -> String {
        let path = dir.join(name);
        std::fs::write(&path, samples.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).expect("written");
        path.to_str().expect("the path is UTF-8").to_string()
    };
    let run = |args: &[&str]| -> String {
        let out = trex(args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
    };
    let refused = |args: &[&str]| -> String {
        let out = trex(args);
        assert!(!out.status.success(), "{args:?} was accepted");
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    const LENS: &str = "samples{bits=16,channels=1}";
    let file = pcm("pcm.bin", &[0, 0, 8, -16, 24, 500]);
    let text = run(&["magnitude", "--numbers", "--lens", LENS, &file]);
    assert!(text.contains("\n  numbers: 6 read, 0 unread, 2 zero\n    read through samples\n"), "{text}");
    assert!(text.contains("\n    finest digit 10^0 (0 decimal places), step 4\n"), "{text}");
    assert!(text.contains("\n    leading digits 1-9: 1 1 0 0 1 0 0 1 0\n"), "{text}");
    // 8, 16, 24 and 500 set bits 2 to 8 between them.
    assert!(text.contains("\n    by kind: sample 6\n    integers: bits 2 to 8 of 16 used\n"), "{text}");
    // The lens reads the file's own bytes, those of a UTF-16 mark among them.
    let marked = pcm("marked.bin", &[-257, 8, 16]);
    assert!(run(&["magnitude", "--numbers", "--lens", LENS, &marked]).contains("\n  numbers: 3 read, 0 unread, 0 zero\n"));
    // Each supertoken of the reading is listed over its tile, the tiles end to
    // end, their numbers adding up to the whole's.
    let supers = run(&["magnitude", "--numbers", "--lens", LENS, "--grain", "super", &file]);
    assert!(supers.contains("\n  each supertoken's numbers over its tile (read through samples), all "), "{supers}");
    let tiles: Vec<(usize, usize, usize, usize)> = supers
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix('@'))
        .filter(|line| line.contains(".."))
        .map(|line| {
            let (span, figures) = line.trim_start().split_once(' ').expect("a span, then its figures");
            let (start, end) = span.split_once("..").expect("a span");
            let figures: Vec<&str> = figures.split_whitespace().collect();
            let number = |text: &str| text.trim_end_matches(',').parse().expect("a number");
            (number(start), number(end), number(figures[0]), number(figures[2]))
        })
        .collect();
    assert_eq!((tiles.first().map(|t| t.0), tiles.last().map(|t| t.1)), (Some(0), Some(6)), "{supers}");
    assert!(tiles.windows(2).all(|pair| pair[0].1 == pair[1].0), "{supers}");
    assert_eq!((tiles.iter().map(|t| t.2).sum::<usize>(), tiles.iter().map(|t| t.3).sum::<usize>()), (6, 2), "{supers}");
    // The bits cut makes no supertokens, a lens needs --numbers, and one that
    // does not read the bytes is named.
    let bits = refused(&["magnitude", "--numbers", "--lens", "bits{width=12}", "--grain", "super", &file]);
    assert!(bits.contains("trex magnitude: the bits cut makes no supertokens, so --grain super has none to read; --grain byte or token reads it"), "{bits}");
    assert!(run(&["magnitude", "--numbers", "--lens", "bits{width=12}", &file]).contains("\n    by kind: atom 8\n"));
    let alone = refused(&["magnitude", "--lens", LENS, &file]);
    assert!(alone.contains("trex magnitude: --lens reads the numbers, which --numbers asks for"), "{alone}");
    let mesh = refused(&["magnitude", "--numbers", "--lens", "mesh", &file]);
    assert!(mesh.starts_with("trex magnitude: --lens mesh: "), "{mesh}");
    // A text's numbers read through no lens print what they print beside it.
    let plain = run(&["magnitude", "--numbers", "--text", "a 8"]);
    assert!(!plain.contains("by kind") && !plain.contains("integers:") && !plain.contains("read through"), "{plain}");
    std::fs::remove_dir_all(&dir).expect("the temporary directory is removed");
}

#[test]
fn magnitude_lists_each_supertoken_over_its_tile_at_the_super_grain() {
    // Three supertokens, a line each, one number apiece: log10 of 1, 10^6
    // and 2, so magnitudes 0, 6 and 0.30, energies their squares.
    let out = trex(&["magnitude", "--grain", "super", "--numbers", "--text", "1\n1000000\n2"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert!(text.starts_with("trex magnitude (super grain): 11 bytes, 3 tokens, 3 supertokens, total energy 36.1, 2 scale-jump(s)\n"), "{text}");
    assert!(text.contains("\n  each supertoken over its tile (tokens, mean and peak magnitude, energy, numbers read), all 3:\n"), "{text}");
    for (at, word, m, e) in [(0, "1", 0.0, 0.0), (2, "1000000", 6.0, 36.0), (10, "2", 2f32.log10(), 2f32.log10() * 2f32.log10())] {
        let line = format!("\n    @{at:>6}  {word:<14} n={:<4} m={m:>6.2} max={m:>6.2} E={e:>7.1} numbers=1\n", 1);
        assert!(text.contains(&line), "{line:?} in {text}");
    }
    let plain = trex(&["magnitude", "--text", "1\n1000000\n2"]);
    assert!(!String::from_utf8_lossy(&plain.stdout).contains("supertoken"), "listed only at the super grain");
}

/// A long token with the largest magnitude is shown by its first 60 characters,
/// with its length beside them.
#[test]
fn magnitude_shows_the_start_of_a_long_peak_token() {
    let peak = |text: &str| {
        let out = trex(&["magnitude", "--text", text]);
        let report = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        report.lines().find(|line| line.starts_with("  peak magnitude: ")).expect("a peak").to_string()
    };
    assert_eq!(peak("ab cd 500"), "  peak magnitude: 2.70 at '500'");
    let long = peak(&format!("ab {}", "x".repeat(700)));
    assert!(long.ends_with(&format!(" at '{}', the first 60 of the token's 700 characters", "x".repeat(60))), "{long}");
}

#[test]
fn stress_reads_the_indentation_and_the_unpaired_brackets_when_asked() {
    let out = trex(&["stress", "--indentation", "--text", "def f(x):\n    if x:\n        return 1\n\n    return 2\n"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert!(text.contains("\n  indentation: 5 lines, 1 blank, 3 indented, 0 with tabs, 0 mixed\n"), "{text}");
    assert!(text.contains("\n    step 4 bytes, widest 8 (2 steps), rise 8, fall 4\n"), "{text}");
    let cut_short = r#"{"a": [1, 2, {"b": 3}"#;
    let out = trex(&["stress", "--unpaired", "--text", cut_short]);
    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert!(text.contains("\n  unpaired brackets: 2 of 4\n"), "{text}");
    let row = |kind: &str| -> Vec<&str> {
        text.lines().find(|l| l.trim_start().starts_with(kind)).expect("the kind's row").split_whitespace().collect()
    };
    assert_eq!(row("()"), ["()", "0", "0", "0", "0", "0", "0"]);
    assert_eq!(row("[]"), ["[]", "1", "0", "1", "0", "0", "1"]);
    assert_eq!(row("{}"), ["{}", "2", "1", "1", "0", "0", "1"]);
    assert!(text.contains("\n    @     0  {\"a\": [1, 2, {\"b\": 3}\n"), "the open brace left open: {text}");
    assert!(text.contains("\n    @     6  [1, 2, {\"b\": 3}\n"), "the open square bracket left open: {text}");
    let cut = trex(&["stress", "--unpaired", "--limit", "1", "--text", cut_short]);
    assert!(String::from_utf8_lossy(&cut.stdout).contains("\n    ... (+1 more brackets; raise --limit)"));
    let plain = trex(&["stress", "--text", "a (b"]);
    let plain = String::from_utf8_lossy(&plain.stdout);
    assert!(!plain.contains("indentation:") && !plain.contains("unpaired brackets:"), "made only when asked: {plain}");
}

#[test]
fn redundancy_reads_the_copies_of_the_greedy_parse() {
    let out = trex(&["redundancy", "--copies", "--text", "abcabcabc"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert!(text.starts_with("trex redundancy: 9 bytes\n  copied: 6 bytes (66.7%)\n"), "{text}");
    assert!(text.contains("\n    copies: 1, phrases: 4, literal bytes: 3\n"), "{text}");
    assert!(text.contains("\n    distance: 2.0 bits a copy on average\n"), "{text}");
    assert!(text.contains("\n    longest earlier copy: 6 bytes at byte 3, from byte 0\n"), "{text}");
    assert!(text.contains("\n             3        6          0\n"), "the copy at byte 3: {text}");
    let cut = trex(&["redundancy", "--copies", "--limit", "1", "--text", "abcd-abcd+abcd"]);
    let cut = String::from_utf8_lossy(&cut.stdout).replace("\r\n", "\n");
    assert!(cut.contains("\n    copies: 2, phrases: 8, literal bytes: 6\n"), "{cut}");
    assert!(cut.contains("\n    ... (+1 more copies; raise --limit)\n"), "{cut}");
    let plain = trex(&["redundancy", "--text", "abcdefg"]);
    let plain = String::from_utf8_lossy(&plain.stdout).replace("\r\n", "\n");
    assert!(plain.contains("\n  copied: 0 bytes (0.0%)\n") && plain.contains("\n    longest earlier copy: none\n"), "{plain}");
    assert!(!plain.contains("surprisal"), "surprisal is read only with --surprisal: {plain}");
    // Two bytes, each the only byte after its context, each left out of its
    // own count: -log2(0.5 / 128) = 8 bits apiece.
    let costs = trex(&["redundancy", "--surprisal", "--text", "xy"]);
    let costs = String::from_utf8_lossy(&costs.stdout).replace("\r\n", "\n");
    assert!(
        costs.ends_with("\n  surprisal: 16.0 bits, 8.000 bits a byte, each byte predicted from the two before it\n"),
        "{costs}"
    );
    assert!(!plain.contains("distance") && !plain.contains("every copy"), "made only when asked: {plain}");
}

#[test]
fn redundancy_lists_each_supertoken_over_its_tile_at_the_super_grain() {
    // The role cut's three supertokens, a line each, named with --layer role,
    // since detection reads these lines as prose and their one sentence would
    // be the unit. Each tile runs back to the end of the one before: 0..3,
    // 3..7 and 7..11. The copy at byte 4 runs to the end and starts in the
    // second tile, so the tiles copy 0, 3 and 4 bytes.
    let out = trex(&["redundancy", "--grain", "super", "--layer", "role", "--text", "abc\nabc\nabc"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert!(text.starts_with("trex redundancy (super grain): 11 bytes, 3 supertokens\n  copied: 7 bytes (63.6%)\n"), "{text}");
    assert!(text.contains("\n  each supertoken over its tile (copied bytes of its bytes), all 3:\n"), "{text}");
    for (at, copied, bytes) in [(0, 0, 3), (4, 3, 4), (8, 4, 4)] {
        let line = format!("\n    @{at:>6}  {:<14} {copied:>6} of {bytes}\n", "abc");
        assert!(text.contains(&line), "{line:?} in {text}");
    }
    let cut = trex(&["redundancy", "--grain", "super", "--layer", "role", "--limit", "1", "--text", "abc\nabc\nabc"]);
    let cut = String::from_utf8_lossy(&cut.stdout).replace("\r\n", "\n");
    assert!(cut.contains("), the first 1 of 3:\n") && cut.contains("\n    ... (+2 more supertokens; raise --limit)\n"), "{cut}");
    // The line says which supertokens the list has: all of them, also under a
    // limit that leaves none out, or a selection at equal steps.
    let line_of = |args: &[&str]| -> String {
        let out = trex(&[&["redundancy", "--grain", "super", "--layer", "role"], args].concat());
        let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        let line = text.lines().find(|line| line.starts_with("  each supertoken")).expect("a line above the list");
        line.rsplit("), ").next().expect("the end of the line").to_string()
    };
    assert_eq!(line_of(&["--limit", "3", "--text", "abc\nabc\nabc"]), "all 3:");
    assert_eq!(line_of(&["--text", "abc\n".repeat(72).trim_end()]), "every 3 of 72:");
    let plain = trex(&["redundancy", "--text", "abc\nabc\nabc"]);
    assert!(!String::from_utf8_lossy(&plain.stdout).contains("supertoken"), "listed only at the super grain");
    let bad = trex(&["redundancy", "--grain", "line", "--text", "a"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("unknown grain 'line' (byte|token|super)"));
}

/// What `trex <command> --grain super` writes, its line ends as `\n`.
fn super_listing(args: &[&str]) -> String {
    let out = trex(args);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

#[test]
fn stress_lists_each_supertoken_over_its_tile_at_the_super_grain() {
    // Under the role cut, named since detection reads these lines as prose,
    // the bracket pair splits the first line into two supertokens, red and
    // blue. The closing bracket is in the next tile, and a bracket's depth is
    // the depth outside its pair, so only blue is one deep.
    let text = super_listing(&["stress", "--grain", "super", "--layer", "role", "--text", "red (blue)\nred green\nblue red"]);
    assert!(text.starts_with("trex stress (super grain): 29 bytes, 8 tokens, 4 supertokens, max depth 1, "), "{text}");
    assert!(text.contains("\n  each supertoken over its tile (tokens, deepest and mean depth), all 4:\n"), "{text}");
    for (at, words, n, d, mean) in [(0, "red", 1, 0, 0.0), (5, "blue", 2, 1, 0.5), (11, "red green", 3, 0, 0.0), (21, "blue red", 2, 0, 0.0)] {
        let line = format!("\n    @{at:>6}  {words:<14} n={n:<4} d={d:>3} mean={mean:>5.2}\n");
        assert!(text.contains(&line), "{line:?} in {text}");
    }
    let plain = trex(&["stress", "--text", "red (blue)\nred green\nblue red"]);
    assert!(!String::from_utf8_lossy(&plain.stdout).contains("supertoken"), "listed only at the super grain");
}

#[test]
fn echo_lists_each_supertoken_over_its_tile_at_the_super_grain() {
    // The role cut's three supertokens, a line each, named since detection
    // reads these lines as prose, two words apiece: red and blue are new in
    // the first, green in the second, and every red and blue recurs.
    let text = super_listing(&["echo", "--grain", "super", "--layer", "role", "--text", "red blue\nred green\nblue red"]);
    assert!(text.starts_with("trex echo (super grain): 27 bytes, "), "{text}");
    assert!(text.contains(" (6 keyed, 3 distinct), 3 supertokens, "), "{text}");
    assert!(text.contains("\n  each supertoken over its tile (tokens, first occurrences, echoed), all 3:\n"), "{text}");
    for (at, words, novel, echoed) in [(0, "red blue", 2, 2), (9, "red green", 1, 1), (19, "blue red", 0, 2)] {
        let line = format!("\n    @{at:>6}  {words:<14} n={:<4} novel={novel:<4} echoed={echoed}\n", 2);
        assert!(text.contains(&line), "{line:?} in {text}");
    }
}

#[test]
fn shape_lists_each_supertoken_over_its_tile_at_the_super_grain() {
    // Three records of four tokens; the first two are one shape token for
    // token, so they list one sequence of classes.
    let text = super_listing(&["shape", "--grain", "super", "--text", "id=1 ok\nid=2 ok\nid=3 fail"]);
    assert!(text.starts_with("trex shape (super grain): 25 bytes, 12 tokens, 3 supertokens, "), "{text}");
    assert!(text.contains("\n  each supertoken over its tile (tokens, their shape classes in order), all 3:\n"), "{text}");
    let classes = |at: usize, record: &str| {
        let head = format!("\n    @{at:>6}  {record:<14} n=4    ");
        let Some(k) = text.find(&head) else { panic!("{head:?} in {text}") };
        let line = text[k + head.len()..].lines().next().expect("the supertoken's classes follow its count").to_string();
        let codes: Vec<&str> = line.split(' ').collect();
        assert!(codes.len() == 4 && codes.iter().all(|c| c.len() == 8 && c.bytes().all(|b| b.is_ascii_hexdigit())), "{line:?}");
        line
    };
    assert_eq!(classes(0, "id=1 ok"), classes(8, "id=2 ok"));
    classes(16, "id=3 fail");
}

#[test]
fn spectral_and_seam_list_each_supertoken_over_its_tile_at_the_super_grain() {
    // The role cut's lines, named since detection reads them as prose.
    let input = "red blue\nred green\nblue red";
    let spectral = super_listing(&["spectral", "--grain", "super", "--layer", "role", "--text", input]);
    assert!(spectral.starts_with("trex spectral (super grain): 27 bytes, 3 supertokens, "), "{spectral}");
    assert!(spectral.contains("\n  each supertoken over its tile (tokens, mean entropy, strongest period), all 3:\n"), "{spectral}");
    let seam = super_listing(&["seam", "--grain", "super", "--layer", "role", "--text", input]);
    assert!(seam.starts_with("trex seam (super grain): 27 bytes, 3 supertokens, order 3, "), "{seam}");
    let what = "tokens, mean forward and backward entropy, cuts, strongest seam";
    assert!(seam.contains(&format!("\n  each supertoken over its tile ({what}), all 3:\n")), "{seam}");
    for (at, words) in [(0, "red blue"), (9, "red green"), (19, "blue red")] {
        let head = format!("\n    @{at:>6}  {words:<14} n=2    H=");
        assert!(spectral.contains(&head), "{head:?} in {spectral}");
        let head = format!("\n    @{at:>6}  {words:<14} n=2    fwd=");
        assert!(seam.contains(&head), "{head:?} in {seam}");
    }
}

#[test]
fn relation_lists_each_supertoken_s_references_at_the_super_grain() {
    // Two netstrings, a line each: each tile holds one length claim.
    let text = super_listing(&["relation", "--grain", "super", "--references", "--text", "5:hello,\n5:world,"]);
    assert!(text.starts_with("trex relation (super grain): 17 bytes, "), "{text}");
    assert!(text.contains(" tokens, 2 supertokens, max depth 0, "), "{text}");
    assert!(text.contains("\n  each supertoken over its tile (numbers, lengths, offsets and counts matched), all 2:\n"), "{text}");
    for (at, record) in [(0, "5:hello,"), (9, "5:world,")] {
        let head = format!("\n    @{at:>6}  {record:<14} numbers=1   lengths=");
        assert!(text.contains(&head), "{head:?} in {text}");
    }
    let bare = trex(&["relation", "--grain", "super", "--text", "5:hello,\n5:world,"]);
    assert!(!bare.status.success());
    assert!(String::from_utf8_lossy(&bare.stderr).contains("--grain super lists each supertoken's references; add --references"));
}

#[test]
fn every_listing_a_limit_cuts_says_how_much_it_cut() {
    // More than one entry for each listing: tokens, keyed tokens, edges of
    // each kind, reuse chords, enclosed tokens, orbits, segments, spectral
    // frames and supertokens, the places where the nesting is deepest or ends
    // early, and the places where the size jumps, is an outlier or turns.
    let text = "total = f(a, b) + g(c, [d, {e, (k, [m])}]) ; x = 12 ; y = 3400 ;\n".repeat(8);
    let runs: [&[&str]; 22] = [
        &["magnitude", "--field"],
        &["magnitude", "--jumps"],
        &["magnitude", "--outliers"],
        &["stress", "--field"],
        &["stress", "--peaks"],
        &["stress", "--fractures"],
        &["flow", "--field"],
        &["flow", "--reversals"],
        &["flow", "--analytic"],
        &["echo", "--field"],
        &["relation", "--edges"],
        &["relation", "--field"],
        &["shape", "--classes"],
        &["spectral", "--bands"],
        &["seam", "--field"],
        &["orbit"],
        &["orbit", "--collapse"],
        &["orbit", "--boundary"],
        &["orbit", "--same-as", "x"],
        &["gravity", "--field"],
        &["context", "--field"],
        &["context", "--agreement"],
    ];
    for run in runs {
        let mut args: Vec<&str> = run.to_vec();
        args.extend(["--limit", "1", "--text", &text]);
        let out = trex(&args);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{run:?} failed: {}", String::from_utf8_lossy(&out.stderr));
        assert!(
            stdout.contains(" more ") && stdout.contains("; raise --limit)"),
            "{run:?} cut its listing and said nothing: {stdout}"
        );
    }
}

#[test]
fn a_listing_printed_in_full_claims_no_cut() {
    // 4,600 bytes are 288 spectral frames of 16 bytes, more than 256.
    let text = "alpha beta gamma delta ".repeat(200);
    let out = trex(&["spectral", "--bands", "--text", &text]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(stdout.lines().filter(|l| l.trim_start().starts_with('@')).count(), 288, "{stdout}");
    assert!(!stdout.contains(" more "), "every frame printed, and a cut claimed: {stdout}");
}

#[test]
fn every_group_flag_takes_every_group_and_needs_one() {
    let groups = [
        "identity", "case", "notation", "shape", "e8", "ip", "url", "time", "path", "fold", "numeric", "subnet/24",
        "domain", "day",
    ];
    for command in ["shape", "echo", "orbit", "gravity"] {
        for group in groups {
            let out = trex(&[command, "--group", group, "--text", "aei bcd 123 10.0.0.1 10.0.0.2"]);
            assert!(
                out.status.success(),
                "trex {command} --group {group} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        // The usage wraps its lines, so its words are read with the wrapping undone.
        let help = String::from_utf8_lossy(&trex(&[command, "--help"]).stdout).into_owned();
        let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            help.contains("e8,") && help.contains("typed relation such as subnet/24"),
            "trex {command} --help: {help}"
        );
        let out = trex(&[command, "--text", "a b a", "--group"]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "trex {command} took --group with no group after it");
        assert!(stderr.contains("--group needs a"), "trex {command} did not name what it lacked: {stderr}");
    }
}

#[test]
fn a_count_written_as_coreutils_writes_it_is_still_a_count() {
    let out = trex(&["head", "-1", "--", "-"]);
    // `-` is the standard input, which holds nothing here.
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn memory_reads_how_far_bytes_and_tokens_depend_on_the_ones_before() {
    // Four values that each name the next: a byte tells two bits of the next
    // at every distance, and the one token holds no pair.
    let text = "abcd".repeat(500);
    let out = trex(&["memory", "--text", &text]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let shown = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert!(
        shown.starts_with("trex memory: 2000 bytes, 1 tokens\n  bytes:\n    I(d), the bits a byte tells of the byte d places on:\n      d =          1  2.00"),
        "{shown}"
    );
    assert!(shown.contains("\n      d =        256  2.00"), "{shown}");
    assert!(shown.contains("\n    remembers: 256 bytes back, the farthest d where I(d) is more than twice chance\n"), "{shown}");
    assert!(shown.contains("\n    decay from d = 64: as a power of d, slope "), "{shown}");
    assert!(shown.contains("\n  tokens:\n    I(d): too few tokens for a distance\n"), "{shown}");
    assert!(shown.contains("\n    remembers: no d where I(d) is more than twice chance\n"), "{shown}");
    assert!(shown.contains("\n    Hurst exponent: too few tokens for two window sizes\n"), "{shown}");
    let cut = trex(&["memory", "--limit", "2", "--text", &text]);
    let cut = String::from_utf8_lossy(&cut.stdout).replace("\r\n", "\n");
    assert!(cut.contains("\n      ... (+7 more distances; raise --limit)\n"), "{cut}");
}

#[test]
fn memory_lists_each_supertoken_over_its_tile_at_the_super_grain() {
    // The role cut's three supertokens, a line each, named with --layer role,
    // since detection reads these lines as prose and their one sentence would
    // be the unit. Each tile runs back to the end of the one before, the first
    // from the input's start: 0..8, 8..17 and 17..26, each with one
    // significant token, too few for a distance.
    let input = "abcdabcd\nefghefgh\nabcdabcd";
    let text = super_listing(&["memory", "--grain", "super", "--layer", "role", "--text", input]);
    assert!(text.starts_with("trex memory (super grain): 26 bytes, 3 tokens, 3 supertokens\n  bytes:\n"), "{text}");
    let heading = "\n  each supertoken over its tile (bytes and significant tokens: units, I(1) in bits and the Hurst exponent), all 3:\n";
    assert!(text.contains(heading), "{text}");
    for (at, tile) in [(0, &input[0..8]), (9, &input[8..17]), (18, &input[17..26])] {
        let bits = trex::dependence::information_at(tile.as_bytes(), 1).expect("a pair");
        let line = format!("\n    @{at:>6}  {:<14} bytes n={:<5} i1={bits:<6.3} hurst=none   tokens n=1     i1=none   hurst=none\n", tile.trim(), tile.len());
        assert!(text.contains(&line), "{line:?} in {text}");
    }
    let cut = super_listing(&["memory", "--grain", "super", "--layer", "role", "--limit", "1", "--text", input]);
    assert!(cut.contains("), the first 1 of 3:\n") && cut.contains("\n    ... (+2 more supertokens; raise --limit)\n"), "{cut}");
    // A layer named reads its own units, here the text's three lines.
    let lines = super_listing(&["memory", "--grain", "super", "--layer", "line", "--text", input]);
    assert!(lines.starts_with("trex memory (super grain, line layer): 26 bytes, 3 tokens, 3 supertokens\n"), "{lines}");
    let refused = trex(&["memory", "--layer", "line", "--text", input]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("read the supertoken grain: give --grain super"));
    for grain in ["byte", "token"] {
        let plain = super_listing(&["memory", "--grain", grain, "--text", input]);
        assert!(plain.starts_with("trex memory: 26 bytes, 3 tokens\n") && !plain.contains("supertoken"), "listed only at the super grain: {plain}");
    }
    let bad = trex(&["memory", "--grain", "line", "--text", "a"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("unknown grain 'line' (byte|token|super)"));
}

#[test]
fn siblings_compares_a_set_of_files_position_by_position() {
    // Three files that match on their first line, differ in a number on the
    // second and in a word on the third; the third file is a byte longer.
    let dir = std::env::temp_dir().join(format!("trex-siblings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let files = [("a.txt", "start\nalpha 1\nbeta\n"), ("b.txt", "start\nalpha 2\nbeta\n"), ("c.txt", "start\nalpha 1\ngamma\n")];
    let mut paths = Vec::new();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).expect("written");
        paths.push(dir.join(name).display().to_string());
    }
    let mut args = vec!["siblings"];
    args.extend(paths.iter().map(String::as_str));
    let out = trex(&args);
    // A file with a NUL byte is binary, and siblings refuses it by name.
    let binary = dir.join("d.bin");
    std::fs::write(&binary, b"start\0\n").expect("written");
    let binary = binary.display().to_string();
    let refused = trex(&["siblings", paths[0].as_str(), binary.as_str()]);
    let removed = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        "trex siblings: 3 files, compared position by position\n\
         \n\
         \x20            positions  in 2+ files  match  differ  match %  match from start  longest run\n\
         bytes               20           19     13       6    68.4%                12           12\n\
         lines                3            3      1       2    33.3%                 1            1\n\
         tokens               4            4      2       2    50.0%                 2            2\n\
         token kinds          4            4      4       0   100.0%                 4            4\n"
    );
    assert!(removed.is_ok(), "the test's files stayed in {}", dir.display());
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("d.bin holds a NUL byte and is binary"));
    let one = trex(&["siblings", "Cargo.toml"]);
    assert!(!one.status.success());
    assert!(String::from_utf8_lossy(&one.stderr).contains("two files or more"));
}

#[test]
fn siblings_pair_by_content_top_down_and_over_the_whole_streams_with_exact() {
    // The second file has a line put in after the first: by content every
    // line of the first pairs past it, three of the four match, and the line
    // put in is a position of the second file alone.
    let dir = std::env::temp_dir().join(format!("trex-siblings-content-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let mut paths = Vec::new();
    for (name, text) in [("a.txt", "start\nport = 8080\nhost = web1\nend\n"), ("b.txt", "start\n# a note\nport = 8080\nhost = web2\nend\n")] {
        std::fs::write(dir.join(name), text).expect("written");
        paths.push(dir.join(name).display().to_string());
    }
    let top_down = trex(&["siblings", "--by", "content", paths[0].as_str(), paths[1].as_str()]);
    let exact = trex(&["siblings", "--by", "content", "--exact", paths[0].as_str(), paths[1].as_str()]);
    let refused = trex(&["siblings", "--exact", paths[0].as_str(), paths[1].as_str()]);
    let removed = std::fs::remove_dir_all(&dir);
    assert!(top_down.status.success(), "{}", String::from_utf8_lossy(&top_down.stderr));
    assert!(exact.status.success(), "{}", String::from_utf8_lossy(&exact.stderr));
    let top_down = String::from_utf8_lossy(&top_down.stdout).replace("\r\n", "\n");
    let exact = String::from_utf8_lossy(&exact.stdout).replace("\r\n", "\n");
    assert!(top_down.starts_with("trex siblings: 2 files, paired by content with the first file, its tokens within paired supertokens\n"), "{top_down}");
    assert!(exact.starts_with("trex siblings: 2 files, paired by content with the first file, its tokens over the whole streams\n"), "{exact}");
    let row = |shown: &str, kind: &str| shown.lines().find(|line| line.starts_with(&format!("{kind} "))).map(str::to_string);
    let lines = row(&top_down, "lines").expect("a lines row");
    let cells: Vec<&str> = lines.split_whitespace().collect();
    assert_eq!(cells, ["lines", "5", "4", "3", "1", "75.0%", "1", "1"], "{top_down}");
    // The pairing of the tokens leaves the lines and the supertokens as they are.
    for kind in ["lines", "supertokens"] {
        assert_eq!(row(&top_down, kind), row(&exact, kind), "{kind}: {top_down}{exact}");
    }
    assert!(row(&exact, "tokens").is_some(), "{exact}");
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--exact pairs by content: give --by content"));
    assert!(removed.is_ok(), "the test's files stayed in {}", dir.display());
}

#[test]
fn siblings_pair_a_text_layers_units_by_content_and_refuse_a_partition_there() {
    // Each file is cut into its sentences alone: two of the first file's
    // three sentences are in the second.
    let dir = std::env::temp_dir().join(format!("trex-siblings-content-layer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let mut paths = Vec::new();
    for (name, text) in [("a.txt", "One fish. Two fish. Red fish.\n"), ("b.txt", "One fish. Blue fish. Red fish.\n")] {
        std::fs::write(dir.join(name), text).expect("written");
        paths.push(dir.join(name).display().to_string());
    }
    let spans = dir.join("spans.txt");
    std::fs::write(&spans, "0 9\n").expect("written");
    let spans = spans.display().to_string();
    let layered = trex(&["siblings", "--by", "content", "--grain", "super", "--layer", "sentence", paths[0].as_str(), paths[1].as_str()]);
    let refused = trex(&["siblings", "--by", "content", "--grain", "super", "--partition", spans.as_str(), paths[0].as_str(), paths[1].as_str()]);
    let removed = std::fs::remove_dir_all(&dir);
    assert!(layered.status.success(), "{}", String::from_utf8_lossy(&layered.stderr));
    let shown = String::from_utf8_lossy(&layered.stdout).replace("\r\n", "\n");
    assert!(
        shown.starts_with("trex siblings (super grain, sentence layer): 2 files, 3 supertokens in the first, paired by content with the first file"),
        "{shown}"
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("name a text layer"), "{}", String::from_utf8_lossy(&refused.stderr));
    assert!(removed.is_ok(), "the test's files stayed in {}", dir.display());
}

#[test]
fn siblings_at_the_supertoken_grain_lists_the_first_files_supertokens_over_their_tiles() {
    // Two files that differ only in the number of their second line: each of
    // the first file's supertokens reads the token positions in its tile.
    let dir = std::env::temp_dir().join(format!("trex-siblings-super-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let mut paths = Vec::new();
    for (name, text) in [("a.txt", "id=1 ok\nid=2 ok\n"), ("b.txt", "id=1 ok\nid=3 ok\n")] {
        std::fs::write(dir.join(name), text).expect("written");
        paths.push(dir.join(name).display().to_string());
    }
    let out = trex(&["siblings", paths[0].as_str(), paths[1].as_str(), "--grain", "super"]);
    let plain = trex(&["siblings", paths[0].as_str(), paths[1].as_str()]);
    let removed = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let shown = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert!(shown.starts_with("trex siblings (super grain): 2 files, 2 supertokens in the first, compared position by position\n"), "{shown}");
    let line = |at: usize, unit: &str, n: [u64; 5]| {
        format!("    @{at:>6}  {unit:<14} n={:<4} match={:<4} differ={:<4} kinds match={:<4} differ={}\n", n[0], n[1], n[2], n[3], n[4])
    };
    // A supertoken runs to the line's end, so each line is one.
    let listed = [
        "\n  each supertoken over its tile (token positions: by text n, match and differ, then by kind match and differ), all 2:\n".to_string(),
        line(0, "id=1 ok", [4, 4, 0, 4, 0]),
        line(8, "id=2 ok", [4, 3, 1, 4, 0]),
    ]
    .concat();
    assert!(shown.ends_with(&listed), "{shown}");
    let plain = String::from_utf8_lossy(&plain.stdout).replace("\r\n", "\n");
    assert!(plain.starts_with("trex siblings: 2 files, compared position by position\n"), "{plain}");
    assert!(!plain.contains("each supertoken"), "nothing is listed at the default grain: {plain}");
    let table = |text: &str| text.lines().skip(1).take(6).collect::<Vec<_>>().join("\n");
    assert_eq!(table(&shown), table(&plain), "the table is the same at either grain");
    assert!(removed.is_ok(), "the test's files stayed in {}", dir.display());
}

#[test]
fn every_axis_at_the_super_grain_reads_the_layer_its_flags_name() {
    // Three sentences in two paragraphs.
    let input = "One is here. Two is there.\n\nThree is apart.\n";
    let runs: [&[&str]; 14] = [
        &["magnitude", "--grain", "super"],
        &["stress", "--grain", "super"],
        &["flow", "--grain", "super"],
        &["clock", "--grain", "super"],
        &["observe", "--grain", "super"],
        &["gravity", "--grain", "super"],
        &["context"],
        &["spectral", "--grain", "super"],
        &["seam", "--grain", "super"],
        &["redundancy", "--grain", "super"],
        &["echo", "--grain", "super"],
        &["relation", "--grain", "super", "--references"],
        &["shape", "--grain", "super"],
        &["orbit", "--grain", "super", "--fields"],
    ];
    for args in runs {
        let first = |layer: &[&str]| {
            let mut given = args.to_vec();
            given.extend(layer);
            given.extend(["--text", input]);
            super_listing(&given).lines().next().expect("a first line").to_string()
        };
        let sentences = first(&["--layer", "sentence"]);
        assert!(sentences.contains(", sentence layer") && sentences.contains(" 3 supertokens"), "{args:?}: {sentences}");
        let paragraphs = first(&["--layer", "paragraph"]);
        assert!(paragraphs.contains(", paragraph layer") && paragraphs.contains(" 2 supertokens"), "{args:?}: {paragraphs}");
        let role = first(&["--layer", "role"]);
        assert!(!role.contains(" layer"), "the role cut is named by no layer: {args:?}: {role}");
        assert_eq!(first(&[]), sentences, "prose reads its sentences where no layer is named: {args:?}");
    }
    // Where no layer is named, the lines of a log are read, and the role cut
    // of code.
    let mut log = String::new();
    for n in 1..=20 {
        log.push_str(&format!("2026-12-10 08:{n:02}:01 INFO server listening on port 80{n:02}\n"));
        log.push_str(&format!("2026-12-10 08:{n:02}:30 WARN request from 10.0.0.{n:02} took 1{n:02} ms\n"));
    }
    let lines = super_listing(&["magnitude", "--grain", "super", "--text", log.as_str()]);
    assert!(lines.lines().next().is_some_and(|first| first.contains(", line layer") && first.contains(" 40 supertokens")), "{lines}");
    let code = super_listing(&["magnitude", "--grain", "super", "--text", "fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n"]);
    assert!(code.lines().next().is_some_and(|first| !first.contains(" layer")), "{code}");
    // The listing reads the layer's units over their tiles.
    let listed = super_listing(&["stress", "--grain", "super", "--layer", "sentence", "--text", input]);
    // Each unit's text is shown to its first 14 characters.
    for (at, words) in [(0, "One is here."), (13, "Two is there."), (28, "Three is apart")] {
        assert!(listed.contains(&format!("\n    @{at:>6}  {words:<14} n=4 ")), "{words:?} at {at} in {listed}");
    }
    // The rules name where a sentence ends: a mark before a lowercase word
    // ends one under marks only, a line end before a capital one by default
    // and none under --line-ends never, and a comma no clause under
    // --clause-marks strong.
    let units = |rule: &[&str], layer: &str, text: &str| {
        let mut given = vec!["magnitude", "--grain", "super", "--layer", layer];
        given.extend(rule);
        given.extend(["--text", text]);
        super_listing(&given).lines().next().expect("a first line").to_string()
    };
    assert!(units(&[], "sentence", "Is it? yes it is.").contains(" 1 supertokens"));
    assert!(units(&["--sentence-marks", "marks"], "sentence", "Is it? yes it is.").contains(" 2 supertokens"));
    assert!(units(&[], "sentence", "first line\nSecond line").contains(" 2 supertokens"));
    assert!(units(&["--line-ends", "no_lowercase"], "sentence", "first line\nSecond line").contains(" 2 supertokens"));
    assert!(units(&["--line-ends", "never"], "sentence", "first line\nSecond line").contains(" 1 supertokens"));
    assert!(units(&[], "clause", "red, green; blue").contains(" 3 supertokens"));
    assert!(units(&["--clause-marks", "strong"], "clause", "red, green; blue").contains(" 2 supertokens"));
    let refused = |args: &[&str], said: &str| {
        let out = trex(args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && stderr.contains(said), "{args:?}: {stderr}");
    };
    refused(&["magnitude", "--layer", "sentence", "--text", "a"], "read the supertoken grain: give --grain super");
    refused(&["flow", "--layer", "sentence", "--text", "a"], "read the supertoken grain: give --grain super");
    refused(&["magnitude", "--grain", "super", "--layer", "word", "--text", "a"], "the layer is one of role, line, sentence");
    refused(&["magnitude", "--grain", "super", "--layer", "line", "--sentence-marks", "marks", "--text", "a"], "the line layer reads none");
    refused(&["magnitude", "--grain", "super", "--layer", "sentence", "--clause-marks", "strong", "--text", "a"], "the sentence layer reads none");
    refused(&["magnitude", "--grain", "super", "--layer", "partition", "--text", "a"], "give them as a partition");
    refused(&["magnitude", "--grain", "super", "--text", "a", "--layer"], "trex magnitude: --layer needs a value");
    // The record layer reads the records of the cut detection reads the
    // input through: a table's rows past its header, the first one's tile
    // holding the header too.
    let rows = super_listing(&["stress", "--grain", "super", "--layer", "record", "--text", "name,age\nann,31\nbob,42\n"]);
    assert!(rows.starts_with("trex stress (super grain, record layer): 23 bytes, "), "{rows}");
    for (at, record, n) in [(9, "ann,31", 6), (16, "bob,42", 3)] {
        assert!(rows.contains(&format!("\n    @{at:>6}  {record:<14} n={n} ")), "{record:?} at {at} in {rows}");
    }
    refused(&["stress", "--grain", "super", "--layer", "record", "--sentence-marks", "marks", "--text", "a,b\n1,2\n"], "the record layer reads none");
    refused(&["tokens", "--super", "--layer", "record", "--text", "a,b\n1,2\n"], "lists the records of the reading's cut");
}

#[test]
fn a_partition_file_gives_the_supertokens_an_axis_reads() {
    let dir = std::env::temp_dir().join(format!("trex-partition-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let write = |name: &str, text: &str| {
        std::fs::write(dir.join(name), text).expect("written");
        dir.join(name).display().to_string()
    };
    // Two units of two words each, a comment and a blank line passed over.
    let given = write("given.txt", "# start end\n0 7\n\n8,16\n");
    let bad = write("bad.txt", "0 7 9\n");
    let past = write("past.txt", "0 99\n");
    let out = trex(&["stress", "--grain", "super", "--partition", given.as_str(), "--text", "red one blue two"]);
    let named = trex(&["stress", "--grain", "super", "--layer", "partition", "--partition", given.as_str(), "--text", "red one blue two"]);
    let other = trex(&["stress", "--grain", "super", "--layer", "line", "--partition", given.as_str(), "--text", "red one blue two"]);
    let bad = trex(&["stress", "--grain", "super", "--partition", bad.as_str(), "--text", "red one blue two"]);
    let past = trex(&["stress", "--grain", "super", "--partition", past.as_str(), "--text", "red one blue two"]);
    let removed = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let shown = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert!(shown.starts_with("trex stress (super grain, partition layer): 16 bytes, 4 tokens, 2 supertokens, "), "{shown}");
    for (at, words) in [(0, "red one"), (8, "blue two")] {
        assert!(shown.contains(&format!("\n    @{at:>6}  {words:<14} n=2 ")), "{words:?} at {at} in {shown}");
    }
    assert_eq!(String::from_utf8_lossy(&named.stdout), String::from_utf8_lossy(&out.stdout), "--layer partition names the same units");
    assert!(String::from_utf8_lossy(&other.stderr).contains("give --layer partition or no --layer"), "{}", String::from_utf8_lossy(&other.stderr));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("a unit is its start and its end in bytes"), "{}", String::from_utf8_lossy(&bad.stderr));
    assert!(String::from_utf8_lossy(&past.stderr).contains("past the input's 16"), "{}", String::from_utf8_lossy(&past.stderr));
    assert!(removed.is_ok(), "the test's files stayed in {}", dir.display());
}

#[test]
fn siblings_and_tokens_read_the_layer_their_flags_name() {
    let dir = std::env::temp_dir().join(format!("trex-siblings-layer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let mut paths = Vec::new();
    for (name, text) in [("a.txt", "One is here. Two is there.\n"), ("b.txt", "One is here. Two is near.\n")] {
        std::fs::write(dir.join(name), text).expect("written");
        paths.push(dir.join(name).display().to_string());
    }
    let out = trex(&["siblings", paths[0].as_str(), paths[1].as_str(), "--grain", "super", "--layer", "sentence"]);
    let removed = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let shown = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert!(shown.starts_with("trex siblings (super grain, sentence layer): 2 files, 2 supertokens in the first, "), "{shown}");
    assert!(shown.contains("\n    @     0  One is here.   n=4    match=4    differ=0    "), "{shown}");
    assert!(shown.contains("\n    @    13  Two is there.  n=4    match=3    differ=1    "), "{shown}");
    assert!(removed.is_ok(), "the test's files stayed in {}", dir.display());
    // trex tokens --super lists the layer's units in place of the cut's.
    let units = super_listing(&["tokens", "--super", "--layer", "sentence", "--text", "One is here. Two is there.\n\nThree is apart.\n"]);
    assert_eq!(units, "[0..12] plain tokens=4\n[13..26] plain tokens=4\n[28..43] plain tokens=4\n");
    let json = super_listing(&["tokens", "--super", "--layer", "sentence", "--json", "--text", "One is here. Two."]);
    assert!(json.contains("{\"layer\":\"sentence\",\"role\":\"plain\",\"start\":0,\"end\":12,\"tokens\":\"4\"}"), "{json}");
    let bare = trex(&["tokens", "--layer", "sentence", "--text", "a"]);
    assert!(!bare.status.success() && String::from_utf8_lossy(&bare.stderr).contains("give --super"));
    // A YAML mapping, a JSON document and a JSON Lines file of prose values,
    // whose cuts list each value and then the words inside it: the listing
    // cuts the layer over the lex an axis reads, so it lists the axis's
    // units.
    for nested in [
        "title: The model writes clearly. It hedges often.\nnote: Then it answers, and it stops.\n",
        "{\"title\": \"The model writes clearly. It hedges often.\", \"note\": \"Then it answers; it stops.\"}\n",
        "{\"text\": \"One is here. Two is there.\"}\n{\"text\": \"Three is apart, and four.\"}\n",
    ] {
        for layer in ["line", "paragraph", "document", "sentence", "clause"] {
            let listed = super_listing(&["tokens", "--super", "--layer", layer, "--text", nested]);
            let read = super_listing(&["stress", "--grain", "super", "--layer", layer, "--limit", "1000", "--text", nested]);
            let starts: Vec<&str> = listed.lines().filter_map(|line| line.strip_prefix('[')?.split("..").next()).collect();
            let at: Vec<&str> = read.lines().filter_map(|line| line.trim_start().strip_prefix('@')).map(|rest| rest.trim_start().split(' ').next().unwrap_or("")).collect();
            assert!(!starts.is_empty() && starts == at, "{layer} over {nested:?}: {starts:?} against {at:?}");
        }
    }
}

#[test]
fn clock_counts_how_the_timestamps_of_the_lines_move() {
    // Six timestamps in UTC, so no zone setting changes them: forward a
    // second, to the same time, forward three, back two, forward three.
    let text = "2026-11-22T10:00:00Z start\n2026-11-22T10:00:01Z a\n2026-11-22T10:00:01Z b\n\
                2026-11-22T10:00:04Z c\n2026-11-22T10:00:02Z d\n2026-11-22T10:00:05Z e\n";
    let out = trex(&["clock", "--text", text]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let shown = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    // The forward gaps of 1, 3 and 3 seconds vary by the square root of
    // 3 * 19 / 7^2 - 1, 0.404; the first of the two longest ends at line 4.
    let whole = format!(
        "trex clock: {} bytes, dated timestamps: 6, timestamps with no date: 0\n\
         \x20 from each timestamp to the next: forward 3, same time 1, back 1\n\
         \x20 steps forward: average 2333.333 ms, variation 0.404, longest 3000.000 ms, ending at line 4\n\
         \x20 largest step back: 2000.000 ms, back to line 5\n\
         \x20 earliest to latest timestamp: 5.000 s, 1.200 timestamps a second\n",
        text.len()
    );
    assert_eq!(shown, whole);
    // Halves of 71 bytes: the first has the lines that start at bytes 0, 27
    // and 50, the second those at 73, 96 and 119.
    let halves = trex(&["clock", "--spans", "2", "--text", text]);
    let halves = String::from_utf8_lossy(&halves.stdout).replace("\r\n", "\n");
    assert!(
        halves.ends_with(
            "  spans:\n    bytes 0..71:\n      from each timestamp to the next: forward 1, same time 1, back 0\n\
             \x20     steps forward: average 1000.000 ms, variation 0.000, longest 1000.000 ms, ending at line 2\n\
             \x20     earliest to latest timestamp: 1.000 s, 3.000 timestamps a second\n\
             \x20   bytes 71..142:\n      from each timestamp to the next: forward 1, same time 0, back 1\n\
             \x20     steps forward: average 3000.000 ms, variation 0.000, longest 3000.000 ms, ending at line 6\n\
             \x20     largest step back: 2000.000 ms, back to line 5\n\
             \x20     earliest to latest timestamp: 3.000 s, 1.000 timestamps a second\n"
        ),
        "{halves}"
    );
    // At the supertoken grain each line is a supertoken, and its tile holds
    // the one line that starts in it: one timestamp and no step each.
    let units = trex(&["clock", "--grain", "super", "--text", text]);
    assert!(units.status.success(), "{}", String::from_utf8_lossy(&units.stderr));
    let units = String::from_utf8_lossy(&units.stdout).replace("\r\n", "\n");
    let head = format!("trex clock (super grain): {} bytes, 6 supertokens, dated timestamps: 6, timestamps with no date: 0\n", text.len());
    assert!(units.starts_with(&head), "{units}");
    let what = "dated timestamps; steps forward, at the same time and back";
    assert!(units.contains(&format!("\n  each supertoken over its tile ({what}), all 6:\n")), "{units}");
    for at in [0, 27, 50, 73, 96, 119] {
        let line = format!("\n    @{at:>6}  {:<14} n=1    fwd=0    same=0    back=0\n", "2026-11-22T10:");
        assert!(units.contains(&line), "{line:?} in {units}");
    }
    let plain = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(!plain.contains("supertoken"), "listed only at the super grain");
}

#[test]
fn orbit_fields_counts_the_records_that_differ_only_in_the_order_of_their_fields() {
    // The second line has the first's two fields the other way round, the
    // third is the first again, and the fourth has one field.
    let text = "a=1, b=2\nb=2, a=1\na=1, b=2\nc=3\n";
    let out = trex(&["orbit", "--fields", "--group", "identity", "--text", text]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        "trex orbit --fields (group identity): 4 records, 3 with two fields or more\n\
         \x20   distinct as written: 3\n\
         \x20   distinct by their fields in order: 3\n\
         \x20   distinct by their fields in any order: 2\n\
         \x20   the same as another except for the order of their fields: 1\n"
    );
}

#[test]
fn orbit_fields_at_the_supertoken_grain_lists_the_records_each_supertoken_starts() {
    // Three records: a semicolon cuts a line into supertokens, so the first
    // and third lines' records are read by their first supertokens, the
    // third's after its indent.
    let text = "a=1; b=2\nc=3\n  d=4; e=5\n";
    let out = trex(&["orbit", "--fields", "--group", "identity", "--grain", "super", "--text", text]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let shown = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert!(shown.starts_with("trex orbit --fields (group identity, super grain): 3 records, 2 with two fields or more, 5 supertokens\n"), "{shown}");
    let line = |at: usize, unit: &str, r: [u64; 5]| {
        format!("    @{at:>6}  {unit:<14} records={:<3} two+={:<3} written={:<3} in order={:<3} any order={}\n", r[0], r[1], r[2], r[3], r[4])
    };
    let listed = [
        line(0, "a=1", [1, 1, 1, 1, 1]),
        line(5, "b=2", [0, 0, 0, 0, 0]),
        line(9, "c=3", [1, 0, 1, 1, 1]),
        line(15, "d=4", [1, 1, 1, 1, 1]),
        line(20, "e=5", [0, 0, 0, 0, 0]),
    ]
    .concat();
    assert!(shown.ends_with(&listed), "{shown}");
    let refused = trex(&["orbit", "--grain", "super", "--text", text]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("add --fields"));
}

#[test]
fn units_reads_each_unit_against_the_earlier_units_and_the_layer_below() {
    let run = |args: &[&str]| -> String {
        let out = trex(args);
        assert!(out.status.success(), "{args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
    };
    let lines = "Stop here.\nGo on.\nSTOP HERE.\nStop here.\nGo  on.";
    let read = run(&["units", "--text", lines, "--layer", "line"]);
    assert!(
        read.starts_with("trex units (line layer, keyed by text): 47 bytes, 5 units, 1 after one of their key, 3 after one of their shape\n"),
        "{read}"
    );
    // The fourth line is the first's again, by its text and by its shape.
    assert!(read.contains("\n    #3     @    29  Stop here.      echo     0   1  shape     1   2  seam "), "{read}");
    assert!(read.contains("\n    #0     @     0  Stop here.      echo     -   0  shape     -   0  seam      -  bound "), "{read}");
    assert!(read.trim_end().ends_with("bound      -"), "the last line has no cut after it: {read}");
    let folded = run(&["units", "--text", lines, "--layer", "line", "--key", "folded"]);
    assert!(folded.starts_with("trex units (line layer, keyed by folded text): 47 bytes, 5 units, 2 after one of their key"), "{folded}");
    let tokens = run(&["units", "--text", lines, "--layer", "line", "--key", "orbit", "--group", "case"]);
    assert!(tokens.starts_with("trex units (line layer, keyed by tokens under case): 47 bytes, 5 units, 3 after one of their key"), "{tokens}");
    let held = run(&["units", "--text", "One, two. Three.\n\nFour, five six.", "--layer", "paragraph", "--below", "clause"]);
    assert!(held.starts_with("trex units (paragraph layer, holding the clause layer's units, keyed by text)"), "{held}");
    assert!(held.contains("  holds   3 crossing  0  tokens 2-2 mean 2.00\n"), "{held}");
    assert!(held.contains("  holds   2 crossing  0  tokens 2-3 mean 2.50\n"), "{held}");
    let limited = run(&["units", "--text", lines, "--layer", "line", "--limit", "2"]);
    assert!(limited.contains("\n    ... (+3 more units; raise --limit)\n"), "{limited}");
    let refused = |args: &[&str], said: &str| {
        let out = trex(args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && stderr.contains(said), "{args:?}: {stderr}");
    };
    refused(&["units", "--text", lines, "--key", "shape"], "--key takes text, folded or orbit, not 'shape'");
    refused(&["units", "--text", lines, "--group", "case"], "give --key orbit");
    refused(&["units", "--text", lines, "--below", "partition"], "not the layer below it");
    refused(&["units", "--text", lines, "--layer", "line", "--clause-marks", "strong"], "neither layer read is one");
}
