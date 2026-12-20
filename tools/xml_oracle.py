"""Dump what Python's xml.etree reads from each XML document of the corpus, for the xml reader's and cut's tests.

The W3C XML conformance test suite's catalogs name each test by what a
processor must do with its document: TYPE valid or invalid, a well-formed
document; not-wf, one a processor must refuse; error, one it may refuse;
ENTITIES the entities outside the file it needs; VERSION, EDITION,
RECOMMENDATION and NAMESPACE the rules it is read by. For each test's
document, and for the corpus's own XML files, Python's xml.etree, over
expat, which has no code in common with TREX, reads the bytes, and this tool
writes one text file the Rust tests compare TREX against: every node inside
the root element in document order with its path, or the error the reading
gives. The suite's catalog is written as one line a test in
oracle/xmlts/tests.tsv; the dumps are written under
target/corpus/oracle/<source>/, apart from the source directories
tools/corpus_manifest.py walks.

Each document is read twice. The first reading is xml.etree's own, its
XMLParser over expat replacing each reference to an internal entity with the
entity's text, and what it refuses is the dump's error: an error inside an
entity's text, and a reference to an entity whose text is outside the
document, or that is declared nowhere, which it refuses as undefined. The
second reading, of a document the first reads, is expat as xml.etree's
XMLParser sets it up, namespace-aware, with its text buffered and its
attributes in order, the comments and processing instructions inside the
root element kept, and a default handler set: expat then reads no internal
entity's text, and reports each reference to one in content where it is, a
reference node of its own. Expat gives an attribute's value with its
references replaced, so a value whose literal holds an entity reference is
written as the literal reads in the document's text, decoded as expat
decodes it, by XML's normalization of an attribute value with each entity
reference kept as written. Names are
expanded, {namespace}local, as expat gives them, and a namespace declaration
is no attribute to it. A path is lxml's getpath shape over the expanded
names: an element step its name, with its place among the siblings of that
name where it has one, text() for a text, comment(),
processing-instruction('target') and reference() placed the same way, and
@name for an attribute; a text of whitespace alone counts among the texts
and is not written.

    python tools/xml_oracle.py                   # every XML document the corpus holds
    python tools/xml_oracle.py --dir PATH        # a corpus elsewhere
    python tools/xml_oracle.py path/to/some.xml  # one file, to stdout

Lines are tab-separated:

    file         format=xml  root=R  elements=N  depth=D  oracle=O
    element      PATH  name=N  len=L  keys=K
    attribute    PATH  name=N  text=T
    text         PATH  text=T
    comment      PATH  text=T
    instruction  PATH  name=N  text=T
    reference    PATH  name=N
    file         format=xml  error=MESSAGE  oracle=O

PATH, the names and the texts are written as json.dumps writes a string,
every character outside printable ASCII escaped. An element's len is its
child elements and its keys its attributes, which follow it in name order;
the root, the elements and the depth, the root counting one, are on the file
line.

tests.tsv has one line a test: its ID, TYPE, ENTITIES, VERSION, EDITION,
RECOMMENDATION and NAMESPACE as the catalog writes them, empty where it
writes none, and the path of its document under the suite's directory.
"""

from __future__ import annotations

import argparse
import codecs
import json
import re
import sys
import xml.etree.ElementTree as ET
from collections import Counter
from pathlib import Path
from xml.parsers import expat

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose XML documents are dumped: a source and the glob
# of its files.
XML_SOURCES = [
    ("file-type", "fixture/*.xml"),
    ("small", "svg.svg"),
    ("small", "xhtml-*"),
    ("small", "xml-*.xml"),
    ("skeleton", "**/*.xml"),
]

ORACLE = f"Python {sys.version.split()[0]}/{expat.EXPAT_VERSION}"

SPACE = " \t\n\r"

XML_BASE = "{http://www.w3.org/XML/1998/namespace}base"

