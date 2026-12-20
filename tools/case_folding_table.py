"""Write TREX's case folding table from the Unicode Consortium's CaseFolding.txt.

CaseFolding.txt gives each character that folds, what it folds to, and a
status: C, common to both foldings; S, simple folding alone; F, full folding
alone; T, the Turkic dotted and dotless i, which TREX does not read. Simple
case folding is the C and S lines, one character to one. Full case folding is
the C and F lines, one character to one, two or three. This tool reads the
file from the corpus that tools/fetch_corpus.py fetches and writes one file
into the crate:

    src/casefold/table.rs    the two foldings and the classes of the simple one

The table holds the file's Unicode version; the simple folding as rows of
characters, each character's place holding what it folds to, with the row
each run of that many characters reads; each character whose full folding is
two or three characters, with those; and each set of characters with one
simple folding.

A row holds a power of two of characters, and the tool takes the size at which
the rows and their index are the fewest bytes. --sizes prints the bytes at
each size. What a size costs a fold of text is timed by the crate's test
casefold::tests::what_a_rows_size_costs_a_fold.

    python tools/case_folding_table.py               # from target/corpus
    python tools/case_folding_table.py --dir PATH    # a corpus elsewhere
    python tools/case_folding_table.py --check       # fail where the file differs
    python tools/case_folding_table.py --sizes       # the table's bytes at each row size
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

SOURCE = "unicode-casefolding"


def foldings(path: Path) -> tuple[tuple[int, int, int], dict[int, int], dict[int, tuple[int, ...]]]:
    """The file's Unicode version, its simple folding and its full folding,
    the last holding only the characters whose full folding is more than one
    character."""
    text = path.read_text(encoding="utf-8")
    named = re.match(r"# CaseFolding-(\d+)\.(\d+)\.(\d+)\.txt", text)
    if named is None:
        raise SystemExit(f"{path} does not open with its name and version")
    version = (int(named.group(1)), int(named.group(2)), int(named.group(3)))
    simple: dict[int, int] = {}
    full: dict[int, tuple[int, ...]] = {}
    for number, line in enumerate(text.splitlines(), 1):
        fields = line.split("#", 1)[0].split(";")
        if len(fields) < 3:
            continue
        point = int(fields[0], 16)
        status = fields[1].strip()
        targets = tuple(int(target, 16) for target in fields[2].split())
        if status in ("C", "S"):
            if len(targets) != 1 or point in simple:
                raise SystemExit(f"{path}:{number}: a second or longer simple folding of U+{point:04X}")
            simple[point] = targets[0]
        elif status == "F":
            if not 2 <= len(targets) <= 3 or point in full:
                raise SystemExit(f"{path}:{number}: a second full folding of U+{point:04X}, or one of {len(targets)} characters")
            full[point] = targets
        elif status != "T":
            raise SystemExit(f"{path}:{number}: the status {status!r} is none of C, F, S and T")
    for point, target in simple.items():
        if target in simple:
            raise SystemExit(f"U+{point:04X} folds to U+{target:04X}, which folds again")
    for point, targets in full.items():
        again = [target for target in targets if target in simple or target in full]
        if again:
            raise SystemExit(f"U+{point:04X} folds to U+{again[0]:04X}, which folds again")
    return version, simple, full


def character(point: int) -> str:
    return f"'\\u{{{point:X}}}'"


def index_type(rows: int) -> tuple[str, int]:
    """The type of one entry of the index and its bytes: the narrowest that
    numbers `rows` rows from 1, with 0 for a run that reads none."""
    return ("u8", 1) if rows < 256 else ("u16", 2)


def table_bytes(simple: dict[int, int], bits: int) -> int:
    """The bytes of the rows and of their index where a row holds 2**bits
    characters, a character being four bytes."""
    rows = len({point >> bits for point in simple})
    entries = (max(simple) >> bits) + 1
    return rows * (4 << bits) + entries * index_type(rows)[1]


def row_sizes(simple: dict[int, int]) -> range:
    """Every row size, as a power of two, from one character to a row through
    the first size that holds every character that folds in one row."""
    return range(max(simple).bit_length() + 1)


def row_bits(simple: dict[int, int]) -> int:
    """The row size, as a power of two, at which the rows and their index are
    the fewest bytes, and the smallest such size where two are level."""
    return min(row_sizes(simple), key=lambda bits: table_bytes(simple, bits))


def simple_rows(simple: dict[int, int], bits: int) -> tuple[list[int], list[list[int]]]:
    """The simple folding as rows of 2**bits characters. For each run of that
    many characters from U+0000 through the last run holding a character that
    folds: the number of the row the run reads, counting from 1, and 0 where
    no character of the run folds. Then the rows, each character's place
    holding what it folds to, and itself where it does not fold."""
    size = 1 << bits
    pages: list[int] = []
    rows: list[list[int]] = []
    for page in range((max(simple) >> bits) + 1):
        run = range(page * size, page * size + size)
        if not any(point in simple for point in run):
            pages.append(0)
            continue
        rows.append([simple.get(point, point) for point in run])
        pages.append(len(rows))
    return pages, rows


def table_source(version: tuple[int, int, int], simple: dict[int, int], full: dict[int, tuple[int, ...]]) -> str:
    classes: dict[int, list[int]] = {}
    for point, target in simple.items():
        classes.setdefault(target, [target]).append(point)
    bits = row_bits(simple)
    size = 1 << bits
    pages, rows = simple_rows(simple, bits)
    entry = index_type(len(rows))[0]
    name = ".".join(str(part) for part in version)
    lines = [
        f"//! Unicode {name}'s case foldings, from the Unicode Consortium's",
        "//! CaseFolding.txt, written by tools/case_folding_table.py.",
        "",
        "/// The Unicode version the foldings are of, which a test holds to the",
        "/// version of `char`'s own tables.",
        "#[cfg(test)]",
        f"pub(super) const UNICODE: (u8, u8, u8) = ({version[0]}, {version[1]}, {version[2]});",
        "",
        "/// The power of two a row of `SIMPLE_ROWS` holds characters of: the size",
        "/// at which the rows and their index are the fewest bytes, which",
        "/// `python tools/case_folding_table.py --sizes` prints at each size.",
        f"pub(super) const SIMPLE_ROW_BITS: u32 = {bits};",
        "",
        f"/// For each run of {size} characters from U+0000 on, the row of",
        "/// `SIMPLE_ROWS` the run reads, counting from 1, and 0 where no character",
        "/// of the run folds. No character past the last run folds.",
        f"pub(super) static SIMPLE_PAGES: [{entry}; {len(pages)}] = [",
    ]
    lines += ["    " + " ".join(f"{row}," for row in pages[at : at + 16]) for at in range(0, len(pages), 16)]
    lines += [
        "];",
        "",
        f"/// Rows of {size} characters: at each character's place its simple case",
        "/// folding, and the character itself where it does not fold.",
        f"pub(super) static SIMPLE_ROWS: [[char; {size}]; {len(rows)}] = [",
    ]
    for row in rows:
        lines.append("    [")
        lines += ["        " + " ".join(f"{character(point)}," for point in row[at : at + 8]) for at in range(0, size, 8)]
        lines.append("    ],")
    lines += [
        "];",
        "",
        "/// Each character whose full case folding is two or three characters,",
        "/// with those characters, in character order.",
        "pub(super) static FULL: &[(char, &str)] = &[",
    ]
    for point in sorted(full):
        folded = "".join(f"\\u{{{target:X}}}" for target in full[point])
        lines.append(f'    ({character(point)}, "{folded}"),')
    lines += [
        "];",
        "",
        "/// Each set of two or more characters with one simple case folding: the",
        "/// character they fold to, then the set in character order, that",
        "/// character among them. The sets are in the order of the first.",
        "pub(super) static CLASSES: &[(char, &[char])] = &[",
    ]
    for target in sorted(classes):
        members = ", ".join(character(point) for point in sorted(classes[target]))
        lines.append(f"    ({character(target)}, &[{members}]),")
    lines += ["];", ""]
    return "\n".join(lines)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Write TREX's case folding table.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("--check", action="store_true", help="compare with the file in the crate instead of writing it")
    parser.add_argument("--sizes", action="store_true", help="print the simple folding's bytes at each row size instead of writing it")
    args = parser.parse_args(argv)
    version, simple, full = foldings(source_dir(args.dir, SOURCE) / "CaseFolding.txt")
    pinned = SOURCES[SOURCE]["pin"]
    if ".".join(str(part) for part in version) != pinned:
        raise SystemExit(f"the corpus file is of Unicode {version}, and the source is pinned to {pinned}")
    bits = row_bits(simple)
    if args.sizes:
        for size in row_sizes(simple):
            rows = len({point >> size for point in simple})
            taken = ", the fewest" if size == bits else ""
            print(f"rows of {1 << size}: {rows} of them, {table_bytes(simple, size)} bytes{taken}")
        return 0
    path = Path(__file__).resolve().parent.parent / "src" / "casefold" / "table.rs"
    data = table_source(version, simple, full).encode("utf-8")
    if args.check:
        # A checkout may hold the file with either line ending.
        if not path.is_file() or path.read_bytes().replace(b"\r\n", b"\n") != data:
            print(f"{path.name} differs from what the corpus gives; run tools/case_folding_table.py", file=sys.stderr)
            return 1
        print("the case folding table is current")
        return 0
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    rows = len(simple_rows(simple, bits)[1])
    print(f"wrote {path} ({len(data)} bytes): {len(simple)} simple foldings in {rows} rows of {1 << bits}, {len(full)} full foldings of more than one character")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
