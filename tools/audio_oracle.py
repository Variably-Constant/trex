"""Dump what libsndfile reads from each AIFF and FLAC file, for the aiff and flac lenses' tests.

For each AIFF, AIFF-C and FLAC file the corpus holds, the soundfile package,
which wraps libsndfile and has no code in common with TREX, reads the samples,
and this tool writes the result as one text file the Rust tests compare TREX's
own reading against: the layout, the frame count, and the byte count and
SHA-256 of the samples laid out as the lens hands them over, or the error the
reader gives. An AIFF's PCM or float samples are laid out in the file's own
byte order, big-endian unless the AIFF-C compression type is `sowt`, each in
the whole bytes that hold its size; a FLAC's are little-endian and signed,
each in the whole bytes that hold the stream's depth. libsndfile reads FLAC at
8, 16 and 24 bits alone, so a FLAC of another depth gets an error line and the
Rust test checks that file by the MD5 its stream info carries. An AIFF-C whose
samples are companded or ADPCM gets its encoding, rate, channels and frames
without bytes. The dump is written under target/corpus/oracle/<source>/,
apart from the source directories tools/corpus_manifest.py walks.

Variants the corpus has no file for are written from made signals under
target/corpus/oracle/aiff-written/ and target/corpus/oracle/flac-written/
and dumped the same way: AIFF and AIFF-C files of every PCM width, as floats
and doubles, little-endian as `sowt` and big-endian as `twos`, unsigned as
`raw `, A-law, mu-law, IMA ADPCM and GSM, at several rates and channel
counts, with one of no frames; FLAC files of 8, 16 and 24 bits, mono, stereo
and six channels, at every compression level and several rates, from a tone,
noise, silence and a clipping square. The package is installed into the test
venv: `pip install soundfile==0.14.0`.

    python tools/audio_oracle.py                   # every AIFF and FLAC the corpus holds
    python tools/audio_oracle.py --dir PATH        # a corpus elsewhere
    python tools/audio_oracle.py path/to/some.flac # one file, to stdout

Lines are tab-separated:

    file    format=F  encoding=E  rate=R  channels=C  bits=B  frames=N  bytes=N  sha256=HEX  oracle=O
    file    format=F  encoding=E  rate=R  channels=C  bits=B  frames=N  oracle=O
    file    format=F  error=MESSAGE  oracle=O

F is aiff or flac. E is the encoding as TREX names it: pcm, float, alaw,
mulaw, ima_adpcm, gsm, or libsndfile's subtype lowercased. B is the width of
a sample in the bytes hashed, where there are bytes. An error line says the
reader refuses the file, with its message.
"""

from __future__ import annotations

import argparse
import hashlib
import struct
import sys
from pathlib import Path

import numpy as np
import soundfile as sf

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose audio files are dumped: a source and the glob of
# its files; the ones whose name or magic names a format are dumped.
AUDIO_SOURCES = [
    ("file-type", "fixture/*"),
    ("skeleton", "**/*"),
    ("flac", "**/*.flac"),
]

EXTENSIONS = {"aif": "aiff", "aiff": "aiff", "aifc": "aiff", "flac": "flac"}

ORACLE = f"soundfile {sf.__version__}/libsndfile {sf.__libsndfile_version__}"

# libsndfile's subtype names as TREX's encodings.
ENCODINGS = {
    "PCM_S8": "pcm",
    "PCM_U8": "pcm",
    "PCM_16": "pcm",
    "PCM_24": "pcm",
    "PCM_32": "pcm",
    "FLOAT": "float",
    "DOUBLE": "float",
    "ALAW": "alaw",
    "ULAW": "mulaw",
    "IMA_ADPCM": "ima_adpcm",
    "GSM610": "gsm",
}

BITS = {"PCM_S8": 8, "PCM_U8": 8, "PCM_16": 16, "PCM_24": 24, "PCM_32": 32, "FLOAT": 32, "DOUBLE": 64}


def format_of(path: Path, data: bytes) -> str | None:
    """The format `path` names by its extension, or its bytes by their magic;
    None where neither names one."""
    extension = path.name.rsplit(".", 1)[1].lower() if "." in path.name else ""
    if extension in EXTENSIONS:
        return EXTENSIONS[extension]
    if data.startswith(b"FORM") and data[8:12] in (b"AIFF", b"AIFC"):
        return "aiff"
    if data.startswith(b"fLaC"):
        return "flac"
    return None


