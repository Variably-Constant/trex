---
title: Detection
linkTitle: Detection
weight: 40
---

Detection finds the type of a file or a text from its contents. The name of the file is not used. The result lists the
types, the evidence for each type, and the formats found inside the input.

The guide [Identify an unknown file](../../how-to/identify-and-read-other-files/identify-an-unknown-file/) teaches it
with examples.

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --text 'GET /a 200 {"user": "bob", "ms": 12}'
[0..36] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=code entropy=4.03; lens standard
[0..11] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=math entropy=2.85; lens standard
[11..36] text/json (read) root=object depth=1: a whole parse of an object; lens json
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::detect::detect;

let line = detect(br#"GET /a 200 {"user": "bob", "ms": 12}"#);
assert_eq!(line.types[0].name, "text");
let regions: Vec<(&str, usize, usize)> = line.regions.iter().map(|r| (r.types[0].name, r.start, r.end)).collect();
assert_eq!(regions, [("text", 0, 11), ("json", 11, 36)]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> line = trex.detect('GET /a 200 {"user": "bob", "ms": 12}')
>>> line.types[0].name
'text'
>>> [(r.types[0].name, r.start, r.end) for r in line.regions]
[('text', 0, 11), ('json', 11, 36)]
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexDetection 'GET /a 200 {"user": "bob", "ms": 12}').Regions | Select-Object Start, Length, Types

Start Length Types
----- ------ -----
    0     11 {text}
   11     25 {json}
```
{{< /tab >}}
{{< /tabs >}}

## How to call it

| Language | A text | A file |
|---|---|---|
| CLI | `trex detect --text TEXT` | `trex detect FILE` |
| Rust | `trex::detect::detect(bytes)` | Read the file, then call `detect`. |
| Python | `trex.detect(text)` | `trex.detect(path="FILE")` |
| PowerShell | `Get-TrexDetection TEXT` | `Get-TrexDetection -Path FILE` |

The command and the cmdlet also accept a folder, and then give a result for each file in it.

## Options

| CLI | PowerShell | Effect |
|---|---|---|
| `--json` | `ConvertTo-Json` | Prints each result as one JSON object. |
| `--no-open` | `-NoOpen` | Gives one result for an archive or a program, and none for the files inside it. |
| `--hidden` | `-Hidden` | Includes hidden files of a folder. |
| `--no-ignore` | `-NoIgnore` | Includes files that `.gitignore` or `.ignore` excludes. |

`trex.detect(path=...)` in Python never opens an archive. It gives one result for the file.

## Pages

| Page | What it lists |
|---|---|
| [Read a result](results/) | The parts of a result, the strengths and the categories. |
| [Text and tables](text-and-tables/) | Text, logs, JSON, XML, YAML and CSV. |
| [Text encodings](text-encodings/) | UTF-8, UTF-16, UTF-32 and the encodings of older files. |
| [Images](images/) | PNG, JPEG, TIFF, SVG, DICOM and other images. |
| [Audio and music](audio-and-music/) | WAV, FLAC, MP3, Ogg and MIDI. |
| [Video](video/) | MP4, Matroska, AVI and other video files. |
| [Documents, databases and fonts](documents-databases-and-fonts/) | PDF, SQLite and font files. |
| [Archives and compressed files](archives-and-compressed-files/) | ZIP, tar, 7z, gzip and other compressed files. |
| [Programs and code](programs-and-code/) | Programs for Windows, Linux and macOS, Java classes and WebAssembly. |
| [3D models](3d-models/) | STL, PLY, GLB and glTF. |
| [Data without a format](data-without-a-format/) | Types that TREX finds from the pattern of the bytes, and base64. |
| [Files inside files](files-inside-files/) | The names of the parts of an archive, a program, a database or a video. |
| [Other formats](other-formats/) | 2,183 formats from the PRONOM registry. |
| [How tokens are read](how-tokens-are-read/) | The way detection selects the reading of `trex tokens`. |
