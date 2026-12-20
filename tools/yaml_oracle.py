"""Dump what PyYAML reads from each YAML stream of the corpus, and what the YAML test suite's JSON says each test's stream loads as, for the yaml reader's and cut's tests.

PyYAML, which has no code in common with TREX, reads each of the corpus's
own YAML files event by event, and this tool writes one text file the Rust
tests compare TREX against: every node of every document in stream order
with its path, or the error the reading gives. A scalar's kind is the type
PyYAML's resolver gives its tag, by YAML 1.1's rules, where TREX reads YAML
1.2.2's core schema; the tests pin each difference by its cause.

Each test of the YAML test suite whose directory holds an in.json, and no
`error` file, has the JSON of what its stream loads as, one value a
document, which Python's json module reads value after value. This tool
writes it in the same shape, the aliases expanded as a loader expands them
and an object's entries in the order of their keys, which carries no meaning
in JSON, so the tests check the kinds the core schema gives against the
suite's own. An error test's in.json is passed over: the suite says the
stream is to be refused.

The dumps are written under target/corpus/oracle/<source>/, apart from the
source directories tools/corpus_manifest.py walks.

    python tools/yaml_oracle.py                   # every YAML stream the corpus holds
    python tools/yaml_oracle.py --dir PATH        # a corpus elsewhere
    python tools/yaml_oracle.py path/to/some.yml  # one file, to stdout

Lines are tab-separated:

    file   format=yaml  documents=N  oracle=O
    node   PATH  kind=K  text=T  anchor=A  tag=G
    node   PATH  kind=object  len=N  anchor=A  tag=G
    key    PATH  kind=K  text=T
    alias  PATH  name=N
    file   format=yaml  error=MESSAGE  oracle=O

PATH is a JSON Pointer led by the document's number from 0: a mapping's
value under its key's text, a sequence's item under its place from 0. A key
is written at its entry's path before its value, a collection key by its
flow text on one line, and nothing inside a key is written apart from it.
PATH, the texts and the names are written as json.dumps writes a string. A
kind is object, array, string, number, boolean or null, or other for a tag
of any other type; an anchor and a tag are written where the stream writes
one. A mapping's len is its entries in PyYAML's reading and its distinct
keys in a suite test's JSON, whose objects have no two keys alike; a number,
a boolean and a null carry no text in the JSON, which writes them in its
own notation.

PyYAML 6.0.3 is pinned: pip install pyyaml==6.0.3 here, or into the Python
binding's venv at target/pyvenv.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

import yaml

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose YAML files are dumped: a source and the glob of
# its files.
YAML_SOURCES = [
    ("loghub", ".github/workflows/*.yml"),
    ("small", "*.yml"),
    ("schemastore", "**/*.yaml"),
    ("schemastore", "**/*.yml"),
]

SUITE = "yaml-test-suite"

ORACLE = f"PyYAML {yaml.__version__}"

# The prefix the `!!` handle stands for, and the kind each type under it is.
CORE = "tag:yaml.org,2002:"
KINDS = {"str": "string", "int": "number", "float": "number", "bool": "boolean", "null": "null"}


class Node:
    """One node as PyYAML's events give it: its kind, the tag and anchor the
    stream writes, a scalar's text, the anchor an alias names, and a
    collection's nodes, a mapping's keys and values in turn."""

    def __init__(self, kind: str, tag: str | None = None, anchor: str | None = None, text: str | None = None, alias: str | None = None):
        self.kind = kind
        self.tag = tag
        self.anchor = anchor
        self.text = text
        self.alias = alias
        self.items: list[Node] = []


def scalar_kind(tag: str) -> str:
    """The kind of a scalar PyYAML types with `tag`."""
    if tag.startswith(CORE):
        return KINDS.get(tag[len(CORE):], "other")
    return "other"


def documents_of(data: bytes) -> list[Node]:
    """The root of each document PyYAML reads from `data`, its scalars typed
    as PyYAML's composer types them."""
    resolver = yaml.resolver.Resolver()
    roots: list[Node] = []
    open_: list[Node] = []

    def add(node: Node) -> None:
        if open_:
            open_[-1].items.append(node)
        else:
            roots.append(node)

    for event in yaml.parse(data, Loader=yaml.SafeLoader):
        if isinstance(event, yaml.ScalarEvent):
            resolved = event.tag if event.tag not in (None, "!") else resolver.resolve(yaml.ScalarNode, event.value, event.implicit)
            add(Node(scalar_kind(resolved), event.tag, event.anchor, text=event.value))
        elif isinstance(event, yaml.AliasEvent):
            add(Node("alias", alias=event.anchor))
        elif isinstance(event, (yaml.MappingStartEvent, yaml.SequenceStartEvent)):
            node = Node("object" if isinstance(event, yaml.MappingStartEvent) else "array", event.tag, event.anchor)
            add(node)
            open_.append(node)
        elif isinstance(event, (yaml.MappingEndEvent, yaml.SequenceEndEvent)):
            open_.pop()
    return roots


