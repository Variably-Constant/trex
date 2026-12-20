"""Dump what Python's json module reads from each JSON text of the corpus, for the json reader's and cut's tests.

The JSON parsing test suite, nst/JSONTestSuite, names each file of
test_parsing by what a parser must do with it: y_ read it, n_ refuse it, i_
either; test_transform holds texts that parsers read differently. For each of
those files, and for the corpus's own JSON files, the standard library's json
module, which has no code in common with TREX, reads the bytes, and this tool
writes one text file the Rust tests compare TREX against: every value in
document order with its JSON Pointer (RFC 6901), or the error the reading
gives. The dumps are written under target/corpus/oracle/<source>/, apart from
the source directories tools/corpus_manifest.py walks.

The bytes are read as UTF-8, as RFC 8259 says a JSON text is exchanged, and
refused where they are not; json.loads then reads the text, which refuses a
byte order mark. NaN, Infinity and -Infinity, which json.loads reads beyond
the RFC, are refused. A name repeated in an object is kept, in order. A
number is written as its literal. A lone surrogate escape, which Python keeps
as a code point UTF-8 cannot hold, is written as U+FFFD.

JSON Lines files are written under oracle/jsonl-written/, each with its dump
beside it: the suite's y_ files that hold one line, as the records of one
file joined by line feeds, by carriage returns and line feeds, and with blank
lines between them; each n_ file that holds one line as the second line of a
file whose first is a record; and those y_ records as the values of members,
{"line": N, "value": ...}, one a line: whole, with the last line cut short in
its middle as a log still being written is, starting in the middle of the
first line, ten lines with one and with two of them cut short, and nine
lines under a header record of other keys. Each is read as JSON Lines a line
at a time: each line that holds more than whitespace is one JSON text, or a
text record where json.loads refuses the line, and the paths are led by the
line's number. A file that opens with a byte order mark, is no UTF-8, or has
no line that is a JSON text is refused.

    python tools/json_oracle.py                    # every JSON file the corpus holds
    python tools/json_oracle.py --dir PATH         # a corpus elsewhere
    python tools/json_oracle.py path/to/some.json  # one file, to stdout

Lines are tab-separated:

    file   format=F  records=R  root=K  values=N  depth=D  oracle=O
    value  PATH  kind=K  text=T  len=N  keys=N
    file   format=F  error=MESSAGE  oracle=O

F is json, or jsonl for a JSON Lines file, which alone has R, its records,
the text records among them. The root is the kind of the root value, or, in
a JSON Lines file, the kind every record's root is, a text record left out,
else mixed. N counts the values, the text records among them; D is how deep
the containers nest, the root container counting one. PATH is the value's
JSON Pointer as json.dumps writes a string, every character outside
printable ASCII escaped; K is object, array, string, number, boolean or
null, or text for a text record. A string's text is written the same way, a
number's as its literal, a boolean's as true or false; a null and a text
record have no text. An object has len, its members, and keys, its distinct
names; an array has len.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose JSON texts are dumped: a source and the glob of
# its files.
JSON_SOURCES = [
    ("jsontestsuite", "test_parsing/*.json"),
    ("jsontestsuite", "test_transform/*.json"),
    ("file-type", "fixture/fixture-json.webp"),
    ("small", "json*"),
]

ORACLE = f"Python {sys.version.split()[0]}/json {json.__version__}"

REPLACEMENT = chr(0xFFFD)

# The first line of each JSON Lines file made from an n_ file.
FIRST_RECORD = b'{"line": 1}'

# The record of other keys above nine member records.
HEADER_RECORD = b'{"version": 2}'


class Number:
    """A number, as its literal."""

    def __init__(self, text: str) -> None:
        self.text = text


class Members(list):
    """An object's members in order, a name and a value each, a name repeated
    kept."""


class Bad:
    """A line of a JSON Lines file that json.loads refuses, and why."""

    def __init__(self, why: str) -> None:
        self.why = why


def refuse_constant(name: str) -> None:
    """Refuses NaN, Infinity and -Infinity, which RFC 8259 does not define."""
    raise ValueError(f"{name}, which RFC 8259 does not define")


def loads(text: str) -> object:
    """The value of the JSON text `text`, numbers as their literals and
    objects as their members."""
    return json.loads(text, parse_int=Number, parse_float=Number, parse_constant=refuse_constant, object_pairs_hook=Members)


def read_text(data: bytes) -> object:
    """The value of the JSON text `data`, read as UTF-8."""
    return loads(data.decode("utf-8"))


def read_lines(data: bytes) -> list[tuple[int, object]]:
    """The records of the JSON Lines file `data`, read as UTF-8 a line at a
    time: each line that holds more than JSON whitespace, with its number
    from 1, as its value, or as a Bad where json.loads refuses the line."""
    if data.startswith(b"\xef\xbb\xbf"):
        raise ValueError("a byte order mark, which a JSON Lines file does not open with")
    records = []
    for number, line in enumerate(data.decode("utf-8").split("\n"), 1):
        if line.strip(" \t\r") == "":
            continue
        try:
            records.append((number, loads(line)))
        except (ValueError, RecursionError) as refused:
            records.append((number, Bad(f"{type(refused).__name__}: {refused}")))
    if not records:
        raise ValueError("no value: every line is empty or whitespace alone")
    if all(isinstance(value, Bad) for _number, value in records):
        raise ValueError("no line is a JSON text")
    return records


def plain(text: str) -> str:
    """`text` with each surrogate, which after json.loads is a lone one, as
    U+FFFD."""
    return "".join(REPLACEMENT if 0xD800 <= ord(c) <= 0xDFFF else c for c in text)


def pointer_token(name: str) -> str:
    """A JSON Pointer's token for the name `name`, as RFC 6901 escapes it."""
    return name.replace("~", "~0").replace("/", "~1")


