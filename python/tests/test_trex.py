"""The trex module through its public surface: typed tokens and binding,
offsets in the input's units, rewrites, splits, sets, streams and errors."""

import ast
import datetime
import gzip
import inspect
import json
import os
from decimal import Decimal
from fractions import Fraction
from pathlib import Path

import pytest

import trex
import trex.axes


def corpus(*parts: str) -> Path:
    """A path in the test corpus: under the folder TREX_CORPUS names, as the
    Rust suites read it, else under target/corpus in this checkout."""
    named = os.environ.get("TREX_CORPUS")
    root = Path(named) if named else Path(__file__).resolve().parents[2] / "target" / "corpus"
    return root.joinpath(*parts)


def test_a_typed_register_reports_its_value_in_python_types():
    # A byte size is its number of bytes.
    assert trex.Pattern(r"\Z:s").find("size 4KB").value("s") == 4000
    assert trex.Pattern(r"\Z:s").find("size 4KiB").value("s") == 4096
    # A duration is held and compared as nanoseconds, so that is the default;
    # ms and s shift it exactly, never through a float.
    assert trex.Pattern(r"\R:d").find("took 90s").value("d") == 90000000000
    assert trex.Pattern(r"\R:d").find("took 90s").value("d", unit="s") == 90
    assert trex.Pattern(r"\R:d").find("took 90s").value("d", unit="ms") == 90000
    assert trex.Pattern(r"\R:d").find("took 1500ms").value("d", unit="s") == Decimal("1.5")
    assert trex.Pattern(r"\R:d").find("took 2d").value("d", unit="s") == 172800
    with pytest.raises(ValueError):
        trex.Pattern(r"\R:d").find("took 90s").value("d", unit="fortnight")

    # An address as an int of its bits, so v4 and v6 read the same way and
    # neither overflows: a Python int is arbitrary precision.
    assert trex.Pattern(r"\I:h").find("from 192.168.1.7").value("h") == 3232235783

    # A timestamp as a timezone-aware datetime in UTC.
    when = trex.Pattern(r"\T:t").find("at 2026-09-15T00:00:00Z").value("t")
    assert when == datetime.datetime(2026, 9, 15, tzinfo=datetime.timezone.utc)
    assert when.tzinfo is not None

    # A version as the parts and the pre-release identifiers that decide
    # semver order; build metadata takes no part in it and is absent.
    ver = trex.Pattern(r"\V:v").find("v1.2.3-beta.2+build.7").value("v")
    assert ver == ((1, 2, 3), ("beta", "2"))

    # Decimal, not float, wherever the parser is exact. This is the whole
    # reason the exact spelling is the default: a float would round these,
    # and the digits past the point are usually why someone matched on them.
    price = trex.Pattern(r"\$:p").find("paid $12.50").value("p")
    assert price == Decimal("12.5")
    assert isinstance(price, Decimal)
    rate = trex.Pattern(r"\%:r").find("at 99.95%").value("r")
    assert rate == Decimal("99.95")
    big = trex.Pattern(r"\N:n").find("n 9007199254740993").value("n")
    assert big == 9007199254740993

    # A register that binds no single typed kind has no one value to report,
    # and a register the pattern does not bind is a KeyError, which is a
    # different answer from None.
    assert trex.Pattern(r"\W:w").find("hello").value("w") is None
    with pytest.raises(KeyError):
        trex.Pattern(r"\W:w").find("hello").value("nosuch")

    # A register bound under a repetition answers one value per binding,
    # matching what captures has for it.
    m = trex.Pattern(r"(\Z:s \W)+").find("4KB a 8KB b")
    assert m.value("s") == [4000, 8000]


def test_the_module_reads_a_log_rather_than_standing_in_for_re():
    log = (
        "GET /a 200 12ms\n"
        "GET /b 404 30ms\n"
        "POST /c 200 9ms\n"
    )

    # Templates: the lines that share a shape, most lines first, each with a
    # readable form of the line and the pattern that matches it.
    ts = trex.templates(log)
    assert ts, "a log of three lines has at least one template"
    assert sum(t["count"] for t in ts) == ts[0]["covered"]
    assert all(set(t) == {"count", "records", "readable", "pattern", "rare", "novel", "covered"} for t in ts)
    # A cut the caller names decides what counts as rare; absent, it is the
    # mean template's coverage, read from the input rather than chosen.
    rare = trex.templates(log, cut="1")
    assert all(t["rare"] is False for t in rare), "nothing covers fewer than one line"

    # Infer: a pattern from examples, and anchored on request.
    src = trex.infer([b"GET /a 200", b"GET /b 404"])
    assert trex.Pattern(src).is_match("GET /a 200"), src
    anchored = trex.infer([b"GET /a 200", b"GET /b 404"], anchored=True)
    assert anchored != src

    # A value range is printed only where a counter-example rules it in: with
    # nothing to tell the examples from, a position reports its bare kind
    # however well the values agree.
    bare = trex.infer([b"code 200", b"code 204"])
    assert bare == '"code" \\N', bare
    banded = trex.infer([b"code 200", b"code 204"], against=[b"code 500"])
    assert banded == '"code" \\N{200..299}', banded
    assert trex.Pattern(banded).is_match("code 200")
    assert not trex.Pattern(banded).is_match("code 500")
    # A counter-example nothing separates is an error naming it, not a
    # pattern that matches what it was told to miss.
    with pytest.raises(ValueError):
        trex.infer([b"code 200", b"code 204"], against=[b"code 201"])

    # Records: the spans of a unit, in the input's units.
    spans = trex.records(log, "line")
    assert len(spans) == 3
    assert log[spans[0][0]:spans[0][1]].startswith("GET /a")

    # count_by: the rows a table would print, by key or by count. The verb is
    # anchored to the line, because `\W` alone would also bind the path's own
    # word and count it as a verb.
    p = trex.Pattern(r"^ \W:verb \P \W \N:code")
    by_key = p.count_by("${verb}", log)
    assert by_key == [("GET", 2), ("POST", 1)]
    by_count = p.count_by("${verb}", log, order="count")
    assert by_count[0] == ("GET", 2)
    with pytest.raises(ValueError):
        p.count_by("${verb}", log, order="alphabetical")

    # explain: why a match matched, as a dict. It takes the input again, since
    # keeping the input on every match would copy all of it on each scan.
    m = p.find(log)
    why = m.explain(log)
    assert {"tokens", "guards", "readings", "route"} <= set(why)
    assert any(kind == "word" for kind, _ in why["tokens"])
    assert isinstance(why["route"], str) and why["route"]


def test_explain_reports_the_rung_that_answered_and_reads_the_declarations(tmp_path):
    # The rungs `trex scan --explain` names for the same two scans.
    card = "pay 4111 1111 1111 1111 now"
    assert trex.Pattern(r"\{card}").find(card).explain(card)["route"] == "a route, not the engine"
    sizes = "sizes 12 15 9 4000"
    assert trex.Pattern(r"\N{>+1}").find(sizes).explain(sizes)["route"] == "the set engine over a whole lex"
    with pytest.raises(TypeError):
        trex.Pattern(r"\{card}").find(card).explain(card, route="scan")
    # A pattern read under lib= is explained with its declarations, so a
    # declared shape is the kind of the token it lexed.
    lib = tmp_path / "ticket.trex"
    lib.write_text("shape ticket = `[A-Z]{2,4}-\\d{1,4}`\n", encoding="utf-8")
    ticket = "see AB-12 now"
    why = trex.Pattern(r"\{ticket}", lib=str(lib)).find(ticket).explain(ticket)
    assert why["tokens"] == [("ticket", "AB-12")]


def test_typed_tokens_bind_and_back_reference():
    p = trex.Pattern(r"<\W:t>.*</=t>")
    m = p.find("say <div>hi</div> now")
    assert m is not None
    assert (m.start, m.end) == (4, 17)
    assert m.span() == (4, 17)
    assert m.text == "<div>hi</div>"
    assert m.captures == {"t": "div"}
    assert m["t"] == "div" and m.group("t") == "div"
    assert m.capture_span("t") == (5, 8)
    assert p.capture_names() == ["t"]
    assert p.find("<div>hi</span>") is None
    assert p.is_match("<b>x</b>") and not p.is_match("<b>x</i>")
    assert repr(p) == 'Pattern("<\\\\W:t>.*</=t>")'
    assert repr(m) == "Match(start=4, end=17, text='<div>hi</div>')"


def test_str_offsets_are_characters_and_bytes_offsets_are_bytes():
    p = trex.Pattern(r"\N")
    s = "héllo 42 wörld 7"
    ms = p.scan(s)
    assert [(m.start, m.end, m.text) for m in ms] == [(6, 8, "42"), (15, 16, "7")]
    assert [(m.byte_start, m.byte_end) for m in ms] == [(7, 9), (17, 18)]
    assert all(s[m.start : m.end] == m.text for m in ms)
    bs = p.scan(s.encode())
    assert [(m.start, m.end, m.text) for m in bs] == [(7, 9, b"42"), (17, 18, b"7")]
    assert [m.byte_span() for m in bs] == [(7, 9), (17, 18)]
    bound = trex.Pattern(r"\W:w \N:n").find("naïve über 12")
    assert bound.captures == {"n": "12", "w": "über"}
    assert bound.capture_span("w") == (6, 10)
    assert bound.capture_byte_span("w") == (7, 12)


def test_iteration_rewrite_and_split():
    p = trex.Pattern(r"\E:e")
    text = "mail bob@x.com and amy@y.org now"
    it = p.find_iter(text)
    assert len(it) == 2
    assert next(it)["e"] == "bob@x.com"
    assert [m["e"] for m in it] == ["amy@y.org"]
    assert [m.text for m in p.captures_iter(text)] == ["bob@x.com", "amy@y.org"]
    assert p.captures(text).text == "bob@x.com"
    assert p.rewrite("[${e:domain}]", text) == "mail [x.com] and [y.org] now"
    assert p.rewrite_first("<x>", text) == "mail <x> and amy@y.org now"
    assert p.rewrite_n("<x>", text, 1) == p.rewrite_first("<x>", text)
    assert p.rewrite("<x>", text.encode()) == b"mail <x> and <x> now"
    punct = trex.Pattern(r"\P")
    assert punct.split("a, b; c") == ["a", " b", " c"]
    assert punct.splitn("a, b; c", 2) == ["a", " b; c"]
    assert punct.split(b"a, b") == [b"a", b" b"]


def test_a_callable_replacement_reads_the_match_and_its_typed_slices():
    p = trex.Pattern(r"\E:e")
    text = "mail bob@x.com and amy@y.org now"
    seen = []

    def repl(m):
        seen.append((m.start, m.end, m["e"], m["e:domain"], m["0:user"], m["1:upper"]))
        return m["e:user"].upper()

    assert p.rewrite(repl, text) == "mail BOB and AMY now"
    assert seen == [
        (5, 14, "bob@x.com", "x.com", "bob", "BOB@X.COM"),
        (19, 28, "amy@y.org", "y.org", "amy", "AMY@Y.ORG"),
    ]
    assert p.rewrite_first(lambda m: "<x>", text) == "mail <x> and amy@y.org now"
    assert p.rewrite_n(lambda m: m["e:domain"], text, 1) == "mail x.com and amy@y.org now"
    assert p.rewrite(lambda m: m["e:domain"], text.encode()) == b"mail x.com and y.org now"
    m = trex.Pattern(r"\W:w \I:ip").find("from 10.1.2.3")
    assert (m["ip:octet1-2"], m["0:last1"], m["1"], m["2:octet4"], m.group("w:upper")) == (
        "10.1",
        "3",
        "from",
        "3",
        "FROM",
    )
    assert trex.Pattern(r"\N").find(b"x 42")["0:first1"] == b"4"
    with pytest.raises(TypeError, match="must be a str"):
        p.rewrite(lambda m: 1, text)
    with pytest.raises(TypeError, match="must be bytes"):
        p.rewrite(lambda m: "s", text.encode())
    with pytest.raises(TypeError, match="template str or a callable"):
        p.rewrite(3, text)
    with pytest.raises(KeyError):
        p.find(text)["nope:domain"]
    with pytest.raises(ValueError, match="unknown accessor"):
        p.find(text)["e:bogus"]
    with pytest.raises(ValueError, match="the pattern saves only 1"):
        p.find(text)["2"]


def test_nested_and_repeated_captures():
    m = trex.Pattern(r'(\W:k "=" \N:v):pair').find("x = 1")
    assert (m["pair"], m["pair.k"], m["pair.v"], m["pair.k:upper"]) == ("x = 1", "x", "1", "X")
    assert m.captures == {"pair": "x = 1", "pair.k": "x", "pair.v": "1"}
    m = trex.Pattern(r'((\W:k "=" \N:v):pair ";")+').find("a = 1; b = 2;")
    assert m.captures["pair"] == ["a = 1", "b = 2"]
    assert m.captures["pair.k"] == ["a", "b"]
    assert (m["pair"], m["pair.k"], m["pair[0].k"], m["pair.v[1]"], m["pair[1]:upper"]) == (
        "b = 2",
        "b",
        "a",
        "2",
        "B = 2",
    )
    with pytest.raises(IndexError):
        m["pair[5]"]
    with pytest.raises(ValueError, match="has no index"):
        trex.Pattern(r"\W:w").find("x")["w[0]"]
    assert trex.Pattern(r"(\N:n)+").find(b"1 2 3").captures["n"] == [b"1", b"2", b"3"]


def test_a_group_that_took_no_part_is_none_and_one_that_matched_nothing_is_empty():
    # The first group of (a)|(b) takes no part in a match of b; the group of
    # (a*)b takes part and matches nothing.
    m = trex.Pattern("(a)|(b)", bytes=True).find("b")
    assert m.captures == {"1": None, "2": "b"}
    assert (m["1"], m.group("1"), m["1:upper"], m["2"]) == (None, None, None, "b")
    assert (m.capture_span("1"), m.capture_byte_span("1"), m.capture_span("2")) == (None, None, (0, 1))
    m = trex.Pattern("(a*)b", bytes=True).find(b"b")
    assert m.captures == {"1": b""}
    assert (m["1"], m.capture_span("1")) == (b"", (0, 0))
    # A token pattern's branch the match does not take, the same way, in a
    # scan and in a rule's finding.
    m = trex.Pattern(r"\W:k | \N:v").find("abc")
    assert m.captures == {"k": "abc", "v": None}
    assert (m["v"], m.value("v"), m.capture_span("v")) == (None, None, None)
    lib = trex.Library()
    lib.declare(r'rule either note "m" = \W:k | \N:v')
    (found,) = lib.check("abc")
    assert found.captures == {"k": "abc", "v": None}


def test_a_match_and_a_finding_list_their_registers_sorted_by_name():
    # The pattern writes its registers in an order that is not the order of
    # their names. A match's captures, and a finding's, list them sorted by
    # name, capitals ahead of small letters, on every scan, the order
    # PowerShell's Captures and Groups give; capture_names() gives the order
    # the pattern writes them in.
    p = trex.Pattern(r"\W:zeta \N:alpha \W:mid \N:Beta")
    text = "one 1 two 2\nthree 3 four 4\n"
    names = ["Beta", "alpha", "mid", "zeta"]
    assert p.capture_names() == ["zeta", "alpha", "mid", "Beta"]
    for _ in range(50):
        found = p.scan(text)
        assert [list(m.captures) for m in found] == [names, names]
    assert list(found[1].captures.values()) == ["4", "3", "four", "three"]
    assert json.dumps(found[0].captures) == '{"Beta": "2", "alpha": "1", "mid": "two", "zeta": "one"}'
    assert list(p.find(text.encode()).captures) == names
    lib = trex.Library()
    lib.declare(r'rule pair note "a pair" = \W:zeta \N:alpha')
    assert [list(f.captures) for f in lib.check(text)] == [["alpha", "zeta"]] * 4


def test_a_pattern_file_declares_what_a_pattern_reads(tmp_path):
    defs = tmp_path / "defs.trex"
    defs.write_text("let rhs = \\N | \\Q\nkind assign = \\W \"=\" \\{rhs}\n")
    p = trex.Pattern(r"\{assign}", lib=str(defs))
    text = 'let x = 1; name = "bob"'
    # A kind from a pattern fuses the tokens its pattern covers into one, so
    # the scan reports the whole assignment.
    assert [m.text for m in p.scan(text)] == ["x = 1", 'name = "bob"']
    assert p.is_match(text) and not p.is_match("nothing here")
    assert p.find(text).text == "x = 1"
    assert p.rewrite("<${0}>", text) == 'let <x = 1>; <name = "bob">'
    assert p.rewrite_first("<${0}>", text) == 'let <x = 1>; name = "bob"'
    assert p.split(text) == ["let ", "; ", ""]
    # A shaped pattern cuts on its own shaped scan rather than the library's
    # split, so it must keep the same limit contract: a limit of one leaves the
    # input whole, and a limit of none yields nothing at all.
    assert p.splitn(text, 2) == ["let ", '; name = "bob"']
    assert p.splitn(text, 1) == [text]
    assert p.splitn(text, 0) == []

    # A shape the lexer runs before its own recognizers, with a register
    # bound over it, and a list of files read in order.
    shapes = tmp_path / "shapes.trex"
    shapes.write_text("shape ticket = `[A-Z]{2,4}-\\d{1,4}`\n")
    t = trex.Pattern(r"\{ticket}:t", lib=[str(defs), str(shapes)])
    m = t.find("see AB-12 and XYZ-9 now")
    assert (m.text, m["t"], m.span()) == ("AB-12", "AB-12", (4, 9))
    assert t.rewrite("[${t}]", "see AB-12 now") == "see [AB-12] now"
    assert trex.parse(r"\{ticket}", lib=str(shapes)).is_match("AB-12")

    # A file of `let` lines alone declares nothing the lexer sees, but the
    # names it declares must still resolve.
    lets = tmp_path / "lets.trex"
    lets.write_text("let num = \\N\n")
    assert [m.text for m in trex.Pattern(r"\{num}", lib=str(lets)).scan("a 1 b 22")] == ["1", "22"]

    # A pattern naming what no file declares, and a file that is not one.
    with pytest.raises(ValueError, match="pattern error at byte"):
        trex.Pattern(r"\{nosuch}", lib=str(defs))
    with pytest.raises(ValueError):
        trex.Pattern(r"\N", lib=str(tmp_path / "missing.trex"))
    with pytest.raises(TypeError, match="pattern file's path"):
        trex.Pattern(r"\N", lib=3)


def test_typed_predicates_read_the_clock_set_here():
    trex.set_now(1_789_430_400)
    try:
        p = trex.Pattern(r"\T{age<24h}")
        got = [m.text for m in p.scan("at 2026-09-14T12:00:00Z and 2026-09-01T00:00:00Z")]
        assert got == ["2026-09-14T12:00:00Z"]
    finally:
        trex.set_now(None)
    assert [m.text for m in trex.Pattern(r"\N{>=100}").scan("5 50 500 5000")] == ["500", "5000"]
    assert trex.Pattern(r"\I{in:10.0.0.0/8}").find("from 192.168.1.1 to 10.4.5.6").text == "10.4.5.6"


def test_a_time_assertion_reads_the_stream_its_pattern_names(tmp_path):
    db = tmp_path / "db.log"
    db.write_text("2026-09-15 10:00:05 deadlock on orders\n", encoding="utf-8")
    app = "2026-09-15T08:00:01Z order 41\n2026-09-15T08:00:05Z order 42\n"

    # A quoted name reads a backslash as an escape, so the path is written
    # with forward slashes.
    def near(settings):
        return trex.Pattern('~within{1s}(@"' + db.as_posix() + '"' + settings + r': "deadlock") "order" \N')

    # Read at UTC the deadlock is two hours after both orders; read at the
    # zone the database writes, it is the second order's instant.
    assert [m.text for m in near("").scan(app)] == []
    assert [m.text for m in near("{zone=+02:00}").scan(app)] == ["order 42"]
    # Moved two hours earlier by a duration, the UTC reading meets it too.
    assert [m.text for m in near("{offset=-2h}").scan(app)] == ["order 42"]
    with pytest.raises(ValueError, match="after `@`"):
        trex.Pattern(r'~within{1s}(db: "deadlock") \N')
    with pytest.raises(ValueError, match="neither a duration"):
        near("{offset=soon}")
    with pytest.raises(ValueError, match="cannot read the stream"):
        trex.Pattern('~within{1s}(@"' + (tmp_path / "missing.log").as_posix() + r'": "deadlock") \N')


def test_a_number_in_any_notation_is_one_token_read_by_its_value():
    text = "a 1e3 b 0x3e8 c 50 d 1_000 e 2.5e-4 f 6.02e23 g 0b1010 h 0x1.8p+7"
    assert [m.text for m in trex.Pattern(r"\N{>100}").scan(text)] == ["1e3", "0x3e8", "1_000", "6.02e23", "0x1.8p+7"]
    assert trex.Pattern(r"\N:n").find("x 0x3e8").value("n") == 1000
    assert trex.Pattern(r"\N:n").find("x 2.5e-4").value("n") == Decimal("0.00025")
    assert trex.Pattern(r"\N:n").find("x 0x1.8p-1").value("n") == Decimal("0.75")
    assert trex.Pattern(r"\N:n").find("x 1e22").value("n") == Decimal(10) ** 22
    # A comma separates, and a letter right after a form leaves only the digits as the number.
    assert [t.text for t in trex.tokens("1,000 1e3a")] == ["1", ",", "000", "1", "e3a"]


def test_a_quoted_text_of_several_tokens_matches_as_written():
    text = "x = 5, y  = 6 -> z"
    assert [m.text for m in trex.Pattern('"->"').scan(text)] == ["->"]
    # One space in the quotes is exactly one space of the text.
    assert [m.start for m in trex.Pattern('" = "').scan(text)] == [1]
    assert [m.start for m in trex.Pattern('\\W "=" \\N').scan(text)] == [0, 7]
    m = trex.Pattern('"x = ":left \\N:right').find(text)
    assert (m.text, m["left"], m["right"]) == ("x = 5", "x = ", "5")
    assert [m.text for m in trex.Pattern('["->" "="]').scan(text)] == ["=", "=", "->"]
    assert trex.Pattern('"x = "').rewrite("x: ", text) == "x: 5, y  = 6 -> z"
    assert [(i, m.text) for i, m in trex.PatternSet(['"->"', '"x = "']).scan(text)] == [(1, "x = "), (0, "->")]
    with pytest.raises(ValueError, match="takes no ~ with a number"):
        trex.Pattern('"disk full"~1')
    # A text that is no pattern of either kind is one in quotes, as escape writes it.
    with pytest.raises(ValueError, match='To find this text itself, put it in quotes: "{{ user }}"'):
        trex.Pattern("{{ user }}")
    assert trex.escape('say "hi" \\o') == '"say \\"hi\\" \\\\o"'
    assert trex.Pattern(trex.escape("{{ user }}")).find("hello {{ user }}").text == "{{ user }}"


def test_the_date_order_decides_a_slash_date_both_readings_hold():
    p = trex.Pattern(r"\T:t")
    fields = "${t:year}-${t:month}-${t:day}"
    try:
        assert p.rewrite(fields, "03/04/2026") == "2026-04-03"
        trex.set_date_order("mdy")
        assert p.rewrite(fields, "03/04/2026") == "2026-03-04"
        assert p.rewrite(fields, "15/09/2026") == "2026-09-15"
        with pytest.raises(ValueError, match="'dmy' or 'mdy'"):
            trex.set_date_order("ymd")
    finally:
        trex.set_date_order("dmy")


def test_the_lattice_memory_takes_a_size_a_fraction_or_bytes_and_leaves_matches_alone():
    p = trex.Pattern(r"\N")
    text = "a 1 b 22 c 333"
    try:
        for memory in ("2GB", "4GiB", "512MiB", "1/16", "0", 1 << 30, 0):
            trex.set_lattice_memory(memory)
            assert [m.text for m in p.scan(text)] == ["1", "22", "333"]
        for bad in ("4G", "1/0", "lots"):
            with pytest.raises(ValueError, match="1/16"):
                trex.set_lattice_memory(bad)
        with pytest.raises(ValueError, match="whole count"):
            trex.set_lattice_memory(-1)
        with pytest.raises(TypeError, match="2GB"):
            trex.set_lattice_memory(2.5)
    finally:
        trex.set_lattice_memory("1/16")


def test_every_way_of_running_a_scan_finds_the_same_matches():
    p = trex.Pattern(r"\W:k \N:v")
    text = "a 1 b 22 c 333 " * 50
    plain = [(m.start, m.text) for m in p.scan(text)]
    assert len(plain) == 150
    for way in ({"backend": "cpu"}, {"backend": "gpu"}, {"dual_grain": True}, {"chunk_size": 7}):
        assert [(m.start, m.text) for m in p.scan(text, **way)] == plain, way
        assert [(m.start, m.text) for m in p.find_iter(text, **way)] == plain, way
        assert p.rewrite("<${v}>", text, **way) == p.rewrite("<${v}>", text), way
        assert p.rewrite(lambda m: m["v"] * 2, text, **way) == p.rewrite(lambda m: m["v"] * 2, text), way
    with pytest.raises(ValueError, match="give one"):
        p.scan(text, dual_grain=True, chunk_size=4)
    with pytest.raises(ValueError, match="1 or more"):
        p.scan(text, chunk_size=0)
    with pytest.raises(ValueError, match="'auto', 'cpu' or 'gpu'"):
        p.scan(text, backend="tpu")


def test_scan_stats_read_the_last_scan_on_this_thread():
    p = trex.Pattern(r"\W \N")
    text = "a 1\nb 22 c 3\nnone here\nd 4\n"
    assert len(p.scan(text)) == 4
    s = trex.scan_stats()
    assert (s.matches, s.matched_lines, s.files_with_matches, s.files_searched, s.bytes_searched) == (4, 3, 1, 1, 27)
    assert s.routes and all(r.inputs >= 1 for r in s.routes)
    assert s.searching.total_seconds() >= s.matching.total_seconds() >= 0
    assert [m.text for m in p.scan(text, lines="2..2")] == ["b 22", "c 3"]
    s = trex.scan_stats()
    assert (s.matches, s.matched_lines, s.bytes_searched) == (2, 1, 9)


def test_scan_stats_count_each_line_the_matches_touch_once():
    def touched(text, matches):
        """The lines the matches touch, counted from the text: a match touches every line from
        the one it starts on to the one holding its last byte, and the end of a text that ends
        at a line feed is on no line."""
        data = text.encode()
        lines = data.count(b"\n") + (1 if data and not data.endswith(b"\n") else 0)
        seen = set()
        for m in matches:
            last = max(m.byte_end - 1, m.byte_start)
            seen.update(range(data.count(b"\n", 0, m.byte_start), data.count(b"\n", 0, last) + 1))
        return len({line for line in seen if line < lines})

    cases = [
        (r"\W \N", ""),
        (r"\W \N", "no number here\n"),
        (r"\W \N", "a 1\nb 2\n"),
        (r"\W \N", "a 1\nb 2"),
        (r"\W \N", "a 1 b 2 c 3\n\nd 4"),
        (r"\W \N", "é 1\r\nö 2\r\n\r\nü 3"),
        (r"\W\B(.*)", "call(a,\nb)\nnext(c)\n"),
        (r"\W\B(.*)", "call(a,\n\n\nb) tail(c,\nd)"),
        (r"\W\B(.*)", "x\ncall(a,\nb)"),
        (r"\N", "\n".join(str(i) for i in range(500))),
        (r"\N", "\n\n".join(f"{i} {i}" for i in range(300)) + "\n"),
    ]
    for source, text in cases:
        for given in (text, text.encode(), trex.Input(text)):
            found = trex.Pattern(source).scan(given)
            s = trex.scan_stats()
            assert (s.matches, s.matched_lines) == (len(found), touched(text, found)), (source, text[:40])
    # A match that runs over lines touches each of them, and a line two matches share is one line.
    assert len(trex.Pattern(r"\W\B(.*)").scan("call(a,\nb)\nnext(c)\n")) == 2
    assert trex.scan_stats().matched_lines == 3
    assert len(trex.Pattern(r"\W \N").scan("a 1 b 2 c 3\n\nd 4")) == 4
    assert trex.scan_stats().matched_lines == 2
    # A window's matches are counted at the lines of the whole text.
    assert len(trex.Pattern(r"\W\B(.*)").scan("x 1\ncall(a,\nb)\nnext(c)\n", lines="2..3")) == 1
    assert trex.scan_stats().matched_lines == 2


PLACED = "é\U0001f600 alpha 12\nbeta 345\n"


def test_a_match_knows_where_it_is():
    p = trex.Pattern(r"\W:w \N:n")
    first, second = p.scan(PLACED)
    assert (first.line, first.column, first.start, first.byte_start) == (1, 4, 3, 7)
    assert (second.line, second.column, second.start) == (2, 1, 12)
    assert (first.path, first.pattern) == (None, None)
    assert (first.kind("w"), first.kind("n")) == ("word", "number")
    with pytest.raises(KeyError):
        first.kind("nope")
    # A match found in a part of the input is reported at its position in the whole input.
    (tail,) = p.scan(PLACED, tail=1)
    assert (tail.line, tail.column, tail.start) == (2, 1, 12)
    # A set's match names its member.
    s = trex.PatternSet([r"\W", r"\N"])
    assert [(i, m.pattern) for i, m in s.scan("alpha 12")] == [(0, "0"), (1, "1")]


def test_match_format_renders_a_report_template():
    p = trex.Pattern(r"\W:w \N:n")
    first, second = p.scan(PLACED)
    # Offsets count the units the input is indexed by: characters of a str.
    assert first.format("${line}:${col} ${w}=${n} at ${start}..${end}", PLACED) == "1:4 alpha=12 at 3..11"
    assert PLACED[3:11] == first.text
    assert second.format("${line}:${col} ${w:upper} ${0}", PLACED) == "2:1 BETA beta 345"
    # Bytes of bytes.
    data = PLACED.encode()
    assert p.scan(data)[0].format("${start}..${end} ${0}", data) == "7..15 alpha 12"
    # An axis reads what Match.explain reads.
    assert first.format("${0} kinds=${@kind}", PLACED) == "alpha 12 kinds=word, number"
    s = trex.PatternSet([r"\W", r"\N"])
    assert [m.format("${pattern}:${0}", "alpha 12") for _, m in s.scan("alpha 12")] == ["0:alpha", "1:12"]
    with pytest.raises(ValueError, match="template error"):
        first.format("${nope}", PLACED)
    with pytest.raises(ValueError, match="give the text it was found in"):
        second.format("${0}", "short")


GREP = "a 1\nb\nc 2 3\nd\ne\nf 4\n"


def test_grep_gives_the_lines_matches_start_on_with_their_context():
    p = trex.Pattern(r"\N")
    lines = list(p.grep(GREP))
    assert [(l.number, l.text, l.is_match, [m.text for m in l.matches]) for l in lines] == [
        (1, "a 1", True, ["1"]),
        (3, "c 2 3", True, ["2", "3"]),
        (6, "f 4", True, ["4"]),
    ]
    assert (lines[1].path, lines[1].matches[1].line, lines[1].matches[1].path) == (None, 3, None)
    assert [(l.number, l.is_match) for l in p.grep(GREP, context=1)] == [
        (1, True),
        (2, False),
        (3, True),
        (4, False),
        (5, False),
        (6, True),
    ]
    # max_count counts matches, so the third line keeps one of its two.
    capped = list(p.grep(GREP, after=1, max_count=2))
    assert [(l.number, l.is_match, len(l.matches)) for l in capped] == [(1, True, 1), (2, False, 0), (3, True, 1), (4, False, 0)]
    # Matches are reported at the input's own offsets, in its units.
    assert [(l.number, m.start, m.column) for l in p.grep(PLACED) for m in l.matches] == [(1, 9, 10), (2, 17, 6)]
    assert [l.text for l in p.grep(b"a 1\nb\n")] == [b"a 1"]


def test_grep_inverts_and_keeps_matches_covering_their_line():
    p = trex.Pattern(r"\N")
    assert [(l.number, l.text, l.is_match, l.matches) for l in p.grep(GREP, invert=True)] == [
        (2, "b", True, []),
        (4, "d", True, []),
        (5, "e", True, []),
    ]
    assert [(l.number, l.is_match) for l in p.grep(GREP, invert=True, before=1, max_count=1)] == [(1, False), (2, True)]
    assert [l.text for l in trex.Pattern(r"\W").grep("alpha\nbeta gamma\n", whole_line=True)] == ["alpha"]


