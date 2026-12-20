"""Dump what the SQLite engine reads from a database, for the rows cut's tests.

For each database the corpus holds, Python's standard sqlite3 module reads
every table's rows and every index's entry order, and this tool writes them
as one text file the Rust tests compare TREX's own reading against, cell
for cell. The dump is written under target/corpus/oracle/<source>/, apart
from the source directories tools/corpus_manifest.py walks.

    python tools/sqlite_oracle.py                   # every database the corpus holds
    python tools/sqlite_oracle.py --dir PATH        # a corpus elsewhere
    python tools/sqlite_oracle.py path/to/some.db   # one database, to stdout

Lines are tab-separated:

    db      encoding=UTF-8  page_size=4096  page_count=N  freelist_count=N
    table   NAME    without_rowid=0|1  rows=N  rootpage=N  virtual=0|1
    column  NAME    DECLARED_TYPE   PK_POSITION|-   notnull=0|1
    row     ROWID|- CELL    CELL ...
    index   NAME    table=T  entries=N  unique=0|1  origin=c|u|pk  partial=0|1
    entry   CELL ...       the row's key: its rowid, or its primary-key cells

A cell is `n` for NULL, `i` and the digits of an integer, `r` and the sixteen
hex digits of a real's IEEE 754 bits, `t` and the text with `\\`, tab, line
feed and carriage return escaped as `\\\\`, `\\t`, `\\n` and `\\r`, or `b`,
a blob's length, `:` and the hex of its CRC-32. Rows come in the order the
table's own b-tree holds them (rowid order, or primary-key order for a
WITHOUT ROWID table) and entries in the order the index's b-tree holds them.
"""

from __future__ import annotations

import argparse
import sqlite3
import struct
import sys
import zlib
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus files that are SQLite databases: (source, path within the source).
DATABASES = [
    ("file-type", "fixture/fixture.sqlite"),
    ("sqlite-demo01", "demo01.db"),
    ("sqlite-multilinetext", "multilinetext.db"),
    ("sqlite-ssb", "ssb-small.db"),
    ("sqlite-kjv-u8", "kjvbible-u8.db"),
    ("sqlite-kjv-u16be", "kjvbible-u16be.db"),
    ("sqlite-manyblobs", "manyblobs-512.db"),
    ("sqlite-wal-be", "bigendianwal.db"),
    ("sqlite-wal-le", "littleendianwal.db"),
    ("chinook", "Chinook_Sqlite.sqlite"),
]


def escaped(text: str) -> str:
    return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n").replace("\r", "\\r")


def cell(value: object) -> str:
    """One cell as the dump writes it."""
    if value is None:
        return "n"
    if isinstance(value, int):
        return f"i{value}"
    if isinstance(value, float):
        return "r" + struct.pack(">d", value).hex()
    if isinstance(value, str):
        return "t" + escaped(value)
    if isinstance(value, (bytes, memoryview)):
        data = bytes(value)
        return f"b{len(data)}:{zlib.crc32(data):08x}"
    raise SystemExit(f"a cell of type {type(value).__name__} has no dump form")


def quoted(name: str) -> str:
    return '"' + name.replace('"', '""') + '"'


