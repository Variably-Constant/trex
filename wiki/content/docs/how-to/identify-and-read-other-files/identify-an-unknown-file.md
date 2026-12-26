---
title: Identify an unknown file
linkTitle: Identify an unknown file
weight: 1
---

A download has no file extension, or a wrong one, and no program opens it. This guide shows how to find the type of a
file from its contents. TREX does not use the name of the file.

The examples use a folder named `downloads`. Its files are `invoice`, `photo.txt`, `backup.dat`, `customers.old`,
`meeting.txt` and `vault.img`.

## Identify one file

An editor shows `photo.txt` as unreadable characters, because it is not text:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect downloads/photo.txt
[0..167] image/png (confirmed) width=48 height=32 channels=3 bits_per_channel=8 color=rgb interlaced=false decoded_bytes=4608 puid=fmt/11 mime=image/png: signature at 0, IHDR chunk at 8, PRONOM signature 58 at 0, anchored at the start, PRONOM signature 58 at 155, anchored at the end; lens png
    [0..4608] image/pixels (measured) row_length=144 channels=3 width=48 bits_per_channel=8 rows=32 period_strength=0.908: a row period of 144 bytes, correlation 0.908, its diagonal neighbors at 0.97 of it, a pixel period of 3 bytes, correlation 0.930, every lane smooth to 0.93
    [0..4608] data/data (structure) texture=data entropy=2.55 period=3 period_strength=0.93; lens standard
[0..167] data/data (structure) texture=data entropy=6.33; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
use trex::detect::{Category, Strength, detect};

