"""Write the time line's made fixtures, and dump the times ffmpeg's demuxers, libsndfile and Python's datetime read from them and from the corpus's timed files, for the time line's tests.

The corpus's timed files are the MP4, QuickTime, 3GP, Matroska, WebM and
WebVTT files of the file-type and small sources, and the logs of one Hadoop
job in the loghub-hadoop source. PyAV, which wraps ffmpeg's libavformat and
has no code in common with TREX, demuxes each media and subtitle file and
gives every packet's times in its stream's time base, an exact fraction of a
second. An MP4 is demuxed twice: as it plays, its edit lists applied, and as
its tables list the samples, its edit lists left out, which is what TREX's
walk reads. Python's datetime reads the stamp each log line opens with, in
nanoseconds since the epoch, with integers alone so nothing rounds. Each
file's dump is written under target/corpus/oracle/time/<source>/, named as
the other oracles name theirs and apart from their dumps of the same files.

The made fixtures are written under target/corpus/oracle/time-written/, a
dump beside each, from one seed, so a second run writes the same times:

- timecut.wav, 60 seconds of 16-bit mono at 44,100 Hz: bursts of three tones
  and a little noise between silences of exact zeros. timecut-stereo.wav, 20
  seconds of 24-bit stereo at 48,000 Hz, made the same way. soundfile reads
  the samples (libsndfile, no code in common with TREX), and the dump lists
  the silent runs by the rule the samples cut states: a frame whose every
  sample is within -60 dBFS of zero, in runs of 25 ms or more, rounded up to
  whole frames.
- timecut.vtt, timecut.srt and timecut.ass: a cue for each burst of
  timecut.wav, inside it, and for nine in ten of the silences of 0.4 seconds
  or more, inside them, each time on a 10 ms step so the three forms write
  the same times. The dump lists each cue with its kind, speech or silent:
  the answer a join of cues during silences has, apart from the code that
  joins them.
- timecut-shifted.vtt: the same cues 1.3 seconds later, for the offset that
  lines them up with the audio again.
- timecut.mp4 and timecut.mkv: a 64x48 picture at 24000/1001 frames a second
  with B-frames, timecut.wav as AAC, and the cues as a mov_text or a SubRip
  track. timecut-delayed.mp4: the same with the audio starting 0.5 seconds
  after the picture. ffmpeg on the PATH writes them; version 9.0.1 wrote the
  ones the tests were checked against.
- timecut-zoned.log and timecut-zoneless.log: one line a stamp at the same
  instants, written with a zone of +02:00 and with none in the local time of
  that zone; the dump of the second reads its stamps at +02:00.

The packages are installed into the test venv: `pip install av==19.0.1
soundfile==0.14.0 numpy`.

    python tools/time_oracle.py                   # every fixture and dump
    python tools/time_oracle.py --dir PATH        # a corpus elsewhere
    python tools/time_oracle.py path/to/some.mkv  # one file's dump, to stdout

Lines are tab-separated:

    file    format=F  [streams=N | rate=R  channels=C  bits=B  frames=N | zone=Z]  oracle=O
    stream  INDEX  kind=K  codec=C  base=NUM/DEN
    packet  INDEX  RAW  PTS  DTS  DURATION
    run     START  END
    cue     INDEX  START  END  KIND
    stamp   LINE  NANOS
    file    format=F  error=MESSAGE  oracle=O

F is mp4, mkv, webm, vtt, srt, ass, wav or log. A packet line gives its
stream's index, 1 where the edit lists are left out and 0 as the file plays,
and its pts, dts and duration in the stream's base; a time the demuxer gives
none for is left empty, and a duration it gives none for is 0. A run line
gives a silent run's first frame and the frame after its last. A cue line
gives a made cue's place among the cues, its start and end in milliseconds
and its kind. A stamp line gives a log line's number, counted from 1, and
its stamp; Z is the offset a stamp with no zone is read at. An error line
says the reader refuses the file, with its message.
"""

from __future__ import annotations