def pointer(text: str) -> str:
    """A JSON Pointer's token for `text`, `~` and `/` escaped as RFC 6901
    writes them."""
    return text.replace("~", "~0").replace("/", "~1")


def literal(text: str) -> str:
    """`text` as a JSON string literal the way TREX writes one: quoted, the
    quote and the backslash escaped, and each control character as a
    backslash, `u` and four lowercase hex digits."""
    out = ['"']
    for c in text:
        if c in '"\\':
            out.append("\\" + c)
        elif ord(c) < 0x20:
            out.append(f"\\u{ord(c):04x}")
        else:
            out.append(c)
    out.append('"')
    return "".join(out)


def flow_scalar(text: str) -> str:
    """A scalar's text as a collection key's flow text writes it: as it is
    where every character is a letter, a digit, a space between others or
    one of `._-+/~()$^=;@`, and otherwise as a JSON string literal."""
    plain = text != "" and not text.startswith(" ") and not text.endswith(" ") and all(c.isalnum() or c in " ._-+/~()$^=;@" for c in text)
    return text if plain else literal(text)


def flow_text(node: Node) -> str:
    """`node` written in flow style on one line."""
    if node.kind == "object":
        pairs = zip(node.items[0::2], node.items[1::2])
        return "{" + ", ".join(f"{flow_text(key)}: {flow_text(value)}" for key, value in pairs) + "}"
    if node.kind == "array":
        return "[" + ", ".join(flow_text(item) for item in node.items) + "]"
    if node.kind == "alias":
        return f"*{node.alias}"
    return flow_scalar(node.text or "")


def key_text(node: Node) -> str:
    """The text a key is written as in a path: a scalar's text, an alias as
    `*name`, a collection as its flow text."""
    if node.kind in ("object", "array"):
        return flow_text(node)
    if node.kind == "alias":
        return f"*{node.alias}"
    return node.text or ""


def lines_of(roots: list[Node]) -> list[str]:
    """The node lines of every document, in stream order."""
    out: list[str] = []

    def visit(node: Node, path: str) -> None:
        if node.kind == "alias":
            out.append(f"alias\t{json.dumps(path)}\tname={json.dumps(node.alias)}")
            return
        line = f"node\t{json.dumps(path)}\tkind={node.kind}"
        if node.kind == "object":
            line += f"\tlen={len(node.items) // 2}"
        elif node.kind == "array":
            line += f"\tlen={len(node.items)}"
        else:
            line += f"\ttext={json.dumps(node.text)}"
        if node.anchor is not None:
            line += f"\tanchor={json.dumps(node.anchor)}"
        if node.tag is not None:
            line += f"\ttag={json.dumps(node.tag)}"
        out.append(line)
        if node.kind == "object":
            for key, value in zip(node.items[0::2], node.items[1::2]):
                text = key_text(key)
                here = f"{path}/{pointer(text)}"
                out.append(f"key\t{json.dumps(here)}\tkind={key.kind}\ttext={json.dumps(text)}")
                visit(value, here)
        elif node.kind == "array":
            for place, item in enumerate(node.items):
                visit(item, f"{path}/{place}")

    for number, root in enumerate(roots):
        visit(root, f"/{number}")
    return out


def dump(data: bytes) -> str:
    """The dump of `data` read as a YAML stream by PyYAML: its file line and
    its node lines, or the error the reading gives."""
    try:
        # Composing reads what parsing alone does not, an alias with no
        # anchor before it among them.
        list(yaml.compose_all(data, Loader=yaml.SafeLoader))
        roots = documents_of(data)
    except (yaml.YAMLError, ValueError, RecursionError) as refused:
        message = f"{type(refused).__name__}: {refused}".replace("\t", " ").replace("\n", " ")
        return f"file\tformat=yaml\terror={message}\toracle={ORACLE}\n"
    head = f"file\tformat=yaml\tdocuments={len(roots)}\toracle={ORACLE}\n"
    return head + "".join(line + "\n" for line in lines_of(roots))


