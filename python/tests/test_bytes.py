"""A raw search on Python's surface: a byte-pattern matched anywhere in an
input's bytes, over a str, over bytes and over a file, and a match's longest
end."""

import zipfile
from pathlib import Path

import pytest

import trex

# A pattern that prefers `a` where `a b` also reads.
SHORT_FIRST = '"a" | "a" "b"'


def test_a_raw_search_matches_inside_a_token():
    p = trex.Pattern("rror", bytes=True)
    assert [m.span() for m in p.scan("an error")] == [(4, 8)]
    assert [m.text for m in p.scan("an error")] == ["rror"]
    assert [m.text for m in p.scan(b"an error")] == [b"rror"]
    assert repr(p) == 'Pattern("rror", bytes=True)'
    assert repr(trex.Pattern("rror", bytes=True, decode=True)) == 'Pattern("rror", bytes=True, decode=True)'
    assert trex.parse("rror", bytes=True).scan("error")[0].start == 1


def test_what_a_raw_search_cannot_take_is_refused_naming_why():
    with pytest.raises(ValueError, match="goes with bytes=True"):
        trex.Pattern("a", decode=True)
    with pytest.raises(ValueError, match="bytes=True takes no lib="):
        trex.Pattern("a", lib=trex.Library(), bytes=True)
    with pytest.raises(ValueError, match="has regular expressions"):
        trex.Pattern("a", lib=trex.Library(bytes=True))
    with pytest.raises(ValueError, match="bytes=True takes no lib="):
        trex.query("a", "a", lib=trex.Library(), bytes=True)


def test_a_token_pattern_runs_a_span_and_binds_part_of_a_token():
    span = trex.Pattern(r"\W \{bytes:\s+(?<sep>-)\s+} \W")
    m = span.find("a  -  b")
    assert m.text == "a  -  b"
    assert m.captures == {"sep": "-"}
    assert m.capture_byte_span("sep") == (3, 4)
    assert trex.Pattern(r"\{bytes:\s+-}").find("a  - b").span() == (1, 4)
    part = trex.Pattern(r"`(?<word>[a-z]+)(?<num>\d+)`")
    assert part.find("abc123").captures == {"num": "123", "word": "abc"}
    assert part.find(b"abc123").captures == {"num": b"123", "word": b"abc"}
    assert part.rewrite("${2}${1}", "abc123") == "123abc"


def test_a_register_inside_a_character_of_a_str_raises_naming_its_bytes():
    for source in (r"`(?<c>\xC3)\xA9`", r"\{bytes:(?<c>\xC3)\xA9}"):
        part = trex.Pattern(source)
        assert part.find("é".encode()).captures == {"c": b"\xc3"}
        for call in (part.find, part.scan, part.captures):
            with pytest.raises(ValueError, match=r"s\.encode\(\)"):
                call("é")
    assert trex.Pattern(r"`(?<c>[a-z])é`").find("aé").captures == {"c": "a"}


def test_a_match_inside_a_character_of_a_str_raises_naming_its_bytes():
    split = trex.Pattern(r"\xA9", bytes=True)
    for scan in (split.scan, split.find, split.captures, lambda s: list(split.grep(s))):
        with pytest.raises(ValueError, match=r"s\.encode\(\)"):
            scan("é")
    assert split.is_match("é"), "is_match reports no offset, so it does not raise"
    assert [m.span() for m in split.scan("é".encode())] == [(1, 2)]
    assert [m.span() for m in trex.Pattern(r"[\x80-\xFF]+", bytes=True).scan("é")] == [(0, 1)]


def test_a_register_inside_a_character_of_a_str_raises_as_a_match_does():
    p = trex.Pattern(r"(\xC3)\xA9", bytes=True)
    with pytest.raises(ValueError, match=r"s\.encode\(\)"):
        p.scan("é")
    m = p.scan("é".encode())[0]
    assert (m.span(), m.capture_span("1")) == ((0, 2), (0, 1))


@pytest.mark.parametrize(
    "call",
    [
        lambda p, s: p.rewrite("x", s),
        lambda p, s: p.rewrite_n("x", s, 1),
        lambda p, s: p.rewrite_first("x", s),
        lambda p, s: p.redact(s),
        lambda p, s: p.split(s),
        lambda p, s: p.distinct("${0}", s),
    ],
)
def test_every_call_over_a_str_keeps_to_whole_characters(call):
    p = trex.Pattern(r"\xA9", bytes=True)
    with pytest.raises(ValueError, match=r"s\.encode\(\)"):
        call(p, "é")
    call(p, "é".encode())


