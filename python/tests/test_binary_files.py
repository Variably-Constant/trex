"""Files with bytes that are no text: the call that reads them, what a position
counts in them, and what an edit leaves as it is."""

import re
from pathlib import Path

import pytest

import trex

DOCUMENTED = Path(__file__).parents[2] / "tests" / "documented"
FIRMWARE = DOCUMENTED / "firmware.bin"
VAULT = DOCUMENTED / "downloads" / "vault.img"
MAP_READS_IT = "holds a NUL byte and is binary; trex.Input.from_file(path, map=True) reads its bytes"

# The axes that read one text or one file.
AXES = [
    "clock", "context", "echo", "flow", "gravity", "magnitude", "memory", "observation",
    "orbit", "redundancy", "relation", "seam", "shape", "spectral", "stress", "units",
]
# Of these, the ones that report each token, and the ones that report each byte.
BY_TOKEN = ["context", "echo", "flow", "gravity", "magnitude", "orbit", "relation", "shape", "stress"]
BY_BYTE = ["observation", "seam"]

# A byte alone, the start of a character without its end, and two bytes that no
# character has.
BROKEN = b"caf\xe9 10 20 x\n\xe4\xb8 (alpha \xff\xfe beta) 30\n\x80 end = 40\n"


def shown(data):
    """`data` as a str shows it: U+FFFD in the place of each broken run."""
    return data.decode("utf-8", errors="replace")


def character_of(byte):
    """The position in `shown(BROKEN)` of the character that shows `byte`."""
    return len(shown(BROKEN[: byte + 1])) - 1


@pytest.fixture
def broken(tmp_path):
    path = tmp_path / "broken.txt"
    path.write_bytes(BROKEN)
    return path


@pytest.mark.parametrize("axis", AXES)
def test_an_axis_names_the_call_that_reads_a_binary_file(axis):
    read = getattr(trex.axes, axis)
    with pytest.raises(ValueError, match=re.escape(f"{FIRMWARE} {MAP_READS_IT}")):
        read(path=FIRMWARE)
    mapped = read(trex.Input.from_file(FIRMWARE, map=True))
    assert mapped.to_dict() == read(FIRMWARE.read_bytes()).to_dict()


def test_a_tool_names_the_call_that_reads_a_binary_file():
    grammar = trex.Grammar("s := number")
    for call in (
        lambda: trex.query(r"\N", path=FIRMWARE),
        lambda: grammar.accepts(path=FIRMWARE),
        lambda: trex.Bpe.train(path=FIRMWARE),
        lambda: trex.Prefilter(path=FIRMWARE),
    ):
        with pytest.raises(ValueError, match=re.escape(f"{FIRMWARE} {MAP_READS_IT}")):
            call()
    with pytest.raises(ValueError, match="holds a NUL byte and is binary; siblings compares text files"):
        trex.axes.siblings([FIRMWARE, FIRMWARE])


def test_a_listing_refuses_one_named_binary_file():
    with pytest.raises(ValueError, match=re.escape(f"{FIRMWARE} holds a NUL byte and is binary; binary=True lists it")):
        trex.files(str(FIRMWARE))
    assert trex.files(str(FIRMWARE), binary=True) == [str(FIRMWARE)]
    # Among several files and in a folder it is left out, as in a scan.
    text = str(DOCUMENTED / "hosts.txt")
    assert trex.files([str(FIRMWARE), text]) == [text]
    assert str(FIRMWARE) not in trex.files(str(DOCUMENTED))


@pytest.mark.parametrize("axis", BY_TOKEN + BY_BYTE)
def test_an_axis_counts_the_characters_that_show_a_file(axis, broken):
    read = getattr(trex.axes, axis)
    of_file, of_bytes = read(path=broken, detail=True), read(BROKEN, detail=True)
    assert (of_file.length, of_bytes.length) == (len(shown(BROKEN)), len(BROKEN))
    assert [f.offset for f in of_file.frames] == [character_of(f.offset) for f in of_bytes.frames]


