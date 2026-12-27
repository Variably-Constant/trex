---
title: Read a result
linkTitle: Read a result
weight: 1
---

A result has a list of types and a list of regions. The types describe the whole input, with the best one first. The
regions are the parts of the input. This text has a JSON object, and the object has a base64 value:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --text 'x {"k": "aGVsbG8gd29ybGQhIQ=="} y'
[0..33] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=code entropy=4.27; lens standard
[0..2] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=code entropy=1; lens standard
[2..31] text/json (read) root=object depth=1: a whole parse of an object; lens json
  [9..29] encoded/base64 (read) decoded_bytes=13: a quoted string with the shape of base64, a whole decode to 13 bytes, its decoded bytes read as text; lens base64
      [0..13] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=mixed entropy=3.03; lens standard
[31..33] text/text (structure) encoding=utf-8 lines=1 line_ending=none texture=code entropy=1; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let found = trex::detect::detect(br#"x {"k": "aGVsbG8gd29ybGQhIQ=="} y"#);
assert_eq!((found.len, found.types[0].name), (33, "text"));
let object = &found.regions[1];
assert_eq!((object.start, object.end, object.types[0].name), (2, 31, "json"));
let value = &object.regions[0];
assert_eq!((value.start, value.end, value.types[0].name), (9, 29, "base64"));
assert_eq!(value.types[0].inner.as_ref().expect("the contents").len, 13);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> found = trex.detect('x {"k": "aGVsbG8gd29ybGQhIQ=="} y')
>>> found.len, found.types[0].name
(33, 'text')
>>> part = found.regions[1]
>>> part.start, part.end, part.types[0].name
(2, 31, 'json')
>>> value = part.regions[0]
>>> value.start, value.end, value.types[0].name, value.types[0].inner.len
(9, 29, 'base64', 13)
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $found = Get-TrexDetection 'x {"k": "aGVsbG8gd29ybGQhIQ=="} y'
PS> $found.Regions | Select-Object Start, Length, Types, Regions

Start Length Types  Regions
----- ------ -----  -------
    0      2 {text} {}
    2     29 {json} {9+20}
   31      2 {text} {}

PS> $found.Regions[1].Regions[0].Types[0].Inner.Length
13
```
{{< /tab >}}
{{< /tabs >}}

## The parts of a line

| Part | Example | Meaning |
|---|---|---|
| Place | `[2..31]` | The first byte, and the byte after the last one. |
| Type | `text/json` | The category and the name. |
| Strength | `(read)` | How strong the evidence is. |
| Fields | `root=object depth=1` | Facts about the input. |
| Evidence | `a whole parse of an object` | What TREX found, after the colon. |
| Lens | `lens json` | The name of the reading that decodes this type. |

Indentation has a meaning:

- A region inside another region has two more spaces.
- The contents that a lens decodes have four more spaces. Their places count bytes of the decoded contents.

## In JSON, Rust, Python and PowerShell

| JSON | Python | PowerShell | Meaning |
|---|---|---|---|
| `len` | `len` | `Length` | The length of the input. |
| `types` | `types` | `Types` | The types, with the best one first. |
| `regions` | `regions` | `Regions` | The regions, in the order of the input. |

Each type has these parts. PowerShell writes the names with a capital letter.

| Name | Meaning |
|---|---|
| `name` | The type, such as `png`. |
| `what` | A short description, such as `a PNG image`. |
| `category` | The category, such as `image`. |
| `strength` | The strength of the evidence. |
| `fields` | The facts, by name. A value is a number, a text, or true or false. |
| `evidence` | A list of short texts. |
| `lens` | The name of the lens, or nothing. |
| `inner` | The result for the decoded contents, or nothing. |

A place counts bytes on the command line and in Rust, characters in Python, and UTF-16 units in PowerShell. A place
inside the evidence always counts bytes.

## Strengths

| Strength | Meaning |
|---|---|
| `read` | The whole input has the correct form of this type. |
| `confirmed` | The input has the signature of this type, and fields in its header fit. |
| `signature` | The input has the signature of this type. Nothing else could be checked. |
| `measured` | The bytes have the typical pattern of this type, without any signature. |
| `structure` | Only that the input is text or binary data. |

A signature is a group of bytes at a fixed place, such as `%PDF-` at the start of a PDF file.

## Categories

| Category | What it has |
|---|---|
| `text` | Text, logs, tables, JSON, XML and YAML. |
| `audio` | Sound. |
| `music` | Notes, such as MIDI. |
| `image` | Pictures, drawings and color profiles. |
| `video` | Moving pictures. |
| `model` | Shapes in three dimensions. |
| `code` | Instructions for a machine. |
| `executable` | Programs and libraries that a system can load. |
| `document` | Documents, such as PDF. |
| `database` | Database files. |
| `archive` | Files that contain other files. |
| `compressed` | One compressed file. |
| `encoded` | Bytes written as text, such as base64. |
| `random` | Random bytes, such as keys and encrypted data. |
| `font` | Fonts. |
| `data` | Binary data that fits no other type, and empty files. |

## Regions

The regions cover the whole input, in order. An input with only one region has an empty list.

| Input | What can be a region |
|---|---|
| Text | A JSON object, a base64 value or an `svg` element. |
| Binary data | Any format whose signature and header are correct. |

The bytes between two formats are a region of their own, with the type `text` or `data`. A region ends where its format
ends. For example, a PNG image ends with its last chunk, a font with its last table, and MPEG audio with its last frame.
If TREX cannot find the end of a format, the region ends with the input.

The first bytes of some formats are also frequent in programs and tables. Inside other data, TREX needs more evidence for
them:

| Format | What must be there |
|---|---|
| MPEG audio, AC-3 | Three frames, one directly after the other. |
| Ogg | One page with a correct checksum. |
| MPEG transport stream | Eight packets with correct counters, or two packets and a table that names a program. |
| Gzip, xz, zstd, lzip, `.Z` | The first 512 bytes can be decompressed. |
| Fonts | A header table with the number that every font has. |

At the start of a file, less evidence is enough.

## Fields that every format can have

| Field | Meaning |
|---|---|
| `puid` | The number of the format in the [PRONOM registry](../other-formats/). |
| `mime` | The media type, such as `image/png`. |
| `decoded_bytes` | The length of the contents after decoding. |
| `name`, `version` | The name and the version, for a format that TREX has only from the registry. |
