---
title: Music
linkTitle: Music
weight: 8
---

A MIDI file has the notes of a piece of music, and not its sound. TREX reads it as notes, chords, beats and measures.
The example file `song.mid` has four measures of the Ode to Joy: the melody in track 2, and the chords in track 3. This
example lists the melody:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens --super song.mid | trex 'note .*track=2' | head -5
[139..148] note E4 pitch=64 velocity=100 duration=480 seconds=0.500s channel=0 track=2 tick=0 time=0.000s
[213..227] note E4 pitch=64 velocity=100 duration=480 seconds=0.500s channel=0 track=2 tick=480 time=0.500s
[242..256] note F4 pitch=65 velocity=100 duration=480 seconds=0.500s channel=0 track=2 tick=960 time=1.000s
[271..285] note G4 pitch=67 velocity=100 duration=480 seconds=0.500s channel=0 track=2 tick=1440 time=1.500s
[300..314] note G4 pitch=67 velocity=100 duration=480 seconds=0.500s channel=0 track=2 tick=1920 time=2.000s
$ trex tokens --super song.mid | trex chord
[139..198] chord notes=4 low=C3 high=E4 span=16 tick=0 time=0.000s track=2
[300..398] chord notes=4 low=G2 high=G4 span=24 tick=1920 time=2.000s track=2
[500..598] chord notes=4 low=C3 high=C4 span=12 tick=3840 time=4.000s track=2
[700..798] chord notes=4 low=G2 high=E4 span=21 tick=5760 time=6.000s track=2
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::lens::{parse, read};