def test_a_rule_over_a_str_keeps_to_whole_characters():
    lib = trex.Library(bytes=True)
    lib.declare(r'rule half note "half a character" = \xA9')
    with pytest.raises(ValueError, match=r"s\.encode\(\)"):
        lib.check("é")
    assert [f.byte_start for f in lib.check("é".encode())] == [1]


def test_a_scan_asked_fills_the_longest_end_and_one_not_asked_leaves_it_none():
    p = trex.Pattern(SHORT_FIRST)
    plain = p.scan("a b")[0]
    assert (plain.longest_end, plain.byte_longest_end) == (None, None)
    m = p.scan("é a b", longest_end=True)[0]
    assert (m.start, m.end, m.longest_end) == (2, 3, 5)
    assert (m.byte_start, m.byte_longest_end) == (3, 6)
    assert p.scan("é a b".encode(), longest_end=True)[0].longest_end == 6
    assert p.find("a b", longest_end=True).longest_end == 3
    assert p.captures("a b", longest_end=True).longest_end == 3
    assert [m.longest_end for m in p.find_iter("a b a", longest_end=True)] == [3, 5]
    assert [m.longest_end for m in p.captures_iter("a b a", longest_end=True)] == [3, 5]
    (line,) = p.grep("x\na b\n", longest_end=True)
    assert line.matches[0].longest_end == 5
    assert trex.Pattern("a|ab", bytes=True).scan(b"ab", longest_end=True)[0].longest_end == 2


def test_a_grep_of_lines_no_match_touches_refuses_the_longest_end():
    with pytest.raises(ValueError, match="invert=True"):
        trex.Pattern(SHORT_FIRST).grep("a", invert=True, longest_end=True)


def test_a_window_places_the_longest_end_at_the_inputs_own_offset():
    p = trex.Pattern(SHORT_FIRST)
    text = "é\na b\n"
    m = p.scan(text, tail=1, longest_end=True)[0]
    assert (m.start, m.longest_end, m.byte_longest_end) == (2, 5, 6)
    assert p.find(text, tail=1, longest_end=True).longest_end == 5


def test_format_reads_the_longest_end_the_scan_found():
    p = trex.Pattern(SHORT_FIRST)
    m = p.scan("é a b", longest_end=True)[0]
    assert m.format("${longest_end} ${0:longest} ${0:longest:upper}", "é a b") == "5 a b A B"
    with pytest.raises(ValueError, match="longest_end=True"):
        p.scan("a b")[0].format("${0:longest}", "a b")
    with pytest.raises(ValueError, match="longest_end=True"):
        p.scan("a b")[0].format("${longest_end}", "a b")


def test_a_rewrite_finds_the_longest_end_by_itself():
    assert trex.Pattern(SHORT_FIRST).rewrite("<${0:longest}>", "a b a c") == "<a b> b <a> c"
    assert trex.Pattern("a|ab", bytes=True).rewrite("<${0:longest}>", "ab") == "<ab>b"


def test_a_longest_end_inside_a_character_of_a_str_raises():
    p = trex.Pattern(r"a|a\xC3", bytes=True)
    assert p.scan("aé")[0].span() == (0, 1)
    with pytest.raises(ValueError, match=r"s\.encode\(\)"):
        p.scan("aé", longest_end=True)
    assert p.scan("aé".encode(), longest_end=True)[0].longest_end == 2


def test_a_sets_members_each_read_their_own_longest_end():
    s = trex.PatternSet([SHORT_FIRST, '"c"'])
    assert [(i, m.longest_end) for i, m in s.scan("c a b", longest_end=True)] == [(1, 1), (0, 5)]
    assert [(i, m.longest_end) for i, m in s.matches_with_spans("c a b", longest_end=True)] == [(0, 5), (1, 1)]
    assert [m.longest_end for _, m in s.scan("a b")] == [None]


def test_a_set_reads_its_sources_as_raw_searches_under_bytes(tmp_path):
    s = trex.PatternSet(["rr", "o"], bytes=True)
    assert [m.text for _, m in s.scan(b"error")] == [b"rr", b"o"]
    with pytest.raises(ValueError, match="goes with bytes=True"):
        trex.PatternSet(["a"], decode=True)
    members = tmp_path / "set.trex"
    members.write_text("let inner = rr\n", encoding="utf-8")
    assert [m.text for _, m in trex.PatternSet.from_file(str(members), bytes=True).scan(b"error")] == [b"rr"]
    members.write_text('kind k = "a"\n', encoding="utf-8")
    with pytest.raises(ValueError, match="reads bytes, not tokens"):
        trex.PatternSet.from_file(str(members), bytes=True)


