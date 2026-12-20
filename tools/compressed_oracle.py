"""Dump what Python's decoders give for each compressed stream and 7z archive, for the compressed lenses' tests.

For each xz, LZMA-alone, lzip, bzip2, zstd, brotli and compress stream the
corpus holds, and each 7z archive, a reader with no code in common with TREX
decodes it, and this tool writes the result as one text file the Rust tests
compare TREX's own decoding against: the decoded byte count and SHA-256, or
the error the reader gives. The standard library's lzma module reads .xz and
.lzma streams and, as a raw LZMA1 decoder, the members of a lzip file whose
framing this tool walks; bz2 reads bzip2; the zstandard package reads zstd
frames; brotli reads brotli; unlzw3 reads compress; py7zr walks a 7z archive
and gives each member. Streams are walked one at a time where a format allows
several in a row, so the dump says how many there were and how many bytes
after the last one belong to no stream. The dump is written under
target/corpus/oracle/<source>/, apart from the source directories
tools/corpus_manifest.py walks.

Variants the corpus has no file for are written from the file-type fixture
and from made inputs under target/corpus/oracle/<format>-written/ and dumped
the same way: xz streams of every check type, several presets and every
filter chain the lzma module writes, LZMA-alone streams, bzip2 streams of
every block size and in two streams, zstd frames at several levels and window
sizes, without checksum or content size, in two frames, behind a skippable
frame and with a dictionary, brotli streams at several qualities and window
sizes, compress streams at several widths in and out of block mode from a
coder written here and read back by unlzw3, and 7z archives under every coder
py7zr writes, with the header compressed and with the members encrypted. The
packages are installed into the test venv: `pip install zstandard==0.25.0
brotli==1.2.0 unlzw3==0.2.3 py7zr==1.1.4`.

    python tools/compressed_oracle.py                   # every compressed file the corpus holds
    python tools/compressed_oracle.py --dir PATH        # a corpus elsewhere
    python tools/compressed_oracle.py path/to/some.xz   # one file, to stdout

Lines are tab-separated:

    file    format=F  bytes=N  sha256=HEX  streams=S  trailing=T  oracle=O
    file    format=F  error=MESSAGE  oracle=O
    file    format=7z  methods=M  members=N  oracle=py7zr
    member  PATH  bytes=N  sha256=HEX
    member  PATH  directory

F is xz, lzma, lzip, bzip2, zstd, brotli, compress or 7z. S counts the
streams, frames or members read in a row and T the bytes after the last one
that belong to no stream; a format that is one stream by definition gives
streams=1 and trailing=0. M names the coders of the archive's first folder
as py7zr names them, joined with commas. An error line says the reader
refuses the file, with its message.
"""

from __future__ import annotations

import argparse
import bz2
import hashlib
import io
import lzma
import random
import struct
import sys
import tempfile
import zlib
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose compressed files are dumped: a source and the glob
# of its files; the ones whose name or magic names a format are dumped.
COMPRESSED_SOURCES = [
    ("file-type", "fixture/*"),
    ("small", "*"),
    ("skeleton", "**/*"),
    ("xz", "**/*"),
    ("bzip2", "*.bz2"),
    ("zstd", "**/*.zst"),
    ("brotli", "*.compressed*"),
    ("lzip", "**/*.lz"),
]

MAGICS = [
    (b"\xfd7zXZ\x00", "xz"),
    (b"LZIP", "lzip"),
    (b"BZh", "bzip2"),
    (b"\x28\xb5\x2f\xfd", "zstd"),
    (b"\x1f\x9d", "compress"),
    (b"7z\xbc\xaf\x27\x1c", "7z"),
]

EXTENSIONS = {
    "xz": "xz",
    "txz": "xz",
    "lzma": "lzma",
    "lz": "lzip",
    "tlz": "lzip",
    "bz2": "bzip2",
    "tbz2": "bzip2",
    "zst": "zstd",
    "tzst": "zstd",
    "br": "brotli",
    "compressed": "brotli",
    "z": "compress",
    "7z": "7z",
}

ZSTD_MAGIC = 0xFD2FB528
ZSTD_SKIPPABLE = 0x184D2A50