def test_grep_carries_the_construct_a_line_is_in():
    body = "header line\nfn outer(a) {\n  let v = inner(a, 42);\n  return 99;\n}\ntrailer line\n"
    p = trex.Pattern(r"\N{99..99}")
    assert [(l.number, l.is_match) for l in p.grep(body, context="block")] == [(2, False), (3, False), (4, True), (5, False)]
    assert [(l.number, l.is_match) for l in p.grep(body, before="block", after=1)] == [
        (2, False),
        (3, False),
        (4, True),
        (5, False),
    ]
    with pytest.raises(ValueError, match="names one unit"):
        p.grep(body, before="block", after="paragraph")
    with pytest.raises(ValueError, match="no record="):
        p.grep(body, context="record")
    with pytest.raises(ValueError, match="a count or a record unit"):
        p.grep(body, context="nonsense")
    with pytest.raises(TypeError, match="one of them"):
        p.grep()


def _container_log():
    """A banner line, then thirty stamped entries, every seventh with two
    trace lines under its stamped line: 41 lines in 31 records, and a 42
    only in the last line of each of the five traced entries."""
    lines = ["=== container log ==="]
    for i in range(30):
        lines.append(f"2015-10-17 16:52:{i // 3:02},{(i % 3) * 300:03} INFO [main] Task {i} started")
        if i % 7 == 0:
            lines.append("java.io.IOException: retry")
            lines.append("\tat org.example.Task.run(Task.java:42)")
    return "\n".join(lines) + "\n"


CONTAINER_LOG = _container_log()


def test_grep_selects_a_logs_entries_whole_where_they_run_several_lines():
    p = trex.Pattern(r"\N{42..42}")
    # A match selects every line of its entry.
    selected = [(l.number, l.is_match, len(l.matches)) for l in p.grep(CONTAINER_LOG)]
    assert selected[:3] == [(2, True, 0), (3, True, 0), (4, True, 1)]
    assert len(selected) == 15
    # The context is counted in entries.
    around = [(l.number, l.is_match) for l in p.grep(CONTAINER_LOG, context=1)]
    assert around[:5] == [(1, False), (2, True), (3, True), (4, True), (5, False)]
    # Inverted, the entries no match touches, every line of each.
    untouched = [l.number for l in p.grep(CONTAINER_LOG, invert=True)]
    assert len(untouched) == 26
    assert 2 not in untouched and 3 not in untouched
    # record="line" keeps the lines, as --record line does.
    assert [l.number for l in p.grep(CONTAINER_LOG, record="line")] == [4, 13, 22, 31, 40]
    assert len(list(p.grep(CONTAINER_LOG, record="line", invert=True))) == 36
    # A window counts lines, and entries where record="entry" names them.
    assert list(p.grep(CONTAINER_LOG, head=2)) == []
    assert [l.number for l in p.grep(CONTAINER_LOG, head=2, record="entry") if l.matches] == [4]
    # Text that does not read as a log keeps its lines.
    assert [(l.number, l.is_match) for l in trex.Pattern(r"\N").grep(GREP)] == [(1, True), (3, True), (6, True)]


def test_grep_reads_files_one_at_a_time_and_counts_them(tmp_path):
    (tmp_path / "a.log").write_bytes(b"x 1\ny\n")
    (tmp_path / "b.log").write_bytes(b"z\nw 22\n")
    p = trex.Pattern(r"\N")
    lines = list(p.grep(path=tmp_path))
    assert [(os.path.basename(l.path), l.number, l.text, l.matches[0].path == l.path) for l in lines] == [
        ("a.log", 1, "x 1", True),
        ("b.log", 2, "w 22", True),
    ]
    s = trex.scan_stats()
    assert (s.files_searched, s.files_with_matches, s.matches, s.matched_lines) == (2, 2, 2, 2)
    # A tail is reported at its position in the file.
    (tail,) = p.grep(path=tmp_path / "b.log", tail=1)
    assert (tail.number, tail.matches[0].line, tail.matches[0].start, tail.matches[0].byte_start) == (2, 2, 4, 4)
    assert trex.scan_stats().files_searched == 1
    # A file holding a NUL byte named alone is refused; walked, it is passed over.
    (tmp_path / "c.bin").write_bytes(b"v 3\x00\n")
    with pytest.raises(ValueError, match="binary=True reads it"):
        list(p.grep(path=tmp_path / "c.bin"))
    assert [l.text for l in p.grep(path=tmp_path / "c.bin", binary=True)] == ["v 3\x00"]
    assert len(list(p.grep(path=tmp_path))) == 2
    with pytest.raises(ValueError, match="not a directory"):
        p.grep("text", hidden=True)


QUERIED = "error disk full\nerror net down\ndisk ok\nall well\n"


def test_query_keeps_the_records_holding_its_patterns(tmp_path):
    both = ['"error"', '"disk"']
    assert [(r.line, r.text, r.patterns) for r in trex.query(both, QUERIED, require="all")] == [
        (1, "error disk full", ['"error"', '"disk"'])
    ]
    # With no rule asked, a record contains at least one, as the command line reads it.
    assert [r.line for r in trex.query(both, QUERIED)] == [1, 2, 3]
    assert [r.line for r in trex.query(both, QUERIED, require="none")] == [4]
    assert [r.line for r in trex.query(['"error"', '"disk"', '"full"'], QUERIED, at_least=2)] == [1]
    assert [r.line for r in trex.query(trex.Pattern('"error"'), QUERIED, exclude='"net"')] == [1]
    assert [r.line for r in trex.query('"disk"', QUERIED, max_count=1)] == [1]
    # A record of another unit, or from one match of a pattern to the next.
    assert [r.text for r in trex.query(['"error"', '"b"'], "a error\nb\n\nc disk\n", record="paragraph")] == ["a error\nb"]
    starts = "start one\nERROR here\nstart two\nfine\n"
    assert [r.text for r in trex.query('"ERROR"', starts, record_start='"start"')] == ["start one\nERROR here\n"]
    # Offsets count the input's units.
    (r,) = trex.query('"x"', "é\nx y\nz\n")
    assert (r.line, r.start, r.end, r.byte_start, r.byte_end, r.text) == (2, 2, 5, 3, 6, "x y")
    assert trex.query('"x"', "é\nx y\n".encode())[0].text == b"x y"
    (tmp_path / "app.log").write_bytes(QUERIED.encode())
    found = trex.query(both, path=tmp_path / "app.log", require="all")
    assert [(r.path, r.line) for r in found] == [(str(tmp_path / "app.log"), 1)]
    assert trex.query(both, QUERIED)[0].to_dict()["patterns"] == ['"error"', '"disk"']
    with pytest.raises(ValueError, match="'all', 'any' or 'none'"):
        trex.query(both, QUERIED, require="some")
    with pytest.raises(ValueError, match="two rules"):
        trex.query(both, QUERIED, require="all", at_least=1)
    with pytest.raises(ValueError, match="give one"):
        trex.query(both, QUERIED, record="paragraph", record_start='"x"')
    with pytest.raises(TypeError, match="one of them"):
        trex.query(both)


STANZAS = b"job alpha\nstatus ok\ntook 12s\n\njob bravo\nstatus ok\ntook 30s\n\njob delta\nstatus failed\ntook 4s\n"


def test_templates_mark_what_another_input_lacks(tmp_path):
    app = tmp_path / "app.log"
    app.write_bytes(b"user bob logged in\nuser amy logged in\ndisk sda ok\ndisk sdb ok\nquota 90 exceeded\n")
    other = tmp_path / "other.log"
    other.write_bytes(b"user carl logged in\nuser dana logged in\nuser eve logged in\ndisk sda ok\n")
    # The other log's template has a slot where `user <word> logged in` does,
    # has seen only `sda` beside `disk`, and has nothing like the quota line.
    ts = trex.templates(path=app, against=other)
    assert [(t["readable"], t["count"], t["novel"]) for t in ts] == [
        ("disk <word> ok", 2, True),
        ("user <word> logged in", 2, False),
        ("quota 90 exceeded", 1, True),
    ]
    assert trex.templates(path=app, against=other.read_bytes()) == ts
    assert trex.templates(app.read_text(), against=[other]) == ts
    novel = trex.templates(path=app, against=other, novel=True)
    assert [t["readable"] for t in novel] == ["disk <word> ok", "quota 90 exceeded"]
    assert all(t["covered"] == 5 for t in novel), "the total is the same whatever a filter keeps"
    assert all(t["novel"] is None for t in trex.templates(path=app))
    assert [t["readable"] for t in trex.templates(path=app, rare=True, cut="2")] == ["quota 90 exceeded"]
    with pytest.raises(ValueError, match="against= names none"):
        trex.templates(path=app, novel=True)
    with pytest.raises(ValueError, match="cut="):
        trex.templates(path=app, cut="five")


def test_templates_mine_records_of_a_unit_across_files(tmp_path):
    (tmp_path / "stanzas.log").write_bytes(STANZAS)
    stanzas = tmp_path / "stanzas.log"
    # By line the stanzas are three shapes; by paragraph they are one, whose
    # template spans the three lines of each record.
    assert [(t["count"], t["readable"]) for t in trex.templates(path=stanzas)] == [
        (6, "<word> <word>"),
        (3, "took <duration>"),
    ]
    whole = "job <word>\nstatus <word>\ntook <duration>"
    by_paragraph = trex.templates(path=stanzas, record="paragraph")
    assert [(t["count"], t["records"], t["readable"]) for t in by_paragraph] == [(3, [0, 1, 2], whole)]
    assert [t["readable"] for t in trex.templates(path=stanzas, record_start='"job"')] == [whole]
    lib = trex.Library()
    lib.declare('let opener = "job"')
    assert [t["readable"] for t in trex.templates(path=stanzas, record_start=r"\{opener}", lib=lib)] == [whole]
    # A window counts records of the unit mined, in each input.
    assert [t["count"] for t in trex.templates(path=stanzas, record="paragraph", head=2)] == [2]
    assert [t["count"] for t in trex.templates(STANZAS, record="paragraph", tail=1)] == [1]
    # Several files are one stream, as a directory of them is.
    (tmp_path / "more.log").write_bytes(b"job echo\nstatus ok\ntook 1s\n\n")
    assert [t["count"] for t in trex.templates(path=tmp_path, record="paragraph")] == [4]
    with pytest.raises(ValueError, match="give one"):
        trex.templates(STANZAS, record="paragraph", record_start='"job"')
    with pytest.raises(ValueError, match="neither names one"):
        trex.templates(STANZAS, hidden=True)
    with pytest.raises(TypeError, match="one of them"):
        trex.templates()


def test_templates_name_the_tokens_a_library_declares():
    log = "OPS-1203 opened for anna\nOPS-1204 opened for ben\n"
    assert [t["readable"] for t in trex.templates(log)] == ["OPS-<number> opened for <word>"]
    lib = trex.Library()
    lib.shape("ticket", r"OPS-\d{1,6}")
    (form,) = trex.templates(log, lib=lib)
    assert (form["count"], form["readable"]) == (2, "<ticket> opened for <word>")
    # The pattern finds the lines under the same library.
    assert form["pattern"] == r'\{ticket} "opened" "for" \W'
    assert len(trex.Pattern(form["pattern"], lib=lib).scan(log)) == 2


def test_templates_refuse_a_binary_file_named_alone(tmp_path):
    blob = tmp_path / "blob.log"
    blob.write_bytes(b"user bob logged in\x00\n")
    with pytest.raises(ValueError, match="binary=True reads it"):
        trex.templates(path=blob)
    with pytest.raises(ValueError, match="binary=True reads it"):
        trex.templates("user amy logged in\n", against=blob)
    assert [t["count"] for t in trex.templates(path=blob, binary=True)] == [1]
    # One found by a walk is passed over.
    (tmp_path / "app.log").write_bytes(b"user amy logged in\n")
    assert [t["count"] for t in trex.templates(path=tmp_path)] == [1]


def test_offsets_written_by_a_template_count_the_input_s_units():
    lib = trex.Library()
    lib.declare('rule placed note "at ${start}..${end}" = "alpha"')
    (found,) = lib.check(PLACED)
    assert (found.message, found.format("${start}..${end}")) == ("at 3..8", "3..8")
    (found,) = lib.check(PLACED.encode())
    assert (found.message, found.format("${start}")) == ("at 7..12", "7")
    p = trex.Pattern(r"\W:w \N")
    assert dict(p.count_by("${start}", PLACED)) == {"3": 1, "12": 1}
    assert dict(p.count_by("${start}", PLACED.encode())) == {"7": 1, "16": 1}
    assert p.count_by("${start}", PLACED, lines="2..") == [("12", 1)]


def test_pattern_sets_and_streams(tmp_path):
    s = trex.PatternSet([r"\E", trex.Pattern(r"\I"), r"\U"])
    text = "from 10.0.0.1 to bob@x.com"
    assert len(s) == 3
    assert s.names == ["0", "1", "2"]
    assert s.matches(text) == [0, 1]
    assert s.is_match(text) and not s.is_match("nothing here")
    assert [(i, m.text) for i, m in s.matches_with_spans(text)] == [(0, "bob@x.com"), (1, "10.0.0.1")]
    assert s.matches_at(text, 14) == [0]
    assert [(i, m.text) for i, m in s.scan("10.0.0.1 and 10.0.0.2 mail bob@x.com")] == [
        (1, "10.0.0.1"),
        (1, "10.0.0.2"),
        (0, "bob@x.com"),
    ]
    rules = tmp_path / "rules.trex"
    rules.write_text("let host = \\I:addr\nlet mail = \\E:e\n\\N{>=100}\n")
    f = trex.PatternSet.from_file(str(rules))
    assert f.names == ["host", "mail", "3"]
    got = [(f.names[i], m.text, m.captures) for i, m in f.scan("from 10.0.0.1 at 500 to bob@x.com")]
    assert got == [
        ("host", "10.0.0.1", {"addr": "10.0.0.1"}),
        ("3", "500", {}),
        ("mail", "bob@x.com", {"e": "bob@x.com"}),
    ]
    assert f.scan("at 500")[0][1]["0"] == "500"
    bad = tmp_path / "bad.trex"
    bad.write_text("let host = \\I\n\\N{>x}\n")
    with pytest.raises(ValueError, match="line 2: pattern error"):
        trex.PatternSet.from_file(str(bad))
    st = trex.StreamScanner(trex.Pattern(r"\N"))
    got = st.push(b"one 1 two 2\nthree 3 fo")
    got += st.push(b"ur 4\n")
    got += st.finish()
    assert got == [(4, 5), (10, 11), (18, 19), (25, 26)]
    with pytest.raises(ValueError):
        st.push(b"more")
    st = trex.StreamScanner(f)
    got = st.push(b"from 10.0.0.1\n") + st.push(b"to bob@x.com\n") + st.finish()
    assert got == [(0, 5, 13), (1, 17, 26)]
    with pytest.raises(TypeError, match="a Pattern or a PatternSet"):
        trex.StreamScanner(r"\N")


FIVE = "one 1\ntwo 2\nthree 3\nfour 4\nfive 5\n"


def test_head_tail_and_lines_read_a_part_of_an_input(tmp_path):
    assert trex.head(2, FIVE) == "one 1\ntwo 2\n"
    assert trex.tail(2, FIVE) == "four 4\nfive 5\n"
    assert trex.lines("2..3", FIVE) == "two 2\nthree 3\n"
    assert trex.tail(1, FIVE.encode()) == b"five 5\n"
    f = tmp_path / "f.txt"
    f.write_bytes(FIVE.encode())
    assert trex.tail(2, path=str(f)) == "four 4\nfive 5\n"
    assert trex.head(1, path=str(f)) == "one 1\n"
    assert trex.lines("4..", path=str(f)) == "four 4\nfive 5\n"
    assert trex.head(1, "a one\na two\n\nb one\n", record="paragraph") == "a one\na two\n"
    with pytest.raises(TypeError, match="one of them"):
        trex.head(1)
    with pytest.raises(ValueError, match="after its end"):
        trex.lines("3..2", FIVE)


def leaves(paths):
    return [p.replace("\\", "/").rsplit("/", 1)[-1] for p in paths]


def test_files_lists_what_a_scan_reads(tmp_path, monkeypatch):
    tree = tmp_path / "tree"
    tree.mkdir()
    (tree / "a.log").write_text("from 10.0.0.1\n")
    (tree / "b.txt").write_text("alpha 1\n")
    (tree / "c.rs").write_text("fn main() {}\n")
    (tree / "d.bin").write_bytes(b"ab\0cd\n")
    (tree / ".hidden").write_text("x\n")
    monkeypatch.chdir(tmp_path)
    assert leaves(trex.files("tree")) == ["a.log", "b.txt", "c.rs"]
    assert leaves(trex.files("tree", binary=True)) == ["a.log", "b.txt", "c.rs", "d.bin"]
    assert leaves(trex.files("tree", hidden=True)) == [".hidden", "a.log", "b.txt", "c.rs"]
    assert leaves(trex.files(["tree/c.rs", "tree/a.log"])) == ["c.rs", "a.log"]
    assert leaves(trex.files(["tree/d.bin", "tree/a.log"])) == ["a.log"]
    assert leaves(trex.files("tree", globs=["*.rs"])) == ["c.rs"]
    assert leaves(trex.files("tree", globs=["!*.rs"])) == ["a.log", "b.txt"]
    assert leaves(trex.files("tree", types=["rust"])) == ["c.rs"]
    assert leaves(trex.files("tree", types_not=["rust"])) == ["a.log", "b.txt"]
    assert leaves(trex.files("tree", sort="path", reverse=True)) == ["c.rs", "b.txt", "a.log"]
    assert leaves(trex.files()) == ["a.log", "b.txt", "c.rs"]
    with pytest.raises(ValueError, match="sort by"):
        trex.files("tree", sort="size")
    with pytest.raises(ValueError, match="give sort="):
        trex.files("tree", reverse=True)
    with pytest.raises(ValueError, match="not a texture"):
        trex.files("tree", texture=["tabular"])
    with pytest.raises(ValueError, match="unrecognized file type"):
        trex.files("tree", types=["bogus"])
    with pytest.raises(OSError, match="missing"):
        trex.files("missing")


def test_an_archive_is_walked_as_a_directory_is(tmp_path, monkeypatch):
    import zipfile

    tree = tmp_path / "tree"
    tree.mkdir()
    with zipfile.ZipFile(tree / "bundle.zip", "w", zipfile.ZIP_DEFLATED) as packed:
        packed.writestr("docs/a.txt", "alpha 10\nbeta 20\n")
        packed.writestr("b.txt", "gamma 300\n")
    (tree / "plain.log").write_text("delta 4000\n")
    monkeypatch.chdir(tmp_path)

    def slashed(names):
        return [name.replace("\\", "/") for name in names]

    assert slashed(trex.files("tree")) == ["tree/bundle.zip/docs/a.txt", "tree/bundle.zip/b.txt", "tree/plain.log"]
    # Kept whole, the archive is binary, so the listing drops it unless asked.
    assert slashed(trex.files("tree", no_open=True)) == ["tree/plain.log"]
    assert slashed(trex.files("tree", no_open=True, binary=True)) == ["tree/bundle.zip", "tree/plain.log"]
    found = sorted((line.path.replace("\\", "/"), line.number, line.text) for line in trex.Pattern(r"\N{>=20}").grep(path="tree"))
    assert found == [("tree/bundle.zip/b.txt", 1, "gamma 300"), ("tree/bundle.zip/docs/a.txt", 2, "beta 20"), ("tree/plain.log", 1, "delta 4000")]
    assert "docs/a.txt" in trex.Pattern(r"\N{>=20}").diff("X", "tree")
    with pytest.raises(OSError, match="a member of an archive is read, not written"):
        trex.Pattern(r"\N{>=20}").rewrite_file("X", "tree")
    assert (tree / "plain.log").read_text() == "delta X\n"


ROWS ="id,host,bytes,ms\n1,alpha,1024,12\n2,beta,2048,19\n3,gamma,4096,31\n4,delta,8192,44\n5,epsilon,16384,57\n6,zeta,32768,73\n"
PROSE = (
    "The walk reports what it found rather than what it was asked for. A filter that\n"
    "silently drops a file reads exactly the same as a directory that never held one, and\n"
    "the reader cannot tell the two apart afterwards.\n"
)


def test_texture_names_what_text_reads_as_mostly(tmp_path, monkeypatch):
    assert trex.texture(ROWS) == ("table", 7)
    assert trex.texture(ROWS.encode()) == ("table", 7)
    assert trex.texture(PROSE) == ("prose", 0)
    assert trex.texture("") is None
    (tmp_path / "rows.csv").write_text(ROWS)
    (tmp_path / "prose.md").write_text(PROSE)
    assert trex.texture(path=str(tmp_path / "rows.csv")) == ("table", 7)
    monkeypatch.chdir(tmp_path)
    assert leaves(trex.files(".", texture=["table"])) == ["rows.csv"]
    assert leaves(trex.files(".", texture_not=["table"])) == ["prose.md"]
    with pytest.raises(TypeError, match="one of them"):
        trex.texture()


def test_read_decodes_a_file_as_a_scan_reads_it(tmp_path):
    f = tmp_path / "wide.txt"
    f.write_bytes(b"\xff\xfe" + "café 42\n".encode("utf-16-le"))
    assert trex.read(str(f)) == "café 42\n"
    assert trex.Pattern(r"\N").find(trex.read(str(f))).text == "42"
    latin = tmp_path / "latin.txt"
    latin.write_bytes(b"caf\xe9\n")
    with pytest.raises(ValueError, match="not UTF-8"):
        trex.read(str(latin))
    with pytest.raises(OSError):
        trex.read(str(tmp_path / "missing.txt"))


def test_a_file_rewrite_diffs_or_writes_in_the_file_s_encoding(tmp_path):
    p = trex.Pattern('"legacy_call"')
    f = tmp_path / "notes.md"
    f.write_bytes(b"\xff\xfe" + "see legacy_call here\n".encode("utf-16-le"))
    shown = str(f)
    assert p.diff("current_call", shown) == (
        f"--- {shown}\n+++ {shown}\n@@ -1,1 +1,1 @@\n-see legacy_call here\n+see current_call here\n"
    )
    assert p.diff(lambda m: m.text.upper(), shown).endswith("+see LEGACY_CALL here\n")
    assert p.rewrite_file("current_call", shown) == 1
    assert f.read_bytes() == b"\xff\xfe" + "see current_call here\n".encode("utf-16-le")
    assert p.diff("current_call", shown) == ""
    assert p.rewrite_file("current_call", shown) == 0
    binary = tmp_path / "b.bin"
    binary.write_bytes(b"legacy_call\0")
    with pytest.raises(ValueError, match="binary"):
        p.diff("current_call", str(binary))
    with pytest.raises(ValueError, match="binary"):
        p.rewrite_file("current_call", str(binary))
    with pytest.raises(TypeError, match="template str or a callable"):
        p.rewrite_file(3, shown)


def test_file_edits_walk_a_tree_with_a_count_a_window_and_a_backend(tmp_path):
    (tmp_path / "a.log").write_bytes(b"a 1\nb 22\n")
    (tmp_path / "b.log").write_bytes(b"c 333\n")
    a, b = str(tmp_path / "a.log"), str(tmp_path / "b.log")
    p = trex.Pattern(r"\N")
    diff = p.diff("#", tmp_path)
    assert f"--- {a}\n" in diff and f"--- {b}\n" in diff and diff.index(a) < diff.index(b), diff
    assert "+a #\n" in diff and "+b #\n" in diff and "+c #\n" in diff, diff
    one = p.diff("#", [a, b], max_count=1)
    assert "+a #\n" in one and "+b #" not in one and "+c #\n" in one, one
    tailed = p.diff("#", a, tail=1)
    assert "+b #\n" in tailed and "+a #" not in tailed, tailed
    assert p.diff("#", tmp_path, backend="cpu") == diff
    assert p.diff("#", tmp_path, backend="gpu") == diff
    with pytest.raises(ValueError, match="'auto', 'cpu' or 'gpu'"):
        p.diff("#", tmp_path, backend="tpu")
    assert p.rewrite_file("#", tmp_path, max_count=1) == 2
    assert (tmp_path / "a.log").read_bytes() == b"a #\nb 22\n"
    assert (tmp_path / "b.log").read_bytes() == b"c #\n"
    # A walked file holding a NUL byte is passed over; one named alone is refused.
    (tmp_path / "c.bin").write_bytes(b"d 4\0")
    assert p.rewrite_file("#", tmp_path) == 1
    with pytest.raises(ValueError, match="binary=True rewrites it"):
        p.rewrite_file("#", tmp_path / "c.bin")
    assert p.rewrite_file("#", tmp_path / "c.bin", binary=True) == 1


def test_a_file_edit_puts_each_change_to_a_review(tmp_path):
    (tmp_path / "a.log").write_bytes(b"a 1\nb 22\n")
    (tmp_path / "b.log").write_bytes(b"c 333\n")
    p = trex.Pattern(r"\N")
    seen = []

    def review(change):
        seen.append(change)
        return change.text != "22"

    assert p.rewrite_file("#", tmp_path, review=review, explain=True) == 2
    assert (tmp_path / "a.log").read_bytes() == b"a #\nb 22\n"
    assert (tmp_path / "b.log").read_bytes() == b"c #\n"
    assert [(c.text, c.index, c.total) for c in seen] == [("1", 1, 3), ("22", 2, 3), ("333", 3, 3)]
    assert seen[0].explanation["tokens"] == [("number", "1")]
    assert seen[0].to_dict()["explanation"] == seen[0].explanation
    plain = []
    assert p.rewrite_file("#", tmp_path, review=lambda c: plain.append(c) or False) == 0
    assert plain and plain[0].explanation is None
    masked = []
    assert p.redact_file(tmp_path, review=lambda c: masked.append(c) or True) == 1
    assert (tmp_path / "a.log").read_bytes() == b"a #\nb **\n"
    assert [c.replacement for c in masked] == ["**"]
    with pytest.raises(ValueError, match="only review= gives"):
        p.rewrite_file("#", tmp_path, show_skipped=True)
    with pytest.raises(ValueError, match="give review="):
        p.redact_file(tmp_path, explain=True)
    with pytest.raises(TypeError, match="a callable"):
        p.rewrite_file("#", tmp_path, review="yes")


def test_file_redactions_name_a_value_the_same_in_every_file(tmp_path):
    (tmp_path / "a.log").write_bytes(b"from 10.0.0.1 to 10.0.0.2\n")
    (tmp_path / "b.log").write_bytes(b"again 10.0.0.2\n")
    p = trex.Pattern(r"\I")
    diff = p.redact_diff(tmp_path, mask="pseudonym")
    assert "+from IP_1 to IP_2\n" in diff and "+again IP_2\n" in diff, diff
    assert p.redact_file(tmp_path, mask="pseudonym", tail=1) == 3
    assert (tmp_path / "b.log").read_bytes() == b"again IP_2\n"
    with pytest.raises(ValueError, match="keep= error"):
        p.redact_file(tmp_path, keep="z:octet1")


def test_a_redaction_reads_inside_quotes(tmp_path):
    p = trex.Pattern(r"\E")
    record = '{"email":"ann@example.com","note":"to \\"bob@example.com\\""}\n'
    masked = record.replace("ann@example.com", "*" * 15).replace("bob@example.com", "*" * 15)
    assert p.scan(record) == [] and p.rewrite("x", record) == record
    assert p.redact(record) == masked
    assert p.redact(record.encode()) == masked.encode()
    assert trex.Pattern(r"\E:e").redact('"ann@x.com"', keep="e:domain") == '"****x.com"'
    log = tmp_path / "app.log"
    log.write_bytes(record.encode())
    assert f"+{masked}" in p.redact_diff(log)
    seen = []
    assert p.redact_file(log, review=lambda c: seen.append(c) or c.text.startswith("bob"), explain=True) == 1
    assert [(c.text, c.explanation["tokens"]) for c in seen] == [
        ("ann@example.com", [("email", "ann@example.com")]),
        ("bob@example.com", [("email", "bob@example.com")]),
    ]
    assert p.redact_file(log) == 1
    assert log.read_bytes() == masked.encode()
    grown = trex.follow_redact(p, log, tail=0)
    with log.open("ab") as more:
        more.write(record.encode())
    assert next(grown) == masked.rstrip("\n")
    # A text in quotes is read alone, so `@novel`, which compares a match with
    # the rest of the input, leaves it as it is, with a warning.
    novel =trex.Pattern(r"@novel \E")
    with pytest.warns(trex.TrexWarning, match="@novel compares with the rest of the input, so the text inside quotes"):
        assert novel.redact('ann@x.com "ann@x.com"') == '********* "ann@x.com"'
    with pytest.raises(ValueError, match="@novel needs the whole input, and a followed file has no end"):
        trex.follow_redact(novel, log)


def test_follow_lines_gives_each_line_a_file_gains(tmp_path):
    log = tmp_path / "app.log"
    log.write_bytes(b"a 1\nb 2\n")
    lines = trex.follow_lines(log, tail=1)
    first = next(lines)
    assert (first.path, first.number, first.text, first.is_match) == (str(log), 2, "b 2", True)
    with log.open("ab") as grown:
        grown.write(b"c 3\nd")
    third = next(lines)
    assert (third.number, third.text) == (3, "c 3")
    # A line whose end has not arrived is held; a truncation gives it, and
    # the file is read again from its first line.
    log.write_bytes(b"e 5\n")
    with pytest.warns(trex.TrexWarning, match="app.log: truncated"):
        held = next(lines)
    assert (held.number, held.text) == (4, "d")
    again = next(lines)
    assert (again.number, again.text) == (1, "e 5")
    with pytest.raises(ValueError, match="neither was given"):
        trex.follow_lines(log)
    with pytest.raises(ValueError, match="ends before the file does"):
        trex.follow_lines(log, lines="1..2")


def test_follow_rewrite_and_redact_give_each_edited_line(tmp_path):
    log = tmp_path / "app.log"
    for keep in (False, True):
        log.write_bytes(b"a 1 2\n")
        edits = trex.follow_rewrite(r"\N", "#", log, max_count=1, keep_count=keep)
        assert next(edits) == "a # 2"
        with log.open("ab") as grown:
            grown.write(b"b 3\n")
        assert next(edits) == "b 3"
        log.write_bytes(b"c 4\n")
        # The file now under the name is a new input, its count begun again
        # unless keep_count= carries it on.
        with pytest.warns(trex.TrexWarning, match="app.log: truncated"):
            assert next(edits) == ("c 4" if keep else "c #")
    placed = trex.follow_rewrite(trex.Pattern(r"\N"), lambda m: f"<{m.text}@{m.line}>", log)
    assert next(placed) == "c <4@1>"
    with log.open("ab") as grown:
        grown.write(b"d 5\n")
    assert next(placed) == "d <5@2>"
    masks = trex.follow_redact(r"\I", log, mask="pseudonym", tail=0)
    with log.open("ab") as grown:
        grown.write(b"from 10.0.0.1 to 10.0.0.1\n")
    assert next(masks) == "from IP_1 to IP_1"
    with pytest.raises(ValueError, match="no max_count was given"):
        trex.follow_rewrite(r"\N", "#", log, keep_count=True)
    with pytest.raises(TypeError, match="template str or a callable"):
        trex.follow_rewrite(r"\N", 3, log)


def test_a_window_restricts_a_scan_a_rewrite_and_a_redaction():
    p = trex.Pattern(r"\N")
    assert [m.text for m in p.scan(FIVE, tail=2)] == ["4", "5"]
    assert [m.start for m in p.scan(FIVE, tail=2)] == [25, 32]
    assert [m.text for m in p.scan(FIVE, lines="2..3")] == ["2", "3"]
    assert [m.text for m in p.find_iter(FIVE, head=1)] == ["1"]
    assert p.find(FIVE, tail=1).start == 32
    assert p.is_match(FIVE, head=1)
    assert p.rewrite("<${0}>", FIVE, tail=1) == "five <5>\n"
    assert p.rewrite(lambda m: m.text * 2, FIVE, head=1) == "one 11\n"
    assert p.redact(FIVE, head=1) == "one *\n"
    assert p.redact(FIVE) == FIVE.replace("1", "*").replace("2", "*").replace("3", "*").replace("4", "*").replace("5", "*")
    assert p.count_by("${0}", FIVE, lines="4..") == [("4", 1), ("5", 1)]
    # Beyond ASCII, a str's offsets are characters of the whole input.
    wide = "é 1\n中 2\n"
    m = p.scan(wide, tail=1)[0]
    assert (m.start, wide[m.start], m.byte_start) == (6, "2", 9)
    with pytest.raises(ValueError, match="give one"):
        p.scan(FIVE, head=1, tail=1)
    with pytest.raises(ValueError, match="none was given"):
        p.scan(FIVE, record="paragraph")
    assert [t["count"] for t in trex.templates(FIVE, head=2)] == [2]