def test_a_file_reads_as_its_own_bytes_a_mark_among_them(tmp_path):
    f = tmp_path / "marked.txt"
    f.write_bytes(b"\xef\xbb\xbfhi\n")
    (line,) = trex.Pattern("hi", bytes=True).grep(path=f)
    m = line.matches[0]
    assert (m.start, m.byte_start, m.text, line.text) == (3, 3, b"hi", b"\xef\xbb\xbfhi")
    (line,) = trex.Pattern("hi", bytes=True, decode=True).grep(path=f)
    assert (line.matches[0].start, line.matches[0].text) == (0, b"hi")
    f.write_bytes(b"one\n\xef\xbb\xbftwo\n")
    (line,) = trex.Pattern("two", bytes=True).grep(path=f, tail=1)
    assert (line.matches[0].start, line.number) == (7, 2)


def test_a_binary_file_is_read_without_being_asked(tmp_path):
    f = tmp_path / "a.bin"
    f.write_bytes(b"a\x00b\xffc\n")
    (line,) = trex.Pattern(r"\xFF", bytes=True).grep(path=f)
    assert line.matches[0].byte_start == 3


def test_a_walk_opens_file_archives_alone(tmp_path):
    with zipfile.ZipFile(tmp_path / "bundle.zip", "w") as z:
        z.writestr("inside.txt", "needle\n")
    (line,) = trex.Pattern("needle", bytes=True).grep(path=tmp_path)
    assert Path(line.path).parts[-2:] == ("bundle.zip", "inside.txt")


def test_a_file_rewrite_writes_the_same_bytes_around_its_change(tmp_path):
    f = tmp_path / "a.bin"
    f.write_bytes(b"\xef\xbb\xbfab\xffcd\n")
    p = trex.Pattern(r"\xFF", bytes=True)
    assert "+" in p.diff("-", f)
    assert p.rewrite_file("-", f) == 1
    assert f.read_bytes() == b"\xef\xbb\xbfab-cd\n"
    p = trex.Pattern("cd", bytes=True)
    assert p.rewrite_file(lambda m: b"<" + m.text + b">", f) == 1
    assert f.read_bytes() == b"\xef\xbb\xbfab-<cd>\n"
    assert trex.Pattern("<cd>", bytes=True).redact_file(f) == 1
    assert f.read_bytes() == b"\xef\xbb\xbfab-****\n"


def test_a_table_keeps_keys_that_differ_only_in_stray_bytes():
    p = trex.Pattern(r"[\x80-\xFF]", bytes=True)
    text = b"\xff\xfe\xff"
    assert p.distinct("${0}", text) == [b"\xfe", b"\xff"]
    assert p.count_by("${0}", text) == [(b"\xfe", 1), (b"\xff", 2)]
    assert [(g.key, g.count) for g in p.group_by("${0}", text)] == [(b"\xfe", 1), (b"\xff", 2)]
    assert p.group_by("${0}", text)[0].to_dict()["key"] == b"\xfe"
    assert "key=b'\\xfe'" in repr(p.group_by("${0}", text)[0])
    assert trex.Pattern("a", bytes=True).distinct("${0}", "aa") == ["a"], "a str input keeps str keys"
    assert trex.Pattern(r"\W").distinct("${0}", b"a") == ["a"], "a token pattern's keys stay str"


def test_a_table_over_a_file_reads_it_as_a_raw_search_reads_it(tmp_path):
    f = tmp_path / "marked.bin"
    f.write_bytes(b"\xef\xbb\xbfab\x00\n")
    assert trex.Pattern("ab", bytes=True).distinct("${start}", path=f) == [b"3"]
    assert trex.PatternSet(["ab"], bytes=True).distinct("${0}", path=f) == [b"ab"]


def test_a_table_key_asks_for_the_longest_end_by_itself():
    p = trex.Pattern(SHORT_FIRST)
    assert p.distinct("${0:longest}", "a b a c") == ["a", "a b"]
    assert p.distinct("${longest_end}", "é a b") == ["5"]
    assert p.distinct("${longest_end}", "é a b".encode()) == ["6"]
    assert trex.PatternSet([SHORT_FIRST]).distinct("${0:longest}", "a b") == ["a b"]


def test_a_query_reads_its_sources_as_raw_searches_under_bytes(tmp_path):
    f = tmp_path / "a.log"
    f.write_bytes(b"error\nfine\n")
    (record,) = trex.query("rror", path=f, bytes=True)
    assert (record.text, record.line) == (b"error", 1)
    (record,) = trex.query("rror", "error\nfine\n", bytes=True)
    assert record.text == "error"