def json_values(text: str) -> list[object]:
    """The JSON values `text` holds one after another, as Python's json
    module reads them."""
    decoder = json.JSONDecoder()
    values: list[object] = []
    at = 0
    while True:
        while at < len(text) and text[at] in " \t\r\n":
            at += 1
        if at >= len(text):
            return values
        value, at = decoder.raw_decode(text, at)
        values.append(value)


def json_dump(text: str) -> str:
    """The dump of a suite test's in.json, `text`: its values as node lines,
    one value a document."""
    values = json_values(text)
    out: list[str] = []

    def visit(value: object, path: str) -> None:
        here = json.dumps(path)
        if isinstance(value, dict):
            out.append(f"node\t{here}\tkind=object\tlen={len(value)}")
            for key, item in sorted(value.items()):
                visit(item, f"{path}/{pointer(key)}")
        elif isinstance(value, list):
            out.append(f"node\t{here}\tkind=array\tlen={len(value)}")
            for place, item in enumerate(value):
                visit(item, f"{path}/{place}")
        elif isinstance(value, str):
            out.append(f"node\t{here}\tkind=string\ttext={json.dumps(value)}")
        elif isinstance(value, bool):
            out.append(f"node\t{here}\tkind=boolean")
        elif value is None:
            out.append(f"node\t{here}\tkind=null")
        else:
            out.append(f"node\t{here}\tkind=number")

    for number, value in enumerate(values):
        visit(value, f"/{number}")
    head = f"file\tformat=yaml\tdocuments={len(values)}\toracle=in.json\n"
    return head + "".join(line + "\n" for line in out)


def dump_name(relative: str) -> str:
    """The dump file of the file at `relative`, a path under its source's
    directory."""
    return relative.replace("/", "__") + ".dump"


def write_suite(root: Path) -> int:
    """Writes the dump of every suite test's in.json, named for the test's
    in.yaml, an error test's apart; how many dumps."""
    base = source_dir(root, SUITE)
    if not base.is_dir():
        print(f"absent {base}; the suite's oracles are not written", flush=True)
        return 0
    out = root / "oracle" / SUITE
    out.mkdir(parents=True, exist_ok=True)
    tests = sorted(found.parent for found in base.rglob("in.json") if not (found.parent / "error").exists())
    written: set[str] = set()
    for test in tests:
        name = dump_name((test / "in.yaml").relative_to(base).as_posix())
        (out / name).write_text(json_dump((test / "in.json").read_text(encoding="utf-8")), encoding="utf-8", newline="\n")
        written.add(name)
    # Every dump in the directory is this tool's, so a dump of a test it
    # does not write is removed.
    for stale in sorted(out.glob("*.dump")):
        if stale.name not in written:
            stale.unlink()
    print(f"  {SUITE}: dumped the JSON of {len(tests)} tests", flush=True)
    return len(tests)


def write_all(root: Path) -> int:
    """Writes the dump of every YAML stream the corpus holds and of every
    suite test's JSON; how many dumps."""
    written = write_suite(root)
    for source, pattern in YAML_SOURCES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
        base = source_dir(root, source)
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        files = [file for file in sorted(base.glob(pattern)) if file.is_file()]
        for file in files:
            target = root / "oracle" / source / dump_name(file.relative_to(base).as_posix())
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(file.read_bytes()), encoding="utf-8", newline="\n")
            written += 1
        print(f"  {source}: dumped {len(files)} under {pattern}", flush=True)
    print(f"oracle {root / 'oracle'}: {written} YAML dumps", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what PyYAML reads from the corpus's YAML streams, and the YAML test suite's JSON.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("file", nargs="?", type=Path, help="one file, dumped to stdout")
    args = parser.parse_args(argv)
    if args.file is not None:
        sys.stdout.write(dump(args.file.read_bytes()))
        return 0
    count = write_all(args.dir)
    print(f"{count} dumps written under {args.dir / 'oracle'}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
