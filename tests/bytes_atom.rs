//! The byte-patterns a token pattern runs: the `\{bytes:...}` atom, and a
//! byte-pattern between backticks with named groups.
//!
//! tools/raw_regex_oracle.py records what Python's re finds for each of a table
//! of these, over tokens whose cut each line carries, and the first test replays
//! the table. The rest hold what the table cannot state: where a binding opens,
//! what is refused, and how the atom meets the pattern around it.

use std::path::PathBuf;

use trex::{EmptyLoop, Match, PatternBuilder, Precedence, ShapeSet, Spanned, Template};

/// The table the oracle wrote.
fn oracle_table() -> String {
    let corpus = match std::env::var_os("TREX_CORPUS") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("corpus"),
    };
    let path = corpus.join("oracle").join("raw_regex").join("python_re_token_bytes.tsv");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}; run `python tools/raw_regex_oracle.py --token-bytes`", path.display()))
}

fn hex(h: &str) -> Vec<u8> {
    (0..h.len()).step_by(2).map(|k| u8::from_str_radix(&h[k..k + 2], 16).expect("two hex digits")).collect()
}

fn pair(text: &str) -> (usize, usize) {
    let (start, end) = text.split_once('-').expect("START-END");
    (start.parse().expect("a start"), end.parse().expect("an end"))
}

/// One match: its span, and each register with its span, empty at the input's
/// start for one the match did not take.
type Found = ((usize, usize), Vec<(String, (usize, usize))>);

fn found(m: &Match) -> Found {
    let registers = m.names().iter().zip(m.captures()).map(|(name, s)| (name.clone(), (s.start(), s.end()))).collect();
    ((m.start(), m.end()), registers)
}

/// A match as the table writes one.
fn written(field: &str) -> Found {
    let mut parts = field.split('/');
    let whole = pair(parts.next().expect("a match"));
    let registers = parts
        .map(|part| {
            let (name, at) = part.split_once('=').expect("NAME=SPAN");
            (name.to_string(), if at == "." { (0, 0) } else { pair(at) })
        })
        .collect();
    (whole, registers)
}

/// Every match Python's re gives a table case, the token rules around it, is the
/// match found here, with what each of its groups took, and the lexer cuts each
/// input where the table says, so the cases read the tokens they were written
/// for.
#[test]
fn a_byte_pattern_in_a_token_pattern_agrees_with_pythons_re() {
    let (mut cases, mut matched, mut bound) = (0, 0, 0);
    for line in oracle_table().lines() {
        let mut fields = line.split('\t');
        let source = String::from_utf8(hex(fields.next().expect("a pattern"))).expect("a pattern in UTF-8");
        let input = hex(fields.next().expect("an input"));
        let shown = String::from_utf8_lossy(&input).into_owned();
        let cut: Vec<(usize, usize)> = fields.next().expect("the tokens").split(',').filter(|t| !t.is_empty()).map(pair).collect();
        let lexed: Vec<(usize, usize)> = trex::lexer::lex(&input).iter().map(|t| (t.start(), t.end())).collect();
        assert_eq!(lexed, cut, "the tokens of {shown:?}");
        let theirs: Vec<Found> = fields.map(written).collect();
        let (pattern, _reading) = trex::parse_with_empty_loop(&source).unwrap_or_else(|e| panic!("{source}: {e:?}"));
        let ours: Vec<Found> = trex::captures_iter(&pattern, &input).map(|m| found(&m)).collect();
        assert_eq!(ours, theirs, "{source} over {shown:?}");
        cases += 1;
        matched += theirs.len();
        bound += theirs.iter().filter(|(_, registers)| !registers.is_empty()).count();
    }
    assert_eq!(cases, 50_580, "the cases tools/raw_regex_oracle.py writes");
    assert!(matched > 15_000, "{matched} matches");
    assert!(bound > 5_000, "{bound} matches that bound");
}

