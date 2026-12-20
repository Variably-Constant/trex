//! Metamorphic streaming test: feeding the input in chunks of any size
//! through the public streaming API must yield exactly the matches a
//! whole-input scan produces. This is the cross-chunk equivalence
//! contract, exercised over many patterns and chunk sizes.

use trex::{PatternSet, StreamScanner, parse, parse_bytes, scan, scan_chunked};

/// Feed `input` in fixed-size chunks and assert equivalence to the
/// whole-input scan.
fn equiv(pattern_src: &str, input: &str, chunk: usize) {
    let pat = parse(pattern_src).expect("pattern parses");
    let whole = scan(&pat, input.as_bytes());
    let bytes = input.as_bytes();
    let chunks: Vec<&[u8]> = bytes.chunks(chunk.max(1)).collect();
    let streamed = scan_chunked(&pat, chunks);
    assert_eq!(streamed, whole, "pattern {pattern_src:?} chunk={chunk}");
}

#[test]
fn chunked_equals_whole_over_a_pattern_and_size_matrix() {
    let cases: &[(&str, &str)] = &[
        ("\\N \\W", "weight 12 kg\nlen 5 m\nmass 9 g\nrate 3 hz\n"),
        ("\\W:x =x", "the the cat\ndog dog ran\nsame same now\nfoo bar baz\n"),
        ("<\\W:t>.*</=t>", "<a>x</a>\n<b>yy</b>\n<c>zzz</c>\n<d>q</d>\n"),
        (". ~\"END\"", "begin here END\nmore lines END now\nlast line END\n"),
        ("\\W\\B(.*)", "call f(g(x))\nrun h(k(y))\nwrap a(b(c(d)))\ntail\n"),
        (".*", "anything at all here\nand more on this line\nthen done\n"),
        ("@3 \"ERROR\"", "a, b, ERROR\nx, y, OK\np, q, ERROR\n"),
        ("\\I ~\"down\"", "10.0.0.1 is down\n192.168.1.1 is up\nfe80::1 down\n"),
        ("\\T", "2026-06-16 12:30:45\nlog at 09:15\nstamp 2026-01-01T00:00:00\n"),
        // A bounded pattern whose match crosses a line: the tokens that can
        // still begin one are kept past every cut.
        ("\\N \\W \"=\"", "a = 1\nb c =\nx 2 y\n9 z =\n"),
        ("\\W:w \"=\" \\N", "a = 1\nb = 2\nc d\n= 3\n"),
    ];
    for (pat, input) in cases {
        for chunk in [1usize, 2, 3, 4, 5, 8, 16, 32, 100, 10_000] {
            equiv(pat, input, chunk);
        }
    }
}

#[test]
fn a_line_anchored_pattern_streams_as_the_whole_input_scans() {
    let input = "GET /a 200\nGET /b 204 extra\nnote GET /c 201\nGET /d 500\r\n\nGET /e 301\n  GET /f 302\nGET /g";
    let cases = [
        "^ \"GET\" \"/\" \\W (\\N):status",
        "\"GET\" \"/\" \\W $ (\\N):status",
        "^ \"GET\" \"/\" \\W $ (\\N):status",
        "^ \"GET\" \"/\" \\W (\\N):status ~<($ .)",
        "^ (\"GET\" \"/\" \\W .*? $ .):line ~<($ .)",
        "^ \\W .+? ~<(\\N) | ^ \"note\" .*? $ .",
        // A lookbehind that can reach before its match stays deferred, and
        // agrees either way.
        "~<(\"GET\" \"/\" \\W) \\N",
        "~<(\\N) \"GET\"",
    ];
    for pat in cases {
        for chunk in [1usize, 2, 3, 5, 7, 11, 16, 64, 10_000] {
            equiv(pat, input, chunk);
        }
    }
}

