---
title: Other formats
linkTitle: Other formats
weight: 13
---

TREX also names the formats of [PRONOM](https://www.nationalarchives.gov.uk/PRONOM/), the file format registry of the
National Archives of the United Kingdom. PRONOM lists 2,571 formats, and TREX has a signature for 2,183 of them.

A Word file is a ZIP archive, and TREX recognizes it from the files inside:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex detect --no-open letter.docx
[0..932] document/docx (confirmed) puid=fmt/412 name="Microsoft Word for Windows" version="2007 onwards" mime=application/vnd.openxmlformats-officedocument.wordprocessingml.document: PRONOM container signature 1030, Microsoft Word OOXML, the member [Content_Types].xml, PRONOM signature c1030.0.302 at 0, anchored at the start in [Content_Types].xml
[0..932] archive/zip (confirmed) entries=3 method=deflate encrypted=false first_entry=[Content_Types].xml: signature at 0, compression method at 8
[0..932] data/data (structure) texture=data entropy=7.13 period=2 period_strength=0.32; lens standard
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let bytes = std::fs::read("tests/documented/letter.docx").expect("the file is read");
let found = trex::detect::detect(&bytes);
let names: Vec<&str> = found.types.iter().map(|kind| kind.name).collect();
assert_eq!(names, ["docx", "zip", "data"]);
assert_eq!(found.types[0].fields[0].shown(), "puid=fmt/412");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> letter = trex.detect(path="letter.docx").types[0]
>>> letter.name, letter.fields["puid"], letter.fields["name"]
('docx', 'fmt/412', 'Microsoft Word for Windows')
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> $letter = (Get-TrexDetection -Path ./letter.docx -NoOpen).Types[0]
PS> $letter.Name, $letter.Fields['puid'], $letter.Fields['name']
docx
fmt/412
Microsoft Word for Windows
```
{{< /tab >}}
{{< /tabs >}}

## The type of such a file

| Part | Where it comes from |
|---|---|
| Name | The usual file extension of the format, such as `docx`. Without one, the number of the format, such as `fmt-111`. |
| Category | The kind of format in PRONOM. |
| `puid` | The number of the format in PRONOM. |
| `name`, `version`, `mime` | The name, the version and the media type in PRONOM. |

A format that TREX reads itself, such as PNG, also has `puid` and `mime`.

## Strengths

| Strength | When |
|---|---|
| `confirmed` | The format is an archive, and the files inside fit it. Examples are Word, Excel and OpenDocument files. |
| `signature` | Only the signature fits. |

If two formats fit, TREX takes the one that PRONOM gives priority. For example, a PDF 1.4 file is `fmt/18`, and not
also the general PDF format.

## Categories

| Kind in PRONOM | Category |
|---|---|
| Word Processor, Presentation, Spreadsheet, Page Description, Email | `document` |
| Text | `text` |
| Image | `image` |
| Audio | `audio` |
| Video | `video` |
| Database | `database` |
| Aggregate | `archive` |
| Model | `model` |
| Dataset, GIS | `data` |
| None | The first part of the media type, or `data`. |

## Version and license

TREX has version 125 of the PRONOM signatures, and the container signatures of January 19, 2026. They contain public
sector information licensed under the
[Open Government Licence v3.0](https://www.nationalarchives.gov.uk/doc/open-government-licence/version/3/).
