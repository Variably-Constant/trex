"""Dump what ffmpeg's demuxers read from each MP3, Matroska, WebM, AVI, FLV, MPEG transport stream, MP4 and Ogg file, for the container detectors' and walks' tests.

For each such file the corpus holds, PyAV, which wraps ffmpeg's libavformat
and has no code in common with TREX, opens the container, and this tool
writes one text file the Rust tests compare TREX against: the duration, the
stream count, the first video stream's codec, picture size and frame rate,
and the first audio stream's codec, sample rate and channels, under the
names TREX's video and audio categories give them, or the error PyAV gives;
and, for a container TREX walks, one line a stream, with the stream's
packets written beside the dump in the standalone form TREX's walk gives: an
H.264 or HEVC stream through ffmpeg's h264_mp4toannexb or hevc_mp4toannexb
filter, an AAC stream through its adts muxer, any other as its packets one
after another. The dump is written under target/corpus/oracle/<source>/,
apart from the source directories tools/corpus_manifest.py walks. The
package is installed into the test venv: `pip install av==19.0.1`.

    python tools/container_oracle.py                   # every container the corpus holds
    python tools/container_oracle.py --dir PATH        # a corpus elsewhere
    python tools/container_oracle.py path/to/some.mkv  # one file, to stdout

Lines are tab-separated:

    file    format=F  demuxer=D  duration=S  streams=N  encoding=C  width=W  height=H  frame_rate=R  audio_encoding=C  sample_rate=R  channels=N  oracle=O
    member  NAME  codec=C  bytes=N  sha256=HEX  file=PATH
    file    format=F  error=MESSAGE  oracle=O

F is the format TREX names the file by its extension: mp3, mp2, mkv, webm,
avi, flv, mpegts, mp4 or ogg; D is libavformat's demuxer name. A field the
container does not give is left out. A member line names a stream as TREX's
walk names it, `video`, `audio`, `audio-2`, `subtitle`: its kind and its
place among the streams of that kind; C is the codec's canonical name and
PATH, relative to the dump's directory, holds the stream's bytes. A dump
written to stdout has no PATH and writes no bytes. An error line says the
demuxer refuses the file, with its message.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import sys
from fractions import Fraction
from pathlib import Path

import av
import av.bitstream

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose containers are dumped: a source and the glob of
# its files; the ones whose extension names a format are dumped.
CONTAINER_SOURCES = [
    ("file-type", "fixture/*"),
    ("small", "*"),
]

EXTENSIONS = {
    "mp3": "mp3",
    "mp2": "mp2",
    "mpa": "mp2",
    "mkv": "mkv",
    "mka": "mkv",
    "webm": "webm",
    "avi": "avi",
    "flv": "flv",
    "ts": "mpegts",
    "mts": "mpegts",
    "m2ts": "mpegts",
    "m2t": "mpegts",
    "mp4": "mp4",
    "m4v": "mp4",
    "m4a": "mp4",
    "m4b": "mp4",
    "m4p": "mp4",
    "mov": "mp4",
    "3gp": "mp4",
    "3g2": "mp4",
    "f4v": "mp4",
    "ogg": "ogg",
    "oga": "ogg",
    "ogv": "ogg",
    "opus": "ogg",
    "spx": "ogg",
    "ogm": "ogg",
    "ogx": "ogg",
}

# The formats whose streams TREX's walk hands over as members.
WALKED = {"mkv", "webm", "avi", "flv", "mpegts", "mp4", "ogg"}

# The stream kinds TREX's walk names members by; a data or attachment stream
# is no member ffmpeg and TREX agree on.
KINDS = ("video", "audio", "subtitle")

versions = av.library_versions
ORACLE = f"PyAV {av.__version__}/libavformat {'.'.join(str(v) for v in versions['libavformat'])}"


class Sink(io.BytesIO):
    """A buffer a muxer writes into and may close, which keeps its bytes."""

    def close(self) -> None:
        """Keeps the buffer open; `release` closes it."""

    def release(self) -> bytes:
        """The bytes written, the buffer closed."""
        data = self.getvalue()
        io.BytesIO.close(self)
        return data


def format_of(path: Path) -> str | None:
    """The format `path` names by its extension; None where it names none."""
    extension = path.name.rsplit(".", 1)[1].lower() if "." in path.name else ""
    return EXTENSIONS.get(extension)


def number(value: float) -> str:
    """A number as a detect line writes one: three decimals, trailing zeros
    and a trailing point dropped."""
    text = f"{value:.3f}".rstrip("0").rstrip(".")
    return text if text not in ("", "-0") else "0"


def standalone(stream, packets: list) -> bytes:
    """The packets of `stream` as one standalone stream: Annex B for H.264
    and HEVC through ffmpeg's bitstream filter, ADTS for AAC through its
    muxer, the packets one after another otherwise."""
    codec = stream.codec_context.codec.canonical_name
    if codec in ("h264", "hevc"):
        bsf = av.bitstream.BitStreamFilterContext(f"{codec}_mp4toannexb", stream)
        out = []
        for packet in packets:
            out.extend(bsf.filter(packet))
        out.extend(bsf.filter(None))
        return b"".join(bytes(p) for p in out)
    if codec == "aac":
        sink = Sink()
        with av.open(sink, "w", format="adts") as muxer:
            target = muxer.add_stream_from_template(stream)
            for packet in packets:
                packet.stream = target
                muxer.mux(packet)
        return sink.release()
    return b"".join(bytes(p) for p in packets)


def member_lines(container, members_dir: Path | None) -> list[str]:
    """One line a video, audio or subtitle stream, named as TREX's walk names
    it, with the stream's standalone bytes written under `members_dir` where
    one is given. The container is opened for the walk's reading: every
    sample the tables list, an MP4's edit lists not applied."""
    packets: dict[int, list] = {s.index: [] for s in container.streams}
    for packet in container.demux():
        if packet.size <= 0:
            continue
        packets[packet.stream.index].append(packet)
    counts = dict.fromkeys(KINDS, 0)
    lines = []
    for stream in container.streams:
        kind = stream.type
        if kind not in KINDS or stream.codec_context is None:
            continue
        name = kind if counts[kind] == 0 else f"{kind}-{counts[kind] + 1}"
        counts[kind] += 1
        data = standalone(stream, packets[stream.index])
        fields = [f"codec={stream.codec_context.codec.canonical_name}", f"bytes={len(data)}", f"sha256={hashlib.sha256(data).hexdigest()}"]
        if members_dir is not None:
            members_dir.mkdir(parents=True, exist_ok=True)
            (members_dir / f"{name}.bin").write_bytes(data)
            fields.append(f"file={members_dir.name}/{name}.bin")
        lines.append("member\t" + name + "\t" + "\t".join(fields) + "\n")
    return lines


