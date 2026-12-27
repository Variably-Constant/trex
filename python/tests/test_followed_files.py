"""Files read while they grow: a file whose end cuts a character gives the text
that the whole file gives, on every call that follows one."""

import re
from itertools import islice

import pytest

import trex

# A byte alone, the start of a character without its end, and two bytes that no
# character has.
BROKEN = b"caf\xe9 10 20 x\n\xe4\xb8 (alpha \xff\xfe beta) 30\n\x80 end = 40\n"
# Characters of two, three and four bytes, the last two units in UTF-16.
WIDE = "caf\u00e9 \u4e2d 10\n\U0001f600 20 \u00e9\n"
UTF8 = WIDE.encode()
UTF16 = b"\xff\xfe" + WIDE.encode("utf-16-le")

# Each file, and how many of its bytes are there when the follow begins: none,
# or a number that ends inside a character, a unit or the mark.
GROWING = [
    *((BROKEN, cut) for cut in (0, 4, 14, 15, 24)),
    *((UTF8, cut) for cut in (0, 4, 7, 8, 14, 16)),
    *((UTF16, cut) for cut in (0, 1, 2, 3, 24, 25)),
]


def text_of(data):
    """The text of a file with the bytes `data`, as a str shows it."""
    encoding = "utf-16" if data.startswith(b"\xff\xfe") else "utf-8"
    return data.decode(encoding, errors="replace")


@pytest.fixture(params=GROWING, ids=lambda given: f"{given[0][:2].hex()}-{given[1]}")
def growing(request, tmp_path):
    """A file with the first bytes of its text, and what adds the others."""
    data, cut = request.param
    path = tmp_path / "grown.log"
    path.write_bytes(data[:cut])

    def grow():
        with path.open("ab") as file:
            file.write(data[cut:])

    return path, data, grow


def test_a_followed_file_gives_each_match_at_its_place(growing):
    path, data, grow = growing
    number = trex.Pattern(r"\N:n")
    text = text_of(data)
    expected = [m.span() for m in re.finditer(r"\d+", text)]
    follow = trex.follow(number, path, from_end=False, max_count=len(expected))
    grow()
    found = list(follow)
    assert [m.span() for m in found] == expected
    assert [m.capture_span("n") for m in found] == expected
    assert [m.text for m in found] == [text[start:end] for start, end in expected]
    assert [m.line for m in found] == [text[:start].count("\n") + 1 for start, _ in expected]
    in_file = [m.byte_span() for line in number.grep(path=path) for m in line.matches]
    assert [m.byte_span() for m in found] == in_file
    if "\ufffd" not in text:
        assert found[0].format("${n} ${line}", text) == "10 1"


def test_a_followed_file_gives_each_line_once_and_whole(growing):
    path, data, grow = growing
    expected = text_of(data).splitlines()
    lines = trex.follow_lines(path, tail=9)
    grow()
    found = list(islice(lines, len(expected)))
    assert [(line.number, line.text) for line in found] == list(enumerate(expected, 1))


def test_a_followed_file_is_edited_as_it_is_shown(growing):
    path, data, grow = growing
    expected = re.sub(r"\d+", "N", text_of(data)).splitlines()
    by_template = trex.follow_rewrite(r"\N", "N", path)
    by_call = trex.follow_rewrite(r"\N", lambda m: f"{m.start}", path)
    masked = trex.follow_redact(r"\N", path)
    grow()
    assert list(islice(by_template, len(expected))) == expected
    placed = re.sub(r"\d+", lambda m: str(m.start()), text_of(data)).splitlines()
    assert list(islice(by_call, len(placed))) == placed
    assert list(islice(masked, len(expected))) == [line.replace("N", "**") for line in expected]


def test_a_rule_finds_the_same_in_a_followed_file(growing):
    path, data, grow = growing
    library = trex.Library()
    library.declare(r'rule amount note "${0} at ${start}" = \N')
    expected = [(m.start(), f"{m[0]} at {m.start()}") for m in re.finditer(r"\d+", text_of(data))]
    follow = library.follow(path, max_count=len(expected))
    grow()
    assert [(finding.start, finding.message) for finding in follow] == expected


def test_the_last_line_comes_when_the_file_is_cut(tmp_path):
    path = tmp_path / "cut.log"
    # The last line has no line ending, and its last bytes are the first half
    # of a character, which stays in the file until its other half is there.
    path.write_bytes(UTF16 + "end".encode("utf-16-le") + b"\x3d\xd8")
    lines = trex.follow_lines(path, tail=2)
    edits = trex.follow_rewrite(r"\N", "N", path, tail=2)
    assert next(lines).text == "\U0001f600 20 \u00e9"
    assert next(edits) == "\U0001f600 N \u00e9"
    path.write_bytes(b"x 7\n")
    with pytest.warns(trex.TrexWarning, match="cut.log: truncated"):
        last = next(lines)
    assert (last.number, last.text) == (3, "end")
    first = next(lines)
    assert (first.number, first.text) == (1, "x 7")
    with pytest.warns(trex.TrexWarning, match="cut.log: truncated"):
        assert next(edits) == "end"
    assert next(edits) == "x N"
