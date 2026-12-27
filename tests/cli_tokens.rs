//! `trex tokens`, `trex escape`, `trex detect` and `trex lenses` through the
//! compiled binary: the tokens an input is read as, a text written as the
//! pattern that matches it, what an input is, and the lenses an expression
//! can name.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn trex(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_trex")).args(args).output().expect("run trex")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// A directory of the test's own under the system's temporary one, removed
/// when the test ends.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("trex/tokens-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Dir(dir)
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }

    fn write(&self, name: &str, bytes: &[u8]) -> String {
        std::fs::write(self.0.join(name), bytes).expect("write input");
        self.path(name)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("remove temp dir");
    }
}

#[test]
fn each_token_prints_with_its_byte_span_and_kind() {
    let out = trex(&["tokens", "--text", "retry 3 times in 1500ms"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "[0..5] word \"retry\"\n[6..7] number \"3\"\n[8..13] word \"times\"\n[14..16] word \"in\"\n[17..23] duration \"1500ms\"\n"
    );
    // Whitespace is left out unless asked for.
    let out = trex(&["tokens", "--text", "a 1", "--whitespace"]);
    assert_eq!(stdout(&out), "[0..1] word \"a\"\n[1..2] whitespace \" \"\n[2..3] number \"1\"\n");
}

#[test]
fn a_listing_spilled_to_disk_is_the_listing_in_memory_and_a_trex_spill_it_does_not_take_is_refused() {
    let spill = Dir::new("spill");
    let inputs = Dir::new("spilled-input");
    let text = "call(alpha, beta) then [x = 1] and {y}";
    let file = inputs.write("input.txt", text.as_bytes());
    let run = |input: &[&str], vars: &[(&str, &str)]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_trex"));
        // Text detection reads with the standard cut, so a refusal there is
        // not read past through another cut.
        command.args(["tokens", "--super", "--lens", "standard"]).args(input);
        for (name, value) in vars {
            command.env(name, value);
        }
        if input != ["-"] {
            return command.output().expect("run trex");
        }
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().expect("run trex");
        child.stdin.take().expect("its standard input").write_all(text.as_bytes()).expect("write the standard input");
        child.wait_with_output().expect("trex ends")
    };
    let folder = spill.path("");
    // The text given inline, a file and the standard input, whose bytes the
    // reading keeps spilled too.
    let given: [&[&str]; 3] = [&["--text", text], &[&file], &["-"]];
    for input in given {
        let in_memory = run(input, &[]);
        assert!(in_memory.status.success(), "{input:?}: {}", stderr(&in_memory));
        let spilled = run(input, &[("TREX_SPILL", "always"), ("TREX_SPILL_DIR", &folder)]);
        assert!(spilled.status.success(), "{input:?}: {}", stderr(&spilled));
        assert_eq!(stdout(&spilled), stdout(&in_memory), "{input:?}");
        assert_eq!(std::fs::read_dir(&spill.0).expect("the spill folder").count(), 0, "{input:?}: the spill files are removed");
    }
    let refused = run(&["--text", text], &[("TREX_SPILL", "sometimes")]);
    assert!(!refused.status.success());
    assert!(stderr(&refused).contains("TREX_SPILL is sometimes"), "{}", stderr(&refused));
    assert!(!stderr(&refused).contains("panicked"), "{}", stderr(&refused));
}

#[test]
fn detection_notes_a_reading_the_spill_store_stopped_and_names_no_type_by_it() {
    let inputs = Dir::new("stopped-readings");
    let lines_text = "{\"id\": 1, \"name\": \"a\"}\n{\"id\": 2, \"name\": \"b\"}\n{\"id\": 3, \"name\": \"c\"}\n";
    let yaml_text = "name: a\nitems:\n  - one\n  - two\nkind: list\n";
    let lines = inputs.write("records.jsonl", lines_text.as_bytes());
    let yaml = inputs.write("list.yaml", yaml_text.as_bytes());
    let detect = |input: &[&str], vars: &[(&str, &str)]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_trex"));
        command.arg("detect").args(input);
        for (name, value) in vars {
            command.env(name, value);
        }
        let out = command.output().expect("run trex");
        assert!(!stderr(&out).contains("panicked"), "{input:?}: {}", stderr(&out));
        out
    };
    for (file, text, name, reading) in [(&lines, lines_text, "text/jsonl", "a JSON Lines reading"), (&yaml, yaml_text, "text/yaml", "a YAML reading")] {
        // The spill store working, the file reads as its type.
        let read = detect(&[file.as_str()], &[]);
        assert!(read.status.success(), "{file}: {}", stderr(&read));
        assert!(stdout(&read).lines().next().is_some_and(|first| first.contains(&format!(" {name} (read) "))), "{}", stdout(&read));
        // A file is read through the spill store, so a TREX_SPILL value the
        // store does not take refuses the file, as it refuses a listing's.
        let refused = detect(&[file.as_str()], &[("TREX_SPILL", "sometimes")]);
        assert!(!refused.status.success(), "{file}: {}", stdout(&refused));
        assert!(stderr(&refused).contains("TREX_SPILL is sometimes, and the one value it takes is always"), "{}", stderr(&refused));
        // The same bytes given inline reach detection, and the setting stops
        // detection's reading of them: a note says so, with the setting, and
        // no type is named by it.
        let given = detect(&["--text", text], &[("TREX_SPILL", "sometimes")]);
        assert!(given.status.success(), "{name}: {}", stderr(&given));
        let stopped = stdout(&given);
        assert!(!stopped.contains(&format!(" {name} ")), "{stopped}");
        let Some((_, after)) = stopped.split_once(&format!("{reading} the spill store stopped: ")) else {
            panic!("{reading}'s note in {stopped}");
        };
        let note = after.split("; ").next().expect("the note's words");
        assert!(note.contains("TREX_SPILL is sometimes, and the one value it takes is always"), "{note}");
    }
}

#[test]
fn json_carries_each_tokens_value_as_scan_json_writes_values() {
    let out = trex(&["tokens", "--text", "3 in 1500ms from 10.0.0.1", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out).trim(),
        concat!(
            r#"[{"kind":"number","start":0,"end":1,"source_start":0,"source_end":1,"text":"3","value":3},"#,
            r#"{"kind":"word","start":2,"end":4,"source_start":2,"source_end":4,"text":"in","value":null},"#,
            r#"{"kind":"duration","start":5,"end":11,"source_start":5,"source_end":11,"text":"1500ms","value":1500000000},"#,
            r#"{"kind":"word","start":12,"end":16,"source_start":12,"source_end":16,"text":"from","value":null},"#,
            r#"{"kind":"ip","start":17,"end":25,"source_start":17,"source_end":25,"text":"10.0.0.1","value":"167772161"}]"#
        )
    );
}

#[test]
fn a_declared_shape_is_one_token_of_its_own_name() {
    let dir = Dir::new("lib");
    let lib = dir.write("ticket.trex", b"shape ticket = `[A-Z]{2,4}-\\d{1,4}`\n");
    let out = trex(&["tokens", "--text", "see XYZ-9 now", "--lib", &lib]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "[0..3] word \"see\"\n[4..9] ticket \"XYZ-9\"\n[10..13] word \"now\"\n");
}

#[test]
fn a_binary_file_is_refused_unless_binary_asks_for_it() {
    let dir = Dir::new("binary");
    let bin = dir.write("d.bin", b"x 3\0\n");
    let out = trex(&["tokens", &bin]);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(stderr(&out).contains("d.bin reads as binary data, which holds a NUL byte; --binary lexes it"), "{}", stderr(&out));
    let out = trex(&["tokens", &bin, "--binary"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).starts_with("[0..1] word \"x\"\n[2..3] number \"3\"\n"), "{}", stdout(&out));
    let text = dir.write("a.log", b"x 3\n");
    assert_eq!(stdout(&trex(&["tokens", &text])), "[0..1] word \"x\"\n[2..3] number \"3\"\n");
}