import argparse
import datetime as dt
import math
import re
import subprocess
import sys
from fractions import Fraction
from pathlib import Path

import av
import numpy as np
import soundfile as sf

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose timed files are dumped: a source and the glob of
# its files; the ones whose extension names a format here are dumped.
TIME_SOURCES = [
    ("file-type", "fixture/*"),
    ("small", "*"),
    ("loghub-hadoop", "application_1445175094696_0003/*.log"),
]

EXTENSIONS = {
    "mp4": "mp4",
    "m4v": "mp4",
    "m4a": "mp4",
    "mov": "mp4",
    "3gp": "mp4",
    "3g2": "mp4",
    "mkv": "mkv",
    "mka": "mkv",
    "webm": "webm",
    "vtt": "vtt",
    "srt": "srt",
    "ass": "ass",
    "wav": "wav",
    "log": "log",
}

versions = av.library_versions
PYAV = f"PyAV {av.__version__}/libavformat {'.'.join(str(v) for v in versions['libavformat'])}"
SOUNDFILE = f"soundfile {sf.__version__}/libsndfile {sf.__libsndfile_version__}"
DATETIME = f"Python {sys.version_info.major}.{sys.version_info.minor} datetime"

SEED = 471
EPOCH = dt.datetime(1970, 1, 1, tzinfo=dt.timezone.utc)
UTC = dt.timezone.utc
LOCAL = dt.timezone(dt.timedelta(hours=2))

# The silence rule the samples cut states: every sample of a frame within
# -60 dBFS of zero, in runs of 25 ms or more.
SILENCE_DBFS = -60
SILENCE_RUN = Fraction(1, 40)

# The stamp a log line opens with: a date, a time to the millisecond after a
# point or a comma, and a zone where the line writes one.
STAMP = re.compile(rb"^(\d{4})-(\d{2})-(\d{2})[ T](\d{2}):(\d{2}):(\d{2})[.,](\d{3})(Z|[+-]\d{2}:\d{2})?")

BITS = {"PCM_16": 16, "PCM_24": 24, "PCM_32": 32}


def format_of(path: Path) -> str | None:
    """The format `path` names by its extension; None where it names none."""
    extension = path.name.rsplit(".", 1)[1].lower() if "." in path.name else ""
    return EXTENSIONS.get(extension)


def media_lines(path: Path, format_name: str) -> list[str]:
    """The stream lines of a media or subtitle file, and its packet lines as
    it plays and, for an MP4, as its tables list the samples."""
    lines = []
    for raw in [0, 1] if format_name == "mp4" else [0]:
        options = {"ignore_editlist": "1"} if raw else {}
        with av.open(str(path), options=options) as container:
            if raw == 0:
                for stream in container.streams:
                    codec = stream.codec_context.codec.canonical_name if stream.codec_context is not None else "none"
                    base = Fraction(stream.time_base)
                    lines.append(f"stream\t{stream.index}\tkind={stream.type}\tcodec={codec}\tbase={base.numerator}/{base.denominator}\n")
            for packet in container.demux():
                if packet.size <= 0:
                    continue
                pts = "" if packet.pts is None else str(packet.pts)
                dts = "" if packet.dts is None else str(packet.dts)
                lines.append(f"packet\t{packet.stream.index}\t{raw}\t{pts}\t{dts}\t{packet.duration or 0}\n")
    return lines


def wav_fields_and_runs(path: Path) -> tuple[list[str], list[str]]:
    """The layout fields of a WAV file and its silent run lines."""
    info = sf.info(str(path))
    bits = BITS.get(info.subtype)
    if bits is None:
        raise ValueError(f"a {info.subtype} WAV, which this oracle reads no silences of")
    samples, rate = sf.read(str(path), dtype="int32", always_2d=True)
    values = samples.astype(np.int64) >> (32 - bits)
    floor = 2 ** (bits - 1) * 10 ** (SILENCE_DBFS / 20)
    silent = np.all(np.abs(values) <= floor, axis=1)
    least = math.ceil(SILENCE_RUN * rate)
    edges = np.flatnonzero(np.diff(np.concatenate(([0], silent.astype(np.int8), [0]))))
    runs = [f"run\t{start}\t{end}\n" for start, end in zip(edges[::2], edges[1::2]) if end - start >= least]
    fields = [f"rate={rate}", f"channels={samples.shape[1]}", f"bits={bits}", f"frames={samples.shape[0]}"]
    return fields, runs


