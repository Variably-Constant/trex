"""Dump the stored values of bit-packed images and audio as decoders with no code in common with TREX read them, for the bit cut's tests.

Each value is the one the format stores, unscaled, which is what the pixels
and samples cuts read through the bit cut:
  - PNG at 1, 2 and 4 bits (Pillow): a palette image's indexes; a gray
    image's levels, Pillow's 8-bit reading divided by 255, 85 or 17, which
    undoes its scaling exactly. An interlaced image is read in image order.
  - TIFF (tifffile with imagecodecs): the samples as stored, each plane of a
    planar image a grid of its own, a contiguous image's samples in their
    stored order across a row.
  - DSF (PyAV over FFmpeg): each channel's bytes as FFmpeg's demuxer hands
    them over, cut to the sample count, read low bit first as the codec
    dsd_lsbf_planar names.
A PNG whose chunks' CRCs do not check is dumped as an error, as
tools/png_oracle.py dumps it: Pillow reads on past a wrong CRC, and TREX
refuses the file. The dumps are written under target/corpus/oracle/bits/,
apart from the source directories tools/corpus_manifest.py walks. The
packages are the ones the image and audio oracles install into the test
venv: `pip install pillow==12.1.1 tifffile==2026.9.20 imagecodecs==2026.10.10 av==19.0.1 numpy`.

    python tools/bits_oracle.py              # every file the corpus holds
    python tools/bits_oracle.py --dir PATH   # a corpus elsewhere

Lines are tab-separated:

    file   PATH   format=F   oracle=O
    grid   K   width=W   height=H   bits=B   name=N
    row    COUNT   MD5
    error  MESSAGE

A grid is one plane or channel of values, `height` rows of `width` values of
`bits` bits each. A row line gives its count of values and the MD5 of them
as 32-bit little-endian words, in the grid's order. An error line says the
reader refuses the file, with its message.
"""

from __future__ import annotations

import argparse
import hashlib
import struct
import sys
import zlib
from pathlib import Path

import numpy as np

from fetch_corpus import default_dir, source_dir


def row_line(values: np.ndarray) -> str:
    words = np.ascontiguousarray(values.astype("<u4"))
    return f"row\t{words.size}\t{hashlib.md5(words.tobytes()).hexdigest()}"


def grid_lines(k: int, values: np.ndarray, bits: int, name: str) -> list[str]:
    height, width = values.shape
    out = [f"grid\t{k}\twidth={width}\theight={height}\tbits={bits}\tname={name}"]
    out.extend(row_line(values[y]) for y in range(height))
    return out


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


def dump_png(path: Path) -> list[str]:
    from PIL import Image, __version__

    data = path.read_bytes()
    depth, color = data[24], data[25]
    head = [f"file\t{path.name}\tformat=png\toracle=Pillow {__version__}"]
    fault = crc_fault(data)
    if fault is not None:
        return head + [f"error\t{fault}"]
    try:
        image = Image.open(path)
        image.load()
    except Exception as refusal:
        return head + [f"error\t{type(refusal).__name__}: {refusal}"]
    if image.mode in ("P", "1"):
        values = np.asarray(image, dtype=np.uint8)
    elif image.mode in ("L", "LA") and depth in (2, 4):
        gray = np.asarray(image.getchannel(0), dtype=np.uint16)
        step = 255 // ((1 << depth) - 1)
        if not np.all(gray % step == 0):
            return head + [f"error\tgray levels that are not multiples of {step}"]
        values = gray // step
    else:
        return head + [f"error\tmode {image.mode} at depth {depth} under color type {color}"]
    return head + grid_lines(0, values, depth, "image")


def dump_tiff(path: Path, page: int) -> list[str]:
    import tifffile

    head = [f"file\t{path.name}#{page}\tformat=tiff\toracle=tifffile {tifffile.__version__}"]
    try:
        with tifffile.TiffFile(path) as tif:
            p = tif.pages[page]
            values = p.asarray()
            bits, spp = p.bitspersample, p.samplesperpixel
            planar = p.planarconfig == tifffile.PLANARCONFIG.SEPARATE
    except Exception as refusal:
        return head + [f"error\t{type(refusal).__name__}: {refusal}"]
    values = np.asarray(values)
    if values.dtype == bool:
        values = values.astype(np.uint8)
    out = list(head)
    if planar and spp > 1:
        for plane in range(spp):
            out += grid_lines(plane, values[plane], bits, f"plane {plane}")
    elif spp > 1:
        height, width = values.shape[0], values.shape[1]
        out += grid_lines(0, values.reshape(height, width * spp), bits, "samples")
    else:
        out += grid_lines(0, values, bits, "image")
    return out


def dump_dsf(path: Path) -> list[str]:
    import av

    head = [f"file\t{path.name}\tformat=dsf\toracle=PyAV {av.__version__}"]
    with av.open(str(path)) as container:
        stream = container.streams.audio[0]
        codec = stream.codec_context.name
        channels = stream.codec_context.channels
        planes: list[list[bytes]] = [[] for _ in range(channels)]
        for packet in container.demux(stream):
            raw = bytes(packet)
            if not raw:
                continue
            each = len(raw) // channels
            for c in range(channels):
                planes[c].append(raw[c * each : (c + 1) * each])
    if codec != "dsd_lsbf_planar":
        return head + [f"error\tcodec {codec}"]
    out = list(head)
    block = 4096 * 8
    for c, pieces in enumerate(planes):
        bits = np.unpackbits(np.frombuffer(b"".join(pieces), dtype=np.uint8), bitorder="little")
        rows = [bits[at : at + block] for at in range(0, bits.size, block)]
        out.append(f"grid\t{c}\twidth={block}\theight={len(rows)}\tbits=1\tname=channel {c}")
        out.extend(row_line(row) for row in rows)
    return out


def corpus_files(root: Path) -> list[tuple[Path, str, int]]:
    """The packed files the dumps cover: the PngSuite's images of 1, 2 and 4
    bits, libtiff's depth series and its 1-bit images, and the DSF fixture."""
    out: list[tuple[Path, str, int]] = []
    for path in sorted(source_dir(root, "pngsuite").glob("*.png")):
        data = path.read_bytes()
        if len(data) > 25 and data[24] in (1, 2, 4):
            out.append((path, "png", 0))
    pics = source_dir(root, "libtiff")
    out.extend((path, "tiff", 0) for path in sorted((pics / "depth").glob("*.tif")))
    for name, page in (("jim___ah.tif", 0), ("text.tif", 1), ("fax2d.tif", 0), ("g3test.tif", 0)):
        out.append((pics / name, "tiff", page))
    out.append((source_dir(root, "file-type") / "fixture" / "fixture.dsf", "dsf", 0))
    return out


def write_all(root: Path) -> None:
    """Writes each file's dump under oracle/bits/, a line each as it goes."""
    out = root / "oracle" / "bits"
    out.mkdir(parents=True, exist_ok=True)
    files = corpus_files(root)
    for done, (path, kind, page) in enumerate(files, 1):
        if kind == "png":
            lines = dump_png(path)
        elif kind == "tiff":
            lines = dump_tiff(path, page)
        else:
            lines = dump_dsf(path)
        target = out / f"{path.name}.{page}.dump"
        target.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
        errors = [line for line in lines if line.startswith("error")]
        print(f"bits oracle {done}/{len(files)} {path.name}#{page}: {len(lines)} lines{', ' + errors[0] if errors else ''}", flush=True)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump the stored values of bit-packed images and audio as other decoders read them.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    args = parser.parse_args(argv)
    write_all(args.dir)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
