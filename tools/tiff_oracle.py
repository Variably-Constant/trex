"""Dump what Pillow, tifffile and the file's own strips give for a TIFF, for the tiff lens's tests.

For each TIFF the corpus holds, and for each image file directory in it, a
reader with no code in common with TREX gives the directory's pixels, and
this tool writes them as one text file the Rust tests compare TREX's own
decoding against, row for row. Three readers take turns, each where it is
exact: tifffile for samples of other than one or eight bits, for extra
samples and for planar layouts, giving the samples as stored; Pillow reading
through libtiff for the rest, which decodes CCITT, JPEG and old-style JPEG
strips, converts YCbCr with libtiff's tables, undoes WhiteIsZero and expands
a palette to the high bytes of its colormap; and, for the directories
neither opens, the directory's own strips read here: uncompressed samples as
they are, and JPEG strips through imagecodecs. The dump is written under
target/corpus/oracle/<source>/, apart from the source directories
tools/corpus_manifest.py walks. The packages are installed into the test
venv: `pip install pillow==12.1.1 tifffile==2026.9.20 imagecodecs==2026.10.10`.

    python tools/tiff_oracle.py                    # every TIFF the corpus holds
    python tools/tiff_oracle.py --dir PATH         # a corpus elsewhere
    python tools/tiff_oracle.py path/to/some.tif   # one file, to stdout

Lines are tab-separated:

    file    directories=N
    page    K  width=W  height=H  channels=C  bits=B  oracle=O
    row     HEX
    page    K  error=MESSAGE               no reader gives the directory
    error   MESSAGE                        the file's directories cannot be walked

K numbers the directories of the main chain from 1, and K/M the M-th
directory a SubIFDs tag of directory K names. CHANNELS counts the samples a
pixel is given, BITS is 8 or 16, the depth TREX writes: samples of up to eight
bits scaled to eight, wider ones scaled to sixteen bits big-endian over the
full range, a palette's colors from the colormap's high bytes for indexes of
up to eight bits and from its whole entries for wider ones, WhiteIsZero
inverted, YCbCr converted to RGB, CMYK and extra samples as stored. ROW is the
hex of one row.
"""

from __future__ import annotations

import argparse
import io
import struct
import sys
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose TIFF files are dumped: a source and the glob of
# its files; the ones that open with a TIFF header are dumped.
TIFF_SOURCES = [
    ("file-type", "fixture/*"),
    ("small", "*.tif"),
    ("libtiff", "**/*.tif"),
]

SIZES = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 6: 1, 7: 1, 8: 2, 9: 4, 10: 8, 11: 4, 12: 8, 13: 4, 16: 8, 17: 8, 18: 8}
FORMATS = {1: "B", 3: "H", 4: "I", 6: "b", 8: "h", 9: "i", 11: "f", 12: "d", 13: "I", 16: "Q", 17: "q", 18: "Q"}


class Directory:
    """One image file directory: its tags as lists of values, and where it is."""

    def __init__(self, data: bytes, order: str, at: int):
        self.at = at
        self.tags: dict[int, list] = {}
        count = struct.unpack(order + "H", data[at : at + 2])[0]
        for i in range(count):
            entry = at + 2 + 12 * i
            tag, kind, n = struct.unpack(order + "HHI", data[entry : entry + 8])
            size = SIZES.get(kind)
            if size is None:
                continue
            total = size * n
            start = entry + 8 if total <= 4 else struct.unpack(order + "I", data[entry + 8 : entry + 12])[0]
            raw = data[start : start + total]
            if len(raw) < total:
                continue
            if kind in (5, 10):
                values = [struct.unpack(order + ("ii" if kind == 10 else "II"), raw[8 * k : 8 * k + 8]) for k in range(n)]
                self.tags[tag] = [a / b if b else 0.0 for a, b in values]
            elif kind in FORMATS:
                self.tags[tag] = list(struct.unpack(order + FORMATS[kind] * n, raw))
            else:
                self.tags[tag] = [raw]
        self.next = struct.unpack(order + "I", data[at + 2 + 12 * count : at + 6 + 12 * count])[0]

    def one(self, tag: int, default=None):
        values = self.tags.get(tag)
        return values[0] if values else default


