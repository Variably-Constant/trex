---
title: List of lenses
linkTitle: List of lenses
weight: 3
---

This page lists the names that a [lens expression](../lenses/) can have. TREX prints the same list, with your own lenses
at the end:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex lenses | head -3
name          kind    source   what
standard      cut     shipped  the cut that patterns read
compress      cut     shipped  the cut whose tokens a compressor codes: path commands apart from their numbers, signed numbers whole, the typed recognizers off except hex colors
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::lens::{Kind, listing};

let none = trex::ShapeSet::new();
let decoders: Vec<&str> = listing(&none).iter().filter(|lens| lens.kind == Kind::Unwrap).map(|lens| lens.name).collect();
assert_eq!(decoders[..3], ["text", "base64", "gzip"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> [lens.name for lens in trex.lenses() if lens.kind == "unwrap"][:6]
['text', 'base64', 'gzip', 'zlib', 'deflate', 'xz']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexLens | Where-Object Kind -eq unwrap | Select-Object -First 6).Name -join ', '
text, base64, gzip, zlib, deflate, xz
```
{{< /tab >}}
{{< /tabs >}}

The kind of a lens is `unwrap` if it decodes the input, and `cut` if it divides the input into tokens. A lens of your own
that can do either has the kind `mixed`.

## Lenses that decode

| Lens | Input | Result |
|---|---|---|
| `detect` | Any input. | The result of the lenses that fit the input. |
| `text` | UTF-16, UTF-32, or the encoding that an XML file names. | The text in UTF-8. |
| `base64` | A base64 value. | The decoded bytes. |
| `gzip`, `xz`, `lzip`, `bzip2`, `zstd` | A compressed file. | The contents. |
| `zlib`, `deflate`, `brotli` | Compressed data. | The contents. |
| `lzw` | A `.Z` file of Unix `compress`. | The contents. |
| `wav`, `aiff`, `flac` | A sound file. | The samples. |
| `dsf` | A sound file in the DSD format. | The samples, one bit each. |
| `png`, `jpeg`, `gif`, `bmp`, `tiff` | A picture. | The pixels, or their numbers in the palette. |
| `midi` | A MIDI file. | The events of all tracks, in the order of their times. |
| `rmi` | A MIDI file inside a RIFF file. | The MIDI file. |
| `candump` | A recording of the Linux program `candump`. | The data of the messages. |
| `stl`, `ply`, `gltf` | A 3D model. | The same bytes. The lens only checks the format. |

A lens for a compressed file also checks the checksums in the file. If one is wrong, the lens cannot read the file.

## Lenses that divide into tokens

| Lens | Input | One token for each |
|---|---|---|
| `standard` | Any text. | Word, number, sign or typed value, as in a pattern. |
| `compress` | Any text. | The tokens of [`trex compress`](../../tools/compression/). A number and its sign are one token. |
| [`json`, `jsonl`](../../pattern-syntax/other-files/json/) | JSON, or one JSON text on each line. | Name, value and word. |
| [`csv`, `tsv`](../../pattern-syntax/other-files/tables/) | A table. | Value and word. |
| [`xml`](../../pattern-syntax/other-files/xml/) | An XML document. | Name, value and word. |
| [`yaml`](../../pattern-syntax/other-files/yaml/) | A YAML file. | Name, value and word. |
| [`rows`](../../pattern-syntax/other-files/databases/) | A table of an SQLite database. | Cell and word. |
| [`pixels`](../../pattern-syntax/other-files/pictures/) | The result of a lens for pictures, or pixels with no header. | Pixel. |
| [`samples`](../../pattern-syntax/other-files/sound/) | The result of a lens for sound, or samples with no header. | Sample. |
| [`events`](../../pattern-syntax/other-files/music/) | The result of `midi`. | Event, such as the start of a note. |
| [`mesh`](../../pattern-syntax/other-files/3d-models/) | A model in STL, PLY or GLB. | Stored number. |
| [`dicom`](../../pattern-syntax/other-files/medical-images/) | A medical image. | Value of an element. |
| [`instructions`](../../pattern-syntax/other-files/machine-code/) | The code section of a program. | Instruction. |
| [`bits`](../../pattern-syntax/other-files/bit-fields/) | Any bytes. | Number with the bits that you give. |

## Limits

| Lens | Limit |
|---|---|
| `xz` | It does not read files with a filter for PowerPC, ARM, SPARC, IA-64 or RISC-V programs. |
| `zstd` | It does not read a file that needs a separate dictionary. |
| `tiff` | It reads pictures with no compression, and with PackBits, LZW, Deflate, fax or JPEG compression. |
| `gif`, `tiff` | They read only the first picture of the file. |
| `gltf` | It reads version 2 of the format. |
| `xml` | It does not open other files that the document names. TREX prints a warning with their names. |