TITLES = [
    "2023-10 Cumulative Update for Windows 11 Version 22H2 for x64-based Systems (KB5031354)",
    "2023-09 Cumulative Update Preview for Windows 11 Version 22H2 for x64-based Systems (KB5030310)",
    "2020-01 Security Monthly Quality Rollup for Windows 7 for x64-based Systems (KB4534310)",
    "Cumulative Update for Windows 10 Version 1607 for x64-based Systems (KB4103720)",
]

MARKED_TITLE = (
    "{month:2023-10} Cumulative Update for Windows {os:11} Version {version:22H2} "
    "for x64-based Systems ({kb:KB5031354})"
)


def test_infer_builds_a_pattern_for_marked_and_hinted_fields(tmp_path):
    built = trex.infer(TITLES, marked=[MARKED_TITLE])
    assert isinstance(built, trex.Built)
    assert str(built) == built.pattern
    assert [f["name"] for f in built.fields] == ["month", "os", "version", "kb"]
    assert built.format == "${month}\\t${os}\\t${version}\\t${kb}"
    values = [r["values"] for r in built.rows]
    assert values[3] == {"month": None, "os": "10", "version": "1607", "kb": "KB4103720"}
    assert values[2]["version"] is None
    assert [s["reach"]["kb"] for s in built.shapes].count("marked") == 1
    got = [m["kb"] for m in trex.Pattern(built.pattern).scan("\n".join(TITLES))]
    assert got == ["KB5031354", "KB5030310", "KB4534310", "KB4103720"]

    # A field named by value: one value, or a list of them.
    hinted = trex.infer(TITLES, fields={"kb": "KB5031354"})
    assert [r["values"]["kb"] for r in hinted.rows] == got
    assert trex.infer(TITLES, fields={"kb": ["KB5031354", "KB4534310"]}).rows[3]["values"]["kb"] == "KB4103720"

    # Marks read inside the lines, a counter-example's range, and the file.
    ranged = trex.infer(["GET /a {status:200}", "GET /b 204"], marks_in_lines=True, against=["GET /c 500"])
    assert "\\N{200..299}" in ranged.pattern
    path = tmp_path / "status.trex"
    path.write_text(ranged.file)
    assert "extract" in trex.PatternSet.from_file(str(path)).names

    # A template's starred field begins a record that the lines after it join,
    # as ConvertFrom-String reads one; a record lacking a field has None.
    template = (
        "Name: {Name*:Phoebe Cat}\nPhone: {phone:425-123-6789}\n\n"
        "Name: {Name*:Lucky Shot}\nPhone: {phone:206-987-4321}\n"
    )
    pets = trex.infer(["Name: Elephant Wise", "Phone: 425-888-7766", "Name: Wise Owl"], marked=[template])
    assert [f["starts_record"] for f in pets.fields] == [True, False]
    assert [r["values"] for r in pets.records][-2:] == [
        {"Name": "Elephant Wise", "phone": "425-888-7766"},
        {"Name": "Wise Owl", "phone": None},
    ]

    # A starred mark spanning lines is a record of the lines it spans, the
    # marks inside it its fields and its text the text of each line joined.
    people = trex.infer(
        ["Name: Wise Owl", "Phone: 425-888-7766"],
        marked=["{Person*:Name: {Name:Phoebe Cat}\nPhone: {Phone:425-123-6789}}"],
    )
    assert [f["name"] for f in people.fields] == ["Person", "Person.Name", "Person.Phone"]
    assert [f["starts_record"] for f in people.fields] == [False, True, False]
    assert people.records[-1]["values"] == {
        "Person": {"text": "Name: Wise Owl\nPhone: 425-888-7766", "Name": "Wise Owl", "Phone": "425-888-7766"}
    }

    # A saved build is read again without building: its file carries the
    # fields line, and a Pattern read under it gives the build's fields and
    # reads records as the build did.
    saved = tmp_path / "people.trex"
    saved.write_text(people.file)
    reused = trex.Pattern(r"\{extract}", lib=str(saved))
    assert reused.fields == people.fields
    assert reused.records("Name: Big Bird\nPhone: 206-555-0100\nName: Elmo Red\n") == [
        {"lines": [0, 1], "values": {"Person": {"text": "Name: Big Bird\nPhone: 206-555-0100", "Name": "Big Bird", "Phone": "206-555-0100"}}},
        {"lines": [2], "values": {"Person": {"text": "Name: Elmo Red", "Name": "Elmo Red", "Phone": None}}},
    ]
    assert [f["name"] for f in trex.Pattern(r"\W:w \N:n").fields] == ["w", "n"]

    # A field marked twice in a line is a list of all its values, and
    # `ip[*]` reads every binding joined with a comma.
    hops = trex.infer(
        ["from 10.0.0.7 -> 10.0.0.8 -> 10.0.0.9 ok", "from 10.0.0.3 ok"],
        marked=["from {ip:10.0.0.1} -> {ip:10.0.0.2} ok"],
    )
    assert [(f["name"], f["list"]) for f in hops.fields] == [("ip", True)]
    assert hops.format == "${ip[*]}"
    by_text = {r["text"]: r["values"]["ip"] for r in hops.rows}
    assert by_text["from 10.0.0.7 -> 10.0.0.8 -> 10.0.0.9 ok"] == ["10.0.0.7", "10.0.0.8", "10.0.0.9"]
    assert by_text["from 10.0.0.3 ok"] == ["10.0.0.3"]
    m = trex.Pattern(hops.pattern).find("from 1.1.1.1 -> 2.2.2.2 ok")
    assert m["ip[*]"] == "1.1.1.1,2.2.2.2"
    assert m["ip[*]:octet1"] == "1,2"
    assert m["ip"] == "2.2.2.2"

    # A word field whose values share a constant part is its byte shape,
    # unless no_mint.
    assert "(`KB[0-9]{7}`):kb" in built.pattern
    assert "(\\W):kb" in trex.infer(TITLES, marked=[MARKED_TITLE], no_mint=True).pattern
    assert built.declarations == []
    shaped = trex.infer(TITLES, marked=[MARKED_TITLE], mint_shapes=True)
    assert shaped.declarations == ["shape kb = `KB[0-9]{7}`"]
    assert "(\\{kb}):kb" in shaped.pattern
    lib = tmp_path / "titles.trex"
    lib.write_text(shaped.file)
    assert trex.Pattern(shaped.pattern, lib=str(lib)).find("\n".join(TITLES))["kb"] == "KB5031354"
    with pytest.raises(ValueError, match="opposite spellings"):
        trex.infer(TITLES, marked=[MARKED_TITLE], no_mint=True, mint_shapes=True)

    # A mark inside a mark is a field of an object holding the outer text.
    nested = trex.infer(["5 of 9", "6 of 9"], marked=["{Line:{[int]n:1} of {[int]m:3}}"])
    assert [(f["name"], f["parent"]) for f in nested.fields] == [("Line", None), ("Line.n", "Line"), ("Line.m", "Line")]
    assert nested.rows[1]["values"] == {"Line": {"text": "5 of 9", "n": "5", "m": "9"}}
    assert trex.Pattern(nested.pattern).find("7 of 8")["Line.m"] == "8"

    # A line repeating a starred record gives a record per repeat.
    people = trex.infer(
        ["Wise Owl, 87; Big Bird, 5"],
        marked=["{Name*:Phoebe Cat}, {[int]age:6}; {Name*:Lucky Shot}, {[int]age:12}"],
    )
    assert [f["repeats"] for f in people.fields] == [True, True]
    assert people.rows[1]["values"] == {"Name": ["Wise Owl", "Big Bird"], "age": ["87", "5"]}
    assert [r["values"] for r in people.records][2:] == [
        {"Name": "Wise Owl", "age": "87"},
        {"Name": "Big Bird", "age": "5"},
    ]
    # The fields and the records can have the same separator, and a line of
    # another shape has no values.
    commas = trex.infer(["Carla, 6, Dan, 5", "no comma here"], marked=["{Name*:Ann Lee}, {age:6}, {Name*:Bob}, {age:12}"])
    assert [r["values"] for r in commas.records][2:] == [{"Name": "Carla", "age": "6"}, {"Name": "Dan", "age": "5"}]
    assert commas.rows[2]["values"] == {"Name": None, "age": None}
    # A marked line that the input has too gives its records once.
    assert len(trex.infer(["Ann Lee, 6, Bob, 12"], marked=["{Name*:Ann Lee}, {age:6}, {Name*:Bob}, {age:12}"]).records) == 2
    for marked, message in [
        ("{name:Ann}, {age:6}, {name:Bob}, {age:12}", r"write `\*` after its name"),
        ("with {who:Anna Berg} {who:Cher}", "side by side"),
        ("of {n:end of day} of {n:noon} ok", "nothing shows where the value ends"),
    ]:
        with pytest.raises(ValueError, match=message):
            trex.infer(["Carla, 6, Dan, 5"], marked=[marked])

    # A library value class is suggested until an against line needs it.
    levels = trex.infer(["WARN disk 7"], marked=["{level:ERROR} disk {n:5}"])
    assert levels.suggestions == [("level", ["log_level"])]
    assert "(\\{log_level}):level" in trex.infer(["WARN disk 7"], marked=["{level:ERROR} disk {n:5}"], against=["HELLO disk 9"]).pattern

    # lib= lexes the examples under a file's shapes, as Pattern's does.
    ticket = tmp_path / "ticket.trex"
    ticket.write_text("shape ticket = `[A-Z]{2,4}-\\d{1,4}`\n")
    assert trex.infer(["see XYZ-9 now"], marked=["see {t:AB-12} now"]).pattern == '^ "see" (\\W "-" \\N):t "now" ~<($ .)'
    shaped = trex.infer(["see XYZ-9 now"], marked=["see {t:AB-12} now"], lib=str(ticket))
    assert shaped.pattern == '^ "see" (\\{ticket}):t "now" ~<($ .)'
    with pytest.raises(ValueError, match="built for fields"):
        trex.infer(["a 1", "b 2"], lib=str(ticket))

    # With no field, infer returns the pattern string.
    assert trex.infer(["code 200", "code 204"]) == '"code" \\N'
    with pytest.raises(ValueError, match="more than once"):
        trex.infer(["a 1 b 1"], fields={"n": "1"})
    with pytest.raises(TypeError, match="a str or a list of str"):
        trex.infer(["a 1 b"], fields={"n": 1})


SIZES = "alpha 1000B 80ms\nalpha 2000B 80ms\nalpha 4000B 80ms\nbeta 8000B 300ms\n"


def test_group_by_counts_each_key_and_aggregates_its_registers():
    p = trex.Pattern(r"\W:h \Z:s \R:d")
    groups = p.group_by("${h}", SIZES, sum=["s", "d"], avg="s", min="s", max="${s}", percentiles={"s": (50, 100)})
    assert [(g.key, g.count) for g in groups] == [("alpha", 3), ("beta", 1)]
    alpha = groups[0]
    # Sizes in bytes and durations in nanoseconds, as Match.value reads them.
    assert alpha.sum == {"s": 7000, "d": 240_000_000}
    # The average is exact.
    assert alpha.avg == {"s": Fraction(7000, 3)}
    assert alpha.min == {"s": 1000}
    assert alpha.max == {"s": 4000}
    assert alpha.percentiles == {"s": {50: 2000, 100: 4000}}
    ms = p.group_by("${h}", SIZES, sum="d", avg="d", duration_unit="ms")
    assert (ms[0].sum, ms[0].avg, ms[1].sum) == ({"d": 240}, {"d": 80}, {"d": 300})

    # A group whose matches bound no value has None, which is not a zero.
    q = trex.Pattern(r"\W:k (\N:n)?")
    rows = q.group_by("${k}", "a 3 b 5 a 4 c - a 2", sum="n", order="count")
    assert [(g.key, g.count, g.sum["n"]) for g in rows] == [("a", 3, 9), ("b", 1, 5), ("c", 1, None)]
    assert [g.key for g in q.group_by("${k}", "a 3 b 5 a 4 c - a 2", order="count", limit=1)] == ["a"]
    assert q.distinct("${k}", "a 3 b 5 a 4 c - a 2") == ["a", "b", "c"]

    # A percentile between two values is decided by the method named.
    nums = trex.Pattern(r"\N:n")
    (g,) = nums.group_by("all", "10 20 30 40", percentiles={"n": 50})
    assert g.percentiles == {"n": {50: 20}}
    (g,) = nums.group_by("all", "10 20 30 40", percentiles={"n": [50]}, percentile_method="linear")
    assert g.percentiles == {"n": {50: 25}}
    assert repr(g) == "Group(key='all', count=4, percentiles={'n': {50: 25}})"
    assert g.to_dict() == {
        "key": "all", "count": 4, "sum": {}, "avg": {}, "min": {}, "max": {}, "percentiles": {"n": {50: 25}},
    }

    # A key reading a position renders it, a window's lines numbered as the input's.
    assert trex.Pattern(r"\N").count_by("${line}", "a\nb 1\nc 2 3\n") == [("2", 1), ("3", 2)]
    assert trex.Pattern(r"\N").count_by("${line}", "a\nb 1\nc 2 3\n", tail=1) == [("3", 2)]


def test_group_by_refuses_a_column_before_reading():
    p = trex.Pattern(r"\W:w \V:v \N:n")
    text = "x v1.2.3 3"
    with pytest.raises(ValueError, match="sum= over w is not possible: its kind is word"):
        p.group_by("${w}", text, sum="w")
    with pytest.raises(ValueError, match="the pattern saves nothing as size"):
        p.group_by("${w}", text, max="size")
    with pytest.raises(ValueError, match="takes one saved name"):
        p.group_by("${w}", text, sum="${n}/${n}")
    with pytest.raises(ValueError, match="over v is not possible: its kind is version"):
        p.group_by("${w}", text, percentiles={"v": 50}, percentile_method="linear")
    with pytest.raises(ValueError, match="sum= names"):
        p.group_by("${w}", text, sum=["n", "${n}"])
    with pytest.raises(ValueError, match="a percentile is 0 to 100"):
        p.group_by("${w}", text, percentiles={"n": 101})
    with pytest.raises(ValueError, match="percentile_method takes"):
        p.group_by("${w}", text, percentile_method="median")
    with pytest.raises(ValueError, match="duration_unit takes"):
        p.group_by("${w}", text, duration_unit="h")
    with pytest.raises(ValueError, match="reads no axis"):
        p.group_by("${@kind}", text)
    with pytest.raises(TypeError, match="one of them"):
        p.group_by("${w}")


def test_group_by_reads_files_trees_and_sets(tmp_path):
    (tmp_path / "a.log").write_text("x 1\nx 2\n")
    (tmp_path / "d.bin").write_bytes(b"x 3\0\nx 4\n")
    sub = tmp_path / "sub"
    sub.mkdir()
    (sub / "b.log").write_text("y 5\n")
    p = trex.Pattern(r"\W:k \N:n")

    # A directory is walked into one table; a binary file the walk finds is
    # passed over.
    rows = p.group_by("${k}", path=tmp_path, sum="n")
    assert [(g.key, g.count, g.sum["n"]) for g in rows] == [("x", 2, 3), ("y", 1, 5)]
    # ${path} keys each file, and a list names several, str or PathLike.
    by_file = p.group_by("${path}", path=[tmp_path / "a.log", str(sub / "b.log")])
    assert [(Path(g.key).name, g.count) for g in by_file] == [("a.log", 2), ("b.log", 1)]
    # A window of each file, its lines numbered as the file's.
    assert p.count_by("${k}", "x 1\nx 2\n", tail=1) == [("x", 1)]
    assert [(g.key, g.count) for g in p.group_by("${line}", path=tmp_path / "a.log", tail=1)] == [("2", 1)]

    # A binary file named alone is refused; binary=True reads it.
    with pytest.raises(ValueError, match="d.bin holds a NUL byte and is binary; binary=True reads it"):
        p.group_by("${k}", path=tmp_path / "d.bin")
    assert p.distinct("${k}", path=tmp_path / "d.bin", binary=True) == ["x"]
    assert p.group_by("${k}", path=[tmp_path / "a.log", tmp_path / "d.bin"], binary=True)[0].count == 4
    with pytest.raises(OSError, match="nope.log"):
        p.group_by("${k}", path=tmp_path / "nope.log")

    # A set groups by the member that made each match.
    s = trex.PatternSet([r"\E", r"\I"])
    found = "bob@x.com 10.0.0.1 ann@y.org"
    assert [(g.key, g.count) for g in s.group_by("${pattern}", found)] == [("0", 2), ("1", 1)]
    assert s.distinct("${pattern}", found, order="count") == ["0", "1"]


def test_a_library_declares_what_a_pattern_reads(tmp_path):
    lib = trex.Library()
    lib.shape("ticket", r"[A-Z]{2,4}-\d{1,4}", accepts=["AB-12"], rejects=["A-1"])
    lib.let("pair", r'\W:k "=" \N:v')
    assert lib.names == ["ticket", "pair"]
    assert "ticket" in lib and len(lib) == 2
    assert [(a.name, a.form, a.source) for a in lib] == [("ticket", "shape", "library"), ("pair", "let", "library")]
    assert trex.Pattern(r"\{ticket}", lib=lib).find("see AB-12 now").text == "AB-12"
    assert trex.Pattern(r"\{pair}", lib=lib).find("x a=1 y").text == "a=1"

    # A name declared twice is refused unless replaced, and a refused line
    # leaves the library as it was.
    with pytest.raises(ValueError, match="already declared here; replace=True replaces it"):
        lib.let("pair", r"\N")
    lib.let("pair", r"\N", replace=True)
    with pytest.raises(ValueError):
        lib.declare(r"let bad = \N{>")
    assert lib.names == ["ticket", "pair"]

    # Expectations run as test lines.
    (t,) = lib.test()
    assert (t.name, t.passed, t.accepts, t.rejects, t.failures) == ("ticket", True, ["AB-12"], ["A-1"], [])
    lib.declare('test ticket accepts "A-1"')
    assert [t.passed for t in lib.test()] == [True, False]
    assert lib.names == ["ticket", "pair"]

    # A file is included, its rules listed, and removed with what it declares.
    defs = tmp_path / "defs.trex"
    defs.write_text('let label = \\W\nrule todo note "a TODO here" = "TODO"\n')
    lib.include(defs)
    assert lib.files == [str(defs.resolve())]
    assert lib.names == ["ticket", "pair", "label", "todo"]
    (rule,) = lib.rules
    assert (rule.name, rule.severity, rule.message, rule.pattern, rule.fix) == ("todo", "note", "a TODO here", '"TODO"', None)
    assert rule.to_dict()["line"] == 2
    with pytest.raises(ValueError, match="label is declared by"):
        lib.remove("label")
    with pytest.raises(ValueError, match="no atom named nope"):
        lib.remove("nope", "pair")
    assert "pair" in lib
    lib.remove(defs, "pair")
    assert lib.names == ["ticket"] and lib.files == []
    assert trex.Library.load(defs).names == ["label", "todo"]
    lib.clear()
    assert len(lib) == 0

    # The shipped atoms are a read-only listing whose tests pass.
    shipped = trex.Library.shipped()
    names = [a.name for a in shipped]
    assert "weekday" in names and "git_sha" in names
    assert all(a.source == "shipped" and a.description for a in shipped)
    shipped_tests = shipped.test()
    assert shipped_tests and all(t.passed for t in shipped_tests)
    with pytest.raises(TypeError, match="read-only"):
        shipped.let("x", r"\N")


def test_a_directory_reads_as_its_pattern_files(tmp_path):
    atoms = tmp_path / "atoms"
    (atoms / "more").mkdir(parents=True)
    (atoms / "a.trex").write_text("let rhs = \\N | \\Q\n")
    (atoms / "more" / "b.trex").write_text('kind assign = \\W "=" \\{rhs}\n')
    (atoms / "notes.txt").write_text("let ignored = \\N\n")
    lib = trex.Library.load(atoms)
    assert lib.files == [str((atoms / "a.trex").resolve()), str((atoms / "more" / "b.trex").resolve())]
    assert lib.names == ["rhs", "assign"]
    assert trex.Pattern(r"\{assign}", lib=lib).find("let x = 1").text == "x = 1"
    assert trex.Pattern(r"\{assign}", lib=atoms).find("let x = 1").text == "x = 1"
    assert trex.Pattern(r"\{assign}", lib=[str(atoms)]).find("let x = 1").text == "x = 1"

    lib.remove(atoms / "more")
    assert lib.names == ["rhs"]
    lib.remove(str(atoms))
    assert lib.names == [] and lib.files == []
    with pytest.raises(ValueError, match="nothing included here is"):
        lib.remove(atoms)

    empty = tmp_path / "empty"
    empty.mkdir()
    with pytest.raises(ValueError, match="no .trex file under it"):
        lib.include(empty)


# The pattern file and the input of the rules reference page; the findings
# below are checked against that page's command-line report.
RULES = r'''# what a config file may not hold
rule private_ip
  pattern = \{ip_private}:addr
  message = private address ${addr} in ${path:name}
  severity = warning
  fix = ${addr:octet1-2}.x.x
  meta.cwe = CWE-200
  meta.tags = network, config

rule cardnum error "card number ending ${card:last4}" = \{card}:card
fix cardnum = ****
meta cardnum tags = pii
rule todo note "a TODO left in ${path:name}" = "TODO"
test private_ip accepts "10.0.0.5" rejects "8.8.8.8"
'''
CONF = "host = 10.0.0.5\npay 4111 1111 1111 1111 now\n# TODO rotate\n"


def rule_files(tmp_path):
    rules = tmp_path / "rules.trex"
    rules.write_bytes(RULES.encode())
    conf = tmp_path / "app.conf"
    conf.write_bytes(CONF.encode())
    return trex.Library.load(rules), conf


def test_rules_report_findings_as_the_command_line_does(tmp_path):
    lib, conf = rule_files(tmp_path)
    found = lib.check(path=conf)
    assert [(f.rule, f.severity, f.line, f.column, f.message, f.fix) for f in found] == [
        ("private_ip", "warning", 1, 8, "private address 10.0.0.5 in app.conf", "10.0.x.x"),
        ("cardnum", "error", 2, 5, "card number ending 1111", "****"),
        ("todo", "note", 3, 3, "a TODO left in app.conf", None),
    ]
    ip = found[0]
    assert (ip.path, ip.start, ip.end, ip.byte_start, ip.byte_end, ip.text) == (str(conf), 7, 15, 7, 15, "10.0.0.5")
    assert (ip.end_line, ip.end_column, ip.fix_span, ip.captures) == (1, 16, (7, 15), {"addr": "10.0.0.5"})
    assert (ip.definition.name, ip.definition.fix, ip.definition.tags) == (
        "private_ip",
        "${addr:octet1-2}.x.x",
        ["network", "config"],
    )
    assert found[2].fix_span is None
    assert ip.to_dict()["definition"]["name"] == "private_ip"
    assert ip.format("${severity} ${rule} ${line}:${col} ${message}") == (
        "warning private_ip 1:8 private address 10.0.0.5 in app.conf"
    )
    assert ip.github().startswith("::warning file=")
    assert ip.github().endswith(
        "line=1,col=8,endLine=1,endColumn=16,title=private_ip::private address 10.0.0.5 in app.conf"
    )

    objects = json.loads(trex.findings_json(found))
    assert [(o["rule"], o["severity"], o["line"], o["col"], o["start"]) for o in objects] == [
        ("private_ip", "warning", 1, 8, 7),
        ("cardnum", "error", 2, 5, 20),
        ("todo", "note", 3, 3, 46),
    ]
    assert (objects[0]["path"], objects[0]["fix"], objects[0]["meta"]) == (
        str(conf),
        "10.0.x.x",
        {"cwe": "CWE-200", "tags": "network, config"},
    )
    assert "fix" not in objects[2]

    run = json.loads(trex.sarif(found))["runs"][0]
    assert [r["id"] for r in run["tool"]["driver"]["rules"]] == ["private_ip", "cardnum", "todo"]
    assert [(r["ruleId"], r["level"]) for r in run["results"]] == [
        ("private_ip", "warning"),
        ("cardnum", "error"),
        ("todo", "note"),
    ]
    assert run["results"][0]["locations"][0]["physicalLocation"]["region"]["startColumn"] == 8
    assert run["columnKind"] == "unicodeCodePoints"
    # A run with no finding describes the rules it checked where lib= names them.
    clean = json.loads(trex.sarif([], lib=lib))["runs"][0]
    assert [r["id"] for r in clean["tool"]["driver"]["rules"]] == ["private_ip", "cardnum", "todo"]
    assert clean["results"] == []
    assert json.loads(trex.sarif([]))["runs"][0]["tool"]["driver"]["rules"] == []

    # Text and bytes are read as the file is; bytes hand their texts back as bytes.
    assert [(f.rule, f.path, f.line) for f in lib.check(CONF)] == [
        ("private_ip", None, 1),
        ("cardnum", None, 2),
        ("todo", None, 3),
    ]
    assert lib.check(CONF.encode())[0].text == b"10.0.0.5"
    assert [f.rule for f in lib.check(CONF, max_count=1)] == ["private_ip"]
    # A directory is walked; globs keep the configuration and drop the rules file.
    assert [f.rule for f in lib.check(path=tmp_path, globs=["*.conf"])] == ["private_ip", "cardnum", "todo"]

    with pytest.raises(TypeError, match="one of them"):
        lib.check(CONF, path=conf)
    with pytest.raises(ValueError, match="not a directory"):
        lib.check(CONF, globs=["*.conf"])
    with pytest.raises(ValueError, match="no rule is declared here"):
        trex.Library().check(CONF)
    binary = tmp_path / "x.bin"
    binary.write_bytes(b"TODO\0")
    with pytest.raises(ValueError, match="holds a NUL byte"):
        lib.check(path=binary)
    assert [f.rule for f in lib.check(path=binary, binary=True)] == ["todo"]


def test_a_finding_in_a_tail_is_at_the_file_s_own_position(tmp_path):
    lib = trex.Library()
    lib.declare('rule todo note "a TODO" = "TODO"')
    text = "café 中\n\U0001F600 two\n# TODO rotate\n"
    log = tmp_path / "app.log"
    log.write_bytes(text.encode())
    (f,) = lib.check(path=log, tail=1)
    assert (f.line, f.column) == (3, 3)
    assert text[f.start:f.end] == "TODO"
    assert f.byte_start == text.encode().index(b"TODO")
    # The same text in memory, and in UTF-16 behind its mark, is at the same position.
    (g,) = lib.check(text, tail=1)
    assert (g.start, g.end, g.line) == (f.start, f.end, f.line)
    wide = tmp_path / "wide.log"
    wide.write_bytes(b"\xff\xfe" + text.encode("utf-16-le"))
    (h,) = lib.check(path=wide, tail=1)
    assert (h.start, h.end, h.line, h.column) == (f.start, f.end, 3, 3)


def test_fixes_are_written_or_described_as_the_command_line_writes_them(tmp_path):
    lib, conf = rule_files(tmp_path)
    diff = lib.fix(conf, dry_run=True)
    assert "-host = 10.0.0.5" in diff and "+host = 10.0.x.x" in diff and "+pay **** now" in diff
    assert conf.read_bytes().decode() == CONF
    assert lib.fix(conf) == 2
    assert conf.read_bytes().decode() == "host = 10.0.x.x\npay **** now\n# TODO rotate\n"

    # A fix overlapping an earlier one is skipped, and said so.
    over = trex.Library()
    over.declare(r'rule one note "one" = \N:n')
    over.declare("fix one = <${n}>")
    over.declare(r'rule pair note "pair" = \N \N')
    over.declare("fix pair = PAIR")
    nums = tmp_path / "nums.txt"
    nums.write_bytes(b"1 2\n")
    with pytest.warns(trex.TrexWarning, match="1:1: the fix of pair overlaps an earlier fix; skipped"):
        assert over.fix(nums) == 2
    assert nums.read_bytes() == b"<1> <2>\n"


def test_a_review_decides_each_fix_before_any_is_written(tmp_path):
    lib = trex.Library()
    lib.declare(r'rule num note "a number" = \N:n')
    lib.declare("fix num = <${n}>")
    nums = tmp_path / "nums.txt"
    original = b"a 1\nb 2\nc 3\n"

    nums.write_bytes(original)
    asked = []

    def once_for_the_template(change):
        asked.append(change)
        return "template"

    assert lib.fix(nums, review=once_for_the_template) == 3
    assert nums.read_bytes() == b"a <1>\nb <2>\nc <3>\n"
    (c,) = asked
    assert (c.path, c.start, c.end, c.text, c.replacement) == (str(nums), 2, 3, "1", "<1>")
    assert (c.template, c.later, c.index, c.total) == ("number", 2, 1, 3)
    assert "-a 1" in c.diff and "+a <1>" in c.diff

    nums.write_bytes(original)
    answers = iter([False, "two", True])
    assert lib.fix(nums, review=lambda change: next(answers)) == 2
    assert nums.read_bytes() == b"a 1\nb two\nc <3>\n"

    nums.write_bytes(original)
    with pytest.warns(trex.TrexWarning) as told:
        assert lib.fix(nums, review=lambda change: "skip template", show_skipped=True) == 0
    assert [str(w.message) for w in told] == [
        "3 changes skipped by a template answer",
        f"  {nums} [2..3]",
        f"  {nums} [6..7]",
        f"  {nums} [10..11]",
    ]
    assert nums.read_bytes() == original

    answers = iter([True, "quit"])
    with pytest.warns(trex.TrexWarning, match="quit; every file is left as it was"):
        assert lib.fix(nums, review=lambda change: next(answers)) == 0
    assert nums.read_bytes() == original

    answers = iter([False, "all"])
    assert lib.fix(nums, review=lambda change: next(answers)) == 2
    assert nums.read_bytes() == b"a 1\nb <2>\nc <3>\n"

    nums.write_bytes(original)
    with pytest.raises(TypeError, match="review= returns True, False"):
        lib.fix(nums, review=lambda change: None)
    assert nums.read_bytes() == original
    with pytest.raises(ValueError, match="takes no dry_run=True"):
        lib.fix(nums, review=lambda change: True, dry_run=True)
    with pytest.raises(ValueError, match="only review= gives"):
        lib.fix(nums, show_skipped=True)


def test_a_follow_yields_each_finding_as_the_file_grows(tmp_path):
    lib = trex.Library()
    lib.declare('rule todo note "a TODO" = "TODO"')
    log = tmp_path / "app.log"
    log.write_bytes("café\n# TODO one\n".encode())
    follow = lib.follow(log, max_count=2)
    first = next(follow)
    assert (first.line, first.text, first.path) == (2, "TODO", str(log))
    with log.open("ab") as grown:
        grown.write("# TODO two 中\n".encode())
    second = next(follow)
    whole = log.read_bytes().decode()
    assert (second.line, second.start, second.end) == (3, whole.rindex("TODO"), whole.rindex("TODO") + 4)
    # Two from its one file is all max_count lets the follow give.
    with pytest.raises(StopIteration):
        next(follow)
    with pytest.raises(ValueError, match="ends before the file does"):
        lib.follow(log, lines="1..2")


def test_a_truncated_followed_file_starts_its_count_again_unless_kept(tmp_path):
    lib = trex.Library()
    lib.declare(r'rule num note "n" = \N')
    a = tmp_path / "a.log"
    b = tmp_path / "b.log"
    for keep in (False, True):
        a.write_bytes(b"x 11\n")
        b.write_bytes(b"none\n")
        follow = lib.follow([a, b], max_count=1, keep_count=keep)
        assert next(follow).text == "11"
        a.write_bytes(b"y 2\n")
        with b.open("ab") as grown:
            grown.write(b"z 3\n")
        with pytest.warns(trex.TrexWarning, match="a.log: truncated"):
            found = next(follow)
        if keep:
            # The truncated file's count is kept, so only the other file gives.
            assert (found.path, found.text) == (str(b), "3")
            with pytest.raises(StopIteration):
                next(follow)
        else:
            # The file now under the name is a new input, and gives its own.
            assert (found.path, found.text) == (str(a), "2")
    with pytest.raises(ValueError, match="no max_count was given"):
        lib.follow(a, keep_count=True)