@pytest.mark.parametrize("axis", BY_TOKEN)
def test_an_axis_shows_the_text_of_each_token(axis, broken):
    read = getattr(trex.axes, axis)
    of_file, of_bytes = read(path=broken, detail=True), read(BROKEN, detail=True)
    assert [f.text for f in of_file.frames] == [shown(f.text) for f in of_bytes.frames]


@pytest.mark.parametrize("pattern", [r"\W", r"\N", r"\Y", "."])
def test_a_grep_of_a_file_finds_what_a_scan_of_its_bytes_finds(pattern):
    p = trex.Pattern(pattern, tokens=True)
    data = VAULT.read_bytes()
    found = [m for line in p.grep(path=VAULT, binary=True) for m in line.matches]
    of_bytes = p.scan(data)
    assert len(found) == sum(group.count for group in p.group_by("${0}", path=VAULT, binary=True))
    assert [m.byte_span() for m in found] == [m.span() for m in of_bytes]
    assert [m.text for m in found] == [shown(m.text) for m in of_bytes]


def test_a_match_in_a_file_cuts_the_text_that_shows_it(broken):
    text = shown(BROKEN)
    word = trex.Pattern(r"\W:word")
    lines = list(word.grep(path=broken))
    assert [line.text for line in lines] == text.splitlines()
    found = [m for line in lines for m in line.matches]
    assert [m.text for m in found] == ["caf", "x", "alpha", "beta", "end"]
    assert [text[m.start : m.end] for m in found] == [m.text for m in found]
    assert [text[slice(*m.capture_span("word"))] for m in found] == [m.text for m in found]
    assert [BROKEN[m.byte_start : m.byte_end].decode() for m in found] == [m.text for m in found]
    records = trex.query(r"\N{=30}", path=broken)
    assert [(r.line, r.text, text[r.start : r.end]) for r in records] == [(2, lines[1].text, lines[1].text)]


def test_a_match_in_such_a_file_is_rendered_over_its_bytes(broken):
    (line,) = trex.Pattern(r"\N{=40}:n").grep(path=broken)
    (match,) = line.matches
    assert match.format("${n} ${line}", BROKEN) == "40 3"
    assert match.explain(BROKEN)["tokens"] == [("number", "40")]
    for call in (lambda text: match.format("${n}", text), match.explain):
        with pytest.raises(ValueError, match="a str cannot have them; give the file's bytes"):
            call(shown(BROKEN))


def test_an_edit_of_a_file_leaves_the_other_bytes_as_they_are(broken):
    number = trex.Pattern(r"\N")
    assert "-caf\ufffd 10 20 x\n" in number.diff("N", broken)
    assert "-caf\ufffd 10 20 x\n" in number.redact_diff(broken)
    assert number.rewrite_file("N", broken) == 4
    assert broken.read_bytes() == re.sub(rb"\d+", b"N", BROKEN)

    broken.write_bytes(BROKEN)
    assert number.rewrite_file(lambda m: f"<{m.text}>", broken) == 4
    assert broken.read_bytes() == re.sub(rb"\d+", rb"<\g<0>>", BROKEN)

    broken.write_bytes(BROKEN)
    assert number.redact_file(broken) == 4
    assert broken.read_bytes() == re.sub(rb"\d+", b"**", BROKEN)


def test_a_rule_finds_and_fixes_in_such_a_file(broken):
    library = trex.Library()
    library.declare(r'rule thirty note "a thirty" = \N{=30}:n')
    library.declare(r"fix thirty = 31")
    (finding,) = library.check(path=broken)
    assert (finding.text, finding.line) == ("30", 2)
    assert shown(BROKEN)[finding.start : finding.end] == "30"
    assert library.fix(path=broken) == 1
    assert broken.read_bytes() == BROKEN.replace(b"30", b"31")