# The catalog attributes tests.tsv writes, in order.
TEST_FIELDS = ["ID", "TYPE", "ENTITIES", "VERSION", "EDITION", "RECOMMENDATION", "NAMESPACE"]


PREDEFINED = {"lt": "<", "gt": ">", "amp": "&", "apos": "'", "quot": '"'}


class Node:
    """A node of the tree expat's events build: an element with its tag, its
    attributes and its children; a text; a comment; a processing instruction
    with its target and data; or a reference with its entity's name as the
    tag."""

    __slots__ = ("kind", "tag", "attrib", "children", "text", "target")

    def __init__(self, kind: str, tag: str = "", text: str = "", target: str = "") -> None:
        self.kind = kind
        self.tag = tag
        self.attrib: dict[str, str] = {}
        self.children: list[Node] = []
        self.text = text
        self.target = target


def fixname(name: str) -> str:
    """A name as xml.etree writes it: {namespace}local where expat gives
    namespace}local."""
    return "{" + name if "}" in name else name


def encoding_of(data: bytes) -> str:
    """The codec of the encoding expat reads `data` by: its byte order
    mark's, UTF-16's where its first character takes two bytes, its XML
    declaration's, or UTF-8."""
    if data.startswith(codecs.BOM_UTF8):
        return "utf-8-sig"
    if data.startswith((codecs.BOM_UTF16_LE, codecs.BOM_UTF16_BE)):
        return "utf-16"
    if data.startswith(b"<\x00"):
        return "utf-16-le"
    if data.startswith(b"\x00<"):
        return "utf-16-be"
    declared = re.match(rb"<\?xml[^>]*?\bencoding\s*=\s*[\"']([A-Za-z][A-Za-z0-9._-]*)[\"']", data)
    return declared.group(1).decode("ascii") if declared else "utf-8"


class Decoded:
    """A document's text, decoded as expat decodes it, and the character
    each byte offset expat gives starts, the offsets asked for in document
    order."""

    def __init__(self, data: bytes) -> None:
        encoding = encoding_of(data)
        self.data = data
        try:
            self.text = data.decode(encoding)
        except (UnicodeDecodeError, LookupError) as undecoded:
            raise RuntimeError(f"expat reads the document, and its text does not decode as {encoding}: {undecoded}") from undecoded
        self.decoder = codecs.getincrementaldecoder(encoding)()
        self.bytes = 0
        self.chars = 0

    def at(self, offset: int) -> int:
        """The character the byte `offset` starts; no offset asked for
        before is past it."""
        self.chars += len(self.decoder.decode(self.data[self.bytes : offset]))
        self.bytes = offset
        return self.chars


def start_tag(text: str, at: int) -> str:
    """The start tag at character `at` of `text`, to its closing `>` outside
    its quotes."""
    if not text.startswith("<", at):
        raise RuntimeError(f"no start tag at character {at}, where expat reads one")
    quote = None
    for k in range(at, len(text)):
        c = text[k]
        if quote is not None:
            if c == quote:
                quote = None
        elif c in "\"'":
            quote = c
        elif c == ">":
            return text[at : k + 1]
    raise RuntimeError(f"no > closes the start tag at character {at}, which expat reads")


def refuse(data: bytes) -> None:
    """Raises what xml.etree raises reading `data`: its XMLParser replaces
    each reference to an internal entity with the entity's text, so an error
    inside that text is refused, and it refuses a reference to an entity
    whose text it does not read as undefined."""
    parser = ET.XMLParser(target=ET.TreeBuilder(insert_comments=True, insert_pis=True))
    parser.feed(data)
    parser.close()


def literals(tag: str) -> tuple[str, dict[str, str]]:
    """The element's name as `tag`, a start tag, writes it, and each
    attribute's literal inside its quotes, by its name as written."""
    name = re.match(r"<([^\s/>]+)", tag)
    found: dict[str, str] = {}
    for attribute in re.finditer(r"([^\s=/>]+)\s*=\s*(\"[^\"]*\"|'[^']*')", tag[name.end() :]):
        found[attribute.group(1)] = attribute.group(2)[1:-1]
    return name.group(1), found


