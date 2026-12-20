"""Dump what the Pillow library reads from a PNG file, for the png lens's tests.

For each PNG the corpus holds, Pillow (an image library of its own, with no
code in common with TREX) decodes the image, and this tool writes its pixels
as one text file the Rust tests compare TREX's own decoding against, row for
row. Before Pillow sees a file, every chunk's CRC is checked with zlib.crc32,
since Pillow reads on past a wrong IDAT checksum and TREX refuses the file.
The dump is written under target/corpus/oracle/<source>/, apart from the
source directories tools/corpus_manifest.py walks. Pillow is installed into
the test venv: `pip install pillow==12.1.1`.

    python tools/png_oracle.py                    # every PNG the corpus holds
    python tools/png_oracle.py --dir PATH         # a corpus elsewhere
    python tools/png_oracle.py path/to/some.png   # one file, to stdout

Lines are tab-separated:

    file    width=W  height=H  mode=M  depth=D  frames=N
    row     HEX
    error   MESSAGE                     Pillow or the CRC check refuses the file

MODE is Pillow's mode after the conversion that gives each pixel its colors,
as TREX gives them: a palette image becomes RGB, or RGBA where a tRNS chunk
makes entries transparent; a gray or color image with a transparent color
gains an alpha channel; a one-bit image is gray. DEPTH is the file's bits a
sample. A sixteen-bit gray image stays sixteen bits, written big-endian in
mode I;16; Pillow keeps only the high byte of every other sixteen-bit image,
so for those the rows hold eight-bit samples and the depth says 16, and a
sixteen-bit color image with a transparent color stays RGB, its alpha left
to TREX alone. ROW is the hex of one row of the converted image's bytes.
FRAMES is how many frames an animated file holds, 1 for a still image.
"""

from __future__ import annotations

import argparse
import struct
import sys
import zlib
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

MAGIC = b"\x89PNG\r\n\x1a\n"

# The corpus sources whose PNG files are dumped: a source and the glob of
# its files; the ones that open with the signature are dumped.
PNG_SOURCES = [
    ("file-type", "fixture/*"),
    ("small", "*.png"),
    ("pngsuite", "*.png"),
]


def escaped(text: str) -> str:
    return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n").replace("\r", "\\r")


def crc_fault(data: bytes) -> str | None:
    """Why the chunks' CRCs refuse the file, or None where every one checks."""
    at = 8
    while at + 8 <= len(data):
        (length,) = struct.unpack(">I", data[at : at + 4])
        kind = data[at + 4 : at + 8]
        body = data[at + 4 : at + 8 + length]
        stated = data[at + 8 + length : at + 12 + length]
        if len(stated) < 4:
            return f"the file ends at byte {len(data)} inside the {kind.decode('latin1')} chunk"
        if zlib.crc32(body) != struct.unpack(">I", stated)[0]:
            return f"the {kind.decode('latin1')} chunk at byte {at} has a CRC its bytes do not give"
        at += 12 + length
        if kind == b"IEND":
            return None
    return f"the file ends at byte {len(data)} with no IEND chunk"


def scaled(value: int, depth: int) -> int:
    """A sample of `depth` bits under eight, scaled to eight as TREX scales it."""
    top = (1 << depth) - 1
    return (value * 255 + top // 2) // top


def converted(image, depth: int):
    """The image with each pixel given its colors, as TREX gives them. Pillow
    keeps a transparent gray or color as the file's sample value while it
    scales the pixels, so the key is scaled with them before the alpha is
    made; a sixteen-bit color image with a transparent color stays without
    alpha, since Pillow holds only the high bytes to compare the key with,
    and the test compares its colors alone."""
    transparent = "transparency" in image.info
    if image.mode == "P":
        return image.convert("RGBA" if transparent else "RGB")
    if image.mode == "1":
        key = image.info.get("transparency")
        image = image.convert("L")
        if key is not None:
            image.info["transparency"] = scaled(key, 1)
    if image.mode == "L" and "transparency" in image.info:
        if depth < 8:
            image.info["transparency"] = scaled(image.info["transparency"], depth)
        return image.convert("LA")
    if image.mode == "RGB" and transparent and depth < 16:
        return image.convert("RGBA")
    return image


def dump(path: Path) -> str:
    """The dump of the file at `path`."""
    from PIL import Image

    data = path.read_bytes()
    fault = crc_fault(data)
    if fault is not None:
        return f"error\t{escaped(fault)}\n"
    depth = data[24] if len(data) > 24 else 0
    try:
        image = Image.open(path)
        frames = getattr(image, "n_frames", 1)
        image.load()
        image = converted(image, depth)
        if image.mode == "I;16":
            rows = image.tobytes("raw", "I;16B")
        else:
            rows = image.tobytes()
    except (OSError, ValueError, SyntaxError, struct.error, Image.DecompressionBombError) as refusal:
        return f"error\t{escaped(f'{type(refusal).__name__}: {refusal}')}\n"
    width, height = image.size
    stride = len(rows) // height if height else 0
    out = [f"file\twidth={width}\theight={height}\tmode={image.mode}\tdepth={depth}\tframes={frames}"]
    for y in range(height):
        out.append(f"row\t{rows[y * stride : (y + 1) * stride].hex()}")
    return "\n".join(out) + "\n"


def write_all(root: Path) -> int:
    """Writes the dump of every corpus PNG that is present; how many."""
    written = 0
    for source, pattern in PNG_SOURCES:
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
    parser = argparse.ArgumentParser(description="Dump what Pillow reads from each corpus PNG.")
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
