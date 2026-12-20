"""Dump what the Pillow library reads from a GIF file, for the gif lens's tests.

For each GIF the corpus holds, Pillow (an image library of its own, with no
code in common with TREX) decodes every frame, and this tool writes the
frames' pixels as one text file the Rust tests compare TREX's own decoding
against, row for row. The dump is written under target/corpus/oracle/<source>/,
apart from the source directories tools/corpus_manifest.py walks. Pillow is
installed into the test venv: `pip install pillow==12.1.1`.

    python tools/gif_oracle.py                    # every GIF the corpus holds
    python tools/gif_oracle.py --dir PATH         # a corpus elsewhere
    python tools/gif_oracle.py path/to/some.gif   # one file, to stdout

Lines are tab-separated:

    file    screen=WxH  frames=N  version=89a
    frame   K  x=X  y=Y  width=W  height=H  mode=M  duration=D  transparency=T  disposal=P
    row     HEX
    frame   K  x=X  y=Y  width=W  height=H  error=MESSAGE
    error   MESSAGE                     Pillow refuses the file

Each frame is the image as the file stores it, not drawn over the frames
before it. Pillow draws every frame after the first over the earlier ones, so
this tool cuts each frame out of a GIF it writes holding that frame alone:
the file's logical screen, the color table the frame uses as the global
table, the frame's graphic control extension, its image descriptor and its
image data copied byte for byte. Pillow places the frame on the screen and
the frame's own rectangle is cut out. The first frame is also read from the
file itself, and the dump says so where the two readings differ. MODE is
RGB, or RGBA where the frame has a transparent color index, each pixel its
color from the table. DURATION is the frame's delay in milliseconds as
Pillow gives it, - where the frame has no graphic control extension;
TRANSPARENCY the transparent index, or - where there is none; DISPOSAL the
disposal method, 0 where the extension leaves it unspecified. ROW is the hex
of one row of the frame's converted bytes.
"""

from __future__ import annotations

import argparse
import io
import struct
import sys
from dataclasses import dataclass
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose GIF files are dumped: a source and the glob of
# its files; the ones that open with the signature are dumped.
GIF_SOURCES = [
    ("file-type", "fixture/*"),
    ("small", "*.gif"),
    ("giflib", "pic/*.gif"),
]


class Refusal(Exception):
    """Why the file is not read as a GIF."""


@dataclass
class Screen:
    version: bytes
    width: int
    height: int
    packed: int
    background: int
    aspect: int
    table: bytes | None


@dataclass
class Frame:
    left: int
    top: int
    width: int
    height: int
    flags: int
    table: bytes | None
    control: bytes | None
    min_code_size: int
    data: bytes


def escaped(text: str) -> str:
    return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n").replace("\r", "\\r")


def table_at(data: bytes, at: int, packed: int, what: str) -> tuple[bytes, int]:
    size = 3 << ((packed & 7) + 1)
    if at + size > len(data):
        raise Refusal(f"the file ends at byte {len(data)} inside {what} of {size} bytes at byte {at}")
    return data[at : at + size], at + size


def sub_blocks(data: bytes, at: int, what: str) -> tuple[list[bytes], int]:
    """The data sub-blocks from `at` and the byte after their terminator; a
    file that ends where the terminator would be has its blocks whole."""
    blocks = []
    while True:
        if at >= len(data):
            return blocks, at
        size = data[at]
        if size == 0:
            return blocks, at + 1
        if at + 1 + size > len(data):
            raise Refusal(f"the file ends at byte {len(data)} inside a {size}-byte sub-block of {what} at byte {at}")
        blocks.append(data[at + 1 : at + 1 + size])
        at += 1 + size


def parse(data: bytes) -> tuple[Screen, list[Frame]]:
    """The screen and the frames of `data`, as its blocks hold them."""
    if data[:6] not in (b"GIF87a", b"GIF89a"):
        raise Refusal("no GIF signature")
    if len(data) < 13:
        raise Refusal(f"the file ends at byte {len(data)} inside the logical screen descriptor")
    width, height, packed, background, aspect = struct.unpack("<HHBBB", data[6:13])
    at = 13
    table = None
    if packed & 0x80:
        table, at = table_at(data, at, packed, "the global color table")
    screen = Screen(data[3:6], width, height, packed, background, aspect, table)
    frames: list[Frame] = []
    control = None
    while at < len(data):
        introducer = data[at]
        if introducer == 0x3B:
            break
        if introducer == 0x21:
            if at + 1 >= len(data):
                raise Refusal(f"the file ends at byte {len(data)} inside an extension's label")
            label = data[at + 1]
            blocks, at = sub_blocks(data, at + 2, "an extension")
            if label == 0xF9:
                control = b"".join(blocks)
            continue
        if introducer == 0x2C:
            if at + 10 > len(data):
                raise Refusal(f"the file ends at byte {len(data)} inside the image descriptor at byte {at}")
            left, top, fwidth, fheight, flags = struct.unpack("<HHHHB", data[at + 1 : at + 10])
            at += 10
            local = None
            if flags & 0x80:
                local, at = table_at(data, at, flags, "a local color table")
            if at >= len(data):
                raise Refusal(f"the file ends at byte {len(data)} before the image data")
            min_code_size = data[at]
            start = at + 1
            blocks, at = sub_blocks(data, start, "the image data")
            data_bytes = b"".join(bytes([len(block)]) + block for block in blocks) + b"\x00"
            frames.append(Frame(left, top, fwidth, fheight, flags, local, control, min_code_size, data_bytes))
            control = None
            continue
        raise Refusal(f"a block introducer of {introducer:#04x} at byte {at}")
    return screen, frames