def test_follow_yields_each_match_as_the_file_grows(tmp_path):
    log = tmp_path / "app.log"
    log.write_bytes("café 7\n".encode())
    # From the end, what the file has now is passed over.
    follow = trex.follow(r"\N", log, max_count=1)
    with log.open("ab") as grown:
        grown.write("中 42\n".encode())
    found = next(follow)
    whole = log.read_bytes().decode()
    assert (found.text, found.path, found.line, found.column) == ("42", str(log), 2, 3)
    assert (found.start, found.byte_start) == (whole.rindex("42"), whole.encode().rindex(b"42"))
    with pytest.raises(StopIteration):
        next(follow)
    # From the start, what it has is scanned first.
    assert next(trex.follow(trex.Pattern(r"\N"), log, from_end=False, max_count=1)).text == "7"
    with pytest.raises(ValueError, match="no max_count was given"):
        trex.follow(r"\N", log, keep_count=True)
    with pytest.raises(ValueError, match="read under its own"):
        trex.follow(trex.Pattern(r"\N"), log, lib=trex.Library())
    with pytest.raises(TypeError, match="none was given"):
        trex.follow(r"\N")


def test_a_truncated_file_a_pattern_follows_starts_its_count_again_unless_kept(tmp_path):
    a = tmp_path / "a.log"
    b = tmp_path / "b.log"
    for keep in (False, True):
        a.write_bytes(b"x 11\n")
        b.write_bytes(b"none\n")
        follow = trex.follow(r"\N", a, b, from_end=False, max_count=1, keep_count=keep)
        assert next(follow).text == "11"
        a.write_bytes(b"y 2\n")
        with b.open("ab") as grown:
            grown.write(b"z 3\n")
        with pytest.warns(trex.TrexWarning, match="a.log: truncated"):
            found = next(follow)
        if keep:
            assert (found.path, found.text) == (str(b), "3")
            with pytest.raises(StopIteration):
                next(follow)
        else:
            assert (found.path, found.text) == (str(a), "2")


ARITH = (
    'expr   := <expr> "+" <term> | <expr> "-" <term> | <term>\n'
    'term   := <term> "*" <factor> | <term> "/" <factor> | <factor>\n'
    'factor := number | ident | "(" <expr> ")"'
)


def test_a_grammar_parses_counts_and_lists_tilings(tmp_path):
    arith = trex.Grammar(ARITH)
    assert (arith.start, arith.rules) == ("expr", ["expr", "term", "factor"])
    tree = arith.parse("2 + 3 * 4")
    assert (tree.expression, tree.rule, tree.text, tree.path) == ("(expr 2 + (term 3 * 4))", "expr", "2 + 3 * 4", None)
    assert [c.text for c in tree.children] == ["2", "+", "3 * 4"]
    assert tree.children[1].rule is None
    assert arith.parse("2 - 3 - 4").expression == "(expr (expr 2 - 3) - 4)"
    assert arith.parse("2 +") is None
    assert (arith.accepts("2 + 3"), arith.accepts("2 +")) == (True, False)
    assert trex.Grammar(ARITH, start="term").start == "term"
    # An ambiguous grammar's derivations are the Catalan numbers.
    ambiguous = trex.Grammar('expr := <expr> "+" <expr> | number')
    assert [ambiguous.count(t) for t in ["1", "1 + 2 + 3", "1 + 2 + 3 + 4"]] == [1, 2, 5]
    weighted = trex.Grammar('expr := <expr> "+" <expr> @0.5 | number @0.5')
    assert (weighted.best("1 + 2 + 3"), weighted.probability("1 + 2 + 3")) == (0.03125, 0.0625)
    # A file's tree carries its path.
    source = tmp_path / "sum.txt"
    source.write_bytes(b"2 + 3 * 4")
    assert arith.parse(path=source).path == str(source)
    assert arith.count(path=source) == 1

    bracketed = trex.Grammar('s := <s> <s> | <w>\nw := "ab" @0.5 | "a" @0.25 | "b" @0.25')
    words = ["a", "b", "ab"]
    tilings = bracketed.segment("abab", words)
    assert [("-".join(t.words), t.parses, t.probability) for t in tilings] == [
        ("ab-ab", 1, 0.25),
        ("a-b-ab", 2, 0.03125),
        ("ab-a-b", 2, 0.03125),
        ("a-b-a-b", 5, 0.00390625),
    ]
    assert sum(t.parses for t in tilings) == bracketed.count_segmentations("abab", words)
    assert tilings[0].probability == bracketed.best_segmentation_probability("abab", words)
    assert bracketed.segment("abc", words) == []

    with pytest.raises(ValueError, match="grammar error at line 1"):
        trex.Grammar("nonsense")
    with pytest.raises(ValueError, match="declares no rule"):
        trex.Grammar("s := number", start="nope")
    with pytest.raises(ValueError, match=r"^grammar error at line 1: <itme> names no rule; did you mean <item>\?$"):
        trex.Grammar("list := <itme>+\nitem := number")
    with pytest.raises(ValueError, match="^grammar error at line 2: the rule item is already declared at line 1"):
        trex.Grammar("item := number\nitem := ident")
    with pytest.raises(ValueError, match="^grammar error: grammar has no rules$"):
        trex.Grammar("# a comment")


def test_a_text_that_a_grammar_accepts_has_a_tree_in_any_order_of_the_alternatives():
    for rule in ['pair := number | number "," number', 'pair := number "," number | number']:
        assert trex.Grammar(rule).parse("1, 2").expression == "(pair 1 , 2)"


def test_the_nodes_of_a_parse_tree():
    lists = trex.Grammar('list := <list> "," number | number')

    def token(text):
        return {"path": None, "rule": None, "text": text, "children": [], "expression": text}

    pair = lists.parse("1, 2")
    first = {"path": None, "rule": "list", "text": "1", "children": [token("1")], "expression": "1"}
    children = [first, token(","), token("2")]
    assert pair.to_dict() == {"path": None, "rule": "list", "text": "1 , 2", "children": children, "expression": "(list 1 , 2)"}
    assert [child.to_dict() for child in pair.children] == children
    assert repr(pair) == "ParseNode('(list 1 , 2)')"
    # A node is equal to itself, and to no other node.
    assert pair.children[1] == pair.children[1]
    assert len({pair, pair.children[0], pair.children[0]}) == 2
    assert pair.children[0] != pair.children[0].children[0]
    assert pair != lists.parse("1, 2")

    # The tree of a list is as deep as the list is long.
    elements = 20_000
    node = lists.parse(", ".join(["7"] * elements))
    assert node.text.count("7") == elements
    assert node.expression.startswith("(list (list (list ") and node.expression.count("(") == elements - 1
    depth = 1
    while len(node.children) == 3:
        node = node.children[0]
        depth += 1
    assert (depth, node.text) == (elements, "7")


def test_a_bpe_learns_encodes_saves_and_loads(tmp_path):
    corpus = "low lower lowest newer newest wider " * 20
    bpe = trex.Bpe.train(corpus, merges=10)
    assert bpe.merges == len(bpe) == 10
    pieces = bpe.encode("lowest")
    assert "".join(pieces).replace("</w>", "") == "lowest" and pieces[-1].endswith("</w>")
    model = tmp_path / "corpus.bpe"
    bpe.save(model)
    again = trex.Bpe.load(model)
    assert (again.model, again.encode("newest")) == (bpe.model, bpe.encode("newest"))
    assert trex.Bpe(bpe.model).merges == 10
    text = tmp_path / "corpus.txt"
    text.write_bytes(corpus.encode())
    assert trex.Bpe.train(path=text, merges=10).model == bpe.model
    assert bpe.encode(path=text)[:3] == bpe.encode("low lower")[:3]
    with pytest.raises(ValueError):
        trex.Bpe("not a merge line")


def test_an_index_rules_out_the_files_a_pattern_cannot_match(tmp_path):
    tree = tmp_path / "logs"
    tree.mkdir()
    (tree / "a.log").write_bytes(b"error 404 at 10.0.0.1\n")
    (tree / "b.log").write_bytes(b"all quiet here\n")
    index = trex.Index.build(tree)
    assert (index.root, index.path, index.files, len(index)) == (str(tree), str(tree / ".trex-index"), 2, 2)
    assert trex.Index.load(tree).files == 2
    # A file with no number cannot match one; both have words.
    assert [Path(c).name for c in index.candidates(r"\N")] == ["a.log"]
    assert [Path(c).name for c in index.candidates(trex.Pattern(r"\W"))] == ["a.log", "b.log"]
    # A file changed since it was indexed is always a candidate.
    (tree / "b.log").write_bytes(b"now 42 here\n")
    assert [Path(c).name for c in index.candidates(r"\N")] == ["a.log", "b.log"]
    with pytest.raises(FileNotFoundError, match="holds no index"):
        trex.Index.load(tmp_path)
    with pytest.raises(ValueError, match="is not a directory"):
        trex.Index.build(tree / "a.log")


def test_a_prefilter_answers_and_keeps_its_contract(tmp_path):
    corpus = "GET /index.html 200\nPOST /login 302\nERROR timeout at db\n" * 10
    pf = trex.Prefilter(corpus, kind="xor")
    assert (pf.filter, pf.bytes) == ("xor", len(corpus.encode()))
    assert pf.might_contain("ERROR") and pf.might_contain(b"login")
    tests = pf.test("ERROR", "CRITICAL", b"timeout")
    assert [(t.literal, t.filter, t.occurs) for t in tests] == [
        ("ERROR", "xor", True),
        ("CRITICAL", "xor", False),
        (b"timeout", "xor", True),
    ]
    assert tests[0].might_occur and tests[2].might_occur
    # A filter never reports a literal that occurs as absent.
    checks = pf.verify()
    assert [c.filter for c in checks] == ["bloom", "cuckoo", "xor"]
    assert all(c.false_negatives == 0 and c.present_probes > 0 for c in checks)
    log = tmp_path / "access.log"
    log.write_bytes(corpus.encode())
    assert trex.Prefilter(path=log).might_contain("POST")
    with pytest.raises(ValueError, match="kind takes"):
        trex.Prefilter(corpus, kind="nope")


def test_tokens_read_as_the_lexer_reads_them(tmp_path):
    toks = trex.tokens("retry 3 times in 1500ms")
    assert [(t.kind, t.start, t.end, t.text) for t in toks] == [
        ("word", 0, 5, "retry"),
        ("number", 6, 7, "3"),
        ("word", 8, 13, "times"),
        ("word", 14, 16, "in"),
        ("duration", 17, 23, "1500ms"),
    ]
    assert (toks[1].value, toks[4].value, toks[0].value) == (3, 1_500_000_000, None)
    assert [t.kind for t in trex.tokens("a 1", whitespace=True)] == ["word", "whitespace", "number"]
    # Offsets count characters in a str and bytes in bytes.
    assert [(t.start, t.end) for t in trex.tokens("é 1")] == [(0, 1), (2, 3)]
    assert [(t.start, t.end) for t in trex.tokens("é 1".encode())] == [(0, 2), (3, 4)]

    lib = trex.Library()
    lib.shape("ticket", r"[A-Z]{2,4}-\d{1,4}")
    assert [t.kind for t in trex.tokens("see XYZ-9 now", lib=lib)] == ["word", "ticket", "word"]
    assert repr(trex.tokens("x 3")) == "[Token(kind='word', start=0, end=1, text='x'), Token(kind='number', start=2, end=3, text='3')]"
    assert repr(lib) == "Library(names=['ticket'])"
    with pytest.raises(ValueError, match="is not an escape of a regular expression"):
        trex.Library().shape("limb", r"\e{4}")
    with pytest.raises(ValueError, match="is not an escape in a class"):
        trex.Library().declare(r"shape limb = `[\e]{4}`")
    with pytest.raises(ValueError, match="not from a character to a byte"):
        trex.Library().declare(r"shape limb = `[\x00-\xff]{4}`")
    with pytest.raises(ValueError, match="write the character itself"):
        trex.Library().shape("limb", r"\u0041")
    with pytest.raises(ValueError, match="is not a POSIX class"):
        trex.Library().shape("limb", "[[:alphanum:]]{4}")
    with pytest.raises(ValueError, match="matches a whole token"):
        trex.Pattern("`^[a-z]+$`")
    with pytest.raises(ValueError, match="no backreferences"):
        trex.Pattern(r"`(ab)\1`")
    with pytest.raises(ValueError, match="no possessive quantifier"):
        trex.Pattern("`[a-z]++`")
    assert [m.text for m in trex.Pattern("`[a-z]+?`").scan("ab 12 cd")] == ["ab", "cd"]
    classes = trex.Library()
    classes.shape("npm_token", r"npm_[\a\d]{36}")
    classes.shape("plate", "[[:upper:]]{2}[[:digit:]]{4}")
    toks = trex.tokens("npm_aaaaaaaaaabbbbbbbbbbcccccccccc012345 AB1234", lib=classes)
    assert [t.kind for t in toks] == ["npm_token", "plate"]
    with pytest.raises(ValueError, match="the flag s means nothing inside a token"):
        trex.Pattern("`(?s:.)`")

    bin_file = tmp_path / "d.bin"
    bin_file.write_bytes(b"x 3\0\n")
    with pytest.raises(ValueError, match="reads as binary data, which holds a NUL byte; binary=True reads it"):
        trex.tokens(path=bin_file)
    assert [t.kind for t in trex.tokens(path=bin_file, binary=True)][:2] == ["word", "number"]
    text_file = tmp_path / "a.log"
    text_file.write_text("x 3\n")
    assert [t.text for t in trex.tokens(path=text_file)] == ["x", "3"]
    with pytest.raises(TypeError, match="one of them"):
        trex.tokens()


def test_a_lens_reads_the_input_before_the_tokens(tmp_path):
    # The spans are in the bytes the cut read: here, the decoded payload.
    toks = trex.tokens("TTEuNSAtLjU=", lens="base64? compress")
    assert [(t.kind, t.start, t.end, t.text) for t in toks] == [
        ("word", 0, 1, "M"),
        ("number", 1, 4, "1.5"),
        ("number", 5, 8, "-.5"),
    ]
    assert [t.text for t in trex.tokens("M628.24 5.68c-.6", lens="compress")] == ["M", "628.24", "5.68", "c", "-.6"]
    # Text the lens leaves as UTF-8 keeps character spans; bytes keep byte spans.
    assert [(t.start, t.end, t.text) for t in trex.tokens("é 1", lens="standard")] == [(0, 1, "é"), (2, 3, "1")]
    assert [(t.start, t.end, t.text) for t in trex.tokens("é 1".encode(), lens="standard")] == [(0, 2, "é".encode()), (3, 4, b"1")]
    # A payload that is not UTF-8 is listed in bytes.
    last = trex.tokens("//4gMQ==", lens="base64")[-1]
    assert (last.kind, last.start, last.end, last.text) == ("number", 3, 4, b"1")
    # A file's own bytes are what the lens reads.
    payload = tmp_path / "p.b64"
    payload.write_bytes(b"TTEuNSAtLjU=\n")
    assert [t.text for t in trex.tokens(path=payload, lens="base64? compress")] == ["M", "1.5", "-.5"]
    lib = trex.Library()
    lib.shape("swatch", r"#\h{6}")
    assert [(t.kind, t.text) for t in trex.tokens("fill #6e2b0f", lens="compress", lib=lib)] == [("word", "fill"), ("swatch", "#6e2b0f")]
    with pytest.raises(ValueError, match="there is no lens named gzipped"):
        trex.tokens("x", lens="gzipped")
    # A lens that cannot read the input warns, naming the lens and the input,
    # and the input is read through detection.
    with pytest.warns(
        trex.TrexWarning,
        match='lens="base64": no way through the lens expression reads this input: base64: not a base64 payload: a character outside the alphabet, or a length no payload has, so the input is read through detection',
    ):
        unread = trex.tokens("a-b c", lens="base64")
    assert [t.text for t in unread] == ["a", "-", "b", "c"]


def test_a_listing_given_no_lens_reads_through_detection(tmp_path, capsys):
    # A base64 payload is listed as the bytes it decodes to, and verbose=True says so.
    toks = trex.tokens("TTEuNSAtLjU=", verbose=True)
    assert [t.text for t in toks] == ["M1", ".", "5", "-", ".", "5"]
    # Each token gives its span in the input: a decoded byte comes from
    # the two base64 characters holding its bits.
    assert [(t.source_start, t.source_end) for t in toks] == [(0, 3), (2, 4), (4, 6), (6, 8), (8, 10), (9, 11)]
    assert capsys.readouterr().err == "trex.tokens: detection read the input through base64\n"
    trex.tokens("TTEuNSAtLjU=")
    assert capsys.readouterr().err == "", "the note is given only when asked for"
    assert [t.text for t in trex.tokens("TTEuNSAtLjU=", lens="standard")] == ["TTEuNSAtLjU", "="]
    # UTF-16 with no byte order mark holds NUL bytes, and reads as text,
    # here a table the csv cut reads after the text lens.
    csv = tmp_path / "hosts.csv"
    csv.write_bytes("id,host\n1,a\n".encode("utf-16-le"))
    assert [(t.start, t.end, t.kind, t.text) for t in trex.tokens(path=csv, verbose=True)] == [
        (0, 2, "name", "id"),
        (3, 7, "name", "host"),
        (8, 9, "string", "1"),
        (8, 9, "number", "1"),
        (10, 11, "string", "a"),
        (10, 11, "word", "a"),
    ]
    assert capsys.readouterr().err.endswith("hosts.csv through text\n")
    # A file's own spans count its bytes, two for each UTF-16 character.
    assert [(t.source_start, t.source_end) for t in trex.tokens(path=csv)][:3] == [(0, 4), (6, 14), (16, 18)]
    # Where nothing was unwrapped a token's own span is its span in the input,
    # in characters of a str.
    assert [(t.start, t.end, t.source_start, t.source_end) for t in trex.tokens("é 1")] == [(0, 1, 0, 1), (2, 3, 2, 3)]
    # An archive is read as its members, so an empty one lists none. A file
    # whose bytes, as the cut reads them, hold a NUL is refused with the
    # format detection names: the file's own, or what a lens unwrapped.
    archive = tmp_path / "empty.zip"
    archive.write_bytes(b"PK\x05\x06" + bytes(18))
    assert trex.tokens(path=archive) == []
    png = tmp_path / "dot.b64"
    png.write_bytes(b"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVQI12P4z8AAAAMBAQAYHY2wAAAAAElFTkSuQmCC\n")
    with pytest.raises(ValueError, match="reads as a PNG image, which holds a NUL byte; binary=True reads it"):
        trex.tokens(path=png)
    # Bytes the cut read that are not UTF-8 are listed as bytes.
    assert all(isinstance(t.text, bytes) for t in trex.tokens(path=png, binary=True))


def test_instructions_cut_reads_code_and_a_member_path_names_a_member(tmp_path):
    import zipfile

    # Machine code reads as one token an instruction, its value the mnemonic
    # with its numbers; the class is in the kind's name on every surface.
    code = bytes([0x55, 0x48, 0x89, 0xE5, 0x48, 0x83, 0xEC, 0x20, 0xC3])
    toks = trex.tokens(code, lens="instructions{arch=x86-64}")
    assert [(t.kind, t.value, t.member) for t in toks] == [
        ("instruction", "push", None),
        ("instruction", "mov", None),
        ("instruction", "sub imm=0x20", None),
        ("instruction", "ret", None),
    ]
    assert [t.value for t in trex.tokens((0xD65F03C0).to_bytes(4, "little"), lens="instructions{arch=arm64}")] == ["ret"]
    assert toks[2].to_dict()["member"] is None
    # A path naming a member of a container reads that member, each token
    # naming it; the container itself reads as every member; a member it
    # does not have is refused naming the ones it has.
    archive = tmp_path / "bundle.zip"
    with zipfile.ZipFile(archive, "w") as bundle:
        bundle.writestr("docs/a.txt", "hello 7\n")
    member = archive / "docs" / "a.txt"
    assert [(t.text, t.member) for t in trex.tokens(path=member)] == [("hello", "docs/a.txt"), ("7", "docs/a.txt")]
    assert [t.text for t in trex.tokens(path=archive)] == ["hello", "7"]
    with pytest.raises(OSError, match="no member docs/b.txt; its members are docs/a.txt"):
        trex.tokens(path=archive / "docs" / "b.txt")


def test_a_database_reads_as_its_tables_with_rows_cells_and_units():
    # The corpus's Chinook database, fetched by tools/fetch_corpus.py; absent,
    # the test fails naming the step rather than passing over it.
    db = corpus("chinook-v1.4.5", "Chinook_Sqlite.sqlite")
    assert db.is_file(), f"{db} is absent: run python tools/fetch_corpus.py"
    # A table member reads through the rows cut: a rowid opens each row, a
    # cell is one token, a text cell's head carries the whole text and its
    # words follow; every token names its row and its column.
    toks = trex.tokens(path=db / "Artist")
    assert [(t.kind, t.value, t.text, t.row, t.column, t.member) for t in toks[:5]] == [
        ("rowid", 1, b"\x01", "1", None, "Artist"),
        ("integer", 1, b"\t", "1", "ArtistId", "Artist"),
        ("text", "AC/DC", b"\x17", "1", "Name", "Artist"),
        ("word", None, b"AC", "1", "Name", "Artist"),
        ("punct", None, b"/", "1", "Name", "Artist"),
    ]
    assert toks[2].to_dict()["column"] == "Name"
    # super=True lists the units at every scale in place of the tokens.
    units = trex.tokens(path=db / "Artist", super=True)
    assert (units[0].layer, units[0].role, units[0].fields["rowid"], units[0].fields["cells"], units[0].member) == ("supertokens", "row", "1", "2", "Artist")
    assert any(u.role == "cell" and u.fields.get("column") == "Name" and u.fields.get("value") == '"AC/DC"' for u in units)
    assert {u.role for u in units} >= {"row", "cell", "plain", "page", "subtree"}
    assert repr(units[0]).startswith("Unit(layer='supertokens', role='row'")
    # The database itself lists every member's tokens, each naming its table.
    members = {t.member for t in trex.tokens(path=db)}
    assert {"sqlite_schema", "Artist", "Album", "Track"} <= members
    with pytest.raises(TypeError, match="unexpected keyword argument 'supertokens'"):
        trex.tokens(path=db / "Artist", supertokens=True)


def test_a_midi_file_reads_as_its_events_with_their_positions_and_units():
    # The corpus's Mutopia prelude, fetched by tools/fetch_corpus.py; absent,
    # the test fails naming the step rather than passing over it.
    mid = corpus("mutopia-bwv846-5", "wtk1-prelude1.mid")
    assert mid.is_file(), f"{mid} is absent: run python tools/fetch_corpus.py"
    # The file reads as its events merged by tick, one token an event, a
    # text event's words after its head; every token carries its track, tick
    # and time, an event its own fields too.
    toks = trex.tokens(path=mid)
    assert (toks[0].kind, toks[0].value, toks[0].fields) == ("track_name", "control track", {"track": 1, "len": 13, "tick": 0, "time": 0.0})
    assert (toks[1].kind, toks[1].text, toks[1].fields) == ("word", b"control", {"track": 1, "tick": 0, "time": 0.0})
    tempo = next(t for t in toks if t.kind == "tempo")
    assert (tempo.value, tempo.fields["tempo"]) == (Decimal("60"), 1000000)
    note = next(t for t in toks if t.kind == "note_on")
    assert set(note.fields) == {"track", "channel", "pitch", "velocity", "tick", "time"}
    assert isinstance(note.value, str) and note.fields["pitch"] >= 0
    assert toks[0].to_dict()["fields"]["track"] == 1
    # The units at every scale: bars, beats, chords and notes.
    units = trex.tokens(path=mid, super=True)
    assert (units[0].layer, units[0].role, units[0].fields["number"], units[0].fields["meter"], units[0].fields["tempo"]) == ("supertokens", "measure", "1", "4/4", "60.000")
    assert {u.role for u in units} >= {"measure", "beat", "chord", "note"}
    # A track as a member, by its number and by its name.
    assert {t.fields["track"] for t in trex.tokens(path=mid / "2")} == {2}
    assert {t.fields["track"] for t in trex.tokens(path=mid / "upper:")} == {3}
    assert trex.tokens("retry 3")[0].fields == {}


def test_a_json_text_reads_as_its_values_with_their_paths_and_units(tmp_path):
    data = tmp_path / "data.json"
    data.write_text('{"user": {"name": "alice smith", "tags": ["a", "b"], "age": 30, "ok": true, "x": null}}', encoding="utf-8")
    # One token a value or a member's name, a string's words after its head,
    # each with its path.
    toks = trex.tokens(path=data)
    assert [(t.kind, t.value, t.path) for t in toks[:5]] == [
        ("name", "user", "/user"),
        ("name", "name", "/user/name"),
        ("string", "alice smith", "/user/name"),
        ("word", None, "/user/name"),
        ("word", None, "/user/name"),
    ]
    assert [(t.kind, t.text, t.path) for t in toks if t.kind in ("number", "boolean", "null")] == [
        ("number", "30", "/user/age"),
        ("boolean", "true", "/user/ok"),
        ("null", "null", "/user/x"),
    ]
    assert toks[2].to_dict()["path"] == "/user/name"
    # super=True lists the root object, the objects, arrays and members
    # inside it, and the groupings of the words inside each string.
    units = trex.tokens(path=data, super=True)
    assert (units[0].layer, units[0].role, units[0].fields["keys"], units[0].fields["path"]) == ("supertokens", "object", "1", "")
    name = next(u for u in units if u.role == "member" and u.fields["name"] == "name")
    assert (name.layer, name.fields["path"], name.fields["type"], name.fields["depth"]) == ("members", "/user/name", "string", "2")
    assert {u.role for u in units} >= {"object", "array", "member", "plain"}
    # One record a line: each path is led by its line.
    lines = tmp_path / "data.jsonl"
    lines.write_text('{"id": 1}\n{"id": 2}\n', encoding="utf-8")
    assert [t.path for t in trex.tokens(path=lines)] == ["/1/id", "/1/id", "/2/id", "/2/id"]
    found = trex.detect(path=lines)
    assert (found.types[0].name, found.types[0].fields["records"], found.types[0].lens) == ("jsonl", 2, "jsonl")
    # A line that is not a JSON text, as a log cut short ends with, is a record
    # of its own read as text, its tokens the standard cut's with its path.
    cut = tmp_path / "cut.jsonl"
    cut.write_text('{"id": 1}\n{"id": 2}\n{"id": 3, "na', encoding="utf-8")
    assert [(t.kind, t.text, t.path) for t in trex.tokens(path=cut, lens="jsonl")][-2:] == [("punct", '"', "/3"), ("word", "na", "/3")]
    record = [u for u in trex.tokens(path=cut, lens="jsonl", super=True) if u.role == "record"][-1]
    assert (record.fields["path"], record.fields["type"], record.fields["len"]) == ("/3", "text", "0")
    assert trex.tokens("retry 3")[0].path is None


def test_a_table_reads_as_records_of_members_with_their_paths(tmp_path):
    data = tmp_path / "people.csv"
    data.write_text("id,name,email\n1,alice,alice@example.org\n2,bob,bob@example.org\n", encoding="utf-8")
    # A header field is a name and any other field a string with its words
    # after it, each with its /row/column path, the header as row 1.
    toks = trex.tokens(path=data)
    assert [(t.kind, t.value, t.path) for t in toks[:5]] == [
        ("name", "id", "/1/id"),
        ("name", "name", "/1/name"),
        ("name", "email", "/1/email"),
        ("string", "1", "/2/id"),
        ("number", Decimal("1"), "/2/id"),
    ]
    assert [t.path for t in toks if t.kind == "email"] == ["/2/email", "/3/email"]
    records = [u for u in trex.tokens(path=data, super=True) if u.role == "record"]
    assert [(u.fields["line"], u.fields["path"], u.fields["len"]) for u in records] == [("2", "/2", "3"), ("3", "/3", "3")]
    found = trex.detect(path=data)
    assert (found.types[0].name, found.types[0].fields["header"], found.types[0].lens) == ("csv", True, "csv")


def test_an_xml_document_reads_as_records_of_members_with_their_xpaths(tmp_path):
    data = tmp_path / "catalog.xml"
    data.write_text("<!DOCTYPE c [<!ENTITY e 'two words'>]><c><b id='&e;'>x</b><b/><!--note--></c>", encoding="utf-8")
    # A name for each start tag and attribute, an end tag's name of its own
    # kind, a string head for each value, an entity's reference kept as
    # written and a token of its own whose value is the entity's name, each at its
    # XPath; a warning names the entity with the bytes its text would take.
    kept = "the entity &e; is kept as written; replaced, it would take 9 bytes"
    with pytest.warns(trex.TrexWarning, match=kept):
        toks = trex.tokens(path=data)
    assert [(t.value, t.path) for t in toks if t.kind == "name"] == [("c", "/c"), ("b", "/c/b[1]"), ("id", "/c/b[1]/@id"), ("b", "/c/b[2]")]
    assert [(t.value, t.path) for t in toks if t.kind == "string"] == [("&e;", "/c/b[1]/@id"), ("x", "/c/b[1]/text()")]
    assert [(t.value, t.path) for t in toks if t.kind == "reference"] == [("e", "/c/b[1]/@id")]
    assert [t.path for t in toks if t.kind == "endtag"] == ["/c/b[1]", "/c"]
    assert [(t.value, t.path) for t in toks if t.kind == "comment"] == [("note", "/c/comment()")]
    with pytest.warns(trex.TrexWarning, match=kept):
        units = trex.tokens(path=data, super=True)
    records = [u for u in units if u.role == "record"]
    assert [(u.fields["name"], u.fields["path"], u.fields["len"]) for u in records] == [("c", "/c", "2"), ("b", "/c/b[1]", "0"), ("b", "/c/b[2]", "0")]
    assert [(u.fields["name"], u.fields["path"], u.fields["replaced"]) for u in units if u.role == "reference"] == [("e", "/c/b[1]/@id", "9")]
    found = trex.detect(path=data)
    assert (found.types[0].name, found.types[0].fields["root"], found.types[0].lens) == ("xml", "c", "xml")


def test_an_xml_entity_whose_text_is_outside_the_file_reads_as_written_with_a_warning(tmp_path):
    data = tmp_path / "page.xml"
    data.write_text("<!DOCTYPE p SYSTEM 'p.dtd'><p>&nbsp;</p>", encoding="utf-8")
    # The external subset is not read, so the reference stays as written, a
    # reference token at a path of its own, and a warning names the entity.
    with pytest.warns(trex.TrexWarning, match="the entity &nbsp; is declared nowhere TREX reads, so its references are kept as written"):
        toks = trex.tokens(path=data)
    assert [(t.value, t.path) for t in toks if t.kind == "reference"] == [("nbsp", "/p/reference()")]
    assert [t for t in toks if t.kind == "string"] == []


def test_a_yaml_stream_reads_as_documents_of_members_with_their_paths(tmp_path):
    data = tmp_path / "config.yaml"
    data.write_text("a: x y\nb: &n 1\nc: *n\nd: !!str 2 # c\n---\n- z\n", encoding="utf-8")
    # A key's name, a head for each value, an anchor by its name, an alias by
    # the anchor it names and a tag as it resolves, each at its path, led by
    # its document's number; the comment after the first document's last
    # entry is in that document's mapping.
    toks = trex.tokens(path=data)
    assert [(t.value, t.path) for t in toks if t.kind == "name"] == [("a", "/0/a"), ("b", "/0/b"), ("c", "/0/c"), ("d", "/0/d")]
    assert [(t.value, t.path) for t in toks if t.kind == "string"] == [("x y", "/0/a"), ("2", "/0/d"), ("z", "/1/0")]
    assert [(t.kind, t.value, t.path) for t in toks if t.kind in ("anchor", "alias", "tag")] == [
        ("anchor", "n", "/0/b"),
        ("alias", "n", "/0/c"),
        ("tag", "tag:yaml.org,2002:str", "/0/d"),
    ]
    assert [(t.value, t.path) for t in toks if t.kind == "comment"] == [(" c", "/0")]
    records = [u for u in trex.tokens(path=data, super=True) if u.role == "record"]
    assert [(u.fields["line"], u.fields["path"], u.fields["type"], u.fields.get("tail")) for u in records] == [("1", "/0", "object", "4"), ("5", "/1", "array", None)]
    found = trex.detect(path=data)
    assert (found.types[0].name, found.types[0].fields["root"], found.types[0].fields["documents"], found.types[0].lens) == ("yaml", "object", 2, "yaml")