/// A stream finds what a whole scan finds over every table case, however the
/// bytes arrive. Each input is written three times, a line each, so its attempts
/// settle and stay open across lines and chunks, and enough of them commit before
/// the stream ends that what a stream calls final is what is under test.
#[test]
fn a_stream_over_a_table_case_finds_what_a_whole_scan_finds() {
    let mut early = 0;
    for line in oracle_table().lines() {
        let mut fields = line.split('\t');
        let source = String::from_utf8(hex(fields.next().expect("a pattern"))).expect("a pattern in UTF-8");
        let input = hex(fields.next().expect("an input"));
        let (pattern, _reading) = trex::parse_with_empty_loop(&source).unwrap_or_else(|e| panic!("{source}: {e:?}"));
        let long = [input.as_slice(), input.as_slice(), input.as_slice()].join(&b'\n');
        let whole = trex::scan(&pattern, &long);
        for chunk in [1, 2, 3, 7, 1000] {
            let streamed = trex::scan_chunked(&pattern, long.chunks(chunk));
            assert_eq!(streamed, whole, "{source} over {:?} in chunks of {chunk}", String::from_utf8_lossy(&long));
        }
        let mut stream = trex::StreamScanner::new(pattern);
        stream.push(&long);
        early += stream.drain_committed().len();
    }
    assert!(early > 20_000, "{early} matches committed before a stream ended");
}

/// A stream finds what a whole scan finds where a bytes atom is in the sides of
/// a `||` or a `|>`, whose later bytes can make another side match or reach
/// further.
#[test]
fn a_stream_finds_a_whole_scan_s_matches_through_the_sides_of_an_alternation() {
    let text = b"ab abc = 12 ab; abc=3 ab abcab x ab\nabc 4 ab = 5 ab ".repeat(3);
    for source in [
        r"\{bytes:ab} || \{bytes:abc?\s*=}",
        r"(\{bytes:abc?\s*=} || \W) \N",
        r"(\{bytes:abc?\s*=} |> \W) \N",
        r"\{bytes:ab} |> \{bytes:ab\s+abc}",
        r"(\{bytes:ab\w*?} || \W \W)+",
    ] {
        let pattern = trex::parse(source).unwrap_or_else(|e| panic!("{source}: {e:?}"));
        let whole = trex::scan(&pattern, &text);
        assert!(!whole.is_empty(), "{source} matches");
        for chunk in 1..=12 {
            assert_eq!(trex::scan_chunked(&pattern, text.chunks(chunk)), whole, "{source} in chunks of {chunk}");
        }
    }
}

fn texts<'a>(source: &str, input: &'a str) -> Vec<&'a str> {
    let pattern = trex::parse(source).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    trex::scan(&pattern, input.as_bytes()).iter().map(|s| &input[s.start()..s.end()]).collect()
}

/// What register `name` holds in the first match of `source` over `input`.
fn register<'a>(source: &str, input: &'a str, name: &str) -> &'a str {
    let pattern = trex::parse(source).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    let spans = trex::scan(&pattern, input.as_bytes());
    let matches = trex::captures(&pattern, input.as_bytes(), &spans);
    let m = matches.first().unwrap_or_else(|| panic!("{source} over {input:?} matches"));
    let at = m.names().iter().position(|n| n == name).unwrap_or_else(|| panic!("{source} names {name}"));
    let s = m.captures()[at];
    &input[s.start()..s.end()]
}

fn refusal(source: &str) -> String {
    trex::parse(source).map_or_else(|e| e.msg, |p| panic!("{source} reads as {p:?}"))
}

