---
title: Audio and music
linkTitle: Audio and music
weight: 5
---

Sound has the category `audio`. Notes, such as a MIDI file, have the category `music`.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --no-open talk.wav
[0..12844] audio/wav (confirmed) encoding=pcm sample_rate=8000 channels=1 bits_per_sample=8 samples=12800 duration=1.6 decoded_bytes=12800 puid=fmt/141 mime=audio/x-wav: signature at 0, form type at 8, PRONOM signature 606 at 0, anchored at the start; lens wav
    [0..12800] image/pixels (measured) row_length=73 channels=1 width=73 bits_per_channel=8 rows=175 period_strength=0.977: a row period of 73 bytes, correlation 0.977, its diagonal neighbors at 0.91 of it, a pixel period of 1 bytes, correlation 0.941, every lane smooth to 0.94
    [0..12800] data/data (structure) texture=data entropy=4.91 period=18 period_strength=0.96; lens standard
[0..12844] data/data (structure) texture=data entropy=4.93 period=18 period_strength=0.96; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/talk.wav").expect("the file is read");
let found = trex::detect::detect(&bytes);
let sound = &found.types[0];
let fields: Vec<String> = sound.fields.iter().map(|field| field.shown()).collect();
assert_eq!(sound.name, "wav");
assert_eq!(fields[..3], ["encoding=pcm", "sample_rate=8000", "channels=1"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> sound = trex.detect(path="talk.wav").types[0]
>>> sound.name, sound.fields["sample_rate"], sound.fields["channels"], sound.fields["duration"]
('wav', 8000, 1, 1.6)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $sound = (Get-TrexDetection -Path ./talk.wav -NoOpen).Types[0]
PS> $sound.Name, $sound.Fields['sample_rate'], $sound.Fields['channels'], $sound.Fields['duration']
wav
8000
1
1.6
```
{{< /tab >}}
{{< /tabs >}}

The recording has 8,000 samples in one second, one channel, and a length of 1.6 seconds. The indented lines are the decoded
samples. Their type `pixels` is only `measured`: the samples repeat at a fixed distance, as the rows of a picture do.

## Audio types

| Type | What it is | What TREX checks |
|---|---|---|
| `wav` | A WAV file. | `RIFF`, and `WAVE` at byte 8. |
| `aiff` | An AIFF file. | `FORM`, and `AIFF` or `AIFC` at byte 8. |
| `flac` | A FLAC file. | `fLaC` and the stream data after it. An ID3 tag can come first. |
| `mp3` | An MP3 file. | A correct layer III frame, and a second one that fits it. |
| `mp2`, `mp1` | MPEG audio of layer II or layer I. | The same, for that layer. |
| `ogg` | An Ogg file with Vorbis, Opus, FLAC or Speex sound. | `OggS`, and the header of the sound inside. |
| `mp4` | An MPEG-4 file with sound only, such as M4A or M4B. | `ftyp` at byte 4 with an audio brand, or only audio tracks. |
| `ac3` | An AC-3 stream. | `0B 77`, and a correct sample rate. |
| `pcm` | Sound with no header. | The pattern of the bytes. See [Data without a format](../data-without-a-format/). |

TREX decodes the samples of `wav`, `aiff` and `flac`, and prints their type on the indented lines.

## Music types

| Type | What it is | What TREX checks |
|---|---|---|
| `midi` | A MIDI file. | `MThd`, and a header length of 6. |
| `rmi` | A MIDI file inside a RIFF file. | `RIFF`, and `RMID` at byte 8. |
| `events` | The notes of a MIDI file as TREX reads them. | The header that TREX writes. |

## Fields of audio

| Field | Meaning |
|---|---|
| `encoding` | The way the sound is stored, such as `pcm`, `float`, `alaw`, `flac`, `vorbis` or `opus`. |
| `sample_rate` | The number of samples in one second. |
| `channels` | 1 for mono, 2 for stereo. |
| `bits_per_sample` | The size of one sample. |
| `samples` | The number of samples in each channel. |
| `duration` | The length in seconds. |
| `decoded_bytes` | The length of the decoded samples, for `wav`, `aiff` and `flac`. |

## Fields of one format

| Field | Formats | Meaning |
|---|---|---|
| `byte_order`, `signed` | `aiff`, `pcm` | The order of the bytes in a sample, and whether samples can be negative. |
| `version`, `layer` | `mp3`, `mp2`, `mp1` | The version of MPEG, and the layer. |
| `bitrate` | `mp3`, `mp2`, `mp1` | Thousands of bits in one second. |
| `mode` | `mp3`, `mp2`, `mp1` | `stereo`, `joint_stereo`, `dual_channel` or `mono`. |
| `id3` | `mp3`, `mp2`, `mp1` | The version of the ID3 tag, if the file has one. |
| `streams` | `ogg`, `mp4` | The number of streams in the file. |
| `brand`, `minor_version`, `compatible_brands` | `mp4` | The variant of the format. |

An MP3 file has a `duration` only if its first frame gives the number of frames.

## Fields of music

| Field | Meaning |
|---|---|
| `format` | The MIDI format, 0 to 2. |
| `tracks` | The number of tracks. |
| `ticks_per_beat` | The parts of one beat. |
| `frames_per_second`, `ticks_per_frame` | Used in place of `ticks_per_beat` in a file that counts time in frames. |
| `events`, `track` | For `events`, the number of events, and the track if it is only one. |
