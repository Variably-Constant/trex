---
title: Text encodings
linkTitle: Text encodings
weight: 3
---

A text in an encoding other than UTF-8 gets the name of its encoding as its type. TREX converts it to UTF-8, and prints the
type of the converted text on the indented lines:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect downloads/meeting.txt
[0..164] text/utf-16le (signature) encoding=utf-16le byte_order_mark=true: byte order mark at 0; lens text
    [0..81] text/text (structure) encoding=utf-8 lines=3 line_ending=crlf texture=prose entropy=4.21; lens standard
[0..164] data/data (structure) texture=data entropy=3.17; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/downloads/meeting.txt").expect("the file is read");
let found = trex::detect::detect(&bytes);
let text = found.types[0].inner.as_ref().expect("the converted text");
assert_eq!((found.types[0].name, text.types[0].name), ("utf-16le", "text"));
assert_eq!((found.len, text.len), (164, 81));
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> notes = trex.detect(path="downloads/meeting.txt").types[0]
>>> notes.name, notes.fields["byte_order_mark"], notes.inner.types[0].name
('utf-16le', True, 'text')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $notes = (Get-TrexDetection -Path ./downloads/meeting.txt).Types[0]
PS> $notes.Name, $notes.Fields['byte_order_mark'], $notes.Inner.Types[0].Name
utf-16le
True
text
```
{{< /tab >}}
{{< /tabs >}}

`trex scan`, `trex tokens` and the default command convert such a file in the same way.

## Types

| Type | When a file gets it |
|---|---|
| `utf-8` | It starts with the byte order mark of UTF-8. |
| `utf-16le`, `utf-16be` | It starts with a byte order mark of UTF-16, or its bytes are readable text only as UTF-16. |
| `utf-32le`, `utf-32be` | It starts with a byte order mark of UTF-32. |
| Any other name | It is an XML document whose declaration names an encoding. |

A byte order mark is two to four fixed bytes at the start of a file that name its encoding.

## Fields

| Field | Meaning |
|---|---|
| `encoding` | The encoding that TREX used. |
| `byte_order_mark` | Whether the file has a byte order mark. |
| `declared` | For an XML document, the name in its declaration. |

## UTF-16 without a mark

Almost any bytes are correct UTF-16, also those of a picture. TREX therefore checks whether the converted text looks
like a real text. If it does not, the type is `data`.

A file with a mark and fewer than 16 characters is always UTF-16, because it is too short for this check.

`--head`, `--tail`, `--lines` and the commands `head`, `tail` and `lines` read only a part of a file. They recognize
UTF-16 only from its mark.

## Encodings in an XML declaration

An XML document can name its encoding in the first line, as in `<?xml version="1.0" encoding="Shift_JIS"?>`. TREX
converts these encodings:

- All encodings of the WHATWG Encoding Standard, such as `shift_jis`, `gb18030`, `euc-kr` and `windows-1252`.
- UTF-32.
- The EBCDIC pages IBM037, IBM500, IBM875 and IBM1026.

The byte order mark has priority over the declaration. If the declaration names an encoding that TREX does not have,
the evidence names it, and the file is not converted.

## A wrong declaration

Many files name ISO-8859-1 but use characters of windows-1252, such as curly quotes. TREX tries both, and takes the one
that gives the fewest control characters. The evidence gives the counts for both:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect notes.xml
[0..74] text/windows-1252 (read) encoding=windows-1252 declared=iso-8859-1 byte_order_mark=false: an XML declaration naming iso-8859-1, declared ISO-8859-1, read as windows-1252: read as windows-1252 they give 0 control characters, 0 words of more than one writing system and 3 characters from bytes above 0x7F, against 2, 0 and 3 read as ISO-8859-1; lens text
    [0..79] text/xml (read) root=note version=1.0 depth=1 encoding=iso-8859-1 puid=fmt/101 mime="application/xml, text/xml": a whole parse as XML 1.0: 1 element under the root note, PRONOM signature 34 at 0, anchored at the start; lens xml
    [0..79] text/text (structure) encoding=utf-8 lines=2 line_ending=lf texture=code entropy=4.98; lens standard
[0..74] text/xml (signature) puid=fmt/101 name="Extensible Markup Language" version=1.0 mime="application/xml, text/xml": PRONOM signature 34 at 0, anchored at the start
[0..74] data/data (structure) texture=code entropy=4.85; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/notes.xml").expect("the file is read");
let found = trex::detect::detect(&bytes);
let fields: Vec<String> = found.types[0].fields.iter().map(|field| field.shown()).collect();
assert_eq!(fields[..2], ["encoding=windows-1252", "declared=iso-8859-1"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> note = trex.detect(path="notes.xml").types[0]
>>> note.fields["encoding"], note.fields["declared"]
('windows-1252', 'iso-8859-1')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $note = (Get-TrexDetection -Path ./notes.xml).Types[0]
PS> $note.Fields['encoding'], $note.Fields['declared']
windows-1252
iso-8859-1
```
{{< /tab >}}
{{< /tabs >}}

| Declared | Also tried |
|---|---|
| ISO-8859-1 and US-ASCII | `windows-1252` |
| ISO-8859-9 | `windows-1254` |
| ISO-8859-11 | `windows-874` |
| Any name except a Unicode one | `utf-8` |
