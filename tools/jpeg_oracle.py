"""Dump what Pillow and imagecodecs read from a JPEG file, for the jpeg lens's tests.

For each JPEG the corpus holds, a decoder of its own with no code in common
with TREX decodes the image, and this tool writes its pixels as one text file
the Rust tests compare TREX's own decoding against, row for row. Pillow, with
libjpeg-turbo inside it, reads the eight-bit Huffman and arithmetic files;
imagecodecs reads the twelve-bit, lossless and JPEG-LS files Pillow does not
open, through libjpeg-turbo, a lossless JPEG decoder and CharLS. The dump is
written under target/corpus/oracle/<source>/, apart from the source
directories tools/corpus_manifest.py walks. Both are installed into the test
venv: `pip install pillow==12.1.1 imagecodecs==2026.10.10`.

The corpus has no progressive JPEG and no lossless JPEG of its own, so this
tool also writes a set of JPEGs with Pillow from the file-type fixture,
progressive and baseline, at each subsampling, gray, CMYK, with restart markers
and at sizes under one MCU, and copies out the lossless JPEG stream the Canon
raw fixture's sensor directory holds, under target/corpus/oracle/jpeg-written/,
and dumps those too.

    python tools/jpeg_oracle.py                    # every JPEG the corpus holds
    python tools/jpeg_oracle.py --dir PATH         # a corpus elsewhere
    python tools/jpeg_oracle.py path/to/some.jpg   # one file, to stdout

Lines are tab-separated:

    file    width=W  height=H  mode=M  depth=D  process=P  oracle=O
    row     HEX
    error   MESSAGE                     the oracle refuses the file

MODE is L for one channel, LA for two, RGB for three and CMYK for four, each
pixel its colors as TREX gives them: YCbCr converted to RGB and YCCK to CMYK
as libjpeg does, CMYK inverted as Pillow does, a lossless or JPEG-LS image's
components as stored, after the HP color transformation a JPEG-LS file names.
DEPTH is the frame's sample precision. ROW is the hex of one row:
eight-bit samples as they are; wider samples scaled to sixteen bits over the
full range and written big-endian, as TREX writes them. PROCESS names the
frame type, and ORACLE the library that read the file.
"""

from __future__ import annotations

import argparse
import io
import struct
import sys
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose JPEG files are dumped: a source and the glob of
# its files; the ones that open with the start of image marker are dumped.
JPEG_SOURCES = [
    ("file-type", "fixture/*"),
    ("small", "*.jpg"),
    ("libjpeg-turbo", "testimages/*.jpg"),
]

PROCESSES = {
    0xC0: "baseline", 0xC1: "extended", 0xC2: "progressive", 0xC3: "lossless",
    0xC5: "differential_sequential", 0xC6: "differential_progressive", 0xC7: "differential_lossless",
    0xC9: "arithmetic", 0xCA: "arithmetic_progressive", 0xCB: "arithmetic_lossless",
    0xCD: "differential_arithmetic_sequential", 0xCE: "differential_arithmetic_progressive", 0xCF: "differential_arithmetic_lossless",
    0xF7: "jpeg_ls",
}