#[test]
fn a_line_anchored_pattern_commits_each_line_as_it_ends() {
    let line = "GET /index.html 200\n";
    for src in ["^ \"GET\" \\L $ (\\N):status", "^ \"GET\" \\L (\\N):status ~<($ .)"] {
        let pat = parse(src).expect("pattern parses");
        let mut s = StreamScanner::new(pat);
        assert!(s.commits_early(), "{src} is held to the stream's end");
        let mut found = 0;
        for _ in 0..2_000 {
            s.push(line.as_bytes());
            found += s.drain_committed().len();
        }
        let peak = s.peak_retained();
        found += s.finish().len();
        assert_eq!(found, 2_000, "{src}");
        assert!(peak <= 4 * line.len(), "{src} retained {peak} bytes at once");
    }
    let lookbehind = parse("~<(\\N) \"GET\"").expect("pattern parses");
    assert!(!StreamScanner::new(lookbehind).commits_early(), "a lookbehind before its match reads a line the stream may have dropped");
}

#[test]
fn incremental_push_then_finish_matches_whole() {
    // Drive the StreamScanner by hand, pushing uneven chunks, and check
    // the final result equals a whole-input scan.
    let input = b"the the dog\nrun run now\nsame same here\nlast last line\n";
    let pat = parse("\\W:x =x").expect("pattern parses");
    let whole = scan(&pat, input);

    let mut s = StreamScanner::new(pat.clone());
    // Deliberately uneven, boundary-crossing pushes.
    for piece in [&input[..5], &input[5..6], &input[6..23], &input[23..24], &input[24..]] {
        s.push(piece);
    }
    let streamed = s.finish();
    assert_eq!(streamed, whole);
}

#[test]
fn an_unbounded_match_reaching_back_over_a_cut_is_not_dropped() {
    // The pattern's match has no bounded length, so no count of tokens says
    // how far back a match completed by a later chunk may begin. Here the
    // first chunk holds no match at all, and a scanner that trimmed to its
    // last line boundary on that basis would drop the words the match
    // needs: `alpha` and `beta` belong to the match `gamma END` completes.
    let input = b"alpha\nbeta\ngamma END\n";
    let pat = parse("\\W+ \"END\"").expect("pattern parses");
    let whole = scan(&pat, input);
    assert_eq!(whole.len(), 1, "the whole-input scan holds one match");
    assert_eq!(whole[0].start(), 0, "which reaches back to the first word");
    for cut in 1..input.len() {
        let mut s = StreamScanner::new(pat.clone());
        s.push(&input[..cut]);
        s.push(&input[cut..]);
        assert_eq!(s.finish(), whole, "split at {cut}");
    }
}

#[test]
fn an_unbounded_pattern_releases_the_buffer_once_no_attempt_reaches_back() {
    // The fix must not turn every unbounded pattern into one that retains
    // the whole stream: a line that cannot begin a match is still dropped,
    // so the retained window stays bounded over a long input.
    let mut input = String::new();
    for i in 0..400 {
        input.push_str(&format!("plain line {i} with no marker\n"));
    }
    let pat = parse("\\W+ \"END\"").expect("pattern parses");
    let mut s = StreamScanner::new(pat);
    for chunk in input.as_bytes().chunks(64) {
        s.push(chunk);
    }
    assert!(
        s.retained() < input.len() / 4,
        "the window grew to {} of {} bytes",
        s.retained(),
        input.len()
    );
}

#[test]
fn large_input_streams_equivalently() {
    // A larger, multi-line input crossing many internal boundaries.
    let mut input = String::new();
    for i in 0..2000 {
        input.push_str(&format!("row {i} value {} tag t{}\n", i * 3, i % 7));
    }
    let pat = parse("\\W \\N").expect("pattern parses");
    let whole = scan(&pat, input.as_bytes());
    for chunk in [1usize, 64, 997, 65_536] {
        let chunks: Vec<&[u8]> = input.as_bytes().chunks(chunk).collect();
        assert_eq!(scan_chunked(&pat, chunks), whole, "large input chunk={chunk}");
    }
}