#[test]
fn escape_writes_the_pattern_that_matches_the_text_literally() {
    let out = trex(&["escape", "x.y"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let pattern = stdout(&out).trim().to_string();
    assert_eq!(pattern, "\"x.y\"");
    let found = trex(&["scan", &pattern, "--text", "say x.y now xay x. y"]);
    assert_eq!(stdout(&found), "[4..7] \"x.y\"\n");
    assert_eq!(stdout(&trex(&["escape", "a \"b\" \\c"])), "\"a \\\"b\\\" \\\\c\"\n");
    // One text, given whole.
    assert!(!trex(&["escape"]).status.success());
    let two = trex(&["escape", "a", "b"]);
    assert!(!two.status.success());
    assert!(stderr(&two).contains("quote a text holding spaces"), "{}", stderr(&two));
}

#[test]
fn a_lens_reads_the_input_before_the_listing() {
    let out = trex(&["tokens", "--lens", "compress", "--text", "M628.24 5.68c-.6"]);
    assert_eq!(
        stdout(&out),
        "[0..1] word \"M\"\n[1..7] number \"628.24\"\n[8..12] number \"5.68\"\n[12..13] word \"c\"\n[13..16] number \"-.6\"\n",
        "{}",
        stderr(&out)
    );
    // The offsets are in the bytes the cut read: here, the decoded payload.
    let out = trex(&["tokens", "--lens", "base64? compress", "--text", "TTEuNSAtLjU="]);
    assert_eq!(
        stdout(&out),
        "[0..1] word \"M\" (input 0..2)\n[1..4] number \"1.5\" (input 1..6)\n[5..8] number \"-.5\" (input 6..11)\n",
        "{}",
        stderr(&out)
    );
    // Declarations are read under a lens as under the standard cut.
    let out = trex(&["tokens", "--lens", "compress", "--shape", "code = `#\\h{6}`", "--text", "fill #6e2b0f"]);
    assert_eq!(stdout(&out), "[0..4] word \"fill\"\n[5..12] code \"#6e2b0f\"\n", "{}", stderr(&out));
    let unknown = trex(&["tokens", "--lens", "gzipped", "--text", "x"]);
    assert!(!unknown.status.success());
    assert!(stderr(&unknown).contains("there is no lens named gzipped"), "{}", stderr(&unknown));
    // A lens that cannot read the input warns, naming the lens and the input,
    // and the input is read through detection.
    let unread = trex(&["tokens", "--lens", "base64", "--text", "a-b c"]);
    assert!(unread.status.success(), "{}", stderr(&unread));
    assert_eq!(
        stderr(&unread),
        "trex tokens: warning: --lens base64: no way through the lens expression reads this input: base64: not a base64 payload: a character outside the alphabet, or a length no payload has, so the input is read through detection\n"
    );
    assert_eq!(stdout(&unread), "[0..1] word \"a\"\n[1..2] punct \"-\"\n[2..3] word \"b\"\n[4..5] word \"c\"\n");
}

#[test]
fn a_lens_a_pattern_file_declares_reads_as_a_shipped_one_does_and_its_tests_run() {
    let dir = Dir::new("declared");
    // "//5oAGkA" is base64 for "hi" in UTF-16 behind a byte order mark.
    let lib = dir.write(
        "lenses.trex",
        b"lens b64text = base64 text\ntest lens b64text accepts \"//5oAGkA\" as \"hi\" rejects \"a-b c\"\n",
    );
    // The expression names the lens whether --lens comes before --lib or after.
    let out = trex(&["tokens", "--lens", "b64text", "--lib", &lib, "--text", "//5oAGkA"]);
    assert_eq!(stdout(&out), "[0..2] word \"hi\" (input 2..8)\n", "{}", stderr(&out));
    let tested = trex(&["lib", "--test", &lib]);
    assert!(tested.status.success(), "{}", stdout(&tested));
    assert!(stdout(&tested).ends_with("lenses.trex: 1 test passed\n"), "{}", stdout(&tested));
    let wrong = dir.write("wrong.trex", b"lens b64 = base64\ntest lens b64 accepts \"aGk=\" as \"ho\"\n");
    let tested = trex(&["lib", "--test", &wrong]);
    assert!(!tested.status.success(), "{}", stdout(&tested));
    assert!(
        stdout(&tested).contains("wrong.trex:2: lens b64 accepts \"aGk=\" as \"ho\": read through base64 standard as \"hi\"\n"),
        "{}",
        stdout(&tested)
    );
    // A lens declared inline reads too.
    let out = trex(&["tokens", "--declare", "lens b64 = base64", "--lens", "b64", "--text", "aGk="]);
    assert_eq!(stdout(&out), "[0..2] word \"hi\" (input 0..3)\n", "{}", stderr(&out));
}

#[test]
fn lenses_lists_the_shipped_lenses_then_the_declared_ones_with_their_kinds() {
    let out = trex(&["lenses"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.starts_with("name          kind    source   what\nstandard      cut     shipped  the cut that patterns read\n"),
        "{text}"
    );
    assert!(text.contains("\ninstructions  cut     shipped  machine code cut as one token an instruction"), "{text}");
    assert!(text.contains("\ndetect        unwrap  shipped  the unwrap lenses detection names"), "{text}");
    // A declared lens's kind is read from its expression, and its what is
    // the expression as written.
    let dir = Dir::new("lenses");
    let lib = dir.write("lenses.trex", b"lens b64text = base64 text\n");
    let out = trex(&["lenses", "--lib", &lib, "--declare", "lens maybe = standard | text", "--json"]);
    let json = stdout(&out);
    assert!(json.contains(r#""name":"b64text","kind":"unwrap","source":""#), "{json}");
    assert!(json.contains(r#"{"name":"maybe","kind":"mixed","source":"--declare","what":"standard | text"}"#), "{json}");
    let refused = trex(&["lenses", "--declare", "lens never = compress base64"]);
    assert!(!refused.status.success());
    assert!(stderr(&refused).contains("no way through compress base64 reads an input"), "{}", stderr(&refused));
}

#[test]
fn a_listing_given_no_lens_reads_through_detection() {
    // A base64 payload is listed as the bytes it decodes to, and --verbose says so.
    // Each token gives its span in the input: a decoded byte comes from
    // the two base64 characters holding its bits.
    let out = trex(&["tokens", "--text", "TTEuNSAtLjU=", "--verbose"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        concat!(
            "[0..2] word \"M1\" (input 0..3)\n[2..3] punct \".\" (input 2..4)\n[3..4] number \"5\" (input 4..6)\n",
            "[5..6] punct \"-\" (input 6..8)\n[6..7] punct \".\" (input 8..10)\n[7..8] number \"5\" (input 9..11)\n"
        )
    );
    assert_eq!(stderr(&out), "trex tokens: detection read the input through base64\n");
    assert_eq!(stderr(&trex(&["tokens", "--text", "TTEuNSAtLjU="])), "", "the note is given only when asked for");
    let raw = trex(&["tokens", "--text", "TTEuNSAtLjU=", "--lens", "standard"]);
    assert_eq!(stdout(&raw), "[0..11] word \"TTEuNSAtLjU\"\n[11..12] punct \"=\"\n", "{}", stderr(&raw));
    // UTF-16 with no byte order mark holds NUL bytes, and reads as text,
    // here a table the csv cut reads after the text lens.
    let dir = Dir::new("listing");
    let utf16: Vec<u8> = "id,host\n1,a\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let csv = dir.write("hosts.csv", &utf16);
    let out = trex(&["tokens", &csv, "--verbose"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        concat!(
            "[0..2] name \"id\" path=/1/id (input 0..4)\n[3..7] name \"host\" path=/1/host (input 6..14)\n",
            "[8..9] string \"1\" path=/2/id (input 16..18)\n[8..9] number \"1\" path=/2/id (input 16..18)\n",
            "[10..11] string \"a\" path=/2/host (input 20..22)\n[10..11] word \"a\" path=/2/host (input 20..22)\n"
        )
    );
    assert!(stderr(&out).ends_with("hosts.csv through text\n"), "{}", stderr(&out));
    // A container lists its members' tokens, so one of no members lists no
    // token and writes no error.
    let zip = dir.write("empty.zip", &[&b"PK\x05\x06"[..], &[0; 18]].concat());
    let out = trex(&["tokens", &zip]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "", "{}", stderr(&out));
    assert_eq!(stderr(&out), "");
    // A file whose bytes, as the cut reads them, hold a NUL is refused with
    // the format detection names: the file's own, or what a lens unwrapped.
    let dot_png: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90\x77\x53\xde\x00\x00\x00\x0cIDAT\x08\xd7\x63\xf8\xcf\xc0\x00\x00\x03\x01\x01\x00\x18\x1d\x8d\xb0\x00\x00\x00\x00IEND\xae\x42\x60\x82";
    let raw = dir.write("dot.png", dot_png);
    let out = trex(&["tokens", &raw]);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(stderr(&out).contains("dot.png reads as a PNG image, which holds a NUL byte; --binary lexes it"), "{}", stderr(&out));
    let png = dir.write(
        "dot.b64",
        b"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVQI12P4z8AAAAMBAQAYHY2wAAAAAElFTkSuQmCC\n",
    );
    let out = trex(&["tokens", &png]);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(stderr(&out).contains("dot.b64 reads as a PNG image, which holds a NUL byte; --binary lexes it"), "{}", stderr(&out));
    assert!(trex(&["tokens", &png, "--binary"]).status.success());
}

/// A file of the corpus, fetched by tools/fetch_corpus.py; absent, the test
/// fails naming the step rather than passing over it.
fn corpus_file(source: &str, name: &str) -> String {
    let corpus = match std::env::var_os("TREX_CORPUS") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
    };
    let file = corpus.join(source).join(name);
    assert!(file.is_file(), "{} is absent: run python tools/fetch_corpus.py", file.display());
    file.to_string_lossy().into_owned()
}

/// The corpus's Mutopia prelude.
fn prelude() -> String {
    corpus_file("mutopia-bwv846-5", "wtk1-prelude1.mid")
}

#[test]
fn a_midi_file_lists_its_events_with_their_place_and_super_lists_the_units() {
    let file = prelude();
    let out = trex(&["tokens", &file, "--verbose"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(stderr(&out), format!("trex tokens: detection read {file} through midi\n"));
    // The first event is the first track's name, its words following it,
    // each with the event's track, tick and time.
    let lines: Vec<&str> = text.lines().collect();
    // Each token's span in the file follows, the first event's record coming
    // from the first track chunk's first event.
    assert!(lines[0].contains("] track_name \"control track\" track=1 len=13 tick=0 time=0.000s (input 22..39)"), "{}", lines[0]);
    assert!(lines[1].contains("] word \"control\" track=1 tick=0 time=0.000s (input "), "{}", lines[1]);
    assert!(text.contains("] time_signature 4/4 track=1 numerator=4 denominator=4 clocks=18 thirty_seconds=8 tick=0 time=0.000s (input "), "{text}");
    assert!(text.contains("] tempo 60 track=1 tempo=1000000 tick=0 time=0.000s (input "), "{text}");
    let note = lines.iter().find(|l| l.contains("] note_on ")).expect("a note on");
    assert!(note.contains(" channel=") && note.contains(" pitch=") && note.contains(" velocity=") && note.contains(" tick=") && note.contains(" time="), "{note}");
    // The units: bars, beats, chords and notes with their folds.
    let out = trex(&["tokens", &file, "--super"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let units = stdout(&out);
    assert!(units.contains("] measure number=1 meter=4/4 tempo=60.000 notes="), "{units}");
    assert!(units.contains("] beat number=1 measure=1 notes="), "{units}");
    assert!(units.contains("] note ") && units.contains(" velocity=") && units.contains(" duration="), "{units}");
    // The objects carry the fields as an object of their own.
    let out = trex(&["tokens", &file, "--json"]);
    let json = stdout(&out);
    assert!(json.starts_with(r#"[{"kind":"track_name","#), "{json}");
    assert!(json.contains(r#""fields":{"track":1,"len":13,"tick":0,"time":0}"#), "{json}");
    // A track as a member, by its number and by its name.
    let second = trex(&["tokens", &format!("{file}/2")]);
    assert!(second.status.success(), "{}", stderr(&second));
    assert!(stdout(&second).lines().all(|l| l.contains(" track=2 ")), "{}", stdout(&second));
    let upper = trex(&["tokens", &format!("{file}/upper:")]);
    assert!(upper.status.success(), "{}", stderr(&upper));
    assert!(stdout(&upper).lines().all(|l| l.contains(" track=3 ")), "{}", stdout(&upper));
    let absent = trex(&["tokens", &format!("{file}/9")]);
    assert!(!absent.status.success());
    assert!(stderr(&absent).contains("no member 9; its members are 1, 2, 3"), "{}", stderr(&absent));
    // Detection names the file and the stream inside it.
    let found = trex(&["detect", &file]);
    let text = stdout(&found);
    assert!(text.starts_with("[0..4676] music/midi (confirmed) format=1 tracks=3 ticks_per_beat=384 decoded_bytes="), "{text}");
    assert!(text.contains("lens midi\n"), "{text}");
    assert!(text.contains(" music/events (structure) format=1 tracks=3 events="), "{text}");
}

#[test]
fn a_json_text_lists_its_values_with_their_paths_and_super_lists_the_units() {
    let dir = Dir::new("json");
    let file = dir.write("data.json", br#"{"user": {"name": "alice smith", "tags": ["a", "b"], "age": 30, "ok": true, "x": null}}"#);
    let out = trex(&["tokens", &file]);
    assert!(out.status.success(), "{}", stderr(&out));
    // One token a value or a member's name, the words of a string after its
    // head, each with its path.
    assert_eq!(
        stdout(&out),
        "[1..7] name \"user\" path=/user\n\
         [10..16] name \"name\" path=/user/name\n\
         [18..31] string \"alice smith\" path=/user/name\n\
         [19..24] word \"alice\" path=/user/name\n\
         [25..30] word \"smith\" path=/user/name\n\
         [33..39] name \"tags\" path=/user/tags\n\
         [42..45] string \"a\" path=/user/tags/0\n\
         [43..44] word \"a\" path=/user/tags/0\n\
         [47..50] string \"b\" path=/user/tags/1\n\
         [48..49] word \"b\" path=/user/tags/1\n\
         [53..58] name \"age\" path=/user/age\n\
         [60..62] number \"30\" path=/user/age\n\
         [64..68] name \"ok\" path=/user/ok\n\
         [70..74] boolean true path=/user/ok\n\
         [76..79] name \"x\" path=/user/x\n\
         [81..85] null null path=/user/x\n"
    );
    let json = stdout(&trex(&["tokens", &file, "--json"]));
    assert!(json.contains(r#"{"kind":"string","start":18,"end":31,"source_start":18,"source_end":31,"text":"\"alice smith\"","value":"alice smith","path":"/user/name"}"#), "{json}");
    // The units: the root object, the objects, arrays and members inside it,
    // and the groupings of the words inside each string.
    let out = trex(&["tokens", &file, "--super"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let units = stdout(&out);
    for line in [
        "[0..87] object path= len=1 keys=1 depth=0 bytes=87\n",
        "[9..86] object path=/user len=5 keys=5 depth=1 bytes=77\n",
        "[41..51] array path=/user/tags len=2 depth=2 bytes=10\n",
        "[1..86] member path=/user name=user type=object depth=1 bytes=85\n",
        "[10..31] member path=/user/name name=name type=string depth=2 bytes=21\n",
        "[19..30] plain tokens=2\n",
    ] {
        assert!(units.contains(line), "{line:?} in {units}");
    }
    let found = stdout(&trex(&["detect", &file]));
    assert!(found.starts_with("[0..87] text/json (read) root=object depth=3: a whole parse of an object; lens json\n"), "{found}");
    // A json lines file: each line a record, each path led by its line.
    let lines = dir.write("data.jsonl", b"{\"id\": 1, \"name\": \"alice\"}\n{\"id\": 2, \"name\": \"bob\", \"tags\": [\"x\"]}\n");
    let out = trex(&["tokens", &lines]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.starts_with("[1..5] name \"id\" path=/1/id\n[7..8] number \"1\" path=/1/id\n"), "{text}");
    assert!(text.contains("] string \"x\" path=/2/tags/0\n"), "{text}");
    let units = stdout(&trex(&["tokens", &lines, "--super"]));
    assert!(units.starts_with("[0..26] record line=1 path=/1 type=object len=2 bytes=26\n[27..66] record line=2 path=/2 type=object len=3 bytes=39\n"), "{units}");
    let found = stdout(&trex(&["detect", &lines]));
    assert!(
        found.starts_with("[0..67] text/jsonl (read) records=2 root=object depth=2: a parse of each line: 2 of 2 lines are JSON records with a key of the template id, name; lens jsonl\n"),
        "{found}"
    );
    // A line that is not a json text, such as the last line of a log cut
    // short, is a record of its own read as text: the standard cut's tokens with its path.
    let cut = dir.write("cut.jsonl", b"{\"id\": 1, \"name\": \"alice\"}\n{\"id\": 2, \"name\": \"bob\"}\n{\"id\": 3, \"na");
    let out = trex(&["tokens", &cut, "--lens", "jsonl"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).ends_with("[62..63] punct \"\\\"\" path=/3\n[63..65] word \"na\" path=/3\n"), "{}", stdout(&out));
    let units = stdout(&trex(&["tokens", &cut, "--lens", "jsonl", "--super"]));
    assert!(units.contains("[52..65] record line=3 path=/3 type=text len=0 bytes=13\n"), "{units}");
}

#[test]
fn a_table_lists_its_fields_with_their_paths_and_super_lists_the_records() {
    let dir = Dir::new("csv");
    let file = dir.write("people.csv", b"id,name,email\n1,alice,alice@example.org\n2,\"bob \"\"b\"\" jones\",bob@example.org\n");
    let out = trex(&["tokens", &file]);
    assert!(out.status.success(), "{}", stderr(&out));
    // A header field is a name; any other field a string with its words
    // after it, each with its /row/column path, the header as row 1.
    assert_eq!(
        stdout(&out),
        "[0..2] name \"id\" path=/1/id\n\
         [3..7] name \"name\" path=/1/name\n\
         [8..13] name \"email\" path=/1/email\n\
         [14..15] string \"1\" path=/2/id\n\
         [14..15] number \"1\" path=/2/id\n\
         [16..21] string \"alice\" path=/2/name\n\
         [16..21] word \"alice\" path=/2/name\n\
         [22..39] string \"alice@example.org\" path=/2/email\n\
         [22..39] email \"alice@example.org\" path=/2/email\n\
         [40..41] string \"2\" path=/3/id\n\
         [40..41] number \"2\" path=/3/id\n\
         [42..59] string \"bob \\\"b\\\" jones\" path=/3/name\n\
         [43..46] word \"bob\" path=/3/name\n\
         [47..52] quoted \"\\\"\\\"b\\\"\\\"\" path=/3/name\n\
         [53..58] word \"jones\" path=/3/name\n\
         [60..75] string \"bob@example.org\" path=/3/email\n\
         [60..75] email \"bob@example.org\" path=/3/email\n"
    );
    let units = stdout(&trex(&["tokens", &file, "--super"]));
    for line in ["[14..39] record line=2 path=/2 type=object len=3 bytes=25\n", "[42..59] member path=/3/name name=name type=string depth=1 bytes=17\n"] {
        assert!(units.contains(line), "{line:?} in {units}");
    }
    let found = stdout(&trex(&["detect", &file]));
    assert!(
        found.starts_with(
            "[0..76] text/csv (read) separator=comma columns=3 records=3 header=true: 3 fields on 3 of 3 records, split at ',', 2 of 3 columns hold one kind of value, the first row reads as names over 2 of 3 columns and as data in 0, names outweighing data 4 to 0; lens csv\n"
        ),
        "{found}"
    );
    // With no header row the first row is data and the columns are counted.
    let bare = dir.write("bare.csv", b"1,alice,alice@example.org\n2,bob,bob@example.org\n3,carol,carol@example.org\n");
    assert!(stdout(&trex(&["tokens", &bare])).starts_with("[0..1] string \"1\" path=/1/1\n[0..1] number \"1\" path=/1/1\n[2..7] string \"alice\" path=/1/2\n"));
    let found = stdout(&trex(&["detect", &bare]));
    assert!(found.contains(" header=false: ") && found.contains("data outweighing names 5 to 0; lens csv\n"), "{found}");
    // A tab between the fields reads through the tsv cut.
    let tsv = dir.write("people.tsv", b"id\tname\n1\talice\n2\tbob\n");
    let found = stdout(&trex(&["detect", &tsv]));
    assert!(found.starts_with("[0..22] text/tsv (read) separator=tab columns=2 records=3 header=true: 2 fields on 3 of 3 records, split at a tab, "), "{found}");
    assert!(stdout(&trex(&["tokens", &tsv])).starts_with("[0..2] name \"id\" path=/1/id\n"));
}

#[test]
fn an_xml_document_lists_its_names_and_values_at_their_xpaths_and_super_lists_the_records() {
    let dir = Dir::new("xml");
    let file = dir.write("catalog.xml", b"<c><b id=\"1\">x y</b><b/><!--n--></c>");
    let out = trex(&["tokens", &file]);
    assert!(out.status.success(), "{}", stderr(&out));
    // A start tag's and an attribute's name, an end tag's name of its own
    // kind, a string head for each value and a comment head, the words
    // inside after each head, every token at its XPath.
    assert_eq!(
        stdout(&out),
        "[1..2] name \"c\" path=/c\n\
         [4..5] name \"b\" path=/c/b[1]\n\
         [6..8] name \"id\" path=/c/b[1]/@id\n\
         [9..12] string \"1\" path=/c/b[1]/@id\n\
         [10..11] number \"1\" path=/c/b[1]/@id\n\
         [13..16] string \"x y\" path=/c/b[1]/text()\n\
         [13..14] word \"x\" path=/c/b[1]/text()\n\
         [15..16] word \"y\" path=/c/b[1]/text()\n\
         [18..19] endtag \"b\" path=/c/b[1]\n\
         [21..22] name \"b\" path=/c/b[2]\n\
         [24..32] comment \"n\" path=/c/comment()\n\
         [28..29] word \"n\" path=/c/comment()\n\
         [34..35] endtag \"c\" path=/c\n"
    );
    let units = stdout(&trex(&["tokens", &file, "--super"]));
    for line in [
        "[0..36] record path=/c name=c line=1 len=2 keys=0 depth=0 bytes=36\n",
        "[3..20] record path=/c/b[1] name=b line=1 len=0 keys=1 depth=1 bytes=17\n",
        "[6..12] member path=/c/b[1]/@id name=id type=string depth=2 bytes=6\n",
    ] {
        assert!(units.contains(line), "{line:?} in {units}");
    }
    let found = stdout(&trex(&["detect", &file]));
    assert!(found.starts_with("[0..36] text/xml (read) root=c version=1.0 depth=2: a whole parse as XML 1.0: 3 elements under the root c; lens xml\n"), "{found}");
}

#[test]
fn a_yaml_stream_lists_its_keys_values_and_properties_at_their_paths_and_super_lists_the_records() {
    let dir = Dir::new("yaml");
    let file = dir.write("config.yaml", b"a: x y\nb: &n 1\nc: *n\nd: !!str 2 # c\n");
    let out = trex(&["tokens", &file]);
    assert!(out.status.success(), "{}", stderr(&out));
    // A key's name, a head for each value, an anchor by its name, an alias
    // by the anchor it names, a tag as it resolves and a comment's text
    // after its `#`, the words inside after a string's and a comment's head,
    // every token at its path.
    assert_eq!(
        stdout(&out),
        "[0..1] name \"a\" path=/0/a\n\
         [3..6] string \"x y\" path=/0/a\n\
         [3..4] word \"x\" path=/0/a\n\
         [5..6] word \"y\" path=/0/a\n\
         [7..8] name \"b\" path=/0/b\n\
         [10..12] anchor \"n\" path=/0/b\n\
         [13..14] number \"1\" path=/0/b\n\
         [15..16] name \"c\" path=/0/c\n\
         [18..20] alias \"n\" path=/0/c\n\
         [21..22] name \"d\" path=/0/d\n\
         [24..29] tag \"tag:yaml.org,2002:str\" path=/0/d\n\
         [30..31] string \"2\" path=/0/d\n\
         [30..31] number \"2\" path=/0/d\n\
         [32..35] comment \" c\" path=/0\n\
         [34..35] word \"c\" path=/0\n"
    );
    let units = stdout(&trex(&["tokens", &file, "--super"]));
    for line in [
        "[0..35] record line=1 path=/0 type=object len=4 keys=4 bytes=31 tail=4\n",
        "[0..35] object path=/0 len=4 keys=4 depth=0 bytes=31 tail=4\n",
        "[7..14] member path=/0/b name=b type=number anchor=n depth=1 bytes=7\n",
        "[15..20] member path=/0/c name=c type=alias anchor=n depth=1 bytes=5\n",
        "[21..31] member path=/0/d name=d type=string tag=tag:yaml.org,2002:str depth=1 bytes=10\n",
    ] {
        assert!(units.contains(line), "{line:?} in {units}");
    }
    let found = stdout(&trex(&["detect", &file]));
    assert!(
        found.starts_with("[0..36] text/yaml (read) root=object documents=1 depth=1: a whole parse as YAML 1.2.2: 1 document, a root a block mapping of 4 entries, every mapping's keys unique; lens yaml\n"),
        "{found}"
    );
}

#[test]
fn a_mesh_lists_its_values_and_super_lists_its_faces_and_vertices_with_their_fields() {
    let dir = Dir::new("mesh");
    let mut stl = b"made in a test".to_vec();
    stl.resize(80, b' ');
    stl.extend(1u32.to_le_bytes());
    for v in [0.0f32, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        stl.extend(v.to_le_bytes());
    }
    stl.extend(7u16.to_le_bytes());
    let file = dir.write("facet.stl", &stl);
    // A binary STL's header is one token of no value, its count, its
    // numbers and its attribute values as the numbers they write.
    let out = trex(&["tokens", &file]);
    assert!(out.status.success(), "{}", stderr(&out));
    let listed = stdout(&out);
    assert!(listed.starts_with("[0..80] other \"made in a test"), "{listed}");
    assert!(listed.contains("\n[80..84] value 1\n[84..88] value 0\n"), "{listed}");
    assert!(listed.ends_with("\n[132..134] value 7\n"), "{listed}");
    let units = stdout(&trex(&["tokens", &file, "--super"]));
    for line in ["[84..134] face index=0 corners=3 nx=0 ny=0 nz=1 attribute=7\n", "[96..108] vertex index=0 x=0 y=0 z=0\n", "[108..120] vertex index=1 x=1 y=0 z=0\n"] {
        assert!(units.contains(line), "{line:?} in {units}");
    }
    let found = stdout(&trex(&["detect", &file]));
    assert!(found.starts_with("[0..134] model/stl (read) encoding=binary facets=1 solids=1: an 80-byte header, a facet count of 1 and 50 bytes a facet to the end, every corner finite; lens stl\n"), "{found}");
    // Its corners welded by value are a member a path names, read by the
    // mesh cut through the fields that lay it out.
    let weld = stdout(&trex(&["tokens", &format!("{file}/mesh"), "--super"]));
    assert!(weld.contains("[24..36] vertex index=2 x=0 y=1 z=0\n") && weld.contains("[36..48] face index=0 corners=3\n"), "{weld}");
    // A PLY's records are its units, each read by its properties' names.
    let ply = dir.write("tri.ply", b"ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0 255\n1 0 0 0\n0 1 0 9\n3 0 1 2\n");
    let units = stdout(&trex(&["tokens", &ply, "--super"]));
    assert!(units.contains("vertex index=2 x=0 y=1 z=0 red=9\n") && units.contains("face index=0 corners=3\n"), "{units}");
    let found = stdout(&trex(&["detect", &ply]));
    assert!(found.contains("model/ply (confirmed) encoding=ascii vertices=3 faces=1 elements=2"), "{found}");
}

/// Through the dicom lens each token of a DICOM file is at the path of its
/// element: the element's keyword where the data dictionary has one, else its
/// tag's eight hex digits, as PS3.18 writes a private tag; and each element is
/// a member named by the same step and typed by its VR.
#[test]
fn a_dicom_files_tokens_are_at_their_elements_paths() {
    let ct = corpus_file("pydicom-20aa4b7", "src/pydicom/data/test_files/CT_small.dcm");
    let out = trex(&["tokens", "--lens", "dicom", &ct]);
    assert!(out.status.success(), "{}", stderr(&out));
    let listed = stdout(&out);
    assert!(listed.contains(" \"CompressedSamples\" path=/PatientName\n"), "{listed}");
    assert!(listed.contains(" \"CT01\" path=/00091002\n"), "{listed}");
    assert!(!listed.contains("path=/00100010"), "{listed}");
    let units = stdout(&trex(&["tokens", "--lens", "dicom", &ct, "--super"]));
    assert!(units.contains(" member path=/PatientName name=PatientName type=PN depth=0 bytes="), "{units}");
    assert!(units.contains(" member path=/00091002 name=00091002 type=SH depth=0 bytes="), "{units}");
}

/// The fixture GLB detects whole with its document's counts and walks to its
/// parts, each primitive a mesh member of the oracle's vertices and faces,
/// whose units a listing of the walk gives. Its seven buffer views are not
/// members: three are its images, and its primitives read the other four.
#[test]
fn a_glb_detects_with_its_counts_and_walks_to_its_parts() {
    let glb = corpus_file("file-type-7702ad1", "fixture/fixture.glb");
    let whole = stdout(&trex(&["detect", "--no-open", &glb]));
    assert!(whole.starts_with("[0..4354476] model/glb (confirmed) meshes=3 primitives=3 accessors=15 nodes=27 images=3 version=2.0 generator=Sketchfab-3.24.2 "), "{whole}");
    assert!(whole.lines().next().is_some_and(|l| l.ends_with("; lens gltf")), "{whole}");
    let walked = stdout(&trex(&["detect", &glb]));
    assert!(walked.lines().next().is_some_and(|l| l.contains("fixture.glb: [0..4354476] model/glb (confirmed) ")), "{walked}");
    for part in ["fixture.glb/json", "fixture.glb/images/0", "fixture.glb/images/2", "fixture.glb/meshes/2/0"] {
        assert!(walked.contains(part), "{part} in {walked}");
    }
    assert!(!walked.contains("fixture.glb/views/"), "{walked}");
    let member = stdout(&trex(&["detect", &format!("{glb}/meshes/1/0")]));
    assert!(member.starts_with("[0.."), "{member}");
    assert!(member.contains("model/mesh (structure) vertices=6593 faces=13056: 6593 vertices and 13056 triangles"), "{member}");
    let units = stdout(&trex(&["tokens", &glb, "--super"]));
    assert_eq!(units.lines().filter(|l| l.contains("] vertex index=")).count(), 263 + 6593 + 1854, "every primitive's vertices");
    assert_eq!(units.lines().filter(|l| l.contains("] face index=")).count(), 350 + 13056 + 2080, "every primitive's triangles");
}

#[test]
fn an_xml_entity_whose_text_is_outside_the_file_reads_as_written_and_is_named_in_a_warning() {
    let dir = Dir::new("xml-entity");
    let file = dir.write("page.xml", b"<!DOCTYPE p SYSTEM 'p.dtd'><p>&nbsp;</p>");
    let out = trex(&["tokens", &file]);
    assert!(out.status.success(), "{}", stderr(&out));
    let listed = stdout(&out);
    for line in ["[28..29] name \"p\" path=/p\n", "[30..36] reference \"nbsp\" path=/p/reference()\n", "[38..39] endtag \"p\" path=/p\n"] {
        assert!(listed.contains(line), "{line:?} in {listed}");
    }
    assert_eq!(stderr(&out), format!("trex tokens: warning: {file}: the entity &nbsp; is declared nowhere TREX reads, so its references are kept as written\n"));
}

#[test]
fn an_internal_entity_reads_as_a_reference_named_with_its_length_in_a_warning() {
    let dir = Dir::new("xml-internal-entity");
    let file = dir.write("catalog.xml", b"<!DOCTYPE c [<!ENTITY e 'two words'>]><c><b id='&e;'>x</b><b/><!--note--></c>");
    let out = trex(&["tokens", &file]);
    assert!(out.status.success(), "{}", stderr(&out));
    // The attribute's value keeps the reference as written, and the
    // reference is a token of its own inside it, worth the entity's name.
    let listed = stdout(&out);
    for line in ["[47..52] string \"&e;\" path=/c/b[1]/@id\n", "[48..51] reference \"e\" path=/c/b[1]/@id\n"] {
        assert!(listed.contains(line), "{line:?} in {listed}");
    }
    assert_eq!(stderr(&out), format!("trex tokens: warning: {file}: the entity &e; is kept as written; replaced, it would take 9 bytes\n"));
    let units = stdout(&trex(&["tokens", &file, "--super"]));
    let line = "[48..51] reference path=/c/b[1]/@id name=e depth=2 bytes=3 replaced=9\n";
    assert!(units.contains(line), "{line:?} in {units}");
}

#[test]
fn detect_names_what_an_input_is_and_the_regions_inside_it() {
    let out = trex(&["detect", "--text", "TTEuNSAtLjU="]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "[0..12] encoded/base64 (read) decoded_bytes=8: 12 characters of the base64 alphabet, a whole decode to 8 bytes, its decoded bytes read as text; lens base64"
    );
    assert!(lines[1].starts_with("    [0..8] text/text (structure) encoding=utf-8 "), "{text}");
    let out = trex(&["detect", "--text", r#"GET /a 200 {"user": "bob", "ms": 12}"#]);
    assert!(stdout(&out).contains("[11..36] text/json (read) root=object depth=1: a whole parse of an object; lens json\n"), "{}", stdout(&out));
    // A directory's files are read as their bytes, each named before its lines.
    let dir = Dir::new("detect");
    let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("{\"a\": 1}".encode_utf16().flat_map(u16::to_le_bytes)).collect();
    dir.write("a.json", &utf16);
    let plain = dir.write("b.txt", b"plain words\n");
    let out = trex(&["detect", &dir.path("")]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains("a.json: [0..18] text/utf-16le (signature) encoding=utf-16le byte_order_mark=true: byte order mark at 0; lens text\n"),
        "{text}"
    );
    assert!(text.contains("a.json:     [0..8] text/json (read) root=object depth=1: a whole parse of an object; lens json\n"), "{text}");
    assert!(text.contains("b.txt: [0..12] text/text (structure) encoding=utf-8 "), "{text}");
    // --json writes each input as one object carrying its path.
    let out = trex(&["detect", "--json", &plain]);
    let json = stdout(&out);
    assert!(json.starts_with("{\"path\":\"") && json.contains("\"name\":\"text\""), "{json}");
    assert!(!trex(&["detect", "--text", "x", &plain]).status.success());
    // A format the registry names: a Word document by the container
    // signature over its members, read whole, before the ZIP archive it is
    // packed as; a WebM file by its byte signature, with the registry's
    // identifier, name and MIME type as fields.
    let word = trex(&["detect", "--no-open", &corpus_file("file-type-7702ad1", "fixture/fixture.docx")]);
    let text = stdout(&word);
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[0].contains("] document/docx (confirmed) puid=fmt/412 name=\"Microsoft Word for Windows\" version=\"2007 onwards\" mime=application/vnd.openxmlformats-officedocument.wordprocessingml.document: PRONOM container signature "),
        "{text}"
    );
    assert!(lines[1].contains("] archive/zip (confirmed) entries="), "{text}");
    let mpeg = trex(&["detect", &corpus_file("file-type-7702ad1", "fixture/fixture.ps.mpg")]);
    assert!(stdout(&mpeg).starts_with("[0..86016] video/mpeg (signature) puid=x-fmt/385 name=\"MPEG-1 Program Stream\" mime=video/mpeg: PRONOM signature "), "{}", stdout(&mpeg));
    // A Compound File: the registry's OLE2 container signature over its
    // streams names the Excel workbook before the Compound File it is packed
    // as, whose header gives the fields; opened, each stream is a member
    // named by its storage path.
    let book = trex(&["detect", "--no-open", &corpus_file("file-type-7702ad1", "fixture/fixture.xls.cfb")]);
    let text = stdout(&book);
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[0].contains("] document/xls (confirmed) puid=fmt/61 name=\"Microsoft Excel 97-2003 Workbook (xls)\" version=\"8 & 8X\" mime=application/vnd.ms-excel: PRONOM container signature 2010, Microsoft Excel 97 OLE2, the member Workbook, PRONOM signature c2010.0.2010 at 0, anchored at the start in Workbook"),
        "{text}"
    );
    assert!(
        lines[1].contains("] archive/cfb (confirmed) version=3 sector_size=512 streams=5 storages=0 root_clsid=00020810-0000-0000-c000-000000000046: signature at 0, version and sector shift at 26"),
        "{text}"
    );
    let streams = trex(&["detect", &corpus_file("file-type-7702ad1", "fixture/fixture.xls.cfb")]);
    let text = stdout(&streams);
    assert!(text.contains("fixture.xls.cfb/Workbook: [0..4189] data/data (structure)"), "{text}");
    assert!(text.contains("fixture.xls.cfb/CompObj: [0..73] "), "{text}");
    // A PNG is read through its lens, the pixels decoded; an animated one is
    // its frames, each a PNG, and whole it is its default image with the
    // frames counted.
    let picture = trex(&["detect", "--no-open", &corpus_file("file-type-7702ad1", "fixture/fixture.png")]);
    let text = stdout(&picture);
    assert!(
        text.starts_with("[0..54318] image/png (confirmed) width=200 height=133 channels=3 bits_per_channel=8 color=rgb interlaced=false decoded_bytes=79800 puid=fmt/11 mime=image/png: signature at 0, IHDR chunk at 8, "),
        "{text}"
    );
    assert!(text.lines().next().is_some_and(|l| l.ends_with("; lens png")), "{text}");
    let animation = trex(&["detect", "--no-open", &corpus_file("file-type-7702ad1", "fixture/fixture.apng")]);
    assert!(stdout(&animation).contains(" interlaced=false frames=20 decoded_bytes=40000 puid=fmt/935 mime=image/apng: "), "{}", stdout(&animation));
    let frames = trex(&["detect", &corpus_file("file-type-7702ad1", "fixture/fixture.apng")]);
    let text = stdout(&frames);
    assert!(text.contains("fixture.apng/1: [0..4682] image/png (confirmed) width=100 height=100 channels=4 bits_per_channel=8 color=rgba interlaced=false decoded_bytes=40000 "), "{text}");
    assert!(text.contains("fixture.apng/20: [0.."), "{text}");
    // A GIF is read through its lens, the LZW codes decoded into the stored
    // indexes, a byte a pixel, with the color table after them, four bytes
    // an entry; one of several images is its frames, each a GIF, and whole
    // it is its first frame with the frames and the loops counted.
    let picture = trex(&["detect", "--no-open", &corpus_file("file-type-7702ad1", "fixture/fixture.gif")]);
    let text = stdout(&picture);
    assert!(
        text.starts_with("[0..21057] image/gif (confirmed) width=200 height=133 channels=1 color=palette colors=128 version=89a interlaced=false decoded_bytes=27112 puid=fmt/4 mime=image/gif: signature at 0, version at 3, "),
        "{text}"
    );
    assert!(text.lines().next().is_some_and(|l| l.ends_with("; lens gif")), "{text}");
    let animation = trex(&["detect", "--no-open", &corpus_file("giflib-5.2.2", "pic/welcome2.gif")]);
    assert!(stdout(&animation).starts_with("[0..36832] image/gif (confirmed) width=290 height=48 channels=1 color=palette colors=256 version=89a interlaced=false frames=6 loops=1000 decoded_bytes=14944 puid=fmt/4 mime=image/gif: "), "{}", stdout(&animation));
    let frames = trex(&["detect", &corpus_file("giflib-5.2.2", "pic/welcome2.gif")]);
    let text = stdout(&frames);
    assert!(text.contains("welcome2.gif/1: [0..") && text.contains("] image/gif (confirmed) width=290 height=48 channels=1 color=palette colors=256 version=89a interlaced=false decoded_bytes=14944 puid=fmt/4 mime=image/gif: "), "{text}");
    assert!(text.contains("welcome2.gif/6: [0.."), "{text}");
    // A JPEG is read through its lens whatever its coding process: the
    // fixture's baseline scan, a JPEG-LS file, and libjpeg-turbo's
    // twelve-bit file, whose samples come out at sixteen bits.
    let picture = trex(&["detect", &corpus_file("file-type-7702ad1", "fixture/fixture.jpg")]);
    let text = stdout(&picture);
    assert!(
        text.starts_with("[0..59411] image/jpeg (confirmed) width=200 height=133 channels=3 bits_per_channel=8 color=ycbcr process=baseline progressive=false exif=true decoded_bytes=79800 puid=fmt/645 mime=image/jpeg: signature at 0, start of scan at 23351, "),
        "{text}"
    );
    assert!(text.lines().next().is_some_and(|l| l.ends_with("; lens jpeg")), "{text}");
    assert!(text.contains("\n    [0..79800] image/pixels (measured) row_length=600 channels=3 width=200 bits_per_channel=8 rows=133 "), "{text}");
    let lossless = trex(&["detect", &corpus_file("file-type-7702ad1", "fixture/fixture-hp1.jls")]);
    assert!(stdout(&lossless).starts_with("[0..55173] image/jpeg (confirmed) width=225 height=225 channels=3 bits_per_channel=8 color=rgb process=jpeg_ls progressive=false exif=false decoded_bytes=151875 puid=fmt/41 mime=image/jpeg: "), "{}", stdout(&lossless));
    // A TIFF is read through its lens, its one strip's samples as they are;
    // a raw photo of four directories has each as a member, a TIFF of its
    // own, read where its directory holds a JPEG stream of any kind.
    let tiff = trex(&["detect", &corpus_file("file-type-7702ad1", "fixture/fixture-little-endian.tif")]);
    let text = stdout(&tiff);
    assert!(
        text.starts_with("[0..103676] image/tiff (confirmed) byte_order=little width=200 height=133 channels=3 bits_per_channel=8 compression=none color=rgb decoded_bytes=79800 puid=fmt/353 mime=image/tiff: signature at 0, first directory at 4, "),
        "{text}"
    );
    assert!(text.lines().next().is_some_and(|l| l.ends_with("; lens tiff")), "{text}");
    assert!(text.contains("\n    [0..79800] image/pixels (measured) row_length=600 channels=3 width=200 bits_per_channel=8 rows=133 "), "{text}");
    let raw = trex(&["detect", "--no-open", &corpus_file("file-type-7702ad1", "fixture/fixture.cr2")]);
    assert!(
        stdout(&raw).starts_with("[0..8280101] image/tiff (confirmed) byte_order=little width=1936 height=1288 bits_per_channel=8 compression=jpeg directories=4 decoded_bytes=7480704 puid=fmt/592: "),
        "{}",
        stdout(&raw)
    );
    let directories = trex(&["detect", &corpus_file("file-type-7702ad1", "fixture/fixture.cr2")]);
    let text = stdout(&directories);
    assert!(text.contains("fixture.cr2/2: [0..2958] image/tiff (confirmed) byte_order=little decoded_bytes=57600 puid=fmt/353 mime=image/tiff: "), "{text}");
    assert!(text.contains("fixture.cr2/3: [0..295064] image/tiff (confirmed) byte_order=little width=384 height=256 channels=3 bits_per_channel=8 compression=jpeg color=rgb puid=fmt/353 mime=image/tiff: signature at 0, first directory at 4, the tiff lens cannot read it: strip 1: no DC Huffman table 0 for component 0"), "{text}");
    assert!(text.contains("fixture.cr2/4: [0..7701496] image/tiff (confirmed) byte_order=little compression=jpeg decoded_bytes=20703312 puid=fmt/353 mime=image/tiff: "), "{text}");
    let twelve = trex(&["detect", &corpus_file("libjpeg-turbo-3.1.1", "testimages/testorig12.jpg")]);
    assert!(stdout(&twelve).starts_with("[0..12394] image/jpeg (confirmed) width=227 height=149 channels=3 bits_per_channel=12 color=ycbcr process=extended progressive=false exif=false decoded_bytes=202938 puid=fmt/43 mime=image/jpeg: "), "{}", stdout(&twelve));
}

/// A compressed stream reads through its lens with its decoded bytes detected
/// inside it; a 7z archive and a compressed tar walk to their members, and a
/// 7z member under a coder that is not read is reported by the coder's name.
#[test]
fn compressed_streams_read_through_their_lenses_and_archives_walk_to_their_members() {
    let fixture = |name: &str| corpus_file("file-type-7702ad1", &format!("fixture/{name}"));
    let xz = stdout(&trex(&["detect", "--no-open", &fixture("fixture.tar.xz")]));
    assert!(xz.starts_with("[0..2208] compressed/xz (confirmed) check=crc64 decoded_bytes=10240 puid=fmt/1098: signature at 0, stream flags at 6, "), "{xz}");
    assert!(xz.lines().next().is_some_and(|l| l.ends_with("; lens xz")), "{xz}");
    assert!(xz.contains("\n    [0..10240] archive/tar (confirmed) format=gnu entries=1 first_entry=test.jpg "), "{xz}");
    let bz2 = stdout(&trex(&["detect", &fixture("fixture.bz2")]));
    assert!(bz2.starts_with("[0..2506] compressed/bzip2 (confirmed) method=bzip2 block_size=900000 decoded_bytes=2248 puid=x-fmt/268 mime=application/x-bzip2: "), "{bz2}");
    assert!(bz2.contains("\n    [0..2248] image/jpeg (confirmed) width=65 height=65 channels=3 "), "{bz2}");
    let zst = stdout(&trex(&["detect", "--no-open", &fixture("fixture.tar.zst")]));
    assert!(zst.starts_with("[0..311] compressed/zstd (confirmed) method=zstd checksum=true dictionary=false decoded_bytes=3584: signature at 0, frame header at 4; lens zstd\n    [0..3584] archive/tar (confirmed) format=posix entries=3 "), "{zst}");
    let lz = stdout(&trex(&["detect", "--no-open", &fixture("fixture.tar.lz")]));
    assert!(lz.starts_with("[0..2191] compressed/lzip (confirmed) method=lzma version=1 dictionary=10240 decoded_bytes=10240: signature at 0, dictionary size at 5; lens lzip\n"), "{lz}");
    let z = stdout(&trex(&["detect", "--no-open", &fixture("fixture.tar.Z")]));
    assert!(z.starts_with("[0..242] compressed/compress (confirmed) method=lzw max_bits=16 block_mode=true decoded_bytes=304 puid=fmt/1671: signature at 0, code width at 2, "), "{z}");
    assert!(z.lines().next().is_some_and(|l| l.ends_with("; lens lzw")) && z.contains("\n    [0..304] text/text (structure) encoding=utf-8 lines=75 "), "{z}");
    // A brotli stream has no signature: a whole decode names it.
    let br = stdout(&trex(&["detect", &corpus_file("brotli-v1.0.9", "quickfox.compressed")]));
    assert!(br.starts_with("[0..47] compressed/brotli (read) method=brotli window_bits=22 meta_blocks=2 decoded_bytes=43: a whole decode of every byte to 43 bytes; lens brotli\n    [0..43] text/text (structure) "), "{br}");
    // The 7z archive whole, and walked to its one member.
    let whole = stdout(&trex(&["detect", "--no-open", &fixture("fixture.7z")]));
    assert!(whole.starts_with("[0..2166] archive/7z (confirmed) version=0.3 entries=1 method=LZMA,BCJ encrypted=false puid=fmt/484: signature at 0, signature header at 6, "), "{whole}");
    let walked = stdout(&trex(&["detect", &fixture("fixture.7z")]));
    assert!(walked.lines().next().is_some_and(|l| l.contains("fixture.7z: [0..2166] archive/7z (confirmed) ")), "{walked}");
    assert!(walked.contains("fixture.7z/test.jpg: [0..2248] image/jpeg (confirmed) width=65 height=65 channels=3 bits_per_channel=8 color=ycbcr process=baseline "), "{walked}");
    // The compressed tar walked is itself, then its member.
    let tarred = stdout(&trex(&["detect", &fixture("fixture.tar.xz")]));
    assert!(tarred.lines().next().is_some_and(|l| l.contains("fixture.tar.xz: [0..2208] compressed/xz (confirmed) ")), "{tarred}");
    assert!(tarred.contains("fixture.tar.xz/test.jpg: [0..2248] image/jpeg (confirmed) width=65 height=65 "), "{tarred}");
    let refused = trex(&["detect", &corpus_file("oracle/7z-written", "ppmd.7z")]);
    assert!(stderr(&refused).contains("ppmd.7z/jpeg.bin: the PPMd coder, which is not read"), "{}", stderr(&refused));
}

/// A container the walk opens detects as itself and then as each member: a
/// tar's own lines come first, named by its path, before its member's; a ZIP
/// of no entries, with no member to list, detects as itself alone; and
/// --no-open gives the container's lines alone.
#[test]
fn a_container_detects_as_itself_and_then_as_each_member() {
    let tar = corpus_file("file-type-7702ad1", "fixture/fixture.tar");
    let walked = stdout(&trex(&["detect", &tar]));
    let lines: Vec<&str> = walked.lines().collect();
    assert!(lines[0].contains("fixture.tar: [0..10240] archive/tar (confirmed) format=gnu entries=1 first_entry=test.jpg "), "{walked}");
    let member = lines.iter().position(|l| l.contains("fixture.tar/test.jpg: ")).expect("the member's lines");
    assert!(lines[member].contains("fixture.tar/test.jpg: [0..2248] image/jpeg (confirmed) width=65 height=65 "), "{walked}");
    assert!(lines[..member].iter().all(|l| l.contains("fixture.tar: ")), "{walked}");
    let whole = stdout(&trex(&["detect", "--no-open", &tar]));
    assert!(whole.starts_with("[0..10240] archive/tar (confirmed) "), "{whole}");
    let empty = trex(&["detect", &corpus_file("small-267b39f", "zip.zip")]);
    assert!(empty.status.success(), "{}", stderr(&empty));
    assert!(stdout(&empty).starts_with("[0..22] archive/zip (confirmed) entries=0 "), "{}", stdout(&empty));
}

/// An AIFF and a FLAC read through their lenses to samples the samples cut
/// lists, a FLAC's samples at their stored depth in the container that holds
/// it, each sample mapped to the bytes that made it; a FLAC whose frames
/// disagree with its stream info is detected with the lens's refusal in its
/// evidence.
#[test]
fn audio_files_read_through_their_lenses_to_samples() {
    let fixture = |name: &str| corpus_file("file-type-7702ad1", &format!("fixture/{name}"));
    let aiff = stdout(&trex(&["detect", &fixture("fixture.aif")]));
    assert!(
        aiff.starts_with("[0..47148] audio/aiff (confirmed) encoding=alaw sample_rate=8000 channels=2 bits_per_sample=16 samples=23493 duration=2.937 decoded_bytes=46986 puid=x-fmt/136 mime=audio/x-aiff: signature at 0, form type at 8, "),
        "{aiff}"
    );
    assert!(aiff.lines().next().is_some_and(|l| l.ends_with("; lens aiff")), "{aiff}");
    let flac = stdout(&trex(&["detect", &fixture("fixture.flac")]));
    assert!(
        flac.starts_with("[0..77516] audio/flac (confirmed) encoding=flac sample_rate=44100 channels=2 bits_per_sample=16 samples=54024 duration=1.225 decoded_bytes=216096 puid=fmt/279 mime=audio/flac: signature at 0, stream info block at 4, "),
        "{flac}"
    );
    assert!(flac.contains("; lens flac\n    [0..216096] audio/pcm (measured) encoding=pcm bits_per_sample=16 channels=2 byte_order=little signed=true samples=54024: "), "{flac}");
    // Twelve bits a sample come out as stored, each in sixteen: the stream
    // info gives the depth and the channels, and the measured detector,
    // which reads the bytes alone, names the container.
    let twelve = stdout(&trex(&["detect", &corpus_file("flac-aa7b0c6", "subset/22 - 12 bit per sample.flac")]));
    assert!(twelve.starts_with("[0..277942] audio/flac (confirmed) encoding=flac sample_rate=44100 channels=2 bits_per_sample=12 samples=218666 duration=4.958 decoded_bytes=874664 "), "{twelve}");
    assert!(twelve.contains("\n    [0..874664] audio/pcm (measured) encoding=pcm bits_per_sample=16 "), "{twelve}");
    let faulty = stdout(&trex(&["detect", &corpus_file("flac-aa7b0c6", "faulty/03 - wrong bit depth.flac")]));
    assert!(faulty.contains("the flac lens cannot read it: frame 1 at byte 108 has 16 bits a sample where the stream info gives 24, "), "{faulty}");
    // The samples cut over each, a position a sample with its channel, its
    // frame, its first bit and its width: an AIFF sample from its own two
    // bytes, a FLAC sample from the frame that made it.
    let aiff_samples = stdout(&trex(&["tokens", "--binary", &corpus_file("oracle/aiff-written", "tone-pcm_16-2ch.aiff")]));
    assert!(
        aiff_samples.starts_with(
            "[0..1] sample 0 x=0 y=0 bit=0 width=16 (input 54..56)\n[1..2] sample 0 x=1 y=0 bit=16 width=16 (input 56..58)\n[2..3] sample 1026 x=0 y=1 bit=32 width=16 (input 58..60)\n"
        ),
        "{aiff_samples}"
    );
    let flac_samples = stdout(&trex(&["tokens", "--binary", &fixture("fixture.flac")]));
    assert!(flac_samples.starts_with("[0..1] sample 0 x=0 y=0 bit=0 width=16 (input 8288..9619)\n[1..2] sample 0 x=1 y=0 bit=16 width=16 (input 8288..9619)\n"), "{flac_samples}");
    assert_eq!(flac_samples.lines().count(), 108_048, "one position a sample");
}

/// The audio and video containers detect through TREX's own readers with the
/// fields their headers give, the registry's PUID riding on the type.
#[test]
fn audio_and_video_containers_detect_with_their_fields() {
    let fixture = |name: &str| corpus_file("file-type-7702ad1", &format!("fixture/{name}"));
    let mp3 = stdout(&trex(&["detect", "--no-open", &fixture("fixture.mp3")]));
    assert!(
        mp3.starts_with("[0..8320] audio/mp3 (confirmed) encoding=mp3 version=1 layer=3 bitrate=128 sample_rate=44100 channels=2 mode=joint_stereo duration=0.81 id3=2.3 puid=fmt/134 mime=audio/mpeg: signature at 0, frame header at 371, "),
        "{mp3}"
    );
    let offset = stdout(&trex(&["detect", "--no-open", &fixture("fixture-bad-offset-10.mp3")]));
    assert!(offset.starts_with("[0..457] audio/mp3 (confirmed) encoding=mp3 version=2.5 layer=3 bitrate=32 sample_rate=8000 channels=2 mode=joint_stereo duration=0.144 id3=2.3: signature at 0, frame header at 25\n"), "{offset}");
    let tagged = stdout(&trex(&["detect", "--no-open", &fixture("fixture-id3v2.flac")]));
    assert!(tagged.starts_with("[0..183436] audio/flac (confirmed) encoding=flac sample_rate=44100 channels=2 bits_per_sample=16 samples=44100 duration=1 decoded_bytes=176400: signature at 0, fLaC marker after the tag at 109462; lens flac\n"), "{tagged}");
    let mkv = stdout(&trex(&["detect", "--no-open", &fixture("fixture.mkv")]));
    assert!(
        mkv.starts_with("[0..38047] video/mkv (confirmed) version=4 streams=2 duration=0.092 encoding=h264 width=640 height=356 frame_rate=23.81 audio_encoding=aac sample_rate=44100 channels=2 puid=fmt/569: signature at 0, doc type at 28, "),
        "{mkv}"
    );
    let webm = stdout(&trex(&["detect", "--no-open", &fixture("fixture.webm")]));
    assert!(webm.starts_with("[0..66398] video/webm (confirmed) version=2 streams=2 duration=0.072 encoding=vp8 width=640 height=356 frame_rate=23.81 audio_encoding=vorbis sample_rate=44100 channels=2 puid=fmt/573 mime=video/webm: "), "{webm}");
    let avi = stdout(&trex(&["detect", "--no-open", &fixture("fixture.avi")]));
    assert!(
        avi.starts_with("[0..52448] video/avi (confirmed) streams=2 frames=1 duration=0.042 encoding=msmpeg4v2 width=640 height=356 frame_rate=23.81 audio_encoding=adpcm_ms sample_rate=44100 channels=2 puid=fmt/5 mime=video/x-msvideo: signature at 0, form type at 8, "),
        "{avi}"
    );
    let flv = stdout(&trex(&["detect", "--no-open", &fixture("fixture.flv")]));
    assert!(flv.starts_with("[0..6297] video/flv (confirmed) version=1 duration=0.717 encoding=flv1 width=268 height=156 frame_rate=60 puid=x-fmt/382 mime=video/x-flv: signature at 0, version and header size at 3, "), "{flv}");
    let ts = stdout(&trex(&["detect", "--no-open", &fixture("fixture-raw.mts")]));
    assert!(ts.starts_with("[0..1952568] video/mpegts (confirmed) packet_size=188 packets=10386 programs=1 streams=2 encoding=h264 audio_encoding=ac3 puid=fmt/585: signature at 0, sync bytes at 188, "), "{ts}");
    let bdav = stdout(&trex(&["detect", "--no-open", &fixture("fixture-bdav.mts")]));
    assert!(bdav.starts_with("[0..25927680] video/mpegts (confirmed) packet_size=192 packets=135040 programs=1 streams=3 encoding=h264 audio_encoding=ac3 puid=fmt/1055: signature at 4, sync bytes at 196, "), "{bdav}");
}

/// A media container walks to its streams, each a member named by its kind
/// and typed by the container's header, an H.264 stream as Annex B and an
/// AAC stream as ADTS, with the signatures found in its bytes after the
/// header's type; an MP4 carries the movie's fields, and a QuickTime movie
/// with no file type box is read by the box walk.
#[test]
fn media_containers_walk_to_their_streams() {
    let fixture = |name: &str| corpus_file("file-type-7702ad1", &format!("fixture/{name}"));
    let mkv = stdout(&trex(&["detect", &fixture("fixture.mkv")]));
    assert!(mkv.contains("fixture.mkv/video: [0..36340] video/h264 (structure) encoding=h264 kind=video track=1 width=640 height=356 frame_rate=23.81 language=und: the container's header names the stream h264\n"), "{mkv}");
    assert!(mkv.contains("fixture.mkv/audio: [0..585] audio/aac (structure) encoding=aac kind=audio track=2 sample_rate=44100 channels=2 bits_per_sample=16 language=und: the container's header names the stream aac\n"), "{mkv}");
    assert!(mkv.contains("fixture.mkv/audio: [0..585] audio/aac (signature) puid=fmt/1812 "), "{mkv}");
    let avi = stdout(&trex(&["detect", &fixture("fixture.avi")]));
    assert!(avi.contains("fixture.avi/video: [0..38292] video/msmpeg4v2 (structure) encoding=msmpeg4v2 kind=video stream=0 width=640 height=356 frame_rate=23.81: the container's header names the stream msmpeg4v2\n"), "{avi}");
    assert!(avi.contains("fixture.avi/audio: [0..4096] audio/adpcm_ms (structure) encoding=adpcm_ms kind=audio stream=1 sample_rate=44100 channels=2 bits_per_sample=4: "), "{avi}");
    let flv = stdout(&trex(&["detect", &fixture("fixture.flv")]));
    assert!(flv.contains("fixture.flv/video: [0..5620] video/flv1 (structure) encoding=flv1 kind=video duration=0.717 width=268 height=156 frame_rate=60: the container's header names the stream flv1\n"), "{flv}");
    assert!(flv.contains("fixture.flv/script: [0..249] data/data (structure) "), "{flv}");
    // The header's type leads, and the stream's own signature follows it.
    let ts = stdout(&trex(&["detect", &fixture("fixture-raw.mts")]));
    assert!(ts.contains("fixture-raw.mts/video: [0..1873946] video/h264 (structure) encoding=h264 kind=video pid=256 stream_type=27: the container's header names the stream h264\n"), "{ts}");
    assert!(ts.contains("fixture-raw.mts/audio: [0..24576] audio/ac3 (structure) encoding=ac3 kind=audio pid=257 stream_type=129: the container's header names the stream ac3\n"), "{ts}");
    assert!(ts.contains("fixture-raw.mts/audio: [0..24576] audio/ac3 (confirmed) encoding=ac3 sample_rate=48000 bitrate=192 channels=2 frame_size_code=20 bitstream_id=4 puid=fmt/735 "), "{ts}");
    let m4v = stdout(&trex(&["detect", &fixture("fixture.m4v")]));
    assert!(m4v.contains("fixture.m4v/video: [0..56571] video/h264 (structure) encoding=h264 kind=video track=1 width=640 height=356 frame_rate=23.81 duration=0.042 samples=1: the container's header names the stream h264\n"), "{m4v}");
    assert!(m4v.contains("fixture.m4v/audio: [0..498] audio/aac (structure) encoding=aac kind=audio track=2 sample_rate=44100 channels=2 bits_per_sample=16 duration=0.07 samples=3: the container's header names the stream aac\n"), "{m4v}");
    // A file of one stream detects as itself, then as that stream, a member
    // named by its kind.
    let ogg = stdout(&trex(&["detect", &fixture("fixture.ogg")]));
    assert!(ogg.lines().next().is_some_and(|l| l.contains("fixture.ogg: [0..10836] audio/ogg (confirmed) streams=1 encoding=vorbis ")), "{ogg}");
    assert!(ogg.contains("fixture.ogg/audio: [0..10643] audio/vorbis (structure) encoding=vorbis kind=audio serial=597637847 pages=4 packets=71 sample_rate=44100 channels=2: the container's header names the stream vorbis\n"), "{ogg}");
    // A Motion JPEG track is its frames one after another, so the first is
    // detected as a JPEG inside the stream.
    let mjpeg = stdout(&trex(&["detect", &fixture("fixture-mjpeg.mov")]));
    assert!(mjpeg.contains("fixture-mjpeg.mov/video: [0..719136] video/mjpeg (structure) encoding=mjpeg kind=video track=1 width=640 height=480 frame_rate=10 duration=1.5 samples=15: the container's header names the stream mjpeg\n"), "{mjpeg}");
    assert!(mjpeg.contains("fixture-mjpeg.mov/video: [0..719136] image/jpeg (confirmed) width=640 height=480 "), "{mjpeg}");
    // Whole, an MP4 carries the movie's fields beside its brands, and a
    // QuickTime movie with no file type box is read by its box walk.
    let whole = stdout(&trex(&["detect", "--no-open", &fixture("fixture.m4v")]));
    assert!(whole.starts_with("[0..58345] video/mp4 (confirmed) brand=M4V minor_version=512 compatible_brands=isom,iso2,avc1 streams=2 duration=0.07 encoding=h264 width=640 height=356 frame_rate=23.81 audio_encoding=aac sample_rate=44100 channels=2 puid=fmt/199 mime=\"application/mp4, video/mp4\": signature at 4, major brand at 8, "), "{whole}");
    let quicktime = stdout(&trex(&["detect", "--no-open", &fixture("fixture-mjpeg.mov")]));
    assert!(quicktime.starts_with("[0..732734] video/mp4 (confirmed) streams=2 duration=1.5 encoding=mjpeg width=640 height=480 frame_rate=10 audio_encoding=pcm_u8 sample_rate=8000 channels=1 puid=x-fmt/384 mime=video/quicktime: signature at 4, movie box at 731648, "), "{quicktime}");
    // A movie box with no tracks is not a container: the file is read whole,
    // and the walk says why.
    let empty = trex(&["detect", &fixture("fixture-moov.mov")]);
    assert!(stdout(&empty).starts_with("[0..1024] video/mp4 (confirmed) streams=0 duration=120.025 puid=x-fmt/384 mime=video/quicktime: signature at 4, movie box at 0, "), "{}", stdout(&empty));
    assert!(stderr(&empty).contains("fixture-moov.mov: a movie box with no tracks"), "{}", stderr(&empty));
    let ogm = stdout(&trex(&["detect", "--no-open", &fixture("fixture.ogm")]));
    assert!(ogm.starts_with("[0..1048576] video/ogg (confirmed) streams=3 encoding=mpeg2video width=720 height=576 frame_rate=25 audio_encoding=vorbis sample_rate=48000 channels=2 puid=fmt/944 mime=application/ogg: signature at 0, ogm video stream header at 28, "), "{ogm}");
}

/// A handle for a run's standard output that refuses every write, where the
/// platform has one: on Windows a file opened for reading alone, and on Linux
/// /dev/full, which refuses writes as a full disk does.
fn refusing_output(dir: &Dir) -> Option<std::fs::File> {
    if cfg!(windows) {
        let path = dir.write("read-only.txt", b"");
        Some(std::fs::File::open(path).expect("open for reading"))
    } else if cfg!(target_os = "linux") {
        Some(std::fs::OpenOptions::new().write(true).open("/dev/full").expect("open /dev/full"))
    } else {
        None
    }
}

/// A run whose standard output takes no writes exits 1 and says why, since
/// its output is cut short; a run whose reader closed the pipe exits 0 and
/// says nothing, as `trex ... | head` expects.
#[test]
fn an_output_that_cannot_be_written_fails_the_run_and_a_closed_pipe_does_not() {
    let dir = Dir::new("unwritten");
    let input = dir.write("input.txt", b"alpha beta gamma\n");
    let runs: [&[&str]; 3] = [&["detect", &input], &["scan", "\"beta\"", "--text", "alpha beta gamma"], &["tokens", &input]];
    for args in runs {
        let Some(refusing) = refusing_output(&dir) else {
            return;
        };
        let out = Command::new(env!("CARGO_BIN_EXE_trex")).args(args).stdout(refusing).output().expect("run trex");
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stderr(&out));
        assert!(stderr(&out).starts_with("trex: the output could not be written: "), "{args:?}: {}", stderr(&out));
    }
    // A reader that closes the pipe at once, before an output far larger
    // than a pipe holds: the run's writes find it closed.
    let big = dir.write("big.txt", &b"alpha beta gamma\n".repeat(50_000));
    let mut child = Command::new(env!("CARGO_BIN_EXE_trex")).args(["tokens", &big]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("run trex");
    drop(child.stdout.take());
    let out = child.wait_with_output().expect("wait for trex");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stderr(&out), "");
}

/// A file that opens as a container and then cannot be read as one is
/// reported and read as the file it is, and the error ends every command
/// with status 1 whatever it lists or writes: a listing, and a redaction or
/// a rewrite written to the standard output, as a scan and a detection end.
#[test]
fn a_container_that_cannot_be_opened_ends_each_command_reading_it_with_status_1() {
    let dir = Dir::new("unopened");
    let bad = dir.write("bad.zip", b"PK\x03\x04not a zip at all\n");
    let runs: [&[&str]; 6] = [
        &["tokens", &bad],
        &["tokens", "--json", &bad],
        &["redact", r"\W", &bad],
        &["rewrite", r"\W", "x", &bad],
        &["scan", "--count", r"\W", &bad],
        &["detect", &bad],
    ];
    for args in runs {
        let out = Command::new(env!("CARGO_BIN_EXE_trex")).args(args).env("TREX_RESIDENT", "off").stdin(Stdio::null()).output().expect("run trex");
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stderr(&out));
        assert!(stderr(&out).contains("bad.zip: no end of central directory record"), "{args:?}: {}", stderr(&out));
        assert!(!out.stdout.is_empty(), "{args:?} reads the file as it is");
    }
    let out = trex(&["tokens", "--json", &bad]);
    assert!(stdout(&out).trim_end().ends_with(']'), "the listing closes its array: {}", stdout(&out));
}
