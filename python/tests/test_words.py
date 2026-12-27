"""A word given as a pattern finds that word, on every call that takes one, and
an email address is found whole in text of any script.

`test_trex.py` checks which grammar a pattern is read in. These tests check
what the pattern then finds.
"""

import trex

LOG = "2026-03-02 ERROR order 4413 failed\n2026-03-02 INFO order 4414 paid\n2026-03-02 ERRORS counted\n"
AT = LOG.index("ERROR")


def test_a_word_finds_the_whole_word():
    word = trex.Pattern("ERROR")
    assert (word.source, word.reading) == ("ERROR", "tokens")
    assert [(m.start, m.text) for m in word.scan(LOG)] == [(AT, "ERROR")]
    assert word.is_match(LOG)
    # The longer word is another token.
    assert not word.is_match("ERRORS counted")
    found = word.find(LOG)
    assert found is not None and found.text == "ERROR"
    assert [line.number for line in word.grep(LOG)] == [1]


def test_a_word_works_in_every_method_of_a_pattern():
    word = trex.Pattern("ERROR")
    assert word.count_by("${0}", LOG) == [("ERROR", 1)]
    assert word.distinct("${0}", LOG) == ["ERROR"]
    assert [(g.key, g.count) for g in word.group_by("${0}", LOG)] == [("ERROR", 1)]
    assert word.rewrite("WARN", LOG) == LOG.replace("ERROR order", "WARN order")
    assert word.redact(LOG) == LOG.replace("ERROR order", "***** order")
    assert word.split("a ERROR b") == ["a ", " b"]


def test_a_word_works_in_a_set_a_stream_and_a_file(tmp_path):
    words = trex.PatternSet(["ERROR", "paid"])
    assert [(index, m.text) for index, m in words.scan(LOG)] == [(0, "ERROR"), (1, "paid")]
    assert words.matches("ERROR") == [0]

    scanner = trex.StreamScanner(trex.Pattern("ERROR"))
    assert scanner.push(LOG) + scanner.finish() == [(AT, AT + len("ERROR"))]

    log = tmp_path / "app.log"
    log.write_text(LOG, encoding="utf-8")
    assert [line.number for line in trex.Pattern("ERROR").grep(path=log)] == [1]


def test_an_address_has_letters_of_any_script_and_no_text_beside_it():
    text = "mail jürgen@müller.de, 请联系ann@example.com谢谢"
    address = trex.Pattern(r"\E:e")
    found = address.scan(text)
    assert [m.text for m in found] == ["jürgen@müller.de", "ann@example.com"]
    assert [text[m.start : m.end] for m in found] == [m.text for m in found]
    assert [m.format("${e:user} ${e:domain}", text) for m in found] == ["jürgen müller.de", "ann example.com"]
    assert address.redact(text) == "mail ****************, 请联系***************谢谢"


def test_a_word_works_beside_a_library(tmp_path):
    # The library counts as a sign of a token pattern, and declares nothing the
    # word reads.
    library = tmp_path / "support.trex"
    library.write_text('kind ticket = "OPS" "-" \\N\n', encoding="utf-8")
    assert [m.text for m in trex.Pattern("ERROR", str(library)).scan(LOG)] == ["ERROR"]