def test_a_mesh_reads_as_its_values_with_its_faces_and_vertices_as_units(tmp_path):
    import struct

    ply = tmp_path / "tri.ply"
    ply.write_text(
        "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\n"
        "element face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0 255\n1 0 0 0\n0 1 0 9\n3 0 1 2\n",
        encoding="utf-8",
    )
    # A PLY's records are its units, each read by its properties' names.
    units = trex.tokens(path=ply, super=True)
    assert [u.role for u in units] == ["vertex", "vertex", "vertex", "face"]
    assert units[2].fields == {"index": "2", "x": "0", "y": "1", "z": "0", "red": "9"}
    assert units[3].fields == {"index": "0", "corners": "3"}
    found = trex.detect(path=ply).types[0]
    assert (found.name, found.category, found.lens) == ("ply", "model", "ply")
    assert (found.fields["encoding"], found.fields["vertices"], found.fields["faces"], found.fields["elements"]) == ("ascii", 3, 1, 2)
    # A binary STL's numbers are values of their own forms, its facet a unit
    # with its corners as a layer of vertices.
    stl = tmp_path / "facet.stl"
    stl.write_bytes(b"made in a test".ljust(80, b" ") + struct.pack("<I12fH", 1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 7))
    values = [t for t in trex.tokens(path=stl) if t.kind == "value"]
    assert (len(values), values[0].value, values[-1].value) == (14, 1, 7)
    units = trex.tokens(path=stl, super=True)
    assert [(u.layer, u.role) for u in units] == [("supertokens", "face"), ("vertices", "vertex"), ("vertices", "vertex"), ("vertices", "vertex")]
    assert units[0].fields == {"index": "0", "corners": "3", "nx": "0", "ny": "0", "nz": "1", "attribute": "7"}
    assert units[2].fields == {"index": "1", "x": "1", "y": "0", "z": "0"}
    assert trex.detect(path=stl).types[0].category == "model"


def test_a_dicom_files_tokens_are_at_their_elements_paths():
    # Through the dicom lens each token is at the path of its element: the
    # element's keyword where the data dictionary has one, else its tag's
    # eight hex digits, as PS3.18 writes a private tag; and each element is
    # a member named by the same step and typed by its VR.
    ct = corpus("pydicom-20aa4b7", "src", "pydicom", "data", "test_files", "CT_small.dcm")
    toks = trex.tokens(path=ct, lens="dicom")
    assert b"CompressedSamples" in [t.text for t in toks if t.path == "/PatientName"]
    assert b"CT01" in [t.text for t in toks if t.path == "/00091002"]
    assert [t for t in toks if t.path == "/00100010"] == []
    members = {u.fields["path"]: u.fields for u in trex.tokens(path=ct, lens="dicom", super=True) if u.role == "member"}
    assert (members["/PatientName"]["name"], members["/PatientName"]["type"]) == ("PatientName", "PN")
    assert (members["/00091002"]["name"], members["/00091002"]["type"]) == ("00091002", "SH")


def test_a_library_declares_a_lens_and_its_test_lines(tmp_path):
    # "//5oAGkA" is base64 for "hi" in UTF-16 behind a byte order mark.
    lib = trex.Library()
    lib.declare("lens b64text = base64 text")
    lib.declare('test lens b64text accepts "//5oAGkA" as "hi" rejects "a-b c"')
    assert [t.text for t in trex.tokens("//5oAGkA", lens="b64text", lib=lib)] == ["hi"]
    outcomes = lib.test()
    assert [(type(o).__name__, o.name, o.passed) for o in outcomes] == [("LensTest", "b64text", True)]
    assert (outcomes[0].accepts, outcomes[0].rejects) == ([b"//5oAGkA"], [b"a-b c"])
    assert repr(outcomes[0]) == "LensTest(name='b64text', passed=True)"
    # A pattern file declares one too, and its test lines come back in line
    # order, a failed expectation saying what the lens read.
    defs = tmp_path / "lenses.trex"
    defs.write_text('let rhs = \\N\ntest rhs accepts "42"\nlens b64 = base64\ntest lens b64 accepts "aGk=" as "ho"\n')
    outcomes = trex.Library.load(defs).test()
    assert [type(o).__name__ for o in outcomes] == ["AtomTest", "LensTest"]
    assert outcomes[1].failures == ['accepts "aGk=" as "ho": read through base64 standard as "hi"']
    with pytest.raises(ValueError, match="TREX ships a lens named text"):
        trex.Library().declare("lens text = base64")


def test_lenses_lists_the_shipped_lenses_then_the_declared_ones(tmp_path):
    assert [(lens.name, lens.kind, lens.source) for lens in trex.lenses()] == [
        ("standard", "cut", "shipped"),
        ("compress", "cut", "shipped"),
        ("text", "unwrap", "shipped"),
        ("base64", "unwrap", "shipped"),
        ("gzip", "unwrap", "shipped"),
        ("zlib", "unwrap", "shipped"),
        ("deflate", "unwrap", "shipped"),
        ("xz", "unwrap", "shipped"),
        ("lzip", "unwrap", "shipped"),
        ("bzip2", "unwrap", "shipped"),
        ("zstd", "unwrap", "shipped"),
        ("lzw", "unwrap", "shipped"),
        ("brotli", "unwrap", "shipped"),
        ("wav", "unwrap", "shipped"),
        ("aiff", "unwrap", "shipped"),
        ("flac", "unwrap", "shipped"),
        ("dsf", "unwrap", "shipped"),
        ("bmp", "unwrap", "shipped"),
        ("png", "unwrap", "shipped"),
        ("gif", "unwrap", "shipped"),
        ("jpeg", "unwrap", "shipped"),
        ("tiff", "unwrap", "shipped"),
        ("midi", "unwrap", "shipped"),
        ("rmi", "unwrap", "shipped"),
        ("candump", "unwrap", "shipped"),
        ("stl", "unwrap", "shipped"),
        ("ply", "unwrap", "shipped"),
        ("gltf", "unwrap", "shipped"),
        ("samples", "cut", "shipped"),
        ("pixels", "cut", "shipped"),
        ("bits", "cut", "shipped"),
        ("mesh", "cut", "shipped"),
        ("rows", "cut", "shipped"),
        ("instructions", "cut", "shipped"),
        ("events", "cut", "shipped"),
        ("json", "cut", "shipped"),
        ("jsonl", "cut", "shipped"),
        ("csv", "cut", "shipped"),
        ("tsv", "cut", "shipped"),
        ("xml", "cut", "shipped"),
        ("yaml", "cut", "shipped"),
        ("dicom", "cut", "shipped"),
        ("detect", "unwrap", "shipped"),
    ]
    # A declared lens's kind is read from its expression, and its what is
    # the expression as written.
    lib = trex.Library()
    lib.lens("b64text", "base64 text")
    lib.lens("maybe", "standard | text")
    declared = trex.lenses(lib=lib)[len(trex.lenses()):]
    assert [(lens.name, lens.kind, lens.source, lens.what) for lens in declared] == [
        ("b64text", "unwrap", "library", "base64 text"),
        ("maybe", "mixed", "library", "standard | text"),
    ]
    assert repr(declared[0]) == "Lens(name='b64text', kind='unwrap')"
    assert [t.text for t in trex.tokens("//5oAGkA", lens="b64text", lib=lib)] == ["hi"]
    with pytest.raises(ValueError, match="a lens named b64text is declared here already"):
        lib.lens("b64text", "base64")
    lib.lens("b64text", "base64", replace=True)
    assert [t.text for t in trex.tokens("aGk=", lens="b64text", lib=lib)] == ["hi"]
    with pytest.raises(ValueError, match="no way through compress base64 reads an input"):
        lib.lens("never", "compress base64")
    defs = tmp_path / "lenses.trex"
    defs.write_text("lens fromfile = text\n")
    assert trex.lenses(lib=trex.Library.load(defs))[-1].source.endswith("lenses.trex")


def test_detect_names_what_an_input_is_with_its_evidence(tmp_path):
    found = trex.detect("TTEuNSAtLjU=")
    assert [t.name for t in found.types] == ["base64", "text"]
    payload = found.types[0]
    assert (payload.strength, payload.lens) == ("read", "base64")
    assert payload.inner.types[0].name == "text"
    # Every type is of a category and carries the fields its header or its
    # structure gives, as a dict of its own.
    assert (payload.category, payload.fields) == ("encoded", {"decoded_bytes": 8})
    payload.fields["decoded_bytes"] = 0
    assert payload.fields == {"decoded_bytes": 8}
    text = found.types[1]
    assert (text.category, text.fields["encoding"], text.fields["lines"], text.fields["line_ending"]) == ("text", "utf-8", 1, "none")
    assert isinstance(text.fields["entropy"], float)
    assert found.lines()[0].startswith("[0..12] encoded/base64 (read) decoded_bytes=8: ")
    # The regions partition the input, and a region's span counts characters
    # of a str and bytes of bytes.
    text = 'é {"a": 1}'
    found = trex.detect(text)
    assert [(r.types[0].name, r.start, r.end) for r in found.regions] == [("text", 0, 2), ("json", 2, 10)]
    region = found.regions[1]
    assert text[region.start : region.end] == '{"a": 1}'
    assert (region.regions, trex.detect(text.encode()).regions[1].start) == ([], 3)
    # A payload inside an object is inside the object's region.
    nested = trex.detect('x {"k": "aGVsbG8gd29ybGQhIQ=="} y')
    assert [r.types[0].name for r in nested.regions[1].regions] == ["base64"]
    assert nested.regions[1].to_dict()["regions"][0]["start"] == 9
    # A file is read as its bytes, binary included: here gzip's own output.
    packed = tmp_path / "notes.gz"
    packed.write_bytes(gzip.compress(b"retry 3 times in 1500ms\n"))
    found = trex.detect(path=packed)
    assert found.types[0].to_dict()["evidence"] == ["signature at 0", "header fields at 2", "PRONOM signature 201 at 0, anchored at the start"]
    assert found.types[-1].name == "data"
    with pytest.raises(TypeError, match="one of them"):
        trex.detect()


def test_detection_names_the_formats_the_registry_knows():
    # The corpus's file-type fixtures, fetched by tools/fetch_corpus.py;
    # absent, the test fails naming the step rather than passing over it.
    fixtures = corpus("file-type-7702ad1", "fixture")
    assert fixtures.is_dir(), f"{fixtures} is absent: run python tools/fetch_corpus.py"
    # A Word document is named by the registry's container signature over
    # the members of the ZIP archive it is packed as, with the registry's
    # identifier, name, version and MIME type as fields, before the archive.
    word = trex.detect(path=fixtures / "fixture.docx")
    assert [(t.name, t.category, t.strength) for t in word.types[:2]] == [("docx", "document", "confirmed"), ("zip", "archive", "confirmed")]
    assert (word.types[0].fields["puid"], word.types[0].fields["name"], word.types[0].fields["version"]) == ("fmt/412", "Microsoft Word for Windows", "2007 onwards")
    assert word.types[0].what == "Microsoft Word for Windows"
    # A format TREX has no reader of its own for is a type at the signature
    # strength, named by its extension in the registry's category.
    mpeg = trex.detect(path=fixtures / "fixture.ps.mpg")
    assert (mpeg.types[0].name, mpeg.types[0].category, mpeg.types[0].strength, mpeg.types[0].fields["puid"]) == ("mpeg", "video", "signature", "x-fmt/385")
    # A format TREX reads itself carries the registry's fields on its own type.
    png = trex.detect(path=fixtures / "fixture.png")
    assert (png.types[0].name, png.types[0].strength) == ("png", "confirmed")
    assert png.types[0].fields["puid"].startswith("fmt/")
    assert png.types[0].fields["width"] == 200
    # A Compound File is read as its streams, each a member named by its
    # storage path, and the registry's OLE2 container signature over them
    # names the Excel workbook before the Compound File it is packed as.
    book = trex.detect(path=fixtures / "fixture.xls.cfb")
    assert [(t.name, t.category, t.strength) for t in book.types[:2]] == [("xls", "document", "confirmed"), ("cfb", "archive", "confirmed")]
    assert (book.types[0].fields["puid"], book.types[1].fields["streams"], book.types[1].fields["root_clsid"]) == ("fmt/61", 5, "00020810-0000-0000-c000-000000000046")
    members = {t.member for t in trex.tokens(path=fixtures / "fixture.xls.cfb", binary=True)}
    assert {"Workbook", "CompObj", "Ole", "SummaryInformation", "DocumentSummaryInformation"} == members
    # A PNG reads through its lens: the pixels decoded and cut one token a
    # pixel; an animated PNG is its frames, each a PNG of its own.
    picture = trex.detect(path=fixtures / "fixture.png")
    assert (picture.types[0].name, picture.types[0].lens, picture.types[0].fields["decoded_bytes"]) == ("png", "png", 79800)
    assert len(trex.tokens(path=fixtures / "fixture.png", binary=True)) == 200 * 133
    animation = trex.detect(path=fixtures / "fixture.apng")
    assert (animation.types[0].fields["frames"], animation.types[0].fields["puid"]) == (20, "fmt/935")
    frames = {t.member for t in trex.tokens(path=fixtures / "fixture.apng", binary=True)}
    assert frames == {str(n) for n in range(1, 21)}
    # A GIF reads through its lens, the LZW codes decoded into the stored
    # indexes with the color table after them; one of several images counts
    # its frames and loops whole and is its frames opened, each a GIF of its
    # own.
    gif = trex.detect(path=fixtures / "fixture.gif")
    assert (gif.types[0].name, gif.types[0].lens, gif.types[0].fields["decoded_bytes"], gif.types[0].fields["puid"]) == ("gif", "gif", 200 * 133 + 128 * 4, "fmt/4")
    assert len(trex.tokens(path=fixtures / "fixture.gif", binary=True)) == 200 * 133
    welcome = fixtures.parents[1] / "giflib-5.2.2" / "pic" / "welcome2.gif"
    animation = trex.detect(path=welcome)
    assert (animation.types[0].fields["frames"], animation.types[0].fields["loops"], animation.types[0].fields["decoded_bytes"]) == (6, 1000, 290 * 48 + 256 * 4)
    frames = {t.member for t in trex.tokens(path=welcome, binary=True)}
    assert frames == {str(n) for n in range(1, 7)}
    # A JPEG reads through its lens whatever its coding process: the
    # fixture's baseline scan and a JPEG-LS file.
    jpeg = trex.detect(path=fixtures / "fixture.jpg")
    assert (jpeg.types[0].name, jpeg.types[0].lens, jpeg.types[0].fields["process"], jpeg.types[0].fields["decoded_bytes"]) == ("jpeg", "jpeg", "baseline", 79800)
    assert len(trex.tokens(path=fixtures / "fixture.jpg", binary=True)) == 200 * 133
    lossless = trex.detect(path=fixtures / "fixture-hp1.jls")
    assert (lossless.types[0].name, lossless.types[0].fields["process"], lossless.types[0].fields["decoded_bytes"]) == ("jpeg", "jpeg_ls", 225 * 225 * 3)
    # A TIFF reads through its lens, and a raw photo of four directories has
    # each directory as a member.
    tiff = trex.detect(path=fixtures / "fixture-little-endian.tif")
    assert (tiff.types[0].name, tiff.types[0].lens, tiff.types[0].fields["compression"], tiff.types[0].fields["decoded_bytes"]) == ("tiff", "tiff", "none", 79800)
    assert len(trex.tokens(path=fixtures / "fixture-little-endian.tif", binary=True)) == 200 * 133
    raw = trex.detect(path=fixtures / "fixture.cr2")
    assert (raw.types[0].fields["directories"], raw.types[0].fields["decoded_bytes"]) == (4, 1936 * 1288 * 3)
    two = fixtures.parents[1] / "libtiff-pics-3.8.0" / "dscf0013.tif"
    members = {t.member for t in trex.tokens(path=two, binary=True)}
    assert members == {"1", "2"}
    # A compressed stream reads through its lens with what it decodes to detected
    # inside it; a 7z archive and a compressed tar walk to their members; a
    # brotli stream, which has no signature, is named by a whole decode.
    xz = trex.detect(path=fixtures / "fixture.tar.xz")
    assert (xz.types[0].name, xz.types[0].lens, xz.types[0].fields["check"], xz.types[0].fields["decoded_bytes"]) == ("xz", "xz", "crc64", 10240)
    assert xz.types[0].inner.types[0].name == "tar"
    bz2 = trex.detect(path=fixtures / "fixture.bz2")
    assert (bz2.types[0].name, bz2.types[0].lens, bz2.types[0].inner.types[0].name) == ("bzip2", "bzip2", "jpeg")
    seven = trex.detect(path=fixtures / "fixture.7z")
    assert (seven.types[0].name, seven.types[0].fields["method"], seven.types[0].fields["entries"], seven.types[0].fields["encrypted"]) == ("7z", "LZMA,BCJ", 1, False)
    assert {t.member for t in trex.tokens(path=fixtures / "fixture.7z", binary=True)} == {"test.jpg"}
    assert {t.member for t in trex.tokens(path=fixtures / "fixture.tar.xz", binary=True)} == {"test.jpg"}
    brotli = trex.detect(path=fixtures.parents[1] / "brotli-v1.0.9" / "quickfox.compressed")
    assert (brotli.types[0].name, brotli.types[0].lens, brotli.types[0].fields["decoded_bytes"]) == ("brotli", "brotli", 43)
    # An AIFF-C and a FLAC read through their lenses; the A-law AIFF-C is
    # unwrapped with its encoding named, and the FLAC's samples are detected
    # as PCM inside it and listed one token a sample.
    aiff = trex.detect(path=fixtures / "fixture.aif")
    assert (aiff.types[0].name, aiff.types[0].lens, aiff.types[0].fields["encoding"], aiff.types[0].fields["decoded_bytes"]) == ("aiff", "aiff", "alaw", 46986)
    flac = trex.detect(path=fixtures / "fixture.flac")
    assert (flac.types[0].name, flac.types[0].lens, flac.types[0].fields["bits_per_sample"], flac.types[0].fields["decoded_bytes"]) == ("flac", "flac", 16, 216096)
    assert flac.types[0].inner.types[0].name == "pcm"
    assert len(trex.tokens(path=fixtures / "fixture.flac", binary=True)) == 108048
    # The containers detect through TREX's own readers with their fields,
    # the registry's PUID riding on the type.
    mkv = trex.detect(path=fixtures / "fixture.mkv")
    assert (mkv.types[0].name, mkv.types[0].category, mkv.types[0].fields["encoding"], mkv.types[0].fields["width"], mkv.types[0].fields["audio_encoding"], mkv.types[0].fields["puid"]) == ("mkv", "video", "h264", 640, "aac", "fmt/569")
    avi = trex.detect(path=fixtures / "fixture.avi")
    assert (avi.types[0].name, avi.types[0].category, avi.types[0].fields["encoding"], avi.types[0].fields["frame_rate"]) == ("avi", "video", "msmpeg4v2", 23.81)
    mp3 = trex.detect(path=fixtures / "fixture-bad-offset-10.mp3")
    assert (mp3.types[0].name, mp3.types[0].fields["sample_rate"], mp3.types[0].fields["layer"], mp3.types[0].fields["id3"]) == ("mp3", 8000, 3, "2.3")
    ts = trex.detect(path=fixtures / "fixture-raw.mts")
    assert (ts.types[0].name, ts.types[0].fields["packet_size"], ts.types[0].fields["encoding"], ts.types[0].fields["audio_encoding"]) == ("mpegts", 188, "h264", "ac3")
    # An MP4 carries the movie's fields beside its brands, and a QuickTime
    # movie with no file type box is read by its box walk.
    m4v = trex.detect(path=fixtures / "fixture.m4v")
    assert (m4v.types[0].name, m4v.types[0].fields["brand"], m4v.types[0].fields["streams"], m4v.types[0].fields["encoding"], m4v.types[0].fields["audio_encoding"]) == ("mp4", "M4V", 2, "h264", "aac")
    quicktime = trex.detect(path=fixtures / "fixture-mjpeg.mov")
    assert (quicktime.types[0].name, quicktime.types[0].strength, quicktime.types[0].fields["encoding"], quicktime.types[0].fields["frame_rate"]) == ("mp4", "confirmed", "mjpeg", 10)
    # A walk hands a media container over as its streams, each a member named
    # by its kind.
    assert {t.member for t in trex.tokens(path=fixtures / "fixture.mkv", binary=True)} == {"video", "audio"}
    assert {t.member for t in trex.tokens(path=fixtures / "fixture.m4v", binary=True)} == {"video", "audio"}


def test_magnitude_reads_the_numbers_of_a_lens(tmp_path):
    def pcm(*samples):
        return b"".join(v.to_bytes(2, "little", signed=True) for v in samples)

    samples = pcm(0, 0, 8, -16, 24, 500)
    lens = "samples{bits=16,channels=1}"
    n = trex.axes.magnitude(samples, numbers=True, lens=lens).numbers
    assert (n.count, n.unread, n.zeros, n.step) == (6, 0, 2, Decimal("4"))
    assert n.leading == [1, 1, 0, 0, 1, 0, 0, 1, 0]
    # 8, 16, 24 and 500 set bits 2 to 8 between them.
    assert (n.kinds, n.or_bits, n.low_zero_bits, n.high_bits, n.width) == ({"sample": 6}, 0x1FC, 2, 9, 16)
    # A trex.Input keeps the lens's reading, and reads the same numbers.
    held = trex.Input(samples)
    for _ in range(2):
        assert trex.axes.magnitude(held, numbers=True, lens=lens).numbers.to_dict() == n.to_dict()
    # A lens reads a file's own bytes, binary or opening with a UTF-16 mark.
    path = tmp_path / "pcm.bin"
    path.write_bytes(samples)
    of_file = trex.axes.magnitude(path=path, numbers=True, lens=lens)
    assert of_file.numbers.to_dict() == n.to_dict()
    assert (of_file.path, of_file.length) == (str(path), 12)
    with pytest.raises(ValueError, match="binary"):
        trex.axes.magnitude(path=path, numbers=True)
    marked = tmp_path / "marked.bin"
    marked.write_bytes(pcm(-257, 8, 16))
    assert trex.axes.magnitude(path=marked, numbers=True, lens=lens).numbers.count == 3
    # Each supertoken of the reading gives the numbers of its tile, the tiles
    # end to end.
    for given in (samples, held):
        report = trex.axes.magnitude(given, numbers=True, lens=lens, grain="super")
        tiles = report.number_tiles
        assert (tiles[0].start, tiles[-1].end) == (0, 6)
        assert all(a.end == b.start for a, b in zip(tiles, tiles[1:]))
        assert (sum(t.count for t in tiles), sum(t.zeros for t in tiles)) == (6, 2)
        assert tiles[0].to_dict().keys() == {"start", "end", "count", "zeros"}
    assert trex.axes.magnitude(samples, numbers=True, lens=lens).number_tiles == []
    # The bits cut makes no supertokens, and a lens needs numbers=True.
    with pytest.raises(ValueError, match="the bits cut makes no supertokens, so grain='super' has none to read; grain='byte' or 'token' reads it"):
        trex.axes.magnitude(samples, numbers=True, lens="bits{width=12}", grain="super")
    assert trex.axes.magnitude(samples, numbers=True, lens="bits{width=12}").numbers.kinds == {"atom": 8}
    with pytest.raises(ValueError, match="lens= reads the numbers, which numbers=True asks for"):
        trex.axes.magnitude(samples, lens=lens)
    with pytest.raises(ValueError):
        trex.axes.magnitude(samples, numbers=True, lens="mesh")
    with pytest.raises(ValueError, match="pcm.bin: "):
        trex.axes.magnitude(path=path, numbers=True, lens="mesh")


def test_the_token_axes_read_magnitude_nesting_and_trend():
    m = trex.axes.magnitude("size 12 then 12000000 then 3")
    assert (m.path, m.length, m.tokens) == (None, 28, 6)
    assert (m.peak.text, m.peak.offset) == ("12000000", 13)
    assert m.peak.magnitude == pytest.approx(7.0792, abs=1e-4)
    # A jump is a change of at least three orders from the token before.
    assert [(f.text, f.offset) for f in m.jumps] == [("12000000", 13), ("then", 22)]
    assert m.frames == []
    assert [f.text for f in trex.axes.magnitude("a 1", detail=True).frames] == ["a", "1"]
    # numbers=True reads what the numbers share below their values: the step is
    # the largest value each is a whole multiple of, exact at any size.
    from decimal import Decimal

    n = trex.axes.magnitude("price 0.05 then 1.00 and 2.35", numbers=True).numbers
    assert (n.count, n.unread, n.zeros, n.decimals, n.finest) == (3, 0, 0, 2, -2)
    assert n.step == Decimal("0.05")
    assert n.leading == [1, 1, 0, 0, 1, 0, 0, 0, 0]
    assert n.law_distance == pytest.approx(0.098599, abs=1e-5)
    assert trex.axes.magnitude("a 1").numbers is None
    assert trex.axes.magnitude("1e999999 0.001", numbers=True).numbers.step == Decimal("0.001")
    held = trex.Input("12 18 30 " * 1000)
    assert trex.axes.magnitude(held, numbers=True).numbers.to_dict()["step"] == Decimal("6")
    # At the supertoken grain each supertoken reads over its tile: three lines
    # of one number apiece, log10 of 1, 10^6 and 2.
    text = "1\n1000000\n2"
    units = trex.axes.magnitude(text, grain="super", numbers=True)
    assert units.grain == "super" and trex.axes.magnitude(text).grain == "token"
    tiles = [(0, "1", 1, 0.0, 1), (2, "1000000", 1, 6.0, 1), (10, "2", 1, 0.301, 1)]
    assert [(s.offset, s.text, s.tokens, round(s.mean, 3), s.numbers) for s in units.supertokens] == tiles
    assert sum(s.energy for s in units.supertokens) == pytest.approx(units.total_energy, rel=1e-6)
    assert trex.axes.magnitude(text).supertokens == []
    kept = trex.axes.magnitude(trex.Input(text), grain="super", numbers=True)
    assert [(s.offset, s.text, s.tokens, round(s.mean, 3), s.numbers) for s in kept.supertokens] == tiles
    # A text's numbers are of no unit but text.
    t = trex.axes.magnitude("a 8", numbers=True).numbers
    assert (t.kinds, t.or_bits, t.low_zero_bits, t.high_bits, t.width) == ({}, None, None, None, None)

    s = trex.axes.stress('{"a": [1, {"b": [2, 3]}]}')
    assert (s.max_depth, s.peak_load.text) == (4, "]")
    assert [(f.text, f.depth) for f in s.peaks] == [("1", 2), ('"b"', 3), ("2", 4), ("3", 4)]
    assert [(f.text, f.offset) for f in s.fractures] == [("]", 21)]
    # An unpaired bracket opens no level.
    assert (trex.axes.stress("(x").max_depth, trex.axes.stress("(x)").max_depth) == (0, 1)
    # indentation=True reads the nesting the lines' indentation writes: two
    # levels open and one closes, four spaces a level.
    ind = trex.axes.stress("def f(x):\n    if x:\n        return 1\n\n    return 2\n", indentation=True).indentation
    assert (ind.lines, ind.blank, ind.indented, ind.step, ind.widest, ind.deepest, ind.rise, ind.fall) == (5, 1, 3, 4, 8, 2, 8, 4)
    # unpaired=True reads the brackets the lexer left unpaired: a document
    # cut short leaves its first brace and its square bracket open.
    cut = trex.axes.stress('{"a": [1, 2, {"b": 3}', unpaired=True).unpaired
    assert (cut.count, cut.brackets) == (2, 4)
    kinds = [(k.kind, k.opens, k.closes, k.unpaired_opens, k.unpaired_closes, k.unmet_closes, k.unmet_opens) for k in cut.kinds]
    assert kinds == [("()", 0, 0, 0, 0, 0, 0), ("[]", 1, 0, 1, 0, 0, 1), ("{}", 2, 1, 1, 0, 0, 1)]
    assert [(f.offset, f.text) for f in cut.at] == [(0, "{"), (6, "[")]
    assert trex.axes.stress("a (b").unpaired is None and trex.axes.stress("a").indentation is None
    # A trex.Input keeps both readings in its lattice.
    held = trex.Input('{"a": [1, 2, {"b": 3}')
    assert trex.axes.stress(held, unpaired=True, indentation=True).unpaired.count == 2
    assert held.kept_nbytes > 0
    # At the supertoken grain each supertoken reads over its tile. Under the
    # role cut, named since detection reads these lines as prose, the bracket
    # pair splits the first line into red and blue; the closing bracket is in
    # the next tile, and a bracket's depth is the depth outside its pair.
    text = "red (blue)\nred green\nblue red"
    units = trex.axes.stress(text, grain="super", layer="role", unpaired=True)
    assert units.grain == "super" and trex.axes.stress(text).grain == "token"
    tiles = [(0, "red", 1, 0, 0.0), (5, "blue", 2, 1, 0.5), (11, "red green", 3, 0, 0.0), (21, "blue red", 2, 0, 0.0)]
    assert [(s.offset, s.text, s.tokens, s.max_depth, s.mean_depth) for s in units.supertokens] == tiles
    assert sum(s.tokens for s in units.supertokens) == units.tokens
    assert max(s.max_depth for s in units.supertokens) == units.max_depth
    assert all(s.unpaired == 0 and s.lines is None for s in units.supertokens)
    kept = trex.axes.stress(trex.Input(text), grain="super", layer="role")
    assert [(s.offset, s.text, s.tokens, s.max_depth, s.mean_depth) for s in kept.supertokens] == tiles

    f = trex.axes.flow("1 10 100 1000 10 1")
    assert (f.signal, f.peak_momentum.direction) == ("magnitude", "rising")
    assert [(r.text, r.direction) for r in f.reversals] == [("1", "falling")]
    lengths = trex.axes.flow("a bb ccc dddd", signal="length", detail=True)
    assert [r.direction for r in lengths.frames] == ["steady", "rising", "rising", "rising"]
    with pytest.raises(ValueError, match="signal takes 'magnitude', 'stress' or 'length'"):
        trex.axes.flow("x", signal="speed")


def test_the_relation_axis_reads_the_graph_and_its_canonical_form():
    # Two texts that differ only in the names their brackets bind read the same.
    a = trex.axes.relation("[ x ( x ) ]", canonical=True)
    b = trex.axes.relation("[ y ( y ) ]", canonical=True)
    assert a.canonical == b.canonical == "[ # ( ^0 ) ]"
    assert trex.axes.relation("[ x ( x ) ]").canonical is None
    # references=True reads the numbers that name a length elsewhere: two
    # netstrings, each length ending where the next record's digits start.
    refs = trex.axes.relation("5:hello,5:world,", references=True).references
    assert (refs.numbers, refs.lengths, refs.links, refs.counts, refs.longest) == (2, 2, 1, 0, 2)
    assert refs.chains == [(0, 2)]
    assert refs.lengths_by_chance == pytest.approx(1.125)
    assert (refs.offsets_made, refs.offsets, refs.offsets_by_chance) == (2, 0, pytest.approx(1.0))
    assert trex.axes.relation("5:hello,5:world,").references is None
    # A trex.Input keeps the references it reads, and reads them the same.
    held = trex.Input("5:hello,5:world,")
    kept = trex.axes.relation(held, references=True).references
    assert (kept.numbers, kept.lengths, kept.links, kept.chains) == (2, 2, 1, [(0, 2)])
    assert held.kept_nbytes > 0
    # A chain's offset counts characters of a str.
    assert trex.axes.relation("é 5:hello,5:world,", references=True).references.chains == [(2, 2)]
    # At the supertoken grain each supertoken reads its references over its
    # tile, and the tiles' references add up to the input's.
    text = "5:hello,\n5:world,"
    units = trex.axes.relation(text, grain="super", references=True)
    assert units.grain == "super" and [(s.offset, s.text, s.numbers) for s in units.supertokens] == [(0, "5:hello,", 1), (9, "5:world,", 1)]
    for name in ("numbers", "lengths", "offsets", "counts", "links"):
        assert sum(getattr(s, name) for s in units.supertokens) == getattr(units.references, name), name
    kept = trex.axes.relation(trex.Input(text), grain="super", references=True)
    assert [(s.offset, s.numbers, s.lengths, s.links) for s in kept.supertokens] == [(s.offset, s.numbers, s.lengths, s.links) for s in units.supertokens]
    with pytest.raises(ValueError, match="add references=True"):
        trex.axes.relation(text, grain="super")
    # The reuse of x one level deeper is the holonomy a tree does not have.
    assert (a.max_depth, a.reuse_chords, a.holonomy, a.net_holonomy, a.boundary_closed) == (2, 1, 1, 1, True)
    r = trex.axes.relation("f(x) [y (y)]", detail=True)
    assert [(e.kind, e.from_, e.to) for e in r.edges[:3]] == [
        ("encloses", "f", "x"),
        ("encloses", "y", "y"),
        ("adjacent", "f", "("),
    ]
    assert [(c.from_, c.to, c.residual) for c in r.chords] == [("y", "y", 1)]
    assert (r.frames[0].text, r.frames[0].depth, r.frames[0].enclosure) == ("x", 1, ["f"])
    graph = trex.axes.relation("let x = f(y); g(x, [z (z)])")
    assert graph.cycle_rank == graph.graph_edges - graph.nodes + graph.components
    assert graph.euler == graph.nodes - graph.graph_edges
    assert graph.minimal_cut is not None and graph.minimal_cut <= graph.peak_entanglement


