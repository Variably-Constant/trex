"""Dump what the olefile library reads from a Compound File, for the cfb walk's tests.

For each Compound File the corpus holds, olefile (a reader of its own, with
no code in common with TREX) opens the file, lists every stream of every
storage and reads its bytes, and this tool writes them as one text file the
Rust tests compare TREX's own walk against, stream for stream and byte for
byte. The dump is written under target/corpus/oracle/<source>/, apart from
the source directories tools/corpus_manifest.py walks. olefile is installed
into the test venv: `pip install olefile==0.47`.

    python tools/cfb_oracle.py                    # every Compound File the corpus holds
    python tools/cfb_oracle.py --dir PATH         # a corpus elsewhere
    python tools/cfb_oracle.py path/to/some.doc   # one file, to stdout

Lines are tab-separated:

    file    version=V  sector_size=S  streams=N  storages=M  root_clsid=C
    stream  PATH  NAME  SIZE  HEX
    error   MESSAGE                      olefile refuses the file

PATH is the stream's storage path as TREX names a member, the parts joined
by `/`, each part its directory name with the control characters it opens
with dropped. NAME is the stream's own directory name, control characters
and all, with backslashes, tabs and line ends escaped. SIZE is the stream's
size in bytes and HEX the hex of its bytes. root_clsid is left out where the
root entry's class identifier is all zeros.
"""

from __future__ import annotations

import argparse
import sys
import unicodedata
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

MAGIC = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"

# The corpus sources whose Compound Files are dumped: a source and the glob
# of the files looked at; the ones that open with the signature are dumped.
CFB_SOURCES = [
    ("file-type", "fixture/*"),
    ("skeleton", "skeleton-container-suite-20170920/ole2/*"),
]


def escaped(text: str) -> str:
    return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n").replace("\r", "\\r")


def part(name: str) -> str:
    """The member path's part for a directory name: the control characters
    it opens with dropped; a name of nothing else kept whole."""
    bare = name.lstrip("".join(chr(c) for c in range(0x110000) if unicodedata.category(chr(c)) == "Cc"))
    return bare or name


def dump(path: Path) -> str:
    """The dump of the file at `path`."""
    import olefile

    try:
        ole = olefile.OleFileIO(path)
    except (OSError, ValueError, KeyError, IndexError) as refusal:
        return f"error\t{escaped(f'{type(refusal).__name__}: {refusal}')}\n"
    streams = ole.listdir(streams=True, storages=False)
    storages = ole.listdir(streams=False, storages=True)
    head = f"file\tversion={ole.dll_version}\tsector_size={ole.sector_size}\tstreams={len(streams)}\tstorages={len(storages)}"
    if ole.root.clsid:
        head += f"\troot_clsid={ole.root.clsid.lower()}"
    out = [head]
    for entry in streams:
        member = "/".join(part(name) for name in entry)
        try:
            data = ole.openstream(entry).read()
        except (OSError, ValueError, KeyError, IndexError) as refusal:
            out.append(f"error\t{escaped(f'{member}: {type(refusal).__name__}: {refusal}')}")
            continue
        out.append(f"stream\t{escaped(member)}\t{escaped(entry[-1])}\t{len(data)}\t{data.hex()}")
    ole.close()
    return "\n".join(out) + "\n"


def write_all(root: Path) -> int:
    """Writes the dump of every corpus Compound File that is present; how many."""
    written = 0
    for source, pattern in CFB_SOURCES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
        base = source_dir(root, source)
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        for file in sorted(base.glob(pattern)):
            if not file.is_file():
                continue
            with file.open("rb") as handle:
                if handle.read(8) != MAGIC:
                    continue
            target = root / "oracle" / source / (file.name + ".dump")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(file), encoding="utf-8", newline="\n")
            written += 1
        print(f"oracle {root / 'oracle' / source}: {written} dumps so far", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what olefile reads from each corpus Compound File.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("file", nargs="?", type=Path, help="one file, dumped to stdout")
    args = parser.parse_args(argv)
    if args.file is not None:
        sys.stdout.buffer.write(dump(args.file).encode("utf-8"))
        return 0
    write_all(args.dir)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
