"""Write the tables TREX's legacy decoders read, from the corpus's WHATWG and Unicode Consortium files.

The WHATWG Encoding Standard's indexes.json holds every index its legacy
encodings decode through, and encodings.json every label naming an
encoding; the Unicode Consortium's MICSFT EBCDIC mappings hold the four
EBCDIC code pages. This tool reads them from the corpus that
tools/fetch_corpus.py fetches and writes two files into the crate:

    src/encoding/indexes.bin    every index, as code points
    src/encoding/labels.rs      every label, with the encoding it names

indexes.bin opens with the eight bytes TREXIDX1 and a little-endian u32
count of indexes; each index is then a u8 name length, the name in ASCII, a
u32 entry count and the entries, each a little-endian u32: the code point a
pointer decodes to, or 0xFFFFFFFF where the index has none. gb18030-ranges
is stored as its pairs, pointer then code point. An EBCDIC page is an index
of 256 entries, one a byte.

    python tools/encoding_tables.py               # from target/corpus
    python tools/encoding_tables.py --dir PATH    # a corpus elsewhere
    python tools/encoding_tables.py --check       # fail where the files differ
"""

from __future__ import annotations

import argparse
import json
import re
import struct
import sys
from pathlib import Path

from fetch_corpus import default_dir, source_dir

NONE = 0xFFFFFFFF

# The EBCDIC pages: the index name, the mapping file, and the labels that
# name the page: the IANA character-set registry's name and aliases for
# IBM037, IBM500 and IBM1026, and for IBM875, which the registry does not
# list, the mapping file's own names.
EBCDIC = [
    ("ibm037", "CP037.TXT", ["ibm037", "cp037", "csibm037", "ebcdic-cp-us", "ebcdic-cp-ca", "ebcdic-cp-wt", "ebcdic-cp-nl"]),
    ("ibm500", "CP500.TXT", ["ibm500", "cp500", "csibm500", "ebcdic-cp-be", "ebcdic-cp-ch"]),
    ("ibm875", "CP875.TXT", ["ibm875", "cp875"]),
    ("ibm1026", "CP1026.TXT", ["ibm1026", "cp1026", "csibm1026"]),
]

# UTF-32, which XML 1.0's Appendix F detects, under the IANA registry's
# names and aliases.
UTF32 = [
    ("UTF-32BE", ["utf-32be", "csutf32be"]),
    ("UTF-32LE", ["utf-32le", "csutf32le"]),
    ("UTF-32", ["utf-32", "csutf32"]),
]


def ebcdic_page(path: Path) -> list[int]:
    """The 256 code points of an EBCDIC page's mapping file, one a byte."""
    page = [NONE] * 256
    for line in path.read_text(encoding="ascii").splitlines():
        match = re.match(r"0x([0-9A-Fa-f]{2})\s+0x([0-9A-Fa-f]{4})", line)
        if match:
            page[int(match.group(1), 16)] = int(match.group(2), 16)
    return page


def indexes(root: Path) -> list[tuple[str, list[int]]]:
    """Every index, WHATWG's in name order, then the EBCDIC pages."""
    data = json.loads((source_dir(root, "whatwg-encoding") / "indexes.json").read_text(encoding="utf-8"))
    out: list[tuple[str, list[int]]] = []
    for name in sorted(data):
        values = data[name]
        if name == "gb18030-ranges":
            flat = [number for pair in values for number in pair]
        else:
            flat = [NONE if value is None else value for value in values]
        out.append((name, flat))
    base = source_dir(root, "unicode-ebcdic")
    for name, file, _labels in EBCDIC:
        out.append((name, ebcdic_page(base / file)))
    return out


def labels(root: Path) -> list[tuple[str, str]]:
    """Every label with the encoding it names, in label order."""
    groups = json.loads((source_dir(root, "whatwg-encoding") / "encodings.json").read_text(encoding="utf-8"))
    pairs: list[tuple[str, str]] = []
    for group in groups:
        for encoding in group["encodings"]:
            pairs.extend((label, encoding["name"]) for label in encoding["labels"])
    for name, labelled in UTF32:
        pairs.extend((label, name) for label in labelled)
    for name, _file, labelled in EBCDIC:
        pairs.extend((label, name.upper()) for label in labelled)
    seen: dict[str, str] = {}
    for label, name in pairs:
        if seen.setdefault(label, name) != name:
            raise SystemExit(f"the label {label} names both {seen[label]} and {name}")
    return sorted(seen.items())


def index_bytes(tables: list[tuple[str, list[int]]]) -> bytes:
    out = bytearray(b"TREXIDX1")
    out += struct.pack("<I", len(tables))
    for name, values in tables:
        encoded = name.encode("ascii")
        out += struct.pack("<B", len(encoded)) + encoded + struct.pack("<I", len(values))
        out += struct.pack(f"<{len(values)}I", *values)
    return bytes(out)


def label_source(pairs: list[tuple[str, str]]) -> str:
    lines = [
        "//! Every label that names an encoding TREX decodes, with the encoding it",
        "//! names: the WHATWG Encoding Standard's labels, UTF-32's and the EBCDIC",
        "//! pages', written by tools/encoding_tables.py.",
        "",
        "/// Each label, lowercase, with the encoding it names, in label order.",
        "pub(crate) const LABELS: &[(&str, &str)] = &[",
    ]
    lines += [f'    ("{label}", "{name}"),' for label, name in pairs]
    lines += ["];", ""]
    return "\n".join(lines)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Write the tables TREX's legacy decoders read.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("--check", action="store_true", help="compare with the files in the crate instead of writing them")
    args = parser.parse_args(argv)
    out = Path(__file__).resolve().parent.parent / "src" / "encoding"
    files = {
        out / "indexes.bin": index_bytes(indexes(args.dir)),
        out / "labels.rs": label_source(labels(args.dir)).encode("utf-8"),
    }
    if args.check:
        stale = [path.name for path, data in files.items() if not path.is_file() or path.read_bytes() != data]
        if stale:
            print(f"{', '.join(stale)} differ from what the corpus gives; run tools/encoding_tables.py", file=sys.stderr)
            return 1
        print("the encoding tables are current")
        return 0
    out.mkdir(parents=True, exist_ok=True)
    for path, data in files.items():
        path.write_bytes(data)
        print(f"wrote {path} ({len(data)} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