/// A pattern holding a span streams to the whole input's matches at every chunk
/// size, with LF and with CRLF line endings: spans that keep to a line and spans
/// that do not, brackets a chunk leaves open, line anchors, an edit group and a
/// reference at the end of what has arrived, a match opening on whitespace, and
/// assertions reading the bytes around a span.
#[test]
fn a_span_streams_as_the_whole_input_scans() {
    let input = concat!(
        "a = 1\n",
        "  key: value, other\n",
        "call(x, y) then (z\n",
        "  more) end\n",
        "\n",
        "a b c d\n",
        "x  -  y\n",
        "word word\n",
        "caf\u{e9} au lait\n",
        "no newline at the end",
    );
    let crlf = input.replace('\n', "\r\n");
    let cases = [
        r"\{bytes:=}",
        r"\W \{bytes:\s*=\s*} \N",
        r"\{bytes:.*}",
        r"\{bytes:(?-s).*}",
        r"\{bytes:(?-s).+?} \N",
        r#"\{bytes:.*?} "end""#,
        r"^ \W \{bytes:(?-s).*}",
        r"\{bytes:[^\n]*} $ \W",
        r"\{bytes:(?-s).*} ^ \W",
        r"\W \B(\{bytes:.*?})",
        r"\B(\W \{bytes:,} \W) \W",
        r"\B(\{bytes:[^)]*})",
        r"\{bytes:\s+} \W",
        r"\W* \{bytes:,}",
        r"\W \{bytes:a} \W \{bytes:b}",
        r"\{bytes:(?<k>\w+):} \W",
        r#"(\{bytes:a|a b} "c")+"#,
        r"\{bytes:(?<=\n)\w+}",
        r"\{bytes:(?<!a )\b\w}",
        r"\{bytes:\w+$}",
        r"\{bytes:(?-m)\w+$}",
        r"\{bytes:\z}",
        r"\{bytes:\Aa}",
        r"\W:w \{bytes:\s+} =w",
        r"\W? \{bytes:\s+-\s+}",
        r#"("a" "b" "c")~1 \{bytes:\s}"#,
        r#"("the" "end")~1 \{bytes:.?}"#,
    ];
    for text in [input, crlf.as_str()] {
        for pat in cases {
            assert!(StreamScanner::new(parse(pat).expect(pat)).commits_early(), "{pat} is held to the stream's end");
            for chunk in [1usize, 2, 3, 5, 7, 11, 16, 64, 10_000] {
                equiv(pat, text, chunk);
            }
        }
    }
}

/// A span that keeps to a line settles once the next line starts, since its
/// threads end at the line feed: the line's matches leave and its bytes go. A
/// followed file does not end, so this is what it reports.
#[test]
fn a_span_that_keeps_to_a_line_commits_as_the_next_line_arrives() {
    let line = "GET /index.html 200\n";
    for src in [r"\{bytes:(?-s).*}", r#""GET" \{bytes:(?-s).*?} \N"#, r"^ \W \{bytes:(?-s).*}"] {
        let mut s = StreamScanner::new(parse(src).expect(src));
        let mut found = 0;
        for pushed in 1..=2_000 {
            s.push(line.as_bytes());
            found += s.drain_committed().len();
            assert_eq!(found, pushed - 1, "{src} after {pushed} lines");
        }
        let peak = s.peak_retained();
        found += s.finish().len();
        assert_eq!(found, 2_000, "{src}");
        assert!(peak <= 4 * line.len(), "{src} retained {peak} bytes at once");
    }
}

/// A span that can run on is open while any byte can come, so its match waits
/// for the stream's end, and what comes before that attempt still leaves.
#[test]
fn a_span_that_can_keep_going_holds_the_stream_from_where_it_began() {
    let before = "b 1\n".repeat(1_000);
    let open = format!("a{}", " c\n".repeat(1_000));
    let input = before.clone() + &open;
    let pat = parse(r"\N | \{bytes:a.*}").expect("parses");
    let mut s = StreamScanner::new(pat.clone());
    let mut committed = Vec::new();
    for piece in input.as_bytes().chunks(16) {
        s.push(piece);
        committed.extend(s.drain_committed());
    }
    assert_eq!(committed.len(), 1_000, "every number before the open attempt");
    assert!(s.peak_retained() < open.len() + 64, "held {} bytes at once", s.peak_retained());
    committed.extend(s.finish());
    assert_eq!(committed, scan(&pat, input.as_bytes()));
    assert_eq!(committed.last().map(|m| m.end()), Some(input.len()), "the match runs to the last token, whitespace or not");
}