# The JPEGs written with Pillow from the fixture: a name, the mode to convert
# the picture to, a crop to a small size or None, and the save keywords.
WRITTEN = [
    ("progressive-420", "RGB", None, {"progressive": True, "subsampling": "4:2:0", "quality": 85}),
    ("progressive-444", "RGB", None, {"progressive": True, "subsampling": "4:4:4", "quality": 90}),
    ("progressive-422-restart", "RGB", None, {"progressive": True, "subsampling": "4:2:2", "quality": 80, "restart_marker_rows": 1}),
    ("baseline-422-optimized", "RGB", None, {"subsampling": "4:2:2", "quality": 75, "optimize": True}),
    ("baseline-444-restart", "RGB", None, {"subsampling": "4:4:4", "quality": 95, "restart_marker_blocks": 4}),
    ("gray", "L", None, {"quality": 85}),
    ("gray-progressive", "L", None, {"progressive": True, "quality": 85}),
    ("cmyk", "CMYK", None, {"quality": 85}),
    ("cmyk-progressive", "CMYK", None, {"progressive": True, "quality": 85}),
    ("odd-420", "RGB", (0, 0, 17, 13), {"subsampling": "4:2:0", "quality": 90}),
    ("odd-420-progressive", "RGB", (0, 0, 17, 13), {"progressive": True, "subsampling": "4:2:0", "quality": 90}),
    ("tiny3-420", "RGB", (0, 0, 3, 3), {"subsampling": "4:2:0", "quality": 90}),
    ("tiny4-420", "RGB", (0, 0, 4, 4), {"subsampling": "4:2:0", "quality": 90}),
    ("tiny5-420", "RGB", (0, 0, 5, 5), {"subsampling": "4:2:0", "quality": 90}),
    ("tiny5-422", "RGB", (0, 0, 5, 2), {"subsampling": "4:2:2", "quality": 90}),
]


def escaped(text: str) -> str:
    return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n").replace("\r", "\\r")


def frame(data: bytes) -> tuple[int, int, int] | None:
    """The frame marker, the sample precision and the JPEG-LS MAXVAL where an
    LSE segment gives one, else 0; None where no frame header is found."""
    at = 2
    marker = None
    precision = 0
    maxval = 0
    while at + 4 <= len(data) and data[at] == 0xFF:
        kind = data[at + 1]
        if kind == 0xD8 or 0xD0 <= kind <= 0xD7 or kind == 0x01:
            at += 2
            continue
        length = (data[at + 2] << 8) | data[at + 3]
        if kind in PROCESSES:
            marker = kind
            precision = data[at + 4]
        elif kind == 0xF8 and data[at + 4] == 1:
            maxval = (data[at + 5] << 8) | data[at + 6]
        elif kind == 0xDA:
            break
        at += 2 + length
    if marker is None:
        return None
    return marker, precision, maxval


