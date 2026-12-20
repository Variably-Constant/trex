"""Dump what Python's csv module reads from each table of the corpus, for the csv reader's, cut's and detector's tests.

For each table the corpus holds, the standard library's csv module, which
has no code in common with TREX, reads the bytes in its strict mode with the
separator the file's format names, a comma for CSV and a tab for TSV, and
this tool writes one text file the Rust tests compare TREX against: each
record's line and fields, or the error the reading gives, and whether the
file opens with a header row as its source says: every csv-spectrum file
does, as its expected readings key each row by the first row's names, and so
does every loghub table, whose first line names its columns. The dumps are
written under target/corpus/oracle/<source>/.

The bytes are read as UTF-8 and handed to the reader whole, line ends kept as
written. A line that holds nothing is no record, as the reader gives it no
field.

Tables are written under oracle/csv-written/, each with its dump beside it:
every csv-spectrum and loghub table without its first record, which has no
header then, and every csv-spectrum table written again with tabs between
the fields by the csv module's excel-tab dialect, a TSV with its header.

    python tools/csv_oracle.py                   # every table the corpus holds
    python tools/csv_oracle.py --dir PATH        # a corpus elsewhere
    python tools/csv_oracle.py path/to/some.csv  # one file, to stdout

Lines are tab-separated:

    file    format=F  separator=S  records=N  header=H  oracle=O
    record  LINE  FIELDS
    file    format=F  separator=S  error=MESSAGE  header=H  oracle=O

F is csv or tsv and S comma or tab. H is yes or no where the source says,
and unknown where it does not. LINE is the line a record starts on, from 1,
and FIELDS the record's fields as a JSON array of strings, as json.dumps
writes one, every character outside printable ASCII escaped.
"""

from __future__ import annotations

import argparse
import csv
import io
import json
import sys
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose tables are dumped: a source, the glob of its
# files, the format, and whether the source says each opens with a header.
CSV_SOURCES = [
    ("csv-spectrum", "csvs/*.csv", "csv", "yes"),
    ("loghub", "*/*.csv", "csv", "yes"),
    ("skeleton", "skeleton-suite-pronom-export-2017-09-20-sig-file-v92/fmt/fmt-57[78]-signature-id-9*.ics", "tsv", "unknown"),
]

SEPARATORS = {"csv": ",", "tsv": "\t"}
NAMES = {",": "comma", "\t": "tab"}

ORACLE = f"Python {sys.version.split()[0]}/csv {csv.__version__}"


def read(data: bytes, separator: str) -> list[tuple[int, list[str]]]:
    """The records of `data` read as UTF-8 by the csv module in its strict
    mode with `separator` between the fields: each with the line it starts on,
    a line that holds nothing left out."""
    text = data.decode("utf-8")
    reader = csv.reader(io.StringIO(text, newline=""), delimiter=separator, strict=True)
    records = []
    before = 0
    for row in reader:
        start = before + 1
        before = reader.line_num
        if row:
            records.append((start, row))
    return records


def dump(data: bytes, format_name: str, header: str) -> str:
    """The dump of `data` read as a table of `format_name`."""
    separator = SEPARATORS[format_name]
    head = f"file\tformat={format_name}\tseparator={NAMES[separator]}"
    try:
        records = read(data, separator)
    except (ValueError, csv.Error) as refused:
        message = f"{type(refused).__name__}: {refused}".replace("\t", " ").replace("\n", " ")
        return f"{head}\terror={message}\theader={header}\toracle={ORACLE}\n"
    lines = [f"record\t{line}\t{json.dumps(fields)}\n" for line, fields in records]
    return f"{head}\trecords={len(records)}\theader={header}\toracle={ORACLE}\n" + "".join(lines)


def without_first_record(data: bytes) -> bytes | None:
    """`data` with its first record left out, where that leaves two records
    or more: its bytes from the line the second record starts on."""
    records = read(data, ",")
    if len(records) < 3:
        return None
    second = records[1][0]
    lines = data.splitlines(keepends=True)
    return b"".join(lines[second - 1 :])


def as_tsv(data: bytes) -> bytes:
    """`data`, a CSV table, written again with tabs between its fields by the
    csv module's excel-tab dialect, its line ends kept as the first record's."""
    out = io.StringIO(newline="")
    ending = "\r\n" if b"\r\n" in data else "\n"
    writer = csv.writer(out, dialect="excel-tab", lineterminator=ending)
    for _line, fields in read(data, ","):
        writer.writerow(fields)
    return out.getvalue().encode("utf-8")


def write_all(root: Path) -> int:
    """Writes the dump of every table the corpus holds and of the tables
    written from them; how many dumps."""
    written = 0
    out = root / "oracle" / "csv-written"
    out.mkdir(parents=True, exist_ok=True)
    for source, pattern, format_name, header in CSV_SOURCES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
        base = source_dir(root, source)
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        files = [file for file in sorted(base.glob(pattern)) if file.is_file()]
        for k, file in enumerate(files, 1):
            data = file.read_bytes()
            stem = file.relative_to(base).as_posix().replace("/", "__")
            target = root / "oracle" / source / (stem + ".dump")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(data, format_name, header), encoding="utf-8", newline="\n")
            written += 1
            if format_name == "csv":
                bare = without_first_record(data)
                if bare is not None:
                    name = f"{source}__{stem}.bare.csv"
                    (out / name).write_bytes(bare)
                    (out / (name + ".dump")).write_text(dump(bare, "csv", "no"), encoding="utf-8", newline="\n")
                    written += 1
            if source == "csv-spectrum":
                name = f"{source}__{stem}.tsv"
                tsv = as_tsv(data)
                (out / name).write_bytes(tsv)
                (out / (name + ".dump")).write_text(dump(tsv, "tsv", header), encoding="utf-8", newline="\n")
                written += 1
            if k % 10 == 0 or k == len(files):
                print(f"  {source}: dumped {k} of {len(files)} under {pattern}", flush=True)
    print(f"oracle {root / 'oracle'}: {written} table dumps", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what Python's csv module reads from the corpus's tables.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("file", nargs="?", type=Path, help="one file, dumped to stdout; a .tsv or .tab name reads with tabs")
    args = parser.parse_args(argv)
    if args.file is not None:
        format_name = "tsv" if args.file.suffix.lower() in (".tsv", ".tab") else "csv"
        sys.stdout.write(dump(args.file.read_bytes(), format_name, "unknown"))
        return 0
    count = write_all(args.dir)
    print(f"{count} dumps written under {args.dir / 'oracle'}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