def test_a_raw_library_reads_every_pattern_it_declares_as_a_raw_search(tmp_path):
    lib = trex.Library(bytes=True)
    lib.declare(r'rule stray note "a stray byte" = \xFF')
    assert [f.start for f in lib.check(b"a\xffb")] == [1]
    with pytest.raises(ValueError, match="reads bytes, not tokens"):
        lib.kind("k", '"a"')
    rules = tmp_path / "r.trex"
    rules.write_text('rule inside note "m" = rror\n', encoding="utf-8")
    loaded = trex.Library.load(rules, bytes=True)
    assert [f.text for f in loaded.check(b"an error")] == [b"rror"]
    f = tmp_path / "a.bin"
    f.write_bytes(b"\xef\xbb\xbferror\x00\n")
    (finding,) = loaded.check(path=f)
    assert (finding.start, finding.text) == (4, b"rror")
    fixing = trex.Library(bytes=True)
    fixing.declare(r'rule stray note "m" = \xFF')
    fixing.declare(r"fix stray = -")
    f.write_bytes(b"\xef\xbb\xbfa\xffb\n")
    assert fixing.fix(path=f) == 1
    assert f.read_bytes() == b"\xef\xbb\xbfa-b\n"


def test_a_finding_carries_its_longest_end():
    lib = trex.Library()
    lib.declare('rule r note "m" = "a" | "a" "b"')
    assert lib.check("é a b")[0].longest_end is None
    f = lib.check("é a b", longest_end=True)[0]
    assert (f.longest_end, f.byte_longest_end) == (5, 6)
    assert f.format("${longest_end} ${0:longest}") == "5 a b"
    assert f.to_dict()["longest_end"] == 5
    with pytest.raises(ValueError, match="longest_end=True"):
        lib.check("a b")[0].format("${0:longest}")
    said = trex.Library()
    said.declare('rule s note "to ${longest_end}" = "c" | "c" "d"')
    assert said.check("c d")[0].message == "to 3"


def test_a_followed_file_refuses_a_longest_end(tmp_path):
    f = tmp_path / "log.txt"
    f.write_text("a b\n", encoding="utf-8")
    with pytest.raises(ValueError, match="never ends"):
        trex.follow_rewrite(SHORT_FIRST, "${0:longest}", f)
    lib = trex.Library()
    lib.declare('rule s note "${longest_end}" = "a"')
    with pytest.raises(ValueError, match="never ends"):
        lib.follow(f)


def test_a_followed_file_reads_as_a_raw_search_reads_it(tmp_path):
    f = tmp_path / "log.bin"
    f.write_bytes(b"\xef\xbb\xbfa\xffb\n")
    p = trex.Pattern(r"\xFF", bytes=True)
    (m,) = trex.follow(p, f, from_end=False, max_count=1)
    assert (m.start, m.text) == (4, b"\xff")
    assert next(trex.follow_rewrite(p, "-", f)) == b"\xef\xbb\xbfa-b"
    assert next(trex.follow_rewrite(p, lambda m: b"<" + m.text + b">", f)) == b"\xef\xbb\xbfa<\xff>b"
    assert next(trex.follow_redact(p, f)) == b"\xef\xbb\xbfa*b"
    numbers = tmp_path / "numbers.txt"
    numbers.write_text("1\n")
    assert next(trex.follow_rewrite(r"\N", "n", numbers)) == "n"


def test_a_followed_file_reports_a_span_once_no_later_byte_can_change_it(tmp_path):
    f = tmp_path / "log.txt"
    f.write_text("a 1\nb 2\n", encoding="utf-8")
    (m,) = trex.follow(r"\{bytes:(?-s)a.*}", f, from_end=False, max_count=1)
    assert m.text == "a 1"
    assert next(trex.follow_rewrite(r"\{bytes:(?-s)a.*}", "#", f)) == "#"


def test_a_followed_rule_file_holds_a_raw_search(tmp_path):
    f = tmp_path / "log.bin"
    f.write_bytes(b"a\xffb\n")
    lib = trex.Library(bytes=True)
    lib.declare(r'rule stray note "m" = \xFF')
    (finding,) = lib.follow(f, max_count=1)
    assert finding.start == 1


def test_a_span_beside_a_token_assertion_refuses_to_follow(tmp_path):
    f = tmp_path / "log.txt"
    f.write_text("a 1\n", encoding="utf-8")
    with pytest.raises(ValueError, match="the text around a match needs the whole input, and a followed file has no end"):
        list(trex.follow(r"\{bytes:a} ~>2(\N)", f, from_end=False))