def dump(path: Path, format_name: str, members_dir: Path | None = None) -> str:
    """The dump of one file: its file line and, for a walked container, its
    member lines."""
    try:
        with av.open(str(path)) as container:
            fields = [f"format={format_name}", f"demuxer={container.format.name}"]
            if container.duration is not None:
                fields.append(f"duration={number(container.duration / 1_000_000)}")
            fields.append(f"streams={len(container.streams)}")
            # An MP3's ID3 tag may carry a picture, which libavformat gives as
            # a video stream; the stream TREX names is the audio.
            video = None if format_name in ("mp3", "mp2") else next((s for s in container.streams if s.type == "video"), None)
            audio = next((s for s in container.streams if s.type == "audio"), None)
            if video is not None:
                fields.append(f"encoding={video.codec_context.codec.canonical_name}")
                if video.width:
                    fields.append(f"width={video.width}")
                if video.height:
                    fields.append(f"height={video.height}")
                rate = video.average_rate
                if rate:
                    fields.append(f"frame_rate={number(float(Fraction(rate)))}")
            elif audio is not None:
                fields.append(f"encoding={audio.codec_context.codec.canonical_name}")
            if audio is not None:
                if video is not None:
                    fields.append(f"audio_encoding={audio.codec_context.codec.canonical_name}")
                if audio.sample_rate:
                    fields.append(f"sample_rate={audio.sample_rate}")
                layout = audio.codec_context.layout
                if layout is not None:
                    fields.append(f"channels={layout.nb_channels}")
        members = []
        if format_name in WALKED:
            # The walk hands over every sample the tables list; an MP4's edit
            # lists, which say what of them plays, are not applied to it.
            options = {"ignore_editlist": "1"} if format_name == "mp4" else {}
            with av.open(str(path), options=options) as walked:
                members = member_lines(walked, members_dir)
    except Exception as refused:  # noqa: BLE001 - the demuxer's refusal, whatever its class, is the oracle's answer
        message = str(refused).replace("\t", " ").replace("\n", " ")
        fields = [f"format={format_name}", f"error={message}"]
        members = []
    return "file\t" + "\t".join(fields) + f"\toracle={ORACLE}\n" + "".join(members)


def write_all(root: Path) -> int:
    """Writes the dump of every container the corpus holds; how many."""
    written = 0
    for source, pattern in CONTAINER_SOURCES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
        base = source_dir(root, source)
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        files = [(file, format_of(file)) for file in sorted(base.glob(pattern)) if file.is_file()]
        files = [(file, name) for file, name in files if name is not None]
        for k, (file, format_name) in enumerate(files, 1):
            stem = file.relative_to(base).as_posix().replace("/", "__")
            target = root / "oracle" / source / (stem + ".dump")
            target.parent.mkdir(parents=True, exist_ok=True)
            members_dir = target.parent / (stem + ".members") if format_name in WALKED else None
            target.write_text(dump(file, format_name, members_dir), encoding="utf-8", newline="\n")
            written += 1
            print(f"  {source}: dumped {file.name}, {len(files) - k} to go", flush=True)
        print(f"oracle {root / 'oracle' / source}: {written} dumps so far", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what ffmpeg's demuxers read from the corpus's containers.")
    parser.add_argument("--dir", type=Path, default=default_dir(), help="where the corpus lives (default target/corpus)")
    parser.add_argument("file", nargs="?", type=Path, help="one file, dumped to stdout")
    args = parser.parse_args(argv)
    if args.file is not None:
        format_name = format_of(args.file)
        if format_name is None:
            raise SystemExit(f"{args.file}: the name does not end in an extension this tool dumps")
        sys.stdout.write(dump(args.file, format_name))
        return 0
    count = write_all(args.dir)
    print(f"{count} dumps written under {args.dir / 'oracle'}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