def stamp_lines(path: Path, zone: dt.timezone) -> list[str]:
    """One line a log line that opens with a stamp: its number and the stamp
    in nanoseconds since the epoch, a stamp with no zone read at `zone`."""
    lines = []
    for number, line in enumerate(path.read_bytes().split(b"\n"), 1):
        match = STAMP.match(line)
        if match is None:
            continue
        year, month, day, hour, minute, second, millis = (int(g) for g in match.groups()[:7])
        written = match.group(8)
        if written is None:
            tz = zone
        elif written == b"Z":
            tz = UTC
        else:
            sign = -1 if written.startswith(b"-") else 1
            tz = dt.timezone(sign * dt.timedelta(hours=int(written[1:3]), minutes=int(written[4:6])))
        delta = dt.datetime(year, month, day, hour, minute, second, tzinfo=tz) - EPOCH
        nanos = (delta.days * 86_400 + delta.seconds) * 1_000_000_000 + millis * 1_000_000
        lines.append(f"stamp\t{number}\t{nanos}\n")
    return lines


def zone_text(zone: dt.timezone) -> str:
    """An offset as +HH:MM."""
    minutes = int(zone.utcoffset(None).total_seconds()) // 60
    sign = "-" if minutes < 0 else "+"
    return f"{sign}{abs(minutes) // 60:02}:{abs(minutes) % 60:02}"


def dump(path: Path, format_name: str, zone: dt.timezone = UTC, cues: list[tuple[int, int, str]] | None = None) -> str:
    """The dump of one file: its file line and the lines its reader gives,
    and the made cues where they are given."""
    oracle = {"wav": SOUNDFILE, "log": DATETIME}.get(format_name, PYAV)
    try:
        if format_name == "wav":
            fields, lines = wav_fields_and_runs(path)
        elif format_name == "log":
            fields, lines = [f"zone={zone_text(zone)}"], stamp_lines(path, zone)
        else:
            lines = media_lines(path, format_name)
            fields = [f"streams={sum(1 for line in lines if line.startswith('stream'))}"]
    except Exception as refused:  # noqa: BLE001 - the reader's refusal, whatever its class, is the oracle's answer
        message = str(refused).replace("\t", " ").replace("\n", " ")
        return f"file\tformat={format_name}\terror={message}\toracle={oracle}\n"
    made = [f"cue\t{k}\t{start}\t{end}\t{kind}\n" for k, (start, end, kind) in enumerate(cues or [])]
    return f"file\tformat={format_name}\t" + "\t".join(fields) + f"\toracle={oracle}\n" + "".join(lines) + "".join(made)


def step_ms(seconds: float, up: bool) -> int:
    """`seconds` as milliseconds on a 10 ms step, rounded up or down."""
    steps = seconds * 100
    return 10 * (math.ceil(steps - 1e-9) if up else math.floor(steps + 1e-9))