def format_of(path: Path, data: bytes) -> str | None:
    """The format `path` names by its extension, or its bytes by their magic;
    None where neither names one. A `.compressed.NN` suffix is brotli's
    numbered variant; a `.z` name is compress only with compress's magic."""
    name = path.name.lower()
    if ".compressed." in name:
        name = name.rsplit(".compressed.", 1)[0] + ".compressed"
    extension = name.rsplit(".", 1)[1] if "." in name else ""
    if extension == "z":
        return "compress" if data.startswith(b"\x1f\x9d") else None
    if extension in EXTENSIONS:
        return EXTENSIONS[extension]
    for magic, format_name in MAGICS:
        if data.startswith(magic):
            return format_name
    return None


class Read:
    """What a reader gave: the bytes, how many streams held them, and how
    many bytes after the last stream belong to none."""

    def __init__(self, data: bytes, streams: int, trailing: int):
        self.data = data
        self.streams = streams
        self.trailing = trailing


def read_xz(data: bytes) -> Read:
    """Every stream of an xz file, stream padding of a multiple of four zero
    bytes allowed between and after them; padding of another length, or
    bytes after a stream that open no stream, are refused as xz refuses them."""
    out = bytearray()
    at = 0
    streams = 0
    while at < len(data):
        if data[at] == 0:
            run = len(data) - at - len(data[at:].lstrip(b"\0"))
            if streams == 0 or run % 4:
                raise ValueError(f"stream padding of {run} bytes at {at}")
            at += run
            continue
        decoder = lzma.LZMADecompressor(lzma.FORMAT_XZ)
        out += decoder.decompress(data[at:])
        if not decoder.eof:
            raise ValueError("the stream is cut short")
        at = len(data) - len(decoder.unused_data)
        streams += 1
    if streams == 0:
        raise ValueError("no stream")
    return Read(bytes(out), streams, 0)


def read_lzma(data: bytes) -> Read:
    """One LZMA-alone stream; bytes after it are trailing."""
    decoder = lzma.LZMADecompressor(lzma.FORMAT_ALONE)
    out = decoder.decompress(data)
    if not decoder.eof:
        raise ValueError("the stream is cut short")
    return Read(out, 1, len(decoder.unused_data))


