---
title: Files inside files
linkTitle: Files inside files
weight: 12
---

TREX opens some files and reads each part as a file of its own. The name of a part is the path of the file, a slash,
and the name of the part:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan --files release.zip
release.zip/README.txt
release.zip/config/app.toml
release.zip/config/logging.toml
release.zip/startup.log
$ trex detect release.zip/config/app.toml
[0..85] text/text (structure) encoding=utf-8 lines=6 line_ending=lf texture=math entropy=4.46; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::files::{WalkOptions, collect, read_source};

let (files, _) = collect(&["tests/documented/release.zip".to_string()], &WalkOptions::default());
let names: Vec<String> = files.iter().map(|file| file.name().replace("tests/documented/", "")).collect();
assert_eq!(names[1], "release.zip/config/app.toml");
let settings = read_source(&files[1]).expect("the file is read");
assert_eq!(trex::detect::detect(&settings).types[0].name, "text");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> trex.files("release.zip")
['release.zip/README.txt', 'release.zip/config/app.toml', 'release.zip/config/logging.toml', 'release.zip/startup.log']
>>> [line.text for line in trex.Pattern('"timeout"').grep(path="release.zip/config/app.toml")]
['timeout = 30', 'timeout = 5']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexFile ./release.zip).Path
C:\Temp\demo\release.zip/README.txt
C:\Temp\demo\release.zip/config/app.toml
C:\Temp\demo\release.zip/config/logging.toml
C:\Temp\demo\release.zip/startup.log

PS> (Get-TrexDetection -Path ./release.zip/config/app.toml).Types[0].Name
text
```
{{< /tab >}}
{{< /tabs >}}

Every command that reads files accepts such a path, and so do the cmdlets and the Python functions with `path=`. With
`--no-open`, or `-NoOpen`, a search reads the file as a whole.

## Archives, programs and databases

| File | Example of a part | What the part is |
|---|---|---|
| ZIP, tar, 7z | `box.zip/docs/a.txt` | A file in the archive. |
| Compressed archive: gzip, xz, bzip2, Zstandard, lzip or `.Z` | `box.tar.gz/docs/a.txt` | A file in the archive. |
| Compressed database | `app.db.gz/users` | The rows of a table. |
| Program for Windows or Linux | `app.exe/.text` | A section. |
| Program for macOS | `tool/__TEXT/__text` | A section. |
| Program for macOS and several processors | `tool/arm64/__TEXT/__text` | A section for one processor. |
| SQLite database | `app.db/users` | The rows of a table. |
| SQLite database | `app.db/idx_users_email` | The entries of an index. |
| SQLite database | `app.db/sqlite_schema` | The `CREATE` statements. |
| Compound File | `book.xls/Workbook` | A stream, such as the main part of an old Excel file. |

A compressed file with only a text inside, such as `app.log.gz`, has no parts. Every command reads the text inside, under
the name of the file. `trex detect` also prints the type of the compressed file itself.

## Images, video and sound

| File | Example of a part | What the part is |
|---|---|---|
| Animated PNG or GIF | `anim.gif/1` | One picture, counted from 1. |
| TIFF with several pictures | `scan.tif/1` | One picture. |
| Matroska, WebM, MP4, AVI, FLV, MPEG transport stream | `clip.mkv/video` | The video stream. |
| The same files | `clip.mkv/audio-2` | The second audio stream. |
| The same files | `clip.mkv/subtitle` | The subtitles. |
| Ogg | `song.ogg/audio` | The audio stream. |
| MIDI | `song.mid/2` or `song.mid/Soprano` | One track, by its number or its name. |

## 3D models

| File | Example of a part | What the part is |
|---|---|---|
| GLB | `model.glb/json` | The JSON document. |
| GLB | `model.glb/images/0` | A picture. |
| GLB | `model.glb/meshes/0/0` | A mesh: its number, and the number of the part in it. |
| GLB | `model.glb/views/0` | Data that belongs to no picture and no mesh. |
| STL | `part.stl/mesh` | The triangles, with equal corners joined. |

A search of a folder does not open the parts of a MIDI file or of an STL file. Name the part to read it.

## Fields of a part

| Part | Fields |
|---|---|
| A picture of an animation | `frame`, `width`, `height`, `x_offset`, `y_offset`, `delay` in seconds, `dispose` |
| A picture of a PNG animation | Also `blend`. |
| A picture of a GIF animation | Also `transparency`. |
| A picture of a TIFF file | `directory`, `width`, `height`, `channels`, `bits_per_channel`, `compression`, `color`, `subfile` |
| A track of a MIDI file | `track`, `name`, `events`, `notes` |
| A stream of a Compound File | `name`, `size` |

The fields of a section are on [Programs and code](../programs-and-code/), those of a table on
[Documents, databases and fonts](../documents-databases-and-fonts/#databases), and those of a stream on
[Video](../video/#fields-of-a-stream).

## Parts that TREX does not read

| Case | What happens |
|---|---|
| A 7z file with a method other than LZMA, LZMA2, BCJ x86, delta or copy | The error names the method. |
| An encrypted archive | The archive is read as a whole, and the evidence names the reason. |
| A damaged part | The error names the part. The other parts are read. |
| A video that was cut | The streams end where the file ends, and a message names this. |