/// A span starts at a token's first byte and ends at a token's last, over any
/// number of tokens and the whitespace between, and the atoms around it see
/// whole tokens.
#[test]
fn a_span_runs_from_token_edge_to_token_edge() {
    assert_eq!(texts(r"\I \{bytes:\s+-\s+} \T", "seen 1.2.3.4  -  2020-01-01T00:00:00Z ok"), ["1.2.3.4  -  2020-01-01T00:00:00Z"]);
    assert_eq!(texts(r"\{bytes:ab}", "ab abc xab"), ["ab"], "never inside a token");
    assert_eq!(texts(r"\{bytes:foo bar}", "a foo bar b"), ["foo bar"]);
    assert_eq!(texts(r#""a" \{bytes:b c} "d""#, "a b c d"), ["a b c d"]);
    assert_eq!(texts(r#""a" \{bytes:b c} "d""#, "a b cc d"), Vec::<&str>::new(), "c is not the last byte of its token");
    assert_eq!(texts(r"\W \{bytes:,} \W", "a,b"), ["a,b"]);
}

/// Every edge a pattern reaches is offered in its order of preference, so what
/// follows picks, and an atomic group keeps the first alone.
#[test]
fn what_follows_a_span_picks_among_its_ends() {
    assert_eq!(texts(r#"\{bytes:.*} "x""#, "x y x z"), ["x y x"]);
    assert_eq!(texts(r#"\{bytes:.*?} "x""#, "y x z x"), ["y x", " z x"], "the second opens on the space the first left");
    assert_eq!(texts(r"\{bytes:ab|abc}", "abc"), ["abc"], "the end a raw search prefers is inside the token");
    assert_eq!(texts(r#"\{bytes:a|a b} "c""#, "a b c"), ["a b c"], "the second branch, since c follows only it");
    assert_eq!(texts(r#"(?>\{bytes:.*}) "x""#, "x y x z"), Vec::<&str>::new());
    assert_eq!(texts(r#"(\{bytes:a} ",")+ \W"#, "a,a,a,b"), ["a,a,a,b"], "under a repetition");
}

/// An empty reading takes no token, and a pattern that takes nothing is no
/// match.
#[test]
fn an_empty_reading_takes_no_token() {
    assert_eq!(texts(r#""a" \{bytes:,?} "b""#, "a b"), ["a b"]);
    assert_eq!(texts(r#""a" \{bytes:,?} "b""#, "a,b"), ["a,b"]);
    assert_eq!(texts(r#""a" \{bytes:,?}"#, "a"), ["a"], "with no token left");
    assert_eq!(texts(r#""a" \{bytes:,?}"#, "a,"), ["a,"]);
    assert_eq!(texts(r"\{bytes:x*}", "a"), Vec::<&str>::new());
    assert_eq!(texts(r"\{bytes:x*?}", "xx"), Vec::<&str>::new(), "the reading it prefers takes nothing");
    assert_eq!(texts(r"(\{bytes:a?})* \W", "b"), ["b"], "a loop over an atom that takes nothing ends");
}

/// A pattern that can open with the atom can open on whitespace, only through
/// a span that takes bytes from there, and no other match does.
#[test]
fn only_a_span_opens_a_match_on_whitespace() {
    assert_eq!(texts(r"\{bytes:\s+-}", "a  - b"), ["  -"]);
    assert_eq!(texts(r"\{bytes:\s*-}", "a  - b"), ["  -"]);
    assert_eq!(texts(r"\{bytes:x}", "a x"), ["x"], "an attempt on the space reports no match stepped past it");
    assert_eq!(texts(r#""a"? \{bytes:\s+b}"#, "x  b"), ["  b"], "past an optional that takes nothing");
    assert_eq!(texts(r#""a"? \{bytes:\s*b}"#, "a b"), ["a b"]);
    assert_eq!(texts(r#"\{bytes:x*} "y""#, "a y"), ["y"], "taking nothing, the match opens where the literal does");
    assert_eq!(texts(r"\{bytes:\s*?}", "a  b"), Vec::<&str>::new(), "the reading it prefers takes nothing, on whitespace too");
    assert_eq!(texts(r#"\S "-""#, "a  - b"), Vec::<&str>::new(), "\\S opens no match");
    assert_eq!(texts(r#"\W \S "-""#, "a  - b"), ["a  -"]);
}

/// A binding holds what it took, opening whitespace included, whether it wraps
/// the atom or a group that opens with it.
#[test]
fn a_binding_opens_where_its_span_did() {
    assert_eq!(register(r"\W \{bytes:\s+-}:sep \W", "a  - b", "sep"), "  -");
    assert_eq!(register(r"\W (\{bytes:\s+-} \W):rest", "a  - b", "rest"), "  - b");
    assert_eq!(register(r"\W (\{bytes:-} \W):rest", "a  - b", "rest"), "- b", "a span that started past the whitespace");
    assert_eq!(register(r"(\{bytes:\s+-}):sep", "a  - b", "sep"), "  -", "where the match itself opens on whitespace");
    assert_eq!(register(r"(\{bytes:\s+-} \W):rest", "a  - b", "rest"), "  - b");
    let two = r#"\W (\{bytes:\s+} "-"):left (\{bytes:\s+} \W):right"#;
    assert_eq!(register(two, "x  - y", "left"), "  -", "each binding reads its own span");
    assert_eq!(register(two, "x  - y", "right"), " y");
    assert_eq!(register(r"(\{bytes:\s+} \W) (\{bytes:\s+} \W):second", "a  b  c", "second"), "  c", "a span that opens a match leaves the next binding its own");
}

/// Only a named group binds inside the atom, among the token pattern's
/// bindings, and a plain group still serves a reference.
#[test]
fn a_named_group_in_a_span_binds() {
    assert_eq!(register(r"\W \{bytes:(?<dash>-+)} \W", "sep--here", "dash"), "--");
    assert_eq!(register(r"\{bytes:(?P<a>x+) (y+)}", "xx yy", "a"), "xx");
    assert_eq!(register(r"\{bytes:(x+):a (y+)}", "xx yy", "a"), "xx");
    assert_eq!(register(r"\{bytes:(a) \1 (?<b>b)}", "a a b", "b"), "b", "a plain group is one to a reference, and takes no name");
    let pattern = trex::parse(r"\W:first \{bytes:(p) (?<n>q)} \W:last").expect("parses");
    assert_eq!(pattern.capture_names(), ["first", "n", "last"], "in written order, and a plain group is none");
    let reference = trex::parse(r"\{bytes:(?<w>a+) } =w").expect("parses");
    assert_eq!(trex::scan(&reference, b"aa aa aa b").len(), 1, "a register reads back");
}

/// Inside the atom the language is a raw search's, and it reads the input
/// around the span.
#[test]
fn a_span_reads_as_a_raw_search_reads() {
    assert_eq!(texts(r#""a" \{bytes:(?<=a)\s+} "b""#, "a b"), ["a b"], "behind the span");
    assert_eq!(texts(r#""a" \{bytes:\s+(?=b)} \W"#, "a b a c"), ["a b"], "ahead of the span");
    assert_eq!(texts(r"\{bytes:^a}", "b\na\nb a"), ["a"]);
    assert_eq!(texts(r"\{bytes:a$}", "a b\nc a"), ["a"], "the a that ends a line");
    assert_eq!(texts(r"\{bytes:\Aa}", "a a"), ["a"]);
    assert_eq!(texts(r"\{bytes:a\z}", "a a"), ["a"]);
    assert_eq!(texts(r"\{bytes:(\w+) \1}", "ab ab cd ef"), ["ab ab"]);
    assert_eq!(texts(r"\{bytes:(?i)ab}", "AB aB"), ["AB", "aB"]);
    assert_eq!(texts(r"\{bytes:(?>a|a b)} ", "a b"), ["a"], "an atomic group inside it");
    assert_eq!(texts(r"\{bytes:a{2}}", "aa aaa"), ["aa"], "a brace closed inside it");
    assert_eq!(texts(r"\{bytes:\}}", "a } b"), ["}"], "a close brace with a backslash");
    assert_eq!(texts(r"\{bytes:[\}]}", "a } b"), ["}"]);
}

/// A bracket group bounds a span, and the atom composes with what holds it.
#[test]
fn a_span_meets_the_pattern_around_it() {
    assert_eq!(texts(r"\B(\{bytes:.*})", "(a b) c"), ["(a b)"]);
    assert_eq!(texts(r"\B(\{bytes:a\)})", "(a) c"), Vec::<&str>::new(), "the close bracket is past the interior");
    assert_eq!(texts(r#"~(\{bytes:a b}) \W"#, "a b"), ["a"], "as a lookahead");
    assert_eq!(texts(r#"\{bytes:a}|\{bytes:b}"#, "a b"), ["a", "b"]);
    let pattern = trex::parse(r"\{bytes:a|a b}").expect("parses");
    let spans = trex::scan(&pattern, b"a b");
    let matches = trex::captures(&pattern, b"a b", &spans);
    assert_eq!((matches[0].end(), trex::longest_end(&pattern, b"a b", &matches[0])), (1, 3), "the longest end from its start");
    assert_eq!(trex::find_at(&pattern, b"x a b", 1).map(|s| (s.start(), s.end())), Some((2, 3)));
    assert!(trex::is_match(&pattern, b"a b"));
    assert!(pattern.depends_on_whole_input() && pattern.reads_whitespace() && pattern.max_tokens().is_none());
}

/// Named groups between backticks bind the part of the token they took, as
/// registers of the token pattern, numbered among its bindings.
#[test]
fn a_named_group_binds_part_of_a_token() {
    assert_eq!(register("`(?<word>[a-z]+)(?<num>\\d+)`", "abc123", "word"), "abc");
    assert_eq!(register("`(?<word>[a-z]+)(?<num>\\d+)`", "abc123", "num"), "123");
    assert_eq!(register("`(?P<word>[a-z]+)\\d+`", "abc123", "word"), "abc");
    assert_eq!(register("`([a-z]+):word\\d+`", "abc123", "word"), "abc", "TREX's spelling");
    assert_eq!(register("`([a-z]+)(?<num>\\d+)`:whole", "abc123", "whole"), "abc123", "the whole token, beside its part");
    assert_eq!(register("`([a-z]+)(?<num>\\d+)`:whole", "abc123", "whole.num"), "123", "which nests under the binding around it");
    assert_eq!(register("\\W `(?<n>[a-z])9` \\W", "a x9 b", "n"), "x", "at the token's place in the input");
    assert_eq!(texts("`(?<p>[a-z]+)\\d` =p", "ab1 ab cd2 xy"), ["ab1 ab"], "a part reads back");

    let pattern = trex::parse("\\W:first `(?<a>x)(y)(?<b>z)` \\W:last").expect("parses");
    assert_eq!(pattern.capture_names(), ["first", "a", "b", "last"], "a plain group only groups");
    let swapped = trex::parse("`(?<a>[a-z]+)(?<b>\\d+)`").expect("parses");
    let template = Template::parse("${2}${1}", &swapped.capture_names()).expect("a template");
    assert_eq!(trex::rewrite(&swapped, &template, b"abc123 x9"), b"123abc 9x");

    let optional = trex::parse("`(?<a>x)(?<b>y)?`").expect("parses");
    assert_eq!(trex::static_captures_len(&optional), None, "b is not bound by every match");
    let certain = trex::parse("`(?<a>x)(?<b>y)`").expect("parses");
    assert_eq!(trex::static_captures_len(&certain), Some(2));
}

/// A token pattern's repetition keeps every binding a group made, and a group's
/// own loop its last pass; an edit group binds what its alignment took.
#[test]
fn a_part_binds_under_a_repetition_and_in_an_edit_group() {
    let pattern = trex::parse("(`(?<w>[a-z])(?<n>\\d)`)+").expect("parses");
    assert_eq!(pattern.list_registers(), ["w", "n"]);
    let input = b"x9 y8";
    let spans = trex::scan(&pattern, input);
    let matches = trex::captures_with_lists(&pattern, input, &spans);
    let lists: Vec<(String, Vec<&str>)> = matches[0]
        .lists()
        .map(|(name, spans)| (name.to_string(), spans.iter().map(|s| std::str::from_utf8(&input[s.start()..s.end()]).expect("text")).collect()))
        .collect();
    assert_eq!(lists, [("w".to_string(), vec!["x", "y"]), ("n".to_string(), vec!["9", "8"])]);
    assert_eq!(register("`(?<c>[a-z])+`", "abc", "c"), "c", "a group's own loop keeps its last pass");
    assert_eq!(register("(`(?<w>[a-z])\\d` \"z\")~1", "x9 y8", "w"), "x");
    let spanned = trex::parse(r#"(\{bytes:(?<n>\d)} ",")+ \W"#).expect("parses");
    assert_eq!(spanned.list_registers(), ["n"]);
}

/// A span and a part report the spans the same pattern with no name reports,
/// which is what lets a scan that wants no registers take a route that holds
/// none.
#[test]
fn naming_a_group_changes_no_match() {
    for (named, plain) in [
        ("`(?<a>x)y`", "`(x)y`"),
        (r"\{bytes:(?<a>x)y}", r"\{bytes:(x)y}"),
        (r"(\W `(?<a>[a-z]+)\d`)+", r"(\W `([a-z]+)\d`)+"),
    ] {
        for input in ["xy", "xy xy", "a b1 c d2", "b xy"] {
            assert_eq!(texts(named, input), texts(plain, input), "{named} over {input:?}");
        }
        let unbound = trex::parse(named).expect("parses").without_bindings().expect("binds, and reads back nothing");
        assert!(!unbound.binds(), "{named}");
    }
}

/// A builder's swapped greed and empty-loop reading reach the atom's pattern,
/// and a `(?empty:...)` directive does.
#[test]
fn a_span_reads_as_its_pattern_was_built() {
    let input = b"a x b x";
    let greedy = PatternBuilder::new(r#"\{bytes:.+} "x""#).build().expect("builds");
    assert_eq!(trex::scan(&greedy, input).iter().map(|s| s.end()).collect::<Vec<_>>(), [7]);
    let swapped = PatternBuilder::new(r#"\{bytes:.+} "x""#).swap_greed(true).build().expect("builds");
    assert_eq!(trex::scan(&swapped, input).iter().map(|s| s.end()).collect::<Vec<_>>(), [3, 7]);

    let group = |pattern: &trex::ast::Pattern| {
        let spans = trex::scan(pattern, b"a");
        let m = &trex::captures(pattern, b"a", &spans)[0];
        (m.captures()[0].start(), m.captures()[0].end())
    };
    let thompson = PatternBuilder::new(r"\{bytes:(?<g>a|)+}").build().expect("builds");
    assert_eq!(group(&thompson), (0, 1));
    let built = PatternBuilder::new(r"\{bytes:(?<g>a|)+}").empty_loop(EmptyLoop::Perl).build().expect("builds");
    assert_eq!(group(&built), (1, 1), "the empty run is taken");
    let (read, reading) = trex::parse_with_empty_loop(r"(?empty:perl)\{bytes:(?<g>a|)+}").expect("parses");
    assert_eq!((group(&read), reading), ((1, 1), EmptyLoop::Perl));
}

/// What cannot mean anything is refused, each naming why.
#[test]
fn what_a_token_pattern_refuses() {
    for (source, says) in [
        (r"\{bytes:a", "unterminated"),
        (r"\{bytes:a{2}", "unterminated"),
        (r"\{bytes:}", "names no pattern"),
        (r"\{bytes:(}", "expected ')'"),
        (r"\{bytes:\q}", "\\q"),
        (r"[\{bytes:a} \N]", "a set takes single tokens, units and quoted texts"),
        (r"(\{bytes:a} \W)~1", "single-token atoms"),
        (r"~<(\{bytes:a})", "bounded"),
        (r"\{bytes:a} \K \W", "\\{bytes:...}"),
        ("[`(?<m>a)` \\N]", "binds nothing"),
        ("`(?<m>a)` \\K \\W", "named groups"),
        ("`(?<a>x)(?<a>y)`", "taken twice"),
        ("`(?<a>x):b`", "only a plain group takes a :name"),
    ] {
        let msg = refusal(source);
        assert!(msg.contains(says), "{source}: {msg}");
    }
    let at = trex::parse(r"\W \{bytes:(}").expect_err("a group left open");
    assert_eq!(at.pos, 12, "at the byte of the whole pattern the reading stopped at");
    let deep = PatternBuilder::new(r"((\{bytes:((a))}))").nest_limit(5).build().expect_err("past the limit");
    assert!(deep.msg.contains("deeper"), "{}", deep.msg);
    PatternBuilder::new(r"((\{bytes:((a))}))").nest_limit(6).build().expect("the pattern's three levels and the atom's three");

    let mut shapes = ShapeSet::new();
    let shape = shapes.declare("part = `(?<a>x)`", Precedence::Before).expect_err("a shape binds nothing");
    assert!(shape.msg.contains("names a whole token and no part of it"), "{}", shape.msg);
    shapes.declare(r"plain = `(x)y\:z`", Precedence::Before).expect("a plain group and a colon");
}

/// A binding around a `let` nests the registers inside it under its name, a
/// named group's among them, and a reference inside follows.
#[test]
fn a_binding_nests_a_groups_register() {
    let mut shapes = ShapeSet::new();
    shapes.declare_let(r"pair = `(?<k>[a-z]+)(?<v>\d)` \{bytes:(?<sep>,)}").expect("declares");
    let pattern = trex::parser::parse_with_shapes(r"\{pair}:p", &shapes).expect("parses");
    assert_eq!(pattern.capture_names(), ["p", "p.k", "p.v", "p.sep"]);
    let input = b"ab1,";
    let spans = trex::scan(&pattern, input);
    let matches = trex::captures(&pattern, input, &spans);
    let k = matches[0].names().iter().position(|n| n == "p.k").expect("a nested register");
    assert_eq!((matches[0].captures()[k].start(), matches[0].captures()[k].end()), (0, 2));
    let nested = trex::parse("(`(?<k>[a-z]+)\\d` \"=\" =k):p").expect("parses");
    assert_eq!(trex::scan(&nested, b"ab1 = ab").len(), 1);
}

/// Bytes that are no character reach the atom, which reads them as a raw search
/// does, and a class between backticks leaves them alone.
#[test]
fn stray_bytes() {
    let span = trex::parse(r"\{bytes:\xFF+}").expect("parses");
    let input = b"a \xff\xff b";
    let edges: Vec<usize> = trex::lexer::lex(input).iter().map(trex::token::Token::end).collect();
    let found: Vec<(usize, usize)> = trex::scan(&span, input).iter().map(|s| (s.start(), s.end())).collect();
    assert!(found.iter().all(|&(start, end)| edges.contains(&end) && end > start), "{found:?} ends at {edges:?}");
    assert!(!found.is_empty(), "the stray bytes are found");
    let token = trex::parse("`(?<c>.)`").expect("parses");
    assert!(trex::scan(&token, b"\xff").is_empty(), "a class takes no stray byte inside a token");
}