/// A lazy span ends at the first end what follows it takes, however far its
/// threads could run, so its match leaves once that end is decided.
#[test]
fn a_lazy_span_commits_at_its_first_end() {
    let block = "begin one\ntwo\nend\n";
    let pat = parse(r#""begin" \{bytes:.*?} "end""#).expect("parses");
    let mut s = StreamScanner::new(pat.clone());
    let mut found = Vec::new();
    for pushed in 1..=1_000 {
        s.push(block.as_bytes());
        found.extend(s.drain_committed());
        assert_eq!(found.len(), pushed - 1, "after {pushed} blocks");
    }
    assert!(s.peak_retained() <= 4 * block.len(), "held {} bytes at once", s.peak_retained());
    found.extend(s.finish());
    assert_eq!(found, scan(&pat, block.repeat(1_000).as_bytes()));
}

/// A bracket with no mate yet keeps its attempt open, and the mate settles it.
#[test]
fn a_bracket_a_chunk_leaves_open_waits_for_its_mate() {
    let mut s = StreamScanner::new(parse(r"\{bytes:x} \B(\W)").expect("parses"));
    s.push(b"x (\n");
    s.push(b"y\n");
    assert!(s.drain_committed().is_empty(), "the group has not closed");
    s.push(b") done\n");
    s.push(b"more\n");
    let found: Vec<(usize, usize)> = s.drain_committed().iter().map(|m| (m.start(), m.end())).collect();
    assert_eq!(found, [(0, 7)]);
    assert!(s.finish().is_empty());
}

/// A set holding a raw search or a span commits a match once every member has
/// settled past its start, and finds what the set finds over the whole input,
/// each member keeping its own selection over the matches of the others.
#[test]
fn a_set_holding_a_raw_search_commits_as_its_members_settle() {
    let set = PatternSet::new(vec![
        parse_bytes("a+b").expect("parses"),
        parse(r"\W").expect("parses"),
        parse_bytes(r"b x|\d+").expect("parses"),
        parse(r"\{bytes:(?-s)\d+ \w} \W?").expect("parses"),
        parse(r#""x" \N+ "y""#).expect("parses"),
        parse(r#""ab" \W*"#).expect("parses"),
    ]);
    let input = "aab x 12 y\nab z 3 w\n".repeat(50);
    let whole = set.scan(input.as_bytes());
    for chunk in [1, 3, 7, 64] {
        let mut s = StreamScanner::over_set(set.clone());
        assert!(s.commits_early());
        let mut got = Vec::new();
        for piece in input.as_bytes().chunks(chunk) {
            s.push(piece);
            got.extend(s.drain_committed_with_members());
        }
        assert!(got.len() > whole.len() * 9 / 10, "{} of {} committed in chunks of {chunk}", got.len(), whole.len());
        assert!(s.peak_retained() < input.len() / 10, "held {} of {} bytes at once", s.peak_retained(), input.len());
        got.extend(s.finish_with_members());
        assert_eq!(got, whole, "chunks of {chunk}");
    }
}

/// The offsets each member keeps move with the stream, so a rebased stream
/// reports what one that never moved reports.
#[test]
fn a_rebased_set_finds_what_the_whole_input_holds() {
    let set = PatternSet::new(vec![parse_bytes(r"\d+").expect("parses"), parse(r"\{bytes:\w+ \d+}").expect("parses"), parse(r#"\N "x""#).expect("parses")]);
    let input = "a 1 x\nbb 22 x\nc 333\n".repeat(20);
    let whole: Vec<(usize, usize, usize)> = set.scan(input.as_bytes()).iter().map(|&(i, m)| (i, m.start(), m.end())).collect();
    for chunk in [1, 5, 64] {
        let mut s = StreamScanner::over_set(set.clone());
        let mut got = Vec::new();
        let mut origin = 0;
        for piece in input.as_bytes().chunks(chunk) {
            s.push(piece);
            got.extend(s.drain_committed_with_members().iter().map(|&(i, m)| (i, origin + m.start(), origin + m.end())));
            origin += s.rebase();
        }
        got.extend(s.finish_with_members().iter().map(|&(i, m)| (i, origin + m.start(), origin + m.end())));
        assert_eq!(got, whole, "chunks of {chunk}");
    }
}

/// A set one of whose members reads past its lines commits nothing, with a raw
/// member beside it or not, and still finds what the set finds.
#[test]
fn a_set_with_a_member_that_settles_nothing_holds_to_the_end() {
    let set = PatternSet::new(vec![parse_bytes("a+b").expect("parses"), parse(". ~\"END\"").expect("parses")]);
    let input = b"aab x\nab END\n";
    let whole = set.scan(input);
    let mut s = StreamScanner::over_set(set);
    assert!(!s.commits_early());
    for piece in input.chunks(3) {
        s.push(piece);
        assert!(s.drain_committed().is_empty());
    }
    assert_eq!(s.finish_with_members(), whole);
}

/// A span under declared shapes reads the tokens those shapes cut, at every
/// chunk size.
#[test]
fn a_span_streams_under_declared_shapes() {
    let mut shapes = trex::ShapeSet::new();
    shapes.declare("order = `[A-Z]{3}-[0-9]{4}`", trex::Precedence::Before).expect("declare the shape");
    let pat = trex::parser::parse_with_shapes(r"\{order} \{bytes:\s+} \W", &shapes).expect("pattern parses");
    let input = b"a ABC-1234  b\nXYZ-0007\tc DEF-9000\nnone here\nQRS-0001 d\n";
    let expected = trex::scan_with_shapes(&pat, input, &shapes);
    assert_eq!(expected.len(), 4);
    for chunk in [1, 2, 3, 7, 64] {
        let mut s = StreamScanner::with_shapes(pat.clone(), shapes.clone());
        assert!(s.commits_early());
        let mut got = Vec::new();
        for piece in input.chunks(chunk) {
            s.push(piece);
            got.extend(s.drain_committed());
        }
        got.extend(s.finish());
        assert_eq!(got, expected, "chunk {chunk}");
    }
}

/// A line anchor reads the token after it, which is one a match does not take.
#[test]
fn a_line_anchor_at_a_patterns_end_reads_the_token_after_it() {
    for (pat, input) in [("\"a\" $", "a\nb\n"), ("\"a\" $", "a\nb c\n"), ("\"a\" ^", "a\nb\n"), ("\"a\" ^", "a b\nc\n")] {
        for chunk in [1, 2, 3, 64] {
            equiv(pat, input, chunk);
        }
    }
}

/// A token still arriving at the buffer's end is not yet what it will be, so an
/// attempt it stopped is not over.
#[test]
fn an_attempt_a_cut_word_stopped_is_not_over() {
    let input = "a\nEND x\n";
    for chunk in [1, 2, 3, 4, 5, 64] {
        equiv("\"a\" \"END\" \\W*", input, chunk);
    }
}

/// An empty match steps a character on, past bytes a stream would otherwise
/// start a search at.
#[test]
fn a_raw_stream_steps_past_a_character_as_a_whole_search_does() {
    let pat = parse_bytes(r"\xA9|x*").expect("parses");
    let input = "\u{e9}\u{e9}".as_bytes();
    let whole = scan(&pat, input);
    for chunk in [1, 2, 3, 64] {
        assert_eq!(scan_chunked(&pat, input.chunks(chunk)), whole, "chunk {chunk}");
    }
}
