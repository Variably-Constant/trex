"""Dump what the mido library reads from a MIDI file, for the events cut's tests.

For each MIDI file the corpus holds, mido (a MIDI library of its own, with
no code in common with TREX) reads every track's messages, and this tool
writes them as one text file the Rust tests compare TREX's own reading
against, event for event and time for time. The dump is written under
target/corpus/oracle/<source>/, apart from the source directories
tools/corpus_manifest.py walks. mido is installed into the test venv:
`pip install mido==1.3.3`.

    python tools/midi_oracle.py                   # every MIDI file the corpus holds
    python tools/midi_oracle.py --dir PATH        # a corpus elsewhere
    python tools/midi_oracle.py path/to/some.mid  # one file, to stdout

Lines are tab-separated:

    file    format=F  tracks=N  division=D
    track   N  name=NAME  events=M
    event   TRACK  TICK  TIME_NS  CLASS  BYTES
    error   MESSAGE                     mido refuses the file

The events come in the order TREX merges them: a format 0 or 1 file's
tracks by tick, the tracks in order at one tick; a format 2 file's tracks
one after another. TRACK counts from 1. TIME_NS is nanoseconds from the
start of the sequence, every tempo event applied from its tick whatever
track holds it, accumulated event by event as TREX accumulates it: the
ticks since the event before times the tempo in microseconds times a
thousand, divided by the division, the division rounded down each step.
CLASS is TREX's name for the message. BYTES is the hex of the message as
a file writes it, the status byte restored where the file ran it on; for a
system exclusive message, the hex of its data with the closing F7 left off.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

from fetch_corpus import SOURCES, default_dir, source_dir

# The corpus sources whose MIDI files are dumped: a source and the glob of
# its files.
MIDI_SOURCES = [
    ("file-type", "fixture/fixture.mid"),
    ("midi-tests", "midi/*.mid"),
    ("mutopia-bwv846", "*.mid"),
    ("mutopia-cherubic", "*.mid"),
    ("mutopia-easter", "*.mid"),
]

# TREX's class for each of mido's message types.
CLASSES = {
    "note_off": "note_off",
    "note_on": "note_on",
    "polytouch": "aftertouch",
    "control_change": "controller",
    "program_change": "program",
    "aftertouch": "pressure",
    "pitchwheel": "bend",
    "sysex": "sysex",
    "quarter_frame": "system_message",
    "songpos": "system_message",
    "song_select": "system_message",
    "tune_request": "system_message",
    "clock": "system_message",
    "start": "system_message",
    "continue": "system_message",
    "stop": "system_message",
    "active_sensing": "system_message",
    "reset": "system_message",
    "sequence_number": "sequence",
    "text": "text_event",
    "copyright": "copyright",
    "track_name": "track_name",
    "instrument_name": "instrument",
    "lyrics": "lyric",
    "marker": "marker",
    "cue_marker": "cue",
    "device_name": "device_name",
    "channel_prefix": "channel_prefix",
    "midi_port": "port",
    "end_of_track": "end_of_track",
    "set_tempo": "tempo",
    "smpte_offset": "smpte_offset",
    "time_signature": "time_signature",
    "key_signature": "key_signature",
    "sequencer_specific": "sequencer",
}

# The meta types mido does not name, by their type byte.
UNKNOWN_META = {0x08: "program_name"}

DEFAULT_TEMPO = 500_000


def class_of(message) -> str:
    """TREX's class for `message`."""
    if message.type == "unknown_meta":
        return UNKNOWN_META.get(message.type_byte, "meta")
    return CLASSES.get(message.type, "meta")


def bytes_of(message) -> str:
    """The message's bytes as the dump writes them."""
    if message.type == "sysex":
        return bytes(message.data).hex()
    return bytes(message.bytes()).hex()


def escaped(text: str) -> str:
    return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n").replace("\r", "\\r")


def dump(path: Path) -> str:
    """The dump of the file at `path`."""
    import mido

    try:
        file = mido.MidiFile(path, clip=False)
    except (OSError, EOFError, ValueError, KeyError, IndexError) as refusal:
        return f"error\t{escaped(f'{type(refusal).__name__}: {refusal}')}\n"
    division = file.ticks_per_beat
    out = [f"file\tformat={file.type}\ttracks={len(file.tracks)}\tdivision={division}"]
    placed = []
    for k, track in enumerate(file.tracks):
        number = k + 1
        tick = 0
        name = ""
        for message in track:
            tick += message.time
            if message.type == "track_name" and not name:
                name = message.name
            sequence = number if file.type == 2 else 0
            placed.append((sequence, tick, number, message))
        out.append(f"track\t{number}\tname={escaped(name)}\tevents={len(track)}")
    placed.sort(key=lambda p: (p[0], p[1]))
    sequence_open = None
    tempo = DEFAULT_TEMPO
    last_tick = 0
    ns = 0
    for sequence, tick, number, message in placed:
        if sequence_open != sequence:
            sequence_open = sequence
            tempo = DEFAULT_TEMPO
            last_tick = 0
            ns = 0
        ns += (tick - last_tick) * tempo * 1000 // max(division, 1)
        last_tick = tick
        out.append(f"event\t{number}\t{tick}\t{ns}\t{class_of(message)}\t{bytes_of(message)}")
        if message.type == "set_tempo":
            tempo = max(message.tempo, 1)
    return "\n".join(out) + "\n"


def write_all(root: Path) -> int:
    """Writes the dump of every corpus MIDI file that is present; how many."""
    written = 0
    for source, pattern in MIDI_SOURCES:
        if source not in SOURCES:
            raise SystemExit(f"{source} is not a corpus source")
        base = source_dir(root, source)
        if not base.is_dir():
            print(f"absent {base}; its oracles are not written", flush=True)
            continue
        for file in sorted(base.glob(pattern)):
            target = root / "oracle" / source / (file.name + ".dump")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(dump(file), encoding="utf-8", newline="\n")
            written += 1
        print(f"oracle {root / 'oracle' / source}: {written} dumps so far", flush=True)
    return written


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Dump what mido reads from each corpus MIDI file.")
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