def signal(rng: np.random.Generator, seconds: int, rate: int, channels: int) -> tuple[np.ndarray, list[tuple[int, int, str, str]]]:
    """Bursts and silences, `seconds` long at `rate`, and a cue for each burst
    and for nine in ten of the silences of 0.4 seconds or more: (start, end,
    text, kind), in milliseconds."""
    total = rate * seconds
    audio = np.zeros((total, channels), dtype=np.float64)
    cues: list[tuple[int, int, str, str]] = []
    at = rate // 2
    bursts = 0
    silent = 0
    while True:
        length = int(rng.uniform(0.6, 4.0) * rate)
        if at + length >= total:
            break
        t = np.arange(length) / rate
        for channel in range(channels):
            tones = sum(np.sin(2 * np.pi * rng.uniform(150, min(3000, rate / 3)) * t + rng.uniform(0, 2 * np.pi)) for _ in range(3))
            audio[at : at + length, channel] = 0.08 * tones + rng.uniform(-0.03, 0.03, length)
        cues.append((step_ms(at / rate + rng.uniform(0, 0.15), True), step_ms((at + length) / rate - rng.uniform(0, 0.15), False), f"line {bursts}", "speech"))
        bursts += 1
        at += length
        gap = int(rng.uniform(0.12, 1.6) * rate)
        if gap >= int(0.4 * rate) and rng.uniform() < 0.9 and at + gap < total:
            cues.append((step_ms(at / rate + 0.05, True), step_ms((at + gap) / rate - 0.05, False), f"[silence {silent}]", "silent"))
            silent += 1
        at += gap
    return audio, cues


def stamp_text(ms: int, mark: str, hour_width: int) -> str:
    """A cue time of `ms` milliseconds: hours, minutes, seconds and the
    fraction after `mark`, in milliseconds, or in hundredths for a one-digit
    hour as ASS writes it."""
    hours, rest = divmod(ms, 3_600_000)
    minutes, rest = divmod(rest, 60_000)
    seconds, rest = divmod(rest, 1000)
    if hour_width == 1:
        return f"{hours}:{minutes:02}:{seconds:02}{mark}{rest // 10:02}"
    return f"{hours:02}:{minutes:02}:{seconds:02}{mark}{rest:03}"


def cue_files(out: Path, cues: list[tuple[int, int, str, str]]) -> dict[str, list[tuple[int, int, str]]]:
    """Writes the cues as WebVTT, SubRip and ASS, and the WebVTT moved 1.3
    seconds later; each file's name and its cues' truth."""
    vtt = ["WEBVTT", ""]
    srt = []
    ass = [
        "[Script Info]",
        "ScriptType: v4.00+",
        "PlayResX: 64",
        "PlayResY: 48",
        "",
        "[Events]",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text",
    ]
    shifted = ["WEBVTT", ""]
    for k, (start, end, text, _kind) in enumerate(cues):
        vtt += [str(k + 1), f"{stamp_text(start, '.', 2)} --> {stamp_text(end, '.', 2)}", text, ""]
        srt += [str(k + 1), f"{stamp_text(start, ',', 2)} --> {stamp_text(end, ',', 2)}", text, ""]
        ass.append(f"Dialogue: 0,{stamp_text(start, '.', 1)},{stamp_text(end, '.', 1)},Default,,0,0,0,,{text}")
        shifted += [str(k + 1), f"{stamp_text(start + 1300, '.', 2)} --> {stamp_text(end + 1300, '.', 2)}", text, ""]
    (out / "timecut.vtt").write_text("\n".join(vtt), encoding="utf-8", newline="\n")
    (out / "timecut.srt").write_text("\n".join(srt), encoding="utf-8", newline="\n")
    (out / "timecut.ass").write_text("\n".join(ass) + "\n", encoding="utf-8", newline="\n")
    (out / "timecut-shifted.vtt").write_text("\n".join(shifted), encoding="utf-8", newline="\n")
    truth = [(start, end, kind) for start, end, _text, kind in cues]
    moved = [(start + 1300, end + 1300, kind) for start, end, kind in truth]
    return {"timecut.vtt": truth, "timecut.srt": truth, "timecut.ass": truth, "timecut-shifted.vtt": moved}