def test_the_recurrence_axes_read_echoes_orbits_and_templates():
    e = trex.axes.echo("GET /a GET /b POST /a GET /c", detail=True)
    assert (e.group, e.keyed, e.distinct, e.novel, e.echoed) == ("identity", 8, 5, 5, 5)
    assert [(x.key, x.count, x.offset) for x in e.echoes] == [("GET", 3, 0), ("a", 2, 5)]
    # GET's gaps of 7 and 15 spread 0.364 of their mean, as far as gaps at random do; a's one
    # gap has no spread.
    get, a = e.echoes
    assert (round(get.dispersion, 3), get.recurrence) == (0.364, "random")
    assert (a.dispersion, a.recurrence) == (None, None)
    # Each keyed token's frame points back at its key's previous occurrence.
    gets = [(f.nth, f.previous) for f in e.frames if f.text == "GET"]
    assert gets == [(1, None), (2, 0), (3, 7)]
    case = trex.axes.echo("Error ERROR error warn", group="case")
    assert [(x.key, x.count) for x in case.echoes] == [("Error", 3)]
    records = trex.axes.echo("alpha: one\nbravo: two\ncharlie: three\ndelta: four\n", structure=True)
    assert [(x.key, x.count) for x in records.structures] == [("kv:W:W", 4)]
    assert [(x.dispersion, x.recurrence) for x in records.structures] == [(None, None)]
    with pytest.raises(ValueError, match="names no group"):
        trex.axes.echo("x", group="color")
    # At the supertoken grain each supertoken reads its echoes over its tile,
    # here the role cut's, named since detection reads these lines as prose:
    # red and blue are new in the first line, green in the second, and every
    # red and blue recurs. The tiles' counts add up to the input's.
    text = "red blue\nred green\nblue red"
    units = trex.axes.echo(text, grain="super", layer="role")
    assert units.grain == "super" and trex.axes.echo(text).supertokens == []
    tiles = [(0, "red blue", 2, 2, 2), (9, "red green", 2, 1, 1), (19, "blue red", 2, 0, 2)]
    assert [(s.offset, s.text, s.tokens, s.novel, s.echoed) for s in units.supertokens] == tiles
    assert (sum(s.novel for s in units.supertokens), sum(s.echoed for s in units.supertokens)) == (units.novel, units.echoed)
    # Under a group the keys fold first: Red and red are one key.
    folded = trex.axes.echo("Red blue\nred green", grain="super", layer="role", group="case")
    assert [(s.novel, s.echoed) for s in folded.supertokens] == [(2, 1), (1, 1)]
    kept = trex.axes.echo(trex.Input(text), grain="super", layer="role")
    assert [(s.offset, s.text, s.tokens, s.novel, s.echoed) for s in kept.supertokens] == tiles

    o = trex.axes.orbit("Cat cat CAT dog", group="case", same_as="CAT", detail=True)
    assert (o.tokens, o.forms, o.orbits) == (4, 4, 2)
    assert [(c.orbit, c.forms) for c in o.classes] == [("cat", ["CAT", "Cat", "cat"]), ("dog", ["dog"])]
    assert [(t.text, t.offset, t.length) for t in o.matches] == [("Cat", 0, 3), ("cat", 4, 3), ("CAT", 8, 3)]
    assert [s.text for s in o.segments] == ["Cat", " ", "cat", " ", "CAT", " ", "dog"]
    shapes = trex.axes.orbit("cat dog bat")
    assert (shapes.group, [(c.orbit, c.forms) for c in shapes.classes]) == ("shape", [("CVC", ["bat", "cat", "dog"])])

    sh = trex.axes.shape("id=1 ok\nid=2 ok\nid=3 fail\nid=4 ok", detail=True)
    assert (sh.group, sh.dominant_period, sh.dominant_strength) == (None, 4, 1.0)
    assert [(r.offset, r.length, r.period) for r in sh.regions] == [(16, 17, 4)]
    # Tokens of one shape share a class.
    words = [f for f in sh.frames if f.text in ("id", "ok", "=")]
    assert words[0].class_ == words[2].class_ != words[1].class_
    # The dominant strength is the strongest frame's.
    assert max(f.period_strength for f in sh.frames if f.period > 0) == sh.dominant_strength
    assert trex.axes.shape("id=1 ok", group="case").group == "case"
    # At the supertoken grain each supertoken lists its tokens' shape classes
    # over its tile, whitespace left out: the classes the frames give, in
    # order.
    text = "id=1 ok\nid=2 ok\nid=3 fail"
    units = trex.axes.shape(text, grain="super", detail=True)
    assert units.grain == "super" and [(s.offset, s.text) for s in units.supertokens] == [(0, "id=1 ok"), (8, "id=2 ok"), (16, "id=3 fail")]
    assert [c for s in units.supertokens for c in s.classes] == [f.class_ for f in units.frames]
    assert units.supertokens[0].classes == units.supertokens[1].classes
    assert trex.axes.shape(trex.Input(text), grain="super").supertokens[2].classes == units.supertokens[2].classes


def test_the_case_group_folds_at_each_width():
    # Each width's orbits are the words Python folds to one text: A to Z as a
    # to z for case/ascii, str.casefold for case/full and str.lower for
    # case/lower. Simple folding has no Python spelling; the long s folds to s
    # by the line "017F; C; 0073" of Unicode's CaseFolding.txt and the sharp s
    # has no C or S line, so under case "is" joins its long-s spelling and
    # "STRASSE" stays apart from its sharp-s spelling.
    text = "is IS iſ STRASSE straße"

    def folded_together(fold):
        by_fold = {}
        for word in text.split():
            by_fold.setdefault(fold(word), []).append(word)
        return sorted((key, sorted(words)) for key, words in by_fold.items() if len(words) > 1)

    def classes(group, over=text):
        return [(c.orbit, c.forms) for c in trex.axes.orbit(over, group=group).classes if len(c.forms) > 1]

    ascii_lowered = lambda word: "".join(chr(ord(c) + 32) if "A" <= c <= "Z" else c for c in word)
    assert classes("case/ascii") == folded_together(ascii_lowered) == [("is", ["IS", "is"])]
    assert classes("case/full") == folded_together(str.casefold) == [("is", ["IS", "is", "iſ"]), ("strasse", ["STRASSE", "straße"])]
    assert classes("case/lower") == folded_together(str.lower) == [("is", ["IS", "is"])]
    assert classes("case") == [("is", ["IS", "is", "iſ"])]
    # Two capital sigmas lowercase to a sigma and a final sigma, and fold to two sigmas.
    assert ("ΣΣ".lower(), "ΣΣ".casefold()) == ("σς", "σσ")
    assert classes("case", "ΣΣ σσ") == [("σσ", ["ΣΣ", "σσ"])]
    assert classes("case/lower", "ΣΣ σσ") == []
    assert trex.axes.orbit(text, group="case/full").group == "case/full"
    assert trex.axes.echo(text, group="case/ascii").group == "case/ascii"
    assert trex.axes.shape(text, group="case/lower").group == "case/lower"

    # A pattern takes the same names, in a scope and in a back-reference.
    def found(pattern, over=text):
        return [m.text for m in trex.Pattern(pattern).scan(over)]

    assert found('(?orbit:case/ascii "is")') == ["is", "IS"]
    assert found('(?orbit:case "is")') == ["is", "IS", "iſ"]
    assert found('(?orbit:case/full "strasse")') == ["STRASSE", "straße"]
    assert found('(?orbit:case "strasse")') == ["STRASSE"]
    assert found(r"\W:w =case/full w", "STRASSE straße") == ["STRASSE straße"]
    assert found(r"\W:w =case w", "STRASSE straße") == []
    # In a byte-pattern (?i) is the simple fold and (?ia) the ASCII one.
    assert found("`(?i)is`") == ["is", "IS", "iſ"]
    assert found("`(?ia)is`") == ["is", "IS"]
    with pytest.raises(ValueError, match="names no group"):
        trex.axes.orbit("x", group="case/simple")
    with pytest.raises(ValueError, match="the flag a narrows the fold of i to the ASCII letters"):
        trex.Pattern("`(?a)is`")
    with pytest.raises(ValueError, match="the case rung folds at ascii, full or lower after a slash"):
        trex.Pattern('(?orbit:case/simple "is")')


def test_the_pair_field_reads_strain_bound_and_classes():
    g = trex.axes.gravity("let x = f(a) ; let y = g(b) ; print x", detail=True)
    assert (g.grain, g.units, len(g.frames)) == ("token", 18, 18)
    # The first unit has nothing before it and no cut before it.
    first = g.frames[0]
    assert (first.text, first.strain, first.strain_percentile, first.bound, first.bound_percentile) == (
        "let",
        None,
        None,
        None,
        None,
    )
    assert all(f.strain is not None and f.bound is not None for f in g.frames[1:])
    assert [f.strain for f in g.strained] == sorted((f.strain for f in g.strained), reverse=True)
    assert [f.bound for f in g.weakest] == sorted(f.bound for f in g.weakest)
    assert (g.strained[0].offset, g.weakest[0].offset) == (4, 36)
    assert len(trex.axes.gravity("let x = f(a) ; let y = g(b) ; print x", top=3).strained) == 3
    assert sorted(g.frames[1].to_dict()) == [
        "bound",
        "bound_percentile",
        "class_",
        "offset",
        "strain",
        "strain_percentile",
        "text",
    ]
    # A byte inside a character takes the character's offset, and the byte grain
    # reads no declarations.
    assert [(f.offset, f.text) for f in trex.axes.gravity("éa", grain="byte", detail=True).frames] == [
        (0, "é"),
        (0, ""),
        (1, "a"),
    ]
    with pytest.raises(ValueError, match="byte grain reads bytes"):
        trex.axes.gravity("x", grain="byte", lib=trex.Library())


def test_the_pair_field_types_tokens_by_their_text_under_a_group():
    text = "alpha beta alpha gamma alpha beta"
    # By kind every word is one type; by its text under identity, three.
    assert trex.axes.gravity(text).types == 1
    g = trex.axes.gravity(text, group="identity")
    assert (g.grain, g.units, g.types) == ("token", 6, 3)
    assert trex.axes.gravity("Alpha alpha ALPHA beta", group="case").types == 2
    with pytest.raises(ValueError, match="which the token grain reads"):
        trex.axes.gravity(text, grain="byte", group="identity")
    with pytest.raises(ValueError, match="names no group"):
        trex.axes.gravity(text, group="nope")


def test_the_pair_field_through_a_kept_input_reads_what_the_text_gives():
    # Over a trex.Input the readings at each grain, and those over the role
    # cut's and a text layer's units, are read from its lattice, the second
    # call from what the first kept; a partition's units are read over the lex
    # it keeps. Each gives what the same text gives with no Input.
    text = ("One is here, two (is) there. Three [is] apart!\n2026-12-10 08:00:01 start\n\n" * 30) + "Last one 42."
    held = trex.Input(text)

    def reading(report):
        frames = [f.to_dict() for f in report.frames]
        return (report.grain, report.layer, report.units, report.types, frames, [c.to_dict() for c in report.classes])

    cases = [
        {"grain": "byte"},
        {"grain": "token"},
        {"grain": "super"},
        {"grain": "super", "layer": "role"},
        {"grain": "super", "layer": "sentence"},
        {"grain": "super", "layer": "line"},
        {"grain": "super", "partition": [(0, 40), (40, len(text))]},
        {"grain": "token", "group": "case"},
    ]
    for _ in range(2):
        for given in cases:
            kept = reading(trex.axes.gravity(held, detail=True, **given))
            assert kept == reading(trex.axes.gravity(text, detail=True, **given)), given
            assert kept[2] > 1, given


def test_the_context_axis_reads_each_token_against_its_fold():
    text = "latency = 100 ; latency = 120 ; size = 5000000 ; latency = 90 ; latency = 12000 ;"
    c = trex.axes.context(text, fold="key", detail=True)
    assert (c.fold, c.tokens, c.units, c.period, c.live_periods) == ("key", 20, 5, 4, [4, 8])
    # The last `latency` folds the three values its key was bound to before,
    # the baseline \N{>+1:k} compares 12000 with.
    last = [f for f in c.frames if f.text == "latency"][-1]
    assert (last.offset, last.over) == (64, 3)
    assert (round(last.magnitude.mean, 2), round(last.magnitude.spread, 2)) == (2.01, 0.05)
    assert last.flow.falling + last.flow.rising + last.flow.steady == 3
    # A context that folds nothing has no axis readings.
    first = c.frames[0]
    assert (first.over, first.magnitude, first.flow) == (0, None, None)
    assert [a.role for a in c.agreement] == ["assign"] * 5
    window = trex.axes.context(text, detail=True)
    assert (window.fold, window.frames[0].over, window.frames[1].over) == ("window", 0, 1)
    summary = trex.axes.context(text)
    assert summary.frames == []
    # Read without the folds, the summary is the one read with them.
    assert (summary.tokens, summary.units, summary.period, summary.live_periods) == (20, 5, 4, [4, 8])
    a, b = summary.alignment, window.alignment
    assert (a.regime, a.shape, a.seam) == (b.regime, b.shape, b.seam)
    with pytest.raises(ValueError, match="fold takes"):
        trex.axes.context(text, fold="windows")
    with pytest.raises(ValueError, match="at least one unit"):
        trex.axes.context(text, token_window=0)


def test_the_byte_axes_read_vantage_texture_and_seams():
    o = trex.axes.observation("key=value; key=other; odd")
    # Byte 19 reads 0.21 and byte 21, two bytes on, 0.47: of two contested
    # points closer than the gap the stronger is kept.
    assert [c.offset for c in o.contested] == [2, 21]
    # The two read the same disagreement, the input repeating `key=`, and the
    # peak is the later of points that tie.
    assert o.peak.offset == 21 and o.peak.disagreement == max(c.disagreement for c in o.contested)
    # Every byte has a frame, and a byte inside a character takes the
    # character's offset.
    assert [f.offset for f in trex.axes.observation("éa", detail=True).frames] == [0, 0, 1]

    table = "\n".join(f"row {i}, value {i * 7}" for i in range(1, 41))
    sp = trex.axes.spectral(table, classify=True)
    assert (sp.hop, sp.length) == (16, len(table))
    assert [(p.period, round(p.strength, 2)) for p in sp.periods] == [(18, 0.82)]
    assert [(r.kind, r.offset, r.length) for r in sp.regions] == [("table", 0, len(table))]
    assert [r.texture for r in sp.timeline] == ["mixed"]
    assert 0 <= sp.entropy_minimum <= sp.entropy_mean <= sp.entropy_maximum <= 1
    empty = trex.axes.spectral("")
    assert (empty.entropy_mean, empty.timeline, empty.frames) == (None, [], [])
    # A frame whose last byte is inside a character takes the
    # character's offset: bytes 15, 31 and 35 of twelve three-byte characters.
    assert [f.offset for f in trex.axes.spectral("我" * 12, detail=True).frames] == [5, 10, 11]
    # At the supertoken grain each supertoken reads the field over its tile,
    # here the role cut's, named since detection reads these lines as prose;
    # a trex.Input reads the same from the profiles it keeps.
    lines = "red blue\nred green\nblue red"
    units = trex.axes.spectral(lines, grain="super", layer="role")
    assert units.grain == "super" and trex.axes.spectral(lines).grain == "byte"
    assert [(s.offset, s.text, s.tokens) for s in units.supertokens] == [(0, "red blue", 2), (9, "red green", 2), (19, "blue red", 2)]
    assert all(0 <= s.mean_entropy <= 1 and s.period >= 0 for s in units.supertokens)
    kept = trex.axes.spectral(trex.Input(lines), grain="super", layer="role")
    assert [(s.offset, s.mean_entropy, s.period) for s in kept.supertokens] == [(s.offset, s.mean_entropy, s.period) for s in units.supertokens]

    se = trex.axes.seam("thequickbrownfoxjumpsoverthelazydog", english=True, lean=True)
    assert [s.text for s in se.segments] == ["the", "quick", "brown", "fox", "jumps", "over", "the", "lazy", "dog"]
    assert se.order == 3
    # The lean over every byte and over the one word the lexer reads, which
    # has no step to turn on.
    assert se.lean.bytes.units == 35
    assert se.lean.bytes.ahead + se.lean.bytes.behind + se.lean.bytes.even == 35
    assert (se.lean.tokens.units, se.lean.tokens.turns, se.lean.tokens.persistence) == (1, 0, None)
    # The lean is read only where it is asked for.
    assert trex.axes.seam("thequickbrownfoxjumpsoverthelazydog", english=True).lean is None
    assert trex.axes.seam("alpha beta alpha gamma alpha").lean is None
    assert trex.axes.seam(trex.Input("alpha beta alpha gamma alpha"), lean=True).lean.tokens.units == 5
    lean = trex.axes.seam("alpha beta alpha gamma alpha", lean=True).lean
    assert (lean.bytes.units, lean.tokens.units) == (28, 5)
    assert lean.tokens.turns <= 4
    assert lean.to_dict()["tokens"]["units"] == 5
    assert [(f.offset, f.text) for f in trex.axes.seam("éa", detail=True).frames] == [(0, "é"), (0, ""), (1, "a")]
    assert [f.text for f in trex.axes.seam(b"ab", detail=True).frames] == [b"a", b"b"]
    with pytest.raises(ValueError, match="order= is a context length"):
        trex.axes.seam("x", order=0)
    # At the supertoken grain each supertoken reads the seams over its tile,
    # here the role cut's, named since detection reads these lines as prose.
    units = trex.axes.seam(lines, grain="super", layer="role")
    assert units.grain == "super" and trex.axes.seam(lines).supertokens == []
    assert [(s.offset, s.text, s.tokens) for s in units.supertokens] == [(0, "red blue", 2), (9, "red green", 2), (19, "blue red", 2)]
    assert all(s.cuts <= s.tokens and s.strongest is not None for s in units.supertokens)
    kept = trex.axes.seam(trex.Input(lines), grain="super", layer="role")
    assert [(s.offset, s.cuts, s.forward, s.backward) for s in kept.supertokens] == [(s.offset, s.cuts, s.forward, s.backward) for s in units.supertokens]
    # The byte axes read no declarations.
    with pytest.raises(TypeError):
        trex.axes.seam("x", lib=trex.Library())

    # The redundancy axis reads the greedy parse over each byte's longest
    # earlier copy: one copy of six bytes, from the start.
    r = trex.axes.redundancy("abcabcabc", detail=True)
    assert (r.bytes, r.copied, r.phrases, r.copies, r.distance_bits, r.longest) == (9, 6, 4, 1, 2, 6)
    assert [(c.offset, c.length, c.source) for c in r.repeats] == [(3, 6, 0)]
    assert trex.axes.redundancy("abcabcabc").repeats == []
    # A copy's offsets count characters of a str.
    assert [(c.offset, c.length, c.source) for c in trex.axes.redundancy("éabcéabc", detail=True).repeats] == [(4, 4, 0)]
    # A trex.Input keeps the copies it reads.
    held = trex.Input("abcabcabc")
    assert trex.axes.redundancy(held).copied == 6
    assert held.kept_nbytes > 0
    with pytest.raises(TypeError):
        trex.axes.redundancy("x", lib=trex.Library())
    # Two bytes, each the only byte after its context, each left out of its own
    # count: -log2(0.5 / 128) = 8 bits apiece; surprisal is read only with
    # surprisal=True.
    costs = trex.axes.redundancy("xy", surprisal=True)
    assert (costs.surprisal_bits, costs.surprisal_bits_a_byte) == (16.0, 8.0)
    assert trex.axes.redundancy("xy").surprisal_bits is None
    assert trex.axes.redundancy(held, surprisal=True).surprisal_bits == trex.axes.redundancy("abcabcabc", surprisal=True).surprisal_bits

    # At the supertoken grain each supertoken reads over its tile, the
    # supertoken and the bytes back to the one before it: 0..3, 3..7 and 7..11,
    # under the role cut, named since detection reads these lines as prose.
    # The copy at byte 4 runs to the end and starts in the second tile.
    text = "abc\nabc\nabc"
    units = trex.axes.redundancy(text, grain="super", layer="role")
    assert units.grain == "super"
    tiles = [(0, "abc", 3, 0, 0, 3), (4, "abc", 4, 3, 1, 2), (8, "abc", 4, 4, 0, 0)]
    assert [(s.offset, s.text, s.bytes, s.copied, s.copies, s.phrases) for s in units.supertokens] == tiles
    assert sum(s.copied for s in units.supertokens) == units.copied == 7
    assert trex.axes.redundancy(text).supertokens == [] and trex.axes.redundancy(text).grain == "byte"
    # A trex.Input reads the supertokens from the profiles it keeps.
    kept = trex.axes.redundancy(trex.Input(text), grain="super", layer="role", surprisal=True)
    assert [(s.offset, s.text, s.bytes, s.copied, s.copies, s.phrases) for s in kept.supertokens] == tiles
    assert all(s.surprisal_bits_a_byte is not None for s in kept.supertokens)
    assert [s.surprisal_bits_a_byte for s in kept.supertokens] == [
        s.surprisal_bits_a_byte for s in trex.axes.redundancy(text, grain="super", layer="role", surprisal=True).supertokens
    ]
    with pytest.raises(ValueError):
        trex.axes.redundancy("x", grain="line")


def test_the_memory_axis_reads_how_far_bytes_and_tokens_depend_on_the_ones_before():
    # Four values that each name the next: a byte tells two bits of the next.
    m = trex.axes.memory("abcd" * 500)
    assert (m.bytes.units, m.tokens.units) == (2000, 1)
    first = m.bytes.information[0]
    assert first.distance == 1 and abs(first.bits - 2.0) < 0.01
    assert [i.distance for i in m.bytes.information] == [1, 2, 4, 8, 16, 32, 64, 128, 256]
    assert m.bytes.remembers == 256 and m.bytes.chance < 0.05
    assert m.bytes.hurst is not None and m.bytes.decay_from == 64
    assert m.tokens.information == [] and m.tokens.hurst is None
    # A short text gives no distance and no exponent.
    short = trex.axes.memory("ab")
    assert (short.bytes.information, short.bytes.remembers, short.bytes.hurst) == ([], None, None)
    # A trex.Input keeps the reading.
    held = trex.Input("abcd" * 500)
    assert trex.axes.memory(held).bytes.remembers == 256
    assert held.kept_nbytes > 0
    assert trex.axes.memory("x = 1\n" * 300, lib=trex.Library()).tokens.units == 900


def test_the_memory_axis_reads_each_supertoken_over_its_tile():
    # The role cut's three supertokens, a line each, named with layer="role",
    # since detection reads these lines as prose and their one sentence would
    # be the unit: each tile runs back to the end of the one before, the first
    # from the input's start and the last to its end.
    text = "abcdabcd\nefghefgh\nabcdabcd"
    whole = trex.axes.memory(text)
    units = trex.axes.memory(text, grain="super", layer="role")
    assert (units.grain, units.layer, whole.grain, whole.layer, whole.supertokens) == ("super", "role", "byte", None, [])
    # The whole input reads the same at every grain.
    for grain in ("token", "super"):
        assert trex.axes.memory(text, grain=grain).bytes.to_dict() == whole.bytes.to_dict()
        assert trex.axes.memory(text, grain=grain).tokens.to_dict() == whole.tokens.to_dict()
    # With the role cut named, memory reads the units redundancy reads.
    assert [(s.offset, s.text) for s in units.supertokens] == [(s.offset, s.text) for s in trex.axes.redundancy(text, grain="super", layer="role").supertokens]
    ends = [s.offset + len(s.text) for s in units.supertokens]
    tiles = list(zip([0] + ends[:-1], ends[:-1] + [len(text)]))
    # A tile's pairs are those of its own bytes, and each byte and each
    # significant token is read by one tile.
    for s, (start, end) in zip(units.supertokens, tiles):
        alone = trex.axes.memory(text[start:end]).bytes
        assert s.bytes.units == end - start
        assert [(i.distance, i.bits) for i in s.bytes.information] == [(i.distance, i.bits) for i in alone.information]
        assert s.bytes.chance == alone.chance
    assert sum(s.bytes.units for s in units.supertokens) == whole.bytes.units
    assert sum(s.tokens.units for s in units.supertokens) == whole.tokens.units
    # A trex.Input reads the same supertokens.
    kept = trex.axes.memory(trex.Input(text), grain="super", layer="role")
    assert [s.to_dict() for s in kept.supertokens] == [s.to_dict() for s in units.supertokens]
    # A layer named reads its own units, here the text's three lines; a
    # trex.Input joins each line's reading from its kept chunks, to the same
    # reading.
    lines = trex.axes.memory(text, grain="super", layer="line")
    assert (lines.layer, [s.offset for s in lines.supertokens]) == ("line", [0, 9, 18])
    kept_lines = trex.axes.memory(trex.Input(text), grain="super", layer="line")
    assert [s.to_dict() for s in kept_lines.supertokens] == [s.to_dict() for s in lines.supertokens]
    with pytest.raises(ValueError, match="read the supertoken grain"):
        trex.axes.memory(text, layer="line")
    with pytest.raises(ValueError, match="grain takes"):
        trex.axes.memory(text, grain="line")


def test_the_siblings_axis_compares_a_set_of_files_position_by_position(tmp_path):
    # Three files that match on their first line, differ in a number on the
    # second and in a word on the third; the third file is a byte longer.
    paths = []
    for name, text in (("a.txt", "start\nalpha 1\nbeta\n"), ("b.txt", "start\nalpha 2\nbeta\n"), ("c.txt", "start\nalpha 1\ngamma\n")):
        path = tmp_path / name
        path.write_bytes(text.encode())
        paths.append(path)
    s = trex.axes.siblings(paths)
    assert (s.siblings, len(s.paths)) == (3, 3)

    def read(a):
        return (a.positions, a.in_two_or_more, a.matching, a.differing, a.matching_from_start, a.longest_run)

    assert read(s.bytes) == (20, 19, 13, 6, 12, 12)
    assert read(s.lines) == (3, 3, 1, 2, 1, 1)
    assert read(s.tokens) == (4, 4, 2, 2, 2, 2)
    assert read(s.kinds) == (4, 4, 4, 0, 4, 4)
    assert abs(s.bytes.matching_share - 13 / 19) < 1e-12 and s.kinds.matching_share == 1.0
    with pytest.raises(ValueError, match="two files or more"):
        trex.axes.siblings(paths[:1])
    binary = tmp_path / "d.bin"
    binary.write_bytes(b"start\0\n")
    with pytest.raises(ValueError, match="d.bin holds a NUL byte and is binary"):
        trex.axes.siblings([paths[0], binary])


def test_the_siblings_axis_at_the_supertoken_grain_reads_the_first_files_tiles(tmp_path):
    # Two files that differ only in the number of their second line: each of
    # the first file's supertokens reads the token positions in its tile.
    paths = []
    for name, text in (("a.txt", "id=1 ok\nid=2 ok\n"), ("b.txt", "id=1 ok\nid=3 ok\n")):
        path = tmp_path / name
        path.write_bytes(text.encode())
        paths.append(path)
    s = trex.axes.siblings(paths, grain="super")
    assert s.grain == "super"
    # A supertoken runs to the line's end, so each line is one.
    assert [(u.offset, u.text) for u in s.supertokens] == [(0, "id=1 ok"), (8, "id=2 ok")]
    by_text = [(u.tokens.positions, u.tokens.matching, u.tokens.differing) for u in s.supertokens]
    assert by_text == [(4, 4, 0), (4, 3, 1)]
    assert sum(u.tokens.positions for u in s.supertokens) == s.tokens.positions
    assert sum(u.kinds.matching for u in s.supertokens) == s.kinds.matching
    plain = trex.axes.siblings(paths)
    assert (plain.grain, plain.supertokens) == ("byte", [])
    with pytest.raises(ValueError, match="grain takes"):
        trex.axes.siblings(paths, grain="line")


def test_the_siblings_axis_pairs_the_files_by_content(tmp_path):
    # The second file has a comment line the first does not, and a host whose
    # digit differs: by content the lines after the comment still pair, the
    # comment a position of the second file alone.
    paths = []
    for name, text in (("one.conf", "start\nport = 8080\nhost = web1\nend\n"), ("two.conf", "start\n# a note\nport = 8080\nhost = web2\nend\n")):
        path = tmp_path / name
        path.write_bytes(text.encode())
        paths.append(path)

    def read(a):
        return (a.positions, a.in_two_or_more, a.matching, a.differing, a.matching_from_start, a.longest_run)

    s = trex.axes.siblings(paths, by="content")
    assert isinstance(s, trex.axes.PairedSiblingsReport)
    assert (s.siblings, len(s.paths), s.pairing, s.grain, s.tiles) == (2, 2, "top-down", "byte", [])
    assert read(s.lines) == (5, 4, 3, 1, 1, 1)
    assert read(s.tokens) == (11, 8, 7, 1, 1, 5)
    assert read(s.supertokens) == (5, 4, 3, 1, 1, 1)
    assert s.to_dict()["lines"]["matching"] == 3
    exact = trex.axes.siblings(paths, by="content", exact=True)
    assert (exact.pairing, read(exact.tokens)) == ("exact", read(s.tokens))
    tiles = trex.axes.siblings(paths, by="content", grain="super").tiles
    assert [(t.offset, t.text) for t in tiles] == [(0, "start"), (6, "port = 8080"), (18, "host = web1"), (30, "end")]
    assert [(t.tokens.positions, t.tokens.matching, t.tokens.differing) for t in tiles] == [(1, 1, 0), (6, 3, 0), (3, 2, 1), (1, 1, 0)]
    assert [(t.lines.positions, t.lines.matching, t.lines.differing) for t in tiles] == [(1, 1, 0), (2, 1, 0), (1, 0, 1), (1, 1, 0)]
    assert sum(t.tokens.positions for t in tiles) == s.tokens.positions
    assert sum(t.lines.positions for t in tiles) == s.lines.positions
    # By position the comment moves every line after it.
    by_position = trex.axes.siblings(paths)
    assert isinstance(by_position, trex.axes.SiblingsReport)
    assert read(by_position.lines) == (5, 4, 1, 3, 1, 1)
    with pytest.raises(ValueError, match='give by="content"'):
        trex.axes.siblings(paths, exact=True)
    with pytest.raises(ValueError, match="by takes"):
        trex.axes.siblings(paths, by="line")


def test_the_siblings_axis_pairs_a_text_layers_units_by_content(tmp_path):
    # Each file is cut into its sentences alone: two of the first file's
    # three sentences are in the second.
    paths = []
    for name, text in (("one.txt", "One fish. Two fish. Red fish.\n"), ("two.txt", "One fish. Blue fish. Red fish.\n")):
        path = tmp_path / name
        path.write_bytes(text.encode())
        paths.append(path)
    s = trex.axes.siblings(paths, by="content", grain="super", layer="sentence")
    assert isinstance(s, trex.axes.PairedSiblingsReport)
    assert s.layer == "sentence"
    assert [t.text for t in s.tiles] == ["One fish.", "Two fish.", "Red fish."]
    assert (s.supertokens.in_two_or_more, s.supertokens.matching) == (2, 2)
    with pytest.raises(ValueError, match="name a text layer"):
        trex.axes.siblings(paths, by="content", grain="super", partition=[(0, 9)])