def scaled_rows(array, depth: int, maxval: int) -> tuple[bytes, int]:
    """The rows of `array` as TREX writes them: eight-bit samples as they
    are, wider ones scaled to sixteen bits big-endian over the full range;
    and the bytes a row takes."""
    import numpy as np

    top = maxval if maxval else (1 << depth) - 1
    height = array.shape[0]
    if top <= 255:
        if top != 255:
            array = ((array.astype(np.uint32) * 255 + top // 2) // top).astype(np.uint8)
        out = array.astype(np.uint8).tobytes()
    else:
        wide = (array.astype(np.uint64) * 65535 + top // 2) // top
        out = wide.astype(">u2").tobytes()
    return out, len(out) // height


def dump(path: Path) -> str:
    """The dump of the file at `path`."""
    from PIL import Image, UnidentifiedImageError

    data = path.read_bytes()
    found = frame(data)
    if found is None:
        return "error\tno frame header\n"
    marker, depth, maxval = found
    process = PROCESSES[marker]
    try:
        if marker in (0xC0, 0xC1, 0xC2, 0xC9, 0xCA) and depth == 8:
            image = Image.open(io.BytesIO(data))
            image.load()
            if image.mode not in ("L", "RGB", "CMYK"):
                return f"error\ta Pillow mode of {image.mode}\n"
            width, height = image.size
            rows, stride, mode, oracle = image.tobytes(), len(image.tobytes()) // height, image.mode, "pillow"
        else:
            import imagecodecs

            if marker == 0xF7:
                array = imagecodecs.jpegls_decode(data)
            elif marker in (0xC3, 0xCB):
                array = imagecodecs.ljpeg_decode(data)
            else:
                array = imagecodecs.jpeg8_decode(data)
            height, width = array.shape[0], array.shape[1]
            channels = array.shape[2] if array.ndim == 3 else 1
            mode = {1: "L", 2: "LA", 3: "RGB", 4: "CMYK"}.get(channels)
            if mode is None:
                return f"error\t{channels} channels\n"
            rows, stride = scaled_rows(array, depth, maxval if marker == 0xF7 else 0)
            oracle = "imagecodecs"
    except (OSError, ValueError, SyntaxError, struct.error, RuntimeError, UnidentifiedImageError, Image.DecompressionBombError) as refusal:
        return f"error\t{escaped(f'{type(refusal).__name__}: {refusal}')}\n"
    out = [f"file\twidth={width}\theight={height}\tmode={mode}\tdepth={depth}\tprocess={process}\toracle={oracle}"]
    for y in range(height):
        out.append(f"row\t{rows[y * stride : (y + 1) * stride].hex()}")
    return "\n".join(out) + "\n"


def raw_strip(cr2: bytes, directory: int) -> bytes | None:
    """The bytes of the first strip of image file directory `directory` of
    the TIFF `cr2`, a Canon raw file whose fourth directory holds the
    sensor data as one lossless JPEG stream; None where it has none."""
    order = "<" if cr2[:2] == b"II" else ">"
    at = struct.unpack(order + "I", cr2[4:8])[0]
    for _ in range(directory):
        count = struct.unpack(order + "H", cr2[at : at + 2])[0]
        at = struct.unpack(order + "I", cr2[at + 2 + 12 * count : at + 6 + 12 * count])[0]
        if at == 0:
            return None
    count = struct.unpack(order + "H", cr2[at : at + 2])[0]
    tags = {}
    for i in range(count):
        tag, kind, n, raw = struct.unpack(order + "HHI4s", cr2[at + 2 + 12 * i : at + 14 + 12 * i])
        if n == 1 and kind in (3, 4):
            tags[tag] = struct.unpack(order + ("H2x" if kind == 3 else "I"), raw)[0]
    if 273 not in tags or 279 not in tags:
        return None
    return cr2[tags[273] : tags[273] + tags[279]]


def write_variants(root: Path) -> Path:
    """Writes the JPEGs Pillow makes from the fixture, and the lossless JPEG
    stream the Canon raw fixture's sensor directory holds, under
    target/corpus/oracle/jpeg-written; that directory."""
    from PIL import Image

    fixtures = source_dir(root, "file-type") / "fixture"
    target = root / "oracle" / "jpeg-written"
    target.mkdir(parents=True, exist_ok=True)
    picture = Image.open(fixtures / "fixture.jpg")
    picture.load()
    for name, mode, box, keywords in WRITTEN:
        image = picture.convert(mode)
        if box is not None:
            image = image.crop(box)
        image.save(target / f"{name}.jpg", "JPEG", **keywords)
    cr2 = fixtures / "fixture.cr2"
    if cr2.is_file():
        strip = raw_strip(cr2.read_bytes(), 3)
        if strip is not None and strip[:2] == b"\xff\xd8":
            (target / "cr2-raw-lossless.jpg").write_bytes(strip)
    return target


def write_all(root: Path) -> int:
    """Writes the dump of every corpus JPEG that is present and of every JPEG
    written from the fixture; how many."""
    written = 0
    sources = [(source, source_dir(root, source), pattern) for source, pattern in JPEG_SOURCES]
    for source, _pattern in JPEG_SOURCES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
    if (source_dir(root, "file-type") / "fixture" / "fixture.jpg").is_file():
        sources.append(("jpeg-written", write_variants(root), "*.jpg"))
    for source, base, pattern in sources:
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        for file in sorted(base.glob(pattern)):
            if not file.is_file():
                continue
            with file.open("rb") as handle:
                if handle.read(3) != b"\xff\xd8\xff":
                    continue
            target = root / "oracle" / source / (file.name + ".dump")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(file), encoding="utf-8", newline="\n")
            written += 1
        print(f"oracle {root / 'oracle' / source}: {written} dumps so far", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what Pillow and imagecodecs read from each corpus JPEG.")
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