def holds_reference(literal: str) -> bool:
    """Whether an attribute's literal holds a reference to an entity, other
    than a character reference or a predefined entity."""
    return any(not body.startswith("#") and body not in PREDEFINED for body in re.findall(r"&([^;]*);", literal))


def kept_value(literal: str, cdata: bool) -> str:
    """An attribute value's literal normalized as XML normalizes it, each
    entity reference kept as written: its line ends read as line feeds, a
    character reference or a predefined entity by its character, each
    whitespace character a space, and, for a value of a declared type other
    than CDATA, no space at either end and each run of spaces one."""
    literal = literal.replace("\r\n", "\n").replace("\r", "\n")
    out: list[str] = []
    k = 0
    while k < len(literal):
        c = literal[k]
        if c == "&":
            end = literal.index(";", k)
            body = literal[k + 1 : end]
            if body.startswith("#x"):
                out.append(chr(int(body[2:], 16)))
            elif body.startswith("#"):
                out.append(chr(int(body[1:])))
            elif body in PREDEFINED:
                out.append(PREDEFINED[body])
            else:
                out.append(literal[k : end + 1])
            k = end + 1
            continue
        out.append(" " if c in "\t\n" else c)
        k += 1
    value = "".join(out)
    if not cdata:
        value = " ".join(part for part in value.split(" ") if part)
    return value


def read(data: bytes) -> Node:
    """The root element expat reads from `data`, with the comments,
    processing instructions and references inside it, where xml.etree reads
    the document."""
    refuse(data)
    source = Decoded(data)
    parser = expat.ParserCreate(None, "}")
    parser.buffer_text = True
    parser.ordered_attributes = True
    types: dict[tuple[str, str], str] = {}
    # The general entities declared with their text in the document.
    internal: set[str] = set()
    open_elements: list[Node] = []
    roots: list[Node] = []

    def add(node: Node) -> None:
        if open_elements:
            open_elements[-1].children.append(node)

    def start(name: str, attrs: list[str]) -> None:
        element = Node("element", fixname(name))
        for k in range(0, len(attrs), 2):
            element.attrib[fixname(attrs[k])] = attrs[k + 1]
        if element.attrib:
            written, found = literals(start_tag(source.text, source.at(parser.CurrentByteIndex)))
            for attribute, literal in found.items():
                if attribute == "xmlns" or attribute.startswith("xmlns:"):
                    continue
                key = fixname_of(attribute, element, attrs)
                if key is not None and holds_reference(literal):
                    element.attrib[key] = kept_value(literal, types.get((written, attribute), "CDATA") == "CDATA")
        if open_elements:
            add(element)
        else:
            roots.append(element)
        open_elements.append(element)

    def fixname_of(written: str, element: Node, attrs: list[str]) -> str | None:
        """The expanded name of the attribute written `written`: its local
        part matched against the names expat gave, where one has it."""
        local = written.split(":", 1)[-1]
        matches = [fixname(attrs[k]) for k in range(0, len(attrs), 2) if fixname(attrs[k]).split("}", 1)[-1] == local]
        return matches[0] if len(matches) == 1 else None

    def end(_name: str) -> None:
        open_elements.pop()

    def text(chars: str) -> None:
        if not open_elements:
            return
        children = open_elements[-1].children
        if children and children[-1].kind == "text":
            children[-1].text += chars
        else:
            children.append(Node("text", text=chars))

    def undefined(chars: str) -> ET.ParseError:
        return ET.ParseError(f"undefined entity {chars}: line {parser.CurrentLineNumber}, column {parser.CurrentColumnNumber}")

    def skipped(name: str, is_parameter: bool) -> None:
        if is_parameter:
            return
        if name not in internal:
            raise undefined(f"&{name};")
        add(Node("reference", tag=name))

    def default(chars: str) -> None:
        if chars.startswith("&") and chars.endswith(";"):
            raise undefined(chars)

    def attlist(element: str, attribute: str, kind: str, _default: str | None, _required: bool) -> None:
        types.setdefault((element, attribute), kind)

    def entity(name: str, is_parameter: bool, value: str | None, *_rest: object) -> None:
        if not is_parameter and value is not None:
            internal.add(name)

    parser.StartElementHandler = start
    parser.EndElementHandler = end
    parser.CharacterDataHandler = text
    parser.CommentHandler = lambda chars: add(Node("comment", text=chars))
    parser.ProcessingInstructionHandler = lambda target, chars: add(Node("instruction", target=target, text=chars))
    parser.SkippedEntityHandler = skipped
    parser.DefaultHandler = default
    parser.AttlistDeclHandler = attlist
    parser.EntityDeclHandler = entity
    try:
        parser.Parse(data, True)
    except expat.ExpatError as refused:
        raise ET.ParseError(str(refused)) from refused
    return roots[0]