def test_the_clock_axis_counts_how_the_timestamps_of_the_lines_move():
    # Six timestamps in UTC: forward a second, to the same time, forward
    # three, back two, forward three.
    text = (
        "2026-11-22T10:00:00Z stärt\n2026-11-22T10:00:01Z a\n2026-11-22T10:00:01Z b\n"
        "2026-11-22T10:00:04Z c\n2026-11-22T10:00:02Z d\n2026-11-22T10:00:05Z e\n"
    )
    c = trex.axes.clock(text)
    assert (c.length, c.stamps, c.undated, c.spans) == (142, 6, 0, [])
    w = c.whole
    assert (w.start, w.end, w.forward, w.same_time, w.back) == (0, 142, 3, 1, 1)
    assert abs(w.mean_gap_ms - 7000 / 3) < 1e-6 and abs(w.gap_variation - (8 / 49) ** 0.5) < 1e-9
    assert (w.longest_gap_ms, w.longest_gap_line, w.largest_back_ms, w.largest_back_line) == (3000.0, 4, 2000.0, 5)
    assert (w.span_seconds, w.per_second) == (5.0, 1.2)
    # Halves of the bytes, their bounds counted in characters: the ä is two
    # bytes, so byte 71 is character 70.
    halves = trex.axes.clock(text, spans=2).spans
    assert [(s.start, s.end, s.stamps, s.forward, s.same_time, s.back) for s in halves] == [(0, 70, 3, 1, 1, 0), (70, 142, 3, 1, 0, 1)]
    assert (halves[0].largest_back_ms, halves[1].longest_gap_line, halves[1].largest_back_line) == (None, 6, 5)
    # A trex.Input keeps the reading, and a text with no timestamp has none.
    held = trex.Input(text)
    assert trex.axes.clock(held).whole.back == 1 and held.kept_nbytes > 0
    none = trex.axes.clock("no stamp here\n").whole
    assert (none.stamps, none.mean_gap_ms, none.span_seconds) == (0, None, None)
    # At the supertoken grain each line is a supertoken whose tile holds the
    # one line that starts in it, each offset counted in characters; the
    # tiles' timestamps add up to the input's.
    units = trex.axes.clock(text, grain="super")
    assert units.grain == "super" and (c.grain, c.supertokens) == ("byte", [])
    tiles = [(at, 1, 0, 0, 0, None) for at in (0, 27, 50, 73, 96, 119)]
    assert [(s.offset, s.stamps, s.forward, s.same_time, s.back, s.mean_gap_ms) for s in units.supertokens] == tiles
    assert units.supertokens[0].text == "2026-11-22T10:00:00Z stärt"
    assert sum(s.stamps for s in units.supertokens) == units.stamps
    kept = trex.axes.clock(held, grain="super")
    assert [(s.offset, s.stamps, s.forward, s.same_time, s.back, s.mean_gap_ms) for s in kept.supertokens] == tiles
    with pytest.raises(ValueError, match="grain takes"):
        trex.axes.clock(text, grain="line")


def test_the_orbit_axis_reads_the_records_that_repeat_only_in_the_order_of_their_fields():
    # The second line has the first's two fields the other way round, the
    # third is the first again, and the fourth has one field.
    text = "a=1, b=2\nb=2, a=1\na=1, b=2\nc=3\n"
    f = trex.axes.orbit(text, group="identity", fields=True).fields
    assert (f.records, f.multi_field, f.distinct_written) == (4, 3, 3)
    assert (f.distinct_in_order, f.distinct_any_order, f.order_only) == (3, 2, 1)
    assert trex.axes.orbit(text).fields is None
    # A trex.Input keeps the reading, and a library's shapes lex the lines.
    held = trex.Input(text)
    assert trex.axes.orbit(held, group="identity", fields=True).fields.order_only == 1
    assert held.kept_nbytes > 0
    lib = trex.Library()
    lib.declare("shape kb = `KB[0-9]{7}`")
    shaped = trex.axes.orbit("KB1234567, x\nx, KB1234567\n", group="identity", fields=True, lib=lib).fields
    assert (shaped.records, shaped.distinct_in_order, shaped.distinct_any_order) == (2, 2, 1)


def test_the_orbit_axis_at_the_supertoken_grain_reads_the_records_each_supertoken_starts():
    # Three records: a semicolon cuts a line into supertokens, so the first
    # and third lines' records are read by their first supertokens, the
    # third's after its indent.
    text = "a=1; b=2\nc=3\n  d=4; e=5\n"
    o = trex.axes.orbit(text, group="identity", fields=True, grain="super")
    assert o.grain == "super"
    starts = [(u.offset, u.text, u.records) for u in o.supertokens]
    assert starts == [(0, "a=1", 1), (5, "b=2", 0), (9, "c=3", 1), (15, "d=4", 1), (20, "e=5", 0)]
    assert sum(u.records for u in o.supertokens) == o.fields.records
    assert sum(u.multi_field for u in o.supertokens) == o.fields.multi_field
    assert trex.axes.orbit(text, fields=True).supertokens == []
    with pytest.raises(ValueError, match="fields=True"):
        trex.axes.orbit(text, grain="super")


def test_a_layer_names_the_supertokens_an_axis_reads():
    def texts(report):
        return [s.text for s in report.supertokens]

    # Where none is named, the layer read is the one detection reads the
    # input at: the sentences of prose, the lines of a log, and the role cut
    # of code. At a grain other than the supertoken grain no layer is read.
    text = "One is here. Two is there.\n\nThree is apart."
    assert trex.axes.magnitude(text, grain="super").layer == "sentence"
    assert texts(trex.axes.magnitude(text, grain="super")) == texts(trex.axes.magnitude(text, grain="super", layer="sentence"))
    log = "".join(
        f"2026-12-10 08:{n:02}:01 INFO server listening on port 80{n:02}\n"
        f"2026-12-10 08:{n:02}:30 WARN request from 10.0.0.{n:02} took 1{n:02} ms\n"
        for n in range(1, 21)
    )
    assert trex.axes.magnitude(log, grain="super").layer == "line"
    assert trex.axes.magnitude("fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n", grain="super").layer == "role"
    assert trex.axes.magnitude(text, grain="super", layer="role").layer == "role"
    assert trex.axes.magnitude(text).layer is None
    # A sentence ends at a mark the next word does not start in lowercase,
    # and at a blank line; a paragraph at a blank line; the document is one
    # unit, from its first token to its last.
    sentences = trex.axes.magnitude(text, grain="super", layer="sentence")
    assert sentences.layer == "sentence"
    assert texts(sentences) == ["One is here.", "Two is there.", "Three is apart."]
    assert texts(trex.axes.magnitude(text, grain="super", layer="paragraph")) == ["One is here. Two is there.", "Three is apart."]
    assert texts(trex.axes.magnitude(text, grain="super", layer="document")) == [text]
    assert texts(trex.axes.magnitude("a b\nc d\n", grain="super", layer="line")) == ["a b", "c d"]
    # A kept trex.Input reads the same units.
    assert texts(trex.axes.magnitude(trex.Input(text), grain="super", layer="sentence")) == texts(sentences)
    # The rules a sentence's end is read by: a mark before a lowercase word
    # ends one under "marks" only; a period after a single capital ends none
    # under "not_abbreviated"; a line end before a capital ends one by
    # default, and none under line_ends="never".
    asked = "Is it? yes it is."
    assert texts(trex.axes.magnitude(asked, grain="super", layer="sentence")) == [asked]
    assert texts(trex.axes.magnitude(asked, grain="super", layer="sentence", sentence_marks="marks")) == ["Is it?", "yes it is."]
    named = "P. Smith is here. He left."
    assert texts(trex.axes.magnitude(named, grain="super", layer="sentence")) == ["P.", "Smith is here.", "He left."]
    unabbreviated = trex.axes.magnitude(named, grain="super", layer="sentence", sentence_marks="not_abbreviated")
    assert texts(unabbreviated) == ["P. Smith is here.", "He left."]
    wrapped = "first line\nSecond line"
    assert texts(trex.axes.magnitude(wrapped, grain="super", layer="sentence")) == ["first line", "Second line"]
    assert texts(trex.axes.magnitude(wrapped, grain="super", layer="sentence", line_ends="no_lowercase")) == ["first line", "Second line"]
    assert texts(trex.axes.magnitude(wrapped, grain="super", layer="sentence", line_ends="never")) == [wrapped]
    assert texts(trex.axes.magnitude("first line\nsecond line", grain="super", layer="sentence")) == ["first line\nsecond line"]
    # A clause ends at every mark by default, and at the strong ones only
    # under clause_marks="strong".
    listed = "red, green; blue"
    assert texts(trex.axes.magnitude(listed, grain="super", layer="clause")) == ["red,", "green;", "blue"]
    assert texts(trex.axes.magnitude(listed, grain="super", layer="clause", clause_marks="strong")) == ["red, green;", "blue"]
    # partition= gives the caller's own units, spans in the input's units:
    # characters of a str, bytes of bytes.
    given = "é b c d"
    parts = trex.axes.magnitude(given, grain="super", partition=[(0, 3), (4, 7)])
    assert parts.layer == "partition"
    assert [(s.offset, s.text) for s in parts.supertokens] == [(0, "é b"), (4, "c d")]
    in_bytes = trex.axes.magnitude(given.encode(), grain="super", layer="partition", partition=[(0, 4), (5, 8)])
    assert texts(in_bytes) == ["é b".encode(), b"c d"]
    with pytest.raises(ValueError, match='give grain="super"'):
        trex.axes.magnitude(text, layer="sentence")
    with pytest.raises(ValueError, match="the layer is one of"):
        trex.axes.magnitude(text, grain="super", layer="word")
    with pytest.raises(ValueError, match="the line layer reads none"):
        trex.axes.magnitude(text, grain="super", layer="line", sentence_marks="marks")
    with pytest.raises(ValueError, match="the sentence layer reads none"):
        trex.axes.magnitude(text, grain="super", layer="sentence", clause_marks="strong")
    with pytest.raises(ValueError, match="rule is one of marks, no_lowercase, not_abbreviated"):
        trex.axes.magnitude(text, grain="super", layer="sentence", sentence_marks="all")
    with pytest.raises(ValueError, match="give them as a partition"):
        trex.axes.magnitude(text, grain="super", layer="partition")
    with pytest.raises(ValueError, match='give layer="partition" or no layer'):
        trex.axes.magnitude(text, grain="super", layer="sentence", partition=[(0, 3)])
    with pytest.raises(ValueError, match="the layers' rules read none of them"):
        trex.axes.magnitude(text, grain="super", partition=[(0, 3)], line_ends="never")
    with pytest.raises(ValueError, match="before the one before it ends"):
        trex.axes.magnitude(text, grain="super", partition=[(0, 5), (3, 8)])
    with pytest.raises(ValueError, match="past the input's end"):
        trex.axes.magnitude(text, grain="super", partition=[(0, 500)])


def test_a_text_layers_readings_through_a_kept_input_are_the_texts_on_every_reading():
    # Over a trex.Input a text layer's units and the profiles over them are
    # read from its lattice, the second reading from what the first kept,
    # and each gives what the same text gives with no Input.
    text = ("One is here, two (is) there. Three [is] apart!\n2026-12-10 08:00:01 start\n\n" * 30) + "Last one 42."
    held = trex.Input(text)

    def values(report):
        return [s.to_dict() for s in report.supertokens]

    for _ in range(2):
        for axis, given in [
            (trex.axes.magnitude, {}),
            (trex.axes.stress, {"indentation": True, "unpaired": True}),
            (trex.axes.spectral, {}),
            (trex.axes.seam, {}),
            (trex.axes.redundancy, {"surprisal": True}),
            (trex.axes.clock, {}),
        ]:
            kept = values(axis(held, grain="super", layer="sentence", **given))
            assert kept == values(axis(text, grain="super", layer="sentence", **given)), axis.__name__
            assert len(kept) > 30, axis.__name__


def test_every_layer_reads_the_same_units_over_nested_cuts_through_tokens_and_the_axes():
    # A YAML mapping, a JSON document and a JSON Lines file of prose values,
    # whose cuts list each value and then the words inside it.
    inputs = [
        "title: The model writes clearly. It hedges often.\nnote: Then it answers, and it stops.\n",
        '{"title": "The model writes clearly. It hedges often.", "note": "Then it answers; it stops."}\n',
        '{"text": "One is here. Two is there."}\n{"text": "Three is apart, and four."}\n',
    ]
    layers = [
        ("role", {}),
        ("line", {}),
        ("paragraph", {}),
        ("document", {}),
        ("sentence", {}),
        ("sentence", {"sentence_marks": "marks", "line_ends": "no_lowercase"}),
        ("sentence", {"sentence_marks": "not_abbreviated"}),
        ("clause", {}),
        ("clause", {"clause_marks": "strong"}),
    ]
    for text in inputs:
        for layer, rules in layers:
            listed = [(u.start, u.end) for u in trex.tokens(text, super=True, layer=layer, **rules)]
            report = trex.axes.stress(text, grain="super", layer=layer, **rules)
            read = [(s.offset, s.offset + len(s.text)) for s in report.supertokens]
            assert listed, (layer, rules, text)
            assert all(start <= end for start, end in listed), (layer, rules, text)
            assert all(end <= start for (_, end), (start, _) in zip(listed, listed[1:])), (layer, rules, text)
            assert listed[-1][1] <= len(text), (layer, rules, text)
            assert listed == read, (layer, rules, text)


PIECES = [
    "word", "The", "it", "and", "Room 1", "12,345", "3.14", "e.g.", "Dr.", "P.", "U.S.", "--",
    '"Would the guest kindly move? Yes, now."', "'one, two; three'", "key: value text here.",
    '{"a": "one two. Three four"}', "[1, 2, 3]", "(x, y)", ".", "!", "?", ",", ";", ":",
    "\n", "\n\n", "  ", "\t", "été", "日本語", "\U0001F600",
]


def drawn_text(rng):
    """A text of the pieces a reading meets: words, numbers, marks,
    abbreviations, quoted speech, a YAML pair, a JSON object, brackets, line
    ends, blank lines and characters past ASCII."""
    return "".join(rng.choice(PIECES) + rng.choice([" ", " ", "", "\n"]) for _ in range(rng.randint(3, 40)))


def drawn_partition(rng, text):
    """Spans in order over `text`, in characters: one over the whole input,
    or spans from cuts drawn anywhere, so some are empty, some one character
    long and adjacent, some cut tokens, and some are inside a quoted text."""
    n = len(text)
    if rng.random() < 0.15:
        return [(0, n)]
    cuts = sorted(rng.sample(range(n + 1), min(n + 1, rng.randint(1, 16))))
    spans, after = [], 0
    for cut in cuts:
        if cut < after:
            continue
        start = after if rng.random() < 0.4 else rng.randint(after, cut)
        spans.append((start, cut))
        after = cut
        if rng.random() < 0.2 and cut < n:
            spans.append((cut, cut + 1))
            after = cut + 1
    return spans


def test_every_axis_reads_one_unit_for_each_span_of_drawn_partitions(tmp_path):
    import random

    rng = random.Random(578)
    tiled = ["magnitude", "stress", "clock", "spectral", "seam", "redundancy", "echo", "shape"]
    counted = ["flow", "observation", "gravity"]
    for draw in range(120):
        text = drawn_text(rng)
        spans = drawn_partition(rng, text)
        starts = [s for s, _ in spans]
        why = (draw, text, spans)
        for name in tiled:
            report = getattr(trex.axes, name)(text, grain="super", partition=spans)
            assert report.layer == "partition", (name, why)
            assert [s.offset for s in report.supertokens] == starts, (name, why)
        relation = trex.axes.relation(text, grain="super", partition=spans, references=True)
        assert [s.offset for s in relation.supertokens] == starts, ("relation", why)
        orbit = trex.axes.orbit(text, grain="super", partition=spans, fields=True)
        assert [s.offset for s in orbit.supertokens] == starts, ("orbit", why)
        for name in counted:
            report = getattr(trex.axes, name)(text, grain="super", partition=spans)
            assert report.units == len(spans), (name, why)
        for fold in ("unit", "units"):
            c = trex.axes.context(text, fold=fold, detail=True, partition=spans)
            assert (c.units, [a.offset for a in c.agreement]) == (len(spans), starts), (fold, why)
        paths = []
        for k, written in enumerate((text, text[::-1])):
            path = tmp_path / f"{draw}_{k}.txt"
            path.write_text(written, encoding="utf-8")
            paths.append(path)
        siblings = trex.axes.siblings(paths, grain="super", partition=spans)
        assert [s.offset for s in siblings.supertokens] == starts, ("siblings", why)
        # The same draws through every text layer and rule, by trex.tokens
        # and by an axis.
        for layer, rules in [
            ("line", {}),
            ("paragraph", {}),
            ("document", {}),
            ("sentence", {}),
            ("sentence", {"sentence_marks": "marks", "line_ends": "no_lowercase"}),
            ("sentence", {"sentence_marks": "not_abbreviated"}),
            ("clause", {}),
            ("clause", {"clause_marks": "strong"}),
        ]:
            listed = [(u.start, u.end) for u in trex.tokens(text, super=True, layer=layer, **rules)]
            read = [(s.offset, s.offset + len(s.text)) for s in trex.axes.stress(text, grain="super", layer=layer, **rules).supertokens]
            assert listed == read, (layer, rules, why)
            assert all(s <= e for s, e in listed) and all(e <= s for (_, e), (s, _) in zip(listed, listed[1:])), (layer, rules, why)


def test_the_context_axis_reads_a_partition_whose_units_hold_no_token():
    # The quoted speech lexes as one token, so the runs of three words inside
    # it start no token.
    text = 'Room 1 is open. "Would the guest of Room 1 kindly move to Room 2? Room 2, please move on." Then rest.'
    words, start = [], None
    for k, ch in enumerate(text + " "):
        if not ch.isspace() and start is None:
            start = k
        elif ch.isspace() and start is not None:
            words.append((start, k))
            start = None
    spans = [(words[k][0], words[min(k + 3, len(words)) - 1][1]) for k in range(0, len(words), 3)]
    for fold in ("unit", "units"):
        c = trex.axes.context(text, fold=fold, detail=True, partition=spans)
        assert (c.layer, c.units) == ("partition", len(spans))
        assert len(c.frames) == c.tokens


def test_the_record_layer_reads_the_records_of_the_cut_detection_reads_the_input_through(tmp_path):
    # A table's rows past its header.
    table = "name,age\nann,31\nbob,42\n"
    read = trex.axes.stress(table, grain="super", layer="record")
    assert read.layer == "record"
    assert [(s.offset, s.text) for s in read.supertokens] == [(9, "ann,31"), (16, "bob,42")]
    # A file in UTF-16 is decoded as a scan decodes one, so its records are
    # its text's.
    wide = tmp_path / "wide.csv"
    wide.write_bytes(table.encode("utf-16"))
    assert [s.text for s in trex.axes.stress(path=wide, grain="super", layer="record").supertokens] == ["ann,31", "bob,42"]
    # Bytes a lens decodes hold records that are no spans of the input.
    with pytest.raises(ValueError, match="decodes its bytes"):
        trex.axes.stress(table.encode("utf-16"), grain="super", layer="record")
    with pytest.raises(ValueError, match="the record layer reads none"):
        trex.axes.stress(table, grain="super", layer="record", sentence_marks="marks")
    with pytest.raises(ValueError, match="lists the records of the reading's cut"):
        trex.tokens(table, super=True, layer="record")


def test_the_units_reading_reads_each_unit_against_the_earlier_units_and_the_layer_below():
    text = "Stop here.\nGo on.\nSTOP HERE.\nStop here.\nGo  on."
    read = trex.axes.units(text, layer="line")
    assert (read.layer, read.below, read.key, read.group, read.length) == ("line", None, "text", None, len(text))
    assert [(u.index, u.offset, u.length, u.text) for u in read.units][:2] == [(0, 0, 10, "Stop here."), (1, 11, 6, "Go on.")]
    # As written, the fourth line is the first's again; the fifth, with two
    # spaces, is no line's. A capitalized word, a short word and a period:
    # every line but the shouted one has the first's shape.
    assert [(u.echo, u.echoes) for u in read.units] == [(None, 0), (None, 0), (None, 0), (0, 1), (None, 0)]
    assert [(u.shape, u.shapes) for u in read.units] == [(None, 0), (0, 1), (None, 0), (1, 2), (3, 3)]
    assert (read.echoed, read.shaped) == (1, 3)
    assert read.units[0].seam is None and all(u.seam is not None for u in read.units[1:])
    assert read.units[-1].bound is None and all(u.bound is not None for u in read.units[:-1])
    assert all(u.holds is None for u in read.units)
    # Folded, the third is the first's and the fourth the third's; by the
    # tokens, the space between them left out, the fifth is the second's.
    assert [u.echo for u in trex.axes.units(text, layer="line", key="folded").units] == [None, None, 0, 2, None]
    tokens = trex.axes.units(text, layer="line", key="orbit")
    assert (tokens.group, [u.echo for u in tokens.units]) == ("identity", [None, None, None, 0, 1])
    assert [u.echo for u in trex.axes.units(text, layer="line", key="orbit", group="case").units] == [None, None, 0, 2, 1]
    # Offsets and lengths count characters.
    accented = trex.axes.units("été x\ny", layer="line")
    assert [(u.offset, u.length, u.text) for u in accented.units] == [(0, 5, "été x"), (6, 1, "y")]
    assert [(u.offset, u.length) for u in trex.axes.units("été x\ny".encode(), layer="line").units] == [(0, 7), (8, 1)]
    # What each paragraph holds of the clauses, and what spans cut inside a
    # word hold: the clause crossing the first span's end is held by neither.
    held = trex.axes.units("One, two. Three.\n\nFour, five six.", layer="paragraph", below="clause")
    assert held.below == "clause"
    holds = [(h.units, h.crossing, h.fewest, h.most, h.mean) for h in (u.holds for u in held.units)]
    assert holds == [(3, 0, 2, 2, 2.0), (2, 0, 2, 3, 2.5)]
    spans = trex.axes.units("One, two. Three.", partition=[(0, 6), (6, 16)], below="clause")
    assert spans.layer == "partition"
    assert [(u.holds.units, u.holds.crossing) for u in spans.units] == [(1, 1), (1, 0)]
    no_clause = trex.axes.units("One, two.", layer="clause", below="paragraph").units[0].holds
    assert (no_clause.units, no_clause.crossing, no_clause.fewest, no_clause.mean) == (0, 1, None, None)
    # A rule only the layer below reads is given to it.
    strong = trex.axes.units("red, green; blue. Next one.", layer="sentence", below="clause", clause_marks="strong")
    assert [u.holds.units for u in strong.units] == [2, 1]
    assert [u.holds.units for u in trex.axes.units("red, green; blue. Next one.", layer="sentence", below="clause").units] == [3, 1]
    # A trex.Input reads the same units, and one that keeps its seam field,
    # which the seam axis made, reads the field's strengths: the ones read at
    # the units' starts.
    assert [u.echo for u in trex.axes.units(trex.Input(text), layer="line").units] == [u.echo for u in read.units]
    kept = trex.Input(text)
    trex.axes.seam(kept)
    assert [u.seam for u in trex.axes.units(kept, layer="line").units] == [u.seam for u in read.units]
    with pytest.raises(ValueError, match="key takes"):
        trex.axes.units(text, key="shape")
    with pytest.raises(ValueError, match='give key="orbit"'):
        trex.axes.units(text, group="case")
    with pytest.raises(ValueError, match="not the layer below it"):
        trex.axes.units(text, below="partition")
    with pytest.raises(ValueError, match="neither layer read is one"):
        trex.axes.units(text, layer="line", clause_marks="strong")
    with pytest.raises(ValueError, match="neither layer read is one"):
        trex.axes.units(text, layer="line", below="paragraph", sentence_marks="marks")
    with pytest.raises(ValueError, match="name the partition layer or none"):
        trex.axes.units(text, layer="line", partition=[(0, 4)])


def test_every_axis_at_the_supertoken_grain_reads_the_layer_it_is_given(tmp_path):
    text = "One is here. Two is there.\n\nThree is apart.\n"
    sentences = ["One is here.", "Two is there.", "Three is apart."]
    listed = {
        "magnitude": {},
        "stress": {},
        "clock": {},
        "relation": {"references": True},
        "spectral": {},
        "seam": {},
        "redundancy": {},
        "echo": {},
        "orbit": {"fields": True},
        "shape": {},
    }
    for name, given in listed.items():
        axis = getattr(trex.axes, name)
        read = axis(text, grain="super", layer="sentence", **given)
        assert (read.layer, [s.text for s in read.supertokens]) == ("sentence", sentences), name
        assert axis(text, grain="super", **given).layer == "sentence", name
        assert axis(text, grain="super", layer="role", **given).layer == "role", name
        assert axis(text, **given).layer is None, name
    for name in ("flow", "observation", "gravity"):
        axis = getattr(trex.axes, name)
        read = axis(text, grain="super", layer="sentence")
        assert (read.layer, read.units) == ("sentence", 3), name
        assert axis(text, grain="super").layer == "sentence", name
    # The siblings axis reads the first file's units.
    paths = []
    for name, written in (("a.txt", "One is here. Two is there.\n"), ("b.txt", "One is here. Two is near.\n")):
        path = tmp_path / name
        path.write_bytes(written.encode())
        paths.append(path)
    s = trex.axes.siblings(paths, grain="super", layer="sentence")
    assert s.layer == "sentence"
    tiles = [(u.offset, u.text, u.tokens.matching, u.tokens.differing) for u in s.supertokens]
    assert tiles == [(0, "One is here.", 4, 0), (13, "Two is there.", 3, 1)]
    assert (trex.axes.siblings(paths, grain="super").layer, trex.axes.siblings(paths).layer) == ("sentence", None)
    with pytest.raises(ValueError, match='give grain="super"'):
        trex.axes.siblings(paths, layer="sentence")
    # The context axis always reads supertokens: its unit folds read the
    # layer's.
    c = trex.axes.context(text, fold="unit", layer="sentence", detail=True)
    assert (c.layer, c.units, [a.text for a in c.agreement]) == ("sentence", 3, sentences)
    assert trex.axes.context(text).layer == "sentence"
    # trex.tokens lists the layer's units in place of the cut's.
    units = trex.tokens(text, super=True, layer="sentence")
    listed_units = [(u.layer, u.role, u.start, u.end, u.fields["tokens"]) for u in units]
    assert listed_units == [("sentence", "plain", 0, 12, "4"), ("sentence", "plain", 13, 26, "4"), ("sentence", "plain", 28, 43, "4")]
    with pytest.raises(ValueError, match="give super=True"):
        trex.tokens(text, layer="sentence")


def test_an_axis_reads_files_libraries_and_bytes_and_gives_plain_dicts(tmp_path):
    # A file is decoded as a scan reads one, and its offsets count the
    # characters of its text.
    wide = tmp_path / "wide.log"
    wide.write_bytes("café 12000000\n".encode("utf-16"))
    m = trex.axes.magnitude(path=wide)
    assert (m.path, m.length, m.peak.offset, m.peak.text) == (str(wide), 14, 5, "12000000")
    # Bytes are read and reported as bytes.
    b = trex.axes.magnitude("café 12000000".encode())
    assert (b.length, b.peak.offset, b.peak.text) == (14, 6, b"12000000")
    binary = tmp_path / "x.bin"
    binary.write_bytes(b"1 2\0")
    with pytest.raises(ValueError, match="holds a NUL byte"):
        trex.axes.stress(path=binary)
    with pytest.raises(TypeError, match="one of them"):
        trex.axes.flow()

    # A declared shape is one token of its own.
    lib = trex.Library()
    lib.shape("ticket", r"[A-Z]{2,4}-\d{1,4}")
    assert trex.axes.orbit("see XYZ-9 now", lib=lib).tokens == 3
    assert trex.axes.orbit("see XYZ-9 now").tokens > 3

    d = trex.axes.relation("f(x) [y (y)]", detail=True).to_dict()
    assert d["edges"][0] == {"kind": "encloses", "from_": "f", "to": "x", "from_offset": 0, "to_offset": 2}
    assert json.loads(json.dumps(d)) == d
    frame = trex.axes.shape("id ok", detail=True).frames[0].to_dict()
    assert sorted(frame) == ["class_", "novelty", "offset", "period", "period_strength", "text"]
    assert repr(trex.axes.orbit("a")) == "OrbitReport(path=None, group='shape', tokens=1, forms=1, orbits=1)"
    assert repr(trex.axes.seam("ab").segments[0]) == "Segment(offset=0, length=2, text='ab')"
    assert trex.axes.__name__ == "trex.axes" and type(m).__module__ == "trex.axes"


def stub_parameters(node):
    """A stub function's positional names, its `*args` name and its keyword-only names."""
    a = node.args
    positional = [x.arg for x in a.posonlyargs + a.args if x.arg not in ("self", "cls")]
    return positional, [a.vararg.arg] if a.vararg else [], {x.arg for x in a.kwonlyargs}


def runtime_parameters(obj):
    """The same three of a runtime callable, from its signature."""
    kinds = inspect.Parameter
    params = [p for p in inspect.signature(obj).parameters.values() if p.name != "self"]
    positional = [p.name for p in params if p.kind in (kinds.POSITIONAL_ONLY, kinds.POSITIONAL_OR_KEYWORD)]
    star = [p.name for p in params if p.kind == kinds.VAR_POSITIONAL]
    return positional, star, {p.name for p in params if p.kind == kinds.KEYWORD_ONLY}


def merged(overloads):
    """The parameters of a function's overloads together, as the runtime takes them all."""
    positional, star, keywords = [], [], set()
    for node in overloads:
        p, s, k = stub_parameters(node)
        positional += [name for name in p if name not in positional]
        star = star or s
        keywords |= k
    return positional, star, keywords


def test_the_stubs_name_every_class_function_and_parameter():
    stubs = Path(trex.__file__).parent
    assert (stubs / "py.typed").is_file()
    protocols = {
        "__iter__",
        "__next__",
        "__len__",
        "__getitem__",
        "__contains__",
        "__enter__",
        "__exit__",
        "__class_getitem__",
    }
    for module, stub in ((trex.trex, "trex.pyi"), (trex.axes, "axes.pyi")):
        tree = ast.parse((stubs / stub).read_text(encoding="utf-8"))
        functions, classes = {}, {}
        for node in tree.body:
            if isinstance(node, ast.FunctionDef):
                functions.setdefault(node.name, []).append(node)
            elif isinstance(node, ast.ClassDef):
                classes[node.name] = {n.name: n for n in node.body if isinstance(n, ast.FunctionDef)}
        runtime = {n for n in vars(module) if not n.startswith("_")} - {"trex", "axes"}
        assert set(functions) | set(classes) == runtime, sorted(runtime ^ (set(functions) | set(classes)))
        for name, overloads in functions.items():
            assert merged(overloads) == runtime_parameters(getattr(module, name)), name
        for name, members in classes.items():
            cls = getattr(module, name)
            public = {m for m in vars(cls) if not m.startswith("_") or m in protocols}
            assert set(members) - {"__new__"} == public, (name, sorted(public ^ (set(members) - {"__new__"})))
            assert ("__new__" in members) == ("__new__" in vars(cls)), name
            if "__new__" in members:
                assert stub_parameters(members["__new__"]) == runtime_parameters(cls), name
            for member, node in members.items():
                if member.startswith("_") or any(getattr(d, "id", "") == "property" for d in node.decorator_list):
                    continue
                assert stub_parameters(node) == runtime_parameters(getattr(cls, member)), f"{name}.{member}"
    assert "__version__" in (stubs / "trex.pyi").read_text(encoding="utf-8")
    # The stub's __all__ lists what the native module's does.
    native = ast.parse((stubs / "trex.pyi").read_text(encoding="utf-8"))
    listed = next(
        ast.literal_eval(n.value)
        for n in native.body
        if isinstance(n, ast.Assign) and any(getattr(t, "id", "") == "__all__" for t in n.targets)
    )
    assert sorted(listed) == sorted(trex.trex.__all__)
    # The package's stub re-exports the native module's, as the package does.
    package = (stubs / "__init__.pyi").read_text(encoding="utf-8")
    assert "from .trex import *" in package and "__version__" in package and "axes" in package


def test_errors_and_module_facts():
    with pytest.raises(ValueError, match="pattern error at byte"):
        trex.Pattern(r"\N{>x}")
    with pytest.raises(ValueError, match="template error"):
        trex.Pattern(r"\N").rewrite("${nope}", "1")
    with pytest.raises(TypeError):
        trex.Pattern(r"\N").scan(3)
    with pytest.raises(KeyError):
        trex.Pattern(r"\N").find("1")["x"]
    assert trex.parse(r"\N").is_match("7")
    assert trex.Pattern(trex.escape("x.y")).is_match("say x.y now")
    assert trex.version() == trex.__version__
    assert isinstance(trex.device_available(), bool)


def test_a_pattern_for_another_kind_of_file_is_refused():
    # A search here reads text, so a pattern for structured data or for sound
    # is refused by name, alone or as a member of a set.
    said = "the pattern is for {}, and the input is read as text; trex.tokens lists the contents of such a file"
    for source, file in [
        (r"\{member}{name=age}", "structured data, such as JSON"),
        (r"\{string}", "structured data, such as JSON"),
        (r"@super:member \N", "structured data, such as JSON"),
        (r"@frame \{sample}", "sound"),
    ]:
        with pytest.raises(ValueError) as refused:
            trex.Pattern(source)
        assert str(refused.value) == said.format(file), source
    with pytest.raises(ValueError, match="for structured data"):
        trex.PatternSet([r"\N", r"\{record}"])
    assert trex.Pattern(r"\N").is_match("7")