def kind_of(value: object) -> str:
    """The kind of `value`, as the dump names it."""
    if isinstance(value, Members):
        return "object"
    if isinstance(value, list):
        return "array"
    if isinstance(value, str):
        return "string"
    if isinstance(value, Number):
        return "number"
    if value is True or value is False:
        return "boolean"
    if value is None:
        return "null"
    raise TypeError(f"{value!r} is no value json.loads gives")


def walk(root: object, lead: str) -> tuple[list[str], int]:
    """The value lines of `root` and every value inside it, in document
    order, each path led by `lead`; and how deep the containers nest."""
    lines = []
    depth = 0
    stack: list[tuple[object, str, int]] = [(root, lead, 0)]
    while stack:
        value, path, above = stack.pop()
        shown = json.dumps(path)
        kind = kind_of(value)
        if kind == "object":
            depth = max(depth, above + 1)
            keys = len({plain(name) for name, _item in value})
            lines.append(f"value\t{shown}\tkind=object\tlen={len(value)}\tkeys={keys}")
            for name, item in reversed(value):
                stack.append((item, f"{path}/{pointer_token(plain(name))}", above + 1))
        elif kind == "array":
            depth = max(depth, above + 1)
            lines.append(f"value\t{shown}\tkind=array\tlen={len(value)}")
            for index in reversed(range(len(value))):
                stack.append((value[index], f"{path}/{index}", above + 1))
        elif kind == "string":
            lines.append(f"value\t{shown}\tkind=string\ttext={json.dumps(plain(value))}")
        elif kind == "number":
            lines.append(f"value\t{shown}\tkind=number\ttext={value.text}")
        elif kind == "boolean":
            lines.append(f"value\t{shown}\tkind=boolean\ttext={'true' if value else 'false'}")
        else:
            lines.append(f"value\t{shown}\tkind=null")
    return lines, depth


def depth_of(root: object) -> int:
    """How deep the containers of `root` nest, the root container counting
    one."""
    return walk(root, "")[1]


def dump(data: bytes, format_name: str) -> str:
    """The dump of `data` read as a JSON text, or as a JSON Lines file where
    `format_name` is jsonl: its file line and its value lines."""
    try:
        roots = read_lines(data) if format_name == "jsonl" else [(0, read_text(data))]
    except (ValueError, RecursionError) as refused:
        message = f"{type(refused).__name__}: {refused}".replace("\t", " ").replace("\n", " ")
        return f"file\tformat={format_name}\terror={message}\toracle={ORACLE}\n"
    lines: list[str] = []
    depth = 0
    kinds = set()
    for number, root in roots:
        if isinstance(root, Bad):
            lines.append(f"value\t{json.dumps('/' + str(number))}\tkind=text")
            continue
        values, deep = walk(root, f"/{number}" if format_name == "jsonl" else "")
        lines.extend(values)
        depth = max(depth, deep)
        kinds.add(kind_of(root))
    fields = [f"format={format_name}"]
    if format_name == "jsonl":
        fields.append(f"records={len(roots)}")
    fields += [f"root={kinds.pop() if len(kinds) == 1 else 'mixed'}", f"values={len(lines)}", f"depth={depth}"]
    return "file\t" + "\t".join(fields) + f"\toracle={ORACLE}\n" + "".join(line + "\n" for line in lines)