LITTLE_ENDIAN_TYPES = {b"sowt", b"42ni", b"23ni", b"42n1", b"23n1"}


def aiff_little_endian(data: bytes) -> bool:
    """Whether an AIFF-C's COMM chunk names a little-endian compression type:
    `sowt`, or the 24- and 32-bit `42ni` and `23ni`, which libsndfile spells
    `42n1` and `23n1`."""
    if data[8:12] != b"AIFC":
        return False
    p = 12
    while p + 8 <= len(data):
        chunk_id = data[p : p + 4]
        (size,) = struct.unpack(">I", data[p + 4 : p + 8])
        if chunk_id == b"COMM":
            return data[p + 26 : p + 30].lower() in LITTLE_ENDIAN_TYPES
        p += 8 + size + (size & 1)
    return False


def read_all(path: Path, dtype: str) -> np.ndarray:
    """Every frame of `path` as `dtype`, read 65536 frames at a time, so a
    FLAC whose stream info gives no total reads to its end."""
    pieces = []
    with sf.SoundFile(str(path)) as handle:
        while True:
            piece = handle.read(65536, dtype=dtype, always_2d=True)
            if piece.shape[0] == 0:
                break
            pieces.append(piece)
    if not pieces:
        return np.zeros((0, sf.info(str(path)).channels), dtype=dtype)
    return np.concatenate(pieces, axis=0)


def sample_bytes(samples: np.ndarray, subtype: str, little: bool) -> bytes:
    """`samples` as soundfile read them, laid out as the file stores them: the
    integer width of the subtype, `little` or big-endian, floats as IEEE."""
    order = "<" if little else ">"
    if subtype == "PCM_S8":
        return (samples >> 8).astype("i1").tobytes()
    if subtype == "PCM_U8":
        return ((samples >> 8) + 128).astype("u1").tobytes()
    if subtype == "PCM_16":
        return samples.astype(order + "i2").tobytes()
    if subtype == "PCM_24":
        wide = (samples >> 8).astype(order + "i4").tobytes()
        view = np.frombuffer(wide, dtype="u1").reshape(-1, 4)
        return (view[:, 1:] if not little else view[:, :3]).tobytes()
    if subtype == "PCM_32":
        return samples.astype(order + "i4").tobytes()
    if subtype == "FLOAT":
        return samples.astype(order + "f4").tobytes()
    if subtype == "DOUBLE":
        return samples.astype(order + "f8").tobytes()
    raise ValueError(subtype)


def dump(path: Path, format_name: str) -> str:
    """The dump line of one file."""
    data = path.read_bytes()
    try:
        info = sf.info(str(path))
        encoding = ENCODINGS.get(info.subtype, info.subtype.lower())
        fields = [f"format={format_name}", f"encoding={encoding}", f"rate={info.samplerate}", f"channels={info.channels}"]
        if info.subtype in BITS:
            fields.append(f"bits={BITS[info.subtype]}")
            dtype = {"PCM_S8": "int16", "PCM_U8": "int16", "PCM_16": "int16", "PCM_24": "int32", "PCM_32": "int32", "FLOAT": "float32", "DOUBLE": "float64"}[info.subtype]
            samples = read_all(path, dtype)
            little = format_name == "flac" or aiff_little_endian(data)
            laid = sample_bytes(samples, info.subtype, little)
            fields += [f"frames={samples.shape[0]}", f"bytes={len(laid)}", f"sha256={hashlib.sha256(laid).hexdigest()}"]
        else:
            fields.append(f"frames={info.frames}")
    except Exception as refused:  # noqa: BLE001 - the reader's refusal, whatever its class, is the oracle's answer
        message = str(refused).replace("\t", " ").replace("\n", " ")
        fields = [f"format={format_name}", f"error={message}"]
    return "file\t" + "\t".join(fields) + f"\toracle={ORACLE}\n"


def signals() -> dict[str, np.ndarray]:
    """Made signals a second long at 44.1 kHz as floats in -1 to 1, one
    channel each: a tone, noise, silence, and a square that clips."""
    rng = np.random.default_rng(20261012)
    t = np.arange(44100) / 44100.0
    return {
        "tone": 0.5 * np.sin(2 * np.pi * 440.0 * t),
        "noise": rng.uniform(-0.9, 0.9, t.size),
        "silence": np.zeros(t.size),
        "square": np.where(np.sin(2 * np.pi * 110.0 * t) >= 0, 1.0, -1.0),
    }