def alone(screen: Screen, frame: Frame) -> bytes:
    """A GIF holding `frame` alone on the file's screen, with the color table
    the frame uses as the global table."""
    table = frame.table if frame.table is not None else screen.table
    out = bytearray(b"GIF" + screen.version)
    packed = screen.packed & 0x70
    background = 0
    if table is not None:
        packed |= 0x80 | ((len(table) // 3).bit_length() - 2)
        if 3 * screen.background + 3 <= len(table):
            background = screen.background
    out += struct.pack("<HHBBB", screen.width, screen.height, packed, background, screen.aspect)
    if table is not None:
        out += table
    if frame.control is not None:
        out += b"\x21\xf9" + bytes([len(frame.control)]) + frame.control + b"\x00"
    out += b"\x2c" + struct.pack("<HHHHB", frame.left, frame.top, frame.width, frame.height, frame.flags & 0x40)
    out += bytes([frame.min_code_size]) + frame.data + b"\x3b"
    return bytes(out)


def read_frame(gif: bytes) -> tuple[str, bytes, tuple[int, int, int, int], int | None, int | None, int]:
    """What Pillow reads from the first frame of `gif`: the converted mode,
    the bytes of the frame's own rectangle, that rectangle, the duration,
    the transparent index and the disposal method."""
    from PIL import Image

    image = Image.open(io.BytesIO(gif))
    box = image.tile[0][1]
    image.load()
    region = image.crop(box)
    transparency = image.info.get("transparency")
    region = region.convert("RGBA" if transparency is not None else "RGB")
    return region.mode, region.tobytes(), box, image.info.get("duration"), transparency, image.disposal_method


def dump(path: Path) -> str:
    """The dump of the file at `path`."""
    from PIL import Image, UnidentifiedImageError

    data = path.read_bytes()
    refusals = (OSError, ValueError, SyntaxError, EOFError, struct.error, IndexError, UnidentifiedImageError, Image.DecompressionBombError)
    try:
        screen, frames = parse(data)
        image = Image.open(io.BytesIO(data))
        count = getattr(image, "n_frames", 1)
        first = read_frame(data)
    except Refusal as refusal:
        return f"error\t{escaped(str(refusal))}\n"
    except refusals as refusal:
        return f"error\t{escaped(f'{type(refusal).__name__}: {refusal}')}\n"
    out = [f"file\tscreen={screen.width}x{screen.height}\tframes={count}\tversion={screen.version.decode('latin1')}"]
    for number, frame in enumerate(frames, 1):
        head = f"frame\t{number}\tx={frame.left}\ty={frame.top}\twidth={frame.width}\theight={frame.height}"
        try:
            mode, rows, box, duration, transparency, disposal = read_frame(alone(screen, frame))
        except refusals as refusal:
            out.append(f"{head}\terror={escaped(f'{type(refusal).__name__}: {refusal}')}")
            continue
        if box != (frame.left, frame.top, frame.left + frame.width, frame.top + frame.height):
            out.append(f"{head}\terror=Pillow places the frame at {box}")
            continue
        if number == 1 and (mode, rows) != first[:2]:
            out.append(f"{head}\terror=the first frame read from the file differs from the frame read alone")
            continue
        shown_duration = "-" if duration is None else str(duration)
        shown_transparency = "-" if transparency is None else str(transparency)
        out.append(f"{head}\tmode={mode}\tduration={shown_duration}\ttransparency={shown_transparency}\tdisposal={disposal}")
        stride = len(rows) // frame.height if frame.height else 0
        for y in range(frame.height):
            out.append(f"row\t{rows[y * stride : (y + 1) * stride].hex()}")
    return "\n".join(out) + "\n"


def write_all(root: Path) -> int:
    """Writes the dump of every corpus GIF that is present; how many."""
    written = 0
    for source, pattern in GIF_SOURCES:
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
                if handle.read(6) not in (b"GIF87a", b"GIF89a"):
                    continue
            target = root / "oracle" / source / (file.name + ".dump")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(file), encoding="utf-8", newline="\n")
            written += 1
        print(f"oracle {root / 'oracle' / source}: {written} dumps so far", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what Pillow reads from each corpus GIF.")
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