def label(node: Node) -> str:
    """The step a child node's path ends with, before its place."""
    if node.kind == "text":
        return "text()"
    if node.kind == "comment":
        return "comment()"
    if node.kind == "instruction":
        return f"processing-instruction('{node.target}')"
    if node.kind == "reference":
        return "reference()"
    return node.tag


def walk(root: Node) -> tuple[list[str], int, int]:
    """The node lines of `root` and everything inside it, in document order;
    how many elements there are, and how deep they nest."""
    lines: list[str] = []
    elements = 0
    depth = 0
    stack: list[tuple] = [("element", f"/{root.tag}", root, 1)]
    while stack:
        item = stack.pop()
        if item[0] == "line":
            lines.append(item[1])
            continue
        _, path, element, level = item
        elements += 1
        depth = max(depth, level)
        children = [child for child in element.children if child.kind == "element"]
        lines.append(f"element\t{json.dumps(path)}\tname={json.dumps(element.tag)}\tlen={len(children)}\tkeys={len(element.attrib)}")
        for name in sorted(element.attrib):
            lines.append(f"attribute\t{json.dumps(path + '/@' + name)}\tname={json.dumps(name)}\ttext={json.dumps(element.attrib[name])}")
        labels = [label(node) for node in element.children]
        totals = Counter(labels)
        seen: Counter = Counter()
        inside: list[tuple] = []
        for node, step in zip(element.children, labels):
            seen[step] += 1
            here = f"{path}/{step}[{seen[step]}]" if totals[step] > 1 else f"{path}/{step}"
            if node.kind == "text":
                if node.text.strip(SPACE):
                    inside.append(("line", f"text\t{json.dumps(here)}\ttext={json.dumps(node.text)}"))
            elif node.kind == "comment":
                inside.append(("line", f"comment\t{json.dumps(here)}\ttext={json.dumps(node.text)}"))
            elif node.kind == "instruction":
                inside.append(("line", f"instruction\t{json.dumps(here)}\tname={json.dumps(node.target)}\ttext={json.dumps(node.text)}"))
            elif node.kind == "reference":
                inside.append(("line", f"reference\t{json.dumps(here)}\tname={json.dumps(node.tag)}"))
            else:
                inside.append(("element", here, node, level + 1))
        stack.extend(reversed(inside))
    return lines, elements, depth


def dump(data: bytes) -> str:
    """The dump of `data` read as an XML document: its file line and its
    node lines, or the error the reading gives."""
    try:
        root = read(data)
    except (ET.ParseError, ValueError, LookupError, RecursionError) as refused:
        message = f"{type(refused).__name__}: {refused}".replace("\t", " ").replace("\n", " ")
        return f"file\tformat=xml\terror={message}\toracle={ORACLE}\n"
    lines, elements, depth = walk(root)
    head = f"file\tformat=xml\troot={json.dumps(root.tag)}\telements={elements}\tdepth={depth}\toracle={ORACLE}\n"
    return head + "".join(line + "\n" for line in lines)