def walk(data: bytes) -> tuple[str, list[tuple[str, Directory]]]:
    """The byte order and the directories of `data`, the main chain numbered
    from 1 and each SubIFD as K/M."""
    if data[:2] not in (b"II", b"MM"):
        raise ValueError("no TIFF byte order")
    order = "<" if data[:2] == b"II" else ">"
    if struct.unpack(order + "H", data[2:4])[0] != 42:
        raise ValueError("not a classic TIFF")
    at = struct.unpack(order + "I", data[4:8])[0]
    found = []
    seen = set()
    number = 1
    while at and at not in seen and at + 2 <= len(data):
        seen.add(at)
        directory = Directory(data, order, at)
        found.append((str(number), directory))
        for m, sub in enumerate(directory.tags.get(330, []), 1):
            if sub and sub not in seen and sub + 2 <= len(data):
                seen.add(sub)
                found.append((f"{number}/{m}", Directory(data, order, sub)))
        at = directory.next
        number += 1
    return order, found


def escaped(text: str) -> str:
    return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n").replace("\r", "\\r")


def scaled(array, depth: int, wide: bool):
    """`array` of samples of `depth` bits as TREX writes them: a uint8 array
    for eight-bit output, else a big-endian uint16 array."""
    import numpy as np

    top = (1 << depth) - 1
    values = array.astype(np.uint64)
    if wide:
        return ((values * 65535 + top // 2) // top).astype(">u2")
    if top == 255:
        return array.astype(np.uint8)
    return ((values * 255 + top // 2) // top).astype(np.uint8)


def jpeg_depth(stream: bytes) -> int:
    """The sample precision a JPEG stream's frame header gives; 8 where the
    stream has none."""
    at = 2
    while at + 4 <= len(stream) and stream[at] == 0xFF:
        kind = stream[at + 1]
        length = (stream[at + 2] << 8) | stream[at + 3]
        if kind in (0xC0, 0xC1, 0xC2, 0xC3, 0xC9, 0xCA, 0xCB):
            return stream[at + 4]
        at += 2 + length
    return 8


def by_tifffile(path: Path, number: str) -> tuple[int, int, int, int, bytes]:
    """Directory `number` through tifffile: width, height, channels, bits and
    the rows; the samples scaled, inverted and expanded as TREX gives them."""
    import numpy as np
    import tifffile

    with tifffile.TiffFile(path) as tif:
        main, _, sub = number.partition("/")
        page = tif.pages[int(main) - 1]
        if sub:
            page = page.pages[int(sub) - 1]
        array = page.asarray()
        # A directory without the tag is taken as black is zero, as libtiff
        # takes it; tifffile's own default would invert it.
        photometric = int(page.photometric) if 262 in page.tags else 1
        depth = page.bitspersample if isinstance(page.bitspersample, int) else page.bitspersample[0]
        if 258 not in page.tags and int(page.compression) in (6, 7):
            # A JPEG directory without the tag has the depth its stream says.
            offsets = page.dataoffsets or ((page.tags[513].value,) if 513 in page.tags else ())
            if offsets:
                with path.open("rb") as handle:
                    handle.seek(offsets[0])
                    depth = jpeg_depth(handle.read(4096))
        if page.sampleformat not in (1, 4) and int(page.sampleformat) != 1:
            raise ValueError(f"sample format {int(page.sampleformat)} is not unsigned integers")
        if array.dtype.kind == "f":
            raise ValueError("floating point samples")
        if array.ndim == 2:
            array = array[:, :, None]
        elif page.planarconfig == 2 or (array.ndim == 3 and array.shape[0] == page.samplesperpixel and array.shape[2] != page.samplesperpixel):
            array = np.transpose(array, (1, 2, 0))
        height, width, channels = array.shape
        wide = depth > 8
        if photometric == 3:
            colormap = np.asarray(page.colormap)
            entries = colormap.shape[-1]
            indexes = array[:, :, 0].astype(np.int64)
            if indexes.max() >= entries:
                raise ValueError("a palette index past the colormap")
            colors = np.stack([colormap[c][indexes] for c in range(3)], axis=2)
            out = colors.astype(">u2") if wide else (colors >> 8).astype(np.uint8)
            return width, height, 3, 16 if wide else 8, out.tobytes()
        out = scaled(array, depth, wide)
        if photometric == 0:
            out = (65535 - out.astype(np.uint16)).astype(">u2") if wide else (255 - out).astype(np.uint8)
        return width, height, channels, 16 if wide else 8, out.tobytes()


def by_pillow(path: Path, number: str) -> tuple[int, int, int, int, bytes]:
    """Directory `number` of the main chain through Pillow and libtiff."""
    from PIL import Image, TiffImagePlugin

    if "/" in number:
        raise ValueError("Pillow reads the main chain alone")
    TiffImagePlugin.READ_LIBTIFF = True
    image = Image.open(path)
    image.seek(int(number) - 1)
    image.load()
    if image.mode == "1":
        image = image.convert("L")
    elif image.mode == "P":
        image = image.convert("RGB")
    if image.mode in ("I;16", "I;16B", "I;16L", "I;16N"):
        return image.width, image.height, 1, 16, image.tobytes("raw", "I;16B")
    channels = {"L": 1, "LA": 2, "RGB": 3, "RGBA": 4, "CMYK": 4}.get(image.mode)
    if channels is None:
        raise ValueError(f"a Pillow mode of {image.mode}")
    return image.width, image.height, channels, 8, image.tobytes()


def by_strips(data: bytes, order: str, directory: Directory) -> tuple[int, int, int, int, bytes]:
    """A directory read from its own strips: uncompressed samples of eight or
    sixteen bits, or one JPEG stream, through imagecodecs."""
    import numpy as np

    width, height = directory.one(256), directory.one(257)
    if width is None or height is None:
        raise ValueError("no image size")
    compression = directory.one(259, 1)
    offsets = directory.tags.get(273) or directory.tags.get(324)
    counts = directory.tags.get(279) or directory.tags.get(325)
    if not offsets or not counts:
        raise ValueError("no image data")
    if compression in (6, 7) and len(offsets) == 1 and data[offsets[0] : offsets[0] + 2] == b"\xff\xd8":
        import imagecodecs

        stream = data[offsets[0] : offsets[0] + counts[0]]
        marker = stream[3]
        array = imagecodecs.ljpeg_decode(stream) if marker == 0xC3 else imagecodecs.jpeg8_decode(stream)
        if array.ndim == 2:
            array = array[:, :, None]
        depth = stream[4 + 4] if marker != 0xC3 else stream[8]
        at = 2
        depth = 8
        while at + 4 <= len(stream) and stream[at] == 0xFF:
            kind = stream[at + 1]
            length = (stream[at + 2] << 8) | stream[at + 3]
            if kind in (0xC0, 0xC1, 0xC2, 0xC3, 0xC9, 0xCA, 0xCB):
                depth = stream[at + 4]
                break
            at += 2 + length
        wide = depth > 8
        out = scaled(array, depth, wide)
        return array.shape[1], array.shape[0], array.shape[2], 16 if wide else 8, out.tobytes()
    if compression != 1:
        raise ValueError(f"compression {compression} is not read here")
    samples = directory.one(277, 1)
    depth = directory.one(258, 8)
    if depth not in (8, 16) or directory.one(284, 1) != 1:
        raise ValueError(f"{depth}-bit samples in planar configuration {directory.one(284, 1)} are not read here")
    raw = b"".join(data[o : o + c] for o, c in zip(offsets, counts))
    dtype = np.uint8 if depth == 8 else np.dtype(order + "u2")
    array = np.frombuffer(raw[: width * height * samples * (depth // 8)], dtype=dtype).reshape(height, width, samples)
    wide = depth > 8
    out = scaled(array, depth, wide)
    if directory.one(262, 1) == 0:
        out = (65535 - out.astype(np.uint16)).astype(">u2") if wide else (255 - out).astype(np.uint8)
    return width, height, samples, 16 if wide else 8, out.tobytes()


def page_line(number: str, data: bytes, order: str, directory: Directory, path: Path) -> list[str]:
    """The lines of one directory: its page line and rows, or its error."""
    depths = directory.tags.get(258, [1])
    extra = directory.tags.get(338, [])
    planar = directory.one(284, 1)
    prefer_tifffile = any(d not in (1, 8) for d in depths) or bool(extra) or planar == 2
    readers = [by_tifffile, by_pillow] if prefer_tifffile else [by_pillow, by_tifffile]
    refusals = []
    for reader in readers:
        try:
            width, height, channels, bits, rows = reader(path, number)
            name = "tifffile" if reader is by_tifffile else "pillow"
            break
        except Exception as refusal:  # noqa: BLE001 - every library's refusal is a message here
            refusals.append(f"{type(refusal).__name__}: {refusal}")
    else:
        try:
            width, height, channels, bits, rows = by_strips(data, order, directory)
            name = "strips"
        except Exception as refusal:  # noqa: BLE001 - as above
            refusals.append(f"{type(refusal).__name__}: {refusal}")
            return [f"page\t{number}\terror={escaped('; '.join(refusals))}"]
    stride = len(rows) // height if height else 0
    out = [f"page\t{number}\twidth={width}\theight={height}\tchannels={channels}\tbits={bits}\toracle={name}"]
    for y in range(height):
        out.append(f"row\t{rows[y * stride : (y + 1) * stride].hex()}")
    return out


def dump(path: Path) -> str:
    """The dump of the file at `path`."""
    data = path.read_bytes()
    try:
        order, directories = walk(data)
    except (ValueError, struct.error) as refusal:
        return f"error\t{escaped(str(refusal))}\n"
    out = [f"file\tdirectories={len(directories)}"]
    for number, directory in directories:
        out.extend(page_line(number, data, order, directory, path))
    return "\n".join(out) + "\n"


# The TIFFs Pillow writes from the JPEG fixture through libtiff, for the
# codecs and layouts the public corpus is thin on: a name, Pillow's mode, the
# compression Pillow is asked for, and the tags passed through to libtiff.
WRITTEN = [
    ("bilevel-ccitt-rle", "1", "tiff_ccitt", {}),
    ("bilevel-group3", "1", "group3", {}),
    ("bilevel-group3-2d", "1", "group3", {292: 1}),
    ("bilevel-group4", "1", "group4", {}),
    ("bilevel-raw", "1", "raw", {}),
    ("bilevel-packbits", "1", "packbits", {}),
    ("gray-raw", "L", "raw", {}),
    ("gray-lzw", "L", "tiff_lzw", {}),
    ("gray-lzw-predictor", "L", "tiff_lzw", {317: 2}),
    ("gray-packbits", "L", "packbits", {}),
    ("gray-deflate", "L", "tiff_adobe_deflate", {}),
    ("gray-deflate-old", "L", "tiff_deflate", {}),
    ("gray-jpeg", "L", "jpeg", {}),
    ("rgb-raw", "RGB", "raw", {}),
    ("rgb-lzw", "RGB", "tiff_lzw", {}),
    ("rgb-lzw-predictor", "RGB", "tiff_lzw", {317: 2}),
    ("rgb-packbits", "RGB", "packbits", {}),
    ("rgb-deflate-predictor", "RGB", "tiff_adobe_deflate", {317: 2}),
    ("rgb-jpeg", "RGB", "jpeg", {}),
    ("rgba-lzw", "RGBA", "tiff_lzw", {}),
    ("cmyk-lzw", "CMYK", "tiff_lzw", {}),
    ("cmyk-jpeg", "CMYK", "jpeg", {}),
    ("gray16-raw", "I;16", "raw", {}),
    ("gray16-lzw-predictor", "I;16", "tiff_lzw", {317: 2}),
    ("gray16-deflate-predictor", "I;16", "tiff_adobe_deflate", {317: 2}),
    ("palette-raw", "P", "raw", {}),
    ("palette-lzw", "P", "tiff_lzw", {}),
    ("gray-alpha-lzw", "LA", "tiff_lzw", {}),
]


def write_variants(root: Path) -> Path:
    """Writes the TIFFs Pillow makes from the JPEG fixture under
    target/corpus/oracle/tiff-written; that directory."""
    import numpy as np
    from PIL import Image

    fixtures = source_dir(root, "file-type") / "fixture"
    target = root / "oracle" / "tiff-written"
    target.mkdir(parents=True, exist_ok=True)
    picture = Image.open(fixtures / "fixture.jpg")
    picture.load()
    for name, mode, compression, tags in WRITTEN:
        if mode == "I;16":
            image = Image.fromarray(np.asarray(picture.convert("L")).astype(np.uint16) * 257)
        elif mode == "P":
            image = picture.convert("P", palette=Image.Palette.ADAPTIVE)
        else:
            image = picture.convert(mode)
        keywords = {} if compression == "raw" else {"compression": compression}
        if tags:
            keywords["tiffinfo"] = tags
        image.save(target / f"{name}.tif", "TIFF", **keywords)
    return target


def write_all(root: Path) -> int:
    """Writes the dump of every corpus TIFF that is present, and of every
    TIFF written from the fixture; how many."""
    written = 0
    sources = []
    for source, pattern in TIFF_SOURCES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
        sources.append((source, source_dir(root, source), pattern))
    if (source_dir(root, "file-type") / "fixture" / "fixture.jpg").is_file():
        sources.append(("tiff-written", write_variants(root), "*.tif"))
    for source, base, pattern in sources:
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        files = [f for f in sorted(base.glob(pattern)) if f.is_file() and f.open("rb").read(4) in (b"II*\0", b"MM\0*")]
        for k, file in enumerate(files, 1):
            target = root / "oracle" / source / (file.relative_to(base).as_posix().replace("/", "__") + ".dump")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(file), encoding="utf-8", newline="\n")
            written += 1
            print(f"{source}: dumped {file.relative_to(base).as_posix()}, {len(files) - k} to go", flush=True)
        print(f"oracle {root / 'oracle' / source}: {written} dumps so far", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what Pillow, tifffile and the strips give for each corpus TIFF.")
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
