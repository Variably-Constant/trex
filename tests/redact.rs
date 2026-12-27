//! The redact command, driven through the compiled binary: every match of a
//! typed pattern masked, the fields `--keep` names left unmasked,
//! and the guarded kinds deciding what is a card at all.

use std::path::PathBuf;
use std::process::{Command, Output};

fn trex(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_trex")).args(args).output().expect("run trex")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// A card that passes the Luhn check, an address, an email, and a run of
/// digits shaped like a card that fails the check.
const DOC: &str =
    "card 4111 1111 1111 1111 from 10.1.2.3 by bob@corp.example, ref 1234 5678 1234 5678";

const PATTERN: &str = "(\\{card}:card | \\I:ip | \\E:email)";

#[test]
fn kept_fields_stay_where_they_were_and_everything_else_is_masked() {
    let out = trex(&[
        "redact",
        PATTERN,
        "--keep",
        "card:last4, ip:octet1-2, email:domain",
        "--text",
        DOC,
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    // Byte for byte: one `*` per masked character, so the line is as long
    // as it was, and the digits that fail the Luhn check are not a card.
    assert_eq!(
        stdout(&out),
        "card ***************1111 from 10.1**** by ****corp.example, ref 1234 5678 1234 5678"
    );
    assert_eq!(stdout(&out).len(), DOC.len());
}

#[test]
fn without_keep_the_whole_match_is_masked() {
    let out = trex(&["redact", "\\E", "--text", "mail bob@x.com now"]);
    assert_eq!(stdout(&out), "mail ********* now");
    // A field the accessor finds nothing for keeps nothing: no URL here
    // carries a port.
    let out = trex(&["redact", "\\U:u", "--keep", "u:port", "--text", "see http://x.example/p"]);
    assert_eq!(stdout(&out), "see ******************");
}

/// An address ending a sentence is masked like any other, and the punctuation
/// closing the text stays readable.
#[test]
fn an_address_ending_a_sentence_is_masked() {
    let pattern = "(\\E | \\I | \\C | \\U | \\L)";
    let cases = [
        ("Write to bob@corp.example. Next", "Write to ****************. Next"),
        ("Server 10.1.2.3. Next", "Server ********. Next"),
        ("Block 10.0.0.0/8. Next", "Block **********. Next"),
        ("See https://a.example/x. Next", "See *******************. Next"),
        ("(see https://a.example/x), next", "(see *******************), next"),
        ("Open /var/log/a.log. Next", "Open **************. Next"),
        ("Mail bob@corp.example", "Mail ****************"),
    ];
    for (text, masked) in cases {
        let out = trex(&["redact", pattern, "--text", text]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(stdout(&out), masked);
    }
}

/// An address with letters beyond ASCII is masked whole, and the text in
/// another script directly beside an address stays readable.
#[test]
fn an_address_with_letters_of_any_script_is_masked_whole() {
    let text = "mail jürgen@müller.de, 请联系ann@example.com谢谢";
    let cases: [(&[&str], &str); 4] = [
        (&["\\E"], "mail ****************, 请联系***************谢谢"),
        (&["\\E:e", "--keep", "e:domain"], "mail *******müller.de, 请联系****example.com谢谢"),
        (&["\\E", "--mask", "shape"], "mail aaaaaa@aaaaaa.aa, 请联系aaa@aaaaaaa.aaa谢谢"),
        (&["\\E", "--mask", "pseudonym"], "mail EMAIL_1, 请联系EMAIL_2谢谢"),
    ];
    for (options, masked) in cases {
        let out = trex(&[&["redact"][..], options, &["--text", text]].concat());
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(stdout(&out), masked, "{options:?}");
    }
}

#[test]
fn the_mask_is_a_character_per_character_or_a_token_per_run() {
    let text = "paid with 4111 1111 1111 1111 today";
    let out = trex(&["redact", "\\{card}:c", "--keep", "c:last4", "--mask", "#", "--text", text]);
    assert_eq!(stdout(&out), "paid with ###############1111 today");
    let out = trex(&["redact", "\\{card}:c", "--keep", "c:last4", "--mask", "[card]", "--text", text]);
    assert_eq!(stdout(&out), "paid with [card]1111 today");
    // A kept field in the middle of the span leaves a masked run on each
    // side, and a token stands in for each run.
    let out = trex(&["redact", "\\I:ip", "--keep", "ip:octet2-3", "--mask", "..", "--text", "at 10.1.2.3 x"]);
    assert_eq!(stdout(&out), "at ..1.2.. x");
    // A multi-byte mask character and multi-byte text: one character per
    // character, counted in characters rather than bytes.
    let out = trex(&["redact", "\\E", "--mask", "\u{2588}", "--text", "mail bob@x.com now"]);
    assert_eq!(stdout(&out), "mail \u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588} now");
    let out = trex(&["redact", "\\W", "--text", "caf\u{e9} au lait"]);
    assert_eq!(stdout(&out), "**** ** ****");
}

#[test]
fn first_and_last_slice_any_capture_in_a_template_too() {
    let out = trex(&["rewrite", "\\{card}:c", "${c:last4}", "--text", "4111 1111 1111 1111"]);
    assert_eq!(stdout(&out), "1111");
    let out = trex(&["rewrite", "\\W:w", "<${w:first2}>", "--text", "hello"]);
    assert_eq!(stdout(&out), "<he>");
    // A count past the end is the whole value, and a chain slices the slice.
    let out = trex(&["rewrite", "\\W:w", "${w:last9}", "--text", "hello"]);
    assert_eq!(stdout(&out), "hello");
    let out = trex(&["rewrite", "\\U:u", "${u:host|first3}", "--text", "http://example.test/p"]);
    assert_eq!(stdout(&out), "exa");
}

#[test]
fn a_keep_that_names_nothing_to_keep_in_place_is_refused() {
    let out = trex(&["redact", "\\E:e", "--keep", "e:upper", "--text", "bob@x.com"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("transforms the text"), "{}", stderr(&out));
    let out = trex(&["redact", "\\E:e", "--keep", "nosuch:domain", "--text", "bob@x.com"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("the pattern saves nothing as nosuch"), "{}", stderr(&out));
    let out = trex(&["redact", "\\E:e", "--keep", "e:last0", "--text", "bob@x.com"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("last0 names no characters"), "{}", stderr(&out));
    let out = trex(&["redact", "\\E:e", "--mask", "", "--text", "bob@x.com"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("mask is empty"), "{}", stderr(&out));
}

/// A part that no value of the capture's kind has is refused before a match is
/// written, in a redaction and in every template.
#[test]
fn a_part_that_the_kind_does_not_have_is_refused() {
    for (pattern, keep, says) in [
        ("\\{card}:c", "c:host", "`c` is a value of kind creditcard, which has no part `host`"),
        ("\\E:e", "e:octet1", "its parts are user, domain;"),
        ("\\I:i", "i:domain", "its parts are octetN, groupN;"),
    ] {
        let out = trex(&["redact", pattern, "--keep", keep, "--text", DOC]);
        assert!(!out.status.success(), "{keep}");
        assert!(stderr(&out).contains(says), "{keep}: {}", stderr(&out));
        assert_eq!(stdout(&out), "", "{keep}");
    }
    for args in [
        &["rewrite", "\\{card}:c", "${c:host}"][..],
        &["scan", "\\{card}:c", "--format", "${c:host}"],
        &["count-by", "\\{card}:c", "${c:host}"],
        &["top", "\\{card}:c", "${c:host}"],
        &["uniq", "\\{card}:c", "${c:host}"],
    ] {
        let out = trex(&[args, &["--text", DOC]].concat());
        assert!(!out.status.success(), "{args:?}");
        assert!(stderr(&out).contains("kind creditcard, which has no part `host`"), "{args:?}: {}", stderr(&out));
        assert_eq!(stdout(&out), "", "{args:?}");
    }
}

/// Where only the match shows how the value is written, a value without the
/// kept part is masked as a whole, and one note names the part.
#[test]
fn a_value_without_the_kept_part_is_masked_and_a_note_says_so() {
    let pattern = "(\\E | \\N):v";
    let note = "trex redact: --keep v:domain: a value does not have this part, so all of the value is masked\n";
    let run = |text: &str| {
        let out = trex(&["redact", pattern, "--keep", "v:domain", "--text", text]);
        assert!(out.status.success(), "{}", stderr(&out));
        (stdout(&out), stderr(&out))
    };
    assert_eq!(run("ann@example.com 4111 77"), ("****example.com **** **".to_string(), note.to_string()));
    assert_eq!(run("ann@example.com"), ("****example.com".to_string(), String::new()));
}

/// A redaction also reads the text inside quotes, to any depth, so the values of
/// a JSON line are masked. A scan and a rewrite take such a text as one token.
#[test]
fn a_redaction_reads_inside_quoted_strings() {
    let mask = |args: &[&str], text: &str| {
        let out = trex(&[&["redact"], args, &["--text", text]].concat());
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        assert_eq!(stderr(&out), "", "{args:?}");
        stdout(&out)
    };
    for (text, masked) in [
        (r#"{"email":"ann@example.com","ip":"10.0.0.7"}"#, r#"{"email":"***************","ip":"********"}"#),
        ("{'email': 'ann@example.com'}", "{'email': '***************'}"),
        (r#"{"body":"{\"email\":\"ann@example.com\"}"}"#, r#"{"body":"{\"email\":\"***************\"}"}"#),
        (
            r#"bob@x.com said "mail ann@x.com or 'eve@x.com'" at 10.1.2.3"#,
            r#"********* said "mail ********* or '*********'" at ********"#,
        ),
    ] {
        assert_eq!(mask(&["\\E | \\I"], text), masked);
    }
    let line = r#"{"email":"ann@example.com"}"#;
    assert_eq!(mask(&["\\E:e", "--keep", "e:domain"], line), r#"{"email":"****example.com"}"#);
    assert_eq!(mask(&["\\E", "--mask", "pseudonym"], r#"ann@x.com "ann@x.com" "bob@x.com""#), r#"EMAIL_1 "EMAIL_1" "EMAIL_2""#);
    // A match that has a quoted string in it is masked as a whole.
    assert_eq!(mask(&["\"email\" \":\" \\Q | \\E"], r#"email:"ann@example.com" "ann@example.com""#), format!("{} \"{}\"", "*".repeat(23), "*".repeat(15)));
    assert_eq!(stdout(&trex(&["scan", "\\E", "--text", line])), "no match\n");
    assert_eq!(stdout(&trex(&["rewrite", "\\E", "x", "--text", line])), line);
}

/// The same over a file of many pieces, each read on its own.
#[test]
fn a_redaction_reads_inside_the_strings_of_a_large_file() {
    use std::fmt::Write;
    let dir = std::env::temp_dir().join(format!("trex/redact-large-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let (mut lines, mut masked) = (String::new(), String::new());
    for i in 0..20_000 {
        writeln!(lines, r#"{{"id":{i},"email":"user{i}@example.com","note":"none"}}"#).expect("a string takes text");
        let stars = "*".repeat(format!("user{i}@example.com").len());
        writeln!(masked, r#"{{"id":{i},"email":"{stars}","note":"none"}}"#).expect("a string takes text");
    }
    let path = dir.join("users.jsonl");
    std::fs::write(&path, &lines).expect("write file");
    let out = trex(&["redact", "\\E", &path.to_string_lossy()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out) == masked, "a line of the large file is not masked");
    std::fs::remove_dir_all(&dir).expect("remove temp dir");
}

/// A condition on the rest of the input has no answer for the text of a string
/// read alone, so only the text outside of quotes is masked, and a note says so.
#[test]
fn a_condition_on_the_input_leaves_quoted_text_and_says_so() {
    let run = |text: &str| {
        let out = trex(&["redact", "@novel \\E", "--text", text]);
        (stdout(&out), stderr(&out))
    };
    let note = "trex redact: @novel compares with the rest of the input, so the text inside quotes is not searched; without this condition it is\n";
    assert_eq!(run(r#"ann@x.com "ann@x.com""#), (r#"********* "ann@x.com""#.to_string(), note.to_string()));
    assert_eq!(run("ann@x.com ann@x.com"), ("********* ann@x.com".to_string(), String::new()));
}

#[test]
fn files_are_redacted_in_place_or_shown_as_a_diff() {
    let dir = std::env::temp_dir().join(format!("trex/redact-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let path: PathBuf = dir.join("orders.log");
    std::fs::write(&path, format!("{DOC}\nno secrets here\n")).expect("write file");
    let name = path.to_string_lossy().into_owned();
    let out = trex(&["redact", PATTERN, "--keep", "card:last4", &name, "--dry-run"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let diff = stdout(&out);
    assert!(diff.contains("-card 4111 1111 1111 1111 from 10.1.2.3 by bob@corp.example"), "{diff}");
    assert!(
        diff.contains("+card ***************1111 from ******** by ****************"),
        "{diff}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).expect("read file"),
        format!("{DOC}\nno secrets here\n"),
        "a dry run writes nothing"
    );
    let out = trex(&["redact", PATTERN, "--keep", "card:last4", &name, "--in-place"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(&path).expect("read file"),
        "card ***************1111 from ******** by ****************, ref 1234 5678 1234 5678\nno secrets here\n"
    );
    std::fs::remove_dir_all(&dir).expect("remove temp dir");
}