def catalogs(base: Path) -> list[Path]:
    """The suite's catalogs: the files the master catalog's internal subset
    names."""
    master = (base / "xmlconf.xml").read_text(encoding="utf-8")
    found = [base / m.group(1) for m in re.finditer(r'<!ENTITY\s+[\w.-]+\s+SYSTEM\s+"([^"]+)"', master)]
    if not found:
        raise SystemExit(f"{base / 'xmlconf.xml'} names no catalog")
    return found


def tests_of(catalog: Path) -> list[tuple[dict, str]]:
    """Each TEST of `catalog` with the base its URI is under: the catalog's
    TESTCASES elements and bare TEST sequences alike, read inside one
    wrapping element after the catalog's declaration."""
    raw = catalog.read_bytes()
    declared = re.match(rb"\s*<\?xml[^>]*encoding=[\"']([\w.-]+)[\"'][^>]*\?>", raw)
    text = raw.decode(declared.group(1).decode("ascii") if declared else "utf-8")
    text = re.sub(r"^\s*<\?xml[^>]*\?>", "", text)
    found: list[tuple[dict, str]] = []

    def visit(element: ET.Element, base: str) -> None:
        base = base + element.get(XML_BASE, "")
        for child in element:
            if child.tag == "TEST":
                found.append((dict(child.attrib), base))
            else:
                visit(child, base)

    visit(ET.fromstring("<CATALOG>" + text + "</CATALOG>"), "")
    return found


def dump_name(relative: str) -> str:
    """The dump file of the document at `relative`, a path under its
    source's directory."""
    return relative.replace("/", "__") + ".dump"


def write_suite(root: Path) -> int:
    """Writes tests.tsv and the dump of every test document of the suite;
    how many dumps."""
    base = source_dir(root, "xmlts")
    if not base.is_dir():
        print(f"absent {base}; the suite's oracles are not written", flush=True)
        return 0
    out = root / "oracle" / "xmlts"
    out.mkdir(parents=True, exist_ok=True)
    rows: list[str] = []
    documents: dict[str, Path] = {}
    for catalog in catalogs(base):
        for attrib, under in tests_of(catalog):
            document = (catalog.parent / under / attrib["URI"]).resolve()
            if not document.is_file():
                raise SystemExit(f"{catalog}: the test {attrib.get('ID')} names {document}, which the suite does not hold")
            relative = document.relative_to(base.resolve()).as_posix()
            documents[relative] = document
            rows.append("\t".join([*(attrib.get(field, "") for field in TEST_FIELDS), relative]))
    (out / "tests.tsv").write_text("".join(row + "\n" for row in rows), encoding="utf-8", newline="\n")
    for k, (relative, document) in enumerate(sorted(documents.items()), 1):
        (out / dump_name(relative)).write_text(dump(document.read_bytes()), encoding="utf-8", newline="\n")
        if k % 250 == 0 or k == len(documents):
            print(f"  xmlts: dumped {k} of {len(documents)} documents for {len(rows)} tests", flush=True)
    return len(documents)


def write_all(root: Path) -> int:
    """Writes the dump of every XML document the corpus holds, the suite's
    with its catalog; how many dumps."""
    written = write_suite(root)
    for source, pattern in XML_SOURCES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
        base = source_dir(root, source)
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        files = [file for file in sorted(base.glob(pattern)) if file.is_file()]
        for k, file in enumerate(files, 1):
            target = root / "oracle" / source / dump_name(file.relative_to(base).as_posix())
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(file.read_bytes()), encoding="utf-8", newline="\n")
            written += 1
            if k % 250 == 0 or k == len(files):
                print(f"  {source}: dumped {k} of {len(files)} under {pattern}", flush=True)
    print(f"oracle {root / 'oracle'}: {written} XML dumps", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what Python's xml.etree reads from the corpus's XML documents.")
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
