"""Dump what cantools reads from each frame of the CAN traces, for the candump lens's and the bits cut's tests.

For each candump log the corpus holds, cantools, which reads a DBC and
decodes frames with no code in common with TREX, reads every signal of every
message the log holds that the database names, and this tool writes the
result as one text file the Rust tests compare TREX's own reading against.
For each integer signal, of one to sixty-four bits, it writes where the
signal's bits are in a frame, counted as the bit cut counts them, its width,
its order, its sign, the multiplexer that selects it where one does, and the
count and SHA-256 of the values cantools gives with its scaling off, each
beside the index of its frame among its message's frames. A float signal
gets a line saying so and no values. The frames of a
message are its data frames, classic or FD, in the log's order; remote and
error frames are left out. A frame shorter than a signal's bits holds no
value of it, as cantools reads a frame cut short. The dump is written under
target/corpus/oracle/<source>/, apart from the source directories
tools/corpus_manifest.py walks. The package is installed into a venv of its
own: `pip install cantools==45.1.2`.

    python tools/can_oracle.py                   # every trace the corpus holds
    python tools/can_oracle.py --dir PATH        # a corpus elsewhere
    python tools/can_oracle.py LOG DBC           # one trace, to stdout

Lines are tab-separated:

    log  id=0x118  name=N  frames=N  selectors=-|M:0,1,2;M2:4  refused=N  oracle=O
    log  id=0x118  signal=S  first=F  width=W  order=low|high  signed=0|1  mux=-|M:1,2  values=N  sha256=HEX  oracle=O
    log  id=0x118  signal=S  width=W  float=1  oracle=O

`id` is the message's frame ID. `selectors` names each multiplexer of the
message and every value of it cantools decodes a frame under, the values
that select a signal and any other a decoded frame holds; cantools refuses
a frame whose multiplexer holds another value, and `refused` counts those
frames, which hold no value of any signal. `first` is the bit of a frame's payload the
signal's first bit is at, counted from the payload's first byte as the bit
cut counts it: each byte's lowest bit first for an Intel signal, `order=low`,
its highest first for a Motorola one, `order=high`, whose first bit is its
highest. `mux` names the multiplexer signal and the values of it that select
the signal, `-` where none does. The SHA-256 is of each value's frame index,
four bytes little-endian, then the value, sixteen bytes little-endian in
two's complement, in frame order, so an unsigned value of sixty-four bits
keeps its top bit. The third form is a float signal, which the bit cut
reads no atom of.
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import lzma
import struct
import sys
from pathlib import Path

import cantools

from fetch_corpus import default_dir, source_dir

ORACLE = f"cantools {cantools.__version__}"

# The traces dumped: a source, a log of it, and the DBC that decodes it.
TRACES = [
    ("kuksa-can", "candump.log", "Model3CAN.dbc"),
    ("kuksa-can", "candump-2021-12-08_151848.log.xz", "Model3CAN.dbc"),
]

# An error frame's ID carries this flag, as candump writes it.
ERROR_FLAG = 0x20000000


def frames_of(path: Path):
    """Each data frame of a candump log, in order: its ID and its payload.
    A remote frame, written `ID#R`, and an error frame are left out; an FD
    frame, written `ID##` and a flags digit, gives its payload after the
    flags."""
    opener = lzma.open if path.suffix == ".xz" else open
    with opener(path, "rt", encoding="ascii") as lines:
        for number, line in enumerate(lines, 1):
            parts = line.split()
            if not parts:
                continue
            if len(parts) < 3 or not parts[0].startswith("("):
                raise SystemExit(f"{path}:{number}: not a candump -l line: {line!r}")
            ident, sep, data = parts[2].partition("#")
            if not sep:
                raise SystemExit(f"{path}:{number}: a frame with no #: {line!r}")
            frame_id = int(ident, 16)
            if frame_id & ERROR_FLAG and len(ident) == 8:
                continue
            if data.startswith("R"):
                continue
            if data.startswith("#"):
                data = data[2:]
            yield frame_id, bytes.fromhex(data.replace(".", ""))


def decoded_or_none(message, data: bytes):
    """The raw values cantools reads from one frame of `message`, or `None`
    where it refuses the frame: a multiplexer holding a value no signal of
    the message is selected by."""
    try:
        return message.decode(data, decode_choices=False, scaling=False, allow_truncated=True, allow_excess=True)
    except cantools.database.errors.DecodeError:
        return None


def first_bit(signal) -> tuple[int, str]:
    """Where a signal's first bit is in a payload as the bit cut counts it,
    and the order its bits are read in."""
    if signal.byte_order == "little_endian":
        return signal.start, "low"
    return (signal.start // 8) * 8 + (7 - signal.start % 8), "high"


def dump(log: Path, dbc: Path, name: str) -> list[str]:
    """The lines for one trace decoded under one DBC."""
    db = cantools.database.load_file(str(dbc), strict=False)
    by_id: dict[int, list[bytes]] = collections.defaultdict(list)
    for frame_id, data in frames_of(log):
        by_id[frame_id].append(data)
    held = [m for m in sorted(db.messages, key=lambda m: m.frame_id) if by_id.get(m.frame_id)]
    print(f"{name}: {sum(len(f) for f in by_id.values())} frames of {len(by_id)} IDs read, {len(held)} messages the DBC names to decode", file=sys.stderr)
    out = []
    for done, message in enumerate(held, 1):
        frames = by_id[message.frame_id]
        print(f"{name}: decoding {message.frame_id:#x} {message.name}, {len(frames)} frames, {len(held) - done} messages after it", file=sys.stderr)
        decoded = [decoded_or_none(message, data) for data in frames]
        # Each multiplexer and every value of it cantools decodes a frame
        # under: the values that select a signal, and any other a decoded
        # frame holds, as the DBC can give the multiplexer a value that
        # selects no signal. A frame whose multiplexer holds another value
        # cantools refuses whole.
        selectors: dict[str, set[int]] = collections.defaultdict(set)
        for signal in message.signals:
            if signal.multiplexer_ids is not None:
                selectors[signal.multiplexer_signal].update(signal.multiplexer_ids)
        for values in decoded:
            for mux in list(selectors):
                if values is not None and mux in values:
                    selectors[mux].add(int(values[mux]))
        shown = ";".join(f"{mux}:{','.join(str(i) for i in sorted(ids))}" for mux, ids in sorted(selectors.items())) or "-"
        refused = sum(values is None for values in decoded)
        out.append(f"{name}\tid={message.frame_id:#x}\tname={message.name}\tframes={len(frames)}\tselectors={shown}\trefused={refused}\toracle={ORACLE}")
        for signal in message.signals:
            if signal.is_float:
                out.append(f"{name}\tid={message.frame_id:#x}\tsignal={signal.name}\twidth={signal.length}\tfloat=1\toracle={ORACLE}")
                continue
            first, order = first_bit(signal)
            mux = "-"
            if signal.multiplexer_ids is not None:
                mux = f"{signal.multiplexer_signal}:{','.join(str(i) for i in signal.multiplexer_ids)}"
            digest = hashlib.sha256()
            count = 0
            for index, values in enumerate(decoded):
                if values is not None and signal.name in values:
                    digest.update(struct.pack("<I", index) + int(values[signal.name]).to_bytes(16, "little", signed=True))
                    count += 1
            out.append(
                f"{name}\tid={message.frame_id:#x}\tsignal={signal.name}\tfirst={first}\twidth={signal.length}\torder={order}"
                f"\tsigned={int(signal.is_signed)}\tmux={mux}\tvalues={count}\tsha256={digest.hexdigest()}\toracle={ORACLE}"
            )
    return out


def write_all(root: Path) -> None:
    """Writes each trace's dump under oracle/<source>/<log>.tsv."""
    for source, log, dbc in TRACES:
        base = source_dir(root, source)
        if not (base / log).is_file():
            raise SystemExit(f"{base / log} is absent; run tools/fetch_corpus.py --only {source} first")
        out = root / "oracle" / base.name / f"{log}.tsv"
        lines = dump(base / log, base / dbc, log)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text("".join(line + "\n" for line in lines), encoding="utf-8")
        print(f"wrote {out}: {len(lines)} lines")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what cantools reads from each frame of the CAN traces.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("files", nargs="*", type=Path, help="a log and its DBC, dumped to stdout")
    args = parser.parse_args(argv)
    if args.files:
        if len(args.files) != 2:
            raise SystemExit("give a log and its DBC")
        for line in dump(args.files[0], args.files[1], args.files[0].name):
            print(line)
        return 0
    write_all(args.dir)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