HELD ="é\U0001f600 alpha 12\nbeta 345\n\ngamma 6 delta 78\nno number here\nomega 9\n"


def seen(found):
    """What matches say of themselves, as plain values."""
    return [(m.start, m.end, m.byte_start, m.byte_end, m.line, m.column, m.text, m.captures) for m in found]


def inputs_over(text):
    """Each Input a call can be handed over `text`, beside what the same call is handed bare: the
    str, its bytes, and a bytearray, a memoryview of one and a read-only memoryview of its bytes,
    which a call reads as their bytes."""
    raw = text.encode()
    return [
        (text, trex.Input(text)),
        (raw, trex.Input(raw)),
        (raw, trex.Input(bytearray(raw))),
        (raw, trex.Input(memoryview(bytearray(raw)))),
        (raw, trex.Input(memoryview(raw))),
    ]


def test_a_scan_through_an_input_finds_what_a_scan_of_its_text_finds():
    p = trex.Pattern(r"\W:w \N:n")
    assert [m.text for m in p.scan(HELD)] == ["alpha 12", "beta 345", "gamma 6", "delta 78", "omega 9"]
    for made_from, held in inputs_over(HELD):
        want = seen(p.scan(made_from))
        # The first scan makes the readings the input keeps, and the later ones read them.
        for _ in range(3):
            assert seen(p.scan(held)) == want
        assert seen(p.find_iter(held)) == want
        assert seen(p.captures_iter(held)) == want
        assert type(p.scan(held)[0].text) is type(made_from)
        for part in ({"lines": "2..4"}, {"head": 1}, {"tail": 2}, {"head": 2, "record": "paragraph"}):
            assert seen(p.scan(held, **part)) == seen(p.scan(made_from, **part)), part
        for way in ({"backend": "cpu"}, {"backend": "gpu"}, {"dual_grain": True}, {"chunk_size": 7}):
            assert seen(p.scan(held, **way)) == want, way
        reached = [(m.text, m.longest_end, m.byte_longest_end) for m in p.scan(made_from, longest_end=True)]
        assert [(m.text, m.longest_end, m.byte_longest_end) for m in p.scan(held, longest_end=True)] == reached
        assert seen([p.find(held), p.captures(held)]) == want[:1] * 2
        assert p.is_match(held) and not trex.Pattern(r"\N \N \N").is_match(held)
        m = p.scan(held)[1]
        assert m.format("${line}:${col} ${w}=${n}", held) == m.format("${line}:${col} ${w}=${n}", made_from)
        assert m.explain(held) == m.explain(made_from)
    # A pattern read under a declared shape lexes with it, through an input as over its text.
    lib = trex.Library()
    lib.declare("shape kb = `KB[0-9]{7}`")
    shaped = trex.Pattern(r"\W \N", lib)
    assert seen(shaped.scan(trex.Input(HELD))) == seen(shaped.scan(HELD))


def test_an_input_reads_tables_windows_and_rewrites_as_its_text_does():
    p = trex.Pattern(r"\W:w \N:n")
    s = trex.PatternSet([r"\W", r"\N"])
    for made_from, held in inputs_over(HELD):
        for _ in range(2):
            assert p.count_by("${w}", held) == p.count_by("${w}", made_from)
            assert p.count_by("${w}", held, "count", lines="2..4") == p.count_by("${w}", made_from, "count", lines="2..4")
            assert [g.to_dict() for g in p.group_by("${w}", held, sum="n")] == [
                g.to_dict() for g in p.group_by("${w}", made_from, sum="n")
            ]
            assert p.distinct("${w}", held) == p.distinct("${w}", made_from)
            for part in ("2..3", "4..", "..2", "3"):
                assert trex.lines(part, held) == trex.lines(part, made_from), part
            assert trex.head(2, held) == trex.head(2, made_from)
            assert trex.tail(2, held) == trex.tail(2, made_from)
            assert trex.head(1, held, record="paragraph") == trex.head(1, made_from, record="paragraph")
        assert type(trex.lines("2..3", held)) is type(made_from)
        assert p.rewrite("<${n}>", held) == p.rewrite("<${n}>", made_from)
        assert p.rewrite("<${n}>", held, lines="2..4") == p.rewrite("<${n}>", made_from, lines="2..4")
        assert p.rewrite_n("<${n}>", held, 2) == p.rewrite_n("<${n}>", made_from, 2)
        assert p.rewrite_first("<${n}>", held) == p.rewrite_first("<${n}>", made_from)
        assert p.rewrite(lambda m: m["n"] * 2, held) == p.rewrite(lambda m: m["n"] * 2, made_from)
        assert p.redact(held) == p.redact(made_from)
        assert p.split(held) == p.split(made_from) and p.splitn(held, 2) == p.splitn(made_from, 2)
        assert p.records(held) == p.records(made_from)
        assert [(l.number, l.text, l.is_match) for l in p.grep(held)] == [
            (l.number, l.text, l.is_match) for l in p.grep(made_from)
        ]
        assert [(i, m.text) for i, m in s.scan(held)] == [(i, m.text) for i, m in s.scan(made_from)]
        assert s.is_match(held) and s.matches(held) == [0, 1]
        assert s.matches_at(held, 3) == s.matches_at(made_from, 3)
        assert [(i, m.text) for i, m in s.matches_with_spans(held)] == [
            (i, m.text) for i, m in s.matches_with_spans(made_from)
        ]
        assert [g.to_dict() for g in s.group_by("${pattern}", held)] == [
            g.to_dict() for g in s.group_by("${pattern}", made_from)
        ]
        assert s.distinct("${pattern}", held) == s.distinct("${pattern}", made_from)
        assert trex.records(held, "line") == trex.records(made_from, "line")
        assert [r.to_dict() for r in trex.query(r"\N", held)] == [r.to_dict() for r in trex.query(r"\N", made_from)]
        assert trex.texture(held) == trex.texture(made_from)
        # Twice: the first detection through the input keeps what it read, the second reads it.
        for _ in range(2):
            assert trex.detect(held).to_dict() == trex.detect(made_from).to_dict()


def test_an_axis_reads_through_an_input_what_it_reads_of_its_text():
    axes = trex.axes
    asks = [
        (axes.magnitude, {}),
        (axes.magnitude, {"detail": True, "jump_threshold": 0.5}),
        (axes.stress, {}),
        (axes.stress, {"detail": True}),
        (axes.flow, {}),
        (axes.flow, {"signal": "length", "detail": True}),
        (axes.flow, {"grain": "super"}),
        (axes.flow, {"analytic": True}),
        (axes.observation, {}),
        (axes.observation, {"grain": "token", "detail": True}),
        (axes.observation, {"grain": "super"}),
        (axes.relation, {}),
        (axes.spectral, {}),
        (axes.spectral, {"classify": True, "detail": True}),
        (axes.seam, {}),
        (axes.seam, {"english": True, "detail": True}),
        (axes.echo, {}),
        (axes.orbit, {}),
        (axes.shape, {}),
        (axes.shape, {"group": "shape", "detail": True}),
        (axes.gravity, {}),
        (axes.context, {}),
    ]
    text = HELD * 40 + "{ a [ b ( c ) ] }\n" * 20
    for made_from, held in inputs_over(text):
        for axis, keywords in asks:
            want = axis(made_from, **keywords).to_dict()
            # Twice: the first reading through the input is made and kept, the second read.
            for _ in range(2):
                assert axis(held, **keywords).to_dict() == want, (axis.__name__, keywords)
    lib = trex.Library()
    lib.declare("shape kb = `KB[0-9]{7}`")
    held = trex.Input(text)
    for axis in (axes.magnitude, axes.stress, axes.flow, axes.shape):
        assert axis(held, lib=lib).to_dict() == axis(text, lib=lib).to_dict(), axis.__name__


def test_an_input_is_made_from_a_str_or_bytes_and_closes():
    p = trex.Pattern(r"\N")
    held = trex.Input("a 1 b 22")
    assert not held.closed and repr(held) == "Input(str of 8 bytes as UTF-8)"
    assert repr(trex.Input(b"a 1")) == "Input(bytes of 3 bytes)"
    assert [m.text for m in p.scan(held)] == ["1", "22"]
    held.close()
    held.close()
    assert held.closed and repr(held) == "Input(closed)"
    for ask in (
        lambda: p.scan(held),
        lambda: p.count_by("${0}", held),
        lambda: trex.lines("1", held),
        lambda: trex.axes.magnitude(held),
        lambda: trex.detect(held),
    ):
        with pytest.raises(ValueError, match="the Input is closed"):
            ask()
    with trex.Input(b"c 333") as inner:
        assert [m.text for m in p.scan(inner)] == [b"333"]
    assert inner.closed
    # The with block closes it where an error leaves the block, and the error goes on.
    with pytest.raises(KeyError), trex.Input("d 4") as failing:
        raise KeyError("left the block")
    assert failing.closed
    # The refusal says what an Input is made from and what it was handed.
    for other in (5, None, ["a 1"], held):
        said = r"made from a str, bytes or a buffer of bytes, or read from a file by Input\.from_file\(path\), and was handed "
        with pytest.raises(TypeError, match=said + type(other).__name__):
            trex.Input(other)
    with pytest.raises(TypeError, match="a str, bytes or a trex.Input"):
        p.scan(5)
    # A chunk of a stream is a str or bytes, since a stream keeps no reading of a chunk.
    with pytest.raises(TypeError, match="a str or bytes"):
        trex.StreamScanner(p).push(trex.Input("a 1"))
    # A type hint names what the input was made from.
    assert trex.Input[str] is not None and trex.Input[bytes] is not None


def test_an_input_says_how_many_bytes_it_has_and_how_many_it_keeps(tmp_path):
    text = "é\U0001f600 " + "alpha 12 beta\n" * 2000
    size = len(text.encode())
    p = trex.Pattern(r"\W:w \N:n")
    held = trex.Input(text)
    # Its text is counted in bytes as the library reads it, a str's as UTF-8.
    assert held.nbytes == size and type(held.nbytes) is int
    assert trex.Input(text.encode()).nbytes == size and trex.Input("").nbytes == 0
    # Nothing is kept until a call keeps a reading, and each reading kept adds to the count.
    assert held.kept_nbytes == 0
    assert len(p.scan(held)) == 2000
    after_a_scan = held.kept_nbytes
    assert after_a_scan > 0
    # A second scan reads the lex the first kept and keeps nothing more.
    assert len(p.scan(held)) == 2000 and held.kept_nbytes == after_a_scan
    trex.axes.magnitude(held)
    assert held.kept_nbytes > after_a_scan
    assert held.nbytes == size
    # A file's text is counted, and the mark that named its encoding is not part of it.
    marked = tmp_path / "marked.txt"
    marked.write_bytes(b"\xef\xbb\xbf" + text.encode())
    assert trex.Input.from_file(marked).nbytes == size
    # Neither is the caller's to set, and len() stays refused: it would count characters for one
    # input and bytes for another.
    for name in ("nbytes", "kept_nbytes"):
        with pytest.raises(AttributeError):
            setattr(held, name, 1)
    with pytest.raises(TypeError, match="has no len"):
        len(held)
    held.close()
    for name in ("nbytes", "kept_nbytes"):
        with pytest.raises(ValueError, match="the Input is closed"):
            getattr(held, name)


def test_an_input_from_a_file_holds_the_text_the_file_had_when_it_was_read(tmp_path):
    p = trex.Pattern(r"\W:w \N:n")
    plain = tmp_path / "plain.txt"
    plain.write_bytes(HELD.encode())
    held = trex.Input.from_file(plain)
    assert repr(held) == f"Input(text of {plain}, {len(HELD.encode())} bytes as UTF-8)"
    # What is written to the file afterwards changes nothing the input reads.
    plain.write_bytes(b"other 1\n")
    for _ in range(2):
        assert seen(p.scan(held)) == seen(p.scan(HELD))
        assert p.count_by("${w}", held) == p.count_by("${w}", HELD)
        assert trex.lines("2..3", held) == trex.lines("2..3", HELD)
        assert trex.axes.magnitude(held).to_dict() == trex.axes.magnitude(HELD).to_dict()
        assert trex.detect(held).to_dict() == trex.detect(HELD).to_dict()
    assert type(p.scan(held)[0].text) is str and p.rewrite("<${n}>", held) == p.rewrite("<${n}>", HELD)
    assert seen(p.scan(trex.Input.from_file(str(plain)))) == seen(p.scan("other 1\n"))
    # A byte order mark names the encoding the text is decoded from, and is not part of the text.
    for name, raw in (
        ("utf8.txt", b"\xef\xbb\xbf" + HELD.encode()),
        ("utf16le.txt", b"\xff\xfe" + HELD.encode("utf-16-le")),
        ("utf16be.txt", b"\xfe\xff" + HELD.encode("utf-16-be")),
    ):
        marked = tmp_path / name
        marked.write_bytes(raw)
        with trex.Input.from_file(marked) as decoded:
            assert seen(p.scan(decoded)) == seen(p.scan(HELD)), name
            assert trex.tail(2, decoded) == trex.tail(2, HELD), name
        assert decoded.closed
    empty = tmp_path / "empty.txt"
    empty.write_bytes(b"")
    assert p.scan(trex.Input.from_file(empty)) == [] and trex.lines("1..2", trex.Input.from_file(empty)) == ""
    latin = tmp_path / "latin1.txt"
    latin.write_bytes("café 1\n".encode("latin-1"))
    with pytest.raises(ValueError, match="its text is not UTF-8"):
        trex.Input.from_file(latin)
    # The bytes of such a file are held as bytes.
    assert [m.text for m in trex.Pattern(r"\N").scan(trex.Input(latin.read_bytes()))] == [b"1"]
    with pytest.raises(OSError, match="absent.txt"):
        trex.Input.from_file(tmp_path / "absent.txt")
    with pytest.raises(TypeError):
        trex.Input.from_file(5)


def test_an_input_answers_one_way_and_its_matches_name_no_file(tmp_path):
    # A file whose text is not its bytes: a byte order mark, and a character of two bytes.
    marked = tmp_path / "marked.txt"
    marked.write_bytes(b"\xef\xbb\xbf" + "café error 42\nplain error 7\n".encode())
    error = trex.Pattern("error", bytes=True)

    def places(found):
        return [(m.start, m.end, m.text) for m in found]

    # Read from the file, the input holds its text, and a raw search through it answers as text does.
    as_text = error.scan(trex.Input.from_file(marked))
    assert places(as_text) == [(5, 10, "error"), (20, 25, "error")]
    # Over the file's bytes the same search answers in bytes, as path= does for a raw search.
    as_bytes = error.scan(trex.Input(marked.read_bytes()))
    assert places(as_bytes) == [(9, 14, b"error"), (24, 29, b"error")]
    by_path = [m for line in error.grep(path=marked) for m in line.matches]
    assert places(by_path) == places(as_bytes)
    # A match found by path= names the file, and one found through an input names none, as over a str.
    assert [m.path for m in by_path] == [str(marked)] * 2
    assert [m.path for m in as_text + as_bytes] == [None] * 4
    words = trex.Pattern(r"\W \N")
    assert [m.path for m in words.scan(trex.Input.from_file(marked))] == [None, None]
    assert [m.path for m in words.scan("plain error 7")] == [None]


def test_a_later_scan_through_an_input_reads_the_lex_the_first_scan_kept():
    text = "".join(f"alpha {i}\n" for i in range(120_000))
    p = trex.Pattern(r"\W \N")
    held = trex.Input(text)
    assert len(p.scan(held)) == 120_000
    first = trex.scan_stats().tokens_lexed
    assert len(p.scan(held)) == 120_000
    later = trex.scan_stats().tokens_lexed
    assert first >= 240_000
    assert later < first, (first, later)
    # A second pattern over the same input reads the kept lex too.
    assert len(trex.Pattern(r"\W+ \N").scan(held)) == 120_000
    assert trex.scan_stats().tokens_lexed < first


def test_threads_read_through_one_input_what_one_thread_reads():
    from concurrent.futures import ThreadPoolExecutor

    text = "".join(f"alpha {i} beta\n" for i in range(10_000))
    p = trex.Pattern(r"\W:w \N:n")
    asks = {
        "scan": lambda given: seen(p.scan(given)),
        "count_by": lambda given: p.count_by("${w}", given),
        "lines": lambda given: trex.lines("100..110", given),
        "magnitude": lambda given: trex.axes.magnitude(given).to_dict(),
        "detect": lambda given: trex.detect(given).to_dict(),
    }
    for made_from, held in inputs_over(text):
        want = {name: ask(made_from) for name, ask in asks.items()}
        assert len(want["scan"]) == 10_000 and len(want["count_by"]) == 1 and len(want["lines"].splitlines()) == 11
        # Eight threads start on an input that keeps nothing yet, so several make one reading at once.
        with ThreadPoolExecutor(max_workers=8) as pool:
            got = list(pool.map(lambda name: (name, asks[name](held)), list(asks) * 6))
        assert [name for name, value in got if value != want[name]] == []


def test_an_input_reads_a_buffer_as_its_bytes_at_each_call():
    import array

    raw = HELD.encode()
    p = trex.Pattern(r"\W:w \N:n")
    # A bytearray, a memoryview of one, a read-only memoryview and an array of unsigned bytes are
    # each read where their bytes are, as bytes.
    for buffer in (bytearray(raw), memoryview(bytearray(raw)), memoryview(raw), array.array("B", raw)):
        with trex.Input(buffer) as held:
            assert repr(held) == f"Input(buffer of {len(raw)} bytes)"
            assert held.nbytes == len(raw) and held.kept_nbytes == 0
            assert seen(p.scan(held)) == seen(p.scan(raw))
            assert held.kept_nbytes > 0
        assert held.closed
    # What is written into a buffer shows in the next call.
    buffer = bytearray(b"alpha 1\nbeta 22\n")
    held = trex.Input(buffer)
    assert [m.text for m in p.scan(held)] == [b"alpha 1", b"beta 22"]
    buffer[:7] = b"gamma 3"
    assert [m.text for m in p.scan(held)] == [b"gamma 3", b"beta 22"]
    assert (trex.lines("1", held), held.nbytes) == (b"gamma 3\n", 16)
    held.close()


def test_an_input_refuses_a_buffer_it_cannot_read_as_bytes_in_place():
    raw = bytearray(b"abcdefgh")
    # Four bytes an item, two dimensions, and every second byte: each is refused before a byte of
    # it is read, and the view refused is let go, so the bytearray resizes again.
    for cut, said in (
        (lambda whole: whole.cast("I"), "not compatible with u8"),
        (lambda whole: whole.cast("B", shape=[2, 4]), "one dimension, and this one has 2"),
        (lambda whole: whole[::2], "a contiguous buffer, and this one is strided"),
    ):
        with memoryview(raw) as whole, cut(whole) as shaped:
            with pytest.raises(TypeError, match=said):
                trex.Input(shaped)
        raw.extend(b"ij")
        del raw[-2:]


def test_a_bytearray_in_an_input_keeps_its_length_until_the_input_is_closed():
    p = trex.Pattern(r"\W:w \N:n")
    buffer = bytearray(b"alpha 1\n")
    held = trex.Input(buffer)
    for resize in (lambda: buffer.extend(b"beta 2\n"), buffer.pop, buffer.clear):
        with pytest.raises(BufferError):
            resize()
    assert [m.text for m in p.scan(held)] == [b"alpha 1"]
    held.close()
    buffer.extend(b"beta 22\n")
    assert buffer == bytearray(b"alpha 1\nbeta 22\n")


def test_a_thread_writing_a_buffer_waits_until_the_call_reading_it_ends(tmp_path):
    import mmap
    import threading
    import time

    raw = b"quick brown foxes jump over lazy dogs\n" * 280_000 + b"alpha 12\nbeta 345\n"
    end = b"omega 67\n"
    later = raw[: -len(end)] + end
    p = trex.Pattern(r"\W:w \N:n")
    want = seen(p.scan(raw))
    path = tmp_path / "written.txt"
    path.write_bytes(raw)
    with (
        open(path, "r+b") as file,
        mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as read_only,
        mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_WRITE) as writable,
    ):
        # A bytearray written through itself, and a read-only map written through a second map of
        # the same file.
        for buffer, target in ((bytearray(raw), None), (read_only, writable)):
            target = buffer if target is None else target
            with trex.Input(buffer) as held:
                assert seen(p.scan(held)) == want
                lexed = trex.scan_stats().tokens_lexed
                took = []
                for _ in range(2):
                    started = time.perf_counter()
                    assert seen(p.scan(held)) == want
                    took.append(time.perf_counter() - started)
                # The second and third scans read the lex the first kept.
                assert trex.scan_stats().tokens_lexed < lexed
                go = threading.Event()
                wrote = []

                def write(target=target):
                    go.wait()
                    target[-len(end) :] = end
                    wrote.append(time.perf_counter())

                writer = threading.Thread(target=write)
                writer.start()
                go.set()
                started = time.perf_counter()
                got = seen(p.scan(held))
                writer.join()
                # The writer wakes as the call starts and waits for it to end: the call read the
                # bytes as they were, and the write came after it.
                assert got == want
                assert wrote[0] - started >= min(took) / 2, (wrote[0] - started, took)
                # The next call reads the bytes written, and the readings kept of the bytes as they
                # were are dropped: it lexes the whole input again.
                after = seen(p.scan(held))
                relexed = trex.scan_stats().tokens_lexed
                assert after == seen(p.scan(later)) != want
                assert relexed == lexed


def test_an_input_maps_a_file_and_reads_its_bytes_as_they_are_at_each_call(tmp_path):
    p = trex.Pattern(r"\W:w \N:n")
    raw = HELD.encode()
    path = tmp_path / "mapped.log"
    path.write_bytes(raw)
    with trex.Input.from_file(path, map=True) as mapped:
        assert repr(mapped) == f"Input(map of {path}, {len(raw)} bytes)"
        assert mapped.nbytes == len(raw)
        # A map answers as bytes: its matches are bytes and their offsets count bytes.
        assert seen(p.scan(mapped)) == seen(p.scan(raw))
        assert type(p.scan(mapped)[0].text) is bytes
        assert trex.lines("2..3", mapped) == trex.lines("2..3", raw)
        assert trex.axes.magnitude(mapped).to_dict() == trex.axes.magnitude(raw).to_dict()
        assert trex.detect(mapped).to_dict() == trex.detect(raw).to_dict()
        # What is written to the file between two calls shows in the second.
        changed = raw.replace(b"alpha 12", b"kappa 34")
        with open(path, "r+b") as file:
            file.write(changed)
        assert seen(p.scan(mapped)) == seen(p.scan(changed)) != seen(p.scan(raw))
        assert trex.lines("1", mapped) == trex.lines("1", changed)
        assert trex.axes.magnitude(mapped).to_dict() == trex.axes.magnitude(changed).to_dict()
    assert mapped.closed
    # A file of no bytes is an input of none.
    empty = tmp_path / "empty.log"
    empty.write_bytes(b"")
    with trex.Input.from_file(empty, map=True) as nothing:
        assert (nothing.nbytes, p.scan(nothing)) == (0, [])
    with pytest.raises(OSError, match="absent"):
        trex.Input.from_file(tmp_path / "absent.log", map=True)


def calls_taking_an_input():
    """Every call the module's stubs say takes an input, named as a function, as an axis under
    `axes.`, or as a method under its class."""
    here = Path(trex.__file__).parent

    def takes_one(fn):
        given = fn.args.posonlyargs + fn.args.args + fn.args.kwonlyargs
        return any(a.annotation is not None and "Input" in ast.unparse(a.annotation) for a in given)

    names = set()
    for stub, prefix in (("trex.pyi", ""), ("axes.pyi", "axes.")):
        for node in ast.parse((here / stub).read_text(encoding="utf-8")).body:
            if isinstance(node, ast.FunctionDef) and takes_one(node):
                names.add(prefix + node.name)
            elif isinstance(node, ast.ClassDef) and node.name != "Input":
                for item in node.body:
                    if isinstance(item, ast.FunctionDef) and takes_one(item):
                        names.add(f"{prefix}{node.name}.{item.name}")
    return names


def test_no_call_lets_the_lock_go_while_it_reads_a_buffer():
    import sys
    import threading
    import time

    big = b"quick brown foxes jump over lazy dogs\n" * 110_000 + HELD.encode()
    small = (HELD * 40).encode()
    sums = b"1 + 2 + 3"
    p = trex.Pattern(r"\W:w \N:n")
    s = trex.PatternSet([r"omega \N", r"\N"])
    lib = trex.Library()
    lib.declare(r'rule pair note "a pair" = \W:w \N:n')
    arith = trex.Grammar('expr := <expr> "+" <expr> @0.5 | number @0.5')
    bpe = trex.Bpe.train(small, merges=10)
    # Each call that takes an input, by name: whether it reads a buffer in place with the lock kept
    # for the whole call, or reads one copy of it made with the lock kept and lets the lock go once
    # the copy is made; the bytes it is handed; and the call, giving its answer as plain values.
    place, copy = "in place", "one copy"
    asks = {
        "Match.explain": (place, big, lambda g: p.find(g).explain(g)),
        "Match.format": (place, big, lambda g: p.find(g).format("${line}:${col} ${w}=${n}", g)),
        "Pattern.is_match": (place, big, p.is_match),
        "Pattern.find": (place, big, lambda g: seen([p.find(g)])),
        "Pattern.scan": (place, big, lambda g: seen(p.scan(g))),
        "Pattern.find_iter": (place, big, lambda g: seen(p.find_iter(g))),
        "Pattern.grep": (place, big, lambda g: [(l.number, l.text, l.is_match, seen(l.matches)) for l in p.grep(g)]),
        "Pattern.captures": (place, big, lambda g: seen([p.captures(g)])),
        "Pattern.captures_iter": (place, big, lambda g: seen(p.captures_iter(g))),
        "Pattern.records": (place, big, p.records),
        "Pattern.count_by": (place, big, lambda g: p.count_by("${w}", g)),
        "Pattern.group_by": (place, big, lambda g: [x.to_dict() for x in p.group_by("${w}", g, sum="n")]),
        "Pattern.distinct": (place, big, lambda g: p.distinct("${w}", g)),
        "Pattern.rewrite": (place, big, lambda g: (p.rewrite("<${n}>", g), p.rewrite(lambda m: m["n"] * 2, g))),
        "Pattern.rewrite_n": (place, big, lambda g: (p.rewrite_n("<${n}>", g, 2), p.rewrite_n(lambda m: m["w"], g, 2))),
        "Pattern.rewrite_first": (place, big, lambda g: p.rewrite_first("<${n}>", g)),
        "Pattern.redact": (place, big, p.redact),
        "Pattern.split": (place, big, p.split),
        "Pattern.splitn": (place, big, lambda g: p.splitn(g, 2)),
        "PatternSet.scan": (place, big, lambda g: [(i, m.text) for i, m in s.scan(g)]),
        "PatternSet.is_match": (place, big, s.is_match),
        "PatternSet.matches": (place, big, s.matches),
        "PatternSet.matches_at": (place, big, lambda g: s.matches_at(g, 3)),
        "PatternSet.matches_with_spans": (place, big, lambda g: [(i, m.text) for i, m in s.matches_with_spans(g)]),
        "PatternSet.group_by": (place, big, lambda g: [x.to_dict() for x in s.group_by("${pattern}", g)]),
        "PatternSet.distinct": (place, big, lambda g: s.distinct("${pattern}", g)),
        "head": (place, big, lambda g: trex.head(2, g)),
        "tail": (place, big, lambda g: trex.tail(2, g)),
        "lines": (place, big, lambda g: trex.lines("2..3", g)),
        "records": (place, big, lambda g: trex.records(g, "line")),
        "Library.check": (copy, small, lambda g: [f.to_dict() for f in lib.check(g)]),
        "Grammar.parse": (copy, sums, lambda g: arith.parse(g).to_dict()),
        "Grammar.accepts": (copy, sums, arith.accepts),
        "Grammar.count": (copy, sums, arith.count),
        "Grammar.best": (copy, sums, arith.best),
        "Grammar.probability": (copy, sums, arith.probability),
        "Bpe.train": (copy, small, lambda g: trex.Bpe.train(g, merges=10).model),
        "Bpe.encode": (copy, small, bpe.encode),
        "Prefilter.__new__": (copy, small, lambda g: (trex.Prefilter(g).bytes, trex.Prefilter(g).might_contain("omega"))),
        "tokens": (copy, small, lambda g: [t.to_dict() for t in trex.tokens(g)]),
        "detect": (copy, small, lambda g: trex.detect(g).to_dict()),
        "texture": (copy, small, trex.texture),
        "query": (copy, small, lambda g: [r.to_dict() for r in trex.query(r"\N", g)]),
        "templates": (copy, small, lambda g: (trex.templates(g), trex.templates(g, against=g))),
    }
    axes = ("magnitude", "stress", "flow", "observation", "gravity", "context")
    axes += ("relation", "spectral", "seam", "echo", "orbit", "shape", "memory", "redundancy", "clock", "units")
    for axis in axes:
        asks["axes." + axis] = (copy, small, lambda g, read=getattr(trex.axes, axis): read(g).to_dict())
    assert set(asks) == calls_taking_an_input()

    switched = sys.getswitchinterval()
    stop = threading.Event()
    armed = [None]
    ran = []

    def write():
        # Flips a byte of the buffer a call reads, each time the lock lets this thread run.
        while not stop.is_set():
            time.sleep(0.0005)
            target = armed[0]
            if target is not None:
                target[-2] ^= 1
                ran.append(time.perf_counter_ns())

    def run(ask, given, target):
        """`ask` over `given`, with the times the writer ran while it did."""
        time.sleep(0.002)
        ran.clear()
        armed[0] = target
        started = time.perf_counter_ns()
        got = ask(given)
        ended = time.perf_counter_ns()
        armed[0] = None
        return got, [at for at in ran if started <= at <= ended]

    writer = threading.Thread(target=write)
    # The interpreter hands the lock on from a thread running Python code only every ten seconds,
    # so the writer runs only where a call lets the lock go.
    sys.setswitchinterval(10.0)
    writer.start()
    try:
        # A scan over bytes lets the lock go while it reads them, and the writer runs then.
        spare = bytearray(big)
        assert any(run(lambda g: p.scan(g), big, spare)[1] for _ in range(5))
        for name, (how, raw, ask) in asks.items():
            want = ask(raw)
            buffer = bytearray(raw)
            with trex.Input(buffer) as held:
                got, during = run(ask, held, buffer)
            assert got == want, name
            if how == place:
                assert during == [], name
    finally:
        stop.set()
        writer.join()
        sys.setswitchinterval(switched)


def test_a_pattern_given_no_hint_is_read_by_inference_and_says_why():
    # A pattern given no hint is read as the command line's default command
    # reads it: as a regular expression where it has the signs of one, as a
    # trex pattern where it has the signs of one, one word as that whole word,
    # and text between slashes as the regular expression inside them.
    # `reading` names the kind and `reason` says why, with the hint for the
    # other kind.
    edges = trex.Pattern(r"[A-Z][a-z]+ed\b")
    assert edges.reading == "bytes"
    assert "of a regular expression" in edges.reason and "tokens=True" in edges.reason
    # A regular expression finds a match inside a word, where a trex pattern
    # reads whole tokens.
    assert [m.text for m in edges.scan("xWalked")] == ["Walked"]
    numbers = trex.Pattern(r"\W \N")
    assert numbers.reading == "tokens" and "bytes=True" in numbers.reason
    word = trex.Pattern("alpha")
    assert word.reading == "tokens" and "one word matches that whole word" in word.reason
    sigil = trex.Pattern("/ab/i")
    assert sigil.reading == "bytes" and sigil.is_match("xABy")


def test_a_hint_names_the_kind_of_pattern_whatever_its_form():
    assert trex.Pattern(r"[A-Z][a-z]+ed\b", tokens=True).reading == "tokens"
    raw = trex.Pattern("alpha", bytes=True)
    assert raw.reading == "bytes" and raw.reason == "bytes=True is given; for a TREX pattern, give tokens=True"
    with pytest.raises(ValueError, match="two kinds of pattern"):
        trex.Pattern("alpha", bytes=True, tokens=True)
    # trex.parse and a set read each source as Pattern does.
    assert trex.parse(r"[A-Z][a-z]+ed\b").reading == "bytes"
    members = trex.PatternSet([r"[A-Z][a-z]+ed\b", r"\N"])
    assert members.is_match("xWalked") and members.is_match("12")