let bytes = std::fs::read("tests/documented/song.mid").expect("the song");
let song = read(&bytes, &parse("midi events").expect("a lens")).expect("a MIDI file");
let count = |pattern: &str| {
    let pattern = trex::parse(pattern).expect("a pattern");
    scan_reading(&pattern, &song).expect("a pattern for music").len()
};
assert_eq!(count(r"\{note}{track=2}"), 15);
assert_eq!(count(r"\{note}{track=2,note=G4}"), 2);
assert_eq!(count(r"\{chord}{notes>=3}"), 4);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> song = trex.tokens(path="song.mid")
>>> " ".join(t.value for t in song if t.kind == "note_on" and t.fields["track"] == 2)
'E4 E4 F4 G4 G4 F4 E4 D4 C4 C4 D4 E4 E4 D4 D4'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $song = Get-TrexToken -Path ./song.mid
PS> ($song | Where-Object { $_.Kind -eq 'note_on' -and $_.Fields.track -eq 2 }).Value -join ' '
E4 E4 F4 G4 G4 F4 E4 D4 C4 C4 D4 E4 E4 D4 D4
```
{{< /tab >}}
{{< /tabs >}}

The name of a note has its octave, and `C4` is middle C. The patterns below run in Rust. For the other tools, see
[Which tools use these patterns](../#which-tools-use-these-patterns).

## Notes

| Pattern | What it matches | In this song |
|---|---|---|
| `\{note}{note=G4}` | A note with this name. | Two notes. |
| `\{note}{pitch>=60}` | A note from middle C upward. The numbers are 0 to 127, and `C4` is 60. | The 15 notes of the melody. |
| `\{note}{track=2,seconds>=1s}` | A long note in one track. | The last note of the melody. |
| `\{note}{velocity>90}` | A loud note, from 0 to 127. | The melody. |
| `\{note}{time>=4s,time<6s}` | Notes between second 4 and second 6. | The seven notes of measure 3. |

## Chords, beats and measures

| Pattern | What it matches | In this song |
|---|---|---|
| `\{chord}{notes>=3}` | Notes that start at the same moment. | Four chords. |
| `\{chord}{low=48}` | A chord whose lowest note is `C3`. | The first and the third chord. |
| `\{chord}{span=16}` | A chord with 16 half tones between its lowest and its highest note. | The first chord. |
| `\{beat}{number=1,notes>=3}` | The first beat of a measure, if it has three or more notes. | All four measures. |
| `\{measure}{number=2}` | A whole measure. They are counted from 1. | Measure 2. |
| `@super:measure{number=3} \{note}` | Each note of a measure. | Seven notes. |

## Settings and texts

| Pattern | What it matches | In this song |
|---|---|---|
| `\{tempo}{bpm>=100}` | The speed, in beats for each minute. | 120 |
| `\{time_signature}{=4/4}` | The time signature. | One. |
| `\{key_signature}{=C major}` | The key. | One. |
| `\{program}{=73}` | The instrument, by its number from 0. 73 is a flute. | The melody. |
| `\{track_name}{=Melody}` | The name of a track. | Track 2. |
| `"Joy"` | A word in any text of the file. | In the name of track 1. |
| `\{lyric}{:Glo*}` | Words of the song. | None. |
| `\{marker}`, `\{cue}`, `\{copyright}`, `\{instrument}`, `\{program_name}`, `\{device_name}`, `\{text_event}` | Other texts, by their purpose. | None. |

## Conditions

Notes, chords, beats and measures are supertokens, which are groups of tokens. They have these conditions:

| Supertoken | Conditions |
|---|---|
| `note` | `note`, `pitch`, `velocity`, `seconds`, `duration`, `channel` |
| `chord` | `notes`, `low`, `high`, `span` |
| `beat` | `number`, `measure`, `notes`, `events`, `ticks`, `seconds` |
| `measure` | `number`, `notes`, `events`, `numerator`, `denominator`, `bpm`, `ticks`, `seconds` |
| All of them | `tick` and `time` for the start. |

`duration`, `tick` and `ticks` count the small time steps of the file. This song has 480 of them in a quarter note.

## Every message

A MIDI file is a list of messages, and each one is a token:

| Pattern | What it matches |
|---|---|
| `\{note_on}`, `\{note_off}` | The start and the end of a note. |
| `\{controller}{controller=7,value<32}` | A change of a controller. 7 is the volume. |
| `\{bend}{<0}` | A change of the pitch wheel. 0 is its middle. |
| `\{pressure}`, `\{aftertouch}` | The pressure on a key after the start of the note. |
| `\{sysex}`, `\{sequencer}`, `\{meta}` | Data for one device or program, and other messages. |
| `\{end_of_track}` | The end of a track. |
| `\{sequence}{=2}`, `\{port}`, `\{channel_prefix}`, `\{smpte_offset}{hour=1}` | Settings for programs and studio equipment. |
| `\{system_message}`, `\{invalid}` | A message that a file should not have, and bytes that are not a message. |
| `\{event}{track=2,delta=0}` | Any message, by its `track`, `tick`, `time`, or `delta`, the steps since the message before it. |

## One track

The messages of all tracks are in the order of their time, so another track can have a message between two notes of a
melody. The path `song.mid/2` or `song.mid/Melody` reads one track. This example finds `E4` and then `F4` in it:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex tokens song.mid/Melody | trex note_on | head -4
[75..84] note_on E4 track=2 channel=0 pitch=64 velocity=100 tick=0 time=0.000s
[99..113] note_on E4 track=2 channel=0 pitch=64 velocity=100 tick=480 time=0.500s
[128..142] note_on F4 track=2 channel=0 pitch=65 velocity=100 tick=960 time=1.000s
[157..171] note_on G4 track=2 channel=0 pitch=67 velocity=100 tick=1440 time=1.500s
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::engine::scan_reading;
use trex::files::{Source, WalkOptions, collect};
use trex::lens::{parse, read_member};

let path = "tests/documented/song.mid/Melody".to_string();
let (files, _) = collect(&[path], &WalkOptions::default());
let Source::Member { bytes, fields, .. } = &files[0] else { panic!("a track") };
let lens = parse("detect").expect("a lens");
let melody = read_member(bytes, &lens, &trex::ShapeSet::new(), fields).expect("a track");
let step = trex::parse(r"\{note}{note=E4} \{note_off} \{note}{note=F4}").expect("a pattern");
assert_eq!(scan_reading(&step, &melody).expect("a pattern for music").len(), 1);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> name = "song.mid"
>>> notes = [t.value for t in trex.tokens(path=name + "/Melody") if t.kind == "note_on"]
>>> [i for i in range(len(notes) - 1) if notes[i : i + 2] == ["E4", "F4"]]
[1]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $name = './song.mid'
PS> $notes = (Get-TrexToken -Path "$name/Melody" | Where-Object Kind -eq 'note_on').Value
PS> 0..($notes.Count - 2) | Where-Object { $notes[$_] -eq 'E4' -and $notes[$_ + 1] -eq 'F4' }
1
```
{{< /tab >}}
{{< /tabs >}}

Python and PowerShell count from 0, so the result 1 is the second note.