def media_files(out: Path) -> list[str]:
    """Writes the MP4 and Matroska files with ffmpeg; their names."""
    picture = ["-f", "lavfi", "-i", "testsrc2=size=64x48:rate=24000/1001:duration=60"]
    made = []
    for name, subtitle, delay in (("timecut.mp4", "mov_text", None), ("timecut.mkv", "srt", None), ("timecut-delayed.mp4", "mov_text", "0.5")):
        audio = ["-itsoffset", delay, "-i", str(out / "timecut.wav")] if delay else ["-i", str(out / "timecut.wav")]
        command = [
            "ffmpeg", "-hide_banner", "-loglevel", "error", "-y", *picture, *audio, "-i", str(out / "timecut.srt"),
            "-map", "0:v", "-map", "1:a", "-map", "2:s", "-c:v", "libx264", "-preset", "ultrafast", "-bf", "3", "-g", "48",
            "-c:a", "aac", "-b:a", "64k", "-c:s", subtitle, "-t", "60", "-threads", "1", str(out / name),
        ]
        done = subprocess.run(command, capture_output=True, text=True, check=False)
        if done.returncode != 0:
            raise SystemExit(f"ffmpeg could not write {name}, status {done.returncode}: {done.stderr}")
        made.append(name)
    return made


def log_files(out: Path, rng: np.random.Generator) -> None:
    """Writes the same instants as a log whose stamps write a zone of +02:00
    and as one whose stamps write the local time of that zone and no zone."""
    at = dt.datetime(2026, 9, 15, 8, 0, 0, tzinfo=UTC)
    zoned = []
    zoneless = []
    for k in range(400):
        at += dt.timedelta(milliseconds=int(rng.integers(1, 4000)))
        local = at.astimezone(LOCAL)
        millis = local.microsecond // 1000
        zoned.append(f"{local:%Y-%m-%dT%H:%M:%S}.{millis:03}+02:00 INFO worker {k % 7} step {k}")
        zoneless.append(f"{local:%Y-%m-%d %H:%M:%S},{millis:03} INFO worker {k % 7} step {k}")
    (out / "timecut-zoned.log").write_text("\n".join(zoned) + "\n", encoding="utf-8", newline="\n")
    (out / "timecut-zoneless.log").write_text("\n".join(zoneless) + "\n", encoding="utf-8", newline="\n")


def write_made(root: Path) -> int:
    """Writes the made fixtures and their dumps; how many dumps."""
    out = root / "oracle" / "time-written"
    out.mkdir(parents=True, exist_ok=True)
    rng = np.random.default_rng(SEED)
    audio, cues = signal(rng, 60, 44_100, 1)
    sf.write(str(out / "timecut.wav"), audio, 44_100, subtype="PCM_16")
    stereo, _stereo_cues = signal(rng, 20, 48_000, 2)
    sf.write(str(out / "timecut-stereo.wav"), stereo, 48_000, subtype="PCM_24")
    truths = cue_files(out, cues)
    names = ["timecut.wav", "timecut-stereo.wav", *truths, *media_files(out)]
    log_files(out, rng)
    written = 0
    for name in [*names, "timecut-zoned.log", "timecut-zoneless.log"]:
        path = out / name
        zone = LOCAL if name == "timecut-zoneless.log" else UTC
        (out / (name + ".dump")).write_text(dump(path, format_of(path), zone, truths.get(name)), encoding="utf-8", newline="\n")
        written += 1
        print(f"  time-written: dumped {name}", flush=True)
    return written


def write_all(root: Path) -> int:
    """Writes the made fixtures and the dump of every timed file the corpus
    holds; how many dumps."""
    written = write_made(root)
    for source, pattern in TIME_SOURCES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
        base = source_dir(root, source)
        if not base.is_dir():
            print(f"absent {base}; its time oracle is not written", flush=True)
            continue
        files = [(file, format_of(file)) for file in sorted(base.glob(pattern)) if file.is_file()]
        files = [(file, name) for file, name in files if name is not None and name not in ("wav",)]
        for k, (file, format_name) in enumerate(files, 1):
            stem = file.relative_to(base).as_posix().replace("/", "__")
            target = root / "oracle" / "time" / source / (stem + ".dump")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(file, format_name), encoding="utf-8", newline="\n")
            written += 1
            print(f"  {source}: dumped {file.name}, {len(files) - k} to go", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Write the time line's fixtures and dump the times of the corpus's timed files.")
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