let bytes = std::fs::read("tests/documented/downloads/photo.txt").expect("the file is read");
let found = detect(&bytes);
let photo = &found.types[0];
assert_eq!((photo.category, photo.name, photo.strength), (Category::Image, "png", Strength::Confirmed));
let facts: Vec<String> = photo.fields.iter().map(|field| field.shown()).collect();
assert_eq!(facts[..2], ["width=48", "height=32"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> photo = trex.detect(path="downloads/photo.txt").types[0]
>>> photo.category, photo.name, photo.strength
('image', 'png', 'confirmed')
>>> photo.fields["width"], photo.fields["height"]
(48, 32)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> (Get-TrexDetection -Path ./downloads/photo.txt).Types[0] | Select-Object Category, Name, Strength

Category Name Strength
-------- ---- --------
image    png  confirmed
```
{{< /tab >}}
{{< /tabs >}}

The first line has the best result: the file is a PNG image. The lines after it are other ways to read the same bytes.

| Part of the line | What it means |
|---|---|
| `[0..167]` | The bytes that have this type, here the whole file. |
| `image/png` | The category and the type. |
| `(confirmed)` | How strong the evidence is. |
| `width=48 height=32` | Facts from the file's own header. |
| Text after the colon | The evidence. |
| `lens png` | The way TREX decodes the contents. |
| Indented lines | The type of the decoded contents. |

## How strong the evidence is

| Strength | What TREX found | How certain the type is |
|---|---|---|
| `read` | The whole file has the correct form, from the first byte to the last. | Certain. |
| `confirmed` | The type's signature, and header fields that fit it. | Almost certain. |
| `signature` | Only the bytes that files of this type start with. | Likely. Open the file to be sure. |
| `measured` | No signature, but the bytes have the typical pattern of this type. | Possible. |
| `structure` | Only that the bytes are text or binary data. | The type is unknown. |

## Look into a compressed file

`backup.dat` is a gzip file. TREX decompresses it and also gives the type of its contents, on the indented line. The
original name is in the header:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect downloads/backup.dat
[0..193] compressed/gzip (confirmed) method=deflate operating_system=unknown modified=1772438400 name=orders.log decoded_bytes=352 puid=x-fmt/266 mime=application/gzip: signature at 0, header fields at 2, PRONOM signature 201 at 0, anchored at the start; lens gzip
    [0..352] text/text (structure) encoding=utf-8 lines=6 line_ending=lf texture=mixed entropy=4.79; lens standard
[0..193] data/data (structure) texture=data entropy=6.87; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/downloads/backup.dat").expect("the file is read");
let found = trex::detect::detect(&bytes);
let backup = &found.types[0];
let contents = backup.inner.as_ref().expect("decompressed contents");
assert_eq!((backup.name, contents.types[0].name), ("gzip", "text"));
let name = backup.fields.iter().find(|field| field.name == "name").expect("a name in the header");
assert_eq!(name.shown(), "name=orders.log");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> backup = trex.detect(path="downloads/backup.dat").types[0]
>>> backup.name, backup.fields["name"], backup.inner.types[0].name
('gzip', 'orders.log', 'text')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $backup = (Get-TrexDetection -Path ./downloads/backup.dat).Types[0]
PS> $backup.Name, $backup.Fields['name'], $backup.Inner.Types[0].Name
gzip
orders.log
text
```
{{< /tab >}}
{{< /tabs >}}

## Identify every file in a folder

`trex detect downloads/` prints these lines for every file, with its path at the start. For a short list, send the lines
to a second `trex` that keeps only their first part. A program takes the first type of each file:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --no-open downloads/ | trex -o '^\S+: \[\S+\] \S+ \((read|confirmed|signature|measured)\)'
downloads/backup.dat: [0..193] compressed/gzip (confirmed)
downloads/customers.old: [0..2048] database/sqlite (confirmed)
downloads/customers.old: [0..2048] database/db (signature)
downloads/invoice: [0..618] document/pdf (confirmed)
downloads/meeting.txt: [0..164] text/utf-16le (signature)
downloads/photo.txt: [0..167] image/png (confirmed)
downloads/vault.img: [0..4096] random/random (measured)
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let folder = std::fs::read_dir("tests/documented/downloads").expect("a folder");
let mut files: Vec<_> = folder.map(|entry| entry.expect("a file").path()).collect();
files.sort();
let types: Vec<&str> = files
    .iter()
    .map(|file| trex::detect::detect(&std::fs::read(file).expect("the file is read")).types[0].name)
    .collect();
assert_eq!(types, ["gzip", "sqlite", "pdf", "utf-16le", "png", "random"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import pathlib
>>> folder = "downloads"
>>> for path in sorted(pathlib.Path(folder).iterdir()):
...     best = trex.detect(path=path).types[0]
...     print(f"{path.name:15} {best.category}/{best.name} ({best.strength})")
backup.dat      compressed/gzip (confirmed)
customers.old   database/sqlite (confirmed)
invoice         document/pdf (confirmed)
meeting.txt     text/utf-16le (signature)
photo.txt       image/png (confirmed)
vault.img       random/random (measured)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> foreach ($file in Get-TrexDetection -Path ./downloads -NoOpen) {
>>     $best = $file.Types[0]
>>     '{0,-15} {1}/{2} ({3})' -f (Split-Path $file.Path -Leaf), $best.Category, $best.Name, $best.Strength
>> }
backup.dat      compressed/gzip (confirmed)
customers.old   database/sqlite (confirmed)
invoice         document/pdf (confirmed)
meeting.txt     text/utf-16le (signature)
photo.txt       image/png (confirmed)
vault.img       random/random (measured)
```
{{< /tab >}}
{{< /tabs >}}

The pattern leaves out the strength `structure`, because every file has such a line. `customers.old` can have two types, and
the first one is the better result.

`vault.img` has random bytes. An encrypted file and a key file look like this, so there is nothing more to find in it
without the password.

`meeting.txt` is text in UTF-16. TREX reads such a file in its other commands without any option.

## A second example: a type inside a text

Detection also finds formats inside a longer text. This log line has a JSON object at its end:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --text 'GET /cart 200 {"user": "anna", "ms": 12}'
[0..40] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=code entropy=4.13; lens standard
[0..14] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=code entropy=3.32; lens standard
[14..40] text/json (read) root=object depth=1: a whole parse of an object; lens json
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let line = br#"GET /cart 200 {"user": "anna", "ms": 12}"#;
let found = trex::detect::detect(line);
let parts: Vec<(usize, usize, &str)> = found.regions.iter().map(|part| (part.start, part.end, part.types[0].name)).collect();
assert_eq!(parts, [(0, 14, "text"), (14, 40, "json")]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> line = 'GET /cart 200 {"user": "anna", "ms": 12}'
>>> for part in trex.detect(line).regions:
...     print(part.types[0].name, line[part.start:part.end].strip())
text GET /cart 200
json {"user": "anna", "ms": 12}
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $line = 'GET /cart 200 {"user": "anna", "ms": 12}'
PS> foreach ($part in (Get-TrexDetection $line).Regions) {
>>     '{0}: {1}' -f $part.Types[0].Name, $line.Substring($part.Start, $part.Length)
>> }
text: GET /cart 200
json: {"user": "anna", "ms": 12}
```
{{< /tab >}}
{{< /tabs >}}

The first line of the report describes the whole text, and the next two describe its parts. The JSON object starts at
byte 14 and has the strength `read`, so it is complete and correct.

## Common mistakes

### The result is `data/data`

The bytes do not fit any format that TREX has. The file can have a rare format, or it can be a part of a file. Look for formats
inside it with [Search binary files](../search-binary-files/).

### The list has many more files than the folder

`trex detect` opens archives, programs and databases, and prints a line for each part inside. Add `--no-open`, or
`-NoOpen` in PowerShell, to identify only the files themselves.

## Next steps

- [Search inside archives and programs](../search-inside-archives-and-programs/) finds text in the parts of a file.
- [Search structured data](../search-structured-data/) reads the values of a JSON file, a table or a database.
- [Detection](../../../reference/detection/) in the reference lists every type and its fields.