def dump(path: Path) -> str:
    """The dump of the database at `path`."""
    # Immutable: no -wal and -shm files appear beside a database in WAL mode.
    con = sqlite3.connect(f"file:{path.as_posix()}?mode=ro&immutable=1", uri=True)
    con.text_factory = str
    out = []
    encoding = con.execute("pragma encoding").fetchone()[0]
    page_size = con.execute("pragma page_size").fetchone()[0]
    page_count = con.execute("pragma page_count").fetchone()[0]
    freelist = con.execute("pragma freelist_count").fetchone()[0]
    out.append(f"db\tencoding={encoding}\tpage_size={page_size}\tpage_count={page_count}\tfreelist_count={freelist}")
    schema = con.execute(
        "select name, rootpage, sql from sqlite_schema where type = 'table' order by rowid"
    ).fetchall()
    for name, rootpage, sql in schema:
        virtual = 1 if (sql or "").lstrip().upper().startswith("CREATE VIRTUAL") else 0
        without_rowid = 0
        for _schema, _table, _type, _ncol, wr, _strict in con.execute(f"pragma table_list({quoted(name)})"):
            without_rowid = int(wr)
        columns = con.execute(f"pragma table_xinfo({quoted(name)})").fetchall()
        rows = 0 if virtual else con.execute(f"select count(*) from {quoted(name)} not indexed").fetchone()[0]
        out.append(f"table\t{escaped(name)}\twithout_rowid={without_rowid}\trows={rows}\trootpage={rootpage}\tvirtual={virtual}")
        for cid, column, declared, notnull, _default, pk, hidden in columns:
            if hidden:
                continue
            out.append(f"column\t{escaped(column)}\t{escaped(declared or '')}\t{pk if pk else '-'}\tnotnull={notnull}")
        if virtual:
            continue
        if without_rowid:
            for record in con.execute(f"select * from {quoted(name)} not indexed"):
                out.append("row\t-\t" + "\t".join(cell(v) for v in record))
        else:
            for record in con.execute(f"select rowid, * from {quoted(name)} not indexed order by rowid"):
                out.append(f"row\t{record[0]}\t" + "\t".join(cell(v) for v in record[1:]))
        indexes = con.execute(f"pragma index_list({quoted(name)})").fetchall()
        for _seq, index, unique, origin, partial in indexes:
            # A WITHOUT ROWID table's primary key is the table's own b-tree,
            # which the engine lists as an index of origin pk; it has no
            # b-tree of its own.
            if without_rowid and origin == "pk":
                continue
            key_columns = [row for row in con.execute(f"pragma index_xinfo({quoted(index)})") if row[5] == 1]
            # A partial index is scanned only under its own WHERE clause.
            where = ""
            if partial:
                index_sql = con.execute("select sql from sqlite_schema where name = ?", (index,)).fetchone()[0]
                at = index_sql.upper().rfind(" WHERE ")
                if at < 0:
                    raise SystemExit(f"{index}: a partial index whose WHERE clause is not in its sql: {index_sql}")
                where = " where " + index_sql[at + len(" WHERE ") :]
            count = con.execute(f"select count(*) from {quoted(name)} indexed by {quoted(index)}{where}").fetchone()[0]
            out.append(f"index\t{escaped(index)}\ttable={escaped(name)}\tentries={count}\tunique={unique}\torigin={origin}\tpartial={partial}")
            for _seqno, cid, column, desc, coll, _key in key_columns:
                out.append(f"indexcolumn\t{escaped(column if column is not None else '')}\t{cid}\t{desc}\t{coll}")
            if without_rowid:
                pk_columns = [c for c in columns if c[5]]
                pk_columns.sort(key=lambda c: c[5])
                keys = ", ".join(quoted(c[1]) for c in pk_columns)
                query = f"select {keys} from {quoted(name)} indexed by {quoted(index)}{where}"
            else:
                query = f"select rowid from {quoted(name)} indexed by {quoted(index)}{where}"
            for record in con.execute(query):
                out.append("entry\t" + "\t".join(cell(v) for v in record))
    con.close()
    return "\n".join(out) + "\n"


def write_all(root: Path) -> int:
    """Writes the dump of every corpus database that is present; how many."""
    written = 0
    for source, path in DATABASES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
        file = source_dir(root, source) / path
        if not file.is_file():
            print(f"absent {file}; its oracle is not written", flush=True)
            continue
        target = root / "oracle" / source / (Path(path).name + ".dump")
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(dump(file), encoding="utf-8", newline="\n")
        print(f"oracle {target}", flush=True)
        written += 1
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what the SQLite engine reads from each corpus database.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("database", nargs="?", type=Path, help="one database, dumped to stdout")
    args = parser.parse_args(argv)
    if args.database is not None:
        sys.stdout.buffer.write(dump(args.database).encode("utf-8"))
        return 0
    write_all(args.dir)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