def lzip_dictionary(coded: int) -> int:
    """The dictionary size a lzip member's sixth byte codes: two to the power
    of its low five bits, less that power's sixteenth times its high three
    bits; sizes under 4 KiB or over 512 MiB are refused."""
    base = 1 << (coded & 0x1F)
    size = base - (base // 16) * (coded >> 5)
    if not 4096 <= size <= 1 << 29 or (coded & 0x1F) < 12:
        raise ValueError(f"dictionary size byte {coded:#04x}")
    return size


def read_lzip(data: bytes) -> Read:
    """Every member of a lzip file, each walked here and its LZMA stream read
    by the lzma module as raw LZMA1 with lc=3, lp=0, pb=2: the member's
    trailer of CRC-32, data size and, from version 1, member size checked
    against what was read. Bytes after the last member that open no member
    are trailing; four bytes of magic there are a member cut short."""
    out = bytearray()
    at = 0
    members = 0
    while at < len(data):
        if data[at : at + 4] != b"LZIP":
            if members == 0:
                raise ValueError("no member magic")
            break
        if at + 6 > len(data):
            raise ValueError("a member cut short in its header")
        version = data[at + 4]
        if version > 1:
            raise ValueError(f"member version {version}")
        dictionary = lzip_dictionary(data[at + 5])
        filters = [{"id": lzma.FILTER_LZMA1, "dict_size": dictionary, "lc": 3, "lp": 0, "pb": 2}]
        decoder = lzma.LZMADecompressor(lzma.FORMAT_RAW, filters=filters)
        member = decoder.decompress(data[at + 6 :])
        if not decoder.eof:
            raise ValueError("a member has no end marker")
        rest = decoder.unused_data
        trailer = 20 if version == 1 else 12
        if len(rest) < trailer:
            raise ValueError("a member trailer cut short")
        crc, size = struct.unpack("<IQ", rest[:12])
        if crc != zlib.crc32(member):
            raise ValueError("a member's CRC-32 does not match its data")
        if size != len(member):
            raise ValueError(f"a member's data size {size} is not the {len(member)} bytes read")
        consumed = len(data) - at - len(rest) + trailer
        if version == 1:
            member_size = struct.unpack("<Q", rest[12:20])[0]
            if member_size != consumed:
                raise ValueError(f"a member size of {member_size} is not the {consumed} bytes read")
        out += member
        at += consumed
        members += 1
    return Read(bytes(out), members, len(data) - at)


def read_bzip2(data: bytes) -> Read:
    """Every bzip2 stream in a row; bytes after the last that open no stream
    are trailing, as bzip2 ignores them with a warning."""
    out = bytearray()
    at = 0
    streams = 0
    while at < len(data):
        if data[at : at + 3] != b"BZh" and streams:
            break
        decoder = bz2.BZ2Decompressor()
        out += decoder.decompress(data[at:])
        if not decoder.eof:
            raise ValueError("the stream is cut short")
        at = len(data) - len(decoder.unused_data)
        streams += 1
    if streams == 0:
        raise ValueError("no stream")
    return Read(bytes(out), streams, len(data) - at)


def read_zstd(data: bytes) -> Read:
    """Every zstd frame in a row, skippable frames stepped over and not
    counted; bytes after the last frame that open no frame are trailing."""
    import zstandard

    out = bytearray()
    at = 0
    frames = 0
    while at + 4 <= len(data):
        magic = struct.unpack("<I", data[at : at + 4])[0]
        if magic & 0xFFFFFFF0 == ZSTD_SKIPPABLE:
            if at + 8 > len(data):
                raise ValueError("a skippable frame cut short in its header")
            size = struct.unpack("<I", data[at + 4 : at + 8])[0]
            if at + 8 + size > len(data):
                raise ValueError("a skippable frame cut short")
            at += 8 + size
            continue
        if magic != ZSTD_MAGIC:
            break
        decoder = zstandard.ZstdDecompressor().decompressobj()
        out += decoder.decompress(data[at:])
        if not decoder.eof:
            raise ValueError("the frame is cut short")
        at = len(data) - len(decoder.unused_data)
        frames += 1
    if frames == 0 and at < len(data):
        raise ValueError("no frame")
    return Read(bytes(out), frames, len(data) - at)


def read_brotli(data: bytes) -> Read:
    """One brotli stream, which must end with the data."""
    import brotli

    return Read(brotli.decompress(data), 1, 0)


def read_compress(data: bytes) -> Read:
    """One compress stream, which runs to the end of the data."""
    import unlzw3

    return Read(unlzw3.unlzw(data), 1, 0)


READERS = {
    "xz": (read_xz, "lzma"),
    "lzma": (read_lzma, "lzma"),
    "lzip": (read_lzip, "lzma"),
    "bzip2": (read_bzip2, "bz2"),
    "zstd": (read_zstd, "zstandard"),
    "brotli": (read_brotli, "brotli"),
    "compress": (read_compress, "unlzw3"),
}


def escaped(message: str) -> str:
    return message.replace("\t", " ").replace("\n", " ").strip()


def refusals() -> tuple[type[BaseException], ...]:
    """The exceptions the readers raise on a stream they refuse."""
    import brotli
    import py7zr.exceptions
    import zstandard

    return (
        ValueError,
        OSError,
        EOFError,
        lzma.LZMAError,
        zstandard.ZstdError,
        brotli.error,
        py7zr.exceptions.ArchiveError,
        py7zr.exceptions.Bad7zFile,
        py7zr.exceptions.UnsupportedCompressionMethodError,
        py7zr.exceptions.PasswordRequired,
        py7zr.exceptions.DecompressionError,
        py7zr.exceptions.CrcError,
        struct.error,
        IndexError,
        KeyError,
        AttributeError,
        TypeError,
        RuntimeError,
    )


def dump_7z(path: Path) -> str:
    """The dump of a 7z archive: its first folder's coders and each member,
    the members extracted into a directory that is removed after."""
    import py7zr

    out = []
    with tempfile.TemporaryDirectory() as extracted:
        with py7zr.SevenZipFile(path) as archive:
            methods = ",".join(archive.archiveinfo().method_names)
            entries = archive.list()
            archive.extractall(path=extracted)
        out.append(f"file\tformat=7z\tmethods={methods}\tmembers={len(entries)}\toracle=py7zr")
        for entry in entries:
            if entry.is_directory:
                out.append(f"member\t{entry.filename}\tdirectory")
                continue
            member = (Path(extracted) / entry.filename).read_bytes()
            out.append(f"member\t{entry.filename}\tbytes={len(member)}\tsha256={hashlib.sha256(member).hexdigest()}")
    return "\n".join(out) + "\n"


def dump(path: Path, format_name: str) -> str:
    """The dump of one file, as the module docstring lays it out."""
    if format_name == "7z":
        try:
            return dump_7z(path)
        except refusals() as refusal:
            return f"file\tformat=7z\terror={escaped(f'{type(refusal).__name__}: {refusal}')}\toracle=py7zr\n"
    data = path.read_bytes()
    reader, oracle = READERS[format_name]
    try:
        read = reader(data)
    except refusals() as refusal:
        return f"file\tformat={format_name}\terror={escaped(f'{type(refusal).__name__}: {refusal}')}\toracle={oracle}\n"
    digest = hashlib.sha256(read.data).hexdigest()
    return f"file\tformat={format_name}\tbytes={len(read.data)}\tsha256={digest}\tstreams={read.streams}\ttrailing={read.trailing}\toracle={oracle}\n"


def made_text() -> bytes:
    lines = (f"line {i}: the quick brown fox jumps over the lazy dog, {i * 7919 % 10007} times\n" for i in range(40000))
    return "".join(lines).encode("ascii")


def inputs(root: Path) -> list[tuple[str, bytes]]:
    """The inputs the variants are written from: the file-type fixture's JPEG
    where that source is present, then made inputs of text, zeros, a repeated
    byte pattern and pseudo-random bytes from a fixed seed."""
    made = []
    fixture = source_dir(root, "file-type") / "fixture" / "fixture.jpg"
    if fixture.is_file():
        made.append(("jpeg", fixture.read_bytes()))
    made.append(("text", made_text()))
    made.append(("zeros", bytes(300000)))
    made.append(("pattern", bytes(range(256)) * 1000))
    made.append(("random", random.Random(1).randbytes(100000)))
    return made


def write_xz_variants(target: Path, made: dict[str, bytes]) -> None:
    text = made["text"]
    for check, name in ((lzma.CHECK_NONE, "none"), (lzma.CHECK_CRC32, "crc32"), (lzma.CHECK_CRC64, "crc64"), (lzma.CHECK_SHA256, "sha256")):
        (target / f"text-check-{name}.xz").write_bytes(lzma.compress(text, format=lzma.FORMAT_XZ, check=check))
    for preset in (0, 3, 6, 9):
        (target / f"text-preset-{preset}.xz").write_bytes(lzma.compress(text, format=lzma.FORMAT_XZ, preset=preset))
    (target / "text-preset-9e.xz").write_bytes(lzma.compress(text, format=lzma.FORMAT_XZ, preset=9 | lzma.PRESET_EXTREME))
    lzma2 = {"id": lzma.FILTER_LZMA2, "preset": 6}
    chains = {
        "x86": [{"id": lzma.FILTER_X86}, lzma2],
        "delta1": [{"id": lzma.FILTER_DELTA, "dist": 1}, lzma2],
        "delta4": [{"id": lzma.FILTER_DELTA, "dist": 4}, lzma2],
        "delta4-x86": [{"id": lzma.FILTER_DELTA, "dist": 4}, {"id": lzma.FILTER_X86}, lzma2],
        "arm": [{"id": lzma.FILTER_ARM}, lzma2],
        "armthumb": [{"id": lzma.FILTER_ARMTHUMB}, lzma2],
        "powerpc": [{"id": lzma.FILTER_POWERPC}, lzma2],
        "sparc": [{"id": lzma.FILTER_SPARC}, lzma2],
        "ia64": [{"id": lzma.FILTER_IA64}, lzma2],
        "lc4-pb0": [{"id": lzma.FILTER_LZMA2, "preset": 6, "lc": 4, "lp": 0, "pb": 0}],
        "lc0-lp4-pb4": [{"id": lzma.FILTER_LZMA2, "preset": 6, "lc": 0, "lp": 4, "pb": 4}],
        "dict-4k": [{"id": lzma.FILTER_LZMA2, "preset": 6, "dict_size": 4096}],
        "dict-64m": [{"id": lzma.FILTER_LZMA2, "preset": 6, "dict_size": 64 << 20}],
    }
    chained = [input_name for input_name in ("text", "jpeg", "pattern") if input_name in made]
    for name, filters in chains.items():
        for input_name in chained:
            (target / f"{input_name}-{name}.xz").write_bytes(lzma.compress(made[input_name], format=lzma.FORMAT_XZ, filters=filters))
    for input_name in ("zeros", "random"):
        (target / f"{input_name}.xz").write_bytes(lzma.compress(made[input_name], format=lzma.FORMAT_XZ))
    (target / "empty.xz").write_bytes(lzma.compress(b"", format=lzma.FORMAT_XZ))
    one = lzma.compress(text[:1000], format=lzma.FORMAT_XZ)
    (target / "two-streams.xz").write_bytes(one + lzma.compress(text[1000:3000], format=lzma.FORMAT_XZ))
    (target / "two-streams-padded.xz").write_bytes(one + bytes(4) + lzma.compress(text[1000:3000], format=lzma.FORMAT_XZ) + bytes(8))
    (target / "padding-of-five.xz").write_bytes(one + bytes(5))
    (target / "cut-short.xz").write_bytes(one[: len(one) - 20])
    for input_name in ("text", "zeros", "pattern"):
        (target / f"{input_name}.lzma").write_bytes(lzma.compress(made[input_name], format=lzma.FORMAT_ALONE))
    (target / "text-lc4.lzma").write_bytes(lzma.compress(text, format=lzma.FORMAT_ALONE, filters=[{"id": lzma.FILTER_LZMA1, "preset": 6, "lc": 4, "lp": 0, "pb": 1}]))


def write_bzip2_variants(target: Path, made: dict[str, bytes]) -> None:
    text = made["text"]
    for level in range(1, 10):
        (target / f"text-block-{level}00k.bz2").write_bytes(bz2.compress(text, compresslevel=level))
    for name, data in made.items():
        if name != "text":
            (target / f"{name}.bz2").write_bytes(bz2.compress(data, compresslevel=9))
    (target / "empty.bz2").write_bytes(bz2.compress(b""))
    one = bz2.compress(text[:5000])
    (target / "two-streams.bz2").write_bytes(one + bz2.compress(text[5000:9000]))
    (target / "trailing.bz2").write_bytes(one + b"trailing bytes")
    (target / "cut-short.bz2").write_bytes(one[: len(one) - 10])


def write_zstd_variants(target: Path, made: dict[str, bytes]) -> None:
    import zstandard

    text = made["text"]
    for level in (1, 3, 9, 19):
        (target / f"text-level-{level}.zst").write_bytes(zstandard.ZstdCompressor(level=level).compress(text))
    for name, data in made.items():
        if name != "text":
            (target / f"{name}.zst").write_bytes(zstandard.ZstdCompressor(level=3).compress(data))
    (target / "empty.zst").write_bytes(zstandard.ZstdCompressor(level=3).compress(b""))
    (target / "one-byte.zst").write_bytes(zstandard.ZstdCompressor(level=3).compress(b"x"))
    (target / "text-no-checksum.zst").write_bytes(zstandard.ZstdCompressor(level=3, write_checksum=False).compress(text))
    (target / "text-checksum.zst").write_bytes(zstandard.ZstdCompressor(level=3, write_checksum=True).compress(text))
    (target / "text-no-content-size.zst").write_bytes(zstandard.ZstdCompressor(level=3, write_content_size=False).compress(text))
    for window_log in (10, 16, 27):
        parameters = zstandard.ZstdCompressionParameters.from_level(3, window_log=window_log)
        (target / f"text-window-{window_log}.zst").write_bytes(zstandard.ZstdCompressor(compression_params=parameters).compress(text))
    parameters = zstandard.ZstdCompressionParameters.from_level(3, window_log=27, enable_ldm=True)
    (target / "text-long-distance.zst").write_bytes(zstandard.ZstdCompressor(compression_params=parameters).compress(text))
    one = zstandard.ZstdCompressor(level=3).compress(text[:3000])
    two = zstandard.ZstdCompressor(level=3).compress(text[3000:6000])
    (target / "two-frames.zst").write_bytes(one + two)
    skippable = struct.pack("<II", ZSTD_SKIPPABLE | 0x5, 12) + b"skipped over"
    (target / "skippable-then-frame.zst").write_bytes(skippable + one)
    (target / "frame-then-skippable.zst").write_bytes(one + skippable)
    (target / "trailing.zst").write_bytes(one + b"trailing bytes")
    (target / "cut-short.zst").write_bytes(one[: len(one) - 10])
    samples = [text[i : i + 2000] for i in range(0, 200000, 2000)]
    dictionary = zstandard.train_dictionary(16384, samples)
    (target / "text-dictionary.zst").write_bytes(zstandard.ZstdCompressor(level=3, dict_data=dictionary).compress(text[:50000]))


def write_brotli_variants(target: Path, made: dict[str, bytes]) -> None:
    import brotli

    text = made["text"]
    for quality in (0, 1, 2, 5, 9, 11):
        (target / f"text-quality-{quality}.br").write_bytes(brotli.compress(text, quality=quality))
    for lgwin in (10, 16, 22, 24):
        (target / f"text-window-{lgwin}.br").write_bytes(brotli.compress(text, quality=5, lgwin=lgwin))
    for mode, name in ((brotli.MODE_GENERIC, "generic"), (brotli.MODE_TEXT, "text"), (brotli.MODE_FONT, "font")):
        (target / f"text-mode-{name}.br").write_bytes(brotli.compress(text[:100000], mode=mode, quality=9))
    for name, data in made.items():
        if name != "text":
            for quality in (1, 5, 11):
                (target / f"{name}-quality-{quality}.br").write_bytes(brotli.compress(data, quality=quality))
    (target / "empty.br").write_bytes(brotli.compress(b""))
    (target / "one-byte.br").write_bytes(brotli.compress(b"x"))
    one = brotli.compress(text[:3000], quality=5)
    (target / "trailing.br").write_bytes(one + b"trailing bytes")
    (target / "cut-short.br").write_bytes(one[: len(one) - 10])


def compress_lzw(data: bytes, max_bits: int, block_mode: bool) -> bytes:
    """`data` as compress writes it: the magic, the flags byte, then LZW codes
    low bit first, from nine bits up to `max_bits`, padded to a group of eight
    codes where the width grows and where the table is cleared, which in block
    mode happens when it is full; the groups are counted from the last
    padding, and a width of nine grows to ten as compress's did. unlzw3 reads
    the result back in write_all, so a slip here fails loudly."""
    out = bytearray([0x1F, 0x9D, max_bits | (0x80 if block_mode else 0)])
    bits: list[int] = []
    max_bits = max(max_bits, 10)
    max_max = 1 << max_bits
    width = 9
    free = 257 if block_mode else 256
    mark = 0
    table: dict[tuple[int, int], int] = {}

    def put(code: int, width: int) -> None:
        bits.extend((code >> i) & 1 for i in range(width))

    def pad(width: int) -> None:
        nonlocal mark
        group = width * 8
        bits.extend([0] * (-(len(bits) - mark) % group))
        mark = len(bits)

    current = None
    for byte in data:
        if current is None:
            current = byte
            continue
        code = table.get((current, byte))
        if code is not None:
            current = code
            continue
        put(current, width)
        if free < max_max:
            table[(current, byte)] = free
            free += 1
            if free > (1 << width) and width < max_bits:
                pad(width)
                width += 1
        elif block_mode:
            put(256, width)
            pad(width)
            table.clear()
            free = 257
            width = 9
        current = byte
    if current is not None:
        put(current, width)
    for i in range(0, len(bits), 8):
        chunk = bits[i : i + 8]
        out.append(sum(bit << k for k, bit in enumerate(chunk)))
    return bytes(out)


def write_compress_variants(target: Path, made: dict[str, bytes]) -> None:
    import unlzw3

    for name, data in made.items():
        for max_bits, block_mode in ((16, True), (16, False), (12, True), (9, True)):
            written = compress_lzw(data, max_bits, block_mode)
            if unlzw3.unlzw(written) != data:
                raise SystemExit(f"the compress coder here wrote {name} at {max_bits} bits that unlzw3 does not read back")
            (target / f"{name}-{max_bits}{'-block' if block_mode else ''}.Z").write_bytes(written)
    (target / "empty.Z").write_bytes(compress_lzw(b"", 16, True))
    (target / "one-byte.Z").write_bytes(compress_lzw(b"x", 16, True))


def write_7z_variants(target: Path, made: dict[str, bytes]) -> None:
    import py7zr

    lzma2 = {"id": py7zr.FILTER_LZMA2, "preset": 7}
    coders = {
        "lzma2": [lzma2],
        "lzma": [{"id": py7zr.FILTER_LZMA, "preset": 7}],
        "bcj-x86-lzma2": [{"id": py7zr.FILTER_X86}, lzma2],
        "delta-lzma2": [{"id": py7zr.FILTER_DELTA}, lzma2],
        "bzip2": [{"id": py7zr.FILTER_BZIP2}],
        "deflate": [{"id": py7zr.FILTER_DEFLATE}],
        "copy": [{"id": py7zr.FILTER_COPY}],
        "ppmd": [{"id": py7zr.FILTER_PPMD, "order": 6, "mem": 24}],
        "arm-lzma2": [{"id": py7zr.FILTER_ARM}, lzma2],
        "powerpc-lzma2": [{"id": py7zr.FILTER_POWERPC}, lzma2],
        "sparc-lzma2": [{"id": py7zr.FILTER_SPARC}, lzma2],
    }
    members = [(f"{name}.bin", data) for name, data in made.items()] + [("empty.bin", b""), ("nested/inner.txt", b"inner text\n")]
    for name, filters in coders.items():
        with py7zr.SevenZipFile(target / f"{name}.7z", "w", filters=filters) as archive:
            for member_name, data in members:
                archive.writestr(data, member_name)
    with py7zr.SevenZipFile(target / "aes-lzma2.7z", "w", filters=[lzma2, {"id": py7zr.FILTER_CRYPTO_AES256_SHA256}], password="fixture") as archive:
        for member_name, data in members:
            archive.writestr(data, member_name)
    with py7zr.SevenZipFile(target / "aes-header-lzma2.7z", "w", filters=[lzma2], password="fixture", header_encryption=True) as archive:
        for member_name, data in members:
            archive.writestr(data, member_name)
    with py7zr.SevenZipFile(target / "one-member.7z", "w", filters=[lzma2]) as archive:
        archive.writestr(made["text"][:5000], "text.bin")
    with py7zr.SevenZipFile(target / "no-members.7z", "w", filters=[lzma2]) as archive:
        pass


WRITERS = {
    "xz-written": write_xz_variants,
    "bzip2-written": write_bzip2_variants,
    "zstd-written": write_zstd_variants,
    "brotli-written": write_brotli_variants,
    "compress-written": write_compress_variants,
    "7z-written": write_7z_variants,
}


def write_variants(root: Path) -> list[tuple[str, Path]]:
    """Writes the variants under target/corpus/oracle/<format>-written/; the
    directories written, each named as a dump source."""
    made = dict(inputs(root))
    written = []
    for name, writer in WRITERS.items():
        target = root / "oracle" / name
        target.mkdir(parents=True, exist_ok=True)
        for stale in target.iterdir():
            if stale.is_file():
                stale.unlink()
        writer(target, made)
        written.append((name, target))
        print(f"  {name}: {sum(1 for p in target.iterdir() if p.is_file())} files written", flush=True)
    return written


def write_all(root: Path) -> int:
    """Writes the dump of every compressed file the corpus holds, and of every
    variant written here; how many."""
    written = 0
    sources = []
    for source, pattern in COMPRESSED_SOURCES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
        sources.append((source, source_dir(root, source), pattern))
    sources += [(name, target, "*") for name, target in write_variants(root)]
    for source, base, pattern in sources:
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        files = []
        for file in sorted(base.glob(pattern)):
            if not file.is_file() or file.suffix == ".dump":
                continue
            with file.open("rb") as handle:
                head = handle.read(8)
            format_name = format_of(file, head)
            if format_name is not None:
                files.append((file, format_name))
        for k, (file, format_name) in enumerate(files, 1):
            target = root / "oracle" / source / (file.relative_to(base).as_posix().replace("/", "__") + ".dump")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(file, format_name), encoding="utf-8", newline="\n")
            written += 1
            print(f"  {source}: dumped {file.name}, {len(files) - k} to go", flush=True)
        print(f"oracle {root / 'oracle' / source}: {written} dumps so far", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what Python's decoders give for the corpus's compressed files.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("file", nargs="?", type=Path, help="one file, dumped to stdout")
    args = parser.parse_args(argv)
    if args.file is not None:
        with args.file.open("rb") as handle:
            head = handle.read(8)
        format_name = format_of(args.file, head)
        if format_name is None:
            raise SystemExit(f"{args.file}: neither the name nor the bytes name a compressed format")
        sys.stdout.write(dump(args.file, format_name))
        return 0
    count = write_all(args.dir)
    print(f"{count} dumps written under {args.dir / 'oracle'}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
