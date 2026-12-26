---
title: Video
linkTitle: Video
weight: 6
---

These types have the category `video`. `clip.avi` has three small pictures and a sound:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --no-open clip.avi
[0..4028] video/avi (confirmed) streams=2 frames=3 duration=0.3 encoding=rawvideo width=16 height=8 frame_rate=10 audio_encoding=pcm_u8 sample_rate=8000 channels=1 puid=fmt/5 mime=video/x-msvideo: signature at 0, form type at 8, PRONOM signature 51 at 0, anchored at the start
[0..4028] data/data (structure) texture=data entropy=2.49 period=16 period_strength=0.97; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/clip.avi").expect("the file is read");
let found = trex::detect::detect(&bytes);
let fields: Vec<String> = found.types[0].fields.iter().map(|field| field.shown()).collect();
assert_eq!(found.types[0].name, "avi");
assert_eq!(fields[..3], ["streams=2", "frames=3", "duration=0.3"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> clip = trex.detect(path="clip.avi").types[0]
>>> clip.name, clip.fields["width"], clip.fields["height"], clip.fields["frame_rate"], clip.fields["duration"]
('avi', 16, 8, 10.0, 0.3)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $clip = (Get-TrexDetection -Path ./clip.avi -NoOpen).Types[0]
PS> $clip.Name, $clip.Fields['width'], $clip.Fields['height'], $clip.Fields['duration']
avi
16
8
0.3
```
{{< /tab >}}
{{< /tabs >}}

Without `--no-open`, TREX also lists each stream inside the file, here `clip.avi/video` and `clip.avi/audio`.
[Files inside files](../files-inside-files/) describes these names.

## Types

| Type | What it is | What TREX checks |
|---|---|---|
| `mp4` | An MPEG-4, QuickTime or 3GP file. | `ftyp` at byte 4, or a first box that such a file can have. |
| `mkv` | A Matroska file. | The EBML header with the type `matroska`. |
| `webm` | A WebM file. | The EBML header with the type `webm`. |
| `avi` | An AVI file. | `RIFF`, and `AVI ` at byte 8. |
| `flv` | A Flash video file. | `FLV`, and version 1. |
| `mpegts` | An MPEG transport stream, such as a TV recording. | The byte `47` at the start of every packet. |
| `ogg` | An Ogg file with Theora, Dirac or OGM video. | `OggS`, and the header of the video inside. |
| `mj2` | A Motion JPEG 2000 file. | The JPEG 2000 signature, with the brand `mjp2`. |

## Fields

A field is missing if the file's header does not have it.

| Field | Meaning |
|---|---|
| `encoding` | The video codec, with the name that ffmpeg uses, such as `h264`, `hevc`, `vp9` or `av1`. |
| `width`, `height` | The size of the picture in pixels. |
| `frame_rate` | The number of pictures in one second. |
| `duration` | The length in seconds. |
| `streams` | The number of video, audio and subtitle streams. |
| `audio_encoding`, `sample_rate`, `channels` | The values of the first audio stream. |

## Fields of one format

| Field | Formats | Meaning |
|---|---|---|
| `version` | `mkv`, `webm`, `flv` | The version of the format. |
| `frames` | `avi` | The number of pictures. |
| `packet_size`, `packets`, `programs` | `mpegts` | The size and the number of packets, and the number of programs. |
| `brand`, `minor_version`, `compatible_brands` | `mp4`, `mj2` | The variant of the format. |

## Fields of a stream

| Field | Meaning |
|---|---|
| `kind` | `video`, `audio`, `subtitle` or `data`. |
| `track`, `stream`, `pid`, `serial` | The number of the stream. Each format has one of these four. |
| `language` | The language, if the file has it. |

A stream also has the fields of its kind, such as `width` for a video and `sample_rate` for a sound.