def one_line(data: bytes) -> bytes:
    """`data` without the JSON whitespace around it."""
    return data.strip(b" \t\r\n")


def as_members(records: list[bytes]) -> list[bytes]:
    """Each of `records` as the value of a member of its own object, after a
    member numbering it: {"line": N, "value": ...}."""
    return [b'{"line": %d, "value": %s}' % (number, record) for number, record in enumerate(records, 1)]


def middle(line: bytes) -> int:
    """An offset near the middle of `line` where a UTF-8 character starts, so
    cutting there leaves UTF-8 on both sides."""
    at = len(line) // 2
    while at > 0 and line[at] & 0xC0 == 0x80:
        at -= 1
    return at


def write_lines(root: Path) -> int:
    """Writes the JSON Lines files made from the suite's one-line files, each
    with its dump beside it; how many."""
    base = source_dir(root, "jsontestsuite") / "test_parsing"
    if not base.is_dir():
        print(f"absent {base}; the JSON Lines files are not written", flush=True)
        return 0
    out = root / "oracle" / "jsonl-written"
    out.mkdir(parents=True, exist_ok=True)
    records = [one_line(file.read_bytes()) for file in sorted(base.glob("y_*.json"))]
    records = [record for record in records if b"\n" not in record]
    variants = {
        "y_records.jsonl": b"\n".join(records) + b"\n",
        "y_records_crlf.jsonl": b"\r\n".join(records) + b"\r\n",
        "y_records_blank.jsonl": b"\n\n \t\n".join(records),
    }
    for file in sorted(base.glob("n_*.json")):
        line = one_line(file.read_bytes())
        if b"\n" not in line:
            variants[f"{file.stem}.second-line.jsonl"] = FIRST_RECORD + b"\n" + line + b"\n"
    lines = as_members(records)
    variants["y_members.jsonl"] = b"\n".join(lines) + b"\n"
    variants["y_members_cut_short.jsonl"] = b"\n".join([*lines[:-1], lines[-1][: middle(lines[-1])]])
    variants["y_members_cut_first.jsonl"] = b"\n".join([lines[0][middle(lines[0]) :], *lines[1:]]) + b"\n"
    variants["y_members_tenth_cut.jsonl"] = b"\n".join(line[: middle(line)] if k == 5 else line for k, line in enumerate(lines[:10], 1)) + b"\n"
    variants["y_members_fifth_cut.jsonl"] = b"\n".join(line[: middle(line)] if k in (4, 8) else line for k, line in enumerate(lines[:10], 1)) + b"\n"
    variants["y_members_header.jsonl"] = b"\n".join([HEADER_RECORD, *lines[:9]]) + b"\n"
    for k, (name, data) in enumerate(sorted(variants.items()), 1):
        (out / name).write_bytes(data)
        (out / (name + ".dump")).write_text(dump(data, "jsonl"), encoding="utf-8", newline="\n")
        if k % 50 == 0 or k == len(variants):
            print(f"  jsonl-written: wrote {k} of {len(variants)}", flush=True)
    return len(variants)


def write_all(root: Path) -> int:
    """Writes the dump of every JSON text the corpus holds, then the JSON
    Lines files made from the suite; how many dumps."""
    written = 0
    for source, pattern in JSON_SOURCES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
        base = source_dir(root, source)
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        files = [file for file in sorted(base.glob(pattern)) if file.is_file()]
        for k, file in enumerate(files, 1):
            stem = file.relative_to(base).as_posix().replace("/", "__")
            target = root / "oracle" / source / (stem + ".dump")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(file.read_bytes(), "json"), encoding="utf-8", newline="\n")
            written += 1
            if k % 50 == 0 or k == len(files):
                print(f"  {source}: dumped {k} of {len(files)} under {pattern}", flush=True)
    written += write_lines(root)
    print(f"oracle {root / 'oracle'}: {written} JSON dumps", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what Python's json module reads from the corpus's JSON texts.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("file", nargs="?", type=Path, help="one file, dumped to stdout; a .jsonl or .ndjson name reads as JSON Lines")
    args = parser.parse_args(argv)
    if args.file is not None:
        format_name = "jsonl" if args.file.suffix.lower() in (".jsonl", ".ndjson") else "json"
        sys.stdout.write(dump(args.file.read_bytes(), format_name))
        return 0
    count = write_all(args.dir)
    print(f"{count} dumps written under {args.dir / 'oracle'}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