def channels_of(signal: np.ndarray, count: int) -> np.ndarray:
    """`signal` as `count` channels, each a different scaling of it."""
    return np.stack([signal * (1.0 - 0.15 * k) for k in range(count)], axis=1)


def write_aiff_variants(target: Path, made: dict[str, np.ndarray]) -> None:
    tone = made["tone"]
    for subtype in ("PCM_S8", "PCM_U8", "PCM_16", "PCM_24", "PCM_32", "FLOAT", "DOUBLE", "ULAW", "ALAW", "IMA_ADPCM"):
        # libsndfile writes IMA ADPCM for one or two channels alone.
        for count in (1, 2) if subtype == "IMA_ADPCM" else (1, 2, 6):
            sf.write(target / f"tone-{subtype.lower()}-{count}ch.aiff", channels_of(tone[:4410], count), 44100, format="AIFF", subtype=subtype)
    sf.write(target / "tone-gsm610-1ch.aiff", tone[:4800], 8000, format="AIFF", subtype="GSM610")
    for endian, name in (("LITTLE", "sowt"), ("BIG", "twos")):
        sf.write(target / f"noise-pcm_16-{name}.aifc", channels_of(made["noise"][:4410], 2), 44100, format="AIFF", subtype="PCM_16", endian=endian)
        sf.write(target / f"noise-pcm_24-{name}.aifc", channels_of(made["noise"][:4410], 2), 44100, format="AIFF", subtype="PCM_24", endian=endian)
    for rate in (8000, 96000):
        sf.write(target / f"square-pcm_16-{rate}.aiff", channels_of(made["square"][:4410], 2), rate, format="AIFF", subtype="PCM_16")
    sf.write(target / "silence-pcm_16.aiff", channels_of(made["silence"][:4410], 2), 44100, format="AIFF", subtype="PCM_16")
    sf.write(target / "empty-pcm_16.aiff", np.zeros((0, 2)), 44100, format="AIFF", subtype="PCM_16")


def write_flac_variants(target: Path, made: dict[str, np.ndarray]) -> None:
    for name, signal in made.items():
        for subtype in ("PCM_S8", "PCM_16", "PCM_24"):
            for count in (1, 2, 6):
                sf.write(target / f"{name}-{subtype.lower()}-{count}ch.flac", channels_of(signal, count), 44100, format="FLAC", subtype=subtype)
    for level in (0.0, 0.25, 0.5, 0.75, 1.0):
        sf.write(target / f"tone-level-{level}.flac", channels_of(made["tone"], 2), 44100, format="FLAC", subtype="PCM_16", compression_level=level)
    for rate in (8000, 22050, 96000, 192000):
        sf.write(target / f"noise-pcm_16-{rate}.flac", channels_of(made["noise"], 2), rate, format="FLAC", subtype="PCM_16")
    sf.write(target / "empty-pcm_16.flac", np.zeros((0, 2)), 44100, format="FLAC", subtype="PCM_16")
    sf.write(target / "one-frame-pcm_16.flac", channels_of(made["tone"][:1], 2), 44100, format="FLAC", subtype="PCM_16")


WRITERS = {
    "aiff-written": write_aiff_variants,
    "flac-written": write_flac_variants,
}


def write_variants(root: Path) -> list[tuple[str, Path]]:
    """Writes the variants under target/corpus/oracle/<format>-written/; the
    directories written, each named as a dump source."""
    made = signals()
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
    """Writes the dump of every AIFF and FLAC the corpus holds, and of every
    variant written here; how many."""
    written = 0
    sources = []
    for source, pattern in AUDIO_SOURCES:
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
                head = handle.read(12)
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
    parser = argparse.ArgumentParser(description="Dump what libsndfile reads from the corpus's AIFF and FLAC files.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("file", nargs="?", type=Path, help="one file, dumped to stdout")
    args = parser.parse_args(argv)
    if args.file is not None:
        with args.file.open("rb") as handle:
            head = handle.read(12)
        format_name = format_of(args.file, head)
        if format_name is None:
            raise SystemExit(f"{args.file}: neither the name nor the bytes name an AIFF or a FLAC")
        sys.stdout.write(dump(args.file, format_name))
        return 0
    count = write_all(args.dir)
    print(f"{count} dumps written under {args.dir / 'oracle'}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
